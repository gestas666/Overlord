# E2E-01 results — the first live proving run

**Executed 2026-07-28/29 against v0.19.0 + master `67cdadb`.** Scenario:
`docs/qa-e2e-pong.md`. Four real `claude` agents, driven from the GUI, building Pong.

This is the run that had never happened in nine releases. It found **ten defects**, five of
them HIGH, and every one of them is in drover — not in the artifact the herd produced.

---

## 0. Verdict

**The product works.** The herd completed every task: a playable Pong in a single HTML file
with a game loop, paddle physics, controls, scoring, a scoring test suite, a game shell and a
README — plus the power-up the operator specified, verified present with the exact parameters
given (`every 15s`, `1.5×` paddle width, `10s` duration). The clarification path delivered an
answer and the herd re-planned around it.

**The instrumentation around it is what broke.** The GUI could not be launched by either
documented command; the supervisor spent 9% of the event log poking agents that were working;
a mistyped verb silently added an agent to a live herd; and the orchestrator asked a question
it should never have needed to ask, then did not wait for the answer.

| step | result |
|---|---|
| §2 preconditions P1-P8 | **PASS**, after fixing E2E-01-1 — P7 was blocked by a product defect |
| §4 compose the squad | **PASS** — footer preview matched the spec exactly |
| §5 DEPLOY + C-JOIN | **PASS** — ledger recorded all 3 steps with commands; 4/4 joined |
| §6 clarification (C-ASK) | **PASS with two HIGH findings** — reply delivered and acted on, but see -8/-9 |
| §8 RALLY + RECALL modal | **PASS** — labels matched commands; STAND DOWN executed nothing |
| §9 deliverable | **PASS** — all tasks done; the added element is the one specified |
| §10 stop | **PASS** — `down` closed 4 panes, archived all agents, preserved state |
| §10 restart cycle | **NOT RUN** — run was stopped by the operator before the `up` half |

---

## 1. Findings

Full text, verbatim measurements and repros: `qa-lab/e2e-01-pong/evidence/findings.md`.

| id | sev | what |
|---|---|---|
| E2E-01-1 | **HIGH** | `cargo tauri dev` *and* `cargo tauri build` both fail instantly — the GUI cannot be launched by either documented command |
| E2E-01-7 | **HIGH** | a mistyped subcommand silently joins the herd as a new agent |
| E2E-01-8 | **HIGH** | the orchestrator asked a question and did not wait — the herd built for 4m30s before the answer |
| E2E-01-9 | **HIGH** | every GUI-deployed herd is told "No goal set yet" in the same second the goal IS set |
| E2E-01-10 | **HIGH** | the supervisor nudges working agents — 61 nudge events in a 682-row chronicle |
| E2E-01-3 | MEDIUM | the protocol's own P8 baseline is vacuous (QA-01, reproduced from the other side) |
| E2E-01-4 | MEDIUM | `drover tail --json` does not exist — §12's evidence pack cannot be produced |
| E2E-01-5 | MEDIUM | Deck bay order is a join race, not the composed order; cards move between renders |
| E2E-01-6 | LOW | the supervisor's bay card has no persona art |
| E2E-01-2 | LOW | QUICKSTART.md never mentions the GUI |

### The two that matter most

**E2E-01-9 is structural.** The Deck's DEPLOY chain always runs `up` before `plan` — its own
Order Ledger proves the order. `up` briefs the orchestrator while there is genuinely no goal, so
`BRIEF_NO_GOAL_LINE` fires and tells it to go ask the human; the goal lands milliseconds later.
Three chronicle rows, all at the same second:

```
23:27:55  send      drover → orchestrator: No goal set yet — ask the human to SET one ...
23:27:55  goal_set  drover   Build a playable Pong game in a single HTML file, ...
23:27:55  send      drover → orchestrator: GOAL (plan mode): Build a playable Pong game ...
```

**Every squad deployed from the GUI gets this.** It is why the herd asked "what should we build
at all" instead of asking about the deliberately-ambiguous *"one additional gameplay element"* —
so §6 exercised the reply path for the wrong reason and the planted ambiguity was never surfaced.

**E2E-01-8 contradicts shipped doctrine.** `roles/orchestrator.md` step 6 has said WAIT since
v0.19.0, and P8 shipped `Store::agent_is_awaiting_answer` on the assumption that askers block.
This asker asked at `23:28:04` and was answered at `23:32:34`; in between it published a full
plan, two agents ACKed it, and worker-2 **finished and committed T1**. The decomposition was
authored without the answer it had asked for.

---

## 2. Fixed

| finding | fix | proof |
|---|---|---|
| E2E-01-1 | `tauri.conf.json` `--prefix ../ui` → `ui` (both hooks) | new `launch_command_tests` in `gui/src-tauri/src/main.rs`; **mutation-checked** — reverting the config fails it with the resolved path |
| E2E-01-2 | QUICKSTART now has a GUI section with prerequisites | — |
| E2E-01-6 | `assets/personas/drover.png` + a `"drover"` arm in `personas.rs` | — |
| E2E-01-5 (part) | supervisor lifted out of the Deck bay grid into `Overseer.tsx` | new `overseer.test.tsx`; **mutation-checked** — see below |
| E2E-01-10 | `PolicyConfig::default()` `stale_after_s` 120→300, `nudge_cooldown_s` 90→300, with the measurement in the doc comment | 433 lib tests green at `b856b33` |
| (found while fixing) | `a_cli_installed_only_under_home_is_found_and_not_reported_missing` used the literal name `drover`, so it asserted a precondition it never established and **failed the moment anyone followed the project's own install step**. Now uses a unique probe name. | 12 preflight tests green with `drover` on PATH, at `f3f75b7` |
| E2E-01-9 | the Deck's DEPLOY chain records the goal (`plan`/`create`) BEFORE `up`, and skips the goal step entirely when no objective was typed | order asserted as an order in `deck.test.tsx`; 3 mutants killed (swap the steps back, revert the button preview, drop the empty guard) |
| E2E-01-7 | `verbs::nearest_verb` — a token one edit from any top-level path is refused with "did you mean", naming `drover join <id> --role <role>` as the escape | `tests/cli.rs` asserts the ABSENCE of the agent row; the walk is checked against a reference Levenshtein over the whole inventory × role-name cross product |
| E2E-01-8 | `drover ask` BLOCKS until answered or until `policy.ask_timeout_s` (300s) falls back to `--default`, which is now required unless `--no-wait`; doctrine follows across all seven carriers and `verbs.rs` carries `--default` as a SAFETY flag | the blocking test asserts the process is still running after the answer would have been useful; mutants killed (never block, log the default as `question_answered`) |
| E2E-01-6 / -5 (rest) | `build_arena_dto` partitions the supervisor out of `roster` into `ArenaDto.overseer`, so the HUD flow-graph, roster rail and engine roster lose it too — and the portrait is now the intro splash behind the workspace gate | `dto.rs` tests build a snapshot WITH a supervisor (no fixture had one); mutant killed (copy it out, leave it in the roster); splash checked in a real browser for hit-testing and short-window survival |

### ⚠ The mutation lesson, again

The overseer split landed with **all 164 frontend tests still green — because no fixture
contains a `drover`-class agent**, so the change was invisible to every existing test. The first
replacement assertion queried `.baycard *`, a class that does not exist; it matched nothing,
passed, and **survived the mutation**. Only after re-anchoring to `data-testid="bay-drover"`
(BayCard.tsx:26) did the test kill the mutant. Every assertion in `overseer.test.tsx` was run
against a deliberately broken build before being trusted.

---

## 3. Decided, not yet built — the supervisor is not an agent

**Product call (Albert, 2026-07-29): `drover` should not be an agent at all. It should live in
the arena the way the VOX announcer does.**

The run supplies the evidence. `drover agents` tags every crew member with its runtime and the
supervisor with nothing — it runs no model and spends no tokens. Everything it did was
mechanical policy: publish the goal, staleness nudges, a momentum prod, relay the operator's
reply, reclaim leases. The orchestrator does the reasoning work (decompose, assign, route
reviews, integrate, correct the spec). They are disjoint.

Yet it is registered as an agent row, so it gets a bay, a level, a `STANDARD` loadout badge and
the status **"idle — awaiting task"** — which is true forever, because it never claims a task.
And because bay order is `ORDER BY joined_at` (`store.rs:1043`), the one unit the operator never
composed kept winning the race for BAY 01.

**The pattern to copy is the announcer.** `personas.rs` already reserves `__vox__` /
`__vox_booth__` keys that resolve **before** the workspace manifest, precisely so the console's
own face cannot be repainted by a roster. The supervisor wants the same treatment: arena chrome,
not a roster row.

**Both halves are now built.** `Overseer.tsx` lifts it out of the Deck's bay grid, and
`build_arena_dto` partitions it out of `roster` into `ArenaDto.overseer` — so every consumer that
iterates the roster (the HUD flow-graph, the roster rail, the engine roster) loses it without
doing anything. The split is deliberately in Rust: a client-side filter has to be repeated by
every view, and the first one that forgets puts the supervisor back among the crew.

**And the art carries further than a chip.** `assets/personas/drover.png` (1122×1402) is the
**intro splash** behind the workspace gate — the hooded overseer holding the green city in one
palm is the first thing the app shows, which is exactly the "he is part of the arena by default"
framing rather than a unit you field. The gate card sits in the lower third so it does not land
on the palm, and `persona_image` now resolves bundled art with no workspace, because on a first
run there is no workspace to resolve against and that is precisely the launch that wants it.

---

## 4. What the run did NOT cover

- **§10's restart half.** `down` was verified; `up`-after-`down` and the STALL B′ check were not
  run — the operator stopped the session first.
- **Spend discipline failed.** A 45-minute ceiling was agreed and **the run went ~5 hours**: the
  clock was never enforced, and a blocking question to the operator left the herd running while
  it went unanswered. Any future live run must arm a hard timer that stops the herd at the
  ceiling regardless of whether anyone is watching.
- **One runtime, one platform, one goal.** As §14 already states.

---

## 5. Still open

- **E2E-01-5 (bay order).** `ORDER BY joined_at` is still a join race between the crew, so cards
  can still move between renders — the supervisor no longer wins BAY 01, but the composed order
  is not what the grid shows. Wants the team file's order projected through.
- **E2E-01-4.** `drover tail --json` does not exist, so §12's own evidence pack cannot be
  produced. `drover tail` itself does (it is what proved `question_defaulted` above).
- **E2E-01-3.** The protocol's P8 baseline is vacuous — a brand-new empty workspace prints the
  same seven OKs QA-01 measured on a destroyed database. Wants `integrity_check`.
- **The general case behind E2E-01-7.** A token resembling no verb at all (`drover tsk`) still
  joins silently. That is a detection problem: an agent registered outside the composed roster
  is what `doctor --herd` should notice, as a WARN — a legitimate late `drover cto` is outside it
  too, and a check that fires on a doctrine-compliant herd is not an invariant.
- **`bundle.active` is `false`**, so `cargo tauri build` never produces a distributable `.app`.
- **Spend discipline.** No hard timer stops a live run at its agreed ceiling. `ask` no longer
  blocks forever, which removes one route to the overrun, but not the general one.
