//! Pure OTLP/HTTP JSON serialization — no I/O, fully unit-testable.
use serde_json::{json, Value};

/// One OTLP key/value attribute with a string value.
pub fn kv(key: &str, value: &str) -> Value {
    json!({ "key": key, "value": { "stringValue": value } })
}

use crate::store::EventRecord;
use crate::telemetry::Resource;

/// (severityNumber, severityText) per spec OBS-F03.
pub fn severity(kind: &str) -> (i64, &'static str) {
    match kind {
        "task_fail" => (17, "ERROR"),
        "loop_break" | "lease_expired" => (13, "WARN"),
        _ => (9, "INFO"),
    }
}

/// One OTLP LogRecord for an events-table row.
pub fn log_record(ev: &EventRecord) -> Value {
    let (num, text) = severity(&ev.kind);
    let mut attrs = vec![
        kv("drover.kind", &ev.kind),
        kv("drover.event_id", &ev.id.to_string()),
    ];
    if let Some(a) = &ev.agent {
        attrs.push(kv("drover.agent", a));
    }
    if let Some(t) = &ev.task_id {
        attrs.push(kv("drover.task_id", t));
    }
    json!({
        "timeUnixNano": (ev.ts * 1_000_000).to_string(),
        "severityNumber": num,
        "severityText": text,
        "body": { "stringValue": ev.detail.clone().unwrap_or_default() },
        "attributes": attrs,
    })
}

/// A full OTLP/HTTP logs request body.
pub fn logs_payload(res: &Resource, mission: Option<&str>, events: &[EventRecord]) -> Value {
    let records: Vec<Value> = events.iter().map(log_record).collect();
    json!({
        "resourceLogs": [{
            "resource": { "attributes": res.attributes(mission) },
            "scopeLogs": [{
                "scope": { "name": "drover" },
                "logRecords": records,
            }],
        }],
    })
}

/// Point-in-time gauges, sourced from existing `store` functions (see mod::gather).
#[derive(Debug, Clone)]
pub struct MetricsSnapshot {
    pub tasks_queued: i64,
    pub tasks_claimed: i64,
    pub tasks_review: i64,
    pub tasks_done: i64,
    pub tasks_cancelled: i64,
    pub tasks_total: i64,
    pub throughput_1m: i64,
    pub delivery_avg_ms: Option<f64>,
    pub agents_total: i64,
    pub agents_stale: i64,
}

fn gauge_int(name: &str, value: i64, now_ns: String) -> Value {
    json!({ "name": name, "gauge": { "dataPoints": [
        { "asInt": value.to_string(), "timeUnixNano": now_ns }] } })
}

fn gauge_double(name: &str, value: f64, now_ns: String) -> Value {
    json!({ "name": name, "gauge": { "dataPoints": [
        { "asDouble": value, "timeUnixNano": now_ns }] } })
}

/// A full OTLP/HTTP metrics request body.
pub fn metrics_payload(
    res: &Resource,
    mission: Option<&str>,
    m: &MetricsSnapshot,
    now_ms: i64,
) -> Value {
    let ns = (now_ms * 1_000_000).to_string();
    let mut metrics = vec![
        gauge_int("drover.tasks.queued", m.tasks_queued, ns.clone()),
        gauge_int("drover.tasks.claimed", m.tasks_claimed, ns.clone()),
        gauge_int("drover.tasks.review", m.tasks_review, ns.clone()),
        gauge_int("drover.tasks.done", m.tasks_done, ns.clone()),
        gauge_int("drover.tasks.cancelled", m.tasks_cancelled, ns.clone()),
        gauge_int("drover.tasks.total", m.tasks_total, ns.clone()),
        gauge_int("drover.throughput", m.throughput_1m, ns.clone()),
        gauge_int("drover.agents.total", m.agents_total, ns.clone()),
        gauge_int("drover.agents.stale", m.agents_stale, ns.clone()),
    ];
    if let Some(v) = m.delivery_avg_ms {
        metrics.push(gauge_double("drover.delivery.avg_ms", v, ns.clone()));
    }
    json!({
        "resourceMetrics": [{
            "resource": { "attributes": res.attributes(mission) },
            "scopeMetrics": [{ "scope": { "name": "drover" }, "metrics": metrics }],
        }],
    })
}

#[cfg(test)]
mod log_tests {
    use super::*;
    use crate::store::EventRecord;
    use crate::telemetry::Resource;

    fn ev(kind: &str) -> EventRecord {
        EventRecord {
            id: 7,
            ts: 1_700_000_000_000,
            kind: kind.into(),
            agent: Some("worker-1".into()),
            task_id: Some("t-9".into()),
            detail: Some("did a thing".into()),
        }
    }

    #[test]
    fn severity_maps_per_spec() {
        assert_eq!(severity("task_fail").0, 17);
        assert_eq!(severity("loop_break").0, 13);
        assert_eq!(severity("lease_expired").0, 13);
        assert_eq!(severity("task_done").0, 9);
        assert_eq!(severity("nudge").0, 9);
    }

    #[test]
    fn log_record_shape() {
        let r = log_record(&ev("task_done"));
        assert_eq!(r["timeUnixNano"], "1700000000000000000");
        assert_eq!(r["severityNumber"], 9);
        assert_eq!(r["severityText"], "INFO");
        assert_eq!(r["body"]["stringValue"], "did a thing");
        let attrs = r["attributes"].as_array().unwrap();
        assert!(attrs
            .iter()
            .any(|a| a["key"] == "drover.kind" && a["value"]["stringValue"] == "task_done"));
        assert!(attrs
            .iter()
            .any(|a| a["key"] == "drover.event_id" && a["value"]["stringValue"] == "7"));
    }

    #[test]
    fn logs_payload_nests_records_under_resource() {
        let res = Resource::new(std::path::Path::new("/tmp/ws"));
        let p = logs_payload(&res, Some("goal"), &[ev("task_done"), ev("task_fail")]);
        let rl = &p["resourceLogs"][0];
        assert_eq!(
            rl["scopeLogs"][0]["logRecords"].as_array().unwrap().len(),
            2
        );
        let ra = rl["resource"]["attributes"].as_array().unwrap();
        assert!(ra.iter().any(|a| a["key"] == "drover.mission"));
    }

    #[test]
    fn optional_attrs_included_when_present_and_omitted_when_absent() {
        // Present: agent + task_id appear as attributes.
        let present = log_record(&ev("task_done"));
        let a = present["attributes"].as_array().unwrap();
        assert!(a
            .iter()
            .any(|x| x["key"] == "drover.agent" && x["value"]["stringValue"] == "worker-1"));
        assert!(a
            .iter()
            .any(|x| x["key"] == "drover.task_id" && x["value"]["stringValue"] == "t-9"));

        // Absent: agent/task_id omitted, body is an empty string (not null).
        let bare = EventRecord {
            id: 1,
            ts: 1_700_000_000_000,
            kind: "nudge".into(),
            agent: None,
            task_id: None,
            detail: None,
        };
        let r = log_record(&bare);
        let a2 = r["attributes"].as_array().unwrap();
        assert!(!a2.iter().any(|x| x["key"] == "drover.agent"));
        assert!(!a2.iter().any(|x| x["key"] == "drover.task_id"));
        assert_eq!(r["body"]["stringValue"], "");
    }
}

#[cfg(test)]
mod metric_tests {
    use super::*;

    fn snap() -> MetricsSnapshot {
        MetricsSnapshot {
            tasks_queued: 2,
            tasks_claimed: 1,
            tasks_review: 0,
            tasks_done: 5,
            tasks_cancelled: 0,
            tasks_total: 8,
            throughput_1m: 12,
            delivery_avg_ms: Some(340.0),
            agents_total: 4,
            agents_stale: 1,
        }
    }

    #[test]
    fn metrics_payload_has_named_gauges() {
        let res = Resource::new(std::path::Path::new("/tmp/ws"));
        let p = metrics_payload(&res, None, &snap(), 1_700_000_000_000);
        let metrics = p["resourceMetrics"][0]["scopeMetrics"][0]["metrics"]
            .as_array()
            .unwrap();
        let names: Vec<&str> = metrics
            .iter()
            .map(|m| m["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"drover.tasks.done"));
        assert!(names.contains(&"drover.throughput"));
        assert!(names.contains(&"drover.delivery.avg_ms"));
        assert!(names.contains(&"drover.agents.stale"));
        let done = metrics
            .iter()
            .find(|m| m["name"] == "drover.tasks.done")
            .unwrap();
        assert_eq!(done["gauge"]["dataPoints"][0]["asInt"], "5");
    }

    #[test]
    fn missing_latency_is_omitted() {
        let res = Resource::new(std::path::Path::new("/tmp/ws"));
        let mut s = snap();
        s.delivery_avg_ms = None;
        let p = metrics_payload(&res, None, &s, 1);
        let names: Vec<String> = p["resourceMetrics"][0]["scopeMetrics"][0]["metrics"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["name"].as_str().unwrap().to_string())
            .collect();
        assert!(!names.contains(&"drover.delivery.avg_ms".to_string()));
    }
}
