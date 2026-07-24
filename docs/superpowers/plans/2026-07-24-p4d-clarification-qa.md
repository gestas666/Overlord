# P4d — Clarification Q&A Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let the orchestrator pause a compile to ask the operator a clarifying question, block-wait on its own `receive` loop, and auto-resume on the answer — surfaced on the Command Deck as an immersive QuestionsTray.

**Architecture:** The "pause" is emergent (the orchestrator blocking on `drover receive --wait`), so there is NO new engine state. The slice is: (1) doctrine so the orchestrator asks-then-waits; (2) a `agent_has_open_question` exemption so the supervisor tick never nudges/prods a waiting orchestrator; (3) a question's triggering backlog item (reused `task_id` column) + an optional recommended default (new additive `messages.answer_default` column); (4) an additive `QuestionsTray` on the Deck reading a new `ArenaDto.questions` projection, with a `reply` herd-action keyed on message id.

**Tech Stack:** Rust (rusqlite, clap derive, anyhow), the drover lib + `tests/cli.rs` (assert_cmd), the `drover-gui` Tauri crate (serde DTOs), and the React/TypeScript webview (zustand store, vitest + @testing-library/react).

## Global Constraints

- **Target version v0.13.0.** Bump `Cargo.toml` (both crates) and the version-pin test IN A COMMIT THAT IS GATED GREEN before merge (P4c lesson — never merge an un-gated bump).
- **Additive, nullable columns only.** New columns via `ensure_column(&conn, table, col, "TEXT")` — no default, so legacy rows read NULL honestly. SQLite cannot add a NOT NULL column without a default.
- **Read-only safety (GUI-N01).** Any SELECT reachable from `Store::open_read_only` must never name a possibly-absent column literally — gate it behind a probed bool + a `*_projection()` returning `"col"` or `"NULL AS col"`, exactly like `answered_at_projection` (store.rs:349-355).
- **DTO casing:** plain `#[derive(Debug, Clone, Serialize)]`, NO `#[serde(rename_all)]`, NO per-field rename — Rust field names serialize verbatim snake_case; the webview + golden fixture consume snake_case.
- **No new Tauri command** — reads ride the existing `snapshot`/`open_workspace` IPC; writes ride the existing `herd_action` allow-list (add the `reply` verb key).
- **Reply is keyed on MESSAGE ID, never agent** (fixes the P4c `AlertDto.agent` misnavigation).
- **`SUPERVISOR_ID` lives in herd.rs** (`crate::herd::SUPERVISOR_ID`, value `"drover"`); `KIND_QUESTION`/`KIND_SYSTEM` live in store.rs.
- **`./gate.sh` GREEN** = drover lib + bin + CLI + telemetry tests, gui crate `cargo test`, vitest, clippy `-D warnings` + `cargo fmt` BOTH crates, `tsc` + `vite build`.
- **DESIGN NOTE (deliberate simplification of spec §4c):** a question's backlog-item id is stored in the **existing `task_id` column** (already on `MessageRecord`, in every SELECT, in `insert_message`, in `map_message_row`), NOT a new `item_id` column — zero blast radius, honest for a `KIND_QUESTION`. Only the genuinely-new `answer_default` datum gets a new column, isolated behind a dedicated `QuestionRecord`/`open_questions()` so `MessageRecord`, `map_message_row`, and the other message SELECTs are untouched.

---

### Task 1: `messages.answer_default` column + read-only projection

**Files:**
- Modify: `src/store.rs` — migration block (275-291), `Store` struct flags (104-123), `open_read_only` probe (317-330), the projection fns near 349-369.
- Test: `src/store.rs` `#[cfg(test)] mod store_p4a_tests` (open_tmp at ~2655).

**Interfaces:**
- Produces: `messages.answer_default TEXT` (nullable); `Store.messages_have_answer_default: bool`; `fn answer_default_projection(&self) -> &'static str`.

- [ ] **Step 1: Write the failing test**

Add to `mod store_p4a_tests`:

```rust
#[test]
fn answer_default_column_is_additive_and_probed_read_only() {
    let dir = std::env::temp_dir().join(format!("drover-ansdef-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("herd.db");
    // Open migrates it in; a second open is idempotent (no error).
    let _s = Store::open(&path).unwrap();
    let _s2 = Store::open(&path).unwrap();
    // A read-only handle over a migrated db reports the column present.
    let ro = Store::open_read_only(&path).unwrap();
    assert_eq!(ro.answer_default_projection(), "answer_default");
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p drover answer_default_column_is_additive -- --nocapture`
Expected: FAIL — `no method named answer_default_projection`.

- [ ] **Step 3: Add the migration line**

In `Store::open`, right after the `answered_at` ensure_column (store.rs:281):

```rust
        ensure_column(&conn, "messages", "answered_at", "INTEGER")?;
        // A question's optional recommended answer (P4d). Additive/nullable:
        // legacy rows and non-question messages read NULL honestly. Read on the
        // GUI read-only path via `open_questions`, so it needs a projection.
        ensure_column(&conn, "messages", "answer_default", "TEXT")?;
```

- [ ] **Step 4: Add the struct flag + set it in both constructors**

In the `Store` struct (after `messages_have_answered_at`, ~117):

```rust
    messages_have_answered_at: bool,
    /// Whether `messages.answer_default` (P4d) existed at open. Always true
    /// through `Store::open`; probed in `open_read_only`. Same open-not-file
    /// contract as `messages_have_answered_at` — see `answer_default_projection`.
    messages_have_answer_default: bool,
```

In `Store::open`'s returned `Self { ... }` (~286):

```rust
            messages_have_answered_at: true,
            messages_have_answer_default: true,
            tasks_have_target_role: true,
```

In `Store::open_read_only`, after the `messages_have_answered_at` probe (~319):

```rust
        let messages_have_answer_default = table_columns(&conn, "messages")?
            .iter()
            .any(|c| c == "answer_default");
```

and in its returned `Self { ... }` (~328):

```rust
            messages_have_answered_at,
            messages_have_answer_default,
            tasks_have_target_role,
```

- [ ] **Step 5: Add the projection fn**

Beside `answered_at_projection` (store.rs:349-355):

```rust
    fn answer_default_projection(&self) -> &'static str {
        if self.messages_have_answer_default {
            "answer_default"
        } else {
            "NULL AS answer_default"
        }
    }
```

- [ ] **Step 6: Run test to verify it passes**

Run: `cargo test -p drover answer_default_column_is_additive -- --nocapture`
Expected: PASS.

- [ ] **Step 7: Commit**

```bash
git add src/store.rs
git commit -m "feat(p4d): additive messages.answer_default column + read-only projection"
```

---

### Task 2: `agent_has_open_question` predicate

**Files:**
- Modify: `src/store.rs` — new method near `questions_for_supervisor` (1145-1165).
- Test: `src/store.rs` `mod store_p4a_tests`.

**Interfaces:**
- Produces: `pub fn agent_has_open_question(&self, agent_id: &str) -> Result<bool>` — true iff an unanswered `KIND_QUESTION` from `agent_id` exists. Consumed by Task 5 (tick exemption).

- [ ] **Step 1: Write the failing test**

```rust
#[test]
fn agent_has_open_question_tracks_unanswered_questions() {
    let s = open_tmp();
    s.register_agent_unique(SUPERVISOR_ID, Some("drover"), None, None).unwrap();
    s.register_agent_unique("orch", Some("orchestrator"), None, None).unwrap();
    assert!(!s.agent_has_open_question("orch").unwrap(), "none yet");

    let id = s.send_message("orch", SUPERVISOR_ID, "flag or block?", KIND_QUESTION, None, None).unwrap();
    assert!(s.agent_has_open_question("orch").unwrap(), "open question");

    let q = s.get_message(id).unwrap().unwrap();
    assert!(s.answer_question(&q, "flag").unwrap());
    assert!(!s.agent_has_open_question("orch").unwrap(), "answered → cleared");
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p drover agent_has_open_question_tracks -- --nocapture`
Expected: FAIL — `no method named agent_has_open_question`.

- [ ] **Step 3: Implement**

After `questions_for_supervisor` (store.rs:1165):

```rust
    /// True iff `agent_id` has at least one unanswered question outstanding —
    /// the "blocked on a human" predicate, derived from the same `answered_at`
    /// latch `questions_for_supervisor` uses. The supervisor tick reads it to
    /// exempt a legitimately-waiting agent from the nudge/prod passes (P4d):
    /// an agent that asked and is holding on `receive --wait` must not be
    /// pane-injected. Read on the read-write tick path only — no projection.
    pub fn agent_has_open_question(&self, agent_id: &str) -> Result<bool> {
        let n: i64 = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM messages \
             WHERE from_agent = ?1 AND answered_at IS NULL AND kind = ?2)",
            params![agent_id, KIND_QUESTION],
            |row| row.get(0),
        )?;
        Ok(n == 1)
    }
```

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test -p drover agent_has_open_question_tracks -- --nocapture`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/store.rs
git commit -m "feat(p4d): agent_has_open_question predicate for the tick exemption"
```

---

### Task 3: `QuestionRecord` + `insert_question` + `open_questions`

**Files:**
- Modify: `src/store.rs` — new struct near `MessageRecord` (40-57); new methods near `insert_message` (938) and `questions_for_supervisor` (1145).
- Test: `src/store.rs` `mod store_p4a_tests`.

**Interfaces:**
- Produces:
  - `pub struct QuestionRecord { pub id: i64, pub from_agent: String, pub content: String, pub created_at: i64, pub item_id: Option<String>, pub default_answer: Option<String> }` (`#[derive(Debug, Serialize, Deserialize, Clone)]`).
  - `pub fn insert_question(&self, from: &str, item_id: Option<&str>, content: &str, default: Option<&str>) -> Result<i64>` — writes a `KIND_QUESTION` to `SUPERVISOR_ID` with `task_id = item_id` and `answer_default = default`; requires the supervisor active; logs a `send` event. Consumed by Task 6 (cmd_ask).
  - `pub fn open_questions(&self) -> Result<Vec<QuestionRecord>>` — unanswered questions for the supervisor, oldest first, carrying `item_id` (task_id) + `default_answer`. Consumed by Task 7 (Snapshot) and Task 6 (cmd_inbox).

- [ ] **Step 1: Write the failing test**

```rust
#[test]
fn insert_question_and_open_questions_carry_item_and_default() {
    let s = open_tmp();
    s.register_agent_unique(SUPERVISOR_ID, Some("drover"), None, None).unwrap();
    s.register_agent_unique("orch", Some("orchestrator"), None, None).unwrap();

    let id = s.insert_question("orch", Some("auth-refresh"), "rotate or slide?", Some("rotate-on-use")).unwrap();

    let open = s.open_questions().unwrap();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].id, id);
    assert_eq!(open[0].from_agent, "orch");
    assert_eq!(open[0].content, "rotate or slide?");
    assert_eq!(open[0].item_id.as_deref(), Some("auth-refresh"));
    assert_eq!(open[0].default_answer.as_deref(), Some("rotate-on-use"));

    // A question with no default/item is still listed, both fields None.
    s.insert_question("orch", None, "clean or backfill?", None).unwrap();
    let open = s.open_questions().unwrap();
    assert_eq!(open.len(), 2);
    assert!(open[1].item_id.is_none() && open[1].default_answer.is_none());

    // Answering removes it from the open set.
    let q = s.get_message(id).unwrap().unwrap();
    assert!(s.answer_question(&q, "rotate-on-use").unwrap());
    assert_eq!(s.open_questions().unwrap().len(), 1);
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p drover insert_question_and_open_questions -- --nocapture`
Expected: FAIL — `no method named insert_question`.

- [ ] **Step 3: Add the struct** near `MessageRecord` (store.rs:40):

```rust
/// A pending operator question, enriched for the inbox/GUI: the triggering
/// backlog item (reused `task_id` column) and the orchestrator's optional
/// recommended answer (`answer_default`). Distinct from `MessageRecord` so the
/// new column stays isolated to `open_questions`' SELECT (no `map_message_row`
/// / other-SELECT churn). P4d.
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct QuestionRecord {
    pub id: i64,
    pub from_agent: String,
    pub content: String,
    pub created_at: i64,
    pub item_id: Option<String>,
    pub default_answer: Option<String>,
}
```

- [ ] **Step 4: Add `insert_question`** near `insert_message` (store.rs:951). It mirrors `insert_message`'s INSERT but sets `to_agent = SUPERVISOR_ID`, `kind = KIND_QUESTION`, `task_id = item_id`, and the new `answer_default`:

```rust
    /// Insert an operator question in one statement: `task_id` carries the
    /// triggering backlog item and `answer_default` the recommended answer
    /// (both optional). Requires the supervisor to be registered first (the
    /// caller does this via `ensure_supervisor_registered`), same as
    /// `send_message`'s `require_active_agent(to)`. Logs a `send` event so the
    /// question shows in comms; the `question_asked` event stays with the CLI.
    pub fn insert_question(
        &self,
        from: &str,
        item_id: Option<&str>,
        content: &str,
        default: Option<&str>,
    ) -> Result<i64> {
        self.require_active_agent(crate::herd::SUPERVISOR_ID)?;
        self.conn.execute(
            "INSERT INTO messages (from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to, answer_default)
             VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, NULL, ?7)",
            params![from, crate::herd::SUPERVISOR_ID, content, now_ms(), KIND_QUESTION, item_id, default],
        )?;
        let id = self.conn.last_insert_rowid();
        let preview: String = content.chars().take(120).collect();
        self.log_event("send", Some(from), item_id, Some(&format!("→ {}: {preview}", crate::herd::SUPERVISOR_ID)))?;
        Ok(id)
    }
```

- [ ] **Step 5: Add `open_questions`** near `questions_for_supervisor` (store.rs:1165). Short-circuit on a pre-`answered_at` db (the `WHERE answered_at IS NULL` clause needs the column), and project `answer_default`:

```rust
    /// Unanswered questions for the operator, enriched with each question's
    /// backlog item (`task_id`) and recommended default. Read-only-safe: a db
    /// too old to have `answered_at` has no modern questions, so short-circuit;
    /// `answer_default` is projected so a db between v0.9.0 and v0.13.0 reads it
    /// as None rather than erroring. Oldest first, like `questions_for_supervisor`.
    pub fn open_questions(&self) -> Result<Vec<QuestionRecord>> {
        if !self.messages_have_answered_at {
            return Ok(Vec::new());
        }
        let sql = format!(
            "SELECT id, from_agent, content, created_at, task_id, {} \
             FROM messages \
             WHERE answered_at IS NULL AND to_agent = ?1 AND kind = ?2 \
             ORDER BY created_at, id",
            self.answer_default_projection(),
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt
            .query_map(params![crate::herd::SUPERVISOR_ID, KIND_QUESTION], |row| {
                Ok(QuestionRecord {
                    id: row.get(0)?,
                    from_agent: row.get(1)?,
                    content: row.get(2)?,
                    created_at: row.get(3)?,
                    item_id: row.get(4)?,
                    default_answer: row.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }
```

- [ ] **Step 6: Run test to verify it passes**

Run: `cargo test -p drover insert_question_and_open_questions -- --nocapture`
Expected: PASS.

- [ ] **Step 7: Commit**

```bash
git add src/store.rs
git commit -m "feat(p4d): QuestionRecord + insert_question + open_questions (item via task_id, default column)"
```

---

### Task 4: Ask-then-wait doctrine (brief + orchestrator.md)

**Files:**
- Modify: `src/herd.rs` — `BRIEF_ASK_LINE` (220).
- Modify: `src/roles/orchestrator.md` — Mission loop (7-25) + Rules (72-78).
- Test: `src/herd.rs` brief test (a `mod` test asserting `brief_orchestrator` output).

**Interfaces:**
- Consumes: nothing new. Produces: reworded standing brief line (still a compile-time const, statically carried).

- [ ] **Step 1: Write the failing test** — add to herd.rs's test module (mimic the brief-assertion style; a fresh test):

```rust
#[test]
fn brief_tells_the_orchestrator_to_wait_for_the_answer() {
    let s = tmp_store();
    s.register_agent_unique("orchestrator", Some("orchestrator"), None, None).unwrap();
    let dir = std::env::temp_dir().join(format!("drover-brief-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    brief_orchestrator(&s, &dir, None, None).unwrap();
    let brief = s.all_messages(Some("orchestrator")).unwrap().pop().unwrap();
    assert!(brief.content.contains("receive"), "brief must point at the wait channel");
    assert!(
        brief.content.contains("wait for the reply") || brief.content.contains("--wait"),
        "brief must tell it to WAIT, not fire-and-forget: {}", brief.content
    );
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p drover brief_tells_the_orchestrator_to_wait -- --nocapture`
Expected: FAIL — the current line ends "the answer lands in your inbox" (no wait wording).

- [ ] **Step 3: Reword `BRIEF_ASK_LINE`** (herd.rs:220):

```rust
const BRIEF_ASK_LINE: &str = "BLOCKED on a decision only the human can make? `drover ask \"<question — include a recommended default>\" --as <your agent id> [--default \"<value>\"]`, then WAIT for the reply on `drover receive <you> --wait` before compiling further. Prefer a sensible default over asking; one question, one answer — re-ask for more.";
```

- [ ] **Step 4: Add the doctrine beat in `orchestrator.md`.** After step 5 (`src/roles/orchestrator.md:25`), append a step (renumber nothing else needed — it becomes step 6):

```markdown
6. **Compiling a vague goal?** When a decision is genuinely load-bearing and
   you cannot safely pick a default, `drover ask "<question — include your
   recommended default>" --as <you> --default "<value>"`, then return to
   `drover receive <you> --wait` and DO NOT compile further until the answer
   arrives. Otherwise pick a sensible default and note the assumption. One
   question, one answer — a question is closed by being answered, so re-ask
   (a fresh `drover ask`) if you need more.
```

- [ ] **Step 5: Run test to verify it passes**

Run: `cargo test -p drover brief_tells_the_orchestrator_to_wait -- --nocapture`
Expected: PASS.

- [ ] **Step 6: Update the ONE test that pins the old brief text, in THIS SAME commit** *(GROUNDING BLOCKER — the plan previously only said "update any test" without naming it)*

There is exactly one byte-for-byte pin: `brief_is_pinned_with_and_without_an_item` (herd.rs ~2208). Its `expected_plain` literal HARD-CODES the old ASK line as a **duplicate string** near herd.rs:2229 (ending `... the answer lands in your inbox.\n\`), NOT `{BRIEF_ASK_LINE}` interpolation — so Step 3's reword makes its `assert_eq!` fail and the gate goes red. Read herd.rs:2208-2260, locate the old ASK-line literal inside `expected_plain`, and replace it with text **CHARACTER-IDENTICAL** to the new `BRIEF_ASK_LINE` from Step 3 — preserving the `\"` escapes and the trailing `\n\` line-continuation exactly. (Grep-confirmed: the const at ~220 and this test literal at ~2229 are the only two occurrences; `brief_carries_the_dispatch_pooling_line` checks only `BRIEF_DISPATCH_LINE` and is unaffected.)

Run: `cargo test -p drover brief -- --nocapture`
Expected: PASS. Any single wrong character/escape keeps it red.

- [ ] **Step 7: Commit**

```bash
git add src/herd.rs src/roles/orchestrator.md
git commit -m "feat(p4d): ask-then-wait-then-resume doctrine (brief + orchestrator.md)"
```

---

### Task 5: Tick exemption for a waiting orchestrator

**Files:**
- Modify: `src/herd.rs` — stale loop (743, after the `SUPERVISOR_ID` guard), settle-prod block (~895, before the send), `momentum_pass` (~1032 and ~1054, before each prod send).
- Test: `src/herd.rs` test module (mimic `lease_expiry_pools...` full-tick fixture).

**Interfaces:**
- Consumes: `store.agent_has_open_question(&id)` (Task 2). Produces: no nudge/inject/settle-prod/momentum-prod for an agent with an open question.

- [ ] **Step 1: Write the failing test** (full-tick driver — mimic `lease_expiry_pools_a_routed_task_and_requeues_a_pinned_one`):

```rust
#[test]
fn a_waiting_orchestrator_with_an_open_question_is_not_nudged() {
    let dir = std::env::temp_dir().join(format!("drover-qwait-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("herd.db");
    let store = Store::open(&path).unwrap();
    for (id, role) in [(SUPERVISOR_ID, "drover"), ("orchestrator", "orchestrator")] {
        store.register_agent_unique(id, Some(role), None, None).unwrap();
    }
    // It asked, then went quiet — exactly the state the exemption protects.
    store.insert_question("orchestrator", None, "rotate or slide?", Some("rotate")).unwrap();

    let mut herder = Herder::new(&dir, None);
    herder.policy.stale_after_ms = -1; // everyone is stale this tick
    let _ = herder.tick(&store);

    let nudges = store.recent_events(50).unwrap().into_iter()
        .filter(|e| e.kind == "nudge" && e.agent.as_deref() == Some("orchestrator"))
        .count();
    assert_eq!(nudges, 0, "a waiting orchestrator must not be nudged");
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p drover a_waiting_orchestrator_with_an_open_question -- --nocapture`
Expected: FAIL — a nudge event is logged (the stale loop injects/nudges past the grace window).

- [ ] **Step 3: Add the stale-loop guard.** In the `for agent in stale {` loop, immediately after the existing `if agent.id == SUPERVISOR_ID { continue; }` (herd.rs:744-746):

```rust
                if agent.id == SUPERVISOR_ID {
                    continue;
                }
                // P4d: an agent that asked the operator and is holding on
                // `receive --wait` is legitimately quiet — never nudge/inject or
                // loop-break it, or we corrupt the CLI mid-wait. It becomes
                // nudgeable again the instant its question is answered.
                if store.agent_has_open_question(&agent.id).unwrap_or(false) {
                    continue;
                }
```

- [ ] **Step 4: Guard the settle-prod.** In the settle block (herd.rs:895), wrap the orchestrator send so a waiting orchestrator is not nagged. Change:

```rust
                        if let Some(orchestrator) = self.find_by_role(store, "orchestrator") {
                            let _ = store.send_message(
```

to:

```rust
                        if let Some(orchestrator) = self.find_by_role(store, "orchestrator") {
                            if store.agent_has_open_question(&orchestrator).unwrap_or(false) {
                                // P4d: don't nag an orchestrator waiting on an answer.
                            } else {
                            let _ = store.send_message(
```

and close the added `else {` block after the existing `);` that ends the `send_message` call for the settle prod (before `let _ = store.log_event("herd_settled"...)`). Keep the `herd_settled` log + `set_meta(META_SETTLE_PRODDED_FOR...)` OUTSIDE the guard so the prod is still recorded as attempted (it fires next tick once answered).

- [ ] **Step 5: Guard both momentum prods.** In `momentum_pass`, before each `store.send_message(... &orch ...)` (herd.rs:1032) and `store.send_message(... &rev ...)` (herd.rs:1054) — actually only the orchestrator prod matters for clarification, but guard the orchestrator one:

```rust
            if let Some(orch) = self.find_by_role(store, "orchestrator") {
                if store.agent_has_open_question(&orch).unwrap_or(false) {
                    // P4d: waiting on an answer — not a stalled bottleneck.
                } else {
                let _ = store.send_message(
                    SUPERVISOR_ID,
                    &orch,
                    "Queue has work but nothing is claimed. Assign or re-assign now — keep the herd saturated.",
                    KIND_SYSTEM,
                    None,
                    None,
                );
                let _ = store.set_meta("momentum_orch_at", &now.to_string());
                let _ = store.log_event("momentum", Some(&orch), None, Some("queued_unclaimed"));
                actions.push("%DROVER-5-MOMENTUM: queue unclaimed — prodded the orchestrator".into());
                }
            }
```

- [ ] **Step 6: Run test to verify it passes**

Run: `cargo test -p drover a_waiting_orchestrator_with_an_open_question -- --nocapture`
Expected: PASS.

- [ ] **Step 7: Run the surrounding tick/momentum tests for regressions**

Run: `cargo test -p drover momentum -- --nocapture && cargo test -p drover settle -- --nocapture`
Expected: PASS (an orchestrator with NO open question is still nudged/prodded exactly as before).

- [ ] **Step 8: Commit**

```bash
git add src/herd.rs
git commit -m "feat(p4d): exempt an orchestrator with an open question from nudge/settle/momentum"
```

---

### Task 6: `drover ask --about/--default` + `inbox` shows the default

**Files:**
- Modify: `src/main.rs` — `Ask` variant (173-181), dispatch arm (566), `cmd_ask` (2383-2449), `cmd_inbox` (2683-2725).
- Test: `tests/cli.rs`.

**Interfaces:**
- Consumes: `store.insert_question` + `store.open_questions` (Task 3), `META_ACTIVE_ITEM` (herd.rs:59). Produces: `--about <item>` / `--default <value>` flags; `cmd_ask` records the active item + default; `inbox` prints the recommended default.

- [ ] **Step 1: Write the failing test** in `tests/cli.rs`:

```rust
#[test]
fn ask_records_default_and_inbox_shows_it() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "orch", "orchestrator");

    drover(tmp.path())
        .args(["ask", "rotate or slide?", "--as", "orch", "--default", "rotate-on-use", "--about", "auth-refresh"])
        .assert().success();

    // The stored question carries the item (task_id) and the default.
    let store = drover::open_store(tmp.path()).unwrap();
    let q = store.open_questions().unwrap().pop().expect("one open question");
    assert_eq!(q.item_id.as_deref(), Some("auth-refresh"));
    assert_eq!(q.default_answer.as_deref(), Some("rotate-on-use"));

    // inbox surfaces the recommended default to the operator.
    drover(tmp.path()).args(["inbox"]).assert().success()
        .stdout(predicate::str::contains("rotate-on-use"));
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p drover --test cli ask_records_default_and_inbox_shows_it`
Expected: FAIL — `unexpected argument '--default'`.

- [ ] **Step 3: Add the flags to the `Ask` variant** (main.rs:174-181):

```rust
    Ask {
        /// The question — quote it, or pass it as words
        question: Vec<String>,
        /// Who is asking; defaults to the online orchestrator.
        #[arg(long = "as")]
        as_agent: Option<String>,
        /// The recommended answer, so the operator can one-click Accept.
        #[arg(long)]
        default: Option<String>,
        /// The backlog item this question is about (defaults to the active item).
        #[arg(long)]
        about: Option<String>,
    },
```

- [ ] **Step 4: Thread the flags through the dispatch arm** (main.rs:566):

```rust
        Command::Ask { question, as_agent, default, about } => {
            cmd_ask(&question.join(" "), as_agent.as_deref(), default.as_deref(), about.as_deref())
        }
```

- [ ] **Step 5: Update `cmd_ask`'s signature + write path.** Change the signature and replace the `send_message`/`log_event` block (main.rs:2436-2447):

```rust
fn cmd_ask(question: &str, as_agent: Option<&str>, default: Option<&str>, about: Option<&str>) -> Result<()> {
```

and, after `drover::herd::ensure_supervisor_registered(&store)?;`, replace the `let id = store.send_message(...)?;` call with:

```rust
    // The active backlog item, unless the caller named one. A CACHE read
    // (META_ACTIVE_ITEM), never the backlog lock — matches the tick's contract.
    let item = about
        .map(str::to_string)
        .or_else(|| store.get_meta(drover::herd::META_ACTIVE_ITEM).ok().flatten());
    let id = store.insert_question(&asker, item.as_deref(), question, default)?;
    store.log_event("question_asked", Some(asker.as_str()), item.as_deref(), Some(question))?;
```

(Delete the now-replaced `send_message` + old `log_event("question_asked", ..., None, ...)` lines.)

- [ ] **Step 6: Show the default in `cmd_inbox`'s TEXT render — keep the `--json` branch on `MessageRecord`** *(GROUNDING BLOCKER — a wholesale swap breaks two CLI tests)*

The single `let questions = store.questions_for_supervisor()?;` (actual line ~2686, not the cited 2698) feeds BOTH the `--json` branch and the text render. `open_questions()` returns `QuestionRecord`, which has NO `kind`/`to_agent` fields — swapping it wholesale breaks `inbox_lists_only_unanswered_questions_for_the_supervisor` (asserts `kind`/`to_agent` on the JSON) and `reply_threads_answers_and_refuses_everything_else` (asserts `kind`). So **DECOUPLE the branches**: leave the `--json` branch reading `store.questions_for_supervisor()?` (MessageRecord — the `inbox --json` schema stays byte-identical), and fetch `store.open_questions()?` **only** for the text render, adding the recommended-default line. Adapt to the real structure (move the fetch into each branch, or fetch `open_questions()` inside the text arm). In the text loop, after the content lines:

```rust
            for line in question.content.lines() {
                println!("    {line}");
            }
            if let Some(def) = &question.default_answer {
                println!("    recommended: {def}");
            }
```

(`question.from_agent`, `question.id`, `question.created_at`, `question.content` are all present on `QuestionRecord`; the text loop works with it unchanged.)

- [ ] **Step 7: Run test to verify it passes**

Run: `cargo test -p drover --test cli ask_records_default_and_inbox_shows_it`
Expected: PASS.

- [ ] **Step 8: Run the existing ask/inbox/reply CLI tests for regressions**

Run: `cargo test -p drover --test cli ask_ && cargo test -p drover --test cli inbox_ && cargo test -p drover --test cli reply_`
Expected: PASS — **because Step 6 kept the `--json` branch on `MessageRecord`**, `inbox_lists_only_unanswered_questions_for_the_supervisor` and `reply_threads_answers_and_refuses_everything_else` (which assert `kind`/`to_agent` on the JSON) still hold, as do the phantom-supervisor + heartbeat + empty-input + reply-scope invariants (`insert_question` keeps `ensure_supervisor_registered` above it and `touch_agent` unchanged).

- [ ] **Step 9: Commit**

```bash
git add src/main.rs
git commit -m "feat(p4d): drover ask --about/--default; inbox shows the recommended default"
```

---

### Task 7: `Snapshot.questions`

**Files:**
- Modify: `src/snapshot.rs` — `Snapshot` struct (21-44) + `Snapshot::load` (46-82).
- Test: `src/snapshot.rs` (or its test module) — a load test.

**Interfaces:**
- Consumes: `store.open_questions()` (Task 3). Produces: `Snapshot.questions: Vec<crate::store::QuestionRecord>`, degrade-to-empty on error.

- [ ] **Step 1: Write the failing test** (mimic an existing snapshot load test; assert the field exists and populates). If snapshot.rs has no test module, add one:

```rust
#[cfg(test)]
mod p4d_tests {
    use super::*;
    #[test]
    fn snapshot_carries_open_questions() {
        let dir = std::env::temp_dir().join(format!("drover-snapq-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("herd.db")).unwrap();
        store.register_agent_unique(crate::herd::SUPERVISOR_ID, Some("drover"), None, None).unwrap();
        store.register_agent_unique("orch", Some("orchestrator"), None, None).unwrap();
        store.insert_question("orch", Some("it-1"), "q?", Some("d")).unwrap();
        let snap = Snapshot::load(&store, &dir).unwrap();
        assert_eq!(snap.questions.len(), 1);
        assert_eq!(snap.questions[0].default_answer.as_deref(), Some("d"));
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p drover snapshot_carries_open_questions -- --nocapture`
Expected: FAIL — `no field questions on Snapshot`.

- [ ] **Step 3: Add the struct field** after `gates` (snapshot.rs:39):

```rust
    /// Un-cleared dispatch gates (required|held) for the GUI tray (P4c, DSURF-F01).
    pub gates: Vec<crate::store::GatePending>,
    /// Open operator questions for the clarification tray (P4d).
    pub questions: Vec<crate::store::QuestionRecord>,
```

- [ ] **Step 4: Populate it in `Snapshot::load`** beside `gates` (snapshot.rs:79):

```rust
            gates: store.open_gates().unwrap_or_default(),
            // Degrade to empty on a store error, never fail the snapshot (DSURF-N05).
            questions: store.open_questions().unwrap_or_default(),
```

- [ ] **Step 5: Run test to verify it passes**

Run: `cargo test -p drover snapshot_carries_open_questions -- --nocapture`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add src/snapshot.rs
git commit -m "feat(p4d): Snapshot.questions projection (degrade-to-empty)"
```

---

### Task 8: `QuestionDto` + `ArenaDto.questions` + chronicle labels

**Files:**
- Modify: `gui/src-tauri/src/dto.rs` — new `QuestionDto` (near GateDto 270-277), `ArenaDto` (444-462), `build_arena_dto` gates block (585-593) + return literal (628-633) + `test_support::empty_arena` (687-695) + `fixture_snapshot` (~1012), `verb_of` (31-45).
- Modify: `src/snapshot.rs` — `event_label`/`event_severity` (144-171).
- Regenerate: `gui/ui/src/fixtures/arena.json` (golden).
- Test: `gui/src-tauri/src/dto.rs` `#[cfg(test)] mod tests`.

**Interfaces:**
- Consumes: `Snapshot.questions` (Task 7). Produces: `QuestionDto { id: i64, from_agent: String, text: String, ago: String, item_id: Option<String>, default_answer: Option<String> }` and `ArenaDto.questions: Vec<QuestionDto>`; `question_asked`/`question_answered` chronicle verbs.

- [ ] **Step 1: Write the failing test** in dto.rs `mod tests`:

```rust
#[test]
fn questions_project_open_operator_questions() {
    use drover::store::QuestionRecord;
    let ws = seed_workspace();
    let mut snap = fixture_snapshot();
    snap.questions = vec![QuestionRecord {
        id: 4127, from_agent: "orchestrator".into(), content: "rotate or slide?".into(),
        created_at: snap.now - 5000, item_id: Some("auth-refresh".into()),
        default_answer: Some("rotate-on-use".into()),
    }];
    let dto = build_arena_dto(&snap, ws.path());
    assert_eq!(dto.questions.len(), 1);
    assert_eq!(dto.questions[0].id, 4127);
    assert_eq!(dto.questions[0].text, "rotate or slide?");
    assert_eq!(dto.questions[0].item_id.as_deref(), Some("auth-refresh"));
    assert_eq!(dto.questions[0].default_answer.as_deref(), Some("rotate-on-use"));
}

#[test]
fn question_events_have_chronicle_verbs() {
    assert_eq!(verb_of("question_asked").0, "QUESTION");
    assert_eq!(verb_of("question_answered").0, "ANSWERED");
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p drover-gui questions_project -- --nocapture`
Expected: FAIL — `no field questions on ArenaDto`.

- [ ] **Step 3: Add `QuestionDto`** near GateDto (dto.rs:277):

```rust
/// A pending operator question for the clarification tray (P4d). `id` is the
/// MESSAGE id — the reply is keyed on it, never on `from_agent`.
#[derive(Debug, Clone, Serialize)]
pub struct QuestionDto {
    pub id: i64,
    pub from_agent: String,
    pub text: String,
    pub ago: String,
    pub item_id: Option<String>,
    pub default_answer: Option<String>,
}
```

- [ ] **Step 4: Add the `ArenaDto` field** after `gates` (dto.rs:459):

```rust
    pub gates: Vec<GateDto>,
    pub questions: Vec<QuestionDto>,
```

- [ ] **Step 5: Project it in `build_arena_dto`** after the gates block (dto.rs:593):

```rust
    let questions = snap
        .questions
        .iter()
        .map(|q| QuestionDto {
            id: q.id,
            from_agent: q.from_agent.clone(),
            text: q.content.clone(),
            ago: fmt_ago(q.created_at, snap.now),
            item_id: q.item_id.clone(),
            default_answer: q.default_answer.clone(),
        })
        .collect();
```

and place `questions,` in the return literal after `gates,` (dto.rs:630).

- [ ] **Step 6: Add the compile-guard field to `empty_arena`** (dto.rs:692, after `gates: vec![],`):

```rust
            gates: vec![],
            questions: vec![],
```

and to `fixture_snapshot` (snapshot literal, after its `gates: vec![]`, ~1013):

```rust
            gates: vec![],
            questions: vec![],
```

- [ ] **Step 7: Add chronicle labels.** In `src/snapshot.rs` `event_label` (170, before the `_` arm):

```rust
        "dispatch_parked" => ("PARKED", "v-red"),
        "question_asked" => ("QUESTION", "v-amber"),
        "question_answered" => ("ANSWERED", "v-green"),
        _ => ("PULSE", "v-dim"),
```

and in `event_severity` add `"question_asked"` to the WARN group (a pending question wants attention):

```rust
        "loop_break" | "lease_expired" | "dispatch_reclaim" | "gate_pending" | "gate_held"
        | "dispatch_strand" | "question_asked" => (13, "WARN"),
```

Map the same two kinds in dto.rs `verb_of` (dto.rs:44, before the `_` delegating arm) so the GUI chronicle shows them directly:

```rust
        "task_review" => ("REVIEW", "v-magenta"),
        "question_asked" => ("QUESTION", "v-amber"),
        "question_answered" => ("ANSWERED", "v-green"),
        _ => snapshot::event_label(kind),
```

- [ ] **Step 8: Run the tests**

Run: `cargo test -p drover-gui questions_project && cargo test -p drover-gui question_events_have_chronicle_verbs`
Expected: PASS.

- [ ] **Step 9: Regenerate the golden fixture** (it now must carry `questions`):

Run: `cargo test -p drover-gui regenerate_golden_fixture -- --ignored`
Then: `cargo test -p drover-gui golden_fixture_is_current`
Expected: PASS (arena.json now has a `"questions": []` key).

- [ ] **Step 10: Commit**

```bash
git add gui/src-tauri/src/dto.rs src/snapshot.rs gui/ui/src/fixtures/arena.json
git commit -m "feat(p4d): QuestionDto + ArenaDto.questions projection + question chronicle labels"
```

---

### Task 9: `reply` on the herd-action allow-list

**Files:**
- Modify: `gui/src-tauri/src/main.rs` — `ALLOWED` (531-547); allow-list test (1100-1112).
- Test: `gui/src-tauri/src/main.rs` `#[cfg(test)] mod`.

**Interfaces:**
- Produces: the `reply` verb → `["reply"]` argv, so the GUI may shell `drover reply <id> <text>`.

- [ ] **Step 1: Write the failing test** (extend the P4c allow-list test or add a sibling):

```rust
#[test]
fn allow_list_includes_p4d_reply_verb() {
    assert_eq!(lookup_allowed("reply"), Some(&["reply"][..]));
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p drover-gui allow_list_includes_p4d_reply_verb`
Expected: FAIL — `lookup_allowed("reply")` is `None`.

- [ ] **Step 3: Add the entry** to `ALLOWED` (main.rs:543, beside the gate verbs):

```rust
    ("gate_hold", &["gate", "hold"]),
    ("reply", &["reply"]),
    ("dispatch_mode", &["dispatch", "mode"]),
```

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test -p drover-gui allow_list_includes_p4d_reply_verb`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add gui/src-tauri/src/main.rs
git commit -m "feat(p4d): allow-list the reply herd-action verb"
```

---

### Task 10: TS contract — `Question` type + `Arena.questions` + `REPLY` action

**Files:**
- Modify: `gui/ui/src/types.ts` — new `Question` (near Gate 36-41), `Arena.questions` (138-156).
- Modify: `gui/ui/src/lib/actions.ts` — `ACTIONS.REPLY` (10-26), `VERB_WORDS.reply` (34-38).
- Test: `gui/ui/src/lib/actions.test.ts` (or a new test) — `commandLabel` for reply.

**Interfaces:**
- Produces: `interface Question { id: number; from_agent: string; text: string; ago: string; item_id: string | null; default_answer: string | null }`; `Arena.questions: Question[]`; `ACTIONS.REPLY = { key: "reply", label: "REPLY", irreversible: false, needsText: false }`. Consumed by Task 11.

- [ ] **Step 1: APPEND the failing test to the EXISTING `gui/ui/src/lib/actions.test.ts`** *(GROUNDING BLOCKER — the file already exists with a `describe("p4c dispatch write verbs", …)` block; do NOT overwrite it)*. The `import { ACTIONS, VERB_WORDS, commandLabel } from "./actions";` line is already at the top of the file — add ONLY the new `describe` block below the existing one (no new import line):

```ts
describe("reply action", () => {
  it("renders drover reply <id> <text> with quoting", () => {
    expect(ACTIONS.REPLY.key).toBe("reply");
    expect(VERB_WORDS.reply).toEqual(["reply"]);
    expect(commandLabel(ACTIONS.REPLY, ["4127", "back-fill sessions"]))
      .toBe('drover reply 4127 "back-fill sessions"');
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cd gui/ui && npx vitest run src/lib/actions.test.ts`
Expected: FAIL — `ACTIONS.REPLY` is undefined.

- [ ] **Step 3: Add the `Question` interface** in types.ts (after Gate, line 41):

```ts
/** Mirrors `QuestionDto` — a pending operator question (P4d). `id` is the
 * MESSAGE id the reply is keyed on. */
export interface Question {
  id: number;
  from_agent: string;
  text: string;
  ago: string;
  item_id: string | null;
  default_answer: string | null;
}
```

and add to `Arena` after `gates` (types.ts:154):

```ts
  gates: Gate[];
  questions: Question[];
```

- [ ] **Step 4: Add `REPLY`** to the `ACTIONS` object (actions.ts, after GATE_HOLD, line 24):

```ts
  GATE_HOLD:     { key: "gate_hold",     label: "HOLD",     irreversible: false, needsText: false },
  REPLY:         { key: "reply",         label: "REPLY",    irreversible: false, needsText: false },
  DISPATCH_MODE: { key: "dispatch_mode", label: "DISPATCH", irreversible: false, needsText: false },
```

and to `VERB_WORDS` (actions.ts:38):

```ts
  gate_approve: ["gate", "approve"], gate_hold: ["gate", "hold"], reply: ["reply"], dispatch_mode: ["dispatch", "mode"],
```

- [ ] **Step 5: Run test to verify it passes**

Run: `cd gui/ui && npx vitest run src/lib/actions.test.ts`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add gui/ui/src/types.ts gui/ui/src/lib/actions.ts gui/ui/src/lib/actions.test.ts
git commit -m "feat(p4d): TS Question type, Arena.questions, REPLY herd-action"
```

---

### Task 11: `QuestionsTray` component + Deck wiring

**Files:**
- Create: `gui/ui/src/components/QuestionsTray.tsx`
- Create: `gui/ui/src/components/QuestionsTray.test.tsx`
- Modify: `gui/ui/src/views/Deck.tsx` — import (16), `.dock` (135-138).
- Modify: `gui/ui/src/theme.css` — `.psec.questions` styles (append near the gates block, ~1510).
- Modify: `gui/ui/src/fixtures/arena.json` — already has `questions: []` from Task 8; no change needed unless seeding.

**Interfaces:**
- Consumes: `useGui(s => s.arena?.questions)`, `ACTIONS.REPLY`, `arena.roster` (for the asker's class/persona), `personaImage`/`roleEmblem`/`roleColor`. Produces: `<QuestionsTray onReply={(action, id, text) => void} />` — the Deck wraps it as `onOrder(action, [String(id), text])`.

- [ ] **Step 1: Write the failing test** — `QuestionsTray.test.tsx` (mimic `GatesTray.test.tsx`):

```tsx
import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import QuestionsTray from "./QuestionsTray";
import { ACTIONS } from "../lib/actions";
import { useGui } from "../store";
import type { Arena } from "../types";
import arenaFixture from "../fixtures/arena.json";

vi.mock("../api", () => ({ personaImage: vi.fn(async () => null) }));

const base = arenaFixture as unknown as Arena;
const q = {
  id: 4127, from_agent: "orchestrator", text: "rotate or slide?", ago: "3m",
  item_id: "auth-refresh", default_answer: "rotate-on-use",
};

describe("QuestionsTray", () => {
  beforeEach(() => useGui.getState().reset());

  it("renders nothing when there are no questions", () => {
    useGui.setState({ arena: { ...base, questions: [] } });
    const { container } = render(<QuestionsTray onReply={() => {}} />);
    expect(container.firstChild).toBeNull();
  });

  it("Accept recommended fires REPLY with the default value keyed on message id", () => {
    const onReply = vi.fn();
    useGui.setState({ arena: { ...base, questions: [q] } });
    render(<QuestionsTray onReply={onReply} />);
    expect(screen.getByText("rotate or slide?")).toBeInTheDocument();
    fireEvent.click(screen.getByText(/Accept recommended/i));
    expect(onReply).toHaveBeenCalledWith(ACTIONS.REPLY, 4127, "rotate-on-use");
  });

  it("Transmit reply sends the typed text keyed on message id", () => {
    const onReply = vi.fn();
    useGui.setState({ arena: { ...base, questions: [{ ...q, default_answer: null }] } });
    render(<QuestionsTray onReply={onReply} />);
    // No default → no Accept button.
    expect(screen.queryByText(/Accept recommended/i)).toBeNull();
    fireEvent.click(screen.getByText(/Respond/i));
    fireEvent.change(screen.getByRole("textbox"), { target: { value: "back-fill" } });
    fireEvent.click(screen.getByText(/Send/i));
    expect(onReply).toHaveBeenCalledWith(ACTIONS.REPLY, 4127, "back-fill");
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cd gui/ui && npx vitest run src/components/QuestionsTray.test.tsx`
Expected: FAIL — cannot resolve `./QuestionsTray`.

- [ ] **Step 3: Create `QuestionsTray.tsx`** — the Blend visual, own inline reply input, persona from the roster, keyed on message id:

```tsx
import { useEffect, useState } from "react";
import { ACTIONS, type ActionDef } from "../lib/actions";
import { useGui } from "../store";
import { personaImage } from "../api";
import { roleColor, roleEmblem } from "../lib/roles";

/** The pending-clarification tray (P4d): each open operator question as an
 * immersive "hail" from the asking agent, with the recommended default, the
 * backlog item, and a reply keyed on MESSAGE ID (never the agent — the P4c
 * misnavigation fix). Sits beside GatesTray on the write-capable Deck; empty →
 * renders nothing. Own inline reply input because the deck's onText seam carries
 * a single value with no id. */
export default function QuestionsTray({
  onReply,
}: {
  onReply: (action: ActionDef, id: number, text: string) => void;
}) {
  const questions = useGui((s) => s.arena?.questions ?? []);
  const roster = useGui((s) => s.arena?.roster ?? []);
  const personas = useGui((s) => s.personas);
  const [replying, setReplying] = useState<number | null>(null);
  const [draft, setDraft] = useState("");

  // Warm any uncached asker personas (SquadGrid pattern; render never blocks).
  useEffect(() => {
    for (const q of questions) {
      const cls = roster.find((r) => r.id === q.from_agent)?.class;
      if (cls && !useGui.getState().personas[cls]) void personaImage(cls);
    }
  }, [questions, roster]);

  if (questions.length === 0) return null;

  return (
    <div className="psec questions">
      <h4>
        Clarification <span className="r">{questions.length} awaiting you</span>
      </h4>
      <div className="qrows">
        {questions.map((q) => {
          const asker = roster.find((r) => r.id === q.from_agent);
          const cls = asker?.class ?? "orchestrator";
          const portrait = personas[cls];
          return (
            <div className="qrow" key={q.id}>
              <div className="qhead">
                <span className="pf" style={{ borderColor: roleColor(cls) }}>
                  {portrait ? (
                    <img src={portrait} alt={q.from_agent} />
                  ) : (
                    <span className="emb" style={{ color: roleColor(cls) }}>{roleEmblem(cls)}</span>
                  )}
                </span>
                <span className="who">{q.from_agent}</span>
                <span className="wait">◷ {q.ago}</span>
              </div>
              <div className="qtext">{q.text}</div>
              {q.default_answer && (
                <div className="qdefault">
                  <span className="lbl">Recommended</span>
                  <span className="pill">{q.default_answer}</span>
                </div>
              )}
              <div className="qmeta">
                {q.item_id && <span className="item">◈ {q.item_id}</span>}
                <span className="mid">#{q.id}</span>
              </div>
              {replying === q.id ? (
                <div className="qreply">
                  <input
                    autoFocus
                    value={draft}
                    placeholder="your answer…"
                    onChange={(e) => setDraft(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter" && draft.trim()) {
                        onReply(ACTIONS.REPLY, q.id, draft.trim());
                        setReplying(null); setDraft("");
                      }
                      if (e.key === "Escape") { setReplying(null); setDraft(""); }
                    }}
                  />
                  <button
                    type="button"
                    className="qbtn send"
                    onClick={() => {
                      if (draft.trim()) { onReply(ACTIONS.REPLY, q.id, draft.trim()); setReplying(null); setDraft(""); }
                    }}
                  >
                    ▸ Send
                  </button>
                </div>
              ) : (
                <div className="qbtns">
                  <button type="button" className="qbtn respond" onClick={() => { setReplying(q.id); setDraft(""); }}>
                    Respond
                  </button>
                  {q.default_answer && (
                    <button
                      type="button"
                      className="qbtn accept"
                      onClick={() => onReply(ACTIONS.REPLY, q.id, q.default_answer as string)}
                    >
                      Accept recommended
                    </button>
                  )}
                </div>
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
}
```

- [ ] **Step 4: Wire it into the Deck.** Add the import (Deck.tsx:16):

```tsx
import GatesTray from "../components/GatesTray";
import QuestionsTray from "../components/QuestionsTray";
```

and place it above GatesTray in the `.dock` (Deck.tsx:135-138):

```tsx
          <aside className="dock">
            <QuestionsTray onReply={(a, id, text) => onOrder(a, [String(id), text])} />
            <GatesTray onGate={(a, id) => onOrder(a, [id])} />
            <OrderLedger />
          </aside>
```

(`onOrder` routes a reversible action straight to `fire(action, [id, text])` → `herdAction("reply", [id, text])`; no confirm modal.)

- [ ] **Step 5: Add the styles** — append to `gui/ui/src/theme.css` after the gates block (~1510):

```css
/* P4d — clarification hail tray (Blend) */
.psec.questions h4 { color: var(--amber, #f59e0b); }
.psec.questions h4 .r { color: var(--amber, #f59e0b); opacity: 0.85; }
.psec.questions .qrows { display: flex; flex-direction: column; gap: 10px; }
.psec.questions .qrow { position: relative; border: 1px solid rgba(245,158,11,0.3); border-radius: 9px;
  background: linear-gradient(180deg, rgba(245,158,11,0.06), rgba(10,15,25,0.5)); padding: 11px 12px 11px 15px; }
.psec.questions .qrow::before { content: ""; position: absolute; left: 0; top: 0; bottom: 0; width: 2.5px;
  background: var(--amber, #f59e0b); box-shadow: 0 0 12px var(--amber, #f59e0b); }
.psec.questions .qhead { display: flex; align-items: center; gap: 8px; }
.psec.questions .pf { width: 34px; height: 34px; flex: none; border-radius: 7px; overflow: hidden;
  border: 1px solid rgba(245,158,11,0.55); display: grid; place-items: center; }
.psec.questions .pf img { width: 100%; height: 100%; object-fit: cover; }
.psec.questions .pf .emb { font-size: 16px; }
.psec.questions .who { font-family: var(--mono, monospace); color: var(--amber, #f59e0b); font-weight: 700; font-size: 12px; }
.psec.questions .wait { margin-left: auto; font-family: var(--mono, monospace); font-size: 10px; color: var(--dim, #94a3b8); }
.psec.questions .qtext { font-size: 12.5px; line-height: 1.42; color: var(--ink, #e2e8f0); margin: 9px 0 9px; }
.psec.questions .qdefault { display: flex; align-items: center; gap: 8px; margin-bottom: 8px; flex-wrap: wrap; }
.psec.questions .qdefault .lbl { font-size: 8.5px; letter-spacing: 0.16em; font-weight: 800; color: var(--ok, #4ade80); text-transform: uppercase; }
.psec.questions .qdefault .pill { font-family: var(--mono, monospace); font-size: 11px; color: var(--ok, #4ade80);
  border: 1px solid rgba(74,222,128,0.4); background: rgba(74,222,128,0.08); padding: 2px 9px; border-radius: 20px; }
.psec.questions .qmeta { display: flex; align-items: center; gap: 8px; margin-bottom: 10px; flex-wrap: wrap; }
.psec.questions .qmeta .item { font-size: 10px; color: var(--cyan, #22d3ee); border: 1px dashed rgba(34,211,238,0.5); padding: 1px 8px; border-radius: 12px; }
.psec.questions .qmeta .mid { font-family: var(--mono, monospace); font-size: 10px; color: var(--ghost, #72839a); }
.psec.questions .qbtns { display: flex; gap: 7px; }
.psec.questions .qbtn { flex: 1; font-size: 10.5px; letter-spacing: 0.05em; font-weight: 700; padding: 7px 8px;
  border-radius: 6px; border: 1px solid var(--line2, #2a2f3a); background: transparent; color: inherit; cursor: pointer; text-transform: uppercase; }
.psec.questions .qbtn.respond { border-color: var(--amber, #f59e0b); color: var(--amber, #f59e0b); }
.psec.questions .qbtn.accept { border-color: rgba(74,222,128,0.5); color: var(--ok, #4ade80); }
.psec.questions .qreply { display: flex; gap: 7px; }
.psec.questions .qreply input { flex: 1; background: rgba(4,7,14,0.7); border: 1px solid var(--amber, #f59e0b);
  border-radius: 6px; color: var(--ink, #e2e8f0); font-family: var(--mono, monospace); font-size: 11.5px; padding: 7px 9px; outline: none; }
.psec.questions .qbtn.send { flex: none; border-color: var(--amber, #f59e0b); background: var(--amber, #f59e0b); color: #05070d; }
```

- [ ] **Step 6: Run the tests**

Run: `cd gui/ui && npx vitest run src/components/QuestionsTray.test.tsx`
Expected: PASS.

- [ ] **Step 7: Commit**

```bash
git add gui/ui/src/components/QuestionsTray.tsx gui/ui/src/components/QuestionsTray.test.tsx gui/ui/src/views/Deck.tsx gui/ui/src/theme.css
git commit -m "feat(p4d): immersive QuestionsTray on the Command Deck (reply keyed on message id)"
```

---

### Task 12: VOX cue on a new question

**Files:**
- Modify: `gui/ui/src/api.ts` — the `events` listener (41-46).
- Create: `gui/ui/src/lib/chime.ts` (testable helper + audio wrapper).
- Test: `gui/ui/src/lib/chime.test.ts`.

**Interfaces:**
- Consumes: the `events` feed batch (each `FeedItem` with `kind`). Produces: a short WebAudio chime when a `question_asked` feed row first arrives. Store stays pure (audio lives in api.ts, the one file allowed side effects).

- [ ] **Step 1: Write the failing test** — `chime.test.ts` (test the pure decision, not the audio):

```ts
import { describe, expect, it } from "vitest";
import { hasNewQuestion } from "./chime";
import type { FeedItem } from "../types";

const item = (id: number, kind: string): FeedItem =>
  ({ id, ts: 0, ago: "", kind, verb: "", color_class: "", agent: null, detail: null, task_id: null });

describe("hasNewQuestion", () => {
  it("is true when the batch contains a question_asked row", () => {
    expect(hasNewQuestion([item(1, "send"), item(2, "question_asked")])).toBe(true);
  });
  it("is false otherwise", () => {
    expect(hasNewQuestion([item(1, "send"), item(2, "nudge")])).toBe(false);
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cd gui/ui && npx vitest run src/lib/chime.test.ts`
Expected: FAIL — cannot resolve `./chime`.

- [ ] **Step 3: Create `chime.ts`**:

```ts
import type { FeedItem } from "../types";

/** True iff a feed batch introduces a fresh operator question (P4d cue). */
export function hasNewQuestion(batch: FeedItem[]): boolean {
  return batch.some((it) => it.kind === "question_asked");
}

/** A short two-tone hail chime via WebAudio. Best-effort: silently no-ops if
 * the browser blocks audio (no user gesture yet) — the visual tray is the
 * primary cue, this is ambience. */
export function playQuestionChime(): void {
  try {
    const Ctx = (window.AudioContext || (window as unknown as { webkitAudioContext: typeof AudioContext }).webkitAudioContext);
    const ctx = new Ctx();
    const now = ctx.currentTime;
    for (const [i, freq] of [880, 1174.66].entries()) {
      const osc = ctx.createOscillator();
      const gain = ctx.createGain();
      osc.type = "sine";
      osc.frequency.value = freq;
      const t = now + i * 0.12;
      gain.gain.setValueAtTime(0.0001, t);
      gain.gain.exponentialRampToValueAtTime(0.12, t + 0.02);
      gain.gain.exponentialRampToValueAtTime(0.0001, t + 0.18);
      osc.connect(gain).connect(ctx.destination);
      osc.start(t);
      osc.stop(t + 0.2);
    }
    setTimeout(() => void ctx.close(), 600);
  } catch {
    /* audio unavailable — visual tray is the primary cue */
  }
}
```

- [ ] **Step 4: Fire it from the `events` listener** — api.ts (41-46). Respect the VOX mute toggle (honest: muting VOX mutes the chime):

```ts
  unlisten.push(
    await listen<FeedItem[]>("events", (e) => {
      useGui.getState().appendEvents(e.payload);
      markLive();
      if (!useGui.getState().voxMuted && hasNewQuestion(e.payload)) playQuestionChime();
    }),
  );
```

and add the import at the top of api.ts:

```ts
import { hasNewQuestion, playQuestionChime } from "./lib/chime";
```

- [ ] **Step 5: Run test to verify it passes**

Run: `cd gui/ui && npx vitest run src/lib/chime.test.ts`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add gui/ui/src/lib/chime.ts gui/ui/src/lib/chime.test.ts gui/ui/src/api.ts
git commit -m "feat(p4d): VOX hail chime when a new operator question arrives"
```

---

### Task 13: Version bump + docs + full gate

**Files:**
- Modify: `Cargo.toml` (drover) + `gui/src-tauri/Cargo.toml` → `0.13.0`; the version-pin test (`tests/cli.rs`).
- Modify: `docs/backlog.md` or a new `docs/clarification.md` (a short operator note).

**Interfaces:** none (release mechanics).

- [ ] **Step 1: Bump both crate versions to `0.13.0`** and update the `version_and_dependency_surface_pinned` test's pinned strings in `tests/cli.rs` to `0.13.0`.

- [ ] **Step 2: Add a short doc** `docs/clarification.md` describing the ask→wait→resume loop, `drover ask --default/--about`, `drover reply`, and the Deck QuestionsTray.

- [ ] **Step 3: Run the FULL gate**

Run: `./gate.sh`
Expected: GREEN — drover lib + bin + CLI + telemetry; gui crate `cargo test`; vitest; clippy `-D warnings` + fmt both crates; tsc + vite build. **This commit (the bump) MUST be green before merge.**

- [ ] **Step 4: Commit**

```bash
git add Cargo.toml gui/src-tauri/Cargo.toml tests/cli.rs docs/clarification.md
git commit -m "chore(p4d): bump v0.13.0 + clarification doc + green gate"
```

---

## Self-Review

**1. Spec coverage:**
- §4a doctrine → Task 4. ✅
- §4b stale/nudge exemption (`agent_has_open_question` + stale/settle/momentum guards) → Tasks 2, 5. ✅
- §4c item scoping → Task 3/6 **via reused `task_id`** (documented simplification of the spec's dedicated-`item_id` column — see Global Constraints DESIGN NOTE). ✅ (deviation flagged)
- §4c `answer_default` → Tasks 1, 3, 6. ✅
- §4d QuestionsTray / Snapshot.questions / QuestionDto / reply herd-action / chronicle labels / VOX cue → Tasks 7–12. ✅
- D1 auto-resume (no code) — inherent; no task needed (the answer wakes `receive --wait`). ✅
- D2 item-level advisory (no backlog Status) — no task; nothing added to the state machine. ✅
- D6 Accept-recommended hidden when no default → Task 11 test asserts it. ✅
- Acceptance "gate the bump before merge" → Task 13. ✅

**2. Placeholder scan:** No TBD/TODO; every code step carries real code. The settle-prod guard (Task 5 Step 4) is described as a wrap rather than a full re-paste because the surrounding block is long — the implementer must keep the `herd_settled` log + `set_meta` OUTSIDE the guard (stated). Acceptable (structural instruction + the exact guard code given).

**3. Type consistency:** `QuestionRecord` (store) → `Snapshot.questions: Vec<QuestionRecord>` → `QuestionDto { id, from_agent, text, ago, item_id, default_answer }` → TS `Question { id, from_agent, text, ago, item_id, default_answer }`. `ACTIONS.REPLY.key === "reply"` matches `VERB_WORDS.reply` and the Rust `ALLOWED` `"reply"`. Reply args `[String(id), text]` match `drover reply <id> <text>`. `open_questions` maps `task_id → item_id` and projects `answer_default → default_answer`. Consistent.

**One flagged deviation for your review:** the spec called for a dedicated `messages.item_id` column; grounding showed that adding a column to `MessageRecord` ripples through `map_message_row` + every message SELECT + the read-only projection, whereas the already-plumbed `task_id` column is free and honest for a `KIND_QUESTION`. The plan reuses `task_id` and gives only the genuinely-new `answer_default` its own (isolated) column. Net: same user-visible behavior, materially smaller blast radius. If you'd rather hold to a dedicated `item_id` column for semantic purity, say so and I'll restructure Task 1/3.
