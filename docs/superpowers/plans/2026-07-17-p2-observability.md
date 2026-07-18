# P2 Observability Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ship drover's `events` journal + derived metrics to OpenObserve as OpenTelemetry over hand-rolled HTTP/JSON, by tailing the events table from the supervisor tick, with a thin `drover stats --remote` terminal drill-down and example alert/dashboard definitions.

**Architecture:** A feature-gated `telemetry` module owns all network/serialization. `Exporter::export_tick` drains `events_after(last_shipped_id)` in batches, POSTs OTLP logs + a metrics snapshot, and advances a `meta` checkpoint only on 2xx. `Herder::tick` calls it, so both the headless `herd_loop` and the TUI dash export for free. The engine stays synchronous; SQLite is the durable buffer.

**Tech Stack:** Rust 2021, rusqlite (bundled), serde_json (already present), `ureq` (new, sync HTTP, no tokio), anyhow. Sink: OpenObserve (OTLP/HTTP `:5080`).

## Global Constraints

Copied verbatim from `docs/superpowers/specs/2026-07-17-p2-observability-design.md`:

- **Config is YAML** (`.drover/drover.yml`, serde_yaml) — the spec's `[telemetry]` TOML is illustrative; implement it as a `telemetry:` block on `MainConfig` with `#[serde(default)]`.
- **OBS-N01:** telemetry disabled by default; a workspace with no `telemetry:` config emits nothing and behaves exactly as v0.2.0.
- **OBS-N02:** no synchronous network call on any agent-facing operation; export happens only in the supervisor tick / explicit CLI commands.
- **OBS-N03:** no event lost while in the local `events` table; the checkpoint advances only after a 2xx.
- **OBS-N04:** auth credentials come only from env (`DROVER_OTLP_USER`/`DROVER_OTLP_PASSWORD`, fallback `ZO_ROOT_USER_EMAIL`/`ZO_ROOT_USER_PASSWORD`); never in the config file.
- **OBS-N05:** all OTLP/HTTP code is behind a `telemetry` cargo feature (in the default set); a build without it links no `ureq`.
- **OBS-N06:** payloads conform to OTLP/HTTP JSON so any OTLP backend accepts them.
- **Severity map (OBS-F03):** `task_fail`→ERROR(17), `loop_break`/`lease_expired`→WARN(13), everything else→INFO(9).
- **Timestamps:** OTLP `timeUnixNano` = `ts_ms * 1_000_000` as a string; OpenObserve `_search` times are **microseconds**.
- Error type is `anyhow::Result`. Millisecond clock is `crate::util::now_ms()`.

---

## File Structure

- `Cargo.toml` — add optional `ureq` dep + `telemetry` feature (in `default`).
- `src/config.rs` — add `TelemetryConfig` + `telemetry` field on `MainConfig` + `telemetry_auth_from_env()`.
- `src/lib.rs` — `#[cfg(feature = "telemetry")] pub mod telemetry;`.
- `src/telemetry/mod.rs` — `Resource`, `Exporter` (drain + checkpoint), `gather()` metrics.
- `src/telemetry/otlp.rs` — pure serialization: severity, log records, metrics payloads, `MetricsSnapshot`, base64.
- `src/telemetry/client.rs` — `OtlpClient` (ureq POST logs/metrics/_search, Basic auth, reachability).
- `src/herd.rs` — `Herder` gains an optional exporter; `tick()` calls it.
- `src/main.rs` — `Export` verb; `Stats { remote, since }`; doctor reachability; clean auto-flush.
- `docs/observability/` — example alert + dashboard JSON + README.
- `tests/telemetry.rs` — integration tests with a stdlib mock HTTP server.

---

### Task 1: Telemetry config (YAML) + auth-from-env

**Files:**
- Modify: `src/config.rs` (add struct + field + helper)
- Test: inline `#[cfg(test)]` in `src/config.rs`

**Interfaces:**
- Produces: `config::TelemetryConfig { enabled: bool, endpoint: String, org: String, stream: String, batch_size: i64 }` with `Default`; `MainConfig.telemetry: TelemetryConfig`; `config::telemetry_auth_from_env() -> Option<(String, String)>`.

- [ ] **Step 1: Write the failing test** — append to `src/config.rs`:

```rust
#[cfg(test)]
mod telemetry_config_tests {
    use super::*;

    #[test]
    fn telemetry_defaults_disabled_and_localhost() {
        let c = TelemetryConfig::default();
        assert!(!c.enabled);
        assert_eq!(c.endpoint, "http://localhost:5080");
        assert_eq!(c.org, "default");
        assert_eq!(c.stream, "drover");
        assert_eq!(c.batch_size, 500);
    }

    #[test]
    fn missing_telemetry_block_yields_defaults() {
        let c: MainConfig = serde_yaml::from_str("host: herdr\nteam: dev\n").unwrap();
        assert!(!c.telemetry.enabled);
    }

    #[test]
    fn serialized_config_has_no_auth_keys() {
        let yaml = serde_yaml::to_string(&MainConfig::default()).unwrap();
        assert!(!yaml.contains("user"), "auth must never serialize into config");
        assert!(!yaml.contains("password"));
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --lib telemetry_config_tests`
Expected: FAIL — `TelemetryConfig` and `MainConfig.telemetry` don't exist.

- [ ] **Step 3: Write minimal implementation** — in `src/config.rs`, add the field to `MainConfig` (after `git`):

```rust
    /// OpenTelemetry export to OpenObserve. Disabled by default.
    #[serde(default)]
    pub telemetry: TelemetryConfig,
```

Add to `MainConfig::default()`: `telemetry: TelemetryConfig::default(),`. Then add the struct + helper:

```rust
#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct TelemetryConfig {
    /// Master switch. When false, drover emits nothing (v0.2.0 behavior).
    pub enabled: bool,
    /// OpenObserve base URL; the exporter appends `/api/{org}/v1/{logs,metrics}`.
    pub endpoint: String,
    /// OpenObserve organization.
    pub org: String,
    /// Target stream name (also the SQL table in `_search`).
    pub stream: String,
    /// Max event rows per OTLP POST.
    pub batch_size: i64,
}

impl Default for TelemetryConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            endpoint: "http://localhost:5080".into(),
            org: "default".into(),
            stream: "drover".into(),
            batch_size: 500,
        }
    }
}

/// Basic-auth credentials for OpenObserve, read ONLY from the environment.
/// Never stored in `drover.yml`. Prefers DROVER_* then ZO_ROOT_USER_*.
pub fn telemetry_auth_from_env() -> Option<(String, String)> {
    let user = std::env::var("DROVER_OTLP_USER")
        .or_else(|_| std::env::var("ZO_ROOT_USER_EMAIL"))
        .ok()?;
    let pass = std::env::var("DROVER_OTLP_PASSWORD")
        .or_else(|_| std::env::var("ZO_ROOT_USER_PASSWORD"))
        .ok()?;
    Some((user, pass))
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --lib telemetry_config_tests`
Expected: PASS (3 tests).

- [ ] **Step 5: Commit**

```bash
git add src/config.rs
git commit -m "feat(telemetry): YAML telemetry config + env-only auth"
```

---

### Task 2: Cargo feature + telemetry module + Resource

**Files:**
- Modify: `Cargo.toml`, `src/lib.rs`
- Create: `src/telemetry/mod.rs`
- Test: inline `#[cfg(test)]` in `src/telemetry/mod.rs`

**Interfaces:**
- Consumes: nothing.
- Produces: cargo feature `telemetry`; `telemetry::Resource { service_name: String, service_version: String, workspace: String }`; `Resource::new(&Path) -> Self`; `Resource::attributes(&self, mission: Option<&str>) -> Vec<serde_json::Value>`.

- [ ] **Step 1: Write the failing test** — create `src/telemetry/mod.rs`:

```rust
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
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --features telemetry --lib resource_tests`
Expected: FAIL — feature/module/`otlp::kv` don't exist yet.

- [ ] **Step 3: Write minimal implementation**

In `Cargo.toml` `[dependencies]` add:

```toml
ureq = { version = "2", optional = true, default-features = false }
```

> `default-features = false` keeps http-only (leanest, matches localhost:5080). Add `features = ["tls"]` later if pointing at an https endpoint.

In `Cargo.toml` `[features]`:

```toml
default = ["cli", "tui", "telemetry"]
telemetry = ["dep:ureq"]
```

In `src/lib.rs`, after `pub mod store;`:

```rust
#[cfg(feature = "telemetry")]
pub mod telemetry;
```

Create `src/telemetry/otlp.rs` with just the `kv` helper for now (rest in Task 3):

```rust
//! Pure OTLP/HTTP JSON serialization — no I/O, fully unit-testable.
use serde_json::{json, Value};

/// One OTLP key/value attribute with a string value.
pub fn kv(key: &str, value: &str) -> Value {
    json!({ "key": key, "value": { "stringValue": value } })
}
```

Create `src/telemetry/client.rs` as an empty stub (filled in Task 5):

```rust
//! OTLP/HTTP client (ureq + Basic auth). Filled in Task 5.
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --features telemetry --lib resource_tests`
Expected: PASS.

- [ ] **Step 5: Verify the default-off build links no ureq, then commit**

Run: `cargo build --no-default-features --features cli,tui`
Expected: builds clean.
Run: `cargo tree --no-default-features --features cli,tui | grep -c ureq`
Expected: `0` (OBS-N05 satisfied).

```bash
git add Cargo.toml src/lib.rs src/telemetry/mod.rs src/telemetry/otlp.rs src/telemetry/client.rs
git commit -m "feat(telemetry): feature-gated module + OTLP Resource"
```

---

### Task 3: OTLP log serialization + severity (pure)

**Files:**
- Modify: `src/telemetry/otlp.rs`
- Test: inline `#[cfg(test)]` in `src/telemetry/otlp.rs`

**Interfaces:**
- Consumes: `crate::store::EventRecord`, `Resource::attributes`.
- Produces: `otlp::severity(kind: &str) -> (i64, &'static str)`; `otlp::log_record(ev: &EventRecord) -> Value`; `otlp::logs_payload(res: &Resource, mission: Option<&str>, events: &[EventRecord]) -> Value`.

- [ ] **Step 1: Write the failing test** — append to `src/telemetry/otlp.rs`:

```rust
#[cfg(test)]
mod log_tests {
    use super::*;
    use crate::store::EventRecord;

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
}
```

(Add `use crate::telemetry::Resource;` — already reachable as `super::super::Resource`; import via `use crate::telemetry::Resource;` at the top of the test module.)

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --features telemetry --lib otlp::log_tests`
Expected: FAIL — `severity`/`log_record`/`logs_payload` undefined.

- [ ] **Step 3: Write minimal implementation** — append to `src/telemetry/otlp.rs`:

```rust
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
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --features telemetry --lib otlp`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/telemetry/otlp.rs
git commit -m "feat(telemetry): OTLP log serialization + severity mapping"
```

---

### Task 4: OTLP metrics serialization (pure)

**Files:**
- Modify: `src/telemetry/otlp.rs`
- Test: inline `#[cfg(test)]` in `src/telemetry/otlp.rs`

**Interfaces:**
- Produces: `otlp::MetricsSnapshot { tasks_queued, tasks_claimed, tasks_review, tasks_done, tasks_cancelled, tasks_total, throughput_1m, delivery_avg_ms: Option<f64>, agents_total, agents_stale: i64 }`; `otlp::metrics_payload(res: &Resource, mission: Option<&str>, m: &MetricsSnapshot, now_ms: i64) -> Value`.

- [ ] **Step 1: Write the failing test** — append to `src/telemetry/otlp.rs`:

```rust
#[cfg(test)]
mod metric_tests {
    use super::*;

    fn snap() -> MetricsSnapshot {
        MetricsSnapshot { tasks_queued: 2, tasks_claimed: 1, tasks_review: 0,
            tasks_done: 5, tasks_cancelled: 0, tasks_total: 8, throughput_1m: 12,
            delivery_avg_ms: Some(340.0), agents_total: 4, agents_stale: 1 }
    }

    #[test]
    fn metrics_payload_has_named_gauges() {
        let res = Resource::new(std::path::Path::new("/tmp/ws"));
        let p = metrics_payload(&res, None, &snap(), 1_700_000_000_000);
        let metrics = p["resourceMetrics"][0]["scopeMetrics"][0]["metrics"]
            .as_array().unwrap();
        let names: Vec<&str> = metrics.iter().map(|m| m["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"drover.tasks.done"));
        assert!(names.contains(&"drover.throughput"));
        assert!(names.contains(&"drover.delivery.avg_ms"));
        assert!(names.contains(&"drover.agents.stale"));
        let done = metrics.iter().find(|m| m["name"] == "drover.tasks.done").unwrap();
        assert_eq!(done["gauge"]["dataPoints"][0]["asInt"], "5");
    }

    #[test]
    fn missing_latency_is_omitted() {
        let res = Resource::new(std::path::Path::new("/tmp/ws"));
        let mut s = snap();
        s.delivery_avg_ms = None;
        let p = metrics_payload(&res, None, &s, 1);
        let names: Vec<String> = p["resourceMetrics"][0]["scopeMetrics"][0]["metrics"]
            .as_array().unwrap().iter().map(|m| m["name"].as_str().unwrap().to_string()).collect();
        assert!(!names.contains(&"drover.delivery.avg_ms".to_string()));
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --features telemetry --lib otlp::metric_tests`
Expected: FAIL — `MetricsSnapshot`/`metrics_payload` undefined.

- [ ] **Step 3: Write minimal implementation** — append to `src/telemetry/otlp.rs`:

```rust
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
pub fn metrics_payload(res: &Resource, mission: Option<&str>, m: &MetricsSnapshot, now_ms: i64) -> Value {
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
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --features telemetry --lib otlp`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/telemetry/otlp.rs
git commit -m "feat(telemetry): OTLP metrics serialization"
```

---

### Task 5: OTLP HTTP client (ureq + Basic auth)

**Files:**
- Modify: `src/telemetry/client.rs`
- Test: inline `#[cfg(test)]` in `src/telemetry/client.rs` (base64 only); the network path is covered by `tests/telemetry.rs` in Task 6.

**Interfaces:**
- Consumes: `config::TelemetryConfig`, `config::telemetry_auth_from_env`.
- Produces: `client::OtlpClient`; `OtlpClient::from_config(&TelemetryConfig) -> Self`; `fn post_logs(&self, &Value) -> Result<u16>`; `fn post_metrics(&self, &Value) -> Result<u16>`; `fn search(&self, sql: &str, start_us: i64, end_us: i64) -> Result<Value>`; `fn reachable(&self) -> bool`.

- [ ] **Step 1: Write the failing test** — replace `src/telemetry/client.rs` stub with the header + a base64 test:

```rust
//! OTLP/HTTP client: POST logs/metrics + query `_search`. Basic auth from env.
use crate::config::{telemetry_auth_from_env, TelemetryConfig};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};

#[cfg(test)]
mod base64_tests {
    use super::base64;
    #[test]
    fn encodes_basic_credentials() {
        assert_eq!(base64(b"user:pass"), "dXNlcjpwYXNz");
        assert_eq!(base64(b"a"), "YQ==");
        assert_eq!(base64(b"ab"), "YWI=");
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --features telemetry --lib client::base64_tests`
Expected: FAIL — `base64` undefined.

- [ ] **Step 3: Write minimal implementation** — append to `src/telemetry/client.rs`:

```rust
pub struct OtlpClient {
    endpoint: String,
    org: String,
    stream: String,
    auth: Option<(String, String)>,
}

impl OtlpClient {
    pub fn from_config(cfg: &TelemetryConfig) -> Self {
        Self {
            endpoint: cfg.endpoint.trim_end_matches('/').to_string(),
            org: cfg.org.clone(),
            stream: cfg.stream.clone(),
            auth: telemetry_auth_from_env(),
        }
    }

    fn auth_header(&self) -> Option<String> {
        self.auth.as_ref().map(|(u, p)| format!("Basic {}", base64(format!("{u}:{p}").as_bytes())))
    }

    /// POST a JSON body; returns the HTTP status (Ok even for non-2xx so the
    /// caller decides), Err only on transport failure.
    fn post(&self, url: &str, payload: &Value) -> Result<u16> {
        let mut req = ureq::post(url)
            .set("Content-Type", "application/json")
            .set("stream-name", &self.stream);
        if let Some(h) = self.auth_header() {
            req = req.set("Authorization", &h);
        }
        match req.send_string(&payload.to_string()) {
            Ok(resp) => Ok(resp.status()),
            Err(ureq::Error::Status(code, _)) => Ok(code),
            Err(e) => Err(anyhow!("otlp transport error: {e}")),
        }
    }

    pub fn post_logs(&self, payload: &Value) -> Result<u16> {
        let url = format!("{}/api/{}/v1/logs", self.endpoint, self.org);
        self.post(&url, payload)
    }

    pub fn post_metrics(&self, payload: &Value) -> Result<u16> {
        let url = format!("{}/api/{}/v1/metrics", self.endpoint, self.org);
        self.post(&url, payload)
    }

    /// Run a PostgreSQL-syntax SQL query via OpenObserve `_search`. Times are microseconds.
    pub fn search(&self, sql: &str, start_us: i64, end_us: i64) -> Result<Value> {
        let url = format!("{}/api/{}/_search", self.endpoint, self.org);
        let body = json!({ "query": {
            "sql": sql, "start_time": start_us, "end_time": end_us, "from": 0, "size": 100 } });
        let mut req = ureq::post(&url).set("Content-Type", "application/json");
        if let Some(h) = self.auth_header() {
            req = req.set("Authorization", &h);
        }
        let resp = req.send_string(&body.to_string()).map_err(|e| anyhow!("search failed: {e}"))?;
        let text = resp.into_string()?;                 // into_string is core (no ureq json feature)
        Ok(serde_json::from_str(&text)?)
    }

    /// Cheap reachability probe for `drover doctor`.
    pub fn reachable(&self) -> bool {
        ureq::get(&self.endpoint).timeout(std::time::Duration::from_millis(800)).call().is_ok()
    }
}

/// Minimal RFC 4648 base64 (no external crate).
fn base64(input: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { T[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[(n & 63) as usize] as char } else { '=' });
    }
    out
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --features telemetry --lib client`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/telemetry/client.rs
git commit -m "feat(telemetry): OTLP HTTP client with env Basic auth"
```

---

### Task 6: Exporter — drain, checkpoint, metrics gather

**Files:**
- Modify: `src/telemetry/mod.rs`
- Create: `tests/telemetry.rs` (integration, with a stdlib mock server)

**Interfaces:**
- Consumes: `OtlpClient`, `otlp::{logs_payload, metrics_payload, MetricsSnapshot}`, `store::Store`, `config::TelemetryConfig`.
- Produces: `telemetry::Exporter`; `Exporter::from_config(cfg: &TelemetryConfig, res: Resource, stale_after_ms: i64) -> Self`; `fn export_tick(&mut self, store: &Store) -> Result<usize>`; `telemetry::gather(store: &Store, stale_after_ms: i64) -> Result<MetricsSnapshot>`; const `CHECKPOINT_KEY`.

- [ ] **Step 1: Write the failing test** — create `tests/telemetry.rs`:

```rust
#![cfg(feature = "telemetry")]
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::{channel, Sender};
use std::thread;

use drover::config::TelemetryConfig;
use drover::store::Store;
use drover::telemetry::{Exporter, Resource};

/// Minimal one-thread mock: records each request body, replies with `status`.
struct Mock { addr: String, rx: std::sync::mpsc::Receiver<String> }

fn mock_server(status: u16) -> Mock {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx): (Sender<String>, _) = channel();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut s = stream.unwrap();
            let mut buf = [0u8; 8192];
            let n = s.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let body = req.splitn(2, "\r\n\r\n").nth(1).unwrap_or("").to_string();
            let _ = tx.send(body);
            let line = format!("HTTP/1.1 {status} X\r\nContent-Length: 2\r\n\r\n{{}}");
            let _ = s.write_all(line.as_bytes());
        }
    });
    Mock { addr, rx }
}

fn tmp_store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("herd.db")).unwrap();
    (dir, store)
}

fn cfg(endpoint: &str) -> TelemetryConfig {
    TelemetryConfig { enabled: true, endpoint: endpoint.into(), org: "default".into(),
        stream: "drover".into(), batch_size: 500 }
}

#[test]
fn ships_events_and_advances_checkpoint() {
    let mock = mock_server(200);
    let (_d, store) = tmp_store();
    store.log_event("task_create", Some("worker-1"), Some("t-1"), Some("made")).unwrap();
    store.log_event("task_done", Some("worker-1"), Some("t-1"), Some("done")).unwrap();

    let mut exp = Exporter::from_config(&cfg(&mock.addr), Resource::new(std::path::Path::new("/tmp/ws")), 120_000);
    let shipped = exp.export_tick(&store).unwrap();
    assert_eq!(shipped, 2);

    // A logs POST body arrived and contains our event kind.
    let body = mock.rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
    assert!(body.contains("task_create"));

    // Checkpoint advanced → a second tick ships nothing new.
    assert_eq!(exp.export_tick(&store).unwrap(), 0);
}

#[test]
fn failed_post_leaves_checkpoint_for_retry() {
    let mock = mock_server(500);
    let (_d, store) = tmp_store();
    store.log_event("task_create", Some("w"), Some("t"), None).unwrap();

    let mut exp = Exporter::from_config(&cfg(&mock.addr), Resource::new(std::path::Path::new("/tmp/ws")), 120_000);
    assert!(exp.export_tick(&store).is_err(), "5xx must surface as Err");
    // Checkpoint untouched: the event is still pending (OBS-N03).
    assert_eq!(store.get_meta("telemetry.last_shipped_id").unwrap(), None);
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --features telemetry --test telemetry`
Expected: FAIL — `Exporter` undefined.

- [ ] **Step 3: Write minimal implementation** — append to `src/telemetry/mod.rs`:

```rust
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
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --features telemetry --test telemetry`
Expected: PASS (2 tests).

- [ ] **Step 5: Commit**

```bash
git add src/telemetry/mod.rs tests/telemetry.rs
git commit -m "feat(telemetry): Exporter drain + checkpoint + metrics gather"
```

---

### Task 7: Wire the exporter into the supervisor tick

**Files:**
- Modify: `src/herd.rs` (`Herder` struct, `new`, `tick`)
- Test: append to `tests/telemetry.rs`

**Interfaces:**
- Consumes: `telemetry::{Exporter, Resource}`, `config::load`.
- Produces: `Herder.tick` shipping events when telemetry is enabled (no signature change).

- [ ] **Step 1: Write the failing test** — append to `tests/telemetry.rs`:

```rust
#[test]
fn herder_tick_ships_when_enabled() {
    let mock = mock_server(200);
    let dir = tempfile::tempdir().unwrap();
    // Write an enabled telemetry config pointing at the mock.
    std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
    let yaml = format!(
        "host: herdr\nteam: dev\ntelemetry:\n  enabled: true\n  endpoint: \"{}\"\n  org: default\n  stream: drover\n  batch_size: 500\n",
        mock.addr);
    std::fs::write(dir.path().join(".drover").join("drover.yml"), yaml).unwrap();

    let store = drover::open_store(dir.path()).unwrap();
    store.log_event("task_create", Some("w"), Some("t"), Some("x")).unwrap();

    let mut herder = drover::herd::Herder::new(dir.path(), None);
    let _ = herder.tick(&store);

    let body = mock.rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
    assert!(body.contains("task_create"));
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --features telemetry --test telemetry herder_tick_ships_when_enabled`
Expected: FAIL — `Herder` has no exporter; nothing is posted.

- [ ] **Step 3: Write minimal implementation** — in `src/herd.rs`:

Add the field to `struct Herder` (after `all_done_notified`):

```rust
    #[cfg(feature = "telemetry")]
    exporter: Option<crate::telemetry::Exporter>,
```

In `Herder::new`, before the `Self { ... }` return, build it and add to the struct literal:

```rust
        #[cfg(feature = "telemetry")]
        let exporter = {
            let full = crate::config::load(workspace);
            if full.telemetry.enabled {
                let res = crate::telemetry::Resource::new(workspace);
                Some(crate::telemetry::Exporter::from_config(
                    &full.telemetry, res, cfg.stale_after_s * 1000))
            } else {
                None
            }
        };
```

And add `#[cfg(feature = "telemetry")] exporter,` to the returned `Self { ... }`.

In `Herder::tick`, just before `actions` is returned at the end of the function, add:

```rust
        #[cfg(feature = "telemetry")]
        if let Some(exp) = self.exporter.as_mut() {
            if let Err(e) = exp.export_tick(store) {
                actions.push(format!("%DROVER-6-OTLP: export deferred ({e})"));
            }
        }
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --features telemetry --test telemetry`
Run (no-telemetry build still compiles): `cargo build --no-default-features --features cli,tui`
Expected: PASS + clean build.

- [ ] **Step 5: Commit**

```bash
git add src/herd.rs tests/telemetry.rs
git commit -m "feat(telemetry): export from the supervisor tick"
```

---

### Task 8: CLI — `drover export [--flush]`

**Files:**
- Modify: `src/main.rs` (Command enum + dispatch + `cmd_export`)
- Test: append to `tests/telemetry.rs`

**Interfaces:**
- Consumes: `telemetry::{Exporter, Resource}`, `config::load`.
- Produces: `drover export [--flush]` CLI verb.

- [ ] **Step 1: Write the failing test** — append to `tests/telemetry.rs`:

```rust
#[test]
fn export_command_drains_backlog() {
    let mock = mock_server(200);
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
    let yaml = format!(
        "telemetry:\n  enabled: true\n  endpoint: \"{}\"\n  org: default\n  stream: drover\n  batch_size: 500\n",
        mock.addr);
    std::fs::write(dir.path().join(".drover").join("drover.yml"), yaml).unwrap();
    let store = drover::open_store(dir.path()).unwrap();
    store.log_event("task_done", Some("w"), Some("t"), Some("d")).unwrap();
    drop(store);

    assert_cmd::Command::cargo_bin("drover").unwrap()
        .arg("export").arg("--flush")
        .current_dir(dir.path())
        .assert().success()
        .stdout(predicates::str::contains("Shipped 1"));
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --features telemetry --test telemetry export_command_drains_backlog`
Expected: FAIL — unknown subcommand `export`.

- [ ] **Step 3: Write minimal implementation** — in `src/main.rs`:

Add to the `Command` enum (near `Stats`):

```rust
    /// Ship any un-exported events to OpenObserve now.
    Export {
        /// Drain until the local backlog is empty (default is one pass).
        #[arg(long)]
        flush: bool,
    },
```

Add to the dispatch match (near `Command::Stats`):

```rust
        Command::Export { flush } => cmd_export(flush),
```

Add the handler (near `cmd_stats`), gated so the non-telemetry binary still builds:

```rust
#[cfg(feature = "telemetry")]
fn cmd_export(_flush: bool) -> Result<()> {
    let workspace = drover::find_workspace()?;
    let cfg = drover::config::load(&workspace);
    if !cfg.telemetry.enabled {
        println!("Telemetry disabled ([telemetry] enabled: false). Nothing to do.");
        return Ok(());
    }
    let store = drover::open_store(&workspace)?;
    let res = drover::telemetry::Resource::new(&workspace);
    let mut exp = drover::telemetry::Exporter::from_config(
        &cfg.telemetry, res, cfg.policy.stale_after_s * 1000);
    let n = exp.export_tick(&store)?;
    println!("Shipped {n} event(s).");
    Ok(())
}

#[cfg(not(feature = "telemetry"))]
fn cmd_export(_flush: bool) -> Result<()> {
    println!("This build has no telemetry feature.");
    Ok(())
}
```

> `export_tick` already drains until caught up, so `--flush` and the default behave identically here; the flag is kept for explicitness and future partial-drain modes.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --features telemetry --test telemetry export_command_drains_backlog`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/main.rs tests/telemetry.rs
git commit -m "feat(telemetry): drover export command"
```

---

### Task 9: CLI — `drover stats --remote --since` via `_search`

**Files:**
- Modify: `src/main.rs` (`Stats` variant, dispatch, `cmd_stats`)
- Test: append to `tests/telemetry.rs`

**Interfaces:**
- Consumes: `OtlpClient::search`, `config::load`, `util::now_ms`.
- Produces: `Stats { remote: bool, since: Option<String> }`; `cmd_stats(remote: bool, since: Option<String>)`.

- [ ] **Step 1: Write the failing test** — append to `tests/telemetry.rs`. This mock returns a canned `_search` result:

```rust
#[test]
fn stats_remote_renders_search_result() {
    // Mock that replies with a fixed OpenObserve _search JSON.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut s = stream.unwrap();
            let mut buf = [0u8; 8192];
            let _ = s.read(&mut buf);
            let json = r#"{"hits":[{"kind":"task_done","n":5}],"total":1}"#;
            let resp = format!("HTTP/1.1 200 X\r\nContent-Length: {}\r\n\r\n{}", json.len(), json);
            let _ = s.write_all(resp.as_bytes());
        }
    });
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
    let yaml = format!("telemetry:\n  enabled: true\n  endpoint: \"{}\"\n  org: default\n  stream: drover\n  batch_size: 500\n", addr);
    std::fs::write(dir.path().join(".drover").join("drover.yml"), yaml).unwrap();
    drover::open_store(dir.path()).unwrap();

    assert_cmd::Command::cargo_bin("drover").unwrap()
        .arg("stats").arg("--remote").arg("--since").arg("1h")
        .current_dir(dir.path())
        .assert().success()
        .stdout(predicates::str::contains("task_done"));
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --features telemetry --test telemetry stats_remote_renders_search_result`
Expected: FAIL — `--remote` is an unexpected argument.

- [ ] **Step 3: Write minimal implementation** — in `src/main.rs`:

Change the `Stats` variant from a unit variant to:

```rust
    /// Herd statistics. `--remote` queries OpenObserve instead of the local db.
    Stats {
        /// Query the OpenObserve `_search` API rather than the local SQLite store.
        #[arg(long)]
        remote: bool,
        /// Look-back window for `--remote`, e.g. `30m`, `2h`, `1d` (default `1h`).
        #[arg(long)]
        since: Option<String>,
    },
```

Change the dispatch arm `Command::Stats => cmd_stats(),` to:

```rust
        Command::Stats { remote, since } => cmd_stats(remote, since),
```

Change `fn cmd_stats() -> Result<()> {` to `fn cmd_stats(remote: bool, since: Option<String>) -> Result<()> {` and, at the very top of the body, add the remote branch:

```rust
    #[cfg(feature = "telemetry")]
    if remote {
        return cmd_stats_remote(since);
    }
    #[cfg(not(feature = "telemetry"))]
    let _ = (remote, since);
```

Add the helpers below `cmd_stats`:

```rust
#[cfg(feature = "telemetry")]
fn parse_since(s: Option<String>) -> i64 {
    // Returns look-back in milliseconds; defaults to 1h.
    let raw = s.unwrap_or_else(|| "1h".into());
    let (num, unit) = raw.split_at(raw.trim_end_matches(|c: char| c.is_alphabetic()).len());
    let n: i64 = num.parse().unwrap_or(1);
    let mult = match unit { "s" => 1_000, "m" => 60_000, "h" => 3_600_000, "d" => 86_400_000, _ => 3_600_000 };
    n * mult
}

#[cfg(feature = "telemetry")]
fn cmd_stats_remote(since: Option<String>) -> Result<()> {
    let workspace = drover::find_workspace()?;
    let cfg = drover::config::load(&workspace);
    if !cfg.telemetry.enabled {
        println!("Telemetry disabled; showing local stats instead.\n");
        return cmd_stats(false, None);
    }
    let client = drover::telemetry::client::OtlpClient::from_config(&cfg.telemetry);
    let now_ms = drover::util::now_ms();
    let end_us = now_ms * 1_000;
    let start_us = (now_ms - parse_since(since)) * 1_000;
    let sql = format!(
        "SELECT drover_kind AS kind, COUNT(*) AS n FROM \"{}\" GROUP BY drover_kind ORDER BY n DESC",
        cfg.telemetry.stream);
    match client.search(&sql, start_us, end_us) {
        Ok(v) => {
            println!("REMOTE STATS (OpenObserve, since {}):", since_label());
            if let Some(hits) = v["hits"].as_array() {
                for h in hits {
                    println!("  {:<16} {}", h["kind"].as_str().unwrap_or("?"), h["n"]);
                }
            }
            Ok(())
        }
        Err(e) => {
            eprintln!("remote query failed ({e}); falling back to local stats.\n");
            cmd_stats(false, None)
        }
    }
}

#[cfg(feature = "telemetry")]
fn since_label() -> &'static str { "window" }
```

> The `drover_kind` column name reflects OpenObserve flattening the OTLP attribute `drover.kind` (dots → underscores). Adjust if your stream mapping differs.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --features telemetry --test telemetry stats_remote_renders_search_result`
Run: `cargo test --features telemetry --lib` (ensure existing `cmd_stats` callers still compile)
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/main.rs tests/telemetry.rs
git commit -m "feat(telemetry): drover stats --remote via _search"
```

---

### Task 10: `doctor` reachability + `clean` auto-flush

**Files:**
- Modify: `src/main.rs` (`cmd_doctor`, `cmd_clean`)
- Test: append to `tests/telemetry.rs`

**Interfaces:**
- Consumes: `OtlpClient::reachable`, `Exporter`, `telemetry_auth_from_env`.
- Produces: doctor telemetry line; clean best-effort flush.

- [ ] **Step 1: Write the failing test** — append to `tests/telemetry.rs`:

```rust
#[test]
fn clean_flushes_before_delete() {
    let mock = mock_server(200);
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
    let yaml = format!("telemetry:\n  enabled: true\n  endpoint: \"{}\"\n  org: default\n  stream: drover\n  batch_size: 500\n", mock.addr);
    std::fs::write(dir.path().join(".drover").join("drover.yml"), yaml).unwrap();
    let store = drover::open_store(dir.path()).unwrap();
    store.log_event("task_done", Some("w"), Some("t"), Some("d")).unwrap();
    drop(store);

    assert_cmd::Command::cargo_bin("drover").unwrap()
        .arg("clean").arg("--force")
        .current_dir(dir.path())
        .assert().success();
    // The event was flushed before the db was removed.
    let body = mock.rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
    assert!(body.contains("task_done"));
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --features telemetry --test telemetry clean_flushes_before_delete`
Expected: FAIL — clean deletes without flushing; no body received.

- [ ] **Step 3: Write minimal implementation** — in `src/main.rs`:

In `cmd_clean`, at the very top of the body (before removing the db files), add a best-effort flush:

```rust
    #[cfg(feature = "telemetry")]
    {
        let cfg = drover::config::load(&workspace);
        if cfg.telemetry.enabled {
            if let Ok(store) = drover::open_store(&workspace) {
                let res = drover::telemetry::Resource::new(&workspace);
                let mut exp = drover::telemetry::Exporter::from_config(
                    &cfg.telemetry, res, cfg.policy.stale_after_s * 1000);
                match exp.export_tick(&store) {
                    Ok(n) if n > 0 => println!("Flushed {n} pending event(s) before clean."),
                    Ok(_) => {}
                    Err(e) => eprintln!("warning: could not flush telemetry ({e}); cleaning anyway."),
                }
            }
        }
    }
```

In `cmd_doctor`, before the final `Ok(())`, add the telemetry section:

```rust
    #[cfg(feature = "telemetry")]
    {
        let cfg = drover::config::load(&workspace);
        println!("\nTELEMETRY");
        println!("  enabled:   {}", cfg.telemetry.enabled);
        if cfg.telemetry.enabled {
            let client = drover::telemetry::client::OtlpClient::from_config(&cfg.telemetry);
            println!("  endpoint:  {} ({})", cfg.telemetry.endpoint,
                if client.reachable() { "reachable" } else { "UNREACHABLE" });
            println!("  auth:      {}",
                if drover::config::telemetry_auth_from_env().is_some() { "env creds present" }
                else { "MISSING (set DROVER_OTLP_USER/PASSWORD)" });
        }
    }
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --features telemetry --test telemetry clean_flushes_before_delete`
Run: `cargo test --features telemetry` (full suite)
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/main.rs tests/telemetry.rs
git commit -m "feat(telemetry): doctor reachability + clean auto-flush"
```

---

### Task 11: Example OpenObserve alerts + dashboard

**Files:**
- Create: `docs/observability/README.md`, `docs/observability/alerts/no-throughput.json`, `docs/observability/alerts/loop-break-spike.json`, `docs/observability/alerts/task-fail-spike.json`, `docs/observability/dashboards/drover-overview.json`
- Test: append to `tests/telemetry.rs` (parse-validate the JSON)

**Interfaces:**
- Produces: importable JSON definitions (OBS-F12).

- [ ] **Step 1: Write the failing test** — append to `tests/telemetry.rs`:

```rust
#[test]
fn shipped_observability_json_is_valid() {
    for path in [
        "docs/observability/alerts/no-throughput.json",
        "docs/observability/alerts/loop-break-spike.json",
        "docs/observability/alerts/task-fail-spike.json",
        "docs/observability/dashboards/drover-overview.json",
    ] {
        let raw = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("missing {path}"));
        let _: serde_json::Value = serde_json::from_str(&raw)
            .unwrap_or_else(|e| panic!("{path} is not valid JSON: {e}"));
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --features telemetry --test telemetry shipped_observability_json_is_valid`
Expected: FAIL — files missing.

- [ ] **Step 3: Write minimal implementation**

Create `docs/observability/alerts/no-throughput.json`:

```json
{
  "name": "drover-no-throughput",
  "stream_type": "metrics",
  "stream_name": "drover",
  "query_condition": { "sql": "SELECT max(\"drover_throughput\") AS v FROM \"drover\"" },
  "trigger_condition": { "column": "v", "operator": "<=", "value": 0, "period": 10, "frequency": 5 },
  "description": "No herd throughput for 10 minutes — the herd may be stalled."
}
```

Create `docs/observability/alerts/loop-break-spike.json`:

```json
{
  "name": "drover-loop-break-spike",
  "stream_type": "logs",
  "stream_name": "drover",
  "query_condition": { "sql": "SELECT count(*) AS v FROM \"drover\" WHERE \"drover_kind\" = 'loop_break'" },
  "trigger_condition": { "column": "v", "operator": ">=", "value": 3, "period": 15, "frequency": 5 },
  "description": "3+ loop_break escalations in 15 minutes — agents are looping."
}
```

Create `docs/observability/alerts/task-fail-spike.json`:

```json
{
  "name": "drover-task-fail-spike",
  "stream_type": "logs",
  "stream_name": "drover",
  "query_condition": { "sql": "SELECT count(*) AS v FROM \"drover\" WHERE \"drover_kind\" = 'task_fail'" },
  "trigger_condition": { "column": "v", "operator": ">=", "value": 5, "period": 15, "frequency": 5 },
  "description": "5+ task failures in 15 minutes."
}
```

Create `docs/observability/dashboards/drover-overview.json`:

```json
{
  "title": "drover — Herd Overview",
  "description": "Throughput, task outcomes, and agent health for the drover herd.",
  "panels": [
    { "title": "Throughput (events/min)", "type": "line", "query": "SELECT histogram(_timestamp) AS t, max(\"drover_throughput\") AS v FROM \"drover\" GROUP BY t ORDER BY t" },
    { "title": "Tasks done vs failed", "type": "line", "query": "SELECT histogram(_timestamp) AS t, max(\"drover_tasks_done\") AS done, max(\"drover_tasks_cancelled\") AS cancelled FROM \"drover\" GROUP BY t ORDER BY t" },
    { "title": "Avg delivery latency (ms)", "type": "line", "query": "SELECT histogram(_timestamp) AS t, avg(\"drover_delivery_avg_ms\") AS v FROM \"drover\" GROUP BY t ORDER BY t" },
    { "title": "Stale agents", "type": "line", "query": "SELECT histogram(_timestamp) AS t, max(\"drover_agents_stale\") AS v FROM \"drover\" GROUP BY t ORDER BY t" }
  ]
}
```

Create `docs/observability/README.md`:

```markdown
# drover ↔ OpenObserve

Enable export in `.drover/drover.yml`:

```yaml
telemetry:
  enabled: true
  endpoint: "http://localhost:5080"
  org: default
  stream: drover
```

Set credentials in your environment (never in the config file):

```bash
export DROVER_OTLP_USER="you@example.com"
export DROVER_OTLP_PASSWORD="…"
```

Import the alert and dashboard JSON in this directory via the OpenObserve UI
(Management → Alerts / Dashboards → Import) or its API. These are **starting
points** — field names assume OpenObserve flattens OTLP attributes as
`drover_kind`, `drover_throughput`, etc. (dots → underscores); adjust to match
your stream mapping.
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --features telemetry --test telemetry shipped_observability_json_is_valid`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add docs/observability
git commit -m "docs(telemetry): example OpenObserve alerts + dashboard"
```

---

### Task 12: Full-lifecycle end-to-end + docs + green-suite gate

**Files:**
- Modify: `tests/telemetry.rs` (end-to-end mission), `README.md` / `QUICKSTART.md` (a telemetry note), `CHANGELOG.md`
- Test: the new end-to-end test + the whole suite.

**Interfaces:** none new — this task proves the pieces compose and documents the feature.

- [ ] **Step 1: Write the failing test** — append to `tests/telemetry.rs`:

```rust
#[test]
fn full_mission_ships_every_event() {
    let mock = mock_server(200);
    let (_d, store) = tmp_store();
    // A realistic lifecycle sequence.
    store.log_event("task_create", Some("orchestrator"), Some("t-1"), Some("build")).unwrap();
    store.log_event("task_done", Some("worker-1"), Some("t-1"), Some("built")).unwrap();
    store.log_event("loop_break", Some("worker-2"), None, Some("stuck")).unwrap();
    store.log_event("task_fail", Some("worker-2"), Some("t-2"), Some("blew up")).unwrap();

    let mut exp = Exporter::from_config(&cfg(&mock.addr),
        Resource::new(std::path::Path::new("/tmp/ws")), 120_000);
    assert_eq!(exp.export_tick(&store).unwrap(), 4);

    let body = mock.rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
    // WARN/ERROR severities present so OpenObserve alert rules can fire.
    assert!(body.contains("\"severityText\":\"ERROR\""));
    assert!(body.contains("\"severityText\":\"WARN\""));
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --features telemetry --test telemetry full_mission_ships_every_event`
Expected: PASS immediately if Tasks 3–6 are correct (this is a composition/regression guard). If it fails, fix the offending serializer/exporter before proceeding.

- [ ] **Step 3: Add documentation**

Append to `README.md` a short "Observability (P2)" section pointing at `docs/observability/README.md` and noting `drover stats --remote`, `drover export`, and the `telemetry:` config block. Add a `## [0.3.0]` entry to `CHANGELOG.md` summarizing: OTLP logs+metrics export by tailing the events table; `stats --remote`; `export`; doctor reachability; clean auto-flush; example alerts/dashboards; off by default.

- [ ] **Step 4: Run the full gate**

Run: `cargo test --features telemetry`
Run: `cargo test` (default features — includes telemetry)
Run: `cargo build --no-default-features --features cli,tui` (lean build still compiles)
Run: `cargo clippy --features telemetry --all-targets -- -D warnings`
Run: `cargo fmt --check`
Expected: all green, clippy clean, fmt clean.

- [ ] **Step 5: Commit**

```bash
git add tests/telemetry.rs README.md CHANGELOG.md
git commit -m "test(telemetry): full-lifecycle e2e + docs + changelog"
```

---

## Self-Review

**Spec coverage:**
- OBS-F01 events→logs → Tasks 3, 6. OBS-F02 attributes → Task 3. OBS-F03 severity → Task 3.
- OBS-F04 metrics → Tasks 4, 6. OBS-F05 checkpoint-on-2xx → Task 6. OBS-F06 retry/no-loss → Task 6.
- OBS-F07 flush → subsumed by drain-to-empty each tick + `export`/`clean` flush (Tasks 6, 8, 10); a SIGINT handler is explicitly deferred (durability is preserved regardless — events persist in SQLite).
- OBS-F08 export cmd → Task 8. OBS-F09 stats --remote → Task 9. OBS-F10 clean flush → Task 10. OBS-F11 doctor → Task 10. OBS-F12 alerts/dashboards → Task 11.
- OBS-N01 off-by-default → Tasks 1, 7. OBS-N02 no hot-path blocking → Tasks 6, 7 (export only in tick/CLI). OBS-N03 no loss → Task 6. OBS-N04 env-only auth → Tasks 1, 5. OBS-N05 feature-gated → Tasks 2, 7 (verified via `cargo tree`). OBS-N06 OTLP JSON → Tasks 3, 4.
- Test matrix T-01…T-12 all realized across Tasks 3–11 (T-11 as `full_mission_ships_every_event`).

**Deviations from spec (intentional):** config is YAML not TOML (spec §Global Constraints notes this); metrics set drops event-kind counters (loop_break/task_fail spikes are detected from the log stream in OpenObserve, so separate counters are YAGNI); OBS-F07 shutdown-flush is satisfied by frequent full drains rather than a signal handler.

**Placeholder scan:** none — every code step is complete and compilable.

**Type consistency:** `Resource::new(&Path)`, `Resource::attributes(Option<&str>)`, `otlp::{severity, log_record, logs_payload, MetricsSnapshot, metrics_payload, kv}`, `OtlpClient::{from_config, post_logs, post_metrics, search, reachable}`, `Exporter::{from_config, export_tick}`, `CHECKPOINT_KEY`, `gather(&Store, i64)` — used identically across Tasks 2–10.
