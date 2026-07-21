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
///
/// # What the lock does and does not guarantee
///
/// The lockfile is advisory and best-effort: `create_new` makes *acquisition*
/// atomic, and breaking a stale lock cannot be made atomic with `std::fs`
/// alone. What is guaranteed is that **at most one writer's bytes ever reach
/// `backlog.yml`** — [`save`] revalidates ownership immediately before the
/// rename and refuses loudly if this guard's lock was broken while the pass was
/// in flight. A displaced writer loses its work and is told so; it never
/// silently overwrites a successor's.
//
// DELIBERATE DEVIATION from the P4a Task 2 brief (review round 2, finding 1,
// `plan_mandated`): the brief pins this struct to `{ workspace, path,
// broke_stale }`, an unconditional `Drop`, a two-line lockfile and a constant
// `backlog.yml.tmp`. The public surface the brief's Interfaces → Produces list
// fixes (`workspace()`, `broke_stale()`, `lock`, `load`, `save`, a `Drop` that
// removes the lockfile) is unchanged, every brief-pinned test still passes
// verbatim, and the fix is std-only so BACK-N08 is untouched.
#[derive(Debug)]
pub struct BacklogGuard {
    workspace: PathBuf,
    path: PathBuf,
    broke_stale: bool,
    /// This acquisition's ownership token, also the lockfile's third line.
    ///
    /// It does NOT close the stale-break race — nothing std-only can, and an
    /// earlier version of this comment claimed otherwise. What it buys is
    /// *identity*: a guard can ask whether the lockfile on disk is still the
    /// one it created ([`BacklogGuard::owns_lock`]). That makes `Drop` refuse
    /// to unlink a successor's lockfile, and it makes [`save`] refuse to commit
    /// after being displaced — which is where the real guarantee lives.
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

    /// Whether the lockfile still carries THIS guard's token. Ownership is a
    /// live property of the file, not a fact the guard remembers: a guard that
    /// held the lock for longer than [`LOCK_STALE_MS`] can legitimately have
    /// been broken by a successor while it was still running. [`save`] checks
    /// this immediately before its rename, which is what makes "at most one
    /// writer's bytes ever reach `backlog.yml`" true.
    pub fn owns_lock(&self) -> bool {
        lock_token(&self.path).as_deref() == Some(self.token.as_str())
    }
}

impl Drop for BacklogGuard {
    fn drop(&mut self) {
        // Only unlink the lockfile this guard actually created. A guard whose
        // lock was broken as stale (a slow-but-alive writer) must NOT remove
        // the file its successor now owns, or the release admits a third
        // writer while the successor still believes it holds the lock.
        //
        // This is compare-then-delete, not an atomic compare-and-delete, so a
        // breaker slipping between the two syscalls can still make a releaser
        // unlink a successor's lockfile. That residual window is bounded rather
        // than closed: `save` revalidates ownership before its rename, so the
        // worst case is a spurious extra acquisition whose commit is refused —
        // never a silent lost update.
        if self.owns_lock() {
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
/// first line, falling back to the file's mtime if that line is unreadable —
/// or absurd.
///
/// A holder-written stamp is only trusted when it is not in the future. A
/// workspace restored from a backup, synced from a host whose clock runs
/// ahead, or written just before an NTP step-back carries a future stamp,
/// which yields a negative age that can never exceed [`LOCK_STALE_MS`] — the
/// lock would wedge the backlog until wall-clock caught up while every error
/// message claimed the condition was transient. mtime is monotonic with
/// respect to the local filesystem, so it is the safer authority there.
fn lock_age_ms(path: &Path) -> Option<i64> {
    let now = crate::util::now_ms();
    if let Ok(content) = std::fs::read_to_string(path) {
        if let Some(stamp) = content
            .lines()
            .next()
            .and_then(|line| line.trim().parse::<i64>().ok())
        {
            if now - stamp >= 0 {
                return Some(now - stamp);
            }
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
///
/// Acquisition is advisory and best-effort. `create_new` is atomic for
/// *creation*, but breaking a stale lock is inherently {observe, unlink,
/// recreate} — three syscalls that `std::fs` cannot fuse, and rename-based
/// breaking only moves the window rather than closing it. Two racing breakers
/// can therefore both create a lockfile; the confirmation read below makes at
/// most one of them return a guard *for that round*, and [`save`]'s ownership
/// revalidation is what makes the data safe regardless. This function does not
/// promise absolute mutual exclusion, and no comment here should say it does.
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
                // Second is the pid, third the ownership token.
                //
                // The write is fallible and its failure is fatal to the
                // acquisition: `Drop` releases only a lockfile that carries
                // this guard's token, so a body that never reached disk would
                // be released by nobody and would wedge the workspace for
                // LOCK_STALE_MS while reporting it as contention.
                let body = format!(
                    "{}\n{}\n{token}\n",
                    crate::util::now_ms(),
                    std::process::id()
                );
                if let Err(e) = file
                    .write_all(body.as_bytes())
                    .and_then(|()| file.sync_all())
                {
                    drop(file);
                    let _ = std::fs::remove_file(&path);
                    return Err(e).with_context(|| {
                        format!("failed to write backlog lock {}", path.display())
                    });
                }
                drop(file);

                // Confirm ownership before believing we hold anything. Breaking
                // a stale lock is {observe, unlink, recreate} and cannot be made
                // atomic with `std::fs`, so a concurrent breaker may have
                // unlinked this brand-new lockfile and created its own. A loser
                // must never return a guard.
                if lock_token(&path).as_deref() != Some(token.as_str()) {
                    if attempt + 1 < LOCK_ATTEMPTS {
                        std::thread::sleep(std::time::Duration::from_millis(LOCK_RETRY_MS));
                    }
                    continue;
                }

                return Ok(BacklogGuard {
                    workspace: workspace.to_path_buf(),
                    path,
                    broke_stale,
                    token,
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                // Read the owner token BEFORE measuring the age and confirm the
                // file did not change underneath: this narrows the break window,
                // it does not close it. The guarantee that survives a lost race
                // is enforced in `save`, not here.
                let observed = lock_token(&path);
                let stale = lock_age_ms(&path).is_some_and(|age| age > LOCK_STALE_MS);
                if stale && lock_token(&path) == observed {
                    // A crashed writer never removes its lockfile; breaking it
                    // is the only way a herd recovers without the operator.
                    // A break that CANNOT happen is a permanent, operator-fixable
                    // filesystem condition — never report it as contention.
                    if let Err(e) = std::fs::remove_file(&path) {
                        if e.kind() != std::io::ErrorKind::NotFound {
                            return Err(e).with_context(|| {
                                format!(
                                    "backlog lock {} is stale but could not be removed; \
                                     delete it by hand and retry",
                                    path.display()
                                )
                            });
                        }
                    }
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

    // Distinguish the two exhaustion cases: a lock that keeps being retaken
    // after we broke it is a different operator story from a live holder.
    if broke_stale {
        bail!(
            "a stale backlog lock was broken but {} was immediately retaken; retry in a moment",
            path.display()
        );
    }
    let held_by = std::fs::read_to_string(&path)
        .ok()
        .and_then(|c| c.lines().nth(1).map(|line| line.trim().to_string()))
        .filter(|pid| !pid.is_empty());
    match held_by {
        Some(pid) => bail!(
            "backlog is locked by another drover process (pid {pid}, {}); \
             if no drover is running, delete that file",
            path.display()
        ),
        None => bail!(
            "backlog is locked by another drover process ({}); retry in a moment",
            path.display()
        ),
    }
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

/// The temp file [`save`] writes before renaming it onto `backlog.yml`.
///
/// Per-guard, not a constant: should two guards ever be live at once (a stale
/// break that raced), they must not interleave `write_all` into one temp file
/// and rename a garbled document over a valid backlog. `load` reads only
/// `backlog.yml`, so an orphan here is inert.
///
/// This is THE definition of the path — tests call it too, so no test can
/// assert against its own re-implementation of the name.
fn save_tmp_path(guard: &BacklogGuard) -> PathBuf {
    backlog_path(&guard.workspace).with_file_name(format!("{BACKLOG_FILE}.{}.tmp", guard.token))
}

/// Remove `backlog.yml.*.tmp` siblings older than [`LOCK_STALE_MS`].
///
/// A per-guard temp name is never reused, so a writer killed between
/// `File::create` and the rename leaves an orphan that nothing would ever clean
/// — 200 crashed sessions leave 200 full copies of the backlog in `.drover/`,
/// invisible because the directory is gitignored. The age floor is what makes
/// this safe next to a concurrent writer: a temp younger than the stale window
/// may belong to a live `save`, and the caller's guard already proves the
/// common case is exclusive. Best-effort throughout — a sweep that fails must
/// never fail the write it precedes.
fn sweep_stale_temps(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let prefix = format!("{BACKLOG_FILE}.");
    let now = crate::util::now_ms();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !name.starts_with(&prefix) || !name.ends_with(".tmp") {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let age = meta
            .modified()
            .ok()
            .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| now - d.as_millis() as i64);
        if age.is_some_and(|age| age > LOCK_STALE_MS) {
            let _ = std::fs::remove_file(entry.path());
        }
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
///
/// Refuses to commit at all if this guard's lock was broken as stale while the
/// pass was in flight. That check, not the lockfile, is what makes **at most
/// one writer's bytes ever reach `backlog.yml`** true (BACK-N05): a displaced
/// writer loses its work and is told so, loudly and retryably, instead of
/// renaming a stale document over its successor's commit.
pub fn save(guard: &BacklogGuard, backlog: &Backlog) -> Result<()> {
    let path = backlog_path(&guard.workspace);
    check_unique_ids(&backlog.items, &path, "save")?;
    let dir = path.parent().unwrap_or(&guard.workspace).to_path_buf();
    std::fs::create_dir_all(&dir).with_context(|| format!("failed to create {}", dir.display()))?;
    sweep_stale_temps(&dir);

    let yaml = serde_yaml::to_string(backlog).context("failed to serialize backlog")?;
    let tmp = save_tmp_path(guard);
    {
        use std::io::Write;
        let mut file = std::fs::File::create(&tmp)
            .with_context(|| format!("failed to write {}", tmp.display()))?;
        if let Err(e) = file
            .write_all(yaml.as_bytes())
            .and_then(|()| file.sync_all())
        {
            drop(file);
            let _ = std::fs::remove_file(&tmp);
            return Err(e).with_context(|| format!("failed to write {}", tmp.display()));
        }
    }

    // THE load-bearing check. Everything above is private to this guard; the
    // rename is the only step that touches shared state, so ownership is
    // revalidated as late as possible. A guard whose lock was broken as stale
    // while this pass was in flight would otherwise rename a stale document
    // over everything its successor committed — a clean, silent, undetectable
    // lost update. Fail loudly instead; the caller can retry from a fresh load.
    if !guard.owns_lock() {
        let _ = std::fs::remove_file(&tmp);
        bail!(
            "the backlog lock {} was broken as stale while this pass was in flight; \
             nothing was written — retry",
            guard.path.display()
        );
    }

    if let Err(e) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("failed to commit {}", path.display()));
    }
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

        // Two samples cannot detect a collapsed id space: dropping the base
        // shift in the generator leaves every id six copies of one character —
        // 36 distinct ids ever — and `assert_ne!(a, b)` still passes 35 times
        // out of 36. Assert on a population, and on each position separately.
        let ids: std::collections::HashSet<String> =
            (0..1000).map(|_| short_backlog_id()).collect();
        assert_eq!(ids.len(), 1000, "1000 ids must all be distinct");
        for position in 0..6 {
            let seen: std::collections::HashSet<char> = ids
                .iter()
                .map(|id| id[2..].chars().nth(position).unwrap())
                .collect();
            assert!(
                seen.len() > 20,
                "position {position} carries almost no entropy: {} distinct chars in 1000 ids",
                seen.len()
            );
        }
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

        // Every remaining field's ON-DISK key name, pinned to a value only that
        // field carries. `assert_eq!(parsed.items, backlog.items)` below is a
        // serde-to-serde round trip, symmetric by construction, and therefore
        // blind to a renamed key or to two same-typed fields swapped — a
        // `title`/`body` swap would silently invert D2a in every hand-edited
        // backlog. These assertions are what catch that.
        assert!(yaml.contains("version: 1"), "{yaml}");
        assert!(yaml.contains("id: b-7fk2xq"), "{yaml}");
        assert!(yaml.contains("title: title for b-7fk2xq"), "{yaml}");
        assert!(yaml.contains("body: body for b-7fk2xq"), "{yaml}");
        assert!(yaml.contains("mode: plan"), "{yaml}");
        assert!(yaml.contains("mode: create"), "{yaml}");
        assert!(yaml.contains("created_at: 1753000000000"), "{yaml}");
        assert!(yaml.contains("completed_at: 1753003600000"), "{yaml}");
        assert!(yaml.contains("result: shipped it"), "{yaml}");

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
    ///
    /// This test observes what `save` DOES, never what the test thinks it does:
    /// the temp path comes from `save_tmp_path`, the one definition `save` also
    /// uses, and the constant name the brief originally pinned is booby-trapped
    /// with a directory so a regression to it cannot pass.
    #[test]
    fn concurrent_guards_do_not_share_a_save_temp_file() {
        let ws = tmp_workspace();
        let path = lock_path(ws.path());
        let first = lock(ws.path()).unwrap();
        let dir = backlog_path(ws.path()).parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&dir).unwrap();

        let content = std::fs::read_to_string(&path).unwrap();
        let old = (crate::util::now_ms() - LOCK_STALE_MS - 5_000).to_string();
        let mut lines: Vec<&str> = content.lines().collect();
        lines[0] = &old;
        std::fs::write(&path, lines.join("\n")).unwrap();
        let second = lock(ws.path()).unwrap();

        assert_ne!(
            save_tmp_path(&first),
            save_tmp_path(&second),
            "two live guards must write to different temp files"
        );

        // A live writer's temp, standing in for `first` mid-save. If `second`
        // wrote through it, its bytes would change.
        let firsts_temp = save_tmp_path(&first);
        std::fs::write(&firsts_temp, "first's in-flight bytes").unwrap();
        // A booby trap on the shared constant name the brief pinned: a
        // directory, which `File::create` can never open. A `save` that fell
        // back to `backlog.yml.tmp` fails here instead of passing quietly.
        let shared = dir.join(format!("{BACKLOG_FILE}.tmp"));
        std::fs::create_dir_all(&shared).unwrap();

        save(
            &second,
            &Backlog {
                version: SCHEMA_VERSION,
                items: vec![item("b-tmp001", Status::Pending)],
            },
        )
        .expect("save must not use the shared constant temp name");

        assert_eq!(load(&second).unwrap().items.len(), 1);
        assert_eq!(
            std::fs::read_to_string(&firsts_temp).unwrap(),
            "first's in-flight bytes",
            "one guard's save must not write through another guard's temp"
        );
        assert!(shared.is_dir(), "the shared constant name must go unused");
        assert!(
            !save_tmp_path(&second).exists(),
            "a committed save leaves no temp of its own behind"
        );
    }

    /// Back-date a path's mtime well past [`LOCK_STALE_MS`]. `std` cannot set
    /// mtimes and BACK-N08 forbids a new dependency (`filetime`), so this
    /// shells out to `touch`, which is why these tests are `cfg(unix)`.
    #[cfg(unix)]
    fn backdate(path: &Path) {
        let ok = std::process::Command::new("touch")
            .args(["-t", "202001010000"])
            .arg(path)
            .status()
            .expect("touch")
            .success();
        assert!(ok, "touch must back-date {}", path.display());
    }

    /// Decision item 3: a guard whose lock was broken as stale must NOT rename
    /// its temp over the successor's committed `backlog.yml`. It must fail
    /// loudly and leave the file exactly as the successor wrote it.
    #[test]
    fn a_displaced_writer_refuses_to_commit_and_says_so() {
        let ws = tmp_workspace();
        let path = lock_path(ws.path());
        let displaced = lock(ws.path()).unwrap();
        save(
            &displaced,
            &Backlog {
                version: SCHEMA_VERSION,
                items: vec![item("b-aaa111", Status::Pending)],
            },
        )
        .unwrap();

        // Age the lockfile past the stale window, leaving its token intact —
        // exactly how a slow-but-alive writer looks to a breaker.
        let content = std::fs::read_to_string(&path).unwrap();
        let old = (crate::util::now_ms() - LOCK_STALE_MS - 5_000).to_string();
        let mut lines: Vec<&str> = content.lines().collect();
        lines[0] = &old;
        std::fs::write(&path, lines.join("\n")).unwrap();

        let successor = lock(ws.path()).unwrap();
        assert!(successor.broke_stale(), "the aged lock must be broken");
        let mut committed = load(&successor).unwrap();
        committed.items.push(item("b-bbb222", Status::Pending));
        save(&successor, &committed).unwrap();
        let after_successor = std::fs::read(backlog_path(ws.path())).unwrap();

        // The displaced writer still holds a &BacklogGuard and a stale
        // in-memory backlog. Committing it would erase b-bbb222.
        let err = save(
            &displaced,
            &Backlog {
                version: SCHEMA_VERSION,
                items: vec![item("b-ccc333", Status::Pending)],
            },
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("broken as stale") && err.contains("nothing was written"),
            "must say the lock was broken mid-pass, got: {err}"
        );
        assert_eq!(
            std::fs::read(backlog_path(ws.path())).unwrap(),
            after_successor,
            "a displaced writer must never overwrite its successor's commit"
        );
        assert!(
            !save_tmp_path(&displaced).exists(),
            "a refused save must not leave its temp behind"
        );
    }

    /// Decision item 5: a stale lock that cannot be removed is a permanent,
    /// operator-fixable condition, not contention. The real errno must reach
    /// the operator instead of "retry in a moment".
    #[test]
    #[cfg(unix)]
    fn a_stale_lock_that_cannot_be_removed_is_a_loud_error() {
        use std::os::unix::fs::PermissionsExt;
        let ws = tmp_workspace();
        let dir = crate::locks_dir(ws.path());
        std::fs::create_dir_all(&dir).unwrap();
        let path = lock_path(ws.path());
        let old = crate::util::now_ms() - LOCK_STALE_MS - 5_000;
        std::fs::write(&path, format!("{old}\n999999\n999999-1-0\n")).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();

        let err = lock(ws.path()).unwrap_err();
        let msg = format!("{err:#}");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();

        assert!(
            msg.contains("could not be removed") && msg.contains("backlog.lock"),
            "must name the file and the real failure, got: {msg}"
        );
        assert!(
            !msg.contains("retry in a moment"),
            "must not call a permanent condition transient, got: {msg}"
        );
    }

    /// Decision item 6: a lockfile stamped in the future (a restored backup, a
    /// clock-skewed sync, an NTP step-back) must not wedge the backlog until
    /// wall-clock catches up. An absurd stamp falls through to mtime.
    #[test]
    #[cfg(unix)]
    fn a_future_stamped_lock_is_still_breakable() {
        let ws = tmp_workspace();
        std::fs::create_dir_all(crate::locks_dir(ws.path())).unwrap();
        let path = lock_path(ws.path());
        let future = crate::util::now_ms() + 3_600_000;
        std::fs::write(&path, format!("{future}\n4242\n4242-1-0\n")).unwrap();
        backdate(&path);

        assert!(
            lock_age_ms(&path).is_some_and(|age| age > LOCK_STALE_MS),
            "a future stamp must fall through to mtime"
        );
        let guard = lock(ws.path()).unwrap();
        assert!(
            guard.broke_stale(),
            "a future-stamped lock must be breakable"
        );
    }

    /// The `lock_age_ms` mtime fallback, which no test exercised: a writer
    /// killed between `create_new` and the body write leaves a lockfile with no
    /// parseable stamp, and only mtime can age it.
    #[test]
    #[cfg(unix)]
    fn a_lockfile_with_no_readable_stamp_is_broken_by_its_mtime() {
        let ws = tmp_workspace();
        std::fs::create_dir_all(crate::locks_dir(ws.path())).unwrap();
        let path = lock_path(ws.path());
        std::fs::write(&path, "").unwrap();
        backdate(&path);

        assert!(
            lock_age_ms(&path).is_some_and(|age| age > LOCK_STALE_MS),
            "an unparseable stamp must fall through to mtime"
        );
        let guard = lock(ws.path()).unwrap();
        assert!(
            guard.broke_stale(),
            "a 0-byte lockfile older than LOCK_STALE_MS must be broken"
        );
    }

    /// Decision item 1's predicate: ownership is a live property of the file,
    /// not a fact the guard remembers.
    #[test]
    fn a_guard_whose_token_was_replaced_no_longer_owns_the_lock() {
        let ws = tmp_workspace();
        let guard = lock(ws.path()).unwrap();
        assert!(guard.owns_lock(), "a fresh guard owns its lock");

        let path = lock_path(ws.path());
        std::fs::write(&path, "1\n2\nsomeone-else-0\n").unwrap();
        assert!(
            !guard.owns_lock(),
            "a displaced guard does not own the lock"
        );

        std::fs::remove_file(&path).unwrap();
        assert!(!guard.owns_lock(), "a vanished lock is not owned either");
    }

    /// Decision item 7: a temp orphaned by a killed writer must not accumulate
    /// forever — `save` sweeps siblings older than LOCK_STALE_MS.
    #[test]
    #[cfg(unix)]
    fn save_sweeps_stale_orphan_temp_files() {
        let ws = tmp_workspace();
        let guard = lock(ws.path()).unwrap();
        let dir = backlog_path(ws.path()).parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&dir).unwrap();

        let old_orphan = dir.join(format!("{BACKLOG_FILE}.1234-1-0.tmp"));
        std::fs::write(&old_orphan, "stale").unwrap();
        backdate(&old_orphan);
        let fresh_orphan = dir.join(format!("{BACKLOG_FILE}.5678-2-0.tmp"));
        std::fs::write(&fresh_orphan, "fresh").unwrap();
        let unrelated = dir.join("herd.db");
        std::fs::write(&unrelated, "keep me").unwrap();

        save(
            &guard,
            &Backlog {
                version: SCHEMA_VERSION,
                items: vec![item("b-swp001", Status::Pending)],
            },
        )
        .unwrap();

        assert!(!old_orphan.exists(), "a stale orphan temp must be swept");
        assert!(fresh_orphan.exists(), "a live writer's temp must survive");
        assert!(
            unrelated.exists(),
            "the sweep must touch only backlog temps"
        );
        assert!(
            !save_tmp_path(&guard).exists(),
            "a successful save must leave no temp of its own"
        );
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

    /// BACK-N05's crash-safety half. The old version of this test planted a
    /// file at a path `save` cannot produce and asserted things `load` alone
    /// already guaranteed, so it passed even against a `save` rewritten to
    /// truncate `backlog.yml` in place. It now forces `save` to fail *while
    /// writing its temp* and asserts the committed file is byte-identical —
    /// which only a temp-then-rename implementation can satisfy.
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

        // An orphan at the name `save` really uses is inert to `load`.
        let orphan = save_tmp_path(&guard).with_file_name(format!("{BACKLOG_FILE}.9999-1-0.tmp"));
        std::fs::write(&orphan, "version: !!truncated").unwrap();
        assert_eq!(load(&guard).unwrap().items.len(), 1);

        // Now make the temp unwritable — a directory `File::create` cannot open
        // — so `save` fails at exactly the step before the rename.
        std::fs::create_dir_all(save_tmp_path(&guard)).unwrap();
        let doomed = Backlog {
            version: SCHEMA_VERSION,
            items: vec![item("b-lost01", Status::Pending)],
        };
        save(&guard, &doomed).unwrap_err();
        assert_eq!(
            std::fs::read(backlog_path(ws.path())).unwrap(),
            before,
            "a save that cannot write its temp must leave the committed file \
             byte-identical — an in-place write would have truncated it"
        );
        assert_eq!(load(&guard).unwrap().items[0].id, "b-keep01");

        // With the trap removed the same save commits, leaving no temp behind.
        std::fs::remove_dir(save_tmp_path(&guard)).unwrap();
        save(&guard, &doomed).unwrap();
        assert_eq!(load(&guard).unwrap().items[0].id, "b-lost01");
        assert!(
            !save_tmp_path(&guard).exists(),
            "a committed save leaves no temp behind"
        );
    }
}
