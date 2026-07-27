# P8 — Silent Stalls: if the herd stops, something says so — Implementation Plan

Spec: `docs/superpowers/specs/2026-07-27-p8-silent-stalls-design.md` — **read its §0 amendment
first.** One of the spec's seven §3 changes shipped whole in P7 (§3.2, marked ⛔ there) and one
shipped in half (§3.7's second bullet); the other five are live and are built here.
Branch: `p8-silent-stalls` (off master `982f051` / v0.18.0) · Target **v0.19.0**

---

## What this slice is

Every prior slice shipped a capability. **P8 ships a property: if the herd stops, something says
so.** Today it can stop in silence — a pinned task becomes ready and its assignee is never told;
an exemption keyed on a fact that has drifted from reality latches forever — and `drover doctor
--herd` certifies the silence as healthy.

Three defects, all live-reproduced against the built v0.18.0 binary (transcripts in the spec):

- **STALL A** — a pinned task that becomes ready notifies nobody, and the one message its
  assignee ever gets tells it to run a command that is guaranteed to error.
- **STALL B** — an archived agent holding an unanswered question is exempt from lease-expiry
  reclaim **forever**, and `doctor` reports OK at exactly the moment the strand becomes permanent.
- **STALL B′ (new, and P7 made it more reachable)** — `down` → `up` carries an unanswered
  question across the restart, and the *new* incarnation of the same agent id is then exempt from
  all four supervision sweeps on the strength of a question it never asked.

---

## ⚠ How this plan is written

Same as P7, for the same reason: **four consecutive slices had the plan's own verbatim code fail
the gate** because per-task `cargo test` runs neither clippy nor fmt. So this plan specifies
**behaviour, assertions and symbol anchors**; implementers read the current source rather than a
snippet frozen at planning time, and each task runs clippy and fmt itself.

**Never cite a line number.** Anchor to `file.rs:symbol`. The spec's own stale numbers (all four
exemption sites off by one) are what this rule exists to prevent. Note the honest limit measured
this session: `verbs.rs:citation_defect` enforces this **only over verb `reason` strings**, and it
lives inside `#[cfg(test)]` — it cannot see an ordinary code comment. The discipline is yours.

---

## Global constraints (apply to EVERY task)

1. **TDD.** Write the failing test first. Run it. **Paste the actual failure output** into the
   task report — a test never seen red is not a test.
2. **Every task ends with, from `drover/`:**
   ```
   cargo test --features telemetry --quiet
   cargo clippy --all-targets --features telemetry -- -D warnings
   cargo fmt
   ```
   `cargo fmt` (not `--check`) — normalise, then confirm `cargo fmt --check` is clean.
3. **Prove the test bites.** After green, revert the production change only, confirm the new test
   FAILS, restore, and report the failure message. **Where a test is a CONTROL (it passes on
   master and is meant to), this plan says so explicitly — do not fake a bite for those, and do
   not let a control be counted as coverage.**
4. **`gui/src-tauri` is a STANDALONE crate** (own `Cargo.lock`, NOT a workspace member). Root
   `cargo test` never compiles it. Task 6 **will** break it (E0063) and must run
   `cd gui/src-tauri && cargo test` itself.
5. **No line numbers** in any comment, doc, or reason string you write. Symbols only. **Where you
   edit a comment that already contains stale line numbers, fix them** rather than preserving them.
6. **Match the house voice.** This codebase's doc comments explain *why*, name the failure the code
   prevents, and cite symbols. A new fn with a one-line comment is under-documented here.
7. Commit per task: `feat(p8): …` / `fix(p8): …` / `docs(p8): …` / `chore(p8): …`.

---

## ⚠⚠ MEASURED FACTS — corrections from grounding AND from the pre-code review. Do not re-derive.

**The millisecond trap (kills the headline tests if ignored).** `util.rs:now_ms` is
millisecond-resolution, and `insert_question` (`created_at`) and `register_agent_unique`
(`joined_at`) each call it independently. Measured over 300 runs of the production-shaped
sequence: **`created_at >= joined_at` in 257/300** — so a test that builds the "stale question"
state by `insert_question` → `unregister_agent` → `register_agent_unique` and then asserts *not
exempt* **fails against a correct implementation**, ~86% of the time.

> **Every test in this plan that needs a question OLDER than the current registration must force
> the skew explicitly** — a second `rusqlite::Connection` + `UPDATE messages SET created_at =
> created_at - 5000 WHERE …`, the same house idiom
> `doctor.rs:archived_live_lease_ignores_an_expired_lease` uses to backdate a lease.
>
> **⛔ If such a test fails, do NOT change `>=` to `>`.** At ms granularity the register→ask
> sequence lands in the same millisecond **194/200** times, so `>` would exempt nobody — in
> production, where an agent joins and asks seconds later, it would silently stop exempting
> anybody at all.
>
> **⚠ CORRECTED after Task 2 (measured, by flipping the operator and running each test 5×).** This
> block originally claimed three shipped tests pin `>=`. **Only one does** —
> `herd.rs:a_waiting_orchestrator_with_an_open_question_is_not_nudged`, and only **3 of 5 runs**,
> because it is the only one that registers and asks back-to-back. `settle_prod_exemption_defers_
> until_answer` and `an_expired_lease_is_not_requeued_while_its_owner_awaits_an_answer` both do
> real work in between, so `created_at > joined_at` holds for them regardless and they stay green
> under the wrong operator. **The suite does not reliably protect this operator — the doc comment
> on the predicate must say so rather than claim a guard that is not there.**

**`drover down` leaves the supervisor ACTIVE.** `herd.rs:retire_herd` skips `SUPERVISOR_ID` by
design, pinned by `herd.rs:retire_herd_leaves_the_supervisor…`. Live-verified: after `down`,
`drover agents` still lists `drover ● active`. Any "is the herd stopped?" predicate must therefore
mean **no non-supervisor agent is active** — on the `down` path a naive `list_agents(false)`
emptiness test could not fire at all, because the supervisor row survives it.

> **⚠ CORRECTED after the whole-branch review.** This block originally added: *"And
> `insert_question` refuses unless the supervisor is registered, so 'a question exists but no agent
> is active' is unreachable — a naive predicate can **never** fire."* **Falsifiable, and false.**
> `insert_question` requires the supervisor active *when the question is asked*, not afterwards,
> and `drover leave drover` archives the supervisor like any other id (`main.rs:cmd_leave` →
> `Store::retire_agent`, no supervisor guard). So an empty active roster holding an open question
> is reachable. It changes no code — the shipped `!= SUPERVISOR_ID` scope is silent there too —
> but "never" would have licensed the next writer to drop the scope.

**Do not touch these — they are shipped or deliberate**
- `Store::retire_agent` (archive + reclaim in one tx) and `main.rs:cmd_leave`'s reclaim — spec
  §3.2, DONE in P7.
- `Store::unregister_agent` — the *restart-shaped* archive. Non-reclaiming **by design**, pinned by
  `unregister_agent_leaves_the_claimed_task_alone`,
  `repeated_respawns_never_walk_the_poison_counter`,
  `archived_live_lease_warns_inside_a_respawn_archive_window`. Making it reclaim breaks all three.
- `Store::answer_question` — leave the body byte-for-byte. BACK-F14 ("never stamp an answer that
  cannot be delivered") stays checkable precisely because the close is a *different* fn.
- `doctor.rs:check_archived_live_lease` — code unchanged; only its closing self-heal clause is
  corrected (Task 7).
- `cmd_inbox`'s `--json` arm — it rides `questions_for_supervisor`/`MessageRecord`, **not**
  `QuestionRecord`, and its comment pins the schema byte-identical
  (`tests/cli.rs:inbox_lists_only_unanswered_questions_for_the_supervisor` asserts all ten fields).
  Adding a field to `QuestionRecord` therefore does **not** reach `--json`, and switching the arm
  to `open_questions()` would break that test. The marker is a human-arm surface. Say so in the
  docs rather than implying otherwise.

**Transaction rules (a violation is a runtime error, not a compile error)**
- Nested `BEGIN IMMEDIATE` is a hard SQLite error. Inside an open `ImmediateTx`, use the raw
  `INSERT INTO messages …` form the four sibling in-tx senders use (`create_task_with_deps`,
  `dispatch_ready`, `fail_task`, `requeue_task_in_tx`) — that is also the only form that can bind
  the caller's single `now`, because **`Store::insert_message` takes no `now`** and stamps its own.
  **Never `Store::send_message`** — its `require_active_agent(to)` bails on an archived recipient
  and `ImmediateTx::drop` then rolls the whole verb back.
- `ImmediateTx::drop` rolls back. Any `?` inside a transaction discards everything before it.

**Privacy / API facts**
- `Store::unsatisfied_deps` is **private**; the public face is `Store::task_blockers`. Do not widen.
- `Store::agent_status` is private; `require_active_agent` **bails**, so `.is_ok()` would classify a
  SQLITE_BUSY as "not active". Task 6 adds a public predicate rather than forking on an error.
- `tests/cli.rs` **cannot import from `main.rs`** (binary crate). Anything a CLI test must pin has
  to live in the lib.
- `doctor --herd` prints **six** `OK:` lines today: five from `doctor::herd_checks` **plus**
  `cmd_doctor`'s own inline `OK: no orphaned tasks on archived agents`. The CLI test asserts five
  while its comment claims it asserts every one.

**The four exemption sites** — `Herder::tick`'s expired-lease arm, `Herder::tick`'s `stale_agents`
nudge/loop-break arm, `Herder::tick`'s settle-prod arm, and **`Herder::momentum_pass` (a different
fn — grepping `tick` finds only three of four)**. Only the nudge arm consults staleness; settle-prod
and momentum are scoped to `find_by_role(store, "orchestrator")` and read task counts.

**Machine-dependency rule (CI is public now and grades every push).** CI sets
`RUSTFLAGS: "-D warnings"` job-wide, covering the two `--no-default-features` builds clippy never
sees; `gate.sh` does not. A helper called only from `src/herd.rs` (behind the `cli` feature) is
`dead_code` in the lib-alone build: green locally, **red on the public push**.

---

## Which test level each task uses — decided here

| Task | Level | Why |
|---|---|---|
| 1 predicate | store unit | pure store logic |
| 2 exemption sites | herd unit (`Herder::tick`) | the harness already drives ticks |
| 3 pinned-ready notify | store unit | both call sites are store fns |
| 4 blocked render + briefs | CLI + verbs unit | stdout of the real binary; briefs are doctrine |
| 5 `ask` wait line | lib unit + CLI | the const must live in the lib to be pinnable |
| 6 `reply --close` + inbox | store unit + CLI + gui crate | crosses all three |
| 7 doctor WARN | doctor unit + CLI | the module's established pattern |
| 8 `down`/`leave` notice | CLI | it is stdout |
| 9 `.yml` teams | teams unit | pure fs lookup |
| 10 docs | — | no code |
| 11 bump | gate | see the bump rules |

---

## Task 1 — `Store::agent_is_awaiting_answer`: the predicate that fixes both stalls

**File:** `src/store.rs`, immediately beside `Store::agent_has_open_question`.

**Behaviour.** An agent is *awaiting an answer* iff it is **active** AND holds an unanswered
`KIND_QUESTION` message **created during its current registration**
(`messages.created_at >= agents.joined_at`). Returns `Result<bool>` so callers keep their existing
`.unwrap_or(false)` legacy-db degradation.

**Why the incarnation clause is not gold-plating:** `register_agent_unique` rewrites `joined_at` on
every reactivation and `Store::retire_agent` never touches `messages`, so after the documented
`down`→`up` cycle the *new* incarnation inherits the old one's exemption forever (spec §0.3).

**SQL shape.** One statement, so "active" and "unanswered" cannot drift apart. **Correlated
`EXISTS`, not a JOIN** — `agents` and `messages` both have an `id` column and a joined projection
gives a runtime *"ambiguous column name: id"*:

```
SELECT EXISTS(
  SELECT 1 FROM messages m
   WHERE m.from_agent = ?1 AND m.answered_at IS NULL AND m.kind = ?2
     AND EXISTS(SELECT 1 FROM agents a
                 WHERE a.id = ?1 AND a.status = 'active' AND m.created_at >= a.joined_at))
```

**`>=` is load-bearing — see the millisecond trap above. Do not "fix" it to `>`.**

**Delete `agent_has_open_question`** after Task 2 leaves it callerless. It is a predicate whose only
distinguishing property is being subtly wrong at every exemption site; leaving it in place leaves
the footgun that produced STALL B. **Exactly two tests reference it** and both must move with it:
`store.rs:agent_has_open_question_tracks_unanswered_questions` (rehome onto the new fn) and
`herd.rs:settle_prod_exemption_defers_until_answer` (swap the one call — it asserts after
`answer_question`, so it is `false` either way and must stay green).

**Tests (`src/store.rs`):**
1. active asker + question asked this session → `true`.
2. **archived** asker + unanswered question → `false`. *(STALL B's predicate half.)*
3. **rejoined** asker whose only unanswered question predates `joined_at` → `false`. Build it
   production-shaped (`insert_question` → `unregister_agent` → `register_agent_unique`) **and then
   force the skew** per the millisecond trap.
4. answered question → `false` (the P4d latch still clears).
5. an agent with **both** a backdated stale question and a fresh one → `true` — the fresh one wins,
   so the incarnation clause cannot strand a live waiter. *(Backdate the stale one, or this is
   vacuous.)*

**Bite:** drop each clause in turn; (2) fails without `status = 'active'`, (3) without the
`created_at >= joined_at` comparison.

---

## Task 2 — All four exemption sites switch to the new predicate

**File:** `src/herd.rs`. Four sites, named above; `Herder::momentum_pass` is a **different fn**.

**This is a behaviour change at all four sites, not three no-ops plus one fix.** The spec's "three
of the four are no-ops today" was true only of the `active` clause; the incarnation clause bites
everywhere.

**The lease-expiry comment must be corrected while you extend it.** It currently says *"the FIFTH
open-question exemption"* (there are **four** call sites; one `continue` gates two actions — nudge
and loop-break), and it cites `(:773)`, `(:923)`, `(:1083)` and `store.rs:24` — **all four stale**.
Replace them with `Herder::tick`'s nudge arm, `Herder::tick`'s settle-prod arm,
`Herder::momentum_pass`, and `store.rs:TASK_LEASE_MS`. Keep the P6 rationale it records; add the
incarnation clause's reason (a question from a previous registration must not exempt this one).

Keep the `!owner.is_empty()` guard at the lease-expiry site and keep every surrounding structure —
in particular the settle-prod arm's `else`, which must not burn `META_SETTLE_PRODDED_FOR` on an
exempt tick.

**Tests (`src/herd.rs` test module):**
1. **STALL B, reached the only way it is still reachable:** register `w1` active → pinned task →
   `claim_task` → `insert_question("w1", …)` → backdate `lease_expires_at` (second connection, as
   the neighbouring lease tests do) → **`store.unregister_agent("w1")`** (the respawn/`up` window
   shape) → `herder.tick(&store)` → the task is `queued`.
   **⚠ Do NOT reach this state via `leave`/`retire_agent`** — they requeue inside the archival
   transaction, so the assertion would be true with the fix and without it. That vacuous test is
   what spec §3.1 mandated and what §0.2 kills.
2. **CONTROL (passes on master, and must):** a **live** asker with a fresh unanswered question and
   an expired lease is **still exempt** — the task stays `claimed`.
   `an_expired_lease_is_not_requeued_while_its_owner_awaits_an_answer` is the existing inverse; keep
   it green. Do not fake a bite for this one.
3. **STALL B′ at the nudge sweep** (the only sweep that consults staleness): an agent that rejoined
   carrying a **backdated** stale unanswered question and is stale-by-heartbeat **does get nudged**.
   Model it on `herd.rs:a_waiting_orchestrator_with_an_open_question_is_not_nudged`, which sets
   `herder.policy.stale_after_ms = -1` and passes `None` for the host — that is what makes a
   rejoined agent stale in-test. Measured on master: nudges = 0 (i.e. this is red before the fix).

**Bite:** revert the four call sites; (1) and (3) fail.

---

## Task 3 — A pinned assignee is told when its task becomes ready (STALL A, the engine half)

**Files:** `src/store.rs` — `Store::pass_task`, `Store::remove_task_dep`, one new private helper.

**Helper.** `fn notify_pinned_ready(&self, task: &TaskRecord, now: i64) -> Result<()>`, placed
beside `Store::insert_message`. Fires only when the task is **pinned** —
`task.target_role.is_none() && task.assigned_to.is_some()`, the same predicate
`Store::pinned_queued_count` uses. Insert with the **raw in-tx `INSERT INTO messages …`** the four
sibling senders use, kind **`KIND_TASK_ASSIGNED`**, `task_id` set, bound to the caller's `now`.
(`Store::insert_message` cannot be used *and* honour "one `now`" — it stamps its own; picking it
would leave the `now` parameter unused and fail the task's own clippy gate.)

**⚠ Never `send_message`.** It calls `require_active_agent(to)`; the `?` escapes the open
transaction and `ImmediateTx::drop` rolls back — so `drover task pass` would **hard-fail whenever
the pinned assignee is archived**, reachable in three commands, a live regression on a shipped verb.
A message to an archived assignee is the *correct* outcome: `up` re-registers the id and `leave`
already promises unread messages are preserved. **P4f recorded this exact lesson in a comment above
`tests/cli.rs:task_block_notes_an_existing_assignee_once` — for the sibling verb — and it did not
transfer itself here. Read that comment.**

**⚠ Reuse `KIND_TASK_ASSIGNED`; do not add a kind.** A new kind falls through `print_received`'s `_`
arm — which would tell the worker to *send a chat reply* — and renders dim and iconless in
`tui:draw_feed`.

**Call site A — `Store::pass_task`.** Its dependents loop currently discards the record
(`.map(|t| t.status == TASK_QUEUED)`). Restructure to bind it, then call the helper in the same arm
that emits `task_unblocked`. The existing guard (`still_queued && task_ready`) is correct — do not
weaken it.

**Call site B — `Store::remove_task_dep`.** It has **no pre-DELETE readiness read**. Capture
`was_blocked` **inside the existing transaction, before the DELETE**, and notify only when
`was_blocked && removed && now_ready`. Without that, removing an already-satisfied prereq from an
already-ready task (legal — `depending_on_a_done_task_is_still_valid`) pushes a phantom "claim it"
at a worker, on the exact path the GUI's unblock button shells.

**Tests (`src/store.rs`):**
1. `pass_task` readies a **pinned** dependent → **exactly one NEW** `KIND_TASK_ASSIGNED` message to
   the assignee carrying the task id. **Snapshot the count before and assert +1** — a pinned task
   already has a create-time `KIND_TASK_ASSIGNED` from `create_task_with_deps`, so an
   `assert_eq!(len, 1)` fails and the tempting "repair" is to delete the create-time message.
   That message stays.
2. `remove_task_dep` readies a **pinned** task → same (+1).
3. `remove_task_dep` on an **already-ready** task → **no new message** (the phantom guard).
4. **CONTROL:** a **routed** dependent gets no message on either path. Measured: a routed dependent
   has `assigned_to = None` throughout, so the `assigned_to.is_some()` half already suppresses it —
   this test **cannot bite** and is a regression fence, not evidence. Label it so.
5. A dependent still blocked on another prereq gets no message. *(This one bites.)*
6. **The regression that must not ship:** `pass_task` **succeeds** when the pinned dependent's
   assignee is **archived**, *and* the message is queued for it. **Half of this is true on master
   and half is not** — `pass_task` already succeeds (that half is the `send_message` fence), the
   queued message does not exist until this task ships (that half is what the bite step reverts).
   Assert both; report both failure messages.

**Obligation, not a test:** a future third transition-to-ready path can silently skip the
notification. State that in the helper's doc comment, naming both current callers. Spec §4 is honest
that this is a named obligation and not a type-level guarantee — do not dress it up as coverage.

---

## Task 4 — A blocked assignment stops saying "→ Claim it" — in the CLI *and* in the briefs

**Files:** `src/main.rs` (`print_received`), `src/roles/worker.md`, `src/roles/coder.md`,
`src/roles/researcher.md`.

Today the `→ Claim it` line is a **sibling** of the `if let Some(task)` block, so it fires in three
situations. All three must be handled:

- **(a) task found, `task_blockers` empty, status claimable** → keep `→ Claim it` verbatim.
- **(b) task found, blockers non-empty** → name them, and say the notification is coming. Suggested
  exact line, echoing `TaskCommand::Show`'s existing `blocked on:` wording:
  `  ⏳ blocked on: <ids> — drover will message you when it is ready.`
  **That sentence is only true because of Task 3 — do not write it if Task 3 is not landing.**
  Do **not** add a second `receive --wait` sentence: `print_received` already prints that footer on
  every non-empty delivery, so an assertion on it would prove nothing.
- **(c) no task row, or status not claimable** → print **no** claim line. (Today a message whose
  `task_id` is `None` renders `drover task claim <you> unknown`.)

**⚠ Do not error-swallow the blockers read.** `.ok().flatten()` would silently degrade a store error
back into arm (a) — the exact unconditional lie this task ends. Degrade to arm (c) and say why.

**The briefs contradict this and must move with it.** `roles/worker.md` and `roles/coder.md` say
*"2. Task assigned? `drover task claim <your-id> <task-id>` immediately."*, `roles/researcher.md`
the same without "immediately". After this task the CLI says the opposite for a blocked assignment,
and an agent obeying its brief still runs the guaranteed-error claim. Amend all three to except the
blocked case and point at waiting for the ready notification. **Constraint:** keep `--as`-style
flag/verb obligations inside their sentence — `verbs.rs:names_verb_with` splits on `". "`, and
`safety_flag_obligations_are_taught_with_their_flag` fails if a flag drifts past a sentence
boundary. Run `cargo test --lib verbs` after editing any `.md`.

**Note for the report (not a code change):** `doctor`'s `brief_drift` advisory will flag any
workspace whose `.drover/roles/*.md` predate this edit until `drover init --refresh-roles`. Say so
in the CHANGELOG.

**Tests (`tests/cli.rs`):** the §1.1 repro end to end — pinned prereq + pinned dependent `--after`,
`receive` as the dependent's assignee → the output **names the blocker id** and **does not contain
`→ Claim it`**; then pass the prereq → the *new* message (Task 3's) **does** contain `→ Claim it`.
Those two assertions are the biting ones. One test proves both halves of STALL A.

---

## Task 5 — `drover ask` stops contradicting seven doctrine carriers

**Files:** `src/herd.rs` (new const + builder), `src/main.rs` (`cmd_ask`).

`cmd_ask` ends with *"Keep working — the answer arrives on your next `drover receive {asker}`."*
while **seven** model-facing carriers say the opposite: `BRIEF_ASK_LINE`, `BRIEF_NO_GOAL_LINE`, the
four P6-amended role briefs (`worker`, `coder`, `researcher`, `reviewer`), and — the one the spec
missed — `roles/orchestrator.md` step 6, *"DO NOT compile further until the answer arrives"*, which
matters most because the orchestrator is who `cmd_ask` attributes to when `--as` is omitted.
An agent that believes the CLI keeps working, may finish, and may exit — manufacturing exactly the
dangling question the rest of this slice cleans up (spec §1.4).

**There is no CLI-side constant to pin.** The line is an inline `println!` interpolating the agent
id, and `tests/cli.rs` cannot import from the binary crate. So: add `ASK_WAIT_LINE` plus a builder
(`pub fn ask_wait_line(agent: &str) -> String`) to `src/herd.rs` **beside `BRIEF_ASK_LINE`**, and
have `cmd_ask` print the builder's output.

**Do not add it to `verbs::doctrine_corpus`** — that corpus is role prompts + `JOIN_BODY`, and CLI
stdout is deliberately not scored. (`BRIEF_NO_GOAL_LINE`'s doc comment already records why.)

**Tests:**
- `src/herd.rs`: the agreement test pins the **shape, not the word** — assert
  `verbs::names_verb_with(&ask_wait_line("w1"), "receive", &["--wait"])` and the same for
  `BRIEF_ASK_LINE`, plus that neither contains "Keep working". **Do not assert the token "WAIT"**:
  only two of the seven carriers use it; the four role briefs say "receive-wait" lowercase.
- `tests/cli.rs`: an orphan guard modelled on `brief_without_a_goal_carries_the_no_goal_line` —
  shipped `drover ask` stdout actually contains `ask_wait_line(<asker>)`, so the const cannot go
  dead.

---

## Task 6 — `drover reply --close`, and an inbox that says the asker has left

**Files:** `src/store.rs`, `src/main.rs`, `gui/src-tauri/src/dto.rs` (test literals only).

**Why a flag and not automatic.** The Deck's QuestionsTray shells **flagless** `drover reply` and
`Deck.tsx:fire` reads only `.ok`. An automatic close turns today's loud-and-wrong `REPLY · failed`
into a green `REPLY · fired` with the answer silently undelivered — P8 manufacturing the exact
failure class P8 exists to kill. With a flag, the GUI keeps failing honestly and unchanged.

**Store.**
- `pub fn close_orphaned_question(&self, question: &MessageRecord, text: &str) -> Result<bool>`
  beside `answer_question`, mirroring it — same `ImmediateTx`, same
  `UPDATE messages SET answered_at = … WHERE id = ? AND answered_at IS NULL` CAS returning `false`
  when another writer won — but **no answer delivery** and a distinct event, `question_closed`.
  **`text` is the close REASON**: it goes in the event's `detail` (mirroring how `answer_question`
  passes the answer to `log_event`), so `drover tail` and the chronicle show why the question was
  retired. Assert that in the store test.
  **⚠ Do not reuse `question_answered`** — `drover tail` would claim an answer was delivered.
- **A live asker must be WOKEN.** If the asker is still active, the same transaction also inserts a
  `KIND_SYSTEM` message to it (`reply_to = question.id`) saying the question was closed **without**
  an answer and it should proceed on its own judgement or re-ask. Without this, closing a live
  asker's question manufactures a brand-new permanent stall: `cmd_receive`'s wait loop returns only
  on `has_unread_messages` or the deadline — it never observes `answered_at` — so an asker sitting
  on `receive --wait` (the state `BRIEF_ASK_LINE` **mandates**) waits forever, while Task 2's
  cleared exemption lets the lease-expiry arm requeue its task out from under it. This message
  still never claims an answer was delivered, so BACK-F14 is intact.
- **Leave `answer_question` byte-for-byte unchanged.** Keeping the paths separate keeps BACK-F14
  checkable.
- `pub fn agent_is_active(&self, id: &str) -> Result<bool>` so `cmd_reply` (and the store's own fork
  above) can branch **without** `require_active_agent(..).is_err()`, which would treat a SQLITE_BUSY
  as "the asker left" and silently close a deliverable question.
- `QuestionRecord` gains `pub asker_active: bool`, projected in `Store::open_questions` with a
  **correlated subquery** appended after `answer_default_projection()`:
  `EXISTS(SELECT 1 FROM agents a WHERE a.id = messages.from_agent AND a.status = 'active')`.
  A JOIN gives a runtime *"ambiguous column name: id"*.

**CLI.**
- `drover reply <id> [--close] "<text>"`. Flagless + active asker → today's path exactly.
  Flagless + departed asker → still fails, and the error now **names the remedy**. `--close` →
  `close_orphaned_question`; stdout states plainly that **nothing was delivered**, and when the
  asker was live, that it was told the question was closed.
- `cmd_inbox`'s **human arm only** marks `!asker_active` rows and names the recovery.
  **`--json` is deliberately unchanged** (see the measured facts) — do not claim otherwise anywhere.

**Tests.**
- Store: close stamps `answered_at`, writes **no answer** to the asker, logs `question_closed` with
  the reason in `detail`; a second close returns `false`; `open_questions` reports `asker_active`
  correctly for a live and an archived asker.
- **`tests/cli.rs:reply_fails_naming_an_archived_asker_and_leaves_the_question_open` inverts** — its
  *name* asserts the old behaviour. Rewrite: flagless still fails **and now names `--close`**;
  `--close` exits 0, stamps `answered_at`, delivers **no answer** (assert
  `all_messages(Some(asker))` has no row with `reply_to == Some(id)` and `kind == KIND_SYSTEM`
  carrying the reply text — this is the assertion that keeps BACK-F14 checkable at CLI level and the
  one most likely to be omitted), and the question leaves `inbox`.
- **`--close` on a LIVE asker** → exits 0, stamps `answered_at`, the asker has exactly one new
  unread message and it is the closed-without-an-answer notice, **not** an answer. *(This is the
  test that bites — it is red on master, where `--close` is an unknown flag.)*
- **Do not** write `reply_still_delivers_when_the_asker_rejoined` as a bite test: measured, it
  passes on unmodified master (`answer_question` → `Ok(true)`, one delivered answer) and the wrong
  implementation it was meant to catch passes it too. If you keep it, label it a CONTROL.
- **`gui/src-tauri`:** two `QuestionRecord` struct literals become E0063. Add the field and run
  `cd gui/src-tauri && cargo test` — root `cargo test` never compiles this crate.

---

## Task 7 — `doctor --herd` reports the state, and one false promise is corrected

**Files:** `src/doctor.rs`, `docs/doctor.md`, `tests/cli.rs`.

**New check — `HerdSeverity::Warn`, registered in `doctor::herd_checks`** (the only registration
point; it sits below `cmd_doctor`'s workspace early-return, so it cannot run in P7's workspace-free
path — verify rather than assume).

It reports **a question nobody is waiting on**: unanswered, and either its asker is not active or it
predates the asker's current registration — a second, per-question expression of Task 1's predicate,
which is what keeps the check and the exemption from drifting apart. (**Corrected after the
whole-branch review:** this said *"exactly the complement of Task 1's predicate"*, and the shipped
doc comment inherited the phrase word for word before the fold dropped it. It is not a complement:
`agent_is_awaiting_answer` answers about an AGENT, so an agent holding one fresh question and one
leftover is awaiting an answer *and* holding a stranded one at the same time.)

**Two states, two remedies. Never one exit string.**
- asker **not active** → not answerable *right now*: rejoining the id (`drover join <asker>`, or
  `drover up`) makes it answerable and deliverable again, and `drover reply <id> --close` retires it
  instead, delivering nothing. **Rejoin is named first** — `--close` is the destructive exit, and
  this bullet originally named it alone. All three shipped surfaces followed (`cmd_inbox`, the
  `reply` failure message, this check), so the only advice on offer told operators to throw away
  recoverable work.
- asker **active but the question predates its current registration** → fully answerable **and
  deliverable** (measured live: `ask` → `down` → `join` → `reply` delivers, and the asker's
  `receive` shows it threaded under `↳ in reply to #N`). Telling the operator to `--close` this one
  would destroy a live, deliverable question. Say "answer it — the answer WILL be delivered".

**⚠ Suppression predicate: no NON-SUPERVISOR agent is active.** `retire_herd` skips the supervisor
by design, so on the `down` path `list_agents(false)` is **not** empty when a question exists — a
naive "no agents active" test cannot fire *there*, so writing that test and calling it the
suppression would ship a check that is loud on every `down`. (**Corrected after the whole-branch
review:** the original wording said `list_agents(false)` is *never* empty and the naive test can
*never* fire. `drover leave drover` archives the supervisor like any other id — `main.rs:cmd_leave` →
`Store::retire_agent`, no supervisor guard — so an empty roster with an open question is
reachable. The shipped scope is silent there too, so this changes no code; it stops the absolute
being inherited.) Suppress when
`store.list_agents(false)?.iter().all(|a| a.id == herd::SUPERVISOR_ID)`, because `down` archives
everyone else and nothing retires a question, so an unscoped check fires on the most ordinary
operator action — and `doctor.rs:brief_drift`'s own doc comment names that failure: *"noise is how a
WARN tier gets ignored"*. State the honest limit: on a stopped herd this check is silent by design,
and `drover inbox` (plus Task 8's notice) is the surface for outstanding questions.

**WARN, not FAIL, and the P5 rule is why:** `Herder::respawn`'s archive-then-spawn window can produce
this state on a fully doctrine-compliant herd. *A check that can fire on a compliant herd is not an
invariant.* **No FAIL-tier check is added — say so in the report.**

**Doc-comment correction (code unchanged).** `check_archived_live_lease`'s closing clause — *"…until
the lease expires …, which is why the check stays a WARN and self-heals"* — is false whenever the
archived owner holds an unanswered question. After Task 2 it is true again **for a question asked by
this incarnation**; write the correction to say what is true *now* and name why it was false.
Preserve P7's text about `leave` being closed by `retire_agent`.

**`docs/doctor.md` is doctrine** (cited by `verbs.rs`'s `doctor` entry) **and is already wrong**: it
pins *"Two of the five checks"* and its ③ still claims `drover leave` archives without requeuing.
Fix the count, add a numbered section for the sixth check, repair ③.

**Tests — the CLI OK-line test is not enough on its own.** A stub returning `violations: vec![]`
would pass it, and `archived_live_lease_warns_inside_a_respawn_archive_window`'s own comment states
the rule: *"Without this test the check would be dead code masquerading as an invariant."* So:
1. `src/doctor.rs`: WARN fires — one active worker plus an archived asker holding an unanswered
   question; the violation names the question id and `--close`.
2. `src/doctor.rs`: the incarnation half — rejoined asker + **backdated** question → fires, and the
   violation names the *answer* remedy, not `--close`.
3. `src/doctor.rs`: suppression — `retire_herd` (or archive every non-supervisor agent) → **zero**
   violations, **with the supervisor still active**. This is the test that catches the predicate
   bug; without it the bug is invisible to the whole suite.
4. `tests/cli.rs:doctor_herd_narrows_output_and_succeeds_on_a_clean_workspace` — assert **all seven**
   `OK:` lines, including `OK: no orphaned tasks on archived agents`, which it has always been
   missing while its comment claimed completeness. Fix the comment's count too.

---

## Task 8 — `down` and `leave` name the questions they leave behind

**File:** `src/main.rs` (`cmd_down`, `cmd_leave`).

The slice's thesis is *if the herd stops, something says so* — and the command that stops the herd
says nothing about the questions it just orphaned. Measured: `drover down` prints
`🛑 herd stopped` / the archived agents / `State preserved …`, while `drover inbox` immediately
after still lists the question. `cmd_leave` is worse: it prints *"Unread messages were preserved"*,
which is true of messages and false of the departing agent's question, which becomes unanswerable
the instant it returns.

- `cmd_down`: after the archived list, if `store.open_questions()?` is non-empty →
  `⚠ N unanswered question(s) remain — `drover inbox` (they survive `drover up`)`.
- `cmd_leave`: if the departing id holds an unanswered question →
  `⚠ question #N is now unanswerable until <id> rejoins — `drover reply N --close` retires it`.

Both are read-only reads, both testable at CLI level, and both must degrade rather than fail the
verb if the read errors (stopping a herd must not fail because a projection did).

**Tests (`tests/cli.rs`):** `ask` → `leave` prints the leave notice; `ask` → `down` prints the count;
a herd with no questions prints neither.

---

## Task 9 — `.yml` team files load (the one-line cliff, filed by P7)

**File:** `src/teams.rs`. `list_teams` accepts `yaml` **or** `yml`; `load_team` reads only
`<name>.yaml`. A `.yml` team is advertised and then refused **by an error that lists it**:
`unknown team: strike. Available: dev, duo, full, strike`. Fall back to `.yml` (keeping `.yaml`
precedence), with a test that writes a `.yml` team and loads it.

---

## Task 10 — Docs

- **CHANGELOG.md** — a new `## [0.19.0] — 2026-07-26 — P8 silent stalls` section above 0.18.0, in
  the established voice. **Do not re-claim P7's "Departure no longer orphans the task it was
  holding".** Name what is deliberately **not** covered:
  · a pinned assignee waiting on a prerequisite is still outside `idle_agents`, so it takes no other
    work while it waits — Task 3 bounds that window to the prerequisite's duration instead of
    forever, and bounding it further is a dispatch-policy call;
  · a crashed-but-still-active asker stays exempt (its row is `active` and its question is current);
  · `brief_drift` will flag existing `.drover/roles/*.md` until `drover init --refresh-roles`.
- **QUICKSTART.md** — `drover reply --close`, the inbox marker, the sixth doctor check.
- **docs/doctrine.md** — extend "All 83 hold at v0.17.0, and still at v0.18.0" to name v0.19.0.
  **And fix a live self-contradiction:** it instructs twice that a reason "cites a `file:line`",
  which `verbs.rs:citation_defect` now refuses.
- Verb counts (79 / 49 / 134 / 213) **do not move** — no subcommand is added and a flag is not a
  path. Re-measure rather than infer, and say what you measured.

---

## Task 11 — Version bump to 0.19.0, then gate, then merge

**Bump by CONTENT — exactly seven hand edits.** A blind `sed s/0.18.0/0.19.0/g` corrupts the tree:
`gui/src-tauri/Cargo.lock` pins **gdk-pixbuf-sys, gobject-sys and pango-sys** at `0.18.0` with
checksums, and `infer` is *already* at 0.19.0 there, so "grep the new version" has a built-in false
positive.

1. `Cargo.toml` `[package] version`
2. `gui/src-tauri/Cargo.toml` `[package] version`
3. `gui/src-tauri/tauri.conf.json` `"version"`
4. `gui/ui/package.json` + `package-lock.json` (both version fields) — via
   `npm version --no-git-tag-version 0.19.0` from `gui/ui`
5. `tests/cli.rs:version_and_dependency_surface_pinned` — two literals, **both assert messages**,
   and the doc comment (`P7 ships as v0.18.0 in both crates` → P8/v0.19.0)

Neither `Cargo.lock` is hand-edited — the gate regenerates them; confirm both moved.

**Then audit every surviving `0.18.0`** and classify each as history (CHANGELOG, README, docs,
`sim/live.sh`), a superpowers provenance header, a `src/herd.rs` preflight **test fixture** (twelve
literals modelling version skew — leave them alone), or the `path_drover_version` doc-comment
example. *"Zero hits" is the wrong target.*

**Gate the bump commit BEFORE merging** (P4c's lesson). Also run, before the whole-branch review:
```
RUSTFLAGS="-D warnings" cargo build --no-default-features --features cli,tui
RUSTFLAGS="-D warnings" cargo build --no-default-features
```
Then `./sim/simup.sh` — **a regression net only**: it creates pinned tasks with no `--after`,
`live.sh`'s fake tier creates only *pooled* `--after` tasks, and `fake_agent.py` reads
`receive --json` (which returns before Task 4's render). It must stay green and it proves nothing
about P8. Say that in the report.

Merge `--no-ff`, tag **v0.19.0** on the gated merge, push branch + master + tag. **CI grades the
push publicly.**

---

## Definition of done

- The three repros (spec §1.1, §0.2, §0.3) flip from silent to moving, run against the built
  binary, with transcripts in the report.
- Every biting test proven to bite, with the failure output quoted; every CONTROL labelled as such
  and not counted as coverage.
- `./gate.sh` GREEN on the bump commit, both `RUSTFLAGS` builds clean, both sim tiers green.
- Whole-branch spec-verbatim review folded before the merge.
- No new FAIL-tier check, and the report says so.
