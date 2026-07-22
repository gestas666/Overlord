use std::time::{SystemTime, UNIX_EPOCH};

/// Current wall-clock time in milliseconds since the Unix epoch.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// A short, human-friendly id: `prefix` + 6 base36 chars (e.g. `t-9fk2xq`).
/// Agents type these into shell commands, so brevity beats UUIDs. One generator
/// so every id space (task `t-`, backlog `b-`) shares the same alphabet, width
/// and collision resistance and cannot drift apart.
pub fn short_id(prefix: &str) -> String {
    let uuid = uuid::Uuid::new_v4();
    let bytes = uuid.as_bytes();
    let mut n = u64::from_le_bytes(bytes[..8].try_into().unwrap());
    const ALPHABET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut out = String::with_capacity(prefix.len() + 6);
    out.push_str(prefix);
    for _ in 0..6 {
        out.push(ALPHABET[(n % 36) as usize] as char);
        n /= 36;
    }
    out
}

/// Short, human-friendly task id: `t-` + 6 base36 chars (e.g. `t-9fk2xq`).
pub fn short_task_id() -> String {
    short_id("t-")
}

/// Render a millisecond timestamp as local HH:MM:SS.
pub fn fmt_clock(ts_ms: i64) -> String {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_millis_opt(ts_ms)
        .single()
        .map(|dt| dt.format("%H:%M:%S").to_string())
        .unwrap_or_else(|| "--:--:--".into())
}

/// Render a millisecond timestamp as RFC3339 (UTC, second precision).
pub fn fmt_rfc3339(ts_ms: i64) -> String {
    use chrono::TimeZone;
    chrono::Utc
        .timestamp_millis_opt(ts_ms)
        .single()
        .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .unwrap_or_else(|| ts_ms.to_string())
}

/// Compact "time ago" for dashboards: 3s, 4m, 2h, 5d.
pub fn fmt_ago(ts_ms: i64, now_ms: i64) -> String {
    let secs = ((now_ms - ts_ms).max(0)) / 1000;
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else if secs < 86_400 {
        format!("{}h", secs / 3600)
    } else {
        format!("{}d", secs / 86_400)
    }
}

/// Compact duration for celebrations and stats: "23m 41s", "1h 02m".
pub fn fmt_duration(ms: i64) -> String {
    let secs = (ms.max(0)) / 1000;
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m {:02}s", secs / 60, secs % 60)
    } else {
        format!("{}h {:02}m", secs / 3600, (secs % 3600) / 60)
    }
}

/// Parse `--since` values: unix seconds, unix millis, or RFC3339. Returns ms.
pub fn parse_since_ms(value: &str) -> anyhow::Result<i64> {
    if let Ok(n) = value.parse::<i64>() {
        // Heuristic: values before year 2286 in seconds are < 1e10.
        return Ok(if n < 10_000_000_000 { n * 1000 } else { n });
    }
    let dt = chrono::DateTime::parse_from_rfc3339(value).map_err(|_| {
        anyhow::anyhow!("invalid --since value: {value} (want unix time or RFC3339)")
    })?;
    Ok(dt.timestamp_millis())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_ids_are_short_and_unique() {
        let a = short_task_id();
        let b = short_task_id();
        assert_eq!(a.len(), 8);
        assert!(a.starts_with("t-"));
        assert_ne!(a, b);
    }

    #[test]
    fn ago_formats() {
        assert_eq!(fmt_ago(0, 5_000), "5s");
        assert_eq!(fmt_ago(0, 120_000), "2m");
        assert_eq!(fmt_ago(0, 7_200_000), "2h");
    }

    #[test]
    fn since_parses_seconds_and_millis() {
        assert_eq!(parse_since_ms("100").unwrap(), 100_000);
        assert_eq!(parse_since_ms("1700000000000").unwrap(), 1_700_000_000_000);
    }
}
