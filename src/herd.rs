//! The drover itself: spawns the team, watches heartbeats, nudges the
//! stalled, restarts the dead, requeues expired leases, and celebrates the
//! finish. Runs embedded in the dashboard or headless via `drover herd`.
//!
//! Supervision state (nudge counts, cooldowns, restarts) lives in the event
//! log, not in memory — concurrent supervisors (a dashboard and a headless
//! herd) respect each other's cooldowns instead of double-escalating.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::host::{choose_host, PaneHost, SpawnSpec};
use crate::store::{AgentRecord, Store, TaskRecord, KIND_NUDGE, KIND_SYSTEM};
use crate::teams::TeamConfig;
use crate::util::{fmt_ago, now_ms};

/// The backlog pass (settle-then-start and its decision functions), split out to
/// keep this file to the goal/brief seam, the `Herder` tick and `up`. Private —
/// the pass is reached through the re-exports below, so every existing
/// `herd::advance_backlog` / `herd::AdvanceOutcome` call site is unchanged.
mod backlog;
pub(crate) use backlog::apply_resume;
pub use backlog::{advance_backlog, resume_goal, AdvanceOutcome};

pub const SUPERVISOR_ID: &str = "drover";

/// Meta key holding the effective team config (post --workers override) that
/// `drover up` launched — respawns must use the runtime that actually ran.
const META_TEAM: &str = "team_config";

/// Meta key holding the per-run backlog steering override, set by
/// `drover backlog mode` and dropped with the rest of `herd.db` on
/// `drover clean` — the same meta-over-config precedent as `META_TEAM`.
pub const META_BACKLOG_MODE: &str = "backlog_mode";

/// Meta key holding the per-run dispatch steering override, set by
/// `drover dispatch mode` (DISP-F09) and dropped with `herd.db` on
/// `drover clean` — the same meta-over-config precedent as [`META_BACKLOG_MODE`].
/// A SEPARATE key from the backlog override: the two mode axes are orthogonal
/// (decision 1), so steering one never moves the other.
pub const META_DISPATCH_MODE: &str = "dispatch_mode";

/// Meta key latching the settle prod to the item it last prodded, so the
/// reminder fires at most once per item and two concurrent supervisors agree
/// on it (BACK-F17; the momentum cooldowns are meta-backed for the same
/// reason). Consulted ONLY while an item is active — see tick step 3 in
/// [`Herder::tick`]. Written by [`advance_backlog`], cleared by
/// [`rearm_settle_prod`] and by `backlog release` (main.rs
/// `clear_active_item_meta`).
pub const META_SETTLE_PRODDED_FOR: &str = "settle_prodded_for";

/// Meta key holding the id of the backlog item the pass most recently marked
/// `active`, written under the backlog lock by [`advance_backlog`]. It
/// is a CACHE of `backlog.yml`, never a second source of truth (BACK-N01): its
/// only consumer is the settle prod, which must learn "is an item active, and
/// since when" on every tick WITHOUT taking the backlog lock every 5-15s.
/// Absent or stale, the prod degrades to today's global semantics.
pub const META_ACTIVE_ITEM: &str = "backlog_active_item";

/// Meta key holding that item's `started_goal_at`, written with
/// [`META_ACTIVE_ITEM`] and cleared with it. Both keys live in `herd.db`, so
/// `drover clean` drops them — after a clean the prod falls back to global
/// counts over an empty `tasks` table, which cannot fire.
pub const META_ACTIVE_ITEM_SINCE: &str = "backlog_active_since";

/// Meta key recording the item [`advance_backlog`] is in the middle of
/// STARTING — written under the backlog lock immediately before the first save
/// that marks the item `active`, and cleared by [`rearm_settle_prod`] the
/// moment the goal write it was waiting for lands.
///
/// It exists because starting an item is not one commit and cannot be made
/// one: `started_goal_at` IS `meta["goal_set_at"]`, which does not exist until
/// `set_goal` runs, several operations after the item has to be `active` on
/// disk so a crash cannot lose the status. Its whole lifetime is exactly the
/// window in which an interruption leaves an `active` item with no stamp and
/// no goal to adopt — the window [`heal_interrupted_start`]'s goal-text test
/// cannot see, because there is no goal yet. Present, it is proof that this
/// drover put the item into that state and may finish the job; absent, an
/// unstamped `active` item is a hand edit and stays on the mismatch branch.
///
/// It lives in `herd.db`, so `drover clean` drops it — and a clean drops the
/// GOAL with it, which is what that case actually looks like: with no goal to
/// match and no record to prove ownership the heal declines both halves, and
/// the pass then exits at the settle step's "nothing is stamped done" line. It
/// returns [`AdvanceOutcome::Idle`] — no action line, no chronicle event, and
/// no mismatch advisory, because a mismatch is only reachable once
/// `goal_done_at` is set. `drover backlog next` says "Nothing to start" for the
/// same reason.
///
/// That is a gap in the REPORTING, not in the recovery: `drover up` — the
/// normal next command after a clean — heals the item itself, because
/// [`resume_goal`] resumes an active item whenever no goal is set and
/// [`apply_resume`] re-publishes the goal and re-stamps the item (pinned by
/// `resume_restamps_the_item_so_it_settles_after_a_clean`). `drover backlog
/// release <id>` is the escape only for an operator who wants the item
/// requeued instead of resumed.
pub const META_STARTING_ITEM: &str = "backlog_starting_item";

/// Meta key latching the LAST backlog-pass error the tick reported, so a
/// condition still in force is reported once instead of every 5-15s (BACK-N04).
///
/// MOST conditions that make `advance_backlog` return `Err` are permanent: a
/// malformed `backlog.yml`, a duplicate id, a two-`active` hand edit, a
/// `version` newer than this drover, an unwritable `.drover/`. None of them
/// clear on their own, so an unlatched report floods both the action lines and
/// the chronicle indefinitely.
///
/// SOME are transient, and the latch covers those too: lock contention past
/// the retry budget ([`crate::backlog::lock`] says "retry in a moment"), a
/// guard displaced as stale mid-pass, a store write that fails once. Latching
/// them is still correct, because the latch suppresses only the second through
/// Nth IDENTICAL report of a condition that is still in force — a transient
/// fault that repeats verbatim tick after tick is an ongoing fault, and one
/// that actually clears is followed by a successful pass, which clears the
/// latch, so its next occurrence is reported afresh.
///
/// The value is the rendered error chain, not a bare flag, so a DIFFERENT
/// failure is still a new report. That is why [`crate::backlog::save`]'s write
/// failures name the stable destination rather than the per-acquisition temp
/// path: a chain that differs every tick can never match, and the latch would
/// silently do nothing for the whole write-failure class.
pub const META_BACKLOG_ERROR: &str = "backlog_error_reported";

/// Meta key latching the id whose `StampMismatch` advisory the tick last
/// reported. Same shape and same reason as [`META_BACKLOG_ERROR`] — and here
/// the spec asserts it outright (BACK-F09: the line "is not re-emitted on every
/// 5-15s tick"). Only `drover backlog release` clears the underlying state, so
/// without the latch the advisory repeats until a human intervenes. Re-arms
/// when a DIFFERENT item mismatches, or when any pass gets past the arm.
pub const META_BACKLOG_MISMATCH: &str = "backlog_mismatch_reported";

/// Which tier answered the mode question. `drover backlog status` names it
/// (BACK-F07), which is the only reason the source is returned at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeSource {
    /// `meta[META_BACKLOG_MODE]` — the running herd's override.
    RunOverride,
    /// `.drover/drover.yml` declared `backlog.mode`.
    ProjectConfig,
    /// No tier declared a usable mode; the built-in "auto" applies.
    Default,
}

impl ModeSource {
    /// The exact word `backlog status` prints in parentheses after the mode.
    pub fn label(self) -> &'static str {
        match self {
            ModeSource::RunOverride => "run override",
            ModeSource::ProjectConfig => "project config",
            ModeSource::Default => "default",
        }
    }
}

/// THE single mode seam (BACK-N07): `meta` → `drover.yml` → `"auto"` (D4),
/// read fresh on every call so `drover backlog mode` takes effect on the next
/// tick with no restart. A value drover does not ship falls THROUGH to the
/// next tier rather than steering the herd into a mode that has no arm — P4b
/// adds `gated` to `config::BACKLOG_MODES` and this function, nowhere else.
///
/// A store read error degrades to "this tier said nothing" instead of
/// propagating: the tick must never fail because of the backlog (BACK-N04).
pub fn resolve_mode(store: &Store, workspace: &Path) -> (String, ModeSource) {
    if let Some(mode) = store
        .get_meta(META_BACKLOG_MODE)
        .ok()
        .flatten()
        .filter(|m| crate::config::BACKLOG_MODES.contains(&m.as_str()))
    {
        return (mode, ModeSource::RunOverride);
    }
    if let Some(mode) = crate::config::declared_backlog_mode(workspace) {
        return (mode, ModeSource::ProjectConfig);
    }
    ("auto".to_string(), ModeSource::Default)
}

/// The effective mode alone — the backlog pass does not care which tier spoke.
pub fn effective_mode(store: &Store, workspace: &Path) -> String {
    resolve_mode(store, workspace).0
}

/// The dispatch-mode seam (DISP-F02): `meta` → `drover.yml` → `"auto"`, read
/// fresh on every call so `drover dispatch mode` takes effect on the next tick
/// with no restart — a byte-for-byte mirror of [`resolve_mode`] over the
/// independent [`META_DISPATCH_MODE`] key and `config::DISPATCH_MODES`. A value
/// drover does not ship falls THROUGH to the next tier rather than steering the
/// pass into a mode with no arm. A store read error degrades to "this tier said
/// nothing" instead of propagating: the tick must never fail (DISP-N07).
pub fn resolve_dispatch_mode(store: &Store, workspace: &Path) -> (String, ModeSource) {
    if let Some(mode) = store
        .get_meta(META_DISPATCH_MODE)
        .ok()
        .flatten()
        .filter(|m| crate::config::DISPATCH_MODES.contains(&m.as_str()))
    {
        return (mode, ModeSource::RunOverride);
    }
    if let Some(mode) = crate::config::declared_dispatch_mode(workspace) {
        return (mode, ModeSource::ProjectConfig);
    }
    ("auto".to_string(), ModeSource::Default)
}

/// Register the supervisor identity exactly once — an already-active
/// registration is reused instead of spawning noisy drover-2 suffixes.
pub fn ensure_supervisor_registered(store: &Store) -> Result<()> {
    // One transactional upsert, not get-then-insert: `drover ask` calls this
    // from every agent process, so several callers routinely race the
    // supervisor's cold-start registration. The old path lost that race into
    // `register_agent_unique`'s suffix fallback, which inserted `drover-2` and
    // then archived it — a phantom supervisor in `drover agents --all` per race.
    store.ensure_fixed_agent(SUPERVISOR_ID, "drover")
}

/// Standing brief line (BACK-F15): the operator return path. Unconditional by
/// design — an orchestrator briefed through `drover plan` must still know
/// `drover ask` exists, or D6's return leg is dead for every non-backlog mission.
pub const BRIEF_ASK_LINE: &str = "BLOCKED on a decision only the human can make? `drover ask \"<question — include a recommended default>\" --as <your agent id> --default \"<value>\"` — it BLOCKS until the operator answers, and falls back to your default if nobody does, so you cannot outrun your own question. Prefer a sensible default over asking; one question, one answer — re-ask for more.";

/// What `drover ask --no-wait` tells the asker (`main.rs:cmd_ask`), with
/// `{agent}` standing in for the asker's id. Build it with `ask_wait_line`;
/// nothing should print the const directly.
///
/// ⚠ **It covers the escape hatch only.** P8 made the CLI and the doctrine agree
/// on the words; E2E-01-8 showed that agreeing on words is not enough. The live
/// orchestrator asked at 23:28:04, published a full plan, watched two agents ACK
/// it and worker-2 commit T1, and was answered at 23:32:34 — every carrier
/// listed below said WAIT, and `drover ask` returned instantly, so waiting was
/// something the model had to choose. It did not.
///
/// So the wait is now the CLI's behaviour rather than its advice: `cmd_ask`
/// BLOCKS. This line survives for `--no-wait`, whose whole purpose is to opt out
/// — and it says so, because the one thing worse than an instruction a model can
/// decline is one that misdescribes what just happened.
///
/// It is a const so the CLI's own instruction can be pinned against the
/// doctrine it used to contradict. Until P8 this was an inline `println!` in
/// `cmd_ask` reading *"Keep working — the answer arrives on your next `drover
/// receive <you>`"*, while SEVEN model-facing carriers said the opposite:
/// `BRIEF_ASK_LINE`, `BRIEF_NO_GOAL_LINE`, the four P6-amended role briefs
/// (`roles/worker.md`, `roles/coder.md`, `roles/researcher.md`,
/// `roles/reviewer.md`), and `roles/orchestrator.md` step 6 — *"DO NOT compile
/// further until the answer arrives"* — which matters most because the
/// orchestrator is who `cmd_ask` attributes the question to when `--as` is
/// omitted. The failure that costs: an agent that believes the CLI keeps
/// working, may finish, and may exit, leaving a question with nobody left to
/// receive its answer — the dangling question the rest of P8 has to clean up
/// (spec §1.2, STALL B).
///
/// Deliberately NOT in `verbs::doctrine_corpus`: that corpus is one role's
/// prompt plus `setup::JOIN_BODY` — plus, for the ORCHESTRATOR only,
/// `BRIEF_ASK_LINE`, `BRIEF_BACKLOG_LINE` and `BRIEF_DISPATCH_LINE` — and CLI
/// stdout is never scored in any of them. (That is NOT the
/// reason recorded on `BRIEF_NO_GOAL_LINE`, which is out of the corpus for a
/// different one — it is CONDITIONAL, so it could never satisfy an
/// unconditional obligation.) The two tests that stand in for
/// that scoring are `herd.rs:the_brief_promises_the_block_and_the_no_wait_line_does_not`
/// (shape agreement with `BRIEF_ASK_LINE`) and, so the const cannot be
/// orphaned, `tests/cli.rs:ask_no_wait_prints_the_no_wait_line` against
/// the real binary's stdout.
pub const ASK_WAIT_LINE: &str = "You passed --no-wait, so nothing is blocking: the answer will arrive on your next `drover receive {agent} --wait`, possibly after the work it should have shaped. Doctrine is to WAIT — drop --no-wait and pass `--default \"<value>\"` instead. One question, one answer: re-ask if you need more.";

/// `ASK_WAIT_LINE` with the asker's id substituted for `{agent}`.
///
/// A builder in the lib rather than a `format!` at the call site because
/// `tests/cli.rs` cannot import from `main.rs` (a binary crate has no
/// importable surface), so this is the only anchor the shipped stdout and the
/// doctrine test can share. Inline the line in `cmd_ask` again and the two
/// silently drift apart, which is the exact failure this const exists to end.
pub fn ask_wait_line(agent: &str) -> String {
    ASK_WAIT_LINE.replace("{agent}", agent)
}

/// The two ways out of a question whose asker is not `active`, in the order that
/// cannot destroy work: **rejoin first, `--close` second.**
///
/// One shape, three callers — `main.rs:cmd_inbox`, `main.rs:reply_failure_context`
/// and `doctor.rs:check_stranded_question` — because all three used to offer
/// `drover reply --close` as THE exit, and it is the destructive one. The
/// question is not dead: re-registering the id makes it answerable again
/// (measured: `ask` → `leave` → `join` → `reply` delivers and threads, which is
/// why `main.rs:cmd_leave` already says so), and `--close` retires it with
/// nothing delivered. An operator following the only advice on offer therefore
/// destroyed recoverable work — three surfaces saying it, one of them the
/// diagnostic whose whole job is to be trusted.
///
/// `drover up` is named alongside `join` because it is how a whole herd comes
/// back, and it re-registers the same ids.
pub fn departed_asker_exits(asker: &str, question_id: i64) -> String {
    format!(
        "`drover join {asker}` (or `drover up`) brings it back and the answer is \
         delivered and threaded; `drover reply {question_id} --close \"<reason>\"` \
         retires the question instead, delivering nothing"
    )
}

/// Standing brief line (BACK-F15 / D8a): an item added without `--as` is
/// recorded as the OPERATOR's, lands `pending`, and will auto-start unattended.
pub const BRIEF_BACKLOG_LINE: &str = "Adding work to the backlog? Always pass `--as <your agent id>`: `drover backlog add \"<title>\" --file <path> --as <your agent id>`.";

/// Standing brief line (DISP-F11): under auto/gated dispatch drover assigns the
/// ready frontier itself, so the orchestrator POOLs tasks by role rather than
/// hand-picking an agent, and marks human checkpoints with `--gate`. The fuller
/// doctrine lives in `src/roles/orchestrator.md`; this compile-time line is the
/// statically-tested carrier so the guidance can never silently drop (DEP-F07).
pub const BRIEF_DISPATCH_LINE: &str = "Under auto/gated dispatch, POOL the ready frontier instead of hand-assigning: `drover task create <you> --role <worker-role> --after <prereq-ids>` (no assignee — drover matches an idle role-matched agent and assigns it), and add `--gate` on any checkpoint that must wait for `drover gate approve`.";

/// Brief line used when no goal is recorded yet (spec §6.4). Unlike the three
/// standing lines above it is CONDITIONAL — it replaces the `GOAL (...)` line
/// rather than being appended — so it is deliberately NOT part of
/// `verbs::doctrine_corpus` and can never satisfy an unconditional obligation.
///
/// It must NOT name `drover goal set`: that handler hardcodes provenance,
/// `store.set_goal("human", &text)` (`main.rs:cmd_goal`), so an orchestrator
/// obeying the old wording recorded the goal AS THE HUMAN. Goal authorship
/// stays with the operator; the orchestrator uses the verb it already owns for
/// operator-only decisions (`BRIEF_ASK_LINE`) and waits for the answer.
///
/// ⚠ It must also ask the human to **set** the goal, not merely to state it.
/// The whole-branch review caught a liveness regression in the first version of
/// this line: `cmd_reply` (`main.rs:cmd_reply`) only stamps `answered_at`
/// and delivers a message — it never writes `meta["goal"]`. So "ask, then do not
/// set it yourself" left the goal recorded by NOBODY, and `drover goal done`
/// hard-fails without one. The old wording at least ended with a goal (under
/// forged provenance). Asking for the human's *action* keeps provenance honest
/// AND terminates. The re-read instruction closes the loop, since the operator
/// already sees `drover goal set` prompted on the dash header
/// (`tui/mod.rs:draw_header`) and in `drover goal`'s own output
/// (`main.rs:cmd_goal`).
pub const BRIEF_NO_GOAL_LINE: &str = "No goal set yet — ask the human to SET one (recording it is their step, not yours): `drover ask \"<what should the herd build? — include a recommended default>\" --as <your agent id> --default \"<value>\"`, which BLOCKS until they answer. A chat reply does NOT record a goal: once they answer, re-read `drover goal`, and if it is still empty ask again rather than starting work.";

/// Compose the mode-aware brief and send it to the orchestrator if one is
/// online. Returns whether it was sent. Shared by `drover up` (stage 6), the
/// `plan`/`create` goal-mode verbs and the backlog pass, so the brief text
/// never drifts between call sites.
///
/// `detail` is a backlog item's body, delivered as a labelled plan block after
/// the standing lines — never as the goal itself, which stays the one-line
/// title so the dash and the objective bar survive a several-hundred-line plan
/// (D2a). `item_id` is a PARAMETER, never a lookup: this function must not read
/// `backlog.yml`, which would force it to re-derive which item is active and
/// duplicate the D5a stamp check (BACK-F16). Both `None` reproduces pre-P4a
/// drover exactly, plus the two standing lines (BACK-N02).
pub fn brief_orchestrator(
    store: &Store,
    workspace: &Path,
    detail: Option<&str>,
    item_id: Option<&str>,
) -> Result<bool> {
    let Some(orch) = store
        .list_agents(false)?
        .into_iter()
        .find(|a| crate::roles::canonical_role(&a.role) == "orchestrator")
        .map(|a| a.id)
    else {
        return Ok(false);
    };
    let mode = store.goal_mode()?;
    let goal_line = store
        .goal()?
        .map(|g| format!("GOAL ({mode} mode): {g}"))
        .unwrap_or_else(|| BRIEF_NO_GOAL_LINE.to_string());
    let roster: Vec<String> = store
        .list_agents(false)?
        .iter()
        .filter(|a| a.id != SUPERVISOR_ID)
        .map(|a| format!("{} ({})", a.id, a.role))
        .collect();
    let mode_brief = match mode.as_str() {
        "plan" => "PLAN MODE: materialize the COMPLETE roadmap first — `drover task create ... --after <prereq-ids>` for every step so dependencies are ENFORCED, not just noted — BEFORE any dispatch. `drover task ready` shows what is claimable now. Then assign it all and drive to completion without stopping.",
        _ => "Decompose the goal into small parallel tasks and assign them now. Keep every agent saturated.",
    };
    let mut brief = format!("{goal_line}\nTeam: {}. {mode_brief}", roster.join(", "));
    brief.push('\n');
    brief.push_str(BRIEF_ASK_LINE);
    brief.push('\n');
    brief.push_str(BRIEF_BACKLOG_LINE);
    brief.push('\n');
    brief.push_str(BRIEF_DISPATCH_LINE);
    if let Some(id) = item_id {
        brief.push_str(&format!(
            "\nBACKLOG ITEM {id} — re-read its full plan any time with `drover backlog show {id}`."
        ));
    }
    if let Some(detail) = detail {
        brief.push_str(&format!("\n\n=== PLAN (item body) ===\n{detail}"));
    }
    store.send_message(SUPERVISOR_ID, &orch, &brief, KIND_SYSTEM, None, None)?;
    let _ = workspace; // reserved for future per-workspace brief additions
    Ok(true)
}

/// Set the goal (in the given mode) and brief the orchestrator — shared by
/// `drover plan`/`drover create`, the palette's `plan`/`create` arms, and the
/// backlog pass, which differ only in mode and in whether they carry an item's
/// body/id. Returns whether the orchestrator was briefed.
///
/// THE COMPLETE SET of `meta["goal"]` writers in the tree (`grep -n 'set_goal('
/// src/`), and how each satisfies BACK-F17's "every goal write re-arms the
/// settle prod":
///
/// | writer | re-arm |
/// |---|---|
/// | `set_goal_and_brief` (here) — `drover plan`/`create`, the palette's `plan`/`create`, the backlog pass | calls `rearm_settle_prod` via [`publish_goal`] |
/// | `heal_interrupted_start`'s re-drive | the same [`publish_goal`], with or without the brief |
/// | `main.rs` `GoalCommand::Set` (`drover goal set`) | calls `rearm_settle_prod`; pinned by `goal_set_re_arms_the_settle_prod_over_an_active_item` (tests/cli.rs) |
/// | `tui/palette.rs` `"goal set"` | calls `rearm_settle_prod` |
/// | `herd.rs` `up`'s `--goal` arm | delegates to [`retarget_goal`], which is [`publish_goal`]; pinned by `up_with_an_explicit_goal_re_arms_the_settle_prod_over_an_active_item` |
/// | `herd.rs` `apply_resume`'s write closure | does NOT route through the helper, on purpose: it is the one writer that HAS an item, and it rebuilds `META_ACTIVE_ITEM`/`_SINCE` for the resumed item and deletes `META_SETTLE_PRODDED_FOR` itself, immediately after re-stamping. Routing through the helper would delete the two cache keys and then write them straight back — the same end state by a longer path, and it would have to happen after the re-stamp anyway, so the helper cannot own the sequence. It is also the ONE goal write that never clears [`META_STARTING_ITEM`], and it does not have to: `apply_resume` runs [`heal_interrupted_start`] before the decision, and both of the heal's branches consume the record, so the closure only ever runs with no record standing. |
/// | `digest.rs` / `herd.rs` test fixtures | tests; no prod to re-arm |
pub fn set_goal_and_brief(
    store: &Store,
    workspace: &Path,
    goal: &str,
    mode: &str,
    detail: Option<&str>,
    item_id: Option<&str>,
) -> Result<bool> {
    publish_goal(store, goal, mode, item_id)?;
    brief_orchestrator(store, workspace, detail, item_id)
}

/// The goal-write half of [`set_goal_and_brief`], without the brief.
///
/// Extracted for [`heal_interrupted_start`]'s re-drive, which runs from two
/// callers with different briefing needs: the tick's pass wants the brief (the
/// interrupted start never delivered one), and `apply_resume` must NOT brief,
/// because `drover up` briefs the resumed item itself at stage 6 and its doc
/// promises "no second brief and no new brief path". Every ordering rule below
/// is the same one `set_goal_and_brief` has always carried; nothing about the
/// sequence changed when it moved.
fn publish_goal(store: &Store, goal: &str, mode: &str, item_id: Option<&str>) -> Result<()> {
    ensure_supervisor_registered(store)?;
    // The two clears come BEFORE the goal is published. `goal_done_at` is the
    // flag a concurrently ticking `advance_backlog` gates its start on, and it
    // samples `goal()` and `goal_done_at` as two separate reads; with the new
    // goal visible and the previous mission's `goal_done_at` still standing it
    // computes `goal_live_unfinished == false` and starts a backlog item
    // straight over the goal just set. Clearing first can only ever make that
    // read "live-and-unfinished", which is the safe direction.
    store.delete_meta("goal_done_at")?;
    store.delete_meta("goal_summary")?;
    store.set_goal(SUPERVISOR_ID, goal)?;
    store.set_goal_mode(mode)?;
    rearm_settle_prod(store);
    // Re-publish the prod's per-item cache IMMEDIATELY, in the same breath as
    // the re-arm that just deleted it — not several operations later after the
    // brief. `rearm_settle_prod` drops `META_ACTIVE_ITEM`/`_SINCE` because a
    // goal the backlog did not set has no item; when this call DOES carry an
    // item the keys must come straight back, or every concurrent reader of tick
    // step 3 inside the window (the dash pane's `Herder` ticks in its own
    // process) falls back to GLOBAL task counts and fires the premature settle
    // prod that per-item scoping exists to prevent (T-07e, BACK-F17).
    if let Some(id) = item_id {
        if let Ok(Some(stamp)) = store.meta_timestamp("goal_set_at") {
            let _ = store.set_meta(META_ACTIVE_ITEM, id);
            let _ = store.set_meta(META_ACTIVE_ITEM_SINCE, &stamp.to_string());
        }
    }
    Ok(())
}

/// Clear the settle prod's persistent latch, which must happen on EVERY goal
/// write (BACK-F17).
///
/// The latch holds the id of the item the prod last fired for. While an item is
/// active it is the only thing standing between a new objective and a prod that
/// never fires again: a goal retargeted by hand (`drover goal set`, `drover
/// plan`/`create`, `drover up --goal`) leaves `META_ACTIVE_ITEM` naming the old
/// item, so step 3 would keep reading `already_prodded == true` forever. Before
/// P4a a supervisor restart healed this, because the latch was a process field.
///
/// `META_ACTIVE_ITEM`/`META_ACTIVE_ITEM_SINCE` go with it. They are the prod's
/// cache of "which item's tasks am I counting", and a goal the backlog did not
/// set has no item — leaving them behind would point the settle window at the
/// PREVIOUS item's tasks, which are typically all terminal, so
/// `total > 0 && queued == claimed == review == 0` holds the instant the new
/// objective starts and before it has a single task of its own: a premature
/// prod (T-07e), which then re-latches `settle_prodded_for` to the OLD item id
/// so the new objective's genuine settle is never prodded at all. With the keys
/// gone step 3 correctly falls back to global counts plus the process latch —
/// exactly pre-P4a behaviour, which is what BACK-N02 requires of any goal the
/// backlog does not own. The item stays `active` in `backlog.yml`; D5a parks it
/// on the stamp-mismatch branch until `drover backlog release`.
///
/// Safe for the backlog's own path: `advance_backlog` writes both keys AFTER
/// `set_goal_and_brief` returns (see the `set_meta` pair at the end of that
/// function), so they are immediately restored, and `apply_resume` rebuilds
/// them itself.
///
/// [`META_STARTING_ITEM`] goes with them, and this is the ONE place it is
/// cleared. Every goal write reaches here EXCEPT [`apply_resume`]'s write
/// closure, which calls `Store::set_goal` directly (see the table above), so
/// the record's lifetime ends exactly where [`heal_interrupted_start`]'s
/// goal-text test starts working — the two halves of the interrupted-start
/// window abut with no gap and no overlap. The exception does not open one,
/// but it is closed by construction rather than by this helper: `apply_resume`
/// runs the heal FIRST, and both of the heal's branches consume the record
/// before the closure can run, so there is nothing left for the closure to
/// clear. Do not restate the universal — a future goal write that skips this
/// helper WOULD open a gap, and this paragraph is where that has to be
/// noticed. It also means a hand-typed goal retires a stale record rather than
/// licensing a re-drive over the operator's new objective: the unstamped item
/// falls back to the mismatch branch, whose escape is `drover backlog
/// release`, exactly as this doc's last paragraph already says.
///
/// Best-effort (BACK-N04): a failure here must never fail a goal write.
pub fn rearm_settle_prod(store: &Store) {
    let _ = store.delete_meta(META_SETTLE_PRODDED_FOR);
    let _ = store.delete_meta(META_ACTIVE_ITEM);
    let _ = store.delete_meta(META_ACTIVE_ITEM_SINCE);
    let _ = store.delete_meta(META_STARTING_ITEM);
}

/// `drover up --goal`'s goal write, extracted to a named seam so it can be
/// unit-tested: `up` resolves a real pane host, spawns tmux panes and real
/// agent CLIs, so it cannot be driven in process, and the arm's four inlined
/// writes were pinned by nothing at all — deleting the `rearm_settle_prod`
/// among them left the FULL suite green (Phase C residual 3).
///
/// It is [`publish_goal`] with `mode = "create"` and no item, which is exactly
/// what the arm always did by hand: the same two clears first (a concurrently
/// ticking pass must never see a new goal beside the previous mission's
/// `goal_done_at`), the same `set_goal` as the supervisor, the same
/// `set_goal_mode("create")`, and the same re-arm — because a hand-typed goal
/// retargets the mission and the prod must re-arm for it even if a backlog
/// item is still active (BACK-F17).
///
/// The seam has one honest limit: the test drives this function, not `up`, so
/// it catches a refactor that guts the write sequence and NOT one that deletes
/// the call site. The call site is one line and says what it does; there is no
/// way to reach it from a test without a tmux server.
pub(crate) fn retarget_goal(store: &Store, goal: &str) -> Result<()> {
    publish_goal(store, goal, "create", None)
}

/// Send a scoped directive straight to the online orchestrator — no goal
/// change, no replanning, exactly the task(s) the directive names. Shared by
/// `drover prompt` and the palette's `prompt` arm. Returns the orchestrator's
/// agent id.
pub fn send_prompt_directive(store: &Store, text: &str) -> Result<String> {
    ensure_supervisor_registered(store)?;
    let orch = store
        .list_agents(false)?
        .into_iter()
        .find(|a| crate::roles::canonical_role(&a.role) == "orchestrator")
        .map(|a| a.id);
    let Some(orch) = orch else {
        anyhow::bail!("no orchestrator online — start the herd with `drover up`, then re-run");
    };
    let directive = format!(
        "DIRECTIVE (prompt mode): {text}\nCreate exactly the task(s) this needs, see them through review and integration, then stop there — no goal-scale replanning."
    );
    store.send_message(SUPERVISOR_ID, &orch, &directive, KIND_SYSTEM, None, None)?;
    store.log_event("prompt", Some(&orch), None, Some(text))?;
    Ok(orch)
}

/// Meta-backed "have I already said this?" for a repeat-suppressed signal.
///
/// Returns `true` when `value` is exactly what the latch already holds — i.e.
/// the caller should stay quiet. Otherwise it stores `value` and returns
/// `false`, so the caller speaks once and every subsequent identical tick is
/// silent until the value CHANGES or the latch is deleted.
///
/// Meta rather than a `Herder` field for the same reason
/// [`META_SETTLE_PRODDED_FOR`] is: `drover up` runs a dash pane beside the herd
/// loop, so two `Herder`s tick concurrently, and a process field would let each
/// of them report the same permanent condition. Best-effort throughout
/// (BACK-N04): if the store cannot be read the signal is emitted, which is the
/// safe direction — noisy, never silent.
fn latch(store: &Store, key: &str, value: &str) -> bool {
    if store.get_meta(key).ok().flatten().as_deref() == Some(value) {
        return true;
    }
    let _ = store.set_meta(key, value);
    false
}

/// Emit a task-keyed chronicle event at most once per distinct `sig` — the
/// event-log analogue of [`latch`], keyed on `(kind, task_id)` instead of meta
/// because a pooled task has no agent for the agent-keyed `last_event_detail`
/// (`store.rs:412`) to key on (DISP-F06 / DISP-F08). Returns `true` when this
/// call actually emitted (so the caller pushes its action line), `false` when
/// `sig` is already the latest detail for that kind+task. Best-effort: a read
/// error emits, the safe (noisy, never silent) direction.
fn surface_once(store: &Store, kind: &str, task_id: &str, sig: &str) -> bool {
    if store
        .last_event_detail_for_task(kind, task_id)
        .ok()
        .flatten()
        .as_deref()
        == Some(sig)
    {
        return false;
    }
    let _ = store.log_event(kind, None, Some(task_id), Some(sig));
    true
}

/// Whether `agent` can take a task routed to `target_role`: their
/// `canonical_role`s match AND the target is a WORKER role, never the
/// orchestrator (decision 9 — a pooled task routes only to an agent that will
/// `claim` it, and the orchestrator never claims). The ONE role-match predicate
/// — shared by `pick_agent` (the dispatch pass) and `drover dispatch status`'s
/// stranded mirror (main.rs) so a later affinity/skills refinement lands in one
/// place and the two can never drift (F4).
pub fn role_matches(agent: &AgentRecord, target_role: &str) -> bool {
    let want = crate::roles::canonical_role(target_role);
    want != "orchestrator" && crate::roles::canonical_role(&agent.role) == want
}

/// Pure routing seam (locked decision 3): return the FIRST idle agent whose
/// role matches the task's `target_role`, removing it from `idle` so one agent
/// takes at most one assignment per tick (DISP-F03). Never an orchestrator-role
/// agent (decision 9). A richer policy (least-loaded, affinity, skills) is a
/// later refinement of `role_matches`/this body alone.
fn pick_agent(task: &TaskRecord, idle: &mut Vec<AgentRecord>) -> Option<AgentRecord> {
    let target = task.target_role.as_deref()?;
    let pos = idle.iter().position(|a| role_matches(a, target))?;
    Some(idle.remove(pos))
}

/// Outcome of a routed-task reclaim decision (DISP-F07; findings F1/F2). The
/// poison-park threshold check and the pool-return CAS both live in the ONE
/// [`Herder::reclaim_or_park`] helper, so the threshold is enforced wherever the
/// `dispatch_attempts` counter is bumped — both the lease-expiry pass and the
/// dispatch-pass assign→claim reclaim route through it.
enum ReclaimOutcome {
    /// Returned to the pool; a live idle agent re-picks it next tick.
    Reclaimed,
    /// Already cycled the herd `max_dispatch_attempts` times — parked once
    /// (surface deduped, orchestrator pinged) and NOT re-pooled.
    Parked,
    /// The pool-return matched no rows (a concurrent supervisor reclaimed or
    /// re-dispatched it first — the F1 CAS) or errored; nothing was written.
    Failed(anyhow::Error),
}

/// How the dispatch pass should treat one ready pooled task under the resolved
/// mode (DISP-F06). Pure — no writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DispatchDisposition {
    /// Assign it now (auto, or gated with no unmet gate).
    Auto,
    /// Withhold it and surface the pending gate (gated + `required`).
    Gated,
    /// Do nothing (manual mode, or an operator `hold`).
    Skip,
}

/// Pure gate predicate: `manual` never dispatches; a `held` gate is withheld in
/// EVERY mode (an operator's explicit stop); a `required` gate is withheld only
/// in `gated` (auto treats the `--gate` flag as advisory — decision 3b);
/// everything else auto-dispatches.
pub fn dispatch_disposition(task: &TaskRecord, mode: &str, store: &Store) -> DispatchDisposition {
    if mode == "manual" {
        return DispatchDisposition::Skip;
    }
    let gate = store.gate_state(&task.id).ok().flatten();
    if gate.as_deref() == Some("held") {
        return DispatchDisposition::Skip;
    }
    if mode == "gated" && gate.as_deref() == Some("required") {
        return DispatchDisposition::Gated;
    }
    DispatchDisposition::Auto
}

#[derive(Debug, Clone)]
pub struct Policy {
    /// No heartbeat for this long → agent counts as stale.
    pub stale_after_ms: i64,
    /// Minimum gap between nudges to the same agent.
    pub nudge_cooldown_ms: i64,
    /// Stale + this many unanswered nudges + dead pane → respawn.
    pub max_nudges_before_restart: i64,
    /// Minimum gap between respawns of the same agent.
    pub restart_cooldown_ms: i64,
    /// After this many identical-fingerprint nudges, escalate to the orchestrator instead of nudging forever.
    pub loop_break_after: i64,
    /// Minimum gap between momentum nudges (queue-unclaimed / review-bottleneck) sent to the same role.
    pub momentum_cooldown_ms: i64,
    /// A routed task returned to the pool this many times without completing is
    /// PARKED (logged once, orchestrator pinged) instead of cycled forever
    /// through the herd — poison protection on the dedicated
    /// `dispatch_attempts` counter, never review's `attempts` (DISP-F07).
    pub max_dispatch_attempts: i64,
}

impl Default for Policy {
    /// Same numbers as [`crate::config::PolicyConfig::default`] — derived, not
    /// restated, so `dispatch status` and the herder cannot drift the way they
    /// did after E2E-01-10 (Policy stayed at 120s/90s while PolicyConfig moved
    /// to 300s/300s).
    fn default() -> Self {
        let cfg = crate::config::PolicyConfig::default();
        Self {
            stale_after_ms: cfg.stale_after_s * 1000,
            nudge_cooldown_ms: cfg.nudge_cooldown_s * 1000,
            max_nudges_before_restart: cfg.max_nudges_before_restart,
            restart_cooldown_ms: cfg.restart_cooldown_s * 1000,
            loop_break_after: cfg.loop_break_after,
            momentum_cooldown_ms: cfg.momentum_cooldown_s * 1000,
            max_dispatch_attempts: 5,
        }
    }
}

/// Hash a pane's trailing output so the loop-breaker can tell "still
/// working" apart from "stuck printing the same thing" without storing the
/// raw tail. Trailing whitespace is trimmed so a redrawn prompt (trailing
/// newline churn) doesn't look like new output.
fn pane_fingerprint(tail: &str) -> String {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut h = DefaultHasher::new();
    tail.trim_end().hash(&mut h);
    format!("{:016x}", h.finish())
}

pub struct Herder {
    pub workspace: PathBuf,
    pub host: Option<Box<dyn PaneHost>>,
    pub policy: Policy,
    /// The settle prod's latch for the NO-ACTIVE-ITEM case only (A4/BACK-N02).
    /// While a backlog item is active the latch is `meta[settle_prodded_for]`,
    /// which two concurrent supervisors share and which re-arms per item; with
    /// no item active the prod must behave exactly as pre-P4a drover did,
    /// including re-prodding after a supervisor restart — which only a process
    /// field reproduces. Never read or written on the active-item path.
    settle_prodded_without_item: bool,
    #[cfg(feature = "telemetry")]
    exporter: Option<crate::telemetry::Exporter>,
}

impl Herder {
    pub fn new(workspace: &Path, host: Option<Box<dyn PaneHost>>) -> Self {
        let cfg = crate::config::load(workspace).policy;
        #[cfg(feature = "telemetry")]
        let exporter = {
            let full = crate::config::load(workspace);
            if full.telemetry.enabled {
                let res = crate::telemetry::Resource::new(workspace);
                Some(crate::telemetry::Exporter::from_config(
                    &full.telemetry,
                    res,
                    cfg.stale_after_s * 1000,
                ))
            } else {
                None
            }
        };
        Self {
            workspace: workspace.to_path_buf(),
            host,
            policy: Policy {
                stale_after_ms: cfg.stale_after_s * 1000,
                nudge_cooldown_ms: cfg.nudge_cooldown_s * 1000,
                max_nudges_before_restart: cfg.max_nudges_before_restart,
                restart_cooldown_ms: cfg.restart_cooldown_s * 1000,
                loop_break_after: cfg.loop_break_after,
                momentum_cooldown_ms: cfg.momentum_cooldown_s * 1000,
                max_dispatch_attempts: 5,
            },
            settle_prodded_without_item: false,
            #[cfg(feature = "telemetry")]
            exporter,
        }
    }

    /// One supervision pass. Returns human-readable action lines (syslog-ish)
    /// for the dashboard ticker / herd log.
    pub fn tick(&mut self, store: &Store) -> Vec<String> {
        let mut actions = Vec::new();
        let _ = store.touch_agent(SUPERVISOR_ID);

        // 0. The hard spend ceiling, BEFORE every other sweep. It is the only
        //    sweep whose action is terminal for all of them: nudging, reclaiming
        //    or dispatching inside a herd that is being stopped spends tokens on
        //    work nobody will read. It returns early rather than falling through
        //    for the same reason.
        if let Some(line) = self.deadline_check(store) {
            actions.push(line);
            return actions;
        }

        // 1. Expired leases → recover and tell the orchestrator (by role, not name).
        //    A ROUTED task (target_role set) returns to the POOL so a live idle
        //    worker re-picks it next tick (DISP-F07 / decision 8); a PINNED task
        //    keeps today's requeue-to-self.
        if let Ok(expired) = store.expired_leases() {
            for task in expired {
                let owner = task.assigned_to.clone().unwrap_or_default();
                // P6/P4d: the fourth and last open-question exemption SITE —
                // the fifth gated action, because the `stale_agents` arm's one
                // `continue` gates both the nudge and the loop-break. P4d
                // exempted an agent waiting on `drover ask` at the other three
                // (`Herder::tick`'s `stale_agents` arm, `Herder::tick`'s
                // settle-prod arm, `Herder::momentum_pass` — a separate fn, so
                // grepping `tick` finds only three of the four) but NOT here —
                // harmless then, because only the orchestrator's brief taught
                // `drover ask` and the orchestrator never claims. P6 teaches
                // `ask` to the four claiming roles, so the gap became
                // reachable: a worker that asks and blocks on `receive --wait`
                // would have its task requeued out from under it at the lease
                // window (`store.rs:TASK_LEASE_MS`) while doing exactly what
                // its brief said.
                //
                // P8 narrows the predicate to `Store::agent_is_awaiting_answer`
                // because an exemption keyed on a fact that has drifted from
                // reality never lifts. The owner must still be ACTIVE — an
                // archived owner cannot read an answer, and its dangling
                // question held THIS reclaim off forever, a strand not even
                // `drover down` could clear (`retire_herd` skips non-active
                // rows) — and the question must belong to the owner's CURRENT
                // registration, since `drover down` → `drover up` re-registers
                // the same id and must not inherit the previous incarnation's
                // exemption. Consistent with the other three sites, the
                // exemption still clears the instant the question is answered.
                if !owner.is_empty() && store.agent_is_awaiting_answer(&owner).unwrap_or(false) {
                    continue;
                }
                let routed = task.target_role.is_some();
                // A routed task reclaims-or-parks through the shared helper, so
                // the poison-park threshold (F2) and the assignee CAS (F1) are
                // enforced on THIS path too — a claim→lease-expiry poison cycle
                // no longer bumps the counter forever without ever parking. A
                // parked (or lost-CAS) routed task is NOT "recovered": the helper
                // already narrated the park, and a lost CAS means a concurrent
                // supervisor handled this exact expiry — so the pool notice below
                // (which would wrongly say "back in the pool") is skipped.
                let recovered = if routed {
                    matches!(
                        self.reclaim_or_park(store, &task, &owner, &mut actions),
                        ReclaimOutcome::Reclaimed
                    )
                } else {
                    store.requeue_task(&task.id, None).is_ok()
                };
                if recovered {
                    let _ = store.log_event("lease_expired", Some(&owner), Some(&task.id), None);
                    let notice = if routed {
                        format!(
                            "Task {} ({}) sat claimed past its lease on {owner}. It is back in the pool for auto-dispatch.",
                            task.id, task.title
                        )
                    } else {
                        format!(
                            "Task {} ({}) sat claimed past its lease on {owner}. It is requeued — reassign if {owner} is gone.",
                            task.id, task.title
                        )
                    };
                    if let Some(orchestrator) = self.find_by_role(store, "orchestrator") {
                        let _ = store.send_message(
                            SUPERVISOR_ID,
                            &orchestrator,
                            &notice,
                            KIND_SYSTEM,
                            Some(&task.id),
                            None,
                        );
                    } else {
                        actions.push(format!(
                            "%DROVER-4-LEASE: no orchestrator online to notify about {}",
                            task.id
                        ));
                    }
                    let disposition = if routed {
                        "returned to pool"
                    } else {
                        "requeued"
                    };
                    actions.push(format!(
                        "%DROVER-4-LEASE: task {} lease expired on {owner}; {disposition}",
                        task.id
                    ));
                }
            }
        }

        // 2. Stale agents → nudge, escalate to restart.
        if let Ok(stale) = store.stale_agents(self.policy.stale_after_ms) {
            for agent in stale {
                if agent.id == SUPERVISOR_ID {
                    continue;
                }
                // P4d: an agent that asked the operator and is holding on
                // `receive --wait` is legitimately quiet — never nudge/inject or
                // loop-break it, or we corrupt the CLI mid-wait. It becomes
                // nudgeable again the instant its question is answered.
                //
                // P8: `Store::agent_is_awaiting_answer`, not "has an open
                // question". This is the sweep that keeps a silent agent alive,
                // so an exemption that outlives its reason is a permanent,
                // unreported stall: after `drover down` → `drover up` the id is
                // the same and the process is not, and the new incarnation was
                // un-nudgeable and un-respawnable forever on the strength of a
                // question it never asked.
                if store.agent_is_awaiting_answer(&agent.id).unwrap_or(false) {
                    continue;
                }
                let now = now_ms();
                let Ok((last_nudge, nudges_since_seen, last_restart)) =
                    store.nudge_state(&agent.id)
                else {
                    continue;
                };
                if now - last_nudge.unwrap_or(0) < self.policy.nudge_cooldown_ms {
                    continue;
                }

                // pane_id unknown means "can't tell", never "dead" — a live
                // agent that joined late must not be respawned over.
                let pane_known = agent.pane_id.is_some();
                let pane_alive = agent
                    .pane_id
                    .as_deref()
                    .and_then(|p| self.host.as_ref().map(|h| h.is_alive(p).unwrap_or(false)))
                    .unwrap_or(false);

                if nudges_since_seen >= self.policy.max_nudges_before_restart
                    && pane_known
                    && !pane_alive
                    && now - last_restart.unwrap_or(0) >= self.policy.restart_cooldown_ms
                {
                    match self.respawn(store, &agent.id, &agent.role) {
                        Ok(true) => {
                            actions.push(format!(
                                "%DROVER-3-RESTART: {} was dead ({} silent); respawned its pane",
                                agent.id,
                                fmt_ago(agent.last_seen.unwrap_or(agent.joined_at), now)
                            ));
                        }
                        Ok(false) => {}
                        Err(e) => {
                            actions.push(format!(
                                "%DROVER-3-RESTART: failed to respawn {}: {e}",
                                agent.id
                            ));
                        }
                    }
                    continue;
                }

                // Loop-breaker: a stuck pane, not a silent one — nudging
                // it again just burns another cooldown.
                if let (Some(pane), Some(host)) = (agent.pane_id.as_deref(), self.host.as_ref()) {
                    if pane_alive {
                        if let Some(action) = self.loop_break_check(
                            store,
                            &agent.id,
                            pane,
                            host.as_ref(),
                            nudges_since_seen,
                        ) {
                            actions.push(action);
                            continue;
                        }
                    }
                }

                // Nudge: DB message (they'll see it on next receive) + pane
                // injection (wakes a CLI that stopped receiving entirely).
                let nudge_text = format!(
                    "You have been silent for {}. Run `drover receive {}` now, act on anything pending, then return to `drover receive {} --wait`.",
                    fmt_ago(agent.last_seen.unwrap_or(agent.joined_at), now),
                    agent.id,
                    agent.id
                );
                let _ = store.send_message(
                    SUPERVISOR_ID,
                    &agent.id,
                    &nudge_text,
                    KIND_NUDGE,
                    None,
                    None,
                );
                if let (Some(pane), Some(host)) = (agent.pane_id.as_deref(), self.host.as_ref()) {
                    if pane_alive {
                        let _ = host.inject(pane, &nudge_text);
                    }
                }
                let _ = store.log_event("nudge", Some(&agent.id), None, None);
                actions.push(format!(
                    "%DROVER-5-NUDGE: nudged {} (silent {}, nudge #{})",
                    agent.id,
                    fmt_ago(agent.last_seen.unwrap_or(agent.joined_at), now),
                    nudges_since_seen + 1
                ));
            }
        }

        // 2b. Auto-dispatch (DISP-F03/F06/F07/F08): reclaim routed tasks whose
        //     assignee went stale before claiming, then assign ready pooled
        //     tasks to idle role-matched agents. Placed after the stale-agent
        //     pass so a just-known-stale assignee is reclaimed this tick, and
        //     before momentum so momentum sees post-dispatch state.
        actions.extend(self.dispatch_pass(store));

        // 3. All tasks settled → remind the orchestrator to close the goal out.
        //    Two changes from the pre-P4a one-shot (BACK-F17). While an item is
        //    active the test counts only tasks created since that item was
        //    briefed — the global counts would call a fresh item settled the
        //    instant it starts — and the latch lives in meta, so it re-arms for
        //    every item and two concurrent supervisors agree on it. With NO
        //    active item both halves revert to today's behaviour exactly
        //    (global counts, process-scoped one-shot), which is what BACK-N02
        //    requires; the meta latch is never consulted there.
        //
        //    Whether an item is active is read from meta, written under the
        //    backlog lock by `advance_backlog`. This pass must not take that
        //    lock: it runs every 5-15s, and a contended read would fall back to
        //    global counts and fire the premature prod this block exists to
        //    prevent. An absent cache (e.g. `drover clean` dropped herd.db) is
        //    safe: the same clean emptied `tasks`, so `total > 0` cannot hold.
        {
            let active_item = match (
                store.get_meta(META_ACTIVE_ITEM).ok().flatten(),
                store.meta_timestamp(META_ACTIVE_ITEM_SINCE).ok().flatten(),
            ) {
                (Some(id), Some(since)) => Some((id, since)),
                _ => None,
            };
            let counts = match active_item.as_ref() {
                Some((_, since)) => store.tasks_created_since(*since),
                None => store.task_counts(),
            };
            let already_prodded = match active_item.as_ref() {
                Some((id, _)) => store
                    .get_meta(META_SETTLE_PRODDED_FOR)
                    .ok()
                    .flatten()
                    .is_some_and(|v| v == *id),
                None => self.settle_prodded_without_item,
            };
            if !already_prodded {
                if let (Ok(counts), Ok(goal), Ok(done_at)) =
                    (counts, store.goal(), store.meta_timestamp("goal_done_at"))
                {
                    if goal.is_some()
                        && done_at.is_none()
                        && counts.total > 0
                        && counts.queued == 0
                        && counts.claimed == 0
                        && counts.review == 0
                    {
                        if let Some(orchestrator) = self.find_by_role(store, "orchestrator") {
                            if store
                                .agent_is_awaiting_answer(&orchestrator)
                                .unwrap_or(false)
                            {
                                // P4d: don't nag an orchestrator waiting on an
                                // answer. P8 narrowed the predicate — a
                                // question from a previous registration, or one
                                // whose asker is archived, exempts nobody.
                            } else {
                                let _ = store.send_message(
                                SUPERVISOR_ID,
                                &orchestrator,
                                "Every task is settled. If the goal is met, run `drover goal done \"<summary>\"` — otherwise assign what's missing.",
                                KIND_SYSTEM,
                                None,
                                None,
                            );
                                // P4d fix (whole-branch review): log/push/latch ONLY when the
                                // prod actually fires. An exempt tick (orchestrator has an open
                                // question) must NOT burn META_SETTLE_PRODDED_FOR, or the settle
                                // reminder never re-fires after the answer releases the exemption.
                                // Mirrors momentum_pass, whose set_meta sits inside its else.
                                let _ = store.log_event("herd_settled", None, None, None);
                                actions.push(
                                    "%DROVER-5-SETTLED: all tasks settled; asked orchestrator to close out the goal"
                                        .to_string(),
                                );
                                match active_item.as_ref() {
                                    Some((id, _)) => {
                                        let _ = store.set_meta(META_SETTLE_PRODDED_FOR, id);
                                    }
                                    None => self.settle_prodded_without_item = true,
                                }
                            }
                        }
                    }
                }
            }
        }

        // 4. Momentum: prod whoever is the bottleneck when work exists but nobody's moving it.
        actions.extend(self.momentum_pass(store).unwrap_or_default());

        // 5. Backlog: settle the finished item and feed the herd the next one.
        actions.extend(self.backlog_pass(store));

        #[cfg(feature = "telemetry")]
        if let Some(exp) = self.exporter.as_mut() {
            if let Err(e) = exp.export_tick(store) {
                actions.push(format!("%DROVER-6-OTLP: export deferred ({e})"));
            }
        }

        actions
    }

    /// The hard spend ceiling ([`META_DEADLINE_AT`]). `None` while the herd is
    /// unbounded or still inside its ceiling; otherwise the herd is stopped and
    /// the action line describing it is returned.
    ///
    /// Re-read from the store every tick, never cached in [`Policy`], so a
    /// supervisor that was already running when `up` armed the ceiling still
    /// honours it — [`Herder::new`] reads config exactly once, at construction.
    ///
    /// Three details are load-bearing, and each of them is a way this could
    /// fire and still leave a herd running:
    ///
    /// · The host comes from [`teardown_host`], not `self.host`. `self.host` is
    ///   [`observer_host`], which resolves `config.host` and therefore cannot
    ///   see `up --host tmux`; using it would close nothing over a tmux herd and
    ///   report a clean stop.
    /// · The stop runs as [`StopOrigin::Inside`] — rows before panes — because
    ///   this call is executing in a pane the teardown is about to close.
    /// · The event is logged BEFORE the stop. Everything after `kill_session` on
    ///   the tmux arm is code that may never run, and a herd killed by a clock
    ///   with no record of the clock is indistinguishable from one that crashed.
    fn deadline_check(&mut self, store: &Store) -> Option<String> {
        let deadline = herd_deadline_at(store)?;
        let now = crate::util::now_ms();
        if now < deadline {
            return None;
        }
        match store.list_agents(false) {
            // ⚠ A read that FAILED is not an empty herd, and the difference is
            // the whole feature. `unwrap_or(0)` here treated one busy-database
            // tick — four agents plus a dash all writing to `herd.db` is
            // exactly when SQLITE_BUSY happens, and exactly when the deadline
            // falls — as "nothing to stop", deleted the key, and left the run
            // unbounded for the rest of the night with no event and no action
            // line. Disarming is irreversible; retrying costs one tick.
            Err(_) => return None,
            // Nothing to stop is still worth clearing: a ceiling that outlives
            // its run would fire on the next `up` before a token was spent.
            Ok(agents) if agents.len() <= 1 => {
                let _ = store.delete_meta(META_DEADLINE_AT);
                return None;
            }
            Ok(_) => {}
        }
        // CLAIM the ceiling before acting on it. Two supervisors can tick the
        // same herd at once — `drover herd` headless and the thread inside
        // `drover dash` — and both would otherwise read the same deadline,
        // both log a terminal `herd_deadline_stop`, and both run a teardown,
        // the second over an already-archived roster. The compare-and-delete
        // is the only statement that can settle it; the loser does nothing.
        //
        // It also moves the removal to BEFORE the stop rather than after,
        // which is the right order for a one-shot: a teardown that dies
        // partway must not leave a ceiling armed to fire again. The
        // unconditional clear inside `stop_herd_from` stays — it is what
        // `drover down` needs, and by then this key is already gone.
        match store.claim_meta(META_DEADLINE_AT, &deadline.to_string()) {
            Ok(true) => {}
            // Lost the race, or the key changed under us (a fresh `up`).
            Ok(false) => return None,
            // Could not claim it — same reasoning as the failed roster read
            // above: retry next tick rather than act twice or disarm.
            Err(_) => return None,
        }
        let overdue = crate::util::fmt_duration(now - deadline);
        let detail = format!("hard spend ceiling reached ({overdue} past the deadline)");
        let _ = store.log_event(
            "herd_deadline_stop",
            Some(SUPERVISOR_ID),
            None,
            Some(&detail),
        );
        let session = crate::session_name(&self.workspace);
        let host = teardown_host(&self.workspace, store);
        match stop_herd_from(store, host.as_deref(), &session, StopOrigin::Inside) {
            Ok(report) => Some(format!("HARD STOP — {detail}; {}", report.summary())),
            Err(e) => Some(format!("HARD STOP — {detail}; teardown failed: {e}")),
        }
    }

    fn find_by_role(&self, store: &Store, role: &str) -> Option<String> {
        store
            .list_agents(false)
            .ok()?
            .into_iter()
            .find(|a| crate::roles::canonical_role(&a.role) == role)
            .map(|a| a.id)
    }

    /// Compare a stalled pane's tail fingerprint against the one recorded
    /// at its last nudge. Identical past `loop_break_after` nudges means the
    /// pane is stuck, not silent — escalate to the orchestrator instead of
    /// nudging forever. Escalation is throttled by fingerprint, not time: it
    /// fires once per stuck fingerprint (recorded under the `loop_break`
    /// event kind) and stays quiet on repeat ticks until the pane's output
    /// actually changes. Returns the escalation/quiet action line, or records
    /// the fresh fingerprint and returns `None` so the caller proceeds to nudge.
    fn loop_break_check(
        &self,
        store: &Store,
        agent_id: &str,
        pane: &str,
        host: &dyn PaneHost,
        nudges_since_seen: i64,
    ) -> Option<String> {
        let tail = host.read_tail(pane, 12).unwrap_or_default();
        let fp = pane_fingerprint(&tail);
        let seen_before = store.last_event_detail("nudge_fp", agent_id).ok().flatten();
        if seen_before.as_deref() == Some(fp.as_str())
            && nudges_since_seen >= self.policy.loop_break_after
        {
            // Already escalated on this exact fingerprint — stay quiet (no
            // repeat orchestrator ping, no repeat event) until the pane's
            // output actually changes. Still skip the nudge below so a
            // known-stuck pane isn't nudged either.
            let already_escalated = store
                .last_event_detail("loop_break", agent_id)
                .ok()
                .flatten();
            if already_escalated.as_deref() == Some(fp.as_str()) {
                return Some(format!(
                    "%DROVER-2-LOOP: {agent_id} still looping (already escalated); waiting for output change"
                ));
            }
            let notice = format!(
                "{agent_id} is looping — same pane output across {nudges_since_seen} nudges. Requeue its work or wait for restart."
            );
            if let Some(orchestrator) = self.find_by_role(store, "orchestrator") {
                let _ = store.send_message(
                    SUPERVISOR_ID,
                    &orchestrator,
                    &notice,
                    KIND_SYSTEM,
                    None,
                    None,
                );
            }
            let _ = store.log_event("loop_break", Some(agent_id), None, Some(&fp));
            return Some(format!(
                "%DROVER-2-LOOP: {agent_id} output unchanged across nudges; escalated"
            ));
        }
        let _ = store.log_event("nudge_fp", Some(agent_id), None, Some(&fp));
        None
    }

    /// Prod the bottleneck when the herd has work but nobody's moving it:
    /// the orchestrator when the queue is loaded and nothing is claimed, the
    /// reviewer when reviews are the only work left. Cooldowns live in meta
    /// (not memory) so dash + headless herd never double-nudge.
    fn momentum_pass(&self, store: &Store) -> Result<Vec<String>> {
        let mut actions = Vec::new();
        let counts = store.task_counts()?;
        let now = now_ms();
        let cooldown_ms = self.policy.momentum_cooldown_ms;
        let last = |key: &str| -> i64 {
            store
                .get_meta(key)
                .ok()
                .flatten()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0)
        };
        // DISP-F10: in auto/gated the dispatch pass sweeps the POOLED portion
        // of the queue itself, so only a PINNED unclaimed queued task
        // (`assigned_to IS NOT NULL`) is still the orchestrator's to move; a
        // wholly-pooled queue is left to dispatch and suppressed here. In manual
        // dispatch mode nothing is swept, so momentum keeps prodding on the
        // whole queued count exactly as v0.10.0. Keying on pooled-ness (not
        // mode) keeps DISP-N06 true: an all-pinned project on default `auto`
        // gets today's stuck-queue prod unchanged. A count error degrades to the
        // global queued count — prod-if-in-doubt, never drop throughput.
        // P4f: a queued task the operator HELD (`task block`) is not backlog —
        // `claim_task` refuses it and `dispatchable_tasks` excludes it, so neither
        // the orchestrator nor a worker can act on it. Count only READY queued
        // tasks, or the drover prods the orchestrator to "assign or re-assign"
        // work the operator deliberately withheld. Errors still degrade to the
        // unfiltered count — prod-if-in-doubt, never drop throughput.
        let dispatch_mode = resolve_dispatch_mode(store, &self.workspace).0;
        let ready_queued = store.ready_queued_count().unwrap_or(counts.queued);
        let orch_backlog = if dispatch_mode == "manual" {
            ready_queued
        } else {
            store.pinned_ready_queued_count().unwrap_or(ready_queued)
        };
        // Queue is loaded but nobody is claiming — prod the orchestrator.
        if orch_backlog > 0 && counts.claimed == 0 && now - last("momentum_orch_at") > cooldown_ms {
            if let Some(orch) = self.find_by_role(store, "orchestrator") {
                if store.agent_is_awaiting_answer(&orch).unwrap_or(false) {
                    // P4d: waiting on an answer — not a stalled bottleneck.
                    // P8: and only while that is still true of THIS
                    // registration — see `Store::agent_is_awaiting_answer`.
                } else {
                    let _ = store.send_message(
                    SUPERVISOR_ID,
                    &orch,
                    "Queue has work but nothing is claimed. Assign or re-assign now — keep the herd saturated.",
                    KIND_SYSTEM,
                    None,
                    None,
                );
                    let _ = store.set_meta("momentum_orch_at", &now.to_string());
                    let _ =
                        store.log_event("momentum", Some(&orch), None, Some("queued_unclaimed"));
                    actions.push(
                        "%DROVER-5-MOMENTUM: queue unclaimed — prodded the orchestrator".into(),
                    );
                }
            }
        }
        // Only reviews left — prod the reviewer.
        // `ready_queued`, not `counts.queued`: a held task must not suppress the
        // prod to the ONE party who can release it by passing the prereq.
        if counts.review > 0
            && counts.claimed == 0
            && ready_queued == 0
            && now - last("momentum_rev_at") > cooldown_ms
        {
            if let Some(rev) = self.find_by_role(store, "reviewer") {
                let _ = store.send_message(
                    SUPERVISOR_ID,
                    &rev,
                    "Reviews are the only work left and they're the bottleneck — clear the review queue now.",
                    KIND_SYSTEM,
                    None,
                    None,
                );
                let _ = store.set_meta("momentum_rev_at", &now.to_string());
                let _ = store.log_event("momentum", Some(&rev), None, Some("review_bottleneck"));
                actions.push("%DROVER-5-MOMENTUM: review bottleneck — prodded the reviewer".into());
            }
        }
        Ok(actions)
    }

    /// Reclaim a routed task to the pool, or PARK it once it has cycled the herd
    /// `max_dispatch_attempts` times (DISP-F07). The poison threshold is checked
    /// HERE — the single home for the reclaim decision — so it is enforced on
    /// BOTH reclaim paths: the lease-expiry pass AND the dispatch-pass
    /// assign→claim reclaim. That closes the F2 gap where a
    /// claim→lease-expiry→re-dispatch cycle bumped the counter (via
    /// `return_to_pool`) but never consulted it, poisoning forever. The
    /// pool-return is a compare-and-swap on the assignee the caller observed
    /// (`expected_owner`, F1): a concurrent second reclaim of the same expiry —
    /// or one racing a re-dispatch to a different agent — matches 0 rows in
    /// `return_to_pool` and no-ops before the counter bump and the
    /// `dispatch_reclaim` event. The park surface (deduped `dispatch_parked`
    /// event + orchestrator ping + `%DROVER-3` action line) is emitted here; the
    /// caller narrates a successful reclaim in its own voice.
    fn reclaim_or_park(
        &self,
        store: &Store,
        task: &TaskRecord,
        expected_owner: &str,
        actions: &mut Vec<String>,
    ) -> ReclaimOutcome {
        let attempts = store.dispatch_attempts(&task.id).unwrap_or(0);
        if attempts >= self.policy.max_dispatch_attempts {
            if surface_once(store, "dispatch_parked", &task.id, "parked") {
                if let Some(orch) = self.find_by_role(store, "orchestrator") {
                    let _ = store.send_message(
                        SUPERVISOR_ID,
                        &orch,
                        &format!(
                            "Task {} ({}) cycled the herd {attempts} times without completing — parked. Reassign by hand or cancel it.",
                            task.id, task.title
                        ),
                        KIND_SYSTEM,
                        Some(&task.id),
                        None,
                    );
                }
                actions.push(format!(
                    "%DROVER-3-DISPATCH: task {} parked after {attempts} dispatch attempts",
                    task.id
                ));
            }
            return ReclaimOutcome::Parked;
        }
        match store.return_to_pool(&task.id, expected_owner) {
            Ok(()) => ReclaimOutcome::Reclaimed,
            Err(e) => ReclaimOutcome::Failed(e),
        }
    }

    /// Tick step 2b (DISP-F03/F06/F07/F08): drover's own scheduler. In `auto`
    /// or `gated` dispatch mode it (1) reclaims a routed task whose assignee
    /// went stale before claiming and (2) assigns every ready pooled task to an
    /// idle role-matched agent — one per agent per tick, withholding
    /// gate-flagged tasks in `gated` and surfacing anything it cannot place. In
    /// `manual` it is a no-op, exactly v0.10.0 (DISP-N06: inert until a task is
    /// pooled). Every store error degrades to one action line; this never
    /// returns `Err` and never fails the tick (DISP-N07).
    fn dispatch_pass(&self, store: &Store) -> Vec<String> {
        let mut actions = Vec::new();
        let mode = resolve_dispatch_mode(store, &self.workspace).0;
        if mode == "manual" {
            return actions;
        }

        // (1) Reclaim: a routed task still `queued` (assigned but not yet
        //     claimed — no lease exists, so lease-expiry cannot see it) whose
        //     assignee has gone stale returns to the pool for a live agent next
        //     tick (DISP-F07 assign→claim gap; UC-3). Past max_dispatch_attempts
        //     it is parked once instead of re-cycled (no auto-cancel).
        let stale_ids: Vec<String> = store
            .stale_agents(self.policy.stale_after_ms)
            .unwrap_or_default()
            .into_iter()
            .map(|a| a.id)
            .collect();
        for task in store.list_tasks(None, Some("queued")).unwrap_or_default() {
            if task.target_role.is_none() {
                continue; // pinned — the dispatcher never touches it (DISP-N01).
            }
            let Some(assignee) = task.assigned_to.as_deref() else {
                continue; // already pooled — the match step below handles it.
            };
            if !stale_ids.iter().any(|id| id == assignee) {
                continue; // assignee is alive; leave its claim window open.
            }
            // Reclaim-or-park through the ONE helper (F1 CAS + F2 threshold).
            match self.reclaim_or_park(store, &task, assignee, &mut actions) {
                ReclaimOutcome::Reclaimed => actions.push(format!(
                    "%DROVER-5-DISPATCH: reclaimed {} from stale {assignee} — returned to pool",
                    task.id
                )),
                // Parked: the helper already emitted the park surface.
                ReclaimOutcome::Parked => {}
                ReclaimOutcome::Failed(e) => actions.push(format!(
                    "%DROVER-4-DISPATCH: could not reclaim {} ({e})",
                    task.id
                )),
            }
        }

        // (2) Match: ready pooled tasks × idle role-matched agents, in
        //     priority-then-age order, one assignment per agent per tick.
        let mut idle = store
            .idle_agents(self.policy.stale_after_ms)
            .unwrap_or_default();
        for task in store.dispatchable_tasks().unwrap_or_default() {
            match dispatch_disposition(&task, &mode, store) {
                DispatchDisposition::Skip => {}
                DispatchDisposition::Gated => {
                    if surface_once(store, "gate_pending", &task.id, "required") {
                        actions.push(format!(
                            "%DROVER-5-GATE: {} is gated — approve with `drover gate approve {}`",
                            task.id, task.id
                        ));
                    }
                }
                DispatchDisposition::Auto => match pick_agent(&task, &mut idle) {
                    Some(agent) => match store.dispatch_ready(&task.id, &agent.id) {
                        Ok(true) => actions.push(format!(
                            "%DROVER-5-DISPATCH: dispatched {} to {}",
                            task.id, agent.id
                        )),
                        // Lost race: the guarded UPDATE wrote nothing. The agent
                        // is left consumed for this tick (WIP=1); a later tick
                        // retries the still-pooled task.
                        Ok(false) => {}
                        Err(e) => actions.push(format!(
                            "%DROVER-4-DISPATCH: could not assign {} to {} ({e})",
                            task.id, agent.id
                        )),
                    },
                    None => {
                        let role = task.target_role.as_deref().unwrap_or("");
                        let attempts = store.dispatch_attempts(&task.id).unwrap_or(0);
                        // Sig carries the dispatch generation so a re-strand
                        // after a reclaim (attempts bumped) re-fires, while a
                        // repeat strand in the same generation stays quiet.
                        let sig = format!("{role}#{attempts}");
                        if surface_once(store, "dispatch_strand", &task.id, &sig) {
                            if let Some(orch) = self.find_by_role(store, "orchestrator") {
                                let _ = store.send_message(
                                    SUPERVISOR_ID,
                                    &orch,
                                    &format!(
                                        "Task {} is ready but no idle {role} agent can take it. Add or free a {role}.",
                                        task.id
                                    ),
                                    KIND_SYSTEM,
                                    Some(&task.id),
                                    None,
                                );
                            }
                            actions.push(format!(
                                "%DROVER-4-DISPATCH: task {} ready but no idle {role} — left pooled",
                                task.id
                            ));
                        }
                    }
                },
            }
        }
        actions
    }

    /// Tick step 5 (BACK-F09): in `auto` steering, settle the finished item
    /// and feed the next one. Runs LAST on purpose — after the settle prod
    /// (step 3), so a herd that finished its tasks this tick has already been
    /// asked to close the goal out, and after `momentum_pass` (step 4), so an
    /// item is never advanced on a tick that also diagnosed a bottleneck in
    /// the item being abandoned.
    ///
    /// Every failure degrades to one action line plus a logged event; this
    /// never returns `Err` and never panics (BACK-N04).
    fn backlog_pass(&self, store: &Store) -> Vec<String> {
        if effective_mode(store, &self.workspace) != "auto" {
            return Vec::new();
        }
        let outcome = advance_backlog(&self.workspace, store);

        // Both repeat-suppressed signals re-arm the moment the pass gets past
        // their arm — a condition that cleared once must be reported if it
        // comes back. Done before the match so every non-latching arm re-arms
        // exactly once, in one place.
        if outcome.is_ok() {
            let _ = store.delete_meta(META_BACKLOG_ERROR);
        }
        if !matches!(outcome, Ok(AdvanceOutcome::StampMismatch { .. })) {
            let _ = store.delete_meta(META_BACKLOG_MISMATCH);
        }

        match outcome {
            Ok(AdvanceOutcome::Idle) => Vec::new(),
            Ok(AdvanceOutcome::StampMismatch { id }) => {
                // Latched on the ITEM id: a different item stuck the same way
                // is a new problem and is reported (BACK-F09).
                if latch(store, META_BACKLOG_MISMATCH, &id) {
                    return Vec::new();
                }
                vec![format!(
                    "%DROVER-4-BACKLOG: {id} is active but the goal was retargeted by hand; not settled — `drover backlog release {id}` to requeue it"
                )]
            }
            Ok(AdvanceOutcome::Settled { settled }) => vec![format!(
                "%DROVER-5-BACKLOG: recorded {settled} done; nothing pending to start"
            )],
            Ok(AdvanceOutcome::Started { id, title }) => {
                vec![format!("%DROVER-5-BACKLOG: started {id} — {title}")]
            }
            Ok(AdvanceOutcome::SettledAndStarted { settled, id, title }) => vec![format!(
                "%DROVER-5-BACKLOG: recorded {settled} done; started {id} — {title}"
            )],
            // Any future `Err` path reaching this arm MUST carry a
            // per-tick-STABLE message. The latch below compares the rendered
            // chain against the last one reported, so a chain that varies
            // between two ticks of the same standing condition never matches
            // itself and the latch silently does nothing — the report floods
            // the action lines and the chronicle every 5-15s. That is exactly
            // how the save-failure class escaped the previous wave: the chain
            // named the per-acquisition temp path (see [`crate::backlog::save`],
            // which now names the stable destination instead). Anything
            // per-tick-variable — a temp path, a pid, a timestamp, a duration,
            // an elapsed-ms — belongs in the chronicle event, not in the chain.
            Err(e) => {
                // `{e:#}` not `{e}`: the outermost context is "failed to parse
                // backlog: <path>", and the two things that tell the operator
                // WHAT to fix — the YAML line/column and the OS errno — live in
                // the cause chain, which `{e}` throws away.
                let chain = format!("{e:#}");
                // Latched on the rendered chain, so a different failure re-arms.
                if latch(store, META_BACKLOG_ERROR, &chain) {
                    return Vec::new();
                }
                let _ = store.log_event("backlog_error", None, None, Some(&chain));
                // NOT "or `drover backlog release <id>`". A parse error fails
                // `release` at its own `backlog::load`, the same call that just
                // failed here; a write error fails it a few lines later at its
                // `save`, on the same unwritable directory — driven with
                // `.drover` at 0o555, where `release` and `next` both exit 1
                // with `SQLITE_READONLY_DIRECTORY`. Either way no verb clears
                // the condition. The cause chain above already names the file,
                // the line/column or the errno, which is the whole of what the
                // operator can act on.
                vec![format!(
                    "%DROVER-4-BACKLOG: pass skipped ({chain}) — nothing was changed; fix the cause above by hand (no drover verb can clear it: they read and write the same file and the same directory), and the next tick retries"
                )]
            }
        }
    }

    /// Archive the dead registration and respawn the agent's pane; the fresh
    /// CLI re-joins via the slash command and reclaims the same ID. Verified:
    /// we poll for the rejoin and re-inject once, and if it still fails the
    /// registration is reactivated so the agent stays on the herder's radar.
    fn respawn(&self, store: &Store, agent_id: &str, role: &str) -> Result<bool> {
        let Some(host) = self.host.as_ref() else {
            return Ok(false);
        };
        let team = effective_team(store, &self.workspace);
        let loadout = crate::loadout::load(&self.workspace, role)
            .unwrap_or_else(|_| crate::loadout::Loadout::new(role));
        let base = team
            .agents
            .iter()
            .find(|a| a.id == agent_id)
            .and_then(|a| a.runtime.clone())
            .or_else(|| loadout.runtime.clone())
            .unwrap_or(team.runtime.clone());
        let (runtime, warnings) = loadout.arm(&base, &self.workspace);
        for warning in warnings {
            let _ = store.log_event("loadout_warn", Some(agent_id), None, Some(&warning));
        }

        // Same isolation rule as `up()`: writing roles get a worktree; a
        // deleted-but-still-branched worktree is transparently recreated by
        // `provision` (the herder re-provision requirement).
        let config_git = crate::config::load(&self.workspace).git;
        let isolate =
            config_git.isolation != "off" && crate::gitspace::is_git_repo(&self.workspace);
        let worktree = if isolate && crate::gitspace::writing_role(role) {
            match crate::gitspace::provision(&self.workspace, agent_id) {
                Ok(dir) => {
                    let _ = store.log_event(
                        "workspace_provisioned",
                        Some(agent_id),
                        None,
                        Some(&crate::gitspace::branch_name(agent_id)),
                    );
                    Some(dir)
                }
                Err(e) => {
                    let _ = store.log_event(
                        "workspace_provision_failed",
                        Some(agent_id),
                        None,
                        Some(&e.to_string()),
                    );
                    None
                }
            }
        } else {
            None
        };
        let cwd = worktree.clone().unwrap_or_else(|| self.workspace.clone());

        let _ = store.unregister_agent(agent_id);
        let spec = SpawnSpec {
            agent_id: agent_id.to_string(),
            cwd,
            command: runtime.command,
            args: runtime.args,
        };
        let pane = host.spawn_agent(&spec)?;
        store.set_agent_pane(agent_id, &pane)?;
        let _ = store.log_event("restart", Some(agent_id), None, Some(&pane));

        wait_ready(host.as_ref(), &pane, 60_000);
        host.inject(&pane, &format!("/drover {role} {agent_id}"))?;

        // Verify the rejoin actually landed; a slow CLI gets one more try.
        let deadline = Instant::now() + std::time::Duration::from_secs(90);
        let mut reinjected = false;
        let started = Instant::now();
        while Instant::now() < deadline {
            if let Ok(Some(rec)) = store.get_agent(agent_id) {
                if rec.status == "active" {
                    store.set_agent_pane(agent_id, &pane)?;
                    if let Some(wt_path) = &worktree {
                        let _ = store.set_agent_workspace(
                            agent_id,
                            &crate::gitspace::branch_name(agent_id),
                            &wt_path.to_string_lossy(),
                        );
                    }
                    return Ok(true);
                }
            }
            if !reinjected && started.elapsed().as_secs() > 30 {
                let _ = host.inject(&pane, &format!("/drover {role} {agent_id}"));
                reinjected = true;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        // Join never landed. Reactivate the row (same id, same role) so the
        // agent remains visible and eligible for the next escalation cycle.
        let _ = store.register_agent_unique(agent_id, Some(role), None, Some(&pane));
        let _ = store.log_event(
            "restart_join_pending",
            Some(agent_id),
            None,
            Some("respawned pane did not rejoin within 90s"),
        );
        Ok(true)
    }
}

/// The host handle observers (dash, headless herd, manual nudge) use: the
/// configured host, never booting a down herdr server — supervision degrades
/// to DB-only nudges until the server is back.
pub fn observer_host(workspace: &Path) -> Option<Box<dyn PaneHost>> {
    let config = crate::config::load(workspace);
    let session = crate::session_name(workspace);
    choose_host(Some(&config.host), &session, false).ok()
}

/// The pane host name a teardown must target: what [`up`] actually resolved
/// ([`META_PANE_HOST`]), falling back to `config.host`.
///
/// **The recorded value wins, and that is the entire point of recording it.**
/// `config.host` cannot see `up --host tmux` — which is exactly why
/// [`observer_host`] must not serve a teardown: a `drover down` over a tmux herd
/// that resolved **herdr** would close nothing and report success. The fallback
/// is for a herd started by a pre-P7 binary, which recorded nothing.
///
/// Split out from [`teardown_host`] because it is the only decision in that
/// path: `choose_host` needs a live pane host to say anything at all, so the
/// resolution could not otherwise be tested.
pub fn recorded_pane_host(workspace: &Path, store: &Store) -> String {
    store
        .get_meta(META_PANE_HOST)
        .ok()
        .flatten()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| crate::config::load(workspace).host)
}

/// The host handle a teardown uses: [`recorded_pane_host`], resolved.
///
/// `None` on the same terms as [`observer_host`]: `boot = false`, because
/// booting a detached `herdr server` and blocking up to 10 s on it in order to
/// tear one down is absurd, and because an unreachable host means the panes are
/// already beyond reach — "nothing to stop", not an error.
pub fn teardown_host(workspace: &Path, store: &Store) -> Option<Box<dyn PaneHost>> {
    let session = crate::session_name(workspace);
    choose_host(Some(&recorded_pane_host(workspace, store)), &session, false).ok()
}

/// Nudge an agent right now: inbox message + pane injection when possible.
pub fn nudge_now(
    store: &Store,
    host: Option<&dyn PaneHost>,
    agent_id: &str,
    message: Option<&str>,
) -> Result<()> {
    let agent = store
        .get_agent(agent_id)?
        .with_context(|| format!("no such agent: {agent_id}"))?;
    let text = message.map(str::to_string).unwrap_or_else(|| {
        format!(
            "Manual nudge from the human. Run `drover receive {agent_id}` now and act on anything pending."
        )
    });
    store.send_message(SUPERVISOR_ID, agent_id, &text, KIND_NUDGE, None, None)?;
    if let (Some(pane), Some(host)) = (agent.pane_id.as_deref(), host) {
        if host.is_alive(pane).unwrap_or(false) {
            let _ = host.inject(pane, &text);
        }
    }
    store.log_event("nudge", Some(agent_id), None, Some("manual"))?;
    Ok(())
}

/// Restart one agent with its current loadout: looks up the agent's (canonical)
/// role from the store, builds an observer `Herder`, and reuses the supervisor's
/// respawn path (archive registration + spawn a fresh pane + re-inject the join).
/// Errs if the agent is unknown or no pane host is available.
pub fn respawn_agent(workspace: &Path, agent_id: &str) -> Result<bool> {
    let store = crate::open_store(workspace)?;
    let role = store
        .get_agent(agent_id)?
        .map(|a| crate::roles::canonical_role(&a.role).to_string())
        .with_context(|| format!("no such agent: {agent_id}"))?;
    let host = observer_host(workspace)
        .with_context(|| format!("no pane host available to respawn {agent_id}"))?;
    let herder = Herder::new(workspace, Some(host));
    herder.respawn(&store, agent_id, &role)
}

/// Restart every LIVE agent whose canonical role matches `class`, reusing one
/// observer `Herder`. Returns `(agent_id, ok)` per agent; a per-agent failure is
/// logged and surfaced as `ok=false` rather than aborting the batch. Returns an
/// empty vec (no host needed) when no live agent matches; errs only if a match
/// exists but no pane host is available.
pub fn respawn_class(workspace: &Path, class: &str) -> Result<Vec<(String, bool)>> {
    let store = crate::open_store(workspace)?;
    let ids = live_agents_of_class(&store, class)?;
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let want = crate::roles::canonical_role(class).to_string();
    let host = observer_host(workspace)
        .with_context(|| format!("no pane host available to respawn class {class}"))?;
    let herder = Herder::new(workspace, Some(host));
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        match herder.respawn(&store, &id, &want) {
            Ok(ok) => out.push((id, ok)),
            Err(e) => {
                let _ = store.log_event("respawn_failed", Some(&id), None, Some(&e.to_string()));
                eprintln!("%DROVER-3-RESPAWN: {id} respawn failed: {e}");
                out.push((id, false));
            }
        }
    }
    Ok(out)
}

/// IDs of active (non-archived, non-supervisor) agents whose canonical role
/// equals `class`'s canonical role.
fn live_agents_of_class(store: &Store, class: &str) -> Result<Vec<String>> {
    let want = crate::roles::canonical_role(class);
    Ok(store
        .list_agents(false)?
        .into_iter()
        .filter(|a| a.id != SUPERVISOR_ID)
        .filter(|a| crate::roles::canonical_role(&a.role) == want)
        .map(|a| a.id)
        .collect())
}

/// The roster `drover up` actually launched (with --workers applied), falling
/// back to the dev team for pre-up workspaces.
fn effective_team(store: &Store, workspace: &Path) -> TeamConfig {
    if let Ok(Some(yaml)) = store.get_meta(META_TEAM) {
        if let Ok(team) = serde_yaml::from_str::<TeamConfig>(&yaml) {
            return team;
        }
    }
    crate::teams::load_team(workspace, "dev")
        .unwrap_or_else(|_| crate::teams::default_team("dev").expect("builtin team"))
}

/// The roster `drover up` launches. A fresh restart with NO explicit `--team`
/// restarts the RUNNING herd, so it prefers `META_TEAM` (the roster that
/// actually launched) over `config.team`. Every other path — an explicit
/// `--team`, a non-fresh `up`, or a first fresh launch with no `META_TEAM` yet —
/// uses the requested/configured team.
fn select_up_team(
    store: &Store,
    workspace: &Path,
    opts_team: &Option<String>,
    fresh: bool,
) -> Result<TeamConfig> {
    if fresh && opts_team.is_none() && store.get_meta(META_TEAM)?.is_some() {
        return Ok(effective_team(store, workspace));
    }
    let name = opts_team
        .clone()
        .unwrap_or_else(|| crate::config::load(workspace).team.clone());
    crate::teams::load_team(workspace, &name)
}

fn wait_ready(host: &dyn PaneHost, pane: &str, timeout_ms: u64) {
    let deadline = Instant::now() + std::time::Duration::from_millis(timeout_ms);
    while Instant::now() < deadline {
        if host.is_ready(pane).unwrap_or(false) {
            // A ready foreground program still needs a beat to draw its UI.
            std::thread::sleep(std::time::Duration::from_millis(1500));
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
}

// --- drover up: the one-command launch ---

pub struct UpOptions {
    /// None = the team from .drover/drover.yml (default "dev").
    pub team: Option<String>,
    pub goal: Option<String>,
    pub workers: Option<usize>,
    /// None = the host from .drover/drover.yml (default "herdr").
    pub host: Option<String>,
    pub fresh: bool,
    pub attach: bool,
    /// Skip git worktree isolation for writing agents (spawn in the shared tree).
    pub no_isolation: bool,
    /// Spawn without verifying the environment first. A documented last resort:
    /// nothing in-tree needs it, because [`preflight`]'s PATH check is
    /// conditional on a known runtime (spec §3.2).
    pub skip_preflight: bool,
    /// This run's hard spend ceiling in seconds, overriding
    /// `policy.max_runtime_s`. `Some(0)` disarms a configured ceiling for one
    /// run; `None` falls back to config. See [`META_DEADLINE_AT`].
    pub deadline_s: Option<u64>,
}

/// Meta key remembering the dashboard's pane, so a teardown can clear it.
const META_DASH_PANE: &str = "dash_pane";

/// Meta key holding every pane [`up`] spawned this run, banked at spawn time.
///
/// `up` records an agent's pane in the DB with `store.set_agent_pane`, and that
/// call sits inside its `if joined` branch — so an agent that spawned and never
/// joined has **no agent row and no `pane_id` at all** (it never registered),
/// and its pane id survives only inside a `join_pending` event's detail string.
/// A teardown reading `list_agents` plus [`META_DASH_PANE`] would therefore miss
/// exactly the herd an off switch exists to stop: panes open, nothing joined.
/// Banking the id before the join wait closes that hole.
///
/// [`teardown_panes`] rewrites it to the panes that were still alive after their
/// close, so `up --fresh` and `drover down` start the next run with a record of
/// exactly what they failed to stop — usually empty, and never a pane that is
/// gone.
const META_SPAWNED_PANES: &str = "spawned_panes";

/// Meta key recording the pane host [`up`] actually resolved.
///
/// Nothing recorded it before P7, and [`observer_host`] reads `config.host` —
/// so it cannot see `up --host tmux`. Without this key a later `drover down`
/// over a tmux herd would resolve **herdr**, close nothing, and report success.
/// `up` writes what `choose_host` actually handed back (never the requested
/// preference, which can drift from it); readers fall back to `config.host` when
/// the key is absent, which is how a herd started by an older binary looks.
pub const META_PANE_HOST: &str = "pane_host";

/// Meta key holding this run's hard spend ceiling as an ABSOLUTE deadline in
/// epoch milliseconds, or absent when the herd is running unbounded.
///
/// Absolute, not "started at + a duration", so the answer to *when does this
/// stop* is one read with nothing to recompute, and so a supervisor that
/// restarts mid-run inherits the same instant rather than starting the clock
/// again — a restarting supervisor extending its own ceiling is the one bug
/// this feature cannot afford.
///
/// Written by [`up`] and by nothing else, cleared by [`stop_herd_from`], so a
/// ceiling never outlives the run it was armed for. [`Herder::tick`] re-reads it
/// every tick rather than caching it in [`Policy`]: a supervisor that was
/// already running when `up` armed the ceiling must still honour it.
pub const META_DEADLINE_AT: &str = "herd_deadline_at";

/// This run's hard deadline, or `None` when unbounded. A junk value reads as
/// `None` — [`crate::util::parse_duration_secs`] refuses a malformed ceiling at
/// the command line, so anything unparseable here is a corrupted DB, and
/// refusing to supervise a herd at all because one meta row is unreadable would
/// be worse than running it unbounded.
pub fn herd_deadline_at(store: &Store) -> Option<i64> {
    store.meta_timestamp(META_DEADLINE_AT).ok().flatten()
}

/// Pane ids banked in [`META_SPAWNED_PANES`], newline-separated. Tolerates a
/// missing/blank key — an absent record means "no pane was banked", never an
/// error worth failing a teardown over.
fn spawned_panes(store: &Store) -> Vec<String> {
    store
        .get_meta(META_SPAWNED_PANES)
        .ok()
        .flatten()
        .map(|raw| {
            raw.lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Bank one pane id in [`META_SPAWNED_PANES`]. Best-effort on purpose: failing
/// `up` because a bookkeeping write did not land would trade a stoppable herd
/// for no herd at all.
fn record_spawned_pane(store: &Store, pane: &str) {
    let mut panes = spawned_panes(store);
    if panes.iter().any(|p| p == pane) {
        return;
    }
    panes.push(pane.to_string());
    let _ = store.set_meta(META_SPAWNED_PANES, &panes.join("\n"));
}

/// What one [`teardown_panes`] pass actually did, so the caller can report the
/// truth instead of asserting success.
#[derive(Debug, Default)]
pub struct TeardownReport {
    /// Agent panes closed: registered `pane_id`s plus any pane banked at spawn
    /// time, de-duplicated. Excludes the dashboard. Empty on the tmux arm,
    /// which kills the session rather than enumerating panes — read
    /// `session_killed` there.
    pub agent_panes: Vec<String>,
    /// The dashboard pane, when one was recorded and closed.
    pub dash_pane: Option<String>,
    /// Panes that STILL reported alive after the close attempt. `close` is
    /// best-effort on both hosts, so a non-empty list means the herd is not
    /// stopped and the caller must say so.
    pub survivors: Vec<String>,
    /// Panes drover knows of that could not be touched **at all**, because no
    /// pane host was reachable.
    ///
    /// Deliberately not folded into `survivors`: those had `close` called on
    /// them and refused, these were never even checked, so their state is
    /// *unknown* rather than *bad*. Both bar the caller from claiming the herd
    /// stopped — an unchecked pane is not a stopped pane — but only this one
    /// tells the operator the fix is to make the pane host reachable and run
    /// `drover down` again.
    pub unreachable: Vec<String>,
    /// The tmux session was killed outright, taking every pane with it.
    pub session_killed: bool,
}

/// Close every pane this herd owns, leaving every byte of state intact.
///
/// The ONE teardown path: `up --fresh` calls it, and so does `drover down`.
/// Keeping it single is not stylistic — DEP-F07 (a guard applied to one of two
/// copies of a path) is this codebase's most-repeated defect, recurring across
/// P4b-2 and P4f, and a second copy of this logic would be the third
/// recurrence by construction.
///
/// `host: None` means the herdr server is unreachable: nothing can be closed —
/// or even checked, which is the half that matters — so every pane drover knows
/// of comes back in `unreachable`, and the recorded ids are deliberately LEFT IN
/// PLACE so a later reachable teardown can still find them.
///
/// ⚠ **It must never call [`choose_host`].** `choose_host(.., boot = true)`
/// spawns a detached `herdr server` and blocks up to 10 s — booting a pane host
/// in order to tear one down. Callers resolve the host themselves ([`up`] from
/// its own `choose_host`, observers from [`observer_host`]) and hand it in.
///
/// `session` is needed because `TmuxHost::kill_session` and `session_exists` are
/// **inherent methods on `TmuxHost`, not on the `PaneHost` trait**, so the tmux
/// arm cannot go through `host` at all and builds its own handle. The host's own
/// `name()` selects the arm — never a caller-supplied string, which can drift
/// from what was actually constructed.
pub fn teardown_panes(
    store: &Store,
    host: Option<&dyn PaneHost>,
    session: &str,
) -> Result<TeardownReport> {
    let mut report = TeardownReport::default();

    // Candidate panes, in discovery order and de-duplicated. `list_agents(true)`
    // — include_archived — is load-bearing: `unregister_agent` flips the row to
    // `archived` but leaves `pane_id` set, so an archived registration can still
    // own a live pane, and any herd that has seen a `drover leave` has one.
    let mut candidates: Vec<String> = Vec::new();
    let candidate = |pane: String, out: &mut Vec<String>| {
        if !out.contains(&pane) {
            out.push(pane);
        }
    };
    for agent in store.list_agents(true)? {
        if let Some(pane) = agent.pane_id {
            candidate(pane, &mut candidates);
        }
    }
    for pane in spawned_panes(store) {
        candidate(pane, &mut candidates);
    }
    let dash = store.get_meta(META_DASH_PANE)?;

    // No host = the herdr server is unreachable (or tmux is not installed).
    // The candidate scan above still ran, and that is the point: the caller has
    // to know WHICH panes went unchecked, because a herd with recorded panes and
    // no way to look at them is a herd that may well still be running. The ids
    // are left in place so a later reachable teardown can still find them.
    let Some(host) = host else {
        report.unreachable = candidates;
        if let Some(pane) = dash {
            candidate(pane, &mut report.unreachable);
        }
        return Ok(report);
    };

    // Panes we asked the host to take down, for the liveness re-read below.
    let mut attempted: Vec<String> = Vec::new();
    if host.name() == "tmux" {
        let tmux = crate::host::TmuxHost::new(session);
        // The existence check is NOT decoration: `kill_session` shells through
        // `run_ok`, which bails on a non-zero exit, so killing a session that is
        // not there is a hard error. It is what lets `drover down` exit 0 over a
        // herd that is not running.
        if tmux.session_exists() {
            tmux.kill_session()?;
            report.session_killed = true;
            // The kill takes every pane in the session with it, so each
            // candidate counts as a close attempt for the re-read.
            attempted.extend(candidates.iter().cloned());
            attempted.extend(dash.clone());
        }
    } else {
        for pane in &candidates {
            if host.is_alive(pane).unwrap_or(false) {
                let _ = host.close(pane);
                report.agent_panes.push(pane.clone());
                attempted.push(pane.clone());
            }
        }
        if let Some(pane) = dash.clone() {
            if host.is_alive(&pane).unwrap_or(false) {
                let _ = host.close(&pane);
                attempted.push(pane.clone());
                report.dash_pane = Some(pane);
            }
        }
    }

    // `close` is best-effort on both hosts — `up --fresh` has always swallowed
    // its result — so "we called close" is not "the pane is gone". Re-read
    // liveness and let the caller report what survived rather than claiming the
    // herd stopped when it did not.
    for pane in &attempted {
        if host.is_alive(pane).unwrap_or(false) {
            report.survivors.push(pane.clone());
        }
    }

    // Both keys are drover's record of WHERE THE PANES ARE, so they are rewritten
    // to what is still alive rather than cleared: a pane that outlived its close
    // is still out there, and forgetting its id strands it for good. That is not
    // hypothetical for either key — a pane that spawned and never joined has no
    // agent row and no `pane_id`, so META_SPAWNED_PANES is its ONLY record, and
    // the dashboard's id lives only in META_DASH_PANE (where `up` also reads it
    // to decide whether to spawn a second dashboard).
    //
    // ⚠ Small deliberate behaviour change: before P7 only the herdr arm cleared
    // META_DASH_PANE and the tmux arm left a stale id behind. Harmless there
    // (`up` re-probes liveness before reusing it) but wrong for a shared
    // teardown, so both arms maintain it now.
    let dash_survived = dash
        .as_deref()
        .is_some_and(|pane| report.survivors.iter().any(|s| s == pane));
    if !dash_survived {
        let _ = store.delete_meta(META_DASH_PANE);
    }
    let still_out_there: Vec<&str> = report
        .survivors
        .iter()
        .map(String::as_str)
        .filter(|pane| Some(*pane) != dash.as_deref())
        .collect();
    if still_out_there.is_empty() {
        let _ = store.delete_meta(META_SPAWNED_PANES);
    } else {
        let _ = store.set_meta(META_SPAWNED_PANES, &still_out_there.join("\n"));
    }
    Ok(report)
}

/// What one [`retire_herd`] pass did, so `drover down` can report the truth
/// instead of asserting success.
#[derive(Debug, Default)]
pub struct RetireReport {
    /// Agents archived by this pass, in scan order.
    pub archived: Vec<String>,
    /// Tasks released, each paired with the agent that had been holding it.
    pub released: Vec<(String, crate::store::ReclaimedTask)>,
    /// Agents whose retirement failed, with the reason. Never fatal — see the
    /// per-agent tolerance paragraph below.
    pub failed: Vec<(String, String)>,
}

/// Retire every agent in the herd: the mass form of `drover leave`, and the
/// second half of `drover down` after [`teardown_panes`] has closed the panes.
///
/// Archiving is not bookkeeping politeness. An agent left `active` behind a
/// closed pane is exactly the shape [`Herder::tick`]'s escalation ladder
/// respawns, so a `down` that only closed panes would be undone by the next
/// supervision pass — the operator would stop the herd and watch it come back.
///
/// Each agent goes through `store.rs:Store::retire_agent`, never
/// `unregister_agent`: a `down` is a departure, so the task the agent held is
/// released in the same transaction as its archival. Closing four panes over
/// four `unregister_agent` calls would create P8's orphan strand four times in
/// one command.
///
/// **Scanned with `list_agents(true)`** — the same include-archived scan the
/// teardown needs, because an archived row can still own a live pane. Rows that
/// are already archived are SKIPPED rather than retired: `unregister_agent`
/// hard-errors on them, and every herd that has seen a `drover leave` (and
/// every second `drover down`) has one, so retiring them would make the off
/// switch fail partway through on its most ordinary invocation.
///
/// **The supervisor is out of scope.** `SUPERVISOR_ID` is drover's own identity
/// rather than a spawned agent: it owns no pane, `ensure_supervisor_registered`
/// reactivates it on the next `up`, and `store.rs:Store::insert_question`
/// requires it active — archiving it would make `drover ask` fail between a
/// `down` and the next `up`, blaming an agent the operator never started.
///
/// **A failure is tolerated PER AGENT.** `retire_agent` is deliberately
/// all-or-nothing *within* one agent (its transaction rolls back, so an
/// archival is never committed without its reclaim), and its doc comment hands
/// the whole-herd caller the opposite duty explicitly: keep going, and say who
/// failed. Propagating here would stop the off switch at the first bad agent
/// and leave the rest of the herd running with no report of why.
pub fn retire_herd(store: &Store) -> Result<RetireReport> {
    let mut report = RetireReport::default();
    for agent in store.list_agents(true)? {
        if agent.id == SUPERVISOR_ID || agent.status != "active" {
            continue;
        }
        let id = agent.id;
        match store.retire_agent(&id) {
            Ok(released) => {
                for task in released {
                    report.released.push((id.clone(), task));
                }
                report.archived.push(id);
            }
            // The status check above already skips the common "already gone"
            // case; what reaches here is a real write failure, or another
            // process archiving this id between the scan and the retire.
            Err(e) => report.failed.push((id, format!("{e:#}"))),
        }
    }
    Ok(report)
}

/// Everything one [`stop_herd`] pass did, plus the two verdicts its caller
/// prints. The verdicts live here rather than in `main.rs:cmd_down` because
/// deciding whether an off switch may claim success is the only judgement in the
/// verb, and a judgement made inside a `fn main` helper cannot be tested.
#[derive(Debug)]
pub struct StopReport {
    pub panes: TeardownReport,
    pub retired: RetireReport,
}

impl StopReport {
    /// Nothing was found to stop: no pane closed, none left unaccounted for, and
    /// no agent to archive. The ordinary second `drover down`, and the reason
    /// the verb exits 0 there instead of erroring.
    pub fn nothing_to_stop(&self) -> bool {
        !self.panes.session_killed
            && self.panes.agent_panes.is_empty()
            && self.panes.dash_pane.is_none()
            && self.panes.unreachable.is_empty()
            && self.retired.archived.is_empty()
            && self.retired.failed.is_empty()
    }

    /// The herd is **provably** stopped: every pane drover knows of is gone, and
    /// every agent was archived.
    ///
    /// The predicate is *"is any known pane unaccounted for"*, not *"did a pane
    /// host answer"*. The distinction is load-bearing in both directions:
    ///
    /// - An unreachable host over a herd with recorded panes is NOT a stop —
    ///   nothing was closed and nothing was even checked, so claiming otherwise
    ///   is the one lie an off switch must never tell.
    /// - A herd drover holds no pane id for has nothing unaccounted for, so it
    ///   IS wholly stopped whether or not a host answered. Hedging there would
    ///   make an ordinary `drover down` over a CLI-joined herd report a partial
    ///   stop for a pane that never existed.
    ///
    /// What drover cannot see it cannot claim either way; spec §4 states that
    /// limit (a pane whose id was lost to a failed respawn is beyond `down`).
    pub fn wholly_stopped(&self) -> bool {
        self.panes.survivors.is_empty()
            && self.panes.unreachable.is_empty()
            && self.retired.failed.is_empty()
    }

    /// One herd-log line for a stop nobody asked for interactively — the spend
    /// ceiling firing while the operator is asleep. It is the only account of
    /// that event they will read, so it states what did NOT stop as loudly as
    /// what did: a ceiling that reports "stopped" over panes still burning
    /// tokens is the same lie [`StopReport::wholly_stopped`] exists to refuse.
    pub fn summary(&self) -> String {
        let mut parts = vec![format!("{} agent(s) archived", self.retired.archived.len())];
        if self.panes.session_killed {
            parts.push("tmux session killed".to_string());
        } else {
            let closed = self.panes.agent_panes.len() + usize::from(self.panes.dash_pane.is_some());
            parts.push(format!("{closed} pane(s) closed"));
        }
        if !self.panes.survivors.is_empty() {
            parts.push(format!(
                "{} pane(s) STILL RUNNING",
                self.panes.survivors.len()
            ));
        }
        if !self.panes.unreachable.is_empty() {
            parts.push(format!(
                "{} pane(s) UNREACHABLE — run `drover down`",
                self.panes.unreachable.len()
            ));
        }
        if !self.retired.failed.is_empty() {
            parts.push(format!(
                "{} agent(s) FAILED to archive",
                self.retired.failed.len()
            ));
        }
        parts.join(", ")
    }
}

/// Agent panes that are still running, as `(agent_id, pane_id)` — what
/// `drover clean` must not silently orphan when it deletes the database.
///
/// **Degrades, never refuses.** `clean` is the documented recovery for a broken
/// workspace, so `host: None` — an unreachable pane host, or a store the caller
/// could not even open — yields an empty list and `clean` proceeds. Refusing on
/// an unanswerable probe would break `clean` on exactly the case it exists to
/// rescue.
///
/// The predicate is `pane_id.is_some() && is_alive(pane)`, not mere agent
/// existence: `cmd_join` records `None` for a CLI-joined agent, which has no
/// pane to orphan. `include_archived` is load-bearing for the opposite reason —
/// archiving a row does not close its pane, and a `down` that could not reach
/// the host leaves exactly that state behind.
pub fn live_agent_panes(store: &Store, host: Option<&dyn PaneHost>) -> Vec<LivePane> {
    let Some(host) = host else {
        return Vec::new();
    };
    let mut live: Vec<LivePane> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    if let Ok(agents) = store.list_agents(true) {
        for agent in agents {
            let Some(pane) = agent.pane_id else { continue };
            if !seen.insert(pane.clone()) {
                continue;
            }
            if host.is_alive(&pane).unwrap_or(false) {
                live.push(LivePane {
                    agent: Some(agent.id),
                    pane,
                });
            }
        }
    }
    // ⚠ The same catch that made `down` an off switch at all: `up` records an
    // agent's `pane_id` only inside its `if joined` branch, so an agent that
    // spawned and never joined has NO row and no pane id — and that is exactly
    // the herd you most need protecting from a wipe. META_SPAWNED_PANES is its
    // only record. (It holds agent panes only; the dashboard lives in
    // META_DASH_PANE, and an open dashboard is not a reason to refuse a clean.)
    for pane in spawned_panes(store) {
        if !seen.insert(pane.clone()) {
            continue;
        }
        if host.is_alive(&pane).unwrap_or(false) {
            live.push(LivePane { agent: None, pane });
        }
    }
    live
}

/// One agent pane still running, as [`live_agent_panes`] found it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LivePane {
    /// The agent that owns it, or `None` for a pane banked at spawn time whose
    /// agent never joined — it has no row to name.
    pub agent: Option<String>,
    pub pane: String,
}

impl LivePane {
    /// How the pane reads in a refusal: `w1 (pane %3)`, or
    /// `pane %5 (spawned, never joined)` when there is no agent to name.
    pub fn describe(&self) -> String {
        match &self.agent {
            Some(id) => format!("{id} (pane {})", self.pane),
            None => format!("pane {} (spawned, never joined)", self.pane),
        }
    }
}

/// Stop the herd: close its panes, then retire its agents. **The whole of
/// `drover down`**, and the only thing `main.rs:cmd_down` does besides resolving
/// a workspace and printing.
///
/// It exists so the verb's behaviour is reachable from a test. `cmd_down` cannot
/// be: it resolves its own store and pane host, so a test of it would need a
/// real workspace and a real herdr server. A composition test that re-enacted
/// these two calls instead would be a second copy of the sequence — the DEP-F07
/// shape ([`teardown_panes`]'s doc comment names it) — and measurably not a test
/// of `down`: with the teardown call deleted from `cmd_down`, the whole suite
/// stayed green.
///
/// **Panes first, agent rows second.** Closing the pane of an already-archived
/// agent is harmless; archiving an agent whose pane is still running is not,
/// because an archived row is invisible to [`Herder::tick`]'s escalation ladder
/// and nothing would ever look at that pane again.
///
/// That reasoning holds for an operator running `drover down` from outside the
/// herd. It inverts for a supervisor stopping the herd it is running inside —
/// see [`StopOrigin`] and [`stop_herd_from`].
pub fn stop_herd(store: &Store, host: Option<&dyn PaneHost>, session: &str) -> Result<StopReport> {
    stop_herd_from(store, host, session, StopOrigin::Outside)
}

/// Who is running a teardown, which decides the ORDER of its two halves.
///
/// This is not a preference. `up` spawns the dashboard — and the supervisor
/// thread inside it — as a pane of the very session it manages, so a
/// supervisor-initiated stop is a process closing the pane it is executing in.
/// On the tmux arm [`teardown_panes`] calls `kill_session`, which takes the
/// whole session down **including the caller**; on the herdr arm it closes the
/// dash pane in the same loop. Either way the calling process can die partway
/// through, and whatever had not run yet never runs.
///
/// So the two halves are ordered by which one can afford to be the casualty:
///
/// · `Outside` — panes, then rows. The classic `drover down`.
/// · `Inside` — **rows, then panes.** Archiving is the durable record and it
///   cannot kill anyone; pane teardown is the half that can kill the caller, so
///   it goes last. If the process does die mid-teardown the DB already says the
///   herd is retired, which is true, and the surviving panes are still
///   recoverable: [`teardown_panes`] scans `list_agents(true)` — archived
///   included, `pane_id` intact — so a later `drover down` finds and closes
///   exactly them.
///
/// Getting this backwards would leave every agent row `active` with its pane
/// dead, and `doctor --herd` would certify a herd that has already stopped —
/// the P8 condition, manufactured by the feature meant to end runaway runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopOrigin {
    /// An operator, in their own process, outside the herd's panes.
    Outside,
    /// The supervisor, from inside a pane this teardown is about to close.
    Inside,
}

/// Stop the herd, ordering the teardown by who is asking ([`StopOrigin`]).
/// Always clears [`META_DEADLINE_AT`] — a ceiling belongs to one run, and a
/// stale one would fire on the next `up` before anything had a chance to spend.
pub fn stop_herd_from(
    store: &Store,
    host: Option<&dyn PaneHost>,
    session: &str,
    origin: StopOrigin,
) -> Result<StopReport> {
    let _ = store.delete_meta(META_DEADLINE_AT);
    match origin {
        StopOrigin::Outside => {
            let panes = teardown_panes(store, host, session)?;
            let retired = retire_herd(store)?;
            Ok(StopReport { panes, retired })
        }
        StopOrigin::Inside => {
            let retired = retire_herd(store)?;
            let panes = teardown_panes(store, host, session)?;
            Ok(StopReport { panes, retired })
        }
    }
}

/// The runtime command each agent will actually be spawned with, resolved the
/// same way [`up`]'s spawn loop resolves it: per-agent override, then the class
/// loadout, then the team default. One entry per agent, in roster order.
///
/// ⚠ Deliberately does **not** call [`crate::loadout::Loadout::arm`]. `arm` has
/// side effects — it writes `.drover/mcp/*.json` and emits warnings `up` prints
/// — and a preflight must not mutate the workspace before it has decided whether
/// to launch at all. `arm` provably never touches `command`, only `args`, so
/// `base.command` is the same string the spawn loop will use.
///
/// `up`'s error tolerance is replicated exactly (`loadout::load(…)
/// .unwrap_or_else(|_| Loadout::new(…))`): a corrupt loadout degrades to defaults
/// and the agent still spawns, so a stricter preflight would refuse launches that
/// work today.
fn resolved_runtimes(workspace: &Path, team: &crate::teams::TeamConfig) -> Vec<String> {
    team.agents
        .iter()
        .map(|agent| {
            let loadout = crate::loadout::load(workspace, &agent.role)
                .unwrap_or_else(|_| crate::loadout::Loadout::new(&agent.role));
            agent
                .runtime
                .clone()
                .or_else(|| loadout.runtime.clone())
                .unwrap_or_else(|| team.runtime.clone())
                .command
        })
        .collect()
}

/// Install directories to search after `PATH`, mirroring the GUI's own
/// `resolve_bin` tiers.
///
/// ⚠ Load-bearing, not a nicety. **The GUI's DEPLOY button shells `drover up`**,
/// and a Finder-launched `.app` inherits a minimal `PATH`
/// (`/usr/bin:/bin:/usr/sbin:/sbin`) that excludes both of these — `resolve_bin`
/// in `gui/src-tauri` says so in its own doc comment, which is why it searches
/// `~/.local/bin` to find the binary at all. A PATH-only preflight would
/// therefore hard-bail on every machine whose `drover` lives in `~/.cargo/bin`
/// or `~/.local/bin` — i.e. every `cargo install` — while the agents themselves
/// would have found it perfectly well, because a herdr pane inherits the
/// *server's* environment, not the launcher's.
///
/// So the question asked is **"is a matching CLI installed on this machine"**,
/// not "is it on the PATH of whatever launched me". Spec §4 already states the
/// residual limit: presence here never proves presence in the pane.
fn fallback_bin_dirs() -> Vec<PathBuf> {
    let Some(home) = std::env::var_os("HOME") else {
        return Vec::new();
    };
    let home = PathBuf::from(home);
    vec![
        home.join(".local").join("bin"),
        home.join(".cargo").join("bin"),
    ]
}

/// Where `command` resolves, or `None` if nowhere. `extra_dirs` is searched
/// after `PATH` (see [`fallback_bin_dirs`]); it is a parameter so the tiers are
/// testable without mutating the process environment.
///
/// A **relative** path returns `None` and callers must not treat that as
/// missing: it resolves against the agent's own cwd — a writing role's is its
/// git worktree, not this process's directory — so any answer computed here
/// would be about a different directory.
fn resolve_binary_in(command: &str, extra_dirs: &[PathBuf]) -> Option<PathBuf> {
    let direct = Path::new(command);
    if direct.is_absolute() {
        return direct.is_file().then(|| direct.to_path_buf());
    }
    if command.contains(std::path::MAIN_SEPARATOR) {
        return None;
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(command);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    extra_dirs
        .iter()
        .map(|dir| dir.join(command))
        .find(|candidate| candidate.is_file())
}

fn resolve_binary(command: &str) -> Option<PathBuf> {
    resolve_binary_in(command, &fallback_bin_dirs())
}

/// Is this runtime command reachable? A relative path is reported available
/// **without being checked** — see [`resolve_binary_in`]. Refusing a launch on
/// an answer computed against the wrong directory would be worse than the gap.
fn binary_available(command: &str) -> bool {
    if !Path::new(command).is_absolute() && command.contains(std::path::MAIN_SEPARATOR) {
        return true;
    }
    resolve_binary(command).is_some()
}

/// The version of the installed `drover` — field 2 of `drover 0.18.0`.
///
/// Runs the binary [`resolve_binary`] actually found, not a bare `drover`: the
/// two differ in exactly the case [`fallback_bin_dirs`] exists for, and spawning
/// by name there would report "did not answer" for a binary that is fine.
///
/// `None` means it did not answer: the spawn failed (ENOENT between the scan and
/// the spawn), it exited non-zero, or the output does not parse. Assuming output
/// would let a broken binary pass the check.
fn path_drover_version() -> Option<String> {
    let bin = resolve_binary("drover")?;
    let out = std::process::Command::new(bin)
        .arg("--version")
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.split_whitespace().nth(1).map(str::to_string)
}

/// Preconditions [`up`] must satisfy **before it spawns or tears down anything**.
///
/// Extracted as a free function with injected lookups because `up` itself is
/// untestable in-process — it resolves a real pane host, spawns real agent CLIs
/// and sleeps in `wait_ready`, and `herd/backlog.rs` says so. The logic lives
/// here; `up` keeps only the wiring.
///
/// Returns the one-line report to print on success. A failure is a hard error
/// naming the precise fix: proceeding past a failed precondition costs the 120 s
/// join deadline per agent — about eight minutes for the default four-agent team
/// — and cannot succeed.
///
/// ## Check (1) is CONDITIONAL — spec §3.2, amended twice
///
/// `drover`-on-PATH is required *because* every agent is driven by the injected
/// `/drover <role> <id>` slash command, whose body shells bare `drover`. That is
/// true only of agents running a real AI CLI, so the check applies **only when at
/// least one resolved runtime command is in [`crate::loadout::KNOWN_RUNTIMES`]**.
/// A scripted runtime reaches drover another way — which is exactly how
/// `sim/simup.sh` works (its command is `env`, and it injects `DROVER_BIN`), so
/// the sim is exempt **by construction**, with no flag and no harness edit. The
/// earlier `--skip-preflight`-only design was aimed at the wrong condition: it
/// would also have broken `sim/live.sh`'s fake tier, and it would have failed on
/// every developer machine during the slice that introduced it, because the crate
/// bumps to a version no installed `drover` has yet.
///
/// ## What it does NOT prove — spec §4
///
/// Presence, not health, and not the **pane's** environment: `spawn_agent` passes
/// no `--env`, so a herdr pane inherits the herdr *server's* environment, not this
/// shell's. A `drover` here does not guarantee one there. It catches the common
/// case, which is the whole claim.
pub fn preflight(
    runtimes: &[String],
    running_version: &str,
    installed: &dyn Fn(&str) -> bool,
    drover_on_path_version: &dyn Fn() -> Option<String>,
) -> Result<String> {
    let mut distinct: Vec<&str> = runtimes.iter().map(String::as_str).collect();
    distinct.sort_unstable();
    distinct.dedup();
    if distinct.is_empty() {
        // An empty roster spawns nothing, so there is nothing to verify. It is
        // still a failure — `up_verdict` says so at the banner, where the
        // operator can be told which roster was empty.
        return Ok("empty roster — nothing to verify".to_string());
    }

    let mut notes: Vec<String> = Vec::new();

    // (1) `drover` on PATH, and the same one — conditional, see above.
    if distinct
        .iter()
        .any(|c| crate::loadout::KNOWN_RUNTIMES.contains(c))
    {
        if !installed("drover") {
            anyhow::bail!(
                "`drover` is not on PATH, but every line of join doctrine shells it bare — \
                 the agents would spawn and never reach the herd.\n      \
                 Install it:      cargo install --path .\n      \
                 Or spawn anyway: drover up --skip-preflight"
            );
        }
        match drover_on_path_version() {
            None => anyhow::bail!(
                "`drover` is on PATH but `drover --version` did not run — \
                 the agents would shell a binary that does not answer.\n      \
                 Reinstall:       cargo install --path . --force\n      \
                 Or spawn anyway: drover up --skip-preflight"
            ),
            Some(v) if v != running_version => anyhow::bail!(
                "`drover` on PATH is v{v}, but this herd is v{running_version} — \
                 the agents would run a different drover than the one launching them.\n      \
                 Reinstall:       cargo install --path . --force\n      \
                 Or spawn anyway: drover up --skip-preflight"
            ),
            Some(v) => notes.push(format!("drover v{v} on PATH")),
        }
    }

    // (2) every distinct runtime CLI the loaded team needs.
    let missing: Vec<&str> = distinct.iter().copied().filter(|c| !installed(c)).collect();
    if !missing.is_empty() {
        anyhow::bail!(
            "runtime CLI not installed: {} — those panes would open on nothing.\n      \
             Install it, or point the team at a CLI you have (`drover setup` lists the ones \
             drover knows).\n      \
             Or spawn anyway: drover up --skip-preflight",
            missing.join(", ")
        );
    }
    notes.push(format!("{} installed", distinct.join(", ")));

    Ok(notes.join(" · "))
}

/// What [`up`] should say, and whether it should succeed.
///
/// Extracted so the decision is reachable from a test — `up` itself is not
/// (testability contract). Before this, the closing banner printed
/// `team.agents.len()`: the number of agents *requested*, never the number that
/// joined, followed unconditionally by `Ok(())`. A herd where every agent failed
/// to register reported itself live and exited 0.
pub struct UpVerdict {
    /// Bold headline: what happened.
    pub headline: String,
    /// The count line — how many of how many, and how long it took.
    pub detail: String,
    /// `Some(remedy)` exactly when `up` must exit non-zero.
    pub failure: Option<String>,
}

/// Decide the banner and the exit disposition.
///
/// **Non-zero iff ZERO agents joined.** The asymmetry is deliberate (spec §3.3):
/// a partial herd is a real, supported state — `up` logs `join_pending` for
/// exactly that reason, and a late `drover join` reactivates the agent against
/// the pane already banked — so it stays exit 0 with an explicit `N of M` line
/// rather than breaking scripted callers that spawn a working herd. A zero-join
/// herd is never anything but a failure.
pub fn up_verdict(requested: usize, joined: usize, elapsed_secs: f64) -> UpVerdict {
    let plural = |n: usize| if n == 1 { "agent" } else { "agents" };
    if requested == 0 {
        return UpVerdict {
            headline: "🚫 nothing to spawn".to_string(),
            detail: format!("empty roster in {elapsed_secs:.1}s"),
            failure: Some(
                "the team roster is empty, so no agent was spawned — check --team and \
                 .drover/teams/."
                    .to_string(),
            ),
        };
    }
    if joined == 0 {
        return UpVerdict {
            headline: "🚫 no agent joined".to_string(),
            detail: format!("0 of {requested} in {elapsed_secs:.1}s"),
            failure: Some(format!(
                "no agent joined the herd — {requested} {} spawned, none registered. \
                 Read their panes for the reason, then `drover down` before trying again.",
                plural(requested)
            )),
        };
    }
    let detail = if joined == requested {
        format!("{joined} {} in {elapsed_secs:.1}s", plural(joined))
    } else {
        format!(
            "{joined} of {requested} {} joined in {elapsed_secs:.1}s",
            plural(requested)
        )
    };
    UpVerdict {
        headline: "🐑 herd is live".to_string(),
        detail,
        failure: None,
    }
}

/// How many of the roster are registered **active** right now.
///
/// Read at banner time rather than summing the spawn loop's per-agent flags: an
/// agent that registers after its own 120 s deadline — while a later agent was
/// still spawning, or while the orchestrator was being briefed — has joined by
/// the time the banner claims the herd is live, and the banner is the claim.
fn joined_count(store: &Store, team: &crate::teams::TeamConfig) -> usize {
    team.agents
        .iter()
        .filter(|a| matches!(store.get_agent(&a.id), Ok(Some(rec)) if rec.status == "active"))
        .count()
}

pub fn up(workspace: &Path, opts: UpOptions) -> Result<()> {
    let t0 = Instant::now();
    let stage = |label: &str, start: Instant| {
        println!(
            "  \x1b[32m✓\x1b[0m {label} \x1b[2m({} ms)\x1b[0m",
            start.elapsed().as_millis()
        );
    };

    println!();
    println!("\x1b[1m  ⚡ drover up\x1b[0m — assembling the herd");
    println!();

    // 1. Workspace + slash commands
    let s = Instant::now();
    crate::init::init_workspace(workspace, false)?;
    let installed = crate::setup::check_and_update_commands();
    if !installed.is_empty() {
        for (name, _) in &installed {
            println!("    · slash command refreshed for {name}");
        }
    }
    stage("workspace ready", s);

    // 2. Team + store
    let s = Instant::now();
    let config = crate::config::load(workspace);
    let store = crate::open_store(workspace)?;
    let mut team = select_up_team(&store, workspace, &opts.team, opts.fresh)?;
    if let Some(n) = opts.workers {
        let mut agents: Vec<_> = team
            .agents
            .iter()
            .filter(|a| a.role != "worker")
            .cloned()
            .collect();
        for i in 1..=n {
            agents.push(crate::teams::TeamAgent {
                id: format!("worker-{i}"),
                role: "worker".to_string(),
                runtime: None,
            });
        }
        team.agents = agents;
    }
    ensure_supervisor_registered(&store)?;
    // Persist the roster that ACTUALLY launched — respawns read this.
    store.set_meta(META_TEAM, &serde_yaml::to_string(&team)?)?;
    // An explicit --goal wins; otherwise resume the item that was active when
    // the last mission was interrupted (BACK-F11).
    let resumed: Option<(String, String)> = if let Some(goal) = &opts.goal {
        retarget_goal(&store, goal)?;
        None
    } else {
        // `None` rather than `opts.goal.as_deref()`: this arm IS the no-goal
        // case, and `resume_goal`'s own `opts_goal` guard is what the unit
        // test pins for callers that cannot branch first.
        apply_resume(&store, workspace, None)
    };
    if let Some((id, _)) = resumed.as_ref() {
        println!("    · resuming backlog item {id}");
    }
    let _ = store.log_event("up", None, None, Some(&team.name));
    stage(
        &format!("team '{}' loaded — {} agents", team.name, team.agents.len()),
        s,
    );

    // 3. Preflight — verify the environment before anything is spawned OR torn
    //    down. Its position is load-bearing in both directions: after the team
    //    load, because the checks are derived from the roster; and before
    //    `choose_host`/`--fresh`, so a refused launch never boots a herdr server
    //    or destroys the herd it just declined to replace.
    if !opts.skip_preflight {
        let s = Instant::now();
        let report = preflight(
            &resolved_runtimes(workspace, &team),
            env!("CARGO_PKG_VERSION"),
            &binary_available,
            &path_drover_version,
        )?;
        stage(&format!("preflight — {report}"), s);
    }

    // 4. Pane host — herdr by default (booting its server if needed). This IS
    //    the third precondition: `choose_host` bails when no host is reachable,
    //    and its message already names the fix.
    let s = Instant::now();
    let session = crate::session_name(workspace);
    let host_pref = opts.host.clone().unwrap_or_else(|| config.host.clone());
    let host = choose_host(Some(&host_pref), &session, true)?;
    // Record the host that was RESOLVED, not the preference — `drover down`
    // reads this to reach the right panes (see META_PANE_HOST).
    store.set_meta(META_PANE_HOST, host.name())?;
    // --fresh closes the previous herd through the ONE shared teardown.
    // ⚠ Ordering: this must sit after `choose_host` (the helper needs a resolved
    // host, and must never boot one itself) and BEFORE the tmux "session already
    // exists" bail below — that bail is exactly what --fresh exists to get past,
    // so a teardown placed after it would break `up --fresh --host tmux` on the
    // runs --fresh serves.
    if opts.fresh {
        teardown_panes(&store, Some(host.as_ref()), &session)?;
    }
    if host.name() == "tmux" {
        let tmux = crate::host::TmuxHost::new(&session);
        if tmux.session_exists() {
            anyhow::bail!(
                "tmux session '{session}' already exists. Attach with `tmux attach -t {session}`, or relaunch with `drover up --fresh`."
            );
        }
    } else if !opts.fresh {
        // herdr, without --fresh: refuse to double-spawn over a herd that is
        // still alive. This is `up`'s own guard, NOT teardown — it stays here.
        for agent in &team.agents {
            if let Ok(Some(existing)) = store.get_agent(&agent.id) {
                let alive = existing.status == "active"
                    && existing
                        .pane_id
                        .as_deref()
                        .map(|p| host.is_alive(p).unwrap_or(false))
                        .unwrap_or(false);
                if alive {
                    anyhow::bail!(
                        "{} is already running in herdr. Attach with `herdr`, or relaunch with `drover up --fresh`.",
                        agent.id
                    );
                }
            }
        }
    }
    stage(&format!("pane host: {}", host.name()), s);

    // Arm (or explicitly disarm) this run's hard spend ceiling.
    //
    // ⚠ Position is load-bearing, and it is HERE rather than beside the `up`
    // event for a reason found by review. Every refusal that can still abort a
    // launch is above this line — the preflight `?`, `choose_host`'s `?`, the
    // tmux "session already exists" bail and the herdr "already running" bail.
    // Written earlier, a `drover up` typed into the wrong window against an
    // ALREADY-LIVE herd would print its stages, rewrite that herd's ceiling,
    // and then bail: silently disarming a running 45-minute limit, or arming a
    // 5-minute one on a herd nobody asked to bound, which minutes later
    // archives every agent and closes every pane. Nothing surfaces this key
    // (it is in no snapshot, no dash, no `doctor`), so it could never be
    // noticed. `up` must not touch the ceiling until it is committed to
    // launching.
    //
    // Still before any pane is spawned, which is the other half of the
    // invariant: a herd is never briefly alive and unbounded.
    let ceiling_s = opts.deadline_s.or(config.policy.max_runtime_s);
    match ceiling_s.filter(|s| *s > 0) {
        Some(secs) => {
            // Checked, because `parse_duration_secs` promises an overflowing
            // ceiling is REFUSED and never silently becomes "no ceiling": an
            // unchecked `secs * 1000` wraps negative in release, and
            // `meta_timestamp`'s `> 0` filter then reads it back as None — an
            // unbounded run that printed a ceiling line.
            let span_ms = i64::try_from(secs)
                .ok()
                .and_then(|s| s.checked_mul(1_000))
                .and_then(|ms| crate::util::now_ms().checked_add(ms).map(|at| (ms, at)));
            let (span_ms, at) = span_ms.ok_or_else(|| {
                anyhow::anyhow!("--deadline {secs}s is too far in the future to represent")
            })?;
            store.set_meta(META_DEADLINE_AT, &at.to_string())?;
            println!(
                "    · hard spend ceiling: {} (stops the herd at {})",
                crate::util::fmt_duration(span_ms),
                crate::util::fmt_clock(at)
            );
        }
        // Unconditional: an absent flag must CLEAR a previous run's ceiling,
        // not inherit it. `up` is the only writer, so this is the only place
        // that can guarantee a run starts with the ceiling it was given.
        None => {
            let _ = store.delete_meta(META_DEADLINE_AT);
        }
    }

    // 5. Dashboard pane first, so the human sees the herd wake up.
    let drover_bin = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "drover".to_string());
    {
        let s = Instant::now();
        let dash_alive = store
            .get_meta(META_DASH_PANE)?
            .map(|p| host.is_alive(&p).unwrap_or(false))
            .unwrap_or(false);
        if dash_alive {
            stage("dashboard already live", s);
        } else {
            let spec = SpawnSpec {
                agent_id: "dash".to_string(),
                cwd: workspace.to_path_buf(),
                command: drover_bin.clone(),
                args: vec!["dash".to_string()],
            };
            let pane = host.spawn_agent(&spec)?;
            store.set_meta(META_DASH_PANE, &pane)?;
            stage("dashboard pane live", s);
        }
    }

    // 6. Spawn agents (armed with their class loadout), inject joins, wait.
    let is_repo = crate::gitspace::is_git_repo(workspace);
    let isolate = !opts.no_isolation && config.git.isolation != "off" && is_repo;
    let mut isolation_off_logged = false;
    for agent in &team.agents {
        let s = Instant::now();
        // Clear any leftover active registration so the ID is reclaimable.
        if let Ok(Some(existing)) = store.get_agent(&agent.id) {
            if existing.status == "active" {
                let _ = store.unregister_agent(&agent.id);
            }
        }
        let loadout = crate::loadout::load(workspace, &agent.role)
            .unwrap_or_else(|_| crate::loadout::Loadout::new(&agent.role));
        let base = agent
            .runtime
            .clone()
            .or_else(|| loadout.runtime.clone())
            .unwrap_or_else(|| team.runtime.clone());
        let (runtime, warnings) = loadout.arm(&base, workspace);
        for warning in &warnings {
            println!("  \x1b[33m⚠\x1b[0m {warning}");
        }
        // Writing roles (worker/coder) get their own worktree so no two
        // agents ever mutate the same tree — the orchestrator alone
        // integrates (doctrine, not this code). Isolation off (config/flag)
        // or a provisioning failure falls back to the shared workspace with
        // a briefed warning.
        let mut worktree: Option<PathBuf> = None;
        let mut shared_tree_warning = false;
        let cwd = if isolate && crate::gitspace::writing_role(&agent.role) {
            match crate::gitspace::provision(workspace, &agent.id) {
                Ok(dir) => {
                    let _ = store.log_event(
                        "workspace_provisioned",
                        Some(&agent.id),
                        None,
                        Some(&crate::gitspace::branch_name(&agent.id)),
                    );
                    worktree = Some(dir.clone());
                    dir
                }
                Err(e) => {
                    println!(
                        "  \x1b[33m⚠\x1b[0m {}: worktree provisioning failed ({e}); spawning in shared tree",
                        agent.id
                    );
                    shared_tree_warning = true;
                    workspace.to_path_buf()
                }
            }
        } else {
            if !isolate && is_repo && crate::gitspace::writing_role(&agent.role) {
                shared_tree_warning = true;
            }
            workspace.to_path_buf()
        };
        if shared_tree_warning && !isolation_off_logged {
            let _ = store.log_event("isolation_off", None, None, None);
            isolation_off_logged = true;
        }
        let spec = SpawnSpec {
            agent_id: agent.id.clone(),
            cwd,
            command: runtime.command,
            args: runtime.args,
        };
        let pane = host
            .spawn_agent(&spec)
            .with_context(|| format!("failed to spawn pane for {}", agent.id))?;
        // Bank the pane id NOW, before the join wait: `set_agent_pane` below
        // only runs `if joined`, so an agent that never joins would otherwise be
        // invisible to every teardown (META_SPAWNED_PANES).
        record_spawned_pane(&store, &pane);
        wait_ready(host.as_ref(), &pane, 90_000);
        host.inject(&pane, &format!("/drover {} {}", agent.role, agent.id))?;

        // Wait for the agent to register itself; re-inject once if slow.
        let mut joined = false;
        let mut reinjected = false;
        let join_deadline = Instant::now() + std::time::Duration::from_secs(120);
        while Instant::now() < join_deadline {
            if let Ok(Some(rec)) = store.get_agent(&agent.id) {
                if rec.status == "active" {
                    joined = true;
                    break;
                }
            }
            if !reinjected && s.elapsed().as_secs() > 45 {
                let _ = host.inject(&pane, &format!("/drover {} {}", agent.role, agent.id));
                reinjected = true;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        if joined {
            store.set_agent_pane(&agent.id, &pane)?;
            if let Some(wt_path) = &worktree {
                let _ = store.set_agent_workspace(
                    &agent.id,
                    &crate::gitspace::branch_name(&agent.id),
                    &wt_path.to_string_lossy(),
                );
            }
            if shared_tree_warning {
                let _ = store.send_message(
                    SUPERVISOR_ID,
                    &agent.id,
                    "WARNING: shared working tree — coordinate file ownership through the orchestrator; do not touch files outside your assigned task.",
                    KIND_SYSTEM,
                    None,
                    None,
                );
            }
            stage(&format!("{} joined (role: {})", agent.id, agent.role), s);
        } else {
            // Late joiners keep working; remember the pane so the herder can
            // still see it (a late `drover join` reactivation keeps pane_id).
            let _ = store.log_event(
                "join_pending",
                Some(&agent.id),
                None,
                Some(&format!("pane {pane} spawned; join not yet observed")),
            );
            println!(
                "  \x1b[33m⚠\x1b[0m {} spawned but has not joined yet — check its pane",
                agent.id
            );
        }
    }

    // 7. Brief the orchestrator.
    {
        let s = Instant::now();
        if brief_orchestrator(
            &store,
            workspace,
            resumed.as_ref().map(|(_, body)| body.as_str()),
            resumed.as_ref().map(|(id, _)| id.as_str()),
        )? {
            stage("orchestrator briefed", s);
        } else {
            println!("  \x1b[33m⚠\x1b[0m orchestrator never joined — brief it manually");
        }
    }

    let verdict = up_verdict(
        team.agents.len(),
        joined_count(&store, &team),
        t0.elapsed().as_secs_f64(),
    );
    println!();
    println!("\x1b[1m  {}\x1b[0m — {}", verdict.headline, verdict.detail);
    if verdict.failure.is_none() {
        println!("     watch:  drover dash");
        println!("     attach: {}", host.attach_hint());
    }
    println!();

    if let Some(remedy) = verdict.failure {
        // Deliberately BEFORE the attach: attaching into a herd nobody joined
        // would hide the exit code behind a full-screen tmux session.
        anyhow::bail!("{remedy}");
    }
    if opts.attach && host.name() == "tmux" {
        let tmux = crate::host::TmuxHost::new(&session);
        tmux.attach()?;
    }
    Ok(())
}

/// Headless supervision loop (`drover herd`). The dashboard embeds the same
/// Herder; run this when you want supervision without a TUI attached.
pub fn herd_loop(workspace: &Path, interval_secs: u64) -> Result<()> {
    let store = crate::open_store(workspace)?;
    let host = observer_host(workspace);
    let mut herder = Herder::new(workspace, host);
    ensure_supervisor_registered(&store)?;
    println!(
        "drover herd: watching (stale after {}s, tick {}s) — Ctrl-C to stop",
        herder.policy.stale_after_ms / 1000,
        interval_secs
    );
    loop {
        for line in herder.tick(&store) {
            println!("{} {line}", crate::util::fmt_clock(now_ms()));
        }
        std::thread::sleep(std::time::Duration::from_secs(interval_secs));
    }
}

#[cfg(test)]
mod herder_tests {
    use super::*;

    fn tmp_store() -> crate::store::Store {
        // uuid, not now_ms(): parallel tests landing in the same
        // millisecond would collide on one db file (see store_p1_tests).
        let dir = std::env::temp_dir().join(format!("drover-herd-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        crate::store::Store::open(&dir.join("herd.db")).unwrap()
    }

    #[test]
    fn fingerprint_is_stable_hash() {
        assert_eq!(pane_fingerprint("abc\n"), pane_fingerprint("abc\n"));
        assert_ne!(pane_fingerprint("abc"), pane_fingerprint("abd"));
    }

    #[test]
    fn momentum_prods_orchestrator_when_idle_with_queue() {
        let store = tmp_store();
        store
            .register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        store
            .register_agent_unique("worker-1", Some("worker"), None, None)
            .unwrap();
        store.set_goal("drover", "g").unwrap();
        store
            .create_task("orchestrator", "worker-1", "t", "b", 1)
            .unwrap();
        let herder = Herder::new(std::path::Path::new("/tmp"), None);
        // cooldown meta is unset, so the check fires regardless of wall-clock cooldowns.
        let actions = herder.momentum_pass(&store).unwrap();
        assert!(
            actions.iter().any(|a| a.contains("MOMENTUM")),
            "{actions:?}"
        );
    }

    #[test]
    fn momentum_suppressed_when_queue_is_wholly_pooled() {
        // DISP-F10 / DISP-N06: on default `auto`, a queue of only POOLED
        // (assigned_to NULL) tasks is the dispatch pass's job — the saturate
        // arm must NOT prod the orchestrator about it.
        let store = tmp_store();
        store
            .register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        store.set_goal("drover", "g").unwrap();
        store
            .create_pooled_task_with_deps("orchestrator", "worker", "t", "b", 1, &[])
            .unwrap();
        let ws = std::env::temp_dir().join(format!("drover-ws-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&ws).unwrap();
        let herder = Herder::new(&ws, None);
        let actions = herder.momentum_pass(&store).unwrap();
        assert!(
            !actions.iter().any(|a| a.contains("queue unclaimed")),
            "wholly-pooled queue must not prod the orchestrator: {actions:?}"
        );
    }

    #[test]
    fn momentum_still_fires_for_a_pinned_unclaimed_task() {
        // DISP-N06 backward-compat: a PINNED (assigned_to set) queued task on
        // default `auto` still gets today's stuck-queue prod — the shipped
        // all-pinned project's behavior is unchanged.
        let store = tmp_store();
        store
            .register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        store
            .register_agent_unique("worker-1", Some("worker"), None, None)
            .unwrap();
        store.set_goal("drover", "g").unwrap();
        store
            .create_task("orchestrator", "worker-1", "t", "b", 1)
            .unwrap();
        let ws = std::env::temp_dir().join(format!("drover-ws-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&ws).unwrap();
        let herder = Herder::new(&ws, None);
        let actions = herder.momentum_pass(&store).unwrap();
        assert!(
            actions.iter().any(|a| a.contains("queue unclaimed")),
            "a pinned unclaimed task must still prod the orchestrator: {actions:?}"
        );
    }

    #[test]
    fn momentum_unchanged_in_manual_dispatch_mode() {
        // DISP-F10: manual dispatch sweeps nothing, so momentum keeps prodding
        // on the whole queued count — a POOLED task still fires the arm.
        let store = tmp_store();
        store
            .register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        store.set_goal("drover", "g").unwrap();
        store
            .create_pooled_task_with_deps("orchestrator", "worker", "t", "b", 1, &[])
            .unwrap();
        store.set_meta(META_DISPATCH_MODE, "manual").unwrap();
        let ws = std::env::temp_dir().join(format!("drover-ws-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&ws).unwrap();
        let herder = Herder::new(&ws, None);
        let actions = herder.momentum_pass(&store).unwrap();
        assert!(
            actions.iter().any(|a| a.contains("queue unclaimed")),
            "manual dispatch must leave momentum fully unchanged: {actions:?}"
        );
    }

    #[test]
    fn momentum_not_prodded_by_drovers_own_routed_dispatch() {
        // F3 / DISP-F10: a task drover ITSELF routed and just dispatched
        // (`assigned_to` set AND `target_role` set, still `queued` because the
        // worker has not claimed yet) is drover's own responsibility — the
        // reclaim pass recovers it. It must NOT, on its own, trip the saturate
        // arm that tells the orchestrator to hand-assign, or the flagship UC-1
        // tick would prod the orchestrator on the very tick dispatch assigned the
        // frontier. `pinned_queued_count`'s `target_role IS NULL` clause excludes
        // it while still counting true hand-assigned pins (DISP-N06).
        let store = tmp_store();
        store
            .register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        store
            .register_agent_unique("coder-1", Some("coder"), None, None)
            .unwrap();
        store.set_goal("drover", "g").unwrap();
        let id = store
            .create_pooled_task_with_deps("orchestrator", "coder", "t", "b", 1, &[])
            .unwrap();
        // drover routes + dispatches it: assigned_to set, target_role set, queued.
        assert!(store.dispatch_ready(&id, "coder-1").unwrap());

        let ws = std::env::temp_dir().join(format!("drover-ws-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&ws).unwrap();
        let herder = Herder::new(&ws, None);
        let actions = herder.momentum_pass(&store).unwrap();
        assert!(
            !actions.iter().any(|a| a.contains("queue unclaimed")),
            "a routed-dispatched-not-yet-claimed task is drover's own — no orchestrator prod: {actions:?}"
        );
    }

    #[test]
    fn dispatch_pass_degrades_when_store_cannot_write() {
        // DISP-N07: any store error inside the dispatch pass degrades — the
        // tick never fails because of dispatch. A read-only Store (query_only)
        // makes dispatch_ready's write fail; the pass must return without
        // panicking or propagating, leaving the task still pooled.
        let dir = std::env::temp_dir().join(format!("drover-herd-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("herd.db");
        {
            let store = crate::store::Store::open(&db).unwrap();
            store
                .register_agent_unique("orchestrator", Some("orchestrator"), None, None)
                .unwrap();
            store
                .register_agent_unique("worker-1", Some("worker"), None, None)
                .unwrap();
            store
                .create_pooled_task_with_deps("orchestrator", "worker", "t", "b", 1, &[])
                .unwrap();
        }
        // Read-only handle: every write inside the pass fails (PRAGMA query_only).
        let ro = crate::store::Store::open_read_only(&db).unwrap();
        let herder = Herder::new(&dir, None);
        // Returns (no panic, no propagation) despite the failed dispatch write...
        let _actions = herder.dispatch_pass(&ro);
        // ...and the un-writable assignment left the task pooled, not assigned.
        assert_eq!(
            ro.dispatchable_tasks().unwrap().len(),
            1,
            "a failed dispatch write must leave the task pooled, not assigned"
        );
    }

    /// Minimal PaneHost stub for loop-breaker tests — only read_tail matters.
    struct FixedTailHost {
        tail: String,
    }

    impl PaneHost for FixedTailHost {
        fn name(&self) -> &'static str {
            "fixed-tail-test-host"
        }
        fn spawn_agent(&self, _spec: &crate::host::SpawnSpec) -> Result<String> {
            unimplemented!("not exercised by loop-breaker tests")
        }
        fn inject(&self, _pane_id: &str, _text: &str) -> Result<()> {
            Ok(())
        }
        fn is_alive(&self, _pane_id: &str) -> Result<bool> {
            Ok(true)
        }
        fn close(&self, _pane_id: &str) -> Result<()> {
            Ok(())
        }
        fn read_tail(&self, _pane_id: &str, _lines: u32) -> Result<String> {
            Ok(self.tail.clone())
        }
        fn is_ready(&self, _pane_id: &str) -> Result<bool> {
            Ok(true)
        }
        fn attach_hint(&self) -> String {
            String::new()
        }
    }

    #[test]
    fn loop_break_escalates_once_per_fingerprint_then_stays_quiet() {
        let store = tmp_store();
        store
            .register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        store
            .register_agent_unique("worker-1", Some("worker"), None, Some("pane-1"))
            .unwrap();
        let herder = Herder::new(std::path::Path::new("/tmp"), None);
        let host = FixedTailHost {
            tail: "stuck output\n".to_string(),
        };
        let fp = pane_fingerprint(&host.tail);
        // Prime nudge_fp as if the previous nudge already saw this exact tail,
        // so the very first check below lands straight in the stuck branch.
        store
            .log_event("nudge_fp", Some("worker-1"), None, Some(&fp))
            .unwrap();

        let nudges_since_seen = herder.policy.loop_break_after;
        let first = herder.loop_break_check(&store, "worker-1", "pane-1", &host, nudges_since_seen);
        assert!(
            first.as_deref().is_some_and(|a| a.contains("escalated")),
            "{first:?}"
        );
        let sent_after_first = store.all_messages(Some("orchestrator")).unwrap().len();
        assert_eq!(sent_after_first, 1, "first stuck tick must escalate once");

        // Same fingerprint, another tick: must stay quiet — no second
        // orchestrator message, no second loop_break event — while still
        // returning Some so the caller keeps skipping the nudge.
        let second =
            herder.loop_break_check(&store, "worker-1", "pane-1", &host, nudges_since_seen);
        assert!(second.is_some(), "must still skip nudging: {second:?}");
        let sent_after_second = store.all_messages(Some("orchestrator")).unwrap().len();
        assert_eq!(
            sent_after_second, 1,
            "must not re-send the escalation while the pane is unchanged: {second:?}"
        );

        // Output changes — new fingerprint must be free to escalate again.
        let host2 = FixedTailHost {
            tail: "different output\n".to_string(),
        };
        // The stuck fingerprint is frozen (never re-logged as nudge_fp while
        // stuck), so a changed tail no longer matches `seen_before` and the
        // check falls through to "proceed to nudge" (None) rather than
        // escalating immediately — nudging resumes until it loops again.
        let third =
            herder.loop_break_check(&store, "worker-1", "pane-1", &host2, nudges_since_seen);
        assert!(
            third.is_none(),
            "changed output should resume nudging, not escalate: {third:?}"
        );
    }

    #[test]
    fn set_goal_and_brief_sets_goal_and_logs_goal_set_once() {
        let store = tmp_store();
        set_goal_and_brief(
            &store,
            std::path::Path::new("/tmp"),
            "ship it",
            "plan",
            None,
            None,
        )
        .unwrap();
        assert_eq!(store.goal().unwrap(), Some("ship it".to_string()));
        assert_eq!(store.goal_mode().unwrap(), "plan");
        let goal_set_count = store
            .recent_events(50)
            .unwrap()
            .iter()
            .filter(|e| e.kind == "goal_set")
            .count();
        assert_eq!(goal_set_count, 1, "goal_set must be logged exactly once");
    }

    /// The brief is PINNED, not smoke-tested: `drover plan`, `drover create`
    /// and the palette all render through here, and BACK-N02 allows exactly
    /// one behavioural difference from pre-P4a drover — the two standing
    /// lines. Only ONE agent is registered besides the (unregistered)
    /// supervisor because `list_agents` orders by `joined_at`, and two rows
    /// written in the same millisecond have no defined order.
    #[test]
    fn brief_is_pinned_with_and_without_an_item() {
        let store = tmp_store();
        store
            .register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        store.set_goal(SUPERVISOR_ID, "ship the thing").unwrap();
        store.set_goal_mode("plan").unwrap();

        // (None, None): today's goal/team/mode lines unchanged in content and
        // order, the two unconditional standing lines, NO item line, NO plan block.
        assert!(brief_orchestrator(&store, std::path::Path::new("/tmp"), None, None).unwrap());
        let plain = store
            .all_messages(Some("orchestrator"))
            .unwrap()
            .pop()
            .unwrap()
            .content;
        let expected_plain = format!(
            "GOAL (plan mode): ship the thing\n\
Team: orchestrator (orchestrator). PLAN MODE: materialize the COMPLETE roadmap first — `drover task create ... --after <prereq-ids>` for every step so dependencies are ENFORCED, not just noted — BEFORE any dispatch. `drover task ready` shows what is claimable now. Then assign it all and drive to completion without stopping.\n\
BLOCKED on a decision only the human can make? `drover ask \"<question — include a recommended default>\" --as <your agent id> --default \"<value>\"` — it BLOCKS until the operator answers, and falls back to your default if nobody does, so you cannot outrun your own question. Prefer a sensible default over asking; one question, one answer — re-ask for more.\n\
Adding work to the backlog? Always pass `--as <your agent id>`: `drover backlog add \"<title>\" --file <path> --as <your agent id>`.\n\
{BRIEF_DISPATCH_LINE}"
        );
        assert_eq!(plain, expected_plain);
        assert!(!plain.contains("BACKLOG ITEM"), "{plain}");
        assert!(!plain.contains("=== PLAN"), "{plain}");

        // (Some(body), Some(id)): the same text, plus the conditional item
        // line, plus a labelled plan block carrying the body verbatim.
        assert!(brief_orchestrator(
            &store,
            std::path::Path::new("/tmp"),
            Some("line one\nline two"),
            Some("b-abc123"),
        )
        .unwrap());
        let rich = store
            .all_messages(Some("orchestrator"))
            .unwrap()
            .pop()
            .unwrap()
            .content;
        let expected_rich = format!(
            "{expected_plain}\n\
BACKLOG ITEM b-abc123 — re-read its full plan any time with `drover backlog show b-abc123`.\n\
\n\
=== PLAN (item body) ===\n\
line one\nline two"
        );
        assert_eq!(rich, expected_rich);
    }

    /// DISP-F11: the composed orchestrator brief carries the pooling-guidance
    /// line, so the auto-dispatch primitive is taught end-to-end and can never
    /// be silently under-delivered (the DEP-F07 lesson — a requirement-less
    /// deliverable gets under-delivered). Presence only; the byte-for-byte pin
    /// is owned by `brief_is_pinned_with_and_without_an_item`.
    #[test]
    fn brief_carries_the_dispatch_pooling_line() {
        let store = tmp_store();
        store
            .register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        store.set_goal(SUPERVISOR_ID, "ship the thing").unwrap();
        store.set_goal_mode("plan").unwrap();

        assert!(brief_orchestrator(&store, std::path::Path::new("/tmp"), None, None).unwrap());
        let brief = store
            .all_messages(Some("orchestrator"))
            .unwrap()
            .pop()
            .unwrap()
            .content;
        assert!(
            brief.contains(BRIEF_DISPATCH_LINE),
            "orchestrator brief must carry the pooling-guidance line; got:\n{brief}"
        );
        // The load-bearing tokens, not merely some prose: pooled create + gate.
        assert!(brief.contains("--role"), "{brief}");
        assert!(brief.contains("--gate"), "{brief}");
    }

    /// Spec §6.4. The no-goal line must not instruct `drover goal set`, whose
    /// handler hardcodes `store.set_goal("human", …)` (`main.rs:cmd_goal`) — an
    /// obedient orchestrator would record the goal AS THE HUMAN. It routes to
    /// `drover ask` instead.
    ///
    /// Asserted against the CONST in isolation, not against a composed brief:
    /// `BRIEF_ASK_LINE` is appended to every brief unconditionally, so
    /// "the brief mentions `drover ask`" is vacuous.
    #[test]
    fn no_goal_line_asks_the_human_instead_of_forging_goal_set() {
        assert!(
            !crate::verbs::names_verb(BRIEF_NO_GOAL_LINE, "goal set"),
            "no-goal line must not instruct an operator-only, provenance-forging verb: {BRIEF_NO_GOAL_LINE}"
        );
        assert!(
            crate::verbs::names_verb(BRIEF_NO_GOAL_LINE, "ask"),
            "no-goal line must route to `drover ask`: {BRIEF_NO_GOAL_LINE}"
        );
    }

    /// The const cannot be orphaned: the no-goal branch of `brief_orchestrator`
    /// must actually ship it.
    #[test]
    fn brief_without_a_goal_carries_the_no_goal_line() {
        let store = tmp_store();
        store
            .register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        assert!(store.goal().unwrap().is_none(), "fixture must have no goal");

        assert!(brief_orchestrator(&store, std::path::Path::new("/tmp"), None, None).unwrap());
        let brief = store
            .all_messages(Some("orchestrator"))
            .unwrap()
            .pop()
            .unwrap()
            .content;
        assert!(
            brief.contains(BRIEF_NO_GOAL_LINE),
            "brief with no goal must carry the no-goal line; got:\n{brief}"
        );
    }

    /// E2E-01-8 replaced the instruction with the behaviour, so the brief no
    /// longer sends the orchestrator to a separate blocking `receive` — `drover
    /// ask` blocks by itself. What the brief must now do is SAY so, and teach
    /// the `--default` that makes stopping safe: a brief that still described
    /// the old two-step would be teaching a command `cmd_ask` refuses.
    #[test]
    fn brief_tells_the_orchestrator_the_ask_itself_blocks() {
        let s = tmp_store();
        s.register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        let dir = std::env::temp_dir().join(format!("drover-brief-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        brief_orchestrator(&s, &dir, None, None).unwrap();
        let brief = s.all_messages(Some("orchestrator")).unwrap().pop().unwrap();
        assert!(
            brief.content.contains("BLOCKS"),
            "brief must say the ask itself blocks: {}",
            brief.content
        );
        assert!(
            crate::verbs::names_verb_with(&brief.content, "ask", &["--as", "--default"]),
            "brief must teach the fallback that makes blocking safe: {}",
            brief.content
        );
    }

    /// Spec §1.4 / §3.5, as amended by E2E-01-8.
    ///
    /// P8 made `drover ask`'s trailing line and `BRIEF_ASK_LINE` give the SAME
    /// instruction, because they had contradicted each other — the CLI said
    /// "Keep working", seven model-facing carriers said wait. The live run then
    /// showed that agreement on words buys nothing: every carrier said WAIT, the
    /// CLI returned instantly, and the orchestrator published a plan and let
    /// worker-2 commit against it before the answer arrived.
    ///
    /// So the two now have DIFFERENT jobs and the test checks each for its own.
    /// `BRIEF_ASK_LINE` is what an agent reads before asking, and must promise
    /// the block. `ask_wait_line` is printed only on `--no-wait`, the explicit
    /// opt-out, and must not pretend anything is blocking — while still naming
    /// the channel the answer will actually arrive on, since that is now the
    /// asker's only route to it.
    #[test]
    fn the_brief_promises_the_block_and_the_no_wait_line_does_not() {
        assert!(
            BRIEF_ASK_LINE.contains("BLOCKS"),
            "the brief must promise the block: {BRIEF_ASK_LINE}"
        );
        let no_wait = ask_wait_line("w1");
        assert!(
            crate::verbs::names_verb_with(&no_wait, "receive", &["--wait"]),
            "--no-wait must still name where the answer lands: {no_wait}"
        );
        assert!(
            no_wait.contains("--no-wait"),
            "--no-wait's line must say which flag produced it: {no_wait}"
        );
        for line in [no_wait.clone(), BRIEF_ASK_LINE.to_string()] {
            assert!(
                !line.contains("Keep working"),
                "the fire-and-forget instruction is what P8 removed: {line}"
            );
        }
        // The builder substituted the id. Without this, an unreplaced
        // `{agent}` would ship a literal placeholder to every asker and the
        // orphan guard in `tests/cli.rs` would still pass, because it compares
        // stdout against this same builder.
        let built = ask_wait_line("w1");
        assert!(
            built.contains("w1"),
            "the asker id must be interpolated: {built}"
        );
        assert!(
            !built.contains('{'),
            "placeholder survived substitution: {built}"
        );
    }

    fn tmp_workspace() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
        dir
    }

    #[test]
    fn respawn_agent_errors_on_unknown_target() {
        let ws = tmp_workspace();
        // No host is even needed: the agent lookup fails first.
        let err = respawn_agent(ws.path(), "ghost").unwrap_err();
        assert!(err.to_string().contains("ghost"), "got {err}");
    }

    #[test]
    fn respawn_class_is_empty_with_no_live_match() {
        let ws = tmp_workspace();
        let store = crate::open_store(ws.path()).unwrap();
        store
            .register_agent_unique("worker-1", Some("worker"), None, None)
            .unwrap();
        drop(store);
        // No reviewers live → returns empty WITHOUT needing a pane host.
        let results = respawn_class(ws.path(), "reviewer").unwrap();
        assert!(results.is_empty());
    }

    #[test]
    fn live_agents_of_class_filters_by_canonical_role() {
        let ws = tmp_workspace();
        let store = crate::open_store(ws.path()).unwrap();
        store
            .register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        store
            .register_agent_unique("reviewer-1", Some("reviewer"), None, None)
            .unwrap();
        store
            .register_agent_unique("reviewer-2", Some("inspector"), None, None)
            .unwrap(); // legacy → reviewer
        store
            .register_agent_unique("worker-1", Some("worker"), None, None)
            .unwrap();
        let mut got = live_agents_of_class(&store, "reviewer").unwrap();
        got.sort();
        assert_eq!(
            got,
            vec!["reviewer-1".to_string(), "reviewer-2".to_string()]
        );
        // A legacy CLASS argument resolves the same way.
        assert_eq!(live_agents_of_class(&store, "inspector").unwrap().len(), 2);
    }

    #[test]
    fn fresh_restart_prefers_meta_team_over_config_team() {
        let ws = tmp_workspace();
        // config.team says "dev"; the running herd (META_TEAM) is a custom "strike".
        let store = crate::open_store(ws.path()).unwrap();
        let running = TeamConfig {
            name: "strike".into(),
            runtime: crate::teams::Runtime::default(),
            agents: vec![crate::teams::TeamAgent {
                id: "solo".into(),
                role: "worker".into(),
                runtime: None,
            }],
        };
        store
            .set_meta(META_TEAM, &serde_yaml::to_string(&running).unwrap())
            .unwrap();

        // fresh + no --team → the RUNNING roster.
        let picked = select_up_team(&store, ws.path(), &None, true).unwrap();
        assert_eq!(picked.name, "strike");
        assert_eq!(picked.agents.len(), 1);

        // NOT fresh → falls back to config.team ("dev" builtin), ignoring META_TEAM.
        let default = select_up_team(&store, ws.path(), &None, false).unwrap();
        assert_eq!(default.name, "dev");

        // An explicit --team always wins, even on fresh.
        let explicit = select_up_team(&store, ws.path(), &Some("duo".into()), true).unwrap();
        assert_eq!(explicit.name, "duo");
    }

    #[test]
    fn fresh_restart_without_meta_team_uses_config_default() {
        let ws = tmp_workspace();
        let store = crate::open_store(ws.path()).unwrap(); // no META_TEAM set
        let picked = select_up_team(&store, ws.path(), &None, true).unwrap();
        assert_eq!(picked.name, "dev"); // first fresh launch → config.team default
    }

    #[test]
    fn backlog_mode_resolves_meta_then_config_then_default() {
        let ws = tmp_workspace();
        let store = crate::open_store(ws.path()).unwrap();

        // (1) nothing declared anywhere → the built-in default.
        assert_eq!(
            resolve_mode(&store, ws.path()),
            ("auto".to_string(), ModeSource::Default)
        );

        // (2) the project-config tier.
        let project = crate::config::MainConfig {
            backlog: crate::config::BacklogConfig {
                mode: "manual".into(),
            },
            ..Default::default()
        };
        crate::config::save(ws.path(), &project).unwrap();
        assert_eq!(
            resolve_mode(&store, ws.path()),
            ("manual".to_string(), ModeSource::ProjectConfig)
        );

        // (3) the per-run override beats the project config.
        store.set_meta(META_BACKLOG_MODE, "auto").unwrap();
        assert_eq!(
            resolve_mode(&store, ws.path()),
            ("auto".to_string(), ModeSource::RunOverride)
        );
        assert_eq!(effective_mode(&store, ws.path()), "auto");

        // (4) a mode drover does not ship falls THROUGH the tier that carries
        // it — a junk meta value must never mask a valid project config, and
        // junk everywhere must never steer the herd into a nonexistent mode.
        store.set_meta(META_BACKLOG_MODE, "gated").unwrap();
        assert_eq!(
            resolve_mode(&store, ws.path()),
            ("manual".to_string(), ModeSource::ProjectConfig)
        );
        let junk = crate::config::MainConfig {
            backlog: crate::config::BacklogConfig {
                mode: "gated".into(),
            },
            ..Default::default()
        };
        crate::config::save(ws.path(), &junk).unwrap();
        assert_eq!(
            resolve_mode(&store, ws.path()),
            ("auto".to_string(), ModeSource::Default)
        );
    }

    #[test]
    fn mode_source_labels_are_the_words_backlog_status_prints() {
        assert_eq!(ModeSource::RunOverride.label(), "run override");
        assert_eq!(ModeSource::ProjectConfig.label(), "project config");
        assert_eq!(ModeSource::Default.label(), "default");
    }

    #[test]
    fn dispatch_mode_resolves_meta_then_config_then_default() {
        let ws = tmp_workspace();
        let store = crate::open_store(ws.path()).unwrap();

        // (1) nothing declared anywhere → the built-in default (auto).
        assert_eq!(
            resolve_dispatch_mode(&store, ws.path()),
            ("auto".to_string(), ModeSource::Default)
        );

        // (2) the project-config tier. There is no `MainConfig.dispatch`
        // field — the yml key is read via a standalone probe, exactly like
        // backlog — so a hand-authored stanza is written directly, not via
        // `config::save`.
        std::fs::write(
            crate::config::config_path(ws.path()),
            "dispatch:\n  mode: manual\n",
        )
        .unwrap();
        assert_eq!(
            resolve_dispatch_mode(&store, ws.path()),
            ("manual".to_string(), ModeSource::ProjectConfig)
        );

        // (3) the per-run override beats the project config.
        store.set_meta(META_DISPATCH_MODE, "gated").unwrap();
        assert_eq!(
            resolve_dispatch_mode(&store, ws.path()),
            ("gated".to_string(), ModeSource::RunOverride)
        );

        // (4) a mode drover does not ship falls THROUGH the tier that carries
        // it: a junk meta value must never mask a valid project config.
        store.set_meta(META_DISPATCH_MODE, "turbo").unwrap();
        assert_eq!(
            resolve_dispatch_mode(&store, ws.path()),
            ("manual".to_string(), ModeSource::ProjectConfig)
        );

        // …and junk everywhere degrades to the built-in default.
        std::fs::write(
            crate::config::config_path(ws.path()),
            "dispatch:\n  mode: turbo\n",
        )
        .unwrap();
        assert_eq!(
            resolve_dispatch_mode(&store, ws.path()),
            ("auto".to_string(), ModeSource::Default)
        );
    }

    #[test]
    fn dispatch_mode_is_independent_of_backlog_mode() {
        let ws = tmp_workspace();
        let store = crate::open_store(ws.path()).unwrap();

        // Steer ONLY the backlog axis, at both tiers.
        store.set_meta(META_BACKLOG_MODE, "manual").unwrap();
        std::fs::write(
            crate::config::config_path(ws.path()),
            "backlog:\n  mode: manual\n",
        )
        .unwrap();
        // Dispatch is untouched → still the built-in default.
        assert_eq!(
            resolve_dispatch_mode(&store, ws.path()),
            ("auto".to_string(), ModeSource::Default)
        );

        // Now steer ONLY the dispatch axis via its own override key.
        store.set_meta(META_DISPATCH_MODE, "gated").unwrap();
        // Backlog resolution is unmoved by the dispatch override…
        assert_eq!(
            resolve_mode(&store, ws.path()),
            ("manual".to_string(), ModeSource::RunOverride)
        );
        // …and dispatch answers only to its own key.
        assert_eq!(
            resolve_dispatch_mode(&store, ws.path()),
            ("gated".to_string(), ModeSource::RunOverride)
        );
    }

    /// DISP-F07 / decision 8: on lease expiry, the herder returns a ROUTED task
    /// (target_role set) to the pool (queued + unassigned) while a PINNED task
    /// keeps today's requeue-to-self. Dispatch is set to `manual` so the same
    /// tick's dispatch pass does not immediately re-assign the freed routed task.
    #[test]
    fn lease_expiry_pools_a_routed_task_and_requeues_a_pinned_one() {
        let dir = std::env::temp_dir().join(format!("drover-disp-lease-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("herd.db");
        let store = Store::open(&path).unwrap();
        for (id, role) in [
            (SUPERVISOR_ID, "drover"),
            ("orchestrator", "orchestrator"),
            ("w1", "worker"),
            ("w2", "worker"),
        ] {
            store
                .register_agent_unique(id, Some(role), None, None)
                .unwrap();
        }
        // Neutralize the dispatch pass so it can't re-assign the freed task this tick.
        store.set_meta(META_DISPATCH_MODE, "manual").unwrap();

        // Routed task: pooled → dispatched to w1 → claimed (lease starts).
        let id_r = store
            .create_pooled_task_with_deps("orchestrator", "worker", "R", "b", 1, &[])
            .unwrap();
        assert!(store.dispatch_ready(&id_r, "w1").unwrap());
        store.claim_task("w1", &id_r).unwrap();

        // Pinned task: assign-at-birth to w2 → claimed (lease starts).
        let id_p = store
            .create_task("orchestrator", "w2", "P", "b", 1)
            .unwrap();
        store.claim_task("w2", &id_p).unwrap();

        // Force both leases into the past via a second connection (WAL-visible).
        {
            let raw = rusqlite::Connection::open(&path).unwrap();
            raw.execute(
                "UPDATE tasks SET lease_expires_at = 1 WHERE id = ?1",
                rusqlite::params![id_r],
            )
            .unwrap();
            raw.execute(
                "UPDATE tasks SET lease_expires_at = 1 WHERE id = ?1",
                rusqlite::params![id_p],
            )
            .unwrap();
        }
        assert_eq!(
            store.expired_leases().unwrap().len(),
            2,
            "both leases now expired"
        );

        let mut herder = Herder::new(&dir, None);
        let _ = herder.tick(&store);

        let r = store.get_task(&id_r).unwrap().unwrap();
        assert_eq!(r.assigned_to, None, "routed task returned to the pool");
        assert_eq!(
            r.status, "queued",
            "and is re-dispatchable, not stuck claimed"
        );

        let p = store.get_task(&id_p).unwrap().unwrap();
        assert_eq!(
            p.assigned_to.as_deref(),
            Some("w2"),
            "pinned task keeps requeue-to-self"
        );
        assert_eq!(p.status, "queued");
    }

    /// P6: the FOURTH open-question exemption SITE — the fifth gated action,
    /// because the `stale_agents` arm's one `continue` gates both the nudge and
    /// the loop-break. (The count is the one `Herder::tick`'s expired-lease arm
    /// records; this doc said "the FIFTH exemption" while the production comment
    /// said the fourth SITE, and only one of them could be right.) P4d exempted
    /// a waiting agent from
    /// the nudge, settle-prod and momentum sweeps but NOT from lease expiry —
    /// latent while only the orchestrator (which never claims) was taught
    /// `drover ask`. P6 teaches it to the four claiming roles, so a worker that
    /// asks and blocks on `receive --wait` would otherwise have its task
    /// requeued out from under it after 15 minutes for obeying its brief.
    #[test]
    fn an_expired_lease_is_not_requeued_while_its_owner_awaits_an_answer() {
        let dir = std::env::temp_dir().join(format!("drover-leaseq-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("herd.db");
        let store = Store::open(&path).unwrap();
        for (id, role) in [
            (SUPERVISOR_ID, "drover"),
            ("orchestrator", "orchestrator"),
            ("w1", "worker"),
        ] {
            store
                .register_agent_unique(id, Some(role), None, None)
                .unwrap();
        }
        store.set_meta(META_DISPATCH_MODE, "manual").unwrap();

        let id = store
            .create_task("orchestrator", "w1", "T", "b", 1)
            .unwrap();
        store.claim_task("w1", &id).unwrap();
        {
            let raw = rusqlite::Connection::open(&path).unwrap();
            raw.execute(
                "UPDATE tasks SET lease_expires_at = 1 WHERE id = ?1",
                rusqlite::params![id],
            )
            .unwrap();
        }
        assert_eq!(store.expired_leases().unwrap().len(), 1, "lease expired");

        // w1 asked the human and is holding on `receive --wait`.
        store
            .insert_question("w1", None, "which auth scheme?", Some("oauth"))
            .unwrap();

        let mut herder = Herder::new(&dir, None);
        let _ = herder.tick(&store);

        let t = store.get_task(&id).unwrap().unwrap();
        assert_eq!(t.status, "claimed", "task was requeued out from under w1");
        assert_eq!(t.assigned_to.as_deref(), Some("w1"));

        // Answering it clears the exemption: the next tick recovers normally.
        let q = store
            .questions_for_supervisor()
            .unwrap()
            .into_iter()
            .find(|m| m.from_agent == "w1")
            .expect("w1's open question");
        store.answer_question(&q, "oauth").unwrap();
        let _ = herder.tick(&store);
        assert_eq!(
            store.get_task(&id).unwrap().unwrap().status,
            "queued",
            "once answered, the expired lease is recovered as before"
        );
    }

    #[test]
    fn a_waiting_orchestrator_with_an_open_question_is_not_nudged() {
        let dir = std::env::temp_dir().join(format!("drover-qwait-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("herd.db");
        let store = Store::open(&path).unwrap();
        for (id, role) in [(SUPERVISOR_ID, "drover"), ("orchestrator", "orchestrator")] {
            store
                .register_agent_unique(id, Some(role), None, None)
                .unwrap();
        }
        // It asked, then went quiet — exactly the state the exemption protects.
        store
            .insert_question("orchestrator", None, "rotate or slide?", Some("rotate"))
            .unwrap();

        let mut herder = Herder::new(&dir, None);
        herder.policy.stale_after_ms = -1; // everyone is stale this tick
        let _ = herder.tick(&store);

        let nudges = store
            .recent_events(50)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == "nudge" && e.agent.as_deref() == Some("orchestrator"))
            .count();
        assert_eq!(nudges, 0, "a waiting orchestrator must not be nudged");
    }

    // --- P4d §8/§9: the open-question exemption gates ALL FOUR supervisor
    //     actions (nudge, settle-prod, momentum, loop-break) and the active
    //     item does not re-advance while a question is open. `..._is_not_nudged`
    //     above covers the nudge path; these cover the other three plus §9.

    /// Count of `kind` events currently in the store.
    fn events_of_kind(store: &Store, kind: &str) -> usize {
        store
            .recent_events(1000)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == kind)
            .count()
    }

    /// Whether any message addressed TO `to` contains `needle`.
    fn msg_to_contains(store: &Store, to: &str, needle: &str) -> bool {
        store
            .all_messages(Some(to))
            .unwrap()
            .iter()
            .any(|m| m.to_agent == to && m.content.contains(needle))
    }

    /// PaneHost that records every `inject` target so a test can assert an
    /// exempt orchestrator's pane was never written to mid-`receive --wait`,
    /// and hands back a fixed "stuck" tail so the loop-breaker would escalate
    /// if it ever ran. `injected` is shared (Arc) so the caller keeps a handle
    /// after the host is moved into the `Herder`.
    struct InjectRecordingHost {
        tail: String,
        injected: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    }

    impl PaneHost for InjectRecordingHost {
        fn name(&self) -> &'static str {
            "inject-recording-test-host"
        }
        fn spawn_agent(&self, _spec: &crate::host::SpawnSpec) -> Result<String> {
            unimplemented!("not exercised by the exemption tests")
        }
        fn inject(&self, pane_id: &str, _text: &str) -> Result<()> {
            self.injected.lock().unwrap().push(pane_id.to_string());
            Ok(())
        }
        fn is_alive(&self, _pane_id: &str) -> Result<bool> {
            Ok(true)
        }
        fn close(&self, _pane_id: &str) -> Result<()> {
            Ok(())
        }
        fn read_tail(&self, _pane_id: &str, _lines: u32) -> Result<String> {
            Ok(self.tail.clone())
        }
        fn is_ready(&self, _pane_id: &str) -> Result<bool> {
            Ok(true)
        }
        fn attach_hint(&self) -> String {
            String::new()
        }
    }

    /// §8: the settle prod is one of the four gated actions. This is the
    /// load-bearing regression for fix 0c15d4d — an exempt tick must NOT burn
    /// `META_SETTLE_PRODDED_FOR`, or the prod never re-fires once the answer
    /// releases the exemption. The post-answer re-fire is the teeth: it only
    /// passes because the latch write now lives inside the `else`.
    #[test]
    fn settle_prod_exemption_defers_until_answer() {
        let dir = std::env::temp_dir().join(format!("drover-settleq-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("herd.db")).unwrap();
        for (id, role) in [
            (SUPERVISOR_ID, "drover"),
            ("orchestrator", "orchestrator"),
            ("worker-1", "worker"),
            ("reviewer-1", "reviewer"),
        ] {
            store
                .register_agent_unique(id, Some(role), None, None)
                .unwrap();
        }

        // A live, unfinished goal with an active backlog item.
        store.set_goal("orchestrator", "ship it").unwrap();
        let item = "b-item1";
        store.set_meta(META_ACTIVE_ITEM, item).unwrap();
        // `since = 1` counts every task created below toward this item's settle test.
        store.set_meta(META_ACTIVE_ITEM_SINCE, "1").unwrap();

        // Drive two tasks all the way to `done` so the item is fully settled
        // (total > 0, queued == 0, claimed == 0, review == 0).
        for _ in 0..2 {
            let t = store
                .create_task("orchestrator", "worker-1", "t", "b", 1)
                .unwrap();
            store.claim_task("worker-1", &t).unwrap();
            store.finish_task("worker-1", &t, "done").unwrap();
            store.pass_task("reviewer-1", &t, None).unwrap();
        }
        let counts = store.tasks_created_since(1).unwrap();
        assert!(
            counts.total > 0 && counts.queued == 0 && counts.claimed == 0 && counts.review == 0,
            "precondition: the item must be fully settled, got {counts:?}"
        );

        // The orchestrator asked the operator and is waiting on the answer.
        let qid = store
            .insert_question(
                "orchestrator",
                Some(item),
                "rotate or slide?",
                Some("rotate"),
            )
            .unwrap();

        let mut herder = Herder::new(&dir, None);

        // --- Tick 1: exempt. The prod must NOT fire and must NOT burn the latch.
        let _ = herder.tick(&store);
        assert!(
            !msg_to_contains(&store, "orchestrator", "Every task is settled"),
            "an orchestrator waiting on an answer must not be settle-prodded"
        );
        assert_eq!(
            events_of_kind(&store, "herd_settled"),
            0,
            "no herd_settled event while exempt"
        );
        assert_eq!(
            store.get_meta(META_SETTLE_PRODDED_FOR).unwrap(),
            None,
            "the settle latch must NOT be burned on an exempt tick (fix 0c15d4d)"
        );

        // --- Answer the question, releasing the exemption.
        let q = store.get_message(qid).unwrap().unwrap();
        assert!(store.answer_question(&q, "rotate").unwrap());
        assert!(!store.agent_is_awaiting_answer("orchestrator").unwrap());

        // --- Tick 2: the prod now fires, precisely because the latch survived.
        let _ = herder.tick(&store);
        assert!(
            msg_to_contains(&store, "orchestrator", "Every task is settled"),
            "the settle prod must fire once the answer releases the exemption"
        );
        assert_eq!(
            events_of_kind(&store, "herd_settled"),
            1,
            "herd_settled logged exactly once, post-answer"
        );
        assert_eq!(
            store.get_meta(META_SETTLE_PRODDED_FOR).unwrap().as_deref(),
            Some(item),
            "the latch is set to the active item only when the prod actually fires"
        );
    }

    /// §8: the momentum prod is gated too. The guard DEFERS (it does not kill):
    /// the cooldown latch `momentum_orch_at` lives inside momentum's `else`, so
    /// the prod fires on the very next tick after the answer.
    #[test]
    fn momentum_exemption_skips_a_waiting_orchestrator() {
        let dir = std::env::temp_dir().join(format!("drover-momq-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("herd.db")).unwrap();
        for (id, role) in [
            (SUPERVISOR_ID, "drover"),
            ("orchestrator", "orchestrator"),
            ("worker-1", "worker"),
        ] {
            store
                .register_agent_unique(id, Some(role), None, None)
                .unwrap();
        }
        store.set_goal("orchestrator", "ship it").unwrap();
        // A PINNED, unclaimed queued task → the saturate arm's condition
        // (queued > 0, claimed == 0) on default `auto` dispatch.
        store
            .create_task("orchestrator", "worker-1", "t", "b", 1)
            .unwrap();

        let qid = store
            .insert_question("orchestrator", None, "rotate or slide?", Some("rotate"))
            .unwrap();

        let mut herder = Herder::new(&dir, None);

        // --- Tick 1: exempt. No prod, no event, cooldown latch not burned.
        let _ = herder.tick(&store);
        assert!(
            !msg_to_contains(
                &store,
                "orchestrator",
                "Queue has work but nothing is claimed"
            ),
            "a waiting orchestrator must not be momentum-prodded"
        );
        assert_eq!(
            events_of_kind(&store, "momentum"),
            0,
            "no momentum event while exempt"
        );
        assert_eq!(
            store.get_meta("momentum_orch_at").unwrap(),
            None,
            "the momentum cooldown latch must NOT be burned while exempt"
        );

        // --- Answer, then tick again — momentum fires (defer, not kill).
        let q = store.get_message(qid).unwrap().unwrap();
        assert!(store.answer_question(&q, "rotate").unwrap());
        let _ = herder.tick(&store);
        assert!(
            msg_to_contains(
                &store,
                "orchestrator",
                "Queue has work but nothing is claimed"
            ),
            "momentum must fire once the answer releases the exemption"
        );
        assert_eq!(
            events_of_kind(&store, "momentum"),
            1,
            "momentum logged exactly once, post-answer"
        );
        assert!(
            store.get_meta("momentum_orch_at").unwrap().is_some(),
            "the momentum cooldown latch is set once the prod actually fires"
        );
    }

    /// §8: the loop-breaker / pane-inject path is gated too — a stuck-BUT-waiting
    /// orchestrator must not have its pane written to mid-`receive --wait`. The
    /// state is primed exactly like `loop_break_escalates_once_per_fingerprint...`
    /// so that, absent the guard, the tick WOULD escalate; the direct
    /// `loop_break_check` at the end proves the primed state really does
    /// escalate, so the tick's silence is the exemption and nothing else.
    #[test]
    fn loop_break_exemption_spares_a_waiting_orchestrator() {
        let dir = std::env::temp_dir().join(format!("drover-loopq-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("herd.db");
        let store = Store::open(&path).unwrap();
        store
            .register_agent_unique(SUPERVISOR_ID, Some("drover"), None, None)
            .unwrap();
        store
            .register_agent_unique(
                "orchestrator",
                Some("orchestrator"),
                None,
                Some("orch-pane"),
            )
            .unwrap();

        // Backdate last_seen (WAL-visible via a second connection) so the
        // orchestrator is stale AND the two seeded nudges count as "since seen".
        {
            let raw = rusqlite::Connection::open(&path).unwrap();
            raw.execute(
                "UPDATE agents SET last_seen = ?1 WHERE id = ?2",
                rusqlite::params![crate::util::now_ms() - 500_000, "orchestrator"],
            )
            .unwrap();
        }

        // Prime the loop-breaker: two prior nudges since last_seen, and a
        // matching stuck-tail fingerprint (the exact shape the escalation test uses).
        let stuck = "stuck output\n";
        let fp = pane_fingerprint(stuck);
        store
            .log_event("nudge", Some("orchestrator"), None, None)
            .unwrap();
        store
            .log_event("nudge", Some("orchestrator"), None, None)
            .unwrap();
        store
            .log_event("nudge_fp", Some("orchestrator"), None, Some(&fp))
            .unwrap();

        // It asked the operator and is now waiting on the answer.
        store
            .insert_question("orchestrator", None, "rotate or slide?", Some("rotate"))
            .unwrap();

        let injected = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let host = InjectRecordingHost {
            tail: stuck.to_string(),
            injected: std::sync::Arc::clone(&injected),
        };
        let mut herder = Herder::new(&dir, Some(Box::new(host)));
        // Ensure it is the EXEMPTION, not the nudge cooldown, that would stop the
        // loop-break in the teeth scenario below.
        herder.policy.nudge_cooldown_ms = 0;

        let _ = herder.tick(&store);

        assert_eq!(
            events_of_kind(&store, "loop_break"),
            0,
            "a waiting orchestrator must not be loop-broken"
        );
        assert!(
            injected.lock().unwrap().is_empty(),
            "a waiting orchestrator's pane must not be injected"
        );
        assert_eq!(
            events_of_kind(&store, "nudge"),
            2,
            "no NEW nudge event either — only the two seeded"
        );

        // Teeth: the ONLY thing that stopped the loop-break was the exemption.
        // The very same primed state escalates the instant loop_break_check runs
        // with the guard bypassed.
        let host_ref = herder.host.as_deref().unwrap();
        let escalated = herder.loop_break_check(
            &store,
            "orchestrator",
            "orch-pane",
            host_ref,
            herder.policy.loop_break_after,
        );
        assert!(
            escalated
                .as_deref()
                .is_some_and(|a| a.contains("escalated")),
            "the primed state must escalate when the guard is bypassed: {escalated:?}"
        );
        assert_eq!(
            events_of_kind(&store, "loop_break"),
            1,
            "the bypassed check logs exactly one loop_break — proving the tick's silence was the exemption"
        );
    }

    /// §9 item 9: with a question open, the backlog must not start a new item or
    /// re-advance the active one. Safe by construction today — `advance_backlog`
    /// returns `Idle` while `goal_done_at` is unset — so this PINS the invariant.
    #[test]
    fn active_item_does_not_re_advance_while_a_question_is_open() {
        let dir = std::env::temp_dir().join(format!("drover-advq-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("herd.db")).unwrap();
        for (id, role) in [(SUPERVISOR_ID, "drover"), ("orchestrator", "orchestrator")] {
            store
                .register_agent_unique(id, Some(role), None, None)
                .unwrap();
        }
        store.set_goal("orchestrator", "ship it").unwrap();
        let item = "b-item1";
        store.set_meta(META_ACTIVE_ITEM, item).unwrap();
        store.set_meta(META_ACTIVE_ITEM_SINCE, "1").unwrap();
        store
            .insert_question(
                "orchestrator",
                Some(item),
                "rotate or slide?",
                Some("rotate"),
            )
            .unwrap();

        let mut herder = Herder::new(&dir, None);
        let _ = herder.tick(&store);

        assert_eq!(
            store.get_meta(META_ACTIVE_ITEM).unwrap().as_deref(),
            Some(item),
            "the active item must be unchanged while a question is open"
        );
        assert_eq!(
            store.get_meta(META_ACTIVE_ITEM_SINCE).unwrap().as_deref(),
            Some("1"),
            "the active-item window must be unchanged too"
        );
        assert_eq!(
            events_of_kind(&store, "backlog_item_start"),
            0,
            "no new item may be started while a question is open"
        );
        assert_eq!(
            events_of_kind(&store, "backlog_item_done"),
            0,
            "the active item must not be settled/advanced while a question is open"
        );
    }

    /// A store with an orchestrator (task creator + ping target) and the
    /// dispatch mode pinned via the run-override meta, so these tests never
    /// depend on a stray /tmp/.drover/drover.yml.
    fn dispatch_fixture(mode: &str) -> crate::store::Store {
        let store = tmp_store();
        store
            .register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        store.set_meta(META_DISPATCH_MODE, mode).unwrap();
        store
    }

    #[test]
    fn auto_dispatches_ready_pooled_task_to_role_matched_idle_agent() {
        let store = dispatch_fixture("auto");
        store
            .register_agent_unique("coder-1", Some("coder"), None, None)
            .unwrap();
        let task = store
            .create_pooled_task_with_deps("orchestrator", "coder", "build", "b", 1, &[])
            .unwrap();
        let herder = Herder::new(std::path::Path::new("/tmp"), None);

        let actions = herder.dispatch_pass(&store);

        assert_eq!(
            store
                .get_task(&task)
                .unwrap()
                .unwrap()
                .assigned_to
                .as_deref(),
            Some("coder-1"),
            "ready pooled task must be assigned to the idle coder: {actions:?}"
        );
        assert!(
            actions
                .iter()
                .any(|a| a.contains("dispatched") && a.contains("coder-1")),
            "{actions:?}"
        );
        let dispatches = store
            .recent_events(50)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == "task_dispatch")
            .count();
        assert_eq!(dispatches, 1, "exactly one task_dispatch event");
    }

    #[test]
    fn gated_withholds_required_task_and_emits_one_gate_pending() {
        let store = dispatch_fixture("gated");
        store
            .register_agent_unique("coder-1", Some("coder"), None, None)
            .unwrap();
        let task = store
            .create_pooled_task_with_deps("orchestrator", "coder", "deploy", "b", 1, &[])
            .unwrap();
        store.set_gate(&task, "required").unwrap();
        let herder = Herder::new(std::path::Path::new("/tmp"), None);

        // Two ticks: the gate holds across both and surfaces exactly once.
        let _ = herder.dispatch_pass(&store);
        let _ = herder.dispatch_pass(&store);

        assert!(
            store
                .get_task(&task)
                .unwrap()
                .unwrap()
                .assigned_to
                .is_none(),
            "a gated `required` task must NOT be dispatched"
        );
        let pendings = store
            .recent_events(50)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == "gate_pending")
            .count();
        assert_eq!(
            pendings, 1,
            "gate_pending surfaces once per unresolved gate"
        );
    }

    #[test]
    fn ready_pooled_task_with_no_idle_role_match_strands_once() {
        let store = dispatch_fixture("auto");
        // A reviewer is idle, but the task wants a coder — no match.
        store
            .register_agent_unique("reviewer-1", Some("reviewer"), None, None)
            .unwrap();
        let task = store
            .create_pooled_task_with_deps("orchestrator", "coder", "build", "b", 1, &[])
            .unwrap();
        let herder = Herder::new(std::path::Path::new("/tmp"), None);

        let first = herder.dispatch_pass(&store);
        let second = herder.dispatch_pass(&store);

        assert!(
            store
                .get_task(&task)
                .unwrap()
                .unwrap()
                .assigned_to
                .is_none(),
            "an unroutable task stays pooled"
        );
        assert!(
            first
                .iter()
                .any(|a| a.contains("%DROVER-4-DISPATCH") && a.contains("coder")),
            "first tick names the missing role: {first:?}"
        );
        assert!(
            !second.iter().any(|a| a.contains("no idle")),
            "strand is deduped on the second tick: {second:?}"
        );
        let strands = store
            .recent_events(50)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == "dispatch_strand")
            .count();
        assert_eq!(
            strands, 1,
            "dispatch_strand surfaces once per unresolved strand"
        );
    }

    #[test]
    fn manual_mode_is_a_noop() {
        let store = dispatch_fixture("manual");
        store
            .register_agent_unique("coder-1", Some("coder"), None, None)
            .unwrap();
        let task = store
            .create_pooled_task_with_deps("orchestrator", "coder", "build", "b", 1, &[])
            .unwrap();
        let herder = Herder::new(std::path::Path::new("/tmp"), None);

        let actions = herder.dispatch_pass(&store);

        assert!(
            actions.is_empty(),
            "manual dispatch is a no-op: {actions:?}"
        );
        assert!(
            store
                .get_task(&task)
                .unwrap()
                .unwrap()
                .assigned_to
                .is_none(),
            "manual mode must not assign a pooled task"
        );
        assert_eq!(
            store
                .recent_events(50)
                .unwrap()
                .into_iter()
                .filter(|e| e.kind == "task_dispatch")
                .count(),
            0,
            "manual mode writes nothing"
        );
    }

    #[test]
    fn at_most_one_assignment_per_agent_per_tick() {
        let store = dispatch_fixture("auto");
        store
            .register_agent_unique("coder-1", Some("coder"), None, None)
            .unwrap();
        let t1 = store
            .create_pooled_task_with_deps("orchestrator", "coder", "one", "b", 1, &[])
            .unwrap();
        let t2 = store
            .create_pooled_task_with_deps("orchestrator", "coder", "two", "b", 1, &[])
            .unwrap();
        let herder = Herder::new(std::path::Path::new("/tmp"), None);

        let _ = herder.dispatch_pass(&store);

        let a1 = store.get_task(&t1).unwrap().unwrap().assigned_to;
        let a2 = store.get_task(&t2).unwrap().unwrap().assigned_to;
        let slots = [a1.as_deref(), a2.as_deref()];
        let assigned = slots.iter().filter(|a| **a == Some("coder-1")).count();
        let pooled = slots.iter().filter(|a| a.is_none()).count();
        assert_eq!(
            assigned, 1,
            "the one idle coder takes exactly one task this tick"
        );
        assert_eq!(pooled, 1, "the other stays pooled for a later tick");
    }

    #[test]
    fn reclaims_routed_task_from_a_stale_assignee() {
        let store = dispatch_fixture("auto");
        store
            .register_agent_unique("coder-1", Some("coder"), None, None)
            .unwrap();
        let task = store
            .create_pooled_task_with_deps("orchestrator", "coder", "build", "b", 1, &[])
            .unwrap();
        // Assign it, then treat every agent as stale so the assignee is unreachable.
        assert!(store.dispatch_ready(&task, "coder-1").unwrap());
        let mut herder = Herder::new(std::path::Path::new("/tmp"), None);
        herder.policy.stale_after_ms = -1; // now - last_seen >= -1 ⇒ everyone stale

        let actions = herder.dispatch_pass(&store);

        assert!(
            store
                .get_task(&task)
                .unwrap()
                .unwrap()
                .assigned_to
                .is_none(),
            "a routed task with a stale assignee returns to the pool: {actions:?}"
        );
        assert_eq!(
            store.dispatch_attempts(&task).unwrap(),
            1,
            "reclaim bumps the dispatch-cycle counter once"
        );
        assert!(
            store
                .recent_events(50)
                .unwrap()
                .iter()
                .any(|e| e.kind == "dispatch_reclaim"),
            "reclaim logs a dispatch_reclaim event"
        );
    }

    #[test]
    fn parks_a_task_once_past_max_dispatch_attempts() {
        let store = dispatch_fixture("auto");
        store
            .register_agent_unique("coder-1", Some("coder"), None, None)
            .unwrap();
        let task = store
            .create_pooled_task_with_deps("orchestrator", "coder", "build", "b", 1, &[])
            .unwrap();
        assert!(store.dispatch_ready(&task, "coder-1").unwrap());
        let mut herder = Herder::new(std::path::Path::new("/tmp"), None);
        herder.policy.stale_after_ms = -1; // assignee is stale
        herder.policy.max_dispatch_attempts = 0; // already at the park threshold

        let first = herder.dispatch_pass(&store);
        let second = herder.dispatch_pass(&store);

        // Parked, NOT reclaimed: the assignment stays, the counter is untouched,
        // and the park is announced exactly once.
        assert_eq!(
            store
                .get_task(&task)
                .unwrap()
                .unwrap()
                .assigned_to
                .as_deref(),
            Some("coder-1"),
            "a parked task is not returned to the pool"
        );
        assert_eq!(
            store.dispatch_attempts(&task).unwrap(),
            0,
            "parking never bumps the counter"
        );
        assert!(first.iter().any(|a| a.contains("parked")), "{first:?}");
        assert!(
            !second.iter().any(|a| a.contains("parked")),
            "park is announced once: {second:?}"
        );
        assert_eq!(
            store
                .recent_events(50)
                .unwrap()
                .into_iter()
                .filter(|e| e.kind == "dispatch_parked")
                .count(),
            1,
            "dispatch_parked fires once"
        );
    }

    /// F2 (DISP-F07): the poison-park threshold is enforced on the POST-CLAIM
    /// lease-expiry path, not only the assign→claim reclaim. A routed task that
    /// hangs whatever worker claims it cycles claim→lease-expiry→re-dispatch;
    /// each lease-expiry `return_to_pool` bumps `dispatch_attempts`, so once the
    /// counter reaches `max_dispatch_attempts` the lease-expiry pass must PARK it
    /// (once) instead of re-pooling it forever. Drives the lease-expiry path
    /// specifically (NOT the assign→claim branch): dispatch → claim → force the
    /// lease into the past → tick. Dispatch mode is `manual` so the dispatch pass
    /// cannot re-assign the freed task — the reclaim/park decision is the lease
    /// pass's alone.
    #[test]
    fn claim_lease_expiry_cycle_parks_once_and_stops_redispatching() {
        let dir = std::env::temp_dir().join(format!("drover-disp-poison-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("herd.db");
        let store = Store::open(&path).unwrap();
        for (id, role) in [
            (SUPERVISOR_ID, "drover"),
            ("orchestrator", "orchestrator"),
            ("w1", "worker"),
        ] {
            store
                .register_agent_unique(id, Some(role), None, None)
                .unwrap();
        }
        // Manual dispatch: the lease pass still runs, but the dispatch pass never
        // re-assigns — so nothing but the lease pass touches the task.
        store.set_meta(META_DISPATCH_MODE, "manual").unwrap();

        let id = store
            .create_pooled_task_with_deps("orchestrator", "worker", "R", "b", 1, &[])
            .unwrap();

        let mut herder = Herder::new(&dir, None);
        herder.policy.max_dispatch_attempts = 1; // park on the 2nd lease-expiry.

        // Force the just-claimed lease of `id` into the past (WAL-visible).
        let expire_now = |task: &str| {
            let raw = rusqlite::Connection::open(&path).unwrap();
            raw.execute(
                "UPDATE tasks SET lease_expires_at = 1 WHERE id = ?1",
                rusqlite::params![task],
            )
            .unwrap();
        };

        // --- Cycle 1: claim → lease-expiry. attempts 0 < 1 → reclaimed. ---
        assert!(store.dispatch_ready(&id, "w1").unwrap());
        store.claim_task("w1", &id).unwrap();
        expire_now(&id);
        let _ = herder.tick(&store);
        let t = store.get_task(&id).unwrap().unwrap();
        assert_eq!(t.assigned_to, None, "cycle 1: routed task returned to pool");
        assert_eq!(t.status, "queued", "cycle 1: re-dispatchable, not stuck");
        assert_eq!(
            store.dispatch_attempts(&id).unwrap(),
            1,
            "cycle 1: one lease-expiry reclaim bumped the counter to 1"
        );
        assert_eq!(
            parked_count(&store),
            0,
            "cycle 1: under threshold — not parked yet"
        );

        // --- Cycle 2: re-dispatch → claim → lease-expiry. attempts 1 >= 1 → PARK. ---
        assert!(store.dispatch_ready(&id, "w1").unwrap());
        store.claim_task("w1", &id).unwrap();
        expire_now(&id);
        let _ = herder.tick(&store);
        let t = store.get_task(&id).unwrap().unwrap();
        assert_eq!(
            t.assigned_to.as_deref(),
            Some("w1"),
            "cycle 2: a PARKED task is NOT returned to the pool — it stays put, not re-dispatched"
        );
        assert_eq!(
            t.status, "claimed",
            "cycle 2: the parked task is left as-is, not re-pooled"
        );
        assert_eq!(
            store.dispatch_attempts(&id).unwrap(),
            1,
            "cycle 2: parking never bumps the counter"
        );
        assert_eq!(parked_count(&store), 1, "cycle 2: parked exactly once");

        // --- Tick again on the still-expired parked task: park is announced ONCE. ---
        let _ = herder.tick(&store);
        assert_eq!(
            parked_count(&store),
            1,
            "the poison-park signal fires exactly once, not every lease-expiry tick"
        );
    }

    /// Count of `dispatch_parked` chronicle events — the poison-park signal.
    fn parked_count(store: &Store) -> usize {
        store
            .recent_events(200)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == "dispatch_parked")
            .count()
    }

    /// DISP-F06 decision 3b (pre-flight grounding fix N3): an *approved* gate
    /// persists across a reclaim — a routed gated task that was approved,
    /// dispatched, then returned to the pool (stale assignee) re-dispatches
    /// WITHOUT re-gating, and its gate stays `approved` (you approved the work,
    /// not the worker). `return_to_pool` never touches `meta[gate:<id>]`, so this
    /// is correct-by-construction; this test is the regression guard the spec's
    /// DISP-F06 testing strategy enumerates. (Adapt the freshness-reset helper
    /// calls to the module's actual fixtures if signatures differ — the three
    /// load-bearing assertions are the invariant.)
    #[test]
    fn approved_gate_persists_across_reclaim() {
        let store = dispatch_fixture("gated");
        store
            .register_agent_unique("coder-1", Some("coder"), None, None)
            .unwrap();
        let task = store
            .create_pooled_task_with_deps("orchestrator", "coder", "deploy", "b", 1, &[])
            .unwrap();
        store.set_gate(&task, "required").unwrap();
        store.set_gate(&task, "approved").unwrap();

        let mut herder = Herder::new(std::path::Path::new("/tmp"), None);
        // An approved gate dispatches even in gated mode.
        let _ = herder.dispatch_pass(&store);
        assert_eq!(
            store
                .get_task(&task)
                .unwrap()
                .unwrap()
                .assigned_to
                .as_deref(),
            Some("coder-1"),
            "an approved gate dispatches in gated mode"
        );

        // Assignee goes stale → the still-queued routed task returns to the pool.
        herder.policy.stale_after_ms = -1;
        let _ = herder.dispatch_pass(&store);
        assert!(
            store
                .get_task(&task)
                .unwrap()
                .unwrap()
                .assigned_to
                .is_none(),
            "a stale assignee returns the routed task to the pool"
        );
        assert_eq!(
            store.gate_state(&task).unwrap().as_deref(),
            Some("approved"),
            "the approval survives the reclaim — never reset to required"
        );

        // Fresh coder again → re-dispatches WITHOUT re-withholding (decision 3b).
        herder.policy.stale_after_ms = 60_000;
        store.touch_agent("coder-1").unwrap();
        let _ = herder.dispatch_pass(&store);
        assert_eq!(
            store
                .get_task(&task)
                .unwrap()
                .unwrap()
                .assigned_to
                .as_deref(),
            Some("coder-1"),
            "an already-approved gate does not re-gate after a reclaim"
        );
    }

    // --- P7 Task 2: the shared pane teardown ---------------------------------

    /// A `PaneHost` that RECORDS every `close` and answers `is_alive` **per
    /// pane id**.
    ///
    /// Neither existing fake in this module can serve teardown tests:
    /// `FixedTailHost` and `InjectRecordingHost` both hardcode
    /// `is_alive -> Ok(true)` for *any* id and no-op their `close` without
    /// recording it, so neither can express the two assertions this section
    /// exists to make — *this* pane was closed, and a pane that is not alive is
    /// left alone. They are deliberately untouched: the tests that rely on them
    /// (loop-breaker, open-question exemption) assert nothing about panes, and
    /// giving them real liveness would change what those tests exercise.
    ///
    /// `name` is settable because [`teardown_panes`] branches on `host.name()`
    /// to pick the tmux arm.
    struct PaneRecordingHost {
        name: &'static str,
        /// Pane ids currently reporting alive; anything absent is dead.
        alive: std::sync::Mutex<std::collections::HashSet<String>>,
        /// Every `close(pane_id)`, in call order.
        closed: std::sync::Mutex<Vec<String>>,
        /// Panes whose `close` returns `Ok` and yet leaves the pane alive — the
        /// "the host said fine and the pane is still there" case the teardown's
        /// survivor re-check exists to catch.
        stubborn: std::collections::HashSet<String>,
    }

    impl PaneRecordingHost {
        fn new(name: &'static str, alive: &[&str]) -> Self {
            Self {
                name,
                alive: std::sync::Mutex::new(alive.iter().map(|p| p.to_string()).collect()),
                closed: std::sync::Mutex::new(Vec::new()),
                stubborn: std::collections::HashSet::new(),
            }
        }

        fn stubborn(mut self, panes: &[&str]) -> Self {
            self.stubborn = panes.iter().map(|p| p.to_string()).collect();
            self
        }

        fn closed(&self) -> Vec<String> {
            self.closed.lock().unwrap().clone()
        }
    }

    impl PaneHost for PaneRecordingHost {
        fn name(&self) -> &'static str {
            self.name
        }
        fn spawn_agent(&self, _spec: &crate::host::SpawnSpec) -> Result<String> {
            unimplemented!("teardown never spawns")
        }
        fn inject(&self, _pane_id: &str, _text: &str) -> Result<()> {
            unimplemented!("teardown never injects")
        }
        fn is_alive(&self, pane_id: &str) -> Result<bool> {
            Ok(self.alive.lock().unwrap().contains(pane_id))
        }
        fn close(&self, pane_id: &str) -> Result<()> {
            self.closed.lock().unwrap().push(pane_id.to_string());
            if !self.stubborn.contains(pane_id) {
                self.alive.lock().unwrap().remove(pane_id);
            }
            Ok(())
        }
        fn read_tail(&self, _pane_id: &str, _lines: u32) -> Result<String> {
            Ok(String::new())
        }
        fn is_ready(&self, _pane_id: &str) -> Result<bool> {
            Ok(true)
        }
        fn attach_hint(&self) -> String {
            String::new()
        }
    }

    // --- P7 Task 8: what `clean` must not silently orphan --------------------

    #[test]
    fn live_agent_panes_names_only_panes_that_are_actually_alive() {
        let store = tmp_store();
        let host = PaneRecordingHost::new("tmux", &["pane-live"]);
        for (id, pane) in [
            ("running", Some("pane-live")),
            ("crashed", Some("pane-gone")),
            ("cli-joined", None),
        ] {
            store
                .register_agent_unique(id, Some("worker"), None, None)
                .unwrap();
            if let Some(pane) = pane {
                store.set_agent_pane(id, pane).unwrap();
            }
        }
        let live = live_agent_panes(&store, Some(&host));
        assert_eq!(
            live.iter().map(LivePane::describe).collect::<Vec<_>>(),
            vec!["running (pane pane-live)"],
            "a dead pane is nothing to protect, and an agent that joined from a \
             CLI has no pane at all — `cmd_join` passes None"
        );
    }

    #[test]
    fn live_agent_panes_sees_a_pane_whose_agent_never_joined() {
        // The catch that made `down` an off switch at all, applied to `clean`:
        // `up` writes `pane_id` only inside `if joined`, so the agents of a herd
        // that spawned and never registered have NO rows — and that is exactly
        // the herd a wipe would orphan. META_SPAWNED_PANES is their only record.
        let store = tmp_store();
        let host = PaneRecordingHost::new("tmux", &["pane-ghost"]);
        record_spawned_pane(&store, "pane-ghost");
        let live = live_agent_panes(&store, Some(&host));
        assert_eq!(
            live.iter().map(LivePane::describe).collect::<Vec<_>>(),
            vec!["pane pane-ghost (spawned, never joined)"],
            "a pane with no agent row must still be named — an unnameable pane \
             is still a running agent"
        );
    }

    #[test]
    fn live_agent_panes_does_not_double_count_a_banked_pane() {
        // `up` banks every pane at spawn AND writes it to the agent row on join,
        // so the ordinary healthy herd has each pane recorded twice.
        let store = tmp_store();
        let host = PaneRecordingHost::new("tmux", &["pane-live"]);
        store
            .register_agent_unique("running", Some("worker"), None, None)
            .unwrap();
        store.set_agent_pane("running", "pane-live").unwrap();
        record_spawned_pane(&store, "pane-live");
        assert_eq!(live_agent_panes(&store, Some(&host)).len(), 1);
    }

    #[test]
    fn live_agent_panes_degrades_to_empty_without_a_host() {
        // `clean` is the documented recovery for a broken workspace. No host
        // reachable means nothing live to protect — proceed, do not refuse
        // (spec §3.5: the probe must degrade, never hard-fail).
        let store = tmp_store();
        store
            .register_agent_unique("running", Some("worker"), None, None)
            .unwrap();
        store.set_agent_pane("running", "pane-live").unwrap();
        assert!(live_agent_panes(&store, None).is_empty());
    }

    #[test]
    fn live_agent_panes_still_sees_an_archived_agents_pane() {
        // Archiving a row does not close its pane — that is precisely the state
        // a `down` that could not reach the host leaves behind, and wiping the
        // database under it is the orphaning `clean` now refuses.
        let store = tmp_store();
        let host = PaneRecordingHost::new("tmux", &["pane-live"]);
        store
            .register_agent_unique("gone", Some("worker"), None, None)
            .unwrap();
        store.set_agent_pane("gone", "pane-live").unwrap();
        store.unregister_agent("gone").unwrap();
        assert_eq!(
            live_agent_panes(&store, Some(&host)).len(),
            1,
            "include_archived is load-bearing"
        );
    }

    /// The headline teardown contract, all four clauses at once.
    ///
    /// `include_archived = true` in the agent scan is **load-bearing** and has
    /// its own agent here: `unregister_agent` archives the row but leaves
    /// `pane_id` set, so an archived registration can still own a live pane. A
    /// teardown reading `list_agents(false)` would leave it running — which is
    /// precisely the herd a `leave` has passed through.
    #[test]
    fn teardown_closes_every_live_pane_including_an_archived_agents() {
        let store = tmp_store();
        for (id, pane) in [
            ("worker-1", "pane-live"),
            ("worker-2", "pane-dead"),
            ("gone-1", "pane-archived"),
        ] {
            store
                .register_agent_unique(id, Some("worker"), None, Some(pane))
                .unwrap();
        }
        store.unregister_agent("gone-1").unwrap();
        store.set_meta(META_DASH_PANE, "pane-dash").unwrap();

        // pane-dead is registered but NOT alive — a stopped agent whose id is
        // still in the database.
        let host = PaneRecordingHost::new(
            "recording-test-host",
            &["pane-live", "pane-archived", "pane-dash"],
        );
        let report = teardown_panes(&store, Some(&host), "no-such-session").unwrap();

        assert_eq!(
            host.closed(),
            vec!["pane-live", "pane-archived", "pane-dash"],
            "every live pane is closed exactly once, and the dead one is skipped"
        );
        assert_eq!(
            report.agent_panes,
            vec!["pane-live", "pane-archived"],
            "the report names the agent panes it closed, dashboard excluded"
        );
        assert_eq!(report.dash_pane.as_deref(), Some("pane-dash"));
        assert!(
            report.survivors.is_empty(),
            "nothing survived, so the caller may honestly claim the herd stopped"
        );
        assert!(
            store.get_meta(META_DASH_PANE).unwrap().is_none(),
            "the dashboard's id is dropped once its pane is gone"
        );
    }

    /// The pane set cannot be *only* `list_agents` + dashboard: `up` calls
    /// `store.set_agent_pane` inside its `if joined` branch, so an agent that
    /// spawned and never joined has no agent row and no `pane_id` at all. That
    /// is exactly the herd an off switch exists for — panes open, nothing
    /// joined — so `up` banks each pane id at spawn time and teardown closes
    /// the union.
    #[test]
    fn teardown_closes_a_pane_that_spawned_but_never_joined() {
        let store = tmp_store();
        // No agent rows at all: the agent never got as far as `drover join`.
        store
            .set_meta(META_SPAWNED_PANES, "pane-orphan\npane-gone")
            .unwrap();

        let host = PaneRecordingHost::new("recording-test-host", &["pane-orphan"]);
        let report = teardown_panes(&store, Some(&host), "no-such-session").unwrap();

        assert_eq!(
            host.closed(),
            vec!["pane-orphan"],
            "a never-joined pane is closed from the spawn-time record"
        );
        assert_eq!(report.agent_panes, vec!["pane-orphan"]);
        assert!(
            store.get_meta(META_SPAWNED_PANES).unwrap().is_none(),
            "the spawn record is per-run state and does not outlive the teardown"
        );
    }

    /// `close` is best-effort on both hosts (`up --fresh` has always swallowed
    /// its result), so "we called close" is not "the pane is gone". The
    /// post-close liveness re-read is what stops `drover down` telling the
    /// operator the herd is stopped while it is still running.
    #[test]
    fn teardown_reports_a_pane_that_survived_its_close() {
        let store = tmp_store();
        store
            .register_agent_unique("worker-1", Some("worker"), None, Some("pane-stuck"))
            .unwrap();

        let host = PaneRecordingHost::new("recording-test-host", &["pane-stuck"])
            .stubborn(&["pane-stuck"]);
        let report = teardown_panes(&store, Some(&host), "no-such-session").unwrap();

        assert_eq!(host.closed(), vec!["pane-stuck"], "close was attempted");
        assert_eq!(
            report.survivors,
            vec!["pane-stuck"],
            "a pane still alive after close is reported, not counted as stopped"
        );
        assert_eq!(
            spawned_panes(&store),
            vec!["pane-stuck"],
            "and a pane that is still alive is still RECORDED — the bookkeeping \
             is cleared for panes that are gone, not for the ones that refused"
        );
    }

    /// The survivor re-bank matters most for the pane an agent row cannot
    /// describe. `up` writes `pane_id` only inside its `if joined` branch, so a
    /// pane that spawned and never joined exists **only** in
    /// [`META_SPAWNED_PANES`] — clearing that key unconditionally would mean one
    /// stubborn pane is forgotten forever and no later `drover down` could ever
    /// retry it, leaving "close it by hand" as the operator's only recourse.
    ///
    /// The same argument covers the dashboard: its id lives only in
    /// [`META_DASH_PANE`], and dropping it while the pane is still up would also
    /// make the next `up` spawn a SECOND dashboard, since that decision is a
    /// liveness probe on this very key.
    #[test]
    fn teardown_keeps_the_ids_of_the_panes_that_survived_and_forgets_the_rest() {
        let store = tmp_store();
        store
            .set_meta(META_SPAWNED_PANES, "pane-stubborn\npane-obedient")
            .unwrap();
        store.set_meta(META_DASH_PANE, "pane-dash").unwrap();

        let host = PaneRecordingHost::new(
            "recording-test-host",
            &["pane-stubborn", "pane-obedient", "pane-dash"],
        )
        .stubborn(&["pane-stubborn", "pane-dash"]);
        let report = teardown_panes(&store, Some(&host), "no-such-session").unwrap();

        assert_eq!(report.survivors, vec!["pane-stubborn", "pane-dash"]);
        assert_eq!(
            spawned_panes(&store),
            vec!["pane-stubborn"],
            "the pane that refused is still reachable by the next teardown, and \
             the one that closed is forgotten"
        );
        assert_eq!(
            store.get_meta(META_DASH_PANE).unwrap().as_deref(),
            Some("pane-dash"),
            "a dashboard that outlived its close keeps its id too"
        );
    }

    /// No host = the herdr server is down = nothing is reachable. Teardown must
    /// then be a true no-op: closing nothing is obvious, but it must also NOT
    /// forget the dashboard's pane id, or the next reachable teardown could no
    /// longer find it.
    #[test]
    fn teardown_without_a_host_closes_nothing_and_keeps_the_pane_ids() {
        let store = tmp_store();
        store
            .register_agent_unique("worker-1", Some("worker"), None, Some("pane-live"))
            .unwrap();
        store.set_meta(META_DASH_PANE, "pane-dash").unwrap();
        store.set_meta(META_SPAWNED_PANES, "pane-orphan").unwrap();

        let report = teardown_panes(&store, None, "no-such-session").unwrap();

        assert!(report.agent_panes.is_empty());
        assert!(report.dash_pane.is_none());
        assert!(!report.session_killed);
        assert_eq!(
            store.get_meta(META_DASH_PANE).unwrap().as_deref(),
            Some("pane-dash"),
            "an unreachable host must not make drover forget where the panes were"
        );
        assert_eq!(
            store.get_meta(META_SPAWNED_PANES).unwrap().as_deref(),
            Some("pane-orphan")
        );
    }

    /// The `session_exists()` precondition on the tmux kill is load-bearing,
    /// not decoration: `TmuxHost::kill_session` shells through `run_ok`, which
    /// bails on a non-zero exit, so killing a session that is not there is a
    /// hard error. Without the guard `drover down` on a tmux host with nothing
    /// running would ERROR instead of exiting 0, breaking its idempotency
    /// promise directly.
    ///
    /// Hermetic despite shelling to real tmux: the session name is a uuid that
    /// cannot exist, and if tmux is not installed at all `session_exists()`
    /// reports false by the same path — either way the kill is never attempted.
    #[test]
    fn teardown_on_tmux_with_no_session_is_a_silent_no_op() {
        let store = tmp_store();
        store
            .register_agent_unique("worker-1", Some("worker"), None, Some("pane-live"))
            .unwrap();
        store.set_meta(META_DASH_PANE, "pane-dash").unwrap();

        // A tmux-named host: the per-pane arm must not run, and the pane-level
        // fake must never be asked to close anything.
        let host = PaneRecordingHost::new("tmux", &["pane-live", "pane-dash"]);
        let session = format!("drover-teardown-{}", uuid::Uuid::new_v4());
        let report = teardown_panes(&store, Some(&host), &session).unwrap();

        assert!(
            host.closed().is_empty(),
            "the tmux arm kills the session, it never closes panes one by one"
        );
        assert!(
            !report.session_killed,
            "no session existed, so nothing was killed and nothing errored"
        );
        assert!(
            store.get_meta(META_DASH_PANE).unwrap().is_none(),
            "the dashboard id is dropped on BOTH host paths (the tmux arm never did)"
        );
    }

    // --- P7 Task 3: the herd-wide retirement behind `drover down` -------------

    /// `up --host tmux` is invisible to `config.host`, so a teardown resolving
    /// its host from config would target **herdr** over a tmux herd, close
    /// nothing, and report the herd stopped. That is the failure
    /// `META_PANE_HOST` exists to prevent, and the reason `drover down` cannot
    /// reuse `observer_host` however convenient that would be.
    #[test]
    fn a_teardown_targets_the_host_up_recorded_not_the_configured_one() {
        let dir = std::env::temp_dir().join(format!("drover-p7host-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join(".drover")).unwrap();
        let store = crate::store::Store::open(&dir.join(".drover").join("herd.db")).unwrap();
        let mut config = crate::config::load(&dir);
        config.host = "herdr".to_string();
        crate::config::save(&dir, &config).unwrap();

        assert_eq!(
            recorded_pane_host(&dir, &store),
            "herdr",
            "with nothing recorded — a herd started by a pre-P7 binary — config \
             is the fallback"
        );

        store.set_meta(META_PANE_HOST, "tmux").unwrap();
        assert_eq!(
            recorded_pane_host(&dir, &store),
            "tmux",
            "and the host `up` actually resolved WINS over the configured one"
        );
    }

    /// A stopped herd, with one of each disposition. Archiving is not optional:
    /// an agent left `active` behind a closed pane is exactly what
    /// `Herder::tick`'s escalation ladder respawns, so a `down` that skipped it
    /// would be undone by the next supervision pass. And archiving alone is not
    /// enough either — `retire_agent` is what stops each closed pane leaving a
    /// task `claimed` behind a live 15-minute lease, once per agent.
    #[test]
    fn retire_herd_archives_every_agent_and_names_what_it_released() {
        let store = tmp_store();
        for (id, role) in [("orchestrator", "orchestrator"), ("w1", "worker")] {
            store
                .register_agent_unique(id, Some(role), None, None)
                .unwrap();
        }
        let pinned = store
            .create_task("orchestrator", "w1", "pinned", "b", 1)
            .unwrap();
        store.claim_task("w1", &pinned).unwrap();

        let report = retire_herd(&store).unwrap();

        // Sorted: `list_agents` orders by `joined_at`, which two registrations
        // in the same millisecond tie on. Membership is the claim, not order.
        let mut archived = report.archived.clone();
        archived.sort();
        assert_eq!(archived, vec!["orchestrator", "w1"]);
        assert!(report.failed.is_empty(), "{:?}", report.failed);
        assert_eq!(report.released.len(), 1, "{:?}", report.released);
        assert_eq!(report.released[0].0, "w1", "the report names the holder");
        assert_eq!(report.released[0].1.id, pinned);
        assert_eq!(
            store.get_task(&pinned).unwrap().unwrap().lease_expires_at,
            None,
            "no live lease outlives the agent that held it"
        );
        assert!(store.list_agents(false).unwrap().is_empty());
    }

    /// **The whole of `drover down`, through the function `main.rs:cmd_down`
    /// actually calls.** Not a re-enactment of its two calls: an earlier draft
    /// of this test called `teardown_panes` and `retire_herd` itself, which made
    /// it a second copy of the wiring — the DEP-F07 shape (a path implemented
    /// twice, so a guard lands on one copy) that the single shared teardown
    /// exists to avoid. Measured then: deleting the whole pane teardown from
    /// `cmd_down` left the entire suite green.
    ///
    /// Neither unit alone shows the composition either: `teardown_panes` never
    /// reads task state and `retire_herd` never touches a pane, so this is the
    /// only place the verb's whole promise — panes shut, agents archived, leases
    /// released, mission intact — is asserted at once. The CLI tests cover the
    /// verb end to end but have no pane host to close anything with, which is
    /// exactly why this one lives here with the fake.
    ///
    /// Panes BEFORE rows, deliberately. The reverse order still works today
    /// (`list_agents(true)` keeps archived rows and `unregister_agent` leaves
    /// `pane_id` set) but it makes the pane set depend on an invariant two
    /// functions away instead of on the rows the panes belong to.
    #[test]
    fn down_closes_the_panes_then_retires_the_agents_that_owned_them() {
        let store = tmp_store();
        for (id, role, pane) in [
            ("orchestrator", "orchestrator", "pane-orch"),
            ("w1", "worker", "pane-w1"),
        ] {
            store
                .register_agent_unique(id, Some(role), None, Some(pane))
                .unwrap();
        }
        store.set_meta(META_DASH_PANE, "pane-dash").unwrap();
        let task = store
            .create_task("orchestrator", "w1", "ship it", "b", 1)
            .unwrap();
        store.claim_task("w1", &task).unwrap();

        let host = PaneRecordingHost::new(
            "recording-test-host",
            &["pane-orch", "pane-w1", "pane-dash"],
        );
        let report = stop_herd(&store, Some(&host), "no-such-session").unwrap();

        // Sorted: `list_agents` orders by `joined_at`, which two registrations
        // in the same millisecond tie on.
        let mut closed = host.closed();
        closed.sort();
        assert_eq!(closed, vec!["pane-dash", "pane-orch", "pane-w1"]);
        assert!(
            report.panes.survivors.is_empty(),
            "so `down` may honestly say the herd stopped"
        );
        assert!(
            report.wholly_stopped() && !report.nothing_to_stop(),
            "and it does: every pane is provably gone and every agent archived"
        );
        let mut archived = report.retired.archived.clone();
        archived.sort();
        assert_eq!(archived, vec!["orchestrator", "w1"]);

        let t = store.get_task(&task).unwrap().unwrap();
        assert_eq!(t.status, crate::store::TASK_QUEUED);
        assert_eq!(
            t.lease_expires_at, None,
            "the whole point: no live lease outlives the pane it was working in"
        );
        assert_eq!(
            t.assigned_to.as_deref(),
            Some("w1"),
            "and the mission survives — `drover up` re-registers w1 and it resumes"
        );
    }

    /// **The banner is a claim, and this is the case where it would be false.**
    /// With no reachable pane host, `down` did not close the herd's panes — it
    /// did not even LOOK at them — while still archiving every agent, which
    /// removes them from the supervisor's escalation ladder. So the one state
    /// nobody can see is the one where the panes are still burning tokens.
    ///
    /// It is not a hypothetical shape: `host.rs:HerdrHost::available` shells
    /// `herdr status server`, so a `down` run from a shell where `herdr` is not
    /// on PATH — precisely the PATH mistake the `up` preflight exists for —
    /// lands here.
    ///
    /// Archiving anyway is deliberate: the rows are drover's own, leaving them
    /// `active` would have the next `Herder::tick` respawn a herd the operator
    /// just stopped, and the ids are kept so a later `down` can finish the job.
    /// What is NOT allowed is calling that a stopped herd.
    #[test]
    fn stopping_without_a_reachable_host_archives_but_never_claims_the_herd_stopped() {
        let store = tmp_store();
        store
            .register_agent_unique("w1", Some("worker"), None, Some("pane-w1"))
            .unwrap();
        store.set_meta(META_DASH_PANE, "pane-dash").unwrap();

        let report = stop_herd(&store, None, "no-such-session").unwrap();

        assert_eq!(
            report.panes.unreachable,
            vec!["pane-w1", "pane-dash"],
            "every pane drover knows of is named as unchecked, dashboard included"
        );
        assert!(
            !report.wholly_stopped(),
            "an unchecked pane is not a stopped pane"
        );
        assert!(
            !report.nothing_to_stop(),
            "and it is not 'nothing to stop' either — there is something, and it \
             is out of reach"
        );
        assert_eq!(
            report.retired.archived,
            vec!["w1"],
            "the agent rows are still retired, so the supervisor does not respawn \
             the herd the operator just stopped"
        );
        assert_eq!(
            store.get_meta(META_DASH_PANE).unwrap().as_deref(),
            Some("pane-dash"),
            "and the ids survive for the `down` that follows the pane host coming back"
        );
    }

    /// The mirror image, and the reason the verdict is *"is any known pane
    /// unaccounted for"* rather than *"was a host reachable"*: a herd drover has
    /// no pane id for has nothing unaccounted for, so `down` may honestly say it
    /// stopped whether or not a host answered.
    ///
    /// This is the ordinary CLI-joined herd — `main.rs:cmd_join` passes `None`
    /// for the pane — and pinning it is what keeps `tests/cli.rs`'s `down`
    /// coverage deterministic on a developer machine that happens to have a
    /// herdr server running. drover's inability to close a pane it never
    /// recorded is a documented limit of the verb, not something the banner can
    /// fix by hedging on every run.
    #[test]
    fn stopping_a_herd_with_no_recorded_pane_is_a_whole_stop_either_way() {
        let store = tmp_store();
        store
            .register_agent_unique("w1", Some("worker"), None, None)
            .unwrap();

        let report = stop_herd(&store, None, "no-such-session").unwrap();

        assert!(report.panes.unreachable.is_empty());
        assert!(
            report.wholly_stopped(),
            "nothing is unaccounted for, so the claim is true"
        );
        assert_eq!(report.retired.archived, vec!["w1"]);
    }

    /// `list_agents(true)` — the same include-archived scan the pane teardown
    /// needs, because an archived row can still own a live pane — hands back
    /// agents that `unregister_agent` **hard-errors** on ("… is already
    /// archived"). Any herd that has seen a `drover leave`, and every second
    /// `drover down`, contains one. Skipping them is what makes the off switch
    /// idempotent instead of failing partway through.
    #[test]
    fn retire_herd_skips_an_already_archived_agent() {
        let store = tmp_store();
        for id in ["gone-1", "w1"] {
            store
                .register_agent_unique(id, Some("worker"), None, None)
                .unwrap();
        }
        store.unregister_agent("gone-1").unwrap();

        let report = retire_herd(&store).unwrap();

        assert_eq!(report.archived, vec!["w1"]);
        assert!(
            report.failed.is_empty(),
            "an agent that already left is not a failure: {:?}",
            report.failed
        );
    }

    /// The supervisor is drover's own identity, not a spawned agent: it has no
    /// pane, `ensure_supervisor_registered` reactivates it on the next `up`, and
    /// `store.rs:Store::insert_question` calls `require_active_agent` on it — so
    /// archiving it would make `drover ask` fail between a `down` and the next
    /// `up`, with an error naming an agent the operator never started.
    #[test]
    fn retire_herd_leaves_the_supervisor_alone() {
        let store = tmp_store();
        ensure_supervisor_registered(&store).unwrap();
        store
            .register_agent_unique("w1", Some("worker"), None, None)
            .unwrap();

        let report = retire_herd(&store).unwrap();

        assert_eq!(report.archived, vec!["w1"]);
        assert_eq!(
            store.get_agent(SUPERVISOR_ID).unwrap().unwrap().status,
            "active",
            "the supervisor survives its own off switch"
        );
    }

    /// One agent's failure must not abort the herd. `retire_agent` is
    /// deliberately all-or-nothing *per agent* (its `ImmediateTx` rolls back so
    /// an archival is never committed without its reclaim), and its doc comment
    /// hands the whole-herd caller the opposite duty: keep going, and name who
    /// failed. Propagating instead would stop `down` at the first bad agent and
    /// leave the rest of the herd running.
    ///
    /// The failure is fault-injected with a `RAISE(ABORT)` trigger because no
    /// public API can make that write fail — the same technique
    /// `store_p7_retire_tests::a_failed_reclaim_aborts_the_whole_retirement`
    /// uses. It fires only on `tasks`, so the task-less agent retires normally.
    #[test]
    fn retire_herd_tolerates_one_agents_failure_and_keeps_going() {
        let dir = std::env::temp_dir().join(format!("drover-p7down-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("herd.db");
        let store = crate::store::Store::open(&db).unwrap();
        for (id, role) in [("orchestrator", "orchestrator"), ("w1", "worker")] {
            store
                .register_agent_unique(id, Some(role), None, None)
                .unwrap();
        }
        let held = store
            .create_task("orchestrator", "w1", "t", "b", 1)
            .unwrap();
        store.claim_task("w1", &held).unwrap();

        // Two edits through a SECOND connection — `Store::conn` is private to
        // store.rs, and both a trigger and a row are state in the FILE, so this
        // is both the only way in from here and enough.
        //
        // The `joined_at` rewrite pins the scan order so the FAILING agent goes
        // first: "keeps going" is the claim under test, and `list_agents`
        // orders by `joined_at`, which two registrations in the same
        // millisecond tie on.
        rusqlite::Connection::open(&db)
            .unwrap()
            .execute_batch(
                "UPDATE agents SET joined_at = 1 WHERE id = 'w1';
                 UPDATE agents SET joined_at = 2 WHERE id = 'orchestrator';
                 CREATE TRIGGER p7_down_block_task_writes BEFORE UPDATE ON tasks
                 BEGIN SELECT RAISE(ABORT, 'injected write fault'); END;",
            )
            .unwrap();

        let report = retire_herd(&store).unwrap();

        assert_eq!(
            report.archived,
            vec!["orchestrator"],
            "the agent behind the failing one was still retired"
        );
        assert_eq!(report.failed.len(), 1, "{:?}", report.failed);
        assert_eq!(
            report.failed[0].0, "w1",
            "and the one that could not is named"
        );
        assert!(
            report.failed[0].1.contains("injected write fault"),
            "with the reason, or the operator cannot act on it: {:?}",
            report.failed[0].1
        );
        assert_eq!(
            store.get_agent("w1").unwrap().unwrap().status,
            "active",
            "its retirement rolled back whole — no archival without its reclaim"
        );
    }

    // --- P8 Task 2: the exemption sites key on a fact that is still TRUE -----
    //
    // The P4d §8/§9 cluster above proves the open-question exemption FIRES.
    // These prove it STOPS: for an asker nobody can deliver to any more, and
    // for an incarnation that never asked. Both states were permanent stalls
    // that `drover doctor --herd` certified as healthy.

    /// The shared half of the two lease-expiry tests below: a supervisor
    /// (`Store::insert_question` refuses without one), an orchestrator (the
    /// lease-expiry arm looks for one to notify), and `w1` holding a PINNED
    /// task it claimed and then asked a question about, with the lease already
    /// backdated past expiry. `manual` dispatch keeps `Herder::dispatch_pass`
    /// off the task, the same precaution
    /// `an_expired_lease_is_not_requeued_while_its_owner_awaits_an_answer`
    /// takes.
    ///
    /// The two tests differ by exactly one line — whether `w1` is still
    /// registered when the tick runs — which is what makes the reclaim in
    /// `an_archived_askers_expired_lease_is_reclaimed` attributable to the
    /// archival and to nothing in the setup.
    struct AskerFixture {
        store: Store,
        dir: std::path::PathBuf,
        task: String,
    }

    fn asker_with_an_expired_lease() -> AskerFixture {
        let dir = std::env::temp_dir().join(format!("drover-p8lease-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("herd.db");
        let store = Store::open(&path).unwrap();
        for (id, role) in [
            (SUPERVISOR_ID, "drover"),
            ("orchestrator", "orchestrator"),
            ("w1", "worker"),
        ] {
            store
                .register_agent_unique(id, Some(role), None, None)
                .unwrap();
        }
        store.set_meta(META_DISPATCH_MODE, "manual").unwrap();

        let task = store
            .create_task("orchestrator", "w1", "T", "b", 1)
            .unwrap();
        store.claim_task("w1", &task).unwrap();
        store
            .insert_question("w1", None, "which auth scheme?", Some("oauth"))
            .unwrap();
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute(
                "UPDATE tasks SET lease_expires_at = 1 WHERE id = ?1",
                rusqlite::params![task],
            )
            .unwrap();
        assert_eq!(
            store.expired_leases().unwrap().len(),
            1,
            "precondition: the lease must be expired before the tick"
        );
        AskerFixture { store, dir, task }
    }

    /// STALL B, reached the only way that is still reachable after P7.
    ///
    /// `w1` claimed a pinned task, asked the operator, and was then archived
    /// the way a RESTART archives — `Store::unregister_agent`, which
    /// deliberately leaves the claimed task alone because `Herder::respawn`
    /// and `herd::up` re-register the same id moments later. On their error
    /// paths that archival is permanent, and the old predicate then skipped
    /// this reclaim forever: the task stayed `claimed` by an agent that no
    /// longer exists, while an identical task held by a non-asking agent
    /// self-healed on the same tick. `retire_herd` skips non-active rows, so
    /// `drover down` could not clear the strand either.
    ///
    /// ⚠ NOT reachable through `leave`/`Store::retire_agent`: since P7 those
    /// requeue INSIDE the archival transaction, so "the task is queued" would
    /// be true with the fix and without it — a green test measuring nothing.
    #[test]
    fn an_archived_askers_expired_lease_is_reclaimed() {
        let f = asker_with_an_expired_lease();
        f.store.unregister_agent("w1").unwrap();

        let mut herder = Herder::new(&f.dir, None);
        let _ = herder.tick(&f.store);

        let t = f.store.get_task(&f.task).unwrap().unwrap();
        assert_eq!(
            t.status, "queued",
            "an archived owner cannot read an answer — its dangling question must not hold the lease"
        );
    }

    /// CONTROL — this passes on master and must keep passing; it is a
    /// regression fence, not evidence for the fix. Same fixture, one
    /// difference: `w1` is still registered, so it is genuinely waiting and
    /// P4d/P6's exemption must still protect it. The standalone version
    /// (`an_expired_lease_is_not_requeued_while_its_owner_awaits_an_answer`)
    /// also covers the answer→reclaim release; this one exists to pin that the
    /// sibling test's reclaim comes from the archival and not from the setup.
    #[test]
    fn a_live_askers_expired_lease_is_still_exempt() {
        let f = asker_with_an_expired_lease();

        let mut herder = Herder::new(&f.dir, None);
        let _ = herder.tick(&f.store);

        let t = f.store.get_task(&f.task).unwrap().unwrap();
        assert_eq!(
            t.status, "claimed",
            "a live agent holding on `receive --wait` must keep its task"
        );
        assert_eq!(t.assigned_to.as_deref(), Some("w1"));
    }

    /// STALL B′ — the stall P7 made *more* reachable — at the nudge sweep, the
    /// only one of the four that consults staleness.
    ///
    /// `Store::retire_agent` reclaims tasks and never touches `messages`, and
    /// `herd::up` re-registers the SAME ids, so after the documented `drover
    /// down` → `drover up` cycle the old predicate handed the new incarnation
    /// the old one's exemption: silent, un-nudgeable and un-respawnable
    /// forever, on the strength of a question a process that no longer exists
    /// asked. `stale_after_ms = -1` with no `PaneHost` is how
    /// `a_waiting_orchestrator_with_an_open_question_is_not_nudged` makes an
    /// agent stale in-test — a just-rejoined agent is otherwise fresh.
    #[test]
    fn a_rejoined_agent_is_nudged_despite_the_previous_incarnations_question() {
        let dir = std::env::temp_dir().join(format!("drover-p8rejoin-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("herd.db");
        let store = Store::open(&path).unwrap();
        for (id, role) in [(SUPERVISOR_ID, "drover"), ("w1", "worker")] {
            store
                .register_agent_unique(id, Some(role), None, None)
                .unwrap();
        }
        let qid = store
            .insert_question("w1", None, "which auth scheme?", Some("oauth"))
            .unwrap();

        // The production shape of `drover down` → `drover up` for one agent.
        store.unregister_agent("w1").unwrap();
        store
            .register_agent_unique("w1", Some("worker"), None, None)
            .unwrap();
        // Forced skew, not decoration: `util.rs:now_ms` is millisecond
        // resolution and `insert_question`/`register_agent_unique` stamp it
        // independently, so this sequence lands `created_at >= joined_at` most
        // runs and the test would pass against a CORRECT implementation. Same
        // idiom as `doctor.rs:archived_live_lease_ignores_an_expired_lease`
        // backdating a lease.
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute(
                "UPDATE messages SET created_at = created_at - 5000 WHERE id = ?1",
                rusqlite::params![qid],
            )
            .unwrap();

        let mut herder = Herder::new(&dir, None);
        herder.policy.stale_after_ms = -1; // everyone is stale this tick
        let _ = herder.tick(&store);

        let nudges = store
            .recent_events(50)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == "nudge" && e.agent.as_deref() == Some("w1"))
            .count();
        assert_eq!(
            nudges, 1,
            "this incarnation never asked anything — it is silent, not waiting"
        );
    }
}

#[cfg(test)]
mod preflight_tests {
    use super::*;
    use std::cell::Cell;

    /// A probe that records what was asked, so a test can assert a check was
    /// *not* performed — the whole point of the conditional in check (1).
    struct Probe {
        installed: Vec<&'static str>,
        drover_version: Option<String>,
        version_lookups: Cell<usize>,
    }

    impl Probe {
        fn new(installed: &[&'static str], drover_version: Option<&str>) -> Self {
            Self {
                installed: installed.to_vec(),
                drover_version: drover_version.map(str::to_string),
                version_lookups: Cell::new(0),
            }
        }

        fn run(&self, runtimes: &[&str], running: &str) -> Result<String> {
            let owned: Vec<String> = runtimes.iter().map(|s| s.to_string()).collect();
            preflight(
                &owned,
                running,
                &|bin| self.installed.contains(&bin),
                &|| {
                    self.version_lookups.set(self.version_lookups.get() + 1);
                    self.drover_version.clone()
                },
            )
        }
    }

    #[test]
    fn missing_drover_on_path_fails_before_anything_spawns() {
        let probe = Probe::new(&["claude"], None);
        let err = probe.run(&["claude"], "0.18.0").unwrap_err().to_string();
        assert!(
            err.contains("not on PATH"),
            "the operator must be told WHAT is missing: {err}"
        );
        assert!(
            err.contains("cargo install --path ."),
            "and the precise fix, or the message is just a refusal: {err}"
        );
    }

    #[test]
    fn a_scripted_runtime_is_exempt_from_the_path_check() {
        // The sim's runtime command is `env` — not in KNOWN_RUNTIMES — and its
        // agents reach drover through an injected DROVER_BIN, never bare
        // `drover`. This is what keeps `sim/simup.sh` green with no flag and no
        // harness edit (spec §3.2, second amendment).
        let probe = Probe::new(&["env"], None);
        let report = probe.run(&["env"], "0.18.0").unwrap();
        assert_eq!(
            probe.version_lookups.get(),
            0,
            "the version check must not even be ATTEMPTED for a scripted runtime: {report}"
        );
    }

    #[test]
    fn one_known_runtime_in_a_mixed_roster_still_requires_drover() {
        // A team of scripted agents plus a single real CLI still needs
        // `drover` on PATH: that one agent gets the injected slash command.
        let probe = Probe::new(&["env", "claude"], None);
        let err = probe
            .run(&["env", "claude"], "0.18.0")
            .unwrap_err()
            .to_string();
        assert!(err.contains("not on PATH"), "{err}");
    }

    #[test]
    fn a_mismatched_drover_on_path_fails_and_names_both_versions() {
        let probe = Probe::new(&["drover", "claude"], Some("0.17.0"));
        let err = probe.run(&["claude"], "0.18.0").unwrap_err().to_string();
        assert!(err.contains("0.17.0") && err.contains("0.18.0"), "{err}");
        assert!(err.contains("--force"), "the fix is a REinstall: {err}");
    }

    #[test]
    fn a_drover_on_path_whose_version_will_not_run_fails() {
        // Found by the PATH scan, then the spawn itself fails (ENOENT between
        // the two, or a binary that is not really drover). live.sh treats this
        // as a mismatch; so do we, rather than assuming output.
        let probe = Probe::new(&["drover", "claude"], None);
        let err = probe.run(&["claude"], "0.18.0").unwrap_err().to_string();
        assert!(err.contains("--version"), "{err}");
    }

    #[test]
    fn a_missing_runtime_cli_is_named() {
        let probe = Probe::new(&["drover", "claude"], Some("0.18.0"));
        let err = probe
            .run(&["claude", "codex"], "0.18.0")
            .unwrap_err()
            .to_string();
        assert!(err.contains("codex"), "the missing one is named: {err}");
        assert!(
            !err.contains("claude"),
            "and the installed one is NOT — a false accusation sends the operator to the wrong fix: {err}"
        );
    }

    #[test]
    fn a_satisfied_preflight_reports_what_it_verified() {
        let probe = Probe::new(&["drover", "claude"], Some("0.18.0"));
        let report = probe.run(&["claude", "claude"], "0.18.0").unwrap();
        assert!(report.contains("0.18.0"), "{report}");
        assert!(report.contains("claude"), "{report}");
        assert_eq!(
            report.matches("claude").count(),
            1,
            "distinct runtimes, not one line per agent: {report}"
        );
    }

    #[test]
    fn an_empty_roster_reports_nothing_to_verify_rather_than_a_blank_line() {
        let probe = Probe::new(&[], None);
        let report = probe.run(&[], "0.18.0").unwrap();
        assert!(report.contains("empty roster"), "{report}");
        assert!(
            !report.starts_with(' '),
            "the joined-runtime list would otherwise render as a bare ' installed': {report}"
        );
    }

    #[test]
    fn a_relative_path_runtime_is_never_the_reason_a_launch_is_refused() {
        // Resolved against the AGENT's cwd (a writing role's is its worktree),
        // not this process's — so checking it here answers a different question,
        // and answering it wrongly would refuse a launch that works today.
        assert!(binary_available("./bin/agent"));
        assert!(binary_available("relative/dir/agent"));
        assert!(
            !binary_available("/nonexistent/absolute/agent"),
            "an absolute path IS resolvable from here, so it is checked"
        );
        assert!(binary_available("env"), "a bare name is a PATH lookup");
    }

    #[test]
    fn a_cli_installed_only_under_home_is_found_and_not_reported_missing() {
        // THE regression this tier exists to prevent: the GUI's DEPLOY button
        // shells `drover up`, and a Finder-launched .app inherits a minimal PATH
        // that excludes ~/.local/bin and ~/.cargo/bin — the GUI's own
        // `resolve_bin` documents exactly that. A PATH-only preflight would hard
        // -bail on every `cargo install`ed drover while the agents, which
        // inherit the herdr SERVER's environment, would have found it fine.
        //
        // ⚠ The probe name must be one that CANNOT be on the real PATH.
        // `resolve_binary_in` searches the live `PATH` first and the home tier
        // only after (that ordering is deliberate — `path_wins_over_the_home_tier`
        // pins it). This test used the literal name `drover`, so it asserted a
        // precondition it never established: that the developer running it has
        // no `drover` installed. It passed on a clean machine and FAILED the
        // moment anyone followed the project's own install step
        // (`cargo install --path .`, QUICKSTART §2 / README) — resolving to the
        // real `~/.cargo/bin/drover` instead of the fixture. Measured, not
        // supposed: that is how this was found, on a green CI, by installing
        // drover to run the GUI E2E.
        //
        // The tier logic is name-agnostic, so a unique name measures exactly the
        // thing under test and nothing about the machine it runs on.
        let home = std::env::temp_dir().join(format!("drover-home-{}", uuid::Uuid::new_v4()));
        let bin_dir = home.join(".local").join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let probe = format!("drover-home-tier-probe-{}", uuid::Uuid::new_v4());
        std::fs::write(bin_dir.join(&probe), b"#!/bin/sh\n").unwrap();
        let dirs = vec![bin_dir.clone(), home.join(".cargo").join("bin")];

        assert_eq!(
            resolve_binary_in(&probe, &dirs).as_deref(),
            Some(bin_dir.join(&probe).as_path()),
            "found under the home tier, not reported missing"
        );
        assert!(
            resolve_binary_in("definitely-not-a-real-cli-xyz", &dirs).is_none(),
            "and a CLI that is nowhere is still missing — the tier widens the \
             search, it does not blunt the check"
        );
    }

    #[test]
    fn path_wins_over_the_home_tier() {
        // `env` is on PATH everywhere this builds; a same-named decoy under the
        // home tier must not be what gets reported, or the version check would
        // interrogate the wrong binary.
        let home = std::env::temp_dir().join(format!("drover-home-{}", uuid::Uuid::new_v4()));
        let bin_dir = home.join(".local").join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        std::fs::write(bin_dir.join("env"), b"decoy").unwrap();
        let found = resolve_binary_in("env", std::slice::from_ref(&bin_dir)).unwrap();
        assert_ne!(found, bin_dir.join("env"), "PATH is searched first");
    }

    #[test]
    fn resolved_runtimes_sees_per_agent_and_per_class_overrides() {
        // The plan's warning: a preflight reading only `team.runtime` would
        // miss both the sim's `env` and any per-class loadout override.
        let dir = std::env::temp_dir().join(format!("drover-pf-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(crate::loadout::loadouts_dir(&dir)).unwrap();
        std::fs::write(
            crate::loadout::loadouts_dir(&dir).join("reviewer.yml"),
            "class: reviewer\nruntime:\n  command: gemini\n  args: []\n",
        )
        .unwrap();
        let team = crate::teams::TeamConfig {
            name: "t".to_string(),
            runtime: crate::teams::Runtime {
                command: "claude".to_string(),
                args: vec![],
            },
            agents: vec![
                crate::teams::TeamAgent {
                    id: "a".to_string(),
                    role: "worker".to_string(),
                    runtime: None,
                },
                crate::teams::TeamAgent {
                    id: "b".to_string(),
                    role: "reviewer".to_string(),
                    runtime: None,
                },
                crate::teams::TeamAgent {
                    id: "c".to_string(),
                    role: "coder".to_string(),
                    runtime: Some(crate::teams::Runtime {
                        command: "env".to_string(),
                        args: vec![],
                    }),
                },
            ],
        };
        let got = resolved_runtimes(&dir, &team);
        assert_eq!(got, vec!["claude", "gemini", "env"], "{got:?}");
    }
}

#[cfg(test)]
mod up_verdict_tests {
    use super::*;

    fn tmp_store() -> crate::store::Store {
        let dir = std::env::temp_dir().join(format!("drover-verdict-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        crate::store::Store::open(&dir.join("herd.db")).unwrap()
    }

    fn team_of(ids: &[&str]) -> crate::teams::TeamConfig {
        crate::teams::TeamConfig {
            name: "t".to_string(),
            runtime: crate::teams::Runtime::default(),
            agents: ids
                .iter()
                .map(|id| crate::teams::TeamAgent {
                    id: (*id).to_string(),
                    role: "worker".to_string(),
                    runtime: None,
                })
                .collect(),
        }
    }

    #[test]
    fn a_herd_nobody_joined_is_a_failure() {
        let v = up_verdict(4, 0, 486.2);
        assert!(
            v.failure.is_some(),
            "a zero-join herd is never anything but a failure"
        );
        assert!(v.detail.contains("0 of 4"), "{}", v.detail);
        assert!(
            !v.headline.contains("live"),
            "and it must not claim to be live: {}",
            v.headline
        );
    }

    #[test]
    fn a_partial_herd_stays_exit_zero_and_says_how_partial() {
        // The asymmetry is deliberate (spec §3.3): late joiners are a real
        // supported state, and making a partial herd non-zero would break
        // scripted callers that spawn a working herd.
        let v = up_verdict(4, 2, 6.4);
        assert!(v.failure.is_none(), "{:?}", v.failure);
        assert!(
            v.detail.contains("2 of 4"),
            "the count must be honest about WHICH number it is: {}",
            v.detail
        );
    }

    #[test]
    fn a_full_herd_reads_exactly_as_it_always_did() {
        let v = up_verdict(4, 4, 6.4);
        assert!(v.failure.is_none());
        assert_eq!(v.detail, "4 agents in 6.4s");
    }

    #[test]
    fn a_single_agent_is_singular() {
        assert_eq!(up_verdict(1, 1, 2.0).detail, "1 agent in 2.0s");
    }

    #[test]
    fn an_empty_roster_fails_and_points_at_the_roster_not_the_panes() {
        let v = up_verdict(0, 0, 0.2);
        let remedy = v.failure.expect("spawning nobody is not a success");
        assert!(
            remedy.contains("team"),
            "nothing spawned, so 'check their panes' would send the operator nowhere: {remedy}"
        );
    }

    #[test]
    fn joined_count_reads_the_store_not_the_spawn_loops_flags() {
        // An agent that registers late — after its own join deadline, while a
        // later agent was still spawning — has joined by banner time, and the
        // banner is what claims the herd is live.
        let store = tmp_store();
        let team = team_of(&["a", "b", "c"]);
        store
            .register_agent_unique("a", Some("worker"), None, None)
            .unwrap();
        store
            .register_agent_unique("b", Some("worker"), None, None)
            .unwrap();
        assert_eq!(joined_count(&store, &team), 2);
        store.unregister_agent("b").unwrap();
        assert_eq!(
            joined_count(&store, &team),
            1,
            "an archived agent is not a joined one"
        );
    }
}

/// The hard spend ceiling (`policy.max_runtime_s` / `up --deadline`).
///
/// E2E-01 agreed a 45-minute ceiling and ran ~5 hours. Nothing malfunctioned:
/// the ceiling lived in a person's attention, a blocking question went
/// unanswered overnight, and four agents kept spending against it. These tests
/// pin the two things that make a clock an actual limit — that it fires with
/// nobody watching, and that the herd it stops is left in a state the database
/// agrees with.
#[cfg(test)]
mod deadline_tests {
    use super::*;

    fn tmp_ws() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
        dir
    }

    /// A herd with a supervisor and three crew, and a store on disk (the pane
    /// host stub below opens its own connection to it).
    fn live_herd(ws: &std::path::Path) -> (Store, std::path::PathBuf) {
        let db = ws.join(".drover").join("herd.db");
        let store = Store::open(&db).unwrap();
        ensure_supervisor_registered(&store).unwrap();
        for id in ["orchestrator", "worker-1", "worker-2"] {
            store
                .register_agent_unique(id, Some("worker"), None, None)
                .unwrap();
        }
        (store, db)
    }

    fn active_ids(store: &Store) -> Vec<String> {
        let mut ids: Vec<String> = store
            .list_agents(false)
            .unwrap()
            .into_iter()
            .map(|a| a.id)
            .collect();
        ids.sort();
        ids
    }

    #[test]
    fn an_unarmed_herd_has_no_deadline_and_the_tick_does_nothing_about_it() {
        let ws = tmp_ws();
        let (store, _) = live_herd(ws.path());
        assert_eq!(herd_deadline_at(&store), None);
        let mut herder = Herder::new(ws.path(), None);
        herder.tick(&store);
        assert_eq!(active_ids(&store).len(), 4, "nothing may be stopped");
    }

    #[test]
    fn a_deadline_in_the_future_does_not_fire() {
        let ws = tmp_ws();
        let (store, _) = live_herd(ws.path());
        store
            .set_meta(
                META_DEADLINE_AT,
                &(crate::util::now_ms() + 600_000).to_string(),
            )
            .unwrap();
        let mut herder = Herder::new(ws.path(), None);
        herder.tick(&store);
        assert_eq!(active_ids(&store).len(), 4, "still inside the ceiling");
        assert!(
            herd_deadline_at(&store).is_some(),
            "and the ceiling is still armed"
        );
    }

    /// The whole feature, in one pass: the clock runs out with nobody watching
    /// and the herd is stopped.
    #[test]
    fn a_passed_deadline_stops_the_herd_and_says_so_in_the_chronicle() {
        let ws = tmp_ws();
        let (store, _) = live_herd(ws.path());
        store
            .set_meta(
                META_DEADLINE_AT,
                &(crate::util::now_ms() - 1_000).to_string(),
            )
            .unwrap();

        let mut herder = Herder::new(ws.path(), None);
        let actions = herder.tick(&store);

        assert_eq!(
            active_ids(&store),
            vec![SUPERVISOR_ID.to_string()],
            "every crew member is archived; the supervisor is not crew"
        );
        assert!(
            actions.iter().any(|a| a.contains("HARD STOP")),
            "the herd log must name it: {actions:?}"
        );
        // The event is the durable record — the action line is scrollback.
        let stops: Vec<_> = store
            .recent_events(50)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == "herd_deadline_stop")
            .collect();
        assert_eq!(stops.len(), 1, "exactly one, and it exists: {stops:?}");
        assert_eq!(
            crate::snapshot::event_label(&stops[0].kind),
            ("HARD STOP", "v-red"),
            "and it is not a dim PULSE row"
        );
        assert_eq!(
            herd_deadline_at(&store),
            None,
            "the ceiling is consumed — it belongs to the run it stopped"
        );
    }

    /// Firing once is the point. A ceiling that re-fires every tick would log a
    /// HARD STOP row per tick forever over an already-stopped herd.
    #[test]
    fn it_fires_once_then_leaves_the_stopped_herd_alone() {
        let ws = tmp_ws();
        let (store, _) = live_herd(ws.path());
        store
            .set_meta(
                META_DEADLINE_AT,
                &(crate::util::now_ms() - 1_000).to_string(),
            )
            .unwrap();
        let mut herder = Herder::new(ws.path(), None);
        herder.tick(&store);
        herder.tick(&store);
        herder.tick(&store);
        let stops = store
            .recent_events(200)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == "herd_deadline_stop")
            .count();
        assert_eq!(stops, 1, "one stop, not one per tick");
    }

    /// A ceiling that outlived its run would stop the NEXT herd before it had
    /// spent anything — the failure mode that makes people turn a safety off.
    #[test]
    fn a_ceiling_over_an_already_empty_herd_is_cleared_not_fired() {
        let ws = tmp_ws();
        let db = ws.path().join(".drover").join("herd.db");
        let store = Store::open(&db).unwrap();
        ensure_supervisor_registered(&store).unwrap();
        store
            .set_meta(
                META_DEADLINE_AT,
                &(crate::util::now_ms() - 1_000).to_string(),
            )
            .unwrap();
        let mut herder = Herder::new(ws.path(), None);
        herder.tick(&store);
        assert_eq!(herd_deadline_at(&store), None, "cleared");
        assert!(
            store
                .recent_events(50)
                .unwrap()
                .iter()
                .all(|e| e.kind != "herd_deadline_stop"),
            "there was no herd to stop, so nothing was stopped"
        );
    }

    /// A pane host that answers by opening its OWN connection to the herd DB,
    /// so a test can see what the DATABASE said at the moment pane teardown
    /// ran. It is the only way to observe the order of `stop_herd_from`'s two
    /// halves from outside: archiving leaves no trace on a pane host, and a
    /// stub holding a `&Store` cannot be a `PaneHost` at all (the trait is
    /// `Send`; `Store` is not `Sync`).
    struct DbPeekingHost {
        db: std::path::PathBuf,
        alive: std::sync::Mutex<std::collections::HashSet<String>>,
        /// Active agents at the FIRST pane this host was asked about.
        active_at_first_touch: std::sync::Mutex<Option<usize>>,
    }

    impl DbPeekingHost {
        fn new(db: &std::path::Path, alive: &[&str]) -> Self {
            Self {
                db: db.to_path_buf(),
                alive: std::sync::Mutex::new(alive.iter().map(|p| p.to_string()).collect()),
                active_at_first_touch: std::sync::Mutex::new(None),
            }
        }
        fn peek(&self) {
            let mut slot = self.active_at_first_touch.lock().unwrap();
            if slot.is_none() {
                let store = Store::open(&self.db).unwrap();
                *slot = Some(store.list_agents(false).unwrap().len());
            }
        }
    }

    impl crate::host::PaneHost for DbPeekingHost {
        fn name(&self) -> &'static str {
            "herdr"
        }
        fn spawn_agent(&self, _spec: &crate::host::SpawnSpec) -> Result<String> {
            unimplemented!("a teardown never spawns")
        }
        fn inject(&self, _pane_id: &str, _text: &str) -> Result<()> {
            unimplemented!("a teardown never injects")
        }
        fn is_alive(&self, pane_id: &str) -> Result<bool> {
            self.peek();
            Ok(self.alive.lock().unwrap().contains(pane_id))
        }
        fn close(&self, pane_id: &str) -> Result<()> {
            self.peek();
            self.alive.lock().unwrap().remove(pane_id);
            Ok(())
        }
        fn read_tail(&self, _pane_id: &str, _lines: u32) -> Result<String> {
            Ok(String::new())
        }
        fn is_ready(&self, _pane_id: &str) -> Result<bool> {
            Ok(true)
        }
        fn attach_hint(&self) -> String {
            String::new()
        }
    }

    fn herd_with_panes(ws: &std::path::Path) -> (Store, std::path::PathBuf) {
        let (store, db) = live_herd(ws);
        for (id, pane) in [
            ("orchestrator", "pane-o"),
            ("worker-1", "pane-w1"),
            ("worker-2", "pane-w2"),
        ] {
            store.set_agent_pane(id, pane).unwrap();
        }
        (store, db)
    }

    /// `drover down`, run by an operator from their own shell: panes first,
    /// rows second. The rows are still active when the panes are touched.
    #[test]
    fn an_outside_stop_closes_panes_before_it_archives_rows() {
        let ws = tmp_ws();
        let (store, db) = herd_with_panes(ws.path());
        let host = DbPeekingHost::new(&db, &["pane-o", "pane-w1", "pane-w2"]);

        stop_herd_from(&store, Some(&host), "sess", StopOrigin::Outside).unwrap();

        assert_eq!(
            *host.active_at_first_touch.lock().unwrap(),
            Some(4),
            "supervisor + 3 crew: the rows had not been archived yet"
        );
        assert_eq!(active_ids(&store), vec![SUPERVISOR_ID.to_string()]);
    }

    /// The supervisor stopping the herd it lives in: rows FIRST.
    ///
    /// `up` spawns the dashboard — and the supervisor thread inside it — as a
    /// pane of the session it manages, so this teardown closes the pane the
    /// caller is executing in (on the tmux arm, `kill_session` takes the whole
    /// session including the caller). Whatever had not run when that happens
    /// never runs. If panes went first, the process could die with every agent
    /// row still `active` over dead panes — and `doctor --herd` would then
    /// certify a herd that had already stopped, which is precisely the
    /// condition P8 exists to make impossible.
    #[test]
    fn an_inside_stop_archives_rows_before_it_touches_a_single_pane() {
        let ws = tmp_ws();
        let (store, db) = herd_with_panes(ws.path());
        let host = DbPeekingHost::new(&db, &["pane-o", "pane-w1", "pane-w2"]);

        stop_herd_from(&store, Some(&host), "sess", StopOrigin::Inside).unwrap();

        assert_eq!(
            *host.active_at_first_touch.lock().unwrap(),
            Some(1),
            "only the supervisor was left: the durable record landed FIRST, so a \
             teardown that kills its own caller still leaves a truthful database"
        );
        assert_eq!(active_ids(&store), vec![SUPERVISOR_ID.to_string()]);
    }

    /// Archived rows keep their `pane_id`, and `teardown_panes` scans
    /// `list_agents(true)` — so the panes an interrupted inside-stop leaves
    /// behind are still findable by a later `drover down`. This is what makes
    /// rows-first recoverable and panes-first not.
    #[test]
    fn panes_survive_an_archive_and_a_later_down_still_finds_them() {
        let ws = tmp_ws();
        let (store, db) = herd_with_panes(ws.path());
        // The inside-stop's first half only, as if the process died right after.
        retire_herd(&store).unwrap();

        let host = DbPeekingHost::new(&db, &["pane-o", "pane-w1", "pane-w2"]);
        let report = teardown_panes(&store, Some(&host), "sess").unwrap();
        let mut closed = report.agent_panes.clone();
        closed.sort();
        assert_eq!(
            closed,
            vec!["pane-o", "pane-w1", "pane-w2"],
            "every pane of an archived herd is still reachable"
        );
    }

    #[test]
    fn any_stop_clears_the_ceiling_so_it_cannot_outlive_its_run() {
        for origin in [StopOrigin::Outside, StopOrigin::Inside] {
            let ws = tmp_ws();
            let (store, _) = live_herd(ws.path());
            store
                .set_meta(
                    META_DEADLINE_AT,
                    &(crate::util::now_ms() + 600_000).to_string(),
                )
                .unwrap();
            stop_herd_from(&store, None, "sess", origin).unwrap();
            assert_eq!(herd_deadline_at(&store), None, "{origin:?}");
        }
    }
}

/// Two supervisors, one ceiling.
#[cfg(test)]
mod deadline_race_tests {
    use super::*;

    fn tmp_ws() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
        dir
    }

    /// `drover herd` (headless) and the herder thread inside `drover dash` both
    /// tick the same database, from separate processes with separate
    /// connections. Without the claim both read the same deadline, both log a
    /// terminal `herd_deadline_stop`, and both run a teardown — the second over
    /// a roster the first had already archived.
    ///
    /// ⚠ This has to run them CONCURRENTLY. A sequential version passes with
    /// the claim deleted, because the first tick's `stop_herd_from` removes the
    /// key and the second then returns at `herd_deadline_at(store)?` — the race
    /// window only exists when both read before either writes. Two threads,
    /// each with its own `Store`, released together by a barrier.
    #[test]
    fn only_one_of_two_concurrent_supervisors_fires_the_ceiling() {
        let ws = tmp_ws();
        let db = ws.path().join(".drover").join("herd.db");
        {
            let store = Store::open(&db).unwrap();
            ensure_supervisor_registered(&store).unwrap();
            for id in ["orchestrator", "worker-1", "worker-2"] {
                store
                    .register_agent_unique(id, Some("worker"), None, None)
                    .unwrap();
            }
            store
                .set_meta(
                    META_DEADLINE_AT,
                    &(crate::util::now_ms() - 1_000).to_string(),
                )
                .unwrap();
        }

        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let handles: Vec<_> = (0..2)
            .map(|_| {
                let ws_path = ws.path().to_path_buf();
                let db = db.clone();
                let barrier = std::sync::Arc::clone(&barrier);
                std::thread::spawn(move || {
                    let store = Store::open(&db).unwrap();
                    let mut herder = Herder::new(&ws_path, None);
                    barrier.wait();
                    herder.tick(&store).iter().any(|l| l.contains("HARD STOP"))
                })
            })
            .collect();
        let fired: Vec<bool> = handles.into_iter().map(|h| h.join().unwrap()).collect();

        assert_eq!(
            fired.iter().filter(|f| **f).count(),
            1,
            "exactly one supervisor may fire the ceiling, got {fired:?}"
        );
        let store = Store::open(&db).unwrap();
        let stops = store
            .recent_events(200)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == "herd_deadline_stop")
            .count();
        assert_eq!(stops, 1, "one terminal event, not one per supervisor");
    }

    /// The claim is a compare-and-delete: a ceiling re-armed by a fresh `up`
    /// between the read and the claim must not be consumed by the stale tick.
    #[test]
    fn a_ceiling_rearmed_under_the_tick_is_not_consumed() {
        let ws = tmp_ws();
        let store = Store::open(&ws.path().join(".drover").join("herd.db")).unwrap();
        let stale = (crate::util::now_ms() - 1_000).to_string();
        let fresh = (crate::util::now_ms() + 600_000).to_string();
        store.set_meta(META_DEADLINE_AT, &fresh).unwrap();
        assert!(
            !store.claim_meta(META_DEADLINE_AT, &stale).unwrap(),
            "claiming a value that is no longer there must fail"
        );
        assert_eq!(
            store.get_meta(META_DEADLINE_AT).unwrap().as_deref(),
            Some(fresh.as_str()),
            "and must leave the new ceiling intact"
        );
    }
}
