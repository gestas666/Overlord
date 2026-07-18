//! drover → OpenTelemetry export. All network/serialization lives here so the
//! engine stays sync and dependency-light. Feature-gated behind `telemetry`.

pub mod otlp;
pub mod client;

use std::path::Path;

/// OTLP resource identity attached to every log/metric batch.
#[derive(Debug, Clone)]
pub struct Resource {
    pub service_name: String,
    pub service_version: String,
    pub workspace: String,
}

impl Resource {
    pub fn new(workspace: &Path) -> Self {
        Self {
            service_name: "drover".into(),
            service_version: env!("CARGO_PKG_VERSION").into(),
            workspace: workspace.display().to_string(),
        }
    }

    /// OTLP key/value attribute list, optionally including the mission goal.
    pub fn attributes(&self, mission: Option<&str>) -> Vec<serde_json::Value> {
        let mut attrs = vec![
            otlp::kv("service.name", &self.service_name),
            otlp::kv("service.version", &self.service_version),
            otlp::kv("drover.workspace", &self.workspace),
        ];
        if let Some(m) = mission {
            attrs.push(otlp::kv("drover.mission", m));
        }
        attrs
    }
}

#[cfg(test)]
mod resource_tests {
    use super::*;

    #[test]
    fn resource_has_service_and_optional_mission() {
        let r = Resource::new(Path::new("/tmp/ws"));
        assert_eq!(r.service_name, "drover");
        assert_eq!(r.attributes(None).len(), 3);
        assert_eq!(r.attributes(Some("ship p2")).len(), 4);
    }
}

use crate::config::TelemetryConfig;
use crate::store::Store;
use crate::util::now_ms;
use anyhow::{bail, Result};
use client::OtlpClient;
use otlp::MetricsSnapshot;

/// Meta key holding the id of the last event shipped to the sink.
pub const CHECKPOINT_KEY: &str = "telemetry.last_shipped_id";

pub struct Exporter {
    client: OtlpClient,
    resource: Resource,
    batch_size: i64,
    stale_after_ms: i64,
}

impl Exporter {
    pub fn from_config(cfg: &TelemetryConfig, resource: Resource, stale_after_ms: i64) -> Self {
        Self {
            client: OtlpClient::from_config(cfg),
            resource,
            batch_size: cfg.batch_size.max(1),
            stale_after_ms,
        }
    }

    /// Drain new events to the sink and push a metrics snapshot. Advances the
    /// checkpoint only after a 2xx. Safe to call every supervisor tick.
    pub fn export_tick(&mut self, store: &Store) -> Result<usize> {
        let mission = store.goal().ok().flatten();
        let mut last = store
            .get_meta(CHECKPOINT_KEY)?
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0);
        let mut shipped = 0usize;
        loop {
            let events = store.events_after(last, self.batch_size)?;
            if events.is_empty() {
                break;
            }
            let payload = otlp::logs_payload(&self.resource, mission.as_deref(), &events);
            let status = self.client.post_logs(&payload)?;
            if !(200..=299).contains(&status) {
                bail!("otlp logs POST returned {status}");
            }
            last = events.last().unwrap().id;
            store.set_meta(CHECKPOINT_KEY, &last.to_string())?;
            shipped += events.len();
            if (events.len() as i64) < self.batch_size {
                break;
            }
        }
        // Metrics are best-effort: a failure here must not stall log shipping.
        if let Ok(snap) = gather(store, self.stale_after_ms) {
            let m = otlp::metrics_payload(&self.resource, mission.as_deref(), &snap, now_ms());
            let _ = self.client.post_metrics(&m);
        }
        Ok(shipped)
    }
}

/// Build a metrics snapshot from existing store queries (no new SQL).
pub fn gather(store: &Store, stale_after_ms: i64) -> Result<MetricsSnapshot> {
    let c = store.task_counts()?;
    let throughput_1m = store.throughput(60_000, 1)?.first().copied().unwrap_or(0) as i64;
    Ok(MetricsSnapshot {
        tasks_queued: c.queued,
        tasks_claimed: c.claimed,
        tasks_review: c.review,
        tasks_done: c.done,
        tasks_cancelled: c.cancelled,
        tasks_total: c.total,
        throughput_1m,
        delivery_avg_ms: store.avg_delivery_ms()?,
        agents_total: store.list_agents(false)?.len() as i64,
        agents_stale: store.stale_agents(stale_after_ms)?.len() as i64,
    })
}
