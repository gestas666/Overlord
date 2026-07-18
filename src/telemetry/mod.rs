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
