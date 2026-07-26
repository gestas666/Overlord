# P7 — Lifecycle: start it safely, stop it at all — Design

- **Slice:** P7
- **Branch:** `p7-question-liveness` (name retained; the branch was cut before the slice was re-ranked)
- **Off:** master `b082fd2` / v0.17.0
- **Target:** **v0.18.0**
- **Status:** spec

---

## 0. One-sentence thesis

**`drover up` spawns four unattended AI agents that run with `--dangerously-skip-permissions`
and spend real money — and drover gives the operator no way to check the environment before
starting them, no honest report of whether they started, and no way to stop them.**

Every claim below was verified against source and the shipped `target/debug/drover` (v0.17.0).

---

## 1. Problem

Prior slices built the herd's *capabilities*. Nobody built its *lifecycle*. The three gaps
compound into the worst possible shape for the one command the README and QUICKSTART both put
in front of a stranger.

### 1.1 There is no off switch

`drover --help` lists **37** named subcommands (38 counting clap's own `help`). **Not one of them
stops the herd.**

The only code path in the tree that closes an agent pane is inside `up`'s `--fresh` branch
(`herd.rs:1741-1755`) — so *the only way to stop a herd is to start another one*. `host.rs`
has had the primitives the whole time (`PaneHost::close`, `PaneHost::is_alive`,
`TmuxHost::kill_session`); nothing calls them from a stop verb, because there is no stop verb.

QUICKSTART §10 makes this worse rather than better. Its troubleshooting table has **no row for
stopping the herd**, and the row a user would reach for says:

| Symptom | Fix |
|---|---|
| start over completely | `drover clean` (wipes DB + sessions; roles/teams/loadouts survive) |

`cmd_clean` never constructs a pane host at all. It deletes `herd.db` and the session tokens
and **leaves every agent pane alive** — now looping `drover receive <id> --wait` against a
database that no longer exists. The documented way to "start over completely" converts a
running herd into an orphaned one.

What is actually at stake: `teams.rs:37` makes `--dangerously-skip-permissions` drover's
**default** agent argument. So the thing with no off switch is a set of AI CLIs running
unattended with permission checks disabled, in the user's repo, billing their account.

### 1.2 `up` has no preflight, and fails silently for 14 minutes

Two preconditions decide whether a first run works. `up` checks neither before spawning.

**(a) `drover` on PATH.** `up` spawns the *dashboard* with an absolute path from
`std::env::current_exe()`, but every *agent* is driven by the injected `/drover <role> <id>`
slash command, whose body shells **bare `drover`** (`drover init`, `drover join`,
`drover receive … --wait`) — as do every nudge and every role brief.

**⚠ Corrected — the docs are not at fault here, the enforcement is.** An earlier draft said a
user following the README ends up with no `drover` on PATH. That is **false and unfair to the
docs**: `README.md` says *"cargo build --release   # → target/release/drover, add it to PATH"*
and `QUICKSTART.md` says *"# put it on your PATH: cp target/release/drover ~/.local/bin/"*.
Both tell you.

The real defect is that **nothing enforces it, and the natural next keystroke defeats it.**
After `cargo build --release` the obvious thing to type is `./target/release/drover up` — before
the copy, or instead of it — and that silently produces a herd where every agent's join fails in
its own pane. The same trap catches anyone whose PATH copy is **stale**: an installed `0.17.0`
against a freshly built `0.18.0` is a version skew `up` never checks, so the agents run a
different drover than the operator does. This is the blocker P5 filed as **B2** for the live run;
`sim/live.sh` already refuses to start without a PATH `drover` *and* refuses a version mismatch.
`up` — the command everyone actually runs — checks neither.

**(b) The configured runtime CLI is installed.** If it is not, the pane opens and nothing ever
becomes ready.

Either way the cost is paid per agent, in silence:

```
wait_ready(host.as_ref(), &pane, 90_000);        // herd.rs:1871 — 90 s
let join_deadline = … Duration::from_secs(120);  // herd.rs:1877 — 120 s
```

**⚠ Corrected — the two failure modes cost different amounts, and conflating them overstates the
commoner one.** These are arithmetic bounds from the two timeouts, not stopwatch measurements:

- **Runtime CLI missing (b):** the pane opens but its program never becomes ready, so
  `wait_ready` burns its full 90 s, the injection lands on nothing, and the join deadline burns
  120 s. **Up to 210 s per agent → ~14 min** for the default four-agent team.
- **`drover` not on PATH (a) — the README-follower's case, and the commoner one:** the runtime
  CLI itself starts fine, so `wait_ready` returns quickly. The cost is the join deadline alone,
  because the agent's `drover init` / `drover join` fail inside its own pane. **~120 s per
  agent → ~8 min.**

Either way it is minutes of a progress display that looks like it is working, ending in §1.3.

### 1.3 …and then it reports that the herd is live

Each failed agent does print a warning:

```
⚠ <id> spawned but has not joined yet — check its pane
⚠ orchestrator never joined — brief it manually
```

But the function then falls through, unconditionally, to:

```rust
println!("\x1b[1m  🐑 herd is live\x1b[0m — {} agents in {:.1}s",
         team.agents.len(), t0.elapsed().as_secs_f64());
```

`team.agents.len()` — the number **requested**, never the number that joined — and `Ok(())`,
so **exit code 0**. Fourteen minutes of waiting ends with *"🐑 herd is live — 4 agents in
843.2s"* and a success exit status, over a herd where nothing joined.

### 1.4 `doctor` refuses to run exactly when it is needed

`cmd_doctor` opens with `find_workspace()?` and `open_store()?` **before printing anything**
(`main.rs:2987-2989`). `.drover/` is gitignored, so a fresh clone has none — and `drover
doctor` exits 1 with a single error.

Its whole first half is *machine*-level, not workspace-level: slash-template diagnosis, the
runtime-capabilities table (which CLIs are installed, `--model` support, MCP support), and the
pane-host verdict carrying the one message a stranger most needs — the missing-`herdr`
instruction. **The command that would have diagnosed §1.2 in advance is the command that
refuses to run first.**

### 1.5 Two hard gates that cost minutes

- **No `LICENSE` file.** `README.md` ends with the word "MIT." and `Cargo.toml` carries
  `license = "MIT"`, but GitHub's license detection reads the *file*. The repo page will show
  no license — which disqualifies it from several awesome-lists and blocks adoption anywhere
  with a legal review step. The decision is already made and recorded twice; only the file is
  missing.
- **No `.github/` at all**, though `gate.sh` already encodes the complete quality gate. CI is
  the trust signal an evaluator checks before reading any code.

---

## 2. ⚠ Corrections — premises that did NOT survive grounding

Recorded so nobody re-derives them. These were the *filed* P7 candidates; all six were
re-derived against source, and four are dead. Full grounding evidence sits in the P8 spec §2.

1. **`leave` "is unauthenticated, so any caller can archive any agent" — do NOT ship as authz.**
   `check_session` is not an authorization check for *any* verb: drover has no ambient caller
   identity, it reads the expected token from the DB for the id the caller supplied, compares
   that value against itself, then compares a shared 0644 workspace file — and
   `session::validate` returns `Ok(())` when no file exists. Impersonation was demonstrated on
   the two verbs that *do* call it. `src/verbs.rs` already ships `leave` as `Audience::Operator`
   with that reason. Adding a check to one verb while `send`/`claim`/`requeue` stay impersonable
   buys no safety and reads as theater. drover's stated honesty — *"self-declared and unverified,
   like every other agent-facing verb"* — is an asset.
2. **`task pass`/`fail` store-side role check — NEGATIVE EV.** Would break the shipped `duo`
   preset, kill the documented dash override, refuse a call `orchestrator.md` itself commands,
   lock out custom-role herds, and force ~15 test rewrites — to enforce a rule `src/verbs.rs`
   contradicts.
3. **`goal set --as` provenance — NEGATIVE EV.** A second `"human"` hardcode the claim never
   named (`src/tui/palette.rs`) means a main.rs-only fix diverges the two operator surfaces; both
   are the operator's own hands and both record the truth; and P6 already rewrote
   `BRIEF_NO_GOAL_LINE` so the orchestrator never calls the verb.
4. **Custom roles get "no doctrine at all" — FALSE.** Measured with drover's own matcher, a
   custom role satisfies **15 of 24** agent-facing obligations via `JOIN_BODY`. It misses exactly
   P6's `--as` safety pair (`ask`, `backlog add`). Real, but P6-shaped; filed, not built.
5. **"A cancelled prerequisite silently wedges its dependents" — DISPROVED** (author's own
   hypothesis). `unsatisfied_deps` does treat `cancelled` as never-satisfying, but `task cancel`
   **cascades**: `Cancelled t-0lrsc2 and 1 dependent task(s)`. No defect.
6. **Two REAL liveness defects were proven and are NOT in this slice** — they are specced in
   `2026-07-27-p8-silent-stalls-design.md`, with live repros and controls: a pinned task that
   becomes ready notifies nobody, and an unanswered question from a departed agent permanently
   disables lease-expiry reclaim while `doctor --herd` reports OK. **P7 pulls exactly one fix
   forward from P8** — see §3.1 — because `drover down` would otherwise ship a known strand,
   multiplied by the size of the team.

---

## 3. Design

Six changes. `drover down` is the only new verb; everything else narrows, splits, or tells the
truth. No schema change.

### 3.1 `drover down` — the off switch

> Close every pane this herd owns, leave every byte of state intact.

- **Scope of "owns":** every registered agent's `pane_id` (`store.list_agents(true)`) plus the
  dashboard pane (`META_DASH_PANE`). This is exactly the set `up --fresh` already closes.
- **Host-aware**, matching `up --fresh`: tmux → `TmuxHost::kill_session()`; herdr → `close()`
  each live pane.
- **⚠ `up` must persist which host it used, because today nothing does.** Grounding found no
  `META_*` key recording the pane host, so after `drover up --host tmux` a later `drover down`
  would resolve the host from config and target **herdr** — closing nothing and reporting
  success. `up` writes the resolved host name to meta; `down` reads it and falls back to config
  when absent (a herd started by an older binary). This is a genuine gap the new verb exposes,
  not a nicety.
- **Extracted into ONE shared helper that `up --fresh` then calls.** Not stylistic: DEP-F07 —
  a guard applied to one of two copies of a path — is this codebase's most-repeated defect,
  recurring across P4b-2 and P4f. A second copy of the teardown logic here would be the third
  recurrence by construction.
- **State is preserved.** No DB deletion, no session-token deletion, no branch touching.
  `drover up` afterwards resumes the mission. `drover clean` remains the state-wiping verb.
- **Idempotent**, exit 0 when nothing is live, and it reports what it closed.

**Agent records, and the one fix pulled forward from P8.** `down` archives each agent it stops
— leaving them `active` with dead panes would make the supervisor try to respawn a herd the
operator just stopped, and would make `doctor` lie. But archiving is `unregister_agent`, which
**does not touch the agent's claimed task**: P8 §1.2 proves that orphans the task, and after
P6's lease-expiry exemption it can orphan it *permanently*. `down` is the mass version of
`leave`, so shipping it unchanged would create that strand **once per agent, in one command**.

Therefore P7 also implements **P8 §3.2**: departure reclaims the departing agent's claimed
tasks. This is the P4f/P6 discipline applied prospectively — *which previously-unreachable paths
does this change expose?* — not scope creep. `cmd_leave`'s output stops implying everything was
preserved and names what moved.

> ### ⚠⚠ AMENDED 2026-07-26 — this section originally mis-specified against the engine
>
> The first draft said the reclaim should go **inside `unregister_agent`**, reusing **"the same
> routed-vs-pinned reclaim helper the lease-expiry pass uses."** Grounding killed both halves.
> This is the P4f lesson exactly — *the spec mis-specifying against the engine*, which no
> per-task verification can catch, because each task would be correct against its brief.
>
> **(a) There is no such helper.** The routed-vs-pinned split lives **inline in the body of
> `Herder::tick`**: routed goes through `Herder::reclaim_or_park` (a **private, non-`pub`
> inherent method on `Herder`**, with a private `ReclaimOutcome` enum), and pinned is a bare
> `store.requeue_task(&task.id, None)`. `reclaim_or_park` is the **routed half only**. `Store`
> cannot call it, and nothing outside `herd.rs` can. **P7 must CREATE the shared helper it
> claimed to reuse**, on `Store`, and point both the lease path and departure at it.
>
> **(b) It must not go in `unregister_agent`**, which has **two** other callers with the opposite
> intent — `Herder::respawn`'s archive-then-spawn and `up`'s stale-registration clear. A new
> `Store::retire_agent` (archive **and** reclaim) serves `leave`/`down`; `unregister_agent` is
> left exactly as it is.
>
> ⚠ **Corrected during Task 1 — this said THREE, counting "the GUI's `leave` action".** Measured:
> `grep -rn unregister_agent src gui` returns only `herd.rs:Herder::respawn` and `herd.rs:up` as
> production callers. The GUI has no such call — its Deck RECALL button shells `drover leave`
> through the `main.rs` allow-list, so it is a **`retire_agent` caller**, and **RECALL now
> requeues the recalled agent's claimed task**. That is the right behaviour (a recall is a
> departure, not a restart) and the button is already marked `irreversible: true`, but it is a
> real change to a shipped GUI surface: say so in the CHANGELOG, and do not re-derive the
> three-caller premise.
>
> **(c) The departure disposition is NOT identical to the lease disposition**, and copying it
> verbatim would ship the very strand this fixes:
> - **Routed** (has `target_role`) → back to the pool, **without bumping the poison counter.**
>   `Store::return_to_pool` increments `dispatch_attempts` unconditionally and a task parks
>   forever at 5. An operator stopping and starting the herd five times is not a poison signal.
> - **Pinned** (no `target_role`) → `queued`, lease cleared, **assignee kept**. This looks wrong
>   in isolation — it is the "queued but pinned to an archived agent" state P8 §1.2 complains
>   about — but it is right for the headline workflow: `drover up` re-registers **the same agent
>   ids**, so a pinned task waiting for `worker-1` is picked up when `worker-1` returns.
>   Unassigning it instead would be worse: `claim_task` requires `assigned_to == the claimer`, so
>   an unassigned task with no `target_role` is claimable by **nobody** and dispatchable by
>   nobody. For the genuinely-permanent case (`drover leave`), the existing doctor orphan
>   advisory reports it and `drover task requeue --to <agent>` recovers it.
>
> **(d) Scope is `claimed` tasks only** — a task with a live lease and a defined disposition.
> `queued`/`review` tasks assigned to the departing agent are left alone, for the reason in (c).
>
> **(e) Transaction shape.** `unregister_agent` is **not** transactional today (two autocommit
> statements). `Store::return_to_pool` and `Store::requeue_task` each open their own
> `ImmediateTx`, and **nested `BEGIN IMMEDIATE` is a hard SQLite error** — so the tx-taking
> reclaim helper must be a private fn *inside* `store.rs` (`ImmediateTx` is a private type, so a
> `pub fn` taking one is an E0446), with the existing public wrappers preserved for outside
> callers.

### 3.2 `up` preflight — fail in seconds, not in fourteen minutes

Before spawning **anything**, `up` verifies and reports:

1. **`drover` resolves on PATH**, and its `--version` matches the running binary. Both checks
   and both messages already exist in `sim/live.sh` (P5's B2); this lifts them into the product.
2. **Every distinct runtime CLI the loaded team needs is installed.**
3. **A pane host is available** (this partly exists via `choose_host`; it moves ahead of the
   spawn loop and reports in the same block).

A failure is a hard `bail!` naming the precise fix (`cargo install --path .`, install the
runtime, install herdr).

**⚠ Amended twice at plan time. Read this before implementing check (1).**

*First amendment (superseded):* grounding found that `sim/simup.sh` runs
`"$DROVER_BIN" up --host tmux --team sim …` by **absolute path** with no `drover` on PATH, so an
unconditional check would break a currently-green harness. The first fix was a `--skip-preflight`
flag.

*Second amendment (the shipped design):* the pre-code review showed the flag was the wrong shape,
for two reasons. It would also break `sim/live.sh`'s fake tier; and — worse — **during this very
slice the version-match check fails on every developer machine**, because Task 11 bumps the crate
to `0.18.0` while any installed `drover` is still `0.17.0`. A precondition that the project's own
harness must opt out of is a precondition aimed at the wrong condition.

**The real condition is not "is `drover` on PATH" but "will any agent need it there".** The PATH
requirement exists solely because agents are driven by the injected `/drover <role> <id>` slash
command, whose body shells bare `drover`. An agent whose runtime is a scripted process that
reaches drover some other way does not need it. That is exactly the sim: its runtime is
`{"command": "env", "args": ["DROVER_BIN=…", …, "python3", fake, role, id]}`, and `env` is **not**
in `loadout::KNOWN_RUNTIMES` (`claude, codex, gemini, opencode, grok, agy, droid, pi, omp, devin`).

**So check (1) applies only when at least one agent's resolved runtime command is in
`KNOWN_RUNTIMES`.** The sim is exempt **by construction**, with no flag, no harness edit, and no
weakening for real users — every real team runs a known runtime. `--skip-preflight` still ships as
a documented last resort, but nothing in-tree needs it.

Check (2), runtime-installed, is unaffected: the sim's command is `env`, which is always present.

### 3.3 `up` reports what actually happened

- The banner counts **agents that joined**, not `team.agents.len()`.
- If **no** agent joined, `up` exits non-zero. If some did, it stays exit 0 with an explicit
  `N of M` line, so existing scripted callers that spawn a working herd are unaffected.

The asymmetry is deliberate: a partial herd is a real, supported state (late joiners keep
working — `herd.rs` logs `join_pending` for exactly that reason), while a zero-join herd is
never anything but a failure.

### 3.4 `doctor` runs without a workspace

Split `cmd_doctor` into a **machine** half (slash templates, runtime capabilities, pane host)
and a **workspace** half (herd checks, on-disk brief advisory). The machine half runs anywhere.
With no workspace, the workspace half prints one clear line pointing at `drover init` instead
of the whole command exiting 1.

`doctor --herd` without a workspace still errors — it is inherently workspace-scoped, and
silently printing nothing would be worse.

### 3.5 `clean` stops lying

`clean` detects live panes and **refuses**, pointing at `drover down`.

**⚠ Amended — do NOT overload `--force`, and do NOT make the store/host lookup unconditional.**
The pre-code review killed both halves of the first draft:

- **`--force` already means "also delete unmerged `drover/*` branches."** Making it *also* mean
  "proceed over a live herd" would leave the only escape from the new refusal a command that
  destroys the agents' branches too — strictly worse than the bug being fixed. The refusal gets
  its **own** opt-out flag, and `--force` keeps its single meaning.
- **The live-pane probe must degrade, never hard-fail.** `clean` is the documented recovery for a
  broken workspace, and `cmd_clean` today opens the store only under
  `#[cfg(feature = "telemetry")]`. An unconditional `open_store` would make `clean` fail on
  exactly the corrupt-database case it exists to rescue. If the store cannot be opened or no pane
  host is reachable, there is nothing live to protect — **proceed**, do not refuse.

The refusal is predicated on `pane_id.is_some() && host.is_alive(pane)`, not on mere agent
existence, so `clean_wipes_state` — which joins an agent whose `pane_id` is `NULL` — stays green
for the right reason.

### 3.6 The two hard gates

- **`LICENSE`** — MIT, matching `Cargo.toml` and `README.md`. Recording a decision already made
  twice, not making a new one.
- **`.github/workflows/gate.yml`** — runs the `gate.sh` stages on CI. The repo has no remote
  today; the workflow is inert until it has one and costs nothing until then.

### 3.7 Docs

`QUICKSTART.md` §10 gains a **"stop the herd"** row, and its "start over completely" row stops
implying `clean` stops anything. `README.md` gains `down` in the cheat sheet.
`src/verbs.rs` classifies `down` as `Audience::Operator` — the P6 inventory test **fails the
build** until it does, which is the invariant working as intended.

---

## 4. Honest limits (stated so nobody over-trusts this)

- **`down` closes panes; it does not verify the agent process died.** `PaneHost::close` is the
  same primitive `up --fresh` has always used. A runtime that survives its pane is out of scope
  and undetectable through this interface.
- **`down` can only close panes drover still has an id for.** `Herder::respawn` calls
  `store.set_agent_pane` with the NEW pane, overwriting the old id. If a previous pane was not
  closed, its id is gone from the DB and `down` cannot reach it. So `down` is exact for a herd
  that `up` started and imperfect for one that has been through failed respawns. `drover doctor`
  is the place to surface such strays; P7 does not add that check.
- **`up` after `down` resumes the mission, not necessarily the roster.** A non-fresh `up` selects
  its team the way it always has; `down` does not pin the roster that was running. Anyone
  expecting `down`/`up` to be a perfect round-trip of *which agents existed* should read
  `select_up_team` first. The mission state — goal, backlog, tasks, messages — is fully preserved,
  which is what the verb promises.
- **Preflight checks presence, not health.** A `drover` on PATH that is broken, or a runtime CLI
  that is installed but unauthenticated, still reaches the spawn loop and still costs 210 s per
  agent. Closing that needs a real handshake, which is a bigger slice.
- **`up`'s exit-code change is deliberately conservative** (§3.3). A herd where 1 of 4 agents
  joined still exits 0. That is a judgement call, made to avoid breaking scripted callers; the
  `N of M` line is what makes it honest.
- **The two proven liveness stalls are NOT fixed here** beyond the one reclaim path §3.1 needs.
  P8 is specced, with repros, and is the next slice.
- **No live-herd proving run.** As with P5 and P6, everything is tested plus hand-reproduced
  against the debug binary in scratch workspaces. `LIVE_RUNTIME=claude ./sim/live.sh` remains
  never-executed — though §3.2 lifts that harness's own preconditions into `up`, which is most
  of what has kept it from running.

---

## 5. Out of scope (YAGNI / deliberate, with the reason)

- **Any authorization or session change.** §2.1 — negative EV and dishonest.
- **`task pass`/`fail` role enforcement; `goal set --as`; custom-role doctrine.** §2.2-2.4.
- **The P8 liveness fixes**, except the one reclaim path §3.1 requires. Separate thesis,
  separate slice, already specced.
- **`down --agent <id>`** (stop one agent). `drover leave` plus a pane close is the existing
  path; a selective form can ride this seam later.
- **A GUI stop button.** The Deck's `herd_action` funnel could carry `down` trivially, but a
  one-click irreversible herd-stop deserves its own product call.
- **Restarting a downed herd in place** (`drover up` already resumes). No `drover restart`.
- **Making `up` idempotent / re-attaching to a live herd.** Today it refuses; that is correct
  and unchanged.

---

## 6. Done means

- `drover up` in an environment missing `drover`-on-PATH fails in **seconds** with the fix,
  instead of 14 minutes with a success banner.
- `drover down` stops a running herd and `drover up` resumes it, with **every claimed task
  released from its lease** — no task is left `claimed` by an agent that is gone.

  **⚠ Deliberately NOT claimed: "no task is orphaned."** An earlier draft said that, and it
  contradicted §3.1(c): a **pinned** task is returned to `queued` with its assignee kept, so
  between a `down` and the next `up` it is a queued task assigned to an archived agent — which is
  the definition of the existing doctor orphan advisory. That is the correct trade (see §3.1(c):
  unassigning it would make it claimable by nobody, and `up` re-registers the same agent ids), but
  the honest claim is *"no live lease survives its agent"*, not *"nothing is ever orphaned."*
- `drover doctor` prints the runtime/pane-host diagnosis on a fresh clone.
- `drover clean` cannot silently orphan a live herd.
- `LICENSE` exists; CI runs the gate.
- Every change carries a test proven to bite (remove the fix → the test fails).
- `./gate.sh` GREEN, with the version-bump commit gated **before** the merge.
