<!--
P4b-1 — Task Dependencies & Ready-Scheduling — Design
Prefix: DEP-  ·  Version target: v0.10.0  ·  Branch: p4b1-task-deps (off the p4a-review-cleanup clean base)
-->

# P4b-1 — Task Dependencies & Ready-Scheduling — Design

## 1. Context

P4's goal (Albert's words): he hands the orchestrator *a plan of any rigor*, it *asks questions if needed*,
then *synthesizes it into an execution format exploiting parallel agents and tasks as far as the work allows,
without quality or reliability diminishing.* P4a shipped the **backlog** — the persistent, ordered queue that
outlives a mission and feeds the herd **through the orchestrator** (the single interface, both directions).

P4b is **the compiler**: turning an item into executed parallel work. It is large — ingest + clarification Q&A
+ dependency graph + parallel scheduling + risk tiers + gated mode — so it is sub-sliced foundation-first, as
P3/P4a were. **This spec is P4b-1: the dependency graph + ready-scheduling primitive**, the foundation
everything else layers on.

**Two decisions already settled with Albert:**

- **Input = the backlog item body (one front door).** P4a's `backlog add --file plan.md` already ingests a
  plan of any rigor as an item body, so "one door" comes for free. The compiler is the **start-time expansion**
  of an item's body into a task graph. No new ingest surface.
- **Model B — the orchestrator synthesizes.** drover supplies the *missing machinery* (a real dependency graph
  + ready-scheduling); the intelligence (prose → graph) stays the orchestrator agent's LLM job, exactly as
  drover already splits work. The `architect` role Albert deferred to "later" stays deferred.

**What the code has today (grounded):** `store.rs:222` — the `tasks` table is **flat**: `id, title, body,
created_by, assigned_to, status, priority, lease_expires_at, attempts, result_summary, review_note,
timestamps`. Lifecycle create → claim → done → pass/fail → requeue/cancel. **No dependency column, no tier
column.** The orchestrator's brief already tells it to "materialize the COMPLETE roadmap first — `drover task
create` for every step with dependencies noted" — but "noted" today means prose only; **nothing enforces it.**
P4b-1 makes it real.

## 2. Goals & non-goals

**Goals.** A task can declare prerequisites; drover computes readiness from them, refuses to let a non-ready
task be claimed, wakes the herd when a task unblocks, exposes the ready set, and cascades cancellation.
Parallelism is the existing multi-agent claim: independent branches run concurrently, dependent ones wait. The
graph is a DAG by construction (edges point newer→older), so there is no cycle to detect.

**Non-goals (deferred to later P4b slices — YAGNI).**
- Clarification Q&A (the compiler asking the human) — reuses P4a `ask`/`inbox`/`reply`; a later slice.
- Risk tiers gating autonomy.
- Gated / push-only steering modes.
- A drover-driven **auto-dispatcher** (drover assigning ready tasks to free agents). P4b-1 keeps dispatch the
  orchestrator's job, as today.
- Rewiring **backlog-item settlement** to "DAG complete." The orchestrator still runs `goal done` when the
  graph finishes, exactly as today. That later slice is where P4a review **#3** (`settle_active` bypasses the
  `clear_fields_foreign_to` seam) and **Finding 2** (a `Store` snapshot API for the operator-vs-pass race) get
  folded in. **P4b-1 does not touch `backlog.yml` or the backlog pass, so those landmines stay dormant.**
- The `architect` role / persona.

## 3. Locked decisions (settled — do NOT relitigate)

1. **Input is the backlog item body; the backlog is the single front door.**
2. **Model B**: orchestrator synthesizes; drover adds deps + ready-scheduling; intelligence stays the agent's.
3. **Readiness is computed, not stored** — no cache to drift (contrast the backlog's `META_ACTIVE_ITEM` cache).
4. **Failure is not terminal and does not cascade** — dependents of a failed task simply keep waiting; drover's
   fail→requeue lifecycle already makes failure retryable, and the orchestrator adjudicates.
5. **Cancel cascades** — the one graph traversal in the slice; prevents a stranded-forever branch.
6. **The graph is a DAG by construction — no cycle detection needed.** *(Amended during plan-writing.)* Edges
   are created ONLY at task-create time (`--after`), and `--after` names must already exist, so every edge
   points newer→older and a brand-new task has no dependents. A cycle is therefore structurally unreachable;
   rejecting one would be dead code. A future `task block <id> --after <id>` that adds edges to *existing* tasks
   would be the first thing able to form a cycle, and cycle detection is deferred with it. The readiness and
   cascade graph walks still carry a defensive visited-set so a hand-corrupted cyclic `task_deps` terminates.
7. **Dispatch stays orchestrator-driven** — drover exposes the ready set and enforces claims; it does not
   assign. (Auto-dispatch is a clean later enhancement, not this slice.)

## 4. Requirements

### Functional

- **DEP-F01** `drover task create` **shall** accept `--after <id>[,<id>…]` declaring the new task's
  prerequisites. Each id must name an existing task in the same workspace; an unknown id is refused naming the
  id (mirrors the backlog's `no_such_item` wording discipline).
- **DEP-F02** A task with prerequisites **shall** be created with its dependency edges recorded atomically with
  the task row (one transaction), so no reader observes a task whose declared edges are missing.
- **DEP-F03** drover **shall** compute a task's *readiness*: a task is **ready** iff it has no prerequisite that
  is not in a terminal-success state (`done`/passed). A task with no prerequisites is ready by definition
  (today's behaviour — full backward compatibility).
- **DEP-F04** `drover task claim` **shall** refuse a task that is not ready, with a message naming the
  unsatisfied prerequisite ids and exiting non-zero. A ready task claims exactly as today.
- **DEP-F05** When a task reaches terminal success and that unblocks one or more dependents (each dependent's
  *last* outstanding prerequisite), drover **shall** emit a `task_unblocked` chronicle event per newly-ready
  dependent, so the herd's existing loop and the GUI feed surface it.
- **DEP-F06** `drover task ready` **shall** list the currently-ready, not-yet-terminal tasks (the claimable
  set), so the orchestrator can dispatch as branches unblock.
- **DEP-F07** `drover task list` / `show` **shall** render each task's prerequisites and its blocked/ready
  state; `show` names the specific unsatisfied prerequisites of a blocked task.
- **DEP-F08** `drover task cancel <id>` **shall** transitively cancel every not-yet-terminal dependent of the
  cancelled task, emitting a `task_cancelled` event for each, in one transaction. A dependent already in a
  terminal state is left untouched.
- **DEP-F09** *(Amended — no code.)* Cycles are **structurally impossible** in this slice: `--after` names must
  already exist and edges are created only at task-create time, so the graph is a DAG by construction (see
  locked decision 6). No cycle-rejection code is written; a test asserts the DAG-by-construction property
  (a task cannot depend on one created after it), and cycle detection is deferred to the future `task block`
  verb that first makes cycles reachable.

### Non-functional

- **DEP-N01** Fully **backward-compatible**: a task created without `--after` behaves exactly as v0.9.0 — ready
  immediately, claimable, no edges. Every existing task test stays green unchanged.
- **DEP-N02** **Migration-safe**: the `task_deps` table is created by `Store::open`'s migration (like the
  P4a-era `messages.answered_at` / `agents.branch` columns); a v0.9.0 `herd.db` opens and runs with an empty
  dep set. `open_read_only` (the GUI path) tolerates its absence and never migrates (VOX-N01 / DECK-N01).
- **DEP-N03** **No new dependencies** (the P4a BACK-N08 discipline continues) — the cascade and readiness
  walks are plain graph traversals over `task_deps`, no crate added.
- **DEP-N04** **Atomic** — DEP-F02 (create+edges) and DEP-F08 (cascade cancel) each commit in one
  `ImmediateTx`; a crash mid-operation leaves the previous consistent state, never a half-built graph.
- **DEP-N05** **No self-lock / no double-write** — readiness is a query, claimed under the task row's existing
  locking; no new lock is introduced and the backlog lock (D9) is untouched.
- **DEP-N06** The readiness and cascade graph walks are **bounded** and must not recurse unboundedly on a
  malformed store — a defensive visited-set makes even a hand-corrupted cyclic `task_deps` terminate (drover
  itself never writes a cycle, per locked decision 6, so this is belt-and-braces against manual db edits).

## 5. Use cases (black-box)

- **UC-1 — Compile a two-branch plan.** Orchestrator, from an item body, creates `t-a` (no deps), then `t-b
  --after t-a`, `t-c --after t-a`, `t-d --after t-b,t-c`. `task ready` shows only `t-a`. Two workers cannot
  claim `t-b`/`t-c` yet. `t-a` passes → `task_unblocked` for `t-b` and `t-c`; both claimable and run in
  parallel. Both pass → `t-d` unblocks. Linear tail after a parallel middle — the shape the compiler exists to
  exploit.
- **UC-2 — Blocked claim is refused.** A worker assigned `t-d` runs `task claim … t-d` while `t-b` is still
  running: refused, naming `t-b`/`t-c`, exit non-zero. The worker takes a ready task instead or waits for the
  `task_unblocked` wake.
- **UC-3 — A prerequisite fails and is retried.** `t-b` fails review → requeued. `t-d` stays blocked (F04),
  nothing cascades, `t-c` and any other ready branch keep running (P1 #3). The worker redoes `t-b`; on pass,
  `t-d` unblocks. No lost work.
- **UC-4 — Cancel a branch.** Orchestrator cancels `t-a` (the plan changed). `t-b`, `t-c`, `t-d` — its
  transitive not-terminal dependents — are cancelled with events; an already-`done` sibling is untouched.
- **UC-5 — DAG by construction.** `--after` can only name tasks that already exist, so a task can never depend
  on one created after it; the newer→older edge direction makes a cycle unreachable. No user action forms one.
- **UC-6 — Legacy workspace.** A v0.9.0 `herd.db` opens; every task is depless and ready; `task create` with
  no `--after` is unchanged. `--after` becomes available after the migration adds `task_deps`.

## 6. Architecture & data flow

```
orchestrator agent (LLM)                    drover (primitives)
  reads item body (the plan) ──► drover task create --after <ids>
                                   │  DEP-F01/F02: validate ids exist,
                                   │  INSERT task + edges in one ImmediateTx
  drover task ready ◄──────────────┤  DEP-F03/F06: readiness = no unsatisfied prereq
  assigns a ready task to agent ──► drover task claim  (DEP-F04: refuse if not ready)
  agent works ─► task done/pass ──► DEP-F05: recompute dependents; emit task_unblocked
                                   │  herd loop / GUI feed wakes on the event
  (plan changed) task cancel ──────► DEP-F08: transitive cascade cancel, one tx
```

drover owns: the edge store, readiness computation, claim-enforcement, unblock events, the ready view, and
cascade cancel. The orchestrator owns: turning prose into the graph, and dispatch. Parallelism is the
pre-existing multi-agent claim — drover adds no scheduler process.

## 7. Data model

New table, created in `Store::open`'s migration block (`store.rs` ~line 222, beside `tasks`):

```sql
CREATE TABLE IF NOT EXISTS task_deps (
    task_id       TEXT NOT NULL REFERENCES tasks(id),
    depends_on_id TEXT NOT NULL REFERENCES tasks(id),
    PRIMARY KEY (task_id, depends_on_id)
);
CREATE INDEX IF NOT EXISTS idx_task_deps_dependent ON task_deps(depends_on_id);
```

`depends_on_id` indexed so "who does this task unblock?" (DEP-F05) is a keyed lookup, not a scan. Readiness of
`t` (DEP-F03) = `NOT EXISTS (SELECT 1 FROM task_deps d JOIN tasks p ON p.id = d.depends_on_id WHERE d.task_id =
t AND p.status != 'done')` — **grounded**: the lifecycle's one terminal-success state is `TASK_DONE` ("done"),
set by `pass_task` (`store.rs:1192`); `review` is intermediate, `queued`/`claimed` are in-flight, `cancelled`
never satisfies. Use the `TASK_DONE` constant, not a literal (the spec names the
concept, the plan pins the literals).

## 8. Config & security

No config. No new capability surface. The GUI write pathway (D9 verb allow-list, no writable DB handle) is
untouched — P4b-1 adds only CLI verbs and a read-only rendering of deps to the existing snapshot DTO (additive,
like P3b/P4a). `task create/cancel/claim` remain agent-and-operator CLI verbs, unchanged in trust model.

## 9. Durability & failure modes

| Condition | Behaviour |
|---|---|
| Crash between task INSERT and edge INSERT | Impossible — one `ImmediateTx` (DEP-N04); either both land or neither. |
| Prerequisite fails / is requeued | Dependents stay blocked (DEP-F04); no cascade, no lost work (D4). |
| Prerequisite cancelled | Transitive not-terminal dependents cancelled in one tx (DEP-F08). |
| `--after` unknown id | Refused at create, store unchanged (DEP-F01). |
| A cycle | Structurally impossible — edges point newer→older (DEP-F09 / locked decision 6). |
| Hand-corrupted cyclic `task_deps` (e.g. a manual edit) | Readiness/cascade terminate via the visited-set; no infinite recursion (DEP-N06). |
| Legacy `herd.db` without `task_deps` | Migration creates it empty; all tasks ready; `open_read_only` tolerant (DEP-N02). |

## 10. Command surface (new — additive, backward-compatible)

- `drover task create … [--after <id>[,<id>…]]` — declare prerequisites (DEP-F01).
- `drover task ready` — list the claimable set (DEP-F06).
- `drover task list` / `show` — now render prereqs + blocked/ready (DEP-F07).
- `drover task claim` — now refuses a non-ready task (DEP-F04); otherwise unchanged.
- `drover task cancel` — now cascades (DEP-F08); otherwise unchanged.

No verb is removed or repurposed; every existing invocation without `--after` is byte-for-byte compatible.

## 11. Testing strategy & traceability

Every requirement gets ≥1 test; concurrency and migration get dedicated ones.

- DEP-F01/F02 — create with valid `--after`; unknown id refused; edges present atomically.
- DEP-F09 — the DAG-by-construction property: `--after` naming a not-yet-existing id is refused (you cannot
  depend on a task created after you), so no cycle can form.
- DEP-F03/F04 — readiness truth table; `claim` refused-then-allowed across a prereq pass.
- DEP-F05 — `task_unblocked` emitted exactly once per newly-ready dependent, only on the *last* prereq.
- DEP-F06/F07 — `ready`/`list`/`show` render the right set and name unsatisfied prereqs.
- DEP-F08 — cascade cancels transitive dependents, spares terminal ones, one tx.
- DEP-N01 — the full existing task suite green unchanged (depless == today).
- DEP-N02 — a db built by the v0.9.0 tag binary opens, migrates `task_deps`, runs; `open_read_only` tolerates
  its absence (regression test in `store.rs`, mirroring the P4a `answered_at` fix).
- DEP-N06 — a hand-inserted cyclic `task_deps` row makes readiness/cascade terminate (no stack overflow).
- **Two-process claim race** (echoing the D9 verification method): two OS processes racing to `claim` two
  tasks that share a just-passed prerequisite — each task claimed by exactly one, no double-claim, no panic.

## 12. Module layout

- `store.rs` — `task_deps` migration; a new `create_task_with_deps(…, deps: &[String])` (validate ids + insert
  edges in the existing `ImmediateTx`) with `create_task` delegating to it with `&[]` so all six existing
  callers stay byte-for-byte unchanged; `task_deps(id)`, `task_dependents(id)`, `task_ready(id)`,
  `ready_tasks()`; `claim_task` gains the readiness gate; `cancel_task` becomes a transitive cascade returning
  the cancelled ids; `pass_task` emits `task_unblocked`.
- `main.rs` — `TaskCommand::Create` gains `--after`; new `TaskCommand::Ready`; `list`/`show`/`cancel`
  rendering; `claim` error surfaces the store's message.
- The transitive-dependents walk (for cascade) is small and pure — a private helper in `store.rs` with a
  visited-set (DEP-N06) and its own unit tests.

## 13. Open risks

- **The success-status literal — RESOLVED during plan-writing.** Terminal success is `TASK_DONE` ("done")
  only (`pass_task`, `store.rs:1192`); readiness uses `status != TASK_DONE`. Using the constant, not a literal,
  keeps it correct if the string ever changes. (A wrong literal would make tasks eternally blocked or
  prematurely ready — hence it was the top risk; it is now pinned.)
- **Orchestrator adoption is out of drover's hands.** The primitive is only as useful as the orchestrator's use
  of `--after`; the brief update (a doc change) is in-slice, but a real model *honouring* it is model behaviour,
  conceded exactly as P4a conceded it. The primitive is verifiable headless; the end-to-end is a manual beat.
- **`assigned_to` vs readiness.** If the orchestrator assigns a blocked task, the assignee waits on the
  `task_unblocked` wake. That is acceptable for P4b-1; an auto-dispatcher that assigns only ready tasks is the
  deferred enhancement, and this risk is the thing that would justify building it next.
