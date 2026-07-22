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
mod tests;
