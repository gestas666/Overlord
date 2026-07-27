# P8 — Silent Stalls (delivery, and the unanswered question) — Design

- **Slice:** P8
- **Branch:** `p8-silent-stalls`
- **Off:** master `982f051` / v0.18.0
- **Target:** **v0.19.0**
- **Status:** spec, **AMENDED 2026-07-26 after P7 shipped — read §0 before §1**

---

## 0. ⚠⚠ AMENDMENT — what P7 already delivered, and what this spec got wrong

This spec was written *during* P7, when P7 was expected to be this slice. P7 shipped
**lifecycle** instead (`drover down`, `up` preflight, honest join count, workspace-free
`doctor`, `clean` refuses over a live herd, LICENSE + CI, the citation invariant) — and in
doing so **shipped two of the seven changes below**. An eight-way grounding sweep re-measured
every claim in §1–§3 against master `982f051`, with live repros. What follows supersedes the
prose it names. **Where §0 and §1–§6 disagree, §0 is right.**

### 0.1 SHIPPED BY P7 — do not build

- **§3.2 (`leave` reclaims what it archives) is DONE.** `store.rs:Store::retire_agent` archives
  **and** reclaims in one `ImmediateTx` (routed → `pool_return_in_tx`, pinned →
  `requeue_task_in_tx`, poison counter deliberately not bumped); `main.rs:cmd_leave` and
  `herd.rs:retire_herd` both call it; CHANGELOG 0.18.0 ships it. Verified live: `drover leave w1`
  now prints `↩ t-… requeued — still pinned to w1` and the row is `queued` with a NULL lease.
  **§3.2's literal instruction — "`unregister_agent` requeues … in the same transaction" — is now
  actively wrong.** `unregister_agent` is the *restart-shaped* archive (`Herder::respawn` and
  `herd::up` re-register the same id moments later and must NOT have the in-flight task
  released), and three tests pin that split:
  `store.rs:unregister_agent_leaves_the_claimed_task_alone`,
  `store.rs:repeated_respawns_never_walk_the_poison_counter`,
  `doctor.rs:archived_live_lease_warns_inside_a_respawn_archive_window`. **Do not merge the two.**
- **§3.2's "shared routed-vs-pinned reclaim helper" was impossible as written.**
  `Herder::reclaim_or_park` is a *private method on `Herder`*, a layer above `Store`, and it calls
  `Store::return_to_pool`, which opens its own `ImmediateTx` — nested `BEGIN IMMEDIATE` is a hard
  SQLite error. What P7 actually shared is the **row-move primitive** on each arm
  (`pool_return_in_tx` with `return_to_pool`; `requeue_task_in_tx` with `requeue_task`, guard
  included). That is the DEP-F07 protection; the *policy* split is deliberate.
- **§3.7's second bullet is DONE.** The string it quotes — *"Self-heals at lease expiry (15 min)"*
  — no longer exists; P7 rewrote `doctor.rs:check_archived_live_lease`'s whole doc comment and it
  already names the surviving producer. What survives of the bullet is narrower: the replacement
  text still ends on a self-healing promise (*"…until the lease expires …, which is why the check
  stays a WARN and self-heals"*) that is **false whenever the archived owner holds an unanswered
  question**. Correct that clause; preserve the rest.

### 0.2 THE STATED REPRO IS DEAD — and its required test would have been VACUOUS

§1.2's sequence is **claim → ask → leave → expire the lease → tick**, and §3.1 makes "the task is
`queued`" the proof that the fix bites. On master, `leave` sets the task to `queued` and clears
the lease *inside the archival transaction*. **That assertion is therefore true with the fix and
without it** — a green test measuring nothing, this project's signature failure mode, written
into the spec as its own acceptance criterion.

**STALL B itself is still real.** Re-proved on master with a control: two pinned+claimed tasks,
`w1` asked a question and `w2` did not, both agents archived the way `unregister_agent` archives
them, both leases expired, supervisor ticked →

```
BEFORE: t-3xrb0q|claimed|w1    t-8nt693|claimed|w2
AFTER:  t-3xrb0q|claimed|w1    t-8nt693|queued|w2     ← w1 never reclaimed; w2 self-healed
doctor: OK: no archived agent holds a live lease
```

Only the **producer** changed. The two surviving producers are the two remaining
`unregister_agent` callers, and on their error paths the archival is **permanent**:
`herd.rs:Herder::respawn` (`unregister_agent` then `host.spawn_agent(&spec)?` — the reactivation
sits only on the join-timeout path, not the spawn-error path) and `herd.rs:up`'s
leftover-registration clear (no reactivation fallback at all). `herd.rs:retire_herd` skips
non-active rows, so once the strand exists **`drover down` cannot clear it either.**

Any §3.1 test must reach the state through `Store::unregister_agent` with a backdated
`lease_expires_at`, exactly as `doctor.rs:archived_live_lease_warns_inside_a_respawn_archive_window`
already does — never through `leave`.

### 0.3 NEW — the stall P7 made *more* reachable, and the predicate that kills both

`Store::retire_agent` reclaims **tasks**. It never touches `messages`. So the documented restart
cycle — `drover down`, then `drover up` — archives every agent with its unanswered questions
intact, and `up` re-registers **the same ids**. `agent_has_open_question` then returns true for
the *new* incarnation, and that incarnation is exempt from **all four** supervision sweeps
(lease expiry, nudge, settle-prod, momentum) **forever**, on the strength of a question a process
that no longer exists asked and that this one has never seen.

Both stalls have the same shape: *an exemption keyed on a fact that has drifted from reality.*
One predicate closes both, with no schema change, because `register_agent_unique` rewrites
`joined_at` on every reactivation:

> An agent is **awaiting an answer** iff it is **active** *and* holds an unanswered question
> asked **during its current registration** (`created_at >= joined_at`).

This supersedes §3.1's "iff it is active and holds an unanswered question". The `active` half
fixes §0.2's strand; the incarnation half fixes the `down`→`up` exemption. Consequently **§3.1's
claim that three of the four sites are no-ops today is no longer true** — the incarnation clause
changes behaviour at all four.

**Rejected alternative:** retiring the departing agent's questions inside `retire_agent`.
Stamping `answered_at` on departure deletes the row from both operator surfaces — the human is
never told they were asked, which is the exact defeat of P4d that §2.7 already files as a defect.

### 0.4 CORRECTIONS to §3.3–§3.7 that would otherwise produce wrong code

1. **§3.3 must not use `send_message`.** It calls `require_active_agent(to)`; the `?` escapes the
   open `ImmediateTx` and `ImmediateTx::drop` rolls back — so `drover task pass` would **hard-fail
   whenever the pinned assignee is archived**, a live regression on a shipped verb, reachable in
   three commands. Use the private `Store::insert_message` (or the raw in-tx `INSERT` its four
   sibling senders use). A message to an archived pinned assignee is the *correct* outcome: `up`
   re-registers the id and the message is waiting on rejoin. **P4f recorded this exact lesson for
   the sibling verb `task block` — in a comment, which did not transfer itself here.**
2. **§3.3 must capture was-blocked BEFORE the delete in `remove_task_dep`.** That fn has no
   pre-DELETE readiness read, and removing an *already-satisfied* prereq from an *already-ready*
   task is legal (`depending_on_a_done_task_is_still_valid`). Post-delete readiness alone would
   fire a phantom notification on every such removal.
3. **§3.3 reuses `KIND_TASK_ASSIGNED`; it does not add a kind.** A new kind falls through
   `print_received`'s `_` arm — which would tell the worker to *send a chat reply* — and renders
   dim and iconless in `tui:draw_feed`. Reusing the kind means §3.4's blocker-aware render serves
   both the create-time and the became-ready message with no new consumer.
4. **§3.4 must use `store.task_blockers`, not `unsatisfied_deps`** (private; calling it from
   `main.rs` is E0624). And `→ Claim it` has **three** arms, not two: the `println!` is a sibling
   of the `if let Some(task)` block, so it also fires when the task row is missing (printing
   `drover task claim w2 unknown`) and when the task is already claimed or done. The blockers read
   must not be error-swallowed with `.ok().flatten()` back into the "claim it" arm.
5. **§3.5 has no CLI-side constant to pin.** `cmd_ask`'s line is an inline `println!` that
   interpolates the agent id, and `tests/cli.rs` cannot import from the binary crate. The wait line
   must be extracted into `herd.rs` beside `BRIEF_ASK_LINE` as a const + builder. And the
   agreement test must pin the **shape** via `verbs::names_verb_with(line, "receive", &["--wait"])`
   — not the token "WAIT", which only two of the carriers use.
6. **There are SEVEN carriers, not six.** `roles/orchestrator.md` step 6 is the most emphatic of
   them, and the orchestrator is the role `cmd_ask` defaults to when `--as` is omitted.
7. **§3.6 must not silently close.** The Deck's QuestionsTray shells flagless `drover reply` and
   `Deck.tsx:fire` reads only `.ok` — so an auto-close turns today's loud, wrong `REPLY · failed`
   into a green `REPLY · fired` with the answer silently undelivered: P8 manufacturing the exact
   failure class P8 exists to kill. The close is therefore an **explicit `--close` flag** (a flag,
   not a verb, so §3's "no new verb" holds). Flagless `reply` keeps failing, and its error now
   names the remedy. **And closing a question whose asker is still ALIVE must wake it:**
   `cmd_receive`'s wait loop returns only on `has_unread_messages` or the deadline — it never
   observes `answered_at` — so a silent close would leave an asker sitting on the
   `receive --wait` its own brief mandates, forever, while §3.1's now-cleared exemption lets the
   lease-expiry pass take its task away. The close therefore inserts a `KIND_SYSTEM` "closed
   without an answer" notice for a live asker. It still never claims an answer was delivered.
8. **§3.6's inbox marker must be a correlated subquery, not a JOIN.** `agents` and `messages` both
   have an `id` column, and `open_questions` interpolates an unqualified
   `answer_default_projection()` — a JOIN gives a runtime *"ambiguous column name: id"*. Adding
   `asker_active` to `QuestionRecord` is also E0063 in **two** `gui/src-tauri` struct literals,
   which root `cargo test` never compiles (standalone crate; `./gate.sh` catches it).
9. **§3.7's new WARN would fire on every stopped herd** — `down` archives everyone *except the
   supervisor* (`retire_herd` skips `SUPERVISOR_ID`, by design and by test), and nothing retires a
   question. So the scoping predicate is **"no non-supervisor agent is active"** — a naive "no
   agents active" test could not fire **on the `down` path**, because `retire_herd` leaves the
   supervisor row active.

   > **⚠ AMENDED in-repo after the whole-branch review.** This item originally read *"a naive 'no
   > agents active' test can **never** fire, because `insert_question` refuses unless the
   > supervisor is registered"*. **The absolute is false and so was its reason.**
   > `insert_question` requires the supervisor active *at the moment the question is asked* and
   > says nothing about later; and `drover leave drover` archives the supervisor like any other id
   > (`main.rs:cmd_leave` → `Store::retire_agent`, which has no supervisor guard). An entirely
   > empty `list_agents(false)` with an open question outstanding is therefore **reachable**. The
   > shipped predicate is silent in that state too, so the *behaviour* the item asks for is
   > unchanged — what narrows is the justification: the naive test is dead on the ordinary path,
   > not everywhere, and a spec that says "never" invites the next writer to rely on it.

   The check also covers the §0.3 state (a question predating its asker's current
   registration), since that is the other half of "a question nobody is waiting on" — but it must
   emit a **different remedy** for it: that question is still answerable *and deliverable* to the
   rejoined agent, so telling the operator to `--close` it would destroy live work.
10. **`docs/doctor.md` is doctrine and is already wrong**: it pins "Two of the five checks" and
    its ③ still claims `drover leave` archives without requeuing. A sixth check makes the count
    wrong twice over.

### 0.5 Also folded in (one line, filed by P7, not ridden into it)

`teams::list_teams` advertises `.yaml` **or** `.yml`; `teams::load_team` reads only
`<name>.yaml`. A `.yml` team is therefore listed and then refused *by an error that lists it*.
The repo is public; this is a first-run cliff and it is one line plus a test.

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

> **⚠ AMENDED — §0.2, §0.3.** The predicate below is superseded by the two-clause version
> (**active** *and* **asked during the current registration**), the "three of four are no-ops"
> claim is now false at all four sites, and the required test at the end of this section
> **cannot fail as written** — it must reach the state through `Store::unregister_agent`.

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

> **⛔ SHIPPED BY P7 — DO NOT BUILD. §0.1.** `Store::retire_agent` does this; `unregister_agent`
> stays non-reclaiming **by design** and three tests pin that. Following the paragraph below
> literally breaks them and re-creates DEP-F07.

`unregister_agent` requeues the departing agent's claimed tasks **in the same transaction** as
the archival, **through the same routed-vs-pinned reclaim helper the lease-expiry pass uses.**

The shared helper is not stylistic. DEP-F07 is this codebase's most-repeated defect — a guard
applied to one of two reclaim paths — and it has recurred across P4b-2 and P4f. A second copy
of the routed/pinned/poison-park logic here would be the third recurrence by construction.

`cmd_leave`'s output stops implying everything was preserved and names what moved.

### 3.3 A pinned assignee is told when its task becomes ready (STALL A)

> **⚠ AMENDED — §0.4.1–3.** Never `send_message` (it would make `task pass` hard-fail on an
> archived assignee and roll back); capture was-blocked **before** the DELETE in
> `remove_task_dep`; reuse `KIND_TASK_ASSIGNED` rather than adding a kind.

One private helper, called wherever a queued task transitions to ready:

> If the newly-ready task is **pinned** (`assigned_to` set, `target_role` none), insert a
> message to that assignee in the same transaction.

Pooled tasks get nothing new — `dispatch_ready` already messages the winner, and adding a second
message would double-notify the default path.

Call sites today: `Store::pass_task` (the only `task_unblocked` emitter) and
`Store::remove_task_dep` (`drover task unblock` can make a task ready and emits only
`task_dep_removed`). **A test must assert both paths notify**, phrased so a future third
transition-to-ready path cannot silently skip it.

> **⚠ AMENDED in-repo after the fold verification (§0's method: a dead premise dies in the repo,
> not only in a transcript).** *"Wherever a queued task transitions to ready"* is **not** the whole
> obligation, and scoping the spec to it is what let the same defect ship three times. The promise
> `main.rs:print_received` prints is broken just as completely by a writer that makes the ready
> transition **impossible** or hands it to **somebody else** — and two such writers existed the
> whole time:
>
> - `Store::cancel_task` — cascade-cancels the dependent, so no transition can ever follow.
>   Fixed by `Store::notify_pinned_cancelled`.
> - `Store::requeue_task_in_tx` with `--to` — the ready message goes to the NEW assignee, and the
>   agent that read the promise is told nothing. Live-reproduced at HEAD *after* the cancel fix
>   shipped. Fixed by `Store::notify_pinned_reassigned`.
>
> The obligation is therefore stated once, as a **register naming every writer** — including the
> deliberately exempt ones and why — on `Store::notify_pinned_ready`'s doc comment. That register,
> not this section, is the authority a fifth writer must be checked against.

### 3.4 A blocked assignment must not say "→ Claim it" (STALL A aggravation)

> **⚠ AMENDED — §0.4.4.** Use `store.task_blockers` (`unsatisfied_deps` is private). Three arms,
> not two — the `→ Claim it` line also fires with no task row at all.

`print_received`'s task-assignment render names the blockers when the task is blocked and offers
an honest next step instead of an instruction that is guaranteed to error.

### 3.5 `cmd_ask` stops contradicting six doctrine carriers (§1.4)

> **⚠ AMENDED — §0.4.5–6.** There is no CLI-side constant to pin: extract one into `herd.rs`
> beside `BRIEF_ASK_LINE`. Pin the SHAPE (`verbs::names_verb_with(line, "receive", &["--wait"])`),
> not the token "WAIT". **Seven** carriers, not six — `roles/orchestrator.md` step 6 is one.

The trailing line becomes WAIT-shaped, agreeing with `BRIEF_ASK_LINE`. A test pins the agreement
between the CLI's own output and the doctrine constant, so the two cannot drift apart again —
the P6 pattern (a statically-tested carrier) applied to a second contradiction.

### 3.6 A departed asker's question can be retired (STALL B tail)

> **⚠ AMENDED — §0.4.7–8.** The close is an explicit **`drover reply <id> --close`**; flagless
> `reply` keeps failing (loudly, for the GUI's sake) and names the remedy. The inbox marker is a
> correlated subquery, not a JOIN, and adding `asker_active` to `QuestionRecord` is E0063 in two
> `gui/src-tauri` test literals that root `cargo test` never compiles.

- `drover inbox` marks a question whose asker is no longer active.
- `drover reply --close` on such a question **closes** it — stamps `answered_at`, inserts **no** delivery
  message, and says so — instead of refusing forever.

BACK-F14's intent is preserved exactly: we still never claim a delivery that cannot happen. What
changes is that a question whose asker is gone stops being immortal. Without this, §3.1 leaves
the strand fixed but the inbox permanently dirty, with no verb that can clean it.

> **⚠ AMENDED in-repo after the whole-branch review — "immortal" overstated it, and the overstatement
> shipped.** A departed asker's question is undeliverable, not dead: **re-registering the id makes
> it answerable again**. Measured on both routes back — `ask` → `leave` → `join` → `reply` delivers
> and threads, and `ask` → `down` → `join` → `reply` lands with the asker's `receive` showing it
> under `↳ in reply to #N`. Written as though `--close` were the only exit, this bullet produced three
> surfaces — `cmd_inbox`, the `reply` failure message and the new `doctor` check — that offered the
> **destructive** exit alone, so an operator following the only advice on offer threw away
> recoverable work. All three now print one shape, rejoin first (`herd.rs:departed_asker_exits`).
> `--close` remains what this section adds, and it is still the only way to retire a question
> nothing will ever answer.

### 3.7 `doctor --herd`: one new WARN, and one rationale that becomes true again

> **⚠ AMENDED — §0.1, §0.4.9–10.** The new WARN covers *both* halves of "a question nobody is
> waiting on" (asker not active **or** question predates the asker's current registration), is
> **suppressed on a stopped herd** (`down` archives everyone, so an unscoped check fires on the
> most ordinary operator action), and its wording names its own exit. The second bullet's quoted
> string no longer exists — only its surviving self-healing clause is corrected.
> **`docs/doctor.md` ships with it**: the tier-count sentence, a numbered section for the sixth
> check, and ③'s producer paragraph, which still asserts the pre-P7 `leave` behaviour.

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

- **STALL A is fixed for pinned tasks at the four writers that exist today** — `pass_task` and
  `remove_task_dep` (ready), `cancel_task` (impossible), `requeue_task_in_tx --to` (handed away).
  The guard against a fifth is a **register of who owes the assignee a message**, written on
  `Store::notify_pinned_ready`, plus a test per writer. It is documentation and tests, **not a
  type-level impossibility**. A future writer can still skip it, and this branch is the evidence
  that it will: the register exists because the same defect shipped three times, twice inside the
  commits that were fixing it.

  > **⚠ AMENDED in-repo after the fold verification.** This bullet said *"the two transitions that
  > exist today"* and named the guard as *"a test over the known transitions"*. Both were written
  > before `cancel_task` and `requeue_task_in_tx` were found, and the count was wrong when it was
  > written — those two writers pre-date the spec. See §3.3's amendment.
- **§3.1 narrows an exemption; it does not bound it in time.** A *live* agent that asks and is
  never answered is still exempt from all four sweeps, forever, by design — that is P4d's
  intended behavior and P8 does not change it. The operator's visibility into it is `drover
  inbox` — the P4d surfaces, unchanged — not a timeout and **not** the new WARN.

  > **⚠ AMENDED in-repo after the whole-branch review (§0's method: a dead premise dies in the
  > repo, not only in a transcript).** This bullet originally said the visibility was *"`drover
  > inbox` **and the new WARN**"*. **The new WARN is silent for exactly this state, deliberately
  > and by test** (`doctor.rs:stranded_question_is_silent_while_a_live_asker_waits`): a live agent
  > waiting on a question it asked during its current registration is the doctrine-blessed use of
  > `drover ask`, and a check that fires on it is noise — the same P5 rule §3.7 is built on. What
  > shows this state is therefore only what already showed it before P8: `drover inbox` (and
  > `--json`), the Deck's QuestionsTray and the VOX hail when it landed — every one of them a
  > listing, none of them an escalation. Nothing ages it, nothing re-raises it.
  >
  > What P8 *did* add here is not visibility but an **exit**: `drover reply <id> --close
  > "<reason>"` (§3.6) resolves the question, and because this asker is alive it is woken with a
  > `KIND_SYSTEM` notice saying no answer is coming — so the operator's position on a never-answered
  > live asker is no longer read-only. The limit this bullet exists to state survives intact: the
  > operator still has to look.
  >
  > (The first sentence's *"P7 does not change it"* now reads **P8** — it is a claim about THIS
  > slice's behaviour. "P7" elsewhere in §1–§6 is this spec's working name for the slice, and §0's
  > opening records why.)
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

> **⚠ AMENDED.** "Both §1 repros" is now wrong twice: §1.2's transcript no longer reproduces
> (P7 closed the `leave` producer), and a reviewer checking it would sign off a slice that did
> nothing. The three repros that must flip are **§1.1 (STALL A, both transitions)**, **§0.2
> (archived asker, reached via `unregister_agent`)** and **§0.3 (`down`→`up` stale question)**.

- Those three repros, run against the built binary, end with the herd moving instead of silent.
- Every §3 change carries a test proven to bite (remove the fix → the test fails).
- `./gate.sh` GREEN, with the version-bump commit gated **before** the merge, plus
  `RUSTFLAGS="-D warnings"` on both `--no-default-features` builds — CI sets it and `gate.sh`
  does not, which is how a helper called only from a `cli`-gated module ships as `dead_code`
  green locally and red on the first public push.
- **The sims are a regression net here, not a proving net, and the report must say so.**
  `simup.sh` creates pinned tasks with no `--after` at all and `live.sh`'s fake tier creates only
  *pooled* `--after` tasks, so neither can see STALL A; `fake_agent.py` reads `receive --json`,
  which returns before §3.4's render. They must stay green and they prove nothing about P8.
- The dead claims in §2 **and §0** are in the repo, not only in a session transcript.
