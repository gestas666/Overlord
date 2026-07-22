# Auto-dispatch

drover schedules the ready frontier itself. Where P4b-1 gave the herd a
dependency graph (`task_deps`, computed readiness, the `task ready` view),
P4b-2 makes something *consume* it: each tick, drover matches every ready
**pooled** task to an idle, role-matched agent and assigns it, so the frontier
sweeps the DAG with no operator driving — pausing only at the checkpoints the
plan marked as gates.

The division of labour is fixed: **the orchestrator owns the WHO** (it chooses
a task's `target_role` and whether to pool it at all); **drover owns the WHEN**
(readiness + idle timing) **and which idle agent of that already-chosen role**
gets it. A **pinned** task — one created with a positional `<to>` and no
`target_role` — is exactly today's hand-assignment, and the dispatcher never
touches it.

## Pooled tasks

```
drover task create <from> [<to>] [--role <role>] [--gate] [--after <id>,…]
```

The positional `<to>` is now optional; **exactly one of `{<to>, --role}`** is
required.

- `drover task create orch w1 --title build` — **pinned** (assigned at birth to
  `w1`), byte-for-byte identical to v0.10.0.
- `drover task create orch --role coder --title build` — **pooled**:
  `assigned_to = NULL`, `target_role = coder`, `status = queued`. Emits a
  `task_create` event only — nobody is assigned yet, so there is no
  assignment message.

`--role` is validated against `roles list` for the workspace, **minus
`orchestrator` and the supervisor role**: a pooled task may only route to an
agent that will actually `claim` it, and the orchestrator never claims, so
routing a task there would strand it forever. An unknown or non-worker role is
refused, naming it.

`--after <id>,…` (P4b-1) composes unchanged: a pooled task can carry
prerequisites and is only dispatchable once they are `done`.

A **pooled** task is the emergent triple
`status='queued' AND assigned_to IS NULL AND target_role IS NOT NULL`. No new
"pooled" column exists — `assigned_to` was always nullable; the create path
simply never wrote NULL before.

## Dispatch mode

A per-project **dispatch mode** governs assignment. It is **independent** of
the P4a *backlog* mode (which governs the goal feed) — "auto-feed +
gated-dispatch" is an honest, orthogonal combination.

| mode | behaviour |
|---|---|
| `auto` (default) | drover matches ready pooled tasks to idle agents every tick; gate flags are advisory (ignored). |
| `gated` | same, but a `--gate` task is withheld until `drover gate approve`; every non-gated branch keeps flowing. |
| `manual` | the dispatch pass is a **no-op** — pooled tasks sit untouched and the orchestrator hand-assigns exactly as v0.10.0. |

Resolution precedence (a mirror of `drover backlog mode`):

1. a run-override set with `drover dispatch mode <auto|gated|manual>` (stored in
   the `dispatch_mode` meta key);
2. the project `.drover/drover.yml` → `dispatch.mode:`;
3. else the default, `auto`.

```yaml
# .drover/drover.yml
dispatch:
  mode: gated
```

```
drover dispatch mode gated     # set the run-override
drover dispatch status         # resolved mode + its source, pending gates, stranded tasks
```

`auto` is safe as the default because dispatch is **inert until a task is
pooled**: no v0.10.0 project pools (every task is assigned at birth), so the
default reverses nothing observable — while the first pooled plan showcases the
self-saturating herd out of the box.

## The dispatch pass (WIP = 1)

Each tick, after the lease-requeue and stale-agent passes and before momentum,
drover runs one bounded pass:

1. **Reclaim** — a routed task whose assignee has gone stale is returned to the
   pool (see below).
2. **Match** — for each ready pooled task in `priority DESC, created_at ASC`
   order, drover finds one **idle** agent whose `canonical_role` equals the
   task's `target_role` and assigns it in a single guarded transaction.

An agent is **idle** iff, against committed DB state, it is `active`, *fresh*
(heartbeat within `stale_after_ms`), role-matches, and owns **zero** tasks in
`queued`/`claimed`. A task in `review` does **not** count as busy — it has left
the worker's hands, so the worker is free for the next frontier task. Each
agent is loaded exactly one-deep, and **one assignment per agent per tick** —
the whole anti-thrash mechanism.

Two concurrent supervisors are safe: the assignment is one `BEGIN IMMEDIATE`
transaction whose `UPDATE` guards both the task side
(`assigned_to IS NULL`) and the agent side
(`NOT EXISTS (… assigned_to = agent AND status IN ('queued','claimed'))`), so
no task is assigned twice and no agent is loaded two-deep. A lost race writes
nothing.

### Stranded tasks

A ready pooled task with **no** idle role-match is left pooled and surfaced
**once** — a `dispatch_strand` event, a `%DROVER-4-DISPATCH` action line naming
the role and task id, and an orchestrator ping — so you see the herd needs (say)
a `deployer` rather than the task silently vanishing. It re-fires only after the
strand clears and recurs. Silent throughput loss is the one failure mode this
feature must never have.

## Gates (steering)

In `gated` mode, a task created `--gate` (meta `gate:<id> = required`) is
withheld by dispatch and surfaced three ways:

- a `gate_pending` chronicle event, emitted **once per unresolved gate**;
- a **GATES PENDING** section in `drover inbox`, alongside questions;
- the pending list in `drover dispatch status`.

Resolve it with two idempotent, race-guarded verbs:

```
drover gate approve <id>    # meta -> approved; next tick it dispatches normally
drover gate hold <id>       # meta -> held; withheld until re-approved
```

Gates only bite in `gated` mode — `auto` ignores the flag (full trust; select
`gated` if you want checkpoints). An **approval persists** across a
reclaim/redispatch: you approved the work, not the worker, so a redispatched
gated task that was already `approved` does not re-gate. Gate granularity is
per-task; every richer granularity (per-stage, per-risk) is policy the
orchestrator expresses by choosing which tasks to flag — zero engine change.

## Reclaim, review-reject, and poison protection

A **routed** task (`target_role IS NOT NULL`) that involuntarily leaves an
agent's hands is always returned to the **pool** (`assigned_to = NULL`), never
requeued to that agent — so the one-deep dispatcher re-picks a live worker.
This covers three gaps:

- **post-claim** — the lease-expiry pass nulls a routed task's assignee (a
  **pinned** task keeps today's requeue-to-self);
- **assign→claim** — a routed task still `queued` (no lease yet) whose assignee
  has gone stale is reclaimed by the dispatch pass;
- **review-reject** — `drover task fail` returns a routed task to the pool
  instead of bouncing it back to a worker drover has since loaded, preserving
  WIP = 1 across the bounce.

Every return-to-pool bumps a **dedicated** meta counter,
`dispatch_attempts:<id>` (independent of review's `attempts`). At
`dispatch_attempts ≥ max_dispatch_attempts` drover **parks** the task (logs
`dispatch_parked` once, pings the orchestrator) rather than cycling a poison
task through the whole herd — no auto-cancel.

## Backward compatibility

Fully backward-compatible. A task created with a positional `<to>` behaves
exactly as v0.10.0 and the dispatch pass never touches it (it updates only rows
`WHERE assigned_to IS NULL AND target_role IS NOT NULL`). A v0.10.0 `herd.db`
opens cleanly: the migration adds `target_role` as NULL to every row, all
existing tasks are pinned/depless, and the read-only GUI path tolerates the
pre-migration schema.
