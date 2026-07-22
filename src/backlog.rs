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
    /// Settled. `Backlog::settle_active` — the only writer of either field —
    /// stamps `completed_at` and records the orchestrator's summary as
    /// `result`, and it takes that summary as an `Option`, so a settled item
    /// need not carry one. Neither field is REQUIRED of a `done` row: a hand
    /// edit flipping a row to `done` to mark finished work off loads fine
    /// (BACK-F02 pins each field to its phase in one direction only — present
    /// outside it is refused, absent inside it is not). `Backlog::set_status`
    /// still refuses this status, because it has no `completed_at` to supply
    /// and settling is `settle_active`'s job, not because the resulting row
    /// would be illegal.
    Done,
    /// Parked. Agent-created items land here (D8); `resume` — `set_status(id,
    /// Pending)` — is the intended promotion route, and the only CLI verb that
    /// reaches this status. The model does not *enforce* that: `set_status(id,
    /// Active)` on a held item is not rejected (unlike the away-from-`active`
    /// and second-`active` transitions, which are). No CLI verb constructs that
    /// call, so it is unreachable in practice, but the guarantee is a pathway
    /// convention here, not a type-level invariant (P4a review item 5).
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
/// Shares [`crate::util::short_id`] with task ids so a `b-` id is instantly
/// distinguishable from a `t-` task id in a shell command, and the two id spaces
/// cannot drift apart (P4a review item 1 — the deferred DRY fix, now taken).
pub fn short_backlog_id() -> String {
    crate::util::short_id("b-")
}

/// The ONE writer of BACK-F02's field/phase pinning: given the status an item
/// is transitioning INTO, drop exactly the optional fields that status must not
/// carry. Every mutation route ([`Backlog::set_status`], [`Backlog::release`],
/// [`Backlog::start_next_pending`]) goes through here and none of them clears a
/// field by hand — that is what stops the next route added from forgetting a
/// different field, which is how this file accumulated three separate versions
/// of the same rule.
///
/// - `started_goal_at` is carried ONLY while `active`, and not even on the way
///   in: it is the D5a item↔goal ownership link, minted by
///   [`Backlog::stamp_active`] after the goal is actually set, so an item
///   entering `active` must not arrive carrying the PREVIOUS goal's stamp.
/// - `completed_at`/`result` are carried only by a settled item, and are
///   written exclusively by [`Backlog::settle_active`] — the only method with a
///   `completed_at` to supply. The `Done` arm here therefore preserves them
///   rather than writing them.
///
/// Every route that actually CHANGES a status is consequently self-healing
/// against a hand-edited row. One route deliberately does not reach here:
/// [`Backlog::set_status`] returns early when the item already holds the
/// requested status, because routing that through the seam would wipe the live
/// active item's `started_goal_at` on a harmless re-assert. A row hand-edited
/// out of phase and then re-asserted at its own status is therefore left as it
/// was — which is why [`check_field_phases`] refuses it at the file boundary,
/// the gate that covers every row however it got there.
fn clear_fields_foreign_to(item: &mut Item, status: Status) {
    // Unconditional, and deliberately so: every status other than `active` is
    // forbidden the stamp, and `active` is entered before the goal exists.
    item.started_goal_at = None;
    if status != Status::Done {
        item.completed_at = None;
        item.result = None;
    }
}

/// BACK-N10: ids are unique within a file. Checked on the way in (`parse`) AND
/// on the way out (`save`). Duplicate ids are one of several things `parse`
/// refuses — see [`check_writable`], which is the authoritative mirror of that
/// list and the reason drover can never write a file its own loader refuses.
/// Do not enumerate them here; the enumeration went stale twice.
fn check_unique_ids(items: &[Item], path: &Path, verb: &str) -> Result<()> {
    let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for item in items {
        if !seen.insert(item.id.as_str()) {
            // BACK-N13: `backlog rm <id>` is what an operator would reach for
            // to delete the copy, and it loads the file first like every other
            // verb, so it cannot run. Name the hand edit instead.
            bail!(
                "duplicate backlog id {} in {} — ids must be unique; edit the file and \
                 give one of them a different id or delete it (no drover verb can fix \
                 this, they all have to load the file first) ({verb})",
                item.id,
                path.display()
            );
        }
    }
    Ok(())
}

/// The at-most-one-`active` invariant [`Backlog::active`] documents, checked
/// where it can actually be broken: `backlog.yml` is an explicitly supported
/// hand-edit surface, and D9 concedes the advisory lock can be displaced and
/// leave two items `active`. `settle_active` and `stamp_active` operate on the
/// FIRST active item in file order, so a second one does not fail — it silently
/// settles one item on another's summary (`release` takes an id and is
/// unaffected). Refused at the boundary instead, like a duplicate id.
fn check_single_active(items: &[Item], path: &Path, verb: &str) -> Result<()> {
    let mut active = items.iter().filter(|i| i.status == Status::Active);
    let (Some(first), Some(second)) = (active.next(), active.next()) else {
        return Ok(());
    };
    // No drover verb can clear the second one: `release`, `next`, `peek` and
    // the tick's pass all `load` the file first, and `load` is what raises
    // this. Naming a verb here would loop the operator on advice that cannot
    // run, so name the hand edit — as `check_unique_ids` does for the same
    // dead end.
    bail!(
        "two active backlog items ({}, {}) in {} — at most one item may be active; \
         edit the file and leave exactly one (no drover verb can fix this, they all \
         have to load the file first) ({verb})",
        first.id,
        second.id,
        path.display()
    )
}

/// BACK-F02's field/phase pinning at the file boundary, in the same shape as
/// [`check_unique_ids`] / [`check_single_active`] and for the same reason: the
/// in-memory mutation routes all self-heal through
/// [`clear_fields_foreign_to`], but `backlog.yml` is hand-editable, so a
/// `pending` row carrying a previous run's `completed_at`/`result` is
/// reachable without drover ever writing one. Unchecked, `backlog list`/`show`
/// render a "completed" line on a queued item and nothing ever heals it; a
/// stale `started_goal_at` is worse, because it is the D5a ownership link the
/// feed pass compares against the store's `meta["goal_set_at"]`.
///
/// ONE direction only, deliberately: a field PRESENT outside its phase is
/// refused; a field ABSENT inside its phase is not. Requiring a `done` row to
/// carry a `completed_at` would reject the operator flipping a row to `done`
/// to mark finished work off unless they invented an epoch-millisecond
/// timestamp. See `a_settled_row_missing_its_settlement_fields_still_loads`.
fn check_field_phases(items: &[Item], path: &Path, verb: &str) -> Result<()> {
    for item in items {
        if item.status != Status::Active && item.started_goal_at.is_some() {
            bail!(
                "backlog item {} is {} but carries started_goal_at in {} — the goal stamp \
                 exists only while an item is active (BACK-F02); edit the file and remove it \
                 (no drover verb can fix this, they all have to load the file first) ({verb})",
                item.id,
                item.status,
                path.display()
            );
        }
        if item.status != Status::Done && (item.completed_at.is_some() || item.result.is_some()) {
            bail!(
                "backlog item {} is {} but carries completed_at/result in {} — those exist only \
                 on a settled item (BACK-F02); edit the file and remove them (no drover verb can \
                 fix this, they all have to load the file first) ({verb})",
                item.id,
                item.status,
                path.display()
            );
        }
    }
    Ok(())
}

/// Everything [`parse`] would refuse, checked on the way out — a schema
/// version newer than this drover understands, duplicate ids, a second
/// `active` item, and a field sitting outside its lifecycle phase. A `save`
/// that serialised any of them would produce a file the very next `load`
/// refuses, wedging the workspace with a file drover itself wrote. This
/// function and [`parse`] must stay in step; keep them adjacent. Checked before
/// any filesystem work, so a refused save touches nothing.
fn check_writable(backlog: &Backlog, path: &Path) -> Result<()> {
    if backlog.version > SCHEMA_VERSION {
        bail!(
            "refusing to write {} at schema version {} — this drover understands \
             {SCHEMA_VERSION} and could not read it back",
            path.display(),
            backlog.version
        );
    }
    check_unique_ids(&backlog.items, path, "save")?;
    check_single_active(&backlog.items, path, "save")?;
    check_field_phases(&backlog.items, path, "save")
}

/// Parse a backlog document. Blank content is an empty backlog; anything that
/// does not parse, that carries duplicate ids, that carries more than one
/// `active` item, that carries a field outside its lifecycle phase, or that was
/// written by a newer drover is an error naming `path` (BACK-N06 / BACK-N10 /
/// BACK-N11 / BACK-N12 / BACK-N14). Never repairs, never drops items silently — the
/// mirror of these refusals on the way out is [`check_writable`].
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
    check_single_active(&backlog.items, path, "load")?;
    check_field_phases(&backlog.items, path, "load")?;
    Ok(backlog)
}

/// The lockfile name under `.drover/locks/`.
const LOCK_FILE: &str = "backlog.lock";
/// Retry budget while another writer holds the lock: 50 × 20ms ≈ 1s.
const LOCK_ATTEMPTS: u32 = 50;
const LOCK_RETRY_MS: u64 = 20;
/// How far ahead of the reader a lockfile's own timestamps may sit before
/// [`lock_age`] calls the clocks unusable.
///
/// Not a fudge factor for skew: it is the slack between two processes writing
/// and reading the same wall clock across a scheduling gap, a filesystem's
/// mtime rounding, and the millisecond truncation of `now_ms` itself. The real
/// conditions this guards against — a restored backup, an rsync from a
/// clock-ahead host, an NTP step-back — are hours or years out, never one
/// second, so the tolerance costs the genuine detection nothing.
const LOCK_FUTURE_TOLERANCE_MS: i64 = 1_000;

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
/// alone. [`save`] revalidates ownership immediately before the rename and
/// refuses loudly if this guard's lock was broken while the pass was in flight,
/// so a writer displaced before that check loses its work and is told so
/// instead of overwriting a successor's commit.
///
/// That is a bound, not a closure, and this comment must not be read as one:
/// the check and the rename are two syscalls, so a guard preempted between them
/// can still land its document over a successor's. What the check buys is that
/// the exposure shrinks from the whole pass to one scheduling gap. The
/// precondition underneath is stronger and is the one to design against — see
/// [`lock`]: displacement is only reachable at all once a holder has held the
/// lock for longer than [`LOCK_STALE_MS`].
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
    /// this immediately before its rename, which is what shrinks the window in
    /// which a displaced writer's bytes can reach `backlog.yml` from the whole
    /// pass to one scheduling gap — see [`save`]; it does not close it.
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
        // unlink a successor's lockfile. The residual consequence is that the
        // guard whose lockfile was unlinked loses ITS pass at `save`, while the
        // writer that acquired into the gap commits normally: the intruder
        // wins, the incumbent is the one refused. That is a lost pass, not a
        // lost file — subject to the check-then-rename window documented on
        // `save`.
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

/// Whether an existing lockfile carries a body at all.
///
/// This is a strictly weaker question than [`lock_token`], and the difference
/// is the point. `lock_token` returns `None` for two unrelated situations: a
/// lockfile whose third line is absent or blank — a pre-token drover or a test
/// fixture, which is a complete file we simply cannot attribute — and a
/// lockfile with *no bytes yet*, which is a live holder caught in the window
/// between its `create_new` and its `write_all`. Only the second is in-flight,
/// and only the second must never be used as evidence about clocks: an empty
/// file's sole witness is its mtime, which is by construction the instant a
/// racing holder created it and can therefore land after a contender's clock
/// sample. Conflating the two is what made [`lock`] tell operators to
/// hand-delete a lockfile a live process legitimately held.
fn lock_body_written(path: &Path) -> bool {
    matches!(std::fs::read_to_string(path), Ok(c) if !c.trim().is_empty())
}

/// What [`lock_age`] could work out about an existing lockfile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LockAge {
    /// Age in ms, from the holder's stamp or from mtime.
    Ms(i64),
    /// Both the holder's stamp AND the file's mtime are in the future. Neither
    /// clock is usable, so no age can be computed — and pretending the lock is
    /// simply young would wedge the backlog forever.
    FutureDated,
    /// No stamp and no mtime: the file vanished, or its metadata is unreadable.
    Unknown,
}

/// Age of an existing lockfile: the timestamp its holder wrote on the first
/// line, falling back to the file's mtime if that line is unreadable — or
/// absurd.
///
/// A holder-written stamp is only trusted when it is not in the future. A
/// workspace restored from a backup, synced from a host whose clock runs ahead,
/// or written just before an NTP step-back carries a future stamp, which yields
/// a negative age that can never exceed [`LOCK_STALE_MS`] — the lock would
/// wedge the backlog until wall-clock caught up while every error message
/// claimed the condition was transient.
///
/// mtime is a second, independent witness — not a monotonic one. It is written
/// from the same wall clock, and every scenario above can deliver a future
/// mtime too: tar, rsync and file-sync clients all preserve mtimes, and an NTP
/// step-back leaves every recently written local mtime ahead. So the fallback
/// gets the same absurdity test as the stamp, and when BOTH are in the future
/// this reports [`LockAge::FutureDated`] rather than a negative age that
/// silently wedges the lock.
///
/// The skew test is about *clocks being wrong*, not about a witness landing a
/// hair after the observer looked. Two things keep ordinary contention out of
/// it: the clock is sampled after both reads rather than before, and a witness
/// up to [`LOCK_FUTURE_TOLERANCE_MS`] ahead is clamped to age 0 instead of
/// being called absurd. Both are deliberately conservative — the worst a
/// mis-tolerated witness can do is make a lock look young, which is the
/// retryable direction; calling a live holder skewed is the direction that
/// hands the operator a `rm` for a lockfile in use.
fn lock_age(path: &Path) -> LockAge {
    let stamp = std::fs::read_to_string(path).ok().and_then(|content| {
        content
            .lines()
            .next()
            .and_then(|line| line.trim().parse::<i64>().ok())
    });
    let modified = std::fs::metadata(path)
        .ok()
        .and_then(|meta| meta.modified().ok())
        .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64);
    // Sample the clock AFTER both reads, not before. Sampling first dates the
    // observer earlier than everything it is about to observe, so a holder that
    // stamps its lockfile one millisecond into the read window reads back as a
    // time traveller — and the skew bail is permanent, so that lost race told
    // the operator to hand-delete a lockfile a live process held.
    let now = crate::util::now_ms();
    if let Some(stamp) = stamp {
        let age = now - stamp;
        if age >= -LOCK_FUTURE_TOLERANCE_MS {
            return LockAge::Ms(age.max(0));
        }
    }
    match modified {
        Some(mtime) => {
            let age = now - mtime;
            if age >= -LOCK_FUTURE_TOLERANCE_MS {
                LockAge::Ms(age.max(0))
            } else {
                LockAge::FutureDated
            }
        }
        None if stamp.is_some() => LockAge::FutureDated,
        None => LockAge::Unknown,
    }
}

/// Unlink a lockfile judged stale.
///
/// `NotFound` is success, not failure: it means another breaker unlinked the
/// same stale lockfile first, which is a benign lost race — hard-failing there
/// would tell the operator to hand-delete a file that does not exist. Any other
/// error IS permanent and operator-fixable (a read-only `.drover/locks`, an
/// immutable flag), and must never be reported as contention.
fn break_stale_lock(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| {
            format!(
                "backlog lock {} is stale but could not be removed; \
                 delete it by hand and retry",
                path.display()
            )
        }),
    }
}

/// The error [`lock`] returns when its retry budget is spent.
///
/// Four distinct operator stories, and conflating them wastes the operator's
/// time: a lock we broke that keeps being retaken is not a live holder, a live
/// holder can usually be named by the pid on line 2 of its lockfile, and a
/// body-less lockfile that outlived the whole retry budget is a corpse.
fn lock_exhausted(path: &Path, broke_stale: bool) -> anyhow::Error {
    // The observation path deliberately refuses to judge a body-less lockfile's
    // clocks: there, an empty file is overwhelmingly a live holder caught
    // between `create_new` and `write_all`, and that window is microseconds
    // wide. Here it is not. A file still carrying no bytes after ~1s of retries
    // outlived that window by four orders of magnitude, so the only reading
    // left is a writer that died inside it — and a future mtime means
    // `now - mtime` stays negative, so nothing will ever break it as stale. It
    // is permanent, and telling the operator to "retry in a moment" is telling
    // them to retry forever. Judge it at exhaustion, where the evidence is
    // complete, rather than at observation, where it is not.
    if !lock_body_written(path) && lock_age(path) == LockAge::FutureDated {
        return anyhow::anyhow!(
            "backlog lock {} is still empty after the full retry budget and is timestamped \
             in the future — a writer that died before writing its body, plus a clock that \
             has since stepped back; no retry can clear it, so delete it by hand",
            path.display()
        );
    }
    if broke_stale {
        return anyhow::anyhow!(
            "a stale backlog lock was broken but {} was immediately retaken; retry in a moment",
            path.display()
        );
    }
    let held_by = std::fs::read_to_string(path)
        .ok()
        .and_then(|c| c.lines().nth(1).map(|line| line.trim().to_string()))
        .filter(|pid| !pid.is_empty());
    match held_by {
        Some(pid) => anyhow::anyhow!(
            "backlog is locked by another drover process (pid {pid}, {}); \
             if no drover is running, delete that file",
            path.display()
        ),
        None => anyhow::anyhow!(
            "backlog is locked by another drover process ({}); retry in a moment",
            path.display()
        ),
    }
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
///
/// It does promise something stronger than that disclaimer suggests, and the
/// precondition matters more than the disclaimer: displacement is only
/// reachable once a holder has held the lock longer than [`LOCK_STALE_MS`],
/// because the only paths that unlink a lockfile *another* guard could hold are
/// the owner's token-checked `Drop` and the stale break. There is a third
/// unlink — the body-write-failure cleanup below — but it removes only the
/// lockfile THIS call just created and never returned a guard for, so it can
/// never displace a live holder and does not weaken the enumeration this
/// argument rests on (P4a review item 4). A pass that completes inside the
/// stale window is exactly mutually excluded — keeping critical sections under
/// that threshold is what makes the residual race unreachable rather than
/// merely narrow.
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
                //
                // Like its sibling narrowing in the AlreadyExists arm below, the
                // exact interleaving this rejects cannot be forced without a
                // scheduler seam this module does not have, so no unit test
                // exercises the mismatch branch; it is recorded as unverified
                // rather than claimed covered (P4a review item 8). The
                // two-process stale-break race in
                // `.superpowers/sdd/p4a-d9-two-process-verification.md` fired 74
                // real breaks with zero lost updates, which exercises the path
                // end-to-end even though it cannot pin this one branch.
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
                // is enforced in `save`, not here. The narrowing itself cannot
                // be unit-tested without a scheduler seam this module does not
                // have; the phase report records it as unverified rather than
                // claiming a test covers it.
                let observed = lock_token(&path);
                let age = lock_age(&path);
                // A lockfile that exists with no body at all is not evidence
                // about anybody's clock — it is a holder caught between its
                // `create_new` and its `write_all`, and its mtime is that
                // holder's creation instant. Judging skew from it is judging
                // incomplete evidence, and the verdict is permanent. Fall
                // through to the retry instead, which is what contention is.
                // (An empty lockfile left by a writer that died in that window
                // still ages by mtime and is still broken as stale — that path
                // never reaches `FutureDated`.) If it is STILL body-less once
                // the retry budget is spent, `lock_exhausted` names it a corpse
                // and says so: by then the mid-write reading is ruled out by
                // elapsed time, and the evidence is no longer incomplete.
                if age == LockAge::FutureDated && lock_body_written(&path) {
                    // Neither the holder's stamp nor the mtime is usable, so
                    // staleness cannot be decided and the lock would never be
                    // broken. That is permanent and operator-fixable, and it is
                    // NOT contention: say so instead of looping.
                    bail!(
                        "backlog lock {} is timestamped in the future — clock skew or a \
                         restored backup; delete it by hand",
                        path.display()
                    );
                }
                let stale = matches!(age, LockAge::Ms(age) if age > LOCK_STALE_MS);
                if stale && lock_token(&path) == observed {
                    // A crashed writer never removes its lockfile; breaking it
                    // is the only way a herd recovers without the operator.
                    break_stale_lock(&path)?;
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

    Err(lock_exhausted(&path, broke_stale))
}

/// Read the backlog under a held guard. Delegates to [`peek`]: on the read
/// side the guard's only job is to prove the caller has serialized against
/// other *writers* (D9); the parsing rules are identical.
pub fn load(guard: &BacklogGuard) -> Result<Backlog> {
    peek(&guard.workspace)
}

/// Read the backlog WITHOUT taking the lock — for read-only callers that must
/// never block, and must never go silent, behind a ticking herder's pass.
///
/// Safe by construction: [`save`] commits by atomic temp+rename (BACK-N05), so
/// a reader observes either the previous file or the new one, never a
/// truncated one. What a lock-free reader can see is a *stale* snapshot — the
/// item that was active a millisecond ago — which is exactly the tolerance a
/// "where do I read the plan" pointer has, and strictly better than the
/// alternative of contending with `backlog_pass` on every `drover join`.
///
/// An absent file is an empty backlog, so a workspace that never ran
/// `backlog add` behaves exactly as drover does today (BACK-N02). A malformed
/// file is an error naming the file (BACK-N06) — never a silent repair.
pub fn peek(workspace: &Path) -> Result<Backlog> {
    let path = backlog_path(workspace);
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
/// Rejects duplicate ids, a second `active` item, a field sitting outside its
/// lifecycle phase, and a schema version its own `load` would refuse — all
/// before touching the filesystem (BACK-N10/N11/N12), so drover can never write
/// a file it cannot read back, and a refused save leaves the previous
/// `backlog.yml` intact. [`check_writable`] holds the authoritative list.
///
/// Refuses to commit at all if this guard's lock was broken as stale while the
/// pass was in flight. That check, not the lockfile, is what keeps a displaced
/// writer from renaming a stale document over its successor's commit
/// (BACK-N05): it loses its work and is told so, loudly and retryably.
///
/// The check and the rename are two syscalls and nothing fuses them, so this
/// bounds the exposure rather than closing it: a guard preempted between the
/// check and the rename can still overwrite a successor's commit. What the
/// check buys is that the window shrinks from the whole pass to one scheduling
/// gap, and that a guard displaced before the check fails loudly. The window is
/// unreachable altogether while no pass holds the lock longer than
/// [`LOCK_STALE_MS`] (see [`lock`]).
pub fn save(guard: &BacklogGuard, backlog: &Backlog) -> Result<()> {
    let path = backlog_path(&guard.workspace);
    check_writable(backlog, &path)?;
    let dir = path.parent().unwrap_or(&guard.workspace).to_path_buf();
    std::fs::create_dir_all(&dir).with_context(|| format!("failed to create {}", dir.display()))?;
    sweep_stale_temps(&dir);

    let yaml = serde_yaml::to_string(backlog).context("failed to serialize backlog")?;
    let tmp = save_tmp_path(guard);
    // These two failures name `path`, NOT `tmp`, and that is load-bearing, not
    // cosmetic. `save_tmp_path` embeds the per-acquisition lock token
    // (`<pid>-<acquired_ms>-<counter>`), so the temp name is a different string
    // on every pass. `Herder::backlog_pass` latches `META_BACKLOG_ERROR` on the
    // RENDERED error chain so a permanent condition is reported once rather
    // than every 5-15s (BACK-N04); a chain carrying the temp name can never
    // match its predecessor, so the whole write-failure class — an unwritable
    // `.drover/`, a read-only mount, ENOSPC, a quota — flooded the action feed
    // and the chronicle indefinitely. The operator has nothing to do with the
    // temp file anyway: the file they must make writable is `path` and the
    // directory holding it. The rename failure below already names `path` and
    // has always latched correctly. Pinned by
    // `backlog_pass_reports_a_persistent_save_failure_once_not_every_tick`.
    {
        use std::io::Write;
        let mut file = std::fs::File::create(&tmp)
            .with_context(|| format!("failed to write {} (via a temp file)", path.display()))?;
        if let Err(e) = file
            .write_all(yaml.as_bytes())
            .and_then(|()| file.sync_all())
        {
            drop(file);
            let _ = std::fs::remove_file(&tmp);
            return Err(e)
                .with_context(|| format!("failed to write {} (via a temp file)", path.display()));
        }
    }

    // THE load-bearing check. Everything above is private to this guard; the
    // rename is the only step that touches shared state, so ownership is
    // revalidated as late as possible. A guard whose lock was broken as stale
    // while this pass was in flight would otherwise rename a stale document
    // over everything its successor committed — a clean, silent, undetectable
    // lost update. Fail loudly instead; the caller can retry from a fresh load.
    //
    // This is check-then-rename: two syscalls, nothing fusing them. A guard
    // preempted between them can still land its document over a successor's.
    // The check narrows that from the whole pass to one scheduling gap; the
    // stale window is what makes it unreachable (see `lock`).
    if !guard.owns_lock() {
        let _ = std::fs::remove_file(&tmp);
        // Two distinct states make `owns_lock` false, and reporting the wrong
        // one sends the operator looking for a process that does not exist:
        // the lockfile now carries a successor's token (a real stale break), or
        // it is simply gone (drover's own contention message tells operators to
        // delete it by hand). Read once more to say which actually happened.
        if guard.path.exists() {
            bail!(
                "the backlog lock {} was broken as stale while this pass was in flight; \
                 nothing was written — retry",
                guard.path.display()
            );
        }
        bail!(
            "the backlog lock {} no longer exists — it was removed while this pass was \
             in flight; nothing was written — retry",
            guard.path.display()
        );
    }

    if let Err(e) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("failed to commit {}", path.display()));
    }
    Ok(())
}

/// The one message that directs the operator off the active item (BACK-F06).
/// Kept in one place so `rm`, `hold`, `resume` and any future verb say the
/// same thing.
fn active_item_error(id: &str) -> anyhow::Error {
    anyhow::anyhow!(
        "{id} is the active item — close it with `drover goal done`, advance with \
         `drover backlog next`, or return it to the queue with `drover backlog release {id}`"
    )
}

/// Refusing a SECOND `active` item. Names both ids: the operator has to know
/// which item is holding the slot to clear it.
fn second_active_error(id: &str, active: &str) -> anyhow::Error {
    anyhow::anyhow!(
        "cannot make {id} active — {active} is already the active item; close it with \
         `drover goal done` or return it to the queue with `drover backlog release {active}`"
    )
}

/// The "unknown id" refusal, shared by every id-taking mutation (`remove`,
/// `move_to`, `set_status`, `release`). One producer so the four cannot drift —
/// their CLI tests are written against this exact wording (P4a review item 7).
fn no_such_item(id: &str) -> anyhow::Error {
    anyhow::anyhow!("no backlog item with id {id}")
}

impl Backlog {
    /// The item currently briefed to the orchestrator, if any.
    ///
    /// At most one item can be `active` in any document drover loads or saves
    /// (`parse` / `check_writable`), and neither [`Backlog::set_status`] nor
    /// [`Backlog::start_next_pending`] will create a second — so in practice
    /// the `first` this returns is the only one.
    ///
    /// That is a FILE-boundary guarantee plus two guarded methods, not a
    /// type-level invariant: `items` and `Item::status` are `pub`,
    /// [`Backlog::find_mut`] hands out an unguarded `&mut Item`, and
    /// [`Backlog::push`] appends whatever it is given. Direct mutation through
    /// those three is deliberately unguarded — the file boundary is the gate —
    /// and a backlog so mutated is refused at `save`, after `active()` has
    /// already reported only the first of them.
    pub fn active(&self) -> Option<&Item> {
        self.items.iter().find(|i| i.status == Status::Active)
    }

    /// Look an item up by id.
    pub fn find(&self, id: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }

    /// Mutable lookup by id.
    pub fn find_mut(&mut self, id: &str) -> Option<&mut Item> {
        self.items.iter_mut().find(|i| i.id == id)
    }

    /// Append an item. Order in the file IS the queue order, so new work
    /// lands at the back; `move_to` is how priority changes.
    pub fn push(&mut self, item: Item) {
        self.items.push(item);
    }

    /// Delete an item. Refuses the `active` item (BACK-F06) — deleting the
    /// work the orchestrator is currently briefed on would strand the goal.
    pub fn remove(&mut self, id: &str) -> Result<()> {
        let Some(pos) = self.items.iter().position(|i| i.id == id) else {
            return Err(no_such_item(id));
        };
        if self.items[pos].status == Status::Active {
            return Err(active_item_error(id));
        }
        self.items.remove(pos);
        Ok(())
    }

    /// Move an item to a 0-based `position` in the queue. A position past the
    /// end moves the item to the back rather than erroring.
    pub fn move_to(&mut self, id: &str, position: usize) -> Result<()> {
        let Some(from) = self.items.iter().position(|i| i.id == id) else {
            return Err(no_such_item(id));
        };
        let item = self.items.remove(from);
        let to = position.min(self.items.len());
        self.items.insert(to, item);
        Ok(())
    }

    /// Set an item's status.
    ///
    /// Refuses EVERY transition away from `active` (BACK-F06/BACK-F18), not
    /// just `hold`: `backlog resume` is `set_status(id, Pending)`, and letting
    /// it run on the active item would take the work out from under a goal the
    /// orchestrator is still briefed on, by a route BACK-F18 reserves for
    /// `release` — the one exit that the caller pairs with the D5a stamp check
    /// it alone can make. (The resulting row would be well FORMED: since the
    /// seam landed, `clear_fields_foreign_to(item, Pending)` drops the stamp on
    /// the way out. Well formed and wrong is precisely the case a file-shape
    /// check cannot catch, which is why the refusal lives here.) Settling is
    /// [`Backlog::settle_active`]'s job, which clears the stamp itself.
    ///
    /// Refuses a transition INTO `active` while a DIFFERENT item is active.
    /// That is one of the two guarded methods [`Backlog::active`]'s doc names,
    /// not a type-level invariant: `items` and `Item::status` are `pub` and
    /// [`Backlog::find_mut`]/[`Backlog::push`] hand out unguarded mutation, so
    /// a second `active` item remains reachable in memory and is caught at the
    /// file boundary by [`check_single_active`]. Re-asserting `active` on the
    /// item that already holds the slot stays a harmless no-op.
    ///
    /// Refuses `Status::Done` outright: settling stamps a `completed_at` and
    /// this method has none to supply. The resulting row would not be illegal
    /// — BACK-F02 does not require a `done` item to carry the settlement
    /// fields, and [`parse`] loads one that does not — it would simply be a
    /// completion recorded by a route that cannot record when it happened.
    /// [`Backlog::settle_active`] is the only writer of those fields.
    ///
    /// Every field BACK-F02 pins to a phase is dropped by
    /// [`clear_fields_foreign_to`], not by hand here: a re-queued `done` item
    /// must not advertise the previous run's summary (`backlog resume
    /// <a-done-item>` is this method with no source-status precondition), and
    /// an item entering `active` must not carry the previous goal's stamp.
    /// Re-asserting a status an item already holds changes nothing at all —
    /// including nothing it might have wanted healed, since that route returns
    /// before the seam on purpose (see [`clear_fields_foreign_to`]).
    ///
    /// An unknown id is reported as an unknown id whatever `status` was asked
    /// for: the lookup precedes every policy refusal, so `set_status("b-typo",
    /// Done)` says the item does not exist rather than lecturing about
    /// settlement.
    pub fn set_status(&mut self, id: &str, status: Status) -> Result<()> {
        let other_active = self.active().map(|i| i.id.clone());
        let Some(item) = self.find_mut(id) else {
            return Err(no_such_item(id));
        };
        // After the lookup, deliberately: this is a policy refusal, and a
        // policy refusal must not answer a question about an id that is not
        // there.
        if status == Status::Done {
            bail!(
                "cannot set {id} to done — settling records a `completed_at` and the \
                 orchestrator's summary, which only `settle_active` (`drover goal done`) \
                 can supply"
            );
        }
        if item.status == Status::Active && status != Status::Active {
            return Err(active_item_error(id));
        }
        if status == Status::Active {
            if let Some(other) = other_active.filter(|other| other != id) {
                return Err(second_active_error(id, &other));
            }
        }
        if item.status == status {
            return Ok(());
        }
        clear_fields_foreign_to(item, status);
        item.status = status;
        Ok(())
    }

    /// Return an `active` item to `pending` and clear its `started_goal_at`
    /// (BACK-F18) — the only escape from a stamp-mismatched active item.
    ///
    /// Deliberately writes NO `result`, and drops a stale one (with its
    /// `completed_at`) through [`clear_fields_foreign_to`]: settling on a
    /// `goal_summary` that describes different work is exactly what D5 exists
    /// to prevent, and a re-queued item advertising a previous run's summary is
    /// the same lie one save later. This does NOT compare the stamp — the
    /// caller owns that check, because only the caller has the `Store`.
    pub fn release(&mut self, id: &str) -> Result<()> {
        let Some(item) = self.find_mut(id) else {
            return Err(no_such_item(id));
        };
        if item.status != Status::Active {
            bail!(
                "{id} is not active (status: {}) — only an active item can be released",
                item.status
            );
        }
        clear_fields_foreign_to(item, Status::Pending);
        item.status = Status::Pending;
        Ok(())
    }

    /// Settle the `active` item: mark it `done`, record `completed_at` and
    /// the orchestrator's summary as `result`, and clear `started_goal_at`
    /// (which an item carries only while active, BACK-F02). Returns the id of
    /// the settled item, or `None` when nothing was active.
    ///
    /// The D5a stamp check belongs to the CALLER — this type has no `Store`
    /// and cannot read `meta["goal_set_at"]`.
    pub fn settle_active(&mut self, result: Option<&str>, completed_at: i64) -> Option<String> {
        let item = self.items.iter_mut().find(|i| i.status == Status::Active)?;
        item.status = Status::Done;
        item.completed_at = Some(completed_at);
        item.result = result.map(|r| r.to_string());
        item.started_goal_at = None;
        Some(item.id.clone())
    }

    /// Promote the first `pending` item to `active` and return a clone of it,
    /// so the caller can brief its title and body without holding a borrow.
    /// `held` items are skipped — a herd never starts work it wrote for
    /// itself (D8). The returned clone carries `started_goal_at: None`; the
    /// stamp is written by [`Backlog::stamp_active`] once the goal is set.
    ///
    /// `None` when an item is ALREADY active — the other of the two guarded
    /// methods [`Backlog::active`]'s doc names (again a guard, not a type-level
    /// invariant): the pass settles (or releases) before it starts, and the
    /// D5a-mismatch branch that leaves the active item standing must not
    /// promote behind it. The settle-only fields
    /// are cleared alongside the stamp by [`clear_fields_foreign_to`], the one
    /// seam both routes into `active` share, so neither can drift from the
    /// other and both are self-healing against a hand-edited row (BACK-F02) —
    /// on a real transition; the one route that skips the seam is
    /// `set_status`'s no-op, documented there.
    pub fn start_next_pending(&mut self) -> Option<Item> {
        if self.active().is_some() {
            return None;
        }
        let item = self
            .items
            .iter_mut()
            .find(|i| i.status == Status::Pending)?;
        clear_fields_foreign_to(item, Status::Active);
        item.status = Status::Active;
        Some(item.clone())
    }

    /// Record the store's `meta["goal_set_at"]` on the `active` item — the
    /// item↔goal ownership link (D5a). Called after `set_goal_and_brief`
    /// returns, and again by `up`'s resume, which mints a fresh stamp. A
    /// no-op when no item is active.
    pub fn stamp_active(&mut self, goal_set_at: i64) {
        if let Some(item) = self.items.iter_mut().find(|i| i.status == Status::Active) {
            item.started_goal_at = Some(goal_set_at);
        }
    }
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
        assert_eq!(parsed.items[0].status, Status::Pending);

        // The other half, and an observation rather than an echo of the
        // fixture: a hand-written file that never carried the three keys must
        // still load, and must not have values invented for it. Every file an
        // operator types by hand is this shape. (Measured, not assumed:
        // dropping `#[serde(default)]` from one of the three does NOT break
        // this — serde already reads a missing `Option` field as `None`. What
        // it does pin is the field staying optional at all: making any of the
        // three a bare `i64`, or teaching the loader to fill one in, turns the
        // `expect` red.)
        let hand_written = "\
version: 1
items:
  - id: b-000001
    title: typed by hand
    body: no optional keys at all
    mode: plan
    status: pending
    created_by: drover
    created_at: 1
";
        let parsed = parse(hand_written, Path::new("backlog.yml"))
            .expect("the three optional keys must be optional on the way in too");
        assert_eq!(parsed.items[0].started_goal_at, None);
        assert_eq!(parsed.items[0].completed_at, None);
        assert_eq!(parsed.items[0].result, None);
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
        assert!(msg.contains("(load)"), "must say which side refused: {msg}");
        // BACK-N13, the same dead end `check_single_active` names: `rm` is the
        // verb an operator would reach for to delete the duplicate, and it —
        // like every other verb — loads the file first, so it cannot run. The
        // message must send them to the file.
        assert!(
            msg.contains("edit the file"),
            "must name a reachable remedy, got: {msg}"
        );
        assert!(
            msg.contains("load the file first"),
            "must say why no verb can do it for them, got: {msg}"
        );
    }

    #[test]
    fn two_active_items_are_a_load_error() {
        // `backlog.yml` is hand-editable, so a file carrying two `active`
        // items is reachable without drover ever writing one. It must fail
        // loudly at load rather than silently mis-drive the pass:
        // `settle_active` and `stamp_active` take the FIRST active item in
        // file order (`release` takes an id and is unaffected).
        let yaml = "\
version: 1
items:
  - id: b-act001
    title: one
    body: first
    mode: plan
    status: active
    created_by: drover
    created_at: 1
  - id: b-act002
    title: two
    body: second
    mode: plan
    status: active
    created_by: drover
    created_at: 2
";
        let err = parse(yaml, Path::new("/ws/.drover/backlog.yml")).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("b-act001"), "must name both ids, got: {msg}");
        assert!(msg.contains("b-act002"), "must name both ids, got: {msg}");
        assert!(
            msg.contains("/ws/.drover/backlog.yml"),
            "must name the file, got: {msg}"
        );
        assert!(msg.contains("active"), "got: {msg}");
        assert!(msg.contains("(load)"), "must say which side refused: {msg}");
        // The only remedy that exists: every drover verb loads the file first,
        // so none of them can clear the second active item (#8).
        assert!(
            msg.contains("edit the file"),
            "must name a reachable remedy, got: {msg}"
        );
        assert!(
            !msg.contains("settle or release"),
            "must not advise a verb that cannot run: {msg}"
        );
    }

    /// BACK-F02 pins each optional field to a lifecycle phase, and
    /// `backlog.yml` is a hand-edit surface: a `pending` row carrying a
    /// previous run's `completed_at`/`result`, or a non-`active` row carrying
    /// a `started_goal_at`, must fail loudly at load rather than render a
    /// "completed" line on a queued item (and, for the stamp, mis-drive the
    /// D5a ownership check).
    #[test]
    fn a_field_out_of_its_phase_is_a_load_error() {
        let stale_settlement = "\
version: 1
items:
  - id: b-pen001
    title: one
    body: first
    mode: plan
    status: pending
    created_by: drover
    created_at: 1
    completed_at: 1753003600000
    result: the previous run
";
        let msg = parse(stale_settlement, Path::new("/ws/.drover/backlog.yml"))
            .unwrap_err()
            .to_string();
        assert!(msg.contains("b-pen001"), "must name the item, got: {msg}");
        assert!(msg.contains("completed_at"), "must name the field: {msg}");
        assert!(msg.contains("pending"), "must name the phase: {msg}");
        assert!(
            msg.contains("/ws/.drover/backlog.yml"),
            "must name the file, got: {msg}"
        );
        assert!(msg.contains("(load)"), "must say which side refused: {msg}");

        // `result` alone is refused too — the two settlement fields are pinned
        // together, and only checking `completed_at` would let a summary
        // through onto a queued item.
        let stale_result = "\
version: 1
items:
  - id: b-hel001
    title: one
    body: first
    mode: plan
    status: held
    created_by: drover
    created_at: 1
    result: the previous run
";
        let msg = parse(stale_result, Path::new("/ws/.drover/backlog.yml"))
            .unwrap_err()
            .to_string();
        assert!(msg.contains("b-hel001"), "got: {msg}");
        assert!(msg.contains("result"), "must name the field: {msg}");

        // …and `completed_at` alone, the mirror fixture. Every other row here
        // seeds the two settlement fields together, so dropping the
        // `completed_at` half of the disjunct — leaving `result.is_some()` —
        // left the suite green: a queued row would render a completion time
        // from a previous run with no summary to explain it.
        let stale_completed_at = "\
version: 1
items:
  - id: b-pen003
    title: one
    body: first
    mode: plan
    status: pending
    created_by: drover
    created_at: 1
    completed_at: 1753003600000
";
        let msg = parse(stale_completed_at, Path::new("/ws/.drover/backlog.yml"))
            .unwrap_err()
            .to_string();
        assert!(msg.contains("b-pen003"), "got: {msg}");
        assert!(msg.contains("completed_at"), "must name the field: {msg}");

        // The stamp is pinned to `active` in the other direction.
        let stale_stamp = "\
version: 1
items:
  - id: b-pen002
    title: one
    body: first
    mode: plan
    status: pending
    created_by: drover
    created_at: 1
    started_goal_at: 1753000105000
";
        let msg = parse(stale_stamp, Path::new("/ws/.drover/backlog.yml"))
            .unwrap_err()
            .to_string();
        assert!(msg.contains("b-pen002"), "got: {msg}");
        assert!(
            msg.contains("started_goal_at"),
            "must name the field: {msg}"
        );

        // A `done` row carrying its own settlement fields, and an `active` row
        // carrying its own stamp, are the legal shapes and must still load.
        let legal = "\
version: 1
items:
  - id: b-don001
    title: one
    body: first
    mode: plan
    status: done
    created_by: drover
    created_at: 1
    completed_at: 1753003600000
    result: shipped it
  - id: b-act001
    title: two
    body: second
    mode: plan
    status: active
    created_by: drover
    created_at: 2
    started_goal_at: 1753000105000
";
        let backlog = parse(legal, Path::new("/ws/.drover/backlog.yml")).unwrap();
        assert_eq!(backlog.items.len(), 2);
    }

    /// BACK-F02 pins each optional field to its phase in ONE direction only: a
    /// field present OUTSIDE its phase is refused, a field absent INSIDE it is
    /// not. That asymmetry is deliberate and this test is what stops it being
    /// "fixed" without amending the requirement: flipping a row to `done` by
    /// hand to mark finished work off is a reasonable edit, and demanding the
    /// operator invent an epoch-millisecond `completed_at` to make it load
    /// would be a worse product than rendering a `done` item with no time.
    /// `settle_active` is the sole writer of those fields on drover's own
    /// routes, and it takes `result: Option<&str>` by design.
    #[test]
    fn a_settled_row_missing_its_settlement_fields_still_loads() {
        let bare_done = "\
version: 1
items:
  - id: b-don002
    title: marked off by hand
    body: first
    mode: plan
    status: done
    created_by: drover
    created_at: 1
";
        let backlog = parse(bare_done, Path::new("/ws/.drover/backlog.yml"))
            .expect("a `done` row with no completed_at/result is legal (BACK-F02)");
        assert_eq!(backlog.items[0].completed_at, None);
        assert_eq!(backlog.items[0].result, None);

        // And the same shape survives the way out, so the loader and
        // `check_writable` agree about it.
        check_writable(&backlog, Path::new("/ws/.drover/backlog.yml"))
            .expect("save must not refuse what load accepts");

        // The in-memory route that produces it: settling with no summary.
        let mut backlog = backlog_of(&[("b-act001", Status::Active)]);
        backlog.settle_active(None, 1_753_003_600_000);
        let settled = backlog.find("b-act001").unwrap();
        assert_eq!(settled.status, Status::Done);
        assert_eq!(settled.result, None, "`result` is optional by design");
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
        // BACK-N14 says the error names BOTH versions. The file's (99) is pinned
        // above; this pins the drover's own understood version, so a mutation
        // that dropped `{SCHEMA_VERSION}` from the message no longer survives
        // (P4a review item 9). Keyed off the constant, not a literal `1`, so it
        // tracks the real version when SCHEMA_VERSION bumps.
        assert!(
            msg.contains(&format!("understands {SCHEMA_VERSION}")),
            "must name this drover's understood version: {msg}"
        );
        assert!(
            msg.contains("/ws/.drover/backlog.yml"),
            "must name the file, got: {msg}"
        );
        // BACK-N14/BACK-N13: this is the one loader refusal whose remedy is not
        // a hand edit, and it must say so — an operator told only "edit the
        // file" would lower the version and lose whatever the newer drover
        // wrote.
        assert!(
            msg.contains("upgrade drover"),
            "must name the remedy that exists for this refusal: {msg}"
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
        assert!(err.contains("(save)"), "must say which side refused: {err}");
        assert!(
            !backlog_path(ws.path()).exists(),
            "a refused save must not write anything"
        );
    }

    #[test]
    fn save_refuses_two_active_items() {
        let ws = tmp_workspace();
        let guard = lock(ws.path()).unwrap();
        let backlog = Backlog {
            version: SCHEMA_VERSION,
            items: vec![
                item("b-act001", Status::Active),
                item("b-act002", Status::Active),
            ],
        };
        let err = save(&guard, &backlog).unwrap_err().to_string();
        assert!(err.contains("b-act001"), "got {err}");
        assert!(err.contains("b-act002"), "got {err}");
        assert!(err.contains("(save)"), "must say which side refused: {err}");
        assert!(
            !backlog_path(ws.path()).exists(),
            "a refused save must not write anything"
        );
    }

    /// The other half of "drover can never write a file its own loader
    /// refuses": `check_writable` must mirror `parse`'s field/phase gate too.
    #[test]
    fn save_refuses_a_field_out_of_its_phase() {
        let ws = tmp_workspace();
        let guard = lock(ws.path()).unwrap();
        let mut stale = item("b-pen001", Status::Pending);
        stale.completed_at = Some(1_753_003_600_000);
        stale.result = Some("the previous run".to_string());
        let backlog = Backlog {
            version: SCHEMA_VERSION,
            items: vec![stale],
        };
        let err = save(&guard, &backlog).unwrap_err().to_string();
        assert!(err.contains("b-pen001"), "got {err}");
        assert!(err.contains("completed_at"), "must name the field: {err}");
        assert!(err.contains("(save)"), "must say which side refused: {err}");
        assert!(
            !backlog_path(ws.path()).exists(),
            "a refused save must not write anything"
        );

        let mut stale = item("b-hel001", Status::Held);
        stale.started_goal_at = Some(1_753_000_105_000);
        let backlog = Backlog {
            version: SCHEMA_VERSION,
            items: vec![stale],
        };
        let err = save(&guard, &backlog).unwrap_err().to_string();
        assert!(err.contains("b-hel001"), "got {err}");
        assert!(
            err.contains("started_goal_at"),
            "must name the field: {err}"
        );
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
        // Line 2 of the lockfile is the holder's pid, and naming it is the
        // whole point of writing it: "some other drover" sends the operator
        // hunting, "pid 41234" does not. Both bail arms contain "backlog.lock",
        // so only this assertion tells them apart.
        assert!(
            err.to_string().contains(&std::process::id().to_string()),
            "must name the holding pid, got: {err}"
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

    /// The mirror of [`backdate`]: an mtime in the future, as a restored
    /// backup, an rsync from a clock-ahead host or an NTP step-back leaves.
    #[cfg(unix)]
    fn future_date(path: &Path) {
        let ok = std::process::Command::new("touch")
            .args(["-t", "209901010000"])
            .arg(path)
            .status()
            .expect("touch")
            .success();
        assert!(ok, "touch must future-date {}", path.display());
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

        // Root — and most root-by-default CI containers — has DAC_OVERRIDE, so
        // a 0o555 directory does not actually block unlink there and `lock`
        // would succeed. Probe the assumption instead of asserting against it,
        // so the failure is never "unwrap_err on an Ok value" pointing at the
        // wrong property.
        let probe = dir.join("probe");
        std::fs::write(&probe, "").unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let unlink_is_blocked = std::fs::remove_file(&probe).is_err();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let _ = std::fs::remove_file(&probe);
        if !unlink_is_blocked {
            eprintln!("skipped: this user can unlink inside a 0o555 directory (root?)");
            return;
        }

        let path = lock_path(ws.path());
        let old = crate::util::now_ms() - LOCK_STALE_MS - 5_000;
        std::fs::write(&path, format!("{old}\n999999\n999999-1-0\n")).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();

        // Restore BEFORE asserting: an assertion that panics between the two
        // chmods would leave the TempDir unwritable.
        let outcome = lock(ws.path());
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let msg = format!(
            "{:#}",
            outcome.expect_err("a stale lock that cannot be removed must fail")
        );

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
            matches!(lock_age(&path), LockAge::Ms(age) if age > LOCK_STALE_MS),
            "a future stamp must fall through to mtime"
        );
        let guard = lock(ws.path()).unwrap();
        assert!(
            guard.broke_stale(),
            "a future-stamped lock must be breakable"
        );
    }

    /// The other half of decision item 6, which the mtime fallback does NOT
    /// solve: mtime is written from the same wall clock, and every scenario the
    /// fallback exists for — a restored backup, an rsync from a fast host, an
    /// NTP step-back — delivers a future mtime too. A negative age is never
    /// greater than LOCK_STALE_MS, so the lock would wedge the workspace
    /// forever while the message called it contention.
    #[test]
    #[cfg(unix)]
    fn a_future_mtimed_lock_is_a_loud_clock_skew_error() {
        let ws = tmp_workspace();
        std::fs::create_dir_all(crate::locks_dir(ws.path())).unwrap();
        let path = lock_path(ws.path());
        let future = crate::util::now_ms() + 86_400_000;
        std::fs::write(&path, format!("{future}\n999999\n999999-1-0\n")).unwrap();
        future_date(&path);

        assert_eq!(
            lock_age(&path),
            LockAge::FutureDated,
            "both clocks are unusable — this must not read as a young lock"
        );
        let err = lock(ws.path()).unwrap_err();
        let msg = format!("{err:#}");
        assert!(
            msg.contains("timestamped in the future") && msg.contains("delete it by hand"),
            "must name clock skew and the manual fix, got: {msg}"
        );
        assert!(
            !msg.contains("retry in a moment") && !msg.contains("locked by another drover"),
            "a permanently wedged lock must not be reported as contention, got: {msg}"
        );
        assert!(path.exists(), "a skewed lock must not be silently unlinked");
    }

    /// The lost race this lock used to punish permanently: a contender reaches
    /// the lockfile in the window between a live holder's `create_new` and its
    /// `write_all`, so the file exists with no body and its only witness is an
    /// mtime that can sit after the contender's own clock sample. That is
    /// contention — the retryable story — and must never produce the permanent
    /// "delete it by hand" verdict, which if obeyed manufactures the two-live-
    /// writers situation the lock exists to prevent.
    ///
    /// The fixture pins the state directly rather than racing for it: an empty
    /// lockfile whose mtime is unambiguously ahead of now.
    ///
    /// What this pins is the OBSERVATION path: `lock` must spend its whole
    /// retry budget on such a file instead of bailing on sight, because on
    /// sight it cannot tell a corpse from a holder mid-write. The elapsed-time
    /// assertion is the only witness to that — reinstating the skew bail in the
    /// observation path returns in microseconds and would otherwise be
    /// indistinguishable from the corpse verdict this now ends with (see
    /// [`lock_exhausted`], and `an_empty_future_dated_lockfile_is_a_corpse...`
    /// for the verdict itself).
    #[test]
    #[cfg(unix)]
    fn a_bodyless_lockfile_is_contention_not_a_skew_bail() {
        let ws = tmp_workspace();
        std::fs::create_dir_all(crate::locks_dir(ws.path())).unwrap();
        let path = lock_path(ws.path());
        std::fs::write(&path, "").unwrap();
        future_date(&path);
        assert_eq!(
            lock_age(&path),
            LockAge::FutureDated,
            "fixture: mtime is the only witness and it is ahead of now"
        );
        assert!(
            !lock_body_written(&path),
            "fixture: the holder has not written its body yet"
        );

        let started = std::time::Instant::now();
        let msg = format!(
            "{:#}",
            lock(ws.path()).expect_err("a held lockfile must not be acquired")
        );
        let elapsed = started.elapsed();

        // 49 sleeps of LOCK_RETRY_MS ≈ 1s; half of that is comfortably above
        // any bail-on-sight and comfortably below the real budget.
        assert!(
            elapsed >= std::time::Duration::from_millis(500),
            "a body-less lockfile must be retried as contention, not judged on \
             sight — `lock` returned after only {elapsed:?}"
        );
        assert!(
            !msg.contains("clock skew or a restored backup"),
            "the on-sight skew verdict must not be reached from a body-less \
             lockfile: {msg}"
        );
        assert!(
            msg.contains("still empty after the full retry budget")
                && msg.contains("delete it by hand"),
            "once the budget is spent an empty future-dated lock is a corpse the \
             operator must remove, got: {msg}"
        );
        assert!(
            !msg.contains("retry in a moment"),
            "a lock that can never stale-break must not be called transient, got: {msg}"
        );
        assert!(
            path.exists(),
            "the contended lockfile must be left exactly as its holder left it"
        );
    }

    /// The condition the previous fix widened into a permanently wrong message:
    /// a host crashes leaving a zero-length `backlog.lock` (delayed allocation
    /// truncates the body on an unclean shutdown) and reboots with its RTC
    /// behind the pre-crash clock. `now - mtime` stays negative until wall-clock
    /// catches up, so the lock can never be broken as stale — and "retry in a
    /// moment", repeated forever, leaves the operator with no way out.
    ///
    /// Both halves of the predicate are load-bearing, so both are pinned: a
    /// body-ful future-dated lockfile is the observation path's business, and a
    /// body-less back-dated one is ordinary contention that stale-breaking will
    /// clear on its own.
    #[test]
    #[cfg(unix)]
    fn an_empty_future_dated_lockfile_is_a_corpse_not_a_live_holder() {
        let ws = tmp_workspace();
        std::fs::create_dir_all(crate::locks_dir(ws.path())).unwrap();
        let path = lock_path(ws.path());

        std::fs::write(&path, "").unwrap();
        future_date(&path);
        let corpse = lock_exhausted(&path, false).to_string();
        assert!(
            corpse.contains("still empty after the full retry budget")
                && corpse.contains("delete it by hand"),
            "an empty lock the clock can never age must name the manual fix, got: {corpse}"
        );
        assert!(
            !corpse.contains("retry in a moment") && !corpse.contains("locked by another drover"),
            "a lock no retry can clear must not be reported as contention, got: {corpse}"
        );

        // Same verdict however we got here: a break that keeps being retaken
        // still cannot make an empty future-dated file transient.
        let broke = lock_exhausted(&path, true).to_string();
        assert!(
            broke.contains("delete it by hand") && !broke.contains("retry in a moment"),
            "the corpse verdict must outrank the retaken-break story, got: {broke}"
        );

        // A body-less lock whose mtime is in the PAST is ordinary contention:
        // stale-breaking reaches it, so nothing here is permanent.
        backdate(&path);
        let contended = lock_exhausted(&path, false).to_string();
        assert!(
            contended.contains("locked by another drover") && !contended.contains("still empty"),
            "a back-dated empty lock is breakable contention, got: {contended}"
        );

        // A lock with a body is never a corpse here — the observation path
        // already judged it, and at exhaustion it is a live holder to name.
        std::fs::write(&path, "1\n4242\n4242-1-0\n").unwrap();
        future_date(&path);
        let held = lock_exhausted(&path, false).to_string();
        assert!(
            held.contains("pid 4242") && !held.contains("still empty"),
            "a future-dated lock WITH a body is the observation path's story, got: {held}"
        );
    }

    /// The property that makes [`lock_body_written`] a different question from
    /// [`lock_token`], and the only fixture that separates them: a COMPLETE
    /// lockfile — bytes on disk, an unparseable stamp, no third line — as a
    /// pre-token drover or a hand-written fixture leaves it, future-dated.
    ///
    /// `lock_token` says `None` here, exactly as it does for a file with no
    /// bytes at all. Collapsing the predicate to `lock_token(..).is_some()`
    /// would therefore file this complete file under "the holder has not
    /// written its body yet" and hand it to the retry loop, spending the whole
    /// budget before reporting a corpse — when the evidence to judge it was on
    /// disk the moment it was first read.
    #[test]
    #[cfg(unix)]
    fn a_tokenless_lockfile_with_a_body_is_not_an_unwritten_one() {
        let ws = tmp_workspace();
        std::fs::create_dir_all(crate::locks_dir(ws.path())).unwrap();
        let path = lock_path(ws.path());
        std::fs::write(&path, "held by a pre-token drover\n4242\n").unwrap();
        future_date(&path);

        assert!(
            lock_token(&path).is_none(),
            "fixture: no third line, so the file is unattributable"
        );
        assert!(
            lock_body_written(&path),
            "fixture: a complete body IS on disk — that is the whole distinction"
        );
        assert_eq!(
            lock_age(&path),
            LockAge::FutureDated,
            "fixture: an unparseable stamp falls to an mtime that is ahead of now"
        );

        let started = std::time::Instant::now();
        let msg = format!(
            "{:#}",
            lock(ws.path()).expect_err("an unbreakable lock must not be acquired")
        );
        let elapsed = started.elapsed();
        assert!(
            msg.contains("clock skew or a restored backup") && msg.contains("delete it by hand"),
            "a complete future-dated lockfile is the on-sight skew verdict, got: {msg}"
        );
        assert!(
            elapsed < std::time::Duration::from_millis(500),
            "a file whose body is already on disk must be judged at once, not \
             after the retry budget — `lock` took {elapsed:?}"
        );
    }

    /// The other half of the same lost race, once the holder's body HAS landed:
    /// its stamp and its mtime are both written a hair after the contender
    /// sampled its clock. Sampling `now` before the reads made that read as two
    /// unusable clocks; a holder a few milliseconds ahead is not a time
    /// traveller.
    ///
    /// The lead has to outlast the scheduler, not just the syscall. `lock_age`
    /// samples the clock AFTER its reads, so every millisecond that elapses
    /// between this fixture and that sample eats into the lead — and under a
    /// loaded parallel `cargo test` that is easily tens of milliseconds. A lead
    /// too short is a test that measures the machine: the file stops looking
    /// ahead at all, `LOCK_FUTURE_TOLERANCE_MS` is never consulted, and the
    /// assertion below passes for the wrong reason. 200ms survives a loaded run
    /// while staying an order of magnitude under the tolerance, so the test
    /// proves the tolerance is applied without pinning its exact value.
    #[test]
    fn a_lockfile_stamped_a_hair_ahead_is_not_clock_skew() {
        const LEAD_MS: u64 = 200;
        let ws = tmp_workspace();
        std::fs::create_dir_all(crate::locks_dir(ws.path())).unwrap();
        let path = lock_path(ws.path());
        let ahead = crate::util::now_ms() + LEAD_MS as i64;
        std::fs::write(&path, format!("{ahead}\n4242\n4242-1-0\n")).unwrap();
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_modified(std::time::SystemTime::now() + std::time::Duration::from_millis(LEAD_MS))
            .expect("set mtime");
        drop(file);

        assert!(
            matches!(lock_age(&path), LockAge::Ms(age) if (0..LOCK_STALE_MS).contains(&age)),
            "a holder a few ms ahead is a young lock, got {:?}",
            lock_age(&path)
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
            matches!(lock_age(&path), LockAge::Ms(age) if age > LOCK_STALE_MS),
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

        // An absent or blank third line is deliberately `None`, not `Some("")`:
        // pre-token and fixture-written lockfiles must not alias each other by
        // both carrying the empty token. Without this, two such lockfiles
        // compare equal and a guard would "own" a lockfile it never wrote.
        std::fs::write(&path, "1\n2\n\n").unwrap();
        assert!(lock_token(&path).is_none(), "a blank token line is None");
        assert!(
            !guard.owns_lock(),
            "a tokenless lockfile is owned by nobody"
        );
        std::fs::write(&path, "1\n2\n   \n").unwrap();
        assert!(
            lock_token(&path).is_none(),
            "a whitespace token line is None"
        );
        assert!(
            !guard.owns_lock(),
            "a tokenless lockfile is owned by nobody"
        );
        std::fs::write(&path, "1\n2\n").unwrap();
        assert!(lock_token(&path).is_none(), "a missing token line is None");

        std::fs::remove_file(&path).unwrap();
        assert!(!guard.owns_lock(), "a vanished lock is not owned either");
    }

    /// Decision item 5's tolerated case, which no test reached through `lock`:
    /// another breaker unlinking the same stale lockfile first is a benign lost
    /// race, not a filesystem fault. Reporting it would tell the operator to
    /// hand-delete a file that is already gone.
    #[test]
    fn a_lock_already_removed_by_another_breaker_is_not_an_error() {
        let ws = tmp_workspace();
        std::fs::create_dir_all(crate::locks_dir(ws.path())).unwrap();
        break_stale_lock(&lock_path(ws.path())).expect("NotFound must be tolerated");

        let path = lock_path(ws.path());
        std::fs::write(&path, "1\n2\n3\n").unwrap();
        break_stale_lock(&path).expect("an existing lockfile must be removed");
        assert!(!path.exists(), "the break must actually unlink it");
    }

    /// The three exhaustion stories `lock` can tell. Only the live-holder arm
    /// is reachable end-to-end without a second process, so the message
    /// construction is asserted directly.
    #[test]
    fn lock_exhaustion_distinguishes_its_three_operator_stories() {
        let ws = tmp_workspace();
        std::fs::create_dir_all(crate::locks_dir(ws.path())).unwrap();
        let path = lock_path(ws.path());
        std::fs::write(&path, "1\n41234\ntok-1\n").unwrap();

        // Broken-then-retaken is NOT a live holder: never name a pid we no
        // longer believe in, and never tell the operator to delete a lockfile
        // that a live writer has since created.
        let broke = lock_exhausted(&path, true).to_string();
        assert!(
            broke.contains("broken but") && broke.contains("immediately retaken"),
            "a retaken break must say so, got: {broke}"
        );
        assert!(
            !broke.contains("41234"),
            "must not attribute the lock to the pid it broke, got: {broke}"
        );

        let held = lock_exhausted(&path, false).to_string();
        assert!(
            held.contains("pid 41234") && held.contains("delete that file"),
            "a live holder must be named by pid, got: {held}"
        );

        // A lockfile with no pid line: no invented attribution.
        std::fs::write(&path, "1\n").unwrap();
        let anon = lock_exhausted(&path, false).to_string();
        assert!(
            anon.contains("another drover process") && !anon.contains("pid "),
            "an unattributable lock must not claim a pid, got: {anon}"
        );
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

        // Both halves of the name filter must be load-bearing, and only a
        // BACK-DATED bystander proves it: a fresh one is protected by the age
        // floor alone, so the filter could be deleted outright and this test
        // would stay green. `.drover/herd.db` is exactly the long-lived file
        // whose mtime is routinely older than LOCK_STALE_MS in production —
        // a widened filter would delete the herd database on the first
        // `backlog add`.
        let unrelated = dir.join("herd.db");
        std::fs::write(&unrelated, "keep me").unwrap();
        backdate(&unrelated);
        // Matches the `backlog.yml.` prefix but is not a temp: this is what
        // makes the `.tmp` suffix half of the filter load-bearing.
        let sibling = dir.join(format!("{BACKLOG_FILE}.bak"));
        std::fs::write(&sibling, "hand-made backup").unwrap();
        backdate(&sibling);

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
        assert_eq!(
            std::fs::read_to_string(&unrelated).unwrap(),
            "keep me",
            "the sweep must not touch the herd database"
        );
        assert!(
            sibling.exists(),
            "a non-temp backlog.yml sibling must survive the sweep"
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
    /// writing its temp* and asserts the committed file is byte-identical: an
    /// implementation that writes directly to `backlog.yml` fails this.
    ///
    /// That discriminates against an in-place truncating write and nothing
    /// else — a `copy(tmp, path)` + `remove_file(tmp)` commit passes it while
    /// still truncating the real file mid-write. BACK-N05's actual atomicity
    /// requirement is asserted by
    /// [`a_commit_swaps_the_inode_so_it_is_a_rename_not_a_copy`].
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

    /// BACK-N05's atomicity requirement, which nothing in the phase asserted: a
    /// killed writer must leave the old file or the new one, never a truncated
    /// one. Only a rename can satisfy that, and a rename swaps the inode while
    /// every in-place commit (`copy`, truncate-then-write) keeps it. One
    /// assertion, and it kills them all.
    #[test]
    #[cfg(unix)]
    fn a_commit_swaps_the_inode_so_it_is_a_rename_not_a_copy() {
        use std::os::unix::fs::MetadataExt;
        let ws = tmp_workspace();
        let guard = lock(ws.path()).unwrap();
        let path = backlog_path(ws.path());
        let mut backlog = Backlog {
            version: SCHEMA_VERSION,
            items: vec![item("b-ino001", Status::Pending)],
        };
        save(&guard, &backlog).unwrap();
        let before = std::fs::metadata(&path).unwrap().ino();

        backlog.items.push(item("b-ino002", Status::Pending));
        save(&guard, &backlog).unwrap();
        let after = std::fs::metadata(&path).unwrap().ino();

        assert_ne!(
            before, after,
            "a commit must REPLACE backlog.yml by rename; an unchanged inode \
             means the bytes were written into the live file, which a crash \
             would leave truncated"
        );
        assert_eq!(load(&guard).unwrap().items.len(), 2);
    }

    /// Decision item 7's other two cleanup paths. The ownership-refusal path is
    /// covered by `a_displaced_writer_refuses_to_commit_and_says_so`; this is
    /// the rename path, where the temp write SUCCEEDS and only the commit
    /// fails. Without it, deleting `save`'s `remove_file` on that arm reopens
    /// unbounded orphan accumulation with the whole suite still green.
    #[test]
    fn a_save_whose_rename_fails_still_removes_its_temp() {
        let ws = tmp_workspace();
        let guard = lock(ws.path()).unwrap();
        let path = backlog_path(ws.path());

        // A non-empty DIRECTORY where backlog.yml belongs: `File::create` on
        // the temp still succeeds, `write_all`/`sync_all` still succeed, and
        // only `rename(file → dir)` fails. No other trap reaches this arm.
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("occupant"), "in the way").unwrap();

        let err = save(
            &guard,
            &Backlog {
                version: SCHEMA_VERSION,
                items: vec![item("b-ren001", Status::Pending)],
            },
        )
        .unwrap_err();
        assert!(
            format!("{err:#}").contains("failed to commit"),
            "must fail at the commit, not earlier, got: {err:#}"
        );
        assert!(
            !save_tmp_path(&guard).exists(),
            "a save whose rename failed must not leave its temp behind"
        );
    }

    /// `save`'s refusal must not diagnose a cause it did not observe.
    /// `owns_lock` is false for two different states, and drover's own
    /// contention message tells operators to delete the lockfile by hand — so
    /// "broken as stale" sends an operator who followed that advice looking for
    /// a second drover process that does not exist.
    #[test]
    fn a_removed_lockfile_is_reported_as_removed_not_as_a_stale_break() {
        let ws = tmp_workspace();
        let guard = lock(ws.path()).unwrap();
        std::fs::remove_file(lock_path(ws.path())).unwrap();

        let err = save(
            &guard,
            &Backlog {
                version: SCHEMA_VERSION,
                items: vec![item("b-gon001", Status::Pending)],
            },
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("no longer exists") && err.contains("nothing was written"),
            "must report the lockfile as removed, got: {err}"
        );
        assert!(
            !err.contains("broken as stale"),
            "must not claim a stale break that never happened, got: {err}"
        );
        assert!(
            !backlog_path(ws.path()).exists(),
            "a refused save must still write nothing"
        );
        assert!(
            !save_tmp_path(&guard).exists(),
            "a refused save must not leave its temp behind"
        );
    }

    /// `check_unique_ids`'s doc claims drover can never write a file its own
    /// loader refuses, so `save` must mirror every one of `parse`'s refusals
    /// (`check_writable` is the list). This covers the schema version: writing
    /// a future one round-trips into a `load` failure that wedges the
    /// workspace with a file drover itself produced.
    #[test]
    fn save_refuses_a_schema_version_its_own_loader_would_refuse() {
        let ws = tmp_workspace();
        let guard = lock(ws.path()).unwrap();
        let err = save(
            &guard,
            &Backlog {
                version: SCHEMA_VERSION + 1,
                items: vec![item("b-ver001", Status::Pending)],
            },
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains(&(SCHEMA_VERSION + 1).to_string()),
            "must name the version it refused, got: {err}"
        );
        assert!(
            !backlog_path(ws.path()).exists(),
            "a refused save must not write anything"
        );
        assert!(
            !save_tmp_path(&guard).exists(),
            "a refused save must not leave a temp behind"
        );
    }

    fn backlog_of(rows: &[(&str, Status)]) -> Backlog {
        Backlog {
            version: SCHEMA_VERSION,
            items: rows.iter().map(|(id, s)| item(id, *s)).collect(),
        }
    }

    fn ids(backlog: &Backlog) -> Vec<&str> {
        backlog.items.iter().map(|i| i.id.as_str()).collect()
    }

    #[test]
    fn active_and_find_locate_items() {
        let backlog = backlog_of(&[
            ("b-done01", Status::Done),
            ("b-act001", Status::Active),
            ("b-pen001", Status::Pending),
        ]);
        assert_eq!(backlog.active().unwrap().id, "b-act001");
        assert_eq!(backlog.find("b-pen001").unwrap().status, Status::Pending);
        assert!(backlog.find("b-nope00").is_none());

        let mut empty = backlog_of(&[("b-pen001", Status::Pending)]);
        assert!(empty.active().is_none());
        empty.find_mut("b-pen001").unwrap().title = "renamed".to_string();
        assert_eq!(empty.find("b-pen001").unwrap().title, "renamed");
        assert!(empty.find_mut("b-nope00").is_none());
    }

    /// `active()`, `settle_active()` and `stamp_active()` all take the FIRST
    /// active item in file order, and three docs rest on that word: `active`'s
    /// ("a backlog so mutated is refused at `save`, after `active()` has
    /// already reported only the first of them") and `check_single_active`'s
    /// (the second active item "is silently settled on another's summary").
    /// A backlog with two active items cannot come from `parse` — it is built
    /// here through the escape hatches `active`'s doc names as deliberately
    /// unguarded (`push`, `find_mut`), which is exactly the state those docs
    /// describe.
    #[test]
    fn the_active_trio_all_take_the_first_active_item_in_file_order() {
        let mut two = backlog_of(&[("b-act001", Status::Active), ("b-pen001", Status::Pending)]);
        two.push(item("b-act002", Status::Active));

        assert_eq!(
            two.active().unwrap().id,
            "b-act001",
            "the FIRST active item, not the last"
        );

        two.stamp_active(300);
        assert_eq!(two.find("b-act001").unwrap().started_goal_at, Some(300));
        assert_eq!(
            two.find("b-act002").unwrap().started_goal_at,
            None,
            "the second active item is not stamped — it is left holding nothing"
        );

        assert_eq!(
            two.settle_active(Some("summary for the first"), 200)
                .as_deref(),
            Some("b-act001"),
            "settle takes the first too, which is why a second one is settled \
             on another item's summary rather than rejected"
        );
        assert_eq!(two.find("b-act002").unwrap().status, Status::Active);

        // And the state is refused on the way out, after `active()` has
        // already reported only the first of them.
        two.push(item("b-act003", Status::Active));
        let err = check_writable(&two, Path::new("/ws/.drover/backlog.yml"))
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("b-act002") && err.contains("b-act003"),
            "got: {err}"
        );
    }

    #[test]
    fn push_appends_at_the_end() {
        let mut backlog = backlog_of(&[("b-one001", Status::Pending)]);
        backlog.push(item("b-two002", Status::Pending));
        assert_eq!(ids(&backlog), vec!["b-one001", "b-two002"]);
    }

    #[test]
    fn remove_deletes_and_refuses_the_active_item() {
        let mut backlog = backlog_of(&[
            ("b-pen001", Status::Pending),
            ("b-act001", Status::Active),
            ("b-pen002", Status::Pending),
        ]);
        backlog.remove("b-pen001").unwrap();
        assert_eq!(ids(&backlog), vec!["b-act001", "b-pen002"]);

        let err = backlog.remove("b-act001").unwrap_err().to_string();
        assert!(err.contains("b-act001"), "got {err}");
        assert!(
            err.contains("goal done"),
            "must point at `goal done`: {err}"
        );
        assert!(err.contains("backlog next"), "got {err}");
        assert!(err.contains("backlog release"), "got {err}");
        assert_eq!(ids(&backlog), vec!["b-act001", "b-pen002"]);

        let err = backlog.remove("b-nope00").unwrap_err().to_string();
        assert!(err.contains("b-nope00"), "got {err}");
    }

    #[test]
    fn move_to_reorders_and_clamps_past_the_end() {
        let mut backlog = backlog_of(&[
            ("b-aaa001", Status::Pending),
            ("b-bbb002", Status::Pending),
            ("b-ccc003", Status::Pending),
        ]);
        backlog.move_to("b-ccc003", 0).unwrap();
        assert_eq!(ids(&backlog), vec!["b-ccc003", "b-aaa001", "b-bbb002"]);

        backlog.move_to("b-ccc003", 99).unwrap();
        assert_eq!(ids(&backlog), vec!["b-aaa001", "b-bbb002", "b-ccc003"]);

        backlog.move_to("b-bbb002", 1).unwrap();
        assert_eq!(ids(&backlog), vec!["b-aaa001", "b-bbb002", "b-ccc003"]);

        let err = backlog.move_to("b-nope00", 0).unwrap_err().to_string();
        assert!(err.contains("b-nope00"), "got {err}");
    }

    #[test]
    fn set_status_flips_and_refuses_holding_the_active_item() {
        let mut backlog =
            backlog_of(&[("b-pen001", Status::Pending), ("b-act001", Status::Active)]);
        backlog.set_status("b-pen001", Status::Held).unwrap();
        assert_eq!(backlog.find("b-pen001").unwrap().status, Status::Held);
        backlog.set_status("b-pen001", Status::Pending).unwrap();
        assert_eq!(backlog.find("b-pen001").unwrap().status, Status::Pending);

        let err = backlog
            .set_status("b-act001", Status::Held)
            .unwrap_err()
            .to_string();
        assert!(err.contains("backlog release"), "got {err}");
        assert_eq!(backlog.find("b-act001").unwrap().status, Status::Active);

        let err = backlog
            .set_status("b-nope00", Status::Held)
            .unwrap_err()
            .to_string();
        assert!(err.contains("b-nope00"), "got {err}");
    }

    #[test]
    fn set_status_refuses_walking_the_active_item_off_active() {
        let mut backlog = backlog_of(&[("b-act001", Status::Active)]);
        backlog.find_mut("b-act001").unwrap().started_goal_at = Some(1_753_000_105_000);

        // `backlog resume <id>` is set_status(.., Pending); on the active item
        // it must NOT produce a pending item still carrying the stamp.
        let err = backlog
            .set_status("b-act001", Status::Pending)
            .unwrap_err()
            .to_string();
        assert!(err.contains("backlog release"), "got {err}");
        let unchanged = backlog.find("b-act001").unwrap();
        assert_eq!(unchanged.status, Status::Active);
        assert_eq!(unchanged.started_goal_at, Some(1_753_000_105_000));

        // Settling is settle_active's job, not set_status's — refused both as
        // a departure from `active` and as a `Done` target.
        assert!(backlog.set_status("b-act001", Status::Done).is_err());
        assert_eq!(backlog.find("b-act001").unwrap().status, Status::Active);

        // Re-asserting `active` on an already-active item is a harmless no-op.
        backlog.set_status("b-act001", Status::Active).unwrap();
        assert_eq!(
            backlog.find("b-act001").unwrap().started_goal_at,
            Some(1_753_000_105_000)
        );
    }

    #[test]
    fn set_status_refuses_a_second_active_item() {
        // `active()` documents at most one active item, and `settle_active` /
        // `stamp_active` take the FIRST one, so a second is silent corruption:
        // settle/stamp would land on the wrong row.
        let mut backlog =
            backlog_of(&[("b-act001", Status::Active), ("b-pen001", Status::Pending)]);
        backlog.find_mut("b-act001").unwrap().started_goal_at = Some(1_753_000_105_000);

        let err = backlog
            .set_status("b-pen001", Status::Active)
            .unwrap_err()
            .to_string();
        assert!(err.contains("b-pen001"), "must name the refused id: {err}");
        assert!(
            err.contains("b-act001"),
            "must name the item already active: {err}"
        );
        assert_eq!(backlog.find("b-pen001").unwrap().status, Status::Pending);
        assert_eq!(backlog.active().unwrap().id, "b-act001");

        // With nothing active the same call succeeds.
        backlog.release("b-act001").unwrap();
        backlog.set_status("b-pen001", Status::Active).unwrap();
        assert_eq!(backlog.active().unwrap().id, "b-pen001");
    }

    #[test]
    fn set_status_off_done_drops_the_settlement_fields() {
        // `backlog resume <a-done-item>` is set_status(id, Pending) with no
        // source-status precondition: the re-queued item must not carry the
        // previous run's completion stamp or summary (BACK-F02).
        let mut backlog = backlog_of(&[("b-done01", Status::Done), ("b-pen001", Status::Pending)]);
        {
            let done = backlog.find_mut("b-done01").unwrap();
            done.completed_at = Some(1_753_003_600_000);
            done.result = Some("shipped the parser".to_string());
        }

        backlog.set_status("b-done01", Status::Pending).unwrap();
        let resumed = backlog.find("b-done01").unwrap();
        assert_eq!(resumed.status, Status::Pending);
        assert_eq!(
            resumed.completed_at, None,
            "completed_at belongs to a settled item only (BACK-F02)"
        );
        assert_eq!(
            resumed.result, None,
            "a re-queued item must not advertise the previous run's summary"
        );

        // Done -> Held drops them too, and start_next_pending is self-healing
        // for a hand-edited pending row that kept them.
        let mut backlog = backlog_of(&[("b-done01", Status::Done)]);
        {
            let done = backlog.find_mut("b-done01").unwrap();
            done.completed_at = Some(1_753_003_600_000);
            done.result = Some("shipped the parser".to_string());
        }
        backlog.set_status("b-done01", Status::Held).unwrap();
        assert_eq!(backlog.find("b-done01").unwrap().completed_at, None);
        assert_eq!(backlog.find("b-done01").unwrap().result, None);

        let mut backlog = backlog_of(&[("b-pen001", Status::Pending)]);
        {
            let pending = backlog.find_mut("b-pen001").unwrap();
            pending.started_goal_at = Some(1_753_000_105_000);
            pending.completed_at = Some(1_753_003_600_000);
            pending.result = Some("a previous run".to_string());
        }
        let started = backlog.start_next_pending().expect("a pending item");
        assert_eq!(started.started_goal_at, None, "returned clone: {started:?}");
        assert_eq!(started.completed_at, None, "returned clone: {started:?}");
        assert_eq!(started.result, None, "returned clone: {started:?}");
        let active = backlog.active().unwrap();
        assert_eq!(
            active.started_goal_at, None,
            "the stamp belongs to the goal about to be set, not the last one"
        );
        assert_eq!(active.completed_at, None);
        assert_eq!(active.result, None);
    }

    /// #15: settling stamps a `completed_at` and `set_status` has none to
    /// supply, so recording a completion here would record one with no time.
    /// (Not because the row would be illegal — BACK-F02 pins the settlement
    /// fields to `done` in one direction only.)
    #[test]
    fn set_status_refuses_done_outright() {
        let mut backlog = backlog_of(&[("b-pen001", Status::Pending)]);
        let err = backlog
            .set_status("b-pen001", Status::Done)
            .unwrap_err()
            .to_string();
        assert!(err.contains("b-pen001"), "got {err}");
        assert!(
            err.contains("settle_active") || err.contains("goal done"),
            "must direct the caller to the only method that can settle: {err}"
        );
        let untouched = backlog.find("b-pen001").unwrap();
        assert_eq!(
            *untouched,
            item("b-pen001", Status::Pending),
            "a refused write must leave the whole row exactly as it found it"
        );

        // The refusal is a POLICY error, so it must not pre-empt the lookup: an
        // id that does not exist is reported as such whatever status was asked
        // for, or `backlog resume b-typo` would answer with a lecture about
        // settlement instead of "no such item".
        let err = backlog
            .set_status("b-typo00", Status::Done)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("no backlog item with id b-typo00"),
            "an unknown id outranks the settlement policy: {err}"
        );

        // Even re-asserting `done` on an item that is already `done` is
        // refused: the settlement fields have exactly one writer.
        let mut backlog = backlog_of(&[("b-done01", Status::Done)]);
        {
            let done = backlog.find_mut("b-done01").unwrap();
            done.completed_at = Some(1_753_003_600_000);
            done.result = Some("shipped the parser".to_string());
        }
        assert!(backlog.set_status("b-done01", Status::Done).is_err());
        let unchanged = backlog.find("b-done01").unwrap();
        assert_eq!(unchanged.status, Status::Done);
        assert_eq!(unchanged.completed_at, Some(1_753_003_600_000));
        assert_eq!(unchanged.result.as_deref(), Some("shipped the parser"));
    }

    /// #3: the two routes into `Active` must agree. `started_goal_at` is the
    /// D5a ownership link Task 10 compares against `meta["goal_set_at"]`, so an
    /// item promoted with a previous goal's stamp is a correctness bug in the
    /// feed pass, not cosmetics.
    #[test]
    fn set_status_into_active_clears_a_stale_stamp() {
        let mut backlog = backlog_of(&[("b-pen001", Status::Pending)]);
        backlog.find_mut("b-pen001").unwrap().started_goal_at = Some(999);

        backlog.set_status("b-pen001", Status::Active).unwrap();
        let promoted = backlog.find("b-pen001").unwrap();
        assert_eq!(promoted.status, Status::Active);
        assert_eq!(
            promoted.started_goal_at, None,
            "the stamp is written by stamp_active once the goal is set"
        );

        // Side by side with the other route into `active`, which has always
        // cleared it — the asymmetry is what this pins. Both sides are pinned
        // to the VALUE, not to each other: a symmetric comparison passes when
        // both routes regress together, which is the shape of assertion this
        // module has already lost review rounds to.
        let mut other = backlog_of(&[("b-pen001", Status::Pending)]);
        other.find_mut("b-pen001").unwrap().started_goal_at = Some(999);
        let started = other.start_next_pending().expect("a pending item");
        assert_eq!(started.started_goal_at, None);
        assert_eq!(promoted.started_goal_at, None);
    }

    /// The ONE route through `set_status` that does not reach the seam, and
    /// the reason it must not: `set_status(id, status)` where the item already
    /// holds `status` returns before [`clear_fields_foreign_to`], so it heals
    /// nothing. Routing it through the seam instead would wipe the LIVE active
    /// item's `started_goal_at` — the D5a ownership link — on a harmless
    /// re-assert, turning a no-op into a lost goal↔item link. The seam's doc
    /// says so; this pins it so the doc and the code cannot drift apart again.
    #[test]
    fn a_no_op_status_write_returns_before_the_seam_and_heals_nothing() {
        // The reason the early return exists: re-asserting `active` on the
        // item that already holds the slot keeps its stamp.
        let mut backlog = backlog_of(&[("b-act001", Status::Active)]);
        backlog.find_mut("b-act001").unwrap().started_goal_at = Some(1_753_000_105_000);
        backlog.set_status("b-act001", Status::Active).unwrap();
        assert_eq!(
            backlog.find("b-act001").unwrap().started_goal_at,
            Some(1_753_000_105_000),
            "a re-assert must not cost the active item its D5a stamp"
        );

        // The price of that, stated rather than discovered: a hand-mutated row
        // re-asserted at its own status is left exactly as it was. The file
        // boundary is what refuses this shape, not `set_status`.
        let mut backlog = backlog_of(&[("b-pen001", Status::Pending)]);
        {
            let row = backlog.find_mut("b-pen001").unwrap();
            row.completed_at = Some(1_753_003_600_000);
            row.result = Some("from a previous run".to_string());
        }
        backlog.set_status("b-pen001", Status::Pending).unwrap();
        let unhealed = backlog.find("b-pen001").unwrap();
        assert_eq!(
            unhealed.completed_at,
            Some(1_753_003_600_000),
            "the no-op route does not self-heal — the doc must not claim it does"
        );
        assert_eq!(unhealed.result.as_deref(), Some("from a previous run"));
        assert!(
            check_writable(&backlog, Path::new("/ws/.drover/backlog.yml")).is_err(),
            "and the file boundary is what catches it instead"
        );
    }

    /// The seam's `Done` arm, which no mutation route reaches (`set_status`
    /// refuses `Done` and `settle_active` writes the settlement fields itself):
    /// entering `done` keeps them, entering anything else drops them.
    #[test]
    fn clearing_for_done_keeps_the_settlement_fields_and_drops_the_stamp() {
        let mut done = item("b-don001", Status::Done);
        done.started_goal_at = Some(1_753_000_105_000);
        done.completed_at = Some(1_753_003_600_000);
        done.result = Some("shipped it".to_string());

        clear_fields_foreign_to(&mut done, Status::Done);
        assert_eq!(
            done.started_goal_at, None,
            "the stamp is carried only while active (BACK-F02)"
        );
        assert_eq!(done.completed_at, Some(1_753_003_600_000));
        assert_eq!(done.result.as_deref(), Some("shipped it"));

        for status in [Status::Pending, Status::Active, Status::Held] {
            let mut item = item("b-don001", Status::Done);
            item.started_goal_at = Some(1_753_000_105_000);
            item.completed_at = Some(1_753_003_600_000);
            item.result = Some("shipped it".to_string());
            clear_fields_foreign_to(&mut item, status);
            assert_eq!(item.started_goal_at, None, "{status}");
            assert_eq!(item.completed_at, None, "{status}");
            assert_eq!(item.result, None, "{status}");
        }
    }

    #[test]
    fn start_next_pending_refuses_while_an_item_is_active() {
        // Task 10's D5a-mismatch branch leaves the active item unsettled;
        // promoting behind it would produce two active items.
        let mut backlog =
            backlog_of(&[("b-act001", Status::Active), ("b-pen001", Status::Pending)]);
        backlog.find_mut("b-act001").unwrap().started_goal_at = Some(1_753_000_105_000);

        assert!(
            backlog.start_next_pending().is_none(),
            "an already-active backlog has nothing to start"
        );
        assert_eq!(backlog.find("b-pen001").unwrap().status, Status::Pending);
        assert_eq!(backlog.active().unwrap().id, "b-act001");
        assert_eq!(
            backlog.active().unwrap().started_goal_at,
            Some(1_753_000_105_000),
            "the refusal must not touch the live item"
        );

        // Settling first is what unblocks the start (the pass sequence).
        backlog.settle_active(Some("shipped the parser"), 1_753_003_600_000);
        assert_eq!(
            backlog.start_next_pending().map(|i| i.id).as_deref(),
            Some("b-pen001")
        );
    }

    #[test]
    fn release_returns_active_to_pending_and_clears_the_stamp() {
        let mut backlog = backlog_of(&[("b-act001", Status::Active)]);
        {
            // Seeded FIRST: against the all-`None` `item()` fixture the two
            // assertions below cannot observe a write (#10).
            let active = backlog.find_mut("b-act001").unwrap();
            active.started_goal_at = Some(1_753_000_105_000);
            active.completed_at = Some(1_753_003_600_000);
            active.result = Some("the previous run".to_string());
        }

        backlog.release("b-act001").unwrap();
        let released = backlog.find("b-act001").unwrap();
        assert_eq!(released.status, Status::Pending);
        assert_eq!(released.started_goal_at, None);
        assert_eq!(
            released.result, None,
            "release must never settle on a foreign goal_summary (D5)"
        );
        assert_eq!(released.completed_at, None);
    }

    #[test]
    fn release_refuses_a_non_active_item() {
        let mut backlog = backlog_of(&[("b-pen001", Status::Pending)]);
        let err = backlog.release("b-pen001").unwrap_err().to_string();
        assert!(err.contains("b-pen001"), "got {err}");
        assert!(err.contains("pending"), "must name the status, got {err}");
        assert_eq!(backlog.find("b-pen001").unwrap().status, Status::Pending);

        // The message interpolates `item.status`, so each status is its own
        // case — `pending` alone would not catch a status-specific regression.
        let mut backlog = backlog_of(&[("b-hel001", Status::Held), ("b-don001", Status::Done)]);
        let err = backlog.release("b-hel001").unwrap_err().to_string();
        assert!(err.contains("b-hel001"), "got {err}");
        assert!(err.contains("held"), "must name the status, got {err}");
        assert_eq!(backlog.find("b-hel001").unwrap().status, Status::Held);

        let err = backlog.release("b-don001").unwrap_err().to_string();
        assert!(err.contains("b-don001"), "got {err}");
        assert!(err.contains("done"), "must name the status, got {err}");
        assert_eq!(backlog.find("b-don001").unwrap().status, Status::Done);

        let err = backlog.release("b-nope00").unwrap_err().to_string();
        assert!(err.contains("b-nope00"), "got {err}");
    }

    #[test]
    fn settle_active_records_result_and_clears_the_stamp() {
        let mut backlog = backlog_of(&[
            ("b-done01", Status::Done),
            ("b-act001", Status::Active),
            ("b-pen001", Status::Pending),
        ]);
        backlog.find_mut("b-act001").unwrap().started_goal_at = Some(1_753_000_105_000);

        let settled = backlog.settle_active(Some("shipped the parser"), 1_753_003_600_000);
        assert_eq!(settled.as_deref(), Some("b-act001"));

        let item = backlog.find("b-act001").unwrap();
        assert_eq!(item.status, Status::Done);
        assert_eq!(item.result.as_deref(), Some("shipped the parser"));
        assert_eq!(item.completed_at, Some(1_753_003_600_000));
        assert_eq!(
            item.started_goal_at, None,
            "started_goal_at is carried only while active (BACK-F02)"
        );
        assert!(backlog.active().is_none());
        assert_eq!(
            backlog.find("b-pen001").unwrap().status,
            Status::Pending,
            "settling must not touch the queue behind it"
        );
    }

    #[test]
    fn settle_active_accepts_no_summary_and_is_none_without_an_active_item() {
        let mut backlog = backlog_of(&[("b-act001", Status::Active)]);
        // The fixture leaves every optional field `None`, so asserting `None`
        // after the call would observe the fixture, not the write. Seed the
        // fields a previous run would have left behind.
        {
            let active = backlog.find_mut("b-act001").unwrap();
            active.started_goal_at = Some(1_753_000_105_000);
            active.completed_at = Some(1_753_003_600_000);
            active.result = Some("a previous run".to_string());
        }
        assert_eq!(backlog.settle_active(None, 42).as_deref(), Some("b-act001"));
        assert_eq!(
            backlog.find("b-act001").unwrap().result,
            None,
            "no summary must CLEAR a stale result, not leave it standing"
        );
        assert_eq!(backlog.find("b-act001").unwrap().completed_at, Some(42));
        assert_eq!(backlog.find("b-act001").unwrap().started_goal_at, None);

        // Nothing active any more — a second settle is a no-op.
        assert_eq!(backlog.settle_active(Some("x"), 43), None);
        assert_eq!(backlog.find("b-act001").unwrap().completed_at, Some(42));
    }

    #[test]
    fn start_next_pending_skips_held_and_done() {
        let mut backlog = backlog_of(&[
            ("b-done01", Status::Done),
            ("b-held01", Status::Held),
            ("b-pen001", Status::Pending),
            ("b-pen002", Status::Pending),
        ]);
        // Seeded, so the "cleared afterwards" assertions below observe a write
        // rather than the fixture's own `None`: a row hand-edited out of phase
        // is exactly what the seam exists to normalise on the way into
        // `active`.
        {
            let stale = backlog.find_mut("b-pen001").unwrap();
            stale.started_goal_at = Some(999);
            stale.completed_at = Some(1_753_003_600_000);
            stale.result = Some("from a previous run".to_string());
        }
        let started = backlog.start_next_pending().expect("a pending item");
        assert_eq!(started.id, "b-pen001");
        assert_eq!(
            started.status,
            Status::Active,
            "the returned clone must already read as active"
        );
        assert_eq!(started.title, "title for b-pen001");
        assert_eq!(started.body, "body for b-pen001");
        assert_eq!(started.mode, "plan");
        assert_eq!(started.started_goal_at, None, "stamped only after briefing");
        assert_eq!(started.completed_at, None, "a previous run's settlement");
        assert_eq!(started.result, None, "…must not ride into the new one");

        assert_eq!(backlog.active().unwrap().id, "b-pen001");
        assert_eq!(
            backlog.find("b-held01").unwrap().status,
            Status::Held,
            "held items are never started (D8)"
        );
        assert_eq!(backlog.find("b-pen002").unwrap().status, Status::Pending);
    }

    #[test]
    fn start_next_pending_is_none_when_only_held_or_done_remain() {
        let mut backlog = backlog_of(&[("b-done01", Status::Done), ("b-held01", Status::Held)]);
        assert!(backlog.start_next_pending().is_none());
        assert!(backlog.active().is_none());
        assert!(Backlog {
            version: SCHEMA_VERSION,
            items: Vec::new(),
        }
        .start_next_pending()
        .is_none());
    }

    #[test]
    fn stamp_active_writes_started_goal_at_and_no_ops_without_one() {
        let mut backlog = backlog_of(&[("b-pen001", Status::Pending)]);
        backlog.stamp_active(1_753_000_105_000);
        assert_eq!(
            backlog.find("b-pen001").unwrap().started_goal_at,
            None,
            "no active item means nothing to stamp"
        );

        backlog.start_next_pending().unwrap();
        backlog.stamp_active(1_753_000_105_000);
        assert_eq!(
            backlog.active().unwrap().started_goal_at,
            Some(1_753_000_105_000)
        );
        // Re-stamping (the `up` resume, BACK-F11) overwrites.
        backlog.stamp_active(1_753_009_999_000);
        assert_eq!(
            backlog.active().unwrap().started_goal_at,
            Some(1_753_009_999_000)
        );
    }

    #[test]
    fn settle_then_start_is_the_pass_sequence() {
        let mut backlog =
            backlog_of(&[("b-act001", Status::Active), ("b-pen001", Status::Pending)]);
        backlog.find_mut("b-act001").unwrap().started_goal_at = Some(100);
        // Seeded so the `result`/`completed_at` assertions on the item that
        // STARTS observe the seam clearing them, not the fixture's own `None`.
        {
            let next = backlog.find_mut("b-pen001").unwrap();
            next.result = Some("from a previous run".to_string());
            next.completed_at = Some(1_753_003_600_000);
        }

        let settled = backlog.settle_active(Some("done and dusted"), 200);
        let started = backlog.start_next_pending();
        backlog.stamp_active(300);

        assert_eq!(settled.as_deref(), Some("b-act001"));
        assert_eq!(started.map(|i| i.id).as_deref(), Some("b-pen001"));
        assert_eq!(backlog.find("b-act001").unwrap().status, Status::Done);
        let active = backlog.active().unwrap();
        assert_eq!(active.id, "b-pen001");
        assert_eq!(active.started_goal_at, Some(300));
        assert_eq!(
            active.result, None,
            "the newly started item settles nothing"
        );
        assert_eq!(active.completed_at, None);
    }
}
