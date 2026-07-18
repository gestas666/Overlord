//! OTLP/HTTP client: POST logs/metrics + query `_search`. Basic auth from env.
use crate::config::{telemetry_auth_from_env, TelemetryConfig};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};

/// Overall per-request timeout for OTLP POST/search calls, so an unresponsive
/// sink can never stall the supervisor tick that drives log/metric export.
const HTTP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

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
        self.auth
            .as_ref()
            .map(|(u, p)| format!("Basic {}", base64(format!("{u}:{p}").as_bytes())))
    }

    /// POST a JSON body; returns the HTTP status (Ok even for non-2xx so the
    /// caller decides), Err only on transport failure.
    fn post(&self, url: &str, payload: &Value) -> Result<u16> {
        let mut req = ureq::post(url)
            .timeout(HTTP_TIMEOUT)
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
        let mut req = ureq::post(&url)
            .timeout(HTTP_TIMEOUT)
            .set("Content-Type", "application/json");
        if let Some(h) = self.auth_header() {
            req = req.set("Authorization", &h);
        }
        let resp = req
            .send_string(&body.to_string())
            .map_err(|e| anyhow!("search failed: {e}"))?;
        let text = resp.into_string()?; // into_string is core (no ureq json feature)
        Ok(serde_json::from_str(&text)?)
    }

    /// Cheap reachability probe for `drover doctor`. A server that answers
    /// with ANY HTTP status (even non-2xx) counts as reachable; only a
    /// transport failure (connection refused, DNS, timeout) is unreachable.
    pub fn reachable(&self) -> bool {
        match ureq::get(&self.endpoint)
            .timeout(std::time::Duration::from_millis(800))
            .call()
        {
            Ok(_) => true,
            Err(ureq::Error::Status(_, _)) => true,
            Err(_) => false,
        }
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
        out.push(if chunk.len() > 1 {
            T[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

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
