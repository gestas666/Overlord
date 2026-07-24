# P4e — GUI Dep-Render (ObjectiveBoard DAG) — Design

- **Slice:** P4e (follows P4d clarification Q&A, v0.13.0)
- **Target version:** v0.14.0
- **Date:** 2026-07-24
- **Status:** DESIGN — approved in brainstorm, pending spec review → plan
- **Grounding:** 3-reader survey workflow (`wf_ce298844-9d1`) mapped the engine data model, the GUI render layer, and the deferred-scope history. The **representation was chosen live via the visual companion** (the Drawn DAG over badges-on-kanban / both-toggle).

---

## 1. Problem

The P4b-1 compiler produces a **task dependency DAG** — `task_deps` edges, computed readiness
(`task_ready`), blocker sets — and P4b-2/P4c/P4d layered gates, dispatch, and clarification-holds
on top. **None of the dependency or readiness structure reaches the GUI.** The `ObjectiveBoard`
(`gui/ui/src/components/ObjectiveBoard.tsx`) is a flat 5-lane kanban showing only a task's title +
owner/`⇢role` chip; `Snapshot::load` (`src/snapshot.rs:49`) never calls a single dep/readiness
accessor, and `TaskNodeDto` (`gui/src-tauri/src/dto.rs:160`) carries only `{id, title, assignee,
target_role}`. Gates and clarifications render only as Deck side-trays, never joined onto the tasks
they concern.

Steering — drover's thesis — requires **seeing the compiled plan**: what depends on what, what is
ready, and where a blocker (unmet prereq, held gate, open question, poison-park) stalls a cascade.
This slice renders that graph on the ObjectiveBoard.

## 2. The core reframe (why the seam is the slice)

**The engine is already complete and cycle-safe — no engine work is needed to READ it.** Everything
already exists: `task_deps(task_id, depends_on_id)` (`store.rs:278`), `task_ready` (monotonic —
ready iff every prereq is `TASK_DONE`, "no cache to drift", `store.rs:1600`), `task_deps` /
`task_dependents` / `unsatisfied_deps` / `task_blockers` (`store.rs:1562-1607`), `ready_tasks` /
`dispatchable_tasks`, and a `task_unblocked` event on pass (`store.rs:1779`). The **only** surface
that renders any of it today is the CLI.

So the slice is an **additive read-projection** — the exact pattern P4c (DSURF-F01/F02) and P4d
proved: populate new read-only projections in `Snapshot::load` (the one place holding `&store`),
copy them through `build_arena_dto` (which holds **no** Store handle) onto enriched DTOs, mirror the
TS contract, and rework one component. Readiness is always-recomputable structural state (not
window-bounded like P4c's strand/parked alerts), so it is projected fresh each snapshot — the
"durable-recompute" growth seam. **Everything visual is downstream of, and blocked on, this seam.**

### Already built (reused verbatim)
- The whole dep/readiness engine API above (P4b-1) — read-only, cycle-safe.
- **Association data already crossing the IPC:** `GateDto.task_id` (`dto.rs:275`) and
  `QuestionDto.item_id` (`dto.rs:284`) — a gate-held / awaiting-answer badge joins onto a node with
  **no new engine plumbing**.
- The **bezier edge engine**: `gui/ui/src/lib/tracks.ts` (`routePath` cubic-bezier builder,
  selection dim/highlight) — edge *drawing* is reused; only its agent-centric node layout is replaced.
- The additive-Snapshot-projection + legacy-db tolerance discipline (`target_role_projection`
  `store.rs:399`, `answered_at_projection`, DSURF-N05 degrade-to-empty).
- The single arena atom (`store.ts` `useGui`/`applySnapshot`), typed wire contract (`types.ts`),
  golden fixture (`fixtures/arena.json`).

## 3. Decisions (locked)

The three product calls were steered by the operator (Albert); the rest are delegated design calls.

| # | Decision | Choice | Rationale |
|---|----------|--------|-----------|
| D1 | Scope | **Broad — the unified blocker node** | Every task-blocker state lands on one board node: blocked-by-prereq, gate-held, awaiting-clarification, stranded/parked. The node surface is shared, so folding the P4c stranded/parked and P4d clarification-hold badges (both explicitly deferred *to this slice*) in now avoids reworking the node per follow-up. Cheap because gate→task and question→item associations already cross the IPC. |
| D2 | Representation | **Drawn dependency DAG** (chosen live via the visual companion) | Actually renders the dependency structure — you see the whole compiled plan and where a blocker cascades. Reuses the `tracks.ts` bezier engine. Chosen over badges-on-kanban (topology only textual) and both-toggle (over-scope). |
| D3 | Interaction | **Read-only visualization + inspect, with a flexibility seam** | Delegated call — highest value + optimal flexibility. Ships the full "render deps" payoff at lowest risk, respects the current Arena=read / Deck=write split (writes stay in the proven gate/reply trays), and the node-click seam can carry the existing `herd_action` verbs later with zero teardown. Hard-committing to a heavy actionable graph now would be the *inflexible* move. |
| D4 | Layout compute | **State in Rust, placement in JS** | The *state* (ready/blocked/gate/awaiting/parked) is authoritative → computed in Rust and sent (data honesty). The *placement* (node x/y) is presentation → a pure `layoutDag` pass in the webview. Keeps the Rust seam a pure data projection; lets layout iterate without backend rebuilds; avoids bloating the DTO with coordinates. |
| D5 | Edge shape | **Explicit `dep_edges` list + per-node `blocked_by`** | The full edge list draws every arrow (satisfied ones **faded**, so the whole plan shape *and* the blocked frontier are visible); `blocked_by` (unsatisfied prereqs only) drives the `BLOCKED ×n` badge. Both are cheap one-pass projections. |
| D6 | Surface | **The ObjectiveBoard (Arena tab) becomes the DAG** | Where every deferral pointed ("the ObjectiveBoard rework"). A zero-edge DAG is a readable node grid, so the DAG *subsumes* today's flat board — no separate kanban, no toggle (D2). NOT the HUD (agent-topology graph, different node space) and NOT a new view. |

## 4. Genuinely-new work

### 4a. Rust read seam — `src/snapshot.rs` `Snapshot::load`
Two additive projections onto `Snapshot`, each **degrade-to-empty** on a store error (DSURF-N05):
- **`dep_edges: Vec<DepEdge>`** — one `SELECT task_id, depends_on_id FROM task_deps`. In
  `task_deps(task_id, depends_on_id)`, `task_id` is the **dependent** and `depends_on_id` is the
  **prereq**. The DAG arrow points prereq → dependent ("must finish before"), so map each row to
  **`from = depends_on_id` (prereq, arrow tail), `to = task_id` (dependent, arrow head),
  `satisfied = from is TASK_DONE`** (prereq met → edge fades). This matches the approved mockup
  (`db-migrate → auth-api`). **Legacy-db tolerant:** a pre-v0.10 db has no `task_deps` table — probe
  (as `target_role`/`answered_at` are probed) and return empty rather than erroring on a read-only handle.
- **Per-task state** joined onto the task list: `ready` (from `task_ready`), `blocked_by:
  Vec<String>` (unsatisfied prereqs, from `unsatisfied_deps`), and the three orthogonal holds
  derived from data already loaded for the snapshot — `gate_held` (this task id ∈ `open_gates`
  task_ids), `awaiting_answer` (this task id ∈ `open_questions` item_ids), `stranded` (the P4c
  event-derived strand/park alert for this task).

### 4b. DTO seam — `gui/src-tauri/src/dto.rs` `build_arena_dto` (no Store handle)
- Enrich **`TaskNodeDto`**: add `status: String`, `ready: bool`, `blocked_by: Vec<String>`,
  `gate_held: bool`, `awaiting_answer: bool`, `stranded: bool`. (Keep `id, title, assignee,
  target_role`.) `id` is the task id — the future action key.
- New **`DepEdgeDto { from: String, to: String, satisfied: bool }`** + **`ArenaDto.dep_edges:
  Vec<DepEdgeDto>`**, projected from `snap.dep_edges`. Plain snake_case serde (no rename).
- **Chronicle:** map `task_unblocked` to a real verb in `event_label`/`event_severity`
  (`snapshot.rs`) and `verb_of` (`dto.rs`) instead of the dim PULSE fallback.
- Add the compile-guard fields to `test_support::empty_arena` + `fixture_snapshot`; **regenerate the
  golden `fixtures/arena.json`**.

### 4c. TS contract — `gui/ui/src/types.ts`
- Enrich `TaskNode` to mirror `TaskNodeDto`; add `interface DepEdge { from, to, satisfied }` and
  `Arena.dep_edges: DepEdge[]`.

### 4d. Webview render — `gui/ui/src/components/ObjectiveBoard.tsx` (reworked)
- **`layoutDag(nodes, edges)`** — a pure function: layer each task by longest-prereq-chain depth
  (topological), x by layer, y spread within layer; returns node positions + edge endpoints.
  Unit-testable in isolation. (Defensive against the theoretically-impossible cycle: a visited-set
  bounds the depth walk.)
- **Edges** drawn via `lib/tracks.ts` `routePath`; **faded** when `satisfied`, solid-dim when not.
- **Nodes** per the approved companion mockup: **primary state** drives border/color, one per node,
  combining lifecycle status + readiness with priority **`done` (terminal) → `in-progress`
  (claimed/review) → `ready` (queued, deps met) → `blocked` (queued, deps unmet)** (this is why
  `TaskNodeDto` carries both `status` and `ready`). **Secondary hold pills** stack (`⛓ GATE-HELD`,
  `❓ AWAITING`, `⚠ PARKED`, `✕ BLOCKED ×n`) — color carries the primary state, pills carry the
  orthogonal holds, so a node can honestly show *blocked ×1 + awaiting* at once. Owner/`⇢role` chip retained.
- **Interaction:** clicking a node selects it and opens the existing inspector (the current selection
  seam). This onClick is the single **flexibility seam** where inline `herd_action` verbs drop in
  later — nothing on the graph writes this slice.
- **Degradation:** no deps among tasks → nodes lay out as a readable grid (a zero-edge DAG *is* a
  board); zero tasks → the existing empty state; pre-v0.10 read-only db → empty `dep_edges`,
  `ready=true`, no badges (honest).

## 5. End-to-end flow
1. The orchestrator compiles a backlog item into tasks + `task_deps` (P4b-1).
2. Each tick's `Snapshot::load` projects `dep_edges` + per-task `{ready, blocked_by, gate_held,
   awaiting_answer, stranded}` (degrade-to-empty on error; empty on a legacy db).
3. `build_arena_dto` copies them onto the enriched `TaskNodeDto` + `ArenaDto.dep_edges`; the watcher
   pushes the snapshot; `useGui` stores it.
4. `ObjectiveBoard` runs `layoutDag`, draws faded/solid edges and the state-colored nodes with their
   stacked hold pills. The operator sees the whole plan, the ready frontier, and every blocker.
5. To act, the operator uses the Deck's existing gate/reply trays (unchanged); on the next snapshot
   the node's badge clears. `task_unblocked` shows a real chronicle verb when a task goes ready.

## 6. Out of scope (YAGNI)
- **Edge editing** — adding/removing deps from the GUI (`drover task block --after`) is a separate
  deferred CLI slice. The DAG is pure visualization.
- **Inline node actions** — approve/answer *on the graph*; this slice ships only the read-only seam
  that makes them additive later (D3).
- **A kanban / DAG toggle** — the DAG subsumes the flat board (D6).
- **The DAG on the HUD or a new view** — it stays the ObjectiveBoard (D6).
- **Sending layout coordinates from Rust** — placement is a JS concern (D4).

## 7. Risks (from grounding)
- **Legacy read-only db (no `task_deps` table):** a handle over a pre-v0.10 db must not error —
  probe the table and degrade `dep_edges`/state to empty, exactly the `target_role_projection`
  discipline. *(Must-have; the DSURF-N01 landmine class.)*
- **DAG legibility at scale:** a very large task graph could render dense. Layered layout + faded
  satisfied edges keep the common case readable; extreme-scale polish (collapse/focus) is a future
  concern, not this cut. *(Accepted.)*
- **Data honesty:** only x/y placement is computed in JS; all *state* is projected from Rust. No
  readiness/blocked derivation in the webview. *(Enforced by D4.)*
- **Stale read-only handle:** the watcher's `Store` handle must post-date the v0.10 migration so it
  sees `task_deps` (same class as P4d's `answered_at` handle note).
- **Cycle defense:** edges are created only newer→older at task-create time (P4b-1 proved cycles
  impossible-by-construction), but `layoutDag`'s depth walk still carries a visited-set guard.

## 8. Acceptance criteria
- `Snapshot`/`ArenaDto` carry `dep_edges` (`{from,to,satisfied}`) and per-node `{status, ready,
  blocked_by[], gate_held, awaiting_answer, stranded}`; a legacy db with no `task_deps` table
  degrades every one of them to empty/false without erroring on a read-only handle (**test**).
- `TaskNodeDto` ⇄ TS `TaskNode` ⇄ golden `arena.json` are field-consistent (snake_case, no rename);
  the golden fixture is regenerated and its currency test passes.
- The `ObjectiveBoard` renders the DAG: nodes positioned by `layoutDag`, edges drawn (satisfied
  faded), each node showing its primary-state color and **all** applicable hold pills; a node with
  multiple simultaneous holds shows all of them (**vitest**).
- Degradations render, never break: no-deps → node grid; zero tasks → empty state; empty
  `dep_edges` → nodes with no edges (**vitest**).
- `task_unblocked` shows a real chronicle verb (not PULSE).
- Clicking a node selects/inspects it; no graph interaction performs a write this slice.
- `./gate.sh` GREEN (drover lib + CLI + telemetry + bin; gui crate; vitest; clippy `-D warnings` +
  fmt both crates; tsc + vite build). **Gate the version-bump commit BEFORE merging** (the P4c lesson).

## 9. Test plan (TDD tasks — for the plan)
1. `Snapshot::load` projects `dep_edges` with correct `satisfied` (prereq-done) flags.
2. `Snapshot::load` projects per-task `ready` + `blocked_by` (unsatisfied prereqs only) + the three
   hold flags (`gate_held`/`awaiting_answer`/`stranded`) joined from the already-loaded gate/question/alert data.
3. A legacy db (no `task_deps` table) opened read-only degrades `dep_edges`/state to empty/`ready=true`
   with no error (the projection-probe test).
4. `build_arena_dto` maps the enriched `TaskNodeDto` + `ArenaDto.dep_edges`; `empty_arena` +
   `fixture_snapshot` compile-guards; golden fixture regenerated + currency test.
5. `task_unblocked` chronicle mapping (verb + severity) in `event_label`/`verb_of`.
6. `layoutDag` pure-function test — correct layering (depth), ordering, and edge endpoints; cycle-guard.
7. `ObjectiveBoard` renders nodes + edges + stacked hold pills; a multi-hold node shows all pills;
   edge fade reflects `satisfied`.
8. `ObjectiveBoard` degradations — no-deps grid, zero-tasks empty state, empty `dep_edges`.
