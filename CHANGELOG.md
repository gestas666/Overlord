# Changelog

## [0.22.0] — 2026-07-30 — a ceiling you can read, and change while it runs

v0.21.0 shipped the hard spend ceiling with exactly one writer (`drover up`) and
no reader at all: it lived in a meta row that appeared in no snapshot, no dash
and no `doctor` output. The first live run that actually used it hit both halves
of that gap in a single session — the run needed extending and the only way to do
it was to edit the database by hand, and nothing anywhere could answer "is this
run bounded, and for how long". A limit nobody can see is a limit nobody can
trust.

- **`drover deadline`** prints the remaining ceiling — the read surface the
  feature shipped without. **`drover deadline 45m`** arms or re-arms it on a herd
  that is already running, and **`drover deadline --clear`** removes it.
- **Operator-only, and that is the point of it being a verb** rather than a value
  an agent can write: an agent able to raise or clear the limit it runs under is
  not bounded by one. The verb inventory moves 79 → 80 clap paths and 49 → 50
  operator-only; the 24 agent-facing paths and their 83 obligations are unchanged.
- **Arming measures from now**, not from when the herd started. "Give it another
  45 minutes" is what an operator means mid-run, and computing from a start time
  they cannot see would make the flag's effect unpredictable.
- **A ceiling already in the past reports as PASSED**, never as "0s remaining",
  which would read as still running; the supervisor stops the herd on its next
  tick. **A malformed duration refuses and leaves the armed ceiling untouched** —
  the same strictness as `up --deadline`, because a typo must never quietly mean
  "no ceiling", and must not destroy the limit already in force.
- **Arming and clearing land in the chronicle** as `herd_deadline_set`, labelled
  `CEILING` in cyan **in the same commit that introduced the kind** — cyan because
  a person chose it, where `herd_deadline_stop` is red because the clock fired.
  `question_closed` and then `question_defaulted` each shipped without a label and
  rendered as the dim anonymous `PULSE`; that is three releases of one defect. The
  motivating incident is exactly this: a ceiling was extended by hand and nothing
  recorded that it had happened.

## [0.21.0] — 2026-07-30 — the mission that finished, and a clock that does not need you

The four-agent GUI mission ran end to end for the first time: composed and
DEPLOYed from the Deck, 5/5 tasks, reviewer verdict GREEN. The part that had
never been shown to work closed too — the goal was deliberately ambiguous, the
orchestrator ASKED, the question surfaced in the QuestionsTray, it was answered
in the UI, and the plan then named and built the element the operator chose. An
answer nobody acts on is the failure P4d and P8 exist to prevent; this is the
first evidence the whole loop closes.

Everything below is what that run forced.

- **A hard spend ceiling** (`policy.max_runtime_s`, `drover up --deadline 45m`).
  E2E-01 agreed 45 minutes and ran about five hours — nothing malfunctioned, the
  limit simply lived in a person's attention and that person was asleep. `up`
  stamps an absolute deadline and CLEARS it when none is given, so a ceiling
  never outlives the run it was armed for; the supervisor re-reads it every tick
  and stops the herd itself. Off by default: a ceiling that fires on someone who
  did not ask for one destroys work. A malformed `--deadline` is refused at the
  command line rather than treated as "no ceiling" — that would be an unbounded
  run wearing a flag that says it is bounded.
- **A teardown that survives killing its own caller** (`StopOrigin`). `up` spawns
  the dashboard, and the supervisor thread inside it, as a pane of the session it
  manages — so a supervisor-initiated stop closes the pane it is executing in.
  `drover down` keeps panes-then-rows; a self-stop inverts to **rows-then-panes**,
  because archiving is the durable record and pane teardown is the half that can
  kill the caller. Backwards, a supervisor dying mid-teardown would leave every
  agent row `active` over dead panes and `doctor --herd` would certify a herd
  that had already stopped — the P8 condition, manufactured by the feature meant
  to end runaway runs.
- **`cargo tauri build` produces a distributable `.app`** (`bundle.active`), with
  a real icon set instead of a 32×32 104-byte placeholder. The previous release
  could only be driven by hand-assembling a bundle around the release binary.
- **The COMPOSE draft survives navigation.** It was React state inside a
  component unmounted by every COMMAND/COMPOSE flip and every view change, so one
  stray click discarded a whole composed squad in silence. Draft and bay count
  now live in the store; a workspace swap clears them, because a squad composed
  against one workspace must never be offered for DEPLOY into another.
- **Alerts stop crying wolf.** `last_seen` only advances when an agent touches
  the CLI, so a *working* agent is indistinguishable from a dead one — E2E-01-10
  measured 61 nudges in a 682-row chronicle against zero agents that were
  actually dead. AGENT DOWN moved from 300 s (where the supervisor starts
  *nudging*) to 900 s (where it actually gives up), and `idle` is bounded on both
  halves instead of re-arming forever off a single historical nudge.
- **The supervisor shows nothing.** It runs no model, spends no tokens and claims
  no task, yet it had a roster card, a level, a loadout badge, a hero splash and
  a permanent "idle — awaiting task" — true forever. No card, no bay, no hero, no
  chrome; its art stays only on the intro splash and the app icon. Filtered at
  the store seam, because the DTO alone had already stopped emitting it into the
  roster and it kept appearing anyway.
- **The artwork holds still.** Pointer parallax tracked the cursor 1:1, hover
  rules translated the cards, and a 26 s ken-burns loop drifted the splash while
  you were simply looking at it. Three reports, three different causes, so the
  ban is now a test over the stylesheet rather than a fourth fix.
- **What the pre-release review found.** Four independent lenses, every finding
  handed to a verifier told to refute it: 35 raised, 18 confirmed, 17 refuted —
  against a green gate. One BLOCKER: the ceiling was armed ABOVE every guard
  that can still refuse a launch, so an `up` typed at an already-live herd
  rewrote that herd's limit and then bailed. Also a failed roster read that
  silently disarmed the ceiling, a bare-seconds path that skipped the overflow
  refusal its own doc promised, a config header instructing operators into a
  duplicate-key trap that reverted every policy value, and two supervisors able
  to fire the same ceiling twice. Three of the regression tests written for
  these passed against the defect fully restored before being retargeted; each
  is now mutation-checked.


## [0.20.0] — 2026-07-29 — E2E-01: the live proving run, and what it forced

The first full live run (four real agents, GUI-driven, building Pong) finally
happened. The product worked — every task finished, the operator's power-up
landed with the exact parameters given. The instrumentation around it did not.
This release is the five HIGH findings from that run, plus the product call that
the supervisor is arena chrome, not a unit you field.

- **`cargo tauri dev` / `build` actually launch** (E2E-01-1). `tauri.conf.json`
  mixed two base directories; hooks now run against `ui` from the app dir, with a
  mutation-checked preflight that fails the moment they do not.
- **A mistyped verb no longer joins the herd** (E2E-01-7). Distance-1 tokens
  refuse with "did you mean" instead of registering a phantom agent.
- **`drover ask` BLOCKS** (E2E-01-8). Waiting was doctrine; it is now behaviour.
  `--default` is required unless `--no-wait`; timeout resolves via
  `question_defaulted` (never silently as `question_answered`); chronicle label
  `DEFAULTED`.
- **GUI DEPLOY records the goal before `up`** (E2E-01-9). The live run briefed
  "No goal set yet" in the same second the goal was set — because `up` always
  ran first. Order inverted; empty objective skips the goal step.
- **Stop nudging working agents** (E2E-01-10). Staleness / nudge cooldown
  120→300 / 90→300; presence and `Policy::default` share that 300s clock so the
  GUI no longer paints AGENT DOWN while the supervisor correctly stays quiet.
- **The supervisor is the overseer, not a bay.** Partitioned out of the roster
  DTO into arena chrome; portrait is the intro splash. Still a store row (it
  has to send mail); never a unit you compose.

## [0.19.0] — 2026-07-27 — P8 silent stalls: if the herd stops, something says so

Every release before this one shipped a capability. This one ships a **property**.
A drover herd could come to a complete, permanent stop while `drover doctor --herd`
printed all-OK — twice over, by two different routes, neither of which needed a race,
a crash, or an unsupported operation. Both were reproduced against the shipped
v0.18.0 binary, with controls.

- **A pinned task that became ready told nobody.** A task created with an explicit
  assignee is skipped by auto-dispatch by design, so its assignee got exactly one
  message — at create time, before the task was ready — and that message said
  `→ Claim it`, which the engine then refused with *"task … is blocked"*. The
  worker's first act on its first message was a guaranteed error, and it was the only
  signal it would ever get. **The assignee is now told the moment its task becomes
  claimable**, on both transitions that can make it so (`task pass` completing the
  last prerequisite, and `task unblock` removing the edge). The blocked assignment
  now names its blockers instead of instructing an error, and the ready message is
  distinguishable from the create-time one (`READY <id>: <title>`, on the precedent
  `REWORK <id>: <reason>` already set).
- **And three writers could take that promise away in silence.** Once drover promises
  a message, every writer that can move a pinned task out from under its assignee
  owes one. `task cancel` cascade-cancelled the dependent and said nothing;
  `task requeue --to` handed the task to somebody else and said nothing. Both now
  tell the departing assignee (`CANCELLED …` / `REASSIGNED …`), and
  `Store::notify_pinned_ready` carries the register of every writer that owes the
  message and every one deliberately exempt, with the reason — because no test and
  no lint can see a message that nobody sends.
- **An unanswered question could freeze a task forever.** v0.17.0 taught the four
  claiming roles to `drover ask`, and correctly exempted an agent waiting on an
  answer from having its lease reclaimed. But the exemption asked only *"does this
  agent have an unanswered question?"* — never *"does this agent still exist?"* — and
  the lease-expiry site is keyed off a raw assignee string that outlives the agent
  row. An archived agent holding a question kept its task `claimed` **permanently**,
  and `archived-live-lease` flipped WARN→**OK at the exact moment the strand became
  permanent**, because it only reports leases that have not yet expired.
- **v0.18.0 made a second version of that reachable.** `drover down` reclaims tasks;
  it does not touch questions. So `down` then `up` carried an unanswered question
  across the restart, and the **new** incarnation of the same agent id inherited the
  old one's exemption — from all four supervision sweeps, forever, on the strength of
  a question a dead process asked. One predicate closes both: an agent is awaiting an
  answer iff it is **active** *and* the question was asked **during its current
  registration**. All four exemption sites use it; the old predicate is gone.
- **A question whose asker has left is no longer immortal.** It could not be answered
  (an answer is only ever stamped if it can be delivered) and no verb could retire
  it, so it sat in `drover inbox` forever with nothing indicating why. `drover inbox`
  now marks it, and `drover reply <id> --close "<reason>"` retires it — stamping the
  question closed, delivering **no** answer, and recording the reason. A live asker
  is told the question was closed without an answer, so it stops waiting; without
  that, closing would have stranded the very agent it was meant to unblock.
- **`drover ask` stopped contradicting the doctrine.** It said *"Keep working — the
  answer arrives on your next `drover receive`"* while **seven** model-facing carriers
  said to wait for the reply before continuing. An agent that believed the CLI could
  finish and exit, leaving exactly the dangling question above. The CLI now agrees
  with the briefs, and a test pins the agreement by shape so they cannot drift apart.
- **`doctor --herd` gained a sixth check** — an unanswered question that nobody is
  waiting on, either because its asker is gone or because it predates that agent's
  current registration. **WARN, not FAIL, and no FAIL-tier check was added**: a
  respawn's archive-then-spawn window can produce this on a fully compliant herd, and
  a check that fires on a doctrine-compliant herd is not an invariant. It is silent
  once no non-supervisor agent is active, because otherwise every ordinary `drover
  down` would warn. Each violation names its own exit — and the two states get
  *different* exits, because a rejoined agent's question is still deliverable and
  telling you to close it would destroy live work.
- **`down` and `leave` say what they are leaving behind.** Stopping the herd printed
  nothing about the questions it had just orphaned; `leave` said "Unread messages were
  preserved", which was true of messages and false of the departing agent's question.
- **`.yml` team files load.** They were listed by `drover team list` and then refused
  by an error that listed them: *"unknown team: strike. Available: dev, duo, full,
  strike"*.

**Deliberately not covered, and worth knowing:**
- A pinned assignee waiting on a prerequisite is still outside `idle_agents`, so it
  takes no other work while it waits. This release bounds that window to the
  prerequisite's duration instead of forever; bounding it further is a dispatch-policy
  call. Relatedly, the ready notice does not consult work-in-progress, so an assignee
  mid-task can be told to claim a second one — WIP=1 is a dispatch policy, not a rule,
  and suppressing the notice would restore the silence this release exists to end.
- A **crashed-but-still-active** asker stays exempt: its row is `active` and its
  question is current, so nothing here reaches it. `drover inbox` remains the surface.
- A live agent that asks and is never answered is still exempt from all four sweeps,
  by design (that is what the exemption is for). The new WARN is silent there
  deliberately; `drover inbox` is the surface, and `--close` is now an exit.
- `drover task block` still does not notify an assignee it holds — its claim is
  refused by name, which is a worse error but not silence. Unchanged from v0.15.0.
- **Two source-breaking library changes**: `Store::agent_has_open_question` is removed
  (superseded by `Store::agent_is_awaiting_answer`) and `QuestionRecord` gained an
  `asker_active` field.
- The amended `worker`/`coder`/`researcher` briefs mean `doctor`'s `brief_drift`
  advisory will flag an existing workspace until `drover init --refresh-roles`.

## [0.18.0] — 2026-07-26 — P7 lifecycle: start it safely, stop it at all

- **There is now an off switch.** `drover up` spawns four unattended AI agents
  running with `--dangerously-skip-permissions` on your money, and across 37
  named subcommands there was no way to stop them. The only pane-closing code
  lived inside `up --fresh`, so the only way to stop a herd was to start another
  one — and QUICKSTART's "start over completely" row pointed at `drover clean`,
  which deletes the database and leaves every pane alive against nothing.
  **`drover down`** closes every pane the herd owns, archives every agent, and
  leaves every byte of state intact; `drover up` resumes the mission. It is
  idempotent, exits 0 when there is nothing to stop, and reports what it actually
  closed rather than asserting success — an unreachable pane host means nothing
  was closed *and nothing was checked*, and it says so instead of claiming
  victory.
- **Departure no longer orphans the task it was holding.** Archiving an agent
  left its `claimed` task claimed, holding a live 15-minute lease that no reclaim
  path could act on — and after v0.17.0's open-question exemption, an agent that
  asked a question and then left held it **forever**. `down` is the mass version
  of `leave`, so shipping it unchanged would have created that strand once per
  agent, in one command. A departing agent now releases what it held: routed
  tasks return to the dispatch pool, pinned tasks return to `queued` with their
  assignee kept, because `drover up` re-registers the same agent ids and an
  unassigned task with no `target_role` is claimable by nobody. **The poison
  counter is deliberately not bumped** — an operator stopping and starting the
  herd five times is not a poison signal.
- **`up` fails in half a second instead of eight minutes.** With no `drover`
  installed, every agent started fine and then burned its full 120-second join
  deadline — about eight minutes for the default four-agent team — because the
  runtime CLI itself launches perfectly well and only the injected
  `/drover <role> <id>` command, which shells bare `drover`, cannot resolve.
  A preflight now verifies a matching `drover`, every distinct runtime CLI the
  roster needs, and a reachable pane host **before the first spawn and before
  `--fresh` tears anything down**, so a refused launch never destroys the herd it
  declined to replace. The `drover` check applies only when at least one agent
  runs a CLI drover knows, which exempts scripted runtimes — drover's own
  simulation harness among them — with no flag and no special case.
  `--skip-preflight` ships as a documented last resort; nothing in-tree needs it.
- **The banner counted the agents you asked for, not the ones that came.** It
  printed `team.agents.len()` unconditionally and always exited 0, so a herd
  where every single agent failed to register reported itself live. It now counts
  the agents that actually joined and exits non-zero when **none** did. A partial
  herd stays exit 0 with an explicit `N of M` line: late joiners are a real
  supported state, and breaking scripted callers over one would be worse.
- **`drover clean` no longer silently orphans a running herd.** It deletes the
  database and closes nothing, so over a live herd it left every agent running
  against a file that no longer existed. It now refuses and points at
  `drover down`. The opt-out is its own flag, `--orphan-panes` — `--force`
  already means "also delete unmerged `drover/*` branches", and overloading it
  would have made the only escape a command that destroys the agents' work. The
  probe degrades rather than failing: an unopenable database or an unreachable
  pane host means there is nothing live to protect, so `clean` still rescues the
  broken workspace it exists for. It also sees panes whose agent never joined,
  which is precisely the herd a wipe would orphan.
- **`drover doctor` runs on a fresh clone.** It opened with `find_workspace()?`
  and exited 1 before printing anything, so at the one moment its runtime and
  pane-host diagnosis was most wanted — before `drover init` had ever been run —
  it refused. The machine half now runs anywhere and the herd half prints one
  line pointing at `drover init`. `doctor --herd` is inherently workspace-scoped
  and still errors without one.
- **A citation naming a function that does not exist used to pass the gate.**
  `operator_reasons_are_substantive_cited_and_distinct` checked that each reason
  *contained* `.rs:` and never opened the file. It now resolves every citation
  and rejects numeric ones outright, so the stale-line-number defect that
  recurred in four separate slices is an invariant `gate.sh` enforces. All
  citations are re-anchored to symbols; two were already wrong on master.
- **`LICENSE` (MIT)** — matching what `Cargo.toml` and `README.md` have both
  claimed for sixteen releases — and **`.github/workflows/gate.yml`**, which runs
  the gate stages on CI. Inert until the repo has a remote, and free until then.

### Behaviour changes worth knowing

- **`drover down` used to join your herd.** It was not an error: clap's
  `external_subcommand` routed it to `cmd_join`, which printed *"Joined as down
  (role: down)"*, wrote an agent row and exited 0. The verb now does what its
  name says.
- **The GUI Deck's RECALL button now requeues the recalled agent's claimed
  task.** It shells `drover leave`, so it inherited the departure reclaim. This
  is correct — a recall is a departure, not a restart — but it is a real change
  to a shipped control already marked irreversible.
- **The GUI's DEPLOY button can now fail immediately** rather than appearing to
  succeed and producing a dead herd, because it shells `drover up`. To keep that
  honest rather than merely stricter, the preflight resolves binaries through
  `PATH`, then `~/.local/bin`, then `~/.cargo/bin` — the same tiers the GUI's own
  `resolve_bin` uses, because a Finder-launched app inherits a minimal `PATH`
  that excludes both. A PATH-only check would have refused every `cargo
  install`ed drover.
- **New chronicle and OTLP event kind, `task_reclaim`** (INFO, `RELEASED`),
  emitted once per routed task released by a departure. Deliberately *not*
  `dispatch_reclaim`, which is WARN and whose detail is a numeric attempts count
  — reusing it would have exported a warning per agent on every ordinary
  `drover down`.
- **`up` now records which pane host it resolved.** Nothing did before, so after
  `drover up --host tmux` a later teardown would have resolved herdr from config,
  closed nothing, and reported success. Herds started by an older binary fall
  back to config.
- **Both `drover leave`'s output and its `--help` text** stop implying everything
  was preserved, and name what moved.

## [0.17.0] — 2026-07-26 — P6 doctrine coverage

- **Your workers can now ask you a question, and queue work without stealing
  your name for it.** Four of the five roles were never told `drover ask` or
  `drover backlog add --as <you>` existed. A blocked worker's brief offered only
  "message the orchestrator" — so a decision only *you* could make had no route
  out of the pane, and the nudge exemption that keys on an open question could
  never be earned: the worker got nudged and eventually respawned for waiting on
  an answer it had no verb to request. Nine doctrine lines close it, and the
  orchestrator now learns `drover backlog show <id>` unconditionally rather than
  only when it happens to join with an active backlog item — that is the
  documented plan-recovery route after a respawn, and a respawned orchestrator is
  exactly the one that never saw the conditional line.
- **`backlog add` without `--as` was a safety hole, not a style nit.** The flagless
  form records the item as the *operator's* and lands it `pending` — auto-started
  unattended. The guarantee that a herd can never start work it queued for itself
  was defended by a doctrine line four of five roles never read. All four now
  carry the flag inline, and the invariant treats `--as` as part of the
  obligation: teaching the bare verb does not satisfy it.
- **A verb that no model can reach is now a build failure.** `src/verbs.rs` maps
  all 78 shipped CLI paths to the audience meant to run them — 6 namespace
  parents, 48 operator-only, 24 agent-facing — and two test surfaces hold it
  shut. One walks clap's own tree and asserts set equality both ways, so a new
  verb fails the build until it is classified and a deleted one fails until it is
  delisted. The other asserts, per role, that every agent-facing verb is named in
  the doctrine that role actually reads. This generalizes the one-off carrier
  `BRIEF_DISPATCH_LINE` — hand-built for one verb family after the same thing
  happened in v0.10.0 — into an invariant covering all of them.
- **The gap was nine lines, and saying so is the point.** The slice's own inherited
  headline — *"`task block`/`unblock` appear in zero model-facing text, so a live
  orchestrator cannot use v0.15.0's flagship feature"* — is **reversed**: those
  verbs are agentless *by design* (`docs/dep-editing.md`: *"no agent did this, you
  did"*), their handler prints an operator-addressed note, and their absence from
  doctrine is correct. So are most of the other 47 uncovered paths: teaching an
  agent `drover clean` — which deletes the database and every session token,
  including the caller's — is actively harmful. Every operator-only entry carries
  a distinct, `file:line`-cited reason for why, and the counts *and* the
  membership are pinned, so silencing a coverage failure by relabelling a verb
  shows up as a reviewable diff instead of a silent rebalance.
- **The orchestrator's brief no longer tells it to forge your signature.** When no
  goal was recorded it said *"ask the human, then `drover goal set …`"* — but that
  handler hardcodes `"human"` provenance, so an orchestrator that obeyed its brief
  recorded the goal **as you**. It now routes to `drover ask` and waits: you record
  the goal, through your own path.
- **`drover doctor` warns when a workspace's on-disk briefs no longer match the
  binary's.** This is the honest limit of the whole slice, made visible: `drover
  init` seeds the briefs to `.drover/roles/`, plain `init` never overwrites them,
  and a workspace copy replaces the builtin wholesale — so **upgrading drover does
  not upgrade the doctrine your models read**, and a customized brief silently
  drops every new line. The advisory names each drifted brief and points at
  `drover init --refresh-roles`. It is a `WARN` and never touches the exit code:
  customizing a brief is a documented feature, and a check that can fire on a herd
  which followed drover's own doctrine is not an invariant.
- A green coverage test proves reachability, not usage — it shows the shipped
  doctrine names the verb for the role, not that a model ever runs it. Only a live
  proving run can speak to that.
- Docs: [`docs/doctrine.md`](docs/doctrine.md).

## [0.16.0] — 2026-07-25 — P5 live proving run + `doctor --herd`

- **drover can now check its own herd.** `drover doctor --herd` runs five
  herd-state checks and **exits non-zero** when any of the three FAIL-tier ones
  is violated — the first logical check in drover that can fail a script. It
  catches a started task with an unsatisfied prerequisite (the permanent guard
  for the v0.15.0 claim race), a routed task left both assigned and blocked and
  therefore wedged out of the dispatch frontier, and a dependency cycle.
- **Two checks ship as advisories on purpose, and that line is the design.** "No
  agent holds two open tasks" is an auto-dispatch *eligibility policy*, not a
  store rule — it binds only the acquisition path, while pinned `task create` is
  unguarded and the orchestrator brief instructs exactly that form. "No archived
  agent holds a live lease" is produced by the first-class `drover leave` verb
  and self-heals at lease expiry. Both would exit non-zero on a herd that
  followed drover's own doctrine, so both `WARN` and neither touches the exit
  code. A check that can fire on a compliant herd is not an invariant.
- **`drover init` inside a workspace's `.drover/` now refreshes that workspace**
  instead of creating a nested one. Join doctrine orders every agent to run
  `drover init`, and a writing agent's pane cwd *is* its worktree — which lives
  under the herd's own `.drover/`. The nested workspace got its own empty
  database, `drover join` registered into it, and the agent was invisible to the
  herd. Narrowly scoped: a plain sibling subdirectory still gets its own
  workspace, so subproject herds keep working, and `init` now prints the
  workspace it touched.
- **`drover task requeue <id> --to <agent>` clears `target_role`.** An explicit
  `--to` *is* a pin, so the routed marker should not survive it — and it was the
  one remaining supported verb that could leave a task both routed and assigned.
- **A repeatable live proving tier.** `sim/live.sh` drives four real `claude`
  agents through pooled fan-out and a gated pause in a throwaway repo and writes
  an evidence report; `LIVE_RUNTIME=fake` runs the identical harness against the
  scripted stand-ins at zero token cost, so a live failure is known to be drover
  or the model rather than the harness. `sim/simup.sh` moved onto the same
  `sim/lib.sh`, so the two tiers cannot drift. Neither is in `gate.sh`, and
  neither should be.
- Docs: [`docs/doctor.md`](docs/doctor.md).

## [0.15.0] — 2026-07-25 — P4f post-hoc dependency editing

- **The plan is now editable while it runs.** `drover task block <id> --after
  <ids>` and `drover task unblock <id> --after <ids>` add and remove
  prerequisite edges *after* a task exists — the write complement to v0.14.0's
  read-only DAG. On the ObjectiveBoard, selecting a queued node opens an edit
  rail: drop a prerequisite with `✕`, or add one by clicking a second node.
  Before this, expressing a dependency meant cancelling and re-creating the task.
- **Zero scheduler change, because readiness is computed.** `ready_tasks`,
  `dispatchable_tasks` and `task_ready` are live SQL `NOT EXISTS` over
  `task_deps`, re-read every tick, so an edited edge is honored on the next one.
- **Every rule is enforced inside the write transaction**, so a refused edit
  leaves the store byte-for-byte unchanged and two concurrent supervisors cannot
  each pass the cycle check and together commit a cycle. Edits require the task
  to be `queued` (a prerequisite cannot withhold work that has already started —
  allowing it would put a lie on the board), a `cancelled` prerequisite is
  refused (it can never satisfy), re-adding an edge is idempotent and removing an
  absent one is a no-op, and **cycles are now refused explicitly** — at birth
  they were impossible by construction, but post-hoc editing can close one. The
  refusal names the *entire* closing chain (`c → a → b → c`), because on a
  transitive cycle the two ids you typed tell you nothing.
- **Readiness stopped being monotonic, so every consumer of it now
  re-validates.** This is the first writer in drover's history that can make an
  already-ready task un-ready, and three places had assumed otherwise:
  `claim_task` took its dependency check without a lock (a `task block` landing
  mid-claim let a blocked task reach `claimed`, handing a worker the work you had
  just forbidden); `dispatch_ready`'s compare-and-swap never re-checked readiness
  (a task blocked after the frontier read was assigned anyway, with a real
  work-assignment message); and holding an already-dispatched pooled task wedged
  it out of the frontier for good while leaking its agent's WIP slot — it now
  returns to the pool in the same transaction. Backlog/momentum counts are
  readiness-filtered too, so a deliberately-held task no longer reads as
  claimable work and no longer silences the prod aimed at whoever can release it.
- **New chronicle verbs `task_blocked` and `task_dep_removed`**, distinct from
  the automatic `task_unblocked`, both agentless — the chronicle reads truthfully
  about *who* changed the graph. Idempotent and no-op edits emit nothing.
- Docs: [`docs/dep-editing.md`](docs/dep-editing.md).

## [0.14.0] — 2026-07-24 — P4e GUI dep-render (ObjectiveBoard DAG)

- **The dependency graph became visible.** The P4b-1 task DAG now renders on the
  ObjectiveBoard (Arena tab): nodes coloured by lifecycle *and* readiness,
  prerequisite→dependent edges drawn through the existing `tracks.ts` bezier
  engine and faded once satisfied, and one unified blocker pill per node that
  stacks every reason a task is not moving — unmet prerequisites, a held gate, an
  open clarification, or a stranded dispatch.
- **An additive read-projection, no engine change.** `store.all_task_deps()` (one
  bulk `SELECT`, guarded by a `task_deps` table probe so a pre-v0.10 read-only db
  degrades to an empty graph instead of erroring the snapshot) →
  `Snapshot.dep_edges` → per-node `ready`/`blocked_by`/`gate_held`/
  `awaiting_answer`/`stranded` → an enriched `TaskNodeDto` plus a new
  `DepEdgeDto`/`ArenaDto.dep_edges`.
- **Data honesty: state in Rust, placement in JS.** Every per-node state is
  computed in `build_arena_dto` from the snapshot the engine already produced;
  the TypeScript `layoutDag` is a pure, cycle-safe layered layout that decides
  x/y and nothing else. The board cannot show a readiness the engine does not
  believe.
- **`task_unblocked` got a real chronicle verb** instead of falling through to the
  generic pulse.
- The DAG was **read-only visualization** in this release — acting still went
  through the Command Deck's trays. The node-click select seam it introduced is
  what 0.15.0 builds on.

## [0.13.0] — 2026-07-24 — P4d clarification Q&A

- **The orchestrator can stop and ask.** Mid-compile it may pause, put a question
  to the operator, block on `drover receive --wait`, and resume the moment the
  answer arrives. The pause is **emergent** — the orchestrator is already a
  persistent CLI looping on `receive --wait`, so "pause" is just blocking there
  and "resume" is the threaded answer waking it. No new engine state.
- **The correctness fix: a waiting agent is not a stalled agent.**
  `store.agent_has_open_question()` now exempts an agent with an open question
  from the nudge path, the loop-break, the settle-prod and the momentum prod —
  all four gated and tested. Without it a blocked `receive --wait` was
  nudge-injected past its 120 s grace window, and an exempt tick could burn
  `META_SETTLE_PRODDED_FOR` so a resumed orchestrator was never reminded to close
  the goal.
- **`drover ask --about <task> --default <answer>`** — a question can name the
  backlog item it concerns (scoped through the existing `task_id` column) and
  carry a default, so the operator can wave it through. `answer_default` is the
  one genuinely new column.
- **An immersive QuestionsTray on the Command Deck**, with `reply` keyed on the
  **message** id rather than the agent (the P4c misnavigation lesson), a `reply`
  allow-list verb on the existing write funnel, question chronicle verbs, and a
  VOX hail chime.

## [0.12.0] — 2026-07-23 — P4c dispatch & gate GUI command surface

- **The 0.11.0 scheduler became operable from the GUI.** A pending-gates tray on
  the Command Deck with **APPROVE**/**HOLD**, a dispatch-mode indicator and
  selector on the mission-control bar, strand and parked alerts in the HUD,
  `target_role` badges on pooled tasks, and the TopNav objective relabelled
  "Goal".
- **Read seam: additive projections only.** `open_gates`,
  `resolve_dispatch_mode`, event-derived strand/parked and a `target_role`
  passthrough, all loaded through the existing `Snapshot::load` — and all
  degrading to empty rather than failing the whole snapshot build.
- **Write seam: three rows on the existing funnel.** GUI writes shell out to the
  CLI through `herd_action` — no new Tauri command, no optimistic domain
  mutation, and fresh state arrives from the independent snapshot watcher.

## [0.11.0] — 2026-07-22 — P4b-2 auto-dispatch & gate-aware scheduling

- **drover schedules the ready frontier itself.** A new tick pass matches every
  ready **pooled** task (`assigned_to IS NULL AND target_role IS NOT NULL`) to
  an idle, role-matched agent and assigns it in one `BEGIN IMMEDIATE`
  transaction that two concurrent supervisors cannot race — no task assigned
  twice, no agent loaded two-deep. The P4b-1 DAG now *does* something.
- **Pooled create.** `drover task create <from> --role <role> [--gate]` creates
  a task with no assignee and a target role; `<to>` is now optional (exactly one
  of `{<to>, --role}`). `--role` excludes `orchestrator` and the supervisor —
  a pooled task may only route to an agent that will claim it. Pinned
  (`<to>`-assigned) tasks are byte-for-byte v0.10.0 and are never auto-touched.
- **A per-project dispatch mode `{auto, gated, manual}`**, independent of the
  backlog feed mode, resolved run-override → `.drover/drover.yml`
  (`dispatch.mode:`) → default `auto`. `drover dispatch mode`/`status`.
- **Steering at checkpoints.** `--gate` withholds a task in `gated` mode until
  `drover gate approve <id>` (`gate hold` re-withholds); pending gates surface
  in `drover inbox` and `dispatch status`. Non-gated branches keep flowing.
- **Honest scheduling.** Routed tasks always return to the pool on lease
  expiry, pre-claim worker death, or review-reject (WIP = 1 preserved); a
  stranded task with no idle role-match is surfaced once; a poison task is
  parked after `max_dispatch_attempts` — never silently dropped.
- **Inert-by-default-safe, migration-safe, no new dependency** (DISP-N02/N03/N06).

## [0.10.0] — 2026-07-22 — P4b-1 task dependencies & ready-scheduling

- **The compiler's foundation: a task dependency graph.** `drover task create
  … --after <id>,…` records prerequisite edges (`task_deps`); a task is *ready*
  only once every prerequisite is `done`. `drover task ready` shows the ready
  frontier; `claim` refuses a not-ready task. Edges are created only at
  create-time (newer→older), so cycles are impossible by construction.
- **`task_unblocked` events** fire as prerequisites complete, and cancelling a
  task **cascades** to its transitive dependents (with cancelled-prereq and
  cancelled-dependent guards). Terminal success is `TASK_DONE` only.

## [0.9.0] — 2026-07-21 — P4a backlog & feed pathway

- **A backlog that outlives the mission** — `.drover/backlog.yml`: an ordered,
  hand-editable list of work items that survives `drover clean` (which deletes
  `herd.db`, `-wal` and `-shm` outright). It is never mirrored into the DB — the
  file is the single source of truth, and no backlog state is reconstructable
  from SQLite. A workspace with no `backlog.yml` behaves exactly as 0.8.0 did.
- **Automatic feed, through the orchestrator.** When the orchestrator declares
  the active item complete with `drover goal done "<summary>"`, the herder tick
  settles that item — recording the summary as its `result` — and briefs the next
  pending item via the *existing* `set_goal_and_brief`. No second scheduler, no
  new dispatch path, and not one change to how tasks are created or claimed.
- **The title becomes the goal; the body becomes the brief.** The goal stays a
  one-line display string, so the dash header and the GUI objective bar are safe
  at any plan length; the plan text rides the briefing message as a labelled
  block. The brief also carries the item id and a `drover backlog show <id>`
  pointer, so an orchestrator that loses the body from its own context mid-mission
  can recover it without you.
- **`drover join` prints the active item's id** and the same
  `drover backlog show <id>` pointer beneath the `GOAL:` line — but **only while
  that item owns the live goal** (its `started_goal_at` is the store's
  `goal_set_at`) **and the goal is not already recorded done**. This is the
  recovery route after a respawn: `Herder::respawn` re-injects the join command
  but never re-briefs, so a respawned orchestrator would otherwise see the title
  and nothing else — which is exactly why a wrong pointer is worse than none.
  Retargeted, cleaned-away and already-completed items each get their own line
  saying so, and no pointer.
- **A completed goal says so under `GOAL:`, with or without a backlog.** `drover
  goal done` records the mission complete but leaves the goal text standing, so
  `drover join` keeps printing it — and in a workspace with no backlog, or one
  whose active item was retargeted away, there is no item line to correct you.
  The caveat names `drover goal show` and tells you to wait for the next brief
  rather than redo the work.
- **Two steering modes** — `auto` (default) and `manual` — resolved at exactly one
  seam: `drover backlog mode` (run override, this herd) → `backlog.mode` in
  `.drover/drover.yml` (this project) → `auto`. Re-read every tick, so a change
  takes effect without a restart. `manual` stops the *tick* from advancing;
  `drover backlog next` advances the queue in either mode. The run override lives
  in the DB and is dropped by `drover clean` — there is no separate unset verb.
- **The backlog never touches a goal it did not set, in either direction.** With a
  live, unfinished goal and no active item the pass does nothing. And an item is
  settled only if the live `meta["goal_set_at"]` still equals the stamp recorded
  when that item set the goal — so retargeting the goal mid-item (CLI, palette,
  GUI verb, `up --goal`) leaves the item neither completed, nor skipped, nor
  credited with a foreign summary. The pass reports it; `drover backlog release
  <id>` returns it to the queue and clears the stamp.
- **New verbs:** `drover backlog add|list|show|rm|move|hold|resume|release|next|status|mode`.
  `add` takes `--body <text>`, `--file <path>` or `--file -` (stdin) — with no
  flag the body is the title and stdin is never read, so the interactive form
  cannot hang on a terminal. `list --json` is one object per line, matching
  `task list --json`.
- **Agents may queue work but cannot start it.** `drover backlog add … --as
  <agent>` lands the item `held`, not `pending`; promotion is your explicit
  `drover backlog resume <id>`. Honest caveat: `--as` is self-declared and
  unverified — drover has no operator-vs-agent identity — so an agent that omits
  the flag is recorded as the operator and its item will auto-start. Every
  creation is logged, so the failure is visible after the fact; closing it needs
  the identity work P4b's gated mode owns.
- **The human is now an addressable party** — new `question` message kind.
  `drover ask "<q>" [--as <agent>]` sends agent → drover (defaulting to the online
  orchestrator, and erroring rather than misattributing when none is);
  `drover inbox [--json]` lists **only unanswered** `question`-kind messages to
  the supervisor — kind-scoping keeps out the `@all` broadcasts the permanently
  registered `drover` agent also collects, and scoping on `answered_at` rather
  than `read_at` keeps a question open after `drover receive drover` has read the
  supervisor's mail, because delivery is not an answer;
  `drover reply <id> "<text>"` threads back via `reply_to`, marks the question
  **answered**, and refuses anything that is not an unanswered question addressed
  to the supervisor. `drover receive drover` prints `drover reply <id>` as the
  remedy for a question, since `drover send` would neither thread nor close it. Both halves log events (`question_asked` / `question_answered`), so
  a question appears in `drover tail` and the GUI chronicle with zero GUI work.
- **`drover up` resumes an interrupted mission.** An `active` item with no goal in
  the store is re-briefed from that item's own title/mode/body, in the same place
  `up` already handles `--goal` — no second brief, no new brief path — and its
  `started_goal_at` is **re-stamped**. That re-stamp is mandatory, not an edge
  case: `clean` deletes the DB, so the old stamp could otherwise never match
  again and the item would be stuck forever. An explicit `up --goal` wins over the
  resume, and the resume never starts a *pending* item.
- **The settle prod is re-armed per item, not per process.** The `all_done_notified`
  `Herder` field — set once and never reset — is gone; while an item is active the
  latch is `meta["settle_prodded_for"]`, so the "everything settled, declare
  `goal done`" reminder fires at most once **per item** instead of once per
  supervisor process, and the settle test counts only tasks created since that
  item started, so a freshly briefed item with zero tasks of its own is not
  instantly reported as "all settled". With no active item — including a workspace
  that has no `backlog.yml` at all — the prod keeps today's global `task_counts`
  semantics unchanged, and the new meta key is not consulted.
- **Race-safe across concurrent supervisors.** `drover up` runs a dash pane beside
  the herd loop, so two `Herder`s ticking one workspace is the normal
  configuration — and `backlog next` is a third racer. `.drover/locks/backlog.lock`
  (plain `std::fs` `create_new`, stale after 60s) is held across the *whole*
  `load → settle → mark-active → save → brief → stamp → save` sequence, so exactly
  one `backlog_item_start` and exactly one brief happen per item; the losing pass
  observes the active item and no-ops. `save` takes a lock guard by reference and
  never locks on its own, and every write commits by atomic temp+rename — a killed
  writer leaves the old file or the new one, never a truncated one.
- **The tick never fails because of the backlog.** A missing file, malformed YAML,
  lock contention or an unwritable directory degrades to one action line and a
  logged event; the tick continues. A `backlog.yml` that doesn't parse errors
  naming the file and is never rewritten, repaired or partially dropped, and
  duplicate ids are a load error rather than a silent last-wins.
- **No new dependencies** — `serde`, `serde_yaml`, `anyhow` and std. Both
  `cargo build --no-default-features --features cli,tui` **and**
  `cargo build --no-default-features` (the lib alone, without `fs2`) link; the
  second is now its own `gate.sh` stage, and the dependency set is pinned by a
  test.
- **Known limitations.** `.drover/` stays gitignored, so the backlog does not
  travel with a clone (re-including it is not a one-liner — see the spec's §13).
  A several-hundred-line body is still delivered as one briefing message. And
  `goal done` remains the sole completion signal: a premature declaration advances
  the queue, with `result` recording what was claimed — risk-tiered verification
  is P4b.
- **No GUI behaviour change in this slice** — P4a is CLI plus the existing event
  feed, and the deck surface for the backlog is P4c. Two things under `gui/` do
  move, and neither is a feature: `gui/src-tauri/src/dto.rs` gains three
  `answered_at: None,` lines in its test fixtures, forced by the new
  `MessageRecord` column; and the version bump moves `drover-gui` 0.8.0 → 0.9.0
  across five files — `gui/src-tauri/Cargo.toml`, its `Cargo.lock` (that crate
  depends on drover by path), `gui/src-tauri/tauri.conf.json`,
  `gui/ui/package.json` and `gui/ui/package-lock.json` — exactly the set the
  v0.8.0 bump moved.

## [0.8.0] — 2026-07-20 — P3d VOX announcer & persona polish

- **VOX announcer** — a sparse spoken announcer over the central `agent-voice`
  CLI (allow-list: `say` only — never `scanner`/`switch`/`enable`/`disable`,
  which stay the operator's own to change). Speaks on alert onset (down /
  bottleneck / lease / loop / idle) and on `task_fail` / `lease_expired` /
  `loop_break` / objective-complete; everything else stays silent. A global
  2.5s cooldown, burst coalescing with a truthful `(+N more)` tail, and a
  12-per-minute ceiling bound both noise and spend.
- **Persistent pending queue, not a per-batch gate.** Coalescing is tracked
  across the announcer's full lifetime, not just within one 25ms watcher
  batch, so a muted/offline/rate-ceilinged stretch never permanently drops a
  standing condition — it re-announces once the gate lifts. The backlog is
  bounded on two independent axes so it can never become an unbounded,
  hours-stale replay: a hard cap (`VOX_PENDING_CAP = 50`, oldest evicted
  first) and a staleness TTL (`VOX_PENDING_TTL_MS = 60s`) that silently
  drops anything too old to still be worth narrating — a genuinely standing
  condition re-arms on its own via onset hysteresis instead.
- **45s onset hysteresis** (`VOX_ONSET_HYSTERESIS_MS`) on alert release: a
  presence-derived alert (`idle`/`down`) can blip absent for one heartbeat
  cycle without the condition having actually cleared; releasing on the
  first missed tick would re-announce a healthy, regularly-heartbeating
  agent roughly every 30 seconds. An alert now must be continuously absent
  for the full window before it can legitimately recur.
- **`task_fail` speaks the real assignee, not the caller.** `drover task
  fail` logs the reviewer who rejected the work, not the worker whose task
  failed — the announcer instead resolves the task's live board assignee
  and stays silent if it can't, rather than misnaming the reviewer as the
  one who failed (VOX-N03).
- **`announce`/`announce_done` correlation id.** `announce_done` fires from
  a separate blocking-pool thread with no ordering guarantee relative to a
  newer `announce`; each verdict now carries a monotonic id so a stale
  `announce_done` from a slow utterance can never drop the strip out of
  SPEAKING mid-audio for a newer one.
- **VOX chrome strip** in all four views — announcer face, live state, last
  utterance, mute. Mute persists GUI-locally and defaults to unmuted; the
  strip collapses gracefully in narrow windows instead of clipping the
  header (VOX-N10).
- **Voice Log** — what was said and what was suppressed, with the reason:
  one of `muted`, `cooldown coalesced`, `rate ceiling reached`, `previous
  utterance still playing`, `agent-voice unavailable`, or `agent-voice
  disabled` — never a generic "skipped".
- **Honest degradation** — a missing or disabled `agent-voice` renders OFFLINE
  with a reason; the announcer is never a startup dependency. Availability
  re-probes automatically the next time there is something eligible to
  speak (never on a timer, per VOX-N05), so a transient failure does not
  latch VOX silent for the rest of the session.
- **Removed** the dead `Persona::voice` field (declared and unread since P3a).
  Manifests carrying `voice:` still load.
- **`FeedItemDto` gains `task_id: Option<String>`** (mirrored as `FeedItem.task_id`
  in the TypeScript types) — the one schema change P3d makes to a shared DTO.
  Purely additive; it is what lets `task_fail` resolve its real assignee.
- **Known limitation — spoken callsigns are per ROLE, not per agent.** They come
  from the persona name, and the default teams carry two `worker` agents, so
  "Worker. Agent down." does not say *which* worker. Speech stays consistent
  with what the roster cards show; the real fix is per-instance personas in
  `personas.rs`/`teams.rs` and is deliberately out of P3d's scope.

## [0.7.0] — 2026-07-19 — P3c Command Deck (compose · command · re-arm)

- drover-gui: new **Command Deck** view (key `4`) — the GUI now *acts*. Two modes:
  **Compose** (build a 2/4/6/8 squad, name it, set an objective + PLAN/CREATE, and DEPLOY a
  real herd) and **Command** (a live agent-card grid with per-unit action rails + a
  herd-wide mission-control bar). Every gamified label maps 1:1 to a real `drover` verb and
  surfaces it; a session **Order Ledger** records each issued order + outcome.
- **Write pathway** (spec D3): reads stay in-proc (25ms watcher, unchanged); herd/DB writes
  **shell out** to an allow-listed supervisor-verb runner (`herd_action`, argv array, no
  shell); config authoring (`teams::save_team`, `loadout::save`) uses the crate's own
  writers in-proc — no writable DB handle is ever opened in the observer (N01).
- **Loadout editor** (RE-ARM): the six real fields (runtime · model · doctrine · perks ·
  gear · subagents) with live `cli_caps` gating — gear/subagents greyed off-claude, the
  model control disabled for runtimes with no `--model` flag (e.g. droid) — an atomic
  in-proc save (apply-on-next-spawn) and a guarded **RE-ARM NOW**. Reachable from the Armory
  (class scope, replaces the old ghosted CTA) and a Deck card (agent scope).
- **drover CLI (additive):** new `drover respawn <agent>` / `drover respawn --class <class>`
  (public wrapper over `Herder::respawn`); **behavior change** — `drover up --fresh` now
  prefers `META_TEAM` (the roster that actually launched) over `config.team` when no
  `--team` is given, so a fresh restart restarts the *running* herd.
- Absolute data honesty preserved: consequence readouts are arithmetically correct
  (live = DEPLOYED+HOLDING, down = DOWN, in-flight = queued+claimed+review); FRESH RESTART
  names the team the deck deployed when known, else "the running herd" — never a fabricated
  name. All text truncates/ellipsizes (N05); reduced-motion + a11y honored.

## [0.6.0] — 2026-07-19 — P3b GUI HUD (live flow-graph)

- drover-gui: new **HUD** view (key `3`) — a live flow-graph over the same read-only
  `snapshot` push. A fixed squad-card grid (COMMAND / OPERATIVES / RECON) paints one
  persona card per agent with full-res persona art, tier/level/XP, DOWN desaturation and
  alert badges — all values DTO-derived (spec HUD-D11, nothing hand-authored).
- **Flow tracks**: an SVG overlay draws one routed path per real `arena.graph.edge`
  (message tracks colored by source, assignment tracks faint dashed); ambient particles
  ride message edges and each live feed event fires a one-shot burst that flashes the
  target card. Topology and colors are derived from `Snapshot`, never fabricated.
- **HUD panel**: overview (SYSTEM ALERTS danger-first, HERD PULSE, CHRONICLE) vs. an
  agent inspector (current task, loadout, comms) selected by clicking a card or alert;
  `Esc` returns to overview.
- **Reduced motion** (HUD-N06): `prefers-reduced-motion: reduce` suppresses all ambient
  and burst particle motion — tracks still draw — and the 0-agent workspace shows an
  honest empty state.
- Backend: enlarged `ArenaDto` (graph edges + alerts + per-card task/comms) rides the
  existing `snapshot` channel — no new IPC channel, no second watcher, DB still read-only.

## [0.5.0] — 2026-07-18 — P3a GUI ARENA

- drover-gui (Tauri v2): read-only cinematic ARENA + ARMORY over `.drover/herd.db` —
  workspace gate with recents + session restore; grouped hero-select roster, hero splash +
  lower-third, objective header with match progress + OPS TEMPO, CHRONICLE kill-feed +
  OBJECTIVE-BOARD toggle, loadout preview; ARMORY character sheet (level plate + XP,
  equipped build, doctrine ultimate, passive runes, MCP gear, summons, combat stats,
  engine roster, ghosted re-arm).
- Honest gamification: level/XP from missions (quadratic curve), model→rarity tier
  (APEX/ELITE/SCOUT), presence→state — all derived lib-side; nothing fabricated.
- lib: Snapshot read-model lifted to `drover::snapshot` (+presence/palette-hex/severity
  +level-xp/rarity), `LoadoutDto`, `Store::open_read_only`, `find_workspace_from`.
- New joined gate: `./gate.sh` (cargo suites + clippy + fmt + lean build + Vitest + Vite build).

## [0.4.0] — 2026-07-18
- Loadouts: per-class `subagents:` list — Claude Code subagents wired into the
  `claude` spawn via `--agents`
- Merged subagent library: project (`.claude/agents/`), user, and bundled
  defaults, resolved with project > user > bundled precedence
- Delivery is session-only — `--agents` is passed inline at spawn, nothing is
  ever written into a worktree
- CLI: `drover loadout subagent-add|subagent-rm|subagents`; dash armory (`a`)
  gained a SUBAGENTS row and a subs count in the class palette
- Role-respecting defaults: `orchestrator` → `code-architect`, `researcher` →
  `web-researcher`; `worker`/`coder`/`reviewer` start empty
- Claude-only: other runtimes skip `--agents` with a warning instead of
  failing the spawn

## [0.3.0] — 2026-07-18
- Observability: OTLP logs+metrics export by tailing the `events` table from the
  supervisor tick (off by default; `telemetry.enabled: false` unless configured)
- `drover stats --remote` — aggregate stats queried straight from the configured
  OpenObserve stream
- `drover export [--flush]` — drain the local events backlog to the OTLP endpoint
  on demand
- `drover doctor` — reports telemetry enablement, endpoint reachability, and
  whether env auth credentials are present
- `drover clean` flushes the pending backlog before deleting `herd.db`, so no
  events are silently dropped
- Example OpenObserve alerts (no-throughput, loop-break spike, task-fail spike)
  and an overview dashboard under `docs/observability/`
- HTTP-only by default; HTTPS endpoints require building with ureq's `tls`
  feature enabled

## 0.2.0 — 2026-07-17
- Role taxonomy: orchestrator / worker / coder / reviewer / researcher (manager & inspector stay as aliases)
- Personas: Overlord, Reviewer, Researcher, Worker, Coder + staged security placeholder (.drover/personas.yml + assets/personas/)
- Git isolation: worktree + branch per writing agent; orchestrator is sole integrator; clean --force prunes
- Goal modes: drover plan / create / prompt
- Runtime catalog: 10 CLIs with per-family capability table (doctor shows it)
- Herder grafts: loop-breaker fingerprints, momentum nudges, drover digest
- Structure: engine lib feature-gated from cli/tui
- Durable sim harness under sim/

## 0.1.0 — 2026-07-16
- Initial drover: SQLite bus, one-shot verbs, herder supervision, ratatui dash, palette, armory, herdr host
