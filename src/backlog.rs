//! `.drover/backlog.yml` — the persistent, ordered work queue (D1).
//!
//! The backlog is a FILE, never a table in `herd.db`: `drover clean` deletes
//! the database outright, and work is supposed to outlive a mission. This
//! module owns the model, the lockfile, atomic IO, and the pure ordering /
//! status transitions. It knows nothing about `Store` or `Herder`.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// The backlog file, always at `<workspace>/.drover/backlog.yml`.
pub const BACKLOG_FILE: &str = "backlog.yml";

/// A lockfile older than this is assumed to belong to a crashed writer and is
/// broken (D9). Long enough that no honest `load → mutate → save` sequence
/// hits it, short enough that a crash does not wedge the herd.
pub const LOCK_STALE_MS: i64 = 60_000;

/// On-disk schema version of `backlog.yml`.
pub const SCHEMA_VERSION: u32 = 1;

/// Where an item sits in its lifecycle. Order in the file is the queue order;
/// status is orthogonal to it, so `move` and `hold` compose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// Queued and eligible to start.
    Pending,
    /// Currently briefed to the orchestrator as the live goal.
    Active,
    /// Settled — carries `completed_at` and, usually, a `result`.
    Done,
    /// Parked. Agent-created items land here (D8); only `resume` promotes them.
    Held,
}

impl Status {
    /// The lowercase label used in YAML, CLI output and error messages.
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Pending => "pending",
            Status::Active => "active",
            Status::Done => "done",
            Status::Held => "held",
        }
    }
}

impl std::fmt::Display for Status {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One unit of work. `title` becomes the goal and `body` becomes the brief
/// (D2a) — never the other way round, because `goal` is a single-line display
/// field in the dash and the GUI objective bar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// `b-` + 6 base36 chars, unique within the file (BACK-N10).
    pub id: String,
    /// One line. Becomes `store.goal` when the item starts.
    pub title: String,
    /// The plan text at whatever rigor the operator brought. Briefed as detail.
    pub body: String,
    /// The existing goal mode: `plan` or `create`.
    pub mode: String,
    pub status: Status,
    /// Self-declared and unverified (D8a): an agent id, or `drover` for the operator.
    pub created_by: String,
    pub created_at: i64,
    /// The store's `meta["goal_set_at"]` at the moment this item set the goal —
    /// the item↔goal ownership link (D5a). Present only while `active`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_goal_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<i64>,
    /// The orchestrator's `goal done` summary, recorded on settle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
}

/// The whole file: a schema version plus the ordered items.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Backlog {
    pub version: u32,
    #[serde(default)]
    pub items: Vec<Item>,
}

/// Short, human-friendly backlog id: `b-` + 6 base36 chars (e.g. `b-7fk2xq`).
/// Mirrors [`crate::util::short_task_id`] with a `b-` prefix so an id is
/// instantly distinguishable from a task id in a shell command.
//
// KNOWN DUPLICATION (P4a Task 1, review round 2, deferred — not silent): this body is
// character-for-character `crate::util::short_task_id` apart from the prefix. The brief
// mandates the inlined body and scopes this task to `src/backlog.rs` + `src/lib.rs`, so
// `src/util.rs` cannot be touched here. The behaviour-preserving fix, pending controller
// adjudication, is `pub fn util::short_id(prefix: &str) -> String` with `short_task_id()`
// = `short_id("t-")` and `short_backlog_id()` = `crate::util::short_id("b-")`.
pub fn short_backlog_id() -> String {
    let uuid = uuid::Uuid::new_v4();
    let bytes = uuid.as_bytes();
    let mut n = u64::from_le_bytes(bytes[..8].try_into().unwrap());
    const ALPHABET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut out = String::with_capacity(8);
    out.push_str("b-");
    for _ in 0..6 {
        out.push(ALPHABET[(n % 36) as usize] as char);
        n /= 36;
    }
    out
}

// `#[allow(dead_code)]`: `parse`/`check_unique_ids` are module-private and,
// until Task 2 adds `load`/`save`, reachable only from `#[cfg(test)]`. Task 2
// deletes both attributes.
/// BACK-N10: ids are unique within a file. Checked on the way in (`parse`) AND
/// on the way out (`save`), so drover can never write a file its own loader
/// refuses.
#[allow(dead_code)]
fn check_unique_ids(items: &[Item], path: &Path, verb: &str) -> Result<()> {
    let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for item in items {
        if !seen.insert(item.id.as_str()) {
            bail!(
                "duplicate backlog id {} in {} — ids must be unique ({verb})",
                item.id,
                path.display()
            );
        }
    }
    Ok(())
}

/// Parse a backlog document. Blank content is an empty backlog; anything that
/// does not parse, that carries duplicate ids, or that was written by a newer
/// drover is an error naming `path` (BACK-N06 / BACK-N10). Never repairs,
/// never drops items silently.
#[allow(dead_code)]
fn parse(content: &str, path: &Path) -> Result<Backlog> {
    if content.trim().is_empty() {
        return Ok(Backlog {
            version: SCHEMA_VERSION,
            items: Vec::new(),
        });
    }
    let backlog: Backlog = serde_yaml::from_str(content)
        .with_context(|| format!("failed to parse backlog: {}", path.display()))?;
    if backlog.version > SCHEMA_VERSION {
        bail!(
            "{} is schema version {} but this drover understands {SCHEMA_VERSION} — upgrade drover",
            path.display(),
            backlog.version
        );
    }
    check_unique_ids(&backlog.items, path, "load")?;
    Ok(backlog)
}

#[cfg(test)]
mod backlog_tests {
    use super::*;

    /// A plain pending "plan" item attributed to the operator.
    fn item(id: &str, status: Status) -> Item {
        Item {
            id: id.to_string(),
            title: format!("title for {id}"),
            body: format!("body for {id}"),
            mode: "plan".to_string(),
            status,
            created_by: "drover".to_string(),
            created_at: 1_753_000_000_000,
            started_goal_at: None,
            completed_at: None,
            result: None,
        }
    }

    #[test]
    fn short_backlog_ids_are_short_and_unique() {
        let a = short_backlog_id();
        let b = short_backlog_id();
        assert_eq!(a.len(), 8, "id must be `b-` + 6 chars, got {a}");
        assert!(a.starts_with("b-"), "got {a}");
        assert!(
            a[2..]
                .chars()
                .all(|c| c.is_ascii_digit() || c.is_ascii_lowercase()),
            "base36 only, got {a}"
        );
        assert_ne!(a, b);
    }

    #[test]
    fn yaml_round_trip_carries_every_field() {
        let mut done = item("b-7fk2xq", Status::Done);
        done.completed_at = Some(1_753_003_600_000);
        done.result = Some("shipped it".to_string());
        let mut active = item("b-a91m4c", Status::Active);
        active.mode = "create".to_string();
        active.started_goal_at = Some(1_753_000_105_000);
        let mut held = item("b-x22p0d", Status::Held);
        held.created_by = "orchestrator-1".to_string();

        let backlog = Backlog {
            version: SCHEMA_VERSION,
            items: vec![done, active, held],
        };
        let yaml = serde_yaml::to_string(&backlog).unwrap();
        assert!(yaml.contains("status: done"), "lowercase statuses: {yaml}");
        assert!(yaml.contains("status: active"), "{yaml}");
        assert!(yaml.contains("status: held"), "{yaml}");
        assert!(yaml.contains("started_goal_at: 1753000105000"), "{yaml}");
        assert!(yaml.contains("created_by: orchestrator-1"), "{yaml}");

        let parsed = parse(&yaml, Path::new("backlog.yml")).unwrap();
        assert_eq!(parsed.version, SCHEMA_VERSION);
        assert_eq!(parsed.items, backlog.items);
    }

    #[test]
    fn absent_optional_fields_are_omitted_from_yaml() {
        let backlog = Backlog {
            version: SCHEMA_VERSION,
            items: vec![item("b-000001", Status::Pending)],
        };
        let yaml = serde_yaml::to_string(&backlog).unwrap();
        assert!(!yaml.contains("started_goal_at"), "{yaml}");
        assert!(!yaml.contains("completed_at"), "{yaml}");
        assert!(!yaml.contains("result"), "{yaml}");
        let parsed = parse(&yaml, Path::new("backlog.yml")).unwrap();
        assert_eq!(parsed.items[0].started_goal_at, None);
        assert_eq!(parsed.items[0].completed_at, None);
        assert_eq!(parsed.items[0].result, None);
        assert_eq!(parsed.items[0].status, Status::Pending);
    }

    #[test]
    fn duplicate_ids_are_a_load_error() {
        let yaml = "\
version: 1
items:
  - id: b-dupdup
    title: one
    body: first
    mode: plan
    status: pending
    created_by: drover
    created_at: 1
  - id: b-dupdup
    title: two
    body: second
    mode: plan
    status: pending
    created_by: drover
    created_at: 2
";
        let err = parse(yaml, Path::new("/ws/.drover/backlog.yml")).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("b-dupdup"), "must name the id, got: {msg}");
        assert!(
            msg.contains("/ws/.drover/backlog.yml"),
            "must name the file, got: {msg}"
        );
    }

    #[test]
    fn malformed_yaml_names_the_file_and_the_parse_location() {
        // A schema violation: the document is valid YAML, serde rejects it.
        let err = parse(
            "version: [1, 2]\nitems: []\n",
            Path::new("/ws/.drover/backlog.yml"),
        )
        .unwrap_err();
        let msg = format!("{err:#}");
        assert!(
            msg.contains("/ws/.drover/backlog.yml"),
            "must name the file, got: {msg}"
        );
        assert!(
            msg.contains("line 1"),
            "must name the parse location (BACK-N06), got: {msg}"
        );

        // A true YAML syntax error: an unterminated quoted scalar.
        let err = parse(
            "version: 1\nitems:\n  - id: \"unterminated\n",
            Path::new("/ws/.drover/backlog.yml"),
        )
        .unwrap_err();
        let msg = format!("{err:#}");
        assert!(
            msg.contains("/ws/.drover/backlog.yml"),
            "must name the file, got: {msg}"
        );
        assert!(
            msg.contains("line "),
            "must name the parse location (BACK-N06), got: {msg}"
        );
    }

    #[test]
    fn blank_content_is_an_empty_backlog() {
        let parsed = parse("   \n\n", Path::new("backlog.yml")).unwrap();
        assert_eq!(parsed.version, SCHEMA_VERSION);
        assert!(parsed.items.is_empty());
    }

    #[test]
    fn a_future_schema_version_is_refused() {
        let err = parse(
            "version: 99\nitems: []\n",
            Path::new("/ws/.drover/backlog.yml"),
        )
        .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("99"), "must name the file's version: {msg}");
        assert!(
            msg.contains("/ws/.drover/backlog.yml"),
            "must name the file, got: {msg}"
        );
    }

    #[test]
    fn status_labels_are_stable() {
        assert_eq!(Status::Pending.as_str(), "pending");
        assert_eq!(Status::Active.as_str(), "active");
        assert_eq!(Status::Done.as_str(), "done");
        assert_eq!(Status::Held.as_str(), "held");
        assert_eq!(format!("{}", Status::Held), "held");
    }
}
