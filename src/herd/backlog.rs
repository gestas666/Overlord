//! The backlog *pass*: the settle-then-start sequence and its decision
//! functions, split out of `herd.rs` (P4a review — the split the merge
//! unblocked). This is `herd`'s use of the backlog, distinct from the top-level
//! [`crate::backlog`] data model it drives. `use super::*` pulls in the parent's
//! goal/brief seam (`set_goal_and_brief`, `publish_goal`), the `META_*` keys and
//! `SUPERVISOR_ID` unchanged, so the moved bodies are byte-for-byte the originals.
use super::*;

/// What one `advance_backlog` pass actually did — rendered as an action line
/// by the tick and as operator output by `drover backlog next`.
#[derive(Debug, Clone, PartialEq)]
pub enum AdvanceOutcome {
    /// Nothing to do: no active item and nothing startable, or the active
    /// item is still running.
    Idle,
    /// The active item's `started_goal_at` no longer matches the live
    /// `meta["goal_set_at"]` — the goal was retargeted by hand, so the item is
    /// neither settled nor advanced past (D5a). Escape is `backlog release`.
    StampMismatch { id: String },
    /// The active item was recorded done; nothing pending was startable.
    Settled { settled: String },
    /// A pending item was started (no item was active before).
    Started { id: String, title: String },
    /// The full loop: settled one item and started the next.
    SettledAndStarted {
        settled: String,
        id: String,
        title: String,
    },
}

/// Re-establish the D5a link for an item left `active` with no
/// `started_goal_at`, and say so in the chronicle.
///
/// Starting an item is two commits to `backlog.yml` — mark `active`, then stamp
/// `started_goal_at` — and one commit is not available: the stamp IS
/// `meta["goal_set_at"]`, which does not exist until `set_goal` mints it,
/// several operations after the item has to be `active` on disk so a crash
/// cannot lose the status. Any interruption in that window (Ctrl-C, `up
/// --fresh`, a SQLITE_BUSY past the 5s timeout, ENOSPC, a displaced guard)
/// leaves an unstamped `active` item.
///
/// That state used to be terminal. Both ownership tests are
/// `(Some(a), Some(b)) if a == b`, so `None` was permanently a `StampMismatch`
/// in the settle step and permanently `None` in `resume_goal` — the item could
/// never be settled and `drover up` would not resume it either. So the decision
/// (finding 1) is: the no-stamp state is SELF-HEALING, here, in one place both
/// paths pass through.
///
/// The heal is conditional on proof, not optimism, and there are two proofs,
/// because the window has two halves that need different evidence:
///
/// - AFTER the goal write, `meta["goal"]` is exactly the item's title. Adopt
///   the live `goal_set_at`; the mission the interruption cut in half is
///   already running and only the link is missing. Nothing to re-brief. The
///   title alone is not the whole proof: it is not unique to the item that
///   wrote it (two items may share a title), and `goal_set_at` may not have
///   landed at all, so this half also requires `goal_done_at` unset and a
///   stamp to exist. Failing either, it FALLS THROUGH to the second proof
///   rather than deciding on a match it cannot trust.
/// - BEFORE the goal write — the earlier and longer half, from the first save
///   through `ensure_supervisor_registered` and the `goal_done_at`/
///   `goal_summary` deletes — there is no goal to adopt, and the previous
///   mission's goal is typically still standing. The proof is
///   [`META_STARTING_ITEM`], written under the lock before the first save. The
///   heal RE-DRIVES the start: publish the goal, brief (from the tick; `up`
///   briefs the resume itself), stamp the result. Nothing is lost by
///   re-briefing, because an unstamped item was never linked to any goal.
///
/// (Phase C residual 2: only the first half existed, and the doc claimed the
/// whole window. Interruptions in the earlier half left the item stuck —
/// permanently `StampMismatch` when the previous mission was stamped done,
/// and permanently, SILENTLY `Idle` when the re-drive's own deletes had
/// already erased that flag.)
///
/// Neither proof licenses touching a hand edit. An unstamped `active` item
/// beside a foreign goal and with no start record naming it is an operator's
/// doing: adopting the goal would settle the item on a stranger's summary and
/// re-driving would overwrite the operator's objective, so it stays on the
/// mismatch branch, whose escape is `drover backlog release`. That also covers
/// the post-`drover clean` case, where the start record went with the DB.
///
/// Returns the `(id, title)` of an item it RE-DROVE, so the caller can report
/// it as the start it is rather than as a silent `Idle`.
fn heal_interrupted_start(
    store: &Store,
    workspace: &Path,
    guard: &crate::backlog::BacklogGuard,
    backlog: &mut crate::backlog::Backlog,
    brief: bool,
) -> Result<Option<(String, String)>> {
    let Some(item) = backlog
        .active()
        .filter(|i| i.started_goal_at.is_none())
        .cloned()
    else {
        return Ok(None);
    };

    // --- the later half: the goal write landed, only the stamp is missing ---
    //
    // Both extra conditions FALL THROUGH to the earlier half rather than
    // returning. Each of them describes a state a genuine post-goal-write
    // interruption cannot be in, so reaching one means the title match is not
    // proof of anything — and the earlier half holds the evidence that says
    // whose state this actually is.
    //
    // `goal_done_at` must be unset because the title match is not unique to
    // the item that wrote it: the goal IS the item title, and two items may
    // share one (`check_writable` rejects duplicate ids, not duplicate
    // titles). A previous same-titled item that ran and settled leaves `goal`
    // still equal to this item's title beside ITS `goal_done_at` and
    // `goal_summary`, so adopting the stamp settles an item that never ran on
    // a stranger's summary and drops its body — the one thing this function's
    // doc says it refuses to do. A real interruption here never has the flag:
    // `publish_goal` deletes `goal_done_at` in the operation immediately
    // before `set_goal`.
    //
    // `goal_set_at` must be present because [`Store::set_goal`] is two
    // autocommits, `goal` then `goal_set_at`, and on the first mission of a
    // fresh workspace an interruption between them leaves a matching title
    // with no stamp anywhere to adopt. Returning on that stranded the item
    // permanently and silently — `Idle` on every tick, `resume_goal`
    // declining, `META_STARTING_ITEM` unread.
    if store.goal()?.as_deref() == Some(item.title.as_str())
        && store.meta_timestamp("goal_done_at")?.is_none()
    {
        if let Some(stamp) = store.meta_timestamp("goal_set_at")? {
            backlog.stamp_active(stamp);
            crate::backlog::save(guard, backlog)?;
            let _ = store.log_event("backlog_item_restamped", None, None, Some(&item.id));
            // The interrupted start never reached its own `set_meta` pair, so
            // the prod's per-item cache is missing too — rebuild it with the
            // stamp.
            let _ = store.set_meta(META_ACTIVE_ITEM, &item.id);
            let _ = store.set_meta(META_ACTIVE_ITEM_SINCE, &stamp.to_string());
            let _ = store.delete_meta(META_STARTING_ITEM);
            return Ok(None);
        }
    }

    // --- the earlier half: this drover marked it active and got no further ---
    if store.get_meta(META_STARTING_ITEM)?.as_deref() != Some(item.id.as_str()) {
        return Ok(None);
    }
    // Same normalization as the start path: a hand-edited `mode` that
    // `set_goal_mode` would reject must not strand the item a second time.
    let mode = if item.mode == "create" {
        "create"
    } else {
        "plan"
    };
    if brief {
        let briefed = set_goal_and_brief(
            store,
            workspace,
            &item.title,
            mode,
            Some(&item.body),
            Some(&item.id),
        )?;
        if !briefed {
            let _ = store.log_event("backlog_brief_undelivered", None, None, Some(&item.id));
        }
    } else {
        publish_goal(store, &item.title, mode, Some(&item.id))?;
    }
    let stamp = store.meta_timestamp("goal_set_at")?.unwrap_or_else(now_ms);
    backlog.stamp_active(stamp);
    crate::backlog::save(guard, backlog)?;
    let _ = store.log_event("backlog_item_restamped", None, None, Some(&item.id));
    let _ = store.set_meta(META_ACTIVE_ITEM, &item.id);
    let _ = store.set_meta(META_ACTIVE_ITEM_SINCE, &stamp.to_string());
    // `publish_goal` already retired it via `rearm_settle_prod`; belt and
    // braces, because leaving it behind would license a second re-drive.
    let _ = store.delete_meta(META_STARTING_ITEM);
    Ok(Some((item.id, item.title)))
}

/// The ONE settle-then-start sequence, shared by the herder tick (gated on
/// `effective_mode == "auto"`) and by `drover backlog next` (unconditional).
///
/// The backlog guard is held across the WHOLE sequence — load → settle →
/// mark-active → save → brief → stamp → save (D9/BACK-N05). `drover up` spawns
/// a dash pane beside the herd loop, so two `Herder`s ticking concurrently is
/// the normal configuration; a save-only lock would let both brief the same
/// item. Two saves, not one: `started_goal_at` can only be stamped after the
/// brief returns, and a crash between them must not lose the `active` status.
/// The status survives that crash and so does the ownership link it needs to be
/// useful: [`heal_interrupted_start`] runs first on every pass and re-establishes
/// it across the WHOLE window, adopting the live goal for an interruption after
/// `set_goal` and re-driving the start for one before it, on the evidence of the
/// [`META_STARTING_ITEM`] record written just below. Before that the window left
/// an item nothing could settle and `drover up` would not resume; before the
/// re-drive its earlier and longer half still did.
///
/// The one interruption THIS function does not heal is one whose start record
/// went with the store — `drover clean`, a deleted `herd.db`. To the pass that
/// item is indistinguishable from a hand edit, so neither half of the heal
/// touches it; and because a clean takes the goal too, the pass then returns
/// `Idle` with no action line and no event rather than a mismatch advisory (a
/// mismatch needs `goal_done_at`, which the clean also dropped).
///
/// It is not stuck, though, and the silence is the only real cost: `drover up`
/// heals it, because [`resume_goal`] resumes an active item whenever no goal is
/// set and [`apply_resume`] re-publishes the goal and re-stamps the item. For
/// an operator who would rather requeue it than resume it, `drover backlog
/// release <id>` returns it to `pending` with its stamp cleared so the next
/// pass starts it afresh.
///
/// Every step between the two saves is a local SQLite write — `set_goal_and_brief`
/// spawns no process and makes no network call — so the critical section stays
/// milliseconds long, far inside [`crate::backlog::LOCK_STALE_MS`]. That is the
/// precondition [`crate::backlog::lock`] documents: a pass that finishes inside
/// the stale window cannot be displaced, which is what makes `save`'s ownership
/// revalidation a backstop rather than a live failure mode.
///
/// Never panics. Returns `Err` only on unrecoverable IO (lock contention,
/// malformed YAML, an unwritable directory) — the caller degrades it to an
/// action line (BACK-N04).
pub fn advance_backlog(workspace: &Path, store: &Store) -> Result<AdvanceOutcome> {
    let guard = crate::backlog::lock(workspace)?;
    // Spec §9: a stale lock is broken AND reported. This is the report — a
    // chronicle event an operator sees in `drover tail`, the TUI chronicle and
    // the GUI feed. Best-effort (BACK-N04): it must never fail the pass.
    // No tick action line is emitted for this, and that is a settled decision,
    // not an oversight: `advance_backlog` returns `AdvanceOutcome` and renders
    // no strings at all, and plumbing the flag out to `Herder::backlog_pass`
    // would change a return-type contract that Task 11, Task 12 and the
    // provenance appendix all pin. The chronicle event is the report.
    if guard.broke_stale() {
        let _ = store.log_event("backlog_lock_broken", None, None, None);
    }
    let mut backlog = crate::backlog::load(&guard)?;
    // A re-drive IS a start — the one the interruption cut in half — so report
    // it as one and return. Falling through would take the settle step's
    // "goal_done_at is none → Idle" exit and tell the operator nothing happened
    // on the pass that restarted their item.
    if let Some((id, title)) = heal_interrupted_start(store, workspace, &guard, &mut backlog, true)?
    {
        return Ok(AdvanceOutcome::Started { id, title });
    }

    // --- settle ---
    let active = backlog.active().map(|i| (i.id.clone(), i.started_goal_at));
    let mut settled: Option<String> = None;
    if let Some((id, stamp)) = active {
        // Unfinished work first. An item whose goal is not stamped done is
        // still running whether or not the stamps match, and reporting the
        // mismatch here would re-emit its action line on EVERY tick (5-15s)
        // from the moment a `drover plan` is typed mid-item until the
        // operator runs `backlog release`.
        if store.meta_timestamp("goal_done_at")?.is_none() {
            return Ok(AdvanceOutcome::Idle);
        }
        let live = store.meta_timestamp("goal_set_at")?;
        // An item with no stamp cannot prove it owns the live goal either —
        // treat it exactly like a mismatch rather than settling on someone
        // else's summary.
        let owns_the_goal = matches!((stamp, live), (Some(a), Some(b)) if a == b);
        if !owns_the_goal {
            return Ok(AdvanceOutcome::StampMismatch { id });
        }
        let summary = store.get_meta("goal_summary")?;
        // NOT logged here. `settle_active` mutates the in-memory model only,
        // and nothing retracts a chronicle event: a save that keeps failing
        // would republish "item done" on every 5-15s tick while `backlog.yml`
        // still showed the item active. Every `backlog_item_done` below is
        // emitted after the save that makes it true, which is what the start
        // path already does with `backlog_item_start`.
        settled = backlog.settle_active(summary.as_deref(), now_ms());
    }

    // --- start ---
    // A goal that is set AND already stamped done does not block a start:
    // that is a finished hand-set objective, and taking the next item is the
    // intended behaviour. A live, unfinished goal does block it (D5/BACK-N03).
    let goal_live_unfinished =
        store.goal()?.is_some() && store.meta_timestamp("goal_done_at")?.is_none();
    let next = if goal_live_unfinished {
        None
    } else {
        backlog.start_next_pending()
    };
    let Some(next) = next else {
        return match settled {
            Some(done_id) => {
                crate::backlog::save(&guard, &backlog)?;
                let _ = store.log_event("backlog_item_done", None, None, Some(&done_id));
                // Nothing is active any more: drop the tick's per-item cache so
                // the settle prod falls back to today's global semantics.
                let _ = store.delete_meta(META_ACTIVE_ITEM);
                let _ = store.delete_meta(META_ACTIVE_ITEM_SINCE);
                Ok(AdvanceOutcome::Settled { settled: done_id })
            }
            None => Ok(AdvanceOutcome::Idle),
        };
    };

    // Record the start INTENT before the save that acts on it. This is the
    // only evidence that survives an interruption in the stretch between the
    // first save and `set_goal` — see [`META_STARTING_ITEM`] and
    // [`heal_interrupted_start`]'s earlier half. Written before the save, not
    // after, because the state it explains is created BY the save. Best-effort
    // like every other meta write here: losing it costs the automatic heal,
    // not the pass.
    let _ = store.set_meta(META_STARTING_ITEM, &next.id);

    // First save: the item is `active` on disk before anything can fail — and
    // it carries the settle above, so that is what makes the settle true too.
    crate::backlog::save(&guard, &backlog)?;
    if let Some(done_id) = settled.as_deref() {
        let _ = store.log_event("backlog_item_done", None, None, Some(done_id));
    }
    let _ = store.log_event("backlog_item_start", None, None, Some(&next.id));
    // Re-arm the settle prod for the item that is starting (BACK-F17): the
    // latch holds the id of the last item PRODDED, so deleting it is what
    // "overwritten whenever the pass marks a new item active" has to mean —
    // writing the new id would latch a prod that has not happened yet.
    let _ = store.delete_meta(META_SETTLE_PRODDED_FOR);

    // A hand-edited file could carry any string; `set_goal_mode` accepts only
    // plan/create/prompt (store.rs:303) and an error here would strand the item
    // active with no stamp, so normalize to the two modes an item can have.
    let mode = if next.mode == "create" {
        "create"
    } else {
        "plan"
    };
    let briefed = set_goal_and_brief(
        store,
        workspace,
        &next.title,
        mode,
        Some(&next.body),
        Some(&next.id),
    )?;
    if !briefed {
        let _ = store.log_event("backlog_brief_undelivered", None, None, Some(&next.id));
    }

    // Second save: record the D5a link only after `set_goal` has minted it.
    let stamp = store.meta_timestamp("goal_set_at")?.unwrap_or_else(now_ms);
    backlog.stamp_active(stamp);
    crate::backlog::save(&guard, &backlog)?;

    // Publish the active item so tick step 3 can scope the settle test per
    // item WITHOUT locking the backlog every tick (A5). Written last, inside
    // the guard, so no reader can observe an id without its stamp.
    let _ = store.set_meta(META_ACTIVE_ITEM, &next.id);
    let _ = store.set_meta(META_ACTIVE_ITEM_SINCE, &stamp.to_string());

    Ok(match settled {
        Some(done_id) => AdvanceOutcome::SettledAndStarted {
            settled: done_id,
            id: next.id,
            title: next.title,
        },
        None => AdvanceOutcome::Started {
            id: next.id,
            title: next.title,
        },
    })
}

/// The `drover up` resume DECISION (BACK-F11), extracted so it is unit
/// testable — `up` itself resolves a real pane host, spawns real agent CLIs
/// and sleeps in `wait_ready`, so no test can call it.
///
/// Returns the active item's `(id, title, mode, body)`. `None` when the
/// operator passed an explicit `--goal` (which always wins), when no item is
/// active, when a goal is set that the active item does not own, or when the
/// live goal is already stamped `goal_done_at`. A `pending` item is never
/// started here — resuming is not advancing.
///
/// Two interruptions reach this function, and both must resume. `drover clean`
/// wipes `herd.db`, so no goal is set at all. The far commoner one — panes or
/// the supervisor killed with `herd.db` intact — leaves the goal set and the
/// item `active`; declining there would spawn an orchestrator that never hears
/// which item it is driving. The D5a ownership link tells the two apart from a
/// hand-typed goal: `started_goal_at == meta["goal_set_at"]` means the backlog
/// set this goal, and only then is a live goal resumable. That is BROADER than
/// BACK-F11's original "and the store has no goal set", and deliberately so —
/// the spec was amended to match, because the narrow reading makes the commonest
/// interruption unresumable.
///
/// `goal_done_at` is the boundary of that broadening (finding 7). `drover goal
/// done` leaves `goal` and `goal_set_at` untouched, so ownership alone still
/// reads "resume" for a mission the orchestrator has already closed out and no
/// tick has settled yet — and `up` would brief the fresh orchestrator with the
/// FINISHED item's title, id and full plan body, seconds before the first tick
/// settles it and briefs the next one. A goal stamped done is not an interrupted
/// mission; the ordinary settle-then-start path takes it on the first tick.
pub fn resume_goal(
    store: &Store,
    backlog: &crate::backlog::Backlog,
    opts_goal: Option<&str>,
) -> Option<(String, String, String, String)> {
    if opts_goal.is_some() {
        return None;
    }
    let item = backlog.active()?;
    if store.goal().ok().flatten().is_some() {
        if store
            .meta_timestamp("goal_done_at")
            .ok()
            .flatten()
            .is_some()
        {
            return None;
        }
        let live = store.meta_timestamp("goal_set_at").ok().flatten();
        // An unstamped item cannot prove it owns the live goal either — treat
        // it exactly as `advance_backlog`'s settle step does. (An unstamped item
        // whose title IS the live goal was already healed by
        // `heal_interrupted_start` before this decision runs.)
        if !matches!((item.started_goal_at, live), (Some(a), Some(b)) if a == b) {
            return None;
        }
    }
    Some((
        item.id.clone(),
        item.title.clone(),
        item.mode.clone(),
        item.body.clone(),
    ))
}

/// Apply the resume under the backlog lock and hand `up` the `(id, body)` its
/// stage-6 brief needs — no second brief and no new brief path (BACK-F11).
///
/// The re-stamp is the load-bearing part: `set_goal` mints a fresh
/// `goal_set_at` on every write, and after `drover clean` the old DB is gone
/// entirely, so without overwriting `started_goal_at` here the item's stamp
/// could never match again and the settle step would take the mismatch branch
/// forever. Every failure degrades to `None` — a resume must never abort `up`.
///
/// A goal the item already owns (the "panes killed, `herd.db` intact" case) is
/// re-briefed WITHOUT re-writing it: the mission is still the same one, and a
/// fresh `set_goal` would mint a new `goal_set_at`, forcing a re-stamp and
/// narrowing the settle window to tasks created after the restart for no gain.
pub(crate) fn apply_resume(
    store: &Store,
    workspace: &Path,
    opts_goal: Option<&str>,
) -> Option<(String, String)> {
    let guard = crate::backlog::lock(workspace).ok()?;
    let mut backlog = crate::backlog::load(&guard).ok()?;
    // An interrupted start left the item `active` with no stamp, and
    // `resume_goal`'s ownership test would decline it exactly as the settle
    // step's does. Heal it here too, before the decision, so `drover up` picks
    // up the mission the interruption cut in half instead of leaving the item
    // stuck for the tick to repair 5-15s later with no item brief in between.
    // `brief: false` — `up` briefs the resumed item itself at stage 6 from the
    // `(id, body)` this function returns, and this function's contract is "no
    // second brief and no new brief path".
    heal_interrupted_start(store, workspace, &guard, &mut backlog, false).ok()?;
    let (id, title, mode, body) = resume_goal(store, &backlog, opts_goal)?;
    if store.goal().ok().flatten().is_some() {
        // `resume_goal` already proved the item owns this goal, so the D5a link
        // and the prod's cache are both intact. Nothing to write; just brief.
        let _ = store.log_event("backlog_item_resume", None, None, Some(&id));
        return Some((id, body));
    }

    // Everything below WRITES. `set_goal` mints a fresh `goal_set_at` the item
    // is not yet stamped with, so a failure between here and `save` leaves the
    // item permanently on the mismatch branch — the exact state the re-stamp
    // exists to prevent. Degrade to `None` as ever, but never silently
    // (BACK-N04): the operator's escape is `drover backlog release`.
    // The order below is the INVERSE of the one [`publish_goal`] documents as
    // load-bearing — goal first, `goal_done_at`/`goal_summary` cleared after —
    // and that is safe HERE for two reasons that do not generalise. The
    // backlog guard is held across the whole closure, so no concurrent
    // `advance_backlog` can be inside its settle-then-start sequence sampling
    // `goal()` and `goal_done_at` as two reads. And this arm only runs when
    // `store.goal()` is `None`, so there is no previous mission's
    // `goal_done_at` standing beside the new goal to be misread as "live and
    // finished" in the first place — the hazard the rule exists for. Anything
    // that weakens either condition must move the two deletes above the
    // `set_goal`, or route the write through `publish_goal`.
    let mut write = || -> Result<i64> {
        store.set_goal(SUPERVISOR_ID, &title)?;
        // Same normalization as `advance_backlog`: `set_goal_mode` bails on
        // anything outside plan|create|prompt, and a hand-edited file could
        // carry any string — erroring here would leave the item active and
        // unstamped.
        let mode = if mode == "create" { "create" } else { "plan" };
        store.set_goal_mode(mode)?;
        store.delete_meta("goal_done_at")?;
        store.delete_meta("goal_summary")?;
        let stamp = store.meta_timestamp("goal_set_at")?.unwrap_or_else(now_ms);
        backlog.stamp_active(stamp);
        crate::backlog::save(&guard, &backlog)?;
        Ok(stamp)
    };
    let stamp = match write() {
        Ok(stamp) => stamp,
        Err(e) => {
            let detail = format!("{id}: {e}");
            let _ = store.log_event("backlog_resume_failed", None, None, Some(&detail));
            eprintln!(
                "    · warning: could not resume backlog item {id} ({e}) — it may be stuck on the stamp-mismatch branch; `drover backlog release {id}` clears it"
            );
            return None;
        }
    };
    // Rebuild the settle prod's cache and re-arm it for the resumed item.
    let _ = store.set_meta(META_ACTIVE_ITEM, &id);
    let _ = store.set_meta(META_ACTIVE_ITEM_SINCE, &stamp.to_string());
    let _ = store.delete_meta(META_SETTLE_PRODDED_FOR);
    let _ = store.log_event("backlog_item_resume", None, None, Some(&id));
    Some((id, body))
}

#[cfg(test)]
mod backlog_advance_tests {
    use super::*;
    use crate::backlog::{Item, Status};
    use crate::util::now_ms;
    use std::path::Path;

    /// A bare workspace: `backlog::lock` creates `.drover/locks` itself (A2),
    /// so no `drover init` is needed.
    fn ws() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
        dir
    }

    fn item(id: &str, title: &str, body: &str, status: Status) -> Item {
        Item {
            id: id.to_string(),
            title: title.to_string(),
            body: body.to_string(),
            mode: "plan".to_string(),
            status,
            created_by: SUPERVISOR_ID.to_string(),
            created_at: now_ms(),
            started_goal_at: None,
            completed_at: None,
            result: None,
        }
    }

    fn seed(dir: &Path, items: Vec<Item>) {
        let guard = crate::backlog::lock(dir).unwrap();
        let mut backlog = crate::backlog::load(&guard).unwrap();
        for it in items {
            backlog.push(it);
        }
        crate::backlog::save(&guard, &backlog).unwrap();
    }

    fn read(dir: &Path) -> crate::backlog::Backlog {
        let guard = crate::backlog::lock(dir).unwrap();
        crate::backlog::load(&guard).unwrap()
    }

    fn event_details(store: &Store, kind: &str) -> Vec<String> {
        store
            .recent_events(200)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == kind)
            .map(|e| e.detail.unwrap_or_default())
            .collect()
    }

    /// T-07 / D2a: the finished item is recorded with the orchestrator's own
    /// summary, and the next item's TITLE becomes the goal — never its body.
    /// The pass also publishes the new active item to meta, which is what lets
    /// the settle prod scope itself per item without re-locking (A5).
    #[test]
    fn advance_settles_the_active_item_then_starts_the_next() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        store
            .register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();

        store.set_goal(SUPERVISOR_ID, "first title").unwrap();
        let mut first = item("b-000001", "first title", "first body", Status::Active);
        first.started_goal_at = store.meta_timestamp("goal_set_at").unwrap();
        seed(
            dir.path(),
            vec![
                first,
                item("b-000002", "second title", "second body", Status::Pending),
            ],
        );
        store
            .set_meta("goal_done_at", &now_ms().to_string())
            .unwrap();
        store.set_meta("goal_summary", "shipped it").unwrap();
        // Seed the latch for the item that is FINISHING, or the re-arm
        // assertion below holds against an implementation that deletes nothing.
        store.set_meta(META_SETTLE_PRODDED_FOR, "b-000001").unwrap();

        let outcome = advance_backlog(dir.path(), &store).unwrap();
        assert_eq!(
            outcome,
            AdvanceOutcome::SettledAndStarted {
                settled: "b-000001".to_string(),
                id: "b-000002".to_string(),
                title: "second title".to_string(),
            }
        );

        let backlog = read(dir.path());
        let done = backlog.find("b-000001").unwrap();
        assert_eq!(done.status, Status::Done);
        assert_eq!(done.result.as_deref(), Some("shipped it"));
        assert!(done.completed_at.is_some());

        let active = backlog.active().unwrap();
        assert_eq!(active.id, "b-000002");
        assert_eq!(
            active.started_goal_at,
            store.meta_timestamp("goal_set_at").unwrap(),
            "the D5a link must be stamped before the lock is released"
        );

        assert_eq!(store.goal().unwrap(), Some("second title".to_string()));
        assert_eq!(store.goal_mode().unwrap(), "plan");
        assert!(store.meta_timestamp("goal_done_at").unwrap().is_none());

        // The lock-free cache the settle prod reads on every tick.
        assert_eq!(
            store.get_meta(META_ACTIVE_ITEM).unwrap().as_deref(),
            Some("b-000002")
        );
        assert_eq!(
            store.meta_timestamp(META_ACTIVE_ITEM_SINCE).unwrap(),
            store.meta_timestamp("goal_set_at").unwrap()
        );
        assert!(
            store.get_meta(META_SETTLE_PRODDED_FOR).unwrap().is_none(),
            "starting an item must re-arm the settle prod (BACK-F17)"
        );

        assert_eq!(event_details(&store, "backlog_item_done"), vec!["b-000001"]);
        assert_eq!(
            event_details(&store, "backlog_item_start"),
            vec!["b-000002"]
        );

        let briefed = store.all_messages(Some("orchestrator")).unwrap();
        assert!(
            briefed.iter().any(|m| m.content.contains("second body")),
            "the body must be briefed as the plan block: {briefed:?}"
        );
    }

    /// Finding 8 / BACK-F17: `set_goal_and_brief` calls `rearm_settle_prod`,
    /// which DELETES `META_ACTIVE_ITEM`/`_SINCE` — correct for a goal with no
    /// item, wrong for four operations while the backlog pass is mid-start.
    /// `brief_orchestrator` runs inside that window, and so does every
    /// concurrent `Herder`'s tick step 3 (the dash pane ticks in its own
    /// process), which falls back to GLOBAL task counts with the keys absent
    /// and fires the premature settle prod per-item scoping exists to prevent.
    ///
    /// The helper itself must restore them, in the same breath as the re-arm —
    /// not the caller several operations later.
    #[test]
    fn set_goal_and_brief_restores_the_item_cache_it_re_armed() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        store
            .register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        // A previous item's cache, so the re-arm's deletes can actually fail.
        store.set_meta(META_ACTIVE_ITEM, "b-000000").unwrap();
        store.set_meta(META_ACTIVE_ITEM_SINCE, "1").unwrap();
        store.set_meta(META_SETTLE_PRODDED_FOR, "b-000000").unwrap();

        set_goal_and_brief(
            &store,
            dir.path(),
            "the item title",
            "plan",
            Some("the body"),
            Some("b-000042"),
        )
        .unwrap();

        assert_eq!(
            store.get_meta(META_ACTIVE_ITEM).unwrap().as_deref(),
            Some("b-000042"),
            "an item-carrying goal write must republish the prod's cache itself"
        );
        assert_eq!(
            store.meta_timestamp(META_ACTIVE_ITEM_SINCE).unwrap(),
            store.meta_timestamp("goal_set_at").unwrap(),
            "the window must be scoped to THIS item's goal"
        );
        assert!(
            store.get_meta(META_SETTLE_PRODDED_FOR).unwrap().is_none(),
            "the latch still re-arms for the new item"
        );

        // A goal with NO item still reverts to pre-P4a semantics (BACK-N02).
        set_goal_and_brief(&store, dir.path(), "hand typed", "create", None, None).unwrap();
        assert!(store.get_meta(META_ACTIVE_ITEM).unwrap().is_none());
        assert!(store.get_meta(META_ACTIVE_ITEM_SINCE).unwrap().is_none());
    }

    /// Finding 5: `backlog_item_done` used to be logged the instant
    /// `settle_active` mutated the IN-MEMORY model, before the `save` that makes
    /// it true — and nothing retracts a chronicle event. A save that keeps
    /// failing (an unwritable `.drover/`, a displaced guard, ENOSPC) therefore
    /// republished "item done" on every 5-15s tick while `backlog.yml` still
    /// showed the item `active`. The start path already got this right: its
    /// `backlog_item_start` fires after the first save.
    #[test]
    fn a_failed_save_does_not_publish_the_item_as_done() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        store.set_goal(SUPERVISOR_ID, "only title").unwrap();
        let mut only = item("b-000001", "only title", "only body", Status::Active);
        only.started_goal_at = store.meta_timestamp("goal_set_at").unwrap();
        seed(dir.path(), vec![only]);
        store
            .set_meta("goal_done_at", &now_ms().to_string())
            .unwrap();
        store.set_meta("goal_summary", "wrapped up").unwrap();

        // `save` writes a temp file into `.drover/` and renames it. Make that
        // directory unwritable while leaving `.drover/locks/` (already created
        // by `seed`) alone, so the lock is still takeable and only the save
        // fails — the shape of every real "the write did not land" failure.
        let drover_dir = dir.path().join(".drover");
        let original = std::fs::metadata(&drover_dir).unwrap().permissions();
        let mut locked = original.clone();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            locked.set_mode(0o555);
        }
        std::fs::set_permissions(&drover_dir, locked).unwrap();

        let outcome = advance_backlog(dir.path(), &store);
        std::fs::set_permissions(&drover_dir, original).unwrap();

        assert!(outcome.is_err(), "the save must fail: {outcome:?}");
        assert!(
            event_details(&store, "backlog_item_done").is_empty(),
            "an item is not done until the save that says so has landed"
        );
        assert_eq!(
            read(dir.path()).active().unwrap().id,
            "b-000001",
            "and the file still shows it active"
        );
    }

    /// Finding 1: marking an item `active` and stamping `started_goal_at` are
    /// two separate commits with a goal write, a brief and several SQLite
    /// writes between them, so an interruption in that window leaves an item
    /// `active` with no stamp. That state used to be terminal: the ownership
    /// test is `(Some(a), Some(b)) if a == b`, so a `None` stamp was
    /// permanently a `StampMismatch`, and `resume_goal` applied the same test,
    /// so `drover up` declined it too. Only a hand edit could recover it.
    ///
    /// The decision is: SELF-HEALING, not one commit — the stamp cannot exist
    /// before `set_goal` mints it, so one commit is not available. The pass
    /// re-establishes the link when the live goal is provably the interrupted
    /// start's own (the goal text IS the item title, which only that start
    /// writes), and reports it to the chronicle rather than healing silently.
    #[test]
    fn an_interrupted_start_heals_its_own_missing_stamp() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        // Exactly the state an interruption between the two saves leaves: the
        // item is active, the goal is set to its title, the stamp never landed.
        store.set_goal(SUPERVISOR_ID, "half started").unwrap();
        let unstamped = item("b-000001", "half started", "the body", Status::Active);
        assert!(unstamped.started_goal_at.is_none());
        seed(dir.path(), vec![unstamped]);

        // Still running → Idle, but the link is repaired on the way past.
        assert_eq!(
            advance_backlog(dir.path(), &store).unwrap(),
            AdvanceOutcome::Idle
        );
        assert_eq!(
            read(dir.path()).active().unwrap().started_goal_at,
            store.meta_timestamp("goal_set_at").unwrap(),
            "the D5a link must be re-established, not left permanently broken"
        );
        assert_eq!(
            event_details(&store, "backlog_item_restamped"),
            vec!["b-000001"],
            "healing is reported, never silent"
        );
        // The prod's cache is rebuilt too — the interrupted start never wrote
        // it, and without it the tick counts the whole task table.
        assert_eq!(
            store.get_meta(META_ACTIVE_ITEM).unwrap().as_deref(),
            Some("b-000001")
        );

        // …and the item now settles normally, which is the whole point.
        store
            .set_meta("goal_done_at", &now_ms().to_string())
            .unwrap();
        store
            .set_meta("goal_summary", "finished after all")
            .unwrap();
        assert_eq!(
            advance_backlog(dir.path(), &store).unwrap(),
            AdvanceOutcome::Settled {
                settled: "b-000001".to_string()
            }
        );
        assert_eq!(
            read(dir.path()).find("b-000001").unwrap().result.as_deref(),
            Some("finished after all")
        );
    }

    /// Phase C residual 2, the EARLIER half of the interrupted-start window.
    ///
    /// `heal_interrupted_start` originally adopted the live `goal_set_at` only
    /// when `store.goal() == item.title`, but the goal is not written until
    /// `set_goal` runs inside `set_goal_and_brief` — roughly seven SQLite
    /// operations after `advance_backlog`'s first save. An interruption
    /// ANYWHERE in that earlier stretch leaves an `active` item with no stamp
    /// AND no matching goal, so the heal declined and the state was terminal
    /// again, which is precisely what the heal was added to eliminate.
    ///
    /// Variant 1: interrupted straight after the first save. The previous
    /// mission's goal is still standing with its `goal_done_at`. Before the
    /// fix this was `StampMismatch` on every pass, for ever.
    #[test]
    fn a_start_interrupted_before_the_goal_write_is_re_driven() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        store
            .register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        // A just-finished previous mission, exactly as `advance_backlog` finds
        // it at the top of the pass that starts the next item.
        store.set_goal("human", "the previous mission").unwrap();
        store
            .set_meta("goal_done_at", &now_ms().to_string())
            .unwrap();
        store.set_meta("goal_summary", "shipped").unwrap();
        seed(
            dir.path(),
            vec![item(
                "b-000001",
                "the new item",
                "the new body",
                Status::Active,
            )],
        );
        // The one thing the first save's transition puts on record: the start
        // INTENT, written before the save so it cannot be lost with it.
        store.set_meta(META_STARTING_ITEM, "b-000001").unwrap();

        assert_eq!(
            advance_backlog(dir.path(), &store).unwrap(),
            AdvanceOutcome::Started {
                id: "b-000001".to_string(),
                title: "the new item".to_string()
            },
            "the interrupted start must be completed, not declined"
        );
        let healed = read(dir.path()).find("b-000001").unwrap().clone();
        assert_eq!(healed.status, Status::Active);
        assert_eq!(
            healed.started_goal_at,
            store.meta_timestamp("goal_set_at").unwrap(),
            "the D5a link must be established by the re-drive"
        );
        assert_eq!(store.goal().unwrap().as_deref(), Some("the new item"));
        assert!(
            store.meta_timestamp("goal_done_at").unwrap().is_none(),
            "the re-drive reopens the mission, or the next pass settles the \
             item on the PREVIOUS mission's summary"
        );
        assert_eq!(
            event_details(&store, "backlog_item_restamped"),
            ["b-000001"]
        );
        assert!(
            store.get_meta(META_STARTING_ITEM).unwrap().is_none(),
            "the intent record is consumed"
        );
        assert_eq!(
            store.get_meta(META_ACTIVE_ITEM).unwrap().as_deref(),
            Some("b-000001")
        );

        // …and it settles normally afterwards, which is the whole point.
        store
            .set_meta("goal_done_at", &now_ms().to_string())
            .unwrap();
        store.set_meta("goal_summary", "done at last").unwrap();
        assert_eq!(
            advance_backlog(dir.path(), &store).unwrap(),
            AdvanceOutcome::Settled {
                settled: "b-000001".to_string()
            }
        );
    }

    /// Variant 2: interrupted a few operations later, after
    /// `set_goal_and_brief`'s two `goal_done_at`/`goal_summary` deletes and
    /// before its `set_goal`. Strictly worse than variant 1 before the fix:
    /// the previous mission's completion flag is gone, so the pass returned
    /// `Idle` — no action line, no chronicle event, no signal of any kind —
    /// and the herd sat for ever on a mission it could no longer finish.
    #[test]
    fn a_start_interrupted_mid_goal_write_is_re_driven_silently_no_more() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        store.set_goal("human", "the previous mission").unwrap();
        seed(
            dir.path(),
            vec![item(
                "b-000001",
                "the new item",
                "the new body",
                Status::Active,
            )],
        );
        store.set_meta(META_STARTING_ITEM, "b-000001").unwrap();

        assert_eq!(
            advance_backlog(dir.path(), &store).unwrap(),
            AdvanceOutcome::Started {
                id: "b-000001".to_string(),
                title: "the new item".to_string()
            }
        );
        assert_eq!(store.goal().unwrap().as_deref(), Some("the new item"));
        assert_eq!(
            read(dir.path()).find("b-000001").unwrap().started_goal_at,
            store.meta_timestamp("goal_set_at").unwrap()
        );
        assert_eq!(
            event_details(&store, "backlog_item_restamped"),
            ["b-000001"]
        );
    }

    /// The guard that makes the re-drive safe: the intent record must name
    /// THIS item. A hand-marked `active` item has no record naming it (nothing
    /// but `advance_backlog` writes one, and `rearm_settle_prod` and `backlog
    /// release` both clear it), so it stays on the mismatch branch rather than
    /// having a goal re-driven over whatever the operator was doing.
    #[test]
    fn an_unstamped_item_without_a_start_record_is_not_re_driven() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        store.set_goal("human", "a goal nobody queued").unwrap();
        seed(
            dir.path(),
            vec![item("b-000001", "the item", "the body", Status::Active)],
        );
        // A DIFFERENT item's interrupted start must not license this one.
        store.set_meta(META_STARTING_ITEM, "b-000002").unwrap();
        store
            .set_meta("goal_done_at", &now_ms().to_string())
            .unwrap();
        store
            .set_meta("goal_summary", "someone else's work")
            .unwrap();

        assert_eq!(
            advance_backlog(dir.path(), &store).unwrap(),
            AdvanceOutcome::StampMismatch {
                id: "b-000001".to_string()
            }
        );
        assert_eq!(
            store.goal().unwrap().as_deref(),
            Some("a goal nobody queued")
        );
        assert!(event_details(&store, "backlog_item_restamped").is_empty());
    }

    /// Finding 10 / the other half of finding 1: the `stamp == None` branch is
    /// only self-healing when the live goal PROVES it belongs to the
    /// interrupted start. An unstamped `active` item beside a goal that is not
    /// its title is a hand edit, not an interruption — adopting it would settle
    /// the item on someone else's summary, so it stays on the mismatch branch
    /// with `backlog release` as the escape. Before this test the whole
    /// `stamp == None` branch was unreached: every fixture seeded a stamp.
    #[test]
    fn an_unstamped_item_beside_a_foreign_goal_stays_mismatched() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        store.set_goal("human", "a goal nobody queued").unwrap();
        seed(
            dir.path(),
            vec![item("b-000001", "the item", "the body", Status::Active)],
        );
        store
            .set_meta("goal_done_at", &now_ms().to_string())
            .unwrap();
        store
            .set_meta("goal_summary", "someone else's work")
            .unwrap();

        assert_eq!(
            advance_backlog(dir.path(), &store).unwrap(),
            AdvanceOutcome::StampMismatch {
                id: "b-000001".to_string()
            }
        );
        let stuck = read(dir.path()).find("b-000001").unwrap().clone();
        assert_eq!(stuck.status, Status::Active);
        assert!(stuck.started_goal_at.is_none(), "no stamp was adopted");
        assert!(
            stuck.result.is_none(),
            "and no foreign summary was recorded"
        );
        assert!(event_details(&store, "backlog_item_restamped").is_empty());
    }

    /// Phase C defect A: the later half's proof is `store.goal() == item.title`
    /// and nothing else, so a SECOND item carrying the same title inherits the
    /// first one's finished mission. Two items may share a title —
    /// `check_writable` rejects duplicate ids, not duplicate titles — and the
    /// title is what the goal is set to, so the proof is not unique to the item
    /// that wrote it.
    ///
    /// Driven: `b-000001` ran and settled (goal still its title, `goal_done_at`
    /// set, `goal_summary` its own). `b-000002`, same title, was marked
    /// `active` by a pass interrupted BEFORE its goal write, with
    /// `META_STARTING_ITEM` naming it. The later half was tested first and won,
    /// so the pass adopted the finished mission's stamp and returned
    /// `Settled { settled: "b-000002" }` — an item that never ran, recorded
    /// done on a stranger's summary with its body lost, and one action line to
    /// show for it. Verbatim what this function's own doc says it refuses to
    /// do, and the earlier half had the evidence to do it right.
    #[test]
    fn a_duplicate_title_does_not_settle_the_item_on_a_strangers_summary() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        store
            .register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        // The first item's mission: ran, finished, settled. The goal is still
        // its title and `goal_done_at`/`goal_summary` are still ITS run's.
        store.set_goal(SUPERVISOR_ID, "ship the thing").unwrap();
        store
            .set_meta("goal_done_at", &now_ms().to_string())
            .unwrap();
        store.set_meta("goal_summary", "A is finished").unwrap();
        // `settle_active` clears the stamp as it records the item done
        // (BACK-F02), so a settled item carries its result and no link — but
        // the STORE still holds that mission's `goal`, `goal_set_at`,
        // `goal_done_at` and `goal_summary` until the next goal write.
        let mut done = item("b-000001", "ship the thing", "the first body", Status::Done);
        done.completed_at = Some(now_ms());
        done.result = Some("A is finished".to_string());
        // The second item — same title — got as far as `active` and no further.
        let queued = item(
            "b-000002",
            "ship the thing",
            "the second body",
            Status::Active,
        );
        assert!(queued.started_goal_at.is_none());
        seed(dir.path(), vec![done, queued]);
        store.set_meta(META_STARTING_ITEM, "b-000002").unwrap();

        assert_eq!(
            advance_backlog(dir.path(), &store).unwrap(),
            AdvanceOutcome::Started {
                id: "b-000002".to_string(),
                title: "ship the thing".to_string()
            },
            "the interrupted start must be re-driven, never settled on the \
             previous item's summary"
        );
        let after = read(dir.path());
        let second = after.find("b-000002").unwrap().clone();
        assert_eq!(second.status, Status::Active, "b-000002 never ran");
        assert!(
            second.result.is_none(),
            "and must not carry the first item's summary"
        );
        assert_eq!(
            second.started_goal_at,
            store.meta_timestamp("goal_set_at").unwrap(),
            "the re-drive establishes the D5a link on the goal it just wrote"
        );
        assert!(
            store.meta_timestamp("goal_done_at").unwrap().is_none(),
            "the re-drive reopens the mission it just published"
        );
        // The item that DID run keeps its own result, untouched.
        let first = after.find("b-000001").unwrap().clone();
        assert_eq!(first.status, Status::Done);
        assert_eq!(first.result.as_deref(), Some("A is finished"));
        assert_eq!(
            event_details(&store, "backlog_item_restamped"),
            ["b-000002"]
        );
        assert!(
            event_details(&store, "backlog_item_done").is_empty(),
            "nothing was settled on this pass"
        );
    }

    /// Phase C defect B: `Store::set_goal` is two autocommits — `goal`, then
    /// `goal_set_at` — so an interruption between them is a real state, and on
    /// the FIRST mission of a fresh workspace there is no earlier
    /// `goal_set_at` to fall back on. The title matches, so the later half
    /// claimed the window; it found no stamp and RETURNED, short-circuiting the
    /// earlier half whose `META_STARTING_ITEM` record was naming the item all
    /// along.
    ///
    /// Driven: `Idle` with zero action lines and zero chronicle events over 20
    /// ticks, `started_goal_at` still `None`, and `resume_goal` declining too,
    /// so `drover up` would not recover it either. Terminal and silent — the
    /// exact pair of properties the heal exists to eliminate.
    #[test]
    fn a_goal_write_interrupted_between_its_two_autocommits_is_re_driven() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        // `set_goal`'s first autocommit landed and its second did not. Written
        // with `set_meta` because that IS the half-written state — `set_goal`
        // cannot produce it, which is the point.
        store.set_meta("goal", "the new item").unwrap();
        assert!(store.meta_timestamp("goal_set_at").unwrap().is_none());
        seed(
            dir.path(),
            vec![item(
                "b-000001",
                "the new item",
                "the new body",
                Status::Active,
            )],
        );
        store.set_meta(META_STARTING_ITEM, "b-000001").unwrap();

        assert_eq!(
            advance_backlog(dir.path(), &store).unwrap(),
            AdvanceOutcome::Started {
                id: "b-000001".to_string(),
                title: "the new item".to_string()
            },
            "the missing stamp must fall through to the earlier half, not \
             strand the item"
        );
        let stamp = store.meta_timestamp("goal_set_at").unwrap();
        assert!(stamp.is_some(), "the re-drive completes the goal write");
        assert_eq!(
            read(dir.path()).find("b-000001").unwrap().started_goal_at,
            stamp,
            "and stamps the item with it"
        );
        assert_eq!(
            event_details(&store, "backlog_item_restamped"),
            ["b-000001"]
        );
        assert!(
            store.get_meta(META_STARTING_ITEM).unwrap().is_none(),
            "the intent record is consumed"
        );
        // `drover up` can now resume it too — before the fix `resume_goal`
        // returned `None`, so neither path could recover the item.
        assert!(resume_goal(&store, &read(dir.path()), None).is_some());
    }

    /// Finding 9 / BACK-F09: `create` is one of the two modes an item can
    /// carry, and the pass must pass it through to `set_goal_mode` — every
    /// other fixture in the slice hard-codes `plan`, so the branch that tells
    /// them apart was never executed. The same arm normalizes a hand-edited
    /// mode `set_goal_mode` would reject, which would otherwise strand the item
    /// active and unstamped; that branch was untested too.
    #[test]
    fn advance_carries_an_items_create_mode_and_normalizes_a_hand_edit() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        store
            .register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        let mut creating = item("b-000001", "create title", "create body", Status::Pending);
        creating.mode = "create".to_string();
        let mut garbage = item("b-000002", "garbled title", "garbled body", Status::Pending);
        garbage.mode = "not-a-mode".to_string();
        seed(dir.path(), vec![creating, garbage]);

        assert_eq!(
            advance_backlog(dir.path(), &store).unwrap(),
            AdvanceOutcome::Started {
                id: "b-000001".to_string(),
                title: "create title".to_string(),
            }
        );
        assert_eq!(
            store.goal_mode().unwrap(),
            "create",
            "a create-mode item must brief in create mode, not plan"
        );
        let brief = store
            .all_messages(Some("orchestrator"))
            .unwrap()
            .pop()
            .unwrap();
        assert!(
            brief.content.contains("Decompose the goal"),
            "the create-mode brief text, not the plan one: {}",
            brief.content
        );

        // Close it out; the next item's hand-edited mode must not error.
        store
            .set_meta("goal_done_at", &now_ms().to_string())
            .unwrap();
        store.set_meta("goal_summary", "created").unwrap();
        assert_eq!(
            advance_backlog(dir.path(), &store).unwrap(),
            AdvanceOutcome::SettledAndStarted {
                settled: "b-000001".to_string(),
                id: "b-000002".to_string(),
                title: "garbled title".to_string(),
            }
        );
        assert_eq!(
            store.goal_mode().unwrap(),
            "plan",
            "an unknown mode normalizes rather than stranding the item"
        );
        assert_eq!(
            read(dir.path()).active().unwrap().started_goal_at,
            store.meta_timestamp("goal_set_at").unwrap()
        );
    }

    /// Finding 11 / spec §9 ("Orchestrator offline when an item starts"): the
    /// goal IS set and the item IS active, and the pass logs that the brief was
    /// not delivered. `backlog_brief_undelivered` appeared exactly once in the
    /// tree — at its emit site — so the required behaviour had no assertion,
    /// even though several tests already drive the path.
    #[test]
    fn a_start_with_no_orchestrator_online_logs_the_undelivered_brief() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        // Deliberately no orchestrator registered.
        seed(
            dir.path(),
            vec![item(
                "b-000001",
                "queued title",
                "queued body",
                Status::Pending,
            )],
        );

        assert_eq!(
            advance_backlog(dir.path(), &store).unwrap(),
            AdvanceOutcome::Started {
                id: "b-000001".to_string(),
                title: "queued title".to_string(),
            }
        );
        assert_eq!(
            event_details(&store, "backlog_brief_undelivered"),
            vec!["b-000001"]
        );
        // The goal is set and the item is active regardless — `drover up`'s
        // brief stage covers the eventual join.
        assert_eq!(store.goal().unwrap(), Some("queued title".to_string()));
        assert_eq!(read(dir.path()).active().unwrap().id, "b-000001");

        // …and once an orchestrator IS online, a start does NOT log it.
        store
            .register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        store
            .set_meta("goal_done_at", &now_ms().to_string())
            .unwrap();
        store.set_meta("goal_summary", "done").unwrap();
        seed(
            dir.path(),
            vec![item(
                "b-000002",
                "second title",
                "second body",
                Status::Pending,
            )],
        );
        advance_backlog(dir.path(), &store).unwrap();
        assert_eq!(
            event_details(&store, "backlog_brief_undelivered").len(),
            1,
            "a delivered brief must not log the undelivered event"
        );
    }

    /// T-08: an active item with no `goal_done_at` means the work is still
    /// running — the pass must change nothing at all.
    #[test]
    fn advance_is_idle_while_the_active_item_is_unfinished() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        store.set_goal(SUPERVISOR_ID, "first title").unwrap();
        let mut first = item("b-000001", "first title", "first body", Status::Active);
        first.started_goal_at = store.meta_timestamp("goal_set_at").unwrap();
        seed(
            dir.path(),
            vec![
                first,
                item("b-000002", "second title", "second body", Status::Pending),
            ],
        );

        assert_eq!(
            advance_backlog(dir.path(), &store).unwrap(),
            AdvanceOutcome::Idle
        );
        let backlog = read(dir.path());
        assert_eq!(backlog.active().unwrap().id, "b-000001");
        assert_eq!(backlog.find("b-000002").unwrap().status, Status::Pending);
        assert_eq!(store.goal().unwrap(), Some("first title".to_string()));
    }

    /// T-09 / BACK-N03: a hand-typed `drover plan` goal is live and no item
    /// owns it — the backlog must not touch a goal it did not set.
    #[test]
    fn advance_never_overwrites_a_live_hand_set_goal() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        store.set_goal(SUPERVISOR_ID, "typed by hand").unwrap();
        seed(
            dir.path(),
            vec![item(
                "b-000002",
                "queued title",
                "queued body",
                Status::Pending,
            )],
        );

        assert_eq!(
            advance_backlog(dir.path(), &store).unwrap(),
            AdvanceOutcome::Idle
        );
        assert_eq!(store.goal().unwrap(), Some("typed by hand".to_string()));
        assert_eq!(
            read(dir.path()).find("b-000002").unwrap().status,
            Status::Pending
        );
        assert!(event_details(&store, "backlog_item_start").is_empty());
    }

    /// T-07d / D5a: the goal was retargeted by hand mid-item, so the live
    /// `goal_set_at` no longer matches the item's stamp. The item is neither
    /// settled nor advanced past, and gets NO result on someone else's summary.
    /// Note the mismatch is only reported once the goal is stamped DONE — while
    /// the retargeted work is still running the pass stays Idle, so the action
    /// line cannot repeat on every 5-15s tick.
    #[test]
    fn advance_refuses_to_settle_a_stamp_mismatched_item() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        store.set_goal(SUPERVISOR_ID, "first title").unwrap();
        let mut first = item("b-000001", "first title", "first body", Status::Active);
        first.started_goal_at = store.meta_timestamp("goal_set_at").unwrap();
        seed(
            dir.path(),
            vec![
                first,
                item("b-000002", "second title", "second body", Status::Pending),
            ],
        );

        // A `drover plan` typed mid-mission mints a fresh stamp.
        std::thread::sleep(std::time::Duration::from_millis(2));
        store.set_goal(SUPERVISOR_ID, "something else").unwrap();

        // Still running → Idle, NOT a repeating mismatch line.
        assert_eq!(
            advance_backlog(dir.path(), &store).unwrap(),
            AdvanceOutcome::Idle
        );

        store
            .set_meta("goal_done_at", &now_ms().to_string())
            .unwrap();
        store
            .set_meta("goal_summary", "not this item's work")
            .unwrap();

        assert_eq!(
            advance_backlog(dir.path(), &store).unwrap(),
            AdvanceOutcome::StampMismatch {
                id: "b-000001".to_string()
            }
        );
        let backlog = read(dir.path());
        let stuck = backlog.find("b-000001").unwrap();
        assert_eq!(stuck.status, Status::Active);
        assert!(stuck.result.is_none());
        assert!(stuck.completed_at.is_none());
        assert_eq!(backlog.find("b-000002").unwrap().status, Status::Pending);
        assert!(event_details(&store, "backlog_item_done").is_empty());
        assert!(event_details(&store, "backlog_item_start").is_empty());
    }

    /// T-07b / D8: agent-created items land `held` and must never start
    /// themselves; promotion to `pending` is what makes them eligible.
    #[test]
    fn advance_skips_held_items_until_they_are_resumed() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        seed(
            dir.path(),
            vec![item("b-000003", "held title", "held body", Status::Held)],
        );

        assert_eq!(
            advance_backlog(dir.path(), &store).unwrap(),
            AdvanceOutcome::Idle
        );
        assert!(event_details(&store, "backlog_item_start").is_empty());
        assert!(store.goal().unwrap().is_none());

        {
            let guard = crate::backlog::lock(dir.path()).unwrap();
            let mut backlog = crate::backlog::load(&guard).unwrap();
            backlog.set_status("b-000003", Status::Pending).unwrap();
            crate::backlog::save(&guard, &backlog).unwrap();
        }
        assert_eq!(
            advance_backlog(dir.path(), &store).unwrap(),
            AdvanceOutcome::Started {
                id: "b-000003".to_string(),
                title: "held title".to_string(),
            }
        );
    }

    /// T-15b: TWO CONCURRENT passes over one workspace — `drover up` spawns a
    /// dash pane beside the herd loop, so this is the normal configuration.
    /// The lock must serialize them into exactly one `backlog_item_start` and
    /// exactly one brief; the loser observes the `active` item and no-ops.
    /// `rusqlite::Connection` is not `Sync`, so each thread opens its own
    /// `Store` — which is also what two real supervisor processes do.
    #[test]
    fn two_concurrent_passes_start_exactly_one_item() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        store
            .register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        seed(
            dir.path(),
            vec![item("b-000004", "only title", "only body", Status::Pending)],
        );

        let outcomes: Vec<AdvanceOutcome> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..2)
                .map(|_| {
                    scope.spawn(|| {
                        let store = crate::open_store(dir.path()).unwrap();
                        advance_backlog(dir.path(), &store).unwrap()
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });

        let started = outcomes
            .iter()
            .filter(|o| matches!(o, AdvanceOutcome::Started { .. }))
            .count();
        assert_eq!(
            started, 1,
            "exactly one pass may start the item: {outcomes:?}"
        );
        assert!(
            outcomes.contains(&AdvanceOutcome::Idle),
            "the loser must observe the active item and no-op: {outcomes:?}"
        );
        assert_eq!(event_details(&store, "backlog_item_start").len(), 1);
        assert_eq!(read(dir.path()).active().unwrap().id, "b-000004");
        let briefs = store
            .all_messages(Some("orchestrator"))
            .unwrap()
            .into_iter()
            .filter(|m| m.content.contains("only body"))
            .count();
        assert_eq!(briefs, 1, "exactly one brief per item");
    }

    /// Spec §9: a stale lock is broken **and reported**. `advance_backlog` is
    /// the report's only production call site — without this the break is
    /// silent and `BacklogGuard::broke_stale` has no consumer in the tree.
    #[test]
    fn advance_reports_a_broken_stale_lock() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        seed(
            dir.path(),
            vec![item(
                "b-000005",
                "stale title",
                "stale body",
                Status::Pending,
            )],
        );

        // A crashed writer's lockfile, aged past the staleness window.
        std::fs::create_dir_all(crate::locks_dir(dir.path())).unwrap();
        let lock_file = crate::locks_dir(dir.path()).join("backlog.lock");
        let old = now_ms() - crate::backlog::LOCK_STALE_MS - 5_000;
        std::fs::write(&lock_file, format!("{old}\n999999")).unwrap();

        assert_eq!(
            advance_backlog(dir.path(), &store).unwrap(),
            AdvanceOutcome::Started {
                id: "b-000005".to_string(),
                title: "stale title".to_string(),
            }
        );
        assert_eq!(
            event_details(&store, "backlog_lock_broken").len(),
            1,
            "breaking a stale lock must be reported to the chronicle"
        );
    }

    /// The `Settled` variant: the active item finishes and nothing pending is
    /// startable. This is the ONLY path that both persists the settled item and
    /// drops the per-item cache — Task 11/12's settle prod relies on the deletes
    /// to fall back to today's global semantics, so both are asserted here.
    #[test]
    fn advance_settles_the_last_item_and_clears_the_active_cache() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        store.set_goal(SUPERVISOR_ID, "only title").unwrap();
        let mut only = item("b-000001", "only title", "only body", Status::Active);
        only.started_goal_at = store.meta_timestamp("goal_set_at").unwrap();
        seed(dir.path(), vec![only]);
        store
            .set_meta("goal_done_at", &now_ms().to_string())
            .unwrap();
        store.set_meta("goal_summary", "wrapped up").unwrap();

        // Pre-seed the cache so the deletes can actually fail.
        store.set_meta(META_ACTIVE_ITEM, "b-000001").unwrap();
        store
            .set_meta(META_ACTIVE_ITEM_SINCE, &now_ms().to_string())
            .unwrap();

        assert_eq!(
            advance_backlog(dir.path(), &store).unwrap(),
            AdvanceOutcome::Settled {
                settled: "b-000001".to_string()
            }
        );

        // The settle must be persisted on this path, not just returned.
        let backlog = read(dir.path());
        let done = backlog.find("b-000001").unwrap();
        assert_eq!(done.status, Status::Done);
        assert_eq!(done.result.as_deref(), Some("wrapped up"));
        assert!(done.completed_at.is_some());
        assert!(backlog.active().is_none());

        assert!(
            store.get_meta(META_ACTIVE_ITEM).unwrap().is_none(),
            "the per-item cache must be cleared when nothing is active"
        );
        assert!(
            store.get_meta(META_ACTIVE_ITEM_SINCE).unwrap().is_none(),
            "the per-item stamp must be cleared when nothing is active"
        );

        assert_eq!(event_details(&store, "backlog_item_done"), vec!["b-000001"]);
        assert!(event_details(&store, "backlog_item_start").is_empty());
    }
}

#[cfg(test)]
mod backlog_pass_tests {
    use super::*;
    use crate::backlog::{Item, Status};
    use crate::util::now_ms;
    use std::path::Path;

    fn ws() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
        dir
    }

    fn pending(id: &str, title: &str) -> Item {
        Item {
            id: id.to_string(),
            title: title.to_string(),
            body: format!("{title} body"),
            mode: "plan".to_string(),
            status: Status::Pending,
            created_by: SUPERVISOR_ID.to_string(),
            created_at: now_ms(),
            started_goal_at: None,
            completed_at: None,
            result: None,
        }
    }

    fn seed(dir: &Path, items: Vec<Item>) {
        let guard = crate::backlog::lock(dir).unwrap();
        let mut backlog = crate::backlog::load(&guard).unwrap();
        for it in items {
            backlog.push(it);
        }
        crate::backlog::save(&guard, &backlog).unwrap();
    }

    fn read(dir: &Path) -> crate::backlog::Backlog {
        let guard = crate::backlog::lock(dir).unwrap();
        crate::backlog::load(&guard).unwrap()
    }

    fn event_details(store: &Store, kind: &str) -> Vec<String> {
        store
            .recent_events(200)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == kind)
            .map(|e| e.detail.unwrap_or_default())
            .collect()
    }

    /// T-10 / D4: `manual` steering advances only on `drover backlog next`.
    #[test]
    fn backlog_pass_starts_nothing_in_manual_mode() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        store.set_meta(META_BACKLOG_MODE, "manual").unwrap();
        seed(dir.path(), vec![pending("b-000005", "queued title")]);

        let herder = Herder::new(dir.path(), None);
        let actions = herder.backlog_pass(&store);
        assert!(actions.is_empty(), "{actions:?}");
        assert_eq!(
            read(dir.path()).find("b-000005").unwrap().status,
            Status::Pending
        );
        assert!(store.goal().unwrap().is_none());
    }

    /// The same workspace in `auto` mode does start it — proving the gate is
    /// the mode, not the wiring.
    #[test]
    fn backlog_pass_starts_the_next_item_in_auto_mode() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        seed(dir.path(), vec![pending("b-000006", "queued title")]);

        let herder = Herder::new(dir.path(), None);
        let actions = herder.backlog_pass(&store);
        assert!(
            actions.iter().any(|a| a.contains("started b-000006")),
            "{actions:?}"
        );
        assert_eq!(read(dir.path()).active().unwrap().id, "b-000006");
        assert_eq!(store.goal().unwrap(), Some("queued title".to_string()));
    }

    /// T-13 / BACK-N02: no `backlog.yml` at all means today's drover exactly —
    /// no action lines, no goal written.
    #[test]
    fn backlog_pass_is_silent_without_a_backlog_file() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        let herder = Herder::new(dir.path(), None);
        assert!(herder.backlog_pass(&store).is_empty());
        assert!(store.goal().unwrap().is_none());
    }

    /// A hand-edited `backlog.yml` that cannot be parsed.
    fn write_malformed(dir: &Path) {
        std::fs::write(
            dir.join(".drover").join(crate::backlog::BACKLOG_FILE),
            "version: 1\nitems: [ this is not: valid: yaml\n",
        )
        .unwrap();
    }

    /// BACK-N04: a malformed hand edit degrades to one action line — the tick
    /// must never fail because of the backlog.
    ///
    /// The assertions are deliberately specific. `contains("BACKLOG")` alone
    /// holds for EVERY arm of the pass including the success ones, so it cannot
    /// tell the error path from a start; the line must name the error path, the
    /// full `anyhow` chain (the parse location lives in the CAUSE — `{e}` drops
    /// it) and a next step the operator can act on.
    #[test]
    fn backlog_pass_degrades_a_malformed_file_to_an_action_line() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        write_malformed(dir.path());

        let herder = Herder::new(dir.path(), None);
        let actions = herder.backlog_pass(&store);
        assert_eq!(actions.len(), 1, "{actions:?}");
        let line = &actions[0];
        assert!(
            line.starts_with("%DROVER-4-BACKLOG: pass skipped"),
            "the error arm must be distinguishable from a successful pass: {line}"
        );
        assert!(
            line.contains("failed to parse backlog"),
            "the outer context must survive: {line}"
        );
        assert!(
            line.contains("line 2") || line.contains("column"),
            "the cause chain carries the parse location — render it with {{:#}}: {line}"
        );
        assert!(
            line.contains("backlog.yml"),
            "the operator needs the next step, i.e. which file to fix: {line}"
        );
        // And the next step must be one that WORKS. The line used to offer
        // "(or `drover backlog release <id>`)"; `release` begins with the same
        // `backlog::load` that just failed, so following that advice exits 1
        // with the identical error. Verified by hand against the built binary
        // for all four load errors before this assertion was added.
        assert!(
            !line.contains("backlog release"),
            "no remedy that routes back through the failed load: {line}"
        );
        assert!(
            line.contains("fix the cause above by hand"),
            "the line must still name an action: {line}"
        );

        // The chronicle detail carries the same full chain, for the same reason.
        let detail = event_details(&store, "backlog_error")
            .pop()
            .expect("the error must reach the chronicle");
        assert!(
            detail.contains("failed to parse backlog") && detail.contains("line 2"),
            "the chronicle detail must carry the cause chain too: {detail}"
        );
    }

    /// The conditions that make `advance_backlog` return `Err` are PERMANENT —
    /// a malformed file, a duplicate id, a two-`active` hand edit, a `version`
    /// this drover does not understand. Only a human edit clears them, so a
    /// per-tick action line plus a per-tick chronicle event floods both surfaces
    /// indefinitely at 5-15s a tick. Report once, then stay quiet until the
    /// condition CHANGES.
    #[test]
    fn backlog_pass_reports_a_permanent_error_once_not_every_tick() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        write_malformed(dir.path());

        let herder = Herder::new(dir.path(), None);
        assert_eq!(herder.backlog_pass(&store).len(), 1);
        for tick in 2..=5 {
            assert!(
                herder.backlog_pass(&store).is_empty(),
                "tick {tick} re-reported a condition only a hand edit can clear"
            );
        }
        assert_eq!(
            event_details(&store, "backlog_error").len(),
            1,
            "the chronicle must not be flooded either"
        );

        // A DIFFERENT error is a new problem and must still be reported.
        std::fs::write(
            dir.path()
                .join(".drover")
                .join(crate::backlog::BACKLOG_FILE),
            "version: 99\nitems: []\n",
        )
        .unwrap();
        let actions = herder.backlog_pass(&store);
        assert_eq!(actions.len(), 1, "a new error must re-arm: {actions:?}");
        assert!(actions[0].contains("upgrade drover"), "{actions:?}");
        assert_eq!(event_details(&store, "backlog_error").len(), 2);

        // And once the operator fixes the file the latch clears, so the NEXT
        // breakage is reported again rather than swallowed as a repeat.
        std::fs::write(
            dir.path()
                .join(".drover")
                .join(crate::backlog::BACKLOG_FILE),
            "version: 1\nitems: []\n",
        )
        .unwrap();
        assert!(herder.backlog_pass(&store).is_empty());
        write_malformed(dir.path());
        assert_eq!(
            herder.backlog_pass(&store).len(),
            1,
            "a breakage after a clean pass is a new report"
        );
    }

    /// The residual of the latch fix: the latch keys on the RENDERED error
    /// chain, and every `backlog::save` write failure used to be contexted with
    /// the temp path — `backlog.yml.<pid>-<acquired_ms>-<counter>.tmp`, built
    /// from the per-acquisition lock token, so it is a different string on
    /// every tick. The latch could never match for the one error class that is
    /// an ongoing IO fault (an unwritable `.drover/`, a read-only mount, a full
    /// disk), and that class flooded both surfaces exactly as before — ~6000
    /// chronicle rows a day for a condition only an operator can clear.
    ///
    /// `save`'s failure text now names the STABLE destination, so the chain is
    /// identical tick over tick and the latch does its job.
    #[test]
    fn backlog_pass_reports_a_persistent_save_failure_once_not_every_tick() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        store.set_goal(SUPERVISOR_ID, "only title").unwrap();
        let mut only = pending("b-000001", "only title");
        only.status = Status::Active;
        only.started_goal_at = store.meta_timestamp("goal_set_at").unwrap();
        seed(dir.path(), vec![only]);
        store
            .set_meta("goal_done_at", &now_ms().to_string())
            .unwrap();
        store.set_meta("goal_summary", "wrapped up").unwrap();

        // Same fixture as `a_failed_save_does_not_publish_the_item_as_done`:
        // `.drover/` unwritable, `.drover/locks/` untouched, so the lock is
        // still takeable and only the save fails.
        let drover_dir = dir.path().join(".drover");
        let original = std::fs::metadata(&drover_dir).unwrap().permissions();
        let mut locked = original.clone();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            locked.set_mode(0o555);
        }
        std::fs::set_permissions(&drover_dir, locked).unwrap();

        let herder = Herder::new(dir.path(), None);
        let first = herder.backlog_pass(&store);
        let mut repeats = Vec::new();
        for _ in 2..=10 {
            repeats.extend(herder.backlog_pass(&store));
        }
        std::fs::set_permissions(&drover_dir, original).unwrap();

        assert_eq!(first.len(), 1, "the fault is reported: {first:?}");
        assert!(first[0].contains("pass skipped"), "{first:?}");
        assert!(
            repeats.is_empty(),
            "an ONGOING io fault must be reported once, not on every 5-15s tick: {repeats:?}"
        );
        assert_eq!(
            event_details(&store, "backlog_error").len(),
            1,
            "and the chronicle must not be flooded either"
        );
    }

    /// The same shape for the `StampMismatch` advisory — and this one the spec
    /// asserts outright (BACK-F09: "the line is not re-emitted on every 5-15s
    /// tick"). Once the retargeted goal is stamped done the pass reaches the
    /// mismatch arm on EVERY tick, and only `backlog release` can clear it.
    #[test]
    fn backlog_pass_reports_a_stamp_mismatch_once_not_every_tick() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        store.set_goal(SUPERVISOR_ID, "first title").unwrap();
        let mut first = pending("b-000007", "first title");
        first.status = Status::Active;
        first.started_goal_at = store.meta_timestamp("goal_set_at").unwrap();
        seed(dir.path(), vec![first]);

        // Retargeted by hand, then closed out — the mismatch arm is now live.
        std::thread::sleep(std::time::Duration::from_millis(2));
        store.set_goal("human", "something else").unwrap();
        store
            .set_meta("goal_done_at", &now_ms().to_string())
            .unwrap();

        let herder = Herder::new(dir.path(), None);
        let first_tick = herder.backlog_pass(&store);
        assert_eq!(first_tick.len(), 1, "{first_tick:?}");
        assert!(first_tick[0].contains("b-000007"), "{first_tick:?}");
        for tick in 2..=5 {
            assert!(
                herder.backlog_pass(&store).is_empty(),
                "tick {tick} repeated the advisory the spec says is not repeated"
            );
        }

        // `backlog release` requeues it and a second item takes its place; a
        // mismatch on THAT item is a different problem and must be reported.
        {
            let guard = crate::backlog::lock(dir.path()).unwrap();
            let mut backlog = crate::backlog::load(&guard).unwrap();
            backlog.release("b-000007").unwrap();
            let mut second = pending("b-000008", "second title");
            second.status = Status::Active;
            second.started_goal_at = Some(1);
            backlog.push(second);
            crate::backlog::save(&guard, &backlog).unwrap();
        }
        let actions = herder.backlog_pass(&store);
        assert_eq!(actions.len(), 1, "a new item's mismatch must re-arm");
        assert!(actions[0].contains("b-000008"), "{actions:?}");
    }
}

#[cfg(test)]
mod backlog_prod_resume_tests {
    use super::*;
    use crate::backlog::{Item, Status};
    use crate::util::now_ms;
    use std::path::Path;

    fn ws() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
        dir
    }

    fn item(id: &str, title: &str, body: &str, status: Status) -> Item {
        Item {
            id: id.to_string(),
            title: title.to_string(),
            body: body.to_string(),
            mode: "plan".to_string(),
            status,
            created_by: SUPERVISOR_ID.to_string(),
            created_at: now_ms(),
            started_goal_at: None,
            completed_at: None,
            result: None,
        }
    }

    fn seed(dir: &Path, items: Vec<Item>) {
        let guard = crate::backlog::lock(dir).unwrap();
        let mut backlog = crate::backlog::load(&guard).unwrap();
        for it in items {
            backlog.push(it);
        }
        crate::backlog::save(&guard, &backlog).unwrap();
    }

    fn read(dir: &Path) -> crate::backlog::Backlog {
        let guard = crate::backlog::lock(dir).unwrap();
        crate::backlog::load(&guard).unwrap()
    }

    fn crew(store: &Store) {
        store
            .register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        store
            .register_agent_unique("worker-1", Some("worker"), None, None)
            .unwrap();
    }

    /// A task that reaches any terminal state satisfies the settle condition
    /// (queued/claimed/review all zero with total > 0).
    fn settled_task(store: &Store, title: &str) {
        let id = store
            .create_task("orchestrator", "worker-1", title, "b", 1)
            .unwrap();
        store.cancel_task(&id).unwrap();
    }

    /// T-07e: the moment a fresh item is briefed it has zero tasks of its own,
    /// while the PREVIOUS item's tasks are all settled. The global counts would
    /// prod immediately; the per-item scoping must not. The item is driven
    /// through the real pass, so this also proves the meta cache tick step 3
    /// reads is actually written (A5 — no lock is taken by the prod).
    #[test]
    fn settle_prod_ignores_tasks_created_before_the_active_item() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        crew(&store);
        settled_task(&store, "the previous item's work");
        std::thread::sleep(std::time::Duration::from_millis(2));

        seed(
            dir.path(),
            vec![item(
                "b-000010",
                "fresh item",
                "fresh body",
                Status::Pending,
            )],
        );
        let mut herder = Herder::new(dir.path(), None);

        // Tick 1: no goal yet, so step 3 cannot prod; step 5 starts the item.
        let first = herder.tick(&store);
        assert!(
            first.iter().any(|a| a.contains("started b-000010")),
            "{first:?}"
        );
        assert!(!first.iter().any(|a| a.contains("SETTLED")), "{first:?}");
        assert_eq!(read(dir.path()).active().unwrap().id, "b-000010");
        assert_eq!(store.task_counts().unwrap().total, 1, "globally settled");

        // Tick 2: the item is live with zero tasks of its own. The global
        // counts say "all settled"; the scoped counts must say "nothing yet".
        let second = herder.tick(&store);
        assert!(
            !second.iter().any(|a| a.contains("SETTLED")),
            "no premature prod: {second:?}"
        );
    }

    /// T-07e: the prod must fire again for the SECOND item on the SAME Herder —
    /// the old `all_done_notified` process field made that impossible.
    #[test]
    fn settle_prod_re_arms_for_every_item_not_once_per_process() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        crew(&store);
        seed(
            dir.path(),
            vec![
                item("b-000001", "first title", "first body", Status::Pending),
                item("b-000002", "second title", "second body", Status::Pending),
            ],
        );

        let mut herder = Herder::new(dir.path(), None);
        let start = herder.tick(&store);
        assert!(
            start.iter().any(|a| a.contains("started b-000001")),
            "{start:?}"
        );

        // Item one's own work settles → the prod fires, once.
        std::thread::sleep(std::time::Duration::from_millis(2));
        settled_task(&store, "item one's work");
        let prod = herder.tick(&store);
        assert!(prod.iter().any(|a| a.contains("SETTLED")), "{prod:?}");
        assert_eq!(
            store.get_meta(META_SETTLE_PRODDED_FOR).unwrap().as_deref(),
            Some("b-000001")
        );
        let again = herder.tick(&store);
        assert!(
            !again.iter().any(|a| a.contains("SETTLED")),
            "at most once per item: {again:?}"
        );

        // The orchestrator closes item one out; the pass starts item two.
        store
            .set_meta("goal_done_at", &now_ms().to_string())
            .unwrap();
        store.set_meta("goal_summary", "shipped").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2));
        let advancing = herder.tick(&store);
        assert!(
            advancing.iter().any(|a| a.contains("started b-000002")),
            "{advancing:?}"
        );
        assert_eq!(read(dir.path()).active().unwrap().id, "b-000002");

        // Item two's OWN work settles → the SAME Herder prods again.
        std::thread::sleep(std::time::Duration::from_millis(2));
        settled_task(&store, "item two's work");
        let third = herder.tick(&store);
        assert!(
            third.iter().any(|a| a.contains("SETTLED")),
            "the prod must re-arm per item: {third:?}"
        );
        assert_eq!(
            store.get_meta(META_SETTLE_PRODDED_FOR).unwrap().as_deref(),
            Some("b-000002")
        );
    }

    /// T-13 / BACK-N02 / A4: with no `backlog.yml` the prod keeps today's
    /// GLOBAL `task_counts` semantics AND today's process-scoped one-shot —
    /// `settle_prodded_for` is never consulted, so backlog-less behaviour is
    /// byte-identical to pre-P4a drover.
    #[test]
    fn settle_prod_keeps_global_semantics_without_a_backlog() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        crew(&store);
        store.set_goal(SUPERVISOR_ID, "hand-typed goal").unwrap();
        settled_task(&store, "hand-typed work");

        let mut herder = Herder::new(dir.path(), None);
        let actions = herder.tick(&store);
        assert!(actions.iter().any(|a| a.contains("SETTLED")), "{actions:?}");
        assert!(
            !actions.iter().any(|a| a.contains("BACKLOG")),
            "{actions:?}"
        );
        assert_eq!(store.goal().unwrap(), Some("hand-typed goal".to_string()));
        assert!(
            store.get_meta(META_SETTLE_PRODDED_FOR).unwrap().is_none(),
            "the meta latch must not be touched with no active item"
        );

        let again = herder.tick(&store);
        assert!(
            !again.iter().any(|a| a.contains("SETTLED")),
            "one prod per objective, as today: {again:?}"
        );

        // A fresh supervisor process re-prods, exactly as today.
        let mut restarted = Herder::new(dir.path(), None);
        assert!(
            restarted.tick(&store).iter().any(|a| a.contains("SETTLED")),
            "a restarted supervisor must still re-prod (BACK-N02)"
        );
    }

    /// T-12: the resume DECISION, tested at the seam — `up` itself shells out
    /// to a real pane host and cannot run in the harness. Four branches here,
    /// the fifth (the re-stamp) below.
    #[test]
    fn resume_goal_declines_unless_an_active_item_owns_an_unset_goal() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        let mut backlog = crate::backlog::Backlog {
            version: crate::backlog::SCHEMA_VERSION,
            items: Vec::new(),
        };

        // (a) no active item → None, even with work queued.
        backlog.push(item(
            "b-000009",
            "pending title",
            "pending body",
            Status::Pending,
        ));
        assert_eq!(resume_goal(&store, &backlog, None), None);

        // (b) an active item and no goal → resume it.
        let mut active = item("b-000001", "active title", "active body", Status::Active);
        active.started_goal_at = Some(1);
        backlog.push(active);
        assert_eq!(
            resume_goal(&store, &backlog, None),
            Some((
                "b-000001".to_string(),
                "active title".to_string(),
                "plan".to_string(),
                "active body".to_string(),
            ))
        );

        // (c) an explicit `up --goal` always wins.
        assert_eq!(resume_goal(&store, &backlog, Some("typed goal")), None);

        // (d) a goal is already set that the item does NOT own → nothing to
        // resume. The fixture must isolate that: `started_goal_at = Some(1)`
        // against a freshly minted `goal_set_at` is a stamp MISMATCH, so the
        // original version of this branch passed for the wrong reason and would
        // have held against an implementation with no goal check at all.
        store.set_goal(SUPERVISOR_ID, "already running").unwrap();
        assert_eq!(resume_goal(&store, &backlog, None), None);
    }

    /// Finding 7 / BACK-F11: the resume DOES take an item that owns the live
    /// goal — that is the "panes killed, herd.db intact" interruption, and
    /// declining it would spawn an orchestrator that never hears which item it
    /// is driving. But a goal the orchestrator has already CLOSED OUT is not an
    /// interrupted mission: `drover goal done` leaves `goal` and `goal_set_at`
    /// intact, so the ownership test alone still said "resume", and `up` briefed
    /// the fresh orchestrator with the finished item's title, id and full plan
    /// body — telling it to decompose work already recorded complete — moments
    /// before the first tick settled that item and briefed the next one.
    ///
    /// `advance_backlog` consults `goal_done_at` twice; this was the one backlog
    /// decision point that ignored it.
    #[test]
    fn resume_declines_a_goal_the_orchestrator_already_closed_out() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        store.set_goal(SUPERVISOR_ID, "the item title").unwrap();
        let stamp = store.meta_timestamp("goal_set_at").unwrap();
        let mut active = item(
            "b-000001",
            "the item title",
            "the plan body",
            Status::Active,
        );
        active.started_goal_at = stamp;
        seed(dir.path(), vec![active]);

        // Owned and unfinished → resumable (the common interruption).
        assert!(resume_goal(&store, &read(dir.path()), None).is_some());

        // The orchestrator closes it out. Nothing has settled it yet.
        store.set_meta("goal_summary", "shipped").unwrap();
        store
            .set_meta("goal_done_at", &now_ms().to_string())
            .unwrap();

        assert_eq!(
            resume_goal(&store, &read(dir.path()), None),
            None,
            "a goal already stamped done is not an interrupted mission"
        );
        assert_eq!(
            apply_resume(&store, dir.path(), None),
            None,
            "and `up` must not brief the finished item"
        );

        // The ordinary path still settles it on the very next pass, so nothing
        // is stranded by declining.
        assert_eq!(
            advance_backlog(dir.path(), &store).unwrap(),
            AdvanceOutcome::Settled {
                settled: "b-000001".to_string()
            }
        );
    }

    /// T-12 (fifth branch) / T-21 / BACK-N09: `clean` deletes herd.db, so the
    /// item's old stamp can NEVER match again. Without the re-stamp the item
    /// would take the mismatch branch forever and be unsettleable.
    #[test]
    fn resume_restamps_the_item_so_it_settles_after_a_clean() {
        let dir = ws();
        {
            let store = crate::open_store(dir.path()).unwrap();
            store.set_goal(SUPERVISOR_ID, "the item title").unwrap();
            let mut active = item(
                "b-000001",
                "the item title",
                "the plan body",
                Status::Active,
            );
            active.started_goal_at = store.meta_timestamp("goal_set_at").unwrap();
            seed(dir.path(), vec![active]);
        }
        // `drover clean` removes the DB and its WAL siblings; backlog.yml stays.
        for suffix in ["", "-wal", "-shm"] {
            let _ =
                std::fs::remove_file(dir.path().join(".drover").join(format!("herd.db{suffix}")));
        }
        assert!(
            read(dir.path()).active().is_some(),
            "the backlog survives clean"
        );

        let store = crate::open_store(dir.path()).unwrap();
        let (id, body) = apply_resume(&store, dir.path(), None).unwrap();
        assert_eq!(id, "b-000001");
        assert_eq!(body, "the plan body");
        assert_eq!(store.goal().unwrap(), Some("the item title".to_string()));
        assert_eq!(store.goal_mode().unwrap(), "plan");
        assert_eq!(
            read(dir.path()).active().unwrap().started_goal_at,
            store.meta_timestamp("goal_set_at").unwrap(),
            "the D5a link must be re-established by the resume"
        );
        // The prod's cache is rebuilt too, or the resumed item would be
        // prodded on today's global counts.
        assert_eq!(
            store.get_meta(META_ACTIVE_ITEM).unwrap().as_deref(),
            Some("b-000001")
        );
        assert_eq!(
            store.meta_timestamp(META_ACTIVE_ITEM_SINCE).unwrap(),
            store.meta_timestamp("goal_set_at").unwrap()
        );

        // …and the item now settles normally on the next `goal done`.
        store
            .set_meta("goal_done_at", &now_ms().to_string())
            .unwrap();
        store.set_meta("goal_summary", "done and dusted").unwrap();
        assert_eq!(
            advance_backlog(dir.path(), &store).unwrap(),
            AdvanceOutcome::Settled {
                settled: "b-000001".to_string()
            }
        );
        assert_eq!(
            read(dir.path()).find("b-000001").unwrap().result.as_deref(),
            Some("done and dusted")
        );
    }

    /// BACK-F11, the common interruption: panes/supervisor killed with herd.db
    /// INTACT. The goal is still set and the item still `active`, so the
    /// pre-fix `resume_goal` declined and the fresh orchestrator was briefed
    /// with no item id and no plan body at all. The D5a ownership link is what
    /// distinguishes this from a hand-typed goal, so the resume must re-brief
    /// WITHOUT re-writing the goal or re-stamping the item.
    #[test]
    fn resume_rebriefs_an_owned_live_goal_without_rewriting_it() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        store.set_goal(SUPERVISOR_ID, "the item title").unwrap();
        store.set_goal_mode("plan").unwrap();
        let stamp = store.meta_timestamp("goal_set_at").unwrap();
        let mut active = item(
            "b-000001",
            "the item title",
            "the plan body",
            Status::Active,
        );
        active.started_goal_at = stamp;
        seed(dir.path(), vec![active]);
        store.set_meta(META_ACTIVE_ITEM, "b-000001").unwrap();
        store
            .set_meta(META_ACTIVE_ITEM_SINCE, &stamp.unwrap().to_string())
            .unwrap();

        let (id, body) = apply_resume(&store, dir.path(), None)
            .expect("an item that owns the live goal is resumable");
        assert_eq!(id, "b-000001");
        assert_eq!(body, "the plan body", "stage 6 must brief the item's plan");
        // Nothing was rewritten: same goal, same goal_set_at, same stamp.
        assert_eq!(store.goal().unwrap(), Some("the item title".to_string()));
        assert_eq!(store.meta_timestamp("goal_set_at").unwrap(), stamp);
        assert_eq!(
            read(dir.path()).active().unwrap().started_goal_at,
            stamp,
            "the D5a link is already intact; the resume must not disturb it"
        );

        // A goal the item does NOT own is still declined — a hand-typed goal
        // always wins over a resume.
        std::thread::sleep(std::time::Duration::from_millis(2));
        store.set_goal("human", "something else entirely").unwrap();
        assert_eq!(apply_resume(&store, dir.path(), None), None);
    }

    /// Finding 1, the `drover up` half: an interrupted start leaves the item
    /// `active` with no stamp, and `resume_goal`'s ownership test declines a
    /// `None` stamp exactly as the settle step's does. The heal runs before the
    /// decision, so `up` resumes the half-started mission and briefs the
    /// orchestrator with the item's id and body — instead of spawning a herd
    /// that hears only a bare goal until the first tick repairs it.
    #[test]
    fn up_resumes_a_start_that_was_interrupted_before_its_stamp() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        store.set_goal(SUPERVISOR_ID, "half started").unwrap();
        seed(
            dir.path(),
            vec![item(
                "b-000001",
                "half started",
                "the plan body",
                Status::Active,
            )],
        );

        let (id, body) = apply_resume(&store, dir.path(), None)
            .expect("an interrupted start must be resumable, not stuck");
        assert_eq!(id, "b-000001");
        assert_eq!(body, "the plan body");
        assert_eq!(
            read(dir.path()).active().unwrap().started_goal_at,
            store.meta_timestamp("goal_set_at").unwrap(),
            "and the D5a link is repaired on the way through"
        );
        assert_eq!(
            store.get_meta(META_ACTIVE_ITEM).unwrap().as_deref(),
            Some("b-000001")
        );
    }

    /// BACK-F17: the latch is persistent now, so a goal the backlog did NOT set
    /// has to re-arm it explicitly. Without that the item stays named in
    /// META_ACTIVE_ITEM, `already_prodded` stays true forever, and the new
    /// objective never gets a settle prod — a regression a supervisor restart
    /// used to heal when the latch was a process field.
    #[test]
    fn a_hand_typed_goal_re_arms_the_settle_prod_mid_item() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        crew(&store);
        seed(
            dir.path(),
            vec![item(
                "b-000001",
                "first title",
                "first body",
                Status::Pending,
            )],
        );

        let mut herder = Herder::new(dir.path(), None);
        let start = herder.tick(&store);
        assert!(
            start.iter().any(|a| a.contains("started b-000001")),
            "{start:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
        settled_task(&store, "item one's work");
        let prod = herder.tick(&store);
        assert!(prod.iter().any(|a| a.contains("SETTLED")), "{prod:?}");
        assert_eq!(
            store.get_meta(META_SETTLE_PRODDED_FOR).unwrap().as_deref(),
            Some("b-000001")
        );

        // The operator retargets by hand while the item is still active.
        std::thread::sleep(std::time::Duration::from_millis(2));
        set_goal_and_brief(&store, dir.path(), "something else", "create", None, None).unwrap();
        assert!(
            store.get_meta(META_SETTLE_PRODDED_FOR).unwrap().is_none(),
            "the latch must not survive a goal the backlog did not set"
        );
        assert!(
            store.get_meta(META_ACTIVE_ITEM).unwrap().is_none(),
            "the prod's item cache must go with the latch: a goal the backlog \
             did not set has no item, and a stale `since` points the settle \
             window at the PREVIOUS item's terminal tasks"
        );
        assert!(
            store.get_meta(META_ACTIVE_ITEM_SINCE).unwrap().is_none(),
            "the since stamp must go with the id"
        );

        settled_task(&store, "the new objective's work");
        let again = herder.tick(&store);
        assert!(
            again.iter().any(|a| a.contains("SETTLED")),
            "the new objective must still get its prod: {again:?}"
        );
    }

    /// The same guarantee at `drover up --goal`, the other unpinned BACK-F17
    /// site (Phase C residual 3): restarting with an explicit objective while
    /// `backlog.yml` still shows an item `active` and `herd.db` still carries
    /// that item's prod cache must re-arm, or the restarted herd fires the
    /// premature settle for an objective with no tasks of its own and then
    /// never prods its real one. Driven through [`retarget_goal`], the seam
    /// `up`'s `--goal` arm delegates to — `up` itself needs a tmux server.
    #[test]
    fn up_with_an_explicit_goal_re_arms_the_settle_prod_over_an_active_item() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        crew(&store);
        seed(
            dir.path(),
            vec![item(
                "b-000001",
                "first title",
                "first body",
                Status::Pending,
            )],
        );
        let mut herder = Herder::new(dir.path(), None);
        herder.tick(&store);
        std::thread::sleep(std::time::Duration::from_millis(2));
        settled_task(&store, "item one's work");
        assert!(herder.tick(&store).iter().any(|a| a.contains("SETTLED")));
        assert_eq!(
            store.get_meta(META_SETTLE_PRODDED_FOR).unwrap().as_deref(),
            Some("b-000001")
        );
        // The interrupted-start record too: a restart must not leave one
        // behind for the heal to act on under a goal the operator retargeted.
        store.set_meta(META_STARTING_ITEM, "b-000001").unwrap();
        store
            .set_meta("goal_done_at", &now_ms().to_string())
            .unwrap();
        store.set_meta("goal_summary", "half done").unwrap();

        std::thread::sleep(std::time::Duration::from_millis(2));
        retarget_goal(&store, "a restart with a new objective").unwrap();

        assert_eq!(
            store.goal().unwrap().as_deref(),
            Some("a restart with a new objective")
        );
        assert!(
            store.meta_timestamp("goal_done_at").unwrap().is_none(),
            "the clears come first, or a concurrently ticking pass reads \
             'finished mission' and starts an item straight over the new goal"
        );
        assert!(store.get_meta("goal_summary").unwrap().is_none());
        for key in [
            META_SETTLE_PRODDED_FOR,
            META_ACTIVE_ITEM,
            META_ACTIVE_ITEM_SINCE,
            META_STARTING_ITEM,
        ] {
            assert!(
                store.get_meta(key).unwrap().is_none(),
                "`up --goal` must re-arm the prod (BACK-F17): {key} survived"
            );
        }

        settled_task(&store, "the new objective's work");
        assert!(
            herder.tick(&store).iter().any(|a| a.contains("SETTLED")),
            "the restarted objective must still get its own prod"
        );
    }

    /// T-07e / BACK-N02: a hand-typed goal must revert the prod to pre-P4a
    /// semantics — global counts and the PROCESS latch. If the item cache
    /// survives the retarget, the latch stays `meta[settle_prodded_for] =
    /// b-000001` instead, which no restart can clear, so a restarted supervisor
    /// never re-prods the hand-typed objective.
    #[test]
    fn a_hand_typed_goal_reverts_the_prod_to_the_process_latch() {
        let dir = ws();
        let store = crate::open_store(dir.path()).unwrap();
        crew(&store);
        seed(
            dir.path(),
            vec![item(
                "b-000001",
                "first title",
                "first body",
                Status::Pending,
            )],
        );

        let mut herder = Herder::new(dir.path(), None);
        herder.tick(&store);
        std::thread::sleep(std::time::Duration::from_millis(2));
        settled_task(&store, "item one's work");
        assert!(herder.tick(&store).iter().any(|a| a.contains("SETTLED")));

        // Retarget by hand, then let the prod fire for the new objective.
        std::thread::sleep(std::time::Duration::from_millis(2));
        set_goal_and_brief(&store, dir.path(), "something else", "create", None, None).unwrap();
        settled_task(&store, "the new objective's work");
        assert!(herder.tick(&store).iter().any(|a| a.contains("SETTLED")));
        assert!(
            store.get_meta(META_SETTLE_PRODDED_FOR).unwrap().is_none(),
            "with no active item the meta latch must never be written"
        );

        // A fresh supervisor process re-prods, exactly as pre-P4a (BACK-N02).
        let mut restarted = Herder::new(dir.path(), None);
        assert!(
            restarted.tick(&store).iter().any(|a| a.contains("SETTLED")),
            "a restarted supervisor must re-prod a hand-typed goal"
        );
    }
}
