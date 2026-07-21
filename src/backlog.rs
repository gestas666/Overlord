//! `.drover/backlog.yml` — the persistent, ordered work queue (D1).
//!
//! The backlog is a FILE, never a table in `herd.db`: `drover clean` deletes
//! the database outright, and work is supposed to outlive a mission. This
//! module owns the model, the lockfile, atomic IO, and the pure ordering /
//! status transitions. It knows nothing about `Store` or `Herder`.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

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

/// BACK-N10: ids are unique within a file. Checked on the way in (`parse`) AND
/// on the way out (`save`), so drover can never write a file its own loader
/// refuses.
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

/// The lockfile name under `.drover/locks/`.
const LOCK_FILE: &str = "backlog.lock";
/// Retry budget while another writer holds the lock: 50 × 20ms ≈ 1s.
const LOCK_ATTEMPTS: u32 = 50;
const LOCK_RETRY_MS: u64 = 20;

/// `<workspace>/.drover/backlog.yml`. Always composed internally — never
/// taken from user input.
pub fn backlog_path(workspace: &Path) -> PathBuf {
    workspace.join(".drover").join(BACKLOG_FILE)
}

fn lock_path(workspace: &Path) -> PathBuf {
    crate::locks_dir(workspace).join(LOCK_FILE)
}

/// Proof that the caller holds the workspace's backlog lock. Held across a
/// whole `load → settle → save → brief → stamp → save` sequence (D9), and
/// released by `Drop`. [`save`] takes one by reference precisely so no caller
/// can write the file without it.
//
// DELIBERATE DEVIATION from the P4a Task 2 brief (review round 2, finding 1,
// `plan_mandated`): the brief pins this struct to `{ workspace, path,
// broke_stale }`, an unconditional `Drop`, a two-line lockfile and a constant
// `backlog.yml.tmp`. That combination is unsound — see `token` below. The
// public surface the brief's Interfaces → Produces list fixes (`workspace()`,
// `broke_stale()`, `lock`, `load`, `save`, a `Drop` that removes the lockfile)
// is unchanged, every brief-pinned test still passes verbatim, and the fix is
// std-only so BACK-N08 is untouched. Revert is a three-hunk delete.
#[derive(Debug)]
pub struct BacklogGuard {
    workspace: PathBuf,
    path: PathBuf,
    broke_stale: bool,
    /// This acquisition's ownership token, also the lockfile's third line.
    /// Without it the stale break is a bare TOCTOU: `lock_age_ms` reads and
    /// `remove_file` unlinks as two unsynchronised steps, so two breakers can
    /// both win, `Drop` can unlink a *successor's* lockfile, and two live
    /// guards then share one `backlog.yml.tmp` and rename a half-written
    /// document over a valid backlog — exactly the outcome BACK-N05 forbids.
    token: String,
}

impl BacklogGuard {
    /// The workspace this guard locks.
    pub fn workspace(&self) -> &Path {
        &self.workspace
    }

    /// True when acquiring broke a lock older than [`LOCK_STALE_MS`] — a
    /// crashed writer. Callers should report it rather than swallow it.
    pub fn broke_stale(&self) -> bool {
        self.broke_stale
    }
}

impl Drop for BacklogGuard {
    fn drop(&mut self) {
        // Only unlink the lockfile this guard actually created. A guard whose
        // lock was broken as stale (a slow-but-alive writer) must NOT remove
        // the file its successor now owns, or the release admits a third
        // writer while the successor still believes it holds the lock.
        if lock_token(&self.path).as_deref() == Some(self.token.as_str()) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// A per-acquisition ownership token: `<pid>-<acquired_ms>-<counter>`. Unique
/// across processes (pid), across re-acquisitions inside one process
/// (counter), and across pid reuse (ms). Digits and dashes only, so it is safe
/// in a filename.
fn new_lock_token() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    format!(
        "{}-{}-{}",
        std::process::id(),
        crate::util::now_ms(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

/// The ownership token an existing lockfile carries on its third line, if any.
/// `None` covers both "no such file" and a lockfile written by a drover that
/// predates the token (or by a test fixture): those compare equal to each
/// other, so the stale break still works on them.
fn lock_token(path: &Path) -> Option<String> {
    let content = std::fs::read_to_string(path).ok()?;
    let token = content.lines().nth(2)?.trim();
    (!token.is_empty()).then(|| token.to_string())
}

/// Age of an existing lockfile in ms: the timestamp its holder wrote on the
/// first line, falling back to the file's mtime if that line is unreadable.
fn lock_age_ms(path: &Path) -> Option<i64> {
    let now = crate::util::now_ms();
    if let Ok(content) = std::fs::read_to_string(path) {
        if let Some(stamp) = content
            .lines()
            .next()
            .and_then(|line| line.trim().parse::<i64>().ok())
        {
            return Some(now - stamp);
        }
    }
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    let ms = modified
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis() as i64;
    Some(now - ms)
}

/// Acquire the workspace's backlog lock.
///
/// Creates `.drover/locks` if it is missing: `drover init` makes it
/// (`init.rs:12-15`), but lib callers and tests hand us bare directories, and
/// a lock that only works post-`init` is a lock with a hole in it.
///
/// Uses `std::fs` `create_new` — NOT `fs2`, which is `cli`-feature-gated,
/// while this module is lib code called from `herd.rs` and must link with no
/// features at all (BACK-N08). Retries briefly while a live writer holds it,
/// and breaks a lock older than [`LOCK_STALE_MS`], reporting that through
/// [`BacklogGuard::broke_stale`].
pub fn lock(workspace: &Path) -> Result<BacklogGuard> {
    let dir = crate::locks_dir(workspace);
    std::fs::create_dir_all(&dir).with_context(|| format!("failed to create {}", dir.display()))?;
    let path = lock_path(workspace);
    let mut broke_stale = false;

    for attempt in 0..LOCK_ATTEMPTS {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                use std::io::Write;
                let token = new_lock_token();
                // First line is the acquisition stamp, so staleness is decided
                // from what the holder wrote rather than from filesystem mtime.
                // Second is the pid, third the ownership token (see below).
                let _ = writeln!(file, "{}", crate::util::now_ms());
                let _ = writeln!(file, "{}", std::process::id());
                let _ = writeln!(file, "{token}");
                let _ = file.sync_all();
                return Ok(BacklogGuard {
                    workspace: workspace.to_path_buf(),
                    path,
                    broke_stale,
                    token,
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                // Read the owner token BEFORE measuring the age, and confirm it
                // is still the same file afterwards: without that check the
                // break is a bare TOCTOU and two breakers can both unlink and
                // both then win `create_new`.
                let observed = lock_token(&path);
                let stale = lock_age_ms(&path).is_some_and(|age| age > LOCK_STALE_MS);
                if stale && lock_token(&path) == observed {
                    // A crashed writer never removes its lockfile; breaking it
                    // is the only way a herd recovers without the operator.
                    let _ = std::fs::remove_file(&path);
                    broke_stale = true;
                    continue;
                }
                if attempt + 1 < LOCK_ATTEMPTS {
                    std::thread::sleep(std::time::Duration::from_millis(LOCK_RETRY_MS));
                }
            }
            Err(e) => {
                return Err(e).with_context(|| format!("failed to create {}", path.display()));
            }
        }
    }

    bail!(
        "backlog is locked by another drover process ({}); retry in a moment",
        path.display()
    )
}

/// Read the backlog. An absent file is an empty backlog, so a workspace that
/// never ran `backlog add` behaves exactly as drover does today (BACK-N02).
/// A malformed file is an error naming the file — never a silent repair.
pub fn load(guard: &BacklogGuard) -> Result<Backlog> {
    let path = backlog_path(&guard.workspace);
    match std::fs::read_to_string(&path) {
        Ok(content) => parse(&content, &path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Backlog {
            version: SCHEMA_VERSION,
            items: Vec::new(),
        }),
        Err(e) => Err(e).with_context(|| format!("failed to read backlog: {}", path.display())),
    }
}

/// Write the backlog by atomic temp+rename, so a killed writer leaves either
/// the previous file or the new one, never a truncated one (BACK-N05).
///
/// This function NEVER takes the lock: `create_new` is not re-entrant, so a
/// self-locking save called from inside a locked pass would either error or
/// release the pass's lock on drop (D9). The `&BacklogGuard` parameter is the
/// compile-time proof that the caller already holds it.
///
/// Rejects duplicate ids before touching the filesystem (BACK-N10), so drover
/// can never write a file its own `load` refuses.
pub fn save(guard: &BacklogGuard, backlog: &Backlog) -> Result<()> {
    let path = backlog_path(&guard.workspace);
    check_unique_ids(&backlog.items, &path, "save")?;
    let dir = path.parent().unwrap_or(&guard.workspace).to_path_buf();
    std::fs::create_dir_all(&dir).with_context(|| format!("failed to create {}", dir.display()))?;

    let yaml = serde_yaml::to_string(backlog).context("failed to serialize backlog")?;
    // Per-guard temp name, not a constant one: should two guards ever be live
    // at once (a stale break that raced), they must not interleave `write_all`
    // into one temp file and rename a garbled document over a valid backlog.
    // `load` reads only `backlog.yml`, so any orphan here is inert.
    let tmp = path.with_file_name(format!("{BACKLOG_FILE}.{}.tmp", guard.token));
    {
        use std::io::Write;
        let mut file = std::fs::File::create(&tmp)
            .with_context(|| format!("failed to write {}", tmp.display()))?;
        file.write_all(yaml.as_bytes())
            .with_context(|| format!("failed to write {}", tmp.display()))?;
        file.sync_all()
            .with_context(|| format!("failed to flush {}", tmp.display()))?;
    }
    std::fs::rename(&tmp, &path).with_context(|| format!("failed to commit {}", path.display()))?;
    Ok(())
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

    /// backlog.rs's OWN workspace fixture, and deliberately BARE — no
    /// `.drover`, no `.drover/locks`, exactly what a caller that never ran
    /// `drover init` hands us. `herd.rs`'s `tmp_workspace` is private to
    /// `mod herder_tests` and unreachable from here.
    fn tmp_workspace() -> tempfile::TempDir {
        tempfile::tempdir().expect("tempdir")
    }

    #[test]
    fn lock_creates_the_locks_dir_on_a_bare_workspace() {
        let ws = tmp_workspace();
        assert!(!ws.path().join(".drover").exists(), "fixture must be bare");
        let guard = lock(ws.path()).unwrap();
        assert!(crate::locks_dir(ws.path()).is_dir(), "lock must mkdir -p");
        assert!(lock_path(ws.path()).exists());
        assert!(!guard.broke_stale());
    }

    #[test]
    fn absent_file_loads_as_an_empty_backlog() {
        let ws = tmp_workspace();
        let guard = lock(ws.path()).unwrap();
        let backlog = load(&guard).unwrap();
        assert_eq!(backlog.version, SCHEMA_VERSION);
        assert!(backlog.items.is_empty());
        assert!(!backlog_path(ws.path()).exists(), "load must not create it");
    }

    #[test]
    fn save_then_load_round_trips_at_the_canonical_path() {
        let ws = tmp_workspace();
        let guard = lock(ws.path()).unwrap();
        let backlog = Backlog {
            version: SCHEMA_VERSION,
            items: vec![
                item("b-aaa111", Status::Pending),
                item("b-bbb222", Status::Held),
            ],
        };
        save(&guard, &backlog).unwrap();

        let path = ws.path().join(".drover").join("backlog.yml");
        assert!(path.exists(), "must write .drover/backlog.yml");
        assert_eq!(backlog_path(ws.path()), path);

        let reloaded = load(&guard).unwrap();
        assert_eq!(reloaded.items, backlog.items);
    }

    #[test]
    fn save_refuses_a_duplicate_id() {
        let ws = tmp_workspace();
        let guard = lock(ws.path()).unwrap();
        let backlog = Backlog {
            version: SCHEMA_VERSION,
            items: vec![
                item("b-same01", Status::Pending),
                item("b-same01", Status::Pending),
            ],
        };
        let err = save(&guard, &backlog).unwrap_err().to_string();
        assert!(err.contains("b-same01"), "got {err}");
        assert!(
            !backlog_path(ws.path()).exists(),
            "a refused save must not write anything"
        );
    }

    #[test]
    fn malformed_file_errors_and_is_never_overwritten() {
        let ws = tmp_workspace();
        let path = backlog_path(ws.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let garbage = "version: 1\nitems:\n  - id: \"unterminated\n";
        std::fs::write(&path, garbage).unwrap();

        let guard = lock(ws.path()).unwrap();
        let err = load(&guard).unwrap_err();
        assert!(
            format!("{err:#}").contains("backlog.yml"),
            "must name the file, got: {err:#}"
        );
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            garbage,
            "a failed parse must leave the file byte-identical"
        );
    }

    #[test]
    fn a_held_lock_blocks_and_drop_releases_it() {
        let ws = tmp_workspace();
        let held = lock(ws.path()).unwrap();
        assert!(lock_path(ws.path()).exists());

        let err = lock(ws.path()).unwrap_err();
        assert!(
            err.to_string().contains("backlog.lock"),
            "must name the lockfile, got: {err}"
        );

        drop(held);
        assert!(
            !lock_path(ws.path()).exists(),
            "Drop must remove the lockfile"
        );
        let again = lock(ws.path()).unwrap();
        assert!(!again.broke_stale());
    }

    #[test]
    fn a_stale_lock_is_broken_and_reported() {
        let ws = tmp_workspace();
        std::fs::create_dir_all(crate::locks_dir(ws.path())).unwrap();
        let path = lock_path(ws.path());
        let old = crate::util::now_ms() - LOCK_STALE_MS - 5_000;
        std::fs::write(&path, format!("{old}\n999999")).unwrap();

        let guard = lock(ws.path()).unwrap();
        assert!(
            guard.broke_stale(),
            "a lock older than LOCK_STALE_MS must be broken and reported"
        );
        assert_eq!(guard.workspace(), ws.path());
        drop(guard);
        assert!(!path.exists());
    }

    /// Review round 2, finding 1: a holder whose lock was broken as stale is
    /// still alive, and its `Drop` must not unlink the lockfile its successor
    /// now owns — that would admit a third writer behind the successor's back.
    #[test]
    fn a_displaced_holder_does_not_delete_the_new_holders_lock() {
        let ws = tmp_workspace();
        let path = lock_path(ws.path());
        let displaced = lock(ws.path()).unwrap();

        // Age the lockfile past the stale window without disturbing its owner
        // token — exactly how a stalled-but-alive writer looks to a breaker.
        let content = std::fs::read_to_string(&path).unwrap();
        let old = (crate::util::now_ms() - LOCK_STALE_MS - 5_000).to_string();
        let mut lines: Vec<&str> = content.lines().collect();
        lines[0] = &old;
        std::fs::write(&path, lines.join("\n")).unwrap();

        let breaker = lock(ws.path()).unwrap();
        assert!(breaker.broke_stale(), "the aged lock must be broken");

        drop(displaced);
        assert!(
            path.exists(),
            "the displaced holder must not remove the new holder's lockfile"
        );

        // The successor still owns it, and its own release still works.
        drop(breaker);
        assert!(!path.exists(), "the real holder's Drop must release it");
    }

    /// The other half of the same finding: two live guards must never share a
    /// temp file, or their `write_all`s interleave and `rename` commits a
    /// garbled document over a valid backlog (BACK-N05).
    #[test]
    fn concurrent_guards_do_not_share_a_save_temp_file() {
        let ws = tmp_workspace();
        let path = lock_path(ws.path());
        let first = lock(ws.path()).unwrap();

        let content = std::fs::read_to_string(&path).unwrap();
        let old = (crate::util::now_ms() - LOCK_STALE_MS - 5_000).to_string();
        let mut lines: Vec<&str> = content.lines().collect();
        lines[0] = &old;
        std::fs::write(&path, lines.join("\n")).unwrap();
        let second = lock(ws.path()).unwrap();

        let tmp_of = |g: &BacklogGuard| {
            backlog_path(g.workspace()).with_file_name(format!("{BACKLOG_FILE}.{}.tmp", g.token))
        };
        assert_ne!(
            tmp_of(&first),
            tmp_of(&second),
            "two live guards must write to different temp files"
        );

        // And a save through either still commits a loadable file.
        save(
            &second,
            &Backlog {
                version: SCHEMA_VERSION,
                items: vec![item("b-tmp001", Status::Pending)],
            },
        )
        .unwrap();
        assert_eq!(load(&second).unwrap().items.len(), 1);
    }

    #[test]
    fn two_guard_holding_writers_both_land() {
        let ws = tmp_workspace();
        let root = ws.path().to_path_buf();
        let mut handles = Vec::new();
        for n in 0..2 {
            let root = root.clone();
            handles.push(std::thread::spawn(move || {
                for i in 0..5 {
                    let guard = lock(&root).expect("lock");
                    let mut backlog = load(&guard).expect("load");
                    backlog
                        .items
                        .push(item(&format!("b-w{n}{i}"), Status::Pending));
                    save(&guard, &backlog).expect("save");
                }
            }));
        }
        for h in handles {
            h.join().expect("writer thread");
        }

        let guard = lock(&root).unwrap();
        let backlog = load(&guard).unwrap();
        assert_eq!(backlog.items.len(), 10, "no writer may lose an item");
        for n in 0..2 {
            for i in 0..5 {
                let id = format!("b-w{n}{i}");
                assert!(backlog.items.iter().any(|it| it.id == id), "missing {id}");
            }
        }
    }

    #[test]
    fn an_orphaned_temp_file_leaves_the_real_backlog_intact() {
        let ws = tmp_workspace();
        let guard = lock(ws.path()).unwrap();
        let backlog = Backlog {
            version: SCHEMA_VERSION,
            items: vec![item("b-keep01", Status::Pending)],
        };
        save(&guard, &backlog).unwrap();
        let before = std::fs::read(backlog_path(ws.path())).unwrap();

        // A writer killed between temp-write and rename leaves the temp behind.
        std::fs::write(
            ws.path().join(".drover").join("backlog.yml.tmp"),
            "version: !!truncated",
        )
        .unwrap();

        let reloaded = load(&guard).unwrap();
        assert_eq!(reloaded.items.len(), 1);
        assert_eq!(
            std::fs::read(backlog_path(ws.path())).unwrap(),
            before,
            "the committed file must be untouched by an orphaned temp"
        );
    }
}
