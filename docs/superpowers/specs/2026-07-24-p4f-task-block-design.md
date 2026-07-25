# P4f — Post-hoc Dependency Editing (`task block`) + ObjectiveBoard Edge Editing — Design

- **Slice:** P4f (follows P4e GUI dep-render, v0.14.0)
- **Target version:** v0.15.0
- **Date:** 2026-07-24
- **Status:** DESIGN — approved in brainstorm, pending spec review → plan
- **Grounding:** inline survey of the P4b-1 dep engine (`store.rs`), the CLI `TaskCommand` surface
  (`main.rs`), the P4c/P4d `herd_action` write funnel (`gui/src-tauri/src/main.rs`), and the P4e
  node-click select seam (`ObjectiveBoard.tsx`). The one product/UX call — the GUI edit interaction —
  was steered to **click-two-nodes on the canvas** (delegated; Albert picked the recommendation).

---

## 1. Problem

P4e shipped a **read-only** dependency DAG on the ObjectiveBoard: you can *see* the compiled plan —
edges, readiness, blockers — but you cannot *edit* it. The only way to express a dependency is
`drover task create ... --after <ids>` at task **birth** (`main.rs:270`, `create_task_with_deps`
`main.rs:1396`). Once a task exists, its prerequisite edges are frozen: there is no
`add_task_dep`/`remove_task_dep` in the store, no `task block`/`unblock` CLI verb, and the
ObjectiveBoard's node-click seam (`ObjectiveBoard.tsx:24,65` — `selected` state + `onClick`) carries
no actions. P4e's own design (D3) named this the flexibility seam "a later slice hangs inline actions
[on]"; this is that slice.

Steering — drover's thesis — means the operator can **reshape the plan as it runs**: "hold this task
until the schema lands," "this no longer needs that." Today that requires cancelling and re-creating
a task. This slice makes the DAG the operator just gained the ability to *see* into one they can
*edit*, from the same board.

## 2. The core reframe (why it's cheap & the seam is emergent)

**Readiness is computed, not stored** — `ready_tasks` (`store.rs:1645`), `dispatchable_tasks`
(`store.rs:1667`), `task_ready`/`task_blockers`/`unsatisfied_deps` (`store.rs:1618-1641`) are all SQL
`NOT EXISTS` over `task_deps` joined live to `tasks.status`, read fresh every scheduling tick. There
is "no cache to drift." Therefore **readiness *computation* needs no change: an edited edge is honored
by every read projection on the next tick, with no new engine state** — the same "emergent" property
that made P4d and P4e clean. Every readiness *read* already returns the right answer the instant a row
appears in or leaves `task_deps`.

But **every readiness-consuming WRITE must re-validate readiness under its own lock**, because P4f is
the first writer in drover's history that can make an already-**ready** task **un-ready**. Live SQL is
free for a projection and worthless for a decision: a write that reads readiness in one statement and
acts on it in another has a window a `task block` can commit inside. Re-check it *in the same
transaction that acts on it*.

> **Amended 2026-07-25 after the whole-branch review.** This section originally read: "an edited edge
> is honored on the next tick with **zero engine/scheduler changes**." That claim was wrong — the
> implementation did not deviate from it, it faithfully implemented it — and it was over-broad by
> exactly one word: *scheduler*. It produced three of the review's five Important-or-worse findings,
> because three consumers of readiness were built on its monotonicity and several carried a code
> comment naming that monotonicity as the reason they omitted a lock:
>
> - **`claim_task`** (CRITICAL) — read `unsatisfied_deps` in autocommit, then ran an UPDATE with no
>   dependency predicate, justified verbatim by "readiness is monotonic-once-true." A `task block`
>   committing in between let a **blocked task reach `claimed`** — the state D2 declares impossible —
>   reproduced at 340/400 and 400/400 in two independent two-process races. Now takes its own
>   `ImmediateTx` and re-asserts readiness inside the guarded UPDATE.
> - **`dispatch_ready`** (IMPORTANT) — its CAS guarded the task side and the agent side but not
>   readiness, so a task blocked after `dispatchable_tasks` read the frontier was dispatched anyway
>   (assignee set, a real assign message sent, a false `task_dispatch` chronicle line). Now carries the
>   same `NOT EXISTS` clause; rowcount 0 falls into the existing lost-race path.
> - **the momentum/backlog counts** (`pinned_queued_count`/`task_counts`, consumed by
>   `momentum_pass`) — not readiness-filtered, so a deliberately-held task read as claimable backlog:
>   the drover prodded the orchestrator to "assign or re-assign" work `claim_task` refuses, and that
>   same row failed the review arm's `queued == 0` gate, silencing the prod to the one party who could
>   release the hold. Now counted through `ready_queued_count`/`pinned_ready_queued_count`.
>
> The seam really is emergent for reads. It is not emergent for writes, and no per-task verification
> can catch that, because each task was correct against its brief.

So the slice is purely additive on four already-proven seams:

### Already built (reused verbatim)
- **The dep engine + live readiness** (P4b-1): `task_deps`/`task_dependents`/`all_task_deps`
  (`store.rs:1574-1613`), the readiness predicates above, and a **bounded cycle-safe walk** with a
  visited set (`store.rs:2047-2058`) — the exact primitive the new cycle guard needs.
- **The event/chronicle path**: `INSERT INTO events (ts, kind, agent, task_id, detail)` (the
  `task_unblocked` emit at `store.rs:1818`) → `event_label(kind)` in `snapshot.rs:180` maps a kind to
  a `(LABEL, css-class)` chronicle entry. New verbs are one match arm each.
- **The GUI write funnel** (P4c/P4d): `const ALLOWED: &[(&str, &[&str])]` in
  `gui/src-tauri/src/main.rs:531` maps a verb key → a `drover` argv prefix (`gate_approve`,
  `gate_hold`, `reply`); `lookup_allowed` (`:551`) gates it. Writes **shell out to the CLI**, no new
  Tauri command, no optimistic update, **re-snapshot after**.
- **The node-click select seam** (P4e): `ObjectiveBoard.tsx` `selected` state (`:24`) + per-node
  `onClick` toggle (`:65`), plus the `tracks.ts` bezier edge engine and the `dep_edges` DTO already on
  the wire.

## 3. Decisions

The GUI edit interaction (D3) is the one steered call; the rest are delegated design calls.

| # | Decision | Choice | Rationale |
|---|----------|--------|-----------|
| D1 | Direction of the edge | **`block A --after B` inserts `(task_id=A, depends_on_id=B)`** | Mirrors `task create --after` exactly (`main.rs:268`): "A is blocked until B is done." Same column semantics `all_task_deps`/`task_ready` already read. Zero new mental model. |
| D2 | **Which task states are editable** | **Both `block` and `unblock` require `A` to be `queued`** | Readiness gates only the `queued`→dispatch transition. Adding/removing a prereq on a `claimed`/`review`/`done`/`cancelled` task cannot withhold or advance it — so allowing it would be a **lie** on the board. Refuse with `"task A is already <status>; prerequisites only affect queued tasks."` Symmetric and honest. |
| D3 | GUI edit interaction | **Click-two-nodes on the canvas** (steered) | Rides the P4e select seam with **no drag/drop hit-testing**: click a node → edit rail; `[+ prerequisite]` arms pick-mode; click a second node → edge draws. DAG-native, highest narrative payoff, lowest new-interaction risk. Chosen over an inspector-dropdown (functional but undersells the DAG). |
| D4 | Cycle safety | **Refuse any edge whose insertion would close a cycle** | Post-hoc editing *can* create cycles — P4b-1 made them impossible only *by construction* (create can reference only pre-existing tasks). The new `add_task_dep` refuses if `B` can already reach `A` via `depends_on` edges (reuses the bounded cycle-safe walk); the error names the offending path. Client mirrors this to dim illegal picks; **Rust is the source of truth**. |
| D5 | Cancelled-prereq guard | **Refuse `block A --after B` when `B` is `cancelled`** | A `cancelled` prereq can never become `done`, so the edge would permanently strand `A` — a footgun with no legitimate use. Every other `B` state is allowed: a `done` `B` is a satisfied-from-birth edge (fine, documents intent); a `queued`/`claimed`/`review` `B` is a normal pending prereq. |
| D6 | Idempotency & no-op | **Add is idempotent; remove of an absent edge is a no-op** | Re-adding an existing edge returns `AlreadyPresent` (not an error); removing an edge that isn't there returns `NotPresent`. Both report honestly instead of erroring — the GUI can fire without pre-checking exact store state, and the CLI is scriptable. |
| D7 | Chronicle verbs | **New `task_blocked` + `task_dep_removed`, distinct from `task_unblocked`** | `task_unblocked` (`store.rs:1818`) is the *automatic* "last prereq completed → newly ready" event. Operator edits are a different fact and get their own verbs, so the chronicle reads truthfully about *who* changed the graph. No new VOX chime (YAGNI). |
| D8 | Surface | **Both the CLI (`task block`/`unblock`) and the ObjectiveBoard** | The CLI verb is the engine seam (token-free operator verb, like `gate`/`dispatch`); the board is the payoff. The CLI is also what the GUI funnel shells out to — one write path, tested once at the store, once at the CLI, once at the funnel map. |

## 4. Genuinely-new work

### 4a. Store — `src/store.rs`
Two new methods + one shared guard, modeled on the existing `create_task_with_deps` insert
(`store.rs:1420,1543`) and the `pass_task` event emit (`store.rs:1818`):

```rust
pub enum AddDepOutcome { Added, AlreadyPresent }
pub enum RemoveDepOutcome { Removed, NotPresent }

/// Add prerequisite `depends_on_id` to `task_id` (A depends on B). Operator verb — no agent.
pub fn add_task_dep(&self, task_id: &str, depends_on_id: &str) -> Result<AddDepOutcome>;
/// Remove prerequisite `depends_on_id` from `task_id`.
pub fn remove_task_dep(&self, task_id: &str, depends_on_id: &str) -> Result<RemoveDepOutcome>;
```

`add_task_dep` validates **in order** (each a distinct error): (1) `task_id` and `depends_on_id` both
exist (`require_task`); (2) not self (`A != B`); (3) `A.status == queued` (D2); (4) `B.status !=
cancelled` (D5); (5) **no cycle** — refuse if `B` reaches `A` (D4); then `INSERT OR IGNORE` and, on a
real insert, `INSERT INTO events (... 'task_blocked' ..., detail = "blocked on {B}")`; return
`Added`/`AlreadyPresent` by rows-changed. `remove_task_dep` validates `A` exists and `A.status ==
queued` (D2), then `DELETE FROM task_deps WHERE task_id=A AND depends_on_id=B`; on a real delete emit
`'task_dep_removed'` (detail `"dep on {B} removed"`); return `Removed`/`NotPresent`.

The cycle guard is a small private helper `dep_would_cycle(&self, task_id, depends_on_id)` — a
reachability walk from `depends_on_id` over `depends_on` edges looking for `task_id`, bounded by a
visited set (the `store.rs:2047` pattern). Legacy-db safe: if `!task_deps_table_exists`, these methods
still `CREATE TABLE IF NOT EXISTS`-backed (the table is created at open for a writable db, so writes
never hit the missing-table path — RO-legacy dbs are never written).

### 4b. CLI — `src/main.rs`
Two arms on `TaskCommand` (`main.rs:246`), mirroring `Create`'s `--after` (`main.rs:268`):

```
drover task block   <task_id> --after <prereq,prereq,...>
drover task unblock <task_id> --after <prereq,prereq,...>
```

Each iterates the `after` ids, calls the store method, and prints a per-edge line
(`Blocked T3 on T0`, `T3 already blocked on T0`, `Unblocked T3 from T0`, `T3 was not blocked on T0`).
A store error (missing task / self / non-queued / cancelled-prereq / cycle) prints the message and
exits non-zero. Both are supervisor verbs — no `agent` arg, no lease.

### 4c. GUI write funnel — `gui/src-tauri/src/main.rs`
Two rows on `ALLOWED` (`:531`) + their `lookup_allowed` mapping:
```rust
("task_block",   &["task", "block"]),
("task_unblock", &["task", "unblock"]),
```
The webview invokes the existing `herd_action` command with verb `task_block`/`task_unblock` and args
`[task_id, "--after", prereq]`; it shells out `drover task block <id> --after <prereq>` and the caller
re-snapshots (the P4c/P4d pattern — no new Tauri command, no optimistic update).

### 4d. GUI interaction — `gui/ui/src/components/ObjectiveBoard.tsx` (+ a pure helper)
- **Edit rail.** When a node is `selected` **and** `queued`, render a small rail anchored to it: each
  current prerequisite (from `dep_edges` where `to === node.id`) as a chip with an `✕` (→
  `task_unblock`), plus a `[+ prerequisite]` button. A non-`queued` selected node shows the same rail
  **read-only** (chips, no `✕`/`+`) — honest about D2.
- **Pick-mode.** `[+ prerequisite]` arms pick-mode: eligible target nodes highlight; ineligible ones
  dim + become non-clickable — **self**, **already-a-prereq**, **would-cycle**, **terminal
  (done/cancelled)**. Clicking an eligible node fires `task_block <A> --after <B>` → re-snapshot → the
  edge draws via `tracks.ts`. `Esc` or an empty-canvas click exits pick-mode.
- **`wouldCycle(edges, from, to)`** — a pure TS helper (reachability over `dep_edges`, visited-set,
  cycle-safe) in a small module, used only to dim illegal picks for instant feedback. **The Rust
  guard (D4) remains authoritative**; a stale snapshot that lets an illegal pick through is refused by
  the funnel → toast. Defense in depth.

### 4e. Chronicle — `src/snapshot.rs`
Two `event_label` arms (`:180`), using only the **existing** palette (`v-cyan`/`v-amber`/`v-green`/
`v-red`/`v-dim`): `"task_blocked" => ("BLOCKED", "v-amber")` (a new constraint → amber caution, like
`gate_held`/`dispatch_strand`) and `"task_dep_removed" => ("EDGE −", "v-cyan")` (an operator edit →
informational cyan, like `task_dispatch`). **Not** `v-dim` — that is the `PULSE` fallback and would
make an edit read as noise. These are chronicle entries, not pulses — like `task_unblocked`.

## 5. Data honesty
State stays authoritative in Rust: the store enforces every rule (existence, self, queued-only, cycle,
cancelled-prereq) and is the only writer of `task_deps`. The client's `wouldCycle`/eligibility dimming
is a *convenience* mirror for instant UX, never a substitute — every GUI edit round-trips the CLI and
is re-validated by the store, then re-projected from a fresh snapshot. No optimistic edge appears that
the engine did not accept.

## 6. Testing (TDD)
- **Store** (`store.rs` tests): add happy path (edge + `task_blocked` event); remove happy path (edge
  gone + `task_dep_removed`); **live readiness flip** (add → `task_ready`=false → prereq `done` →
  true; remove the sole prereq → ready); cycle refusal (direct A↔B and transitive A→B→C then
  `block B --after ... ` closing to A); self-edge refusal; missing-task refusal (both sides);
  non-`queued` refusal (block *and* unblock on a claimed task); cancelled-prereq refusal; idempotent
  add (`AlreadyPresent`, one event only); remove-absent no-op (`NotPresent`, no event).
- **CLI** (`tests/`): `task block`/`unblock` success lines, multi-prereq, and each error message +
  non-zero exit.
- **GUI funnel** (`gui/src-tauri` tests): `lookup_allowed("task_block")`/`("task_unblock")` map to the
  right argv; an unlisted verb still returns `None`.
- **TS** (vitest): `wouldCycle` — direct, transitive, and no-cycle cases + self; edit rail renders a
  node's prereqs; pick-mode eligibility dims self/dup/cycle/terminal; `✕` and eligible-click fire the
  right `herd_action` verb+args (mocked `invoke`); non-`queued` node → read-only rail.

## 7. Out of scope (YAGNI)
- **Drag-to-connect** edges — click-two-nodes is the first cut; drag is a later polish on the same seam.
- Editing prereqs of **claimed/in-progress** tasks (D2 refuses — the edge would be a lie).
- Reordering / priority / assignee editing on the board — separate concerns.
- Bulk or templated edge editing.
- Any **new view** — stays on the ObjectiveBoard (Arena tab).
- A VOX chime for edits (chronicle entry suffices).

## 8. Execution
The proven P4 Workflow pipeline (as P4d/P4e shipped): pre-flight grounding (verify every plan snippet
vs. source, catch blockers pre-code) → TDD tasks, each impl(sonnet)→opus-verify→fix → whole-branch
spec-verbatim 4-lens review → `./gate.sh` GREEN, **gate the version-bump commit before merging** →
merge `--no-ff`, tag **v0.15.0**. Per the P4e lesson, either keep the gate-baseline-before-review step
or have per-task Rust verifiers run `clippy -D warnings` + `fmt --check` (per-task `cargo test` runs
neither). `gui/src-tauri` is a standalone crate — run its tests from inside it.
