# Post-hoc dependency editing (P4f)

`v0.15.0`. The write complement to [dep-render.md](dep-render.md): the dependency DAG you
could *see* since v0.14.0 is now one you can *edit*, from the CLI or from the board.

Before this, a prerequisite could only be expressed at task **birth**
(`task create … --after <ids>`). Reshaping a running plan meant cancelling and re-creating a
task. Steering — drover's whole thesis — means being able to say "hold this until the schema
lands" or "this no longer needs that" *while the herd runs*.

## CLI

```
drover task block   <task-id> --after <prereq-id>[,<prereq-id>…]
drover task unblock <task-id> --after <prereq-id>[,<prereq-id>…]
```

`block A --after B` inserts the edge "A depends on B" — identical column semantics to
`task create --after`, so there is no second mental model. One line is printed per edge, and
each line states what actually happened to the store:

```
$ drover task block t-od3xeu --after t-it5kyo
Blocked t-od3xeu on t-it5kyo
$ drover task block t-od3xeu --after t-it5kyo      # re-adding is not an error
t-od3xeu already blocked on t-it5kyo
$ drover task unblock t-od3xeu --after t-it5kyo
Unblocked t-od3xeu from t-it5kyo
$ drover task unblock t-od3xeu --after t-it5kyo    # removing an absent edge is a no-op
t-od3xeu was not blocked on t-it5kyo
```

Both are **token-free supervisor verbs**: no agent, no lease, no session. A multi-id
`--after` is applied per edge rather than atomically, so if one id fails the failure names
what was already applied and what was never attempted, then exits non-zero.

## What is refused, and why

| Refusal | Reason |
|---|---|
| `task <id> is already <status>; prerequisites only affect queued tasks` | Readiness gates only the `queued`→dispatch transition. Adding or removing a prereq on a `claimed`/`review`/`done`/`cancelled` task cannot withhold or advance it, so allowing the edit would put a lie on the board. Symmetric across both verbs. |
| `a task cannot depend on itself (<id>)` | — |
| `cannot depend on cancelled task <id>` | A cancelled prereq can never become `done`, so the edge would strand the task permanently. Every other prereq state is allowed: a `done` prereq is a satisfied-from-birth edge that documents intent; `queued`/`claimed`/`review` are ordinary pending prereqs. |
| `that edge would create a dependency cycle: c → a → b → c` | Creating edges at birth made cycles impossible *by construction* (you could only reference tasks that already existed). Post-hoc editing can close one, so the guard is mandatory — and the refusal names the **entire** closing chain, not just the two ids you typed, because on a transitive cycle the endpoints alone tell you nothing. |
| `task <id> does not exist` | Checked on both sides of the edge. |

Every rule is enforced in the store, inside the same `BEGIN IMMEDIATE` transaction that
performs the write — so a refused edit leaves the database byte-for-byte unchanged, and two
concurrent supervisors cannot each pass the cycle check and together commit a cycle.

## How the herd notices

There is no scheduler change and no cache to invalidate. Readiness is *computed*, never
stored: `ready_tasks`, `dispatchable_tasks` and `task_ready` are live SQL `NOT EXISTS`
queries over `task_deps` joined to `tasks.status`, re-read every tick. An edited edge is
therefore honored on the very next tick.

Readiness is **not monotonic** as of this release — this is the first writer that can make an
already-ready task un-ready — so every readiness-consuming *write* re-validates under its own
lock rather than trusting an earlier read:

- **`claim_task`** takes its dependency check under the write lock and re-asserts it in the
  guarded `UPDATE`. Without this, a `task block` landing mid-claim let a blocked task reach
  `claimed`, handing a worker exactly the work you had just forbidden.
- **`dispatch_ready`** re-checks readiness in its compare-and-swap, so a task blocked after
  the frontier was read is not assigned anyway.
- **Holding an already-dispatched pooled task returns it to the pool** in the same
  transaction (a `dispatch_reclaim` event records it), freeing the agent's WIP slot. Without
  this the task left the frontier for good: `dispatchable_tasks` requires `assigned_to IS
  NULL`, and reclaim only fires for a *stale* assignee. A pinned assignee is left alone — that
  is your routing choice, not drover's.
- **Backlog/momentum counts** are readiness-filtered, so a deliberately-held task no longer
  reads as claimable work. Otherwise the drover prodded the orchestrator to "assign or
  re-assign" work that `claim_task` refuses, while silencing the review-bottleneck prod aimed
  at the one party who could release the hold.

## Chronicle

Operator edits are a different fact from the automatic `task_unblocked` (which fires when the
last prerequisite completes), so they get their own verbs — the chronicle reads truthfully
about *who* changed the graph:

| kind | label | when |
|---|---|---|
| `task_blocked` | `BLOCKED` (amber) | an operator added a prerequisite |
| `task_dep_removed` | `EDGE −` (cyan) | an operator removed one |
| `task_unblocked` | `UNBLOCKED` (green) | the last prerequisite completed — automatic |

Both new verbs are agentless: no agent did this, you did. An idempotent re-add and a no-op
removal emit **nothing**, so the chronicle never claims a change that did not happen. Note a
satisfied-from-birth edge (`block A --after <already-done B>`) does emit `BLOCKED` for a task
that never stopped being ready — the edge is real and worth recording, even though nothing
was withheld.

## On the ObjectiveBoard

Select a node on the Arena tab's Objective Board to open its edit rail.

- Each current prerequisite appears as a chip with an `✕` that removes it.
- `[+ prerequisite]` arms **pick-mode**: click a second node and the edge is created in the
  direction "selected node depends on clicked node".
- In pick-mode, ineligible targets dim and refuse the click — already-a-prereq, would-cycle,
  and terminal (`done`/`cancelled`) nodes. The selected node stays bright: it carries the
  rail, and it simply cannot be its own prerequisite.
- `Esc` leaves pick-mode and keeps the selection; clicking bare canvas drops both.
- A non-`queued` node shows the same rail **read-only** — chips, no `✕`, no `+` — and says so.

Edits shell out to the CLI through the existing `herd_action` funnel, so the store
re-validates every one of them and the board never shows an edge the engine did not accept.
There is no optimistic update: the new edge appears when the snapshot watcher brings it. If
the store refuses, its own message is shown in the rail verbatim — including the full cycle
chain — rather than a guess about what went wrong.

## Out of scope

Drag-to-connect edges (click-two-nodes is the first cut), editing a claimed task's
prerequisites (refused by design, above), and reordering / priority / assignee editing on the
board.
