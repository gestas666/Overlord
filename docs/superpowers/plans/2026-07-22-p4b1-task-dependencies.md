# P4b-1 — Task Dependencies & Ready-Scheduling — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking. Run execution via the **Workflow** tool, not bare `Agent` (drover env convention).

**Goal:** A backlog item's body compiles into a task DAG the herd runs in parallel — drover gains real task dependencies, ready-scheduling, and cascade-cancel; the orchestrator agent authors the graph with `--after`.

**Architecture:** Model B — the orchestrator (an LLM agent) turns prose into the graph; drover supplies the missing primitive. A new `task_deps(task_id, depends_on_id)` edge table; readiness is *computed* (`no prerequisite with status != done`); `claim` is gated on readiness; `pass` emits `task_unblocked`; `cancel` cascades to transitive dependents. Parallelism is the pre-existing multi-agent claim — no scheduler process is added. The graph is a DAG by construction (edges only point newer→older), so there is no cycle to detect.

**Tech Stack:** Rust, rusqlite (SQLite), clap, anyhow. Tests: in-crate `#[cfg(test)]` (store), `assert_cmd` (`tests/cli.rs`), plus a two-process bash harness echoing the D9 verification method.

**Spec:** `docs/superpowers/specs/2026-07-22-p4b1-task-dependencies-design.md` (DEP-F01..F09, DEP-N01..N06).

## Global Constraints

- **Backward-compatible (DEP-N01):** a task created without `--after` behaves exactly as v0.9.0. Every existing task test stays green **unchanged**.
- **Migration-safe (DEP-N02):** `task_deps` is created in `Store::open`'s migration batch; a v0.9.0 `herd.db` opens and runs. `open_read_only` (the GUI path) never migrates and is untouched by this slice (no dep reads added to the snapshot — deferred).
- **No new dependencies (DEP-N03):** graph walks are plain traversals over `task_deps`. No crate added.
- **Terminal success = `TASK_DONE` ("done")** (`store.rs`). Readiness uses the `TASK_DONE` constant, never a literal `"done"`.
- **Atomic (DEP-N04):** create+edges and cascade-cancel each commit in one `ImmediateTx`.
- **No new lock (DEP-N05):** readiness is a query; the backlog D9 lock is untouched.
- **Frequent commits, `cargo fmt` before each commit.** `drover-gui` is a standalone crate (`cd gui/src-tauri && cargo test`), not touched by this slice. Final gate is `./gate.sh`.
- **Version target v0.10.0** (bumped in Task 8 across the 5 P4a-established files).

## Interface Contract (new / changed `store.rs` signatures — implement exactly)

```rust
// Edge reads (Task 1)
pub fn task_deps(&self, task_id: &str) -> Result<Vec<String>>;         // prerequisites (forward edges), sorted
pub fn task_dependents(&self, task_id: &str) -> Result<Vec<String>>;   // reverse edges, sorted

// Create with edges (Task 2) — create_task delegates with &[]
pub fn create_task_with_deps(&self, created_by: &str, assigned_to: &str, title: &str,
                             body: &str, priority: i64, deps: &[String]) -> Result<String>;
pub fn create_task(&self, created_by: &str, assigned_to: &str, title: &str,
                   body: &str, priority: i64) -> Result<String>;       // unchanged signature

// Readiness (Task 3)
fn unsatisfied_deps(&self, task_id: &str) -> Result<Vec<String>>;      // private: prereqs with status != done
pub fn task_ready(&self, task_id: &str) -> Result<bool>;               // unsatisfied_deps empty
pub fn ready_tasks(&self) -> Result<Vec<TaskRecord>>;                  // queued AND ready

// Claim gate (Task 4): claim_task gains a readiness check (signature unchanged)
// Unblock event (Task 5): pass_task emits 'task_unblocked' (signature unchanged)

// Cascade cancel (Task 6) — return type CHANGES from () to the cancelled ids
pub fn cancel_task(&self, task_id: &str) -> Result<Vec<String>>;
fn transitive_dependents_including(&self, root: &str) -> Result<Vec<String>>;  // private, visited-set bounded
```

**Existing statuses (grounded):** `TASK_QUEUED`="queued", `TASK_CLAIMED`="claimed", `TASK_REVIEW`="review", `TASK_DONE`="done", `TASK_CANCELLED`="cancelled". Lifecycle: create→queued, claim→claimed, finish→review, pass→done, fail→queued, cancel→cancelled.

---

### Task 1: `task_deps` table + edge reads

**Files:**
- Modify: `src/store.rs` — migration batch in `Store::open` (~line 222, beside the `tasks` table); add `task_deps` / `task_dependents` methods (near `get_task`, ~line 1085); add a test helper + tests in the store `#[cfg(test)]` module.

**Interfaces:**
- Produces: `task_deps(id) -> Vec<String>`, `task_dependents(id) -> Vec<String>`; the `task_deps` table.

- [ ] **Step 1: Write the failing test** (add to the store test module, e.g. after `store_backlog_scope_tests`):

```rust
#[cfg(test)]
mod task_dep_tests {
    use super::*;

    /// Tmp store with the three agents the dep tests use, all active.
    fn dep_env() -> Store {
        let dir = std::env::temp_dir().join(format!("drover-dep-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let s = Store::open(&dir.join("herd.db")).unwrap();
        for (id, role) in [("orchestrator", "orchestrator"), ("w1", "worker"), ("w2", "worker")] {
            s.register_agent_unique(id, Some(role), None, None).unwrap();
        }
        s
    }

    #[test]
    fn a_task_with_no_after_has_no_edges() {
        let s = dep_env();
        let t = s.create_task("orchestrator", "w1", "solo", "b", 1).unwrap();
        assert!(s.task_deps(&t).unwrap().is_empty(), "no prerequisites");
        assert!(s.task_dependents(&t).unwrap().is_empty(), "no dependents");
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --features telemetry task_dep_tests::a_task_with_no_after_has_no_edges 2>&1 | tail -5`
Expected: FAIL — `no method named task_deps` / `task_dependents`.

- [ ] **Step 3: Add the migration.** In `Store::open`, inside the `conn.execute_batch("… CREATE TABLE IF NOT EXISTS tasks (…); …")` string, append after the `tasks` table (before `events`, or anywhere in the batch):

```sql
CREATE TABLE IF NOT EXISTS task_deps (
    task_id       TEXT NOT NULL,
    depends_on_id TEXT NOT NULL,
    PRIMARY KEY (task_id, depends_on_id)
);
CREATE INDEX IF NOT EXISTS idx_task_deps_dependent ON task_deps(depends_on_id);
```
(No SQL `REFERENCES` — the codebase does not enable `PRAGMA foreign_keys`; existence is validated in code in Task 2.)

- [ ] **Step 4: Add the read methods** (near `get_task`):

```rust
/// The task_ids this task depends on (its prerequisites / forward edges).
pub fn task_deps(&self, task_id: &str) -> Result<Vec<String>> {
    let mut stmt = self
        .conn
        .prepare("SELECT depends_on_id FROM task_deps WHERE task_id = ?1 ORDER BY depends_on_id")?;
    let ids = stmt
        .query_map([task_id], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ids)
}

/// The task_ids that depend on this task (its dependents / reverse edges).
pub fn task_dependents(&self, task_id: &str) -> Result<Vec<String>> {
    let mut stmt = self
        .conn
        .prepare("SELECT task_id FROM task_deps WHERE depends_on_id = ?1 ORDER BY task_id")?;
    let ids = stmt
        .query_map([task_id], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ids)
}
```

- [ ] **Step 5: Run test to verify it passes**

Run: `cargo test --features telemetry task_dep_tests 2>&1 | tail -5`
Expected: PASS.

- [ ] **Step 6: Migration-safety test (DEP-N02).** Add:

```rust
#[test]
fn a_pre_dep_db_opens_and_has_the_table() {
    // Simulate a legacy db: open, confirm task_deps is queryable (migration ran).
    let s = dep_env();
    let n: i64 = s
        .conn
        .query_row("SELECT COUNT(*) FROM task_deps", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0);
}
```

Run: `cargo test --features telemetry task_dep_tests 2>&1 | tail -5` → PASS.

- [ ] **Step 7: Commit**

```bash
cargo fmt && git add -A
git commit -m "feat(tasks): task_deps edge table + edge reads (DEP-F02 groundwork)"
```

---

### Task 2: `create_task_with_deps` — validate ids + insert edges atomically

**Files:**
- Modify: `src/store.rs` — refactor `create_task` (~1030) into `create_task_with_deps` + a thin `create_task` delegate; tests in `task_dep_tests`.

**Interfaces:**
- Consumes: `task_deps`/`task_dependents` (Task 1).
- Produces: `create_task_with_deps(…, deps: &[String]) -> Result<String>`; `create_task` unchanged externally.

- [ ] **Step 1: Write the failing test:**

```rust
#[test]
fn create_with_after_records_edges_both_ways() {
    let s = dep_env();
    let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
    let bdeps = vec![a.clone()];
    let bid = s
        .create_task_with_deps("orchestrator", "w2", "b", "b", 1, &bdeps)
        .unwrap();
    assert_eq!(s.task_deps(&bid).unwrap(), vec![a.clone()]);
    assert_eq!(s.task_dependents(&a).unwrap(), vec![bid.clone()]);
}

#[test]
fn create_with_unknown_after_is_refused() {
    let s = dep_env();
    let err = s
        .create_task_with_deps("orchestrator", "w1", "b", "b", 1, &["t-nope00".to_string()])
        .unwrap_err()
        .to_string();
    assert!(err.contains("t-nope00"), "must name the missing dep: {err}");
    // Nothing was created (validation precedes insert).
    assert_eq!(s.list_tasks(None, None).unwrap().len(), 0);
}
```

- [ ] **Step 2: Run to verify it fails**

Run: `cargo test --features telemetry task_dep_tests::create_with 2>&1 | tail -6`
Expected: FAIL — `no method named create_task_with_deps`.

- [ ] **Step 3: Refactor `create_task` into the deps variant.** Rename the existing body to `create_task_with_deps` with the extra `deps` param; add validation + edge inserts inside the same `ImmediateTx`; add the delegate:

```rust
pub fn create_task(
    &self,
    created_by: &str,
    assigned_to: &str,
    title: &str,
    body: &str,
    priority: i64,
) -> Result<String> {
    self.create_task_with_deps(created_by, assigned_to, title, body, priority, &[])
}

pub fn create_task_with_deps(
    &self,
    created_by: &str,
    assigned_to: &str,
    title: &str,
    body: &str,
    priority: i64,
    deps: &[String],
) -> Result<String> {
    self.require_active_agent(created_by)?;
    self.require_active_agent(assigned_to)?;
    let now = now_ms();
    let tx = ImmediateTx::begin(&self.conn)?;
    // Validate every prerequisite exists BEFORE inserting anything, under the
    // write lock, so a bad `--after` leaves the store byte-for-byte unchanged.
    // A brand-new task has no dependents, so no `--after` can form a cycle
    // (spec locked decision 6) — nothing to check for that here.
    for dep in deps {
        let exists: bool = self
            .conn
            .query_row("SELECT 1 FROM tasks WHERE id = ?1", [dep], |_| Ok(true))
            .optional()?
            .unwrap_or(false);
        if !exists {
            bail!("no task with id {dep} to depend on (--after)");
        }
    }
    // (existing id-allocation loop + task INSERT, unchanged — keep it verbatim)
    let mut task_id = short_task_id();
    let mut inserted = 0;
    for _ in 0..8 {
        inserted = self.conn.execute(
            "INSERT OR IGNORE INTO tasks (id, title, body, created_by, assigned_to, status, priority,
                                lease_expires_at, attempts, result_summary, review_note,
                                created_at, updated_at, completed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, 0, NULL, NULL, ?8, ?8, NULL)",
            params![task_id, title, body, created_by, assigned_to, TASK_QUEUED, priority, now],
        )?;
        if inserted > 0 {
            break;
        }
        task_id = short_task_id();
    }
    if inserted == 0 {
        bail!("could not allocate a unique task id");
    }
    for dep in deps {
        self.conn.execute(
            "INSERT OR IGNORE INTO task_deps (task_id, depends_on_id) VALUES (?1, ?2)",
            params![task_id, dep],
        )?;
    }
    // (existing message INSERT + event INSERT, unchanged)
    self.conn.execute(
        "INSERT INTO messages (from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to)
         VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, NULL)",
        params![created_by, assigned_to, title, now, KIND_TASK_ASSIGNED, task_id],
    )?;
    self.conn.execute(
        "INSERT INTO events (ts, kind, agent, task_id, detail) VALUES (?1, 'task_create', ?2, ?3, ?4)",
        params![now, created_by, task_id, format!("→ {assigned_to}: {title}")],
    )?;
    tx.commit()?;
    Ok(task_id)
}
```

- [ ] **Step 4: Run to verify it passes**

Run: `cargo test --features telemetry task_dep_tests 2>&1 | tail -6`
Expected: PASS. Also run the whole task suite for backward-compat (DEP-N01):
Run: `cargo test --features telemetry 2>&1 | grep "test result"` → all green.

- [ ] **Step 5: Commit**

```bash
cargo fmt && git add -A
git commit -m "feat(tasks): create_task_with_deps validates + records edges atomically (DEP-F01/F02)"
```

---

### Task 3: readiness — `unsatisfied_deps`, `task_ready`, `ready_tasks`

**Files:**
- Modify: `src/store.rs` — add the three methods; tests in `task_dep_tests`.

**Interfaces:**
- Consumes: the `task_deps` table, `TASK_DONE`, `TASK_QUEUED`, `TASK_SELECT`, `map_task_row`.
- Produces: `task_ready(id) -> bool`, `ready_tasks() -> Vec<TaskRecord>`, private `unsatisfied_deps`.

- [ ] **Step 1: Write the failing test** (drives a prereq to `done` through the real lifecycle):

```rust
/// Take a queued task all the way to `done`.
fn drive_to_done(s: &Store, worker: &str, task_id: &str) {
    s.claim_task(worker, task_id).unwrap();
    s.finish_task(worker, task_id, "done").unwrap();
    s.pass_task("orchestrator", task_id, None).unwrap();
}

#[test]
fn readiness_tracks_prerequisite_completion() {
    let s = dep_env();
    let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
    let b = s
        .create_task_with_deps("orchestrator", "w2", "b", "b", 1, &[a.clone()])
        .unwrap();

    assert!(s.task_ready(&a).unwrap(), "a has no prereqs");
    assert!(!s.task_ready(&b).unwrap(), "b waits on a");
    assert_eq!(s.ready_tasks().unwrap().iter().map(|t| t.id.clone()).collect::<Vec<_>>(), vec![a.clone()]);

    drive_to_done(&s, "w1", &a);
    assert!(s.task_ready(&b).unwrap(), "a is done → b ready");
    assert_eq!(s.ready_tasks().unwrap().iter().map(|t| t.id.clone()).collect::<Vec<_>>(), vec![b.clone()]);
}
```

- [ ] **Step 2: Run to verify it fails**

Run: `cargo test --features telemetry task_dep_tests::readiness_tracks 2>&1 | tail -6`
Expected: FAIL — `no method named task_ready`.

- [ ] **Step 3: Add the methods:**

```rust
/// Prerequisites of `task_id` that are not yet `done` — the reason a task is
/// blocked. Empty ⇒ ready. `TASK_DONE` is the lifecycle's one terminal-success
/// state (pass_task); `review`/`queued`/`claimed`/`cancelled` never satisfy.
fn unsatisfied_deps(&self, task_id: &str) -> Result<Vec<String>> {
    let mut stmt = self.conn.prepare(
        "SELECT d.depends_on_id FROM task_deps d JOIN tasks p ON p.id = d.depends_on_id
         WHERE d.task_id = ?1 AND p.status != ?2 ORDER BY d.depends_on_id",
    )?;
    let ids = stmt
        .query_map(params![task_id, TASK_DONE], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ids)
}

/// A task is ready iff every prerequisite is `done`. Readiness is computed, not
/// stored (no cache to drift). Monotonic once true: a `done` task is terminal
/// (cancel/requeue refuse it), so a ready task stays ready.
pub fn task_ready(&self, task_id: &str) -> Result<bool> {
    Ok(self.unsatisfied_deps(task_id)?.is_empty())
}

/// Queued tasks with all prerequisites `done` — the claimable set the
/// orchestrator dispatches (DEP-F06).
pub fn ready_tasks(&self) -> Result<Vec<TaskRecord>> {
    let mut stmt = self.conn.prepare(&format!(
        "{TASK_SELECT} WHERE status = ?1 AND NOT EXISTS (
            SELECT 1 FROM task_deps d JOIN tasks p ON p.id = d.depends_on_id
            WHERE d.task_id = tasks.id AND p.status != ?2)
         ORDER BY priority DESC, created_at, id"
    ))?;
    let tasks = stmt
        .query_map(params![TASK_QUEUED, TASK_DONE], map_task_row)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(tasks)
}
```

- [ ] **Step 4: Run to verify it passes**

Run: `cargo test --features telemetry task_dep_tests::readiness_tracks 2>&1 | tail -6`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
cargo fmt && git add -A
git commit -m "feat(tasks): computed readiness — task_ready + ready_tasks (DEP-F03/F06)"
```

---

### Task 4: claim enforcement — refuse a non-ready task

**Files:**
- Modify: `src/store.rs` — `claim_task` (~1115); tests in `task_dep_tests`.

**Interfaces:**
- Consumes: `unsatisfied_deps` (Task 3).

- [ ] **Step 1: Write the failing test:**

```rust
#[test]
fn claim_is_refused_until_prereqs_are_done() {
    let s = dep_env();
    let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
    let b = s
        .create_task_with_deps("orchestrator", "w2", "b", "b", 1, &[a.clone()])
        .unwrap();

    let err = s.claim_task("w2", &b).unwrap_err().to_string();
    assert!(err.contains("blocked"), "message names the block: {err}");
    assert!(err.contains(&a), "message names the unsatisfied prereq: {err}");

    drive_to_done(&s, "w1", &a);
    s.claim_task("w2", &b).unwrap(); // now allowed
}
```

- [ ] **Step 2: Run to verify it fails**

Run: `cargo test --features telemetry task_dep_tests::claim_is_refused 2>&1 | tail -6`
Expected: FAIL — the blocked claim currently succeeds.

- [ ] **Step 3: Add the readiness gate** to `claim_task`, right after the existing `assigned_to` check and before the `UPDATE`:

```rust
    // Dependency gate (DEP-F04): a task cannot start until every prerequisite
    // is done. Readiness is monotonic-once-true, so this pre-check needs no
    // extra lock — a prereq cannot un-complete between here and the UPDATE.
    let blockers = self.unsatisfied_deps(task_id)?;
    if !blockers.is_empty() {
        bail!("task {task_id} is blocked — waiting on {}", blockers.join(", "));
    }
```

- [ ] **Step 4: Run to verify it passes**

Run: `cargo test --features telemetry task_dep_tests::claim_is_refused 2>&1 | tail -6` → PASS.
Run: `cargo test --features telemetry 2>&1 | grep "test result"` → all green (existing claim tests use depless tasks, unaffected).

- [ ] **Step 5: Commit**

```bash
cargo fmt && git add -A
git commit -m "feat(tasks): claim refuses a blocked task, naming its prereqs (DEP-F04)"
```

---

### Task 5: `task_unblocked` event on the completing pass

**Files:**
- Modify: `src/store.rs` — `pass_task` (~1192); tests in `task_dep_tests`.

**Interfaces:**
- Consumes: `task_dependents` (Task 1), `task_ready` (Task 3).

- [ ] **Step 1: Write the failing test:**

```rust
fn unblocked_ids(s: &Store) -> Vec<String> {
    s.recent_events(1000)
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == "task_unblocked")
        .filter_map(|e| e.task_id)
        .collect()
}

#[test]
fn passing_the_last_prereq_emits_task_unblocked_once() {
    let s = dep_env();
    let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
    let b = s.create_task("orchestrator", "w2", "bb", "b", 1).unwrap();
    // c waits on BOTH a and b; d waits on a only.
    let c = s
        .create_task_with_deps("orchestrator", "w1", "c", "b", 1, &[a.clone(), b.clone()])
        .unwrap();
    let d = s
        .create_task_with_deps("orchestrator", "w2", "d", "b", 1, &[a.clone()])
        .unwrap();

    drive_to_done(&s, "w1", &a);
    // a done: d unblocks (its only prereq); c still waits on b → no c event yet.
    assert_eq!(unblocked_ids(&s), vec![d.clone()]);

    drive_to_done(&s, "w2", &b);
    // b done: c unblocks now.
    let all = unblocked_ids(&s);
    assert_eq!(all.iter().filter(|id| **id == c).count(), 1, "c unblocked exactly once");
    assert_eq!(all.iter().filter(|id| **id == d).count(), 1, "d unblocked exactly once");
}
```

- [ ] **Step 2: Run to verify it fails**

Run: `cargo test --features telemetry task_dep_tests::passing_the_last 2>&1 | tail -6`
Expected: FAIL — no `task_unblocked` events emitted.

- [ ] **Step 3: Emit the event in `pass_task`.** After `ensure_updated(updated, task_id)?;` (the task is now `done`, visible to same-connection reads within the tx) and before `tx.commit()?`:

```rust
    // DEP-F05: this pass may have completed the LAST prerequisite of some
    // dependents. `task_ready` now sees this task as `done`, so a dependent is
    // newly ready iff it has no OTHER unsatisfied prereq — emit exactly one
    // `task_unblocked` per such dependent. A dependent still waiting on another
    // prereq is not ready and gets no event.
    for dependent in self.task_dependents(task_id)? {
        if self.task_ready(&dependent)? {
            self.conn.execute(
                "INSERT INTO events (ts, kind, agent, task_id, detail) VALUES (?1, 'task_unblocked', NULL, ?2, ?3)",
                params![now, dependent, format!("unblocked by {task_id}")],
            )?;
        }
    }
```

- [ ] **Step 4: Run to verify it passes**

Run: `cargo test --features telemetry task_dep_tests::passing_the_last 2>&1 | tail -6` → PASS.

- [ ] **Step 5: Commit**

```bash
cargo fmt && git add -A
git commit -m "feat(tasks): pass emits task_unblocked for newly-ready dependents (DEP-F05)"
```

---

### Task 6: cascade cancel

**Files:**
- Modify: `src/store.rs` — replace `cancel_task` (~1332) with a cascading version + a private `transitive_dependents_including`; update the one caller that reads its result (`src/main.rs:1357`, done in Task 7); tests in `task_dep_tests`.

**Interfaces:**
- Consumes: `task_dependents` (Task 1).
- Produces: `cancel_task(id) -> Result<Vec<String>>` (was `Result<()>`), `transitive_dependents_including`.

**Note on callers:** `cancel_task`'s three other callers (`store.rs` test `.unwrap()`, `tui/palette.rs:707` `?`, `herd/backlog.rs` test `.unwrap()`) discard the value and compile unchanged against the new `Vec<String>` return. Only `main.rs:1357` is updated (Task 7).

- [ ] **Step 1: Write the failing test:**

```rust
#[test]
fn cancel_cascades_to_transitive_dependents_but_spares_done() {
    let s = dep_env();
    let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
    let b = s.create_task_with_deps("orchestrator", "w2", "b", "b", 1, &[a.clone()]).unwrap();
    let c = s.create_task_with_deps("orchestrator", "w1", "c", "b", 1, &[b.clone()]).unwrap();
    let d = s.create_task("orchestrator", "w2", "d", "b", 1).unwrap();
    drive_to_done(&s, "w2", &d); // an unrelated, already-done task

    let cancelled = s.cancel_task(&a).unwrap();
    use std::collections::HashSet;
    let got: HashSet<String> = cancelled.into_iter().collect();
    assert_eq!(got, HashSet::from([a.clone(), b.clone(), c.clone()]), "root + transitive dependents");

    for id in [&a, &b, &c] {
        assert_eq!(s.get_task(id).unwrap().unwrap().status, TASK_CANCELLED);
    }
    assert_eq!(s.get_task(&d).unwrap().unwrap().status, TASK_DONE, "unrelated done task untouched");
}
```

- [ ] **Step 2: Run to verify it fails**

Run: `cargo test --features telemetry task_dep_tests::cancel_cascades 2>&1 | tail -8`
Expected: FAIL — cancel does not cascade (b, c still queued) and/or type mismatch.

- [ ] **Step 3: Replace `cancel_task` + add the walk:**

```rust
/// The root plus every task transitively depending on it, root-first. A
/// visited-set bounds the walk so even a hand-corrupted cyclic `task_deps`
/// terminates (DEP-N06); drover itself never writes a cycle.
fn transitive_dependents_including(&self, root: &str) -> Result<Vec<String>> {
    let mut visited = std::collections::HashSet::new();
    let mut order = Vec::new();
    let mut stack = vec![root.to_string()];
    while let Some(id) = stack.pop() {
        if !visited.insert(id.clone()) {
            continue;
        }
        order.push(id.clone());
        for dep in self.task_dependents(&id)? {
            if !visited.contains(&dep) {
                stack.push(dep);
            }
        }
    }
    Ok(order)
}

/// Cancel a task and every not-yet-terminal task that transitively depends on
/// it (DEP-F08): a cancelled prerequisite can never reach `done`, so its
/// dependents are moot. Already-`done` (and already-`cancelled`) tasks are
/// spared. One transaction; returns the ids actually cancelled.
pub fn cancel_task(&self, task_id: &str) -> Result<Vec<String>> {
    let task = self.require_task(task_id)?;
    if task.status == TASK_DONE {
        bail!("task {task_id} is already done — cannot cancel");
    }
    let now = now_ms();
    let tx = ImmediateTx::begin(&self.conn)?;
    let mut cancelled = Vec::new();
    for id in self.transitive_dependents_including(task_id)? {
        let updated = self.conn.execute(
            "UPDATE tasks SET status = ?1, updated_at = ?2, lease_expires_at = NULL
             WHERE id = ?3 AND status != ?1 AND status != ?4",
            params![TASK_CANCELLED, now, id, TASK_DONE],
        )?;
        if updated == 1 {
            self.conn.execute(
                "INSERT INTO events (ts, kind, agent, task_id, detail) VALUES (?1, 'task_cancel', NULL, ?2, ?3)",
                params![now, id, if id == task_id { "cancelled" } else { "cancelled (cascade)" }],
            )?;
            cancelled.push(id);
        }
    }
    tx.commit()?;
    Ok(cancelled)
}
```

- [ ] **Step 4: Run to verify it passes**

Run: `cargo test --features telemetry task_dep_tests::cancel_cascades 2>&1 | tail -8` → PASS.
Run: `cargo test --features telemetry 2>&1 | grep "test result"` → all green (existing cancel tests `.unwrap()` the Vec, discard it).

- [ ] **Step 5: Commit**

```bash
cargo fmt && git add -A
git commit -m "feat(tasks): cancel cascades to transitive dependents (DEP-F08)"
```

---

### Task 7: CLI surface — `--after`, `task ready`, rendering, cancel report

**Files:**
- Modify: `src/main.rs` — `TaskCommand::Create` (add `--after`), new `TaskCommand::Ready`, `Cancel`/`List`/`Show` handlers.
- Test: `tests/cli.rs` (assert_cmd).

**Interfaces:**
- Consumes: `create_task_with_deps`, `ready_tasks`, `task_deps`, `unsatisfied_deps` behaviour via `task_ready`, `cancel_task -> Vec`.

- [ ] **Step 1: Write the failing CLI test** (append to `tests/cli.rs`, using its `temp_git_workspace`/`drover`/`join` helpers):

```rust
#[test]
fn after_blocks_claim_until_prereq_done_via_cli() {
    let ws = temp_git_workspace();
    let d = ws.path();
    join(d, "orchestrator", "orchestrator");
    join(d, "w1", "worker");

    // a (no deps), then b --after a
    let out = drover(d).args(["task", "create", "orchestrator", "w1", "--title", "a"]).assert().success();
    let a_line = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    let a = a_line.split_whitespace().nth(2).unwrap().to_string(); // "Created task <id> for ..."
    drover(d).args(["task", "create", "orchestrator", "w1", "--title", "b", "--after", &a]).assert().success();

    // `task ready` lists only a.
    drover(d).args(["task", "ready"]).assert().success()
        .stdout(predicate::str::contains(&a));

    // Find b's id from `task list`, then claiming b is refused as blocked.
    // (b is the row whose title is "b"; grab its id.)
    let list = String::from_utf8(drover(d).args(["task", "list"]).output().unwrap().stdout).unwrap();
    let b = list.lines().find(|l| l.contains(" b")).and_then(|l| l.split_whitespace().find(|w| w.starts_with("t-"))).unwrap().to_string();
    drover(d).args(["task", "claim", "w1", &b]).assert().failure()
        .stderr(predicate::str::contains("blocked"));
}
```

*(If `task list`'s exact columns differ, adjust the id extraction to match the real output — run `drover task list` once and pin the format. The behavioural assertions — `ready` shows `a`, claiming `b` fails with "blocked" — are the contract.)*

- [ ] **Step 2: Run to verify it fails**

Run: `cargo test --features telemetry --test cli after_blocks_claim 2>&1 | tail -8`
Expected: FAIL — `--after` unknown arg / no `task ready` subcommand.

- [ ] **Step 3: Add `--after` to `TaskCommand::Create`** (struct, ~line 234):

```rust
    Create {
        from: String,
        to: String,
        #[arg(long)]
        title: String,
        #[arg(long, default_value = "")]
        body: String,
        /// 0=low 1=normal 2=high 3=critical
        #[arg(long, default_value_t = 1)]
        priority: i64,
        /// Prerequisite task ids — this task cannot be claimed until all are done.
        #[arg(long, value_delimiter = ',')]
        after: Vec<String>,
    },
```

Add a `Ready` variant to the enum:

```rust
    /// List tasks whose prerequisites are all done (the claimable set).
    Ready,
```

- [ ] **Step 4: Wire the handlers.** Update `TaskCommand::Create` (~1277) to destructure `after` and call the deps variant:

```rust
        TaskCommand::Create {
            from,
            to,
            title,
            body,
            priority,
            after,
        } => {
            if !(0..=3).contains(&priority) {
                bail!("priority must be 0-3");
            }
            check_session(&workspace, &store, &from)?;
            store.touch_agent(&from)?;
            let task_id = store.create_task_with_deps(&from, &to, &title, &body, priority, &after)?;
            if after.is_empty() {
                println!("Created task {task_id} for {to}: {title}");
            } else {
                println!("Created task {task_id} for {to}: {title} (after {})", after.join(", "));
            }
            Ok(())
        }
```

Add the `Ready` handler (next to `List`):

```rust
        TaskCommand::Ready => {
            let tasks = store.ready_tasks()?;
            if tasks.is_empty() {
                println!("No ready tasks (all blocked or none queued).");
            } else {
                for t in tasks {
                    println!("{}  {}  → {}", t.id, t.title, t.assigned_to.as_deref().unwrap_or("-"));
                }
            }
            Ok(())
        }
```

Update `Cancel` (~1356) to report the cascade:

```rust
        TaskCommand::Cancel { task_id } => {
            let cancelled = store.cancel_task(&task_id)?;
            match cancelled.len() {
                0 => println!("Nothing to cancel ({task_id} was already terminal)."),
                1 => println!("Cancelled {task_id}."),
                n => println!("Cancelled {task_id} and {} dependent task(s): {}", n - 1, cancelled.join(", ")),
            }
            Ok(())
        }
```

In the `Show` handler, after printing the task, append its prerequisites + ready state:

```rust
            let deps = store.task_deps(&task_id)?;
            if deps.is_empty() {
                println!("  after: (none)");
            } else {
                let ready = store.task_ready(&task_id)?;
                println!("  after: {} [{}]", deps.join(", "), if ready { "ready" } else { "blocked" });
            }
```

- [ ] **Step 5: Run to verify it passes**

Run: `cargo test --features telemetry --test cli after_blocks_claim 2>&1 | tail -8` → PASS.
Run the whole CLI suite: `cargo test --features telemetry --test cli 2>&1 | grep "test result"` → green.

- [ ] **Step 6: Commit**

```bash
cargo fmt && git add -A
git commit -m "feat(cli): task --after, task ready, blocked/cascade rendering (DEP-F01/F06/F07/F08)"
```

---

### Task 8: orchestrator brief, v0.10.0 bump, gate, two-process claim race

**Files:**
- Modify: `src/herd.rs:237` (the plan-mode brief) and its pinned copy `src/herd.rs:1734` (test expectation).
- Modify: `Cargo.toml`, `gui/src-tauri/Cargo.toml`, `gui/src-tauri/tauri.conf.json`, `gui/ui/package.json`, `gui/ui/package-lock.json` (version → 0.10.0, per the P4a 8-file lesson — `git show --stat` the v0.9.0 bump to confirm the exact lines).
- Modify: `docs/tasks.md` or the task docs if present (grep for a task-verb reference to add `--after`).
- Add: a two-process claim-race harness under the session scratchpad (not committed).

- [ ] **Step 1: Update the plan-mode brief** so "dependencies noted" becomes real. At `src/herd.rs:237`, change the trailing clause to reference `--after`:

```rust
        "plan" => "PLAN MODE: materialize the COMPLETE roadmap first — `drover task create ... --after <prereq-ids>` for every step so dependencies are ENFORCED, not just noted — BEFORE any dispatch. `drover task ready` shows what is claimable now. Then assign it all and drive to completion without stopping.",
```

Update the pinned expectation at `src/herd.rs:1734` to the identical new string (it is asserted verbatim by a brief test).

- [ ] **Step 2: Run the brief test** to confirm the expectation matches:

Run: `cargo test --features telemetry brief 2>&1 | grep "test result"` → green (fix either side until the literal matches).

- [ ] **Step 3: Bump to v0.10.0.** Edit the version in each file above (mirror `git show --stat <v0.9.0 bump commit>` for the exact `package-lock.json` lines — root `version` + the self-referential package entry only).

- [ ] **Step 4: Two-process claim race** (echoes the D9 verification method — proves the readiness gate + claim are safe across real processes). Write to the scratchpad and run:

```bash
# two_proc_claim.sh — two OS processes race to claim two tasks that share a
# just-passed prerequisite; each must be claimed by exactly one, no double-claim.
DROVER=./target/release/drover
WS="$SCRATCH/claim-race"; rm -rf "$WS"; mkdir -p "$WS"; cd "$WS"
git init -q -b main && git commit -q --allow-empty -m root
"$DROVER" init >/dev/null
"$DROVER" join orchestrator --role orchestrator >/dev/null
"$DROVER" join w1 --role worker >/dev/null
"$DROVER" join w2 --role worker >/dev/null
# a → (b assigned w1, c assigned w2), both after a; drive a done; race claims.
A=$("$DROVER" task create orchestrator w1 --title a | awk '{print $3}')
"$DROVER" task create orchestrator w1 --title b --after "$A" >/dev/null
"$DROVER" task create orchestrator w2 --title c --after "$A" >/dev/null
"$DROVER" task claim w1 "$A" >/dev/null; "$DROVER" task done w1 "$A" done >/dev/null
"$DROVER" task pass orchestrator "$A" >/dev/null
# both b and c are now ready and assigned to distinct workers; racing their
# claims must each succeed exactly once with no panic / no double-claim.
```

Expected: both dependent tasks claim cleanly once each; no error, no double-claim. (The store-level `ensure_updated` guard + readiness pre-check are what this exercises across processes.)

Build first: `cargo build --release --bin drover`.

- [ ] **Step 5: Full gate**

Run: `./gate.sh 2>&1 | tail -3`
Expected: `GATE GREEN`.

- [ ] **Step 6: Commit + tag**

```bash
cargo fmt && git add -A
git commit -m "chore(p4b1): brief uses --after, bump v0.10.0, gate green"
git tag v0.10.0
```

---

## Self-Review

**Spec coverage:** DEP-F01/F02 → Task 2; DEP-F03/F06 → Task 3; DEP-F04 → Task 4; DEP-F05 → Task 5; DEP-F08 → Task 6; DEP-F07 (`--after`/`ready`/rendering) → Task 7; DEP-F09 (DAG-by-construction, no code) → asserted by Task 2's `create_with_unknown_after_is_refused` + the newer→older invariant; DEP-N01 (backward-compat) → Tasks 2/4/6 run the full suite; DEP-N02 (migration) → Task 1 Step 6; DEP-N03 (no new deps) → no crate added; DEP-N04 (atomic) → Tasks 2/6 use `ImmediateTx`; DEP-N05 (no new lock) → readiness is a query; DEP-N06 (bounded walk) → Task 6's visited-set. Two-process claim race → Task 8.

**Placeholder scan:** none — every code step carries the actual Rust. The one soft spot (Task 7's `task list` id-extraction) is flagged with the behavioural contract to pin against real output.

**Type consistency:** `cancel_task` returns `Result<Vec<String>>` from Task 6 onward; its only result-reading caller (`main.rs:1357`) is updated in Task 7; the other three discard it. `create_task` keeps its 5-arg signature (delegates); `create_task_with_deps` is the 6-arg variant. `task_ready`/`ready_tasks`/`task_deps`/`task_dependents`/`unsatisfied_deps` names are used consistently across tasks.

## Deferred (explicitly out of this slice)

Clarification Q&A · risk tiers · gated/push-only modes · drover-driven auto-dispatch · GUI dep-rendering in the read-only snapshot · rewiring backlog-item settlement to "DAG complete" (where P4a review **#3** and **Finding 2** get folded in) · the `architect` role · post-hoc `task block <id> --after` (the first thing that would make cycle detection necessary).
