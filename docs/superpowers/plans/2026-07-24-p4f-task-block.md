# P4f — Post-hoc Dependency Editing (`task block`) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let the operator edit a task's prerequisite edges *after* creation — `drover task block/unblock <id> --after <ids>` and click-two-nodes editing on the ObjectiveBoard — as the write-complement to P4e's read-only dependency DAG.

**Architecture:** Purely additive on four proven seams. Readiness is computed live from `task_deps` every tick (`ready_tasks`/`dispatchable_tasks` are SQL `NOT EXISTS`), so an edited edge is honored on the next tick with **zero engine/scheduler change**. New work: two `Store` methods (`add_task_dep`/`remove_task_dep`) plus a cycle guard; two `TaskCommand` CLI arms; two `event_label` chronicle arms; two GUI-funnel `ALLOWED` rows; one pure TS `wouldCycle` helper; and the ObjectiveBoard edit rail + pick-mode wired through the existing `herd_action` funnel.

**Tech Stack:** Rust (`rusqlite`, `anyhow`, `clap`) for the `drover` lib+bin; TypeScript + React + Vitest for `drover-gui` (`gui/ui`); Tauri (`gui/src-tauri`) for the write funnel.

## Global Constraints

- **Edge semantics:** `task block A --after B` inserts `task_deps(task_id=A, depends_on_id=B)` — "A depends on B / A is blocked until B is done." Identical column semantics to `task create --after`.
- **State rule (D2):** both `block` and `unblock` require task `A` to be **`queued`**. Refuse any other status with `"task {A} is already {status}; prerequisites only affect queued tasks."`
- **Cycle rule (D4):** refuse an added edge if `depends_on_id` already reaches `task_id` via prerequisite edges. Reuse the visited-set-bounded walk pattern (`store.rs:2049`). Rust is authoritative; the TS `wouldCycle` mirror only dims illegal picks.
- **Cancelled-prereq rule (D5):** refuse `block A --after B` when `B.status == cancelled` (a cancelled prereq can never satisfy → permanent strand).
- **Idempotency (D6):** re-adding an existing edge → `AlreadyPresent` (no event, not an error); removing an absent edge → `NotPresent` (no event).
- **Chronicle (D7):** new verbs `task_blocked` and `task_dep_removed`, distinct from the automatic `task_unblocked`. Use ONLY the existing palette classes (`v-cyan`/`v-amber`/`v-green`/`v-red`/`v-dim`); never `v-dim` for a real verb (it is the `PULSE` fallback).
- **Write pathway:** GUI edits shell out to the CLI via the existing `herd_action` funnel — **no new Tauri command, no optimistic domain mutation** ("rely on the watcher", `Deck.tsx:82`). Re-validation happens at the store on every edit.
- **Version:** bump lib + both GUI crates to **v0.15.0** in the final task; gate the bump commit before merge.
- **Standalone crate:** `gui/src-tauri` has its own `Cargo.lock` and is **not** a workspace member — run its tests from inside `gui/src-tauri`, never `cargo test -p drover-gui` from the repo root.
- **Gate hygiene (P4e lesson):** per-task `cargo test` runs neither clippy nor fmt. After each Rust task, run `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check` before committing — idiomatic slices (`std::slice::from_ref(&x)`, not `&vec![x]`), rustfmt-formatted literals.

---

### Task 1: Store — `add_task_dep` + cycle guard

**Files:**
- Modify: `src/store.rs` — add `AddDepOutcome` (module scope, near `TaskRecord`), `dep_would_cycle` (private, in `impl Store`), `add_task_dep` (pub, in `impl Store`).
- Test: `src/store.rs` `mod task_dep_tests` (append tests; harness `dep_env()`/`create_task`/`drive_to_done` already exist at `store.rs:2531,2588`).

**Interfaces:**
- Consumes: `require_task` (`store.rs:1568`), `task_deps` (`store.rs:1574`), `now_ms`, `ImmediateTx`, `TASK_QUEUED`, `TASK_CANCELLED`, the events table (`INSERT ... 'task_blocked' ...`).
- Produces: `pub enum AddDepOutcome { Added, AlreadyPresent }`; `pub fn add_task_dep(&self, task_id: &str, depends_on_id: &str) -> Result<AddDepOutcome>`; `fn dep_would_cycle(&self, task_id: &str, depends_on_id: &str) -> Result<bool>`.

- [ ] **Step 1: Write the failing tests**

Append to `mod task_dep_tests` in `src/store.rs`:

```rust
#[test]
fn block_adds_edge_and_flips_readiness_live() {
    let s = dep_env();
    let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
    let b = s.create_task("orchestrator", "w2", "b", "b", 1).unwrap();
    assert!(s.task_ready(&b).unwrap(), "b starts ready (no deps)");

    assert!(matches!(s.add_task_dep(&b, &a).unwrap(), AddDepOutcome::Added));
    assert_eq!(s.task_deps(&b).unwrap(), vec![a.clone()]);
    assert!(!s.task_ready(&b).unwrap(), "b now waits on a");

    drive_to_done(&s, "w1", &a);
    assert!(s.task_ready(&b).unwrap(), "a done → b ready again, live");
}

#[test]
fn block_is_idempotent() {
    let s = dep_env();
    let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
    let b = s.create_task("orchestrator", "w2", "b", "b", 1).unwrap();
    assert!(matches!(s.add_task_dep(&b, &a).unwrap(), AddDepOutcome::Added));
    assert!(matches!(s.add_task_dep(&b, &a).unwrap(), AddDepOutcome::AlreadyPresent));
    assert_eq!(s.task_deps(&b).unwrap(), vec![a.clone()], "still one edge");
    let n: i64 = s.conn
        .query_row("SELECT COUNT(*) FROM events WHERE kind = 'task_blocked'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 1, "only the real insert emits an event");
}

#[test]
fn block_refuses_self_missing_and_cancelled_prereq() {
    let s = dep_env();
    let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
    assert!(s.add_task_dep(&a, &a).unwrap_err().to_string().contains("itself"));
    assert!(s.add_task_dep(&a, "t-nope00").unwrap_err().to_string().contains("t-nope00"));
    let c = s.create_task("orchestrator", "w2", "c", "b", 1).unwrap();
    s.cancel_task(&c).unwrap();
    assert!(s.add_task_dep(&a, &c).unwrap_err().to_string().contains("cancelled"));
}

#[test]
fn block_refuses_non_queued_task() {
    let s = dep_env();
    let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
    let b = s.create_task("orchestrator", "w2", "b", "b", 1).unwrap();
    s.claim_task("w2", &b).unwrap(); // b is now `claimed`, not queued
    let err = s.add_task_dep(&b, &a).unwrap_err().to_string();
    assert!(err.contains("already claimed"), "must name the status: {err}");
}

#[test]
fn block_refuses_direct_and_transitive_cycle() {
    let s = dep_env();
    let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
    let b = s.create_task("orchestrator", "w2", "b", "b", 1).unwrap();
    let c = s.create_task("orchestrator", "w1", "c", "b", 1).unwrap();
    // a depends on b, b depends on c
    s.add_task_dep(&a, &b).unwrap();
    s.add_task_dep(&b, &c).unwrap();
    // direct: b already reaches a? no — but a->b, so b after a would cycle
    assert!(s.add_task_dep(&b, &a).unwrap_err().to_string().contains("cycle"));
    // transitive: c after a closes a->b->c->a
    assert!(s.add_task_dep(&c, &a).unwrap_err().to_string().contains("cycle"));
}
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test --lib task_dep_tests::block_ 2>&1 | tail -20`
Expected: FAIL — `no method named add_task_dep` / `cannot find type AddDepOutcome`.

- [ ] **Step 3: Add the outcome type + methods**

At module scope in `src/store.rs` (near `TaskRecord`):

```rust
/// Result of `add_task_dep` — honest about whether a row was actually written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddDepOutcome {
    Added,
    AlreadyPresent,
}
```

Inside `impl Store` (place next to `task_deps`, ~`store.rs:1582`):

```rust
/// True iff adding `task_id → depends_on_id` (task_id depends on depends_on_id)
/// would close a cycle — i.e. `depends_on_id` already reaches `task_id` by
/// following prerequisite edges. Visited-set bounded so a hand-corrupted cyclic
/// `task_deps` still terminates (DEP-N06 pattern, `store.rs:2049`).
fn dep_would_cycle(&self, task_id: &str, depends_on_id: &str) -> Result<bool> {
    let mut visited = std::collections::HashSet::new();
    let mut stack = vec![depends_on_id.to_string()];
    while let Some(id) = stack.pop() {
        if id == task_id {
            return Ok(true);
        }
        if !visited.insert(id.clone()) {
            continue;
        }
        for prereq in self.task_deps(&id)? {
            if !visited.contains(&prereq) {
                stack.push(prereq);
            }
        }
    }
    Ok(false)
}

/// Add prerequisite `depends_on_id` to `task_id` (A depends on B) post-hoc.
/// Operator verb — no agent lease. Validates existence, self-edge, queued-only
/// (D2), cancelled-prereq (D5), and cycle-freedom (D4) BEFORE inserting, under
/// the write lock, so a refused edit leaves the store byte-for-byte unchanged.
pub fn add_task_dep(&self, task_id: &str, depends_on_id: &str) -> Result<AddDepOutcome> {
    if task_id == depends_on_id {
        bail!("a task cannot depend on itself ({task_id})");
    }
    let task = self.require_task(task_id)?;
    let prereq = self.require_task(depends_on_id)?;
    if task.status != TASK_QUEUED {
        bail!(
            "task {task_id} is already {}; prerequisites only affect queued tasks",
            task.status
        );
    }
    if prereq.status == TASK_CANCELLED {
        bail!("cannot depend on cancelled task {depends_on_id}");
    }
    if self.dep_would_cycle(task_id, depends_on_id)? {
        bail!("that edge would create a dependency cycle ({task_id} → {depends_on_id})");
    }
    let now = now_ms();
    let tx = ImmediateTx::begin(&self.conn)?;
    let inserted = self.conn.execute(
        "INSERT OR IGNORE INTO task_deps (task_id, depends_on_id) VALUES (?1, ?2)",
        params![task_id, depends_on_id],
    )?;
    let outcome = if inserted > 0 {
        self.conn.execute(
            "INSERT INTO events (ts, kind, agent, task_id, detail) VALUES (?1, 'task_blocked', NULL, ?2, ?3)",
            params![now, task_id, format!("blocked on {depends_on_id}")],
        )?;
        AddDepOutcome::Added
    } else {
        AddDepOutcome::AlreadyPresent
    };
    tx.commit()?;
    Ok(outcome)
}
```

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test --lib task_dep_tests::block_ 2>&1 | tail -20`
Expected: PASS (5 tests).

- [ ] **Step 5: Clippy + fmt, then commit**

Run: `cargo clippy --all-targets -- -D warnings 2>&1 | tail -5` (clean) and `cargo fmt`
```bash
git add src/store.rs
git commit -m "feat(p4f): store add_task_dep + cycle guard (queued-only, cancelled-refuse, idempotent)

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 2: Store — `remove_task_dep`

**Files:**
- Modify: `src/store.rs` — add `RemoveDepOutcome` (module scope) + `remove_task_dep` (pub, `impl Store`).
- Test: `src/store.rs` `mod task_dep_tests`.

**Interfaces:**
- Consumes: `require_task`, `now_ms`, `ImmediateTx`, `TASK_QUEUED`, the events table (`'task_dep_removed'`).
- Produces: `pub enum RemoveDepOutcome { Removed, NotPresent }`; `pub fn remove_task_dep(&self, task_id: &str, depends_on_id: &str) -> Result<RemoveDepOutcome>`.

- [ ] **Step 1: Write the failing tests**

Append to `mod task_dep_tests`:

```rust
#[test]
fn unblock_removes_edge_and_flips_readiness_live() {
    let s = dep_env();
    let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
    let b = s.create_task("orchestrator", "w2", "b", "b", 1).unwrap();
    s.add_task_dep(&b, &a).unwrap();
    assert!(!s.task_ready(&b).unwrap(), "b blocked on a");

    assert!(matches!(s.remove_task_dep(&b, &a).unwrap(), RemoveDepOutcome::Removed));
    assert!(s.task_deps(&b).unwrap().is_empty(), "edge gone");
    assert!(s.task_ready(&b).unwrap(), "b ready again, live");
    let n: i64 = s.conn
        .query_row("SELECT COUNT(*) FROM events WHERE kind = 'task_dep_removed'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 1);
}

#[test]
fn unblock_absent_edge_is_noop() {
    let s = dep_env();
    let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
    let b = s.create_task("orchestrator", "w2", "b", "b", 1).unwrap();
    assert!(matches!(s.remove_task_dep(&b, &a).unwrap(), RemoveDepOutcome::NotPresent));
    let n: i64 = s.conn
        .query_row("SELECT COUNT(*) FROM events WHERE kind = 'task_dep_removed'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0, "no event for a no-op");
}

#[test]
fn unblock_refuses_non_queued_task() {
    let s = dep_env();
    let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
    let b = s.create_task("orchestrator", "w2", "b", "b", 1).unwrap();
    s.add_task_dep(&b, &a).unwrap();
    s.claim_task("w2", &b).unwrap();
    let err = s.remove_task_dep(&b, &a).unwrap_err().to_string();
    assert!(err.contains("already claimed"), "must name the status: {err}");
}
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test --lib task_dep_tests::unblock_ 2>&1 | tail -20`
Expected: FAIL — `no method named remove_task_dep` / `cannot find type RemoveDepOutcome`.

- [ ] **Step 3: Add the type + method**

Module scope in `src/store.rs` (beside `AddDepOutcome`):

```rust
/// Result of `remove_task_dep`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoveDepOutcome {
    Removed,
    NotPresent,
}
```

Inside `impl Store` (beside `add_task_dep`):

```rust
/// Remove prerequisite `depends_on_id` from `task_id`. Operator verb; requires
/// `task_id` queued (D2 — editing a claimed/terminal task's prereqs is a lie).
pub fn remove_task_dep(&self, task_id: &str, depends_on_id: &str) -> Result<RemoveDepOutcome> {
    let task = self.require_task(task_id)?;
    if task.status != TASK_QUEUED {
        bail!(
            "task {task_id} is already {}; prerequisites only affect queued tasks",
            task.status
        );
    }
    let now = now_ms();
    let tx = ImmediateTx::begin(&self.conn)?;
    let deleted = self.conn.execute(
        "DELETE FROM task_deps WHERE task_id = ?1 AND depends_on_id = ?2",
        params![task_id, depends_on_id],
    )?;
    let outcome = if deleted > 0 {
        self.conn.execute(
            "INSERT INTO events (ts, kind, agent, task_id, detail) VALUES (?1, 'task_dep_removed', NULL, ?2, ?3)",
            params![now, task_id, format!("dep on {depends_on_id} removed")],
        )?;
        RemoveDepOutcome::Removed
    } else {
        RemoveDepOutcome::NotPresent
    };
    tx.commit()?;
    Ok(outcome)
}
```

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test --lib task_dep_tests::unblock_ 2>&1 | tail -20`
Expected: PASS (3 tests).

- [ ] **Step 5: Clippy + fmt, then commit**

```bash
cargo clippy --all-targets -- -D warnings 2>&1 | tail -5
cargo fmt
git add src/store.rs
git commit -m "feat(p4f): store remove_task_dep (queued-only, no-op-safe)

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 3: Chronicle — `event_label` arms for the new verbs

**Files:**
- Modify: `src/snapshot.rs:170-181` — two arms in `event_label`.
- Test: `src/snapshot.rs` (beside `task_unblocked_gets_a_chronicle_label_not_pulse`, `snapshot.rs:397`).

**Interfaces:**
- Consumes: `event_label(kind: &str) -> (&'static str, &'static str)` (`snapshot.rs:169`).
- Produces: labels `("BLOCKED", "v-amber")` for `task_blocked`, `("EDGE −", "v-cyan")` for `task_dep_removed`.

- [ ] **Step 1: Write the failing test**

Append to the `event_label` test module in `src/snapshot.rs`:

```rust
#[test]
fn task_block_edits_get_distinct_chronicle_labels() {
    assert_eq!(event_label("task_blocked"), ("BLOCKED", "v-amber"));
    assert_eq!(event_label("task_dep_removed"), ("EDGE −", "v-cyan"));
    // Never the PULSE fallback (would read as noise, not an operator edit).
    assert_ne!(event_label("task_blocked").1, "v-dim");
    assert_ne!(event_label("task_dep_removed").1, "v-dim");
}
```

- [ ] **Step 2: Run the test to verify it fails**

Run: `cargo test --lib snapshot::task_block_edits_get_distinct 2>&1 | tail -12`
Expected: FAIL — both kinds hit the `_ => ("PULSE", "v-dim")` arm, so `assert_eq!` fails.

- [ ] **Step 3: Add the arms**

In `src/snapshot.rs`, add to the `match kind` in `event_label` (after the `task_unblocked` arm, `snapshot.rs:180`):

```rust
        "task_blocked" => ("BLOCKED", "v-amber"),
        "task_dep_removed" => ("EDGE −", "v-cyan"),
```

- [ ] **Step 4: Run the test to verify it passes**

Run: `cargo test --lib snapshot::task_block_edits_get_distinct 2>&1 | tail -12`
Expected: PASS.

- [ ] **Step 5: Clippy + fmt, then commit**

```bash
cargo clippy --all-targets -- -D warnings 2>&1 | tail -5
cargo fmt
git add src/snapshot.rs
git commit -m "feat(p4f): task_blocked/task_dep_removed chronicle labels (distinct from auto task_unblocked)

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 4: CLI — `task block` / `task unblock`

**Files:**
- Modify: `src/main.rs:10` (import), `src/main.rs:246-316` (`TaskCommand` enum — add `Block`/`Unblock` after `Show`), `src/main.rs:1577-1629` (`cmd_task` match — add arms after `TaskCommand::Show`).
- Test: `tests/cli.rs` (or the existing CLI integration test file — locate with `ls tests/`).

**Interfaces:**
- Consumes: `store.add_task_dep`/`remove_task_dep` + `AddDepOutcome`/`RemoveDepOutcome` (Tasks 1-2).
- Produces: CLI verbs `drover task block <task_id> --after <id,...>` and `drover task unblock <task_id> --after <id,...>`.

- [ ] **Step 1: Write the failing test**

First locate the CLI test harness: `ls tests/ && grep -rln "task create\|assert_cmd\|Command::cargo_bin" tests/ | head`. Append to the file that drives `drover task` end-to-end (it will set up a temp workspace + agents the same way existing `task` tests do — mirror the nearest `task create` test). Test body:

```rust
#[test]
fn task_block_and_unblock_edit_prereqs() {
    // (mirror the harness of the nearest existing `task create` CLI test:
    //  temp workspace, `drover up`/register orchestrator+w1+w2, create two
    //  pooled/pinned queued tasks A and B, capturing their ids.)
    // block: A depends on B
    let out = drover(&ws, &["task", "block", &a, "--after", &b]);
    out.success().stdout(contains(format!("Blocked {a} on {b}")));
    // idempotent
    drover(&ws, &["task", "block", &a, "--after", &b])
        .success().stdout(contains(format!("{a} already blocked on {b}")));
    // show reflects it
    drover(&ws, &["task", "show", &a]).success().stdout(contains(&b));
    // unblock
    drover(&ws, &["task", "unblock", &a, "--after", &b])
        .success().stdout(contains(format!("Unblocked {a} from {b}")));
    // no-op unblock
    drover(&ws, &["task", "unblock", &a, "--after", &b])
        .success().stdout(contains(format!("{a} was not blocked on {b}")));
    // cycle refused (B then A both queued): A after B, then B after A
    drover(&ws, &["task", "block", &a, "--after", &b]).success();
    drover(&ws, &["task", "block", &b, "--after", &a]).failure().stderr(contains("cycle"));
}
```

> Adapt `drover(&ws, args)`, `contains`, and the two-task setup to the exact helpers in the existing CLI test file. The assertions (stdout/stderr strings, success/failure) are the contract; the harness shape follows the neighbours.

- [ ] **Step 2: Run the test to verify it fails**

Run: `cargo test --test cli task_block_and_unblock 2>&1 | tail -20`
Expected: FAIL — `unrecognized subcommand 'block'` (clap rejects the unknown verb).

- [ ] **Step 3: Extend the import, the enum, and the handler**

Import (`src/main.rs:10`) — extend the existing `drover::store` use:

```rust
use drover::store::{AddDepOutcome, MessageRecord, RemoveDepOutcome, Store, KIND_NUDGE, KIND_TASK_ASSIGNED};
```

`TaskCommand` enum (`src/main.rs`, after the `Show` variant at `:315`):

```rust
    /// Add prerequisite edge(s) to a queued task (post-hoc `--after`).
    Block {
        task_id: String,
        /// Prerequisite task ids to add — this task waits until each is done.
        #[arg(long, value_delimiter = ',')]
        after: Vec<String>,
    },
    /// Remove prerequisite edge(s) from a queued task.
    Unblock {
        task_id: String,
        /// Prerequisite task ids to remove.
        #[arg(long, value_delimiter = ',')]
        after: Vec<String>,
    },
```

`cmd_task` match (`src/main.rs`, after the `TaskCommand::Show { .. }` arm ends at `:1628`, before the closing `}`):

```rust
        TaskCommand::Block { task_id, after } => {
            if after.is_empty() {
                bail!("pass at least one prerequisite: --after <id,...>");
            }
            for dep in &after {
                match store.add_task_dep(&task_id, dep)? {
                    AddDepOutcome::Added => println!("Blocked {task_id} on {dep}"),
                    AddDepOutcome::AlreadyPresent => {
                        println!("{task_id} already blocked on {dep}")
                    }
                }
            }
            Ok(())
        }
        TaskCommand::Unblock { task_id, after } => {
            if after.is_empty() {
                bail!("pass at least one prerequisite: --after <id,...>");
            }
            for dep in &after {
                match store.remove_task_dep(&task_id, dep)? {
                    RemoveDepOutcome::Removed => println!("Unblocked {task_id} from {dep}"),
                    RemoveDepOutcome::NotPresent => {
                        println!("{task_id} was not blocked on {dep}")
                    }
                }
            }
            Ok(())
        }
```

- [ ] **Step 4: Run the test to verify it passes**

Run: `cargo test --test cli task_block_and_unblock 2>&1 | tail -20`
Expected: PASS.

- [ ] **Step 5: Clippy + fmt, then commit**

```bash
cargo clippy --all-targets -- -D warnings 2>&1 | tail -5
cargo fmt
git add src/main.rs tests/
git commit -m "feat(p4f): CLI task block/unblock --after (per-edge honest output)

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 5: GUI funnel — `task_block` / `task_unblock` allow-list rows

**Files:**
- Modify: `gui/src-tauri/src/main.rs:531-548` (`ALLOWED`).
- Test: `gui/src-tauri/src/main.rs` (beside the `lookup_allowed` tests, `:1104-1118`).

**Interfaces:**
- Consumes: `lookup_allowed(verb) -> Option<&'static [&'static str]>` (`gui/src-tauri/src/main.rs:550`).
- Produces: verb keys `task_block` → `["task","block"]`, `task_unblock` → `["task","unblock"]`, shelled by `herd_action`.

- [ ] **Step 1: Write the failing test**

Append beside the existing `lookup_allowed` tests in `gui/src-tauri/src/main.rs`:

```rust
    #[test]
    fn task_block_verbs_map_to_cli() {
        assert_eq!(lookup_allowed("task_block"), Some(&["task", "block"][..]));
        assert_eq!(lookup_allowed("task_unblock"), Some(&["task", "unblock"][..]));
    }
```

- [ ] **Step 2: Run the test to verify it fails**

Run (from `gui/src-tauri`): `cargo test task_block_verbs_map_to_cli 2>&1 | tail -12`
Expected: FAIL — `lookup_allowed` returns `None`, `assert_eq!` fails.

- [ ] **Step 3: Add the rows**

In `gui/src-tauri/src/main.rs`, add to `ALLOWED` (after the `task_cancel` row, `:540`):

```rust
    ("task_block", &["task", "block"]),
    ("task_unblock", &["task", "unblock"]),
```

- [ ] **Step 4: Run the test to verify it passes**

Run (from `gui/src-tauri`): `cargo test task_block_verbs_map_to_cli 2>&1 | tail -12`
Expected: PASS.

- [ ] **Step 5: Clippy + fmt, then commit**

```bash
cd gui/src-tauri && cargo clippy --all-targets -- -D warnings 2>&1 | tail -5 && cargo fmt && cd ../..
git add gui/src-tauri/src/main.rs
git commit -m "feat(p4f): GUI funnel allow-list task_block/task_unblock verbs

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 6: TS — pure `wouldCycle` helper

**Files:**
- Modify: `gui/ui/src/lib/dag.ts` (add `wouldCycle`, exported — it lives with `layoutDag` since both reason over `DepEdge[]`).
- Test: `gui/ui/src/lib/dag.test.ts`.

**Interfaces:**
- Consumes: `DepEdge` (`types.ts:110` — `{ from: prereq, to: dependent, satisfied }`).
- Produces: `export function wouldCycle(edges: DepEdge[], dependent: string, prereq: string): boolean` — true iff adding "`dependent` depends on `prereq`" would close a cycle.

- [ ] **Step 1: Write the failing tests**

Append to `gui/ui/src/lib/dag.test.ts`:

```ts
import { wouldCycle } from "./dag";
import type { DepEdge } from "../types";

const E = (from: string, to: string): DepEdge => ({ from, to, satisfied: false });

describe("wouldCycle", () => {
  it("flags a direct reciprocal edge", () => {
    // a depends on b  => edge {from: b, to: a}
    const edges = [E("b", "a")];
    // adding "b depends on a" closes b<->a
    expect(wouldCycle(edges, "b", "a")).toBe(true);
  });

  it("flags a transitive cycle", () => {
    // a->b, b->c  (a depends on b, b depends on c)
    const edges = [E("b", "a"), E("c", "b")];
    // adding "c depends on a" closes a->b->c->a
    expect(wouldCycle(edges, "c", "a")).toBe(true);
  });

  it("allows an acyclic edge", () => {
    const edges = [E("b", "a")]; // a depends on b
    // adding "a depends on c" (c unrelated) is fine
    expect(wouldCycle(edges, "a", "c")).toBe(false);
  });

  it("flags the self case", () => {
    expect(wouldCycle([], "a", "a")).toBe(true);
  });
});
```

- [ ] **Step 2: Run the tests to verify they fail**

Run (from `gui/ui`): `npx vitest run src/lib/dag.test.ts 2>&1 | tail -20`
Expected: FAIL — `wouldCycle is not a function` / no export.

- [ ] **Step 3: Implement the helper**

Append to `gui/ui/src/lib/dag.ts`:

```ts
import type { DepEdge } from "../types";

/** True iff adding "`dependent` depends on `prereq`" would close a dependency
 * cycle — i.e. `prereq` already reaches `dependent` by following prerequisite
 * edges. Mirrors the Rust `dep_would_cycle` guard (the store is authoritative;
 * this only dims illegal picks in the board's pick-mode). Visited-set bounded. */
export function wouldCycle(edges: DepEdge[], dependent: string, prereq: string): boolean {
  const visited = new Set<string>();
  const stack: string[] = [prereq];
  while (stack.length > 0) {
    const id = stack.pop() as string;
    if (id === dependent) return true;
    if (visited.has(id)) continue;
    visited.add(id);
    // prerequisites of `id` are the tails of edges whose head is `id`.
    for (const e of edges) if (e.to === id) stack.push(e.from);
  }
  return false;
}
```

> If `dag.ts` already imports from `../types`, merge `DepEdge` into that import rather than adding a second line.

- [ ] **Step 4: Run the tests to verify they pass**

Run (from `gui/ui`): `npx vitest run src/lib/dag.test.ts 2>&1 | tail -20`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add gui/ui/src/lib/dag.ts gui/ui/src/lib/dag.test.ts
git commit -m "feat(p4f): wouldCycle pure helper (mirrors Rust dep_would_cycle for pick-mode dimming)

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 7: TS — ObjectiveBoard edit rail + click-two-nodes pick-mode

**Files:**
- Modify: `gui/ui/src/components/ObjectiveBoard.tsx` (edit rail on the selected node, pick-mode, herd_action wiring).
- Test: `gui/ui/src/components/ObjectiveBoard.test.tsx` (create if absent; a P4e board test may already exist — extend it).

**Interfaces:**
- Consumes: `herdAction(verb, args)` (`api.ts:116`), `wouldCycle` (Task 6), `TaskNode`/`DepEdge` (`types.ts`), `useGui` selectors (`arena.board`, `arena.dep_edges`).
- Produces: no exported API — behavior only. GUI edits fire `herdAction("task_block", [dependent, "--after", prereq])` / `herdAction("task_unblock", [dependent, "--after", prereq])`, then rely on the snapshot watcher (no optimistic mutation).

- [ ] **Step 1: Write the failing tests**

Create/extend `gui/ui/src/components/ObjectiveBoard.test.tsx`. Mock `api` and seed `useGui` with two queued nodes A, B and no edges (follow the store-seeding pattern used by `deck.test.tsx`, which sets `useGui.setState({ arena })`):

```tsx
import { render, screen, fireEvent } from "@testing-library/react";
import { vi } from "vitest";
import * as api from "../api";
import ObjectiveBoard from "./ObjectiveBoard";
import { useGui } from "../store";

vi.mock("../api", () => ({
  herdAction: vi.fn(async () => ({ ok: true, code: 0, stdout: "", stderr: "" })),
}));

const node = (id: string, over: Partial<import("../types").TaskNode> = {}) => ({
  id, title: id, assignee: null, target_role: "worker", status: "queued",
  ready: true, blocked_by: [], gate_held: false, awaiting_answer: false, stranded: false, ...over,
});

function seed(nodes: any[], dep_edges: any[] = []) {
  // mirror the arena shape the P4e board reads: board lanes + dep_edges
  useGui.setState({
    arena: {
      board: [{ key: "queued", label: "Queued", color: "", tasks: nodes }],
      dep_edges,
    } as any,
  });
}

beforeEach(() => { (api.herdAction as any).mockClear(); });

it("adds a prerequisite via click-two-nodes and fires task_block", () => {
  seed([node("A"), node("B")]);
  render(<ObjectiveBoard />);
  fireEvent.click(screen.getByText("A"));                    // select A → edit rail
  fireEvent.click(screen.getByRole("button", { name: /prerequisite/i })); // arm pick-mode
  fireEvent.click(screen.getByText("B"));                    // pick B as prereq
  expect(api.herdAction).toHaveBeenCalledWith("task_block", ["A", "--after", "B"]);
});

it("removes a prerequisite via the ✕ and fires task_unblock", () => {
  seed([node("A", { ready: false, blocked_by: ["B"] }), node("B")], [{ from: "B", to: "A", satisfied: false }]);
  render(<ObjectiveBoard />);
  fireEvent.click(screen.getByText("A"));                    // select A → rail lists B
  fireEvent.click(screen.getByRole("button", { name: /remove B/i }));
  expect(api.herdAction).toHaveBeenCalledWith("task_unblock", ["A", "--after", "B"]);
});

it("does not offer edit controls on a non-queued node", () => {
  seed([node("A", { status: "claimed", assignee: "w1" })]);
  render(<ObjectiveBoard />);
  fireEvent.click(screen.getByText("A"));
  expect(screen.queryByRole("button", { name: /prerequisite/i })).toBeNull();
});
```

- [ ] **Step 2: Run the tests to verify they fail**

Run (from `gui/ui`): `npx vitest run src/components/ObjectiveBoard.test.tsx 2>&1 | tail -25`
Expected: FAIL — no `/prerequisite/` button rendered (the rail does not exist yet).

- [ ] **Step 3: Implement the edit rail + pick-mode**

In `gui/ui/src/components/ObjectiveBoard.tsx`:

1. Add imports:
```tsx
import { herdAction } from "../api";
import { wouldCycle } from "../lib/dag";
```

2. Add state beside `selected` (`:24`):
```tsx
  const [picking, setPicking] = useState(false);
  const [editErr, setEditErr] = useState<string | null>(null);
```

3. Derive, in the component body (after `nodes`, `:26`):
```tsx
  const selNode = useMemo(() => nodes.find((n) => n.id === selected) ?? null, [nodes, selected]);
  const selPrereqs = useMemo(
    () => (selNode ? depEdges.filter((e) => e.to === selNode.id).map((e) => e.from) : []),
    [depEdges, selNode],
  );
  const editable = selNode?.status === "queued";

  async function edit(verb: "task_block" | "task_unblock", prereq: string) {
    setEditErr(null);
    setPicking(false);
    const r = await herdAction(verb, [selNode!.id, "--after", prereq]);
    if (!r.ok) setEditErr("edit refused — the plan may have moved on");
    // success → the snapshot watcher re-renders the DAG (no optimistic mutation, N04)
  }

  function eligiblePrereq(candidate: string): boolean {
    if (!selNode || candidate === selNode.id) return false;
    if (selPrereqs.includes(candidate)) return false;
    const t = nodes.find((n) => n.id === candidate);
    if (t && (t.status === "done" || t.status === "cancelled")) return false; // UI narrows; store also refuses cancelled
    return !wouldCycle(depEdges, selNode.id, candidate);
  }
```

4. When `picking`, the node `onClick` adds the edge instead of toggling selection; ineligible targets dim + are inert. Replace the node `onClick` (`:65`) and its `className`/dim logic:
```tsx
              className={
                `dag-node ${stateClass(n)}` +
                (selected === n.id ? " sel" : "") +
                (picking && selected !== n.id && !eligiblePrereq(n.id) ? " inelig" : "") +
                (on ? "" : " dim")
              }
              onClick={() => {
                if (picking && selected != null && n.id !== selected) {
                  if (eligiblePrereq(n.id)) void edit("task_block", n.id);
                  return;
                }
                setPicking(false);
                setEditErr(null);
                setSelected((cur) => (cur === n.id ? null : n.id));
              }}
```

5. Render the edit rail. After the node's `.dn-badges` block (`:80`), inside the node `div`, add (only for the selected node):
```tsx
              {selected === n.id ? (
                <div className="dn-edit" onClick={(ev) => ev.stopPropagation()}>
                  {selPrereqs.length > 0 ? (
                    <div className="dn-prereqs">
                      {selPrereqs.map((p) => (
                        <span key={p} className="pchip">
                          {p}
                          {editable ? (
                            <button type="button" aria-label={`remove ${p}`}
                              onClick={() => void edit("task_unblock", p)}>✕</button>
                          ) : null}
                        </span>
                      ))}
                    </div>
                  ) : null}
                  {editable ? (
                    <button type="button" className="addprereq"
                      onClick={() => { setPicking((v) => !v); setEditErr(null); }}>
                      {picking ? "pick a prerequisite…" : "+ prerequisite"}
                    </button>
                  ) : null}
                  {editErr ? <span className="ederr">{editErr}</span> : null}
                </div>
              ) : null}
```

> Note the deliberate layer split: the store (Task 1) *allows* a `done` prereq (satisfied-from-birth); the board's `eligiblePrereq` additionally hides `done`/`cancelled` targets so pick-mode never offers a pointless or refused edge. The store stays authoritative for legality; the UI just declines to surface non-useful picks. This is intentional, not a contradiction.

6. Add minimal styles to the board stylesheet (locate the `.dag-node` rules — `grep -rn "dag-node" gui/ui/src`): `.dn-edit` (small column, top margin), `.pchip` (inline chip + `✕` button), `.addprereq` (compact button), `.inelig { opacity:.35; pointer-events:none }`, `.ederr` (small red text). Match the existing HUD token palette.

- [ ] **Step 4: Run the tests to verify they pass**

Run (from `gui/ui`): `npx vitest run src/components/ObjectiveBoard.test.tsx 2>&1 | tail -25`
Expected: PASS (3 tests).

- [ ] **Step 5: Typecheck, then commit**

```bash
cd gui/ui && npx tsc --noEmit 2>&1 | tail -5 && cd ../..
git add gui/ui/src/components/ObjectiveBoard.tsx gui/ui/src/components/ObjectiveBoard.test.tsx gui/ui/src
git commit -m "feat(p4f): ObjectiveBoard edit rail + click-two-nodes prereq editing via herd_action

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 8: Version bump v0.15.0 + green gate

**Files:**
- Modify: `Cargo.toml` (`version = "0.15.0"`), `gui/ui/package.json` (`"version": "0.15.0"`), `gui/src-tauri/Cargo.toml` (`version = "0.15.0"`).
- Modify: `HANDOFF.md` (prepend the P4f-shipped entry — done at merge time, not here).

**Interfaces:** none (release task).

- [ ] **Step 1: Check for a version-pin test**

Run: `grep -rn "0\.14\.0\|env!(\"CARGO_PKG_VERSION\")\|version" src tests gui/src-tauri/src | grep -i version | grep -i "0.1\|assert\|pkg_version" | head`
If a test asserts the crate version (P4c lesson — the version-pin test failed on merged master), note its path; it must be updated in this task.

- [ ] **Step 2: Bump all three versions**

Set `version = "0.15.0"` in `Cargo.toml` and `gui/src-tauri/Cargo.toml`, and `"version": "0.15.0"` in `gui/ui/package.json`. Update any version-pin test found in Step 1 to `0.15.0`.

- [ ] **Step 3: Run the full gate**

Run: `./gate.sh 2>&1 | tail -30`
Expected: GREEN — lib+bin+CLI tests, `gui/src-tauri` tests (run from inside it if the gate doesn't), vitest, `clippy -D warnings` + `fmt --check` both crates, `tsc` + vite build.

- [ ] **Step 4: Commit the bump**

```bash
git add Cargo.toml Cargo.lock gui/ui/package.json gui/src-tauri/Cargo.toml gui/src-tauri/Cargo.lock
git commit -m "chore(p4f): bump v0.15.0 + green gate

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

- [ ] **Step 5: (post-review) merge + tag**

After the whole-branch spec-verbatim 4-lens review passes and the gate is green on the bump commit:
```bash
git checkout master
git merge --no-ff p4f-task-block -m "Merge P4f: post-hoc dependency editing / task block (v0.15.0)"
git tag -a v0.15.0 -m "P4f: post-hoc task dependency editing + ObjectiveBoard edge editing"
```
Then re-run `./gate.sh` on merged master (must stay GREEN) and update `HANDOFF.md` + memory.

---

## Self-Review

**Spec coverage** (each spec section → task):
- §4a store `add_task_dep`/`remove_task_dep` + cycle guard → **Tasks 1, 2** ✓
- §4b CLI `task block`/`unblock` → **Task 4** ✓
- §4c GUI funnel `ALLOWED` rows → **Task 5** ✓
- §4d GUI edit rail + pick-mode + `wouldCycle` → **Tasks 6, 7** ✓
- §4e chronicle verbs → **Task 3** ✓
- §5 data honesty (store authoritative, UI mirror) → enforced in Tasks 1/2 (guards) + Task 7 (note on the layer split) ✓
- §6 testing → every task is TDD; readiness-flip, cycle, non-queued, cancelled, idempotent, no-op all covered ✓
- §7 out-of-scope (drag-connect, claimed-task edits, new view, VOX) → not implemented ✓
- §8 execution / v0.15.0 → **Task 8** ✓

**Placeholder scan:** Task 4's test harness intentionally defers the `drover(&ws, …)` wrapper shape to the existing CLI test file (the stdout/stderr/exit assertions are the fixed contract); Task 7 Step 6 defers exact CSS to the existing HUD palette. Both are "follow the neighbours" instructions with concrete acceptance criteria, not TBDs. No other placeholders.

**Type consistency:** `AddDepOutcome{Added,AlreadyPresent}` / `RemoveDepOutcome{Removed,NotPresent}` defined in Task 1/2, consumed by the same names in Task 4. `wouldCycle(edges, dependent, prereq)` defined Task 6, called as `wouldCycle(depEdges, selNode.id, candidate)` in Task 7. `herdAction(verb, args)` matches `api.ts:116`. `DepEdge{from,to,satisfied}` and `TaskNode` fields match `types.ts:95-114`. Verb keys `task_block`/`task_unblock` consistent across Tasks 4 (CLI), 5 (funnel), 7 (TS call).

**Note for the executor:** run the pre-flight grounding pass (verify every snippet above against current source) BEFORE Task 1 — on P4d it caught 3 blockers a careful plan missed.
