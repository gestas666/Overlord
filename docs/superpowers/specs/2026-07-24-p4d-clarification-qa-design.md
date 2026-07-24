# P4d — Clarification Q&A — Design

- **Slice:** P4d (follows P4c dispatch & gate GUI surface, v0.12.0)
- **Target version:** v0.13.0
- **Date:** 2026-07-24
- **Status:** DESIGN — approved in brainstorm, pending spec review → plan
- **Grounding:** 5-reader + synth workflow (`wf_ed84565c-0e1`); GUI feel decided live via the visual companion (Blend of Direction A/B).

---

## 1. Problem

When the orchestrator compiles a backlog item into a task DAG (P4b-1), a genuinely
load-bearing ambiguity in the item body forces a choice: **guess** (and risk building the
wrong plan) or **ask the human**. Today there is no doctrine telling it to ask-and-wait, and
— worse — if it did wait, the supervisor tick would corrupt it. This slice makes the
orchestrator able to **pause the compile, ask a clarifying question, and resume on the
answer**, and surfaces the pending question on the Command Deck.

This is drover's "steering is non-negotiable" thesis (see `p4-intent-decisions`) realized at
the compile step — the differentiator that separates drover from fire-and-forget agent
runners.

## 2. The core reframe (why this slice is small)

**The "pause" is emergent, not a new engine state.** The orchestrator is a persistent Claude
CLI looping on `drover receive <id> --wait` (`roles/orchestrator.md` step 5). "Pause the
compile" = block on that existing receive. "Resume" = the threaded answer wakes it, rendered
with the `↳ in reply to #id` quote (`main.rs:1291-1307`). The compile lives in the agent's
cognition, **not** in Rust. Therefore: no new backlog `Status`, no dispatch/gate machinery,
no resume verb.

### Already built (reused verbatim — P4a)
- **Full ask/answer lifecycle:** `drover ask` (`cmd_ask`, `main.rs:2383-2449`) → `KIND_QUESTION`
  message to `SUPERVISOR_ID` + `question_asked` event; `drover inbox` (`cmd_inbox` →
  `store.questions_for_supervisor`, `store.rs:1151-1165`, scoped `answered_at IS NULL AND
  kind=question`); `drover reply` (`cmd_reply` → `store.answer_question`, `store.rs:1030-1074`).
- **Terminal-once, two-operator-safe answer:** `answer_question` is one `BEGIN IMMEDIATE` tx
  doing a CAS `UPDATE messages SET answered_at=now WHERE id=? AND answered_at IS NULL`
  (`store.rs:1033`), then delivers the answer as a threaded `KIND_SYSTEM` message
  (`reply_to = question.id`) and logs `question_answered`. `answered_at` is an additive column
  (`store.rs:281`), built by P4a explicitly "so P4b's clarification round needs no rewiring."
- **The item cannot re-advance mid-compile:** `advance_backlog` returns `Idle` while
  `goal_done_at` is None (`herd/backlog.rs:253-254`); `start_next_pending` is blocked while
  `goal_live_unfinished` (`:278-284`) — all under the single backlog guard (D9).
- **Live-pane waiter cannot be respawned:** respawn requires a *dead* pane (`herd.rs:766-768`);
  an orchestrator blocked on `receive --wait` has a live pane → no context-loss-by-respawn.
- **Item↔message link plumbing exists unused:** `send_message`/`insert_message` accept
  `task_id: Option<&str>` (`store.rs:938,963`); `cmd_ask` hardcodes `None` (`main.rs:2442`).
- **GUI read path is additive-ready:** `Snapshot::load` degrades-to-empty on store error
  (DSURF-N05 pattern); `GatesTray.tsx:7` explicitly notes the `.psec` seam "so a future
  questions tray can sit beside it."

## 3. Decisions (locked)

The three engine-shape questions have architecturally-forced answers (called during brainstorm
per the delegated-design rule); the GUI feel was chosen visually.

| # | Decision | Choice | Rationale |
|---|----------|--------|-----------|
| D1 | Resume trigger | **Auto-resume** | The threaded answer waking `receive --wait` *is* the resume; zero engine code. Respawn can't hit a live-pane waiter and the open-question exemption keeps it alive, so a re-brief path is YAGNI. |
| D2 | Blocking scope | **Item-level, advisory** | Single-Active + goal-live freeze already gives "nothing else starts." A new `Status` would break `check_field_phases` (only `Active` carries `started_goal_at`, `backlog.rs:216`). Clarification stays OUT of the backlog state machine. |
| D3 | Question shape | **Free-form answer text + ONE optional recommended-default scalar** | The question and the operator's answer are free-form (existing `content`) — no option-list schema, no pick-one reply verb. The orchestrator MAY pass one optional `--default "<value>"` so the operator sees the recommended value and can one-click it (backs the green pill + D6 honestly). A single nullable scalar is not an options schema. |
| D4 | GUI surface | **QuestionsTray on the Command Deck (Blend visual)** | Reuses the exact gates pattern on the write-capable Deck; its own id-bearing DTO avoids the P4c `AlertDto.agent` misnavigation trap. Explicitly NOT `SystemAlerts`. |
| D5 | Reply-key | **Message id, never agent** | Direct fix for the P4c click-misnavigation lesson. |
| D6 | Accept-recommended | **Keep, backed by the `--default` scalar (D3)** | When the question carries a recommended default, one click posts that value **verbatim** as the reply. When no default was set, the button is hidden and only **Transmit reply** (free text) is shown — never parse a value out of prose. |

## 4. Genuinely-new work

### 4a. Doctrine reword — *the core behavioral change*
Without this the orchestrator either never asks or asks and barrels ahead on a guess.

- **`herd.rs:220` `BRIEF_ASK_LINE`** (rendered into every orchestrator brief at
  `brief_orchestrator`, `herd.rs:278`): reword from the passive "the answer lands in your
  inbox" to signal that **blocking is allowed and expected**: *"Blocked on a decision only the
  human can make? `drover ask "<question incl. a recommended default>" --as <you>`, then wait
  for the reply on `drover receive <you> --wait` before compiling further."* One line.
- **`src/roles/orchestrator.md` mission loop:** add an explicit **ask → wait → resume** beat:
  when a decision is genuinely load-bearing and cannot be safely defaulted, `drover ask` (phrase
  the recommended default in the prose AND, when it has a lean, pass it as `--default "<value>"`
  so the operator can one-click Accept), then return to `receive --wait` and **do not proceed**
  until the answer arrives; otherwise pick a sensible default and note the assumption.
  **One question, one answer — re-ask for more** (a `KIND_QUESTION` is terminal-once; the agent
  must not wait forever on an already-answered thread).

### 4b. Stale/nudge exemption — *the correctness fix*
`cmd_ask`'s `touch_agent` (`main.rs:2432`) refreshes `last_seen` only **once** at ask time,
buying one `stale_after_ms` window (default 120s). If the human answers slower than that, the
paused orchestrator is flagged by `stale_agents` (`store.rs:875`) and the tick's stale loop
(`herd.rs:742-835`) injects a nudge into the CLI blocked on `receive --wait` (`host.inject`,
`herd.rs:825`), potentially corrupting its input, plus a `loop_break_check` risk (`herd.rs:794`).

- **New store query:** `pub fn agent_has_open_question(&self, agent_id: &str) -> Result<bool>`
  near `questions_for_supervisor` (`store.rs:1151-1165`) =
  `SELECT EXISTS(SELECT 1 FROM messages WHERE from_agent=?1 AND answered_at IS NULL AND
  kind=KIND_QUESTION)`. Derived from the existing `answered_at` latch — no new column, no meta.
- **Guard at the top of the stale loop** (`herd.rs:743`, immediately after `for agent in stale {`):
  `if store.agent_has_open_question(&agent.id).unwrap_or(false) { continue; }` — skips both the
  nudge injection and the loop-break for a legitimately-waiting agent.
- **Same exemption on the prod passes:** guard the settle-prod block (`herd.rs:861-916`, "close
  the goal out") and `momentum_pass` (`herd.rs:1004+`, bottleneck prod) with
  `agent_has_open_question` for the target orchestrator.

Scope the exemption to **nudge / loop-break / prod paths only** — never to reclaim/settle
correctness. An unanswered question is itself the operator's signal to intervene if the agent
is genuinely stuck.

### 4c. Item scoping + recommended-default (additive message columns)
So a question records which backlog item triggered it and its optional recommended answer.
- Two additive columns, both nullable, via `ensure_column` (parallel to P4a's `answered_at`):
  **`messages.item_id TEXT`** (the triggering backlog item — prefer a dedicated column over
  overloading `task_id`, whose meaning is "the task this KIND_TASK_ASSIGNED concerns") and
  **`messages.answer_default TEXT`** (the orchestrator's recommended answer, for the pill + D6).
- **`cmd_ask` (`main.rs:2442`)** looks up `META_ACTIVE_ITEM` (`herd.rs:59`) and records it as
  `item_id` (or accepts an explicit `--about <item-id>` flag); a new optional **`--default
  "<value>"`** flag records `answer_default`. Both read back on the `MessageRecord`/`QuestionDto`.

### 4d. GUI — QuestionsTray (Blend)
- **`snapshot.rs`:** `Snapshot.questions: Vec<MessageRecord> =
  store.questions_for_supervisor().unwrap_or_default()` — same degrade-to-empty (DSURF-N05) as
  gates.
- **`gui/src-tauri/src/dto.rs`:** `QuestionDto { id: i64, from_agent, text, ago: String,
  item_id: Option<String>, default_answer: Option<String> }` + `ArenaDto.questions` (mirror the
  gates block, `:585-593`; struct `:445-462`). `id` MUST be `MessageRecord.id` (the reply key).
- **`gui/ui/src/components/QuestionsTray.tsx` (new):** reads `useGui(s => s.arena?.questions)`,
  placed on the Deck `.dock` **above** `GatesTray` (`Deck.tsx:135-138`). Empty → renders
  nothing (no idle clutter, mirrors `GatesTray`). Visual = the locked Blend:
  - real asking-agent **persona portrait** (`personas[class]` store cache — the existing art
    pipeline, e.g. orchestrator → `overlord`), amber signal ring, `SIGNAL` tag, signal waveform;
  - question text; green **recommended-default** pill (`default_answer`, shown only when present);
    cyan dashed **item chip** (`item_id`, when present); mono message id;
  - **Transmit reply** (opens the inline reply field, deck `TextEntry` idiom) and **Accept
    recommended** (one-click: posts `default_answer` verbatim; hidden when `default_answer` is None);
  - a **VOX** cue badge; when a new question lands, ride the P3d announcer for a short chime.
- **`reply` herd-action:** wired through Deck `fire`/`onOrder` (`Deck.tsx:82-100`), targeting the
  **message id** (never agent). New `ActionDef` in `lib/actions.ts`; shells out to `drover reply
  <msg-id> "<answer>"` on the existing D3 write pathway (no new Tauri command, no optimistic
  mutation — rely on the watcher, N04).
- **TS types:** `Question` interface + `Arena.questions` in `types.ts` (next to `Gate`/`gates`).
- **Chronicle labels:** map `question_asked` / `question_answered` in `verb_of` (`dto.rs:32-45`)
  and `event_label` / `event_severity` (`snapshot.rs:146-171`) to real verbs + colors instead of
  the dim PULSE fallback.

## 5. End-to-end flow
1. **Ambiguity.** Mid-decomposition the orchestrator identifies a load-bearing ambiguity it
   cannot safely default and runs `drover ask "<q + recommended default>" --as <orch>
   [--default "<value>"]` (records `item_id` = active item, `answer_default` = the value).
   `cmd_ask` sends `KIND_QUESTION`, logs `question_asked`, `touch_agent` stamps `last_seen`.
2. **Block.** Per the new doctrine it returns to `receive --wait` and holds; pane stays live.
3. **Tick leaves it alone.** `advance_backlog` returns `Idle` (item frozen); the new
   `agent_has_open_question` exemption keeps it un-nudged and un-nagged past the grace window.
4. **Operator answers.** `drover inbox` lists it OR the Deck QuestionsTray renders it; operator
   runs `drover reply <msg-id> "<answer>"` or clicks **Transmit reply** / **Accept recommended**.
   `answer_question` CAS-stamps `answered_at` once, delivers the threaded answer.
5. **Auto-resume.** The threaded answer wakes the blocked `receive --wait`; `answered_at` flips
   true so the exemption releases (normal nudging resumes if it now genuinely stalls). The
   orchestrator incorporates the answer, finishes the DAG (`drover task create …`), eventually
   `drover goal done`; the normal settle-then-start pass runs unchanged.

## 6. Out of scope (YAGNI)
- No new backlog `Status` variant (`clarifying`/`blocked`/`awaiting`) — breaks
  `check_field_phases` and forces lockstep edits for zero new capability.
- No `dispatch_disposition` "Clarify" branch / gate-style meta marker — that pauses a *pooled
  task*; this pauses the *orchestrator's own compile*, which never flows through the dispatch pass.
- No structured multiple-choice option schema — free-form + prose default.
- No multi-turn "round" object (no round id, conversation grouping, re-open, "needs more info").
  Each follow-up is a fresh `KIND_QUESTION`; the `reply_to` chain already renders threading.
- No operator→agent questions — channel stays agent-asks / operator-answers.
- No auto-timeout / force-release of a never-answered question — `drover backlog release` +
  operator judgment cover the stranded case.
- No re-brief-on-answer / respawn-recovery path — auto-resume via the live receive loop suffices.
- **ObjectiveBoard hold-for-clarification badge → deferred to the next slice (dep-render).**

## 7. Risks (from grounding)
- **Tick re-advance:** safe by construction — `advance_backlog` runs under the D9 guard and
  returns `Idle` while `goal_done_at` is None; the only new code touches nudge/prod passes, not
  the advance pass. *(The invariant must be preserved — no exemption in the advance path.)*
- **Stale-window gap:** `touch_agent` alone is insufficient for slow answers — **the
  `agent_has_open_question` exemption is the load-bearing fix.** *(Must-have, not optional.)*
- **Two-operator answer race:** already safe — `answer_question` CAS on `answered_at IS NULL`;
  a CLI `reply` and a GUI tray click racing → exactly one wins, the exemption releases atomically.
- **Answer-to-departed-asker:** `require_active_agent(from_agent)` runs inside the answer tx
  (`store.rs:1050`); if the orchestrator died between ask and reply the answer aborts and the
  question stays open (BACK-F14). Correct, but the tray must surface the refusal gracefully.
- **Terminal-once follow-ups:** `answered_at` is set once; a genuine multi-turn clarification
  must issue a NEW `drover ask`. **Doctrine must state this explicitly** or the agent may wait
  forever on an already-answered thread.
- **GUI stale read-only handle:** a long-lived read-only DB handle opened before the
  `answered_at` migration reads it as None (`store.rs:105-117`) → a tray could show a stale
  "unanswered". Ensure the watcher's `Store` handle post-dates the migration.
- **Exemption masking a stuck agent:** `agent_has_open_question` suppresses nudge+prod globally
  for that agent while any question is open. Accepted: an unanswered question is the operator's
  signal to intervene. Keep the exemption off reclaim/settle correctness paths.

## 8. Acceptance criteria
- Orchestrator brief + `roles/orchestrator.md` instruct ask → block-wait → resume, prefer-a-
  default, and one-question-one-answer.
- A waiting orchestrator (open question, past the stale window) is **not** nudged, loop-broken,
  settle-prodded, or momentum-prodded; a **test** proves `agent_has_open_question` gates all four.
- The active backlog item does not re-advance and no new item starts while a question is open
  (existing behavior — regression test).
- Answering (CLI `reply` or tray) auto-resumes; two racing answers → exactly one wins.
- A question records its `item_id` and (optional) `answer_default`; the tray renders asker
  portrait, text, item chip, message id, and the recommended-default pill **only when
  `answer_default` is set**; **Transmit reply** posts free text and **Accept recommended** posts
  `answer_default` verbatim (hidden when unset) — both keyed on message id; empty → tray renders
  nothing.
- `question_asked` / `question_answered` show real chronicle verbs; a VOX cue fires on a new
  question.
- `./gate.sh` GREEN (drover lib + CLI + telemetry + bin; gui crate; vitest; clippy `-D warnings`
  + fmt both crates; tsc + vite build). **Gate the version-bump commit BEFORE merging** (the
  P4c lesson).

## 9. Test plan (TDD tasks — for the plan)
1. `agent_has_open_question` returns true iff an unanswered `KIND_QUESTION` from that agent exists.
2. Stale loop `continue`s for an agent with an open question (no `host.inject`, no loop-break).
3. Settle-prod and momentum-pass both skip a target with an open question.
4. `messages.item_id` + `messages.answer_default` migrations are additive + idempotent; `cmd_ask`
   records the active item and the optional `--default` value.
5. `Snapshot.questions` degrades to empty on store error (DSURF-N05).
6. `build_arena_dto` maps `MessageRecord` → `QuestionDto` with `id == message id` and passes
   `item_id` / `default_answer` through.
7. `QuestionsTray` renders nothing when empty; renders rows; the pill and **Accept recommended**
   appear only when `default_answer` is set; **Accept recommended** fires a `reply` with the
   default value and **Transmit reply** with free text, both keyed on message id (vitest).
8. `question_asked` / `question_answered` chronicle mapping (verb + severity).
9. Regression: active item does not re-advance while a question is open.
