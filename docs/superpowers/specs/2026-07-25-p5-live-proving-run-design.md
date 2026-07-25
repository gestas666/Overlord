# P5 — Live Proving Run (`sim/live.sh`) + `doctor --herd` Herd Invariants — Design

- **Slice:** P5 (follows P4f post-hoc dependency editing, v0.15.0)
- **Target version:** v0.16.0
- **Date:** 2026-07-25
- **Status:** **APPROVED 2026-07-25** — Albert signed off on all three open items, each as recommended:
  **C8/C9 stand** (② and ③ demote to `WARN`; the FAIL tier is ①④⑤), **D13 approved as scoped**
  (narrow `.drover/`-subtree resolution only), **D14 approved** (an explicit `--to` is a pin). C10's
  reason-correction carries no behaviour change and is adopted with them. Ready for planning.
- **Grounding:** an 8-agent pre-flight survey of `cmd_doctor`/`setup.rs`, the store schema + readiness
  predicates, the whole `sim/` harness (including a live `./sim/simup.sh` run on `2641a4d`), the
  `drover up` pane-spawn path probed against real `herdr 0.7.3`, `teams.rs`/`loadout.rs`/`gitspace.rs`,
  the operator CLI surface, and `gate.sh`/the test suites — followed by a 4-lens adversarial review of
  this spec (40 findings, 26 surviving refutation). Between them they **falsified eight premises the
  brainstorm had locked in and found three blockers** (§2).

---

## 1. Problem

drover's README opens with **"Herd a team of AI CLI agents at full gallop"** and has never shown it.
The dashboard at `README.md:13-31` is a hand-drawn ASCII mock, not a capture. There is no demo asset.

The honest framing matters, because the obvious version of this claim is false. **`sim/simup.sh`
already proves the plumbing** — it runs the real binary against a real pane host with scripted agents
(`sim/fake_agent.py`) and asserts the mission completes, both writing agents' commits integrate onto
`main`, and no agent wrote outside its worktree. It passes today on `2641a4d` (verified during
grounding, ~13 s wall clock). The D9 two-process lock was separately verified in P4a-cleanup.

What has **never been witnessed** is narrower, and it is about **model behaviour and the pane host**,
not plumbing:

- **(a) `drover up` proper.** `simup.sh:73` passes `--host tmux` — the *legacy escape hatch*
  (`host.rs:455-457`). The default host is **herdr** (`config.rs:38`, `host.rs:462-480`), and
  `HerdrHost` has never been exercised by any test.
- **(b) The injection → slash-command → join causal chain.** `drover up` types
  `/drover <role> <id>` into the live pane (`herd.rs:1837`) and the model is supposed to read it,
  expand the doctrine, run `drover join`, and enter `receive --wait`. **`fake_agent.py:119` joins
  itself from argv at process start and never reads stdin** — the injected text lands on a Python
  process and is discarded. So `host.inject` is exercised; *a language model reading injected text and
  executing a slash command has never once happened in this repository.*
- **(c) A real model honoring its role brief** — the briefs at `src/roles/*.md` are text printed to a
  one-shot CLI's stdout (`main.rs:778`). Nothing verifies they were read.
- **(d) UC-1 pooled self-saturation and (e) UC-2 the gated pane pause.** `fake_agent.py`'s task filter
  (`:93-95`) matches only `status == "queued" AND assigned_to == AGENT_ID`, so **the sim's protocol
  surface is frozen at P1** — no pooled tasks, no dependencies, no gates, no dispatch modes.

Nothing in `gate.sh` (10 steps, ~18 s warm) touches any of this, and nothing should.

## 2. ⚠ Corrections — premises that did NOT survive grounding + review

This section exists because of the P4f lesson: *the spec can mis-specify against the engine, and no
per-task verification catches it because each task is correct against its brief.* **C8–C10 correct the
brainstorm's own locked text; Albert signed off on all three on 2026-07-25 (✅ rows below).**

| # | Premise | Reality |
|---|---|---|
| **C1** | The never-witnessed inject is `herd.rs:1423`, re-inject 30 s, "hard fail at 90 s". | **Wrong function.** `:1423` is `Herder::respawn`. The **`up`** path is `herd.rs:1837`, with `wait_ready(…, 90_000)` at `:1836`, a **120 s** join deadline (`:1842`) and a **45 s** re-inject (`:1850`). And the respawn 90 s is *not* a hard fail — it logs `restart_join_pending` and returns `Ok(true)` (`herd.rs:1449-1458`). Cite **1837 for launch**, 1423 for respawn. |
| **C2** | `drover setup` is a hard precondition; a stale template means "v0.14.0 doctrine with no knowledge of `task block`". | **Doubly false.** `drover up` self-heals templates every launch (`herd.rs:1632` → `setup.rs:179-203`). And the 0.14.0 vs 0.15.0 templates are **byte-identical except the `drover-version:` line** (proven by diff) — the stamp is `CARGO_PKG_VERSION`, not a content hash. **The real finding is better and is a doctrine gap, not a staleness gap: `task block`/`unblock` appears in ZERO model-facing text** — not `JOIN_BODY` (`setup.rs:38-86`), not any `src/roles/*.md`. A live orchestrator cannot use v0.15.0's flagship feature. P5 **reports** this; it does not fix it (§7). |
| **C3** | Invariant ② = "no agent holding two **open** tasks". | "Open" would have to be **`queued`\|`claimed`** — `review` excluded, per `dispatch_ready` (`store.rs:1465-1475`), `idle_agents` (`:957-973`) and a shipped assertion (`store.rs:4021-4028`). Superseded by **C8**: ② is not an invariant at all. |
| **C4** | Invariant ③ "generalises the check already at `main.rs:3004`". | It is **strictly narrower**, not a generalisation: a `queued`/`review` task on an archived agent has `lease_expires_at IS NULL`. See also **C9**. |
| **C5** | Invariant ⑤ can "reuse the existing visited-set walk". | **No whole-graph cycle detector exists.** `dep_cycle_path` (`store.rs:1601-1637`) answers a hypothetical about *one candidate edge*; `transitive_dependents_including` (`:2230`) merely *terminates*. ⑤ is new code over `all_task_deps()` (`:1755-1773`). Pattern reuse only. |
| **C6** | A `--gate`d task is withheld. | **Only in `gated` mode.** `dispatch_disposition` (`herd.rs:555-571`): *"a `required` gate is withheld only in `gated` (auto treats the `--gate` flag as advisory)"*. In the default `auto` mode the gated task **dispatches immediately** and UC-2 evaporates. The run must `drover dispatch mode gated` **before** `up` (§4d). |
| **C7** | `doctor` "always returns `Ok(())`" / never exits non-zero. | True of *findings*, false of the function (it exits 1 outside a workspace, `main.rs:2968`). And **the codebase has no non-zero-exit machinery for a logical check** — the sole `process::exit` (`main.rs:481`) exits **0**; every logical failure is an `anyhow` `bail!` out of `fn main() -> Result<()>` (`main.rs:468`). Non-zero exit is **new behaviour** (§4b). |
| **C8** ✅ | *"② no agent holding two open tasks (P4b-2 WIP=1, 'never two-deep')"* — locked as a FAIL-tier invariant. | **WIP=1 is an auto-dispatch eligibility policy, not a store invariant.** It is guarded **only** on the acquisition path (`dispatch_ready`'s CAS `store.rs:1465-1475`, `idle_agents` `:957-973`, both documented as auto-assignment eligibility). `create_task_with_deps` (`:1380-1448`), `claim_task` (`:1878-1920`) and `requeue_task` (`:2106-2136`) never inspect the assignee's load; `orchestrator.md:22` **instructs** the orchestrator to pin (`task create <you> <agent>`); and a shipped test creates three simultaneously-queued tasks all pinned to `w1`. Asserting ② would exit non-zero on a **doctrine-sanctioned herd** — the exact failure mode of the invariant the brainstorm rightly rejected. **② is demoted to `WARN`** (§4a). Scoping it to `target_role IS NOT NULL` does *not* rescue it: `drover task requeue <routed-id> --to <agent>` defeats that too. |
| **C9** ✅ | *"③ no live lease on an archived agent"* — locked as a FAIL-tier invariant. | **Reachable through supported verbs.** `drover leave` (`main.rs:1046-1052` → `unregister_agent` `store.rs:798-803`) flips status to `archived` **without requeuing the agent's `claimed` task**, leaving a live 15-minute lease (`store.rs:24`) that no reclaim path sees until expiry; `Herder::respawn` (`herd.rs:1411`) and `up`'s stale-registration clear (`herd.rs:1772-1776`) reach the same state unattended. That is untidy-and-self-healing, which the spec's own taxonomy assigns to WARN. **③ is demoted to `WARN`**; `unregister_agent` not requeuing is filed as a follow-up (§7). |
| **C10** ✅ | *"⚠ ONE INVARIANT WAS DELIBERATELY REJECTED — do not restore it: 'no `done` task with unsatisfied prerequisites' … a prereq sitting in `review` can be failed and requeued to `queued` **after** its dependent completed."* | **The rejection stands; its stated reason is false.** That sequence is unreachable: a dependent reaches `done` only via `pass_task` ← `review` ← `finish_task` ← `claim_task`, and `claim_task` proves every prereq `done` twice — under the write lock (`store.rs:1897-1903`) and again in the guarded UPDATE (`:1907-1918`) — while `done` is terminal for the prereq (`requeue_task` `:2117-2119`, `cancel_task` `:2255`, `fail_task` requires `review` `:2043`) and `add_task_dep` refuses a non-`queued` dependent (`:1666-1671`). So it **is** a true invariant — just **fsck-class, not a live regression guard**, and its live content is already covered by ①. It stays out for the *correct* reason (§4a), and the false reason must not reach `docs/doctor.md`. |

**Net effect of C8–C10: the FAIL tier is ①, ④, ⑤ — not five.** ② and ③ ship as `WARN`s beside the
existing archived-orphan `WARN`. This is the honest reading of D2 ("assert only what is true no matter
what any model does") applied to D7, and it is the single most important thing for Albert to approve.

**Three blockers** (each would have killed the live run):

- **B1 — 🔴 `drover init` in a worktree splits the herd.** `JOIN_BODY` step 1 (`setup.rs:45`) orders
  *every* joining agent to run `drover init`. `cmd_init` uses `std::env::current_dir()`
  unconditionally (`main.rs:671-673`), and a worker's pane cwd **is its worktree**
  (`<ws>/.drover/worktrees/<id>`, `herd.rs:1796-1807`). So a compliant worker creates a **nested
  `.drover/` with its own empty `herd.db`**; `find_workspace` then stops at the nearest one
  (`lib.rs:33-43`); `drover join` registers into the wrong database; the agent is invisible and `up`'s
  120 s poll times out. The root `.gitignore` carries `.drover/`, so the nested workspace never appears
  in `git status`. `fake_agent.py` never runs `init` and pins `cwd=WS` (`:63`), so the sim
  **structurally cannot** hit this. **Both workers would fail.** Fixed in §4h (D13).
- **B2 — 🔴 `drover` is not on `PATH`.** Only the `dash` pane gets an absolute binary
  (`current_exe()`, `herd.rs:1742-1744`). Agent panes run `claude`, and every line of doctrine then
  shells bare `drover …`. On this machine `which drover` finds nothing. Handled as a hard pre-flight
  refusal (§4d beat ①) — not a code change.
- **B3 — 🟠 herdr agent names are a global namespace.** `herdr agent start` bails `agent_name_taken`
  (exit 1, verified live) and drover passes no workspace/tab scoping (`host.rs:156-168`);
  `choose_host` discards the session name on the herdr arm (`host.rs:476`). A stale pane drover has
  forgotten aborts `up` mid-loop. Handled as a pre-flight check via `herdr agent list` (§4d beat ①).

Two mechanical risks that are **observed, not fixed** (D2): `wait_ready` degenerates to a flat
`sleep(1500ms)` under herdr, because herdr execs argv with no wrapping shell so `is_ready` is true at
ms 0 (`host.rs:203-221`, verified live) — a real `claude` TUI is not input-ready 1.5 s after exec, so
**the first inject is likely lost and the 45 s re-inject is the one that lands**; and pane env comes
from the **herdr server's** environment, not from `drover up` (`host.rs:156-168` passes no `--env`).

## 3. Decisions

D1–D12 are as approved in the brainstorm. D13/D14 are **new and need sign-off** — both are engine
changes forced by §2, in a slice that D6 already established may carry one.

| # | Decision | Choice | Amended by grounding/review |
|---|----------|--------|-----------------------------|
| D1 | Deliverable | A repeatable **live tier**: `sim/live.sh` beside `simup.sh`, sharing a new `sim/lib.sh`; `simup.sh` is refactored onto `lib.sh` in the same slice — that is how we know `lib.sh` is right. The demo capture is a **byproduct**. | `lib.sh` also owns pane-scrollback capture (§4c) — `simup.sh`'s trap destroys the only evidence a live run has. |
| D2 | Assertions | **drover's invariants only.** Model competence is **observed and reported, never asserted** — otherwise the tier is flaky and someone adds a retry loop that launders real regressions. | Unchanged, and it is D2 that forces C8/C9 and the §5 rewrite. |
| D3 | Scope | orchestrator + worker-1 + worker-2 + reviewer; pooled tasks with a genuine dependency + **one `--gate`** the script approves mid-run. The script plays the operator. | **C6**: the run must set `dispatch mode gated`. Beat ③ seeds **two** independent ready pooled tasks so UC-1 is fan-out, not one worker (§4d). |
| D4 | Runtime | Homogeneous **claude**, mixed tiers: stronger model for the orchestrator, cheap fast model for workers. Runtime is a per-class variable, so heterogeneous is a config change. | Model is a **per-class loadout** field (`loadout.rs:24-50`), not a team-YAML field — `worker-1`/`worker-2` necessarily share one model. Set via `drover loadout set` (§4f). |
| D5 | Mission | A small **real** coding task in a **hermetic seeded throwaway repo**; the test task `--after` the implementation task. Never drover's own repo. `--dangerously-skip-permissions` inside worktrees. | The flag is already the **default** (`teams.rs:36-38`) — zero config. The mission is published **after** seeding (§4d beat ④), not via `up --goal`. |
| D6 | Where the checks live | **In `drover doctor`, not in bash** — a product feature any operator can run on their own herd, unit-testable and reusable. | New lib module `src/doctor.rs`; `cmd_doctor` is binary-crate-private and untestable (§4a). |
| D7 | Severity & flag | Violations print **`FAIL:`** and **always exit non-zero**; environment `WARN:`s stay advisory; **`--herd`** narrows output to herd-state checks. `live.sh`'s assertion step is `drover doctor --herd`. **No `--strict`.** | **C7**: non-zero exit is new machinery — `bail!` (§4b). **C8/C9**: only ①④⑤ are FAIL; ②③ join the WARN tier. The safety argument still holds — no *pre-existing* check can emit `FAIL`, so no existing script's exit code changes. |
| D8 | Who seeds | **The script seeds the pooled+gated DAG.** Whether the orchestrator *additionally* pools on its own is an **observation**. **Keep the two claims separate.** | `task create` requires a live joined creator (`main.rs:1444`), so the script seeds **as the orchestrator id** after the roster joins — that *is* the operator path. UC-2's withholding is deterministic; UC-1's *latency* is an observation (§5). |
| D9 | Terminator | **Quiescence, not success** — a stalled herd still yields a valid invariant verdict. **No retry loop, ever.** | Quiescence is **event-quiescence excluding supervisor prods** (§4c) OR the hard cap. **Goal completion is an observation, not a terminator** — it is in D2's OBSERVED column, and the fake tier's orchestrator completes the goal *before* the seeded DAG drains, so exiting on it would truncate the run. |
| D10 | On failure | **Preserve the workspace** and print its path; dump goal/agents/task-list/digest/tail into the report. | Scrollback is captured **before** teardown, on every path, from a pinned source (§4c). |
| D11 | Two tiers | **`LIVE_RUNTIME=fake\|claude`** (default `claude`). With `fake`, the **entire** harness runs at zero token cost, deterministically, in seconds. **If the live run fails we then know it is drover or the model, not the harness.** | `fake_agent.py` needs **no changes** — confirmed. But `lib.sh` must bake `SIM_DEADLINE`/`SIM_RECV_TIMEOUT` into the fake runtime's `env` prefix (its 120 s default is 5× shorter than `MAX_S`), and §5's pane-alive assert is live-tier-only (§4c/§5). Fake mode uses the **same herdr host** as live. |
| D12 | Never in `gate.sh` | Opt-in, run by hand, token cost documented at the top of the script and in `sim/README.md`. | Plus an explicit `LIVE_CONFIRM=1` gate (§4d beat ①). |
| **D13** ✅ | **`cmd_init` cwd resolution** (B1) | `drover init` run **inside an existing workspace's `.drover/` subtree** refreshes that workspace instead of creating a nested one. **Narrowly scoped** — a plain sibling subdirectory still gets its own workspace, so subproject herds keep working. | New. Without it both workers break themselves on join and beat ③ is unreachable. |
| **D14** ✅ | **`requeue_task` clears `target_role` on an explicit `--to`** | `drover task requeue <id> --to <agent>` **is a pin**, so the routed marker should not survive it. One column on the existing UPDATE (`store.rs:2124`), on the `new_assignee.is_some()` path only. | New. Without it ④ is reachable through a supported operator verb and cannot honestly be a FAIL. Alternative if rejected: ④ also drops to `WARN`, leaving ① and ⑤ as the only FAIL-tier checks. |

## 4. Genuinely-new work

### 4a. The herd checks — new lib module `src/doctor.rs`

`cmd_doctor` is a private fn in the **binary** crate (`main.rs:2967`), so nothing inside it can be
unit-tested — `main.rs` has exactly one `#[test]`, over a pure helper. The precedent to copy is
`setup::diagnose_templates_for_platforms` (`setup.rs:129-176`): **compute and return the lines, let
`cmd_doctor` do the `println!`.**

```rust
/// Severity decides the exit code, not just the prefix (§4b).
pub enum HerdSeverity { Warn, Fail }

/// One herd-state check. `ok` and each `violations` entry carry the PAYLOAD ONLY —
/// `cmd_doctor` adds the `OK:`/`WARN:`/`FAIL:` prefix. (This differs from the
/// `diagnose_templates_for_platforms` precedent, whose strings are self-prefixed.)
pub struct HerdCheck {
    pub name: &'static str,
    pub severity: HerdSeverity,
    pub ok: String,
    pub violations: Vec<String>,
}

/// Every herd-state check, in a fixed order. `Ok` even when violated —
/// only an I/O failure is an `Err`.
pub fn herd_checks(store: &Store) -> Result<Vec<HerdCheck>>;
```

**The module uses only the existing `pub` `Store` API — no new `Store` methods, no raw SQL.**
`list_tasks(None, None)` (`store.rs:1855`), `list_agents(true)` (`:864`), `task_blockers`
(`:1809-1814`), `all_task_deps` (`:1755-1773`) and `util::now_ms` are sufficient. This is not laziness:
reusing `task_blockers` means each check asserts against **the exact predicate the engine itself uses**
(`unsatisfied_deps`, `:1786-1798`) rather than a second copy of the SQL that could drift. The N+1 reads
are irrelevant for a one-shot diagnostic.

| # | Sev | Check | Violation payload | Why this severity |
|---|-----|-------|-------------------|-------------------|
| ① | **FAIL** | No task in `claimed`/`review` has an unsatisfied prerequisite | `task {id} is {status} but blocked on {prereqs}` | Genuinely impossible: `claim_task` proves readiness twice (`store.rs:1897-1903` and the guarded UPDATE `:1907-1918` — the `2ae806f` CRITICAL fix), `review` is reachable only *through* `claimed` (`finish_task` requires it, `:1935`), and `add_task_dep` refuses a non-`queued` dependent (`:1666-1671`). **The permanent regression guard for the P4f race.** |
| ② | **WARN** | No agent holds two open (`queued`\|`claimed`) tasks | `agent {id} holds {n} open tasks (WIP=1 is a dispatch policy, not a rule): {ids}` | **C8** — WIP=1 binds only `dispatch_ready`/`idle_agents`; pinned `task create`, `claim_task` and `requeue_task --to` are all unguarded, and `orchestrator.md:22` blesses the pinned form. Real herd-health signal, not an invariant. |
| ③ | **WARN** | No live lease on an archived agent | `archived agent {id} holds a live lease on {task} — no reclaim until {rfc3339}` | **C9** — produced by the first-class `drover leave` verb and by `Herder::respawn`'s archive-then-spawn window; self-heals at lease expiry (15 min, `store.rs:24`). Richer than the neighbouring orphan `WARN` (live lease vs merely held), but untidy, not impossible. |
| ④ | **FAIL** *(given D14)* | No routed task is simultaneously assigned **and** blocked | `routed task {id} is assigned to {agent} but blocked on {prereqs} — wedged out of the dispatch frontier` | The exact P4F-I2 wedge (`2ae806f`), invisible on every surface. Scoped `target_role IS NOT NULL` — a **pinned** assigned-and-blocked task is legal and a shipped test asserts it (`store.rs:3285-3293`). `add_task_dep` already re-pools (`:1701-1715`); **D14 closes the one remaining writer**, `requeue_task --to`. |
| ⑤ | **FAIL** | No cycle in `task_deps` | `dependency cycle (each task depends on the next): a → b → c → a` | **Honest caveat: unreachable through the API, so this is an `fsck`-style corruption detector, not a regression guard.** **C5:** new iterative three-colour DFS over `all_task_deps()`, visited-set bounded, each cycle reported once by its canonical rotation (smallest id first) so one cycle is not reported N times. |

⑤'s parenthetical *"(each task depends on the next)"* closes a real ambiguity carried over from P4f:
the cycle message's `→` means **depends on**, while the ObjectiveBoard's drawn arrows mean **must
finish before** — opposite directions, and no text has ever said which.

**Three candidate checks were considered and REJECTED — with the reasons corrected per C10.**
① *"no `done` task with unsatisfied prerequisites"* **is** a true invariant, but it is unreachable
through the API (C10) and its live content is already covered by ①; ⑤ is the one `fsck`-class check
this slice carries, so a second adds cost without coverage. ② *"no dangling
`task_deps.depends_on_id`"* — there are **zero foreign keys** in the schema and `unsatisfied_deps`
uses an INNER JOIN, so a dangling prereq reads as **satisfied** throughout the engine; ① and ④ inherit
that blind spot **on purpose**, because their job is "the engine's own contract holds", and production
never deletes task rows. ③ *"`assigned_to` names a live agent"* — unconstrained by design, and would
fire on legitimately archived agents.

**Tests** (`src/doctor.rs`, own `#[cfg(test)] mod`): illegal states are manufactured with **raw SQL**,
because the guards make them unreachable through the API. `Store.conn` is private (`store.rs:133`) and
`doctor.rs` is a *sibling* module, so tests use the proven second-connection route —
`rusqlite::Connection::open(&path)` on the same WAL file (`herd.rs:2619-2632`) — from a `tmp_db()`-shaped
fixture (`store.rs:2530-2534`). Each check gets a **holds** case and a **violated** case, plus these
**legal-state cases that a naively-written check would fail**: ①/④ a *pinned* assigned-and-blocked
task; ② two open tasks **pinned to one agent** (must WARN, must **not** affect the exit code) and a
`review`+`queued` pair; ④ a routed task requeued with `--to` (must be pinned by D14, so no violation);
⑤ two disjoint cycles reported once each.

### 4b. `doctor --herd` — `src/main.rs`

```rust
/// Diagnostics: templates, hosts, herd state
Doctor {
    /// Only the herd-state checks (invariants + advisories)
    #[arg(long)]
    herd: bool,
},
```

Dispatch becomes `Command::Doctor { herd } => cmd_doctor(herd),` (`main.rs:644` — a braced arm now).
The `#[arg(long)] bool` shape mirrors `Clean` (`main.rs:234-239`).

`cmd_doctor(herd_only: bool)` prints, in order: templates · `RUNTIME CAPABILITIES` · pane host
*(all three skipped when `herd_only`)* → a bare `HERD` section header → the existing archived-orphan
advisory (`main.rs:3004-3029`, unchanged) → each `HerdCheck` as `FAIL: {v}` / `WARN: {v}` per violation
by severity, else `OK: {ok}` → `TELEMETRY` *(skipped when `herd_only`)*.

**Exit code.** Counting **`Fail`-severity violations only** — `Warn` never affects the exit code:

```rust
bail!("{n} herd invariant violation(s) — the herd is in a state drover's own rules say is impossible");
```

This is the house pattern: `anyhow` bubbles out of `fn main() -> Result<()>` (`main.rs:468`), prints
`Error: …` to **stderr**, exits 1. No `process::exit`, no `ExitCode` plumbing. Tests assert with
`.failure()` + `.stderr(contains(…))` — the established idiom (~40 sites in `tests/cli.rs`);
**`.code(1)` is deliberately not introduced**, since D7 requires only "non-zero" and no test in the
repo pins an exact code.

Two compatibility notes: `doctor_prints_runtime_capability_table` (`tests/cli.rs:568-578`) asserts
`.success()` — it still passes, because a freshly-`init`ed workspace has no tasks and no agents. And
`cmd_doctor` opens a **writable, schema-migrating** handle (`main.rs:2969`); `--herd` is read-only in
*intent* but inherits that, so running it on a legacy db migrates it first.

### 4c. `sim/lib.sh` — the shared harness

`simup.sh` has had exactly one commit in its life (`c7fc3c6`, P1) and predates every P4 feature.
`lib.sh` owns everything genuinely shared, so the two scripts cannot drift apart:

| function | what it owns | replaces |
|---|---|---|
| `lib::require_bin NAME HINT` | pre-flight refusals | `simup.sh:14-16` |
| `lib::build_and_pin_binary` | **`cargo build --release`, then assert `drover --version` == `Cargo.toml`** | `simup.sh:12-14`, which only tested `-x` — the on-disk release binary was found to be **v0.10.0**, five minors stale, with no `gate`/`dispatch`/`task block` at all |
| `lib::make_workspace` | `mktemp -d`, `cd`, export `WS` | `simup.sh:18-19` |
| `lib::seed_root_repo` | `git init -b main`, repo-local identity, root commit | `simup.sh:32-37` |
| `lib::init_and_baseline` | `drover init` **+ the baseline commit** that makes the isolation assert honest (`up` writes `.gitignore` + `CLAUDE.md` into the root tree every launch, `init.rs:55-60`) | `simup.sh:39-40,67-70` |
| `lib::write_team NAME JSON` | the python+pyyaml team-YAML writer, generalised; in the fake tier it bakes **`SIM_DEADLINE=$((MAX_S + 60))`** and `SIM_RECV_TIMEOUT` into the `env …` prefix, so no stand-in's 120 s fuse (`fake_agent.py:54`) burns before the harness's own cap | `simup.sh:41-65` |
| `lib::session_name` | the tmux session-name mirror of `lib.rs:62-77`, **in one place**, with the citation | `simup.sh:20-28`, which admits its own fragility in a comment |
| `lib::capture_panes` | **scrollback into the report, on every path, before teardown** — `herdr agent read <name> --source recent-unwrapped --lines N`, retried once with `--source visible` (the in-repo `read_tail` hardcodes `recent`, `host.rs:188-199`, which was observed returning empty); records per pane the source used and the line count | *nothing today* |
| `lib::teardown` | trap: capture → kill session / close panes → **print the preserved workspace path** | `simup.sh:26-28` |
| `lib::events_max_id` | the quiescence cursor (below) | — |
| `lib::wait_quiescent QUIET_S MAX_S` | the D9 terminator | — |
| `lib::dump_forensics` | `goal` · `agents --all` · `task list` · `digest` · `dispatch status` · `tail --limit N` · `doctor --herd \|\| true` | `simup.sh:88-96` (5 of the 7) |
| `lib::assert_worker_isolation` | the isolation assert shared by both scripts (§5) | `simup.sh:122-127` (the strict whole-tree form stays in `simup.sh`) |
| `lib::report_*` | open/section/append/close the markdown report | — |

Two notes recorded in `lib.sh` itself. **`DROVER_WS` is not a drover variable** — zero references in
the Rust tree; drover resolves its workspace by walking up from cwd. It is a `fake_agent.py`
convention and stays in the fake tier. And **the harness deliberately does not sandbox `$HOME`**:
`drover up` writes `/drover` slash commands into `$HOME` for every AI CLI on PATH
(`herd.rs:1632` → `setup.rs:179-203`) — the live run *depends* on that file existing and being
version-current, and sandboxing only the fake tier would defeat D11's purpose. The side effect is
declared at the top of both scripts and in `sim/README.md`.

**Quiescence.** No CLI exposes an event id or cursor — `drover tail` prints
`HH:MM:SS kind agent [task] detail` with no id, no `--since`, no `--json`, and `--follow` never
terminates. So `lib::events_max_id` reads the DB directly (`sqlite3`, read-only, WAL-safe; a declared
prerequisite alongside `tmux`/`python3`) and **excludes supervisor-generated kinds**:

```sql
SELECT COALESCE(MAX(id),0) FROM events
WHERE kind NOT IN ('nudge','nudge_fp','loop_break','momentum','herd_settled');
```

The exclusion is load-bearing, not cosmetic: the prod nearest `QUIET_S` is the **per-agent stale
nudge** (`nudge_cooldown_ms: 90_000`, `stale_after_ms: 120_000`, `herd.rs:597-598`) — *not* momentum's
300 s — so four independently-nudged agents can space `nudge` events below any sub-90 s window and
starve quiescence forever. Excluding them is exactly what D9's *"a stalled herd still yields a valid
invariant verdict"* asks for: supervisor noise about a stuck herd must not stop the harness from
declaring it stuck. `QUIET_S` defaults to **45 s** live / **5 s** fake. `drover tail --json` /
`--since-id` would remove the `sqlite3` dependency and is listed as a follow-up (§7).

### 4d. `sim/live.sh` — the beats

Top-of-file banner: what this costs, that it spends real tokens, that it is never in `gate.sh`, and
that it writes to `$HOME`. Then, in order:

**① Preconditions — fail fast, before a single token.**
`LIVE_CONFIRM=1` (or an interactive y/N) · `cargo build --release` + version pin ·
**`command -v drover` resolves, and its `--version` matches the build** (B2 — refuse with
`cargo install --path .`; a *mismatched* `drover` on PATH is worse than none) · `command -v claude`
and `claude --version` runs · herdr installed, and if its server is already up, **warn that pane env
comes from the server, not from this shell** · **no live herdr agent named `orchestrator`,
`worker-1`, `worker-2`, `reviewer`, `dash`** via `herdr agent list` (B3) · `sqlite3` present.
In `LIVE_RUNTIME=fake` the `claude` and PATH checks are skipped and the runtime becomes
`env … python3 fake_agent.py <role> <id>`; **the host stays herdr in both tiers**, so the fake tier
also rehearses herdr pane spawn and `wait_ready`.

**② Seed the workspace and launch.** `lib::make_workspace` → `lib::seed_root_repo` with a ~30-line
Python utility (`stats.py`: reads numbers on stdin, prints count/mean/min/max as text) as the root
commit → `lib::init_and_baseline` → `drover doctor || true` **captured into the report as environment
evidence, not a gate** (it must run *here*, against the run's own workspace: before `make_workspace`
it would resolve the operator's ambient `.drover` via `find_workspace`, migrate that db, and — with
§4b's new exit code — abort the run under `set -e` on unrelated state) → **`drover dispatch mode
gated`** (C6, before `up`, so the whole run is gated from tick zero) → `lib::write_team live` (§4f) →
`drover loadout set` per class (§4f) → **`drover up --team live`, with NO `--goal`.**

Launching without a mission is deliberate: the orchestrator joins with nothing to decompose, so it
cannot race the script's seeding. **This is beat (a)+(b): herdr pane spawn, real `claude` per pane,
`/drover` inject, `wait_ready`, join.** `up`'s own per-agent budget bounds it (≤120 s × 4, sequential);
its wall clock is captured as evidence, not capped by the harness.

**③ Wait for the roster, then seed the DAG.** Poll `drover agents --json` until all four ids are
`active` (bounded; a `join_pending` agent is a reportable observation, not a harness failure). Record
each worker's open-task count immediately before seeding — that is the stated precondition of the UC-1
row. Then, **as the orchestrator id** (`task create` requires a live joined creator — that *is* the
operator path, and the tasks read as the orchestrator's own plan):

```
T1   task create orchestrator --role worker --title "add a --json output flag to stats.py"
T1b  task create orchestrator --role worker --title "add a --quiet flag to stats.py"
T2   task create orchestrator --role worker --after T1 --title "add a test covering --json"
T3   task create orchestrator --role worker --gate  --title "document the new flags in README"
```

At t₀ T1, T1b and T3 are ready. **T3 is withheld — deterministic**, since `dispatch_disposition` gates
before `pick_agent` and `pending_gates` is a pure meta scan. **T1 and T1b are two independent ready
pooled tasks, so one dispatch pass must fill both idle workers** — that is UC-1 *self-saturation*, and
a single ready task would only have demonstrated a single dispatch. T2 is blocked until T1 is `done`.
The task id is parsed from stdout as `t-[0-9a-z]{6}` — there is no `--json` on `task create`.

**④ Publish the mission, then play the operator.** `drover create "<mission>"` — worded to point at
the board rather than invite a re-decompose ("The plan is already on the board: see `drover task
ready`. See it through, review it, and integrate it onto `main`."). `publish_goal` (`herd.rs:345-350`)
writes only `meta` and never touches `tasks`, so the seeded DAG survives.

Then wait for drover to actually **refuse** T3 before approving it: poll the `events` table for
`kind='gate_pending' AND task_id=<T3>` under a `GATE_WAIT_S` deadline (default 30 s live / 10 s fake;
a miss is a harness FAIL), then `drover gate approve <T3>`. **Polling `dispatch status` instead would
be a false pass**: its `gates:` block reads `pending_gates()` (`store.rs:548-552`), a pure `meta` scan
that `task create --gate` makes true *synchronously* at create time (`main.rs:1483-1485`), so the poll
returns on the first try — within a fraction of the 3 s herder tick — and the approval lands before
any dispatch pass ever evaluated T3. The `gate_pending` event is emitted by `dispatch_pass`'s `Gated`
arm via `surface_once` (`herd.rs:1215-1219`) **before** `pick_agent`, so it fires even with zero idle
workers, and it proves a real dispatch pass saw T3 and withheld it.

**⑤ Wait for quiescence** — `lib::wait_quiescent "$QUIET_S" "$MAX_S"`, `MAX_S` default **600 s**,
env-overridable, measured **from when `up` returns**. No retry loop, ever.

**⑥ Assert · observe · report** (§5) — the assertion step captures `doctor --herd`'s exit code
(`drover doctor --herd; rc=$?`) rather than propagating it, so a violation is recorded as a failed
ASSERT rather than aborting the reporting under `set -e`. Then `lib::capture_panes` →
`lib::teardown` → print the preserved workspace path and the report path.

### 4e. `sim/simup.sh` refactored onto `lib.sh`

Same behaviour, same `SIM PASS: isolation + integration verified` sentinel, driving `lib.sh` for
everything in §4c's table. Its three asserts stay in `simup.sh`: two are `fake_agent.py`-specific
(artifact filename `:131`, commit subject `:134`), and the **strict whole-root-tree clean** assert
(`simup.sh:122-127`) also stays there rather than moving to `lib.sh` — its orchestrator is
deterministic, so the strict form is honest for the sim and not for a live model (§5).
**`./sim/simup.sh` staying green is the regression guard for this refactor.**

### 4f. The live team and per-class models

`.drover/teams/live.yaml`, written by `lib::write_team`:

```yaml
name: live
runtime: {command: claude, args: ["--dangerously-skip-permissions"]}
agents:
  - {id: orchestrator, role: orchestrator}
  - {id: worker-1, role: worker}
  - {id: worker-2, role: worker}
  - {id: reviewer, role: reviewer}
```

The ids are **not** cosmetic: `worker.md:29` hard-codes `drover send <your-id> orchestrator "…"`, so
the orchestrator must literally be `orchestrator`. (This is why the script writes its own team file
rather than trusting the ambient one — the `.drover/teams/dev.yaml` in *this* repo still rosters the
pre-taxonomy ids `manager`/`inspector`, which `load_team` canonicalises by **role but not by id**.)
`args` is the serde default anyway (`teams.rs:36-38`) and is spelled out for legibility.

Models are a **per-class loadout** field, set through the CLI — `drover loadout set <class> --model
<m>` — never by hand-writing YAML, because a hand-written loadout silently drops the class's default
`subagents` (`loadout.rs:227-233`):

| class | env | default | rationale (D4) |
|---|---|---|---|
| `orchestrator` | `LIVE_MODEL_ORCH` | `opus` | it decomposes, dispatches, and owns git integration |
| `worker` | `LIVE_MODEL_WORKER` | `haiku` | cheap and fast; **shared by worker-1 and worker-2** — one class, one model |
| `reviewer` | `LIVE_MODEL_REVIEWER` | `sonnet` | judgement, but not the integrator |

### 4g. The evidence artifact

`sim/reports/<ts>-live.md`, written to an **absolute path resolved from the repo root** (not relative
to the `mktemp` cwd `lib::make_workspace` leaves you in), containing: the resolved config (models,
versions, host, mode), the **assert/observe table filled in** (§5), per-beat timings,
`drover doctor --herd` verbatim with its exit code, the forensic dump, and **per-pane scrollback tails
with their capture source and line count**. `sim/reports/` is added to the root `.gitignore` (§4i), so
the one kept run is committed by hand with `git add -f`. **That file is the evidence**, and the README
demo capture comes from the same run.

### 4h. D13 — the nested-workspace fix (`src/main.rs`)

Without this, both workers break themselves on join and the live run cannot reach beat ③. The fix is
**narrowly scoped to the bug's actual shape** — an agent cwd *inside* the herd's own `.drover/` tree:

```rust
fn cmd_init(refresh_roles: bool) -> Result<()> {
    // An agent's pane cwd is its worktree, which lives INSIDE the herd's own
    // .drover/. Join doctrine tells every agent to run `drover init`, so a plain
    // current_dir() init there creates a nested workspace with its own empty
    // herd.db — and every later command stops at the nearest .drover.
    // Narrow on purpose: a plain sibling subdirectory still gets its own
    // workspace, so subproject herds keep working.
    let cwd = std::env::current_dir()?;
    let workspace = match drover::find_workspace_from(&cwd) {
        Ok(ws) if cwd.starts_with(ws.join(".drover")) => ws,
        _ => cwd,
    };
```

…and `init` prints the workspace it initialised or refreshed, so the resolution is never silent.
Tests (`tests/cli.rs`): **(a)** `drover init` from `<ws>/.drover/worktrees/w1` creates no nested
`.drover` and names the outer workspace — the real B1 shape; **(b)** `drover init` from `<ws>/sub`
still creates `sub/.drover`, preserving the subproject case. `drover up` shares the unqualified
`current_dir()` (`main.rs:503`) but is not on P5's path — §7, not fixed.

### 4i. D14 — `requeue_task` clears `target_role` on an explicit `--to` (`src/store.rs`)

`drover task requeue <id> --to <agent>` (`main.rs:1570-1571`, blessed by `orchestrator.md:82-83`) sets
`assigned_to` and `status = queued` with no readiness check and **without clearing `target_role`**
(`store.rs:2106-2136`) — the one remaining writer that can produce ④'s wedge, and the reason ④ cannot
otherwise be a FAIL. An explicit `--to` **is** a pin, so dropping the routed marker is the correct
semantics, not a workaround: add `target_role = NULL` to the existing UPDATE (`store.rs:2124`) on the
`new_assignee.is_some()` path only. The `--to`-less requeue (the supervisor's lease-expiry path) is
untouched, and `fail_task`'s return-to-pool (`:2050-2052`) keeps `target_role` as it should. Tests: a
routed task requeued `--to` is pinned afterwards (no `target_role`, ④ silent); a `--to`-less requeue
leaves it routed.

### 4j. Docs

`docs/doctor.md` (new, following `docs/dispatch.md`/`docs/dep-editing.md`): what each check means, the
**`WARN` vs `FAIL` contract** and why ② and ③ are advisory, and the three rejected checks with their
**corrected** reasons (C10). `sim/README.md` rewritten for the two tiers, the `$HOME` side effect, the
token cost, and the prerequisites. `sim/reports/` added to the root `.gitignore`. `CHANGELOG.md`
0.16.0 in house format.

## 5. Data honesty — the assert / observe line

D2 made concrete. **This table is the report's spine.** Every ASSERT below is true no matter what any
model does; anything contingent on model competence is an OBSERVATION.

**ASSERTED — drover's own guarantee:**
- **`drover doctor --herd` exits 0** — the FAIL-tier invariants ①④⑤ hold. (②③ are `WARN`s and do not
  gate this; per C8/C9 they are reachable through supported operator verbs.)
- **No writing agent wrote outside its worktree** — the root tree has no modified or untracked path
  after the run, except a documented noise allow-list (`__pycache__/`, `.pytest_cache/`, `*.pyc`,
  `*.orig`). The allow-list is what keeps this an isolation assert rather than a model-git-hygiene
  assert: the orchestrator and reviewer are **non-writing roles with `cwd = workspace`**
  (`gitspace.rs:16-18`, `herd.rs:1795-1815`) and the orchestrator is *doctrinally required* to mutate
  that tree (`git checkout main && git merge --ff-only`, `orchestrator.md:58`). A worker dropping a
  source file in the root still fails it. The raw `git status --porcelain` is reported verbatim
  alongside.
- **No panic** — no `panicked at` in any captured scrollback, **counted only over panes whose capture
  is non-empty**; a pane with an empty capture is reported `capture unavailable` and is not counted as
  "no panic".
- **No crashed pane** — at teardown every team pane still has a live foreground process
  (`herdr pane process-info`, the `is_ready` predicate at `host.rs:203-221`). **`LIVE_RUNTIME=claude`
  only**: the fake stand-in exits by design — its orchestrator `return`s immediately after
  `drover goal done` (`fake_agent.py:219-221`) — so in the fake tier an exited stand-in is an
  observation, not a failure.
- **Every pooled task whose prerequisites are all satisfied at quiescence** (`task_blockers` empty)
  **either has an assignee or is honestly reported stranded** (`dispatch status`'s stranded block +
  final assignees). Scoped that way on purpose: T2 is `--after T1` and a still-blocked pooled task is
  excluded from `dispatchable_tasks` (`store.rs:1840-1852`), so it can never appear in the stranded
  list — asserting over it would be asserting that a model finished the relay.
- **The gated task was actually withheld, then released** — for T3, all three events exist with
  strictly increasing ids: `gate_pending` < `gate_approved` < `task_dispatch`, and no `task_dispatch`
  earlier than `gate_approved`. This is UC-2's whole claim, and requiring `gate_pending` is what makes
  it non-vacuous: an ordering assert alone would pass just as reliably against an engine with gating
  deleted, or one left in `auto` mode where C6 proves the gate is advisory.

**OBSERVED — model competence, reported and never asserted:**
did the goal reach `STATUS: complete` · were commits integrated onto `main` · did each worker claim
and finish · **did the orchestrator pool or compile on its own** (tasks with `created_by =
orchestrator` beyond the seeded four — D8's separate claim) · **how many workers the t₀ dispatch pass
loaded, and each pooled task's `task_create`→`task_dispatch` gap** (0 = clean UC-1 fan-out) ·
**whether T2 ever unblocked** — i.e. whether the `task done` → orchestrator → reviewer → `task pass`
relay completed inside `MAX_S`; T2 still blocked at quiescence is an observation, not a FAIL · how
many `nudge` events · `up`'s wall clock and per-agent join times, and **whether the first inject or the
45 s re-inject landed** · whether any agent hit `join_pending` · root-tree noise outside the allow-list
· and the **C2 doctrine gap** (no model-facing text mentions `task block`).

⚠ **Note the difference from `simup.sh`:** it *asserts* whole-tree cleanliness and integration,
because `fake_agent.py` is deterministic. A real orchestrator is not — so for `live.sh` **integration
is an observation while isolation stays an assertion.** Isolation is drover's guarantee; integration
is the model's.

## 6. Testing & the verification ladder

- **Rust unit tests** (`src/doctor.rs`): §4a — every check's holds-case and violated-case, illegal
  states manufactured with raw SQL through a second connection, plus the five **legal-state** cases
  that a naively-written check would fail.
- **CLI tests** (`tests/cli.rs`): `doctor --herd` on a clean workspace exits 0, prints every `OK:`
  line and none of `RUNTIME CAPABILITIES`; a seeded ① violation exits **non-zero** with the `FAIL:`
  line on stdout and the summary on stderr; **a seeded ② state (two tasks pinned to one agent) prints
  `WARN:` and still exits 0** — the C8 regression guard; plain `doctor` still prints
  `RUNTIME CAPABILITIES` and still succeeds; D13's two init tests; D14's two requeue tests.
- **Ladder:** ① the Rust + CLI tests above → ② **`LIVE_RUNTIME=fake ./sim/live.sh`** — the whole
  harness (preconditions, DAG seeding, `gate_pending` wait, approval, quiescence, `doctor --herd`,
  report) proven at zero token cost, in seconds, repeatably → ③ **`./sim/simup.sh` still green** (the
  `lib.sh` refactor's regression guard) → ④ **`./sim/live.sh` for real, once, by hand** → the report +
  the demo capture → ⑤ `./gate.sh` untouched and green throughout.

## 7. Out of scope (YAGNI)

- **Heterogeneous runtimes** (claude + gemini + codex) — the more compelling evidence, deliberately
  the *next* beat, not first-green.
- Scripted clarification `ask`/`reply` and a mid-flight P4f `task block` — the rejected "full" scope.
- GUI board editing against a live herd (needs the Tauri app — a separate manual beat).
- Anything in `gate.sh`. A `--strict` flag.
- **`drover tail --json` / `--since-id`** — would remove the harness's `sqlite3` dependency. Named,
  deferred.
- **`unregister_agent` does not requeue a `claimed` task** (`store.rs:798-803`) — the engine gap
  behind C9. Fixing it would make ③ a true invariant; filed, not fixed.
- **Fixing the C2 doctrine gap** (`task block`/`unblock`/`gate hold`/`reply` in no role brief) —
  P5 *reports* it; closing it is a doctrine slice.
- **B3** (herdr's global agent-name namespace), pane env (`host.rs:156-168` passes no `--env`),
  `wait_ready`'s flat 1500 ms, and the 45 s re-inject measured from a pre-spawn clock
  (`herd.rs:1771` vs `:1850`) — all observed and reported, none fixed.
- `drover up`'s unqualified `current_dir()` (`main.rs:503`) — same class as B1, not on P5's path.
- A sixth check for dangling deps, unknown assignees, or `done`-with-unsatisfied-prereqs (§4a).

## 8. Execution

The proven P4 Workflow pipeline: pre-flight grounding (**already done — §2 is its output; verify the
plan's snippets against source, do not re-derive**) → TDD tasks, each impl(sonnet) → opus-verify → fix
→ whole-branch **spec-verbatim** 4-lens review → `./gate.sh` GREEN, **gating the version-bump commit
before merging** → merge `--no-ff`, tag **v0.16.0**.

Per the P4e lesson, keep the gate-baseline-before-review step (per-task `cargo test` runs neither
`clippy -D warnings` nor `fmt --check`). `gui/src-tauri` is a standalone crate — run its tests from
inside it. The v0.16.0 bump touches **eight** version surfaces, only three of which are test-enforced:
`Cargo.toml:3`, `tests/cli.rs:2761`/`:2762` (the message names the slice)/`:2772`,
`gui/src-tauri/Cargo.toml:3`, `gui/src-tauri/tauri.conf.json:4`, `gui/ui/package.json:4`, and
`gui/ui/package-lock.json:3`/`:9`. **No new runtime dependency may be added** — `tests/cli.rs:2809`
pins the dependency set as an exact sorted array; dev-dependencies are exempt.
