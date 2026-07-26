# P7 — Lifecycle: start it safely, stop it at all — Implementation Plan

Spec: `docs/superpowers/specs/2026-07-26-p7-lifecycle-design.md`
Branch: `p7-question-liveness` (off master `b082fd2` / v0.17.0) · Target **v0.18.0**

---

## ⚠ How this plan is written, and why it differs from P4e–P6

Those plans pasted verbatim implementation code. **Three consecutive slices then had the
plan's own code fail the gate** — `clippy::useless_vec` and `cloned_ref_to_slice_refs` under
`-D warnings`, and hand-written test structs that were not rustfmt-formatted — because
per-task `cargo test` runs neither clippy nor fmt. P5 additionally lost a `sed` to line
numbers that had moved.

So this plan specifies **behaviour, assertions, and symbol anchors**, and each task ends by
running clippy and fmt itself. Implementers **read the current source** rather than trusting a
snippet frozen at planning time.

**Never cite a line number.** Anchor to `file.rs:symbol_name`. Line citations have gone stale
and caused defects in three separate slices, including inside the reviewer's own corrections.

---

## Global constraints (apply to EVERY task)

1. **TDD.** Write the failing test first. Run it. **Paste the actual failure output** into the
   task report — a test that was never seen red is not a test, and P5 shipped a task where the
   red phase was vacuous because the file was not yet declared in `lib.rs` (an undeclared file
   is never compiled, so `cargo test` reports `0 passed`, not a compile error).
2. **Every task ends with, from `drover/`:**
   ```
   cargo test --features telemetry --quiet
   cargo clippy --all-targets --features telemetry -- -D warnings
   cargo fmt
   ```
   `cargo fmt` (not `--check`) — normalise, then confirm `cargo fmt --check` is clean.
3. **Prove the test bites.** After green, revert the production change only, confirm the new
   test FAILS, restore. Report the failure message. A test that passes with the fix removed is
   not evidence.
4. **`gui/src-tauri` is a STANDALONE crate** (own `Cargo.lock`, NOT a workspace member). If a
   task touches it, run cargo from *inside* `gui/src-tauri`. P7 is not expected to touch it —
   if a change forces a GUI edit, STOP and report, because that means a shared type widened.
5. **No line numbers in any comment, doc, or reason string you write.** Symbols only.
6. Commit per task: `feat(p7): …` / `fix(p7): …` / `docs(p7): …` / `chore(p7): …`.

---

## Task 1 — `leave` must not orphan the task it archives

*Spec §3.1, second half. This is the one fix pulled forward from P8; `drover down` (Task 3)
would otherwise create this strand once per agent.*

**Anchors:** `store.rs:unregister_agent`, `main.rs:cmd_leave`, the lease-expiry loop in
`herd.rs` around `store.expired_leases()`, and the routed-vs-pinned reclaim helper that loop
calls (find it by name — it enforces the poison-park threshold and an assignee CAS).

**RED.** In `src/store.rs`'s test module, a test proving today's orphan: register an agent,
create + claim a task, `unregister_agent`, then assert the task is back to `queued` with its
lease cleared. It must fail now, showing the task still `claimed`.

**GREEN.** Departure reclaims the departing agent's claimed task(s) **in the same transaction as
the archival** — but **NOT by changing `unregister_agent`.** See the blocker below.

### ⚠⚠ BLOCKER resolved at plan time — do NOT put the reclaim in `unregister_agent`

`Herder::respawn` calls `store.unregister_agent(agent_id)` as part of its archive-then-spawn
cycle (grep `unregister_agent` — respawn is a caller, and P5's doctor WARN ③ doc comment already
names *"`Herder::respawn`'s archive-then-spawn window"* alongside `drover leave`).

So `unregister_agent` has **two callers with opposite intent**:

| Caller | Intent | Correct behaviour |
|---|---|---|
| `cmd_leave`, new `cmd_down` | the agent is **going away** | reclaim its task |
| `Herder::respawn` | the agent is **coming straight back with the same id** | leave its task alone |

Putting the reclaim inside `unregister_agent` would requeue the in-flight task of **every
respawned agent** — an unspecified behaviour change to the nudge→respawn recovery ladder, and
one that could hand a pooled task to a second agent while the first is mid-restart.

**Therefore:** leave `unregister_agent` exactly as it is. Add a **new** store fn — name it
`retire_agent` — that archives **and** reclaims in one transaction, and point `cmd_leave` and
`cmd_down` at it. `respawn` keeps calling `unregister_agent`.

A test must pin the distinction both ways: `retire_agent` requeues; `unregister_agent` (and
therefore respawn) does not. **If you find yourself adding a `bool` parameter to
`unregister_agent`, stop — that is the wrong shape and it hides the intent at every call site.**

⚠ **The second structural question, and you must answer it in your report before coding:**
the existing routed/pinned reclaim helper may live on `Herder` (herd.rs), not on `Store`. If
so it **cannot** be called from `Store::unregister_agent`. Do **not** silently copy it — DEP-F07
(a guard applied to one of two reclaim paths) is this codebase's most-repeated defect and has
recurred across P4b-2 and P4f. Instead:
- If the shared logic is already on `Store`, call it.
- If it is on `Herder`, move the **store-level** part (the requeue write: routed → `assigned_to
  = NULL` + `queued` + lease cleared; pinned → keeps assignee, `queued`, lease cleared) down
  onto `Store` as one private fn, and have BOTH the herder path and `unregister_agent` call it.
  The herder-only concerns (poison-park counting, narration, the CAS against a concurrent
  supervisor) stay on `Herder`.

Semantics must **match the lease-expiry path exactly**: routed (has `target_role`) returns to
the pool; pinned keeps its assignee. Add a test for each.

**Also:** `cmd_leave`'s output currently says *"Unread work was preserved."* — true of messages,
false of the claimed task. It must now name what was requeued.

**Do not** change `answer_question`, the open-question exemption, or anything else from the P8
spec. Task 1 is the reclaim write only.

---

## Task 2 — Extract the pane-teardown helper (pure refactor, no behaviour change)

*Spec §3.1, first half.*

**Anchors:** the host branch inside `herd.rs`'s `up` flow that runs under `opts.fresh` — a tmux
arm calling `TmuxHost::kill_session` and a herdr arm looping `store.list_agents(true)` pane ids
plus the dashboard pane from `META_DASH_PANE`. Also `host.rs:PaneHost` (`close`, `is_alive`),
`host.rs:choose_host`.

**GREEN (refactor first, no new behaviour).** Extract that logic into one public helper in
`herd.rs` — something like `teardown_panes(store, host, session, host_name) -> Result<TeardownReport>`
— returning what it closed (count of agent panes, whether the dash pane was closed). `up
--fresh` calls it and behaves identically.

**Test.** Using the existing fake/mock `PaneHost` in `herd.rs`'s test module (find it — the
`down` test in Task 3 needs the same one), assert the helper closes every live agent pane and
the dash pane, clears `META_DASH_PANE`, and is a no-op for panes reporting not-alive.

**Existing tests for `up --fresh` must still pass unchanged.** If none exist, say so.

⚠ `choose_host(prefer, session, boot)` **boots the herdr server when `boot` is true.** The
helper must not choose a host itself — it takes one. Task 3 passes `boot = false`.

---

## Task 3 — `drover down`

*Spec §3.1.*

**RED, and it is the P6 invariant working:** add the `Down` arm to the clap `Commands` enum
first, run `cargo test`, and the bin test that walks `Cli::command()` and asserts set-equality
with `verbs.rs`'s inventory **fails the build until `down` is classified.** Paste that failure.

**GREEN.**
- `verbs.rs`: classify `down` as `Audience::Operator` with a reason string in the format the
  citation test enforces (read that test; it requires a `file.rs:` shape). Anchor the reason to
  a **symbol**, not a line.
- `cmd_down`: open the workspace, resolve the host with `choose_host(…, boot = false)`, call
  Task 2's helper, then archive each agent it stopped (which now reclaims their tasks, Task 1).
- **State is preserved**: no DB delete, no session-token delete, no branch touching.
- **Idempotent, exit 0** when nothing is live. `choose_host` with `boot = false` **errors** when
  the herdr server is not running (`"herdr server is not running…"`); `down` must treat that as
  *nothing to stop* and exit 0 with a plain message, not propagate the error.
- Report what it closed and what it requeued.

**Tests.** Herd-level test with the fake host: two agents with live panes + a dash pane → `down`
closes all, archives both, and requeues a claimed task. Plus: `down` on a herd with nothing
alive exits 0. Plus a CLI test asserting the verb exists and its no-op message.

---

## Task 4 — `up` preflight

*Spec §3.2.*

**Anchors:** the top of `herd.rs`'s `up` (staged progress, team load, host choice) — the
preflight goes **before the first `spawn_agent`**. `sim/live.sh` already implements the two
`drover`-on-PATH checks; read it and lift its logic and its wording. `host.rs` has a
binary-presence helper (`binary_installed` or similar) — reuse it. `teams.rs` / `loadout.rs`
yield each agent's runtime command.

**RED.** A test that `up` fails fast when a precondition is unmet. If `up` is not unit-testable
end-to-end, extract the preflight into a pure function
(`preflight(team, config, path_lookup) -> Result<()>`) taking an injectable lookup, and test
**that** exhaustively. Prefer this — it is testable and the spawn loop is not.

**GREEN.** Before spawning anything, verify and report:
1. `drover` resolves on PATH **and** its `--version` matches the running binary.
2. Every distinct runtime CLI the loaded team needs is installed.
3. A pane host is available.

Failure is a hard `bail!` naming the precise fix (`cargo install --path .`, install the runtime,
install herdr). Proceeding past a failed precondition costs 210 s per agent (`wait_ready` 90 s +
the join deadline 120 s) and cannot succeed.

### ⚠⚠ BLOCKER resolved at plan time — the preflight WOULD have broken the sim

Verified, not assumed. `sim/simup.sh` runs:

```
"$DROVER_BIN" up --host tmux --team sim --goal "produce artifacts" --fresh --no-attach
```

`$DROVER_BIN` is an **absolute path** and the harness does not put `drover` on PATH, so
precondition (1) would fail and **`sim/simup.sh` — currently green — would break.**

Its agents are scripted `fake_agent.py` processes whose runtime is
`{"command": "env", "args": ["DROVER_BIN=…", "DROVER_WS=…", "python3", fake, role, id]}`, so they
reach drover through the injected `DROVER_BIN` and **never shell bare `drover`**. The precondition
is genuinely inapplicable to them — but `up` cannot detect that, because it injects
`/drover <role> <id>` into every pane regardless of who is listening.

**Resolution (spec §3.2 amended to match):** add **`--skip-preflight`** to `up`, documented as
being for test harnesses, and pass it from `sim/simup.sh`. Do **not** pass it from `sim/live.sh` —
that tier already enforces both preconditions itself, more strictly, and it is where they matter.

Precondition (2) is unaffected: the sim's `runtime.command` is `env`, which is always present.

**Both sim tiers must still pass at the end of this task.** Run `sim/simup.sh` and report its
verdict line verbatim.

---

## Task 5 — `up` reports what actually happened

*Spec §3.3.*

**Anchor:** the closing banner in `herd.rs`'s `up` — currently `team.agents.len()`, the number
**requested**, printed unconditionally after the per-agent `join_pending` warnings, followed by
`Ok(())`.

**RED.** A test that a team where no agent joins does not report a live herd.

**GREEN.** Count agents that actually joined. Banner reports joined-vs-requested. Exit non-zero
**iff zero agents joined**; a partial herd stays exit 0 with an explicit `N of M` line.

The asymmetry is deliberate (spec §3.3): late joiners are a real supported state — `herd.rs`
logs `join_pending` for exactly that — while a zero-join herd is never anything but a failure.
**Do not** make a partial herd non-zero; it would break scripted callers.

---

## Task 6 — `doctor` runs without a workspace

*Spec §3.4.*

**Anchor:** `main.rs:cmd_doctor`, which opens with `find_workspace()?` then `open_store()?`
**before printing anything**.

**RED.** A CLI test running `doctor` in a directory with no `.drover/`: today it exits 1 with a
single error; assert it prints the runtime/pane-host diagnosis instead.

**GREEN.** Split into a machine half (slash-template diagnosis, runtime capabilities, pane-host
verdict) and a workspace half (herd checks, on-disk brief advisory). The machine half runs with
no workspace; the workspace half prints one clear line pointing at `drover init`.

`doctor --herd` with no workspace **still errors** — it is inherently workspace-scoped.

⚠ Watch for a trap: `find_workspace()` walks upward. A test must run somewhere with no `.drover/`
in **any** ancestor, or it will silently find the developer's own workspace and pass for the
wrong reason. Use a temp dir and say in the test comment why.

---

## Task 7 — `clean` stops lying

*Spec §3.5.*

**Anchor:** `main.rs:cmd_clean`, which never constructs a pane host and so leaves every agent
pane alive against a deleted database.

**RED.** A test that `clean` refuses when a live pane exists.

**GREEN.** Detect live panes (host with `boot = false`; if the host is unavailable there is
nothing live) and refuse, pointing at `drover down`. `--force` proceeds after saying what it is
about to orphan. Preserve `--force`'s existing branch-deleting meaning — it now means both.

---

## Task 8 — Docs

*Spec §3.7.* No code.

- `QUICKSTART.md` §10 troubleshooting: add a **stop the herd** row (`drover down`), and correct
  the "start over completely" row so it no longer implies `clean` stops anything.
- `README.md`: `down` in the cheat sheet.
- `docs/`: a short lifecycle note covering `up` → `down` → `up` (resumes) → `clean` (wipes).

---

## Task 9 — `LICENSE` and CI

*Spec §3.6.* No code.

- `LICENSE` at `drover/` — MIT, matching `Cargo.toml`'s `license = "MIT"` and `README.md`.
  Copyright holder: read what the repo already states; if it states nothing, use "the drover
  authors" rather than inventing a name.
- `.github/workflows/gate.yml` running the `gate.sh` stages. The repo has **no remote today**,
  so this is inert until it has one — do not attempt to run it. Pin action versions; cache
  cargo and npm.

⚠ Confirm where `.github/` belongs. `gate.sh` lives at `drover/`, but the git repo root may be
the parent. **Check `git rev-parse --show-toplevel` and put `.github/` at the true root**, with
the workflow `cd`-ing appropriately. Getting this wrong makes CI silently never run.

---

## Task 10 — CHANGELOG and the gated version bump

*Last task. Two lessons are pinned here.*

1. **Bump by CONTENT, never by line number.** P5's spec named `tests/cli.rs:2761/:2772` for the
   version literals; by bump time they had moved to 2882/2893 and the `sed` was a silent no-op.
   Find every occurrence of the old version by grepping for the literal string, change each,
   then **grep for the old version again and confirm zero hits** outside CHANGELOG history.
   Both crate versions are pinned by a test in `tests/cli.rs` (find it by name).
2. **Gate the bump commit BEFORE merging.** P4c merged an un-gated bump and the version-pin test
   failed on merged master. Run the FULL `./gate.sh` on the bump commit. Lockfiles regenerate
   during the gate — that is exactly why it must be gated before it is committed as final.

CHANGELOG entry for `0.18.0` in the established voice: lead with what the operator can now do,
name the measured numbers (210 s per agent, ~14 min for the default team, 36 subcommands and no
off switch), and state plainly that the banner used to print the requested count.

---

## Done means

- `./gate.sh` GREEN on the branch, including the bump commit.
- Both sim tiers still pass (`sim/simup.sh`; the fake tier of `sim/live.sh`).
- Every task reported a RED it actually saw, and a bite-check after green.
- Hand-verified against the built binary, in a scratch workspace:
  - `drover up` with no PATH `drover` fails in seconds naming the fix — not 14 minutes.
  - `drover up` → `drover down` → `drover up` resumes, and no task is orphaned by either.
  - `drover doctor` on a fresh clone prints the runtime/pane-host diagnosis.
  - `drover clean` refuses over a live herd.
- No line-number citations introduced anywhere.
