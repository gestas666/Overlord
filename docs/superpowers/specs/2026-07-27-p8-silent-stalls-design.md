# P7 — Silent Stalls (delivery, and the unanswered question) — Design

- **Slice:** P7
- **Branch:** `p7-question-liveness`
- **Off:** master `b082fd2` / v0.17.0
- **Target:** **v0.18.0**
- **Status:** spec

---

## 0. One-sentence thesis

**A drover herd can come to a complete, permanent stop while `drover doctor --herd`
prints all-OK** — because two of drover's delivery/recovery paths are conditioned on
state that has drifted from reality, and neither drift raises anything anywhere.

Both stalls below were reproduced against the shipped `target/debug/drover` (v0.17.0),
with controls. Neither requires a race, a crash, or an unsupported operation: each is
reached by a herd doing exactly what its own doctrine tells it to do.

---

## 1. Problem

Every prior slice shipped a capability. P7 ships a **property**: *if the herd stops,
something says so.* Today it can stop in silence, twice over, and drover's own health
check certifies the silence as healthy.

### 1.1 STALL A — the pinned task that becomes ready and nobody is told

A task created with an explicit assignee (`drover task create <from> <agent> --after …`)
is **pinned**. `Herder::dispatch_pass` skips pinned tasks by design
(`if task.target_role.is_none() { continue; }` — DISP-N01) and `dispatchable_tasks`
excludes them (`assigned_to IS NULL AND target_role IS NOT NULL`). The assignee therefore
receives exactly **one** `KIND_TASK_ASSIGNED` message, at create time — before the task is
ready. When the prerequisite later passes, `Store::pass_task` writes a `task_unblocked`
**events** row and **no message**. Nothing pushes the transition.

Verbatim repro (`scratchpad/pinned2`, three agents, one dependency):

```
=== 1. w2 does what its brief says: receive immediately ===
  Status: queued | priority 1 | attempt 1
  → Claim it: drover task claim w2 t-k3jz3r
=== 2. w2 obeys '→ Claim it' ===
Error: task t-k3jz3r is blocked — waiting on t-aw2434
=== 3. prereq completes ===
✓ Task t-aw2434 passed review.
=== 4. w2 is now READY. Does anything tell it? ===
No new messages. Run `drover receive w2 --wait` to keep listening.
=== 5. doctor's verdict ===
OK: no orphaned tasks on archived agents
OK: no started task has an unsatisfied prerequisite
OK: no agent holds more than one open task
OK: no archived agent holds a live lease
OK: no routed task is both assigned and blocked
OK: no dependency cycles
```

w2 now blocks on `drover receive w2 --wait` (default `--timeout 3600`), times out, re-runs
per doctrine, and gets nothing — forever. The work is ready. The agent is idle. The
dashboard is quiet. **Six OKs.**

Two aggravations found in the same repro:

- **The create-time message lies.** `print_received` renders the assignment with an
  unconditional `→ Claim it`, with no blocker annotation, for a task `claim_task` will
  refuse. The worker's first act on its first message is a guaranteed error. This is the
  *only* signal it ever gets about this task, and it is wrong at the moment it is read.
- **The assignee is not counted idle.** `idle_agents` excludes any agent owning a `queued`
  task, so w2 is simultaneously doing nothing and invisible to the idleness machinery.

Scope of the true half: **pinned tasks strand in all three dispatch modes.** For *pooled*
tasks (`task create --role`) the notification is redundant — `Store::dispatch_ready`
messages the winner and `dispatch_pass` re-reads `dispatchable_tasks()` every tick, so a
pooled task that unblocks re-enters the frontier next tick. The P6-era claim that "no agent
ever learns its task became claimable" is therefore **false for the default pooled path**
and **true and worse than stated for the pinned path** — and `orchestrator.md` drives
`drover plan` missions with pinned `--after` creates, so a first mission hits it.

### 1.2 STALL B — the question that outlives the agent that asked it

P4d exempted an agent with an unanswered question from the nudge, settle-prod and momentum
sweeps. **P6 added a fourth exemption at lease expiry** (`herd.rs:701-717`) — correctly, for
the case it names: P6 taught `ask` to the four claiming roles, so a worker that asks and
blocks would otherwise have its task requeued out from under it.

The exemption's predicate is `Store::agent_has_open_question`:

```sql
SELECT EXISTS(SELECT 1 FROM messages
  WHERE from_agent = ?1 AND answered_at IS NULL AND kind = ?2)
```

**It never checks that the agent still exists.** Three of the four exemption sites iterate a
roster that is already filtered to live agents (`stale_agents` selects `status = 'active'`;
settle-prod and momentum resolve through `find_by_role`). **The lease-expiry site is the only
one keyed off `task.assigned_to`** — a raw string that outlives the agent's archival. So it
is the only one that can be held by an agent that is gone.

And it is held **permanently**, because the one thing that clears it is refused:
`Store::answer_question` calls `require_active_agent(&question.from_agent)` inside the
transaction (BACK-F14, deliberate: never stamp an answer that cannot be delivered).

Verbatim repro (`scratchpad/strand1`) — a worker claims, asks exactly what its P6 brief
teaches, and then leaves:

```
Claimed t-ga5vsd. Lease: 15 minutes — finish or it requeues.
Asked the operator (question #2, from w1).
w1 archived. Unread work was preserved.

WARN: archived agent w1 holds a live lease on t-ga5vsd — no reclaim until 2026-07-26T13:27:10Z
```

That WARN is **a promise drover cannot keep.** After the lease expires:

```
$ drover doctor --herd
OK: no archived agent holds a live lease          ← the check goes quiet
$ drover herd            # supervisor, ~2 ticks
t-ga5vsd|claimed|w1                               ← never reclaimed
$ drover reply 2 "use oauth2"
Error: cannot answer question #2: w1 is no longer active (the question is still open)
```

**Control** (`scratchpad/control1`) — identical sequence with the `ask` removed:

```
before: t-ab27zx|claimed|w1
after:  t-ab27zx|queued|w1          ← self-heals exactly as designed
```

So the exemption is the cause, the strand is permanent, and the check whose own doc comment
says *"Self-heals at lease expiry (15 min)"* reports **OK** at precisely the moment the
strand becomes permanent — because it only reports leases with `expires > now`.

Recovery exists but is undiscoverable and incomplete: `drover task requeue t-ga5vsd` returns
the task to `queued` while leaving `assigned_to = w1`, i.e. pinned to an archived agent. No
verb clears the question, so it also sits in `drover inbox` forever, unanswerable, with no
indication its asker is gone.

### 1.3 The root cause `leave` contributes

`Store::unregister_agent` flips `status = 'archived'` and logs a `leave` event. **It does not
touch the agent's tasks.** `cmd_leave` then prints *"Unread work was preserved"* — true of
messages, false of the claimed task, which is silently orphaned. Restoring lease-expiry
self-healing (§1.2) makes the strand recoverable in ≤15 min; reclaiming on `leave` makes it
not happen at all. This is the engine gap P5 filed behind doctor WARN ③.

### 1.4 The doctrine contradiction that manufactures dangling questions

`cmd_ask` ends with:

```
Asked the operator (question #2, from w1).
Keep working — the answer arrives on your next `drover receive w1`.
```

Six model-facing carriers say the opposite — `BRIEF_ASK_LINE` (*"then WAIT for the reply on
`drover receive <you> --wait` before compiling further"*), `BRIEF_NO_GOAL_LINE`, and the four
role briefs P6 amended. An agent that believes the CLI keeps working, may finish, and may
exit — leaving exactly the dangling question §1.2 turns into a permanent stall. The
contradiction is not merely untidy: it is upstream of STALL B.

---

## 2. ⚠ Corrections — premises that did NOT survive grounding

Recorded so nobody re-derives them. Each was measured against source and, where noted,
against the shipped binary.

1. **`leave` "is unauthenticated, so any caller can archive any agent" — MISSCOPED; do not
   ship it as an authz fix.** `check_session` is not an authorization check for *any* verb.
   drover has no ambient caller identity: it reads the expected token from the DB for the id
   the caller supplied, compares that value against itself, then compares a shared 0644
   workspace file — and `session::validate` returns `Ok(())` when no file exists.
   Impersonation was demonstrated on the two verbs that *do* call it (`drover send worker-1 …`
   and `drover task claim worker-1 …` both succeed from a caller that is not worker-1).
   `leave` is not a hole relative to those; it is the same non-boundary. `src/verbs.rs` already
   ships `leave` as `Audience::Operator` carrying that reason. Adding a check to one verb while
   `send`/`claim`/`requeue`/`goal done` stay impersonable buys no safety and reads as theater
   to the audience that reads the code. **drover's stated honesty — "self-declared and
   unverified, like every other agent-facing verb" — is an asset; do not replace it with a fake
   boundary.** What IS in scope from that verb is its *liveness* consequence (§1.3).
2. **`task pass`/`fail` "need a store-side reviewer-only role check" — NEGATIVE EV.** The code
   fact is true (the store's guard vocabulary is existence + status + assignment; role is never
   consulted for authorization anywhere). Enforcing it would break the shipped `duo` preset,
   kill the documented dash override, refuse a call `orchestrator.md` itself commands, lock out
   custom-role herds, and force ~15 test rewrites — to enforce a rule `src/verbs.rs` contradicts.
   **Not in P7.**
3. **`goal set --as` provenance — NEGATIVE EV, and it risks un-shipping a P6 decision.** There
   is a second `"human"` hardcode the filed claim never named (`src/tui/palette.rs`'s `goal set`
   arm); both surfaces are the operator's own hands, so both record the truth. The other four
   goal writers are already honest, and P6 rewrote `BRIEF_NO_GOAL_LINE` specifically so the
   orchestrator never calls the verb. **Not in P7.**
4. **Custom roles get "no doctrine at all" — FALSE as stated, and a doctrine slice, not this
   one.** A custom-role agent gets `JOIN_BODY` (15 verbs) plus three fallback lines; measured
   with drover's own matcher it satisfies **15 of 24** agent-facing obligations. The two it
   misses among the 13 every-role obligations are exactly P6's `--as` safety pair (`ask`,
   `backlog add`). Real, and worth a slice — but it is P6-shaped (doctrine coverage), and folding
   it in here would make P7 a grab-bag. **Filed, not built.**
5. **"A cancelled prerequisite silently wedges its dependents forever" — DISPROVED.** Author's
   own hypothesis, tested and killed: `unsatisfied_deps` does treat `cancelled` as
   never-satisfying (`WHERE p.status != TASK_DONE`), but `task cancel` **cascades**:
   `Cancelled t-0lrsc2 and 1 dependent task(s): t-p9o1zw`. The dependent is cancelled, not
   stranded. No defect. Recorded because the code comment invites the wrong conclusion.
6. **"No agent ever learns its task became claimable" — half false.** True for pinned, false for
   pooled (§1.1). The distinction is the whole design of the fix.
7. **`drover reply` "has no caller check, so any agent can answer any question — and doctrine
   sends the orchestrator there" — REAL BUT HALF WRONG, and the wrong half is the reachability.**
   The code fact holds: `cmd_reply` takes no actor, calls `check_session` zero times, and the
   store stamps the answer as the supervisor — so an agent that runs it answers a question meant
   for the human, `answered_at` is stamped, and both operator surfaces filter
   `WHERE answered_at IS NULL`, so the question **vanishes from the human's queue** and they
   never learn they were asked. That defeats P4d's premise. **But the claimed doctrine path does
   not exist:** `src/verbs.rs` already classifies `reply` as `Audience::Operator`, so by P6's own
   invariant no role brief teaches it; `orchestrator.md:45` merely names `drover inbox` as where
   a withheld task is visible, and `setup.rs:72`'s "claim tasks, do work, review, reply" is
   English prose, not a command form (P6's matcher does not score it). Reaching this requires an
   agent to invent the verb from `drover --help`. **Real, unguarded, worth fixing in P8 — but
   file it as an unguarded hole, not as a doctrine-directed one.**

---

## 3. Design

Seven changes. Every one is additive or a narrowing; none introduces schema, a new verb, or a
GUI surface.

### 3.1 `Store::agent_is_awaiting_answer` — the exemption predicate, narrowed (STALL B)

New pub fn, beside `agent_has_open_question`:

> An agent is *awaiting an answer* iff it is **active** and holds an unanswered question.

`agent_has_open_question` stays as the honest primitive (it is what its name says, and its
existing tests pin it). All **four** exemption sites switch to the new predicate:
`herd.rs:701-717` (lease expiry), `:786` (nudge), `:936` (settle-prod), `:1096` (momentum).

Three of the four are no-ops today because their callers already filter to active agents. They
change anyway, deliberately: **the exemption's correctness must hold at the site, not by
accident of what the caller happened to iterate.** That accident is exactly what made the
fourth site wrong.

Required test (must be proven to bite — remove the fix and it fails): the §1.2 sequence —
claim → ask → leave → expire the lease → tick → the task is `queued`. Plus a companion
asserting a **live** asker is still exempt, so the fix does not re-open the P6 gap it protects.

### 3.2 `leave` reclaims what it archives (STALL B root cause)

`unregister_agent` requeues the departing agent's claimed tasks **in the same transaction** as
the archival, **through the same routed-vs-pinned reclaim helper the lease-expiry pass uses.**

The shared helper is not stylistic. DEP-F07 is this codebase's most-repeated defect — a guard
applied to one of two reclaim paths — and it has recurred across P4b-2 and P4f. A second copy
of the routed/pinned/poison-park logic here would be the third recurrence by construction.

`cmd_leave`'s output stops implying everything was preserved and names what moved.

### 3.3 A pinned assignee is told when its task becomes ready (STALL A)

One private helper, called wherever a queued task transitions to ready:

> If the newly-ready task is **pinned** (`assigned_to` set, `target_role` none), insert a
> message to that assignee in the same transaction.

Pooled tasks get nothing new — `dispatch_ready` already messages the winner, and adding a second
message would double-notify the default path.

Call sites today: `Store::pass_task` (the only `task_unblocked` emitter) and
`Store::remove_task_dep` (`drover task unblock` can make a task ready and emits only
`task_dep_removed`). **A test must assert both paths notify**, phrased so a future third
transition-to-ready path cannot silently skip it.

### 3.4 A blocked assignment must not say "→ Claim it" (STALL A aggravation)

`print_received`'s task-assignment render names the blockers when the task is blocked and offers
an honest next step instead of an instruction that is guaranteed to error.

### 3.5 `cmd_ask` stops contradicting six doctrine carriers (§1.4)

The trailing line becomes WAIT-shaped, agreeing with `BRIEF_ASK_LINE`. A test pins the agreement
between the CLI's own output and the doctrine constant, so the two cannot drift apart again —
the P6 pattern (a statically-tested carrier) applied to a second contradiction.

### 3.6 A departed asker's question can be retired (STALL B tail)

- `drover inbox` marks a question whose asker is no longer active.
- `drover reply` to such a question **closes** it — stamps `answered_at`, inserts **no** delivery
  message, and says so — instead of refusing forever.

BACK-F14's intent is preserved exactly: we still never claim a delivery that cannot happen. What
changes is that a question whose asker is gone stops being immortal. Without this, §3.1 leaves
the strand fixed but the inbox permanently dirty, with no verb that can clean it.

### 3.7 `doctor --herd`: one new WARN, and one rationale that becomes true again

- **New WARN — an unanswered question held by a non-active agent.** The state §3.1 stops
  *trusting* is still worth *reporting*.
- **`archived-live-lease`'s doc comment** — *"Self-heals at lease expiry (15 min)"* — is false on
  v0.17.0 and true again after §3.1/§3.2. It is corrected in place with a note naming why it was
  false, so the next reader does not re-derive it.

**WARN, not FAIL, and the P5 rule is why:** `Herder::respawn`'s archive-then-spawn window can
produce a question held by a briefly-archived agent on a fully compliant herd. *A check that can
fire on a herd which followed drover's own doctrine is not an invariant.* No new FAIL-tier check
is added, and saying so plainly is part of the deliverable.

---

## 4. Honest limits (stated so nobody over-trusts this)

- **STALL A is fixed for pinned tasks at the two transitions that exist today.** The guard against
  a third path is a test over the known transitions, not a type-level impossibility. A future
  writer that readies a task by some new route can still skip the notification; the test names
  that obligation, it does not enforce it structurally.
- **§3.1 narrows an exemption; it does not bound it in time.** A *live* agent that asks and is
  never answered is still exempt from all four sweeps, forever, by design — that is P4d's
  intended behavior and P7 does not change it. The operator's visibility into it is `drover
  inbox` and the new WARN, not a timeout.
- **A crashed-but-not-archived asker stays exempt.** Its DB row is still `active`, so §3.1 does
  not reach it. It remains answerable (`reply` works while active), so the operator has a way out
  — but nothing pushes them toward it. Bounding the exemption for a non-heartbeating agent is
  filed, not built (§5).
- **Measured, and worth recording:** `receive --wait` heartbeats every `HEARTBEAT_INTERVAL` (30 s,
  `watch.rs`) for the full `--timeout` (default 3600 s), against a 120 s stale threshold
  (`config.rs`). So an agent genuinely holding the wait is **never** in `stale_agents`, and the
  P4d nudge exemption's stated rationale — *"legitimately quiet"* — describes a case it cannot
  reach. Its only reachable effect is on agents that have stopped heartbeating. P7 does not act on
  this beyond §3.1; it is recorded because it is load-bearing for anyone who touches that
  exemption next.
- **No live-herd proving run.** As with P5 and P6, everything here is tested plus hand-reproduced
  against the debug binary in a scratch workspace. `LIVE_RUNTIME=claude ./sim/live.sh` remains
  never-executed.

---

## 5. Out of scope (YAGNI / deliberate, with the reason)

- **Any authorization or session change.** §2.1 — negative EV and dishonest.
- **`task pass`/`fail` role enforcement**, **`goal set --as`**. §2.2, §2.3 — negative EV.
- **Custom-role doctrine.** §2.4 — real, but a doctrine slice; folding it in makes P7 a grab-bag.
- **A timeout on the open-question exemption for a live agent.** §4 — changes P4d's intended
  behavior and needs its own product call.
- **GUI surfacing** of the new WARN or the ready-notification. The Deck already renders questions
  and the chronicle; no new DTO is worth it on the first cut.
- **A `task_unblocked` chronicle verb change.** The event already has a label (`snapshot.rs`:
  `("UNBLOCKED", "v-green")`); P7 adds delivery, not vocabulary.
- **Notifying pooled assignees.** §3.3 — `dispatch_ready` already does; a second message would
  double-notify the default path.

---

## 6. Done means

- Both §1 repros, run against the built binary, end with the herd moving instead of silent.
- Every §3 change carries a test proven to bite (remove the fix → the test fails).
- `./gate.sh` GREEN, with the version-bump commit gated **before** the merge.
- The dead claims in §2 are in the repo, not only in a session transcript.
