# Clarification Q&A

Sometimes an agent hits a decision only the human can make. Rather than guess
or stall silently, it asks — then keeps its heartbeat alive while it waits, so
the supervisor never mistakes "waiting for an answer" for "stalled" and nudges
or respawns it out from under its own question.

## The loop

1. **Ask.** An agent that is blocked on an operator-only decision sends a
   `question`-kind message to the supervisor and then blocks on its own
   inbox:

   ```
   drover ask "<question — include a recommended default>" --as <agent-id> [--default "<value>"]
   drover receive <agent-id> --wait
   ```

   `--as` is self-declared (drover has no ambient caller identity — every
   agent-facing verb takes the caller explicitly). The question is attributed
   to the active backlog item automatically unless overridden with
   `--about <item>`. `--default` records a recommended answer the operator can
   accept as-is.

2. **Wait, without being nudged.** While an agent has an open (unanswered)
   question outstanding, drover's tick exempts it from the stale/nudge and
   momentum-prod sweeps — `drover ask` refreshes its heartbeat on the way out,
   and the exemption keeps it from being flagged, nudged, or respawned for
   doing exactly what the brief told it to do. The exemption clears the moment
   the question is answered.

3. **See it.** Open questions surface everywhere the operator already looks:

   - `drover inbox` — a plain-text `OPEN QUESTIONS` section (with the
     recommended default, when there is one) alongside any `GATES PENDING`;
   - `drover inbox --json` — the same questions as JSONL, one object per line;
   - the Command Deck's **QuestionsTray** (`gui/ui/src/components/QuestionsTray.tsx`)
     — a live tray of open questions with an **Accept recommended** shortcut
     (hidden when the question carries no default) and a free-text reply
     field, wired through the existing `ArenaDto.questions` projection;
   - a VOX hail chime the moment a new question lands, so an operator away
     from the screen still notices.

4. **Answer.** From the CLI or the Deck:

   ```
   drover reply <question-id> "<answer text>"
   ```

   Replies are keyed on the **message id** of the question, never on the
   asking agent — so answering question #42 always answers exactly that
   question, even if the same agent has since asked another one. `reply` only
   ever answers an unanswered `question`-kind message addressed to the
   supervisor; it cannot be turned into a way to forge a message to an
   arbitrary agent, and answering an already-answered or foreign-kind message
   is refused by name.

5. **Resume.** The answer is delivered as an ordinary reply on the asking
   agent's message bus. Nothing wakes it up out of band — the same
   `drover receive <agent-id> --wait` it was already blocked on returns as soon
   as the reply lands, and the tick exemption lifts, so the agent simply
   resumes where it left off.

## Notes

- A question's backlog item lives in the same `messages.task_id` column every
  other message uses — there is no separate `item_id` column. Only the
  recommended answer (`answer_default`) is new, and it is additive, nullable,
  and read-only-projected like every other P4 column: a database opened by an
  older build degrades to `NULL AS answer_default` instead of failing to open.
- One question, one answer. Prefer a sensible `--default` over asking at all;
  if another decision comes up, ask again rather than overloading one
  question.
