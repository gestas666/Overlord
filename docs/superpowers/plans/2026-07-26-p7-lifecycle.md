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

## ⚠⚠ TESTABILITY CONTRACT — read before Task 2. All five review lenses raised this.

The first draft's RED steps assert on behaviour that lives inside functions which **construct
their own `PaneHost` and `Store`**. `herd::up` is untestable in-process and the repo says so
(`src/herd/backlog.rs`: *"`up` itself resolves a real pane host, spawns real agent CLIs and sleeps
in `wait_ready`, so no test can call it"*). `cmd_down` and `cmd_clean` would be the same by
default. **A RED phase you cannot reach is not a RED phase.**

Two rules resolve every affected task:

**(1) Extract, then test the extraction.** Anything with real logic goes into a free function that
takes what it needs — `&Store`, `&dyn PaneHost`, a session name, a lookup closure — and the CLI
arm becomes thin wiring. Applies to: the teardown helper (Task 2), the preflight (Task 5), and the
join-count/report decision (Task 6). Thin wiring may be covered by a CLI test or left uncovered;
**logic may not.**

**(2) A NEW recording fake `PaneHost` is required.** Every lens independently found that the two
existing fakes in `herd.rs`'s test module **hardcode `is_alive → true` and no-op `close`**, so
neither can express *"assert this pane was closed"* or *"a not-alive pane is skipped"* — the two
assertions Tasks 2 and 3 exist to make. Write one that **records** every `close(pane_id)` and lets
each pane's `is_alive` be set per-id. Put it where both Task 2 and Task 3 can use it. Do not
extend the existing fakes in place if that would perturb the tests already relying on them.

**Which test level each task uses — decided here, not left to the implementer:**

| Task | Level | Why |
|---|---|---|
| 1 reclaim | store unit tests | pure store logic, harness already exists |
| 2 teardown helper | unit + new recording fake | the assertions are about `close` calls |
| 3 `down` | unit (helper) + CLI (no-host path) | wiring is thin; the no-host path is reachable from a CLI test |
| 4 citations | lib unit test | it is a test about a table |
| 5 preflight | unit, injected lookup | must not touch a real PATH |
| 6 `up` banner | unit on the extracted report fn | `up` itself stays untestable |
| 7 `doctor` | CLI | already the established pattern for doctor |
| 8 `clean` | CLI | already the established pattern |

⚠ **Task 2 is a pure refactor, so the global "prove the test bites" rule cannot apply to it as
written** (there is no behaviour change to revert). Its bite-check is different: assert the new
test fails if the helper is made a no-op. Say so in the task report rather than skipping the step.

---

## ⚠ Grounding corrections — MEASURED, do not re-derive

A parallel extraction pass read every seam this plan touches. These are facts, verified against
the tree (and several against the running binary). **Baseline is GREEN** (`cargo test --lib
lease` → 11 passed; `cargo test --lib verbs` → 18 passed; the bin parity test passes).

**Reclaim (Task 1)**
- **The "shared routed-vs-pinned reclaim helper" DOES NOT EXIST.** The split is inline in
  `Herder::tick`: routed → `Herder::reclaim_or_park` (**private `fn`**, on `Herder`, with a
  private `ReclaimOutcome` enum); pinned → bare `store.requeue_task(&task.id, None)`. `Store`
  cannot call `reclaim_or_park`. **Task 1 must CREATE the shared helper, on `Store`.** Spec §3.1
  is amended accordingly.
- `unregister_agent` is **not transactional** today — two autocommit statements.
- **Nested `BEGIN IMMEDIATE` is a hard SQLite error** (proved: `BEGIN IMMEDIATE; BEGIN
  IMMEDIATE;` → *"cannot start a transaction within a transaction"*). `return_to_pool` and
  `requeue_task` each open their own. So the tx-taking helper must be a **private fn inside
  `store.rs`** — `ImmediateTx` is private, and a `pub fn` taking one is E0446 — with the existing
  public wrappers preserved (`two_supervisor_lease_expiry_reclaims_exactly_once` depends on
  `return_to_pool` keeping its own-transaction wrapper).
- `ImmediateTx::drop` **rolls back**. Any `?` on a per-task reclaim inside the retire transaction
  discards the archival too. `ensure_updated` **bails** on a lost CAS — it is not a silent no-op.
- **The poison counter is a landmine.** `return_to_pool` bumps `dispatch_attempts`
  unconditionally and a task parks forever at 5. Departure must **not** bump it.
  `max_dispatch_attempts` is hardcoded `5` in `Policy::default()` and `Herder::new`, **not** in
  `config.rs`; keep it a threaded parameter or
  `claim_lease_expiry_cycle_parks_once_and_stops_redispatching` can no longer set up its scenario.
- **Ordering trap, both directions.** Archive-then-reclaim: `requeue_task(id, Some(departing))`
  calls `require_active_agent` first and bails on the just-archived agent. Reclaim-then-archive:
  the park ping's `send_message` also calls `require_active_agent`.
- `expired_leases()` **cannot** be reused — its WHERE requires `lease_expires_at < now` and a
  departing agent's lease is live. Use `list_tasks(Some(id), Some(TASK_CLAIMED))`.
- **Do NOT copy the open-question exemption into the departure path.** The lease path skips
  reclaim when `agent_has_open_question(&owner)`; copying it would mean the agents in P8's STALL
  B — the ones that asked and then left — are exactly the ones never reclaimed.
- **TWO other callers of `unregister_agent`**, both silently affected if you change it:
  `Herder::respawn` and `up`'s stale-registration clear. ⚠ **Corrected in Task 1 — this grounding
  block originally said THREE**, adding "the GUI's `leave` action". `grep -rn unregister_agent src
  gui` finds no GUI call: the Deck's RECALL button shells `drover leave`, so it is a
  **`retire_agent`** caller and **RECALL now requeues the recalled agent's claimed task**. Correct
  behaviour (a recall is a departure), but a real change to a shipped GUI surface — CHANGELOG it.
- **Two "work preserved" strings, not one:** `cmd_leave`'s `println!` *and* the clap doc comment
  `/// Archive an agent (its unread work is preserved)`. Changing only the first leaves `--help`
  lying.

**Teardown / `down` (Tasks 2-3)**
- `choose_host(…, boot = true)` **spawns a detached `herdr server`** and blocks up to 10 s. Use
  **`herd::observer_host(workspace)`** — already `pub`, already `boot = false`, already returns
  `None` rather than erroring when the server is down.
- `kill_session` / `session_exists` are **inherent methods on `TmuxHost`, not on the `PaneHost`
  trait**. A helper typed `&dyn PaneHost` physically cannot do the tmux arm — it also needs
  `session: &str` and must build its own `TmuxHost`.
- The two arms have **different error policies**: tmux `kill_session()?` hard-bails; herdr
  `let _ = host.close(pane)` swallows. `down` must be tolerant.
- **The tmux arm never clears `META_DASH_PANE`** — only the herdr arm does. The shared helper
  should clear it on both paths; call that out as a small, correct behaviour change rather than
  letting it slide in silently.
- `store.list_agents(true)` — `include_archived = true` is **load-bearing**; an archived agent
  can still own a live pane. And `unregister_agent` **bails** on an already-archived id, so a
  `down` loop must tolerate that.
- The `else` branch of the herdr arm (the *"already running in herdr"* refusal) is **not**
  teardown — it is `up`'s non-fresh double-spawn guard. It stays in `up`.
- Prefer `host.name() == "tmux"` over the raw `host_pref` string — it cannot drift from what was
  actually constructed.
- **`Command::Up` uses `std::env::current_dir()`, not `find_workspace()`.** `down` must use
  `find_workspace()`, or invoked from a subdirectory it will open a brand-new empty `herd.db`
  and report "nothing to close".
- **Neither `herd::up` nor any host fn has ANY test coverage today.** A fake `PaneHost` must be
  reached for, or written.

**verbs.rs / parity (Task 3)**
- **Two separate `78` literals** must become `79`: `verbs::tests::inventory_counts_are_pinned`
  (also `op` 48→49) and the bin test `every_clap_verb_is_classified_and_every_classified_verb_exists`.
- `ALL_VERBS` is asserted **sorted and duplicate-free**, and the bin test asserts **set equality
  before** the count — so the `down` row must sit alphabetically **between `doctor` and
  `export`**, not appended.
- `operator_reasons_are_substantive_cited_and_distinct` only checks for a `.rs:` substring and
  uniqueness — **a fabricated citation passes the gate.** Cite a symbol that exists.

**`down` / clap (Task 3) — measured against the built binary**
- **The enum is `Command`, NOT `Commands`.** `grep -n 'enum Commands' src/main.rs` returns
  nothing. Every dispatch arm is `Command::Xxx`.
- **`drover down` is NOT an error today — it silently JOINS the herd.**
  `#[command(external_subcommand)] External(Vec<String>)` routes it to `cmd_join("down", …)`,
  which prints *"Joined as down (role: down)."*, **writes an agent row**, and exits 0. So Task 3
  does not add a verb to empty space; it reclaims one that currently has surprising behaviour.
  Say so in the CHANGELOG.
- **THREE numeric literals**, two files, failing **one at a time** across two test binaries:
  `main.rs` 78→79 (bin test), `verbs.rs` `ALL_VERBS.len()` 78→79 **and** `op` 48→49 (lib test).
- The row sorts **between `doctor` and `export`** (byte order: `doctor < down < export`).
  The intuitive spot near `dash` fails `inventory_paths_are_unique_and_sorted`.
- `--help` order is **declaration order**, not alphabetical — so the enum position is a pure UX
  call. Put `Down` right after `Up`; it reads as the off-switch pairing.
- **Four verb surfaces exist; only clap↔`verbs.rs` is parity-tested.** `src/tui/palette.rs::COMMANDS`
  and `gui/src-tauri/src/main.rs::ALLOWED` are not. Decide deliberately whether `down` belongs in
  them; if you add it to `ALLOWED`, test from **inside** `gui/src-tauri`.

**Preflight (Task 5) — measured**
- **`up` cannot be unit-tested, and the repo says so** (`src/herd/backlog.rs`: *"`up` itself
  resolves a real pane host, spawns real agent CLIs and sleeps in `wait_ready`, so no test can
  call it."*). Zero tests invoke `up`. The free-function-with-injected-lookup shape is therefore
  the **primary** design, not a fallback.
- **The GUI shells `drover up`** (`ALLOWED` has `("up", …)` and `("up_fresh", …)`;
  `resolve_drover_bin` tries prefs-path → PATH → `$HOME/.local/bin`, and `run_drover` passes **no
  env**). A hard PATH bail can break the GUI's launch button — check this before choosing the
  failure mode.
- **Preflight proves nothing about the PANE's environment.** `HerdrHost::spawn_agent` passes no
  `--env`, and pane env comes from the **herdr server's** environment, not the `up` shell's. A
  `drover` on the caller's PATH does not imply one in the pane. The check is still worth having —
  it catches the common case — but it must not overclaim, and §4 of the spec must say so.
- **Do NOT call `Loadout::arm` to enumerate runtimes** — it has side effects (`write_mcp_config`
  writes into `.drover/mcp/`). Enumerate from `base.command`; `arm` provably never mutates it.
- **Replicate `up`'s error tolerance exactly** — it does
  `loadout::load(…).unwrap_or_else(|_| Loadout::new(&agent.role))`, so a corrupt loadout degrades
  to defaults and the agent still spawns. A stricter preflight would refuse launches that work today.
- `setup::is_installed` is PATH-scan-only. `drover --version` prints `drover 0.17.0`; parse field 2.
- **No new dependency.** `version_and_dependency_surface_pinned` fails the build if preflight adds
  one (e.g. a `which` crate). Build it from `std` + `setup::is_installed`.

**`doctor` split (Task 7) — measured**
- **`brief_drift(&workspace)` sits INSIDE the `!herd_only` block** and is workspace-dependent, so
  the split is not "lift the whole block". Telemetry is the second workspace-dependent piece in
  there, hidden behind `#[cfg(feature = "telemetry")]`.
- **`open_store` MUTATES DISK** — proved: `mkdir -p X/.drover && cd X && drover doctor --herd`
  exits 0 and leaves a fresh 61440-byte `herd.db`.
- **`find_workspace()` walks UP, and `/private/tmp/.drover` exists on this machine.** The
  extractor's first no-workspace run silently found it and printed a clean report. The test needs
  a tempdir with no `.drover` in **any** ancestor — assert that precondition in the test itself.
- **Do not add the no-workspace message to `find_workspace`** — that string is shared by 35 call
  sites in main.rs plus the GUI.
- `--herd` is a plain bool, so a flag-based split adds **zero** clap paths. A `doctor machine`
  **subcommand** would add one and drag in all three verb-count literals — don't.
- `doctor_herd_does_not_print_the_brief_advisory` is **the test most likely to break**, and the
  one that bites if `brief_drift` moves without re-applying its `!herd_only` guard.

**`clean` (Task 8) — measured**
- `cmd_clean` opens the store **only** under `#[cfg(feature = "telemetry")]` and only if telemetry
  is enabled. The live-pane refusal needs `open_store` + a host **unconditionally and before** the
  `remove_file` loop — a restructure of the function head, not an insertion.
- `clean_wipes_state` (tests/cli.rs) runs a bare `clean` with a joined agent and expects success.
  `cmd_join` passes `None` as pane_id, so **predicate the refusal on `pane_id.is_some() &&
  is_alive(pane)`** and it stays green. Predicate it on mere agent existence and it breaks.
- ⚠ **Reconsider overloading `--force`.** It currently means "also delete unmerged `drover/*`
  branches". Making one flag mean two different destructive things is a real usability smell.
  Prefer a distinct opt-out, or make the refusal unconditional and tell the user to run `down`
  first. Decide explicitly and record the reason.

**Pre-existing defects in code this slice touches — fix them while you are here**
- `src/doctor.rs`'s C9 comment cites `main.rs:1046-1052` for `cmd_leave`, which is **already
  wrong** (it is at `:1066`). `src/verbs.rs`'s `leave` reason cites `main.rs:1066-1073`, correct
  today and stale the moment `cmd_leave` grows. **Re-anchor both to symbols.**
- `doctor_tests::archived_live_lease_warns_after_a_plain_drover_leave` **will break** — its whole
  premise is that `leave` leaves a live lease. Invert it (assert zero violations after `leave`)
  and rewrite the C9 rationale, which becomes false. Keep the check itself: `respawn`'s
  archive-then-spawn window still produces the state transiently.
- `archived_live_lease_ignores_an_expired_lease` will stay green **for a different reason** than
  it was written for — a "green for the wrong reason" hazard. Note it.

---

## Task 1 — `leave` must not orphan the task it archives

*Spec §3.1, second half. This is the one fix pulled forward from P8; `drover down` (Task 3)
would otherwise create this strand once per agent.*

**Anchors:** `store.rs:unregister_agent`, `main.rs:cmd_leave`, the lease-expiry loop in
`herd.rs` around `store.expired_leases()`, `herd.rs:reclaim_or_park`, `store.rs:return_to_pool`,
`store.rs:requeue_task`.

⚠ `reclaim_or_park` is **not** a "routed-vs-pinned helper" — it handles **routed only**, and the
assignee CAS lives in `return_to_pool`'s SQL, not in it. The routed/pinned branch is in its
caller, `Herder::tick`. An earlier draft of this plan described it wrongly; do not re-derive that.

**RED.** In `src/store.rs`'s test module, a test proving today's orphan: register an agent,
create + claim a task, call the **new** `retire_agent`, then assert the task is back to `queued`
with its lease cleared. It must fail now (the fn does not exist / the task is still `claimed`).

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

### ⚠⚠ The transaction shape — measured; the first draft of this plan was self-contradictory

The first draft told you to reclaim "in the same transaction" **and** to "call the shared
store-level fn". **Those two instructions are mutually exclusive against this codebase's
transaction primitive**, and following them literally produces a runtime failure that breaks
`drover leave` entirely:

- `unregister_agent` opens **no** transaction today (two autocommit statements).
- `Store::return_to_pool` and `Store::requeue_task` each open their **own** `ImmediateTx`.
- **Nested `BEGIN IMMEDIATE` is a hard SQLite error** — proved:
  `sqlite3 :memory: "BEGIN IMMEDIATE; BEGIN IMMEDIATE; SELECT 1;"` →
  *"cannot start a transaction within a transaction"*.

So wrapping the archival in `ImmediateTx::begin` and then calling `return_to_pool` gives you
*"cannot start a transaction within a transaction"* on every `leave` over a claimed task, and the
archival rolls back with it.

**The required shape:**

1. Extract the **transaction-less bodies** of `return_to_pool` and `requeue_task` into two
   private `Store` fns that assume a caller-held transaction.
2. The two existing **public** methods keep their `ImmediateTx` wrapper and delegate to them, so
   every current caller is byte-identical in behaviour. `two_supervisor_lease_expiry_reclaims_exactly_once`
   depends on `return_to_pool` keeping its own-transaction wrapper — do not remove it.
3. The new `retire_agent` opens **one** `ImmediateTx` and calls the tx-free inner fns.

`ImmediateTx` is a **private** struct, so a `pub fn` taking one is E0446 — the inner fns must be
private and live in `store.rs`. That is a constraint, not a preference.

⚠ `ImmediateTx::drop` **rolls back**, and `ensure_updated` **bails** on a lost CAS (it is not a
silent no-op). Decide deliberately whether a lost CAS on one task aborts the whole retirement or
is tolerated, and write the reason in the doc comment.

⚠ **Do not consult `max_dispatch_attempts` on this path** — it lives on `Herder::policy` and
`Store` has no access to it. Departure must not bump `dispatch_attempts` at all (see below), so
the threshold is simply not part of this path.

Semantics must **match the lease-expiry path exactly**: routed (has `target_role`) returns to
the pool; pinned keeps its assignee. Add a test for each.

**Scope: `claimed` tasks ONLY — deliberately not every "open" task.** A `queued` task pinned to
the departing agent is also orphaned, and it is tempting to pool it too. Do not. Pooled dispatch
requires `target_role IS NOT NULL` (see `dispatchable_tasks`), so clearing `assigned_to` on a
pinned task with no `target_role` would make it **undispatchable** — trading a visible orphan for
an invisible one. The existing doctor orphan advisory (*"archived agent X still holds: …"*)
already reports that state, and it is recoverable with `drover task requeue --to <agent>`.
Reclaiming a `claimed` task is unambiguous because it has a live lease and a defined
routed-vs-pinned rule; reclaiming a queued one does not. Say so in the fn's doc comment.

**Also:** `cmd_leave`'s output currently says *"Unread work was preserved."* — true of messages,
false of the claimed task. It must now name what was requeued. **There are TWO such strings:** the
`println!` **and** the clap doc comment `/// Archive an agent (its unread work is preserved)`.
Changing only the first leaves `drover leave --help` lying.

### ⚠⚠ `src/doctor.rs` — Task 1 must not turn a shipped check into dead code

Neither the spec nor the first draft of this plan mentioned `doctor.rs`. They must, because Task 1
directly invalidates a shipped `doctor --herd` check and its currently-green test.

- `doctor_tests::archived_live_lease_warns_after_a_plain_drover_leave` **will go red**: its entire
  premise is that `leave` leaves a live lease. **Invert it** — it becomes the bite-test proving
  `leave` now clears the lease.
- `check_archived_live_lease`'s doc comment (*"produced by the first-class `drover leave` verb …
  Self-heals at lease expiry"*) becomes **false** and must be rewritten.
- **The real question, and you must answer it explicitly:** after Task 1, can this check still
  fire at all? If it cannot, it is *dead code masquerading as an invariant* — the exact
  anti-pattern P5 pinned when it demoted two checks to WARN.

  **The answer, decided here:** it stays, because its reachability **narrows** rather than
  vanishing. `Herder::respawn` archives via `unregister_agent`, which Task 1 leaves untouched, so
  the archive-then-spawn window still produces an archived agent holding a live lease. **Prove
  that** with a new test that reaches the state through `respawn` rather than `leave`. If you
  cannot write that test, the check IS dead and must be retired instead — report which.
- ⚠ `archived_live_lease_ignores_an_expired_lease` will stay green **for a different reason than
  it was written for** (its backdate now runs against an already-reclaimed task), so it silently
  stops covering the expired-lease branch. Note it, or re-point it.

### ⚠ Prove the untouched callers really are untouched

`unregister_agent` has **two** production callers besides `cmd_leave`: `Herder::respawn` and `up`'s
stale-registration clear. (This section said **three**, counting the GUI's `leave` action; measured
during Task 1, the GUI has no such call — it shells `drover leave` and is therefore a
`retire_agent` caller, so its RECALL button reclaims now too.) `retire_agent` exists precisely so
the two real ones do not change. **Pin that with a regression test:** N respawns of an agent holding one
routed task leave `dispatch_attempts` **unchanged** and the task still assigned. Without it, a
later refactor that "simplifies" the two functions back together silently reintroduces the
poison-park walk — five restarts of a flaky agent parking its task forever.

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

**⚠ The two arms are NOT one branch — the first draft mis-described the structure.** In `up`,
the tmux `kill_session()` runs **before** `choose_host`, and the herdr per-pane `close()` runs
**after**, inside the `else` of `if host.name() == "tmux"`. They are two non-adjacent `if
opts.fresh` blocks. So a helper taking an already-resolved `&dyn PaneHost` **cannot** reproduce
`up`'s tmux ordering, and `kill_session`/`session_exists` are inherent to `TmuxHost` and not on
the trait at all.

**Required shape:** the helper takes the **session name** and an `Option<&dyn PaneHost>` (absent =
herdr unreachable = nothing to close) and resolves what it needs internally — the tmux arm builds
its own `TmuxHost`. It must never call `choose_host` itself. Drop any separate `host_name`
parameter: `host.name()` already carries it. Report the exact signature you land on.

### ⚠⚠ ORDERING — get this wrong and `up --fresh --host tmux` breaks

The tmux kill currently runs on the **string** `host_pref`, *before* `choose_host`. After
extraction the call site must sit **after `choose_host(...)` and BEFORE the
`host.name() == "tmux"` / `session_exists()` bail**. Put it after that bail and
`drover up --fresh --host tmux` starts failing with *"tmux session '…' already exists"* on
exactly the runs `--fresh` exists to serve.

**Keep the `tmux.session_exists()` precondition on the kill.** It is not decoration: `kill_session`
uses `run_ok`, which bails on a non-zero exit, so killing a session that is not there is a hard
error. Task 3 calls this same helper on a herd with nothing running — dropping the precondition
would make `drover down` on a tmux host **error instead of exiting 0**, breaking its idempotency
requirement directly.

⚠ **No cargo test covers `up --fresh` at all** (nothing constructs `UpOptions` or calls
`herd::up`). `sim/simup.sh` does exercise `up --host tmux --fresh`, but **`gate.sh` never runs the
sim**, so a regression here passes the green gate. Run `sim/simup.sh` yourself at the end of this
task and paste its verdict line.

**Test.** Use the **new recording fake** from the testability contract above — **not** the
existing fakes, which hardcode `is_alive → true` and no-op `close` and therefore cannot express
these assertions. Assert: every live agent pane is closed; the dash pane is closed and
`META_DASH_PANE` cleared; a pane reporting not-alive is skipped; an archived agent's live pane
**is** closed (`list_agents(true)` is load-bearing).

**Existing tests for `up --fresh`:** the only two touching `opts.fresh`
(`fresh_restart_prefers_meta_team_over_config_team`,
`fresh_restart_without_meta_team_uses_config_default`) pin roster selection, not teardown — so
they neither help nor break. Say so explicitly rather than implying coverage exists.

⚠ `choose_host(prefer, session, boot)` **boots the herdr server when `boot` is true.** Neither the
helper nor `down` may take that path — use `herd::observer_host(workspace)`.

**Also in this task: persist the pane host.** Nothing records which host `up` used (spec §3.1),
so `down` would resolve from config and could target the wrong one — note `herd::observer_host`
reads `config.host` and therefore **ignores `up --host`** entirely. `up` writes the resolved host
name to a new meta key; `down` reads it, falling back to config when absent.

### ⚠⚠ ALSO IN THIS TASK — `down` cannot otherwise reach the panes it exists to close

Verified in `herd::up`: `store.set_agent_pane(&agent.id, &pane)` sits **inside `if joined`**. An
agent that spawned but never joined has **no `pane_id` in the database at all** (it has no agent
row either — it never registered). The `else` branch only logs a `join_pending` event with the
pane id buried in a detail string.

**So `down`'s pane set — agent `pane_id`s plus `META_DASH_PANE` — provably misses exactly the
herd P7 exists to stop:** the one where agents spawned, never joined, and are sitting in panes
burning nothing but confusing the operator. The off switch would report success having closed the
dashboard and nothing else.

**Fix here:** `up` records **every pane it spawns**, at spawn time, into a meta-held list —
before the join wait, not after it. `down` closes the union of that list, the agents' recorded
`pane_id`s, and the dash pane, de-duplicated. `up` clears the list when it starts a fresh herd.

This is small, but it is the difference between an off switch that works and one that works only
when nothing went wrong. Task 5's preflight prevents the commonest cause of a never-joining agent;
it does not prevent a runtime that crashes on startup.

**Also:** after closing, re-check `is_alive` and **report any pane that survived** rather than
claiming success. `down` must not tell the operator the herd is stopped when it is not.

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
- **Idempotent, exit 0** when nothing is live. `observer_host` returns `None` when the herdr
  server is not running; `down` must treat that as *nothing to stop* and exit 0 with a plain
  message, not an error.
- **Resolve the host from the meta key Task 2 adds**, falling back to config when absent.
- ⚠ **`store.list_agents(true)` includes ALREADY-ARCHIVED agents, and `unregister_agent` hard-errors
  on an already-archived id.** A `down` loop must tolerate that (close the pane, skip the archival)
  or it fails partway through on any herd that has seen a `leave`. It also includes the supervisor
  row — decide whether that is in scope and say so.
- Report what it closed and what it requeued.

⚠ **THREE pinned counts break, not one** (`main.rs` 78→79; `verbs.rs` `ALL_VERBS.len()` 78→79 and
`op` 48→49), and they fail **one at a time across two test binaries**. Expect three separate red
runs before green; do not assume the first fix is sufficient.

**Tests.** Herd-level test with the fake host: two agents with live panes + a dash pane → `down`
closes all, archives both, and requeues a claimed task. Plus: `down` on a herd with nothing
alive exits 0. Plus a CLI test asserting the verb exists and its no-op message.

---

## Task 4 — Re-anchor the 33 line citations, and make the citation test real

*Not scope creep: Task 3 inserts a variant into the `Command` enum, which shifts every
subsequent line in `main.rs` and therefore **silently invalidates all 33 hardcoded
`main.rs:NNN` citations in `verbs.rs`**. Shipping that knowingly would be the fourth recurrence
of a lesson this repo has already paid for three times.*

**The current test is decorative.** `verbs::tests::operator_reasons_are_substantive_cited_and_distinct`
asserts only that the reason contains `".rs:"` or `".md:"` and that reasons are globally unique.
**It never opens the file.** A fabricated citation passes — measured: a probe reason citing
`main.rs:cmd_down`, a function that did not exist, passed clean.

**RED.** Strengthen the test first: for every operator reason, parse each `<file>:<anchor>`
citation and assert the anchor **resolves in that file** — a symbol must appear in the file's
text, and a numeric citation must be rejected outright. Run it: it should fail on the ~33
numeric citations plus the two in the `EXTRA_INVOCABLE_FORMS` doc comment. Paste the count.

**GREEN.** Convert every citation to the symbol form. **This form is already precedented in the
tree** — the shipped `up` entry reads ``(`herd.rs:up (TmuxHost::attach)`)`` — so this is
normalising onto an existing convention, not inventing one.

Also fix the two already-wrong citations found in grounding: `src/doctor.rs`'s C9 comment cites
`main.rs:1046-1052` for `cmd_leave` (already off by 20 lines before this slice touched anything),
and `verbs.rs`'s `leave` reason cites `main.rs:1066-1073`.

### ⚠ Scope widened after Task 1 — `verbs.rs` is NOT the only file that cites `main.rs:NNN`

Task 1 grew `cmd_leave` by 14 lines, which staled **every** `main.rs:NNN` citation above it — and
the strengthened test above walks only `verbs.rs`'s operator reasons, so it **cannot** catch the
rest. Measured after Task 1, outside `verbs.rs`:

- `src/doctor.rs` — one, in `check_archived_live_lease`'s comment, citing `main.rs:3004` for the
  orphan advisory. **Already wrong before this slice**: `:3004` is `brief_drift`, not the advisory.
- `src/herd.rs` — four, in `BRIEF_NO_GOAL_LINE`'s doc comment and its test: `main.rs:1792` (×2),
  `main.rs:2890-2947`, `main.rs:1776`, plus `src/tui/mod.rs:466`.
- `src/store.rs` — two, inside `requeue_task_in_tx` and `return_to_pool`, citing `store.rs:NNNN`
  for `fail_task` and `requeue_task`. Both stale.
- `src/main.rs` — one, in `the_two_extra_invocable_forms_are_still_needed`, citing the bare-`goal`
  argv rewrite. Correct today; Task 3's enum insertion would have staled it.

**These eight were re-anchored to symbols during the Task 1 fix pass** (they are comments; the
change is inert) so they cannot rot further before Task 4 runs. `grep -rn 'main\.rs:[0-9]' src/` is
now **clean outside `verbs.rs`** — verify that still holds. **Task 4 owns the remaining 33 in `verbs.rs`** and must
re-verify the seven above rather than assuming — Task 3 shifts `main.rs` again.

⚠ **Not fixed, and deliberately out of scope:** a much larger pre-existing population of
`store.rs:NNNN` / `herd.rs:NNNN` self-citations (a dozen-plus across `doctor.rs`, `herd.rs`,
`store.rs`). None was staled by P7 — they rotted in earlier slices — and re-anchoring them is a
big unrelated diff. Filed, not built. If P7 wants the invariant to be total, the honest form is a
separate cleanup slice plus a lint over the tree, not smuggling it into Task 4.

⚠ **That filed sweep must not be scoped to `src/`.** Task 4's verification step reads
`grep -rn 'main\.rs:[0-9]' src/`, which reports clean while two live numeric citations into
`main.rs` rot outside it: one in `tests/cli.rs`'s `task_block_and_unblock_edit_prereqs` comment
(citing `check_session`, and a `store.rs` line pair beside it) and two in `sim/live.sh`'s
seeding preamble (the live-joined-creator requirement). All three were **already stale at
v0.17.0** — re-derived against `b082fd2`, where the cited `main.rs` lines held a bare closing
brace and `let mut orphaned = false;` respectively — so P7 did not cause them and Task 4 does
not own them. The cleanup slice must sweep `tests/`, `sim/` and `docs/` as well as `src/`.

**Reject numeric citations by construction.** After this task, a line-number citation fails the
build. That is the point: it converts a lesson the repo keeps re-learning into an invariant, in
exactly the spirit of P6's doctrine test.

⚠ Scope discipline: this task changes **reason strings and one test**. It must not change any
`Audience` classification, or `agent_facing_membership_matches_the_spec` will fire.

---

## Task 5 — `up` preflight

*Spec §3.2.*

**Anchors:** the top of `herd.rs`'s `up` (staged progress, team load, host choice) — the
preflight goes **before the first `spawn_agent`**. `sim/live.sh` already implements the two
`drover`-on-PATH checks; read it and lift its logic and its wording. `teams.rs` / `loadout.rs`
yield each agent's runtime command.

⚠ The binary-presence helper is **`setup::is_installed`**, not anything in `host.rs` —
`host.rs`'s only such symbol is herdr-specific and takes no argument. `is_installed` is
PATH-scan-only. `drover --version` prints `drover 0.17.0`; parse field 2, and handle the spawn
itself failing (ENOENT) rather than assuming output.

**RED.** `up` is not unit-testable (testability contract). Extract the preflight into a pure
function taking an **injectable binary lookup** and test that exhaustively.

⚠ **The signature must see per-agent runtime overrides, not just `team.runtime`.** A team can
carry a per-agent `runtime` (that is exactly how the sim supplies its fake agents) and a per-role
loadout can override it too. A `preflight(team, config, lookup)` that reads only `team.runtime`
under-implements the spec and would miss both the sim's `env` runtime and any per-class override.
Take the **already-resolved list of (agent, runtime command)** pairs — resolve it the same way
`up` does — and let the preflight work from that.

⚠ **Do not call `Loadout::arm` to resolve them**: it has side effects (`write_mcp_config` writes
into `.drover/mcp/`) and emits warnings `up` prints. Read `base.command`; `arm` provably never
mutates it. And replicate `up`'s tolerance — it does
`loadout::load(…).unwrap_or_else(|_| Loadout::new(&agent.role))`, so a corrupt loadout degrades to
defaults rather than refusing to launch.

**GREEN.** Before spawning anything, verify and report:
1. `drover` resolves on PATH **and** its `--version` matches the running binary.
2. Every distinct runtime CLI the loaded team needs is installed.
3. A pane host is available.

Failure is a hard `bail!` naming the precise fix (`cargo install --path .`, install the runtime,
install herdr). Proceeding past a failed precondition costs 210 s per agent (`wait_ready` 90 s +
the join deadline 120 s) and cannot succeed.

### ⚠⚠ AMENDED TWICE — check (1) is CONDITIONAL, and `--skip-preflight` is not the mechanism

Read spec §3.2's second amendment. Summary of the final design:

**Check (1) — `drover` on PATH + version match — applies only when at least one agent's resolved
runtime command is in `loadout::KNOWN_RUNTIMES`** (`claude, codex, gemini, opencode, grok, agy,
droid, pi, omp, devin`). The requirement exists *because* those agents are driven by the injected
`/drover <role> <id>` slash command, which shells bare `drover`. An agent on a scripted runtime
reaches drover another way and does not need it.

Why the earlier `--skip-preflight`-only answer was wrong:
- It would have broken `sim/live.sh`'s fake tier too, not just `simup.sh`.
- **It would fail on every developer machine during this very slice**: Task 11 bumps the crate to
  `0.18.0` while any installed `drover` is still `0.17.0`, so the version-match check fails for
  anyone running `./target/debug/drover up`.

A precondition the project's own harness must opt out of is aimed at the wrong condition. The
conditional form exempts the sim **by construction** — its runtime command is `env`, not a known
runtime — with no flag, no harness edit, and no weakening for real users.

`--skip-preflight` still ships as a documented last resort, but **nothing in-tree should need it**;
if you find yourself adding it to a sim script, the condition is wrong.

### The measured facts behind that decision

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

Precondition (2) is unaffected: the sim's `runtime.command` is `env`, which is always present —
and `env` not being in `KNOWN_RUNTIMES` is exactly what exempts the sim from precondition (1).

**Both sim tiers must still pass at the end of this task.** Run `sim/simup.sh` and report its
verdict line verbatim.

---

## Task 6 — `up` reports what actually happened

*Spec §3.3.*

**Anchor:** the closing banner in `herd.rs`'s `up` — currently `team.agents.len()`, the number
**requested**, printed unconditionally after the per-agent `join_pending` warnings, followed by
`Ok(())`.

**RED.** ⚠ `up` is untestable in-process (testability contract, rule 1). **Extract the decision**
— given the roster and the set of agents observed to have joined, produce the banner text and the
exit disposition — into a pure function, and write the RED against **that**: zero joined ⇒ not
"live", and a non-zero disposition. `up` then calls it.

**GREEN.** Count agents that actually joined. Banner reports joined-vs-requested. Exit non-zero
**iff zero agents joined**; a partial herd stays exit 0 with an explicit `N of M` line.

The asymmetry is deliberate (spec §3.3): late joiners are a real supported state — `herd.rs`
logs `join_pending` for exactly that — while a zero-join herd is never anything but a failure.
**Do not** make a partial herd non-zero; it would break scripted callers.

---

## Task 7 — `doctor` runs without a workspace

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

## Task 8 — `clean` stops lying

*Spec §3.5.*

**Anchor:** `main.rs:cmd_clean`, which never constructs a pane host and so leaves every agent
pane alive against a deleted database.

**RED.** A test that `clean` refuses when a live pane exists.

**GREEN.** Detect live panes and refuse, pointing at `drover down`. Read spec §3.5's amendment —
both halves of the first draft were wrong:

- **Do NOT overload `--force`** (it means "also delete unmerged `drover/*` branches"). Overloading
  it makes the only escape from the refusal a command that also destroys the agents' branches.
  Give the refusal its **own** opt-out flag.
- **The probe must degrade, never hard-fail.** `cmd_clean` opens the store only under
  `#[cfg(feature = "telemetry")]` today; an unconditional `open_store` would make `clean` fail on
  exactly the corrupt-database case it exists to rescue. Store unopenable or no host reachable ⇒
  nothing live to protect ⇒ **proceed**.
- Predicate on `pane_id.is_some() && host.is_alive(pane)`, so `clean_wipes_state` (whose agent has
  `pane_id = NULL`, because `cmd_join` passes `None`) stays green **for the right reason**.

---

## Task 9 — Docs

*Spec §3.7.* No code.

- `QUICKSTART.md` §10 troubleshooting: add a **stop the herd** row (`drover down`), and correct
  the "start over completely" row so it no longer implies `clean` stops anything.
- `README.md`: `down` in the cheat sheet.
- `docs/`: a short lifecycle note covering `up` → `down` → `up` (resumes) → `clean` (wipes).

---

## Task 10 — `LICENSE` and CI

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

## Task 11 — CHANGELOG and the gated version bump

*Last task. Two lessons are pinned here.*

1. **Bump by CONTENT, never by line number.** P5's spec named `tests/cli.rs:2761/:2772` for the
   version literals; by bump time they had moved to 2882/2893 and the `sed` was a silent no-op.

   **⚠⚠ A BLIND `sed s/0.17.0/0.18.0/g` WILL CORRUPT THE TREE. Measured now, so nobody
   discovers it later.** `0.17.0` appears in three distinct roles and only the first must change:

   **(a) DECLARATIONS — bump these seven:**
   - `Cargo.toml` `version`
   - `tests/cli.rs` — **two** pinned literals inside the version test (find it by name; its doc
     comment naming the slice also needs updating)
   - `gui/ui/package.json` `version`
   - `gui/ui/package-lock.json` — the **top two** `version` fields only (root + `""` package)
   - `gui/src-tauri/Cargo.toml` `version`
   - `gui/src-tauri/tauri.conf.json` `version`

   **(b) A COINCIDENTAL THIRD-PARTY VERSION — must NOT change:**
   `gui/ui/package-lock.json` also pins **`react-refresh` at `0.17.0`**, with a matching
   `resolved` URL (`react-refresh-0.17.0.tgz`) and an `^0.17.0` range. Rewriting those breaks
   `npm ci` against the registry. **This is the trap.**

   **(c) HISTORICAL REFERENCES — must NOT change**, they are statements about the past:
   `README.md` (*"Since v0.17.0 the inventory in `src/verbs.rs` is…"*), `docs/doctrine.md`
   (two), `sim/live.sh` (the SUPERSEDED-by-P6 report line), and all of `CHANGELOG.md`.

   **Lockfiles** (`Cargo.lock`, `gui/src-tauri/Cargo.lock`) regenerate during the gate — do not
   hand-edit them.

   Verification step: after bumping, re-grep for `0.17.0` and confirm every remaining hit is in
   category (b) or (c), **naming each one**. "Zero hits" is the wrong target here.
2. **Gate the bump commit BEFORE merging.** P4c merged an un-gated bump and the version-pin test
   failed on merged master. Run the FULL `./gate.sh` on the bump commit. Lockfiles regenerate
   during the gate — that is exactly why it must be gated before it is committed as final.

CHANGELOG entry for `0.18.0` in the established voice: lead with what the operator can now do.
**Use the CORRECTED numbers** (an earlier draft of this plan ordered wrong ones into the shipped
changelog): **37** named subcommands and no off switch; `wait_ready` 90 s + join deadline 120 s as
the worst case, of which the common no-`drover`-on-PATH failure costs the **120 s** join deadline
per agent (~8 min for the default four-agent team) because the runtime CLI itself starts fine.
State plainly that the banner used to print the **requested** agent count, not the joined one, and
that `drover down` previously joined your herd as an agent called "down".

**Two Task 1 consequences that MUST appear in the entry** (both surfaced by adversarial
verification; neither was in the spec or this plan when Task 1 was briefed):

- **The GUI Deck's RECALL button now requeues the recalled agent's claimed task.** It shells
  `drover leave`, so it inherited `retire_agent`. Correct, but it is a behaviour change to a
  shipped, `irreversible: true` control.
- **A new chronicle/OTLP event kind, `task_reclaim`** (INFO, `RELEASED`), emitted once per routed
  task released by a departure. Deliberately *not* `dispatch_reclaim`, which is WARN and whose
  `detail` is a numeric attempts count — reusing it would have exported a warning per agent on
  every ordinary `drover down`.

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
