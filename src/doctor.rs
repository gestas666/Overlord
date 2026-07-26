//! Herd-state checks for `drover doctor --herd` (P5).
//!
//! Every check asserts against the engine's OWN predicate — `task_blockers`
//! delegates to `unsatisfied_deps`, the exact SQL the scheduler reads — rather
//! than a second copy that could drift. The module therefore uses only the
//! public `Store` API: no new `Store` methods, no raw SQL outside tests. The
//! N+1 reads are irrelevant for a one-shot diagnostic.
//!
//! `Fail` means "drover's own rules say this state is impossible" and decides
//! the exit code. `Warn` means "untidy, reachable through a supported verb,
//! self-healing or operator-caused" and never affects it. That line is the
//! honest reading of D2 — assert only what is true no matter what any model
//! does — and it is why WIP=1 and the archived-lease check ship as advisories:
//! both are produced by first-class, doctrine-blessed operator verbs.

use anyhow::Result;
use std::path::Path;

use crate::store::{Store, TASK_CLAIMED, TASK_QUEUED, TASK_REVIEW};
use crate::util::{fmt_rfc3339, now_ms};

/// Severity decides the exit code, not just the printed prefix (§4b).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HerdSeverity {
    Warn,
    Fail,
}

/// One herd-state check. `ok` and every `violations` entry carry the PAYLOAD
/// ONLY — `cmd_doctor` adds the `OK:`/`WARN:`/`FAIL:` prefix. (This differs
/// from the `setup::diagnose_templates_for_platforms` precedent, whose strings
/// are self-prefixed.) `name` is a stable identifier for tests and docs; it is
/// never printed.
#[derive(Debug)]
pub struct HerdCheck {
    pub name: &'static str,
    pub severity: HerdSeverity,
    pub ok: String,
    pub violations: Vec<String>,
}

/// Every herd-state check, in a fixed order. `Ok` even when checks are
/// violated — only an I/O failure is an `Err`.
pub fn herd_checks(store: &Store) -> Result<Vec<HerdCheck>> {
    Ok(vec![
        check_started_work_ready(store)?,
        check_agent_wip(store)?,
        check_archived_live_lease(store)?,
        check_routed_wedge(store)?,
        check_dep_cycles(store)?,
    ])
}

/// (1) FAIL — no task in `claimed`/`review` has an unsatisfied prerequisite.
///
/// Genuinely impossible: `claim_task` proves readiness twice — under the write
/// lock (`store.rs:1897-1903`) and again in the guarded UPDATE (`:1907-1918`,
/// the `2ae806f` CRITICAL fix) — `review` is reachable only *through* `claimed`
/// (`finish_task` requires it), and `add_task_dep` refuses a non-`queued`
/// dependent. This is the permanent regression guard for the P4f race.
fn check_started_work_ready(store: &Store) -> Result<HerdCheck> {
    let mut violations = Vec::new();
    for task in store.list_tasks(None, None)? {
        if task.status != TASK_CLAIMED && task.status != TASK_REVIEW {
            continue;
        }
        let blockers = store.task_blockers(&task.id)?;
        if !blockers.is_empty() {
            violations.push(format!(
                "task {} is {} but blocked on {}",
                task.id,
                task.status,
                blockers.join(", ")
            ));
        }
    }
    Ok(HerdCheck {
        name: "started-work-ready",
        severity: HerdSeverity::Fail,
        ok: "no started task has an unsatisfied prerequisite".to_string(),
        violations,
    })
}

/// (2) WARN — no agent holds two open (`queued`|`claimed`) tasks.
///
/// C8: WIP=1 binds only the auto-dispatch ACQUISITION path — `dispatch_ready`'s
/// CAS (`store.rs:1465-1475`) and `idle_agents` (`:957-973`), both documented as
/// auto-assignment eligibility. `create_task_with_deps`, `claim_task` and
/// `requeue_task` never inspect the assignee's load, and `orchestrator.md:22`
/// *instructs* the pinned form. Asserting this would exit non-zero on a
/// doctrine-sanctioned herd, so it is a health signal, not an invariant.
/// `review` is excluded on purpose — the two eligibility predicates above count
/// only `queued`|`claimed`.
fn check_agent_wip(store: &Store) -> Result<HerdCheck> {
    let mut violations = Vec::new();
    for agent in store.list_agents(true)? {
        let open: Vec<String> = store
            .list_tasks(Some(&agent.id), None)?
            .into_iter()
            .filter(|t| t.status == TASK_QUEUED || t.status == TASK_CLAIMED)
            .map(|t| t.id)
            .collect();
        if open.len() > 1 {
            violations.push(format!(
                "agent {} holds {} open tasks (WIP=1 is a dispatch policy, not a rule): {}",
                agent.id,
                open.len(),
                open.join(", ")
            ));
        }
    }
    Ok(HerdCheck {
        name: "agent-wip",
        severity: HerdSeverity::Warn,
        ok: "no agent holds more than one open task".to_string(),
        violations,
    })
}

/// (3) WARN — no live lease on an archived agent.
///
/// C9: an archived agent holding a live lease is a task nothing can act on —
/// the owner is gone and every reclaim path waits for the lease to expire.
///
/// **P7 narrowed how this is reached, and deliberately did not retire it.**
/// `drover leave` used to be the headline producer; `main.rs:cmd_leave` now goes
/// through `store.rs:Store::retire_agent`, which archives and reclaims in one
/// transaction, so that route is closed. What remains is
/// `herd.rs:Herder::respawn`'s archive-then-spawn window: it archives with
/// `store.rs:Store::unregister_agent` — untouched by P7, because the SAME agent
/// id is coming straight back and its in-flight task must be left alone — and
/// only then spawns the replacement pane. A respawn that never rejoins leaves
/// exactly this state until the lease expires (15 min, `store.rs:TASK_LEASE_MS`),
/// which is why the check stays a WARN and self-heals.
///
/// Richer than the neighbouring orphan advisory — a LIVE lease, not merely a
/// held task — and strictly narrower than it, not a generalisation (C4): a
/// `queued`/`review` task on an archived agent has no lease at all.
fn check_archived_live_lease(store: &Store) -> Result<HerdCheck> {
    let now = now_ms();
    let mut violations = Vec::new();
    for agent in store.list_agents(true)? {
        if agent.status != "archived" {
            continue;
        }
        for task in store.list_tasks(Some(&agent.id), None)? {
            match task.lease_expires_at {
                Some(expires) if expires > now => violations.push(format!(
                    "archived agent {} holds a live lease on {} — no reclaim until {}",
                    agent.id,
                    task.id,
                    fmt_rfc3339(expires)
                )),
                _ => {}
            }
        }
    }
    Ok(HerdCheck {
        name: "archived-live-lease",
        severity: HerdSeverity::Warn,
        ok: "no archived agent holds a live lease".to_string(),
        violations,
    })
}

/// (4) FAIL — no ROUTED task is simultaneously assigned and blocked.
///
/// The exact P4F-I2 wedge (`2ae806f`): `dispatchable_tasks` requires
/// `assigned_to IS NULL`, so once a dispatched pooled task is blocked it leaves
/// the frontier for good, and the dispatch-pass reclaim only fires for a STALE
/// assignee — meanwhile it holds a live agent's WIP slot. Invisible on every
/// surface drover has.
///
/// Scoped `target_role IS NOT NULL` because a **pinned** assigned-and-blocked
/// task is legal (`store.rs:3285-3293` asserts it) — the assignee IS the
/// operator's routing choice. Scoped to `queued` because that is what the wedge
/// *is*: `claimed`/`review` + blocked is check (1)'s FAIL, and `done`/
/// `cancelled` are terminal and out of the frontier. The two checks together
/// cover every non-terminal status with no gap and no overlap.
///
/// `add_task_dep` already re-pools such a task inside its own write transaction
/// (`store.rs:1701-1715`); D14 closed the one remaining writer,
/// `requeue_task --to`. This check is the standing proof that both hold.
fn check_routed_wedge(store: &Store) -> Result<HerdCheck> {
    let mut violations = Vec::new();
    for task in store.list_tasks(None, Some(TASK_QUEUED))? {
        if task.target_role.is_none() {
            continue;
        }
        let Some(agent) = task.assigned_to.as_deref() else {
            continue;
        };
        let blockers = store.task_blockers(&task.id)?;
        // The row and its edges are two separate autocommit reads, so a
        // concurrent `task block` landing between them would otherwise make a
        // FAIL-tier check fire on a herd that is legal at every instant — the
        // exact failure mode C8/C9 exist to prevent. Re-read and only report a
        // state that is still simultaneously routed, assigned and queued.
        if !blockers.is_empty() {
            match store.get_task(&task.id)? {
                Some(fresh)
                    if fresh.target_role.is_some()
                        && fresh.assigned_to.is_some()
                        && fresh.status == TASK_QUEUED => {}
                _ => continue,
            }
            violations.push(format!(
                "routed task {} is assigned to {} but blocked on {} — wedged out of the dispatch frontier",
                task.id,
                agent,
                blockers.join(", ")
            ));
        }
    }
    Ok(HerdCheck {
        name: "routed-wedge",
        severity: HerdSeverity::Fail,
        ok: "no routed task is both assigned and blocked".to_string(),
        violations,
    })
}

/// (5) FAIL — no cycle in `task_deps`.
///
/// **Honest caveat: unreachable through the API, so this is an `fsck`-style
/// corruption detector, not a regression guard.** At task birth cycles were
/// impossible by construction (edges only ever pointed newer → older); P4f's
/// post-hoc editing can close one, and `add_task_dep` refuses it inside the
/// write transaction. This is the standing proof.
///
/// C5: no whole-graph detector existed to reuse — `dep_cycle_path` answers a
/// hypothetical about ONE candidate edge. New iterative three-colour DFS.
fn check_dep_cycles(store: &Store) -> Result<HerdCheck> {
    let mut violations = Vec::new();
    for cycle in find_cycles(&store.all_task_deps()?) {
        violations.push(format!(
            "dependency cycle (each task depends on the next): {} → {}",
            cycle.join(" → "),
            cycle[0]
        ));
    }
    Ok(HerdCheck {
        name: "dep-cycles",
        severity: HerdSeverity::Fail,
        ok: "no dependency cycles".to_string(),
        violations,
    })
}

/// Cycles in a `(dependent, prerequisite)` edge list — `.0` depends on `.1` —
/// each reported ONCE by its canonical rotation, so one cycle is not reported
/// once per member.
///
/// **Not an exhaustive enumeration, deliberately.** This reports one cycle per
/// DFS back edge, which is at least one per cyclic component but fewer than the
/// elementary cycles a graph can hold: a cycle closing into an already-finished
/// (black) node is not surfaced. The FAIL verdict is therefore sound — a cyclic
/// graph always produces at least one violation — while the repair inventory
/// may be partial, so re-run after fixing what is reported. Exhaustive
/// enumeration is exponential and this is a one-shot diagnostic.
///
/// Iterative three-colour DFS with an explicit stack, never recursion: a corrupt
/// graph could be arbitrarily deep and a stack overflow is not a diagnostic.
/// White (0) = unvisited, grey (1) = on the current path, black (2) = finished;
/// an edge into a grey node is a back edge, and the cycle is the tail of the
/// current path from that node onward.
fn find_cycles(edges: &[(String, String)]) -> Vec<Vec<String>> {
    use std::collections::{BTreeMap, BTreeSet};

    let mut adj: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (dependent, prereq) in edges {
        adj.entry(dependent.as_str())
            .or_default()
            .push(prereq.as_str());
        adj.entry(prereq.as_str()).or_default();
    }

    let mut color: BTreeMap<&str, u8> = adj.keys().map(|k| (*k, 0u8)).collect();
    let mut found: BTreeSet<Vec<String>> = BTreeSet::new();

    for root in adj.keys().copied().collect::<Vec<&str>>() {
        if color[root] != 0 {
            continue;
        }
        color.insert(root, 1);
        // (node, index of the next child to visit)
        let mut stack: Vec<(&str, usize)> = vec![(root, 0)];
        let mut path: Vec<&str> = vec![root];
        while let Some((node, child_idx)) = stack.pop() {
            let children = &adj[node];
            if child_idx >= children.len() {
                color.insert(node, 2);
                path.pop();
                continue;
            }
            stack.push((node, child_idx + 1));
            let next = children[child_idx];
            match color[next] {
                0 => {
                    color.insert(next, 1);
                    path.push(next);
                    stack.push((next, 0));
                }
                1 => {
                    if let Some(start) = path.iter().position(|n| *n == next) {
                        found.insert(canonical_rotation(&path[start..]));
                    }
                }
                _ => {}
            }
        }
    }

    found.into_iter().collect()
}

/// The same cycle reached from different entry points must read as ONE cycle:
/// rotate so the smallest id comes first.
fn canonical_rotation(cycle: &[&str]) -> Vec<String> {
    if cycle.is_empty() {
        return Vec::new();
    }
    let mut start = 0;
    for (i, id) in cycle.iter().enumerate() {
        if *id < cycle[start] {
            start = i;
        }
    }
    cycle[start..]
        .iter()
        .chain(&cycle[..start])
        .map(|s| s.to_string())
        .collect()
}

/// An `.drover/roles/<builtin>.md` on disk that differs from THIS binary's
/// builtin brief (P6 spec §6.5). The workspace analogue of
/// `setup::diagnose_templates_for_platforms`: the same staleness question, asked
/// of the doctrine the models actually read.
///
/// PAYLOAD ONLY — `cmd_doctor` adds the `WARN:` prefix, as it does for
/// `herd_checks`.
///
/// **`WARN`, always.** drover cannot distinguish "customized on purpose" from
/// "predates the upgrade", and customization is a documented, first-class
/// feature (`README.md:293`). Per the doctrine P5 established — a check that can
/// fire on a herd which followed drover's own doctrine is not an invariant — the
/// wording must state BOTH possibilities, and this never touches the exit code.
///
/// **Infallible on purpose.** A `?` here would move the exit code through the
/// `Err` channel, which the severity tier does not govern. A brief that exists
/// but cannot be read (permissions, invalid UTF-8) is reported as drift naming
/// the role; a MISSING brief is silent, because an un-inited workspace
/// legitimately has none and `roles::load_role` falls back to the builtin.
pub fn brief_drift(workspace: &Path) -> Vec<String> {
    let roles_dir = workspace.join(".drover").join("roles");
    let mut drifted = Vec::new();
    for role in crate::roles::BUILTIN_ROLES {
        let path = roles_dir.join(format!("{role}.md"));
        if !path.exists() {
            continue;
        }
        let Some(builtin) = crate::roles::default_role_prompt(role) else {
            continue;
        };
        // Trailing whitespace trimmed on both sides: a cosmetic newline is not
        // drift. `.ok()` — an unreadable file reads as drift, never as an error.
        let matches_builtin = std::fs::read_to_string(&path)
            .ok()
            .is_some_and(|on_disk| on_disk.trim_end() == builtin.trim_end());
        if !matches_builtin {
            drifted.push(format!(
                "on-disk brief .drover/roles/{role}.md differs from this binary's builtin \
                 — customized on purpose, or left behind by an upgrade. \
                 `drover init --refresh-roles` restores the shipped text for ALL five \
                 builtin roles and OVERWRITES any customization, so diff first if you \
                 meant to keep yours; advisory only, this never affects the exit code."
            ));
        }
    }
    drifted
}

#[cfg(test)]
mod doctor_tests {
    use super::*;
    use crate::store::TASK_CLAIMED;

    /// A tmp store PLUS its path, because several checks guard states the API
    /// refuses to create — those are manufactured through a second rusqlite
    /// connection on the same WAL file (the proven idiom, herd.rs:2619-2632).
    fn doctor_env() -> (Store, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("drover-doctor-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("herd.db");
        let s = Store::open(&path).unwrap();
        for (id, role) in [
            ("orchestrator", "orchestrator"),
            ("w1", "worker"),
            ("w2", "worker"),
        ] {
            s.register_agent_unique(id, Some(role), None, None).unwrap();
        }
        (s, path)
    }

    fn find<'a>(checks: &'a [HerdCheck], name: &str) -> &'a HerdCheck {
        checks
            .iter()
            .find(|c| c.name == name)
            .unwrap_or_else(|| panic!("no check named {name}"))
    }

    #[test]
    fn started_work_ready_holds_on_a_clean_herd() {
        let (s, _path) = doctor_env();
        let checks = herd_checks(&s).unwrap();
        let c = find(&checks, "started-work-ready");
        assert_eq!(c.severity, HerdSeverity::Fail);
        assert!(c.violations.is_empty(), "clean herd: {:?}", c.violations);
    }

    /// (1) FAIL — the permanent regression guard for the P4f CRITICAL race
    /// (2ae806f): a `task block` committing mid-claim let a BLOCKED task reach
    /// `claimed`, handing a worker the work the operator had just forbidden.
    /// Unreachable through the API — claim_task proves readiness twice — so the
    /// illegal state is forced with raw SQL.
    #[test]
    fn started_work_ready_catches_a_claimed_task_with_an_unsatisfied_prereq() {
        let (s, path) = doctor_env();
        let prereq = s
            .create_task("orchestrator", "w1", "prereq", "b", 1)
            .unwrap();
        let blocked = s
            .create_task_with_deps(
                "orchestrator",
                "w2",
                "blocked",
                "b",
                1,
                std::slice::from_ref(&prereq),
            )
            .unwrap();

        // claim_task would refuse this, so force it through a second connection.
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute(
                "UPDATE tasks SET status = ?1 WHERE id = ?2",
                rusqlite::params![TASK_CLAIMED, blocked],
            )
            .unwrap();

        let checks = herd_checks(&s).unwrap();
        let c = find(&checks, "started-work-ready");
        assert_eq!(c.violations.len(), 1, "{:?}", c.violations);
        assert!(
            c.violations[0].contains(&blocked) && c.violations[0].contains(&prereq),
            "the violation names both the task and its blocker: {}",
            c.violations[0]
        );
    }

    /// A QUEUED blocked task is the normal, legal resting state of a dependent —
    /// a naively-written check that ignored status would fail the whole herd on it.
    #[test]
    fn started_work_ready_ignores_a_queued_blocked_task() {
        let (s, _path) = doctor_env();
        let prereq = s
            .create_task("orchestrator", "w1", "prereq", "b", 1)
            .unwrap();
        s.create_task_with_deps("orchestrator", "w2", "blocked", "b", 1, &[prereq])
            .unwrap();

        let checks = herd_checks(&s).unwrap();
        assert!(find(&checks, "started-work-ready").violations.is_empty());
    }

    /// THE HOLDS-CASE THAT MATTERS: a claimed task whose prerequisites are all
    /// `done` is the single most common state of a healthy herd with work in
    /// flight. Without this test, dropping the `if !blockers.is_empty()` guard
    /// leaves the whole suite green while making `doctor --herd` exit non-zero
    /// on every working herd — a FAIL-tier check that fires on success is worse
    /// than no check at all.
    #[test]
    fn started_work_ready_ignores_a_claimed_task_whose_prereqs_are_done() {
        let (s, _path) = doctor_env();
        let prereq = s
            .create_task("orchestrator", "w1", "prereq", "b", 1)
            .unwrap();
        s.claim_task("w1", &prereq).unwrap();
        s.finish_task("w1", &prereq, "done").unwrap();
        s.pass_task("orchestrator", &prereq, None).unwrap();

        let dependent = s
            .create_task_with_deps(
                "orchestrator",
                "w2",
                "dependent",
                "b",
                1,
                std::slice::from_ref(&prereq),
            )
            .unwrap();
        s.claim_task("w2", &dependent).unwrap();

        let checks = herd_checks(&s).unwrap();
        assert!(
            find(&checks, "started-work-ready").violations.is_empty(),
            "a claimed task with satisfied prereqs is the normal healthy state"
        );
    }

    /// C8 — the single most important regression guard in this module. WIP=1 is
    /// an auto-dispatch ELIGIBILITY POLICY, guarded only on the acquisition path
    /// (dispatch_ready's CAS, idle_agents). Pinned `task create` is unguarded
    /// and orchestrator.md INSTRUCTS it. So two open tasks on one agent must
    /// WARN, and must never affect the exit code.
    #[test]
    fn agent_wip_warns_on_two_pinned_open_tasks_and_stays_advisory() {
        let (s, _path) = doctor_env();
        let a = s.create_task("orchestrator", "w1", "one", "b", 1).unwrap();
        let b = s.create_task("orchestrator", "w1", "two", "b", 1).unwrap();

        let checks = herd_checks(&s).unwrap();
        let c = find(&checks, "agent-wip");
        assert_eq!(
            c.severity,
            HerdSeverity::Warn,
            "C8: WIP=1 is a dispatch policy, not a store invariant"
        );
        assert_eq!(c.violations.len(), 1, "{:?}", c.violations);
        assert!(
            c.violations[0].contains(&a) && c.violations[0].contains(&b),
            "the violation names the offending tasks: {}",
            c.violations[0]
        );
        assert!(
            checks
                .iter()
                .filter(|k| k.severity == HerdSeverity::Fail)
                .all(|k| k.violations.is_empty()),
            "a WARN state must leave every FAIL-tier check clean"
        );
    }

    /// `review` is deliberately NOT "open": dispatch_ready and idle_agents both
    /// count only `queued`|`claimed`, so a review+queued pair is one open task.
    #[test]
    fn agent_wip_does_not_count_a_task_in_review() {
        let (s, _path) = doctor_env();
        let in_review = s.create_task("orchestrator", "w1", "one", "b", 1).unwrap();
        s.claim_task("w1", &in_review).unwrap();
        s.finish_task("w1", &in_review, "done").unwrap();
        s.create_task("orchestrator", "w1", "two", "b", 1).unwrap();

        let checks = herd_checks(&s).unwrap();
        assert!(find(&checks, "agent-wip").violations.is_empty());
    }

    /// C9, INVERTED by P7. `drover leave` used to be the check's headline
    /// producer: it archived an agent and left its `claimed` task holding a live
    /// 15-minute lease. `Store::retire_agent` (what `main.rs:cmd_leave` calls
    /// now) archives and reclaims in one transaction, so the state it used to
    /// create is gone — this test is the bite-proof of that, from the doctor's
    /// side. The check itself is NOT dead; see
    /// `archived_live_lease_warns_inside_a_respawn_archive_window`.
    #[test]
    fn archived_live_lease_is_silent_after_a_plain_drover_leave() {
        let (s, _path) = doctor_env();
        let id = s.create_task("orchestrator", "w1", "work", "b", 1).unwrap();
        s.claim_task("w1", &id).unwrap();
        s.retire_agent("w1").unwrap();

        let checks = herd_checks(&s).unwrap();
        assert!(
            find(&checks, "archived-live-lease").violations.is_empty(),
            "a retired agent's lease is released with it: {:?}",
            find(&checks, "archived-live-lease").violations
        );
        assert_eq!(
            s.get_task(&id).unwrap().unwrap().lease_expires_at,
            None,
            "and the reason is the cleared lease, not a check that stopped looking"
        );
    }

    /// …and the check survives its old producer, which is the whole reason P7
    /// kept it. `Herder::respawn` archives with `store.unregister_agent` — the
    /// call reproduced verbatim here — and only THEN spawns the replacement
    /// pane, so between those two statements an archived agent really does hold
    /// a live lease. (`respawn` itself spawns real processes and sleeps for
    /// minutes, so the state is reached through the store call it makes rather
    /// than through `respawn`.) Without this test the check would be dead code
    /// masquerading as an invariant.
    #[test]
    fn archived_live_lease_warns_inside_a_respawn_archive_window() {
        let (s, _path) = doctor_env();
        let id = s.create_task("orchestrator", "w1", "work", "b", 1).unwrap();
        s.claim_task("w1", &id).unwrap();
        s.unregister_agent("w1").unwrap();

        let checks = herd_checks(&s).unwrap();
        let c = find(&checks, "archived-live-lease");
        assert_eq!(c.severity, HerdSeverity::Warn);
        assert_eq!(c.violations.len(), 1, "{:?}", c.violations);
        assert!(
            c.violations[0].contains("w1") && c.violations[0].contains(&id),
            "names the agent and the leased task: {}",
            c.violations[0]
        );
    }

    /// THE HOLDS-CASE THAT MATTERS for check (3): an ACTIVE agent holding a
    /// live lease on the task it is working is the steady state of every
    /// working herd. Without this test the `status != "archived"` guard can be
    /// deleted with the suite still green, and `doctor --herd` would then emit
    /// `archived agent w1 holds a live lease on ...` — a factually false
    /// advisory — for every worker with work in flight, on every run.
    #[test]
    fn archived_live_lease_ignores_an_active_agent_holding_its_own_lease() {
        let (s, _path) = doctor_env();
        let id = s.create_task("orchestrator", "w1", "work", "b", 1).unwrap();
        s.claim_task("w1", &id).unwrap();
        // Deliberately NO unregister_agent: w1 stays `active`.

        let checks = herd_checks(&s).unwrap();
        assert!(
            find(&checks, "archived-live-lease").violations.is_empty(),
            "an active agent's own live lease is the normal healthy state"
        );
    }

    /// The other half of C4's "a LIVE lease, not merely a held task": once the
    /// 15-minute lease has expired the reclaim paths can see the task again, so
    /// the state has self-healed and the advisory must fall silent. Expiry
    /// cannot be reached in-test by waiting, so the lease is backdated through
    /// a second connection.
    ///
    /// P7 note — this test still covers the expired branch for the reason it was
    /// written, NOT by accident: it archives with `unregister_agent`, the
    /// respawn-shaped call P7 left alone, so there is still a real lease to
    /// backdate. Re-pointing it at `retire_agent` would make it pass vacuously
    /// (no lease to expire), which is why it was not re-pointed.
    #[test]
    fn archived_live_lease_ignores_an_expired_lease() {
        let (s, path) = doctor_env();
        let id = s.create_task("orchestrator", "w1", "work", "b", 1).unwrap();
        s.claim_task("w1", &id).unwrap();
        s.unregister_agent("w1").unwrap();

        rusqlite::Connection::open(&path)
            .unwrap()
            .execute(
                "UPDATE tasks SET lease_expires_at = ?1 WHERE id = ?2",
                rusqlite::params![now_ms() - 1, id],
            )
            .unwrap();

        let checks = herd_checks(&s).unwrap();
        assert!(
            find(&checks, "archived-live-lease").violations.is_empty(),
            "an expired lease has already self-healed — nothing to advise"
        );
    }

    /// An archived agent holding a QUEUED task has `lease_expires_at IS NULL` —
    /// that is the neighbouring orphan advisory's business, not this check's.
    /// This is why (3) is strictly NARROWER than the "archived agent … still
    /// holds" advisory in `main.rs:cmd_doctor`, not a generalisation of it (C4).
    #[test]
    fn archived_live_lease_ignores_an_unclaimed_task() {
        let (s, _path) = doctor_env();
        s.create_task("orchestrator", "w1", "work", "b", 1).unwrap();
        s.unregister_agent("w1").unwrap();

        let checks = herd_checks(&s).unwrap();
        assert!(find(&checks, "archived-live-lease").violations.is_empty());
    }

    /// (4) FAIL — the P4F-I2 wedge (fixed in 2ae806f), invisible on every
    /// surface. A routed task that is queued, assigned AND blocked is excluded
    /// from `dispatchable_tasks` (which needs `assigned_to IS NULL`) while
    /// reclaim fires only for a STALE assignee — so it leaves the frontier for
    /// good and leaks the agent's WIP slot. `add_task_dep` now re-pools such a
    /// task in the same transaction, so the state is forced with raw SQL.
    #[test]
    fn routed_wedge_catches_an_assigned_blocked_routed_task() {
        let (s, path) = doctor_env();
        let prereq = s
            .create_task("orchestrator", "w1", "prereq", "b", 1)
            .unwrap();
        let routed = s
            .create_pooled_task_with_deps(
                "orchestrator",
                "worker",
                "routed",
                "b",
                1,
                std::slice::from_ref(&prereq),
            )
            .unwrap();

        // A blocked pooled task is never dispatched, and add_task_dep re-pools an
        // already-dispatched one — so plant the assignee directly.
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute(
                "UPDATE tasks SET assigned_to = 'w2' WHERE id = ?1",
                rusqlite::params![routed],
            )
            .unwrap();

        let checks = herd_checks(&s).unwrap();
        let c = find(&checks, "routed-wedge");
        assert_eq!(c.severity, HerdSeverity::Fail);
        assert_eq!(c.violations.len(), 1, "{:?}", c.violations);
        assert!(
            c.violations[0].contains(&routed)
                && c.violations[0].contains("w2")
                && c.violations[0].contains(&prereq),
            "names the task, its assignee and its blocker: {}",
            c.violations[0]
        );
    }

    /// A PINNED assigned-and-blocked task is entirely legal — that is the normal
    /// shape of `task create <agent> --after <id>`, and a shipped store test
    /// asserts it. A naively-written check that omitted the `target_role`
    /// scope would fail every ordinary herd.
    #[test]
    fn routed_wedge_ignores_a_pinned_assigned_blocked_task() {
        let (s, _path) = doctor_env();
        let prereq = s
            .create_task("orchestrator", "w1", "prereq", "b", 1)
            .unwrap();
        s.create_task_with_deps("orchestrator", "w2", "pinned", "b", 1, &[prereq])
            .unwrap();

        let checks = herd_checks(&s).unwrap();
        assert!(find(&checks, "routed-wedge").violations.is_empty());
    }

    /// THE HOLDS-CASE THAT MATTERS: a freshly dispatched pooled task is routed
    /// AND assigned AND queued — everything (4) looks for except blocked. It is
    /// the steady state of every working auto-dispatch herd. Without this test,
    /// dropping the `if !blockers.is_empty()` guard leaves the suite green while
    /// `doctor --herd` exits non-zero the moment drover dispatches anything.
    #[test]
    fn routed_wedge_ignores_a_freshly_dispatched_pooled_task() {
        let (s, _path) = doctor_env();
        let id = s
            .create_pooled_task_with_deps("orchestrator", "worker", "routed", "b", 1, &[])
            .unwrap();
        assert!(s.dispatch_ready(&id, "w1").unwrap(), "guarded assign to w1");

        let t = s.get_task(&id).unwrap().unwrap();
        assert_eq!(t.target_role.as_deref(), Some("worker"), "still routed");
        assert_eq!(t.assigned_to.as_deref(), Some("w1"), "and assigned");
        assert_eq!(t.status, TASK_QUEUED, "and still queued");

        let checks = herd_checks(&s).unwrap();
        assert!(
            find(&checks, "routed-wedge").violations.is_empty(),
            "a dispatched pooled task is not a wedge — it is the whole point"
        );
    }

    /// D14's payoff: `requeue --to` clears `target_role`, so the one supported
    /// operator verb that could otherwise produce (4)'s state now produces a
    /// plain pinned task instead. Without D14 this check could not be a FAIL.
    #[test]
    fn routed_wedge_stays_silent_after_a_requeue_to_an_agent() {
        let (s, _path) = doctor_env();
        let prereq = s
            .create_task("orchestrator", "w1", "prereq", "b", 1)
            .unwrap();
        let routed = s
            .create_pooled_task_with_deps("orchestrator", "worker", "routed", "b", 1, &[prereq])
            .unwrap();

        s.requeue_task(&routed, Some("w2")).unwrap();

        let t = s.get_task(&routed).unwrap().unwrap();
        assert_eq!(t.target_role, None, "D14: an explicit --to is a pin");
        assert_eq!(t.assigned_to.as_deref(), Some("w2"));

        let checks = herd_checks(&s).unwrap();
        assert!(
            find(&checks, "routed-wedge").violations.is_empty(),
            "a pinned assigned-and-blocked task is legal"
        );
    }

    #[test]
    fn dep_cycles_holds_on_an_acyclic_graph() {
        let (s, _path) = doctor_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let b = s
            .create_task_with_deps("orchestrator", "w1", "b", "b", 1, std::slice::from_ref(&a))
            .unwrap();
        s.create_task_with_deps("orchestrator", "w2", "c", "b", 1, &[b])
            .unwrap();

        let checks = herd_checks(&s).unwrap();
        let c = find(&checks, "dep-cycles");
        assert_eq!(c.severity, HerdSeverity::Fail);
        assert!(c.violations.is_empty(), "{:?}", c.violations);
    }

    /// TWO DISJOINT cycles, each reported exactly ONCE. A DFS that reported a
    /// cycle per entry point would emit each of these three (and two) times.
    /// `add_task_dep` refuses cycles, so the edges go in with raw SQL — this is
    /// an fsck-class corruption detector, not a regression guard.
    #[test]
    fn dep_cycles_reports_two_disjoint_cycles_once_each() {
        let (s, path) = doctor_env();
        let ids: Vec<String> = ["a", "b", "c", "d", "e"]
            .iter()
            .map(|t| s.create_task("orchestrator", "w1", t, "b", 1).unwrap())
            .collect();

        let raw = rusqlite::Connection::open(&path).unwrap();
        // a -> b -> c -> a  and  d -> e -> d   (arrow = "depends on")
        for (dependent, prereq) in [(0, 1), (1, 2), (2, 0), (3, 4), (4, 3)] {
            raw.execute(
                "INSERT INTO task_deps (task_id, depends_on_id) VALUES (?1, ?2)",
                rusqlite::params![ids[dependent], ids[prereq]],
            )
            .unwrap();
        }
        drop(raw);

        let checks = herd_checks(&s).unwrap();
        let c = find(&checks, "dep-cycles");
        assert_eq!(
            c.violations.len(),
            2,
            "one line per cycle, not one per member: {:?}",
            c.violations
        );
        assert!(
            c.violations
                .iter()
                .all(|v| v.contains("depends on the next")),
            "the message must say which way the arrow points: {:?}",
            c.violations
        );
        let three = c
            .violations
            .iter()
            .find(|v| v.contains(&ids[2]))
            .expect("the three-cycle is reported");
        // Rendered as a closed chain: the entry id appears at both ends.
        assert_eq!(
            three.matches(" → ").count(),
            3,
            "a 3-cycle renders as x → y → z → x: {three}"
        );
    }

    /// A self-edge is refused by `add_task_dep`, but a corrupt db can hold one
    /// and the walk must terminate rather than spin.
    #[test]
    fn dep_cycles_handles_a_self_edge() {
        let (s, path) = doctor_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute(
                "INSERT INTO task_deps (task_id, depends_on_id) VALUES (?1, ?1)",
                rusqlite::params![a],
            )
            .unwrap();

        let checks = herd_checks(&s).unwrap();
        assert_eq!(find(&checks, "dep-cycles").violations.len(), 1);
    }

    /// The two silences the CLI tests cannot see: a workspace with NO briefs on
    /// disk (never inited, or inited before role files existed) and a brief that
    /// differs only in trailing whitespace. Both must produce nothing — an
    /// advisory that fires on a workspace nobody touched is noise, and noise is
    /// how a WARN tier gets ignored.
    #[test]
    fn brief_drift_is_silent_on_missing_briefs_and_cosmetic_whitespace() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(
            brief_drift(tmp.path()).is_empty(),
            "no .drover/roles at all"
        );

        let roles = tmp.path().join(".drover").join("roles");
        std::fs::create_dir_all(&roles).unwrap();
        assert!(brief_drift(tmp.path()).is_empty(), "empty roles dir");

        let builtin = crate::roles::default_role_prompt("worker").unwrap();
        std::fs::write(roles.join("worker.md"), format!("{builtin}\n\n")).unwrap();
        assert!(
            brief_drift(tmp.path()).is_empty(),
            "a trailing newline is not drift"
        );
    }

    /// And the other half, at the unit boundary: one edited brief yields exactly
    /// one line, naming that role's file and the repair verb — the other four
    /// builtins stay silent even though four of the five files are absent.
    #[test]
    fn brief_drift_names_only_the_edited_brief() {
        let tmp = tempfile::tempdir().unwrap();
        let roles = tmp.path().join(".drover").join("roles");
        std::fs::create_dir_all(&roles).unwrap();
        let builtin = crate::roles::default_role_prompt("coder").unwrap();
        std::fs::write(roles.join("coder.md"), format!("{builtin}\nhouse rule\n")).unwrap();

        let lines = brief_drift(tmp.path());
        assert_eq!(lines.len(), 1, "one drifted brief: {lines:?}");
        assert!(
            lines[0].contains(".drover/roles/coder.md")
                && lines[0].contains("drover init --refresh-roles"),
            "{}",
            lines[0]
        );
    }
}
