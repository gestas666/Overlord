# QA scenario E2E-01 — build Pong with a 4-agent herd, driven entirely from the GUI

**Type:** end-to-end acceptance, manual, real agents, real spend
**Subject:** drover v0.19.0 and drover-gui, as a *product* rather than as a library
**Owner:** QA analyst · **Duration:** ~90 min hands-on, plus herd runtime
**Closes:** `docs/qa.md` QA-11 (no desktop E2E exists) and, in substance, the live proving run
that has never executed in nine releases.

---

## 0. Read this before you book the time

Every automated test drover has proves that its *parts* behave. **Not one of them has ever
watched drover do its job.** 844 tests, and zero of them start an agent. This scenario is the
first test where the subject is the product: four real AI CLI agents, spawned unattended with
`--dangerously-skip-permissions`, on the operator's money, coordinating through drover to ship
something a human can then play.

Two consequences you must accept before starting:

- **It costs money.** Four agents, one small game, review cycles. Budget for a real session and
  agree the ceiling with the owner before you launch.
- **A failure here is worth more than a pass.** Do not "help" the herd past a stall. If it
  stalls, that is the result — capture it and stop. The single most valuable outcome of this
  scenario is a reproducible silent stall, because that is the property v0.19.0 claims to have
  fixed.

---

## 1. The mission

> **Goal text to enter in the UI, verbatim:**
>
> `Build a playable Pong game in a single HTML file, plus one additional gameplay element beyond classic Pong. Include a test for the scoring logic.`

**"One additional gameplay element" is deliberately under-specified, and that is a test, not an
oversight.** drover's doctrine tells the orchestrator to ask the operator when a goal is
ambiguous rather than invent an answer (`herd.rs:BRIEF_ASK_LINE`, and `roles/orchestrator.md`
step 6, which since v0.19.0 says to WAIT for the reply). So this goal exercises the whole
clarification path — `drover ask` → the Deck's QuestionsTray → your reply → delivery back to a
blocked agent — which is P4d's feature and half of P8's.

**Checkpoint C-ASK (§6):** if no question arrives and an agent simply invents an element and
starts building it, **that is a finding**, not a convenience. Record it and continue.

If you need the reply path exercised regardless (e.g. the herd never asks), re-run with the
scripted variant: append `Ask me which element to add before building it.` to the goal.

---

## 2. Preconditions

Work through these in order. Each one has cost you a session before.

| # | precondition | check | why |
|---|---|---|---|
| P1 | `drover` on `PATH` | `drover --version` → `drover 0.19.0` | agents shell bare `drover`. Without it `up` refuses in ~0.55 s. **That refusal is a PASS of the preflight** — install with `cargo install --path .` and continue |
| P2 | `claude` on `PATH` | `claude --version` | the runtime the agents run on |
| P3 | herdr reachable | `herdr status` | the pane host; `up` boots the server if down |
| P4 | a **fresh git repo** as the workspace | `git init pong-qa && cd pong-qa && git commit --allow-empty -m init` | worktree isolation needs a repo; without one drover falls back to a shared tree and warns |
| P5 | workspace initialised | `drover init` | creates `.drover/` |
| P6 | roles current | `drover init --refresh-roles` | v0.19.0 amended three role briefs; without this `doctor` reports `brief_drift` and the agents run the old doctrine |
| P7 | GUI launches | `cd gui/src-tauri && cargo tauri dev` | **Do not use `cargo run`.** A debug build loads the vite dev server and embeds no frontend; without vite you get a blank window. Since v0.19.0 it refuses with a message instead — if you see that refusal, use `cargo tauri dev` |
| P8 | baseline health | `drover doctor` then `drover doctor --herd` | must be clean **before** you start, or you cannot attribute anything you see later |

Record `drover --version`, `claude --version` and the workspace path in the evidence pack.

---

## 3. What you are allowed to touch

**Everything in this scenario is done through the GUI** except the preconditions above and the
read-only CLI checks the steps explicitly name. That constraint is the point: the GUI is the
surface that has never been end-to-end tested.

If you find yourself reaching for the CLI to make something work, **stop and record it** — you
have found a gap in the UI, which is exactly what this scenario is for.

---

## 4. Step 1 — Compose the squad (GUI)

| | |
|---|---|
| **Action** | Open the app → press `4` for **DECK** → click **COMPOSE** → set grid to **4** → fill the four slots: `orchestrator`, `worker`, `worker`, `reviewer` → name the team `pong-squad` → paste the §1 goal into OBJECTIVE → leave mode on **PLAN** |
| **Expected** | Four slots show LOCKED with role art. The footer command preview reads `teams::save_team · drover up --team pong-squad · plan`. The DEPLOY button reads **DEPLOY SQUAD · 4 FIELDED** |
| **Evidence** | Screenshot of the composed grid before deploying |
| **Fail if** | The grid will not accept 4; the preview names a different team or mode; DEPLOY is enabled with an empty objective |

**Note the ids drover will assign.** A role used once keeps its own name; a repeated role is
suffixed. So this squad becomes `orchestrator`, `worker-1`, `worker-2`, `reviewer` — the same
four as the built-in `dev` preset. Write them down; every later step refers to them.

---

## 5. Step 2 — Deploy, and watch the chain (GUI)

DEPLOY is not one command. It is four, in order, and each can fail independently:

1. an overwrite guard if `pong-squad` already exists (browser confirm)
2. `teams::save_team pong-squad` — in-process writer, no DB handle
3. `drover up --team pong-squad` — **long**, tens of seconds, spawns panes
4. `drover plan "<goal>"` — the goal, in PLAN mode

| | |
|---|---|
| **Action** | Click **DEPLOY SQUAD**. Do not touch anything until the pending state clears |
| **Expected** | The Order Ledger records a row per step, each with its command. The herd banner reports how many agents **joined** — not how many were requested |
| **Evidence** | Order Ledger screenshot; the `up` banner text verbatim |
| **Fail if** | Any step fails silently (a red toast with no ledger row, or a ledger row with no detail); the banner claims 4 agents when fewer joined; DEPLOY appears to succeed while `drover agents` shows nothing |

**C-JOIN:** in a terminal, `drover agents`. All four ids must be `active`. If fewer joined, the
banner must have said so and exited non-zero — **check that it did**; a green banner over a
partial herd is a P7 regression and a HIGH finding.

---

## 6. Step 3 — The clarification path

This is the most valuable ten minutes of the scenario.

| | |
|---|---|
| **Action** | Watch the Deck. The orchestrator should hit the ambiguity in "one additional gameplay element" and ask |
| **Expected** | A question appears in the **QuestionsTray**, naming the asker and quoting the question. The asker then goes quiet — it is blocked on `drover receive <it> --wait`, which is what its brief now tells it to do |
| **Evidence** | Screenshot of the tray with the question; `drover inbox` output |
| **Fail if** | **C-ASK:** no question arrives and an element is invented and built anyway — record as a finding against the doctrine. Or: a question arrives but the asker keeps working (contradicts the v0.19.0 wait line) |

**Then answer it, from the UI:**

| | |
|---|---|
| **Action** | Type the reply in the tray — choose one element and be specific, e.g. `Add a power-up: a small block that appears mid-court every 15s and widens the paddle that hits it for 10 seconds.` → send |
| **Expected** | The tray empties. The asker wakes **within one poll** and continues. The chronicle shows the answer |
| **Evidence** | Tray before/after; the asker's pane showing it received the answer |
| **Fail if** | The reply reports success but the agent never wakes (that is the stall P8 fixed — a HIGH finding); the question stays in the tray after a successful reply; the answer is delivered to the wrong agent |

⚠ **Known trap, expected behaviour:** `drover reply` takes no actor, so any agent could in
principle answer a question meant for you (`docs/qa.md` QA-06, open). If a question disappears
without you answering it, that is that defect and it is worth capturing.

---

## 7. Step 4 — Watch the work, and watch for silence

Let the herd run. Your job is to observe, and to check at intervals rather than continuously.

**Every ~10 minutes, run the checkpoint:**

```bash
drover doctor --herd      # must stay clean
drover herd --once        # what the supervisor sees
drover tail | tail -30    # the chronicle
```

| watch for | expected | finding if |
|---|---|---|
| A task becomes ready and its assignee is told | v0.19.0 messages a pinned assignee the moment its task readies | an agent sits idle while its task is `queued` and ready — **that is STALL A and it is a CRITICAL regression** |
| A worker asks and blocks | it is exempt from nudging while it waits | the supervisor nudges or respawns an agent that is legitimately waiting on an answer |
| Review flow | worker → `review` → reviewer passes or fails with a reason | a task sits in `review` with no reviewer action and no alert |
| Lease expiry | a dropped task returns to `queued` within 15 min | a task stays `claimed` by a dead agent forever |
| `doctor --herd` | 7 OK lines | any WARN — record it with the full output, it is the surface that is supposed to speak |

⚠ **Known trap, QA-20:** doctrine tells agents to run `drover receive <id> --wait`, whose
default timeout is 3600 s, while some host CLIs kill a command at 120 s. If you see agents
exiting with empty output and then stopping, capture it — that is the timeout collision, not an
agent being lazy.

⚠ **QA-21 does not apply at four agents.** The QuestionsTray-over-row-two defect needs a fifth
agent to create a second Deck row. If you re-run this scenario with the `full` preset (5 agents),
**expect it**, and confirm it.

---

## 8. Step 5 — Steer once, through the UI

Do this even if the herd is healthy: an untested write path is the point.

| | |
|---|---|
| **Action** | On the Deck's COMMAND mode, pick the least-busy agent and fire one **reversible** order — RALLY (nudge) |
| **Expected** | The Order Ledger records `RALLY · fired` with the exact `drover nudge <id>` command. The agent's pane receives the nudge |
| **Fail if** | The ledger claims success while nothing reaches the pane; the label does not match the command it ran |

| | |
|---|---|
| **Action** | Now open an **irreversible** order — RECALL — and read the confirm modal. **Then cancel it** |
| **Expected** | The modal names the consequence in plain words and shows the exact command (`drover leave <id>`). STAND DOWN dismisses it with nothing executed |
| **Fail if** | The modal is missing, vague, or names a command different from what the button runs; cancelling still executes |

---

## 9. Step 6 — Accept the deliverable

The herd is done when the orchestrator declares the goal complete.

| | |
|---|---|
| **Action** | When the objective bar shows the goal met, click **COMPLETE** (`drover goal done`) |
| **Expected** | The ceremony fires; the chronicle records completion |

**Then QA the artifact itself — in a browser:**

```bash
git -C <workspace> log --oneline        # the work is committed
open <the produced .html file>          # or serve it and open localhost
```

Acceptance criteria for the game:

- [ ] Pong is **playable** — a paddle responds to input, the ball moves and bounces, a miss scores
- [ ] **Exactly one** additional element exists, and it is the one **you specified in your reply** — not one the herd invented after asking
- [ ] A test for the scoring logic exists and passes
- [ ] The work is committed on a branch, and the orchestrator integrated it — workers did not
      merge their own work (that is drover's core doctrine)

**Fail if** the element built is not the one you asked for. That is the clarification path
delivering an answer nobody acted on, and it is a HIGH finding.

---

## 10. Step 7 — Stop the herd

| | |
|---|---|
| **Action** | `drover down` |
| **Expected** | Every pane closes, every agent archives, claimed tasks are released, and **it reports any unanswered questions it is leaving behind** (v0.19.0). State is preserved |
| **Action** | `drover up --team pong-squad` again |
| **Expected** | The mission resumes: same ids, state intact |
| **Fail if** | `down` claims success while panes survive; `up` after `down` produces a herd that is exempt from supervision because a question carried across (that is STALL B′ and v0.19.0 claims to have fixed it — check `drover doctor --herd`) |

Finish with `drover down`.

---

## 11. Exit criteria

**PASS requires all of:**

1. Four agents joined, reported honestly, and were visible in the GUI.
2. The ambiguity produced a question, your reply reached the asker, and the asker acted on it.
3. A playable Pong with the specified additional element and a passing scoring test.
4. `doctor --herd` clean at every checkpoint, or every WARN explained by a recorded action.
5. **No silent stall.** Every period where nothing happened had a visible, attributable cause.
6. Every GUI order matched the command it claimed to run.

**Any of these is an automatic FAIL, recorded and reported:**

- An agent idle with a ready task assigned to it.
- A question answered successfully whose asker never woke.
- A green GUI order that did not execute.
- `doctor --herd` reporting all-OK while the herd is provably stuck.

---

## 12. Evidence pack

Deliver a folder containing:

- versions (`drover`, `claude`, herdr), workspace path, start/end timestamps
- the composed-squad screenshot and the `up` banner text
- Order Ledger screenshots at deploy, at the RALLY, at the cancelled RECALL
- QuestionsTray before/after the reply, plus `drover inbox` at both points
- every `doctor --herd` checkpoint, verbatim
- `drover tail --json > chronicle.jsonl` for the whole session
- the produced game file, and a screenshot or clip of it being played
- **actual spend**

---

## 13. Defect template

```
ID:          E2E-01-<n>
Severity:    CRITICAL | HIGH | MEDIUM | LOW
Surface:     GUI Deck | CLI | supervisor | doctrine | artifact
What:        one sentence
Measured:    the value/output you saw, verbatim — not a paraphrase
Expected:    and where that expectation comes from (doc, brief, CHANGELOG line)
Repro:       numbered, from `drover init`
Evidence:    file names in the pack
```

---

## 14. What this scenario does NOT cover

- **One runtime.** `claude` only. Codex/Gemini paths are untested by this.
- **One platform.** Whatever the analyst runs. CI is Linux; development is macOS.
- **Not a load test.** Four agents, one small goal. Nothing here says anything about 10 agents
  or a 200-task backlog — and `Snapshot::load` is measured to cross the 25 ms poll at ~15k tasks
  (`docs/qa.md` QA-14).
- **Not a security test.** The agents run with `--dangerously-skip-permissions` by design.
- **It proves the happy path plus whatever broke.** It is not a substitute for the unit and CLI
  coverage gaps in `docs/qa.md` — it is the layer above them, and the only one that has ever
  watched drover work.
