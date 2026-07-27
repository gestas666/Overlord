# `drover doctor --herd` — herd-state checks

`drover doctor` reports on the environment: slash-command templates, runtime
capabilities, the pane host, and (since v0.16.0) the state of the herd itself.
`drover doctor --herd` narrows the output to that last section.

## The contract: WARN advises, FAIL exits non-zero

| tier | meaning | exit code |
|---|---|---|
| `OK:` | the check holds | 0 |
| `WARN:` | untidy, reachable through a supported verb, self-healing or operator-caused | **0** |
| `FAIL:` | a state drover's own rules say is impossible | **non-zero** |

Only `FAIL` affects the exit code. That line is deliberate and it is the whole
design: a check that can fire on a herd which followed drover's own doctrine is
not an invariant, and asserting it would make `doctor --herd` refuse legitimate
work. Three of the six checks are in exactly that position and ship as
advisories.

`WARN` is not a lesser `FAIL`. It is a different claim.

## The checks

### ① `FAIL` — no started task has an unsatisfied prerequisite

A task in `claimed` or `review` whose prerequisites are not all `done`.

Genuinely impossible: `claim_task` proves readiness twice — once under the write
lock and again in the guarded `UPDATE` — `review` is reachable only *through*
`claimed`, and `add_task_dep` refuses a non-`queued` dependent.

This is the permanent regression guard for the P4f race, where a `task block`
committing mid-claim let a blocked task reach `claimed` and handed a worker the
work the operator had just forbidden.

### ② `WARN` — no agent holds two open tasks

Two `queued`/`claimed` tasks on one agent. `review` does not count as open.

WIP=1 is an **auto-dispatch eligibility policy**, not a store rule. It binds only
the acquisition path — `dispatch_ready`'s compare-and-swap and `idle_agents`.
Pinned `task create`, `claim_task` and `requeue_task` never inspect the
assignee's load, and the orchestrator brief explicitly instructs the pinned form
`drover task create <you> <agent>`. A herd that followed doctrine can sit here,
so this reports and does not refuse.

### ③ `WARN` — no archived agent holds a live lease

An `archived` agent still holding a task whose `lease_expires_at` is in the
future, so nothing reclaims it until expiry (15 minutes).

`drover leave` used to be the headline producer, and v0.18.0 closed that route:
it now goes through `Store::retire_agent`, which archives **and** reclaims in one
transaction. What survives is `Herder::respawn`'s archive-then-spawn window,
which archives the same id it is about to bring back and must leave the in-flight
task alone. Untidy and self-healing, not impossible.

The self-healing half was itself false until v0.19.0: an archived owner holding
an unanswered question was exempt from lease-expiry reclaim *forever*, so the
advisory promised a recovery that never came. Check ⑥ below is the other end of
that fix.

This is **narrower** than the neighbouring archived-orphan advisory, not a
generalisation of it: a `queued` or `review` task on an archived agent has no
lease at all.

### ④ `FAIL` — no routed task is both assigned and blocked

A `queued` task with a `target_role` that has an assignee **and** an unsatisfied
prerequisite.

`dispatchable_tasks` requires `assigned_to IS NULL`, so once a dispatched pooled
task is blocked it leaves the dispatch frontier for good — and the reclaim path
fires only for a *stale* assignee, so nothing brings it back. Meanwhile it holds
a live agent's WIP slot. Invisible on every other surface drover has.

Scoped to **routed** tasks because a *pinned* assigned-and-blocked task is
perfectly legal — there the assignee is the operator's routing choice. Scoped to
`queued` because that is what the wedge is: `claimed`/`review` plus blocked is
check ①, and `done`/`cancelled` are terminal.

### ⑤ `FAIL` — no dependency cycle

`a → b → c → a`, where **the arrow means "depends on"**.

> ⚠ The arrow here points the opposite way from the ObjectiveBoard's drawn
> edges, which mean "must finish before". The message spells it out for that
> reason.

**Honest caveat: unreachable through the API.** At task birth cycles were
impossible by construction; `add_task_dep` refuses one inside its write
transaction. This is an `fsck`-style corruption detector, not a regression guard,
and it is the one such check `doctor --herd` carries.

Each cycle is reported once, by its canonical rotation — a three-cycle is one
line, not three.

### ⑥ `WARN` — every unanswered question still has an agent waiting for it

An unanswered `drover ask` whose asker is **not active**, or whose asker rejoined
*after* asking.

It re-expresses, **per question**, the incarnation clause of the predicate the
supervisor's four sweeps use to decide an agent is legitimately waiting
(`agent_is_awaiting_answer`) — it is neither a call to that predicate nor its
complement, and the difference is real: the predicate answers about an *agent*,
so an agent holding one fresh question and one leftover is legitimately awaiting
an answer while the leftover is still stranded. The two must move together;
narrowing one and not the other is how the exemption and the report drift apart.

Both states are how a herd stops in silence. An archived asker's question used to
exempt its expired lease from reclaim forever, so the task stayed `claimed` by an
agent that no longer existed; and `drover down` → `drover up` re-registers the
same ids without touching `messages`, handing the new incarnation an exemption on
the strength of a question it never asked. v0.19.0 narrowed the exemption — this
check is what stops the leftovers being invisible.

**Two states, two remedies, and the difference matters:**

| state | why | remedy |
|---|---|---|
| asker not active | `reply` refuses to stamp an answer nothing can receive | `drover join <asker>` (or `drover up`) brings the id back and the answer is delivered and threaded; `drover reply <id> --close "<reason>"` retires it instead, delivering nothing |
| asker rejoined after asking | the id is back, and an answer to it **is** delivered and threaded | answer it normally |

Telling the operator to `--close` the second one would destroy live, answerable
work, so the two never share an exit string.

**Rejoin is named first on the top row for the same reason.** The question is
not dead — re-registering the id makes it answerable again — and `--close` is
the destructive exit. This check, `drover inbox` and the `drover reply` failure
message all print the one shape (`herd.rs:departed_asker_exits`), because all
three used to offer `--close` alone and an operator following the only advice on
offer destroyed recoverable work.

The rejoined-asker line states the fact, not the clock: the ordinary way into
that state is a restart, where both stamps land in the same second and
`asked 12:00:03, rejoined 12:00:03` reads as nonsense printed over a real
violation.

**Silent when no non-supervisor agent is active.** An unscoped check would emit
one `WARN` per outstanding question after every `drover down`. On a stopped herd
this check reports by staying quiet; `drover inbox` is the surface for what
`down` left behind.

The scope names the supervisor explicitly rather than asking "are any agents
active", because `retire_herd` skips the supervisor by design —
`insert_question` requires it registered — so on the `down` path the supervisor
row survives and the naive predicate could not fire *there*. That is a statement
about `down`, not an absolute: `drover leave drover` archives the supervisor
like any other id, so an entirely empty active roster with an open question is
reachable. The check behaves identically in that state; only the reason changes.

`WARN` for the usual reason: `Herder::respawn`'s archive-then-spawn window
produces a briefly-archived asker on a herd that did everything right.

## Three checks that were considered and rejected

**"No `done` task with unsatisfied prerequisites."** This *is* a true invariant.
A dependent reaches `done` only via `pass_task` ← `review` ← `finish_task` ←
`claim_task`, and `claim_task` proves every prerequisite `done` twice, while
`done` is terminal for the prerequisite and `add_task_dep` refuses a non-`queued`
dependent. It is left out because it is **`fsck`-class, and its live content is
already covered by ①** — ⑤ is the one corruption detector this surface carries,
and a second adds cost without coverage.

> An earlier draft justified this rejection by claiming a prerequisite sitting in
> `review` could be failed and requeued *after* its dependent completed. **That
> sequence is unreachable** and the reason was wrong. The rejection stands; the
> reason is the one above.

**"No dangling `task_deps.depends_on_id`."** There are zero foreign keys in the
schema and `unsatisfied_deps` uses an `INNER JOIN`, so a dangling prerequisite
reads as *satisfied* throughout the engine. Checks ① and ④ inherit that blind
spot **on purpose**: their job is "the engine's own contract holds", and
production never deletes task rows.

**"`assigned_to` names a live agent."** Unconstrained by design, and it would
fire on legitimately archived agents.

## The environment advisories: on-disk role briefs

Plain `drover doctor` (never `--herd`) also compares every
`.drover/roles/<builtin>.md` against the brief compiled into *this* binary and
warns on each one that differs, naming the file and pointing at
`drover init --refresh-roles`.

It is the exact analogue of the slash-template staleness advisory plain `doctor`
already prints, asked this time of the doctrine the models actually read — and
that doctrine is now machine-checked for verb coverage (the inventory in
`src/verbs.rs`), so a brief left behind by an upgrade can be missing verbs the
binary expects agents to know.

**It is a `WARN` and it never affects the exit code.** drover cannot distinguish
"customized on purpose" from "predates the upgrade", and customizing a brief is
a documented feature ("Customize the herd" in the README) — so the wording
states both possibilities and the advisory stays out of the FAIL tier. Same
line as ②, ③ and ⑥: a check that can fire on a herd which followed drover's own
doctrine is not an invariant.

A brief that is **missing** is silent (an un-inited workspace legitimately has
none, and `roles::load_role` falls back to the builtin). A brief that exists but
cannot be read — permissions, invalid UTF-8 — is reported as drift; the check is
infallible by construction, because an `Err` would move the exit code through a
channel the WARN/FAIL tier does not govern. Trailing whitespace is trimmed
before comparing, so a cosmetic newline is not drift.

## Implementation note

The checks live in `src/doctor.rs` and use only the public `Store` API — no new
`Store` methods, no raw SQL. That is not laziness: reusing `task_blockers` means
each check asserts against *the exact predicate the engine itself uses* rather
than a second copy that could drift. `cmd_doctor` owns every `println!` and both
prefixes; the module returns payloads.

⑥ is the one departure, and it is recorded where it lives: it re-expresses
`agent_is_awaiting_answer`'s "asked during the current registration" clause per
*question*, because the store predicate answers about an agent while the check
reports rows. Narrow one without the other and the exemption and the report drift
apart.

`brief_drift` lives beside them and follows the same split — payloads out,
`cmd_doctor` adds the `WARN:` — with one extra rule: it returns `Vec<String>`,
not `Result<Vec<String>>`, so no filesystem surprise can reach the exit code.
