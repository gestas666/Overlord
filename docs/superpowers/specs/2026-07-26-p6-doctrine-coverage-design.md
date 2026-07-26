# P6 — Doctrine Coverage (`src/verbs.rs`, the verb inventory + the per-role invariant) — Design

- **Slice:** P6 (follows P5 live proving run + `doctor --herd`, v0.16.0)
- **Target version:** v0.17.0
- **Date:** 2026-07-26
- **Status:** **APPROVED 2026-07-26.** Albert granted standing autonomy for this slice ("continue from
  handoff, I approve autonomy based off the directions of previous decisions and choosing the highest
  value +EV option"), consistent with [[design-calls-delegated]]. Every design call below (D1–D11) was
  made under that grant and is recorded with its rationale and its counter-argument so a later reader
  can reverse any of them on evidence rather than on memory.
- **Grounding:** a 6-reader pre-flight survey (docs actor-classification, clap-handler
  actor-classification, the runtime model-facing text inventory, test infrastructure, brief delivery
  end-to-end, and loadout/`cli_caps`) followed by two synthesizers. The feasibility reader **built and
  ran a throwaway probe inside `src/main.rs` and reverted it** (`git status` clean), so §5's test
  design is empirically proven rather than assumed. Between them they **falsified the handoff's central
  premise and three of my own** (§2).

---

## 1. Problem

drover ships ~78 CLI verb paths. A model in a role learns which ones exist from a small corpus of
compiled-in text: five `src/roles/*.md` briefs, the `JOIN_BODY` slash-command body (`src/setup.rs:38`),
and three `BRIEF_*` lines appended to the orchestrator's brief (`src/herd.rs:220,224,231`). Nothing
connects that corpus to the CLI. A verb can ship, be documented for humans in `README.md` and `docs/`,
be reachable in the GUI — and remain invisible to every model forever.

That has already happened, and the existing defence proves the team knew it could. `BRIEF_DISPATCH_LINE`
carries this comment (`src/herd.rs:226-230`):

> *The fuller doctrine lives in `src/roles/orchestrator.md`; this compile-time line is the statically-tested
> carrier so the guidance can never silently drop (DEP-F07).*

One verb family got a hand-built, hand-tested carrier. The other seventy-odd got nothing. **P6
generalizes that one-off into an invariant**: a machine-checked mapping from every shipped verb to the
audience that is supposed to run it, enforced in `gate.sh`, so "we shipped a verb no agent can reach"
becomes a build failure instead of a discovery three releases later.

**What this is not.** It is not a claim that naming a verb makes a model use it. Coverage is
*reachability*, not *usage*; only the live proving run ([[p5-live-run-pending]]) can speak to usage.
The spec says so again in §8 because the next reader will otherwise over-trust a green test.

---

## 2. ⚠ Corrections — premises that did NOT survive grounding

This section exists because of the P4f lesson (*the spec can mis-specify against the engine, and no
per-task verification catches it, because each task is correct against its brief*). Four of the five
corrections below overturn text I wrote or inherited **before** grounding ran.

| # | Premise | Reality |
|---|---|---|
| **C1** | **HANDOFF.md's headline: "`task block`/`unblock` appear in ZERO model-facing text … a live orchestrator cannot use v0.15.0's flagship feature," recommended as the strongest next slice.** | **The premise is inverted: they are agentless *by design*.** `docs/dep-editing.md:89` — *"Both new verbs are agentless: no agent did this, you did."* `docs/dep-editing.md:33` — *"Both are **token-free supervisor verbs**: no agent, no lease, no session."* The handler even prints an operator-addressed note (`src/main.rs:1729-1731`): *"note: {task_id} is assigned to {owner} — they were not notified of the hold."* Their absence from doctrine is **correct**, not a bug. `task block` is classified **operator-only** (D9). The handoff's recommendation is reversed on the evidence. |
| **C2** | The doctrine corpus is "the five `src/roles/*.md` + `JOIN_BODY`" (the measurement in HANDOFF.md, and my own first pass). | **It is bigger, and the omission produces false gaps.** Also model-facing and unconditional: `BRIEF_ASK_LINE` (`herd.rs:220`), `BRIEF_BACKLOG_LINE` (`:224`), `BRIEF_DISPATCH_LINE` (`:231`), all appended in `brief_orchestrator` (`:278-282`). A test that greps only the six files reports `backlog add` and `gate approve` as uncovered **when the orchestrator is in fact told about them** — precisely the P5 failure mode (*an evidence artifact can look right while measuring nothing*), inverted. |
| **C3** | HANDOFF.md: "`receive --wait` → ZERO files." | **False; it is in all five briefs** (`worker.md:15`, `coder.md:16`, `reviewer.md:7`, `researcher.md:8`, `orchestrator.md:24`) plus `JOIN_BODY` twice. The old grep searched the literal `receive --wait`; doctrine writes `drover receive <your-id> --wait`. Re-derived twice, independently. **The handoff's measurement is not trustworthy; this spec's is machine-derived from the built binary's clap tree.** |
| **C4** | The gap is large — "four shipped slices have engine surface no agent has been told about." | **Under a per-role predicate the real gap is 9 obligations across 3 verbs** (§4). Most of the 51 uncovered paths *should* be uncovered: `clean`, `setup`, `doctor`, `dash`, `up`, `config`, all 11 `loadout` leaves and the backlog curation verbs are operator surface. Teaching an agent `drover clean` is actively harmful. **Any framing that counts uncovered paths as defects is wrong.** |
| **C5** | A coverage test is straightforwardly "every verb appears somewhere in doctrine." | **Three ways that is vacuous or false, all measured.** (a) The seven session-token-gated verbs (`send`, `receive`, `task create/claim/done/pass/fail`) are **already covered**, so an invariant scoped to them passes today with zero product change (R2). (b) A global "named somewhere" test destroys the signal: `task pass` is in `reviewer.md` but not `worker.md`, and that asymmetry is **correct** — the invariant must be **per role** (R7). (c) `Cli::command().build()` yields **211** paths, not 78, because clap injects 133 auto-generated `help` paths. |

**Two live defects found by grounding, fixed here (§6.4):**

- **The orchestrator's brief instructs a verb that forges operator attribution.** `src/herd.rs:264`
  puts *"No goal set yet — ask the human, then `drover goal set \"...\"`."* into the orchestrator's
  brief, while `cmd_goal_set` hardcodes provenance: `store.set_goal("human", &text)`
  (`src/main.rs:1792`). An orchestrator that obeys its brief records the goal **as the human**.
- **Shipped doctrine never reaches an existing workspace.** `drover init` seeds all five builtins to
  disk (`src/init.rs:24-32`) and `load_role` then always prefers the on-disk copy
  (`src/roles.rs:33-36`, an early `return` — **replace, never merge**). Plain `init` is non-destructive
  (`src/init.rs:26`: `if !path.exists() || refresh_roles`). **So upgrading the binary does not upgrade
  the doctrine a model reads, and a customized brief silently drops every new line, permanently.**
  Only `drover init --refresh-roles` reconciles. This is the single most important finding in the
  slice: without §6.5 every doctrine fix P6 makes is invisible to every herd that already exists.

---

## 3. The classification (the intellectual core)

The inventory maps each of the **78** clap paths to an audience. Because the classification is also the
place a lazy implementer could make the test green by relabelling (R1), **the audience of every verb is
fixed by this spec, not chosen during implementation**, and §5.4 pins the counts so a relabel breaks
the build.

```rust
pub enum Audience {
    /// A namespace parent (`task`, `backlog`, …). Not invocable on its own;
    /// carries no doctrine obligation.
    Namespace,
    /// The human operator at a terminal (or the GUI/TUI acting for them).
    /// `reason` says why teaching it to a model would be wrong or useless.
    Operator { reason: &'static str },
    /// Model-facing: must be named in the doctrine corpus of EVERY listed role.
    Agents { roles: &'static [&'static str] },
}
```

**Agent-facing paths — 24.** Every entry's justification is a file:line, not a judgement call.

| verb path | roles | why |
|---|---|---|
| `join`, `init`, `roles` | all 5 | `JOIN_BODY` steps 1–3 (`setup.rs:46,49,56`) order every joining agent to run them. `init` has a special `.drover/`-subtree resolve (`main.rs:689-692`) *because* agents run it from a worktree (P5's D13). |
| `agents`, `goal show`, `pending`, `history` | all 5 | `JOIN_BODY:59,62,85`. `goal show` is taught as the bare alias `drover goal` (D6). |
| `send`, `receive` | all 5 | The two session-gated coordination verbs; `from`/`<you>` positional IS the caller. |
| `task list`, `task show` | all 5 | `JOIN_BODY:84`. `task show` is how an assignee reads its own acceptance criteria (`reviewer.md:8`). |
| `ask` | all 5 | `docs/clarification.md:11` — *"**An agent** that is blocked on an operator-only decision…"*; `main.rs:2554-2558` accepts any active agent via `--as`. |
| `backlog add` | all 5 | `README.md:174` — *"**Agents may queue work, but not start it.** `drover backlog add … --as <agent>` lands the item **held**."* |
| `task claim`, `task done` | worker, coder, reviewer, researcher | The claim→done half of the lifecycle. All four are poolable: `--role` is validated against every role *minus* `orchestrator` and the supervisor (`docs/dispatch.md:33-37`), so a reviewer can be dispatched a task it must claim. |
| `task pass`, `task fail` | reviewer (+ orchestrator for `fail`) | `reviewer.md:19-20`; `orchestrator.md:61` tells the orchestrator to `task fail` a hairy conflict back. |
| `task create`, `task ready`, `task requeue`, `goal done`, `dispatch status`, `digest`, `backlog show` | orchestrator | `orchestrator.md:11,22,35,76,81,83` and `README.md:275-279` (`backlog show` is the documented post-respawn plan-recovery route). |

**Operator-only paths — 48.** Each carries a one-line `reason` in the inventory. Representative
entries (the full 48 are enumerated in the plan):

| verb | reason |
|---|---|
| `up` | Attaches a TTY and spawns the whole roster's panes — an agent running it forks a second herd (`herd.rs:1918-1921`). |
| `dash` | Full-screen ratatui TUI in raw mode; an agent has no terminal to render into (`tui/mod.rs:99`). |
| `herd` | Launches the supervisor loop; agents are its subjects, not its callers (`herd.rs:1936-1941`). |
| `plan`, `create`, `prompt` | Set the goal *as the supervisor* and brief the orchestrator — the recipient cannot be the caller (`herd.rs:346,457`). |
| `goal set` | Hardcodes `"human"` provenance; an agent calling it forges operator attribution (`main.rs:1792`). **See §6.4.** |
| `gate approve`, `gate hold` | The human checkpoint. Approving your own gate voids the gate's purpose (`docs/dispatch.md:134-135`). |
| `dispatch mode` | Run-wide scheduling policy; the orchestrator is doctrinally a *reader* of the mode (`orchestrator.md:35`). |
| `task block`, `task unblock` | *"Both new verbs are agentless: no agent did this, you did."* (`docs/dep-editing.md:89`). **C1.** |
| `task cancel` | Destructive **and cascading** (cancels dependents) with no caller identity (`main.rs:1603-1607`). |
| `reply` | Hard-refuses any message not addressed to the supervisor, precisely so it cannot forge agent mail (`main.rs:2901-2907`). |
| `inbox` | *"The operator's inbox"* (`main.rs:2836`) — the destination of `ask`, not a herd-side read. |
| `clean` | Deletes `herd.db` and every session token, invalidating all agents **including the caller** (`main.rs:3182`). |
| `setup` | Writes the slash-command doctrine into the operator's `$HOME` — it is the verb that *creates* agent doctrine (`setup.rs:17`). |
| `backlog list/rm/move/hold/resume/release/status/mode/next` | Backlog **curation** — the operator's queue. `resume` is the explicit human gate on agent-queued work (`docs/backlog.md:146-147`). |
| all 11 `loadout` leaves | Class-scoped **pre-spawn** configuration; perks are injected *into* agents at join, so their author is by definition not an agent (`main.rs:814-816`). |

**Namespace parents — 6:** `backlog`, `dispatch`, `gate`, `goal`, `loadout`, `task`. Excluded from the
doctrine obligation. `orchestrator.md:80` says *"`drover task …` for all tracked work"* — a bare
namespace mention that teaches no leaf, and must not score as coverage.

**Not in the clap tree, but invocable — 2 (`EXTRA_INVOCABLE_FORMS`).** Both verified absent from
`get_subcommands()`:

1. **Bare `drover goal`** — an argv rewrite *outside* clap (`main.rs:489-494`), so `goal show` is
   legitimately taught as `drover goal` (`orchestrator.md:8`, `setup.rs:62`).
2. **`drover <role>`** — `#[command(external_subcommand)]` (`main.rs:247`, handled `:668`); `drover cto`
   joins as a CTO. An alias of `join`, carrying no separate obligation.

They exist in the inventory as explicit, commented entries so the parity test (§5.2) compares
`clap_paths` against `inventory − EXTRA_INVOCABLE_FORMS` and neither escape can drift unnoticed.

---

## 4. What actually fails today (the anti-vacuity requirement)

R2 is the sharpest risk grounding raised: *an invariant whose assertions already pass measures nothing,
and this repo has been burned by exactly that shape.* So the spec states the failing set **up front and
by measurement**, not by hope.

Coverage predicate, per role R:

> `covered(verb, R)` ⟺ the literal string `drover <verb-path>` (or a declared alias) appears, with a
> word-boundary terminator, in **`src/roles/<R>.md` ∪ `JOIN_BODY`**, plus — for `R = orchestrator` only
> — **`BRIEF_ASK_LINE` ∪ `BRIEF_BACKLOG_LINE` ∪ `BRIEF_DISPATCH_LINE`**.

Measured against that predicate on `p6-doctrine-coverage` @ `a096a9c`: **24 agent-facing paths → 83
(verb, role) obligations → 9 FAIL.**

| verb | missing from | why it is a real hole |
|---|---|---|
| `ask` | worker, coder, reviewer, researcher | Taught only in `orchestrator.md:27` / `BRIEF_ASK_LINE` (orchestrator-only, `herd.rs:278`). A blocked worker's brief offers only `drover send … orchestrator "BLOCKED: …"`. **And it compounds:** P4d's nudge exemption keys on `agent_has_open_question`, so a worker that cannot `ask` cannot earn the exemption — it gets nudged and respawned for waiting on a decision it had no verb to request. |
| `backlog add` | worker, coder, reviewer, researcher | Taught only via `BRIEF_BACKLOG_LINE` (orchestrator-only). **This is a safety hole, not just a discoverability one:** without `--as`, `main.rs:1886-1889` records the item as the *operator's* and it lands `pending` — auto-started unattended. The D8 guarantee ("a herd can never start work it queued for itself") is defended by a doctrine line four of five roles never see. |
| `backlog show` | orchestrator | Its only model-facing occurrences are **conditional**: `herd.rs:285` fires only when `item_id` is `Some`, `main.rs:750` only on the `ItemPointer::Owns` arm. An orchestrator that joins with no active backlog item never learns the verb — yet `README.md:275-279` calls it *the* post-respawn plan-recovery route. |

Nine failures is a modest content fix, and the spec says so plainly rather than inflating it. Three
things I explicitly **refused to manufacture**, because the honest measurement says they are already
covered:

- `task claim` / `task done` for the reviewer — covered by `JOIN_BODY:82-83` for every role.
- `task show` for worker/coder/researcher — covered by `JOIN_BODY:84`.
- `task fail` for reviewer and orchestrator — covered by `reviewer.md:20` and `orchestrator.md:61`.

**The durable deliverable is the enforcement, not the nine lines.** After P6, adding a verb without
classifying it fails `gate.sh`.

---

## 5. Design

### 5.1 `src/verbs.rs` — the inventory (new lib module, `pub mod verbs;` in `src/lib.rs`, **ungated**)

Const data plus the matcher. It must compile under `cargo build --no-default-features`
(`gate.sh:9`), therefore:

- ❌ no `clap` — that would break the lib-alone build;
- ❌ no `#[cfg(feature = "cli")]` on the module or the table — the data would silently vanish from the
  lib-alone build, a hole disguised as a pass;
- ❌ no filesystem reads — the corpus is `include_str!`/`const` so it is checkable at compile time;
- ✅ `roles::default_role_prompt` (already `include_str!`-backed) and `setup::JOIN_BODY`.

### 5.2 The parity test — `src/main.rs`'s `mod tests` (the only place `Cli` is visible)

`struct Cli` and `enum Command` are **private** (`main.rs:27,31`), so `tests/cli.rs` cannot reach them;
the bin test module already exists at `main.rs:3243`, and `use super::*` brings `Cli` into scope while
`drover::*` reaches the lib. Both verified by probe.

```rust
use clap::CommandFactory;
fn walk(cmd: &clap::Command, prefix: &str, out: &mut Vec<String>) { … }
// walk(&Cli::command(), "", &mut out)
```

**⚠ Never call `.build()`** — `Cli::command()` yields **78** paths; `Cli::command().build()` yields
**211**, because clap injects 133 auto-generated `help` paths (`help`, `help task block`, `task help`,
…). The test asserts no path contains a `help` segment, and pins the count at 78.

The test asserts set equality both ways: every clap path is inventoried (a new verb fails the build
until it is classified) **and** every inventoried path exists in clap (a removed verb fails until it is
delisted), modulo `EXTRA_INVOCABLE_FORMS`.

### 5.3 The coverage test — `src/verbs.rs`'s own `#[cfg(test)] mod`

Asserts §4's predicate for all 83 (verb, role) obligations, and fails with a message naming the verb,
the role, and the file that should have taught it.

### 5.4 The matcher, and the test for the test (R3)

The matcher **is** the invariant, so it gets its own unit tests using the exact strings grounding
measured:

- **Word boundary, mandatory.** A naive `contains("drover nudge")` matches `worker.md:4` — *"The drover
  **nudges** you if you stall."* Prose, not a verb. A `(?![A-Za-z0-9-])` terminator drops the false
  positive (28 naive → 27 strict).
- **Literal, never alternation.** `JOIN_BODY:83` writes `` `drover task pass|fail <you> …` ``. Rather
  than teach the matcher to parse alternations, **doctrine is rewritten to name verbs literally**
  (§6.3) — the text a model reads gets better, and the matcher stays trivial enough to trust.
- **Aliases are declared per entry**, not inferred: `goal show` declares `goal`.
- **Namespace parents never score coverage** for their leaves.

### 5.5 Visibility changes (decided here, not by the implementer — R5)

The doctrine corpus is currently unreadable from anywhere else in the crate:

- **`setup::JOIN_BODY` is private** (`setup.rs:38`, a bare `const`, unlike its `pub` siblings
  `PLATFORMS` at `:11` and `DROVER_MD_CONTENT` at `:89`), with exactly two references crate-wide (its
  definition and `setup.rs:239`), and **no test anywhere asserts on its content** — `src/setup.rs` has
  no `#[cfg(test)] mod` at all. → **make it `pub`.** It becomes doctrine-corpus API rather than an
  implementation detail; the alternative (confining half the invariant to a test module inside
  `setup.rs`) splits one invariant across two files for no gain.
- **`BRIEF_ASK_LINE` / `BRIEF_BACKLOG_LINE` / `BRIEF_DISPATCH_LINE` are private** (`herd.rs:220,224,231`).
  → **make them `pub`.** `pub mod herd;` is ungated (`lib.rs:6`), so this is safe for the lib-alone
  build.

No other visibility changes. In particular `struct Cli` stays private — the parity test lives in the
bin precisely so it does not need to be widened (§5.2).

### 5.6 Anti-vacuity pins (R1)

The counts are asserted, so silently relabelling a verb `Operator` to make the build green breaks a
different test and forces an edit to this spec:

`clap paths == 78` · `namespace parents == 6` · `agent-facing paths == 24` · `operator-only paths == 48`
· `(verb, role) obligations == 83` · `EXTRA_INVOCABLE_FORMS == 2`.

---

## 6. The content changes

### 6.1 `ask` → `worker.md`, `coder.md`, `reviewer.md`, `researcher.md`
One line per brief, in the existing "Rules"/blocked section, keeping the `send orchestrator "BLOCKED:"`
route for everything that is *not* an operator-only decision.

### 6.2 `backlog add --as` → the same four briefs
One line, and it must carry `--as <your-id>` inline, because the `--as`-less form is the failure mode.

### 6.3 `backlog show` → `orchestrator.md`; `task pass|fail` → literal in `JOIN_BODY`
`backlog show` becomes unconditional doctrine rather than a runtime-conditional line.

### 6.4 The `goal set` contradiction (C2's first live defect)
`herd.rs:264`'s brief line is rewritten to stop instructing an operator verb that forges attribution.
The orchestrator is routed to the verb it already owns for exactly this situation — `drover ask` — so
the goal is set by the human, through the human's own path.

### 6.5 `drover doctor`: a stale/customized on-disk brief advisory (C2's second live defect)
Plain `drover doctor` already diagnoses stale slash templates
(`setup::diagnose_templates_for_platforms`). On-disk role briefs are the exact analogue and are
currently unchecked. New advisory: for each `.drover/roles/<builtin>.md` whose content differs from
this binary's builtin, warn — naming the role and pointing at `drover init --refresh-roles`.

**It is a `WARN`, and that is a design decision, not timidity.** drover cannot distinguish "customized
on purpose" from "predates the upgrade", and customization is a first-class, documented feature
(`README.md:293` "Customize the herd"). Per the doctrine P5 established — **a check that can fire on a
herd which followed drover's own doctrine is not an invariant** — a deliberately customized brief is
compliant, so this can never touch the exit code. The wording must state both possibilities.

---

## 7. Out of scope (YAGNI / deliberate)

- **A `drover verbs` CLI.** Tempting (it would make the inventory load-bearing at runtime and let
  briefs stay short), but the slice already carries an inventory, two test surfaces, a matcher, six
  doctrine edits and a doctor check. Deferred, not rejected.
- **The `task block` notification gap (R8).** `task_unblocked` writes an events row with **no adjacent
  send** (`store.rs:1990-2001`) and `task block` explicitly does not notify the owner
  (`main.rs:1729-1731`), so no agent ever learns its task became claimable or was held. Real, and
  **orthogonal to coverage** — a notification is delivery, not doctrine. Filed as a follow-up.
- **`leave` is unauthenticated and any-target** (`main.rs:1066-1073`: no `check_session`, and the
  positional is the *target*, not a caller) — any caller can archive any agent and delete its session
  token. A latent hole, filed; P6 classifies `leave` operator-only and changes no behaviour.
- **`task pass`/`task fail` have no store-side role check** (`store.rs:1974-1978`, `:2041-2045`): the
  reviewer-only restriction is doctrine, not enforcement. Filed.
- **The GUI allow-list** (`gui/src-tauri/src/main.rs:531-549`) is *not* cross-checked against the
  inventory. It is already double-pinned by tests on both sides, it is a supervisor surface that
  deliberately excludes every agent-identity verb, and one entry (`("up_fresh", &["up","--fresh"])`)
  maps to a **flag**, not a subcommand path — a naive subset assertion fails on day one for no
  coverage gain.
- **Stale line-number citations in code comments** (`main.rs:721-724` cites `herd.rs:505-604` for
  respawn, which now lives at `:1360-1459`). Noted, not fixed.
- **`cli_caps` sync** — measured and dismissed: `cli_caps` is a table of what each *AI-CLI binary*
  supports (`model_flag`/`mcp`/`subagents`, `loadout.rs:237-242`). **No drover subcommand appears in
  it.** P6 touches none of it.
- **`B17`: `ask`'s confirmation contradicts `BRIEF_ASK_LINE`** — `main.rs:2600-2601` says "Keep
  working" while the brief says "WAIT … before compiling further". Pre-existing; flagged, not fixed.

---

## 8. Honest limits

**A green coverage test is a ship-time invariant, not a runtime one.** It proves the *shipped* doctrine
names the verb for the role. It cannot prove the *running* doctrine does, because of §2's second live
defect: `drover init` seeds briefs to disk, plain init never overwrites, and a workspace override
replaces the builtin wholesale. §6.5 is the mitigation and it is an advisory, not a guarantee. The
`BRIEF_*` carriers are the only doctrine that is truly binary-resident — which is exactly why
`BRIEF_DISPATCH_LINE` was written that way, and why any future verb deemed *mandatory* should get a
carrier rather than a markdown line.

**Coverage is reachability, not usage.** No test here shows a model ever runs `drover ask`. That
evidence can only come from `LIVE_RUNTIME=claude ./sim/live.sh`, which has still never been executed
([[p5-live-run-pending]]). P6 makes that run worth more — it would otherwise document a herd whose
workers cannot ask a question — but it does not substitute for it.
