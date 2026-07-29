# Clarification Q&A

Sometimes an agent hits a decision only the human can make. Rather than guess
or stall silently, it asks — then keeps its heartbeat alive while it waits, so
the supervisor never mistakes "waiting for an answer" for "stalled" and nudges
or respawns it out from under its own question.

The other direction costs just as much, and v0.19.0 is where drover learned it:
an exemption that outlives the wait is a herd that has stopped in silence with
every diagnostic reporting health. So "is somebody actually waiting?" is asked
of the state as it is now, not of a question that was once asked.

## The loop

1. **Ask.** An agent that is blocked on an operator-only decision sends a
   `question`-kind message to the supervisor and then blocks on its own
   inbox:

   ```
   drover ask "<question — include a recommended default>" --as <agent-id> --default "<value>"
   ```

   `--as` is self-declared (drover has no ambient caller identity — every
   agent-facing verb takes the caller explicitly). The question is attributed
   to the active backlog item automatically unless overridden with
   `--about <item>`. `--default` records a recommended answer the operator can
   accept as-is.

   `drover ask` BLOCKS until the question is resolved: by the operator's reply,
   or by falling back to `--default` after `policy.ask_timeout_s`. `--default` is
   therefore required unless `--no-wait` is passed.

   It did not always. Until v0.19.0 its last line said *"Keep working — the answer
   arrives on your next `drover receive`"* against seven model-facing carriers
   that all said wait: the two standing brief lines (`herd.rs:BRIEF_ASK_LINE`,
   `herd.rs:BRIEF_NO_GOAL_LINE`) and the five role briefs that teach `ask`
   (`roles/orchestrator.md` and the four P6-amended worker roles). P8 made all
   eight agree — and E2E-01-8 then showed that agreement is not enforcement: the
   live orchestrator asked at 23:28:04, published a full plan, took two ACKs and
   let worker-2 commit T1, and was answered at 23:32:34. An instruction a model
   can decline is not a guarantee, so the wait became the behaviour. An agent that
   believes the CLI keeps working may finish and exit, leaving a question with
   nobody left to receive its answer — one of the ways the dangling questions §3
   and §4 deal with get made. The line is a const in the lib
   (`herd.rs:ASK_WAIT_LINE`) precisely so the CLI's stdout and the doctrine can
   be held to one instruction by test.

2. **Wait, without being nudged.** While an agent is *awaiting an answer* the
   supervisor leaves it alone. That state is one predicate,
   `store.rs:Store::agent_is_awaiting_answer`, and it has **two** clauses, both
   load-bearing: the agent is **active**, and it holds an unanswered `question`
   asked **during its current registration** (`created_at >= joined_at`).

   Four sweeps consult it, and each one is a way the supervisor would otherwise
   act on the silence:

   - `herd.rs:Herder::tick`'s expired-lease arm — the waiting agent's claimed
     task is not reclaimed out from under it;
   - the same tick's stale-agents arm — one `continue` gates all three
     escalations, so it is not nudged, loop-broken, or respawned;
   - the same tick's settle-prod arm — a waiting orchestrator is not told to
     close the goal out;
   - `herd.rs:Herder::momentum_pass` — nor prodded to assign work.

   `drover ask` refreshes the asker's heartbeat on the way out, so an agent that
   has just proved it is alive and is then *expected* to be quiet is not judged
   for the quiet.

   **The exemption clears on three things, not one.** Answering the question is
   the ordinary one (retiring it with `--close`, §4, stamps the same
   `answered_at` and clears it too). It also clears the moment the asker is
   **archived** — an archived agent cannot read an answer — and the moment the
   id is **re-registered** (`drover down` → `drover up`, `drover join`, a
   respawn), because `register_agent_unique` rewrites `joined_at` and the new
   incarnation never asked anything.

   Both of those are v0.19.0. Before it the predicate asked only whether an
   unanswered question *existed*, and an exemption keyed on a fact that has
   drifted from reality never lifts: an archived asker's question held its
   expired lease off reclaim forever (not even `drover down` cleared it), and a
   restarted herd handed every re-registered id a permanent exemption from all
   four sweeps on the strength of a question a process that no longer exists
   asked. Both were live-reproduced, and `doctor --herd` printed `OK:` over the
   top of them.

3. **See it.** Open questions surface everywhere the operator already looks:

   - `drover inbox` — a plain-text `OPEN QUESTIONS` section (with the
     recommended default, when there is one) alongside any `GATES PENDING`. A
     question whose asker is no longer active is marked `⚠ no longer active`
     and carries both ways out (§4). Until v0.19.0 it rendered byte-for-byte
     like an answerable one, so the only way to learn its asker had left was to
     try answering it and read the refusal;
   - `drover inbox --json` — the same questions as JSONL, one object per line.
     The marker is the human arm only: the JSON schema is pinned byte-identical
     so nothing parsing it breaks;
   - `drover doctor --herd` — a `WARN` on a question **nobody is waiting on**:
     its asker is not active, or it predates that asker's current registration.
     That is the same pair of drifted facts §2's predicate now refuses, reported
     per question so the exemption and the report cannot drift apart. It is
     deliberately **silent** while a live asker waits on a question it asked
     itself — that is the state this whole loop exists for, and a check that
     fires on the doctrine-blessed use of `drover ask` is noise — and silent on
     a stopped herd, where `inbox` is the surface;
   - the Command Deck's **QuestionsTray** (`gui/ui/src/components/QuestionsTray.tsx`)
     — a live tray of open questions with an **Accept recommended** shortcut
     (hidden when the question carries no default) and a free-text reply
     field, wired through the existing `ArenaDto.questions` projection;
   - a VOX hail chime the moment a new question lands, so an operator away
     from the screen still notices.

4. **Answer** — or, when nobody can hear it, **retire** it. From the CLI or the
   Deck:

   ```
   drover reply <question-id> "<answer text>"
   drover reply <question-id> --close "<why it is being retired>"
   ```

   Replies are keyed on the **message id** of the question, never on the
   asking agent — so answering question #42 always answers exactly that
   question, even if the same agent has since asked another one. `reply` only
   ever answers an unanswered `question`-kind message addressed to the
   supervisor; it cannot be turned into a way to forge a message to an
   arbitrary agent, and answering an already-answered or foreign-kind message
   is refused by name.

   **BACK-F14 — never stamp an answer that cannot be delivered.** A plain
   `reply` to a question whose asker is not active is refused inside the same
   transaction that would have stamped it, so the question stays open. The
   refusal names both ways out, and in the order that cannot destroy work:

   - **rejoin first.** `drover join <asker>` (or `drover up`) brings the id
     back, and the answer is then delivered and threaded normally — the
     question was never dead, only undeliverable;
   - **`--close` second, because it is the destructive one.** It stamps the
     question resolved, records the text as the *reason* rather than an answer,
     logs `question_closed` (never `question_answered` — the chronicle must not
     claim a delivery that did not happen) and **delivers nothing**.

   `--close` is a flag and never automatic, and that is a safety property: the
   Deck's QuestionsTray shells `drover reply` flagless, so an automatic close
   would turn today's loud, correct failure into a green "fired" with the answer
   silently undelivered.

   Closing is reachable on an asker that is **still running**, and it does not
   leave one hanging: `receive --wait` returns on unread mail and never observes
   `answered_at`, so a silent close would strand the asker on the wait its own
   brief mandates while its now-unexempted lease was reclaimed. The close
   therefore sends a live asker a `system` notice, threaded on the question,
   saying plainly that no answer is coming. Whether that notice went out is
   decided under the same write lock as the close and is what `drover reply
   --close` prints — never a re-read of our own, which would describe a delivery
   the store did not make.

5. **Resume.** The answer is delivered as an ordinary reply on the asking
   agent's message bus. Nothing wakes it up out of band — the same
   `drover receive <agent-id> --wait` it was already blocked on returns as soon
   as the reply lands, and the tick exemption lifts, so the agent simply
   resumes where it left off. A `--close` reaches it the same way and on the
   same bus: the notice is what returns the wait, and the exemption lifts with
   it — but the agent is resuming on its own judgement, not on an answer, and
   the notice says so.

## Notes

- A question's backlog item lives in the same `messages.task_id` column every
  other message uses — there is no separate `item_id` column. Only the
  recommended answer (`answer_default`) is new, and it is additive, nullable,
  and read-only-projected like every other P4 column: a database opened by an
  older build degrades to `NULL AS answer_default` instead of failing to open.
- One question, one answer. Prefer a sensible `--default` over asking at all;
  if another decision comes up, ask again rather than overloading one
  question.
- Answering and closing share the one `answered_at` latch, so a resolved
  question is out of `inbox`, out of the tray and out of the exemption either
  way. What they must never share is a *claim*: `reply` refuses an already
  resolved question as "answered **or** closed" rather than "already answered",
  because a `--close` explicitly did not deliver anything, and the two write
  different events.
