# P4f — Post-hoc Dependency Editing (`task block`) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let the operator edit a task's prerequisite edges *after* creation — `drover task block/unblock <id> --after <ids>` and click-two-nodes editing on the ObjectiveBoard — as the write-complement to P4e's read-only dependency DAG.

**Architecture:** Purely additive on four proven seams. Readiness is computed live from `task_deps` every tick (`ready_tasks`/`dispatchable_tasks` are SQL `NOT EXISTS`), so an edited edge is honored on the next tick with **zero engine/scheduler change**. New work: two `Store` methods (`add_task_dep`/`remove_task_dep`) plus a cycle guard; two `TaskCommand` CLI arms; two `event_label` chronicle arms; two GUI-funnel `ALLOWED` rows; one pure TS `wouldCycle` helper; and the ObjectiveBoard edit rail + pick-mode wired through the existing `herd_action` funnel.

**Tech Stack:** Rust (`rusqlite`, `anyhow`, `clap`) for the `drover` lib+bin; TypeScript + React + Vitest for `drover-gui` (`gui/ui`); Tauri (`gui/src-tauri`) for the write funnel.

> **Plan-fix applied (pre-flight grounding, wf_cee66f8b-57e):** this plan has been patched in place
> against current source — **3 blockers** (B1 the panicking `claim_task` setup in Task 2's tests, B2
> Task 8's incomplete version bump, B3 Task 7 clobbering an existing test file), **11 importants** and
> **16 minors** are folded in. Every Rust snippet below is `rustfmt --edition 2021 --check` clean and
> the TypeScript was fully executed green (`npx tsc --noEmit` EXIT 0, 156/156 vitest, `vite build` OK,
> the CLI test compiled via `cargo test --test cli --no-run`) before being reverted. Full report:
> `/private/tmp/claude-501/-Users-gestas-Prototypes-agent-orchestrator/702b73dc-a51a-411a-80da-8c3f1ee8f305/scratchpad/p4f-grounding.md`
> (scratchpad, **not** version-controlled — copy anything you need out of it before it is reaped).

> **Second pass applied (spec-fidelity repair):** two spec clauses the grounded plan did not yet
> implement are now folded in, each proven by execution before being written here. (1) **Spec D4's "the
> error names the offending path"** — the boolean `dep_would_cycle` became `dep_cycle_path`
> (`Option<Vec<String>>`, BFS + parent map = the shortest closing chain) and Task 1's cycle test now
> asserts the named chain for both the direct and the transitive case (`cargo clippy --all-targets
> --features telemetry -- -D warnings` and `cargo fmt --check` both clean first try; `cargo test --lib`
> 302 passed). (2) **Spec §4d's two pick-mode exits** (`Esc`, empty-canvas click) — Task 7 gained Step 3
> items **(4b)**/**(4c)** and five tests, so `ObjectiveBoard.test.tsx` now measures **14/14** and the
> full vitest suite **161/161** (up from the 156/156 the grounding pass measured), with `tsc --noEmit`
> and `npm run build` still exit 0. The TS mirror `wouldCycle` deliberately stays a **boolean** — only
> the Rust side gained the path.

## Global Constraints

- **Edge semantics:** `task block A --after B` inserts `task_deps(task_id=A, depends_on_id=B)` — "A depends on B / A is blocked until B is done." Identical column semantics to `task create --after`.
- **State rule (D2):** both `block` and `unblock` require task `A` to be **`queued`**. Refuse any other status with `"task {A} is already {status}; prerequisites only affect queued tasks."`
- **Cycle rule (D4):** refuse an added edge if `depends_on_id` already reaches `task_id` via prerequisite edges, and **the refusal NAMES the offending path** — spec D4 reads "the error names the offending path", so naming only the two endpoints the operator just typed does not satisfy it (on a transitive refusal it says nothing about *which* chain closes). The guard is therefore `dep_cycle_path(&self, task_id, depends_on_id) -> Result<Option<Vec<String>>>`: breadth-first with a parent map, so the path returned is the **shortest** closing chain, and the `bail!` prints `{task_id} → ` joined over it (`b → a → b` direct, `c → a → b → c` transitive). Same visited-set-bounded walk pattern (`store.rs:2049`), so a hand-corrupted cyclic `task_deps` still terminates. Rust is authoritative; the TS `wouldCycle` mirror stays a **boolean** — the client only needs "dim this pick", so only Rust gained the path.
- **Cancelled-prereq rule (D5):** refuse `block A --after B` when `B.status == cancelled` (a cancelled prereq can never satisfy → permanent strand).
- **Idempotency (D6):** re-adding an existing edge → `AlreadyPresent` (no event, not an error); removing an absent edge → `NotPresent` (no event).
- **Chronicle (D7):** new verbs `task_blocked` and `task_dep_removed`, distinct from the automatic `task_unblocked`. Use ONLY the existing palette classes (`v-cyan`/`v-amber`/`v-green`/`v-red`/`v-dim`); never `v-dim` for a real verb (it is the `PULSE` fallback).
- **Write pathway:** GUI edits shell out to the CLI via the existing `herd_action` funnel — **no new Tauri command, no optimistic domain mutation** ("rely on the watcher", `Deck.tsx:81-91` — the comment is at `:81`; the try/catch `fire` body at `:83-91` is the pattern Task 7's `edit` mirrors). Re-validation happens at the store on every edit.
- **Version:** bump lib + both GUI crates to **v0.15.0** in the final task; gate the bump commit before merge.
- **Standalone crate:** `gui/src-tauri` has its own `Cargo.lock` and is **not** a workspace member — run its tests from inside `gui/src-tauri`, never `cargo test -p drover-gui` from the repo root.
- **Gate hygiene (P4e lesson), Rust:** per-task `cargo test` runs neither clippy nor fmt. After each
  Rust task run `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check` before committing.
  Idiomatic slices (`std::slice::from_ref(&x)`, not `&vec![x]`), rustfmt-formatted literals.
- **Gate hygiene, TypeScript (the TS twin):** `npm test` is `vitest run`, which transforms via esbuild
  and does **not** typecheck. The gate's `npm run build` is `tsc --noEmit && vite build`, and
  `tsconfig.json` sets `strict` + `noUnusedLocals` + `noUnusedParameters` over `"include": ["src"]` —
  which **includes every `*.test.ts(x)` file**. A duplicate `import type`, or an unused import,
  passes `npm test` and kills `./gate.sh:15`. After each TS task run `(cd gui/ui && npx tsc --noEmit)`.
- **Never pipe a verification command into `tail` inside a `&&` chain:** the pipeline's exit status is
  `tail`'s, so `-D warnings` / `tsc` stop enforcing. Run the checker bare, or `set -o pipefail`.

---

### Task 1: Store — `add_task_dep` + cycle guard

**Files:**
- Modify: `src/store.rs` — add `AddDepOutcome` (module scope, near `TaskRecord`), `dep_cycle_path` (private, in `impl Store`), `add_task_dep` (pub, in `impl Store`).
- Test: `src/store.rs` `mod task_dep_tests` (`store.rs:2527-2822` — append tests **after line 2821**, before the module's closing `}` on 2822). Harness already exists: `dep_env()` (`store.rs:2531` — a tmp store registering `orchestrator`/`w1`/`w2`, all active) and `drive_to_done(s, worker, task_id)` (`store.rs:2589` — claim→finish→`pass_task("orchestrator", …)`; 2588 is its doc comment). `create_task(created_by, assigned_to, title, body, priority)` is **not** a test helper — it is a real `Store` method at `store.rs:1355`.

**Interfaces:**
- Consumes: `require_task` (`store.rs:1568`), `task_deps` (`store.rs:1574`), `now_ms`, `ImmediateTx`, `TASK_QUEUED`, `TASK_CANCELLED`, the events table (`INSERT ... 'task_blocked' ...`).
- Produces: `pub enum AddDepOutcome { Added, AlreadyPresent }`; `pub fn add_task_dep(&self, task_id: &str, depends_on_id: &str) -> Result<AddDepOutcome>`; `fn dep_cycle_path(&self, task_id: &str, depends_on_id: &str) -> Result<Option<Vec<String>>>` (the offending path, so the refusal can NAME it per spec D4; `None` when the edge is safe).

- [ ] **Step 1: Write the failing tests**

Append to `mod task_dep_tests` in `src/store.rs` — **after line 2821**, immediately before the module's closing `}` on **2822**. Shown at the module's 4-space `fn` indent; `rustfmt --edition 2021 --check` is clean on this block, so copy it verbatim (no re-indenting, no re-wrapping):

```rust
    /// How many events of `kind` the store has logged.
    fn event_count(s: &Store, kind: &str) -> i64 {
        s.conn
            .query_row("SELECT COUNT(*) FROM events WHERE kind = ?1", [kind], |r| {
                r.get(0)
            })
            .unwrap()
    }

    #[test]
    fn block_adds_edge_and_flips_readiness_live() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let b = s.create_task("orchestrator", "w2", "b", "b", 1).unwrap();
        assert!(s.task_ready(&b).unwrap(), "b starts ready (no deps)");

        assert_eq!(s.add_task_dep(&b, &a).unwrap(), AddDepOutcome::Added);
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
        assert_eq!(s.add_task_dep(&b, &a).unwrap(), AddDepOutcome::Added);
        assert_eq!(
            s.add_task_dep(&b, &a).unwrap(),
            AddDepOutcome::AlreadyPresent
        );
        assert_eq!(s.task_deps(&b).unwrap(), vec![a.clone()], "still one edge");
        assert_eq!(
            event_count(&s, "task_blocked"),
            1,
            "only the real insert emits an event"
        );
    }

    #[test]
    fn block_refuses_self_missing_and_cancelled_prereq() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();

        let self_err = s.add_task_dep(&a, &a).unwrap_err().to_string();
        assert!(self_err.contains("itself"), "self-edge: {self_err}");

        let missing = s.add_task_dep(&a, "t-nope00").unwrap_err().to_string();
        assert!(missing.contains("t-nope00"), "missing prereq: {missing}");
        // BOTH sides (spec §6): pins that `require_task(task_id)` is called at all.
        let absent = s.add_task_dep("t-nope00", &a).unwrap_err().to_string();
        assert!(absent.contains("t-nope00"), "missing dependent: {absent}");

        let c = s.create_task("orchestrator", "w2", "c", "b", 1).unwrap();
        s.cancel_task(&c).unwrap();
        let refused = s.add_task_dep(&a, &c).unwrap_err().to_string();
        assert!(refused.contains("cancelled"), "names the reason: {refused}");
        assert!(s.task_deps(&a).unwrap().is_empty(), "no edge was written");
    }

    #[test]
    fn block_refuses_non_queued_task() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let b = s.create_task("orchestrator", "w2", "b", "b", 1).unwrap();
        s.claim_task("w2", &b).unwrap(); // b has no deps yet, so the claim is allowed
        let err = s.add_task_dep(&b, &a).unwrap_err().to_string();
        assert!(err.contains("already claimed"), "must name status: {err}");
        assert!(s.task_deps(&b).unwrap().is_empty(), "no edge was written");
    }

    #[test]
    fn block_refuses_direct_and_transitive_cycle() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let b = s.create_task("orchestrator", "w2", "b", "b", 1).unwrap();
        let c = s.create_task("orchestrator", "w1", "c", "b", 1).unwrap();
        // a depends on b, b depends on c.
        s.add_task_dep(&a, &b).unwrap();
        s.add_task_dep(&b, &c).unwrap();

        // direct: b after a would close a → b → a (task_deps(a) already == [b]).
        let direct = s.add_task_dep(&b, &a).unwrap_err().to_string();
        assert!(direct.contains("cycle"), "names the cycle: {direct}");
        // D4: the refusal NAMES the offending path, not just the two endpoints.
        assert!(
            direct.contains(&format!("{b} → {a} → {b}")),
            "must name the closed loop: {direct}"
        );
        // transitive: c after a closes a → b → c → a.
        let trans = s.add_task_dep(&c, &a).unwrap_err().to_string();
        assert!(trans.contains("cycle"), "names the cycle: {trans}");
        assert!(
            trans.contains(&format!("{c} → {a} → {b} → {c}")),
            "must name the whole transitive chain, not just the endpoints: {trans}"
        );
        assert!(s.task_deps(&c).unwrap().is_empty(), "no edge was written");
    }
```

> The two `format!` assertions in the cycle test are the **spec-D4 teeth**: with the endpoints-only
> message the transitive refusal would read `(c → a)`, which does **not** contain
> `c → a → b → c`. Both were run against the real store — captured refusals:
> `that edge would create a dependency cycle: t-xrbr29 → t-y8ejuj → t-xrbr29` (direct) and
> `that edge would create a dependency cycle: t-dzkoxt → t-y8ejuj → t-xrbr29 → t-dzkoxt`
> (transitive). The assertion is not vacuous.

> `event_count` is defined **once**, here. Task 2's tests reuse it — do **not** redefine it there.
> The `t-nope00` **dependent**-side assertion closes spec §6's "missing-task refusal (both sides)":
> `task_deps` has no FOREIGN KEY, so an impl that skipped `require_task(task_id)` would silently
> insert an orphan edge that P4e's `dep_edges` projection renders as an edge with no node.

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test --lib task_dep_tests::block_ 2>&1 | tail -20`
Expected: FAIL — `no method named add_task_dep` / `cannot find type AddDepOutcome`.

- [ ] **Step 3: Add the outcome type + methods**

At module scope in `src/store.rs`, immediately after `TaskRecord` — insert **after line 95** (the blank line that follows `TaskRecord`'s closing `}` on **:94**) and **before line 96** (`/// A still-open dispatch gate for the operator's tray (P4c, DSURF-F01): …`, `GatePending`'s doc comment), and end your insert with a **blank line** so `GatePending`'s doc comment still has one above it. Verified against current source; this is an exact point, not a "somewhere near":

```rust
/// Result of `add_task_dep` — honest about whether a row was actually written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddDepOutcome {
    Added,
    AlreadyPresent,
}
```

Inside `impl Store`, directly beneath `task_deps` — insert **after line 1583** (the blank line that follows the `}` closing `pub fn task_deps` on **:1582**; that fn's signature is on **:1574**) and **before line 1584** (`/// All dependency edges as \`(dependent_task_id, prerequisite_task_id)\` pairs —`, `all_task_deps`' doc comment), ending your insert with a **blank line**. Verified against current source; an exact point, not a "somewhere near". Shown at its real in-`impl` **4-space** indent, `cargo fmt --check` clean at that indent, **copy verbatim** (do not re-indent, and do **not** join `parent`'s two-line declaration — that wrap is what rustfmt produces):

```rust
    /// If adding `task_id → depends_on_id` would close a cycle, return the
    /// offending path — `depends_on_id` back to `task_id` along prerequisite edges
    /// — so the refusal can NAME it (spec D4); `None` when the edge is safe.
    /// Breadth-first with a parent map, so the path returned is the SHORTEST one.
    /// Visited-set bounded, so even a hand-corrupted cyclic `task_deps` still
    /// terminates (the DEP-N06 pattern, `transitive_dependents_including`).
    fn dep_cycle_path(&self, task_id: &str, depends_on_id: &str) -> Result<Option<Vec<String>>> {
        // prereq → the node that discovered it, for path reconstruction.
        let mut parent: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        let mut visited = std::collections::HashSet::new();
        let mut queue = std::collections::VecDeque::new();
        visited.insert(depends_on_id.to_string());
        queue.push_back(depends_on_id.to_string());
        while let Some(id) = queue.pop_front() {
            if id == task_id {
                // Walk the parent chain back to `depends_on_id`, then flip it: the
                // path reads forward along prerequisite edges and ENDS at `task_id`,
                // so prefixing `task_id` yields the closed loop.
                let mut path = Vec::new();
                let mut cursor = Some(id);
                while let Some(node) = cursor {
                    cursor = parent.get(&node).cloned();
                    path.push(node);
                }
                path.reverse();
                return Ok(Some(path));
            }
            for prereq in self.task_deps(&id)? {
                if visited.insert(prereq.clone()) {
                    parent.insert(prereq.clone(), id.clone());
                    queue.push_back(prereq);
                }
            }
        }
        Ok(None)
    }
```

> **Two details that are load-bearing, both proven by compiling this exact text.** (a) The collections
> are fully qualified inline (`std::collections::HashMap::new()`) because `src/store.rs` has **no**
> top-level `use std::collections::…` and `transitive_dependents_including` already writes
> `std::collections::HashSet::new()` inline — matching that idiom is *why* `parent`'s declaration wraps
> onto two lines under rustfmt. (b) The parent-chain walk must not hold a borrow across the loop: the
> obvious `while let Some(prev) = parent.get(path.last().unwrap()) { path.push(prev.clone()) }` does
> **not** compile (a `while let` scrutinee's temporaries live to the end of the body, so the immutable
> borrow of `path` is still live at `path.push`). The owned `Option<String>` cursor above holds no
> borrow. `cargo clippy --all-targets --features telemetry -- -D warnings` and `cargo fmt --check` were
> both clean on this block on the first run.

Then, beside it, `add_task_dep` — shown at its real in-`impl` 4-space indent, `cargo fmt --check` clean, **copy verbatim**. Note the order: `ImmediateTx::begin` comes **FIRST** and every guard runs inside the write lock (see the Executor notes below). Its doc comment deliberately **names the precedent methods instead of citing their line numbers** (`create_task_with_deps`, `requeue_task`, `ImmediateTx`'s Drop) — inserting this block shifts the very numbers a citation would give:

```rust
    /// Add prerequisite `depends_on_id` to `task_id` (A depends on B) post-hoc.
    /// Operator verb — no agent lease. EVERY rule (existence, self-edge,
    /// queued-only D2, cancelled-prereq D5, cycle-freedom D4) is checked INSIDE
    /// the `BEGIN IMMEDIATE` guard — the `create_task_with_deps` and
    /// `requeue_task` pattern — because post-hoc editing *can* close a cycle: two
    /// concurrent supervisors validating outside the write lock could each see a
    /// cycle-free graph and together commit one, and a task can be claimed between
    /// a D2 check and the write. A refused edit `bail!`s while `tx` is alive, so
    /// Drop ROLLBACKs and the store is left byte-for-byte unchanged.
    pub fn add_task_dep(&self, task_id: &str, depends_on_id: &str) -> Result<AddDepOutcome> {
        let now = now_ms();
        let tx = ImmediateTx::begin(&self.conn)?;
        let task = self.require_task(task_id)?;
        let prereq = self.require_task(depends_on_id)?;
        if task_id == depends_on_id {
            bail!("a task cannot depend on itself ({task_id})");
        }
        if task.status != TASK_QUEUED {
            bail!(
                "task {task_id} is already {}; prerequisites only affect queued tasks",
                task.status
            );
        }
        if prereq.status == TASK_CANCELLED {
            bail!("cannot depend on cancelled task {depends_on_id}");
        }
        if let Some(path) = self.dep_cycle_path(task_id, depends_on_id)? {
            bail!(
                "that edge would create a dependency cycle: {task_id} → {}",
                path.join(" → ")
            );
        }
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

**Executor notes:** (a) never call these two methods from inside another `ImmediateTx` — SQLite refuses a nested BEGIN; both are top-level operator verbs (CLI arms + tests) today. (b) A refusal now takes the write lock first, so under heavy contention it can surface `database is locked` after `busy_timeout=5000` (`src/store.rs:237`) instead of the domain message — the identical trade `create_task_with_deps` already makes, and required for D4 to be real. (c) `require_task` before the self-edge check is deliberate: it restores spec §4a's stated order (existence → self), so `task block t-nope00 --after t-nope00` says "does not exist", not "cannot depend on itself".

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test --lib task_dep_tests::block_ 2>&1 | tail -20`
Expected: PASS (5 tests).

- [ ] **Step 5: Clippy + fmt, then commit**

Run `cargo clippy --all-targets -- -D warnings` **unpiped** (must be clean — piping into `tail` hands the exit status to `tail` and `-D warnings` stops enforcing), then `cargo fmt`.
```bash
cargo clippy --all-targets -- -D warnings
cargo fmt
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

Append to `mod task_dep_tests` (same insert point as Task 1 — end of the module, before its closing `}`). Do **not** redefine `event_count`: it was added by Task 1's Step 1 and is reused here. `rustfmt --edition 2021 --check` clean — copy verbatim:

```rust
    #[test]
    fn unblock_removes_edge_and_flips_readiness_live() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let b = s.create_task("orchestrator", "w2", "b", "b", 1).unwrap();
        s.add_task_dep(&b, &a).unwrap();
        assert!(!s.task_ready(&b).unwrap(), "b blocked on a");

        assert_eq!(
            s.remove_task_dep(&b, &a).unwrap(),
            RemoveDepOutcome::Removed
        );
        assert!(s.task_deps(&b).unwrap().is_empty(), "edge gone");
        assert!(s.task_ready(&b).unwrap(), "b ready again, live");
        assert_eq!(event_count(&s, "task_dep_removed"), 1);
    }

    #[test]
    fn unblock_absent_edge_is_noop() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let b = s.create_task("orchestrator", "w2", "b", "b", 1).unwrap();
        assert_eq!(
            s.remove_task_dep(&b, &a).unwrap(),
            RemoveDepOutcome::NotPresent
        );
        assert_eq!(
            event_count(&s, "task_dep_removed"),
            0,
            "no event for a no-op"
        );
    }

    #[test]
    fn unblock_refuses_non_queued_task() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let b = s.create_task("orchestrator", "w2", "b", "b", 1).unwrap();
        s.add_task_dep(&b, &a).unwrap();
        // `claim_task` enforces the DEP-F04 dependency gate (store.rs:1717-1726):
        // `b` cannot be claimed while `a` is unsatisfied. Drive `a` to done first —
        // the (b→a) edge stays in `task_deps`, now satisfied, which is exactly the
        // state D2 must still refuse to edit.
        drive_to_done(&s, "w1", &a);
        s.claim_task("w2", &b).unwrap();
        assert_eq!(
            s.task_deps(&b).unwrap(),
            vec![a.clone()],
            "edge still there"
        );

        let err = s.remove_task_dep(&b, &a).unwrap_err().to_string();
        assert!(err.contains("already claimed"), "must name status: {err}");
        assert_eq!(
            s.task_deps(&b).unwrap(),
            vec![a.clone()],
            "refusal left the edge"
        );
    }
```

> **Why `drive_to_done` before the claim (BLOCKER):** the naive `add_task_dep(&b, &a)` then
> `claim_task("w2", &b).unwrap()` **PANICS** — `claim_task` runs the DEP-F04 gate before its UPDATE
> (`src/store.rs:1717-1726`, `bail!("task {task_id} is blocked — waiting on …")`) and `a` is still
> `queued`. Reordering is no escape either: `remove_task_dep`/`add_task_dep` refuse a non-`queued`
> task (D2), so claim-then-edge is refused. Satisfying `a` first is the repo's own proven pattern
> (`claim_is_refused_until_prereqs_are_done`, `src/store.rs:2628-2644`).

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

Inside `impl Store` (beside `add_task_dep`). Same tx-first shape as `add_task_dep` — `ImmediateTx::begin` FIRST, the D2 read inside the write lock. Shown at its real in-`impl` 4-space indent, `rustfmt --edition 2021 --check` clean, **copy verbatim**:

```rust
    /// Remove prerequisite `depends_on_id` from `task_id`. Operator verb; requires
    /// `task_id` queued (D2 — editing a claimed/terminal task's prereqs is a lie).
    /// Read INSIDE the `BEGIN IMMEDIATE` guard (`requeue_task`, store.rs:1933) so a
    /// task claimed concurrently cannot have an edge removed out from under it.
    pub fn remove_task_dep(&self, task_id: &str, depends_on_id: &str) -> Result<RemoveDepOutcome> {
        let now = now_ms();
        let tx = ImmediateTx::begin(&self.conn)?;
        let task = self.require_task(task_id)?;
        if task.status != TASK_QUEUED {
            bail!(
                "task {task_id} is already {}; prerequisites only affect queued tasks",
                task.status
            );
        }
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
cargo clippy --all-targets -- -D warnings
cargo fmt
git add src/store.rs
git commit -m "feat(p4f): store remove_task_dep (queued-only, no-op-safe)

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 3: Chronicle — `event_label` arms for the new verbs

**Files:**
- Modify: `src/snapshot.rs:170-181` — two arms in `event_label`.
- Test: `src/snapshot.rs` `#[cfg(test)] mod tests` (`snapshot.rs:226` — it is an **anonymous** `mod tests`, there is no "`event_label` test module"). Insert beside `task_unblocked_gets_a_chronicle_label_not_pulse` (`snapshot.rs:397-399`): **after line 399**, before the module's closing `}` on **400**.

**Interfaces:**
- Consumes: `event_label(kind: &str) -> (&'static str, &'static str)` (`snapshot.rs:169`).
- Produces: labels `("BLOCKED", "v-amber")` for `task_blocked`, `("EDGE −", "v-cyan")` for `task_dep_removed`.

- [ ] **Step 1: Write the failing test**

Append inside `#[cfg(test)] mod tests` in `src/snapshot.rs` (`snapshot.rs:226`) — **after line 399**, before the module's closing `}` on **400** (i.e. immediately after `task_unblocked_gets_a_chronicle_label_not_pulse`):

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

Run: `cargo test --lib task_block_edits_get_distinct 2>&1 | tail -12`
Expected: FAIL — the output MUST contain `running 1 test` and `test result: FAILED. 0 passed; 1 failed` (both kinds hit the `_ => ("PULSE", "v-dim")` arm, so `assert_eq!` fails).
**If you see `running 0 tests` / `0 passed; N filtered out`, the FILTER is broken, not the code — STOP and fix the filter; do not treat it as the expected FAIL.** Do **not** use `cargo test --lib snapshot::task_block_edits_get_distinct`: the test lives in an anonymous `mod tests`, so the real path is `snapshot::tests::…` and the `snapshot::<name>` form is verified to match **nothing** and exit 0. The module-free filter above is the house convention (P4e filtered this same neighbour test as bare `task_unblocked_gets`) and is immune to a `mod tests` rename.

- [ ] **Step 3: Add the arms**

In `src/snapshot.rs`, add to the `match kind` in `event_label` — insert **after line 180** (the `task_unblocked` arm) and **before line 181**, which is the `_ => ("PULSE", "v-dim")` wildcard. The wildcard must stay **LAST**, or `unreachable_patterns` fails `clippy -D warnings`:

```rust
        "task_blocked" => ("BLOCKED", "v-amber"),
        "task_dep_removed" => ("EDGE −", "v-cyan"),
```

> Copy the `"EDGE −"` literal exactly: that character is **U+2212 MINUS SIGN**, never ASCII `-`. It must match the test's literal in Step 1 byte-for-byte. Verify with `grep -c $'EDGE −' src/snapshot.rs` → must print **2**.

- [ ] **Step 4: Run the test to verify it passes**

Run: `cargo test --lib task_block_edits_get_distinct 2>&1 | tail -12`
Expected: PASS — the output MUST contain `running 1 test` and `test result: ok. 1 passed`.
**A `0 passed; N filtered out` line is a FAILED verification, not a pass** — it means the filter matched nothing and not one assertion executed (a mistyped `"EDGE −"` would slip past the whole task). Same filter caveat as Step 2: never the `snapshot::` prefix.

- [ ] **Step 5: Clippy + fmt, then commit**

```bash
cargo clippy --all-targets -- -D warnings
cargo fmt
git add src/snapshot.rs
git commit -m "feat(p4f): task_blocked/task_dep_removed chronicle labels (distinct from auto task_unblocked)

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 4: CLI — `task block` / `task unblock`

**Files:**
- Modify: `src/main.rs:10` (import), `src/main.rs:246-316` (`TaskCommand` enum — the last variant is `Show { task_id: String }` at **:315** and the enum's closing `}` is **:316**, so the new variants go between `:315` and `:316`), `src/main.rs:1577-1630` (`cmd_task` match — the `TaskCommand::Show { .. }` arm's `Ok(())` is **:1628**, the arm closes at **:1629**, and the `match` itself closes at **:1630**, so the new arms go between `:1629` and `:1630`).
- Test: `tests/cli.rs` — append at line **3000** (after `task_cancel_cascade_message_names_dependents_not_root_dep_f07_c` closes at 2999, before the next `#[test]` at 3001). Reuse the file's existing helpers; add **no** new `use` lines.

**Interfaces:**
- Consumes: `store.add_task_dep`/`remove_task_dep` + `AddDepOutcome`/`RemoveDepOutcome` (Tasks 1-2).
- Produces: CLI verbs `drover task block <task_id> --after <id,...>` and `drover task unblock <task_id> --after <id,...>`.

- [ ] **Step 1: Write the failing test**

Append to `tests/cli.rs`. Use the existing helpers — `drover(dir: &Path) -> Command` (`:5`, ONE arg; chain `.args([…]).assert()`), `init_workspace` (`:14`), `join` (`:40`), `create_task(dir, from, to, title) -> String` (`:48`). The string predicate is always `predicate::str::contains`. Do not define a second `drover` helper (E0428) and do not hand-parse `task list` rows.

This exact text was compiled against the real crate (`cargo test --test cli --no-run` EXIT 0) and is rustfmt-clean. Copy it byte-for-byte:

```rust
#[test]
fn task_block_and_unblock_edit_prereqs() {
    // No git repo and no `drover up`: `task block/unblock/show/ready/claim` need
    // only a drover workspace plus the agents named in `task create`
    // (`require_active_agent`, store.rs:1375-1376; `check_session`, main.rs:3033).
    // Same shape as `full_task_lifecycle_pass` (tests/cli.rs:167).
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    init_workspace(d);
    join(d, "orchestrator", "orchestrator");
    join(d, "w1", "worker");

    let a = create_task(d, "orchestrator", "w1", "alpha");
    let b = create_task(d, "orchestrator", "w1", "bravo");
    let c = create_task(d, "orchestrator", "w1", "charlie");

    // --- success lines (spec §6) ---
    drover(d)
        .args(["task", "block", &a, "--after", &b])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!("Blocked {a} on {b}")));

    // Live readiness with zero engine change: the new edge drops `a` out of the
    // claimable frontier on the very next read (`ready_tasks` is SQL NOT EXISTS).
    drover(d)
        .args(["task", "ready"])
        .assert()
        .success()
        .stdout(predicate::str::contains(a.as_str()).not())
        .stdout(predicate::str::contains(b.as_str()));

    // Re-adding the same edge is honest and still exit 0 (D6).
    drover(d)
        .args(["task", "block", &a, "--after", &b])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!(
            "{a} already blocked on {b}"
        )));

    // `task show` renders the post-hoc edge as a real, unsatisfied prereq.
    drover(d)
        .args(["task", "show", &a])
        .assert()
        .success()
        .stdout(
            predicate::str::contains(format!("after: {b}"))
                .and(predicate::str::contains("blocked")),
        );

    drover(d)
        .args(["task", "unblock", &a, "--after", &b])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!("Unblocked {a} from {b}")));
    drover(d)
        .args(["task", "ready"])
        .assert()
        .success()
        .stdout(predicate::str::contains(a.as_str()));
    // Removing an absent edge is a no-op, not an error (D6).
    drover(d)
        .args(["task", "unblock", &a, "--after", &b])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!(
            "{a} was not blocked on {b}"
        )));

    // multi-prereq in ONE comma-delimited `--after` (spec §6): a line per edge.
    // This is the only assertion in the repo that exercises `value_delimiter`.
    drover(d)
        .args(["task", "block", &a, "--after", &format!("{b},{c}")])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!("Blocked {a} on {b}")))
        .stdout(predicate::str::contains(format!("Blocked {a} on {c}")));

    // --- every refusal: message on stderr + non-zero exit (spec §6) ---
    // cycle (D4): a depends on b, so b-after-a would close a → b → a.
    drover(d)
        .args(["task", "block", &b, "--after", &a])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cycle"));
    drover(d)
        .args(["task", "block", &a, "--after", &a])
        .assert()
        .failure()
        .stderr(predicate::str::contains("itself"));
    drover(d)
        .args(["task", "block", &a, "--after", "t-nope00"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("t-nope00"));
    // empty `--after` on BOTH verbs (guards a silent exit-0 no-op).
    drover(d)
        .args(["task", "block", &a])
        .assert()
        .failure()
        .stderr(predicate::str::contains("at least one prerequisite"));
    drover(d)
        .args(["task", "unblock", &a])
        .assert()
        .failure()
        .stderr(predicate::str::contains("at least one prerequisite"));

    // cancelled prereq refused (D5). `delta` has no dependents, so `task cancel`
    // cannot cascade into a/b/c (`cancel_task` cascades, store.rs:2079).
    let f = create_task(d, "orchestrator", "w1", "delta");
    drover(d).args(["task", "cancel", &f]).assert().success();
    drover(d)
        .args(["task", "block", &a, "--after", &f])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot depend on cancelled task"));

    // non-queued refused (D2) — BOTH verbs, on a freshly claimed task.
    let e = create_task(d, "orchestrator", "w1", "echo");
    drover(d)
        .args(["task", "claim", "w1", &e])
        .assert()
        .success();
    drover(d)
        .args(["task", "block", &e, "--after", &b])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "prerequisites only affect queued tasks",
        ));
    drover(d)
        .args(["task", "unblock", &e, "--after", &b])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "prerequisites only affect queued tasks",
        ));

    // Both edits are chronicled under their own kinds (`tail` prints raw kinds).
    drover(d)
        .args(["tail", "--limit", "50"])
        .assert()
        .success()
        .stdout(predicate::str::contains("task_blocked"))
        .stdout(predicate::str::contains("task_dep_removed"));
}
```

- [ ] **Step 2: Run the test to verify it fails**

Run: `cargo test --test cli task_block_and_unblock 2>&1 | tail -20`
Expected: FAIL — `unrecognized subcommand 'block'` (clap rejects the unknown verb).

- [ ] **Step 3: Extend the import, the enum, and the handler**

Import (`src/main.rs:10`) — replace that single line with the **pre-wrapped** form. The one-liner is 107 chars, over rustfmt's `max_width = 100`, so `cargo fmt --check` (Global Constraints) would fail even though Step 5's `cargo fmt` silently rewraps it. Item order below is rustfmt-stable (CamelCase, then UPPER_SNAKE):

```rust
use drover::store::{
    AddDepOutcome, MessageRecord, RemoveDepOutcome, Store, KIND_NUDGE, KIND_TASK_ASSIGNED,
};
```

`TaskCommand` enum (`src/main.rs`) — insert **between `:315`** (the `Show { task_id: String },` variant) **and `:316`** (the enum's closing `}`):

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

`cmd_task` match (`src/main.rs`) — insert **between `:1629`** (the `}` that closes the `TaskCommand::Show { .. }` arm; `:1628` is that arm's `Ok(())`) **and `:1630`** (the `}` that closes the `match`). Both snippets below are already fmt-clean — do **not** collapse the braced `AlreadyPresent`/`NotPresent` arms:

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

Run clippy **unpiped**, exactly as in Tasks 1-3 — `| tail -5` hands the pipeline's exit status to `tail`, so `-D warnings` stops enforcing (Global Constraints):
```bash
cargo clippy --all-targets -- -D warnings
cargo fmt
git add src/main.rs tests/
git commit -m "feat(p4f): CLI task block/unblock --after (per-edge honest output)

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 5: GUI funnel — `task_block` / `task_unblock` allow-list rows

**Files:**
- Modify: `gui/src-tauri/src/main.rs:531-548` (`ALLOWED`).
- Modify: `gui/ui/src/lib/actions.ts` (the `VERB_WORDS` mirror — insert after **:40**, the last entry line, before the object's closing `};` on **:41**).
- Test: `gui/src-tauri/src/main.rs` — the `lookup_allowed` tests span **:1074-1119** inside `mod deck_tests` (`#[cfg(test)]` on **:1069**, `mod deck_tests {` on **:1070**); append **after :1119** (the `}` closing `allow_list_includes_p4d_reply_verb`), still inside `mod deck_tests`.
- Test: `gui/ui/src/lib/actions.test.ts` (append at EOF; `describe`/`expect`/`it` and `VERB_WORDS` are already imported at lines 1-2 — add **no** imports).

**Interfaces:**
- Consumes: `lookup_allowed(verb) -> Option<&'static [&'static str]>` (`gui/src-tauri/src/main.rs:550`).
- Produces: verb keys `task_block` → `["task","block"]`, `task_unblock` → `["task","unblock"]`, shelled by `herd_action`.

- [ ] **Step 1: Write the failing tests**

Insert **after `gui/src-tauri/src/main.rs:1119`**, inside `mod deck_tests`. The `task_unblock` assertion is **pre-split**: inline, its arg list is 62 chars, over rustfmt's `fn_call_width = 60` (precedent: `main.rs:1102-1105` splits `gate_approve` while `:1106` keeps the shorter `gate_hold` inline). The unlisted-verb assertion is required by spec §6 and matches the house pattern at `main.rs:1112-1113`. rustfmt-clean as written:

```rust
    #[test]
    fn task_block_verbs_map_to_cli() {
        assert_eq!(lookup_allowed("task_block"), Some(&["task", "block"][..]));
        assert_eq!(
            lookup_allowed("task_unblock"),
            Some(&["task", "unblock"][..])
        );
        // the bare stem is NOT a key — only the exact composed keys route (spec §6).
        assert!(lookup_allowed("task").is_none());
    }
```

Then append to `gui/ui/src/lib/actions.test.ts` (no new imports — `describe`/`expect`/`it` and `VERB_WORDS` already come in at lines 1-2):

```ts
describe("p4f dep-edit verbs", () => {
  it("mirrors the Rust ALLOWED argv prefixes", () => {
    expect(VERB_WORDS.task_block).toEqual(["task", "block"]);
    expect(VERB_WORDS.task_unblock).toEqual(["task", "unblock"]);
  });
});
```

- [ ] **Step 2: Run the tests to verify they fail**

Run (from `gui/src-tauri`): `cargo test task_block_verbs_map_to_cli 2>&1 | tail -12`
Expected: FAIL — `lookup_allowed` returns `None`, `assert_eq!` fails.

Run (from `gui/ui`): `npx vitest run src/lib/actions.test.ts 2>&1 | tail -20`
Expected: FAIL — `VERB_WORDS.task_block` is `undefined`.

- [ ] **Step 3: Add the rows**

In `gui/src-tauri/src/main.rs`, add to `ALLOWED` (after the `task_cancel` row, `:540`):

```rust
    ("task_block", &["task", "block"]),
    ("task_unblock", &["task", "unblock"]),
```

Then keep the UI-side mirror exact. `gui/ui/src/lib/actions.ts:3-5` declares that "VERB_WORDS mirrors the backend allow-list's argv prefixes" and it is an exact 16/16 key match with `ALLOWED` today; the two rows above would make it 18 vs 16. Insert after **:40** (the last entry line), before the object's closing `};` on **:41**:

```ts
  // P4f dep-edit verbs: mirrored for the 1:1 ALLOWED invariant. Fired directly via
  // herdAction() from the ObjectiveBoard, so they intentionally have no ACTIONS entry.
  task_block: ["task", "block"], task_unblock: ["task", "unblock"],
```

> **Add NO `ACTIONS` entry and make NO `pushOrder` call — deliberate scope call, not an oversight.** The `ACTIONS` registry and the `OrderLedger` it feeds render in the **Deck**, while the ObjectiveBoard is mounted in `views/Arena.tsx:53`. A ledger row for a board edit would be invisible from the very surface that produced it, so surfacing dep edits in the ledger is a separate product decision. `commandLabel` takes an `ActionDef`, so its `VERB_WORDS` fallback stays unreachable for these two keys — the entries exist purely to hold the mirror invariant (and its new test) true.

- [ ] **Step 4: Run the tests to verify they pass**

Run (from `gui/src-tauri`): `cargo test task_block_verbs_map_to_cli 2>&1 | tail -12`
Expected: PASS.

Run (from `gui/ui`): `npx vitest run src/lib/actions.test.ts 2>&1 | tail -20`
Expected: PASS.

- [ ] **Step 5: Clippy + fmt, then commit**

Two fixes vs. the old one-liner, both load-bearing: clippy runs **unpiped** (inside a `&&` chain, `| tail -5` gives the chain `tail`'s exit status — a GUI-crate lint failure would be swallowed and the commit would proceed), and each `cargo` call runs in its own subshell with the crate's **absolute** path instead of `cd gui/src-tauri && … && cd ../..` (the harness resets cwd between calls, so a bare `cd` neither persists nor reliably unwinds; `gui/src-tauri` is a standalone crate, so it must be entered, not addressed with `-p`):
```bash
(cd /Users/gestas/Prototypes/agent-orchestrator/drover/gui/src-tauri && cargo clippy --all-targets -- -D warnings)
(cd /Users/gestas/Prototypes/agent-orchestrator/drover/gui/src-tauri && cargo fmt)
# the git calls below run from the repo root (/Users/gestas/Prototypes/agent-orchestrator/drover)
git add gui/src-tauri/src/main.rs gui/ui/src/lib/actions.ts gui/ui/src/lib/actions.test.ts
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

**Add NO import lines to this file.** `gui/ui/src/lib/dag.test.ts:3` is already `import type { DepEdge, TaskNode } from "../types";`, so a second `DepEdge` import is `error TS2300: Duplicate identifier 'DepEdge'`. esbuild erases type-only imports, so `npx vitest run` would pass anyway and the failure would only land at the gate's `npm run build` (`tsc --noEmit && vite build`, gate.sh:15) — the exact P4e lesson, one layer over.

Instead, edit **line 2** in place (it is currently `import { layoutDag } from "./dag";`):

```ts
import { layoutDag, wouldCycle } from "./dag";
```

Then append the tests at EOF — starting at `const E`, with **no** import lines:

```ts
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

Append to `gui/ui/src/lib/dag.ts` — the function **only**, with **no import line**. `dag.ts:1` is already `import type { DepEdge, TaskNode } from "../types";`; re-importing `DepEdge` here is another `TS2300` that vitest cannot see. It stays a **`boolean`** even though Rust's `dep_cycle_path` returns the offending path: the client's only job is to dim an illegal pick, and Rust owns the named-path refusal (D4). Do **not** rename this helper — `wouldCycle` and `dep_cycle_path` are deliberately different symbols with different return types:

```ts
/** True iff adding "`dependent` depends on `prereq`" would close a dependency
 * cycle — i.e. `prereq` already reaches `dependent` by following prerequisite
 * edges. Mirrors the Rust `dep_cycle_path` guard (the store is authoritative;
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

- [ ] **Step 4: Run the tests to verify they pass**

Run both, from `gui/ui`. The typecheck is **not optional and must not be piped** — vitest transpiles rather than typechecks, so it can never see a `TS2300`, and piping through `tail` would take the exit status from `tail` instead of `tsc`:

```bash
npx vitest run src/lib/dag.test.ts 2>&1 | tail -20
npx tsc --noEmit
```

Expected: vitest PASS (**8 tests** in this file — 4 shipped `layoutDag` tests plus the 4 new ones) **and** `tsc` silent with exit 0.

- [ ] **Step 5: Commit**

```bash
git add gui/ui/src/lib/dag.ts gui/ui/src/lib/dag.test.ts
git commit -m "feat(p4f): wouldCycle pure helper (mirrors Rust dep_cycle_path for pick-mode dimming)

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 7: TS — ObjectiveBoard edit rail + click-two-nodes pick-mode

**Files:**
- Modify: `gui/ui/src/components/ObjectiveBoard.tsx` (edit rail on the selected node, pick-mode, herd_action wiring).
- Test: `gui/ui/src/components/ObjectiveBoard.test.tsx` — **this file EXISTS** (63 lines, shipped by P4e `b1ef4ec`, 3 passing tests inside `describe("ObjectiveBoard target_role badge")` whose store reset lives INSIDE that describe at `:11`). **Do NOT create or overwrite it — EXTEND it.** vitest `globals` is OFF (`gui/ui/vite.config.ts:9-12`), so every `describe`/`it`/`expect`/`beforeEach`/`vi` must be imported.
- Modify: `gui/ui/src/theme.css` (the `.dag-node` rules are at `theme.css:1565-1591`).

**Interfaces:**
- Consumes: `herdAction(verb, args)` (`api.ts:116`), `wouldCycle` (Task 6), `TaskNode`/`DepEdge` (`types.ts`), `useGui` selectors (`arena.board`, `arena.dep_edges`).
- Produces: no exported API — behavior only. GUI edits fire `herdAction("task_block", [dependent, "--after", prereq])` / `herdAction("task_unblock", [dependent, "--after", prereq])`, then rely on the snapshot watcher (no optimistic mutation).

> **On spec §4c's "the caller re-snapshots" — satisfied by the watcher; do NOT add an `invoke("snapshot")`.**
> The **spec** is the imprecise sentence here, not this plan. `herd_action` is exactly
> `lookup_allowed → resolve_drover_bin → workspace_path → spawn_blocking(run_drover)`
> (`gui/src-tauri/src/main.rs:888-899`) — it re-snapshots nothing, and there is no `snapshot` Tauri
> command to invoke in the first place (the UI's only `invoke` calls are `open_workspace`,
> `list_recents`, `persona_image`, `set_selected_hero`, `herd_action`, `save_team`, `save_loadout`,
> `loadout_options`, `list_teams`, `set_announcer_muted`, `announcer_status` — `api.ts:85-146`). Fresh
> state arrives from the **independent watcher**, which pushes `emit("snapshot", dto)` into
> `applySnapshot` via the `listen<Arena>("snapshot", …)` subscription at `api.ts:37`. That is the
> established N04 precedent this task's `edit()` mirrors verbatim — `views/Deck.tsx:82`, "Fire a verb,
> then rely on the watcher (no optimistic domain mutation, N04)". Adding an explicit re-snapshot would
> mean a **new Tauri command**, which the Global Constraints forbid, and would reintroduce exactly the
> optimistic-state class of bug N04 exists to prevent. Recorded here so the whole-branch review does not
> read the spec's wording as an unimplemented clause.

- [ ] **Step 1: Write the failing tests**

Extend the **existing** `gui/ui/src/components/ObjectiveBoard.test.tsx`: three in-place header edits, one mock insert, then a NEW SIBLING `describe` appended. Never create it, and never blindly append — `render`/`screen`/`ObjectiveBoard`/`useGui` are already bound at lines 2/3/4, so a bare append is an ESM duplicate lexical declaration that errors the whole module (all 3 shipped P4e tests included). The header + the first six tests have a byte-exact verified reference copy (tsc EXIT 0, **9/9** in that copy): `…/scratchpad/verified/ObjectiveBoard.test.tsx`. Step 1b's describe below carries **eleven** tests — those six plus the five that close spec §4d's two pick-mode exits and §6's remaining eligibility dims; with all eleven the file **MEASURED 14/14** and the full suite **161/161** (both counts were run, not estimated; they are what Steps 2 and 4 assert).

**Step 1a — patch the header.** Edit lines 1, 2, 5 in place and insert after line 6. **The `// line N: …` notes below are annotations for you — they say which existing line each replaces. Do NOT copy them into the file; the file gets the import statements only:**
```ts
import { beforeEach, describe, expect, it, vi } from "vitest";          // line 1: add `vi`
import { fireEvent, render, screen } from "@testing-library/react";      // line 2: add `fireEvent`
import type { Arena, DepEdge, TaskNode } from "../types";                // line 5: add both types
```

then, immediately after `import arenaFixture from "../fixtures/arena.json";`:
```ts
import * as api from "../api";

// After P4f the board imports `herdAction` from ../api — stub the module so a
// jsdom mount never shells out. Safe for the P4e tests below: neither ../store
// nor ../lib/dag imports ../api, and `herdAction` is the board's only ../api use.
vi.mock("../api", () => ({
  herdAction: vi.fn(async () => ({ ok: true, code: 0, stdout: "", stderr: "" })),
}));
```

Leave lines 3, 4, 6, 8 (`ObjectiveBoard`, `useGui`, `arenaFixture`, `const base`) and the entire existing `describe` untouched. Do **not** add a top-level `beforeEach`.

**Step 1b — append this new sibling describe at end of file** (eleven tests; the last five close spec §4d's `Esc` / empty-canvas exits and spec §6's "dims self/dup/terminal" — they need **no** new imports and **no** new helpers, reusing this describe's own `node()`/`seed()` and `beforeEach`. The two exit tests bind to Step 3 items **(4b)** and **(4c)**; the three dimming tests assert behaviour items (4)/(5) already ship but never asserted):**
```tsx
describe("ObjectiveBoard prereq editing (P4f)", () => {
  const node = (id: string, over: Partial<TaskNode> = {}): TaskNode => ({
    id, title: id, assignee: null, target_role: null, status: "queued",
    ready: true, blocked_by: [], gate_held: false, awaiting_answer: false, stranded: false, ...over,
  });
  const seed = (tasks: TaskNode[], dep_edges: DepEdge[] = []) =>
    useGui.setState({
      arena: { ...base, board: [{ key: "queued", label: "Queued", color: "#888", tasks }], dep_edges },
    });

  beforeEach(() => {
    useGui.getState().reset();
    vi.mocked(api.herdAction).mockClear();
    vi.mocked(api.herdAction).mockResolvedValue({ ok: true, code: 0, stdout: "", stderr: "" });
  });

  it("adds a prerequisite via click-two-nodes and fires task_block", () => {
    seed([node("A"), node("B")]);
    render(<ObjectiveBoard />);
    fireEvent.click(screen.getByText("A"));                                  // select A -> edit rail
    fireEvent.click(screen.getByRole("button", { name: /prerequisite/i }));   // arm pick-mode
    fireEvent.click(screen.getByText("B"));                                  // pick B as prereq
    expect(api.herdAction).toHaveBeenCalledWith("task_block", ["A", "--after", "B"]);
  });

  it("removes a prerequisite via the X and fires task_unblock", () => {
    seed([node("A", { ready: false, blocked_by: ["B"] }), node("B")], [{ from: "B", to: "A", satisfied: false }]);
    render(<ObjectiveBoard />);
    fireEvent.click(screen.getByText("A"));                                  // select A -> rail lists B
    fireEvent.click(screen.getByRole("button", { name: /remove B/i }));
    expect(api.herdAction).toHaveBeenCalledWith("task_unblock", ["A", "--after", "B"]);
  });

  it("does not offer edit controls on a non-queued node", () => {
    seed([node("A", { status: "claimed", assignee: "w1" })]);
    render(<ObjectiveBoard />);
    fireEvent.click(screen.getByText("A"));
    expect(screen.queryByRole("button", { name: /prerequisite/i })).toBeNull();
    expect(screen.getByText(/read-only once claimed/i)).toBeInTheDocument();
  });

  it("does not offer an ineligible pick and surfaces the store's refusal", async () => {
    // A already depends on B, so B-after-A would cycle: A must be inert in pick-mode.
    seed([node("A", { ready: false, blocked_by: ["B"] }), node("B")], [{ from: "B", to: "A", satisfied: false }]);
    const { container } = render(<ObjectiveBoard />);
    fireEvent.click(screen.getByText("B"));                                  // select B
    fireEvent.click(screen.getByRole("button", { name: /prerequisite/i }));   // arm pick-mode
    expect(container.querySelector(".dag-node[data-id='A'].inelig")).toBeTruthy();
    fireEvent.click(screen.getByText("A"));                                  // ineligible -> no call
    expect(api.herdAction).not.toHaveBeenCalled();
  });

  it("surfaces the store's refusal text when the funnel refuses", async () => {
    vi.mocked(api.herdAction).mockResolvedValueOnce({
      ok: false, code: 1, stdout: "",
      stderr: "Error: that edge would create a dependency cycle: A → B → A\n",
    });
    seed([node("A"), node("B")]);
    render(<ObjectiveBoard />);
    fireEvent.click(screen.getByText("A"));
    fireEvent.click(screen.getByRole("button", { name: /prerequisite/i }));
    fireEvent.click(screen.getByText("B"));
    expect(await screen.findByText(/dependency cycle/i)).toBeInTheDocument();
  });

  it("surfaces an IPC rejection instead of failing silently", async () => {
    vi.mocked(api.herdAction).mockRejectedValueOnce(new Error("Couldn't find the drover CLI"));
    seed([node("A"), node("B")]);
    render(<ObjectiveBoard />);
    fireEvent.click(screen.getByText("A"));
    fireEvent.click(screen.getByRole("button", { name: /prerequisite/i }));
    fireEvent.click(screen.getByText("B"));
    expect(await screen.findByText(/find the drover CLI/i)).toBeInTheDocument();
  });

  it("never offers the selected node itself as its own prerequisite", () => {
    seed([node("A"), node("B")]);
    const { container } = render(<ObjectiveBoard />);
    fireEvent.click(screen.getByText("A"));
    fireEvent.click(screen.getByRole("button", { name: /prerequisite/i }));
    // The dependent carries the edit rail, so it stays BRIGHT rather than
    // `.inelig` — `.dag-node.inelig` is `pointer-events:none`, which would make
    // its own ✕ / `+ prerequisite` unclickable and trap the operator in
    // pick-mode. Its honest ineligibility (spec §4d "self") is that clicking it
    // fires no self-edge; it just leaves pick-mode.
    expect(container.querySelector(".dag-node[data-id='A'].inelig")).toBeNull();
    fireEvent.click(screen.getByText("A"));
    expect(api.herdAction).not.toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: /pick a prerequisite/i })).toBeNull();
  });

  it("dims a node that is already a prerequisite and refuses the pick", () => {
    // A already depends on B: re-offering B is the store's `AlreadyPresent`
    // no-op, so pick-mode must not offer it. C is unrelated -> stays eligible,
    // which proves the dimming discriminates instead of blanking the board.
    seed([node("A", { ready: false, blocked_by: ["B"] }), node("B"), node("C")],
      [{ from: "B", to: "A", satisfied: false }]);
    const { container } = render(<ObjectiveBoard />);
    fireEvent.click(screen.getByText("A"));
    fireEvent.click(screen.getByRole("button", { name: /prerequisite/i }));
    expect(container.querySelector(".dag-node[data-id='B'].inelig")).toBeTruthy();
    expect(container.querySelector(".dag-node[data-id='C'].inelig")).toBeNull();
    fireEvent.click(container.querySelector(".dag-node[data-id='B']") as HTMLElement);
    expect(api.herdAction).not.toHaveBeenCalled();
  });

  it("dims terminal (done/cancelled) nodes in pick-mode and refuses the pick", () => {
    seed([node("A"), node("D", { status: "done", ready: false }),
      node("X", { status: "cancelled", ready: false }), node("C")]);
    const { container } = render(<ObjectiveBoard />);
    fireEvent.click(screen.getByText("A"));
    fireEvent.click(screen.getByRole("button", { name: /prerequisite/i }));
    expect(container.querySelector(".dag-node[data-id='D'].inelig")).toBeTruthy();
    expect(container.querySelector(".dag-node[data-id='X'].inelig")).toBeTruthy();
    expect(container.querySelector(".dag-node[data-id='C'].inelig")).toBeNull();
    fireEvent.click(screen.getByText("D"));
    expect(api.herdAction).not.toHaveBeenCalled();
  });

  it("exits pick-mode on Esc, keeping the selection (spec §4d)", () => {
    seed([node("A"), node("B"), node("C", { status: "done", ready: false })]);
    const { container } = render(<ObjectiveBoard />);
    fireEvent.click(screen.getByText("A"));
    fireEvent.click(screen.getByRole("button", { name: /prerequisite/i }));
    expect(screen.getByRole("button", { name: /pick a prerequisite/i })).toBeInTheDocument();
    expect(container.querySelector(".dag-node[data-id='C'].inelig")).toBeTruthy();
    fireEvent.keyDown(document, { key: "Escape" });
    // Toggle label reverts and every `.inelig` dim lifts; A stays selected so the
    // rail is still there to act on.
    expect(screen.getByRole("button", { name: "+ prerequisite" })).toBeInTheDocument();
    expect(container.querySelector(".dag-node.inelig")).toBeNull();
    expect(container.querySelector(".dag-node[data-id='A'].sel")).toBeTruthy();
    fireEvent.click(screen.getByText("B")); // a plain re-select now, not a pick
    expect(api.herdAction).not.toHaveBeenCalled();
  });

  it("exits pick-mode and clears the selection on an empty-canvas click (spec §4d)", () => {
    seed([node("A"), node("B")]);
    const { container } = render(<ObjectiveBoard />);
    fireEvent.click(screen.getByText("A"));
    fireEvent.click(screen.getByRole("button", { name: /prerequisite/i }));
    expect(screen.getByRole("button", { name: /pick a prerequisite/i })).toBeInTheDocument();
    fireEvent.click(container.querySelector(".dag") as HTMLElement); // bare canvas
    // Pick-mode AND the selection drop, so the rail closes entirely.
    expect(container.querySelector(".dn-edit")).toBeNull();
    expect(container.querySelector(".dag-node.sel")).toBeNull();
    expect(container.querySelector(".dag-node.inelig")).toBeNull();
    expect(api.herdAction).not.toHaveBeenCalled();
  });
});
```

> **Why "self" is asserted as never-a-pick-target rather than as a dim** (the one place the tests read
> spec §4d's letter loosely, flagged deliberately): §4d lists `self` among the nodes that "dim + become
> non-clickable". It must **not** be — the selected node **is** the edit rail's anchor and
> `.dag-node.inelig` carries `pointer-events: none` (item (7)'s CSS), so dimming self would make its
> own `✕` / `+ prerequisite` unclickable and trap the operator in pick-mode with no way out. Item (5)'s
> guard (`picking && selected !== n.id && !pickable`) therefore excludes self on purpose; self's honest
> ineligibility is `eligiblePrereq`'s first line plus the node `onClick`'s `n.id !== selected` guard, so
> clicking it fires no self-edge and simply leaves pick-mode. The test asserts that, not a dim that must
> not exist. Step 6's live-smoke beat 2 is worded to match.

- [ ] **Step 2: Run the tests to verify they fail**

Run (from `gui/ui`): `npx vitest run src/components/ObjectiveBoard.test.tsx 2>&1 | tail -25`
Expected: FAIL — but **precisely**: the run must report **14 tests collected — the 3 P4e PASS and the 11 new FAIL**. Ten of the eleven fail on `Unable to find an accessible element with the role "button" and name /prerequisite/i` (the rail does not exist yet, and they all arm pick-mode through that button). The eleventh, `does not offer edit controls on a non-queued node`, fails on a **different** message — `Unable to find an element with the text: /read-only once claimed/i` — because its first assertion (`queryByRole(…) === null`) passes trivially before the rail exists; what is missing is the read-only rail. A `SyntaxError` / "Identifier 'render' has already been declared" / "it is not defined" means the header edits are wrong — fix them, do **not** delete the P4e tests.

- [ ] **Step 3: Implement the edit rail + pick-mode**

Eight edits to `gui/ui/src/components/ObjectiveBoard.tsx` — items (1)-(6) have a byte-exact verified reference copy (`…/scratchpad/verified/ObjectiveBoard.tsx`) and items **(4b)**/**(4c)** were added on top of it and re-verified (14/14 in this file, 161/161 full suite, `tsc --noEmit` exit 0, `npm run build` exit 0) — then one append to `gui/ui/src/theme.css` as item **(7)**.

**Every line number in this step names the file as it stands BEFORE any of these eight edits** (the shipped P4e board, 87 lines). Earlier items shift the later ones' numbers, so anchor each block on the **quoted content** shown with it and treat the number as a locator, not a coordinate.

**(1)** replace line 8 in place, then replace line 10 and add a line. Line 8 is currently `import { useMemo, useState, type CSSProperties } from "react";` and must gain `useEffect` for item (4b)'s hook:
```tsx
import { useEffect, useMemo, useState, type CSSProperties } from "react";
```
```tsx
import { layoutDag, wouldCycle } from "../lib/dag";
import { herdAction } from "../api";
```

**(2)** after line 24 (`const [selected, …]`) add:
```tsx
  const [picking, setPicking] = useState(false);
  const [editErr, setEditErr] = useState<string | null>(null);
```

**(3)** after line 26 (`const nodes = …`) add (all hooks stay above the `nodes.length === 0` early return):
```tsx
  const selNode = useMemo(() => nodes.find((n) => n.id === selected) ?? null, [nodes, selected]);
  const selPrereqs = useMemo(
    () => (selNode ? depEdges.filter((e) => e.to === selNode.id).map((e) => e.from) : []),
    [depEdges, selNode],
  );
  const editable = selNode?.status === "queued";
```

**(4)** immediately before `if (nodes.length === 0) {` add:
```tsx
  // Fire an edge edit through the existing herd_action funnel, then rely on the
  // snapshot watcher (no optimistic domain mutation, N04). `herd_action` returns
  // Result<ActionOutcome, String>, so it REJECTS on a non-allow-listed verb, an
  // unresolvable drover CLI or no open workspace — guard both arms exactly like
  // Deck.tsx:87-89 / Deck.tsx:276-285, or the operator sees a silent no-op.
  async function edit(verb: "task_block" | "task_unblock", prereq: string) {
    if (!selNode) return;
    const dependent = selNode.id;
    setEditErr(null);
    setPicking(false);
    try {
      const r = await herdAction(verb, [dependent, "--after", prereq]);
      if (!r.ok) {
        // The honest refusal text comes from the store via the CLI's stderr
        // ("…would create a dependency cycle", "is already claimed", …).
        // `main()` returns anyhow::Result, so line 1 is prefixed "Error:".
        const first = (r.stderr ?? "").trim().split("\n")[0].replace(/^error:\s*/i, "");
        setEditErr(first || `exit ${r.code}`);
      }
    } catch (e) {
      setEditErr(e instanceof Error ? e.message : String(e));
    }
  }

  // Which nodes pick-mode may offer as a prerequisite. Deliberate layer split:
  // the store ALLOWS a `done` prereq (satisfied-from-birth); the board also hides
  // done/cancelled so pick-mode never offers a pointless or refused edge. Rust
  // stays authoritative for legality — this only narrows what we surface.
  function eligiblePrereq(candidate: string): boolean {
    if (!selNode || candidate === selNode.id) return false;
    if (selPrereqs.includes(candidate)) return false;
    const t = nodes.find((n) => n.id === candidate);
    if (t && (t.status === "done" || t.status === "cancelled")) return false;
    return !wouldCycle(depEdges, selNode.id, candidate);
  }
```

**(4b)** spec §4d's **`Esc` exit**. Insert the hook below between these two real, adjacent regions — i.e. immediately after `eligiblePrereq`'s closing brace (the last line item (4) added) and immediately before `if (nodes.length === 0) {`:
```
    return !wouldCycle(depEdges, selNode.id, candidate);
  }
                       <<< INSERT (blank line, then the hook) HERE >>>
  if (nodes.length === 0) {
```
Placement is load-bearing for the same reason item (4)'s is — **all hooks stay above the early return**, or an empty board crashes React with "Rendered fewer hooks than expected". A `window` listener, not an element `onKeyDown`: the DAG nodes are plain `div`s with no `tabIndex`, so nothing inside the board can hold focus or receive a key event (this is also the house pattern — `ConfirmModal.tsx:15-16`, `TopNav.tsx:33-35`, `LoadoutEditor.tsx:55-56`, `SquadGrid.tsx:53-54`, `Hud.tsx:65-68`). Bound **only while `picking`** so the board never swallows Escape for the rest of the app; flipping `picking` false tears the listener down through the normal cleanup path. No conflict audit debt: `App.tsx:172/190` mounts the Arena and the HUD **conditionally**, so `Hud.tsx:65`'s Escape listener is not attached while the board is on screen, and `App.tsx`'s own key switch has no `Escape` case. No `isTypingTarget` guard (unlike `Hud.tsx:65`) — the Arena renders no text input and cancelling an armed pick is benign, not navigation; add the guard if a text field ever lands in the Arena column.
```tsx
  // Spec §4d: `Esc` exits pick-mode. A window listener, not an element
  // `onKeyDown`: the nodes are plain divs with no `tabIndex`, so nothing inside
  // the DAG can hold focus or receive a key event. Bound ONLY while `picking` so
  // the board never swallows Escape for the rest of the app, and torn down on
  // unmount / when picking clears. Declared ABOVE the `nodes.length === 0` early
  // return — hooks must never be conditional.
  useEffect(() => {
    if (!picking) return;
    const onKey = (ev: KeyboardEvent) => {
      if (ev.key === "Escape") {
        setPicking(false);
        setEditErr(null);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [picking]);
```

**(4c)** spec §4d's **empty-canvas exit**. This one edits the main `return` block's DAG container, which sits *above* the node map item (5) patches, so do it before (5). Replace the **one-line** opening tag only — the three real, adjacent lines today are:
```
    <div className="scroller" id="board">
      <div className="dag" style={{ width, height, position: "relative" }}>
        <svg className="dag-edges" viewBox={`0 0 ${width} ${height}`} width={width} height={height}>
```
Replace the **middle** line with the multi-line opening tag below; its final `>` closes the tag. The `<svg>`, the `{positioned.map(…)}` node list and the container's closing `</div>` are all **untouched**.
```tsx
      <div
        className="dag"
        style={{ width, height, position: "relative" }}
        onClick={(ev) => {
          // Spec §4d: an empty-canvas click exits pick-mode. `ev.target ===
          // ev.currentTarget` is the honest "landed on the canvas" test here:
          // every node is an absolutely-positioned CHILD and `.dag-edges` is
          // `pointer-events:none` (theme.css:1568), so this element is only ever
          // the target when the click hit bare canvas. A node click (or the
          // rail's `stopPropagation`) reports the node as `target` and is ignored,
          // leaving its own handler the only one that acts. Also drops the
          // selection so the edit rail closes with pick-mode.
          if (ev.target !== ev.currentTarget) return;
          setPicking(false);
          setEditErr(null);
          setSelected(null);
        }}
      >
```
> `ev.target === ev.currentTarget` is **exact**, not approximate, because of two real pre-existing CSS
> facts: `.dag-edges { position:absolute; inset:0; pointer-events:none }` (`theme.css:1568`, P4e) means
> the full-bleed SVG never becomes a click target, so bare canvas really does land on `.dag` itself;
> and `.dag-node { position:absolute; … }` (`theme.css:1572`) makes every node a **child** of `.dag`, so
> a node click always reports the node (or its `.dn-title`/`.dn-meta`/badge) as `target` and the gate
> returns early. It cannot break item (5)/(6): the node `onClick` keeps sole ownership of node clicks
> and the rail's `ev.stopPropagation()` means the `✕` / `+ prerequisite` clicks never reach this
> handler — all four pre-existing Task 7 tests pass unchanged, which is the regression proof. **No CSS
> is needed for either exit**: they only flip `picking`/`selected`, which lifts `.dag-node.inelig`,
> unmounts `.dn-edit` and drops `.sel` through rules item (7) already adds. Note the two exits
> deliberately differ on `selected`: the canvas click clears **both** (an empty-canvas click is the
> operator saying "nothing", so the rail must close), `Esc` clears **only** `picking` so one stray
> keypress does not cost the operator their selection. Both behaviours are asserted in Step 1b.

**(5)** replace line 57 (`const on = …`) with:
```tsx
          // In pick-mode an ELIGIBLE candidate must stay bright: `on` alone dims
          // every non-selected node, which would make pick-mode read as a dead
          // board and leave `.inelig` indistinguishable.
          const pickable = picking && selected !== n.id && eligiblePrereq(n.id);
          const on = selected == null || selected === n.id || pickable;
```
and replace **lines 63-65** — the `className` template literal (`:63`), `style={style}` (`:64`) and the `onClick` (`:65`) — with the block below, which re-supplies all three. Do **not** read this as "63 and 65 only": `style={style}` is inside the replacement, so leaving line 64 in place duplicates the `style` prop.
```tsx
              className={
                `dag-node ${stateClass(n)}` +
                (selected === n.id ? " sel" : "") +
                (picking && selected !== n.id && !pickable ? " inelig" : "") +
                (on ? "" : " dim")
              }
              style={style}
              onClick={() => {
                if (picking && selected != null && n.id !== selected) {
                  if (pickable) void edit("task_block", n.id);
                  return;
                }
                setPicking(false);
                setEditErr(null);
                setSelected((cur) => (cur === n.id ? null : n.id));
              }}
```

**(6)** after the `.dn-badges` `</div>` (line 80), still inside the node `div`, add:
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
                  ) : (
                    <span className="dn-ro">prereqs are read-only once {n.status}</span>
                  )}
                  {editErr ? <span className="ederr">{editErr}</span> : null}
                </div>
              ) : null}
```

> Note the deliberate layer split: the store (Task 1) *allows* a `done` prereq (satisfied-from-birth); the board's `eligiblePrereq` additionally hides `done`/`cancelled` targets so pick-mode never offers a pointless or refused edge. The store stays authoritative for legality; the UI just declines to surface non-useful picks. This is intentional, not a contradiction.

**(7) `gui/ui/src/theme.css` — append this to the END of the file** (after line 1591, `.badge.b-ready`). Verbatim, including the leading blank line; byte-exact verified reference copy: `…/scratchpad/verified/theme.css`:
```css

/* P4f — post-hoc prereq editing: the selected node's edit rail + pick-mode.
   The rail is `position:absolute; top:100%` INSIDE the node so it is anchored to
   it (spec §4d) WITHOUT growing the node box — nodes are absolutely positioned on
   a fixed 74px row stride (dag.ts ROW_H), so an in-flow rail would be painted
   over by the next row's node (later in DOM, same z-index:1) and its ✕ / +
   buttons would be unclickable. `.dag-node.sel` gets a z-index so the rail paints
   above its neighbours; `width:max-content` escapes the 150px node width. */
.dag-node.sel { z-index: 6; }
.dn-edit { position: absolute; top: 100%; left: -1px; margin-top: 4px; z-index: 2;
  display: flex; flex-wrap: wrap; align-items: center; gap: 5px; width: max-content;
  min-width: 100%; max-width: 240px; box-sizing: border-box; padding: 5px 7px;
  border-radius: 8px; background: var(--panel-solid, #0c1220);
  border: 1px solid var(--line2, rgba(148,163,184,.26)); cursor: default; }
.dn-prereqs { display: flex; flex-wrap: wrap; gap: 4px; }
.pchip { display: inline-flex; align-items: center; gap: 3px; font-size: 9.5px; letter-spacing: .03em;
  padding: 1px 5px; border-radius: 9px; border: 1px solid var(--line2, rgba(148,163,184,.26));
  color: var(--dim, #94a3b8); }
.pchip button { background: none; border: none; padding: 0 1px; line-height: 1; cursor: pointer;
  font-size: 9.5px; color: var(--danger, #f87171); }
.addprereq { background: none; cursor: pointer; font-family: var(--mono, monospace); font-size: 9.5px;
  padding: 1px 6px; border-radius: 9px; border: 1px dashed var(--cyan, #22d3ee); color: var(--cyan, #22d3ee); }
.dn-ro { font-size: 9.5px; color: var(--ghost, #72839a); }
.ederr { font-size: 9.5px; color: var(--danger, #f87171); width: 100%; }
/* Must be `.dag-node.inelig` and must come AFTER .dag-node.dim (:1575),
   .st-done (:1577, opacity .8) and .st-cancel (:1581, opacity .55) — equal
   specificity, later wins. A bare `.inelig` (0,1,0) loses to all three. */
.dag-node.inelig { opacity: .16; pointer-events: none; }
```
Use `--danger`, never `--red` (no such token). All tokens used are real `:root` properties (`theme.css:11-34`).

- [ ] **Step 4: Run the tests to verify they pass**

Run (from `gui/ui`): `npx vitest run src/components/ObjectiveBoard.test.tsx 2>&1 | tail -25`
Expected: **PASS (14 tests)** — the 3 shipped P4e `target_role badge` tests plus the 11 new P4f ones. Anything less than 14 collected means a P4e test was destroyed; restore it.

- [ ] **Step 5: Typecheck (unpiped)**

```bash
(cd gui/ui && npx tsc --noEmit)
```
Expected: silent, exit 0. Run `tsc` **unpiped** (M15) — piping into `tail` inside a `&&` chain takes `tail`'s exit status, so `tsc` stops enforcing.

- [ ] **Step 6: Live smoke — the jsdom blind spot (MANDATORY, do not skip)**

**Lead decision (grounding Open Question 1):** the edit-rail placement is **ACCEPTED** as spec-verbatim §4d "anchored to it" — `position:absolute; top:100%` inside the node with `.dag-node.sel { z-index: 6 }`, **not** a footer rail under the whole DAG. This step exists because jsdom can verify **none** of the accepted design: `fireEvent` does no hit-testing (a rail painted over by the next row's node still "clicks" green), jsdom computes no cascade (the bright/dim pick-mode split is invisible to it), and the refusal path is mocked. Every prior slice's live smoke caught a real CSS gap the green gate passed (P3c `.dockhead`, P3b custom-role, P4e).

```bash
(cd gui/ui && npm run dev)   # Vite on :1420 — Task 5's ALLOWED rows must already be committed
```
Open the **Arena** tab and confirm all four by hand:
1. **The rail is genuinely clickable, not painted over.** Select a `queued` node that has a sibling **directly below it** (same column, next row — the fixed 74px `ROW_H` stride in `dag.ts:9` is where the overlap lives). A prereq chip's `✕` and the `+ prerequisite` button must both respond to a real mouse click.
2. **Pick-mode's bright/dim split reads correctly.** Arm `+ prerequisite`: eligible targets stay **bright**, and so does **the selected node itself** — it carries the rail, so dimming it would make its own `✕` / `+ prerequisite` unclickable (`.dag-node.inelig` is `pointer-events:none`) and trap you in pick-mode. The *ineligible* ones — an existing prereq, a would-cycle target, `done`/`cancelled` — go **dim and inert**. A dead-looking board, a dimmed-and-unclickable selected node, or the illegal picks rendering brightest all mean `pickable`/`.dag-node.inelig` did not land (I7).
3. **A refused edge surfaces the store's real message.** Force one out-of-band: with pick-mode armed on `A`, run `drover task cancel <A>` in a second terminal, then click the target before the next snapshot lands (the client mirror is one tick stale by design). The rail must show the store's own stderr line (`task <A> is already cancelled; prerequisites only affect queued tasks`) — never a generic string, never nothing.
4. **Both pick-mode exits (§4d), the one thing jsdom cannot judge.** Arm `+ prerequisite`, press **`Esc`** → the toggle reverts to `+ prerequisite`, every dim lifts, and the node **stays selected with its rail up**. Re-arm, then click **bare canvas** between two nodes → pick-mode *and* the selection drop, closing the rail. Confirm `Esc` did not also navigate the view away — the listener is bound only while `picking` and the HUD's own Escape handler is unmounted on this tab, but only a live press proves it.

- [ ] **Step 7: Commit**

```bash
git add gui/ui/src/components/ObjectiveBoard.tsx gui/ui/src/components/ObjectiveBoard.test.tsx gui/ui/src/theme.css
git commit -m "feat(p4f): ObjectiveBoard edit rail + click-two-nodes prereq editing via herd_action

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```
Stage those three paths **explicitly** — `theme.css` is mandatory (Step 3 item **(7)** lives there) and `git add gui/ui/src` would stage the whole source tree (M8).

---

### Task 8: Version bump v0.15.0 + green gate

**Files:**
- Modify: `Cargo.toml` (`version = "0.15.0"`), `gui/src-tauri/Cargo.toml` (`version = "0.15.0"`),
  `gui/ui/package.json` (`"version": "0.15.0"`).
- Modify: `tests/cli.rs` — the version-pin test `version_and_dependency_surface_pinned`
  (`tests/cli.rs:2758`). **This file MUST be in the bump commit** — the v0.14.0 bump `f7fcb53`
  and the v0.13.0 bump `3c0d1b2` each carried `tests/cli.rs | 6 +++---` for exactly this reason.
- Modify: `gui/src-tauri/tauri.conf.json:4` (`"0.11.0"` — stale since P4b-2),
  `gui/ui/package-lock.json:3,9` (`"0.12.0"` — stale since P4c). Nothing pins either; bumping
  is zero-risk release hygiene.
- Create: `docs/dep-editing.md`; Modify: `docs/dep-render.md`, `README.md` (see Step 2b).
- Commit but do not hand-edit: `Cargo.lock`, `gui/src-tauri/Cargo.lock` (gate.sh:6 / :11 rewrite them).
- Do NOT touch `CHANGELOG.md` (stops at `## [0.11.0]`; its 0.10.0-era claims are accurate as history).
- `HANDOFF.md` lives at `/Users/gestas/Prototypes/agent-orchestrator/HANDOFF.md` — OUTSIDE this
  repo and not version-controlled. Never create `drover/HANDOFF.md`, never `git add` it.

**Interfaces:** none (release task).

- [ ] **Step 1: Locate every version surface (the pin test is known — do NOT use a `| head` grep)**

```bash
grep -n '0\.14\.0' tests/cli.rs Cargo.toml gui/src-tauri/Cargo.toml gui/ui/package.json
grep -n -m2 '"version"' gui/ui/package-lock.json gui/src-tauri/tauri.conf.json
```
Expected (6 lines): `gui/src-tauri/Cargo.toml:3`, `tests/cli.rs:2761`, `tests/cli.rs:2762`, `tests/cli.rs:2772`, `gui/ui/package.json:4`, `Cargo.toml:3`. Then (3 lines): `gui/src-tauri/tauri.conf.json:4` = `"0.11.0"`, `gui/ui/package-lock.json:3` and `:9` = `"0.12.0"`. Use `-m2` (per-file cap), never `| head` — grep's file emission order is not the argument order, so a global `head` can silently hide a surface. `version_and_dependency_surface_pinned` also pins the exact dependency set (`tests/cli.rs:2809-2825`), so it goes red if any P4f task added a crate — P4f adds none.

- [ ] **Step 2: Bump all five surfaces + the pin test**

Set `version = "0.15.0"` in `Cargo.toml:3` and `gui/src-tauri/Cargo.toml:3`. Bump npm with the tool that rewrites both files: `npm --prefix gui/ui version 0.15.0 --no-git-tag-version`. Set `gui/src-tauri/tauri.conf.json:4` to `  "version": "0.15.0",`. Then in `tests/cli.rs`:
- `:2761` `        "0.14.0",` → `        "0.15.0",`
- `:2762` `"P4e ships as v0.14.0 (DSURF-N01) — bump [package] version in Cargo.toml"` → `"P4f ships as v0.15.0 — bump [package] version in Cargo.toml"`
- `:2772` `        "0.14.0",` → `        "0.15.0",`
- optional (M14): refresh the stale doc comment at `:2741` ("P4b-2 ships as v0.11.0") to P4f/v0.15.0.
Leave the pinned dependency list at `:2809-2821` unchanged.
Re-verify: `grep -n '0\.14\.0' Cargo.toml gui/src-tauri/Cargo.toml gui/ui/package.json tests/cli.rs` must return **nothing**.

- [ ] **Step 2b: Docs — `docs/dep-editing.md` + the two docs P4f falsifies**

No task in this plan touched `docs/` and P4f makes a shipped doc lie (I11): `docs/dep-render.md:35` says the DAG is "read-only visualization" and names *this* slice as the one that may add inline actions. The per-slice topic doc is also the live convention for the last three bumps (`f7fcb53` → `docs/dep-render.md`, `3c0d1b2` → `docs/clarification.md`, `1715013` → `docs/dispatch.md`). `CHANGELOG.md` is deliberately **NOT** touched here — it stops at `## [0.11.0]` and a separate lead decision on backfilling it is pending.

**(a) Create `docs/dep-editing.md`:**

````markdown
# Post-hoc dependency editing (P4f)

Until v0.15.0 a task's prerequisites were fixed at birth — `drover task create … --after <ids>` was
the only way to say "wait for that one." Since v0.15.0 the operator can **reshape the plan while it
runs**, from the CLI or from the ObjectiveBoard.

Readiness is **computed, never cached**: `task ready`, `claim`'s refusal, and the dispatcher's frontier
are all live `NOT EXISTS` queries over `task_deps` joined to `tasks.status`, read fresh every
scheduling tick. An added or removed edge is therefore honored on the **next tick** — no scheduler
change, nothing to invalidate.

## CLI

```
drover task block   <task_id> --after <prereq,prereq,…>   # add prerequisite edge(s)
drover task unblock <task_id> --after <prereq,prereq,…>   # remove prerequisite edge(s)
```

Edge direction matches `task create --after` exactly: `block A --after B` means **A waits until B is
done**. `--after` is comma-separated and may be repeated; passing none is an error (`pass at least one
prerequisite: --after <id,...>`). Both are supervisor verbs — no agent, no session token, no lease.

Each edge reports whether anything actually changed:

| Outcome | Line |
|---------|------|
| edge added | `Blocked A on B` |
| edge already present | `A already blocked on B` |
| edge removed | `Unblocked A from B` |
| edge wasn't there | `A was not blocked on B` |

Re-adding an existing edge and removing an absent one are **not** errors — each reports the no-op and
emits no event, so the board and scripts can fire without first checking store state.

## What is refused

Every rule is enforced in the store, **inside the write lock**, before anything is written: a refused
edit leaves the database unchanged and exits non-zero.

`task block` refuses:

| Refusal | Message |
|---------|---------|
| either id unknown | `task A does not exist` |
| self-edge | `a task cannot depend on itself (A)` |
| A is not `queued` | `task A is already claimed; prerequisites only affect queued tasks` |
| the prerequisite is `cancelled` | `cannot depend on cancelled task B` |
| the edge would close a cycle | `that edge would create a dependency cycle: A → B → A` (the refusal names the whole offending path, so a transitive one reads `C → A → B → C`) |

`task unblock` enforces only the first and third on `A` — removing an edge can neither create a cycle
nor strand anything, and a prerequisite id that was never there is a no-op, not an error.

**Why queued-only.** Prerequisites gate exactly one transition, `queued` → dispatch. Adding or
removing a prereq on a `claimed`/`review`/`done`/`cancelled` task cannot withhold or advance it, so
allowing the edit would put a lie on the board.

**Why cancelled prerequisites are refused.** A `cancelled` task can never reach `done`, so the edge
would strand A forever. A **`done`** prerequisite is allowed — it is a satisfied-from-birth edge that
documents intent.

**Why cycles must be checked at all.** P4b-1 made cycles impossible only *by construction*:
`task create --after` can reference only already-existing tasks. Post-hoc editing removes that
guarantee, so the check is mandatory rather than decorative.

## Chronicle

Operator edits get their own verbs, distinct from the automatic one, so the chronicle reads truthfully
about *who* changed the graph:

| Event | Chronicle | Meaning |
|-------|-----------|---------|
| `task_blocked` | `BLOCKED` (amber) | an operator added a prerequisite (`blocked on B`) |
| `task_dep_removed` | `EDGE −` (cyan) | an operator removed one (`dep on B removed`) |
| `task_unblocked` | (P4b-1) | **automatic** — the last prerequisite completed; the task is now ready |

## On the ObjectiveBoard

Click a node to select it. A selected **queued** node grows an **edit rail**:

- every current prerequisite is a chip with an `✕` — click it to remove that edge (`task unblock`);
- `[+ prerequisite]` arms **pick-mode**: click a second node to add that edge (`task block`).

In pick-mode the eligible targets stay bright and the ineligible ones dim and stop responding — an
existing prerequisite, one that would close a cycle, and terminal (`done`/`cancelled`) nodes. The
selected node itself stays bright, because it carries the rail you are working from; it simply cannot be
picked as its own prerequisite. Pick-mode is left by pressing **`Esc`** (the selection stays, rail up),
clicking **empty canvas** (selection clears too, rail closes), clicking the selected node again, or
clicking its rail's `+`.

A selected node that is **not** `queued` shows the same rail **read-only** (chips, no `✕`, no `+`) —
honest about what the engine would refuse.

Every board edit shells out to the CLI above through the existing `herd_action` funnel and the store
re-validates it; the board then re-renders from the next snapshot, so an edge appears only once the
engine has accepted it. There are no optimistic edges, and a refusal surfaces the store's own message.
The client-side cycle check exists solely to dim illegal picks — **Rust is authoritative**.
See [docs/dep-render.md](dep-render.md) for how the DAG itself is laid out and coloured.
````

**(b) In `docs/dep-render.md`, replace lines 35-38** (the body of `## Acting on the board`, keeping the heading) with:
```markdown
Since v0.15.0 the DAG is **editable**. Click a node to select it; a selected **queued** node grows an
edit rail — `✕` on a prerequisite chip removes that edge, `[+ prerequisite]` then a click on a second
node adds one. Only `queued` tasks are editable (a prerequisite cannot withhold or advance a
claimed/done/cancelled task, so their rail is read-only). Gates and questions are still cleared from
the Command Deck's trays — approve/hold a gate, or answer a question in the clarification tray; on the
next snapshot the node's badge clears. Full reference: **[docs/dep-editing.md](dep-editing.md)**.
```

**(c) In `README.md`, replace lines 431-433.** The list has been stale since P3c — `gate approve`/`gate hold`/`dispatch mode` landed in P4c and `reply` in P4d (see `ALLOWED`, `gui/src-tauri/src/main.rs:531-548`) — so bring the whole enumeration true:
```markdown
allow-listed set of token-free supervisor verbs (`goal set`/`goal done`, `plan`,
`create`, `prompt`, `nudge`, `respawn`, `task requeue`/`task cancel`,
`task block`/`task unblock`, `gate approve`/`gate hold`, `dispatch mode`, `reply`,
`leave`, `up [--fresh]`) — never `send`/`receive` or `task claim`/`done`/`pass`/`fail` —
```

**Sanity check before Step 3:** `grep -n "read-only visualization" docs/*.md README.md` must return nothing, and the README verb list must match `ALLOWED` one-for-one. Scope it to `docs/*.md` — a recursive `grep -rn … docs/` can **never** return nothing: it permanently hits `docs/superpowers/plans/2026-07-24-p4e-dep-render.md:5` (P4e's own goal line, correct as history) and this plan's own prose, so it would read as a failed check forever. Verified: with `docs/*.md`, the only current hit is `docs/dep-render.md:35`, i.e. exactly the line (b) replaces.

- [ ] **Step 3: Run the full gate** (use a 600 s timeout; the bump invalidates the crate in both target dirs)

```bash
./gate.sh 2>&1 | tail -60
```
Expected GREEN, in gate.sh's real order — all **ten** checks: `cargo test --features telemetry` → `cargo clippy --all-targets --features telemetry -- -D warnings` → `cargo fmt --check` → `cargo build --no-default-features --features cli,tui` → **`cargo build --no-default-features`** (lib-alone — the only check proving the new store code compiles with zero features, which matters because `gui/src-tauri` uses `default-features = false`) → gui crate `cargo test` / `clippy -D warnings` / `fmt --check` **from inside `gui/src-tauri`** (gate.sh:11-13 already do this) → `npm test` (vitest) → `npm run build` (`tsc --noEmit && vite build`) → `GATE GREEN`.
**Bash tool:** pass `timeout: 600000` (M10) — the bump invalidates the crate in **both** target dirs, so this is a near-cold rebuild plus two full Tauri-crate builds and the default 120 s reads as a hang. `tail -60`, not `-30`: a `cargo test` failure summary is longer than 30 lines.

- [ ] **Step 4: Commit the bump**

```bash
git add Cargo.toml Cargo.lock tests/cli.rs \
        gui/ui/package.json gui/ui/package-lock.json \
        gui/src-tauri/Cargo.toml gui/src-tauri/Cargo.lock gui/src-tauri/tauri.conf.json \
        docs/dep-editing.md docs/dep-render.md README.md
git commit -m "chore(p4f): bump v0.15.0 + dep-editing doc + green gate

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
git status --short
```
`git status --short` **MUST print nothing.** Any leftover modified file means the bump commit is incomplete — Step 5's `git checkout master` will abort on it, and stashing or discarding to get past that abort is what tags a release on a red gate. Fix the commit, never the tree.

- [ ] **Step 5: (post-review) merge, verify, THEN tag**

After the whole-branch spec-verbatim 4-lens review passes and the gate is green on the bump commit:
```bash
git checkout master
git merge --no-ff p4f-task-block -m "Merge P4f: post-hoc dependency editing / task block (v0.15.0)"
./gate.sh 2>&1 | tail -60        # must be GREEN on the MERGE COMMIT
git tag -a v0.15.0 -m "P4f: post-hoc task dependency editing + ObjectiveBoard edge editing"
```
Tag the **verified** merge — `git rev-list -n1 v0.14.0` = `128a47a` = the P4e merge commit, so this is the established practice. Then update `/Users/gestas/Prototypes/agent-orchestrator/HANDOFF.md` + memory.

---

## Self-Review

**Spec coverage** (each spec section → task):
- §4a store `add_task_dep`/`remove_task_dep` + cycle guard, **the refusal naming the offending path (D4)** → **Tasks 1, 2** (`dep_cycle_path` + the two named-chain assertions) ✓
- §4b CLI `task block`/`unblock` → **Task 4** ✓
- §4c GUI funnel `ALLOWED` rows → **Task 5** ✓; §4c's "the caller re-snapshots" is satisfied by the independent watcher, **not** by a new call — see the note under Task 7's Interfaces ✓
- §4d GUI edit rail + pick-mode + `wouldCycle` → **Tasks 6, 7** ✓, including both pick-mode exits (`Esc` = Step 3 item (4b), empty-canvas click = item (4c)). §4d's "self dims" is implemented as *never-a-pick-target* rather than a dim, deliberately and with the reason recorded under Task 7 Step 1b — dimming the rail's own anchor would make its `✕`/`+` unclickable ✓
- §4e chronicle verbs → **Task 3** ✓
- §5 data honesty (store authoritative, UI mirror) → enforced in Tasks 1/2 (guards) + Task 7 (note on the layer split) ✓
- §6 testing → every task is TDD; readiness-flip, cycle, self, missing-**both-sides**, non-queued
  (block AND unblock), cancelled, idempotent, no-op covered at the store (Tasks 1-2); multi-prereq
  (comma-delimited `--after`) + **every** error message with non-zero exit at the CLI (Task 4); the
  unlisted-verb `None` case at the funnel (Task 5); pick-mode eligibility dimming for **all four**
  classes — self, already-a-prereq, would-cycle, terminal (`done`/`cancelled`) — plus both §4d exits and
  the read-only rail on a non-queued node at the board (Task 7, 11 tests) ✓
- §7 out-of-scope (drag-connect, claimed-task edits, new view, VOX) → not implemented ✓
- §8 execution / v0.15.0 → **Task 8** ✓

**Placeholder scan:** none. Task 4's harness is pinned to `tests/cli.rs`'s existing 1-arg
`drover(dir)` builder; Task 7's CSS is given verbatim (Step 3 item **(7)**, appended to `theme.css`).

**Type consistency:** `AddDepOutcome{Added,AlreadyPresent}` / `RemoveDepOutcome{Removed,NotPresent}` defined in Task 1/2, consumed by the same names in Task 4. `dep_cycle_path(&self, task_id, depends_on_id) -> Result<Option<Vec<String>>>` is private to `impl Store` and called only from `add_task_dep` (Task 1) — no other task references it. `wouldCycle(edges, dependent, prereq) -> boolean` defined Task 6, called as `wouldCycle(depEdges, selNode.id, candidate)` in Task 7; it is a **separate symbol** from `dep_cycle_path` with a deliberately different return type (the client dims, Rust names the path). `herdAction(verb, args)` matches `api.ts:116`. `DepEdge{from,to,satisfied}` (`types.ts:110-114`) and `TaskNode` (`types.ts:95-106`) fields match. Verb keys `task_block`/`task_unblock` consistent across Tasks 4 (CLI), 5 (funnel), 7 (TS call).

**Note for the executor:** the pre-flight grounding pass has **already been run and folded in** (see the first blockquote under Tech Stack) — as on P4d, it caught 3 blockers a careful plan missed, plus 11 importants and 16 minors. A **second, spec-fidelity pass** then closed two clauses the grounded plan still under-delivered (D4's named cycle path; §4d's `Esc` / empty-canvas exits) and fixed the remaining mechanical hazards — see the second blockquote. Do not re-derive the snippets above; every one of them was compiled or executed and is verified byte-exact, including `dep_cycle_path`, `add_task_dep`, Task 1's cycle test, and Task 7's items (4b)/(4c) plus its five new tests. Do verify anything you touch that neither pass covered, and treat the live-smoke beat (Task 7 Step 6, now **four** beats) as non-optional.
