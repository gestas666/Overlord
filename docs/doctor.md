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
work. Two of the five checks are in exactly that position and ship as advisories.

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

Produced by the first-class `drover leave` verb, which archives an agent without
requeuing its `claimed` task, and by `Herder::respawn`'s archive-then-spawn
window. Untidy and self-healing, not impossible.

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
line as ② and ③: a check that can fire on a herd which followed drover's own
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

`brief_drift` lives beside them and follows the same split — payloads out,
`cmd_doctor` adds the `WARN:` — with one extra rule: it returns `Vec<String>`,
not `Result<Vec<String>>`, so no filesystem surprise can reach the exit code.
