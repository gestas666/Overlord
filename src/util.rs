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

/// Parse a spend-ceiling duration — `45m`, `2h`, `90s`, `1h30m`, or bare
/// seconds — into whole seconds. `0` (in any unit) means "no ceiling".
///
/// Deliberately strict: an unparseable OR absurd ceiling is REFUSED, never
/// silently treated as "no ceiling". This value's whole job is to bound what a
/// herd may spend while nobody is watching, so the failure mode of a typo must
/// be a refusal at the command line — where a human is still present to read it
/// — and not an unbounded run that reports itself as protected. E2E-01 agreed a
/// 45-minute ceiling and ran ~5 hours because nothing enforced the number;
/// a ceiling that quietly parses to "none" is that same outcome with a
/// reassuring flag in the scrollback.
///
/// ⚠ The bound applies to the BARE-SECONDS path too, and that is not
/// decoration: `"9999999999999999"` parses as a `u64` perfectly happily, so an
/// earlier version of this function returned it before any checked arithmetic
/// ran — and the doc above still claimed overflow was refused. The unit tests
/// missed it because every case they tried carried a unit and so took the
/// checked path. Both paths now end at [`MAX_CEILING_SECS`].
pub fn parse_duration_secs(text: &str) -> anyhow::Result<u64> {
    let raw = text.trim();
    if raw.is_empty() {
        anyhow::bail!("empty duration (want e.g. 45m, 2h, 90s)");
    }
    if let Ok(n) = raw.parse::<u64>() {
        return bounded(raw, n); // bare number = seconds
    }
    let mut total: u64 = 0;
    let mut digits = String::new();
    let mut saw_unit = false;
    for ch in raw.chars() {
        if ch.is_ascii_digit() {
            digits.push(ch);
            continue;
        }
        let mult = match ch.to_ascii_lowercase() {
            's' => 1,
            'm' => 60,
            'h' => 3600,
            'd' => 86_400,
            _ => anyhow::bail!("invalid duration {raw:?} (want e.g. 45m, 2h, 90s)"),
        };
        if digits.is_empty() {
            anyhow::bail!("invalid duration {raw:?}: unit with no number");
        }
        let n: u64 = digits
            .parse()
            .map_err(|_| anyhow::anyhow!("duration {raw:?} is too large"))?;
        // Overflow is refused, never saturated. A saturating ceiling would turn
        // a fat-fingered number into `u64::MAX` seconds — an unbounded run
        // wearing a flag that says it is bounded, which is the one outcome this
        // parser exists to make impossible.
        let scaled = n
            .checked_mul(mult)
            .ok_or_else(|| anyhow::anyhow!("duration {raw:?} is too large"))?;
        total = total
            .checked_add(scaled)
            .ok_or_else(|| anyhow::anyhow!("duration {raw:?} is too large"))?;
        digits.clear();
        saw_unit = true;
    }
    if !digits.is_empty() {
        anyhow::bail!("invalid duration {raw:?}: trailing number with no unit");
    }
    if !saw_unit {
        anyhow::bail!("invalid duration {raw:?} (want e.g. 45m, 2h, 90s)");
    }
    bounded(raw, total)
}

/// The longest ceiling that is a ceiling rather than a typo.
///
/// A herd run is a working session. 365 days is not a spend limit anyone means
/// to set, and every value above it is someone's stray keypress — which is
/// exactly the input that must not quietly become "effectively unbounded".
/// It also keeps the seconds→milliseconds conversion in `herd.rs:up` far
/// inside `i64`, so the ceiling can always be represented as a deadline.
pub const MAX_CEILING_SECS: u64 = 365 * 24 * 60 * 60;

fn bounded(raw: &str, secs: u64) -> anyhow::Result<u64> {
    if secs > MAX_CEILING_SECS {
        anyhow::bail!(
            "duration {raw:?} is too large (max {MAX_CEILING_SECS}s ≈ 365d) — \
             a ceiling that big is a typo, and a typo must not read as no ceiling"
        );
    }
    Ok(secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_parse_units_and_bare_seconds() {
        assert_eq!(parse_duration_secs("90").unwrap(), 90);
        assert_eq!(parse_duration_secs("90s").unwrap(), 90);
        assert_eq!(parse_duration_secs("45m").unwrap(), 2_700);
        assert_eq!(parse_duration_secs("2h").unwrap(), 7_200);
        assert_eq!(parse_duration_secs("1d").unwrap(), 86_400);
        assert_eq!(parse_duration_secs("1h30m").unwrap(), 5_400);
        assert_eq!(parse_duration_secs(" 45M ").unwrap(), 2_700);
        assert_eq!(parse_duration_secs("0").unwrap(), 0); // explicit "no ceiling"
    }

    /// A typo must REFUSE, not degrade to "no ceiling" — that would report a
    /// herd as bounded while leaving it unbounded, which is the failure this
    /// value exists to prevent.
    #[test]
    fn a_malformed_duration_is_refused_not_treated_as_unbounded() {
        for bad in ["", "  ", "45x", "m", "45m30", "abc", "-5m", "4 5m"] {
            assert!(
                parse_duration_secs(bad).is_err(),
                "{bad:?} must be refused, not parsed"
            );
        }
        // Overflow refuses too. Saturating here would hand back `u64::MAX`
        // seconds — an unbounded run reported as a bounded one.
        assert!(parse_duration_secs("99999999999999999999d").is_err());
        assert!(parse_duration_secs("18446744073709551615h").is_err());
        // ⚠ The BARE-SECONDS path, which is the one that actually regressed:
        // every case above carries a unit and so takes the checked branch, so
        // they all passed while `"9999999999999999"` sailed through `u64::parse`
        // and returned unbounded. Found by review, not by these tests.
        assert!(parse_duration_secs("9999999999999999").is_err());
        assert!(parse_duration_secs(&format!("{}", u64::MAX)).is_err());
        assert!(parse_duration_secs(&format!("{}", MAX_CEILING_SECS + 1)).is_err());
        // and the boundary itself still parses
        assert_eq!(
            parse_duration_secs(&format!("{MAX_CEILING_SECS}")).unwrap(),
            MAX_CEILING_SECS
        );
        assert_eq!(parse_duration_secs("365d").unwrap(), MAX_CEILING_SECS);
    }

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
