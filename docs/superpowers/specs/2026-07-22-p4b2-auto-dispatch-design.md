<!--
P4b-2 — Auto-Dispatch & Gate-Aware Scheduling — Design
Prefix: DISP-  ·  Version target: v0.11.0  ·  Branch: p4b2-auto-dispatch (off master fc162a3, tag v0.10.0)
-->

# P4b-2 — Auto-Dispatch & Gate-Aware Scheduling — Design

## 1. Context

P4's goal (Albert's words): he hands the orchestrator *a plan of any rigor*, it *asks questions if needed*,
then *synthesizes it into an execution format exploiting parallel agents and tasks as far as the work allows,
without quality or reliability diminishing* — "a singularity of sorts, high speed, high intelligence, highest
quality." P4a shipped the **backlog** (the persistent feed). **P4b-1 (v0.10.0)** shipped the **dependency graph
+ ready-scheduling primitive**: `task_deps`, computed readiness, a claim-gate, `task_unblocked` events, the
`task ready` view, and cascade-cancel. The DAG now *exists* — but nothing *schedules from it*. Readiness is read
only by the claim-gate and the display verbs; no scheduler consumes it. Dispatch is still 100% orchestrator-driven
(`herd.rs momentum_pass:830` merely *messages* the orchestrator "keep the herd saturated" — `herd.rs:850` — it
never assigns). Tasks are born bound to an agent: `create_task_with_deps` requires `assigned_to` and calls
`require_active_agent` (`store.rs:1057`); there is no pooled/unassigned state.

**This spec is P4b-2: auto-dispatch, built gate-aware.** drover itself schedules the ready frontier — matching
each ready *pooled* task to an idle, role-matched agent and assigning it — so the frontier sweeps the DAG with
no operator driving it, pausing only at the checkpoints the plan marked as gates. This is the P4b-1 primitive
made to *do something*, and it is the visible face of the north star: hand drover a plan, watch a self-driving
herd saturate the graph. It is also where **steering** — Albert's non-negotiable, per-project feature — lands:
the gated mode.

**The design principle for this slice** (Albert's standing rule): get the *seams* right for future growth
(additive column, pure-function routing/gate predicates, an independent mode axis) while honoring YAGNI on the
first cut (no routing policy, risk-tier taxonomy, or skills-matching before a consumer exists).

## 2. Goals & non-goals

**Goals.** The orchestrator can create a **pooled** task (a target *role*, no assignee). Each tick, in `auto`
or `gated` dispatch mode, drover matches every ready pooled task to an **idle agent of that role** and assigns
it, in one guarded transaction that two concurrent supervisors cannot race. A per-project **dispatch mode**
(`auto`/`gated`/`manual`) governs this; in `gated`, tasks flagged as gates pause for the operator's
`drover gate approve` while non-gated branches keep flowing. Reclaim, stranded-task visibility, and observability
events make the scheduler honest — a stalled or unroutable task is always narrated, never silently dropped.
drover owns the **WHEN** (readiness + idle-timing) and *which idle agent of the already-chosen role*; the
orchestrator owns the **WHO** (the `target_role`, and whether to pool a task at all).

**Non-goals (deferred to later slices — YAGNI; each slots into a named seam below with no rewrite).**
- **Routing policy** beyond first-fresh-role-match (least-loaded, affinity, skill-scoring) — the body of the
  pure-function `pick_agent` only.
- **Risk tiers** feeding auto-gating — a later `ensure_column` + a read in the `dispatch_disposition` predicate.
- **Skills/capability matching** — one more predicate in `idle_agents`; `target_role` stays the coarse filter.
- **Owner-side gate authorship** (`drover gate set <id>`) and **batch/stage approval** (`gate approve --all`).
- **GUI** approve / dispatch-mode controls — bind the new verbs over the existing D3 shell-out write pathway; a
  P4c concern. This slice only emits the additive events the GUI will render.
- **Auto-scaling** agents to meet unmet role demand; **WIP > 1** per agent.
- Rewiring **backlog-item settlement** onto pooled creation (still the deferred settlement slice; P4a review #3
  and Finding 2 stay dormant — this slice does not touch `advance_backlog`).
- The **`architect`** role.

## 3. Locked decisions (settled — do NOT relitigate)

1. **Two independent mode axes.** Backlog mode (the P4a backlog→goal *feed*) stays `["auto","manual"]`. A **new,
   separate** dispatch mode `["auto","gated","manual"]` governs ready→agent *assignment*. They are orthogonal
   transitions; unifying them would force `gated` to also disable the backlog feed. So "auto-feed +
   gated-dispatch" is an honest, independent combination.
2. **drover owns WHEN, the orchestrator owns WHO.** The orchestrator sets `target_role` and whether to pool a
   task; drover picks the idle agent *of that role* and the timing. A **pinned** task (assignee set, no
   `target_role`) is exactly today's hand-assignment and the dispatcher **never touches it**.
3. **Routing = first fresh role-match, priority-ordered.** `pick_agent(task, &mut idle) -> Option<agent>` is a
   pure-function seam. Any richer policy is a later refinement *within* the matched role — same inputs, same
   output, no loop/data-model change.
4. **Gate granularity is per-task**, stored as a lightweight `meta` marker (no second column). Every richer
   granularity (per-stage, per-role, per-risk-tier) is **policy the orchestrator expresses by choosing which
   tasks to flag** — zero engine change, ever.
5. **Default dispatch mode = `auto`** (Albert's call). Safe *because* dispatch is inert until a task is pooled:
   no existing herd pools (all assign-at-birth), so no shipped project changes behavior, while the first pooled
   plan showcases the self-saturating herd out of the box.
6. **Approval is a dedicated, race-guarded verb** (`drover gate approve|hold`), **not** overloaded `reply`. A
   gate approval is a structured, idempotent, GUI-bindable state transition; `reply` is free-text threaded
   answering and would lose idempotency and the audit trail.
7. **Idle rule = WIP=1; `review` is not busy.** An agent may receive an auto-assignment iff it is `active`,
   *fresh* (heartbeat not stale), role-matches, and owns **zero** tasks in `queued`/`claimed`. A task in
   `review` has left the worker's hands, so the worker is free for the next frontier task. Each agent is loaded
   exactly one-deep — the whole anti-thrash mechanism.
8. **Routed tasks always return to the pool, never to the owner** (the unifying lifecycle rule). Whenever a
   **routed** task (`target_role IS NOT NULL`, decision 2) involuntarily leaves an agent's hands — lease expiry
   after claim, worker death before claim, **or a review-reject** — drover sets `assigned_to = NULL` and lets
   the one-deep dispatcher re-pick a worker (DISP-F07). Only **pinned** tasks (`target_role` NULL) keep today's
   requeue-to-self. This is what keeps the one-deep invariant true across a review bounce: `fail_task`'s
   requeue-to-self (`store.rs:1378`) would otherwise hand a rejected task back to a worker drover has since
   loaded, breaking WIP=1.
9. **`target_role` is always a WORKER role — the WHO-decider is never a dispatch target.** `--role` excludes
   `orchestrator` (a `BUILTIN_ROLE`, `roles.rs:4`) and the supervisor role, and `pick_agent` never selects an
   orchestrator-role agent. A pooled task may only route to an agent that will actually `claim` it; routing to
   the orchestrator would strand it forever (the orchestrator never claims).
10. **No graph mutation.** Dispatch writes `assigned_to` only, never `task_deps` edges, so the create-time-only
    edge invariant (P4b-1 decision 6) holds and the dropped cycle guard stays correctly dead code — **zero
    cycle-detection debt** in this slice.

### 3a. Prior locked decisions this slice amends (amended openly, not quietly broken)

- **P4b-1 decision 7** ("Dispatch stays orchestrator-driven … drover does not assign") — **scoped to manual
  mode.** Amended to: *drover does not assign in manual dispatch mode; in `auto`/`gated` it auto-assigns pooled
  tasks to an idle role-matched agent. The orchestrator still owns the WHO (it chooses `target_role` and whether
  to pool) and fully owns pinned tasks, which dispatch never touches; drover owns only the WHEN and which idle
  agent of the already-chosen role.*
- **P1 decision #4** ("no approval gates — once given, the herd runs to completion",
  `docs/superpowers/specs/2026-07-16-p1-core-taxonomy-design.md:33-34` — note the handoff/memory mislabel this
  "#3"; #3 is the isolation invariant) — **narrowed to opt-in.** Amended to: *approval gates are an opt-in,
  per-project dispatch mode. In `auto` and `manual` the run-to-completion invariant holds unchanged. In `gated`,
  dispatch of gate-flagged tasks pauses pending `drover gate approve`; all non-gated work still runs to
  completion in parallel.* This is the owner's designated steering capability.

### 3b. Calls made on the owner's behalf (override on review)

- **`auto` ignores gate flags** — gates only bite in `gated` mode. (`auto` = full trust; if you want checkpoints,
  select `gated`.)
- **An approval persists across a worker-death retry** — you approved the work, not the worker; a reclaimed +
  redispatched gated task that was already `approved` does not re-gate.
- **Gates are set by the orchestrator via `--gate` at create** for the MVP; owner-side `gate set` is deferred.
- **Approve-one, not batch** — `drover gate approve <id>` only; `--all`/`--stage` deferred (the honest,
  one-at-a-time steering feel).

## 4. Requirements

### Functional

- **DISP-F01** `drover task create <from>` **shall** accept `--role <role>` to create a **pooled** task
  (`assigned_to = NULL`, `target_role = role`, `status = queued`). The positional `<to>` becomes optional;
  exactly one of `{<to>, --role}` is required. `--role` is validated against `roles::list_roles(workspace)`
  **minus `orchestrator` and the supervisor role** (decision 9); an unknown or non-worker role is refused naming
  it. A pooled task emits `task_create` only — **no** `KIND_TASK_ASSIGNED` (nobody is assigned yet). `--after`
  (P4b-1) composes unchanged.
- **DISP-F02** drover **shall** resolve a per-project **dispatch mode** ∈ `{auto, gated, manual}` from, in
  precedence order, a run-override meta (`META_DISPATCH_MODE`), the project `.drover/drover.yml`
  (`dispatch.mode:`), else the default `auto` — a byte-for-byte mirror of the backlog-mode plumbing
  (`config::BACKLOG_MODES`/`declared_backlog_mode` at `config.rs:174/184`; `herd::resolve_mode` at
  `herd.rs:157`). It is **independent** of the backlog feed mode.
- **DISP-F03** In `auto` or `gated` mode, a new tick pass **shall** match each **ready pooled** task (ready per
  P4b-1 readiness; `assigned_to IS NULL AND target_role IS NOT NULL`), in priority-then-age order, to an **idle
  agent** (DISP-F04) whose `roles::canonical_role` equals the task's, and assign it (DISP-F05). One assignment
  per agent per tick. A ready task with no idle role-match is left pooled (a later tick / freed agent takes it)
  and surfaced per DISP-F08. In `manual` mode the pass is a **no-op** (today's behavior exactly).
- **DISP-F04** An agent **shall** be eligible for an auto-assignment iff, against committed DB state: it is
  `active`; *fresh* (`now − last_seen < policy.stale_after_ms`, the inverse of the stale-agent check the herder
  already uses); `canonical_role` matches the task's `target_role`; and it owns **zero** tasks in
  `status IN ('queued','claimed')`. A task in `review` does **not** count as busy (WIP=1; decision 7).
- **DISP-F05** Assignment **shall** be a single `ImmediateTx` composed conditional `UPDATE` guarding **both**
  sides — task: `WHERE id=? AND status='queued' AND assigned_to IS NULL`; agent:
  `AND NOT EXISTS (SELECT 1 FROM tasks WHERE assigned_to=? AND status IN ('queued','claimed'))` — followed, in
  the *same* transaction, by the `KIND_TASK_ASSIGNED` message (identical to `create_task_with_deps`,
  `store.rs:1108`) and a `task_dispatch` event. It sets `assigned_to` only. A lost race (affected rowcount 0)
  **writes nothing** — no phantom assignment message — and is skipped silently.
- **DISP-F06** `drover task create … --gate` **shall** flag a task as a gate (meta `gate:<id> = required`). In
  `gated` mode, dispatch **shall** withhold a `required` task, leave it pooled, and **surface** it three ways:
  (a) a `gate_pending` chronicle event emitted **once per unresolved gate per task** — deduped via a
  **task-keyed** latch `last_event_detail_for_task(kind, task_id)` (the existing `last_event_detail` keys on
  `(kind, agent)` — `store.rs:412` — and a pooled task has no agent, so a task-keyed variant is required); (b)
  the pending gate rendered in `drover inbox` alongside questions, via a new `gates_for_supervisor()` meta scan
  (the operator's "needs me" surface — questions come from `messages`, gates from `meta` gate-state; there is no
  gate *message*, avoiding an orphan kind with no delivery path); and (c) the `drover dispatch status` pending
  list (DISP-F09). `drover gate approve <id>` sets it `approved` (next tick it dispatches normally); `drover
  gate hold <id>` sets it `held` (withheld until re-approved). Both verbs are idempotent conditional writes. In
  `auto` mode gate flags are advisory (ignored). An `approved` gate persists across reclaim/redispatch
  (decision 3b). "Surfaced once" = once per unresolved condition per task; it re-fires only after the condition
  clears and recurs.
- **DISP-F07** A **routed** task whose assignee becomes unreachable **shall** be returned to the pool
  (`assigned_to = NULL`), not requeued-to-self, so a live idle agent takes it next tick (decision 8). This covers
  **three** gaps: **post-claim** — the lease-expiry pass (`store.rs:1521` selects expired leases; today
  `requeue_task(id, None)` requeues to self — `herd.rs:545`/`store.rs:1421`) is **modified** to null a routed
  task's assignee while pinned tasks keep requeue-to-self; **assign→claim** — a routed task still `queued` (no
  lease yet; the lease only starts at claim, `store.rs:1247`) whose assignee has gone stale is reclaimed by the
  dispatch pass; and **review-reject** — `fail_task` (`store.rs:1378`, the sole `attempts + 1` site) returns a
  routed task to the pool instead of bouncing it back to a now-loaded worker (decision 8). Poison protection
  uses a **dedicated** dispatch-cycle counter `meta[dispatch_attempts:<task_id>]` (the same meta primitive as
  gate state), incremented by exactly one on **every `return_to_pool`/reclaim** and **never** by review-rework
  (which owns `attempts`); at `dispatch_attempts ≥ policy.max_dispatch_attempts` drover **parks** the task (logs
  `dispatch_parked` once, pings the orchestrator) rather than cycling it through the whole herd — no auto-cancel.
- **DISP-F08** A ready pooled task with **no** idle role-match **shall** be surfaced **once per unresolved
  strand per task** (a `dispatch_strand` event + a `%DROVER-4-DISPATCH` action line naming the role and task id
  + an orchestrator ping), deduped via the **task-keyed** `last_event_detail_for_task(kind, task_id)` latch
  (DISP-F06; the strand concerns a pooled, agentless task so the existing agent-keyed latch cannot key it). It
  re-fires only after the task dispatches or the strand otherwise clears and recurs. Silent throughput loss is
  the one failure mode this feature must never have.
- **DISP-F09** drover **shall** provide `drover dispatch mode <auto|gated|manual>` (writes `META_DISPATCH_MODE`
  as a run-override) and `drover dispatch status` (the resolved mode + its source, the pending-gate list, and
  any stranded tasks), mirroring `drover backlog mode`/`status`.
- **DISP-F10** The momentum pass's "queue unclaimed → prod orchestrator" arm (`herd.rs:850`, which fires on the
  **global** queued count) **shall** be suppressed **only for the pooled portion of the queue** — i.e. it still
  fires whenever at least one **pinned** queued task (`assigned_to IS NOT NULL`) is unclaimed (the orchestrator's
  responsibility, unchanged), and is suppressed only when the entire unclaimed queue is **pooled** (drover's own
  responsibility, now covered by dispatch). Keying suppression on pooled-ness rather than on mode is what keeps
  DISP-N06 true: a shipped all-pinned project on default `auto` keeps today's stuck-queue prod exactly. The
  reviewer-bottleneck arm and all other momentum behavior stay; in `manual` mode momentum is fully unchanged.
- **DISP-F11** The composed orchestrator brief **shall** include a compile-time guidance line (a `const` beside
  `BRIEF_ASK_LINE`/`BRIEF_BACKLOG_LINE`, `herd.rs:191/195`) instructing the orchestrator, under `auto`/`gated`
  dispatch, to create ready-frontier tasks with `--role <worker-role>` (pooled) and `--gate` at checkpoints,
  rather than hand-assigning. This is the one deliverable that makes the primitive *do* anything end-to-end, so
  it is a requirement — not a module-layout footnote — with its own test (DEP-F07 lesson: a requirement-less
  deliverable gets silently under-delivered). The *presence* of the line is a static assertion; a model
  *honoring* it is the conceded manual beat (§13).

### Non-functional

- **DISP-N01** Fully **backward-compatible.** A task created with a positional `<to>` (assigned-at-birth, no
  `target_role`) behaves exactly as v0.10.0; the dispatch pass **never touches it** (it updates only rows
  `WHERE assigned_to IS NULL AND target_role IS NOT NULL`). Every existing task test stays green unchanged, and
  the existing `create_task_with_deps` is left byte-for-byte (the pooled path is a new, additive function).
- **DISP-N02** **Migration-safe.** `tasks.target_role TEXT` (nullable, **no default** — a legacy/pinned task's
  honest state is NULL) is added by `Store::open` via `ensure_column` immediately after the `answered_at`
  migration (`store.rs:260`), on that exact template. `TaskRecord` gains `Option<String>`; `TASK_SELECT`
  (`store.rs:1603`) composes a `target_role_projection()` returning `"target_role"` or `"NULL AS target_role"`
  so the non-migrating `open_read_only` GUI path (`store.rs:273`) tolerates a v0.10.0 `herd.db` — mirroring
  `answered_at_projection` (`store.rs:316`). Gate state lives in the already-tolerated `meta` table, so only
  this one column needs the projection.
- **DISP-N03** **No new dependencies** (the BACK-N08 / DEP-N03 discipline continues) — matching, idle detection,
  and reclaim are plain queries/traversals; no crate added.
- **DISP-N04** **Two-process safe.** Two concurrent supervisors (drover explicitly supports them) must never
  assign one task to two agents **nor** load one agent two-deep. The composed guard (DISP-F05) under
  `BEGIN IMMEDIATE` guarantees both; proven by a dedicated two-process race test using the D9 verification
  method. A second independent gate is the worker's own `claim_task` (`store.rs:1223`), which re-checks
  `status='queued' AND assigned_to=agent` + readiness — so auto-dispatch needs **zero** worker changes.
- **DISP-N05** **No graph mutation / zero cycle-detection debt** — dispatch writes `assigned_to` only, never
  `task_deps`; the P4b-1 create-time-only edge invariant (P4b-1 decision 6) holds and the dropped cycle guard
  stays correctly dead code (decision 10).
- **DISP-N06** **Inert-by-default-safe** — dispatch defaults to `auto` but does nothing until a task is pooled;
  no shipped project pools (all assign-at-birth), so the default reverses nothing observable (decision 5).
- **DISP-N07** **Tick resilience** — any store error inside the dispatch pass degrades to a single action line
  and never propagates (the BACK-N04 discipline); the herder tick must never fail because of dispatch.
- **DISP-N08** **Bounded work per tick** — the pass reads the ready pooled set and the idle set once and matches
  in memory; no unbounded loop, no recursion, no new lock (the P4a D9 backlog lock is untouched).

## 5. Use cases (black-box)

- **UC-1 — A fan-out/fan-in plan self-saturates (`auto`).** The orchestrator materializes, from an item body,
  three leaves `--role coder --after root`, a join `--role reviewer --after leaf1,leaf2,leaf3`, and `deploy
  --role coder --after join`. With three idle coders, tick N assigns all three leaves (one each; WIP=1); the
  orchestrator/operator touch nothing. As leaves reach `done`, the join unblocks (P4b-1) and the next tick
  assigns it to the idle reviewer. Join done → `deploy` unblocks and dispatches. The ready frontier sweeps the
  DAG on its own.
- **UC-2 — Steering at a checkpoint (`gated`).** Same plan, `deploy` created `--gate`, mode `gated`. Everything
  up to `deploy` flows exactly as UC-1. When `deploy` becomes ready, dispatch withholds it, emits one
  `gate_pending`, and the pending gate shows up in `drover inbox` (and `drover dispatch status`). Nothing else
  stalls. The operator runs
  `drover gate approve deploy` → next tick `deploy` dispatches. `drover gate hold deploy` instead keeps it
  parked until re-approved.
- **UC-3 — A routed worker dies before claiming.** A leaf is assigned to `coder-2`, which crashes before
  `task claim`. No lease exists yet, so lease-expiry can't see it; the dispatch pass's reclaim step notices the
  assignee is stale, returns the leaf to the pool (`dispatch_reclaim`), and the next tick redispatches it to a
  live idle coder. No lost work, no stranded task.
- **UC-4 — Ready but no agent.** A `--role deployer` task is ready but no `deployer` agent is idle (or none
  exists). Dispatch leaves it pooled and surfaces one `dispatch_strand` line naming the role — the operator sees
  the herd needs a deployer, rather than the task vanishing.
- **UC-5 — Two supervisors race a saturated pool.** The dash pane and the headless herd both tick against the
  same ready pool. Every task is assigned to exactly one agent and no agent is loaded two-deep (DISP-N04).
- **UC-6 — Manual mode unchanged.** With `dispatch.mode: manual`, pooled tasks (if any) sit untouched and the
  orchestrator hand-assigns exactly as v0.10.0; momentum still prods (DISP-F10). Full opt-out.
- **UC-7 — Legacy workspace / pinned tasks.** A v0.10.0 `herd.db` opens (migration adds `target_role` NULL to
  every row); all existing tasks are pinned/depless and the dispatcher never touches them; `task create <from>
  <to>` (assigned-at-birth) is byte-for-byte compatible.

## 6. Architecture & data flow

```
orchestrator agent (LLM)                         drover (primitives)
  reads item body (the plan)
  drover task create --role R --after <ids> ─► DISP-F01: INSERT pooled task (assigned_to NULL,
        [--gate]                              │   target_role=R), task_create event; no assign msg
                                              │
  ── every tick, dispatch_pass (auto/gated) ─┤ DISP-F07 reclaim: routed+stale → return_to_pool
                                              │ DISP-F03 match: ready pooled × idle role-match
                                              │   DISP-F06 gated+required → hold, gate_pending (once)
                                              │   DISP-F05 assign: guarded UPDATE + KIND_TASK_ASSIGNED
                                              │                    + task_dispatch, one ImmediateTx
                                              │ DISP-F08 ready but no idle role-match → strand (once)
  worker's receive-wait loop sees assignment ─► drover task claim  (P4b-1 gate; lease starts here)
  operator: drover gate approve <id> ────────► DISP-F06: meta approved → dispatches next tick
  operator: drover dispatch mode gated ──────► DISP-F09: META_DISPATCH_MODE run-override
```

drover adds **one** autonomous work-graph writer (`dispatch_ready`, sets `assigned_to`) and **one** new tick
pass. The worker path (discovery → claim → lease → done/pass/fail → requeue) is reused **unchanged**: an
auto-assigned task is indistinguishable to the worker from a hand-assigned one. Parallelism is still the
pre-existing multi-agent claim; drover adds no new process, only a pass in the existing tick.

## 7. Data model

**One new column**, additive, on the `answered_at` template:

```sql
ALTER TABLE tasks ADD COLUMN target_role TEXT;   -- via ensure_column in Store::open, after answered_at (store.rs:260)
```

- A **pooled** (auto-dispatchable) task is the emergent triple `status='queued' AND assigned_to IS NULL AND
  target_role IS NOT NULL`. No pooled-state column is needed — `assigned_to` is already nullable
  (`store.rs:227`), the create path just never wrote NULL before.
- A **pinned** task (`assigned_to` set, `target_role` NULL) is today's hand-assignment; the dispatcher's
  `WHERE assigned_to IS NULL` clause means it is never touched. **Specific-agent pinning already works with zero
  new code** — it is just a task with no `target_role`.
- **Gate state needs no column** — `meta[gate:<task_id>] ∈ {required, approved, held}`, the same primitive as
  the backlog latches and momentum cooldowns; the audit trail is the `gate_*` events. (Growth path §12 promotes
  it to a column later on the same template if query/audit pressure ever demands, with no seam change.)
- **Read-only tolerance** (the load-bearing seam): `open_read_only` never migrates, so a v0.10.0 `herd.db` lacks
  `target_role`. `Store` gains `tasks_have_target_role: bool` (true in `open()`, detected via a column probe in
  `open_read_only()`), and `target_role_projection()` returns `"target_role"` or `"NULL AS target_role"`, used
  wherever a read-only `Store` reads tasks (the GUI Snapshot path) — exactly `answered_at_projection`
  (`store.rs:316`).
- **`task_deps` is untouched** — dispatch writes `assigned_to`, never edges (DISP-N05).

## 8. Config & security

New config stanza `.drover/drover.yml` → `dispatch.mode: auto|gated|manual` (default `auto`), parsed by a
`declared_dispatch_mode` mirroring `declared_backlog_mode` (`config.rs:184`). No new capability/trust surface:
`dispatch mode`/`gate approve`/`gate hold` are token-free supervisor CLI verbs; the GUI (D3/D9) still holds no
writable DB handle and would bind these verbs over the existing shell-out write pathway in a later slice. The
one new autonomous authority — drover setting `assigned_to` — is exactly the authority this slice deliberately
grants and gates (auto vs gated vs manual).

## 9. Durability & failure modes

| Condition | Behaviour |
|---|---|
| Crash mid-assignment (UPDATE + message + event) | Impossible — one `ImmediateTx` (DISP-F05); all three land or none. |
| Two supervisors assign the same task | Task-side `assigned_to IS NULL` guard → exactly one winner (DISP-N04). |
| Two supervisors load the same idle agent | Agent-side `NOT EXISTS` guard → at most one open task per agent (DISP-N04). |
| Routed worker dies **after** claiming | Lease-expiry pass, **modified** (DISP-F07), returns the routed task to the **pool**; pinned tasks keep today's requeue-to-self. |
| Routed worker dies **before** claiming (no lease) | Dispatch-pass reclaim returns it to the pool (DISP-F07, UC-3). |
| Routed task **rejected out of review** | `fail_task` returns it to the pool, not to the now-loaded worker — preserves WIP=1 (DISP-F07, decision 8). |
| A task cycles the whole herd (poison) | Parked at `dispatch_attempts ≥ max_dispatch_attempts` (dedicated meta counter, not review's `attempts`); logged once, orchestrator pinged; no auto-cancel (DISP-F07). |
| Ready pooled task with no idle role-match | Left pooled, surfaced once per unresolved strand as `dispatch_strand` (DISP-F08, UC-4). |
| Gate-flagged task in `gated` mode | Withheld, `gate_pending` once, dispatches after `gate approve` (DISP-F06, UC-2). |
| Store error inside the tick pass | One action line, tick continues (DISP-N07). |
| Legacy v0.10.0 `herd.db` (no `target_role`) | Migration adds it NULL; all tasks pinned/depless; `open_read_only` tolerant (DISP-N02, UC-7). |

## 10. Command surface (new — additive, backward-compatible)

- `drover task create <from> [<to>] [--role <role>] [--gate] [--after <id>,…]` — `<to>` now optional; exactly
  one of `{<to>, --role}` (DISP-F01/F06).
- `drover dispatch mode <auto|gated|manual>` — set the run-override dispatch mode (DISP-F09).
- `drover dispatch status` — resolved mode + source, pending gates, stranded tasks (DISP-F09).
- `drover gate approve <id>` / `drover gate hold <id>` — resolve a gate (DISP-F06).

No verb is removed or repurposed; every existing invocation (`task create <from> <to>`, all `dispatch`-free
flows) is byte-for-byte compatible.

## 11. Testing strategy & traceability

Every requirement gets ≥1 test; the concurrency, migration, and reclaim seams get dedicated ones.

- DISP-F01 — pooled create (assigned_to NULL, target_role set, no assign message); `<to>`/`--role` exactly-one;
  unknown role refused.
- DISP-F02/F09 — mode resolution precedence (meta > drover.yml > default auto); `dispatch mode`/`status` output;
  independence from backlog mode.
- DISP-F01 — `--role orchestrator` (and supervisor) refused; only worker roles pooled (decision 9).
- DISP-F03/F04 — a ready pooled task dispatches to a role-matched idle agent; WIP=1 (a busy/loaded agent is
  skipped; a `review`-holding agent is eligible); one assignment per agent per tick; manual = no-op.
- **DISP-F05 / DISP-N04 — two-process double-assign race** (the D9 method): two OS processes ticking a saturated
  pool → zero task assigned twice **and** zero agent loaded two-deep; validates both guard clauses.
- DISP-F06 — gated withholds a `--gate` task, emits exactly one `gate_pending` (task-keyed latch), dispatches on
  the tick after `gate approve`; `hold` re-withholds; `auto` ignores the flag; approval persists across reclaim;
  **a pending gate is visible through the real `drover inbox` path** (`gates_for_supervisor`).
- DISP-F07 — post-claim lease-expiry returns a routed task to the pool (not the dead owner); assign→claim orphan
  reclaim (UC-3); **review-reject returns a routed task to the pool** (WIP=1 preserved across the bounce); poison
  park after N=`max_dispatch_attempts` **reclaims** (the `dispatch_attempts` meta counter), while a task
  reviewer-failed N times is **NOT** parked (`attempts` and `dispatch_attempts` are independent).
- DISP-F08 — a ready pooled task with no idle role-match surfaces exactly one `dispatch_strand` per unresolved
  strand (task-keyed).
- DISP-F10 — the saturate arm is suppressed only when the whole unclaimed queue is pooled; it **still fires** for
  a pinned unclaimed task on default `auto` (the DISP-N06 backward-compat guard); intact in manual.
- DISP-F11 — a static assertion that the composed orchestrator brief contains the pooling-guidance line (cf. the
  existing `BRIEF_ASK_LINE`/`BRIEF_BACKLOG_LINE` presence tests).
- DISP-N01 — the full existing task suite green; a pinned task is never auto-touched.
- **DISP-N02 — read-only against a legacy db**: open a v0.10.0-built `herd.db` via `open_read_only`, assert the
  task list renders with `target_role = None` (guards the `answered_at` GUI-regression class).

## 12. Module layout

- `store.rs` — `target_role` migration + `TaskRecord` field + `map_task_row` + `TASK_SELECT` projection +
  `tasks_have_target_role`/`target_role_projection`; `create_pooled_task_with_deps` (additive; existing
  `create_task_with_deps` untouched); `dispatchable_tasks()` (readiness SQL + pooled predicate, priority-ordered)
  and `idle_agents()`; `dispatch_ready(task, agent)` (the one guarded autonomous writer); `return_to_pool(id)`
  (nulls `assigned_to`, bumps `meta[dispatch_attempts:<id>]`) invoked from the routed branches of the
  lease-expiry pass **and** `fail_task` (review-reject, decision 8); gate meta get/set helpers +
  `gates_for_supervisor()` (pending-gate meta scan for `drover inbox`); `last_event_detail_for_task(kind,
  task_id)` (the task-keyed dedup latch; the existing `last_event_detail` is agent-keyed, `store.rs:412`).
- `config.rs` — `DISPATCH_MODES`, `declared_dispatch_mode` (mirror of `declared_backlog_mode`).
- `herd.rs` — `META_DISPATCH_MODE`, `resolve_dispatch_mode` (mirror of `resolve_mode`); `dispatch_pass` inserted
  as a new pass **after** the lease-requeue and stale-agent passes and **before** `momentum_pass` (so a just-freed
  lease and a just-known-stale agent are both accounted for the same tick, and momentum sees post-dispatch
  state); `pick_agent` and `dispatch_disposition` as **pure functions**; DISP-F10 momentum suppression scoped to
  the pooled portion of the queue; the DISP-F11 orchestrator-brief `const`.
- `main.rs` — `task create` `--role`/`--gate`, `<to>` optional; `DispatchCommand::{Mode,Status}`;
  `GateCommand::{Approve,Hold}`; `cmd_inbox` renders pending gates (via `gates_for_supervisor`) alongside
  questions; dispatch-status rendering.
- `snapshot.rs` — the new event kinds (`task_dispatch`, `dispatch_reclaim`, `gate_pending`, `gate_approved`,
  `gate_held`, `dispatch_strand`, `dispatch_parked`) flow through the existing `recent_events` → chronicle;
  severity mapping added (read-only, additive — the P3b/P4a pattern).
- `roles/orchestrator.md` + the DISP-F11 `herd.rs` brief `const` — teach the orchestrator to **pool**
  ready-frontier tasks with `--role` (and `--gate` at checkpoints) instead of hand-assigning, under auto/gated
  dispatch. The injected `const` line is the guaranteed, statically-tested carrier (DISP-F11); the doctrine file
  carries the fuller explanation. **Load-bearing** (see risks).

## 13. Open risks

- **Orchestrator adoption is out of drover's hands (the P4b-1 concession, again).** The primitive is only as
  useful as the orchestrator's use of `--role`. The *presence* of the pooling-guidance line in the composed
  brief is now a tested requirement (DISP-F11, a static assertion). What stays conceded — exactly as P4a/P4b-1
  conceded it — is a real model *honoring* it: the primitive is verifiable headless, the end-to-end
  self-saturation is a manual smoke beat.
- **The read-only projection is the known landmine.** Reading `target_role` against a pre-migration `herd.db`
  hard-fails the whole GUI snapshot — the exact `answered_at` GUI regression P4a shipped-then-fixed. DISP-N02's
  projection + its dedicated test are mandatory, not optional.
- **Reclaim window (`stale_after_ms`) tuning.** Too long strands a dead worker's task; too short ping-pongs a
  slow-to-claim one. Needs a sane default (reuse the existing stale threshold) and the UC-3 smoke test.
- **Default `auto` reverses P4b-1 decision 7 for all projects** — mitigated by inert-until-pooled (DISP-N06) and
  the amendment (§3a); the owner signed off on `auto` as the shipped default.
- **Gate meta keys linger** for completed gated tasks until `drover clean` (bounded by task count; cosmetic).
