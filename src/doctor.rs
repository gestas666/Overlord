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

use crate::store::{Store, TASK_CLAIMED, TASK_REVIEW};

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
    Ok(vec![check_started_work_ready(store)?])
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
}
