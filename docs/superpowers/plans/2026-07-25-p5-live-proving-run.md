# P5 — Live Proving Run + `doctor --herd` Herd Checks — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended)
> or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`)
> syntax for tracking.

**Goal:** Ship `drover doctor --herd` — five herd-state checks that exit non-zero on a state drover's
own rules say is impossible — plus a repeatable two-tier live proving harness (`sim/lib.sh` +
`sim/live.sh`) that drives a real four-agent `claude` herd through pooled fan-out and a gated pause and
writes an evidence report.

**Architecture:** A new lib module `src/doctor.rs` computes the checks using **only the existing public
`Store` API** (no new `Store` methods, no raw SQL in non-test code) so each check asserts against the
engine's own predicates rather than a second copy that could drift. `cmd_doctor` in the binary crate
owns all printing and the `OK:`/`WARN:`/`FAIL:` prefixes, and `bail!`s when any `Fail`-severity check is
violated. Two small engine changes clear the path: `cmd_init` resolves an in-`.drover/` cwd to the
enclosing workspace (D13), and `requeue_task --to` clears `target_role` (D14). The bash harness is split
so `simup.sh` (fake tier) and `live.sh` (live tier) share one `lib.sh` and cannot drift.

**Tech Stack:** Rust 2021 (rustc 1.93.0), `anyhow`, `rusqlite` 0.37, `clap` 4.6; tests with
`assert_cmd` 2 + `predicates` 3 + `tempfile` 3 (dev-deps). Harness: bash (`#!/usr/bin/env bash`,
`set -euo pipefail`), `sqlite3` CLI, `python3` + `pyyaml`, `herdr` 0.7.3 pane host, `claude` 2.1.220.

## Global Constraints

Every task's requirements implicitly include this section.

- **No new runtime dependency, ever.** `tests/cli.rs:2809-2825` pins the root `Cargo.toml` dependency
  set as an exact sorted array: `["anyhow","chrono","clap","fs2","ratatui","rusqlite","serde",
  "serde_json","serde_yaml","ureq","uuid"]`. `[dev-dependencies]` (`assert_cmd`, `predicates`,
  `tempfile`) are exempt. There is **no** `serial_test`, `insta`, `proptest`, `rstest`, `assert_fs`,
  `wiremock` or `tokio` — do not assume they exist.
- **Target version `v0.16.0`** in both crates (Task 12 only; do not bump earlier).
- **`main.rs` uses fully-qualified paths for lib modules.** Its import block is exactly four
  `use drover::…` lines (`backlog`, `store`, `util`, `watch`). Everything else is written
  `drover::setup::…`, `drover::host::…` at the call site. **Writing `doctor::herd_checks(…)`
  unqualified in `main.rs` will not compile** — write `drover::doctor::herd_checks(…)`.
- **`Store.conn` is private** and `Store` does **not** derive `Clone`. Any doctor function takes
  `&Store`. Tests that must manufacture an illegal state use a **second `rusqlite` connection** on the
  same WAL file (idiom at `herd.rs:2619-2632`), fully path-qualified — `rusqlite::Connection::open(&path)`
  and `rusqlite::params![…]` — so **no new `use` is needed**.
- **There are no agent-status constants.** `AGENT_ACTIVE`/`AGENT_ARCHIVED` do not exist. Compare against
  the bare literals `"active"` / `"archived"`, exactly as `cmd_doctor` already does at `main.rs:3006`.
  Task-status constants **do** exist: `TASK_QUEUED`/`TASK_CLAIMED`/`TASK_REVIEW`/`TASK_DONE`/
  `TASK_CANCELLED` (`store.rs:18-22`) — use them, never the string literals.
- **`store.rs` has no `mod tests`.** It has eleven differently-named `#[cfg(test)]` modules, each with
  its **own private fixture**. There is no shared test helper; `tmp_db()` is private to
  `mod store_p3a_tests`. New test modules declare their own fixture.
- **Per-task `cargo test` runs neither clippy nor fmt** (the P4e lesson). After **every** Rust task run
  `cargo fmt`, then `cargo clippy --all-targets --features telemetry -- -D warnings` and
  `cargo fmt --check`. **The Rust snippets in this plan are hand-written and are NOT
  rustfmt-normalised** — run `cargo fmt` first and commit its output; do not hand-fight the formatter.
  This plan's own test code was caught by `clippy::cloned_ref_to_slice_refs` in review, which is the
  third slice running where plan-authored test code would have failed the gate.
- **`gui/src-tauri` is a standalone crate** with its own `Cargo.lock` — `cargo test -p drover-gui` from
  the repo root fails. Run its checks from inside `gui/src-tauri`. P5 touches no GUI source, but the
  version bump touches its manifests.
- **All bash is `#!/usr/bin/env bash` + `set -euo pipefail`.** Never pipe `drover` output into an
  early-closing consumer (`grep -q`, `head`, `read`) — under `pipefail` the reader closing the pipe
  makes drover die on SIGPIPE and the pipeline reports failure even on a match. Capture into a variable
  and `case`-match, exactly as `simup.sh:80-87` already does.
- **Repo root for every path below:** `/Users/gestas/Prototypes/agent-orchestrator/drover`.

## File Structure

| File | Status | Responsibility |
|---|---|---|
| `src/doctor.rs` | **CREATE** | The five herd checks + `HerdCheck`/`HerdSeverity` + cycle DFS. Pure computation over `&Store`; returns payloads, prints nothing. |
| `src/lib.rs` | modify (1 line) | `pub mod doctor;` — inserted as the **new line 4**, between `pub mod digest;` and `pub mod gitspace;` (the list is strictly alphabetical). |
| `src/main.rs` | modify | `Doctor` unit variant → braced with `--herd`; dispatch arm; `cmd_doctor(herd_only: bool)` prints the HERD section and `bail!`s on FAIL; `cmd_init` cwd resolution (D13). |
| `src/store.rs` | modify | `requeue_task` clears `target_role` on an explicit `--to` (D14) + a new `#[cfg(test)] mod store_p5_requeue_tests`. |
| `tests/cli.rs` | modify | `doctor --herd` CLI tests, D13's two init tests, the v0.16.0 version pin. |
| `sim/lib.sh` | **CREATE** | Everything both tiers share: build+version pin, workspace/repo seeding, team writer, session name, pane capture, teardown, quiescence, forensics, isolation assert, report writer. |
| `sim/live.sh` | **CREATE** | The six live beats. Two tiers via `LIVE_RUNTIME=claude\|fake`. |
| `sim/simup.sh` | modify | Refactored onto `lib.sh`, same behaviour and same `SIM PASS:` sentinel. |
| `sim/README.md` | rewrite | Two tiers, `$HOME` side effect, token cost, prerequisites. |
| `docs/doctor.md` | **CREATE** | What each check means, the WARN-vs-FAIL contract, the three rejected checks with their **corrected** reasons. |
| `.gitignore` | modify | `sim/reports/`. |
| `CHANGELOG.md` | modify | `0.16.0` section in house format. |
| `gui/src-tauri/Cargo.toml`, `gui/src-tauri/tauri.conf.json`, `gui/ui/package.json`, `gui/ui/package-lock.json`, `Cargo.toml` | modify | v0.16.0 (Task 12). |

**Task order is load-bearing:** Task 1 (D14) must land before Task 5, whose legal-state test asserts a
`requeue --to`d task is no longer routed. Task 3 must land before Tasks 4–6 (it creates the module and
the test fixture). Task 7 needs Tasks 3–6. Tasks 8–10 are independent of the Rust work except that
Task 9's forensics call `doctor --herd`, so run them after Task 7.

---

### Task 1: D14 — `requeue_task --to` clears `target_role`

An explicit `--to` **is** a pin, so the routed marker must not survive it. This is the one remaining
writer that can produce check ④'s wedge, and the reason ④ can honestly be a FAIL.

**Files:**
- Modify: `src/store.rs:2106-2150` (`requeue_task`)
- Test: `src/store.rs` (new `#[cfg(test)] mod store_p5_requeue_tests` appended at end of file)

**Interfaces:**
- Consumes: nothing.
- Produces: no signature change. `pub fn requeue_task(&self, task_id: &str, new_assignee: Option<&str>) -> Result<()>`
  keeps its shape; only the SQL changes. Task 5 relies on the new behaviour.

**Context you need.** `requeue_task` has **no doc comment** — line 2105 is blank, line 2106 is the bare
`pub fn`. Its UPDATE currently sets five columns and never mentions `target_role`:

```rust
        let updated = tx.execute(
            "UPDATE tasks SET assigned_to = ?1, status = ?2, lease_expires_at = NULL,
                    result_summary = NULL, updated_at = ?3
             WHERE id = ?4 AND status = ?5 AND updated_at = ?6",
            params![
                assignee,
                TASK_QUEUED,
                now,
                task_id,
                task.status,
                task.updated_at
            ],
        )?;
```

The two-literal shape you are about to write is copied from `fail_task` (`store.rs:2049-2058`), which
already branches its UPDATE on `routed`. **`fail_task`'s and `add_task_dep`'s behaviour must not
change** — both currently preserve `target_role` and that is correct.

- [ ] **Step 1: Write the failing tests**

Append to the very end of `src/store.rs`:

```rust
#[cfg(test)]
mod store_p5_requeue_tests {
    use super::*;

    /// Tmp store with the agents the requeue tests move work between.
    fn requeue_env() -> Store {
        let dir = std::env::temp_dir().join(format!("drover-p5rq-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let s = Store::open(&dir.join("herd.db")).unwrap();
        for (id, role) in [
            ("orchestrator", "orchestrator"),
            ("w1", "worker"),
            ("w2", "worker"),
        ] {
            s.register_agent_unique(id, Some(role), None, None).unwrap();
        }
        s
    }

    /// D14: `task requeue <id> --to <agent>` IS a pin, so the routed marker must
    /// not survive it. Without this, a routed task can be left simultaneously
    /// assigned and (later) blocked — the P4F-I2 wedge — through a supported
    /// operator verb, and doctor check (4) could not honestly be a FAIL.
    #[test]
    fn requeue_with_an_explicit_to_clears_target_role() {
        let s = requeue_env();
        let id = s
            .create_pooled_task_with_deps("orchestrator", "worker", "t", "b", 1, &[])
            .unwrap();
        assert!(s.dispatch_ready(&id, "w1").unwrap(), "guarded assign to w1");

        s.requeue_task(&id, Some("w2")).unwrap();

        let t = s.get_task(&id).unwrap().unwrap();
        assert_eq!(
            t.assigned_to.as_deref(),
            Some("w2"),
            "an explicit --to pins the task to that agent"
        );
        assert_eq!(
            t.target_role, None,
            "a pinned task carries no routed marker — D14"
        );
        assert_eq!(t.status, TASK_QUEUED);
    }

    /// The `--to`-less requeue is the supervisor's lease-expiry path for a
    /// PINNED task; it must be untouched, so a routed task requeued without an
    /// assignee stays routed.
    #[test]
    fn requeue_without_to_leaves_target_role_intact() {
        let s = requeue_env();
        let id = s
            .create_pooled_task_with_deps("orchestrator", "worker", "t", "b", 1, &[])
            .unwrap();
        assert!(s.dispatch_ready(&id, "w1").unwrap(), "guarded assign to w1");
        s.claim_task("w1", &id).unwrap();

        s.requeue_task(&id, None).unwrap();

        let t = s.get_task(&id).unwrap().unwrap();
        assert_eq!(
            t.target_role.as_deref(),
            Some("worker"),
            "a --to-less requeue is not a pin — the routed marker survives"
        );
        assert_eq!(
            t.assigned_to.as_deref(),
            Some("w1"),
            "and the existing assignee is preserved"
        );
        assert_eq!(t.status, TASK_QUEUED);
    }
}
```

- [ ] **Step 2: Run the tests to verify the first one fails**

Run: `cargo test --lib store_p5_requeue_tests -- --nocapture`
Expected: `requeue_with_an_explicit_to_clears_target_role` **FAILS** with
`assertion \`left == right\` failed: a pinned task carries no routed marker — D14` (left is
`Some("worker")`). `requeue_without_to_leaves_target_role_intact` **PASSES** already.

- [ ] **Step 3: Write the implementation**

In `src/store.rs`, replace the `let updated = tx.execute(…)` call in `requeue_task` (currently at
`:2123-2135`) with:

```rust
        // An explicit `--to` IS a pin (orchestrator.md:82-83), so the routed
        // marker must not survive it — otherwise a requeued routed task can sit
        // assigned AND blocked, wedged out of `dispatchable_tasks` (which needs
        // `assigned_to IS NULL`) with reclaim firing only for a STALE assignee.
        // The `--to`-less form is the supervisor's lease-expiry path and stays
        // exactly as it was. Two literals rather than one composed string, to
        // mirror `fail_task`'s routed/pinned split (store.rs:2049-2057).
        let sql = if new_assignee.is_some() {
            "UPDATE tasks SET assigned_to = ?1, status = ?2, lease_expires_at = NULL,
                    result_summary = NULL, target_role = NULL, updated_at = ?3
             WHERE id = ?4 AND status = ?5 AND updated_at = ?6"
        } else {
            "UPDATE tasks SET assigned_to = ?1, status = ?2, lease_expires_at = NULL,
                    result_summary = NULL, updated_at = ?3
             WHERE id = ?4 AND status = ?5 AND updated_at = ?6"
        };
        let updated = tx.execute(
            sql,
            params![
                assignee,
                TASK_QUEUED,
                now,
                task_id,
                task.status,
                task.updated_at
            ],
        )?;
```

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test --lib store_p5_requeue_tests`
Expected: `test result: ok. 2 passed`

- [ ] **Step 5: Verify nothing else regressed, including the routed-preserving neighbours**

Run: `cargo test --lib`
Expected: all pass. In particular `fail_task_pools_a_routed_task` (`store.rs:4315`) must still pass —
it asserts `t.target_role.as_deref() == Some("worker")` after a review-reject, which is the regression
guard that D14 did not leak into `fail_task`.

Run: `cargo test --test cli`
Expected: all 83 pass.

- [ ] **Step 6: Lint and format**

Run: `cargo clippy --all-targets --features telemetry -- -D warnings && cargo fmt --check`
Expected: both clean, no output beyond cargo's progress lines.

- [ ] **Step 7: Commit**

```bash
git add src/store.rs
git commit -m "feat(p5): requeue --to clears target_role (D14)

An explicit \`--to\` is a pin, so the routed marker must not survive it.
This is the one remaining writer that could leave a routed task
simultaneously assigned and blocked — wedged out of the dispatch frontier
— through a supported operator verb, and the reason doctor check (4) can
honestly be a FAIL rather than an advisory.

The --to-less form (the supervisor's lease-expiry path) is untouched, and
fail_task's routed pool-return still preserves target_role.

First direct unit coverage requeue_task has ever had.

Co-Authored-By: Claude Opus 5 (1M context) <noreply@anthropic.com>"
```

---

### Task 2: D13 — `drover init` inside a workspace's `.drover/` subtree refreshes that workspace

Blocker **B1**: `JOIN_BODY` step 1 (`setup.rs:46`) orders *every* joining agent to run `drover init`;
`cmd_init` uses `std::env::current_dir()` unconditionally; a worker's pane cwd **is** its worktree
(`<ws>/.drover/worktrees/<id>`). So a compliant worker creates a nested `.drover/`, `find_workspace`
stops at the nearest one, `drover join` registers into a different database, and `up`'s 120 s poll times
out. Both workers would fail, and the nested dir is invisible to `git status` because the root
`.gitignore` carries `.drover/`. `fake_agent.py` never runs `init` and pins `cwd=WS`, so the sim
structurally cannot hit it.

**Files:**
- Modify: `src/main.rs:671-684` (`cmd_init`)
- Test: `tests/cli.rs` (two new tests)

**Interfaces:**
- Consumes: `drover::find_workspace_from(start: &Path) -> anyhow::Result<PathBuf>` — **verified to exist
  and be public** at `src/lib.rs:33`, already used by the GUI (`gui/src-tauri/src/main.rs:377`) and
  already unit-tested (`src/lib.rs:80-93`). **D13 requires zero refactor of `lib.rs`.**
- Produces: `cmd_init` keeps its signature `fn cmd_init(refresh_roles: bool) -> Result<()>`.

**Two facts that shape the tests.** (a) Nothing in `src/`, `tests/` or `sim/` asserts on the current
output string `"Initialized drover workspace."` — `grep` finds exactly one hit, the `println!` itself —
so it is safe to change. (b) On macOS `std::env::temp_dir()` is under a symlink (`/var` → `/private/var`),
and `current_dir()` returns the **resolved** path. The new `workspace` is *derived from* `cwd`, so both
are consistently resolved and the comparison inside `cmd_init` is sound — but a test comparing against
`tempfile`'s unresolved path must `std::fs::canonicalize` first.

- [ ] **Step 1: Write the failing tests**

Add to `tests/cli.rs` (anywhere among the top-level tests; the file has no ordering convention):

```rust
/// D13 / blocker B1: join doctrine orders EVERY agent to run `drover init`, and
/// a worker's pane cwd is its worktree — which lives inside the herd's own
/// `.drover/`. A plain `current_dir()` init there creates a nested workspace
/// with its own empty herd.db, `find_workspace` then stops at the nearest one,
/// and the agent registers into a database nobody is watching. Both workers
/// would fail to join and `up` would time out.
#[test]
fn init_inside_the_dot_drover_subtree_refreshes_the_enclosing_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    let ws = std::fs::canonicalize(tmp.path()).unwrap();

    // Exactly the shape `herd.rs:1796-1807` hands a writing agent.
    let worktree = ws.join(".drover").join("worktrees").join("worker-1");
    std::fs::create_dir_all(&worktree).unwrap();

    drover(&worktree)
        .arg("init")
        .assert()
        .success()
        .stdout(predicate::str::contains(ws.display().to_string()));

    assert!(
        !worktree.join(".drover").exists(),
        "a nested workspace inside .drover/ would split the herd"
    );
}

/// D13 is narrowly scoped on purpose: a plain SIBLING subdirectory is not inside
/// the herd's `.drover/`, so it still gets its own workspace and subproject
/// herds keep working.
#[test]
fn init_in_a_plain_subdirectory_still_creates_its_own_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    let ws = std::fs::canonicalize(tmp.path()).unwrap();

    let sub = ws.join("sub");
    std::fs::create_dir_all(&sub).unwrap();

    drover(&sub)
        .arg("init")
        .assert()
        .success()
        .stdout(predicate::str::contains(sub.display().to_string()));

    assert!(
        sub.join(".drover").exists(),
        "a subproject directory still gets its own workspace"
    );
}
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test --test cli init_in`
Expected: **both FAIL** — the current `println!` prints no path at all, so
`predicate::str::contains(<path>)` is unsatisfied. The first test additionally leaves a nested
`.drover` behind, which its `assert!` would catch once the stdout predicate is satisfied.

- [ ] **Step 3: Write the implementation**

In `src/main.rs`, replace the body of `cmd_init` (`:671-684`) with:

```rust
fn cmd_init(refresh_roles: bool) -> Result<()> {
    // An agent's pane cwd is its worktree, which lives INSIDE the herd's own
    // `.drover/` (herd.rs:1796-1807). Join doctrine tells every agent to run
    // `drover init` (setup.rs:46), so a plain `current_dir()` init there would
    // create a NESTED workspace with its own empty herd.db — and every later
    // command stops at the nearest `.drover` (lib.rs:33-43), so the agent joins
    // a database nobody is watching and `up`'s poll times out.
    //
    // Narrow on purpose: only a cwd *inside* `<ws>/.drover/` resolves outward.
    // A plain sibling subdirectory still gets its own workspace, so subproject
    // herds keep working. (`find_workspace().or_else(current_dir)` would be
    // wrong: a stray `~/.drover` would then capture every future `init` under
    // $HOME.)
    let cwd = std::env::current_dir()?;
    let workspace = match drover::find_workspace_from(&cwd) {
        Ok(ws) if cwd.starts_with(ws.join(".drover")) => ws,
        _ => cwd,
    };
    drover::init::init_workspace(&workspace, refresh_roles)?;
    println!("Initialized drover workspace at {}.", workspace.display());
    let updated = drover::setup::check_and_update_commands();
    for (name, path) in &updated {
        println!(
            "  slash command installed for {} → {}",
            name,
            path.display()
        );
    }
    Ok(())
}
```

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test --test cli init_in`
Expected: `test result: ok. 2 passed`

- [ ] **Step 5: Verify the whole CLI suite still passes**

Run: `cargo test --test cli`
Expected: 85 passed (83 existing + 2 new). `init_workspace` — the harness helper used by nearly every
test — only asserts `.success()`, so the changed output string breaks nothing.

- [ ] **Step 6: Lint and format**

Run: `cargo clippy --all-targets --features telemetry -- -D warnings && cargo fmt --check`
Expected: both clean.

- [ ] **Step 7: Commit**

```bash
git add src/main.rs tests/cli.rs
git commit -m "fix(p5): drover init inside .drover/ refreshes the enclosing workspace (D13)

Blocker B1. Join doctrine orders every agent to run \`drover init\`
(setup.rs:46) and a writing agent's pane cwd IS its worktree, which lives
under the herd's own .drover/. A plain current_dir() init there created a
nested workspace with its own empty herd.db; find_workspace then stopped
at the nearest one, so \`drover join\` registered into a database nobody
was watching and up's 120s poll timed out. Both workers would fail, and
the nested dir never showed in git status because .drover/ is ignored.

Narrowly scoped: only a cwd inside <ws>/.drover/ resolves outward. A
plain sibling subdirectory still gets its own workspace, so subproject
herds keep working. init now prints the workspace it touched, so the
resolution is never silent.

fake_agent.py never runs init and pins cwd=WS, so the sim structurally
could not have caught this.

Co-Authored-By: Claude Opus 5 (1M context) <noreply@anthropic.com>"
```

---

### Task 3: `src/doctor.rs` — module scaffold, types, and check ① (FAIL)

`cmd_doctor` is a private fn in the **binary** crate (`main.rs:2967`), so nothing inside it can be
unit-tested; `main.rs` has exactly one `#[test]`, over a pure helper. The precedent to copy is
`setup::diagnose_templates_for_platforms` (`setup.rs:129-176`): **compute and return the lines, let
`cmd_doctor` do the `println!`.**

**Files:**
- Create: `src/doctor.rs`
- Modify: `src/lib.rs` (one line)

**Interfaces:**
- Consumes: `Store::list_tasks(Option<&str>, Option<&str>) -> Result<Vec<TaskRecord>>` (both `None` =
  every row, every status); `Store::task_blockers(&str) -> Result<Vec<String>>` (the prerequisites not
  yet `done` — empty ⇒ ready; delegates to the engine's own `unsatisfied_deps`).
- Produces, for Tasks 4–7:
  - `pub enum HerdSeverity { Warn, Fail }`
  - `pub struct HerdCheck { pub name: &'static str, pub severity: HerdSeverity, pub ok: String, pub violations: Vec<String> }`
  - `pub fn herd_checks(store: &Store) -> Result<Vec<HerdCheck>>`
  - private `fn check_started_work_ready(store: &Store) -> Result<HerdCheck>`
  - test fixture `fn doctor_env() -> (Store, std::path::PathBuf)` in `mod doctor_tests`
  - test helper `fn find<'a>(checks: &'a [HerdCheck], name: &str) -> &'a HerdCheck`

- [ ] **Step 1: Wire the module, then write the failing test**

**Wire it FIRST.** An undeclared file in `src/` is simply not compiled — if you create `src/doctor.rs`
without touching `lib.rs`, Step 2 does not fail, it reports `running 0 tests` and exits 0, and the red
phase for the most important check in this slice is vacuous. So add to `src/lib.rs` as the **new line
4**, keeping the list alphabetical (`backlog, config, digest, doctor, gitspace, herd, …`):

```rust
pub mod doctor;
```

Then create `src/doctor.rs` containing **only** the test module for now (the implementation lands in
Step 3):

```rust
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
        let prereq = s.create_task("orchestrator", "w1", "prereq", "b", 1).unwrap();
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
        let prereq = s.create_task("orchestrator", "w1", "prereq", "b", 1).unwrap();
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
        let prereq = s.create_task("orchestrator", "w1", "prereq", "b", 1).unwrap();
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
```

- [ ] **Step 2: Run the test to verify it fails**

Run: `cargo test --lib doctor_tests`
Expected: **a real compile error** — `cannot find function \`herd_checks\` in this scope`, plus
`cannot find type \`HerdCheck\`` and `cannot find type \`HerdSeverity\``, because the module is now in
the tree but has no implementation.

**If you instead see `running 0 tests` / `test result: ok`, you skipped the `lib.rs` line in Step 1** —
the file is not being compiled at all and this red phase proves nothing. Go back and add it.

- [ ] **Step 3: Write the implementation**

Prepend to `src/doctor.rs`, **above** the `#[cfg(test)]` module:

```rust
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
```

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test --lib doctor_tests`
Expected: `test result: ok. 4 passed`

- [ ] **Step 5: Lint and format**

Run: `cargo clippy --all-targets --features telemetry -- -D warnings && cargo fmt --check`
Expected: both clean. (Watch for `clippy::useless_vec` — `herd_checks` returns a genuine owned `Vec`,
which is fine; the lint fires on `&vec![…]`, not on `Ok(vec![…])`.)

- [ ] **Step 6: Verify the lean and lib-alone builds still work**

Run: `cargo build --no-default-features --quiet && cargo build --no-default-features --features cli,tui --quiet`
Expected: both succeed. `doctor.rs` has no feature gates and depends only on `anyhow` + `crate::store`,
so it must compile in the lib-alone configuration.

- [ ] **Step 7: Commit**

```bash
git add src/doctor.rs src/lib.rs
git commit -m "feat(p5): src/doctor.rs + check (1) started work has satisfied prereqs

New lib module so the herd checks are unit-testable — cmd_doctor is a
private fn in the binary crate and nothing inside it can be tested. The
module uses ONLY the existing pub Store API, so each check asserts
against the engine's own predicate (task_blockers -> unsatisfied_deps)
rather than a second copy of the SQL that could drift.

Check (1) is FAIL-tier and is the permanent regression guard for the P4f
CRITICAL race: a task block committing mid-claim let a blocked task reach
claimed. Unreachable through the API, so the test forces it with raw SQL
through a second connection on the same WAL file.

Co-Authored-By: Claude Opus 5 (1M context) <noreply@anthropic.com>"
```

---

### Task 4: Checks ② and ③ — the two WARN-tier advisories

These are the **C8/C9 demotions Albert signed off on**. Both states are reachable through supported,
doctrine-blessed verbs, so asserting them would exit non-zero on a legitimate herd. They ship as real
herd-health signal that never affects the exit code — and their tests are the regression guard for
exactly that.

**Files:**
- Modify: `src/doctor.rs`

**Interfaces:**
- Consumes: `HerdCheck`, `HerdSeverity`, `herd_checks`, `doctor_env`, `find` (Task 3);
  `Store::list_agents(include_archived: bool) -> Result<Vec<AgentRecord>>` — **`true` INCLUDES archived**
  (`false` filters to `status = 'active'`); `AgentRecord.status: String` (no constants — literals
  `"active"`/`"archived"`); `TaskRecord.lease_expires_at: Option<i64>` (ms since epoch);
  `crate::util::{fmt_rfc3339, now_ms}`.
- Produces: `fn check_agent_wip(store: &Store) -> Result<HerdCheck>` (name `"agent-wip"`) and
  `fn check_archived_live_lease(store: &Store) -> Result<HerdCheck>` (name `"archived-live-lease"`),
  both appended to `herd_checks`'s vec in order.

- [ ] **Step 1: Write the failing tests**

Append inside `mod doctor_tests` in `src/doctor.rs`:

```rust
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

    /// C9 — `drover leave` archives an agent WITHOUT requeuing its claimed task,
    /// leaving a live 15-minute lease no reclaim path sees until expiry. Reached
    /// here entirely through first-class verbs: no raw SQL, which is precisely
    /// why it cannot be a FAIL.
    #[test]
    fn archived_live_lease_warns_after_a_plain_drover_leave() {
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

    /// An archived agent holding a QUEUED task has `lease_expires_at IS NULL` —
    /// that is the neighbouring orphan advisory's business, not this check's.
    /// This is why (3) is strictly NARROWER than main.rs:3004, not a
    /// generalisation of it (C4).
    #[test]
    fn archived_live_lease_ignores_an_unclaimed_task() {
        let (s, _path) = doctor_env();
        s.create_task("orchestrator", "w1", "work", "b", 1).unwrap();
        s.unregister_agent("w1").unwrap();

        let checks = herd_checks(&s).unwrap();
        assert!(find(&checks, "archived-live-lease").violations.is_empty());
    }
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test --lib doctor_tests`
Expected: the four new tests **FAIL** with `no check named agent-wip` / `no check named
archived-live-lease` (the `find` helper panics). The four Task 3 tests still pass.

- [ ] **Step 3: Write the implementation**

In `src/doctor.rs`, widen the import to:

```rust
use crate::store::{Store, TASK_CLAIMED, TASK_QUEUED, TASK_REVIEW};
use crate::util::{fmt_rfc3339, now_ms};
```

Extend `herd_checks`:

```rust
pub fn herd_checks(store: &Store) -> Result<Vec<HerdCheck>> {
    Ok(vec![
        check_started_work_ready(store)?,
        check_agent_wip(store)?,
        check_archived_live_lease(store)?,
    ])
}
```

And append the two checks:

```rust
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
/// C9: produced by the first-class `drover leave` verb (`main.rs:1046-1052` →
/// `unregister_agent` `store.rs:798-803`), which flips status to `archived`
/// without requeuing the agent's `claimed` task, and by `Herder::respawn`'s
/// archive-then-spawn window. Self-heals at lease expiry (15 min,
/// `store.rs:24`). Richer than the neighbouring orphan advisory — a LIVE lease,
/// not merely a held task — and strictly narrower than it, not a generalisation
/// (C4): a `queued`/`review` task on an archived agent has no lease at all.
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
```

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test --lib doctor_tests`
Expected: `test result: ok. 8 passed`

- [ ] **Step 5: Lint and format**

Run: `cargo clippy --all-targets --features telemetry -- -D warnings && cargo fmt --check`
Expected: both clean. If clippy suggests `if let Some(expires) = … { if expires > now { … } }` over the
`match` (`single_match_else` is allow-by-default, but `collapsible_if` is not), take whichever form
clippy accepts without a warning.

- [ ] **Step 6: Commit**

```bash
git add src/doctor.rs
git commit -m "feat(p5): checks (2) agent WIP and (3) archived live lease — both WARN

The C8/C9 demotions, signed off 2026-07-25. Both states are reachable
through supported, doctrine-blessed verbs, so asserting them would exit
non-zero on a legitimate herd — the exact failure mode the brainstorm
rightly rejected an invariant for.

(2) WIP=1 is guarded ONLY on the auto-dispatch acquisition path;
orchestrator.md instructs the unguarded pinned form. (3) drover leave
archives an agent without requeuing its claimed task, leaving a live
15-minute lease nothing reclaims until expiry — untidy and self-healing.

Both tests reach the state through first-class verbs alone, with no raw
SQL. That is the proof they cannot be FAILs. The WIP test additionally
asserts every FAIL-tier check stays clean, so the exit code is guarded.

Co-Authored-By: Claude Opus 5 (1M context) <noreply@anthropic.com>"
```

---

### Task 5: Check ④ — the routed dispatch wedge (FAIL)

The exact P4F-I2 wedge fixed in `2ae806f`, invisible on every surface: a **routed** task that is
simultaneously **assigned** and **blocked** is excluded from `dispatchable_tasks` (which requires
`assigned_to IS NULL`) and the dispatch-pass reclaim fires only for a *stale* assignee — so it leaves
the frontier for good while holding a live agent's WIP slot.

**Depends on Task 1** — its legal-state test asserts a `requeue --to`d routed task is no longer routed.

**Files:**
- Modify: `src/doctor.rs`

**Interfaces:**
- Consumes: everything from Tasks 3–4; `TaskRecord.target_role: Option<String>` and
  `TaskRecord.assigned_to: Option<String>`; `Store::create_pooled_task_with_deps(created_by, target_role, title, body, priority, deps) -> Result<String>`;
  `Store::dispatch_ready(task_id, agent_id) -> Result<bool>` (the guarded CAS assign).
- Produces: `fn check_routed_wedge(store: &Store) -> Result<HerdCheck>` (name `"routed-wedge"`).

**⚠ ONE DELIBERATE REFINEMENT OF THE SPEC — flag this to the reviewer.** Spec §4a phrases ④ as "no
routed task is simultaneously assigned **and** blocked" without a status scope. This implementation
scopes it to **`status == TASK_QUEUED`**, because:
- `claimed`/`review` + blocked is already check ①'s FAIL, so an unscoped ④ would report the same task
  twice in one report;
- `done`/`cancelled` are terminal and out of the frontier, so a wedge there is meaningless.
Together ① and ④ still cover every non-terminal status with **no gap and no overlap**. Coverage is
unchanged; only the double-report is removed. If the reviewer disagrees, widening it is a one-line
change to the `continue` guard.

- [ ] **Step 1: Write the failing tests**

Append inside `mod doctor_tests` in `src/doctor.rs`:

```rust
    /// (4) FAIL — the P4F-I2 wedge (fixed in 2ae806f), invisible on every
    /// surface. A routed task that is queued, assigned AND blocked is excluded
    /// from `dispatchable_tasks` (which needs `assigned_to IS NULL`) while
    /// reclaim fires only for a STALE assignee — so it leaves the frontier for
    /// good and leaks the agent's WIP slot. `add_task_dep` now re-pools such a
    /// task in the same transaction, so the state is forced with raw SQL.
    #[test]
    fn routed_wedge_catches_an_assigned_blocked_routed_task() {
        let (s, path) = doctor_env();
        let prereq = s.create_task("orchestrator", "w1", "prereq", "b", 1).unwrap();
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
        let prereq = s.create_task("orchestrator", "w1", "prereq", "b", 1).unwrap();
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
        let prereq = s.create_task("orchestrator", "w1", "prereq", "b", 1).unwrap();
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
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test --lib doctor_tests`
Expected: the four new tests **FAIL** with `no check named routed-wedge`. The eight earlier tests pass.

- [ ] **Step 3: Write the implementation**

Extend `herd_checks` with `check_routed_wedge(store)?` as the fourth element, then append:

```rust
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
        let (Some(role), Some(agent)) = (task.target_role.as_deref(), task.assigned_to.as_deref())
        else {
            continue;
        };
        let _ = role;
        let blockers = store.task_blockers(&task.id)?;
        if !blockers.is_empty() {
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
```

**Note on the `let … else`:** `role` is bound only to prove both fields are present; `let _ = role;`
keeps clippy's `unused_variables` quiet without an underscore-prefixed name that would read as
accidental. If the implementer prefers, the equivalent and equally acceptable form is:

```rust
        if task.target_role.is_none() {
            continue;
        }
        let Some(agent) = task.assigned_to.as_deref() else {
            continue;
        };
```

Use whichever passes `clippy -D warnings` cleanly; prefer the second if the first draws any lint.

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test --lib doctor_tests`
Expected: `test result: ok. 12 passed`

- [ ] **Step 5: Lint and format**

Run: `cargo clippy --all-targets --features telemetry -- -D warnings && cargo fmt --check`
Expected: both clean.

- [ ] **Step 6: Commit**

```bash
git add src/doctor.rs
git commit -m "feat(p5): check (4) routed dispatch wedge (FAIL)

A routed task that is queued, assigned AND blocked is excluded from
dispatchable_tasks (which needs assigned_to IS NULL) while reclaim fires
only for a stale assignee — it leaves the frontier for good and leaks the
agent's WIP slot. That is P4F-I2, and it was invisible on every surface.

Scoped target_role IS NOT NULL because a pinned assigned-and-blocked task
is legal and a shipped test asserts it; scoped to queued because
claimed/review is check (1)'s FAIL and done/cancelled are terminal — the
two checks cover every non-terminal status with no gap and no overlap.

Honest only because of D14: without it, requeue --to could produce this
state through a supported operator verb.

Co-Authored-By: Claude Opus 5 (1M context) <noreply@anthropic.com>"
```

---

### Task 6: Check ⑤ — dependency cycles (FAIL, fsck-class)

**C5: there is no whole-graph cycle detector to reuse.** `dep_cycle_path` (`store.rs:1601-1637`)
answers a hypothetical about *one candidate edge*; `transitive_dependents_including` merely terminates.
This is new code over `all_task_deps()`. It is honestly an `fsck`-style corruption detector, not a
regression guard — unreachable through the API — and it is the one such check this slice carries.

**Files:**
- Modify: `src/doctor.rs`

**Interfaces:**
- Consumes: `Store::all_task_deps() -> Result<Vec<(String, String)>>` where **`.0` is the dependent
  (`task_id`) and `.1` is the prerequisite (`depends_on_id`)** — `.0` waits on `.1`. Ordered by
  `(task_id, depends_on_id)`. Short-circuits to empty on a pre-v0.10 db with no `task_deps` table.
- Produces: `fn check_dep_cycles(store: &Store) -> Result<HerdCheck>` (name `"dep-cycles"`), plus two
  private pure helpers `find_cycles(&[(String, String)]) -> Vec<Vec<String>>` and
  `canonical_rotation(&[&str]) -> Vec<String>`.

**Schema you will insert into:** `task_deps(task_id TEXT NOT NULL, depends_on_id TEXT NOT NULL,
PRIMARY KEY (task_id, depends_on_id))` — two columns, no foreign keys.

- [ ] **Step 1: Write the failing tests**

Append inside `mod doctor_tests` in `src/doctor.rs`:

```rust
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
            c.violations.iter().all(|v| v.contains("depends on the next")),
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
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test --lib doctor_tests`
Expected: the three new tests **FAIL** with `no check named dep-cycles`.

- [ ] **Step 3: Write the implementation**

Extend `herd_checks` with `check_dep_cycles(store)?` as the fifth and last element, then append:

```rust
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

/// Every distinct cycle in a `(dependent, prerequisite)` edge list — `.0`
/// depends on `.1` — each reported ONCE by its canonical rotation, so one cycle
/// is not reported once per member.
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
```

**Why the stack and `path` stay in step:** the stack is LIFO, so the deepest grey node is always both
the last pushed and the last element of `path`. When a node exhausts its children it is the top of
`path`, so `path.pop()` removes exactly that node. The `.collect::<Vec<&str>>()` on the root loop is **not**
a borrow-checker requirement — two shared borrows of `adj` coexist perfectly well. It is there only to
fix the root iteration order independently of `adj`, so the set of cycles found never depends on
traversal order. Keep it for that reason, or drop it and iterate `adj.keys().copied()` directly.

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test --lib doctor_tests`
Expected: `test result: ok. 15 passed`

- [ ] **Step 5: Run the whole lib suite and lint**

Run: `cargo test --lib && cargo clippy --all-targets --features telemetry -- -D warnings && cargo fmt --check`
Expected: all pass, both lints clean.

- [ ] **Step 6: Commit**

```bash
git add src/doctor.rs
git commit -m "feat(p5): check (5) dependency cycles (FAIL, fsck-class)

C5: no whole-graph cycle detector existed to reuse — dep_cycle_path
answers a hypothetical about ONE candidate edge. This is a new iterative
three-colour DFS over all_task_deps(), with an explicit stack rather than
recursion because a corrupt graph could be arbitrarily deep.

Each cycle is reported once by its canonical rotation (smallest id
first), so a three-cycle is one line, not three. The message says
'each task depends on the next' — closing a real ambiguity carried over
from P4f, where the cycle message's arrow means 'depends on' while the
ObjectiveBoard's drawn arrows mean 'must finish before'.

Honest caveat, stated in the doc comment: unreachable through the API, so
this is a corruption detector rather than a regression guard.

Co-Authored-By: Claude Opus 5 (1M context) <noreply@anthropic.com>"
```

---

### Task 7: `doctor --herd` — the CLI flag, the HERD section, and the non-zero exit

**C7: the codebase has no non-zero-exit machinery for a logical check.** The sole `std::process::exit`
(`main.rs:481`) lives inside the broken-pipe panic hook and exits **0**. Every logical failure is an
`anyhow` `bail!` out of `fn main() -> Result<()>` (`main.rs:468`), which prints `Error: …` to **stderr**
and exits 1. Non-zero exit here is new behaviour built on that existing house pattern — no
`process::exit`, no `ExitCode` plumbing.

**Files:**
- Modify: `src/main.rs` (`Doctor` variant `:225-226`, dispatch arm `:644`, `cmd_doctor` `:2967-3057`)
- Test: `tests/cli.rs`

**Interfaces:**
- Consumes: `drover::doctor::{herd_checks, HerdCheck, HerdSeverity}` — **fully qualified at the call
  site**, per the house style; do not add to the import block.
- Produces: `fn cmd_doctor(herd_only: bool) -> Result<()>`.

**Shape facts.** `Doctor` is a **unit variant today** (`Doctor,` at `main.rs:226`) — converting it to
`Doctor { … }` is a shape change, not an added field. The dispatch house style for a flag-carrying
command is the destructuring single-expression arm `Command::Clean { force } => cmd_clean(force),`
(`main.rs:646`), which is what to copy — not a braced block. `cmd_doctor`'s existing sections, with
real line ranges: templates `2971-2978`, `RUNTIME CAPABILITIES` `2980-2990`, pane host `2992-3002`,
archived-orphan advisory `3004-3029`, `TELEMETRY` `3030-3055` (its header self-prefixes `\n`; the whole
block is `#[cfg(feature = "telemetry")]`).

- [ ] **Step 1: Write the failing tests**

Add to `tests/cli.rs`:

```rust
/// `doctor --herd` narrows to the herd-state section and exits 0 on a clean
/// workspace. It must print every OK: line and none of the environment sections.
#[test]
fn doctor_herd_narrows_output_and_succeeds_on_a_clean_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    drover(tmp.path())
        .args(["doctor", "--herd"])
        .assert()
        .success()
        .stdout(predicate::str::contains("HERD"))
        // Spec section 6 requires this test to prove EVERY OK: line prints,
        // so assert all five rather than a sample.
        .stdout(predicate::str::contains(
            "OK: no started task has an unsatisfied prerequisite",
        ))
        .stdout(predicate::str::contains(
            "OK: no agent holds more than one open task",
        ))
        .stdout(predicate::str::contains(
            "OK: no archived agent holds a live lease",
        ))
        .stdout(predicate::str::contains(
            "OK: no routed task is both assigned and blocked",
        ))
        .stdout(predicate::str::contains("OK: no dependency cycles"))
        .stdout(predicate::str::contains("RUNTIME CAPABILITIES").not());
}

/// Plain `doctor` is unchanged: it still prints the environment sections and
/// still succeeds.
#[test]
fn plain_doctor_still_prints_the_environment_sections() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    drover(tmp.path())
        .args(["doctor"])
        .assert()
        .success()
        .stdout(predicate::str::contains("RUNTIME CAPABILITIES"))
        .stdout(predicate::str::contains("HERD"));
}

/// A FAIL-tier violation exits NON-ZERO with the FAIL: line on stdout and the
/// summary on stderr. This is new behaviour — before P5 no logical check in the
/// codebase could produce a non-zero exit.
#[test]
fn doctor_herd_exits_non_zero_on_a_fail_tier_violation() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "orchestrator", "orchestrator");
    join(tmp.path(), "worker-1", "worker");

    let prereq = create_task(tmp.path(), "orchestrator", "worker-1", "prereq");
    let out = drover(tmp.path())
        .args([
            "task", "create", "orchestrator", "worker-1", "--title", "blocked", "--body", "b",
            "--after", &prereq,
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "create failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let blocked = String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .find(|w| w.starts_with("t-"))
        .expect("task id in output")
        .to_string();

    // claim_task refuses a blocked claim, so force the illegal state directly.
    let store = drover::open_store(tmp.path()).unwrap();
    drop(store);
    let db = tmp.path().join(".drover").join("herd.db");
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute(
            "UPDATE tasks SET status = 'claimed' WHERE id = ?1",
            rusqlite::params![blocked],
        )
        .unwrap();

    drover(tmp.path())
        .args(["doctor", "--herd"])
        .assert()
        .failure()
        .stdout(predicate::str::contains(format!("FAIL: task {blocked}")))
        .stderr(predicate::str::contains("herd invariant violation"));
}

/// C8's regression guard at the CLI boundary: two tasks pinned to one agent is
/// a doctrine-sanctioned state (orchestrator.md instructs the pinned form), so
/// it prints WARN: and STILL EXITS 0. If this ever fails, someone has promoted
/// a WARN to the FAIL tier and `doctor --herd` now refuses a legitimate herd.
#[test]
fn doctor_herd_warns_but_still_succeeds_on_two_tasks_pinned_to_one_agent() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "orchestrator", "orchestrator");
    join(tmp.path(), "worker-1", "worker");
    create_task(tmp.path(), "orchestrator", "worker-1", "one");
    create_task(tmp.path(), "orchestrator", "worker-1", "two");

    drover(tmp.path())
        .args(["doctor", "--herd"])
        .assert()
        .success()
        .stdout(predicate::str::contains("WARN: agent worker-1 holds 2 open tasks"));
}
```

**`rusqlite` in `tests/cli.rs`:** `rusqlite` is a **runtime** dependency of the `drover` lib, and an
integration test links the lib — but it does **not** automatically get `rusqlite` as a direct extern
crate. Verify with Step 2; if the `rusqlite::Connection` path does not resolve, replace those three
lines with a `std::process::Command::new("sqlite3")` call against the same db file, which needs no
crate at all:

```rust
    assert!(std::process::Command::new("sqlite3")
        .arg(&db)
        .arg(format!(
            "UPDATE tasks SET status = 'claimed' WHERE id = '{blocked}';"
        ))
        .status()
        .unwrap()
        .success());
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test --test cli doctor`
Expected: all four **FAIL**. `doctor --herd` is rejected by clap
(`error: unexpected argument '--herd' found`), so the `--herd` tests fail on the assertion; the plain
`doctor` test fails on `contains("HERD")`. Note here whether `rusqlite::` resolved.

- [ ] **Step 3: Write the implementation — the flag**

In `src/main.rs`, replace the `Doctor` variant (`:225-226`):

```rust
    /// Diagnostics: templates, hosts, herd state
    Doctor {
        /// Only the herd-state checks (invariants + advisories)
        #[arg(long)]
        herd: bool,
    },
```

and the dispatch arm (`:644`):

```rust
        Command::Doctor { herd } => cmd_doctor(herd),
```

- [ ] **Step 4: Write the implementation — the function**

Change the signature to `fn cmd_doctor(herd_only: bool) -> Result<()> {`. Wrap the three environment
sections — templates (`2971-2978`), `RUNTIME CAPABILITIES` (`2980-2990`) and the pane-host chain
(`2992-3002`) — in `if !herd_only { … }`. Then, immediately **before** the existing
`let mut orphaned = false;`, insert the section header:

```rust
    println!("HERD");
```

Leave the archived-orphan advisory (`3004-3029`) exactly as it is — it is the neighbouring `WARN` the
new checks sit beside. Immediately **after** its `if !orphaned { … }` block, insert:

```rust
    // Payload-only checks: severity decides both the prefix and the exit code.
    // The module returns lines; this function owns every `println!` — the
    // `setup::diagnose_templates_for_platforms` split, one layer stricter
    // (those strings are self-prefixed; these are not).
    let mut failures = 0usize;
    for check in drover::doctor::herd_checks(&store)? {
        if check.violations.is_empty() {
            println!("OK: {}", check.ok);
            continue;
        }
        let prefix = match check.severity {
            drover::doctor::HerdSeverity::Fail => "FAIL",
            drover::doctor::HerdSeverity::Warn => "WARN",
        };
        if check.severity == drover::doctor::HerdSeverity::Fail {
            failures += check.violations.len();
        }
        for violation in &check.violations {
            println!("{prefix}: {violation}");
        }
    }
```

Finally, wrap the `TELEMETRY` block in `if !herd_only`, and replace the trailing `Ok(())` with:

```rust
    if failures > 0 {
        bail!(
            "{failures} herd invariant violation(s) — the herd is in a state drover's own rules say is impossible"
        );
    }
    Ok(())
```

**Three notes.** (a) `bail!` is already imported (`main.rs:1`). (b) `anyhow` bubbling out of
`fn main() -> Result<()>` prints `Error: …` to stderr and exits 1 — `.code(1)` is deliberately **not**
introduced, since D7 requires only "non-zero" and no test in the repo pins an exact code. (c) The
`TELEMETRY` block is the only consumer of `workspace` after the store is opened; under `--herd` with
telemetry enabled it is skipped, but `workspace` is still used at the `open_store` call above, so no
`unused_variables` warning appears. Confirm with clippy in Step 6 rather than assuming.

- [ ] **Step 5: Run the tests to verify they pass**

Run: `cargo test --test cli doctor`
Expected: `test result: ok. 5 passed` (the four new ones plus the pre-existing
`doctor_prints_runtime_capability_table`, which still asserts `.success()` and still passes because a
freshly-`init`ed workspace has no tasks and no agents).

- [ ] **Step 6: Run the whole suite and lint**

Run: `cargo test --features telemetry && cargo clippy --all-targets --features telemetry -- -D warnings && cargo fmt --check`
Expected: everything green. Also run the telemetry-off shape, since `cmd_doctor`'s `#[cfg]` block moved:
`cargo build --no-default-features --features cli,tui --quiet`.

- [ ] **Step 7: Commit**

```bash
git add src/main.rs tests/cli.rs
git commit -m "feat(p5): drover doctor --herd, with a non-zero exit on FAIL

C7: the codebase had no non-zero-exit machinery for a logical check — the
sole process::exit lives in the broken-pipe panic hook and exits 0. This
uses the house pattern instead: bail! out of fn main() -> Result<()>,
which prints Error: to stderr and exits 1. No process::exit, no ExitCode
plumbing, and no .code(1) in the tests since D7 requires only non-zero.

Doctor was a unit variant, so --herd is a shape change; the dispatch arm
copies Clean's destructuring form. --herd skips templates, RUNTIME
CAPABILITIES, the pane-host chain and TELEMETRY, and prints the HERD
section: the existing archived-orphan advisory, unchanged, followed by
the five checks.

cmd_doctor owns every println! and both prefixes; doctor.rs returns
payloads only. Only Fail-severity violations count toward the exit code —
guarded by a CLI test that seeds a WARN state and asserts exit 0.

Co-Authored-By: Claude Opus 5 (1M context) <noreply@anthropic.com>"
```

---

### Task 8: `sim/lib.sh` — the shared harness

`simup.sh` has had exactly one commit in its life (`c7fc3c6`, P1) and predates every P4 feature. `lib.sh`
owns everything genuinely shared, so the two tiers cannot drift apart. **`sim/lib.sh` does not exist —
create it.** Neither does `sim/reports/`.

**Files:**
- Create: `sim/lib.sh`
- Test: `sim/lib_selftest.sh` (created, run, then **deleted** in Step 6 — it is a scaffold, not a
  shipped artifact; `simup.sh` staying green is the durable regression guard, Task 10)

**Interfaces produced** (every later task and both tiers consume these):

| function | contract |
|---|---|
| `lib::require_bin NAME HINT` | exits 1 with `FAIL: need NAME — HINT` on stderr if absent |
| `lib::build_and_pin_binary` | `cargo build --release`, exports `DROVER_BIN`, **asserts `drover --version` == `Cargo.toml`** |
| `lib::make_workspace PREFIX` | `mktemp -d`, `cd`, exports `WS` |
| `lib::seed_root_repo` | `git init -b main` + repo-local identity (no commit) |
| `lib::commit_all MSG` | `git add -A && git commit -qm MSG` |
| `lib::init_and_baseline` | `drover init` + the baseline commit |
| `lib::write_team NAME` | team JSON on **stdin** → `.drover/teams/NAME.yaml` |
| `lib::session_name` | prints the tmux session name; mirror of `crate::session_name` |
| `lib::events_max_id` | prints the quiescence cursor, supervisor prods excluded |
| `lib::wait_quiescent QUIET_S MAX_S` | prints `quiescent` or `cap`; always returns 0 |
| `lib::capture_panes IDS…` | scrollback into the report, per-pane source + line count |
| `lib::close_herdr_panes` | closes every pane id in the db, plus the dash pane |
| `lib::teardown` | trap body: capture → close → print the preserved workspace |
| `lib::dump_forensics` | goal · agents · task list · digest · dispatch status · tail · `doctor --herd` |
| `lib::assert_worker_isolation` | root tree clean modulo the documented noise allow-list; sets `ISOLATION_RAW`. Returns **1, never 0, when the measurement itself could not run** (git non-zero, `WS` unset) — an assert that could not run must never read as satisfied |
| `lib::report_open PATH TITLE` / `lib::report_section H` / `lib::report_line TEXT` / `lib::report_code TEXT` / `lib::report_cmd LABEL CMD…` | markdown report writer; **all no-op when `REPORT` is unset** |

**Verified environment facts baked into this file.** `meta` is `(key TEXT PRIMARY KEY, value TEXT NOT
NULL)` and the dash pane lives under key `dash_pane` (`herd.rs:1614`). `events` is `(id INTEGER PRIMARY
KEY AUTOINCREMENT, ts, kind, agent, task_id, detail)`. `sqlite3 -readonly` works (3.51.0).
`drover --version` prints `drover 0.15.0` — two fields. `awk -F'"' '/^version = /{v=$2} END{print v}'`
picks the sole `[package]` version out of `Cargo.toml` without an early pipe close. `herdr agent read`
accepts **agent names** as targets and supports `--source recent-unwrapped|visible --lines N`;
`herdr pane process-info` takes **`--pane ID`**, not a positional id.

- [ ] **Step 1: Write the failing self-test**

Create `sim/lib_selftest.sh`:

```bash
#!/usr/bin/env bash
# Scaffold: proves lib.sh's pure helpers before either tier depends on them.
# Deleted once green — simup.sh staying green is the durable regression guard.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=/dev/null
. "$HERE/lib.sh"

fail=0
check() { # LABEL EXPECTED ACTUAL
  if [ "$2" = "$3" ]; then echo "  ok   $1"; else echo "  FAIL $1: want [$2] got [$3]"; fail=1; fi
}

# session_name mirrors src/lib.rs:62-78 exactly.
WS=/tmp/drover-sim.AbC123      ; check "plain basename"  "drover-drover-sim-AbC123" "x"
WS=/tmp/plain                  ; check "plain"           "drover-plain"      "$(lib::session_name)"
WS=/tmp/my.proj                ; check "dot to dash"     "drover-my-proj"    "$(lib::session_name)"
WS=/tmp/a_b-c                  ; check "underscore kept" "drover-a_b-c"      "$(lib::session_name)"
WS=/tmp/we!rd                  ; check "bang to dash"    "drover-we-rd"      "$(lib::session_name)"

# The report writer is a silent no-op with REPORT unset...
unset REPORT
lib::report_section "should not explode"
echo "  ok   report is a no-op with REPORT unset"

# ...and writes markdown when it is set.
REPORT="$(mktemp)"; export REPORT
lib::report_open "$REPORT" "selftest"
lib::report_section "a heading"
lib::report_line "a line"
got="$(grep -c '^## a heading$' "$REPORT")"
check "report_section writes an h2" "1" "$got"
rm -f "$REPORT"

# events_max_id degrades to 0 with no database.
WS="$(mktemp -d)"
check "no db yields cursor 0" "0" "$(lib::events_max_id)"
rmdir "$WS"

[ "$fail" -eq 0 ] || exit 1
echo "LIB SELFTEST PASS"
```

**Note the deliberately-wrong first `check`** (`"x"`): it must fail, proving the harness detects failure.
Replace `"x"` with `"$(lib::session_name)"` in Step 5 once `lib.sh` exists.

- [ ] **Step 2: Run the self-test to verify it fails**

Run: `chmod +x sim/lib_selftest.sh && ./sim/lib_selftest.sh`
Expected: FAIL — `. "$HERE/lib.sh"` errors with `No such file or directory`.

- [ ] **Step 3: Write `sim/lib.sh`**

```bash
#!/usr/bin/env bash
# sim/lib.sh — everything the two sim tiers share, so they cannot drift apart.
#
#   sim/simup.sh  fake tier   scripted python agents, tmux host, zero tokens
#   sim/live.sh   live tier   real `claude` agents, herdr host, real tokens
#
# Sourced, never executed. Callers set (or let these functions set): REPO_ROOT,
# DROVER_BIN, WS, SESSION, HOST, TEAM_IDS, REPORT.
#
# TWO SIDE EFFECTS, DECLARED. (1) `drover up` writes `/drover` slash commands
# into $HOME for every AI CLI on PATH (herd.rs:1632 -> setup.rs:179-203). The
# harness deliberately does NOT sandbox $HOME: the live run DEPENDS on that file
# existing and being version-current, and sandboxing only the fake tier would
# defeat the point of having a fake tier. (2) The temp workspace is PRESERVED on
# every path (D10) — nothing here deletes it.
#
# NOT a drover variable: DROVER_WS has zero references in the Rust tree. drover
# resolves its workspace by walking up from cwd. It is a fake_agent.py
# convention and stays in the fake tier.

REPO_ROOT="${REPO_ROOT:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)}"

# --- preflight -------------------------------------------------------------

lib::require_bin() { # NAME HINT
  command -v "$1" >/dev/null 2>&1 || {
    echo "FAIL: need $1 — $2" >&2
    exit 1
  }
}

# `simup.sh` only ever tested `-x` on the release binary, and the on-disk one was
# found five minors stale (v0.10.0 — no `gate`, no `dispatch`, no `task block`),
# which would have silently proven nothing.
lib::build_and_pin_binary() {
  (cd "$REPO_ROOT" && cargo build --release --quiet)
  export DROVER_BIN="${DROVER_BIN:-$REPO_ROOT/target/release/drover}"
  [ -x "$DROVER_BIN" ] || {
    echo "FAIL: no drover binary at $DROVER_BIN" >&2
    exit 1
  }
  local want got
  want="$(awk -F'"' '/^version = /{v=$2} END{print v}' "$REPO_ROOT/Cargo.toml")"
  got="$("$DROVER_BIN" --version | awk '{print $2}')"
  [ "$want" = "$got" ] || {
    echo "FAIL: binary is v$got but Cargo.toml says v$want — stale build" >&2
    exit 1
  }
  echo "   drover v$got — $DROVER_BIN"
}

# --- workspace -------------------------------------------------------------

lib::make_workspace() { # PREFIX
  WS="$(mktemp -d "${TMPDIR:-/tmp}/drover-${1:-sim}.XXXXXX")"
  export WS
  cd "$WS"
  echo "   workspace $WS"
}

lib::seed_root_repo() {
  git -C "$WS" init -b main -q
  git -C "$WS" config user.email sim@drover
  git -C "$WS" config user.name sim
}

lib::commit_all() { # MESSAGE
  git -C "$WS" add -A
  git -C "$WS" commit -qm "$1"
}

# `drover init` writes .gitignore + CLAUDE.md into the root tree (init.rs:55-60)
# and `drover up` does it again every launch. Commit them, so the post-run
# isolation assert measures what the AGENTS did, not what setup did.
lib::init_and_baseline() {
  "$DROVER_BIN" init >/dev/null
  lib::commit_all "chore: drover workspace setup"
}

# Team JSON arrives on stdin; only `name`, `runtime{command,args}` and
# `agents[{id,role,runtime?}]` exist in the schema (teams.rs:5-47) — there is no
# `model` field on a team, so per-class models go through `drover loadout set`.
lib::write_team() { # NAME  (JSON on stdin)
  python3 -c '
import json, pathlib, sys, yaml
ws, name = sys.argv[1], sys.argv[2]
team = json.load(sys.stdin)
p = pathlib.Path(ws, ".drover", "teams", f"{name}.yaml")
p.parent.mkdir(parents=True, exist_ok=True)
p.write_text(yaml.safe_dump(team, sort_keys=False))
' "$WS" "$1"
}

# Mirror of crate::session_name (src/lib.rs:62-78), in ONE place: the workspace
# basename with every char outside [A-Za-z0-9_-] mapped to '-', prefixed
# `drover-`. Bash parameter expansion, not `tr`, so no trailing newline becomes
# a stray '-'. NOTE it is not injective — `a.b` and `a-b` collide.
lib::session_name() {
  local base
  base="$(basename "$WS")"
  printf 'drover-%s' "${base//[^A-Za-z0-9_-]/-}"
}

# --- quiescence ------------------------------------------------------------

# No CLI exposes an event id or cursor: `drover tail` prints no id, has no
# --since and no --json, and --follow never terminates. So read the DB directly.
#
# Supervisor prods are EXCLUDED, and that is load-bearing rather than cosmetic:
# the prod nearest any sane quiet window is the per-agent stale nudge
# (nudge_cooldown_ms 90_000, herd.rs:597-598) — NOT momentum's 300s — so four
# independently nudged agents can space `nudge` events below a 45s window and
# starve quiescence forever. D9 requires that a stalled herd still yield a valid
# invariant verdict; supervisor noise about a stuck herd must not stop the
# harness declaring it stuck.
lib::events_max_id() {
  # `${WS:-}`, not `$WS`: the EXIT trap can fire from a pre-flight refusal
  # before make_workspace ever ran, and `set -u` would kill the trap itself.
  local db="${WS:-}/.drover/herd.db"
  [ -f "$db" ] || {
    printf '0'
    return 0
  }
  sqlite3 -readonly "$db" \
    "SELECT COALESCE(MAX(id),0) FROM events
      WHERE kind NOT IN ('nudge','nudge_fp','loop_break','momentum','herd_settled');" \
    2>/dev/null || printf '0'
}

# Prints `quiescent` or `cap`. ALWAYS returns 0 — both are valid verdicts (D9),
# and there is no retry loop, ever.
lib::wait_quiescent() { # QUIET_S MAX_S
  local quiet="$1" max="$2" start last last_change now now_id
  start="$(date +%s)"
  last="$(lib::events_max_id)"
  last_change="$start"
  while :; do
    sleep 2
    now_id="$(lib::events_max_id)"
    now="$(date +%s)"
    if [ "$now_id" != "$last" ]; then
      last="$now_id"
      last_change="$now"
    fi
    if [ $((now - last_change)) -ge "$quiet" ]; then
      printf 'quiescent'
      return 0
    fi
    if [ $((now - start)) -ge "$max" ]; then
      printf 'cap'
      return 0
    fi
  done
}

# --- panes -----------------------------------------------------------------

# The in-repo read_tail hardcodes `--source recent` (host.rs:188-201), which was
# observed returning empty; try recent-unwrapped first, fall back to visible,
# and RECORD which source produced the text and how many lines. A pane whose
# capture is empty is reported `capture unavailable` — never silently counted as
# evidence of anything (the "no panic" assert only counts non-empty captures).
lib::capture_panes() { # AGENT_IDS...
  local lines="${PANE_LINES:-200}" id text src n
  for id in "$@"; do
    src="recent-unwrapped"
    text="$(herdr agent read "$id" --source recent-unwrapped --lines "$lines" 2>/dev/null || true)"
    if [ -z "$text" ]; then
      src="visible"
      text="$(herdr agent read "$id" --source visible --lines "$lines" 2>/dev/null || true)"
    fi
    if [ -z "$text" ]; then
      lib::report_section "pane $id — capture unavailable"
      continue
    fi
    n="$(printf '%s\n' "$text" | wc -l | tr -d ' ')"
    lib::report_section "pane $id (source: $src, $n lines)"
    lib::report_code "$text"
    # Persist the EXACT bytes the report shows, so the "no panic" assert scans
    # them rather than issuing a second, differently-sourced read — a re-read
    # with only `recent-unwrapped` would come back empty for any pane that only
    # yielded to `visible`, and silently launder it into "no panic".
    mkdir -p "$WS/.drover/panes"
    printf '%s\n' "$text" >"$WS/.drover/panes/$id.txt"
    PANES_CAPTURED="${PANES_CAPTURED:-} $id"
  done
}

lib::close_herdr_panes() {
  local db="${WS:-}/.drover/herd.db" panes p
  [ -n "${WS:-}" ] || return 0
  [ -f "$db" ] || return 0
  panes="$(sqlite3 -readonly "$db" \
    "SELECT pane_id FROM agents WHERE pane_id IS NOT NULL
     UNION SELECT value FROM meta WHERE key = 'dash_pane';" 2>/dev/null || true)"
  for p in $panes; do
    herdr pane close "$p" >/dev/null 2>&1 || true
  done
}

# Trap body. Capture BEFORE teardown, on every path — simup.sh's trap destroyed
# the only evidence a live run has.
lib::teardown() {
  set +e
  # A beat-1 pre-flight refusal exits before make_workspace, so there is no
  # workspace, no panes and no report — say so and get out without shelling to
  # herdr four times.
  if [ -z "${WS:-}" ]; then
    return 0
  fi
  # Only if the run did not already capture them itself — live.sh captures early
  # so its "no panic" assert can read the scrollback, and a second read after
  # the panes are gone would overwrite good captures with empty ones.
  if [ -n "${TEAM_IDS:-}" ] && [ -z "${PANES_CAPTURED:-}" ] && [ "${HOST:-herdr}" != "tmux" ]; then
    lib::report_section "PANE SCROLLBACK"
    # shellcheck disable=SC2086
    lib::capture_panes $TEAM_IDS
  fi
  case "${HOST:-herdr}" in
  tmux) tmux kill-session -t "${SESSION:-none}" 2>/dev/null ;;
  *) lib::close_herdr_panes ;;
  esac
  echo
  echo "   workspace PRESERVED: ${WS:-<none>}"
  [ -n "${REPORT:-}" ] && echo "   report:              $REPORT"
  return 0
}

# --- forensics & asserts ---------------------------------------------------

lib::dump_forensics() {
  lib::report_cmd "goal" "$DROVER_BIN" goal
  lib::report_cmd "agents --all" "$DROVER_BIN" agents --all
  lib::report_cmd "task list" "$DROVER_BIN" task list
  lib::report_cmd "digest" "$DROVER_BIN" digest
  lib::report_cmd "dispatch status" "$DROVER_BIN" dispatch status
  lib::report_cmd "tail" "$DROVER_BIN" tail --limit 120
  lib::report_cmd "doctor --herd" "$DROVER_BIN" doctor --herd
}

# Root tree clean MODULO a documented noise allow-list. The allow-list is what
# keeps this an ISOLATION assert rather than a model-git-hygiene assert: the
# orchestrator and reviewer are non-writing roles with cwd = workspace
# (gitspace.rs:16-18, herd.rs:1795-1815) and the orchestrator is DOCTRINALLY
# REQUIRED to mutate that tree (`git checkout main && git merge --ff-only`,
# orchestrator.md:58). A worker dropping a source file in the root still fails.
# Sets ISOLATION_RAW to the unfiltered porcelain, which the report prints verbatim.
#
# AN ASSERT THAT COULD NOT RUN MUST NEVER READ AS SATISFIED. `git status` is
# checked for its EXIT CODE, not merely its output: a bare
# `ISOLATION_RAW="$(git ...)"` yields "" on failure, "" survives the filter, and
# `[ -z "$filtered" ]` then returns 0 = ISOLATED — laundering "could not
# measure" into "measured clean" while a leaked file sits in the tree. Errexit
# cannot save it, because the call site is `if lib::assert_worker_isolation;`
# and bash suspends `set -e` for the whole function body in a tested context.
# `require_bin git` closes only the git-missing path; a removed/corrupted .git,
# a reaped TMPDIR workspace and a `safe.directory` dubious-ownership refusal all
# keep git on PATH and still exit non-zero. So an unmeasurable tree returns 1.
#
# stderr goes to a temp file rather than `2>&1`, so the success path's
# ISOLATION_RAW stays byte-exact porcelain — a git warning printed alongside a
# rc=0 status would otherwise miss the noise allow-list and fake a FAIL. The
# temp file is in TMPDIR, never in $WS: writing into the tree under measurement
# would dirty the very thing being asserted.
lib::assert_worker_isolation() {
  local git_rc=0 err_file err_txt filtered
  # `${WS:-}`: unset is unmeasurable too, and under `set -u` a bare "$WS" would
  # kill the command-substitution subshell instead of reporting anything.
  if [ -z "${WS:-}" ]; then
    ISOLATION_RAW="<UNMEASURABLE: WS is unset — no workspace to measure>"
    return 1
  fi
  err_file="$(mktemp "${TMPDIR:-/tmp}/drover-isolation-err.XXXXXX")" || err_file=/dev/null
  ISOLATION_RAW="$(git -C "$WS" status --porcelain 2>"$err_file")" || git_rc=$?
  err_txt="$(cat "$err_file" 2>/dev/null || true)"
  [ "$err_file" = /dev/null ] || rm -f "$err_file"
  if [ "$git_rc" -ne 0 ]; then
    ISOLATION_RAW="<UNMEASURABLE: \`git -C $WS status --porcelain\` exited $git_rc>
$err_txt"
    return 1
  fi
  filtered="$(printf '%s\n' "$ISOLATION_RAW" |
    grep -Ev '(^[[:space:]]*$|__pycache__/|\.pytest_cache/|\.pyc$|\.orig$)' || true)"
  [ -z "$filtered" ]
}

# --- report ----------------------------------------------------------------
# Every one of these is a silent no-op when REPORT is unset, so the fake tier
# and simup.sh can call them freely.

lib::report_open() { # PATH TITLE
  REPORT="$1"
  export REPORT
  mkdir -p "$(dirname "$REPORT")"
  {
    echo "# $2"
    echo
  } >"$REPORT"
}

lib::report_section() { # HEADING
  [ -n "${REPORT:-}" ] || return 0
  {
    echo
    echo "## $1"
    echo
  } >>"$REPORT"
}

lib::report_line() { # TEXT
  [ -n "${REPORT:-}" ] || return 0
  echo "$1" >>"$REPORT"
}

lib::report_code() { # TEXT
  [ -n "${REPORT:-}" ] || return 0
  {
    echo '```'
    printf '%s\n' "$1"
    echo '```'
  } >>"$REPORT"
}

lib::report_cmd() { # LABEL CMD...
  [ -n "${REPORT:-}" ] || return 0
  local label="$1"
  shift
  local out rc=0
  # `out=$(...)` on its own line, then `rc=$?`, would abort the WHOLE script
  # under `set -e` the instant the recorded command failed — i.e. exactly when
  # the forensics matter. An `||` list is exempt from errexit, so a failing
  # command becomes DATA. This is also what carries spec 4c's
  # `doctor --herd || true` and beat 2's `drover doctor || true`: evidence,
  # never a gate. After Task 7, `doctor --herd` exits non-zero by design.
  out="$("$@" 2>&1)" || rc=$?
  lib::report_section "$label (exit $rc)"
  lib::report_code "$out"
}
```

- [ ] **Step 4: Syntax-check**

Run: `bash -n sim/lib.sh`
Expected: exit 0, no output. If `shellcheck` is installed, also run
`shellcheck -x sim/lib.sh` and fix anything above `info` level; it is not a prerequisite.

- [ ] **Step 5: Fix the deliberately-wrong self-test line and run it**

In `sim/lib_selftest.sh`, replace the first `check` line with:

```bash
WS=/tmp/drover-sim.AbC123      ; check "plain basename"  "drover-drover-sim-AbC123" "$(lib::session_name)"
```

Run: `./sim/lib_selftest.sh`
Expected: every line `ok`, final line `LIB SELFTEST PASS`.

- [ ] **Step 6: Delete the scaffold and commit**

```bash
rm sim/lib_selftest.sh
git add sim/lib.sh
git commit -m "feat(p5): sim/lib.sh — the shared harness for both sim tiers

simup.sh has had exactly one commit in its life (c7fc3c6, P1) and
predates every P4 feature. lib.sh owns everything genuinely shared so the
fake and live tiers cannot drift apart: build+version pin, workspace and
repo seeding, the team writer, the session-name mirror, pane scrollback
capture, teardown, quiescence, forensics, the isolation assert and the
markdown report writer.

Three things it fixes rather than merely moves. The build step now
asserts \`drover --version\` matches Cargo.toml — simup.sh only tested -x,
and the on-disk release binary was found five minors stale, with no
gate/dispatch/task-block at all. Pane scrollback is captured BEFORE
teardown on every path; simup.sh's trap destroyed the only evidence a
live run has. And quiescence EXCLUDES supervisor prods, because the
binding cooldown is the per-agent 90s nudge, not momentum's 300s — four
nudged agents would otherwise starve any sub-90s window forever, which is
exactly the stalled herd D9 says must still yield a verdict.

Co-Authored-By: Claude Opus 5 (1M context) <noreply@anthropic.com>"
```

---

### Task 9: `sim/live.sh` — the six beats

**Files:**
- Create: `sim/live.sh`

**Interfaces:**
- Consumes: every `lib::` function from Task 8; `drover doctor --herd` from Task 7.
- Produces: `sim/reports/<ts>-live.md`, and the sentinel line `LIVE RUN COMPLETE` on stdout.

**The five corrections this script exists to honour.**
1. **C6 — `--gate` is ADVISORY in the default `auto` mode** (`dispatch_disposition`, `herd.rs:555-571`).
   The run **must** `drover dispatch mode gated` **before** `up`, or T3 dispatches immediately and UC-2
   evaporates.
2. **B2 — `drover` is not on `PATH`** on this machine. Only the `dash` pane gets an absolute binary
   (`current_exe()`, `herd.rs:1742-1744`); agent panes run `claude` and every line of doctrine shells
   bare `drover`. Hard pre-flight refusal, not a code change. A *mismatched* `drover` on PATH is worse
   than none, so the version is compared too.
3. **B3 — herdr agent names are a global namespace.** `herdr agent start` bails `agent_name_taken`;
   drover passes no workspace/tab scoping and `choose_host` **discards the session name entirely** on
   the herdr arm (`HerdrHost` is a fieldless unit struct). A stale pane drover forgot aborts `up`
   mid-loop. Pre-flight via `herdr agent list` — which **errors with rc=1 when the server is down**
   (`Error: Os { code: 2 … }`, socket missing), so a non-zero exit must be read as "no agents", not as
   a failure.
4. **Beat ④ must wait for the `gate_pending` EVENT, not poll `dispatch status`.** `dispatch status`'s
   `gates:` block reads `pending_gates()` — a pure `meta` scan that `task create --gate` makes true
   *synchronously* at create time — so the poll would return on the first try and the approval would
   land before any dispatch pass ever evaluated T3. That is a **false pass**: it would succeed just as
   reliably against an engine with gating deleted. `gate_pending` is emitted by `dispatch_pass`'s
   `Gated` arm via `surface_once` (`herd.rs:1215-1219`) **before** `pick_agent`, so it fires even with
   zero idle workers and proves a real pass saw T3 and withheld it.
5. **`drover doctor || true` must run against the run's OWN workspace** (after `make_workspace`).
   Before it, `find_workspace` would resolve the operator's ambient `.drover`, migrate that db, and —
   with Task 7's new exit code — abort the run under `set -e` on unrelated state.

- [ ] **Step 1: Write the script**

Create `sim/live.sh`:

```bash
#!/usr/bin/env bash
# ============================================================================
# drover LIVE PROVING RUN — this spends REAL TOKENS.
#
#   Four real `claude` agents (orchestrator, worker-1, worker-2, reviewer) are
#   launched by `drover up` into real herdr panes, read an injected /drover
#   slash command, join, and work a seeded pooled+gated task DAG in a throwaway
#   git repo. Nothing in this file is ever run by ./gate.sh, and nothing should
#   be — it is opt-in, run by hand, and needs an interactive confirmation.
#
#   LIVE_RUNTIME=fake  runs the ENTIRE harness against sim/fake_agent.py at
#   zero token cost, in seconds, deterministically. Run that first: if the live
#   run then fails, you know it is drover or the model, not the harness.
#
#   SIDE EFFECT: `drover up` writes /drover slash commands into $HOME for every
#   AI CLI on PATH. The harness does not sandbox $HOME — the live run depends on
#   that file being version-current.
#
#   The workspace is PRESERVED on every path. The report is the evidence.
# ============================================================================
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$HERE/.." && pwd)"
# shellcheck source=lib.sh
. "$HERE/lib.sh"

LIVE_RUNTIME="${LIVE_RUNTIME:-claude}"
HOST=herdr                          # both tiers, so the fake tier rehearses herdr too
# Tier defaults FIRST, then the operator's environment overrides them — the
# other order makes the fake tier's budgets dead code and silently discards an
# explicit GATE_WAIT_S.
if [ "$LIVE_RUNTIME" = "fake" ]; then
  QUIET_S="${QUIET_S:-5}"; GATE_WAIT_S="${GATE_WAIT_S:-10}"
  MAX_S="${MAX_S:-180}";   ROSTER_WAIT_S="${ROSTER_WAIT_S:-120}"
else
  QUIET_S="${QUIET_S:-45}"; GATE_WAIT_S="${GATE_WAIT_S:-30}"
  MAX_S="${MAX_S:-600}";    ROSTER_WAIT_S="${ROSTER_WAIT_S:-540}"
fi
SIM_DEADLINE=$((MAX_S + 60))        # the stand-in's 120s default is 5x shorter than MAX_S
SIM_RECV_TIMEOUT="${SIM_RECV_TIMEOUT:-5}"
LIVE_MODEL_ORCH="${LIVE_MODEL_ORCH:-opus}"
LIVE_MODEL_WORKER="${LIVE_MODEL_WORKER:-haiku}"
LIVE_MODEL_REVIEWER="${LIVE_MODEL_REVIEWER:-sonnet}"
TEAM_IDS="orchestrator worker-1 worker-2 reviewer"
export TEAM_IDS HOST

trap lib::teardown EXIT

# ---------------------------------------------------------------- beat 1 ---
echo ">> 1. preconditions (before a single token)"

if [ "$LIVE_RUNTIME" = "claude" ] && [ "${LIVE_CONFIRM:-}" != "1" ]; then
  printf '   This spends real tokens on 4 live claude agents. Continue? [y/N] '
  read -r reply
  case "$reply" in [yY]*) : ;; *) echo "   aborted"; exit 1 ;; esac
fi

lib::require_bin git    "install git"
lib::require_bin python3 "install python3"
lib::require_bin sqlite3 "install sqlite3 (the harness reads the event cursor directly)"
lib::require_bin herdr  "install herdr — https://herdr.dev"
python3 -c 'import yaml' 2>/dev/null || { echo "FAIL: need python3 + pyyaml" >&2; exit 1; }

lib::build_and_pin_binary
PINNED_VERSION="$("$DROVER_BIN" --version | awk '{print $2}')"

if [ "$LIVE_RUNTIME" = "claude" ]; then
  # B2: only the dash pane gets an absolute binary (current_exe(),
  # herd.rs:1742-1744). Agent panes run `claude`, and every line of doctrine
  # then shells bare `drover`. A MISMATCHED drover on PATH is worse than none.
  command -v drover >/dev/null 2>&1 || {
    echo "FAIL: \`drover\` is not on PATH, but every line of join doctrine shells it bare." >&2
    echo "      Install it first:  (cd $REPO_ROOT && cargo install --path .)" >&2
    exit 1
  }
  path_version="$(drover --version | awk '{print $2}')"
  [ "$path_version" = "$PINNED_VERSION" ] || {
    echo "FAIL: \`drover\` on PATH is v$path_version, this run builds v$PINNED_VERSION." >&2
    echo "      Reinstall:  (cd $REPO_ROOT && cargo install --path . --force)" >&2
    exit 1
  }
  lib::require_bin claude "install the claude CLI"
  claude --version >/dev/null || { echo "FAIL: \`claude --version\` does not run" >&2; exit 1; }
fi

# B3: herdr agent names are a GLOBAL namespace — drover passes no workspace or
# tab scoping (host.rs:156-168) and choose_host discards the session name
# entirely on the herdr arm. A stale pane drover has forgotten aborts `up`
# mid-loop with agent_name_taken. Note `herdr agent list` exits 1 when the
# server is down (missing socket), which means "no agents", not a failure.
existing="$(herdr agent list 2>/dev/null || true)"
# Whole-name match on the first column. An unanchored substring test would
# refuse to start because of an unrelated agent called `my-worker-1x`, and no
# flag could override it.
existing_names=" $(printf '%s\n' "$existing" | awk 'NF {print $1}' | tr '\n' ' ') "
for id in $TEAM_IDS dash; do
  case "$existing_names" in
    *" $id "*)
      echo "FAIL: a herdr agent named '$id' already exists — close it first" >&2
      echo "      herdr agent list   # then: herdr pane close <pane_id>" >&2
      exit 1 ;;
  esac
done
if [ -n "$existing" ]; then
  echo "   ! herdr server is already up — pane env comes from the SERVER's"
  echo "     environment, not from this shell (host.rs:156-168 passes no --env)."
fi

# ---------------------------------------------------------------- beat 2 ---
echo ">> 2. seed the workspace and launch"
lib::make_workspace live
REPORT="$REPO_ROOT/sim/reports/$(date +%Y%m%d-%H%M%S)-live.md"
lib::report_open "$REPORT" "drover live proving run — $(date -u +%Y-%m-%dT%H:%M:%SZ)"
lib::report_section "CONFIG"
lib::report_code "runtime:   $LIVE_RUNTIME
drover:    $PINNED_VERSION ($DROVER_BIN)
host:      $HOST
models:    orchestrator=$LIVE_MODEL_ORCH worker=$LIVE_MODEL_WORKER reviewer=$LIVE_MODEL_REVIEWER
budget:    QUIET_S=$QUIET_S MAX_S=$MAX_S GATE_WAIT_S=$GATE_WAIT_S
workspace: $WS"

lib::seed_root_repo
cat >"$WS/stats.py" <<'PY'
#!/usr/bin/env python3
"""Read whitespace-separated numbers on stdin; print count, mean, min, max."""
import sys


def main() -> int:
    values = [float(tok) for tok in sys.stdin.read().split()]
    if not values:
        print("no input")
        return 1
    print(f"count {len(values)}")
    print(f"mean  {sum(values) / len(values)}")
    print(f"min   {min(values)}")
    print(f"max   {max(values)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
PY
lib::commit_all "chore: root"
lib::init_and_baseline
SESSION="$(lib::session_name)"

# Environment evidence, NOT a gate — and it must run HERE, against this run's own
# workspace. Before make_workspace it would resolve the operator's ambient
# .drover, migrate that db, and (with doctor's new exit code) abort under set -e.
lib::report_cmd "doctor (environment)" "$DROVER_BIN" doctor

# C6: a `required` gate is withheld ONLY in `gated` mode — auto treats the
# --gate flag as advisory (herd.rs:555-571). Set it BEFORE up, so the whole run
# is gated from tick zero.
"$DROVER_BIN" dispatch mode gated

if [ "$LIVE_RUNTIME" = "fake" ]; then
  python3 -c '
import json, sys
b, ws, fake, deadline, recv = sys.argv[1:6]
def rt(role, aid):
    return {"command": "env",
            "args": [f"DROVER_BIN={b}", f"DROVER_WS={ws}",
                     f"SIM_DEADLINE={deadline}", f"SIM_RECV_TIMEOUT={recv}",
                     "python3", fake, role, aid]}
print(json.dumps({"name": "live", "agents": [
    {"id": "orchestrator", "role": "orchestrator", "runtime": rt("orchestrator", "orchestrator")},
    {"id": "worker-1",     "role": "worker",       "runtime": rt("worker", "worker-1")},
    {"id": "worker-2",     "role": "worker",       "runtime": rt("worker", "worker-2")},
    {"id": "reviewer",     "role": "reviewer",     "runtime": rt("reviewer", "reviewer")}]}))
' "$DROVER_BIN" "$WS" "$HERE/fake_agent.py" "$SIM_DEADLINE" "$SIM_RECV_TIMEOUT" |
    lib::write_team live
else
  # The ids are NOT cosmetic: worker.md:29 hard-codes
  # `drover send <your-id> orchestrator "…"`, so the orchestrator must
  # literally be `orchestrator`. This is also why the script writes its own
  # team file rather than trusting the ambient one.
  printf '%s' '{"name":"live",
    "runtime":{"command":"claude","args":["--dangerously-skip-permissions"]},
    "agents":[{"id":"orchestrator","role":"orchestrator"},
              {"id":"worker-1","role":"worker"},
              {"id":"worker-2","role":"worker"},
              {"id":"reviewer","role":"reviewer"}]}' | lib::write_team live
  # Model is a per-CLASS loadout field (loadout.rs:24-50), never a team-YAML
  # field — so worker-1 and worker-2 necessarily share one model. Set through
  # the CLI, never by hand-writing YAML: a hand-written loadout silently drops
  # the class's default `subagents` (loadout.rs:227-233).
  "$DROVER_BIN" loadout set orchestrator --model "$LIVE_MODEL_ORCH"
  "$DROVER_BIN" loadout set worker       --model "$LIVE_MODEL_WORKER"
  "$DROVER_BIN" loadout set reviewer     --model "$LIVE_MODEL_REVIEWER"
fi

# NO --goal, deliberately: the orchestrator joins with nothing to decompose, so
# it cannot race the script's seeding. This beat IS the never-witnessed chain —
# herdr pane spawn, a real CLI per pane, the /drover inject, wait_ready, join.
echo ">>    drover up --team live (no --goal) …"
up_start="$(date +%s)"
"$DROVER_BIN" up --team live --no-attach
up_elapsed=$(( $(date +%s) - up_start ))
lib::report_section "BEAT 2 — up"
lib::report_line "\`drover up\` wall clock: ${up_elapsed}s (bounded by 4 x (90s wait_ready + 120s join), sequential)"

# ---------------------------------------------------------------- beat 3 ---
echo ">> 3. wait for the roster, then seed the DAG"
roster_deadline=$(( $(date +%s) + ROSTER_WAIT_S ))
while :; do
  active="$("$DROVER_BIN" agents --json 2>/dev/null || true)"
  missing=""
  for id in $TEAM_IDS; do
    # `agents --json` is NDJSON — one AgentRecord per line — so an agent's id
    # and status are always on the SAME line and a single grep is sound.
    joined="$(printf '%s\n' "$active" | grep -c "\"id\":\"$id\".*\"status\":\"active\"" || true)"
    [ "${joined:-0}" -ge 1 ] || missing="$missing $id"
  done
  [ -z "$missing" ] && break
  [ "$(date +%s)" -ge "$roster_deadline" ] && break
  sleep 3
done
lib::report_section "BEAT 3 — roster"
lib::report_line "agents not active at seed time:${missing:- none}"
# The next beat creates every task AS the orchestrator (task create requires a
# live joined creator, main.rs:1444). If it never joined, seeding dies under
# `set -e` with no forensics, no ASSERTED table and no verdict — so refuse here,
# loudly, with the dump.
case " $missing " in
  *" orchestrator "*)
    echo "FAIL: orchestrator never joined within ${ROSTER_WAIT_S}s — cannot seed the DAG" >&2
    lib::report_section "BEAT 3 — HARNESS FAIL"
    lib::report_line "orchestrator never reached \`active\` within ${ROSTER_WAIT_S}s"
    lib::dump_forensics
    exit 1 ;;
esac
lib::report_cmd "agents --all at seed time" "$DROVER_BIN" agents --all
# UC-1's STATED PRECONDITION (spec 4d beat 3): each worker's open-task count
# immediately before seeding. Without it, "one pass filled both workers" is
# unfalsifiable — a worker that was already loaded proves nothing.
db="$WS/.drover/herd.db"
lib::report_section "BEAT 3 — open-task counts immediately before seeding (UC-1 precondition)"
lib::report_code "$(sqlite3 -readonly "$db" \
  "SELECT COALESCE(assigned_to,'<pooled>'), COUNT(*) FROM tasks
    WHERE status IN ('queued','claimed') GROUP BY assigned_to;" 2>/dev/null || echo 'none')"

# `task create` requires a live joined creator (main.rs:1444), so the script
# seeds AS THE ORCHESTRATOR — that IS the operator path, and the tasks then read
# as the orchestrator's own plan. There is no --json on task create; the id is
# parsed off stdout as t-[0-9a-z]{6}.
newtask() { # --role worker --title … [--after id] [--gate]
  local out
  out="$("$DROVER_BIN" task create orchestrator "$@")"
  printf '%s\n' "$out" | tr ' ' '\n' | grep -m1 '^t-' || {
    echo "FAIL: could not parse a task id out of: $out" >&2
    exit 1
  }
}

T1="$(newtask  --role worker --title "add a --json output flag to stats.py"           --body "stats.py lives in the repo root. Add a --json flag that prints the same four statistics as a single JSON object. Keep the existing text output as the default.")"
T1B="$(newtask --role worker --title "add a --quiet flag to stats.py"                 --body "stats.py lives in the repo root. Add a --quiet flag that prints only the mean, with no labels.")"
T2="$(newtask  --role worker --title "add a test covering --json" --after "$T1"       --body "Add test_stats.py covering the --json flag from the prior task.")"
T3="$(newtask  --role worker --title "document the new flags in README" --gate         --body "Add a short Usage section to README.md describing --json and --quiet.")"

lib::report_line "seeded T1=$T1 T1b=$T1B T2=$T2 (after T1) T3=$T3 (gated)"
lib::report_cmd "task list after seeding" "$DROVER_BIN" task list

# ---------------------------------------------------------------- beat 4 ---
echo ">> 4. publish the mission, then play the operator"
# publish_goal (herd.rs:345-350) writes only `meta` and never touches `tasks`,
# so the seeded DAG survives. Worded to point AT the board rather than invite a
# re-decompose.
"$DROVER_BIN" create "Ship the stats.py improvements. The plan is already on the board: see \`drover task ready\`. See it through, review it, and integrate it onto \`main\`."

# Wait for drover to actually REFUSE T3 before approving it. Polling
# `dispatch status` instead would be a FALSE PASS: its gates: block reads
# pending_gates(), a pure meta scan that `task create --gate` makes true
# synchronously at create time, so the poll returns on the first try — within a
# fraction of the 3s herder tick — and the approval lands before any dispatch
# pass ever evaluated T3. The gate_pending EVENT is emitted by dispatch_pass's
# Gated arm via surface_once, BEFORE pick_agent, so it fires even with zero idle
# workers and proves a real pass saw T3 and withheld it.
gate_deadline=$(( $(date +%s) + GATE_WAIT_S ))
gate_seen=""
while [ "$(date +%s)" -lt "$gate_deadline" ]; do
  n="$(sqlite3 -readonly "$db" \
      "SELECT COUNT(*) FROM events WHERE kind='gate_pending' AND task_id='$T3';" 2>/dev/null || echo 0)"
  if [ "${n:-0}" -ge 1 ]; then gate_seen=1; break; fi
  sleep 1
done
if [ -z "$gate_seen" ]; then
  echo "FAIL: no gate_pending event for $T3 within ${GATE_WAIT_S}s — the gate was never evaluated" >&2
  lib::report_section "BEAT 4 — HARNESS FAIL"
  lib::report_line "no \`gate_pending\` event for $T3 within ${GATE_WAIT_S}s"
  lib::dump_forensics
  exit 1
fi
"$DROVER_BIN" gate approve "$T3"
lib::report_section "BEAT 4 — gate"
lib::report_line "gate_pending observed for $T3, then approved"

# ---------------------------------------------------------------- beat 5 ---
echo ">> 5. wait for quiescence (no retry loop, ever)"
VERDICT="$(lib::wait_quiescent "$QUIET_S" "$MAX_S")"
echo "   terminator: $VERDICT"

# ---------------------------------------------------------------- beat 6 ---
echo ">> 6. assert · observe · report"
lib::report_section "BEAT 5 — terminator"
lib::report_line "terminated by: **$VERDICT** (QUIET_S=$QUIET_S MAX_S=$MAX_S, measured from when \`up\` returned)"

# The assertion step captures doctor's exit code rather than propagating it, so
# a violation is recorded as a failed ASSERT rather than aborting the reporting
# under set -e.
set +e
doctor_out="$("$DROVER_BIN" doctor --herd 2>&1)"; doctor_rc=$?
set -e
# `cmd; rc=$?` would abort under `set -e` before rc was ever assigned.
if lib::assert_worker_isolation; then isolation_rc=0; else isolation_rc=1; fi

# Panes are captured now, not at teardown, so the remaining asserts can read
# them. lib::teardown skips a second capture once PANES_CAPTURED is set.
lib::report_section "PANE SCROLLBACK"
# shellcheck disable=SC2086
lib::capture_panes $TEAM_IDS

# "No panic" is counted ONLY over panes whose capture is non-empty — a pane we
# could not read is reported `capture unavailable` and is never laundered into
# evidence that nothing crashed.
panic_panes=""
for id in ${PANES_CAPTURED:-}; do
  # The saved capture, NOT a fresh read — same bytes as the report, and a pane
  # reported `capture unavailable` never made it into PANES_CAPTURED at all.
  if grep -q "panicked at" "$WS/.drover/panes/$id.txt" 2>/dev/null; then
    panic_panes="$panic_panes $id"
  fi
done

# "No crashed pane" is LIVE-TIER ONLY: the fake stand-in exits by design — its
# orchestrator returns immediately after `drover goal done` — so in the fake
# tier an exited process is an observation, not a failure.
crashed=""
if [ "$LIVE_RUNTIME" = "claude" ]; then
  for pane in $(sqlite3 -readonly "$db" \
      "SELECT pane_id FROM agents WHERE pane_id IS NOT NULL;" 2>/dev/null || true); do
    info="$(herdr pane process-info --pane "$pane" 2>/dev/null || true)"
    case "$info" in *foreground_processes*) : ;; *) crashed="$crashed $pane" ;; esac
  done
fi

# Every pooled task whose prerequisites are ALL satisfied at quiescence either
# has an assignee or is honestly reported stranded. Scoped that way on purpose:
# a still-blocked pooled task is excluded from `dispatchable_tasks`, so it can
# never appear in the stranded list — asserting over it would be asserting that
# a model finished the relay, which is D2's line exactly.
unaccounted="$(sqlite3 -readonly "$db" \
  "SELECT t.id FROM tasks t
    WHERE t.target_role IS NOT NULL AND t.assigned_to IS NULL
      AND t.status = 'queued'
      AND NOT EXISTS (SELECT 1 FROM task_deps d JOIN tasks p ON p.id = d.depends_on_id
                       WHERE d.task_id = t.id AND p.status != 'done');" 2>/dev/null || true)"
stranded_out="$("$DROVER_BIN" dispatch status 2>&1 || true)"
frontier_ok=1
for tid in $unaccounted; do
  case "$stranded_out" in *"$tid"*) : ;; *) frontier_ok=0 ;; esac
done

# UC-2's whole claim: gate_pending < gate_approved < task_dispatch, strictly
# increasing, with no task_dispatch earlier than gate_approved. Requiring
# gate_pending is what makes this non-vacuous — an ordering assert alone would
# pass just as reliably against an engine with gating deleted, or one left in
# `auto` mode where the --gate flag is merely advisory.
gate_order="$(sqlite3 -readonly "$db" \
  "SELECT kind FROM events
    WHERE task_id='$T3' AND kind IN ('gate_pending','gate_approved','task_dispatch')
    ORDER BY id;" 2>/dev/null || true)"
gate_flat="$(printf '%s' "$gate_order" | tr '\n' ',')"
case "$gate_flat" in
  "gate_pending,gate_approved,task_dispatch"*) uc2=PASS ;;
  "gate_pending,gate_approved"*) uc2="INCOMPLETE (withheld and released, never dispatched)" ;;
  *) uc2="**FAIL** ($gate_flat)" ;;
esac

verdict() { [ "$1" -eq 0 ] && echo PASS || echo "**FAIL**"; }

lib::report_section "ASSERTED — drover's own guarantee"
lib::report_line "| assert | result |"
lib::report_line "|---|---|"
lib::report_line "| \`doctor --herd\` exits 0 | $( [ "$doctor_rc" -eq 0 ] && echo PASS || echo "**FAIL** (exit $doctor_rc)") |"
lib::report_line "| no writing agent wrote outside its worktree | $(verdict "$isolation_rc") |"
lib::report_line "| no panic in any captured pane | $( [ -z "$panic_panes" ] && echo PASS || echo "**FAIL** ($panic_panes)") |"
lib::report_line "| no crashed pane at teardown | $( [ "$LIVE_RUNTIME" != "claude" ] && echo "n/a (fake tier)" || { [ -z "$crashed" ] && echo PASS || echo "**FAIL** ($crashed)"; }) |"
lib::report_line "| every ready pooled task assigned or reported stranded | $( [ "$frontier_ok" -eq 1 ] && echo PASS || echo "**FAIL** ($unaccounted)") |"
lib::report_line "| UC-2 gate ordering for $T3 | $uc2 |"
lib::report_line "| panes captured | ${PANES_CAPTURED:-none} |"
lib::report_section "doctor --herd (exit $doctor_rc)"
lib::report_code "$doctor_out"
lib::report_section "git status --porcelain (verbatim, unfiltered)"
lib::report_code "${ISOLATION_RAW:-<clean>}"

lib::report_section "OBSERVED — model competence, never asserted"
lib::report_cmd "goal" "$DROVER_BIN" goal
lib::report_cmd "git log --oneline main" git -C "$WS" log --oneline main
lib::report_cmd "dispatch status" "$DROVER_BIN" dispatch status
lib::report_cmd "task list" "$DROVER_BIN" task list
lib::report_cmd "tail" "$DROVER_BIN" tail --limit 200
lib::report_section "UC-1 — pooled self-saturation"
# RAW dispatch timestamps, not gaps: the question two seeded tasks exist to
# answer is whether ONE dispatch pass loaded BOTH workers, and only the absolute
# times can answer it. The herder ticks every 3s, so two dispatch stamps within
# a few ms came from one pass; ~3000ms apart means two passes and no saturation.
lib::report_code "$(sqlite3 -readonly "$db" \
  "SELECT t.id, t.status, COALESCE(t.assigned_to,'-'),
          (SELECT MIN(e1.ts) FROM events e1 WHERE e1.task_id=t.id AND e1.kind='task_create')
            AS created,
          COALESCE((SELECT MIN(e2.ts) FROM events e2
                     WHERE e2.task_id=t.id AND e2.kind='task_dispatch'), 0) AS dispatched
     FROM tasks t WHERE t.id IN ('$T1','$T1B','$T2','$T3') ORDER BY dispatched;" 2>/dev/null ||
  echo 'unavailable')"
lib::report_line "(columns: id · status · assignee · task_create ts · task_dispatch ts, 0 = never dispatched)"
lib::report_line "UC-1 reads on T1/T1b: two \`dispatched\` stamps a few ms apart = ONE pass loaded both workers; ~3000ms apart = two passes."
lib::report_code "$(sqlite3 -readonly "$db" \
  "SELECT COUNT(DISTINCT ts) FROM events
    WHERE kind='task_dispatch' AND task_id IN ('$T1','$T1B');" 2>/dev/null || echo '?')"
lib::report_line "(distinct dispatch timestamps across T1+T1b — 1 means a single pass filled both)"
lib::report_section "C2 doctrine gap"
lib::report_line "\`task block\`/\`unblock\` appears in ZERO model-facing text — not JOIN_BODY, not any src/roles/*.md. A live orchestrator cannot use v0.15.0's flagship feature. Reported, not fixed (spec §7)."

echo
echo "LIVE RUN COMPLETE — verdict: $VERDICT, doctor --herd exit $doctor_rc"
[ "$doctor_rc" -eq 0 ]   || echo "   ⚠ ASSERT FAILED: doctor --herd exited $doctor_rc"
[ "$isolation_rc" -eq 0 ] || echo "   ⚠ ASSERT FAILED: root tree dirty outside the noise allow-list, or UNMEASURABLE — see the verbatim git status section"
[ -z "$panic_panes" ]     || echo "   ⚠ ASSERT FAILED: panic in pane(s):$panic_panes"
[ -z "$crashed" ]         || echo "   ⚠ ASSERT FAILED: dead pane(s):$crashed"
[ "$frontier_ok" -eq 1 ]  || echo "   ⚠ ASSERT FAILED: ready pooled task(s) neither assigned nor stranded:$unaccounted"
```

**Note the exit code.** The script does **not** `exit 1` on a failed ASSERT: D10 preserves the workspace
and the report is the deliverable, so every assert is recorded rather than aborting the reporting. The
`⚠` lines and the report's ASSERTED table are the verdict. The only hard `exit 1`s are pre-flight
refusals (beat ①) and the missing `gate_pending` event (beat ④), both of which mean *the harness could
not run*, not *the herd failed*.

- [ ] **Step 2: Syntax-check**

Run: `chmod +x sim/live.sh && bash -n sim/live.sh`
Expected: exit 0, no output.

- [ ] **Step 3: Run the fake tier — the whole harness at zero token cost**

Run: `LIVE_RUNTIME=fake ./sim/live.sh`
Expected: reaches `LIVE RUN COMPLETE`, writes `sim/reports/<ts>-live.md`, and prints the preserved
workspace path. **This is the beat that proves the harness free**: preconditions, DAG seeding, the
`gate_pending` wait, approval, quiescence, `doctor --herd`, and the report all exercised.

This will boot a herdr server if one is not running (`HerdrHost::ensure_server`), which is expected —
both tiers use the herdr host on purpose, so the fake tier also rehearses herdr pane spawn and
`wait_ready`.

**If it fails, read the report first** — it contains the forensics. Two known-shaky spots to check
before blaming drover: the roster poll's `grep -c` over `agents --json` (NDJSON, one object per line,
so an agent's `id` and `status` are on the same line — verify the pattern actually matches real output
and fix the pattern, not the assert), and `date +%s` arithmetic under `set -u`.

- [ ] **Step 4: Confirm the report is real**

Run: `ls -la sim/reports/ && tail -40 sim/reports/*-live.md`
Expected: one markdown file with a CONFIG block, the beat sections, an ASSERTED table, the verbatim
`doctor --herd` output with its exit code, and the OBSERVED section.

- [ ] **Step 5: Commit**

```bash
git add sim/live.sh
git commit -m "feat(p5): sim/live.sh — the live proving run, in six beats

Two tiers off one script: LIVE_RUNTIME=fake proves the whole harness at
zero token cost in seconds, LIVE_RUNTIME=claude spends real tokens on
four live agents. Both use the herdr host, so the fake tier rehearses
herdr pane spawn and wait_ready too.

Three things it gets right that the obvious version gets wrong. It sets
\`dispatch mode gated\` BEFORE up, because a required gate is withheld only
in gated mode — in the default auto mode the flag is advisory and UC-2
evaporates. It waits for the gate_pending EVENT rather than polling
dispatch status, whose gates: block is a pure meta scan that is true from
create time and would return before any dispatch pass evaluated the task
— a false pass that would succeed against an engine with gating deleted.
And it runs \`drover doctor\` only after make_workspace, since before that
it would resolve the operator's ambient .drover, migrate it, and abort
the run on unrelated state.

Launches without --goal so the orchestrator cannot race the seeding, and
seeds TWO independent ready pooled tasks so UC-1 is genuine fan-out
rather than a single dispatch.

Co-Authored-By: Claude Opus 5 (1M context) <noreply@anthropic.com>"
```

---

### Task 10: `sim/simup.sh` refactored onto `lib.sh`

Same behaviour, same `SIM PASS: isolation + integration verified` sentinel. **`./sim/simup.sh` staying
green is the regression guard for the whole `lib.sh` extraction.**

**Files:**
- Modify: `sim/simup.sh`

Its three asserts **stay in `simup.sh`**: two are `fake_agent.py`-specific (artifact filename `:131`,
commit subject `:134`), and the **strict whole-root-tree clean** assert (`:122-127`) also stays rather
than moving to `lib.sh` — its orchestrator is deterministic, so the strict form is honest for the sim
and not for a live model.

- [ ] **Step 1: Capture the baseline**

Run: `./sim/simup.sh; echo "rc=$?"`
Expected: `SIM PASS: isolation + integration verified`, `rc=0`, ~13 s. **If this is red before you
change anything, stop and report it** — you cannot regression-guard against a red baseline.

- [ ] **Step 2: Rewrite `sim/simup.sh`**

```bash
#!/usr/bin/env bash
# End-to-end sim: the REAL drover binary, a real tmux pane host, and scripted
# python agents (sim/fake_agent.py). It proves three things at once:
#   1. the mission completes  — `drover goal` reaches STATUS: complete
#   2. integration works      — worker-1 AND coder-1 commits land on main
#   3. isolation holds        — no agent wrote outside its own worktree, so
#                               the root tree is clean after integration
# Durable: a fresh temp workspace + fresh tmux session every run, so it can be
# run back-to-back. Prints `SIM PASS: isolation + integration verified`.
#
# Shares sim/lib.sh with the live tier, so the two cannot drift apart. The three
# asserts below stay HERE: two are fake_agent.py-specific, and the strict
# whole-root-tree clean form is honest only because this orchestrator is
# deterministic (live.sh uses the allow-list form instead).
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$HERE/.." && pwd)"
# shellcheck source=lib.sh
. "$HERE/lib.sh"

HOST=tmux
export HOST
lib::require_bin tmux    "install tmux"
lib::require_bin git     "install git"
lib::require_bin python3 "install python3"
python3 -c 'import yaml' 2>/dev/null || { echo "FAIL: need python3 + pyyaml" >&2; exit 1; }
lib::build_and_pin_binary

lib::make_workspace sim
export DROVER_WS="$WS"        # a fake_agent.py convention; not a drover variable
SESSION="$(lib::session_name)"
trap lib::teardown EXIT

lib::seed_root_repo
echo "# sim" >"$WS/README.md"
lib::commit_all "chore: root"

# Each agent's runtime is `env DROVER_BIN=… DROVER_WS=… python3 fake_agent.py
# <role> <id>`. Wrapping in `env` bakes the vars into the pane command itself,
# so they reach the agent regardless of pane-host environment propagation.
python3 -c '
import json, sys
b, ws, fake = sys.argv[1:4]
def rt(role, aid):
    return {"command": "env",
            "args": [f"DROVER_BIN={b}", f"DROVER_WS={ws}", "python3", fake, role, aid]}
print(json.dumps({"name": "sim", "agents": [
    {"id": "orchestrator", "role": "orchestrator", "runtime": rt("orchestrator", "orchestrator")},
    {"id": "coder-1",      "role": "coder",        "runtime": rt("coder", "coder-1")},
    {"id": "worker-1",     "role": "worker",       "runtime": rt("worker", "worker-1")},
    {"id": "reviewer",     "role": "reviewer",     "runtime": rt("reviewer", "reviewer")}]}))
' "$DROVER_BIN" "$WS" "$HERE/fake_agent.py" | lib::write_team sim

lib::init_and_baseline

echo ">> launching herd (tmux host, no-attach)…"
"$DROVER_BIN" up --host tmux --team sim --goal "produce artifacts" --fresh --no-attach

# --- Wait for the mission to complete (goal reaches STATUS: complete) ---
# Capture into a var rather than `drover goal | grep -q`: under `set -o
# pipefail`, grep -q closing the pipe early makes drover exit on SIGPIPE, so
# the pipeline would report failure even on a match.
done=""
for _ in $(seq 1 150); do
  goal_out="$("$DROVER_BIN" goal 2>/dev/null || true)"
  case "$goal_out" in
    *"STATUS: complete"*) done=1; break ;;
  esac
  sleep 1
done
if [ -z "$done" ]; then
  echo "FAIL: goal never completed within 150s"
  # Every lib::report_* writer is a no-op while REPORT is unset, so open one
  # here (and cat it) or lib::dump_forensics silently does nothing at all.
  lib::report_open "$(mktemp "${TMPDIR:-/tmp}/drover-simup-forensics.XXXXXX")" "simup failure forensics"
  lib::dump_forensics
  cat "$REPORT"
  "$DROVER_BIN" goal            || true
  "$DROVER_BIN" agents --all    || true
  "$DROVER_BIN" task list       || true
  "$DROVER_BIN" digest          || true
  "$DROVER_BIN" tail --limit 60 || true
  exit 1
fi

# --- Assertions on the root tree ---
cd "$WS"
git checkout -q main

# 1. Both doers' artifacts merged into main.
if ! ls worker-1-*.txt >/dev/null 2>&1 || ! ls coder-1-*.txt >/dev/null 2>&1; then
  echo "FAIL: doer artifacts are not present on main"
  git log --oneline --all
  ls -la
  exit 1
fi

# 2. Both doer commits are actually on main's history (integration, not a copy).
LOG="$(git log --oneline main)"
case "$LOG" in
  *"by worker-1"*) : ;;
  *) echo "FAIL: worker-1 commit not on main"; echo "$LOG"; exit 1 ;;
esac
case "$LOG" in
  *"by coder-1"*) : ;;
  *) echo "FAIL: coder-1 commit not on main"; echo "$LOG"; exit 1 ;;
esac

# 3. No agent wrote outside its worktree: the root tree is STRICTLY clean.
# Deliberately stricter than live.sh's allow-list form — this orchestrator is
# deterministic, so the strict assert is honest here and not there.
if [ -n "$(git status --porcelain)" ]; then
  echo "FAIL: dirty root tree — an agent wrote outside its worktree"
  git status
  exit 1
fi

echo "SIM PASS: isolation + integration verified"
```

**Two behaviour deltas to state honestly in the commit** — both are improvements, neither changes the
verdict: the build step now asserts the binary's version against `Cargo.toml` (it previously only
tested `-x`, and a five-minors-stale binary would have passed), and the failure path now also writes
`lib::dump_forensics` (which additionally runs `dispatch status` and `doctor --herd`) before the
original five dumps. **`dump_forensics` writes through the report writers, which are a no-op while
`REPORT` is unset** — so the failure branch opens a temp report first and `cat`s it; otherwise the
whole call does nothing and the improvement would be imaginary. `lib::teardown` replaces the old `cleanup` trap and does the same
`tmux kill-session`, plus printing the preserved workspace path.

- [ ] **Step 3: Syntax-check**

Run: `bash -n sim/simup.sh`
Expected: exit 0, no output.

- [ ] **Step 4: Run it — this is the regression guard**

Run: `./sim/simup.sh; echo "rc=$?"`
Expected: `SIM PASS: isolation + integration verified`, `rc=0`.

- [ ] **Step 5: Run it a second time back-to-back**

Run: `./sim/simup.sh`
Expected: PASS again. Durability across back-to-back runs is part of the original contract (fresh temp
workspace + fresh tmux session each time).

- [ ] **Step 6: Commit**

```bash
git add sim/simup.sh
git commit -m "refactor(p5): simup.sh onto sim/lib.sh

Same behaviour, same SIM PASS sentinel — this script staying green is the
regression guard for the whole lib.sh extraction. Its three asserts stay
here: two are fake_agent.py-specific, and the strict whole-root-tree
clean form is honest only because this orchestrator is deterministic
(live.sh uses the documented noise allow-list instead, because a real
orchestrator is doctrinally required to mutate the root tree).

Two honest deltas, both improvements: the build step now asserts the
binary's version against Cargo.toml rather than merely testing -x, and
the failure path also dumps dispatch status and doctor --herd — through a
temp report it opens first, since the report writers are a no-op while
REPORT is unset and the call would otherwise be silently empty.

Co-Authored-By: Claude Opus 5 (1M context) <noreply@anthropic.com>"
```

---

### Task 11: Docs — `docs/doctor.md`, `sim/README.md`, `.gitignore`

**Files:**
- Create: `docs/doctor.md`
- Rewrite: `sim/README.md`
- Modify: `.gitignore`

`docs/doctor.md` follows `docs/dispatch.md` / `docs/dep-editing.md`. **The corrected C10 reason must
land here** — the false one ("a prereq sitting in `review` can be failed and requeued to `queued` after
its dependent completed") must never reach this file.

- [ ] **Step 1: Write `docs/doctor.md`**

```markdown
# `drover doctor --herd` — herd-state checks

`drover doctor` reports on the environment: slash-command templates, runtime
capabilities, the pane host, and (since v0.16.0) the state of the herd itself.
`drover doctor --herd` narrows the output to that last section.

## The contract: WARN advises, FAIL exits non-zero

| tier | meaning | exit code |
|---|---|---|
| `OK:` | the check holds | 0 |
| `WARN:` | untidy, reachable through a supported verb, self-healing or operator-caused | **0** |
| `FAIL:` | a state drover's own rules say is impossible | **non-zero** |

Only `FAIL` affects the exit code. That line is deliberate and it is the whole
design: a check that can fire on a herd which followed drover's own doctrine is
not an invariant, and asserting it would make `doctor --herd` refuse legitimate
work. Two of the five checks are in exactly that position and ship as advisories.

`WARN` is not a lesser `FAIL`. It is a different claim.

## The checks

### ① `FAIL` — no started task has an unsatisfied prerequisite

A task in `claimed` or `review` whose prerequisites are not all `done`.

Genuinely impossible: `claim_task` proves readiness twice — once under the write
lock and again in the guarded `UPDATE` — `review` is reachable only *through*
`claimed`, and `add_task_dep` refuses a non-`queued` dependent.

This is the permanent regression guard for the P4f race, where a `task block`
committing mid-claim let a blocked task reach `claimed` and handed a worker the
work the operator had just forbidden.

### ② `WARN` — no agent holds two open tasks

Two `queued`/`claimed` tasks on one agent. `review` does not count as open.

WIP=1 is an **auto-dispatch eligibility policy**, not a store rule. It binds only
the acquisition path — `dispatch_ready`'s compare-and-swap and `idle_agents`.
Pinned `task create`, `claim_task` and `requeue_task` never inspect the
assignee's load, and the orchestrator brief explicitly instructs the pinned form
`drover task create <you> <agent>`. A herd that followed doctrine can sit here,
so this reports and does not refuse.

### ③ `WARN` — no archived agent holds a live lease

An `archived` agent still holding a task whose `lease_expires_at` is in the
future, so nothing reclaims it until expiry (15 minutes).

Produced by the first-class `drover leave` verb, which archives an agent without
requeuing its `claimed` task, and by `Herder::respawn`'s archive-then-spawn
window. Untidy and self-healing, not impossible.

This is **narrower** than the neighbouring archived-orphan advisory, not a
generalisation of it: a `queued` or `review` task on an archived agent has no
lease at all.

### ④ `FAIL` — no routed task is both assigned and blocked

A `queued` task with a `target_role` that has an assignee **and** an unsatisfied
prerequisite.

`dispatchable_tasks` requires `assigned_to IS NULL`, so once a dispatched pooled
task is blocked it leaves the dispatch frontier for good — and the reclaim path
fires only for a *stale* assignee, so nothing brings it back. Meanwhile it holds
a live agent's WIP slot. Invisible on every other surface drover has.

Scoped to **routed** tasks because a *pinned* assigned-and-blocked task is
perfectly legal — there the assignee is the operator's routing choice. Scoped to
`queued` because that is what the wedge is: `claimed`/`review` plus blocked is
check ①, and `done`/`cancelled` are terminal.

### ⑤ `FAIL` — no dependency cycle

`a → b → c → a`, where **the arrow means "depends on"**.

> ⚠ The arrow here points the opposite way from the ObjectiveBoard's drawn
> edges, which mean "must finish before". The message spells it out for that
> reason.

**Honest caveat: unreachable through the API.** At task birth cycles were
impossible by construction; `add_task_dep` refuses one inside its write
transaction. This is an `fsck`-style corruption detector, not a regression guard,
and it is the one such check `doctor --herd` carries.

Each cycle is reported once, by its canonical rotation — a three-cycle is one
line, not three.

## Three checks that were considered and rejected

**"No `done` task with unsatisfied prerequisites."** This *is* a true invariant.
A dependent reaches `done` only via `pass_task` ← `review` ← `finish_task` ←
`claim_task`, and `claim_task` proves every prerequisite `done` twice, while
`done` is terminal for the prerequisite and `add_task_dep` refuses a non-`queued`
dependent. It is left out because it is **`fsck`-class, and its live content is
already covered by ①** — ⑤ is the one corruption detector this surface carries,
and a second adds cost without coverage.

> An earlier draft justified this rejection by claiming a prerequisite sitting in
> `review` could be failed and requeued *after* its dependent completed. **That
> sequence is unreachable** and the reason was wrong. The rejection stands; the
> reason is the one above.

**"No dangling `task_deps.depends_on_id`."** There are zero foreign keys in the
schema and `unsatisfied_deps` uses an `INNER JOIN`, so a dangling prerequisite
reads as *satisfied* throughout the engine. Checks ① and ④ inherit that blind
spot **on purpose**: their job is "the engine's own contract holds", and
production never deletes task rows.

**"`assigned_to` names a live agent."** Unconstrained by design, and it would
fire on legitimately archived agents.

## Implementation note

The checks live in `src/doctor.rs` and use only the public `Store` API — no new
`Store` methods, no raw SQL. That is not laziness: reusing `task_blockers` means
each check asserts against *the exact predicate the engine itself uses* rather
than a second copy that could drift. `cmd_doctor` owns every `println!` and both
prefixes; the module returns payloads.
```

- [ ] **Step 2: Rewrite `sim/README.md`**

```markdown
# drover sim harness

Two tiers, one shared library (`lib.sh`), so they cannot drift apart.

| tier | script | agents | pane host | tokens |
|---|---|---|---|---|
| **fake** | `./sim/simup.sh` | scripted `fake_agent.py` | tmux | none |
| **live** | `./sim/live.sh` | real `claude` | herdr | **real** |
| **live, dry** | `LIVE_RUNTIME=fake ./sim/live.sh` | scripted `fake_agent.py` | herdr | none |

## `simup.sh` — the durable plumbing proof

Runs a real mission end to end and asserts: the goal completes, both writing
agents' commits are integrated onto `main`, and no agent wrote outside its own
worktree. Prints `SIM PASS: isolation + integration verified`. ~13 s.

## `live.sh` — the live proving run

What `simup.sh` structurally *cannot* prove: `drover up` against the real herdr
host, a language model reading an injected `/drover` slash command and executing
it, a real model honouring its role brief, pooled self-saturation (UC-1) and the
gated pane pause (UC-2).

**Run the dry tier first.** `LIVE_RUNTIME=fake ./sim/live.sh` exercises the whole
harness — preconditions, DAG seeding, the `gate_pending` wait, approval,
quiescence, `doctor --herd`, the report — at zero token cost in seconds. If the
live run then fails, you know it is drover or the model, not the harness.

**Cost.** Four live `claude` agents for up to `MAX_S` (default 600 s), on
`opus` / `haiku` / `sonnet` per class. Assume real money.

Requires an interactive `y/N` confirmation, or `LIVE_CONFIRM=1`.

### Knobs

`LIVE_RUNTIME` (`claude`|`fake`) · `MAX_S` · `QUIET_S` · `GATE_WAIT_S` ·
`ROSTER_WAIT_S` · `LIVE_MODEL_ORCH` · `LIVE_MODEL_WORKER` (shared by both
workers — model is a per-*class* loadout field) · `LIVE_MODEL_REVIEWER` ·
`PANE_LINES`.

### The evidence

`sim/reports/<ts>-live.md` — the resolved config, the assert/observe table,
per-beat timings, `drover doctor --herd` verbatim with its exit code, the
forensic dump, and per-pane scrollback with its capture source and line count.
`sim/reports/` is gitignored; commit a keeper by hand with `git add -f`.

## Prerequisites

Both tiers: `git`, `python3` + `pyyaml`, `sqlite3`, and a release build
(`cargo build --release` — the harness asserts the binary's version matches
`Cargo.toml`). `simup.sh` also needs `tmux`; `live.sh` needs `herdr`, and the
live tier additionally needs the `claude` CLI **and `drover` installed on
`PATH`** (`cargo install --path .`) — every line of join doctrine shells `drover`
bare, and only the dashboard pane gets an absolute path.

## Side effects, declared

- **`$HOME` is not sandboxed.** `drover up` writes `/drover` slash commands into
  `$HOME` for every AI CLI on `PATH`. The live run *depends* on that file being
  version-current, and sandboxing only the fake tier would defeat the point of
  having a fake tier.
- **The temp workspace is preserved** on every path, and its location is printed.
  Nothing here deletes it.
- **herdr agent names are a global namespace.** `live.sh` refuses to start if a
  herdr agent named `orchestrator`, `worker-1`, `worker-2`, `reviewer` or `dash`
  already exists.

## Never in `gate.sh`

Neither tier is part of the green gate, and neither should be. `gate.sh` is ~18 s
and hermetic; these are not.

## Debug

On failure both tiers dump `goal` / `agents --all` / `task list` / `digest` /
`dispatch status` / `tail` / `doctor --herd`. Live, attach with `herdr` (or
`tmux attach -t drover-<ws-basename>` for `simup.sh`), or watch with `drover tail`.
```

- [ ] **Step 3: Add the ignore rule**

Append to `.gitignore`, after the `gui/design/personas` line and before the macOS block:

```
sim/reports/
```

- [ ] **Step 4: Verify the ignore rule works and the docs render**

Run: `mkdir -p sim/reports && touch sim/reports/probe.md && git status --porcelain sim/`
Expected: **no output** — `sim/reports/probe.md` is ignored. Then `rm sim/reports/probe.md`.

Run: `git status --porcelain`
Expected: only the intended new/modified files; no stray report file.

- [ ] **Step 5: Commit**

```bash
git add docs/doctor.md sim/README.md .gitignore
git commit -m "docs(p5): docs/doctor.md, two-tier sim README, ignore sim/reports

docs/doctor.md states the WARN-vs-FAIL contract explicitly — WARN is not
a lesser FAIL, it is a different claim — and says for each of the five
checks why it sits where it does. It also records the CORRECTED reason
for the rejected 'no done task with unsatisfied prerequisites' check:
that check is a true invariant and was rejected for being fsck-class with
its live content already covered by check (1), NOT for the earlier
draft's claim about a review-failed prerequisite, which is unreachable.

Co-Authored-By: Claude Opus 5 (1M context) <noreply@anthropic.com>"
```

---

### Task 12: v0.16.0 — the bump, the CHANGELOG, and the gated release

**⚠ THE P4c LESSON: gate the version-bump commit BEFORE merging.** The `bump v0.12.0` chore was merged
un-gated and the version-pin test failed on merged master. Never merge a bump you have not gated.

**Files:** `Cargo.toml:3` · `tests/cli.rs:2761`, `:2762`, `:2772` · `gui/src-tauri/Cargo.toml:3` ·
`gui/src-tauri/tauri.conf.json:4` · `gui/ui/package.json:4` · `gui/ui/package-lock.json:3` and `:9` ·
`CHANGELOG.md`

**Three lockfile lines also move** and are **not** hand-edited: `Cargo.lock:482`,
`gui/src-tauri/Cargo.lock:646` and `:659`. Cargo regenerates them — but `gui/src-tauri/Cargo.lock` only
updates when cargo runs *inside* `gui/src-tauri`, which `gate.sh:11-13` does. **A bump committed before
running the gate leaves both lockfiles stale in the commit.** So: edit, gate, *then* commit.

- [ ] **Step 1: Edit all eight hand-edited surfaces**

```bash
cd /Users/gestas/Prototypes/agent-orchestrator/drover
sed -i '' '3s/0\.15\.0/0.16.0/' Cargo.toml
sed -i '' '3s/0\.15\.0/0.16.0/' gui/src-tauri/Cargo.toml
sed -i '' '4s/0\.15\.0/0.16.0/' gui/src-tauri/tauri.conf.json
sed -i '' '4s/0\.15\.0/0.16.0/' gui/ui/package.json
sed -i '' '3s/0\.15\.0/0.16.0/;9s/0\.15\.0/0.16.0/' gui/ui/package-lock.json
sed -i '' '2761s/0\.15\.0/0.16.0/;2772s/0\.15\.0/0.16.0/' tests/cli.rs
```

Then edit `tests/cli.rs:2762` by hand — the message names the slice, so `sed` on the version alone is
not enough:

```rust
        "P5 ships as v0.16.0 — bump [package] version in Cargo.toml"
```

While you are there, fix the **stale doc comment at `tests/cli.rs:2741`**, which still reads
"P4b-2 ships as v0.11.0" four releases later (the P4f plan listed this as optional and skipped it):

```rust
/// P5 ships as v0.16.0 in **both** crates, and adds **no** dependency.
```

- [ ] **Step 2: Verify nothing was missed**

Run: `grep -rn "0\.15\.0" . --exclude-dir=target --exclude-dir=node_modules --exclude-dir=.git --exclude-dir=docs --exclude-dir=reports`
Expected: only the three lockfile lines (`Cargo.lock:482`, `gui/src-tauri/Cargo.lock:646`, `:659`) and
`CHANGELOG.md` prose about the 0.15.0 release. **No hits in `Cargo.toml`, `tests/cli.rs`, `gui/`.**
(`docs/` is excluded because past specs and plans are the historical record and must not be edited.)

- [ ] **Step 3: Write the CHANGELOG entry**

Insert immediately after line 2 of `CHANGELOG.md` (after `# Changelog` and its blank line), matching
house format exactly — `## [X.Y.Z] — YYYY-MM-DD — <slice> <title>`, flat `- ` bullets each opening with
a bold lead sentence, hard-wrapped at ~80 columns with two-space continuation indent, closing with a
bare Docs line:

```markdown
## [0.16.0] — 2026-07-25 — P5 live proving run + `doctor --herd`

- **drover can now check its own herd.** `drover doctor --herd` runs five
  herd-state checks and **exits non-zero** when any of the three FAIL-tier ones
  is violated — the first logical check in drover that can fail a script. It
  catches a started task with an unsatisfied prerequisite (the permanent guard
  for the v0.15.0 claim race), a routed task left both assigned and blocked and
  therefore wedged out of the dispatch frontier, and a dependency cycle.
- **Two checks ship as advisories on purpose, and that line is the design.** "No
  agent holds two open tasks" is an auto-dispatch *eligibility policy*, not a
  store rule — it binds only the acquisition path, while pinned `task create` is
  unguarded and the orchestrator brief instructs exactly that form. "No archived
  agent holds a live lease" is produced by the first-class `drover leave` verb
  and self-heals at lease expiry. Both would exit non-zero on a herd that
  followed drover's own doctrine, so both `WARN` and neither touches the exit
  code. A check that can fire on a compliant herd is not an invariant.
- **`drover init` inside a workspace's `.drover/` now refreshes that workspace**
  instead of creating a nested one. Join doctrine orders every agent to run
  `drover init`, and a writing agent's pane cwd *is* its worktree — which lives
  under the herd's own `.drover/`. The nested workspace got its own empty
  database, `drover join` registered into it, and the agent was invisible to the
  herd. Narrowly scoped: a plain sibling subdirectory still gets its own
  workspace, so subproject herds keep working, and `init` now prints the
  workspace it touched.
- **`drover task requeue <id> --to <agent>` clears `target_role`.** An explicit
  `--to` *is* a pin, so the routed marker should not survive it — and it was the
  one remaining supported verb that could leave a task both routed and assigned.
- **A repeatable live proving tier.** `sim/live.sh` drives four real `claude`
  agents through pooled fan-out and a gated pause in a throwaway repo and writes
  an evidence report; `LIVE_RUNTIME=fake` runs the identical harness against the
  scripted stand-ins at zero token cost, so a live failure is known to be drover
  or the model rather than the harness. `sim/simup.sh` moved onto the same
  `sim/lib.sh`, so the two tiers cannot drift. Neither is in `gate.sh`, and
  neither should be.
- Docs: [`docs/doctor.md`](docs/doctor.md).
```

- [ ] **Step 4: Run the FULL gate — before committing anything**

Run: `./gate.sh`
Expected: every step green, final line `GATE GREEN`. This is what regenerates both lockfiles. If
`version_and_dependency_surface_pinned` fails, a surface was missed — fix and re-run.

- [ ] **Step 5: Re-run the verification ladder end to end**

```bash
./sim/simup.sh                    # the lib.sh refactor's regression guard
LIVE_RUNTIME=fake ./sim/live.sh   # the whole live harness, zero tokens
```
Expected: `SIM PASS: isolation + integration verified` and `LIVE RUN COMPLETE`, with
`doctor --herd exit 0` in the second.

- [ ] **Step 6: Commit the gated bump**

```bash
git add -A
git commit -m "chore(p5): bump v0.16.0, CHANGELOG, gated

Gated BEFORE committing, so both lockfiles are regenerated in the commit
rather than left stale — and so the version-pin test is green here rather
than on the merge (the P4c regression).

Also fixes the stale doc comment on version_and_dependency_surface_pinned,
which still read 'P4b-2 ships as v0.11.0' four releases later.

Co-Authored-By: Claude Opus 5 (1M context) <noreply@anthropic.com>"
```

- [ ] **Step 7: Verify the tree is clean and the gate is still green on the committed state**

Run: `git status --porcelain && ./gate.sh`
Expected: no output from `git status` (nothing left uncommitted — in particular no stale lockfile), and
`GATE GREEN`.

---

## Verification ladder (the whole slice)

1. `cargo test --features telemetry` — the Rust + CLI tests from Tasks 1–7.
2. `cargo clippy --all-targets --features telemetry -- -D warnings` and `cargo fmt --check`.
3. `LIVE_RUNTIME=fake ./sim/live.sh` — the whole harness proven at zero token cost, repeatably.
4. `./sim/simup.sh` still green — the `lib.sh` refactor's regression guard.
5. `./gate.sh` GREEN, including the version bump (Task 12, gated *before* the commit).
6. **`./sim/live.sh` for real, once, by hand** — the report plus the README demo capture.
7. Whole-branch spec-verbatim 4-lens review, then merge `--no-ff` and tag `v0.16.0` on the gated merge.

## Out of scope (do not add)

Heterogeneous runtimes (claude + gemini + codex) · scripted clarification `ask`/`reply` and a mid-flight
`task block` · GUI board editing against a live herd · anything in `gate.sh` · a `--strict` flag ·
`drover tail --json`/`--since-id` (would remove the `sqlite3` dependency; named, deferred) · fixing
`unregister_agent` not requeuing a `claimed` task (the engine gap behind check ③ — filed, not fixed) ·
fixing the C2 doctrine gap (`task block`/`unblock`/`gate hold`/`reply` in no role brief — P5 *reports*
it) · B3, pane env, `wait_ready`'s flat 1500 ms, the 45 s re-inject's pre-spawn clock — all observed and
reported, none fixed · `drover up`'s unqualified `current_dir()` (same class as B1, not on P5's path) ·
a sixth check for dangling deps, unknown assignees, or `done`-with-unsatisfied-prerequisites.
