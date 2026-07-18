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


#[cfg(test)]
mod log_tests {
    use super::*;
    use crate::store::EventRecord;
    use crate::telemetry::Resource;

    fn ev(kind: &str) -> EventRecord {
        EventRecord { id: 7, ts: 1_700_000_000_000, kind: kind.into(),
            agent: Some("worker-1".into()), task_id: Some("t-9".into()),
            detail: Some("did a thing".into()) }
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
        assert!(attrs.iter().any(|a| a["key"] == "drover.kind"
            && a["value"]["stringValue"] == "task_done"));
        assert!(attrs.iter().any(|a| a["key"] == "drover.event_id"
            && a["value"]["stringValue"] == "7"));
    }

    #[test]
    fn logs_payload_nests_records_under_resource() {
        let res = Resource::new(std::path::Path::new("/tmp/ws"));
        let p = logs_payload(&res, Some("goal"), &[ev("task_done"), ev("task_fail")]);
        let rl = &p["resourceLogs"][0];
        assert_eq!(rl["scopeLogs"][0]["logRecords"].as_array().unwrap().len(), 2);
        let ra = rl["resource"]["attributes"].as_array().unwrap();
        assert!(ra.iter().any(|a| a["key"] == "drover.mission"));
    }

    #[test]
    fn optional_attrs_included_when_present_and_omitted_when_absent() {
        // Present: agent + task_id appear as attributes.
        let present = log_record(&ev("task_done"));
        let a = present["attributes"].as_array().unwrap();
        assert!(a.iter().any(|x| x["key"] == "drover.agent"
            && x["value"]["stringValue"] == "worker-1"));
        assert!(a.iter().any(|x| x["key"] == "drover.task_id"
            && x["value"]["stringValue"] == "t-9"));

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
