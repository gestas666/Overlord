use anyhow::{bail, Context, Result};
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::Path;

use crate::util::{now_ms, short_task_id};

pub const KIND_NOTE: &str = "note";
pub const KIND_TASK_ASSIGNED: &str = "task_assigned";
pub const KIND_NUDGE: &str = "nudge";
pub const KIND_SYSTEM: &str = "system";
/// A message the herd is asking the *operator* — the return leg of the
/// human↔orchestrator channel. Kind-scoped queries depend on this being
/// distinct from `KIND_NOTE`: `drover` is a permanently registered agent and
/// every `@all` broadcast lands unread in its mailbox.
pub const KIND_QUESTION: &str = "question";

pub const TASK_QUEUED: &str = "queued";
pub const TASK_CLAIMED: &str = "claimed";
pub const TASK_REVIEW: &str = "review";
pub const TASK_DONE: &str = "done";
pub const TASK_CANCELLED: &str = "cancelled";

pub const TASK_LEASE_MS: i64 = 15 * 60 * 1000;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct AgentRecord {
    pub id: String,
    pub role: String,
    pub joined_at: i64,
    pub last_seen: Option<i64>,
    pub status: String,
    pub archived_at: Option<i64>,
    pub client_type: Option<String>,
    pub pane_id: Option<String>,
    pub branch: Option<String>,
    pub worktree: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct MessageRecord {
    pub id: i64,
    pub from_agent: String,
    pub to_agent: String,
    pub content: String,
    pub created_at: i64,
    pub read_at: Option<i64>,
    pub kind: String,
    pub task_id: Option<String>,
    pub reply_to: Option<i64>,
    /// When the OPERATOR answered this `question` — its terminal state, and
    /// deliberately not `read_at`. Delivery and resolution are different
    /// lifecycles: `drover receive drover` marks the supervisor's mail read
    /// (as it does for every agent), and that must not close a question
    /// nobody has answered. `None` on every other kind of message.
    pub answered_at: Option<i64>,
}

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
    /// Whether the asker is still `active` — i.e. whether an answer to this
    /// question can be delivered at all. `Store::answer_question` refuses a
    /// departed asker inside its own transaction (BACK-F14), so without this
    /// the operator's only way to learn a question was unanswerable was to try
    /// answering it. P8: `main.rs:cmd_inbox`'s human arm marks a `false` row and
    /// names `drover reply --close`. Projected by [`Store::open_questions`]
    /// alone — `MessageRecord` (and therefore `inbox --json`) is unchanged.
    pub asker_active: bool,
}

/// What [`Store::close_orphaned_question`] actually did — every branch of it
/// decided under the one write lock.
///
/// A `bool` return could only say *"I won the CAS"*, so the caller had to
/// re-derive the rest from a read of its own; `main.rs:cmd_reply` did exactly
/// that and could therefore print *"<asker> was told"* about a close the store
/// had decided to deliver nothing for (the asker left between the two reads), or
/// stay silent about one it had. Returning the outcome makes the receipt and the
/// write the same fact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseOutcome {
    /// Another writer stamped `answered_at` first — answered or closed. Nothing
    /// at all was written by this call.
    AlreadyResolved,
    /// The question is retired. `asker_woken` is whether the asker was still
    /// `active` under that write lock and so holds the threaded notice; an
    /// archived asker is deliberately delivered NOTHING (BACK-F14).
    Closed { asker_woken: bool },
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TaskRecord {
    pub id: String,
    pub title: String,
    pub body: String,
    pub created_by: String,
    pub assigned_to: Option<String>,
    pub status: String,
    pub priority: i64,
    pub lease_expires_at: Option<i64>,
    pub attempts: i64,
    pub result_summary: Option<String>,
    pub review_note: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub completed_at: Option<i64>,
    /// The worker role a *pooled* task auto-dispatches to (P4b-2). `None` for a
    /// pinned/legacy task — its honest state; the dispatch predicate
    /// (`assigned_to IS NULL AND target_role IS NOT NULL`) never touches it.
    pub target_role: Option<String>,
}

/// Result of `add_task_dep` — honest about whether a row was actually written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddDepOutcome {
    Added,
    AlreadyPresent,
}

/// Result of `remove_task_dep`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoveDepOutcome {
    Removed,
    NotPresent,
}

/// A still-open dispatch gate for the operator's tray (P4c, DSURF-F01): a task
/// whose `meta[gate:<id>]` is `required` OR `held` (not yet `approved`), paired
/// with its state — `TaskRecord` carries no gate field, so the state rides
/// alongside. Unlike `pending_gates` (required-only, for `inbox`), held gates
/// stay visible so the GUI can offer an APPROVE to release them (dec. 4).
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct GatePending {
    pub state: String,
    pub task: TaskRecord,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct EventRecord {
    pub id: i64,
    pub ts: i64,
    pub kind: String,
    pub agent: Option<String>,
    pub task_id: Option<String>,
    pub detail: Option<String>,
}

#[derive(Debug)]
pub struct Store {
    conn: Connection,
    /// Whether `messages.answered_at` (BACK-F13a) existed in this file **at the
    /// moment this handle was opened**. Always true through `Store::open`, which
    /// migrates it in. False for a herd.db last written by a pre-0.9.0 drover and
    /// opened through `open_read_only`, which never migrates (GUI-N01) — see
    /// `answered_at_projection`.
    ///
    /// It is a property of the open, not of the file: a long-lived read-only
    /// handle (the GUI watcher holds one for a whole session) keeps reporting
    /// `false` even after a 0.9.0 writer migrates the column underneath it, so
    /// `answered_at` reads back as `None` until the handle is reopened. Inert
    /// today — no DTO or UI surface reads the field — but a GUI surface that
    /// renders it would show a stale "unanswered" for the life of the session.
    messages_have_answered_at: bool,
    /// Whether `messages.answer_default` (P4d) existed at open. Always true
    /// through `Store::open`; probed in `open_read_only`. Same open-not-file
    /// contract as `messages_have_answered_at` — see `answer_default_projection`.
    messages_have_answer_default: bool,
    /// Whether `tasks.target_role` (DISP-N02) existed at open time — the exact
    /// analog of `messages_have_answered_at`. True through `Store::open` (which
    /// migrates it in); probed in `open_read_only` (which never migrates,
    /// GUI-N01) and consumed by `target_role_projection` so a v0.10.0 herd.db
    /// reads the field as NULL rather than failing the whole snapshot.
    tasks_have_target_role: bool,
    /// Whether the `task_deps` table (P4b-1) existed at open. Always true through
    /// `Store::open` (the migration creates it); probed in `open_read_only`, which
    /// never migrates (GUI-N01). A pre-v0.10 herd.db opened by the GUI watcher
    /// lacks it, so `all_task_deps` short-circuits to empty rather than erroring.
    /// A property of the OPEN, not the file — the long-lived read-only handle
    /// keeps its open-time value, exactly like `tasks_have_target_role`.
    task_deps_table_exists: bool,
}

/// One task released by [`Store::retire_agent`], so the caller can tell the
/// operator what moved instead of the old blanket "unread work was preserved".
#[derive(Debug, Clone)]
pub struct ReclaimedTask {
    pub id: String,
    /// `true` — the task was ROUTED (it carries a `target_role`) and went back
    /// to the dispatch pool for any live worker of that role. `false` — it was
    /// PINNED and is still assigned to the agent that just left, waiting for
    /// that id to re-register on the next `drover up`.
    pub pooled: bool,
}

/// BEGIN IMMEDIATE transaction guard: takes the write lock up front so
/// `busy_timeout` applies. A DEFERRED read-then-write under WAL fails with
/// SQLITE_BUSY_SNAPSHOT the moment another process commits in between — and
/// that error is deliberately NOT retried by the busy handler.
struct ImmediateTx<'c> {
    conn: &'c Connection,
    done: bool,
}

impl<'c> ImmediateTx<'c> {
    fn begin(conn: &'c Connection) -> Result<Self> {
        conn.execute_batch("BEGIN IMMEDIATE")?;
        Ok(Self { conn, done: false })
    }

    fn commit(mut self) -> Result<()> {
        self.conn.execute_batch("COMMIT")?;
        self.done = true;
        Ok(())
    }

    fn execute<P: rusqlite::Params>(&self, sql: &str, params: P) -> rusqlite::Result<usize> {
        self.conn.execute(sql, params)
    }
}

impl Drop for ImmediateTx<'_> {
    fn drop(&mut self) {
        if !self.done {
            let _ = self.conn.execute_batch("ROLLBACK");
        }
    }
}

/// Agent ids and role names become file names (session tokens, lock files,
/// role prompts) and shell-injected text — keep them boring.
pub fn validate_name(kind: &str, name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && !name.contains("..");
    if !ok {
        bail!(
            "invalid {kind} '{name}': use letters, digits, '-', '_', '.' (start with a letter or digit, max 64 chars)"
        );
    }
    Ok(())
}

/// The column names of `table`, in declaration order.
fn table_columns(conn: &Connection, table: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let cols: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .filter_map(|r| r.ok())
        .collect();
    Ok(cols)
}

/// Additive column migration: adds `column` to `table` if not already present,
/// so existing databases upgrade in place without a destructive rebuild.
fn ensure_column(conn: &Connection, table: &str, column: &str, ddl: &str) -> Result<()> {
    let cols = table_columns(conn, table)?;
    if !cols.iter().any(|c| c == column) {
        conn.execute(
            &format!("ALTER TABLE {table} ADD COLUMN {column} {ddl}"),
            [],
        )?;
    }
    Ok(())
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)
            .with_context(|| format!("failed to open database: {}", path.display()))?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             PRAGMA busy_timeout=5000;
             PRAGMA foreign_keys=ON;",
        )?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS agents (
                id TEXT PRIMARY KEY,
                role TEXT NOT NULL,
                joined_at INTEGER NOT NULL,
                session_token TEXT,
                last_seen INTEGER,
                status TEXT NOT NULL DEFAULT 'active',
                archived_at INTEGER,
                client_type TEXT,
                pane_id TEXT
             );
             CREATE TABLE IF NOT EXISTS messages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                from_agent TEXT NOT NULL,
                to_agent TEXT NOT NULL,
                content TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                read_at INTEGER,
                kind TEXT NOT NULL DEFAULT 'note',
                task_id TEXT,
                reply_to INTEGER
             );
             CREATE INDEX IF NOT EXISTS idx_messages_unread
                ON messages(to_agent) WHERE read_at IS NULL;
             CREATE TABLE IF NOT EXISTS tasks (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                body TEXT NOT NULL,
                created_by TEXT NOT NULL,
                assigned_to TEXT,
                status TEXT NOT NULL,
                priority INTEGER NOT NULL DEFAULT 1,
                lease_expires_at INTEGER,
                attempts INTEGER NOT NULL DEFAULT 0,
                result_summary TEXT,
                review_note TEXT,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                completed_at INTEGER
             );
             CREATE TABLE IF NOT EXISTS task_deps (
                task_id       TEXT NOT NULL,
                depends_on_id TEXT NOT NULL,
                PRIMARY KEY (task_id, depends_on_id)
             );
             CREATE INDEX IF NOT EXISTS idx_task_deps_dependent ON task_deps(depends_on_id);
             CREATE TABLE IF NOT EXISTS events (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                ts INTEGER NOT NULL,
                kind TEXT NOT NULL,
                agent TEXT,
                task_id TEXT,
                detail TEXT
             );
             CREATE INDEX IF NOT EXISTS idx_events_ts ON events(ts);",
        )?;
        ensure_column(&conn, "agents", "branch", "TEXT")?;
        ensure_column(&conn, "agents", "worktree", "TEXT")?;
        // A question's terminal column. Additive so a herd.db written by an
        // older drover upgrades in place: every existing row reads NULL, i.e.
        // "not answered", which is the honest state for a question and inert
        // for every other kind.
        ensure_column(&conn, "messages", "answered_at", "INTEGER")?;
        // A question's optional recommended answer (P4d). Additive/nullable:
        // legacy rows and non-question messages read NULL honestly. Read on the
        // GUI read-only path via `open_questions`, so it needs a projection.
        ensure_column(&conn, "messages", "answer_default", "TEXT")?;
        // A pooled task's target worker role (DISP-N02). Additive, nullable, no
        // default — a legacy/pinned task's honest state is NULL and the dispatch
        // predicate keys on `target_role IS NOT NULL`.
        ensure_column(&conn, "tasks", "target_role", "TEXT")?;
        Ok(Self {
            conn,
            messages_have_answered_at: true,
            messages_have_answer_default: true,
            tasks_have_target_role: true,
            task_deps_table_exists: true,
        })
    }

    /// Open an existing herd DB as a pure observer (the GUI path, GUI-N01).
    /// Never creates the file, never migrates schema. Prefers the OS-level
    /// read-only flag; if SQLite refuses (a WAL db whose -shm cannot be
    /// created by a read-only handle), falls back to a normal open — and in
    /// BOTH cases pins the connection with `PRAGMA query_only=ON`, so every
    /// write statement errors at the SQL layer.
    pub fn open_read_only(path: &Path) -> Result<Self> {
        use rusqlite::OpenFlags;
        if !path.exists() {
            bail!(
                "no herd database at {} — start a herd with `drover up` first",
                path.display()
            );
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = match Connection::open_with_flags(path, flags) {
            Ok(conn) => conn,
            Err(_) => Connection::open(path)
                .with_context(|| format!("failed to open database: {}", path.display()))?,
        };
        conn.execute_batch("PRAGMA query_only=ON; PRAGMA busy_timeout=5000;")?;
        // Detected, never repaired: this handle must not write the operator's
        // database, so a file that predates `messages.answered_at` is READ as
        // it is (see `answered_at_projection`).
        let messages_have_answered_at = table_columns(&conn, "messages")?
            .iter()
            .any(|c| c == "answered_at");
        let messages_have_answer_default = table_columns(&conn, "messages")?
            .iter()
            .any(|c| c == "answer_default");
        // Same detect-never-repair contract for `tasks.target_role`: a herd.db
        // last written by v0.10.0 lacks it, and this handle must not migrate the
        // operator's file (GUI-N01) — see `target_role_projection`.
        let tasks_have_target_role = table_columns(&conn, "tasks")?
            .iter()
            .any(|c| c == "target_role");
        // Whole-table probe: PRAGMA table_info on a missing table returns zero
        // rows without erroring, so a non-empty column list means the table exists.
        let task_deps_table_exists = !table_columns(&conn, "task_deps")?.is_empty();
        Ok(Self {
            conn,
            messages_have_answered_at,
            messages_have_answer_default,
            tasks_have_target_role,
            task_deps_table_exists,
        })
    }

    /// The last item of the `messages` projection `map_message_row` expects.
    ///
    /// `answered_at` is the one column a herd.db in the wild can lack: 0.9.0
    /// added it, `Store::open` migrates it in additively, and `open_read_only`
    /// deliberately does neither (GUI-N01 — a GUI must never write the
    /// operator's database). Against a file last written by 0.8.0 the literal
    /// column name therefore failed the query outright, and the GUI could not
    /// open the workspace at all. Selecting `NULL` instead yields exactly what
    /// the migration itself produces for rows written before the column
    /// existed — "not answered" — so the read-only snapshot degrades in the
    /// one field rather than in whole.
    ///
    /// Only `recent_messages` needs this: it is the only message read a
    /// read-only `Store` can reach (`Snapshot::load`, which is the GUI's and
    /// the watcher's single entry point). Every other message `SELECT` runs
    /// behind a write path whose `Store::open` has already migrated the file.
    fn answered_at_projection(&self) -> &'static str {
        if self.messages_have_answered_at {
            "answered_at"
        } else {
            "NULL AS answered_at"
        }
    }

    fn answer_default_projection(&self) -> &'static str {
        if self.messages_have_answer_default {
            "answer_default"
        } else {
            "NULL AS answer_default"
        }
    }

    /// The trailing column of the `tasks` projection `map_task_row` expects —
    /// the exact analog of `answered_at_projection` for the P4b-2 `target_role`
    /// column. A v0.10.0 `herd.db` opened read-only (the GUI Snapshot path,
    /// GUI-N01) lacks the column; selecting `NULL AS target_role` yields the
    /// same "no target role" the migration produces for legacy rows, so the
    /// read-only snapshot degrades in the one field rather than failing whole.
    fn target_role_projection(&self) -> &'static str {
        if self.tasks_have_target_role {
            "target_role"
        } else {
            "NULL AS target_role"
        }
    }

    /// The full `tasks` SELECT that `map_task_row` maps, with the `target_role`
    /// projection composed in as the trailing column so every task read (the
    /// read-only GUI path included) tolerates a pre-migration db.
    fn task_select(&self) -> String {
        format!(
            "{TASK_SELECT_COLS}, {} FROM tasks",
            self.target_role_projection()
        )
    }

    /// SQLite's data_version changes whenever another connection commits.
    /// Cheap enough to poll every 25ms — this is what makes drover feel instant.
    pub fn data_version(&self) -> Result<i64> {
        let v: i64 = self
            .conn
            .query_row("PRAGMA data_version", [], |row| row.get(0))?;
        Ok(v)
    }

    // --- meta ---

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn get_meta(&self, key: &str) -> Result<Option<String>> {
        let value = self
            .conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(value)
    }

    pub fn delete_meta(&self, key: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM meta WHERE key = ?1", [key])?;
        Ok(())
    }

    /// Delete `key` only if it still holds `expected`, returning whether THIS
    /// caller was the one that removed it.
    ///
    /// A compare-and-delete, for meta rows that represent a one-shot claim
    /// rather than a setting. Two supervisors can tick the same herd at once
    /// (`drover herd` headless and the thread inside `drover dash`), so a
    /// read-then-act on a key like the spend ceiling is a race: both read the
    /// same deadline, both decide to stop the herd, and the second logs a
    /// duplicate terminal event over an already-archived roster. Whoever wins
    /// this single statement owns the action; the loser sees `false` and does
    /// nothing.
    pub fn claim_meta(&self, key: &str, expected: &str) -> Result<bool> {
        let removed = self.conn.execute(
            "DELETE FROM meta WHERE key = ?1 AND value = ?2",
            [key, expected],
        )?;
        Ok(removed > 0)
    }

    /// Millisecond timestamp stored under `key`, tolerating missing/empty/junk.
    pub fn meta_timestamp(&self, key: &str) -> Result<Option<i64>> {
        Ok(self
            .get_meta(key)?
            .and_then(|s| s.parse::<i64>().ok())
            .filter(|v| *v > 0))
    }

    pub fn set_goal(&self, set_by: &str, goal: &str) -> Result<()> {
        self.set_meta("goal", goal)?;
        self.set_meta("goal_set_at", &now_ms().to_string())?;
        self.log_event("goal_set", Some(set_by), None, Some(goal))?;
        Ok(())
    }

    pub fn goal(&self) -> Result<Option<String>> {
        self.get_meta("goal")
    }

    pub fn set_goal_mode(&self, mode: &str) -> Result<()> {
        anyhow::ensure!(
            matches!(mode, "plan" | "create" | "prompt"),
            "invalid mode: {mode}"
        );
        self.set_meta("goal_mode", mode)
    }

    pub fn goal_mode(&self) -> Result<String> {
        Ok(self
            .get_meta("goal_mode")?
            .unwrap_or_else(|| "create".to_string()))
    }

    // --- gates (DISP-F06) ---

    /// Set the dispatch-gate marker for `task_id` — `meta[gate:<id>]` ∈
    /// {required, approved, held}. `required` is written silently (the
    /// orchestrator's `--gate` at create); a transition INTO `approved`/`held`
    /// logs the matching operator-audit event, and ONLY a real transition does
    /// — a re-approve of an already-approved gate is a no-op, keeping the verb
    /// idempotent and the chronicle honest.
    pub fn set_gate(&self, task_id: &str, state: &str) -> Result<()> {
        let key = format!("gate:{task_id}");
        if self.get_meta(&key)?.as_deref() == Some(state) {
            return Ok(());
        }
        self.set_meta(&key, state)?;
        match state {
            "approved" => {
                self.log_event("gate_approved", None, Some(task_id), None)?;
            }
            "held" => {
                self.log_event("gate_held", None, Some(task_id), None)?;
            }
            _ => {}
        }
        Ok(())
    }

    /// The gate state for `task_id`, or `None` if it was never flagged.
    pub fn gate_state(&self, task_id: &str) -> Result<Option<String>> {
        self.get_meta(&format!("gate:{task_id}"))
    }

    /// Still-`required` gates, priority-then-age ordered — the operator's
    /// "needs me" surface for `drover inbox` and `drover dispatch status`.
    /// Scans the `meta` gate markers and re-reads each live task through
    /// `get_task` (so the read composes the `target_role` projection); a marker
    /// whose task was cancelled/cleaned is silently skipped.
    pub fn pending_gates(&self) -> Result<Vec<TaskRecord>> {
        let ids: Vec<String> = {
            let mut stmt = self
                .conn
                .prepare("SELECT key FROM meta WHERE key LIKE 'gate:%' AND value = 'required'")?;
            let rows = stmt
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };
        let mut tasks = Vec::new();
        for key in ids {
            let task_id = key.strip_prefix("gate:").unwrap_or(&key);
            if let Some(t) = self.get_task(task_id)? {
                tasks.push(t);
            }
        }
        tasks.sort_by(|a, b| {
            b.priority
                .cmp(&a.priority)
                .then_with(|| a.created_at.cmp(&b.created_at))
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(tasks)
    }

    /// Every un-cleared gate — `required` OR `held` — priority-then-age ordered,
    /// each paired with its state (DSURF-F01). Re-reads each task via `get_task`
    /// (composing the `target_role` projection, so it tolerates a pre-migration
    /// db); a marker whose task was cancelled/cleaned is silently skipped.
    pub fn open_gates(&self) -> Result<Vec<GatePending>> {
        let rows: Vec<(String, String)> = {
            let mut stmt = self.conn.prepare(
                "SELECT key, value FROM meta \
                 WHERE key LIKE 'gate:%' AND value IN ('required', 'held')",
            )?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };
        let mut gates = Vec::new();
        for (key, state) in rows {
            let task_id = key.strip_prefix("gate:").unwrap_or(&key);
            if let Some(task) = self.get_task(task_id)? {
                gates.push(GatePending { state, task });
            }
        }
        gates.sort_by(|a, b| {
            b.task
                .priority
                .cmp(&a.task.priority)
                .then_with(|| a.task.created_at.cmp(&b.task.created_at))
                .then_with(|| a.task.id.cmp(&b.task.id))
        });
        Ok(gates)
    }

    // --- events ---

    pub fn log_event(
        &self,
        kind: &str,
        agent: Option<&str>,
        task_id: Option<&str>,
        detail: Option<&str>,
    ) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO events (ts, kind, agent, task_id, detail) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![now_ms(), kind, agent, task_id, detail],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Latest `detail` logged for `kind` on `agent` — the herder's
    /// loop-breaker uses this to compare a stalled pane's tail fingerprint
    /// against the one recorded at the last nudge.
    pub fn last_event_detail(&self, kind: &str, agent: &str) -> Result<Option<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT detail FROM events WHERE kind = ?1 AND agent = ?2 ORDER BY id DESC LIMIT 1",
        )?;
        let mut rows = stmt.query(params![kind, agent])?;
        match rows.next()? {
            Some(row) => Ok(row.get(0)?),
            None => Ok(None),
        }
    }

    /// The task-keyed twin of `last_event_detail`: the latest `detail` logged
    /// for `kind` on `task_id`. The `gate_pending` (DISP-F06) and
    /// `dispatch_strand` (DISP-F08) "surface once" latches key on the task,
    /// because a pooled task has no `agent` for the agent-keyed
    /// `last_event_detail` to match on.
    pub fn last_event_detail_for_task(&self, kind: &str, task_id: &str) -> Result<Option<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT detail FROM events WHERE kind = ?1 AND task_id = ?2 ORDER BY id DESC LIMIT 1",
        )?;
        let mut rows = stmt.query(params![kind, task_id])?;
        match rows.next()? {
            Some(row) => Ok(row.get(0)?),
            None => Ok(None),
        }
    }

    pub fn events_after(&self, after_id: i64, limit: i64) -> Result<Vec<EventRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, ts, kind, agent, task_id, detail FROM events
             WHERE id > ?1 ORDER BY id LIMIT ?2",
        )?;
        let events = stmt
            .query_map(params![after_id, limit], map_event_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(events)
    }

    pub fn recent_events(&self, limit: i64) -> Result<Vec<EventRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, ts, kind, agent, task_id, detail FROM events
             ORDER BY id DESC LIMIT ?1",
        )?;
        let mut events = stmt
            .query_map([limit], map_event_row)?
            .collect::<Result<Vec<_>, _>>()?;
        events.reverse();
        Ok(events)
    }

    /// Message-throughput buckets for the dashboard sparkline: count of send
    /// events per `bucket_ms` over the trailing `buckets * bucket_ms` window.
    pub fn throughput(&self, bucket_ms: i64, buckets: usize) -> Result<Vec<u64>> {
        let now = now_ms();
        let window_start = now - bucket_ms * buckets as i64;
        let mut stmt = self.conn.prepare(
            "SELECT (ts - ?1) / ?2 AS bucket, COUNT(*) FROM events
             WHERE ts >= ?1 AND kind IN ('send', 'broadcast', 'task_create')
             GROUP BY bucket",
        )?;
        let rows = stmt
            .query_map(params![window_start, bucket_ms], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut out = vec![0u64; buckets];
        for (bucket, count) in rows {
            if bucket >= 0 && (bucket as usize) < buckets {
                out[bucket as usize] = count as u64;
            }
        }
        Ok(out)
    }

    // --- agents ---

    /// Register with automatic ID suffixing if the requested ID is taken.
    /// `role: None` keeps an archived agent's stored role on reactivation
    /// (so "re-join with `drover join worker-1`" doesn't rewrite worker→worker-1).
    /// Returns (actual_id, role, session_token).
    pub fn register_agent_unique(
        &self,
        requested_id: &str,
        role: Option<&str>,
        client_type: Option<&str>,
        pane_id: Option<&str>,
    ) -> Result<(String, String, String)> {
        validate_name("agent id", requested_id)?;
        if let Some(role) = role {
            validate_name("role", role)?;
        }
        if requested_id == "@all" {
            bail!("'@all' is the broadcast address, not a valid agent id");
        }
        let now = now_ms();
        let candidates = std::iter::once(requested_id.to_string())
            .chain((2..=99).map(|i| format!("{requested_id}-{i}")));
        for candidate in candidates {
            let token = uuid::Uuid::new_v4().to_string();
            let reactivated = self.conn.execute(
                "UPDATE agents
                 SET role = COALESCE(?2, role), joined_at = ?3, session_token = ?4,
                     status = 'active', archived_at = NULL, client_type = ?5,
                     pane_id = COALESCE(?6, pane_id), last_seen = ?3
                 WHERE id = ?1 AND status = 'archived'",
                params![candidate, role, now, token, client_type, pane_id],
            )?;
            if reactivated > 0 {
                let actual_role: String = self.conn.query_row(
                    "SELECT role FROM agents WHERE id = ?1",
                    [&candidate],
                    |row| row.get(0),
                )?;
                self.log_event("rejoin", Some(&candidate), None, Some(&actual_role))?;
                return Ok((candidate, actual_role, token));
            }
            let insert_role = role.unwrap_or(requested_id);
            let inserted = self.conn.execute(
                "INSERT OR IGNORE INTO agents
                    (id, role, joined_at, session_token, last_seen, status, archived_at, client_type, pane_id)
                 VALUES (?1, ?2, ?3, ?4, ?3, 'active', NULL, ?5, ?6)",
                params![candidate, insert_role, now, token, client_type, pane_id],
            )?;
            if inserted > 0 {
                self.log_event("join", Some(&candidate), None, Some(insert_role))?;
                return Ok((candidate, insert_role.to_string(), token));
            }
        }
        bail!("Too many agents with base ID '{requested_id}'");
    }

    /// Bring a FIXED identity online: insert it if absent, reactivate it if
    /// archived, refresh it if already active — all in one write transaction,
    /// and never under a different id.
    ///
    /// `register_agent_unique` is the wrong tool for the supervisor. Its
    /// suffix fallback exists for human agents racing for `coder-1`; applied
    /// to `drover`, a lost cold-start race inserts `drover-2` and the caller
    /// then archives it, leaving a phantom supervisor in `drover agents --all`
    /// forever — one per race. `drover ask` calls this from every agent
    /// process, so that race is routine rather than exotic.
    pub fn ensure_fixed_agent(&self, id: &str, role: &str) -> Result<()> {
        validate_name("agent id", id)?;
        validate_name("role", role)?;
        let now = now_ms();
        let tx = ImmediateTx::begin(&self.conn)?;
        let inserted = tx.execute(
            "INSERT OR IGNORE INTO agents
                (id, role, joined_at, session_token, last_seen, status, archived_at)
             VALUES (?1, ?2, ?3, ?4, ?3, 'active', NULL)",
            params![id, role, now, uuid::Uuid::new_v4().to_string()],
        )?;
        if inserted == 0 {
            // Everything except status and the heartbeat is left alone: role,
            // joined_at and session_token belong to the live registration, and
            // the existing behaviour of an already-active supervisor is a plain
            // `touch_agent`. Reactivation is silent for the same reason it is
            // silent there — only the first registration is an event.
            tx.execute(
                "UPDATE agents SET status = 'active', archived_at = NULL, last_seen = ?2
                 WHERE id = ?1",
                params![id, now],
            )?;
        }
        tx.commit()?;
        if inserted == 1 {
            self.log_event("join", Some(id), None, Some(role))?;
        }
        Ok(())
    }

    /// Archive an agent that is **coming back**: flip the row to `archived` and
    /// nothing else. Both production callers re-register the SAME id moments
    /// later, so neither wants the agent's in-flight task released —
    /// `herd.rs:Herder::respawn` archives here before spawning the replacement
    /// pane, and `herd.rs:up` clears a leftover active registration just before
    /// respawning that agent.
    ///
    /// Departure is the other verb: [`Store::retire_agent`], which archives AND
    /// reclaims. Keep the two separate; a `bool` parameter here would hide which
    /// one a call site meant.
    ///
    /// Those two are the ONLY callers. The GUI has none: its Deck RECALL button
    /// shells `drover leave` (`gui/src-tauri/src/main.rs`'s allow-list), so it
    /// is a departure and goes through `retire_agent` like every other `leave`.
    ///
    /// ⚠ Two autocommit statements, deliberately: `retire_agent` calls this with
    /// its own transaction already open, so they join it. Giving this fn a
    /// transaction of its own would make every retirement fail at runtime with
    /// "cannot start a transaction within a transaction".
    pub fn unregister_agent(&self, id: &str) -> Result<()> {
        let updated = self.conn.execute(
            "UPDATE agents SET status = 'archived', archived_at = ?2
             WHERE id = ?1 AND status = 'active'",
            params![id, now_ms()],
        )?;
        if updated == 1 {
            self.log_event("leave", Some(id), None, None)?;
            return Ok(());
        }
        match self.agent_status(id)?.as_deref() {
            Some("archived") => {
                bail!("{id} is already archived. Re-join with `drover join {id}` to reactivate.")
            }
            _ => bail!(
                "{id} does not exist. Online agents: {}",
                self.agent_names()?.join(", ")
            ),
        }
    }

    /// Archive an agent that is **going away** (`main.rs:cmd_leave`, and the
    /// mass form `drover down` that P7 builds on this same call), releasing the
    /// `claimed` tasks it was holding in the SAME transaction as the archival.
    /// Returns what it released so the caller can name it; an empty vec means
    /// the agent held nothing in flight.
    ///
    /// Without this, archiving orphaned the task: it stayed `claimed` with a live
    /// 15-minute lease, and P6's open-question exemption means an agent that
    /// asked a question and then left holds it *permanently* — the lease-expiry
    /// pass skips an owner with an open question, and a departed owner never
    /// answers.
    ///
    /// **Disposition matches the lease-expiry pass in `herd.rs:Herder::tick`,
    /// with one deliberate difference:**
    /// - **Routed** (the task carries a `target_role`) → back to the pool for
    ///   the next dispatch tick.
    /// - **Pinned** (no `target_role`) → `queued`, lease cleared, **assignee
    ///   kept**. That looks wrong in isolation — it is the "queued task pinned to
    ///   an archived agent" the doctor orphan advisory reports — but `drover up`
    ///   re-registers the same agent ids, so the task is picked up when its
    ///   worker returns. Unassigning it instead would be strictly worse:
    ///   `claim_task` requires `assigned_to == the claimer` and
    ///   `dispatchable_tasks` requires `target_role IS NOT NULL`, so an
    ///   unassigned pinned task is claimable by nobody and dispatchable by
    ///   nobody. For the permanent case the advisory reports it and `drover task
    ///   requeue --to <agent>` recovers it.
    /// - **The `dispatch_attempts` poison counter is NOT bumped** (hence
    ///   `pool_return_in_tx` rather than `return_to_pool`). A task parks forever
    ///   at `max_dispatch_attempts`; an operator stopping and starting the herd
    ///   five times is not a poison signal.
    ///
    /// **Scope is `claimed` only**, deliberately narrower than "every open task".
    /// A `queued` task pinned to the departing agent is orphaned too, but it has
    /// no lease and no defined routed-vs-pinned disposition — pooling it would
    /// clear an assignee that nothing can restore and trade a visible orphan for
    /// an invisible one. A `review` task has already left the agent's hands.
    ///
    /// **A failed reclaim aborts the whole retirement**, and that is the safe
    /// choice rather than the strict one. A lost CAS is impossible here: the
    /// `list_tasks` read that establishes `assigned_to = id AND status =
    /// claimed` and the `require_task` re-read inside the inner fns both happen
    /// under the SAME `BEGIN IMMEDIATE` write lock, so no other connection can
    /// commit in between and `updated == 1` is guaranteed. (Do **not** import
    /// `return_to_pool`'s reasoning here — its caller snapshots the owner
    /// OUTSIDE the transaction via `expired_leases()`, which is why losing the
    /// `assigned_to = ?owner` clause is a normal outcome *there*.) So the only
    /// reachable failure is a genuine SQL error, and swallowing one would commit
    /// the archival while leaving the task `claimed` behind a live lease —
    /// silently recreating the exact orphan this fn exists to prevent, with
    /// nothing in the returned report to show for it. `ImmediateTx::drop` rolls
    /// the retirement back instead. Callers that stop a whole herd (`drover
    /// down`) tolerate a failure PER AGENT, at their own level, where they can
    /// say which agent failed.
    pub fn retire_agent(&self, id: &str) -> Result<Vec<ReclaimedTask>> {
        let now = now_ms();
        let tx = ImmediateTx::begin(&self.conn)?;
        // The archival IS `unregister_agent`, called rather than copied, so
        // departure and restart can never drift in what "archived" means or in
        // how they refuse. Its statements are autocommit and join this
        // transaction; a refusal rolls the whole retirement back.
        self.unregister_agent(id)?;
        let mut released = Vec::new();
        // Read the held tasks under the write lock — `expired_leases()` cannot
        // serve here (its WHERE needs `lease_expires_at < now`, and a departing
        // agent's lease is still live).
        for task in self.list_tasks(Some(id), Some(TASK_CLAIMED))? {
            let pooled = task.target_role.is_some();
            if pooled {
                self.pool_return_in_tx(&tx, &task.id, id, now)?;
                // The pinned arm narrates itself (`task_requeue`); the pool
                // return would otherwise be silent on the chronicle, which is
                // where the operator looks after a `leave` or a `down`.
                //
                // ⚠ Its own kind, NOT `dispatch_reclaim`. That kind is WARN in
                // `snapshot::event_severity` and carries the numeric
                // `dispatch_attempts` count in `detail`, both of which fit a
                // lease expiry and neither of which fits a deliberate stop —
                // `drover down` over the default team would export four
                // warnings for the most ordinary thing an operator does.
                self.conn.execute(
                    "INSERT INTO events (ts, kind, agent, task_id, detail) VALUES (?1, 'task_reclaim', NULL, ?2, ?3)",
                    params![now, task.id, format!("{id} departed")],
                )?;
            } else {
                self.requeue_task_in_tx(&tx, &task.id, None)?;
            }
            released.push(ReclaimedTask {
                id: task.id,
                pooled,
            });
        }
        tx.commit()?;
        Ok(released)
    }

    pub fn get_session_token(&self, id: &str) -> Result<Option<String>> {
        let token = self
            .conn
            .query_row(
                "SELECT session_token FROM agents WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(token)
    }

    fn agent_status(&self, id: &str) -> Result<Option<String>> {
        let status = self
            .conn
            .query_row("SELECT status FROM agents WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(status)
    }

    /// Whether `id` is a registered, `active` agent — as a value, not as a
    /// control-flow decision.
    ///
    /// [`Store::require_active_agent`] BAILS, so a caller that has to *branch*
    /// on liveness would have to read `.is_err()` — which classifies a
    /// SQLITE_BUSY, a disk error or any other write-layer failure as "the asker
    /// left", and would silently retire a perfectly deliverable question. Here
    /// absence is `Ok(false)` and only a genuine store failure is `Err`, so the
    /// caller can degrade deliberately.
    ///
    /// Nothing here CHOOSES between answering and closing — the operator does,
    /// with `drover reply --close`, and P8 rejected auto-close as a safety
    /// property (`main.rs:cmd_reply`). What the callers actually do with it:
    /// `main.rs:reply_failure_context` decides whether to OFFER `--close` in a
    /// failure message, and [`Store::close_orphaned_question`] decides whether to
    /// wake the asker. Only the last is a write, and it reads this inside its own
    /// transaction — which is why it also RETURNS the decision
    /// ([`CloseOutcome`]) rather than leaving `cmd_reply` to take a second,
    /// unsynchronised read to word its receipt.
    pub fn agent_is_active(&self, id: &str) -> Result<bool> {
        Ok(self.agent_status(id)?.as_deref() == Some("active"))
    }

    pub fn require_active_agent(&self, id: &str) -> Result<()> {
        match self.agent_status(id)?.as_deref() {
            Some("active") => Ok(()),
            Some("archived") => {
                bail!("{id} is archived. Re-join with `drover join {id}` to reactivate.")
            }
            _ => bail!(
                "{id} does not exist. Online agents: {}",
                self.agent_names()?.join(", ")
            ),
        }
    }

    pub fn agent_names(&self) -> Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM agents WHERE status = 'active' ORDER BY id")?;
        let names = stmt
            .query_map([], |row| row.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        Ok(names)
    }

    pub fn list_agents(&self, include_archived: bool) -> Result<Vec<AgentRecord>> {
        let sql = if include_archived {
            "SELECT id, role, joined_at, last_seen, status, archived_at, client_type, pane_id, branch, worktree
             FROM agents ORDER BY joined_at"
        } else {
            "SELECT id, role, joined_at, last_seen, status, archived_at, client_type, pane_id, branch, worktree
             FROM agents WHERE status = 'active' ORDER BY joined_at"
        };
        let mut stmt = self.conn.prepare(sql)?;
        let agents = stmt
            .query_map([], map_agent_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(agents)
    }

    pub fn get_agent(&self, id: &str) -> Result<Option<AgentRecord>> {
        let agent = self
            .conn
            .query_row(
                "SELECT id, role, joined_at, last_seen, status, archived_at, client_type, pane_id, branch, worktree
                 FROM agents WHERE id = ?1",
                [id],
                map_agent_row,
            )
            .optional()?;
        Ok(agent)
    }

    pub fn touch_agent(&self, id: &str) -> Result<()> {
        self.require_active_agent(id)?;
        self.conn.execute(
            "UPDATE agents SET last_seen = ?1 WHERE id = ?2",
            params![now_ms(), id],
        )?;
        Ok(())
    }

    pub fn set_agent_pane(&self, id: &str, pane_id: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE agents SET pane_id = ?2 WHERE id = ?1",
            params![id, pane_id],
        )?;
        Ok(())
    }

    pub fn set_agent_workspace(&self, id: &str, branch: &str, worktree: &str) -> Result<()> {
        let updated = self.conn.execute(
            "UPDATE agents SET branch = ?2, worktree = ?3 WHERE id = ?1",
            params![id, branch, worktree],
        )?;
        anyhow::ensure!(updated > 0, "no such agent: {id}");
        Ok(())
    }

    /// Nudge/restart history derived from the event log — shared state, so
    /// concurrent supervisors (dash + herd) respect each other's cooldowns.
    /// Returns (last_nudge_ms, nudges_since_last_seen, last_restart_ms).
    pub fn nudge_state(&self, agent_id: &str) -> Result<(Option<i64>, i64, Option<i64>)> {
        let (last_nudge, since_seen): (Option<i64>, i64) = self.conn.query_row(
            "SELECT MAX(ts), COUNT(*) FILTER (WHERE ts > COALESCE((SELECT last_seen FROM agents WHERE id = ?1), 0))
             FROM events WHERE kind = 'nudge' AND agent = ?1",
            [agent_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let last_restart: Option<i64> = self.conn.query_row(
            "SELECT MAX(ts) FROM events WHERE kind = 'restart' AND agent = ?1",
            [agent_id],
            |row| row.get(0),
        )?;
        Ok((last_nudge, since_seen, last_restart))
    }

    /// Active agents not seen for `stale_after_ms` — herder candidates for a nudge.
    pub fn stale_agents(&self, stale_after_ms: i64) -> Result<Vec<AgentRecord>> {
        let cutoff = now_ms() - stale_after_ms;
        let mut stmt = self.conn.prepare(
            "SELECT id, role, joined_at, last_seen, status, archived_at, client_type, pane_id, branch, worktree
             FROM agents
             WHERE status = 'active' AND (last_seen IS NULL OR last_seen < ?1)
             ORDER BY last_seen",
        )?;
        let agents = stmt
            .query_map([cutoff], map_agent_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(agents)
    }

    /// Agents eligible for an auto-assignment (DISP-F04): `active`, *fresh*
    /// (`now − last_seen < stale_after_ms`, the exact inverse of `stale_agents`),
    /// and owning **zero** tasks in `queued`/`claimed`. A task in `review` has
    /// left the worker's hands, so a review-holding agent is still idle (WIP=1;
    /// spec decision 7). Role is *not* filtered here — `pick_agent` matches the
    /// task's `target_role` against this set. Reads the idle set once (DISP-N08).
    pub fn idle_agents(&self, stale_after_ms: i64) -> Result<Vec<AgentRecord>> {
        let cutoff = now_ms() - stale_after_ms;
        let mut stmt = self.conn.prepare(
            "SELECT id, role, joined_at, last_seen, status, archived_at, client_type, pane_id, branch, worktree
             FROM agents
             WHERE status = 'active'
               AND last_seen IS NOT NULL AND last_seen > ?1
               AND NOT EXISTS (
                 SELECT 1 FROM tasks
                 WHERE assigned_to = agents.id AND status IN (?2, ?3))
             ORDER BY last_seen",
        )?;
        let agents = stmt
            .query_map(params![cutoff, TASK_QUEUED, TASK_CLAIMED], map_agent_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(agents)
    }

    // --- messages ---

    pub fn send_message(
        &self,
        from: &str,
        to: &str,
        content: &str,
        kind: &str,
        task_id: Option<&str>,
        reply_to: Option<i64>,
    ) -> Result<i64> {
        self.require_active_agent(to)?;
        self.insert_message(from, to, content, kind, task_id, reply_to)
    }

    fn insert_message(
        &self,
        from: &str,
        to: &str,
        content: &str,
        kind: &str,
        task_id: Option<&str>,
        reply_to: Option<i64>,
    ) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO messages (from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to)
             VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, ?7)",
            params![from, to, content, now_ms(), kind, task_id, reply_to],
        )?;
        let id = self.conn.last_insert_rowid();
        let preview: String = content.chars().take(120).collect();
        self.log_event(
            "send",
            Some(from),
            task_id,
            Some(&format!("→ {to}: {preview}")),
        )?;
        Ok(id)
    }

    /// Tell a **pinned** assignee, inside the caller's open transaction, that its
    /// queued task just became ready.
    ///
    /// A pinned task is an operator hand-assignment — an assignee and no
    /// `target_role`, the same predicate [`Store::pinned_queued_count`] uses. Its
    /// assignee is told once, at create time, and then never again: nothing in the
    /// engine observes the moment its prerequisites clear. So the worker sat on
    /// `drover receive --wait` after acting on a message whose `→ Claim it` line
    /// was guaranteed to error, and the herd stopped in silence (P8 STALL A).
    /// **Pooled** tasks get nothing here: [`Store::dispatch_ready`] already
    /// messages the winner, and a second message would double-notify the default
    /// path.
    ///
    /// ⚠ **Never [`Store::send_message`].** It calls `require_active_agent(to)`,
    /// and inside an open [`ImmediateTx`] that `?` escapes and `ImmediateTx::drop`
    /// rolls the whole verb back — `drover task pass` would hard-fail whenever a
    /// newly-ready dependent's assignee is archived, which is three commands away.
    /// A message to an archived assignee is the *correct* outcome: `herd.rs:up`
    /// re-registers the same id and `main.rs:cmd_leave` already promises unread
    /// messages are preserved. This is the raw in-tx `INSERT` the four OTHER
    /// senders of this kind use ([`Store::create_task_with_deps`],
    /// [`Store::dispatch_ready`], [`Store::fail_task`],
    /// `Store::requeue_task_in_tx`), and the only form that can bind the caller's
    /// single `now`: [`Store::insert_message`] is transaction-SAFE (it opens
    /// none, which is why [`Store::close_orphaned_question`] calls it from inside
    /// one) but stamps a `now` of its own.
    ///
    /// ⚠ **Reuses `KIND_TASK_ASSIGNED`; it does not add a kind.** A new kind falls
    /// through `main.rs:print_received`'s `_` arm — which renders no `→ Claim it`
    /// at all and, since this sender is the task's author rather than the
    /// supervisor, tells the worker to send a *chat reply* instead — and renders
    /// dim and iconless in `tui:draw_feed`.
    ///
    /// The body is `READY {id}: {title}`, on the precedent [`Store::fail_task`]
    /// set with `REWORK {id}: {reason}`. Byte-identical to the create-time assign
    /// (which is the bare title) it could not be told apart from *"you have a new
    /// task"*, and an assignee holding both unread saw one task rendered twice
    /// with two `→ Claim it` lines and no way to know it was one task.
    ///
    /// No event is logged here: each caller already narrates the transition that
    /// triggered it (`task_unblocked` from [`Store::pass_task`], `task_dep_removed`
    /// from [`Store::remove_task_dep`]), and a second event per transition would
    /// double every chronicle line.
    ///
    /// ⚠ **Obligation, not a guarantee — and this list is the register of who owes
    /// it.** Nothing in the type system makes a writer tell the assignee, and this
    /// branch FOUND three writers that did not: `pass_task`/`remove_task_dep`
    /// (the original STALL A), then `cancel_task`, then `requeue_task_in_tx`. All
    /// three pre-date P8 — what P8 added was the promise that made their silence a
    /// stall. The second and third were each found BY HAND, on a green gate, inside
    /// the very commits that were fixing the one before — no test and no lint can
    /// see a message nobody sends. So the rule, stated once, here:
    /// **every writer that can move a PINNED task out from
    /// under its assignee, or make the promised ready-message impossible, must tell
    /// that assignee in the same transaction.** A new one that does not is STALL A
    /// again, and it will be silent: no `doctor --herd` check looks at whether a
    /// promised message was ever sent — the only one that reads the `messages`
    /// table at all (`doctor.rs:check_stranded_question`) reads open QUESTIONS — so
    /// every check stays OK while the agent waits forever.
    ///
    /// The writers that owe it, and what each sends:
    /// * [`Store::pass_task`] — the last prerequisite passes, so a dependent goes
    ///   queued→ready → **this helper**.
    /// * [`Store::remove_task_dep`] (`drover task unblock`) — the edge goes, so the
    ///   task goes queued→ready → **this helper**.
    /// * [`Store::cancel_task`] (`drover task cancel`) — terminal, so no
    ///   queued→ready transition can ever follow and the promised message becomes
    ///   impossible → [`Store::notify_pinned_cancelled`].
    /// * `Store::requeue_task_in_tx` with a `--to` that changes hands
    ///   (`drover task requeue`) — the ready message will go to the NEW assignee →
    ///   `Store::notify_pinned_reassigned`.
    ///
    /// Deliberately **exempt**, with the reason each is not a stall:
    /// * [`Store::add_task_dep`] (`drover task block`) — the one writer that can
    ///   make a READY pinned task un-ready under an assignee already told
    ///   `→ Claim it`. P4f sends nothing, and P8 leaves it that way after checking:
    ///   the assignee is not left waiting on a message that cannot come. Its claim
    ///   is refused BY NAME ([`Store::claim_task`]'s dependency gate: `task … is
    ///   blocked — waiting on …`), and whatever clears the block lands on
    ///   `pass_task` or `remove_task_dep` above — so the promise is kept from there
    ///   on. That is a worse ERROR, not silence. Measured, because the tempting
    ///   sentence here is that `print_received` shows the blocker on the next read:
    ///   it does not. `add_task_dep` inserts no message, so there IS no next read,
    ///   and `drover task block` says so itself — *"note: … is assigned to … — they
    ///   were not notified of the hold"*. (Changing it is out of P8's scope; this is
    ///   the entry to revisit if it ever is.)
    /// * [`Store::fail_task`] — the pinned arm keeps its assignee and already
    ///   messages it (`REWORK {id}: {reason}`); the routed arm returns the task to
    ///   the pool, and a routed holder was never promised anything.
    /// * [`Store::return_to_pool`] / `Store::pool_return_in_tx` — every entry point
    ///   into either (`Herder::reclaim_or_park`, reached from the lease-expiry arm
    ///   and from the dispatch pass; `retire_agent`'s pooled arm) guards on
    ///   `target_role IS NOT NULL`, so neither helper ever touches a pinned task.
    ///   Re-check that guard before adding a caller. (`add_task_dep`'s operator
    ///   hold is a routed-only pool-return too, but an inline one — it deliberately
    ///   bypasses both helpers to avoid bumping `dispatch_attempts`.)
    /// * `requeue_task_in_tx` with **no** `--to` — the supervisor's lease-expiry
    ///   path and `retire_agent`'s pinned arm; the assignee is PRESERVED, so
    ///   nothing was taken from anybody.
    fn notify_pinned_ready(&self, task: &TaskRecord, now: i64) -> Result<()> {
        let Some(assignee) = task.assigned_to.as_deref() else {
            return Ok(());
        };
        if task.target_role.is_some() {
            return Ok(());
        }
        self.conn.execute(
            "INSERT INTO messages (from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to)
             VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, NULL)",
            params![
                task.created_by,
                assignee,
                format!("READY {}: {}", task.id, task.title),
                now,
                KIND_TASK_ASSIGNED,
                task.id
            ],
        )?;
        Ok(())
    }

    /// Tell a **pinned** assignee, inside the caller's open transaction, that the
    /// task it is holding has been cancelled and will never become ready.
    ///
    /// The other half of [`Store::notify_pinned_ready`], and it exists because
    /// that one made a PROMISE: `main.rs:print_received` tells a pinned assignee
    /// *"drover will message you when it is ready"* and the three worker briefs
    /// send it back to `drover receive --wait` on the strength of it. Cancelling
    /// is terminal, so no `pass_task` or `remove_task_dep` can ever reach
    /// `notify_pinned_ready` for that task and the promised message can never
    /// come — and before this fn the cascade told NOBODY. The assignee then
    /// waited forever while `doctor --herd` printed OK on every check: STALL A,
    /// re-manufactured by STALL A's own fix.
    ///
    /// Same pinned predicate as its sibling (`target_role IS NULL AND assigned_to
    /// IS NOT NULL`, §7's *pinned*). A **pooled** task has no assignee to tell,
    /// and a **routed** one is drover's to re-dispatch, not a worker's to wait on.
    ///
    /// ⚠ **`KIND_SYSTEM`, never `KIND_TASK_ASSIGNED`.** Nothing is being assigned;
    /// the kind that renders as an assignment would put a task block with a
    /// `Status: cancelled` line in front of a worker as though it were work.
    ///
    /// ⚠ **Never [`Store::send_message`]** — `require_active_agent` inside an open
    /// [`ImmediateTx`] rolls the whole verb back, so `drover task cancel` would
    /// hard-fail on an archived assignee. Same raw in-tx `INSERT`, bound to the
    /// caller's single `now`, for the reasons recorded on `notify_pinned_ready`.
    ///
    /// From the SUPERVISOR, not `created_by`: it is a one-way notice, and
    /// `main.rs:print_received` suppresses its reply hint on exactly that pair
    /// (`KIND_SYSTEM` from `drover`). A reply addressed to `drover` is not lost —
    /// it lands in `drover pending`, `drover history` and (as a `send` event)
    /// `drover tail` and the GUI chronicle — but it never reaches the operator's
    /// QUESTION queue: `questions_for_supervisor`, which is what `drover inbox`
    /// reads, is scoped to `kind = question`. So the hint would send an agent to
    /// file its response as undifferentiated chatter believing it had answered the
    /// operator. The agent→operator channel is `drover ask`.
    fn notify_pinned_cancelled(&self, task: &TaskRecord, root: &str, now: i64) -> Result<()> {
        let Some(assignee) = task.assigned_to.as_deref() else {
            return Ok(());
        };
        if task.target_role.is_some() {
            return Ok(());
        }
        let body = if task.id == root {
            format!(
                "CANCELLED {}: {} — the task was cancelled. Stop work on it; \
                 no further message about it is coming.",
                task.id, task.title
            )
        } else {
            format!(
                "CANCELLED {}: {} — its prerequisite {root} was cancelled, so it can \
                 never become ready. Stop waiting for it; no further message about it \
                 is coming.",
                task.id, task.title
            )
        };
        self.conn.execute(
            "INSERT INTO messages (from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to)
             VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, NULL)",
            params![crate::herd::SUPERVISOR_ID, assignee, body, now, KIND_SYSTEM, task.id],
        )?;
        Ok(())
    }

    /// Tell the **pinned** assignee that the task it was holding belongs to
    /// `new_assignee` now, inside the caller's open transaction.
    ///
    /// The fourth entry in [`Store::notify_pinned_ready`]'s register, and the third
    /// writer this branch FOUND breaking that promise.
    /// `notify_pinned_ready` sends to whoever is pinned **at READY time**, so
    /// `drover task requeue <id> --to <other>` moves the promised message to the
    /// new holder and leaves the agent that read *"drover will message you when it
    /// is ready"* with nothing further about that task, ever. Nothing reports it:
    /// no `doctor --herd` check looks at whether a promised message was sent, so
    /// all seven stay OK while the agent waits. See the register on
    /// `notify_pinned_ready` for the full list of writers that owe this.
    ///
    /// Three conditions, and each is load-bearing:
    /// * an **old assignee** to tell (`assigned_to IS NOT NULL`);
    /// * **no `target_role`** — the same pinned predicate as its two siblings.
    ///   A routed task's holder is drover's dispatch choice, not an operator's
    ///   promise: `main.rs:print_received` withholds the promise line from it, so
    ///   nothing was promised and nothing is owed. Read from the PRE-update record,
    ///   because the `--to` UPDATE clears `target_role` (D14) and a post-update read
    ///   would call every routed task pinned;
    /// * the assignee actually **changes**. `requeue_task(id, None)` is the
    ///   supervisor's lease-expiry path and PRESERVES the assignee, and `--to` can
    ///   name the agent that already holds it; a notice on either would tell an
    ///   agent it had lost a task it is still holding, on every expiry.
    ///
    /// ⚠ **`KIND_SYSTEM` from the SUPERVISOR, and never [`Store::send_message`]** —
    /// both for the reasons recorded on [`Store::notify_pinned_cancelled`], which
    /// this is the sibling of. The `send_message` trap bites hardest here:
    /// `require_active_agent` inside the open [`ImmediateTx`] would roll the
    /// requeue back whenever the OLD assignee is archived, which is precisely the
    /// case `drover task requeue --to` exists to recover.
    fn notify_pinned_reassigned(
        &self,
        task: &TaskRecord,
        new_assignee: &str,
        now: i64,
    ) -> Result<()> {
        let Some(previous) = task.assigned_to.as_deref() else {
            return Ok(());
        };
        if task.target_role.is_some() || previous == new_assignee {
            return Ok(());
        }
        self.conn.execute(
            "INSERT INTO messages (from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to)
             VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, NULL)",
            params![
                crate::herd::SUPERVISOR_ID,
                previous,
                format!(
                    "REASSIGNED {}: {} — {new_assignee} holds it now. Stop work on it and \
                     stop waiting for it: the ready message you were promised goes to \
                     {new_assignee} now, unless it is assigned back to you.",
                    task.id, task.title
                ),
                now,
                KIND_SYSTEM,
                task.id
            ],
        )?;
        Ok(())
    }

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
        self.log_event(
            "send",
            Some(from),
            item_id,
            Some(&format!("→ {}: {preview}", crate::herd::SUPERVISOR_ID)),
        )?;
        Ok(id)
    }

    pub fn broadcast_message(&self, from: &str, content: &str) -> Result<Vec<String>> {
        let recipients: Vec<String> = self
            .agent_names()?
            .into_iter()
            .filter(|a| a != from)
            .collect();
        let now = now_ms();
        let tx = ImmediateTx::begin(&self.conn)?;
        for to in &recipients {
            self.conn.execute(
                "INSERT INTO messages (from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to)
                 VALUES (?1, ?2, ?3, ?4, NULL, 'note', NULL, NULL)",
                params![from, to, content, now],
            )?;
        }
        let preview: String = content.chars().take(120).collect();
        self.conn.execute(
            "INSERT INTO events (ts, kind, agent, task_id, detail) VALUES (?1, 'broadcast', ?2, NULL, ?3)",
            params![now, from, format!("→ @all ({}): {preview}", recipients.len())],
        )?;
        tx.commit()?;
        Ok(recipients)
    }

    /// Read unread messages WITHOUT consuming them. Pair with `mark_read`
    /// after the messages have actually been delivered (printed) — losing an
    /// output pipe must not swallow task assignments.
    pub fn peek_unread(&self, agent_id: &str) -> Result<Vec<MessageRecord>> {
        self.require_active_agent(agent_id)?;
        let mut stmt = self.conn.prepare(
            "SELECT id, from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to, answered_at
             FROM messages WHERE to_agent = ?1 AND read_at IS NULL ORDER BY created_at, id",
        )?;
        let messages = stmt
            .query_map([agent_id], map_message_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(messages)
    }

    pub fn mark_read(&self, ids: &[i64]) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let placeholders = std::iter::repeat_n("?", ids.len())
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "UPDATE messages SET read_at = {} WHERE read_at IS NULL AND id IN ({placeholders})",
            now_ms()
        );
        self.conn.execute(&sql, params_from_iter(ids.iter()))?;
        Ok(())
    }

    /// Answer an open question in ONE write transaction: stamp `answered_at`
    /// if and only if it is still `NULL`, then deliver the threaded answer and
    /// log the event. Returns `false` when another writer answered it first —
    /// in which case nothing at all was written.
    ///
    /// What the `answered_at IS NULL` clause guards is the whole of it: two
    /// concurrent `drover reply`s cannot both deliver an answer, and a caller
    /// that fails partway (`require_active_agent` on a departed asker) leaves
    /// the question open with no orphaned answer. `BEGIN IMMEDIATE` is
    /// required, not decorative — but not for the reason it would be in a
    /// read-then-write body: this transaction's FIRST statement is the
    /// `UPDATE`, so it takes no read snapshot to be invalidated. It is required
    /// because the write lock has to be held across everything that FOLLOWS the
    /// stamp — the `require_active_agent` read, the delivery and the event —
    /// which is exactly `ImmediateTx`'s general contract (see its own doc,
    /// `store.rs:92-95`) and what makes the rollback all-or-nothing.
    ///
    /// What it does NOT guard: `kind`, `to_agent` and `from_agent` are read by
    /// the caller outside this transaction. They are immutable after insert —
    /// no code path updates them — so re-reading them here would prove nothing.
    /// Nor does it order two operators answering the same question in any
    /// particular way; it only guarantees that exactly one of them wins and
    /// the loser is told so.
    pub fn answer_question(&self, question: &MessageRecord, text: &str) -> Result<bool> {
        let tx = ImmediateTx::begin(&self.conn)?;
        let stamped = tx.execute(
            "UPDATE messages SET answered_at = ?1 WHERE id = ?2 AND answered_at IS NULL",
            params![now_ms(), question.id],
        )?;
        if stamped == 0 {
            // Dropping the guard rolls back; nothing was written.
            return Ok(false);
        }
        // Inside the transaction on purpose: an asker that left between the
        // caller's read and this write must abort the whole answer, leaving the
        // question open rather than stamped-but-undelivered (BACK-F14).
        //
        // The "no longer active" wording is attached HERE, to the one check
        // that establishes it. Wrapping the whole call in it (as `cmd_reply`
        // used to) told an operator their asker had left whenever any
        // write-layer failure — busy past the timeout, disk full, an I/O error
        // — aborted the transaction, and sent them to `drover join <asker>`
        // for an agent that was online the whole time.
        self.require_active_agent(&question.from_agent)
            .with_context(|| {
                format!(
                    "cannot answer question #{}: {} is no longer active \
                     (the question is still open)",
                    question.id, question.from_agent
                )
            })?;
        self.insert_message(
            crate::herd::SUPERVISOR_ID,
            &question.from_agent,
            text,
            KIND_SYSTEM,
            None,
            Some(question.id),
        )?;
        self.log_event(
            "question_answered",
            Some(question.from_agent.as_str()),
            None,
            Some(text),
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// The text a question was resolved with, or `None` while it is still open.
    ///
    /// `answered_at` records THAT a question was resolved; the text, when a
    /// delivery was possible, lives in the threaded reply. Each resolver tries
    /// to leave one when the asker can still receive it:
    /// [`Store::answer_question`] writes the operator's answer (and refuses the
    /// whole transaction if the asker is gone — BACK-F14),
    /// [`Store::default_question`] writes the timed-out default when the asker
    /// is still active, and [`Store::close_orphaned_question`] writes the
    /// "nobody is going to reply" notice when the asker is still active.
    /// A blocking `drover ask` can print what actually happened without knowing
    /// which of them ran, and without consuming the message from the agent's
    /// own `drover receive`.
    ///
    /// The two reads are deliberately in this order and NOT in a transaction:
    /// `answered_at` is stamped first inside each resolver's `ImmediateTx`, and
    /// any reply is inserted before that transaction commits, so a reader that
    /// sees the stamp and a reply sees both. Reading the reply first could see
    /// neither.
    ///
    /// `ORDER BY id DESC LIMIT 1` rather than "the only row":
    /// `default_question` and `close_orphaned_question` skip their notice for a
    /// departed asker (stamp + event still land), and a legacy database can
    /// hold a stamp with no thread at all. Both degrade to the sentinel
    /// `"(resolved, with no reply recorded)"` rather than to `None`, which
    /// would tell a waiting asker the question is still open — and it would
    /// then wait out its whole deadline against a question that is already
    /// closed.
    pub fn question_resolution(&self, question_id: i64) -> Result<Option<String>> {
        if !self.messages_have_answered_at {
            return Ok(None);
        }
        let resolved: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE id = ?1 AND answered_at IS NOT NULL)",
            params![question_id],
            |row| row.get(0),
        )?;
        if !resolved {
            return Ok(None);
        }
        let text: Option<String> = self
            .conn
            .query_row(
                "SELECT content FROM messages WHERE reply_to = ?1 ORDER BY id DESC LIMIT 1",
                params![question_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(Some(text.unwrap_or_else(|| {
            "(resolved, with no reply recorded)".to_string()
        })))
    }

    /// Resolve a question with the fallback its asker supplied, because the
    /// deadline passed before a human answered (E2E-01-8).
    ///
    /// ## Why this is a write at all
    ///
    /// A blocking `drover ask` has to terminate, and the only two ways to stop
    /// waiting are to resolve the question or to abandon it. Abandoning it is
    /// what the old advisory `ask` effectively did, and it costs twice: the
    /// question stays open, so [`Store::agent_is_awaiting_answer`] keeps
    /// exempting an agent that has gone back to work, and the operator can
    /// still answer it minutes later — delivering a decision into a herd that
    /// has already built on the other one. That second cost IS E2E-01-8: the
    /// answer arrived at 23:32:34, four and a half minutes after a full plan
    /// had been published and worker-2 had committed T1 against it.
    ///
    /// So the deadline resolves the question. The default is not a guess — it
    /// is the value the asker itself nominated and doctrine already required it
    /// to include, which is what makes stopping safe.
    ///
    /// ## Why it is a separate fn
    ///
    /// Same reason [`Store::close_orphaned_question`] is: the event differs, and
    /// the event is the honest part. Logging `question_answered` here would make
    /// `drover tail`, the chronicle and the GUI feed all claim a human decided
    /// something a timer decided. `question_defaulted` is the whole point — an
    /// operator reading the log must be able to find every decision that was
    /// made in their absence, because those are exactly the ones worth
    /// revisiting.
    ///
    /// The CAS is [`Store::answer_question`]'s, so an operator replying in the
    /// same instant WINS and this returns `false` having written nothing: a real
    /// answer always beats the fallback, whatever order the two arrive in.
    ///
    /// The delivered message is threaded on the question like a real answer, and
    /// says plainly that it was defaulted. The asker is blocked in `cmd_ask` and
    /// learns the outcome from its return value, so this message is for the
    /// agent's NEXT `drover receive` — it is the durable record, not the
    /// notification. [`Store::insert_message`], not `send_message`, so a
    /// `require_active_agent` cannot `?` out of the open transaction and roll
    /// the whole resolution back.
    ///
    /// ## Liveness (BACK-F14 class)
    ///
    /// The asker is alive when the wait *starts*, not necessarily when the 300s
    /// deadline fires. If it has been archived in between, writing a
    /// `KIND_SYSTEM` into its inbox is the same undeliverable-delivery defect
    /// `answer_question` refuses and `close_orphaned_question` skips. Only the
    /// inbox insert is gated on [`Store::agent_is_active`]; the CAS stamp and
    /// the `question_defaulted` event stay unconditional — refusing either
    /// would leave the question open and reintroduce the latch this path
    /// exists to break. A departed asker still learns the outcome through
    /// `cmd_ask`'s return value when the process is still waiting; if the
    /// process is already gone, the event is the durable record.
    pub fn default_question(&self, question: &MessageRecord, default: &str) -> Result<bool> {
        let tx = ImmediateTx::begin(&self.conn)?;
        let stamped = tx.execute(
            "UPDATE messages SET answered_at = ?1 WHERE id = ?2 AND answered_at IS NULL",
            params![now_ms(), question.id],
        )?;
        if stamped == 0 {
            // Dropping the guard rolls back; nothing was written. An operator
            // answered inside the deadline after all.
            return Ok(false);
        }
        // Only the delivery is liveness-gated. Stamp + event stay unconditional
        // (see rustdoc above) so a departed asker cannot re-open the latch.
        if self.agent_is_active(&question.from_agent)? {
            self.insert_message(
                crate::herd::SUPERVISOR_ID,
                &question.from_agent,
                &format!(
                    "Question #{} timed out with no answer from the operator, and was \
                     resolved with the default you supplied: {default}. If that turns \
                     out to be wrong, it is a decision nobody made — say so rather than \
                     building further on it.",
                    question.id
                ),
                KIND_SYSTEM,
                None,
                Some(question.id),
            )?;
        }
        self.log_event(
            "question_defaulted",
            Some(question.from_agent.as_str()),
            None,
            Some(default),
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Retire a question that cannot be answered, WITHOUT inventing an answer.
    /// `reason` is why it is being retired, not a reply to it. Returns `false`
    /// when another writer stamped it first — the same CAS, and the same
    /// all-or-nothing transaction, as [`Store::answer_question`].
    ///
    /// The state it exists for is P8's STALL B tail: `answer_question` refuses a
    /// departed asker inside its transaction (BACK-F14, and rightly — an answer
    /// nobody can read is worse than no answer), so before this fn the question
    /// was **immortal**. `drover inbox` listed it forever, and every operator
    /// who tried to answer it got the same refusal. Narrowing the supervisor's
    /// exemption ([`Store::agent_is_awaiting_answer`]) unsticks the herd but
    /// leaves the inbox permanently dirty with no verb that can clean it.
    ///
    /// **A separate fn, deliberately.** `answer_question` is left byte-for-byte
    /// alone: BACK-F14 — *never stamp an answer that cannot be delivered* —
    /// stays checkable precisely because closing is not a mode of answering, and
    /// the two write different events. The event is `question_closed`, carrying
    /// `reason` in `detail` exactly as `answer_question` passes the answer:
    /// reusing `question_answered` would make `drover tail` and the chronicle
    /// claim a delivery that never happened.
    ///
    /// ⚠ **A LIVE asker is woken.** Closing is reachable on an asker that is
    /// still running (an operator retiring a stale question), and
    /// `main.rs:cmd_receive`'s wait loop returns only on `has_unread_messages`
    /// or its deadline — it never observes `answered_at`. A silent close would
    /// therefore leave the asker holding the `receive --wait` that
    /// `herd.rs:BRIEF_ASK_LINE` MANDATES, forever, while its now-unexempted
    /// lease is reclaimed out from under it: a fresh permanent stall
    /// manufactured by the slice that exists to kill them. The notice is a
    /// `KIND_SYSTEM` message threaded on the question (`reply_to`), and it says
    /// plainly that no answer is coming — so BACK-F14 still holds.
    /// [`Store::insert_message`], not [`Store::send_message`]: the latter's
    /// `require_active_agent` would `?` out of the open [`ImmediateTx`], and
    /// `ImmediateTx::drop` would roll the close back.
    ///
    /// Returns what it DID, not merely whether it won the CAS, because the one
    /// fact stdout wants — was the asker woken? — is decided here under the write
    /// lock and nowhere else. `main.rs:cmd_reply` used to re-read liveness before
    /// the call and print from that, so an asker that left in between was
    /// announced as told, and one that joined in between was not: a receipt for a
    /// message the store had just decided differently about.
    pub fn close_orphaned_question(
        &self,
        question: &MessageRecord,
        reason: &str,
    ) -> Result<CloseOutcome> {
        let tx = ImmediateTx::begin(&self.conn)?;
        let stamped = tx.execute(
            "UPDATE messages SET answered_at = ?1 WHERE id = ?2 AND answered_at IS NULL",
            params![now_ms(), question.id],
        )?;
        if stamped == 0 {
            // Dropping the guard rolls back; nothing was written.
            return Ok(CloseOutcome::AlreadyResolved);
        }
        // Read inside the transaction, like `answer_question`'s asker guard: the
        // decision to wake must be made under the same write lock that stamped
        // the question, or an asker that left in between gets a message it can
        // never read — and one that JOINED in between gets none at all.
        let asker_woken = self.agent_is_active(&question.from_agent)?;
        if asker_woken {
            self.insert_message(
                crate::herd::SUPERVISOR_ID,
                &question.from_agent,
                &format!(
                    "Question #{} was closed without an answer: {reason}. \
                     Nobody is going to reply to it — proceed on your own \
                     judgement, or ask again with \
                     `drover ask \"<question>\" --as <you> --default \"<value>\"`.",
                    question.id
                ),
                KIND_SYSTEM,
                None,
                Some(question.id),
            )?;
        }
        self.log_event(
            "question_closed",
            Some(question.from_agent.as_str()),
            None,
            Some(reason),
        )?;
        tx.commit()?;
        Ok(CloseOutcome::Closed { asker_woken })
    }

    /// Atomically read and mark messages as read (peek + mark in one write
    /// transaction). Use `peek_unread`/`mark_read` when delivery can fail.
    pub fn receive_messages(&self, agent_id: &str) -> Result<Vec<MessageRecord>> {
        self.require_active_agent(agent_id)?;
        let tx = ImmediateTx::begin(&self.conn)?;
        let mut stmt = self.conn.prepare(
            "SELECT id, from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to, answered_at
             FROM messages WHERE to_agent = ?1 AND read_at IS NULL ORDER BY created_at, id",
        )?;
        let messages: Vec<MessageRecord> = stmt
            .query_map([agent_id], map_message_row)?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        if !messages.is_empty() {
            let ids: Vec<i64> = messages.iter().map(|m| m.id).collect();
            let placeholders = std::iter::repeat_n("?", ids.len())
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "UPDATE messages SET read_at = {} WHERE read_at IS NULL AND id IN ({placeholders})",
                now_ms()
            );
            self.conn.execute(&sql, params_from_iter(ids))?;
        }
        tx.commit()?;
        Ok(messages)
    }

    pub fn has_unread_messages(&self, agent_id: &str) -> Result<bool> {
        self.require_active_agent(agent_id)?;
        let has: bool = self.conn.query_row(
            "SELECT COUNT(*) > 0 FROM messages WHERE to_agent = ?1 AND read_at IS NULL",
            [agent_id],
            |row| row.get(0),
        )?;
        Ok(has)
    }

    pub fn unread_counts(&self) -> Result<Vec<(String, i64)>> {
        let mut stmt = self.conn.prepare(
            "SELECT to_agent, COUNT(*) FROM messages WHERE read_at IS NULL GROUP BY to_agent",
        )?;
        let rows = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn pending_messages(&self) -> Result<Vec<MessageRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to, answered_at
             FROM messages WHERE read_at IS NULL ORDER BY created_at, id",
        )?;
        let messages = stmt
            .query_map([], map_message_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(messages)
    }

    /// UNANSWERED `question`-kind messages addressed to the supervisor,
    /// oldest first — the operator's inbox.
    ///
    /// The kind scoping is load-bearing, not cosmetic: `drover` is a
    /// permanently active registered agent, `broadcast_message` excludes only
    /// the sender, and the shipped orchestrator doctrine broadcasts at every
    /// goal completion — so an unscoped inbox would accumulate one `@all` note
    /// per completed item until somebody read the supervisor's mail.
    ///
    /// The `answered_at` scoping is load-bearing for a different reason.
    /// `read_at` means "delivered", and the supervisor's mailbox CAN be
    /// drained: `drover` is a registered agent, so `drover receive drover` is
    /// a legal command and `mark_read` closes every unread row addressed to
    /// it. Scoping the inbox on `read_at` therefore let one ordinary delivery
    /// silently destroy every open question. A question is closed by being
    /// ANSWERED (`cmd_reply` stamps `answered_at`), never by being read.
    pub fn questions_for_supervisor(&self) -> Result<Vec<MessageRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to, answered_at
             FROM messages
             WHERE answered_at IS NULL AND to_agent = ?1 AND kind = ?2
             ORDER BY created_at, id",
        )?;
        let messages = stmt
            .query_map(
                params![crate::herd::SUPERVISOR_ID, KIND_QUESTION],
                map_message_row,
            )?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(messages)
    }

    /// True iff `agent_id` is **actually** waiting on an operator: it is
    /// `active` AND holds an unanswered `KIND_QUESTION` asked during its
    /// CURRENT registration. This is the predicate the supervisor's four
    /// exemption sites are keyed on to decide that a silent agent is
    /// legitimately blocked rather than stuck: `herd.rs:Herder::tick`'s
    /// expired-lease arm, its `stale_agents` nudge/loop-break arm, its
    /// settle-prod arm, and `herd.rs:Herder::momentum_pass` — a SEPARATE fn, so
    /// a reader grepping `Herder::tick` finds only three of the four.
    ///
    /// "Unanswered" is the same `answered_at` latch `questions_for_supervisor`
    /// and `open_questions` read, so the operator's inbox and the supervisor's
    /// exemption can never disagree about what is still outstanding.
    ///
    /// Each clause closes a permanent herd stall that P4d's predicate
    /// (`agent_has_open_question`, retired in P8 with the last of its callers)
    /// left open by asking only *"does an unanswered question exist?"*:
    ///
    /// * **`status = 'active'`.** An archived agent cannot read an answer, so
    ///   its dangling question exempted its EXPIRED lease from reclaim forever:
    ///   the task stayed `claimed` by an agent that no longer exists, while an
    ///   identical task held by a non-asking agent self-healed. The producers
    ///   are `herd.rs:Herder::respawn` and `herd.rs:up`, whose
    ///   [`Store::unregister_agent`] archival is permanent on their error
    ///   paths, and `herd.rs:retire_herd` skips non-active rows — so once the
    ///   strand existed, not even `drover down` could clear it.
    /// * **`created_at >= joined_at`.** [`Store::register_agent_unique`]
    ///   rewrites `joined_at` on every reactivation and [`Store::retire_agent`]
    ///   never touches `messages`, so the documented `drover down` → `drover
    ///   up` cycle handed the NEW incarnation of the same id the OLD one's
    ///   exemption — permanently, on the strength of a question it never asked
    ///   and no longer has a process to receive.
    ///
    /// ⚠ `>=`, not `>`, and the difference is load-bearing. `util.rs:now_ms` is
    /// millisecond-resolution and `register_agent_unique` and
    /// [`Store::insert_question`] stamp it independently, so an agent that
    /// joins and immediately asks stamps both in the SAME millisecond.
    /// Tightening this to `>` would exempt nobody in the ordinary case the
    /// exemption exists for.
    ///
    /// **And the suite would barely notice — measured, by flipping the operator
    /// and running each candidate five times.** Exactly ONE test catches it,
    /// `herd.rs:a_waiting_orchestrator_with_an_open_question_is_not_nudged`, and
    /// only in 3 of 5 runs, because it is the only one that registers and asks
    /// back to back. `herd.rs:settle_prod_exemption_defers_until_answer` and
    /// `herd.rs:an_expired_lease_is_not_requeued_while_its_owner_awaits_an_answer`
    /// both do real work in between, so `created_at > joined_at` holds for them
    /// regardless and they stay green under the wrong operator. Do not read the
    /// green suite as protection for this character.
    ///
    /// One statement, so "active" and "unanswered" cannot drift apart between
    /// two reads. The `agents` probe is a correlated `EXISTS` and not a join
    /// because both tables carry an `id` column and a joined projection fails
    /// at runtime with *"ambiguous column name: id"*.
    ///
    /// Returns `Result` so the tick sites keep their `.unwrap_or(false)`
    /// legacy-db degradation: a store too old to answer must exempt nobody.
    ///
    /// Every CALLER is on `herd.rs`'s read-write tick path; no projection reads
    /// it. `doctor.rs:check_stranded_question` reports the same two states on a
    /// read-only path but does NOT call this — it re-expresses the `active` and
    /// `created_at >= joined_at` clauses per QUESTION, because this fn answers
    /// about an AGENT (see the ⚠ on that fn). The two must be narrowed together
    /// or the exemption and the report drift apart.
    pub fn agent_is_awaiting_answer(&self, agent_id: &str) -> Result<bool> {
        let n: i64 = self.conn.query_row(
            "SELECT EXISTS(\
               SELECT 1 FROM messages m \
                WHERE m.from_agent = ?1 AND m.answered_at IS NULL AND m.kind = ?2 \
                  AND EXISTS(SELECT 1 FROM agents a \
                              WHERE a.id = ?1 AND a.status = 'active' \
                                AND m.created_at >= a.joined_at))",
            params![agent_id, KIND_QUESTION],
            |row| row.get(0),
        )?;
        Ok(n == 1)
    }

    /// Unanswered questions for the operator, enriched with each question's
    /// backlog item (`task_id`), recommended default and whether its asker is
    /// still there. Read-only-safe: a db too old to have `answered_at` has no
    /// modern questions, so short-circuit; `answer_default` is projected so a db
    /// between v0.9.0 and v0.13.0 reads it as None rather than erroring. Oldest
    /// first, like `questions_for_supervisor`.
    ///
    /// `asker_active` is a **correlated `EXISTS`, not a join** (P8): `agents`
    /// and `messages` both carry an `id` column and the `answer_default`
    /// projection above is interpolated unqualified, so a joined projection
    /// fails at runtime with *"ambiguous column name: id"* — a defect no
    /// compiler catches.
    pub fn open_questions(&self) -> Result<Vec<QuestionRecord>> {
        if !self.messages_have_answered_at {
            return Ok(Vec::new());
        }
        let sql = format!(
            "SELECT id, from_agent, content, created_at, task_id, {}, \
                    EXISTS(SELECT 1 FROM agents a \
                            WHERE a.id = messages.from_agent AND a.status = 'active') \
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
                    asker_active: row.get(6)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// One message by row id, or `None` when there is no such row.
    ///
    /// Deliberately NOT kind-scoped or recipient-scoped: `drover reply` has to
    /// be able to see a note, or a message addressed to somebody else, in
    /// order to refuse it with an accurate reason (BACK-F14).
    pub fn get_message(&self, id: i64) -> Result<Option<MessageRecord>> {
        let message = self
            .conn
            .query_row(
                "SELECT id, from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to, answered_at
                 FROM messages WHERE id = ?1",
                [id],
                map_message_row,
            )
            .optional()?;
        Ok(message)
    }

    pub fn all_messages(&self, agent_id: Option<&str>) -> Result<Vec<MessageRecord>> {
        let messages = match agent_id {
            Some(id) => {
                let mut stmt = self.conn.prepare(
                    "SELECT id, from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to, answered_at
                     FROM messages WHERE from_agent = ?1 OR to_agent = ?1 ORDER BY created_at, id",
                )?;
                let rows = stmt
                    .query_map([id], map_message_row)?
                    .collect::<Result<Vec<_>, _>>()?;
                rows
            }
            None => {
                let mut stmt = self.conn.prepare(
                    "SELECT id, from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to, answered_at
                     FROM messages ORDER BY created_at, id",
                )?;
                let rows = stmt
                    .query_map([], map_message_row)?
                    .collect::<Result<Vec<_>, _>>()?;
                rows
            }
        };
        Ok(messages)
    }

    /// The snapshot's message tail — the one message read reachable from a
    /// read-only `Store`, hence the only one whose projection is built rather
    /// than literal (`answered_at_projection`).
    pub fn recent_messages(&self, limit: i64) -> Result<Vec<MessageRecord>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT id, from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to, {}
             FROM messages ORDER BY id DESC LIMIT ?1",
            self.answered_at_projection()
        ))?;
        let mut messages = stmt
            .query_map([limit], map_message_row)?
            .collect::<Result<Vec<_>, _>>()?;
        messages.reverse();
        Ok(messages)
    }

    // --- tasks ---

    pub fn create_task(
        &self,
        created_by: &str,
        assigned_to: &str,
        title: &str,
        body: &str,
        priority: i64,
    ) -> Result<String> {
        self.create_task_with_deps(created_by, assigned_to, title, body, priority, &[])
    }

    pub fn create_task_with_deps(
        &self,
        created_by: &str,
        assigned_to: &str,
        title: &str,
        body: &str,
        priority: i64,
        deps: &[String],
    ) -> Result<String> {
        self.require_active_agent(created_by)?;
        self.require_active_agent(assigned_to)?;
        let now = now_ms();
        let tx = ImmediateTx::begin(&self.conn)?;
        // Validate every prerequisite exists BEFORE inserting anything, under the
        // write lock, so a bad `--after` leaves the store byte-for-byte unchanged.
        // A brand-new task has no dependents, so no `--after` can form a cycle
        // (spec locked decision 6) — nothing to check for that here.
        for dep in deps {
            let status: Option<String> = self
                .conn
                .query_row("SELECT status FROM tasks WHERE id = ?1", [dep], |row| {
                    row.get(0)
                })
                .optional()?;
            match status {
                None => bail!("no task with id {dep} to depend on (--after)"),
                Some(s) if s == TASK_CANCELLED => {
                    bail!("cannot depend on cancelled task {dep}")
                }
                Some(_) => {}
            }
        }
        // Short ids can collide; regenerate instead of surfacing a raw
        // UNIQUE-constraint error to an agent mid-loop.
        let mut task_id = short_task_id();
        let mut inserted = 0;
        for _ in 0..8 {
            inserted = self.conn.execute(
                "INSERT OR IGNORE INTO tasks (id, title, body, created_by, assigned_to, status, priority,
                                    lease_expires_at, attempts, result_summary, review_note,
                                    created_at, updated_at, completed_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, 0, NULL, NULL, ?8, ?8, NULL)",
                params![task_id, title, body, created_by, assigned_to, TASK_QUEUED, priority, now],
            )?;
            if inserted > 0 {
                break;
            }
            task_id = short_task_id();
        }
        if inserted == 0 {
            bail!("could not allocate a unique task id");
        }
        for dep in deps {
            self.conn.execute(
                "INSERT OR IGNORE INTO task_deps (task_id, depends_on_id) VALUES (?1, ?2)",
                params![task_id, dep],
            )?;
        }
        self.conn.execute(
            "INSERT INTO messages (from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to)
             VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, NULL)",
            params![created_by, assigned_to, title, now, KIND_TASK_ASSIGNED, task_id],
        )?;
        self.conn.execute(
            "INSERT INTO events (ts, kind, agent, task_id, detail) VALUES (?1, 'task_create', ?2, ?3, ?4)",
            params![now, created_by, task_id, format!("→ {assigned_to}: {title}")],
        )?;
        tx.commit()?;
        Ok(task_id)
    }

    /// Autonomously assign a ready pooled task to `agent_id` under ONE
    /// `BEGIN IMMEDIATE` guard (DISP-F05). The composed conditional UPDATE
    /// guards BOTH sides: the task must still be `queued` with `assigned_to
    /// IS NULL`, and the agent must own zero other `queued`/`claimed` tasks
    /// (WIP=1). Two racing supervisors thus can neither double-assign one
    /// task nor load one agent two-deep (DISP-N04). A lost race (rowcount 0)
    /// writes NOTHING — no phantom assignment message — and returns
    /// `Ok(false)`; the uncommitted `ImmediateTx` rolls back on drop. On a
    /// win it emits the same `KIND_TASK_ASSIGNED` message `create_task_with_deps`
    /// does (store.rs:1105-1109) plus a `task_dispatch` event, all in the one
    /// transaction. It sets `assigned_to` only — never a `task_deps` edge (DISP-N05).
    pub fn dispatch_ready(&self, task_id: &str, agent_id: &str) -> Result<bool> {
        let now = now_ms();
        let tx = ImmediateTx::begin(&self.conn)?;
        let updated = self.conn.execute(
            "UPDATE tasks SET assigned_to = ?1, updated_at = ?2
             WHERE id = ?3 AND status = ?4 AND assigned_to IS NULL
               AND NOT EXISTS (
                    SELECT 1 FROM tasks
                    WHERE assigned_to = ?1 AND status IN (?4, ?5))
               AND NOT EXISTS (
                    SELECT 1 FROM task_deps d JOIN tasks p ON p.id = d.depends_on_id
                    WHERE d.task_id = ?3 AND p.status != ?6)",
            params![agent_id, now, task_id, TASK_QUEUED, TASK_CLAIMED, TASK_DONE],
        )?;
        if updated == 0 {
            // Lost the task-side or agent-side guard: write nothing. Dropping
            // `tx` here ROLLBACKs the empty transaction (no phantom message).
            return Ok(false);
        }
        // `created_by` is the pooling author (the message's from_agent); `title`
        // is its content — mirroring the assign message create_task_with_deps emits.
        let (created_by, title): (String, String) = self.conn.query_row(
            "SELECT created_by, title FROM tasks WHERE id = ?1",
            [task_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        self.conn.execute(
            "INSERT INTO messages (from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to)
             VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, NULL)",
            params![created_by, agent_id, title, now, KIND_TASK_ASSIGNED, task_id],
        )?;
        self.conn.execute(
            "INSERT INTO events (ts, kind, agent, task_id, detail) VALUES (?1, 'task_dispatch', ?2, ?3, ?4)",
            params![now, agent_id, task_id, format!("→ {agent_id}: {title}")],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Create a POOLED task: `assigned_to = NULL`, `target_role` set, `status =
    /// queued`. Additive sibling of `create_task_with_deps` (which stays
    /// byte-for-byte). Validates every prerequisite identically and emits a
    /// `task_create` event only — NO `task_assigned` message, because nobody is
    /// assigned yet; the dispatch pass assigns an idle role-matched agent later
    /// (DISP-F01).
    pub fn create_pooled_task_with_deps(
        &self,
        created_by: &str,
        target_role: &str,
        title: &str,
        body: &str,
        priority: i64,
        deps: &[String],
    ) -> Result<String> {
        self.require_active_agent(created_by)?;
        let now = now_ms();
        let tx = ImmediateTx::begin(&self.conn)?;
        // Validate every prerequisite exists BEFORE inserting anything, under the
        // write lock, so a bad `--after` leaves the store byte-for-byte unchanged.
        // A brand-new task has no dependents, so no `--after` can form a cycle
        // (spec locked decision 6) — nothing to check for that here.
        for dep in deps {
            let status: Option<String> = self
                .conn
                .query_row("SELECT status FROM tasks WHERE id = ?1", [dep], |row| {
                    row.get(0)
                })
                .optional()?;
            match status {
                None => bail!("no task with id {dep} to depend on (--after)"),
                Some(s) if s == TASK_CANCELLED => {
                    bail!("cannot depend on cancelled task {dep}")
                }
                Some(_) => {}
            }
        }
        // Short ids can collide; regenerate instead of surfacing a raw
        // UNIQUE-constraint error to an agent mid-loop.
        let mut task_id = short_task_id();
        let mut inserted = 0;
        for _ in 0..8 {
            inserted = self.conn.execute(
                "INSERT OR IGNORE INTO tasks (id, title, body, created_by, assigned_to, target_role, status,
                                    priority, lease_expires_at, attempts, result_summary, review_note,
                                    created_at, updated_at, completed_at)
                 VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, ?7, NULL, 0, NULL, NULL, ?8, ?8, NULL)",
                params![task_id, title, body, created_by, target_role, TASK_QUEUED, priority, now],
            )?;
            if inserted > 0 {
                break;
            }
            task_id = short_task_id();
        }
        if inserted == 0 {
            bail!("could not allocate a unique task id");
        }
        for dep in deps {
            self.conn.execute(
                "INSERT OR IGNORE INTO task_deps (task_id, depends_on_id) VALUES (?1, ?2)",
                params![task_id, dep],
            )?;
        }
        // task_create only — the pool has no assignee, so no KIND_TASK_ASSIGNED.
        self.conn.execute(
            "INSERT INTO events (ts, kind, agent, task_id, detail) VALUES (?1, 'task_create', ?2, ?3, ?4)",
            params![now, created_by, task_id, format!("pooled → {target_role}: {title}")],
        )?;
        tx.commit()?;
        Ok(task_id)
    }

    pub fn get_task(&self, task_id: &str) -> Result<Option<TaskRecord>> {
        let task = self
            .conn
            .query_row(
                &format!("{} WHERE id = ?1", self.task_select()),
                [task_id],
                map_task_row,
            )
            .optional()?;
        Ok(task)
    }

    fn require_task(&self, task_id: &str) -> Result<TaskRecord> {
        self.get_task(task_id)?
            .with_context(|| format!("task {task_id} does not exist"))
    }

    /// The task_ids this task depends on (its prerequisites / forward edges).
    pub fn task_deps(&self, task_id: &str) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT depends_on_id FROM task_deps WHERE task_id = ?1 ORDER BY depends_on_id",
        )?;
        let ids = stmt
            .query_map([task_id], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }

    /// If adding `task_id → depends_on_id` would close a cycle, return the
    /// offending path — `depends_on_id` back to `task_id` along prerequisite edges
    /// — so the refusal can NAME it (spec D4); `None` when the edge is safe.
    /// Breadth-first with a parent map, so the path returned is the SHORTEST one.
    /// Visited-set bounded, so even a hand-corrupted cyclic `task_deps` still
    /// terminates (the DEP-N06 pattern, `transitive_dependents_including`).
    fn dep_cycle_path(&self, task_id: &str, depends_on_id: &str) -> Result<Option<Vec<String>>> {
        // prereq → the node that discovered it, for path reconstruction.
        let mut parent: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        let mut visited = std::collections::HashSet::new();
        let mut queue = std::collections::VecDeque::new();
        visited.insert(depends_on_id.to_string());
        queue.push_back(depends_on_id.to_string());
        while let Some(id) = queue.pop_front() {
            if id == task_id {
                // Walk the parent chain back to `depends_on_id`, then flip it: the
                // path reads forward along prerequisite edges and ENDS at `task_id`,
                // so prefixing `task_id` yields the closed loop.
                let mut path = Vec::new();
                let mut cursor = Some(id);
                while let Some(node) = cursor {
                    cursor = parent.get(&node).cloned();
                    path.push(node);
                }
                path.reverse();
                return Ok(Some(path));
            }
            for prereq in self.task_deps(&id)? {
                if visited.insert(prereq.clone()) {
                    parent.insert(prereq.clone(), id.clone());
                    queue.push_back(prereq);
                }
            }
        }
        Ok(None)
    }

    /// Add prerequisite `depends_on_id` to `task_id` (A depends on B) post-hoc.
    /// Operator verb — no agent lease. EVERY rule (existence, self-edge,
    /// queued-only D2, cancelled-prereq D5, cycle-freedom D4) is checked INSIDE
    /// the `BEGIN IMMEDIATE` guard — the `create_task_with_deps` and
    /// `requeue_task` pattern — because post-hoc editing *can* close a cycle: two
    /// concurrent supervisors validating outside the write lock could each see a
    /// cycle-free graph and together commit one. A refused edit `bail!`s while
    /// `tx` is alive, so Drop ROLLBACKs and the store is left byte-for-byte
    /// unchanged.
    ///
    /// What this transaction does **not** do is stop a concurrent CLAIM. `BEGIN
    /// IMMEDIATE` serialises *writers*, but a claim whose readiness read happened
    /// **before** this transaction still commits **after** it, so the D2 check
    /// here cannot see it coming: on this lock alone the claim would land on top
    /// of the brand-new edge and a blocked task would reach `claimed`. That half
    /// of the race is closed on the other side — `claim_task` takes its own
    /// `ImmediateTx` and re-asserts readiness inside its guarded UPDATE, so the
    /// claim is the one that loses. The two are a pair; neither is sufficient
    /// alone.
    pub fn add_task_dep(&self, task_id: &str, depends_on_id: &str) -> Result<AddDepOutcome> {
        let now = now_ms();
        let tx = ImmediateTx::begin(&self.conn)?;
        let task = self.require_task(task_id)?;
        let prereq = self.require_task(depends_on_id)?;
        if task_id == depends_on_id {
            bail!("a task cannot depend on itself ({task_id})");
        }
        if task.status != TASK_QUEUED {
            bail!(
                "task {task_id} is already {}; prerequisites only affect queued tasks",
                task.status
            );
        }
        if prereq.status == TASK_CANCELLED {
            bail!("cannot depend on cancelled task {depends_on_id}");
        }
        if let Some(path) = self.dep_cycle_path(task_id, depends_on_id)? {
            bail!(
                "that edge would create a dependency cycle: {task_id} → {}",
                path.join(" → ")
            );
        }
        let inserted = self.conn.execute(
            "INSERT OR IGNORE INTO task_deps (task_id, depends_on_id) VALUES (?1, ?2)",
            params![task_id, depends_on_id],
        )?;
        let outcome = if inserted > 0 {
            self.conn.execute(
                "INSERT INTO events (ts, kind, agent, task_id, detail) VALUES (?1, 'task_blocked', NULL, ?2, ?3)",
                params![now, task_id, format!("blocked on {depends_on_id}")],
            )?;
            // A ROUTED task that drover already dispatched is still `queued` with an
            // assignee (`dispatch_ready` sets only `assigned_to`), so D2 accepts it —
            // but `dispatchable_tasks` requires `assigned_to IS NULL`, so once blocked
            // it leaves the frontier for good and the dispatch-pass reclaim only fires
            // for a STALE assignee. Return it to the pool in this same transaction so
            // the tick after the prereq lands re-dispatches it and the live agent's
            // WIP=1 slot is freed now. Deliberately NOT via `return_to_pool`: that
            // bumps `dispatch_attempts` and would let repeated operator holds
            // poison-park the task. Skipped when the edge changed nothing (a D5
            // already-`done` prereq leaves the task ready) and for PINNED tasks,
            // whose assignee IS the operator's routing choice.
            if task.target_role.is_some()
                && task.assigned_to.is_some()
                && !self.unsatisfied_deps(task_id)?.is_empty()
            {
                let prev = task.assigned_to.as_deref().unwrap_or_default();
                self.conn.execute(
                    "UPDATE tasks SET assigned_to = NULL, updated_at = ?1
                     WHERE id = ?2 AND status = ?3 AND assigned_to = ?4",
                    params![now, task_id, TASK_QUEUED, prev],
                )?;
                self.conn.execute(
                    "INSERT INTO events (ts, kind, agent, task_id, detail) VALUES (?1, 'dispatch_reclaim', ?2, ?3, ?4)",
                    params![now, prev, task_id, "operator hold — returned to the pool"],
                )?;
            }
            AddDepOutcome::Added
        } else {
            AddDepOutcome::AlreadyPresent
        };
        tx.commit()?;
        Ok(outcome)
    }

    /// Remove prerequisite `depends_on_id` from `task_id`. Operator verb; requires
    /// `task_id` queued (D2 — editing a claimed/terminal task's prereqs is a lie).
    /// Read INSIDE the `BEGIN IMMEDIATE` guard (mirrors `store.rs:Store::requeue_task`)
    /// so a task claimed concurrently cannot have an edge removed out from under it.
    ///
    /// This is the second queued→ready transition (`drover task unblock` and the
    /// ObjectiveBoard's unblock rail both land here), so a pinned assignee is told
    /// via `Store::notify_pinned_ready` — see [`Store::pass_task`] for the first.
    pub fn remove_task_dep(&self, task_id: &str, depends_on_id: &str) -> Result<RemoveDepOutcome> {
        let now = now_ms();
        let tx = ImmediateTx::begin(&self.conn)?;
        let task = self.require_task(task_id)?;
        if task.status != TASK_QUEUED {
            bail!(
                "task {task_id} is already {}; prerequisites only affect queued tasks",
                task.status
            );
        }
        // Readiness BEFORE the delete, under the same write lock. Removing an
        // already-satisfied prereq from an already-ready task is legal
        // (`depending_on_a_done_task_is_still_valid`) and changes nothing, so a
        // post-DELETE readiness read alone would push a phantom "claim it" at a
        // worker that was never blocked, on every such removal.
        let was_blocked = !self.task_ready(task_id)?;
        let deleted = self.conn.execute(
            "DELETE FROM task_deps WHERE task_id = ?1 AND depends_on_id = ?2",
            params![task_id, depends_on_id],
        )?;
        let outcome = if deleted > 0 {
            self.conn.execute(
                "INSERT INTO events (ts, kind, agent, task_id, detail) VALUES (?1, 'task_dep_removed', NULL, ?2, ?3)",
                params![now, task_id, format!("dep on {depends_on_id} removed")],
            )?;
            if was_blocked && self.task_ready(task_id)? {
                self.notify_pinned_ready(&task, now)?;
            }
            RemoveDepOutcome::Removed
        } else {
            RemoveDepOutcome::NotPresent
        };
        tx.commit()?;
        Ok(outcome)
    }

    /// All dependency edges as `(dependent_task_id, prerequisite_task_id)` pairs —
    /// one bulk read for the GUI dep-render (P4e), replacing N+1 per-task
    /// `task_deps` calls. Read-only-safe (GUI-N01): a pre-v0.10 db has no
    /// `task_deps` table, so short-circuit to empty rather than SELECTing from a
    /// missing table. Ordered for a stable projection/golden fixture.
    pub fn all_task_deps(&self) -> Result<Vec<(String, String)>> {
        if !self.task_deps_table_exists {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare(
            "SELECT task_id, depends_on_id FROM task_deps ORDER BY task_id, depends_on_id",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// The task_ids that depend on this task (its dependents / reverse edges).
    pub fn task_dependents(&self, task_id: &str) -> Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT task_id FROM task_deps WHERE depends_on_id = ?1 ORDER BY task_id")?;
        let ids = stmt
            .query_map([task_id], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }

    /// Prerequisites of `task_id` that are not yet `done` — the reason a task is
    /// blocked. Empty ⇒ ready. `TASK_DONE` is the lifecycle's one terminal-success
    /// state (pass_task); `review`/`queued`/`claimed`/`cancelled` never satisfy.
    fn unsatisfied_deps(&self, task_id: &str) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT d.depends_on_id FROM task_deps d JOIN tasks p ON p.id = d.depends_on_id
             WHERE d.task_id = ?1 AND p.status != ?2 ORDER BY d.depends_on_id",
        )?;
        let ids = stmt
            .query_map(params![task_id, TASK_DONE], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }

    /// A task is ready iff every prerequisite is `done`. Readiness is computed, not
    /// stored (no cache to drift). NOT monotonic: a `done` prereq cannot un-complete
    /// (cancel/requeue refuse it), but `add_task_dep` (P4f) can add a fresh
    /// unsatisfied prereq to any queued task — so every readiness check taken
    /// outside a write lock MUST be re-asserted by the write it guards.
    pub fn task_ready(&self, task_id: &str) -> Result<bool> {
        Ok(self.unsatisfied_deps(task_id)?.is_empty())
    }

    /// The specific prerequisites of `task_id` that are not yet `done` — the
    /// reason it is blocked (DEP-F07: `show`/`list` name these, not just an
    /// aggregate blocked/ready flag). Empty ⇒ ready.
    pub fn task_blockers(&self, task_id: &str) -> Result<Vec<String>> {
        self.unsatisfied_deps(task_id)
    }

    /// Queued tasks with all prerequisites `done` — the claimable set the
    /// orchestrator dispatches (DEP-F06).
    pub fn ready_tasks(&self) -> Result<Vec<TaskRecord>> {
        let mut stmt = self.conn.prepare(&format!(
            "{} WHERE status = ?1 AND NOT EXISTS (
                SELECT 1 FROM task_deps d JOIN tasks p ON p.id = d.depends_on_id
                WHERE d.task_id = tasks.id AND p.status != ?2)
             ORDER BY priority DESC, created_at, id",
            self.task_select()
        ))?;
        let tasks = stmt
            .query_map(params![TASK_QUEUED, TASK_DONE], map_task_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(tasks)
    }

    /// Ready **pooled** tasks — the auto-dispatch frontier (DISP-F03).
    ///
    /// Dispatchable iff `queued`, every prerequisite `done` (the P4b-1 readiness
    /// predicate, identical to `ready_tasks`), and *pooled*
    /// (`assigned_to IS NULL AND target_role IS NOT NULL`). Pinned tasks
    /// (assignee set, no `target_role`) and blocked pooled tasks are excluded.
    /// Priority-then-age ordered so the highest-priority ready task dispatches
    /// first. Write-path only (the dispatch pass), read once per tick (DISP-N08).
    pub fn dispatchable_tasks(&self) -> Result<Vec<TaskRecord>> {
        let mut stmt = self.conn.prepare(&format!(
            "{} WHERE status = ?1 AND assigned_to IS NULL AND target_role IS NOT NULL
               AND NOT EXISTS (
                 SELECT 1 FROM task_deps d JOIN tasks p ON p.id = d.depends_on_id
                 WHERE d.task_id = tasks.id AND p.status != ?2)
             ORDER BY priority DESC, created_at, id",
            self.task_select()
        ))?;
        let tasks = stmt
            .query_map(params![TASK_QUEUED, TASK_DONE], map_task_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(tasks)
    }

    pub fn list_tasks(
        &self,
        assigned_to: Option<&str>,
        status: Option<&str>,
    ) -> Result<Vec<TaskRecord>> {
        let mut sql = format!("{} WHERE 1=1", self.task_select());
        let mut binds: Vec<String> = Vec::new();
        if let Some(agent) = assigned_to {
            binds.push(agent.to_string());
            sql.push_str(&format!(" AND assigned_to = ?{}", binds.len()));
        }
        if let Some(status) = status {
            binds.push(status.to_string());
            sql.push_str(&format!(" AND status = ?{}", binds.len()));
        }
        sql.push_str(" ORDER BY priority DESC, created_at, id");
        let mut stmt = self.conn.prepare(&sql)?;
        let tasks = stmt
            .query_map(params_from_iter(binds), map_task_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(tasks)
    }

    pub fn claim_task(&self, agent_id: &str, task_id: &str) -> Result<()> {
        self.require_active_agent(agent_id)?;
        let task = self.require_task(task_id)?;
        if task.status != TASK_QUEUED {
            bail!("task {task_id} is not queued (status: {})", task.status);
        }
        if task.assigned_to.as_deref() != Some(agent_id) {
            bail!(
                "task {task_id} is assigned to {}, not {agent_id}",
                task.assigned_to.as_deref().unwrap_or("nobody")
            );
        }
        // Dependency gate (DEP-F04): a task cannot start until every prerequisite
        // is done. Readiness is NOT monotonic as of P4f — `add_task_dep` can give a
        // queued task a fresh unsatisfied prereq — so the check must be taken under
        // the write lock and re-asserted by the guarded UPDATE, or a `task block`
        // committing between the two would let a blocked task reach `claimed`.
        let now = now_ms();
        let tx = ImmediateTx::begin(&self.conn)?;
        let blockers = self.unsatisfied_deps(task_id)?;
        if !blockers.is_empty() {
            bail!(
                "task {task_id} is blocked — waiting on {}",
                blockers.join(", ")
            );
        }
        let updated = tx.execute(
            "UPDATE tasks SET status = ?1, lease_expires_at = ?2, updated_at = ?3
             WHERE id = ?4 AND status = ?5 AND assigned_to = ?6
               AND NOT EXISTS (
                    SELECT 1 FROM task_deps d JOIN tasks p ON p.id = d.depends_on_id
                    WHERE d.task_id = ?4 AND p.status != ?7)",
            params![
                TASK_CLAIMED,
                now + TASK_LEASE_MS,
                now,
                task_id,
                TASK_QUEUED,
                agent_id,
                TASK_DONE
            ],
        )?;
        ensure_updated(updated, task_id)?;
        self.log_event(
            "task_claim",
            Some(agent_id),
            Some(task_id),
            Some(&task.title),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Worker finishes → task moves to `review` (awaiting pass/fail).
    pub fn finish_task(&self, agent_id: &str, task_id: &str, summary: &str) -> Result<()> {
        self.require_active_agent(agent_id)?;
        let task = self.require_task(task_id)?;
        if task.status != TASK_CLAIMED {
            bail!("task {task_id} is not claimed (status: {})", task.status);
        }
        if task.assigned_to.as_deref() != Some(agent_id) {
            bail!("task {task_id} is not claimed by {agent_id}");
        }
        let now = now_ms();
        let tx = ImmediateTx::begin(&self.conn)?;
        let updated = tx.execute(
            "UPDATE tasks SET status = ?1, result_summary = ?2, updated_at = ?3, lease_expires_at = NULL
             WHERE id = ?4 AND status = ?5 AND assigned_to = ?6",
            params![TASK_REVIEW, summary, now, task_id, TASK_CLAIMED, agent_id],
        )?;
        ensure_updated(updated, task_id)?;
        // The creator learns about the finish automatically — no reliance on
        // the worker remembering to send a separate message.
        if task.created_by != agent_id {
            self.conn.execute(
                "INSERT INTO messages (from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to)
                 VALUES (?1, ?2, ?3, ?4, NULL, 'note', ?5, NULL)",
                params![
                    agent_id,
                    task.created_by,
                    format!("REVIEW {task_id}: {summary}"),
                    now,
                    task_id
                ],
            )?;
        }
        self.conn.execute(
            "INSERT INTO events (ts, kind, agent, task_id, detail) VALUES (?1, 'task_done', ?2, ?3, ?4)",
            params![now, agent_id, task_id, summary],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Reviewer approves → terminal `done`.
    pub fn pass_task(&self, agent_id: &str, task_id: &str, note: Option<&str>) -> Result<()> {
        self.require_active_agent(agent_id)?;
        let task = self.require_task(task_id)?;
        if task.status != TASK_REVIEW {
            bail!("task {task_id} is not in review (status: {})", task.status);
        }
        let now = now_ms();
        let tx = ImmediateTx::begin(&self.conn)?;
        let updated = tx.execute(
            "UPDATE tasks SET status = ?1, review_note = ?2, completed_at = ?3, updated_at = ?3
             WHERE id = ?4 AND status = ?5",
            params![TASK_DONE, note, now, task_id, TASK_REVIEW],
        )?;
        ensure_updated(updated, task_id)?;
        // DEP-F05: this pass may have completed the LAST prerequisite of some
        // dependents. `task_ready` now sees this task as `done`, so a dependent is
        // newly ready iff it has no OTHER unsatisfied prereq — emit exactly one
        // `task_unblocked` per such dependent. A dependent still waiting on another
        // prereq is not ready and gets no event.
        //
        // The record is bound rather than mapped away because the same arm now also
        // has to tell a PINNED dependent's assignee (`notify_pinned_ready`): the
        // event is for the operator's chronicle, and nothing in it reaches the
        // worker that is sitting on `receive --wait` (P8 STALL A). A missing row
        // still means "not queued", exactly as the old `.unwrap_or(false)` did.
        for dependent in self.task_dependents(task_id)? {
            let Some(dependent_task) = self.get_task(&dependent)? else {
                continue;
            };
            if dependent_task.status == TASK_QUEUED && self.task_ready(&dependent)? {
                self.conn.execute(
                    "INSERT INTO events (ts, kind, agent, task_id, detail) VALUES (?1, 'task_unblocked', NULL, ?2, ?3)",
                    params![now, dependent, format!("unblocked by {task_id}")],
                )?;
                self.notify_pinned_ready(&dependent_task, now)?;
            }
        }
        let verdict = format!(
            "PASSED {task_id}{}",
            note.map(|n| format!(": {n}")).unwrap_or_default()
        );
        let mut recipients: Vec<&str> = vec![task.created_by.as_str()];
        if let Some(worker) = task.assigned_to.as_deref() {
            if !recipients.contains(&worker) {
                recipients.push(worker);
            }
        }
        for to in recipients {
            if to != agent_id {
                tx.execute(
                    "INSERT INTO messages (from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to)
                     VALUES (?1, ?2, ?3, ?4, NULL, 'note', ?5, NULL)",
                    params![agent_id, to, verdict, now, task_id],
                )?;
            }
        }
        self.conn.execute(
            "INSERT INTO events (ts, kind, agent, task_id, detail) VALUES (?1, 'task_pass', ?2, ?3, ?4)",
            params![now, agent_id, task_id, note],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Reviewer rejects → back to `queued` with `attempts++` and a message to
    /// the worker. A **routed** task (target_role set) is returned to the
    /// *pool* (assigned_to NULL) instead of bounced to a worker drover may have
    /// since loaded one-deep — DISP-F07 / decision 8. The review `attempts`
    /// counter still increments (this is the sole `attempts + 1` site); the
    /// dedicated `dispatch_attempts` reclaim counter is untouched by review-rework
    /// (spec DISP-F07: a reviewer-failed task is never parked). The routed
    /// pool-return is inlined here — NOT via `return_to_pool`, which would bump
    /// that counter.
    pub fn fail_task(&self, agent_id: &str, task_id: &str, reason: &str) -> Result<()> {
        self.require_active_agent(agent_id)?;
        let task = self.require_task(task_id)?;
        if task.status != TASK_REVIEW {
            bail!("task {task_id} is not in review (status: {})", task.status);
        }
        let routed = task.target_role.is_some();
        let now = now_ms();
        let tx = ImmediateTx::begin(&self.conn)?;
        let sql = if routed {
            "UPDATE tasks SET status = ?1, review_note = ?2, attempts = attempts + 1,
                    assigned_to = NULL, result_summary = NULL, updated_at = ?3
             WHERE id = ?4 AND status = ?5"
        } else {
            "UPDATE tasks SET status = ?1, review_note = ?2, attempts = attempts + 1,
                    result_summary = NULL, updated_at = ?3
             WHERE id = ?4 AND status = ?5"
        };
        let updated = tx.execute(sql, params![TASK_QUEUED, reason, now, task_id, TASK_REVIEW])?;
        ensure_updated(updated, task_id)?;
        // A pinned task bounces back to its worker; a pooled task has no worker
        // to notify — the next dispatch tick re-picks one.
        if !routed {
            if let Some(worker) = task.assigned_to.as_deref() {
                self.conn.execute(
                    "INSERT INTO messages (from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to)
                     VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, NULL)",
                    params![
                        agent_id,
                        worker,
                        format!("REWORK {task_id}: {reason}"),
                        now,
                        KIND_TASK_ASSIGNED,
                        task_id
                    ],
                )?;
            }
        }
        if task.created_by != agent_id
            && task.created_by.as_str() != task.assigned_to.as_deref().unwrap_or("")
        {
            let disposition = if routed {
                "returned to pool"
            } else {
                "requeued to worker"
            };
            self.conn.execute(
                "INSERT INTO messages (from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to)
                 VALUES (?1, ?2, ?3, ?4, NULL, 'note', ?5, NULL)",
                params![
                    agent_id,
                    task.created_by,
                    format!("FAILED {task_id}: {reason} ({disposition})"),
                    now,
                    task_id
                ],
            )?;
        }
        self.conn.execute(
            "INSERT INTO events (ts, kind, agent, task_id, detail) VALUES (?1, 'task_fail', ?2, ?3, ?4)",
            params![now, agent_id, task_id, reason],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn requeue_task(&self, task_id: &str, new_assignee: Option<&str>) -> Result<()> {
        // Read the task UNDER the write lock: BEGIN IMMEDIATE serializes this
        // against a concurrent `task done`/`task pass`, so a requeue can never
        // stomp a task that just moved on (the herder's lease-expiry path
        // races exactly the workers it polices).
        let tx = ImmediateTx::begin(&self.conn)?;
        self.requeue_task_in_tx(&tx, task_id, new_assignee)?;
        tx.commit()?;
        Ok(())
    }

    /// The **whole** body of [`Store::requeue_task`] — guard included — with
    /// only the transaction hoisted out to the caller. It exists because
    /// `retire_agent` must requeue INSIDE its own archival transaction and
    /// **nested `BEGIN IMMEDIATE` is a hard SQLite error** ("cannot start a
    /// transaction within a transaction"), so the two cannot each open one.
    /// Private and `ImmediateTx`-taking by necessity: `ImmediateTx` is a private
    /// type, so a `pub fn` accepting one is E0446.
    ///
    /// ⚠ `require_active_agent` lives HERE, not in the wrapper. It is a plain
    /// SELECT and therefore transaction-safe, and leaving it upstream would let
    /// any future in-tx caller pin a task to an archived or nonexistent agent
    /// with no refusal — a guard on one of two copies of a path, which is
    /// DEP-F07 and this codebase's most-repeated defect. `retire_agent` passes
    /// `None` and so never trips it; `drover down` is the next caller through
    /// this seam.
    ///
    /// `requeue_task` keeps its own transaction wrapper — every existing caller
    /// is unchanged, and `two_supervisor_lease_expiry_reclaims_exactly_once`
    /// depends on that.
    ///
    /// ⚠ With a `--to` that CHANGES HANDS this is one of the four writers that
    /// owe a pinned assignee a message — see the register on
    /// [`Store::notify_pinned_ready`]. It hands the promised ready-message to the
    /// new assignee, so the old one is told via `Store::notify_pinned_reassigned`
    /// or it waits forever. The `--to`-less form takes the task from nobody and
    /// owes nothing.
    fn requeue_task_in_tx(
        &self,
        tx: &ImmediateTx<'_>,
        task_id: &str,
        new_assignee: Option<&str>,
    ) -> Result<()> {
        if let Some(agent) = new_assignee {
            self.require_active_agent(agent)?;
        }
        let now = now_ms();
        let task = self.require_task(task_id)?;
        if task.status == TASK_DONE || task.status == TASK_CANCELLED {
            bail!("task {task_id} is already {} — cannot requeue", task.status);
        }
        let assignee = new_assignee
            .map(str::to_string)
            .or(task.assigned_to.clone());
        // An explicit `--to` IS a pin — `roles/orchestrator.md`'s Rules section
        // tells the orchestrator to requeue a stale agent's work with
        // `drover task requeue <task-id> --to <agent>`. (This comment used to cite
        // that rule by line number; the line had already moved by two.) So the
        // routed marker must not survive it — otherwise a requeued routed task can sit
        // assigned AND blocked, wedged out of `dispatchable_tasks` (which needs
        // `assigned_to IS NULL`) with reclaim firing only for a STALE assignee.
        // The `--to`-less form is the supervisor's lease-expiry path and stays
        // exactly as it was. Two literals rather than one composed string, to
        // mirror the routed/pinned split in `store.rs:Store::fail_task`.
        let sql = if new_assignee.is_some() {
            "UPDATE tasks SET assigned_to = ?1, status = ?2, lease_expires_at = NULL,
                    result_summary = NULL, target_role = NULL, updated_at = ?3
             WHERE id = ?4 AND status = ?5 AND updated_at = ?6"
        } else {
            "UPDATE tasks SET assigned_to = ?1, status = ?2, lease_expires_at = NULL,
                    result_summary = NULL, updated_at = ?3
             WHERE id = ?4 AND status = ?5 AND updated_at = ?6"
        };
        let updated = tx.execute(
            sql,
            params![
                assignee,
                TASK_QUEUED,
                now,
                task_id,
                task.status,
                task.updated_at
            ],
        )?;
        ensure_updated(updated, task_id)?;
        if let (Some(to), true) = (assignee.as_deref(), new_assignee.is_some()) {
            self.conn.execute(
                "INSERT INTO messages (from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to)
                 VALUES ('herder', ?1, ?2, ?3, NULL, ?4, ?5, NULL)",
                params![to, task.title, now, KIND_TASK_ASSIGNED, task_id],
            )?;
            // …and the SYMMETRIC half. The line above hands the task — and with it
            // the `notify_pinned_ready` message its old assignee was promised — to
            // somebody else, so the old assignee has to be told or it waits on
            // `receive --wait` for a message that now belongs to another agent.
            // Bound to the same `now`, from the PRE-update record (`task`), which
            // is the only place the previous assignee and the pre-`--to`
            // `target_role` still exist.
            self.notify_pinned_reassigned(&task, to, now)?;
        }
        self.conn.execute(
            "INSERT INTO events (ts, kind, agent, task_id, detail) VALUES (?1, 'task_requeue', ?2, ?3, ?4)",
            params![now, assignee, task_id, task.title],
        )?;
        Ok(())
    }

    /// Return a task to the dispatch pool: clear its assignee and drop it back
    /// to `queued` (lease cleared) so the next dispatch tick re-picks a live
    /// worker (DISP-F07 / decision 8). Bumps the dedicated `dispatch_attempts`
    /// reclaim counter (poison protection — independent of the review
    /// `attempts` counter) and narrates a `dispatch_reclaim` event. Callers
    /// decide routed-vs-pinned; this only performs the pool-return.
    ///
    /// The pooled invariant is `status='queued' AND assigned_to IS NULL`, so a
    /// lease-expired `claimed` task must be reset to `queued` here (not merely
    /// unassigned) or it would strand un-dispatchable.
    ///
    /// Read the task UNDER the write lock (mirrors `store.rs:Store::requeue_task`):
    /// `BEGIN IMMEDIATE` serializes this against a concurrent
    /// `task done`/`task pass`, so a reclaim can never stomp a task that just
    /// moved on. The herder's lease-expiry caller reads via the *unlocked*
    /// `expired_leases()` SELECT — without this guard, a routed task whose
    /// lease just expired could race a worker's `finish_task` (claimed ->
    /// review): the reclaim would blindly wipe the just-submitted
    /// `result_summary` back to queued+unassigned and spuriously bump the
    /// poison-park counter on a task review-rework must never touch (spec
    /// DISP-F07). The guarded UPDATE below only matches a task still in
    /// `claimed` or `queued` — the two valid pool-return preconditions — and
    /// safely no-ops via `ensure_updated` otherwise.
    ///
    /// The pool-return is a **compare-and-swap on `expected_owner`** — the
    /// assignee the CALLER observed (F1). The `updated_at = ?6` guard alone is
    /// tautological here (it is re-read fresh inside this very write-locked tx),
    /// so it cannot stop a *second* concurrent supervisor that acted on the same
    /// pre-reclaim snapshot. `AND assigned_to = ?owner` is the load-bearing
    /// clause: once the first reclaim has re-pooled the task (`assigned_to
    /// NULL`) or a re-dispatch has handed it to another agent, the loser matches
    /// 0 rows → `ensure_updated` no-ops BEFORE the `dispatch_attempts` bump and
    /// the `dispatch_reclaim` event. One expiry is thus exactly one logical
    /// reclaim (DISP-F07/N04, decision 8), and a re-dispatched task is never
    /// yanked back from its new owner.
    pub fn return_to_pool(&self, task_id: &str, expected_owner: &str) -> Result<()> {
        // ONE `now` for the row and the event that narrates it, exactly as this
        // fn read before the inner-fn split: two `now_ms()` calls would let the
        // `dispatch_reclaim` be stamped after the move it describes.
        let now = now_ms();
        let attempts_key = format!("dispatch_attempts:{task_id}");
        let tx = ImmediateTx::begin(&self.conn)?;
        self.pool_return_in_tx(&tx, task_id, expected_owner, now)?;
        let next = self.dispatch_attempts(task_id)? + 1;
        self.set_meta(&attempts_key, &next.to_string())?;
        self.conn.execute(
            "INSERT INTO events (ts, kind, agent, task_id, detail) VALUES (?1, 'dispatch_reclaim', NULL, ?2, ?3)",
            params![now, task_id, next.to_string()],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The pool-return CAS of [`Store::return_to_pool`] with the transaction
    /// hoisted out to the caller — and WITHOUT the `dispatch_attempts` bump or
    /// the `dispatch_reclaim` narration, which stay in `return_to_pool` because
    /// they belong to the *dispatch* contract, not to the row move.
    ///
    /// That split is the point rather than an accident. `retire_agent` needs the
    /// identical row move (a departing agent's routed task must land back in the
    /// pool exactly as the lease-expiry pass would leave it) but must NOT bump
    /// the poison counter: an operator who stops and restarts the herd five
    /// times would otherwise park the task forever at `max_dispatch_attempts`.
    /// A `bump: bool` parameter would hide that at both call sites.
    ///
    /// Private and `ImmediateTx`-taking for the same two reasons as
    /// [`Store::requeue_task_in_tx`]: nested `BEGIN IMMEDIATE` is a hard SQLite
    /// error, and a `pub fn` taking the private `ImmediateTx` is E0446.
    ///
    /// `now` is the caller's, not this fn's, so the row move and whatever event
    /// narrates it share one timestamp — the property `return_to_pool` had
    /// before the split, and the one `retire_agent` needs across every task it
    /// releases in a single transaction.
    fn pool_return_in_tx(
        &self,
        tx: &ImmediateTx<'_>,
        task_id: &str,
        expected_owner: &str,
        now: i64,
    ) -> Result<()> {
        let task = self.require_task(task_id)?;
        let updated = tx.execute(
            "UPDATE tasks SET assigned_to = NULL, status = ?1, lease_expires_at = NULL,
                    result_summary = NULL, updated_at = ?2
             WHERE id = ?3 AND status IN (?4, ?5) AND updated_at = ?6 AND assigned_to = ?7",
            params![
                TASK_QUEUED,
                now,
                task_id,
                TASK_CLAIMED,
                TASK_QUEUED,
                task.updated_at,
                expected_owner
            ],
        )?;
        ensure_updated(updated, task_id)
    }

    /// The dedicated dispatch-cycle counter for poison protection (DISP-F07),
    /// `0` when the task has never been reclaimed. Separate from the review
    /// `attempts` counter, which review-rework owns.
    pub fn dispatch_attempts(&self, task_id: &str) -> Result<i64> {
        Ok(self
            .get_meta(&format!("dispatch_attempts:{task_id}"))?
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0))
    }

    /// The root plus every task transitively depending on it, root-first. A
    /// visited-set bounds the walk so even a hand-corrupted cyclic `task_deps`
    /// terminates (DEP-N06); drover itself never writes a cycle.
    fn transitive_dependents_including(&self, root: &str) -> Result<Vec<String>> {
        let mut visited = std::collections::HashSet::new();
        let mut order = Vec::new();
        let mut stack = vec![root.to_string()];
        while let Some(id) = stack.pop() {
            if !visited.insert(id.clone()) {
                continue;
            }
            order.push(id.clone());
            for dep in self.task_dependents(&id)? {
                if !visited.contains(&dep) {
                    stack.push(dep);
                }
            }
        }
        Ok(order)
    }

    /// Cancel a task and every not-yet-terminal task that transitively depends on
    /// it (DEP-F08): a cancelled prerequisite can never reach `done`, so its
    /// dependents are moot. Already-`done` (and already-`cancelled`) tasks are
    /// spared. One transaction; returns the ids actually cancelled.
    ///
    /// Every PINNED assignee among them is told, in the same transaction
    /// ([`Store::notify_pinned_cancelled`]). A cancelled task can never become
    /// ready, so the "drover will message you when it is ready" promise that
    /// `main.rs:print_received` prints — and the three worker briefs act on — can
    /// never be kept for it; a silent cascade left the assignee waiting on
    /// `receive --wait` forever with `doctor --herd` reporting a healthy herd.
    ///
    /// The task row is read one per id UNDER the write lock rather than before
    /// `BEGIN IMMEDIATE`: `assigned_to` and `target_role` decide who is told, and
    /// a read taken outside the transaction could name an assignee a concurrent
    /// `requeue`/`return_to_pool` had already moved.
    pub fn cancel_task(&self, task_id: &str) -> Result<Vec<String>> {
        let task = self.require_task(task_id)?;
        if task.status == TASK_DONE {
            bail!("task {task_id} is already done — cannot cancel");
        }
        let now = now_ms();
        let tx = ImmediateTx::begin(&self.conn)?;
        let mut cancelled = Vec::new();
        for id in self.transitive_dependents_including(task_id)? {
            let doomed = self.get_task(&id)?;
            let updated = self.conn.execute(
                "UPDATE tasks SET status = ?1, updated_at = ?2, lease_expires_at = NULL
                 WHERE id = ?3 AND status != ?1 AND status != ?4",
                params![TASK_CANCELLED, now, id, TASK_DONE],
            )?;
            if updated == 1 {
                self.conn.execute(
                    "INSERT INTO events (ts, kind, agent, task_id, detail) VALUES (?1, 'task_cancel', NULL, ?2, ?3)",
                    params![now, id, if id == task_id { "cancelled" } else { "cancelled (cascade)" }],
                )?;
                if let Some(doomed) = &doomed {
                    self.notify_pinned_cancelled(doomed, task_id, now)?;
                }
                cancelled.push(id);
            }
        }
        tx.commit()?;
        Ok(cancelled)
    }

    /// Claimed tasks whose lease has expired — herder requeues these.
    pub fn expired_leases(&self) -> Result<Vec<TaskRecord>> {
        let mut stmt = self.conn.prepare(&format!(
            "{} WHERE status = ?1 AND lease_expires_at IS NOT NULL AND lease_expires_at < ?2",
            self.task_select()
        ))?;
        let tasks = stmt
            .query_map(params![TASK_CLAIMED, now_ms()], map_task_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(tasks)
    }

    /// (total, queued, claimed, review, done, cancelled)
    ///
    /// The whole table: `created_at` is `INTEGER NOT NULL`, so no row can fall
    /// below `i64::MIN` and the scoped query below degenerates to "every task".
    /// One implementation, so the status→field mapping can never drift between
    /// the global and the per-item counts.
    pub fn task_counts(&self) -> Result<TaskCounts> {
        self.tasks_created_since(i64::MIN)
    }

    /// `task_counts` restricted to tasks created at or after `since_ms` — the
    /// backlog's per-item settle test (BACK-F17). The global counts cannot
    /// serve it: they group the whole table, so an item briefed with zero
    /// tasks of its own would read as "every task is settled" the instant it
    /// starts, purely because the PREVIOUS item's tasks are all done.
    pub fn tasks_created_since(&self, since_ms: i64) -> Result<TaskCounts> {
        let mut stmt = self
            .conn
            .prepare("SELECT status, COUNT(*) FROM tasks WHERE created_at >= ?1 GROUP BY status")?;
        let rows = stmt
            .query_map([since_ms], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut counts = TaskCounts::default();
        for (status, n) in rows {
            counts.total += n;
            match status.as_str() {
                TASK_QUEUED => counts.queued = n,
                TASK_CLAIMED => counts.claimed = n,
                TASK_REVIEW => counts.review = n,
                TASK_DONE => counts.done = n,
                TASK_CANCELLED => counts.cancelled = n,
                _ => {}
            }
        }
        Ok(counts)
    }

    /// Count of TRUE-PINNED unclaimed queued tasks — a queued task with an
    /// assignee but **no** `target_role` (`assigned_to IS NOT NULL AND
    /// target_role IS NULL`): an orchestrator hand-assignment (§7's definition
    /// of *pinned*; decisions 2/8). The momentum saturate arm (DISP-F10) keys
    /// its "queue unclaimed → prod orchestrator" suppression on this: a wholly
    /// POOLED queue (this count 0) is the dispatch pass's responsibility, not
    /// the orchestrator's.
    ///
    /// The `target_role IS NULL` clause (F3) excludes drover's OWN
    /// routed-dispatched-not-yet-claimed tasks (`assigned_to` set AND
    /// `target_role` set): those are recovered by the reclaim pass, so prodding
    /// the orchestrator to hand-assign them on the very tick dispatch just
    /// assigned them contradicts the self-saturating-herd showcase. DISP-N06 is
    /// preserved exactly — legacy all-pinned rows and orchestrator hand-assigns
    /// both have `target_role` NULL, so both are still counted.
    pub fn pinned_queued_count(&self) -> Result<i64> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM tasks
             WHERE status = 'queued' AND assigned_to IS NOT NULL AND target_role IS NULL",
            [],
            |row| row.get(0),
        )?;
        Ok(n)
    }

    /// Queued tasks that are actually claimable — the readiness predicate of
    /// `ready_tasks` as a COUNT (no TaskRecord allocation on the tick path). A
    /// deliberately-held task is NOT backlog: `claim_task` refuses it and
    /// `dispatchable_tasks` excludes it, so nobody can act on it.
    pub fn ready_queued_count(&self) -> Result<i64> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM tasks
             WHERE status = ?1 AND NOT EXISTS (
                 SELECT 1 FROM task_deps d JOIN tasks p ON p.id = d.depends_on_id
                 WHERE d.task_id = tasks.id AND p.status != ?2)",
            params![TASK_QUEUED, TASK_DONE],
            |row| row.get(0),
        )?;
        Ok(n)
    }

    /// `pinned_queued_count` restricted to READY tasks — the portion of the pinned
    /// queue the orchestrator can genuinely move.
    pub fn pinned_ready_queued_count(&self) -> Result<i64> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM tasks
             WHERE status = ?1 AND assigned_to IS NOT NULL AND target_role IS NULL
               AND NOT EXISTS (
                 SELECT 1 FROM task_deps d JOIN tasks p ON p.id = d.depends_on_id
                 WHERE d.task_id = tasks.id AND p.status != ?2)",
            params![TASK_QUEUED, TASK_DONE],
            |row| row.get(0),
        )?;
        Ok(n)
    }

    /// Per-agent completed-task counts (for the dashboard leaderboard).
    pub fn completed_by_agent(&self) -> Result<Vec<(String, i64)>> {
        let mut stmt = self.conn.prepare(
            "SELECT assigned_to, COUNT(*) FROM tasks
             WHERE status = 'done' AND assigned_to IS NOT NULL
             GROUP BY assigned_to ORDER BY COUNT(*) DESC",
        )?;
        let rows = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Average message delivery latency (read_at - created_at) in ms.
    pub fn avg_delivery_ms(&self) -> Result<Option<f64>> {
        let avg: Option<f64> = self.conn.query_row(
            "SELECT AVG(read_at - created_at) FROM messages WHERE read_at IS NOT NULL",
            [],
            |row| row.get(0),
        )?;
        Ok(avg)
    }
}

#[derive(Debug, Default, Clone, Copy, Serialize)]
pub struct TaskCounts {
    pub total: i64,
    pub queued: i64,
    pub claimed: i64,
    pub review: i64,
    pub done: i64,
    pub cancelled: i64,
}

/// The fixed `tasks` column list, up to (not including) the `target_role`
/// projection and the `FROM tasks` clause — both supplied by `Store::task_select`.
const TASK_SELECT_COLS: &str = "SELECT id, title, body, created_by, assigned_to, status, priority,
        lease_expires_at, attempts, result_summary, review_note, created_at, updated_at, completed_at";

fn map_event_row(row: &rusqlite::Row) -> rusqlite::Result<EventRecord> {
    Ok(EventRecord {
        id: row.get(0)?,
        ts: row.get(1)?,
        kind: row.get(2)?,
        agent: row.get(3)?,
        task_id: row.get(4)?,
        detail: row.get(5)?,
    })
}

fn map_agent_row(row: &rusqlite::Row) -> rusqlite::Result<AgentRecord> {
    Ok(AgentRecord {
        id: row.get(0)?,
        role: row.get(1)?,
        joined_at: row.get(2)?,
        last_seen: row.get(3)?,
        status: row.get(4)?,
        archived_at: row.get(5)?,
        client_type: row.get(6)?,
        pane_id: row.get(7)?,
        branch: row.get(8)?,
        worktree: row.get(9)?,
    })
}

fn map_message_row(row: &rusqlite::Row) -> rusqlite::Result<MessageRecord> {
    Ok(MessageRecord {
        id: row.get(0)?,
        from_agent: row.get(1)?,
        to_agent: row.get(2)?,
        content: row.get(3)?,
        created_at: row.get(4)?,
        read_at: row.get(5)?,
        kind: row.get(6)?,
        task_id: row.get(7)?,
        reply_to: row.get(8)?,
        answered_at: row.get(9)?,
    })
}

fn map_task_row(row: &rusqlite::Row) -> rusqlite::Result<TaskRecord> {
    Ok(TaskRecord {
        id: row.get(0)?,
        title: row.get(1)?,
        body: row.get(2)?,
        created_by: row.get(3)?,
        assigned_to: row.get(4)?,
        status: row.get(5)?,
        priority: row.get(6)?,
        lease_expires_at: row.get(7)?,
        attempts: row.get(8)?,
        result_summary: row.get(9)?,
        review_note: row.get(10)?,
        created_at: row.get(11)?,
        updated_at: row.get(12)?,
        completed_at: row.get(13)?,
        target_role: row.get(14)?,
    })
}

fn ensure_updated(updated: usize, task_id: &str) -> Result<()> {
    if updated == 1 {
        Ok(())
    } else {
        bail!("stale task state for {task_id} — someone else changed it first; re-check with `drover task show {task_id}`")
    }
}

#[cfg(test)]
mod store_p1_tests {
    use super::*;

    fn open_tmp() -> Store {
        // uuid, not now_ms(): cargo runs tests in parallel and two tests
        // landing in the same millisecond would collide on one db file.
        let dir = std::env::temp_dir().join(format!("drover-store-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Store::open(&dir.join("herd.db")).unwrap()
    }

    #[test]
    fn agent_workspace_roundtrip() {
        let s = open_tmp();
        let (id, _, _) = s
            .register_agent_unique("worker-1", Some("worker"), None, None)
            .unwrap();
        s.set_agent_workspace(&id, "drover/worker-1", "/tmp/wt/worker-1")
            .unwrap();
        let rec = s.get_agent(&id).unwrap().unwrap();
        assert_eq!(rec.branch.as_deref(), Some("drover/worker-1"));
        assert_eq!(rec.worktree.as_deref(), Some("/tmp/wt/worker-1"));
    }

    #[test]
    fn goal_mode_defaults_to_create() {
        let s = open_tmp();
        assert_eq!(s.goal_mode().unwrap(), "create");
        s.set_goal_mode("plan").unwrap();
        assert_eq!(s.goal_mode().unwrap(), "plan");
    }
}

#[cfg(test)]
mod store_p3a_tests {
    use super::*;

    fn tmp_db() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("drover-ro-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("herd.db")
    }

    #[test]
    fn read_only_reads_a_wal_db_but_cannot_write() {
        let path = tmp_db();
        let writer = Store::open(&path).unwrap();
        writer
            .register_agent_unique("worker-1", Some("worker"), None, None)
            .unwrap();

        let ro = Store::open_read_only(&path).unwrap();
        // Reads see the writer's data…
        assert_eq!(ro.list_agents(false).unwrap().len(), 1);
        assert!(ro.data_version().is_ok());
        // …and every write path errors (query_only=ON / RO flag).
        assert!(ro.set_meta("k", "v").is_err());
        assert!(ro.log_event("send", None, None, None).is_err());
        // The writer keeps writing while the reader is open (WAL, GUI-N04).
        writer.set_meta("after", "1").unwrap();
        assert_eq!(ro.get_meta("after").unwrap().as_deref(), Some("1"));
    }

    #[test]
    fn read_only_refuses_to_create_a_missing_db() {
        let path = tmp_db(); // never opened by a writer — file does not exist
        let err = Store::open_read_only(&path).unwrap_err().to_string();
        assert!(err.contains("no herd database"), "got: {err}");
        assert!(!path.exists(), "read-only open must not create the file");
    }

    #[test]
    fn read_only_never_touches_the_telemetry_checkpoint() {
        let path = tmp_db();
        let writer = Store::open(&path).unwrap();
        writer.set_meta("telemetry.last_shipped_id", "42").unwrap();
        let ro = Store::open_read_only(&path).unwrap();
        let _ = ro.recent_events(10).unwrap();
        let _ = ro.events_after(0, 10).unwrap();
        assert_eq!(
            writer
                .get_meta("telemetry.last_shipped_id")
                .unwrap()
                .as_deref(),
            Some("42")
        );
    }
}

#[cfg(test)]
mod store_p4b2_target_role_tests {
    use super::*;
    use rusqlite::Connection;

    fn tmp_path() -> std::path::PathBuf {
        // uuid, not now_ms(): cargo runs tests in parallel and two landing in
        // the same millisecond would collide on one db file.
        let dir = std::env::temp_dir().join(format!("drover-tr-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("herd.db")
    }

    /// A herd.db as v0.10.0 wrote it: a `tasks` table with no `target_role`.
    fn legacy_v0_10_0_db() -> std::path::PathBuf {
        let path = tmp_path();
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE tasks (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                body TEXT NOT NULL,
                created_by TEXT NOT NULL,
                assigned_to TEXT,
                status TEXT NOT NULL,
                priority INTEGER NOT NULL DEFAULT 1,
                lease_expires_at INTEGER,
                attempts INTEGER NOT NULL DEFAULT 0,
                result_summary TEXT,
                review_note TEXT,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                completed_at INTEGER
             );
             INSERT INTO tasks
                (id, title, body, created_by, assigned_to, status, priority, created_at, updated_at)
                VALUES ('t-legacy', 'ship it', 'body', 'orchestrator', 'coder-1', 'queued', 1, 1, 1);",
        )
        .unwrap();
        path
    }

    #[test]
    fn open_migrates_the_target_role_column() {
        let path = tmp_path();
        let _s = Store::open(&path).unwrap();
        let cols = table_columns(&Connection::open(&path).unwrap(), "tasks").unwrap();
        assert!(
            cols.iter().any(|c| c == "target_role"),
            "Store::open must add tasks.target_role; got {cols:?}"
        );
    }

    /// DISP-N02 — the read-only GUI path (Snapshot::load → list_tasks) must open
    /// a v0.10.0 db that predates `target_role` and render every task with
    /// `target_role = None`, not fail the whole snapshot with `no such column`
    /// (the exact answered_at GUI-regression class).
    #[test]
    fn read_only_reads_tasks_from_a_db_that_predates_target_role() {
        let path = legacy_v0_10_0_db();
        let ro = Store::open_read_only(&path).unwrap();

        // The exact read the GUI Snapshot uses (snapshot.rs:59).
        let tasks = ro.list_tasks(None, None).unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].id, "t-legacy");
        assert!(
            tasks[0].target_role.is_none(),
            "a pre-migration row's honest target_role is None"
        );

        // …and the column is never invented in the operator's file.
        let cols = table_columns(&Connection::open(&path).unwrap(), "tasks").unwrap();
        assert!(
            !cols.iter().any(|c| c == "target_role"),
            "open_read_only must never migrate the operator's database"
        );
    }

    /// map_task_row reads the appended projection column, and a set value
    /// round-trips through the composed write-path select.
    #[test]
    fn map_task_row_round_trips_a_set_target_role() {
        let path = tmp_path();
        let s = Store::open(&path).unwrap(); // migrates target_role in
                                             // Insert through a second connection so this test does not depend on the
                                             // pooled-create verb (a later P4b-2 task); the column already exists.
        Connection::open(&path)
            .unwrap()
            .execute(
                "INSERT INTO tasks
                    (id, title, body, created_by, assigned_to, status, priority,
                     created_at, updated_at, target_role)
                 VALUES ('t-pooled', 'leaf', 'do work', 'orchestrator', NULL, 'queued', 1, 1, 1, 'coder')",
                [],
            )
            .unwrap();

        let task = s.get_task("t-pooled").unwrap().expect("task exists");
        assert_eq!(task.target_role.as_deref(), Some("coder"));
        assert!(
            task.assigned_to.is_none(),
            "a pooled task carries a target_role but no assignee"
        );
    }
}

#[cfg(test)]
mod store_backlog_scope_tests {
    use super::*;

    fn open_tmp_scoped() -> Store {
        let dir = std::env::temp_dir().join(format!("drover-scope-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Store::open(&dir.join("herd.db")).unwrap()
    }

    /// BACK-F17: the settle test must be scopeable to one backlog item.
    /// `task_counts` groups the WHOLE tasks table, so a freshly briefed item
    /// with zero tasks of its own would read as "every task is settled".
    #[test]
    fn tasks_created_since_scopes_the_counts_to_a_timestamp() {
        let s = open_tmp_scoped();
        s.register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        s.register_agent_unique("worker-1", Some("worker"), None, None)
            .unwrap();

        let old = s
            .create_task("orchestrator", "worker-1", "old", "b", 1)
            .unwrap();
        s.cancel_task(&old).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2));
        let cutoff = now_ms();
        std::thread::sleep(std::time::Duration::from_millis(2));
        s.create_task("orchestrator", "worker-1", "new", "b", 1)
            .unwrap();

        let global = s.task_counts().unwrap();
        assert_eq!(global.total, 2);
        assert_eq!(global.cancelled, 1);
        assert_eq!(global.queued, 1);

        let scoped = s.tasks_created_since(cutoff).unwrap();
        assert_eq!(scoped.total, 1, "only the task created after the cutoff");
        assert_eq!(scoped.queued, 1);
        assert_eq!(scoped.cancelled, 0);

        // A cutoff in the future scopes to nothing at all.
        let empty = s.tasks_created_since(now_ms() + 60_000).unwrap();
        assert_eq!(empty.total, 0);
    }
}

#[cfg(test)]
mod task_dep_tests {
    use super::*;

    /// Tmp store with the three agents the dep tests use, all active.
    fn dep_env() -> Store {
        let dir = std::env::temp_dir().join(format!("drover-dep-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let s = Store::open(&dir.join("herd.db")).unwrap();
        for (id, role) in [
            ("orchestrator", "orchestrator"),
            ("w1", "worker"),
            ("w2", "worker"),
        ] {
            s.register_agent_unique(id, Some(role), None, None).unwrap();
        }
        s
    }

    #[test]
    fn a_task_with_no_after_has_no_edges() {
        let s = dep_env();
        let t = s.create_task("orchestrator", "w1", "solo", "b", 1).unwrap();
        assert!(s.task_deps(&t).unwrap().is_empty(), "no prerequisites");
        assert!(s.task_dependents(&t).unwrap().is_empty(), "no dependents");
    }

    #[test]
    fn a_pre_dep_db_opens_and_has_the_table() {
        // Simulate a legacy db: open, confirm task_deps is queryable (migration ran).
        let s = dep_env();
        let n: i64 = s
            .conn
            .query_row("SELECT COUNT(*) FROM task_deps", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn create_with_after_records_edges_both_ways() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let bdeps = vec![a.clone()];
        let bid = s
            .create_task_with_deps("orchestrator", "w2", "b", "b", 1, &bdeps)
            .unwrap();
        assert_eq!(s.task_deps(&bid).unwrap(), vec![a.clone()]);
        assert_eq!(s.task_dependents(&a).unwrap(), vec![bid.clone()]);
    }

    #[test]
    fn create_with_unknown_after_is_refused() {
        let s = dep_env();
        let err = s
            .create_task_with_deps("orchestrator", "w1", "b", "b", 1, &["t-nope00".to_string()])
            .unwrap_err()
            .to_string();
        assert!(err.contains("t-nope00"), "must name the missing dep: {err}");
        // Nothing was created (validation precedes insert).
        assert_eq!(s.list_tasks(None, None).unwrap().len(), 0);
    }

    /// Take a queued task all the way to `done`.
    fn drive_to_done(s: &Store, worker: &str, task_id: &str) {
        s.claim_task(worker, task_id).unwrap();
        s.finish_task(worker, task_id, "done").unwrap();
        s.pass_task("orchestrator", task_id, None).unwrap();
    }

    #[test]
    fn readiness_tracks_prerequisite_completion() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let bdeps = vec![a.clone()];
        let b = s
            .create_task_with_deps("orchestrator", "w2", "b", "b", 1, &bdeps)
            .unwrap();

        assert!(s.task_ready(&a).unwrap(), "a has no prereqs");
        assert!(!s.task_ready(&b).unwrap(), "b waits on a");
        assert_eq!(
            s.ready_tasks()
                .unwrap()
                .iter()
                .map(|t| t.id.clone())
                .collect::<Vec<_>>(),
            vec![a.clone()]
        );

        drive_to_done(&s, "w1", &a);
        assert!(s.task_ready(&b).unwrap(), "a is done → b ready");
        assert_eq!(
            s.ready_tasks()
                .unwrap()
                .iter()
                .map(|t| t.id.clone())
                .collect::<Vec<_>>(),
            vec![b.clone()]
        );
    }

    #[test]
    fn claim_is_refused_until_prereqs_are_done() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let b = s
            .create_task_with_deps("orchestrator", "w2", "b", "b", 1, std::slice::from_ref(&a))
            .unwrap();

        let err = s.claim_task("w2", &b).unwrap_err().to_string();
        assert!(err.contains("blocked"), "message names the block: {err}");
        assert!(
            err.contains(&a),
            "message names the unsatisfied prereq: {err}"
        );

        drive_to_done(&s, "w1", &a);
        s.claim_task("w2", &b).unwrap(); // now allowed
    }

    fn unblocked_ids(s: &Store) -> Vec<String> {
        s.recent_events(1000)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == "task_unblocked")
            .filter_map(|e| e.task_id)
            .collect()
    }

    #[test]
    fn passing_the_last_prereq_emits_task_unblocked_once() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let b = s.create_task("orchestrator", "w2", "bb", "b", 1).unwrap();
        // c waits on BOTH a and b; d waits on a only.
        let c = s
            .create_task_with_deps("orchestrator", "w1", "c", "b", 1, &[a.clone(), b.clone()])
            .unwrap();
        let d = s
            .create_task_with_deps("orchestrator", "w2", "d", "b", 1, std::slice::from_ref(&a))
            .unwrap();

        drive_to_done(&s, "w1", &a);
        // a done: d unblocks (its only prereq); c still waits on b → no c event yet.
        assert_eq!(unblocked_ids(&s), vec![d.clone()]);

        drive_to_done(&s, "w2", &b);
        // b done: c unblocks now.
        let all = unblocked_ids(&s);
        assert_eq!(
            all.iter().filter(|id| **id == c).count(),
            1,
            "c unblocked exactly once"
        );
        assert_eq!(
            all.iter().filter(|id| **id == d).count(),
            1,
            "d unblocked exactly once"
        );
    }

    #[test]
    fn cancel_cascades_to_transitive_dependents_but_spares_done() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let b = s
            .create_task_with_deps("orchestrator", "w2", "b", "b", 1, std::slice::from_ref(&a))
            .unwrap();
        let c = s
            .create_task_with_deps("orchestrator", "w1", "c", "b", 1, std::slice::from_ref(&b))
            .unwrap();
        let d = s.create_task("orchestrator", "w2", "d", "b", 1).unwrap();
        drive_to_done(&s, "w2", &d); // an unrelated, already-done task

        let cancelled = s.cancel_task(&a).unwrap();
        use std::collections::HashSet;
        let got: HashSet<String> = cancelled.into_iter().collect();
        assert_eq!(
            got,
            HashSet::from([a.clone(), b.clone(), c.clone()]),
            "root + transitive dependents"
        );

        for id in [&a, &b, &c] {
            assert_eq!(s.get_task(id).unwrap().unwrap().status, TASK_CANCELLED);
        }
        assert_eq!(
            s.get_task(&d).unwrap().unwrap().status,
            TASK_DONE,
            "unrelated done task untouched"
        );
    }

    /// DEP-N06 (spec §11): a hand-corrupted cyclic `task_deps` edge must not
    /// hang the walk — the visited-set is the only thing bounding it. Nothing
    /// in the normal API can create a cycle (spec locked decision 6); this
    /// simulates data corruption / a future bug directly at the SQL layer.
    #[test]
    fn a_hand_inserted_cycle_does_not_hang_cancel_or_ready() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let b = s.create_task("orchestrator", "w2", "b", "b", 1).unwrap();
        // Force a 2-cycle: a depends on b AND b depends on a.
        s.conn
            .execute(
                "INSERT INTO task_deps (task_id, depends_on_id) VALUES (?1, ?2)",
                params![a, b],
            )
            .unwrap();
        s.conn
            .execute(
                "INSERT INTO task_deps (task_id, depends_on_id) VALUES (?1, ?2)",
                params![b, a],
            )
            .unwrap();

        // Both must simply return — termination is the assertion.
        let _ = s.task_ready(&a).unwrap();
        let cancelled = s.cancel_task(&a).unwrap();
        use std::collections::HashSet;
        let got: HashSet<String> = cancelled.into_iter().collect();
        assert_eq!(got, HashSet::from([a.clone(), b.clone()]));
    }

    #[test]
    fn depending_on_a_cancelled_task_is_refused() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        s.cancel_task(&a).unwrap();

        let err = s
            .create_task_with_deps("orchestrator", "w2", "b", "b", 1, std::slice::from_ref(&a))
            .unwrap_err()
            .to_string();
        assert!(err.contains("cancelled"), "names the reason: {err}");
        // Nothing was created — validation precedes insert.
        assert_eq!(
            s.list_tasks(None, None).unwrap().len(),
            1,
            "only the cancelled a exists — b must not have been created"
        );
    }

    #[test]
    fn depending_on_a_done_task_is_still_valid() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        drive_to_done(&s, "w1", &a);
        let b = s
            .create_task_with_deps("orchestrator", "w2", "b", "b", 1, std::slice::from_ref(&a))
            .unwrap();
        assert!(s.task_ready(&b).unwrap(), "prereq already done → ready");
    }

    #[test]
    fn cancelling_a_blocked_dependent_suppresses_its_unblock_event() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let b = s
            .create_task_with_deps("orchestrator", "w2", "b", "b", 1, std::slice::from_ref(&a))
            .unwrap();
        s.cancel_task(&b).unwrap();
        drive_to_done(&s, "w1", &a);
        assert!(
            !unblocked_ids(&s).contains(&b),
            "a cancelled dependent must not get a spurious task_unblocked"
        );
    }

    #[test]
    fn all_task_deps_returns_every_edge_dependent_then_prereq() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let b = s
            .create_task_with_deps("orchestrator", "w2", "b", "b", 1, std::slice::from_ref(&a))
            .unwrap();
        // (dependent, prereq)
        assert_eq!(s.all_task_deps().unwrap(), vec![(b.clone(), a.clone())]);
    }

    #[test]
    fn all_task_deps_tolerates_a_read_only_db_with_no_task_deps_table() {
        let dir = std::env::temp_dir().join(format!("drover-nodeps-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("herd.db");
        {
            let s = Store::open(&path).unwrap();
            // Simulate a pre-v0.10 db: the P4b-1 table never existed.
            s.conn.execute("DROP TABLE task_deps", []).unwrap();
        }
        let ro = Store::open_read_only(&path).unwrap();
        assert!(
            ro.all_task_deps().unwrap().is_empty(),
            "a table-less db must degrade to empty, not error"
        );
    }

    /// How many events of `kind` the store has logged.
    fn event_count(s: &Store, kind: &str) -> i64 {
        s.conn
            .query_row("SELECT COUNT(*) FROM events WHERE kind = ?1", [kind], |r| {
                r.get(0)
            })
            .unwrap()
    }

    #[test]
    fn block_adds_edge_and_flips_readiness_live() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let b = s.create_task("orchestrator", "w2", "b", "b", 1).unwrap();
        assert!(s.task_ready(&b).unwrap(), "b starts ready (no deps)");

        assert_eq!(s.add_task_dep(&b, &a).unwrap(), AddDepOutcome::Added);
        assert_eq!(s.task_deps(&b).unwrap(), vec![a.clone()]);
        assert!(!s.task_ready(&b).unwrap(), "b now waits on a");

        drive_to_done(&s, "w1", &a);
        assert!(s.task_ready(&b).unwrap(), "a done → b ready again, live");
    }

    #[test]
    fn block_is_idempotent() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let b = s.create_task("orchestrator", "w2", "b", "b", 1).unwrap();
        assert_eq!(s.add_task_dep(&b, &a).unwrap(), AddDepOutcome::Added);
        assert_eq!(
            s.add_task_dep(&b, &a).unwrap(),
            AddDepOutcome::AlreadyPresent
        );
        assert_eq!(s.task_deps(&b).unwrap(), vec![a.clone()], "still one edge");
        assert_eq!(
            event_count(&s, "task_blocked"),
            1,
            "only the real insert emits an event"
        );
    }

    #[test]
    fn block_refuses_self_missing_and_cancelled_prereq() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();

        let self_err = s.add_task_dep(&a, &a).unwrap_err().to_string();
        assert!(self_err.contains("itself"), "self-edge: {self_err}");

        let missing = s.add_task_dep(&a, "t-nope00").unwrap_err().to_string();
        assert!(missing.contains("t-nope00"), "missing prereq: {missing}");
        // BOTH sides (spec §6): pins that `require_task(task_id)` is called at all.
        let absent = s.add_task_dep("t-nope00", &a).unwrap_err().to_string();
        assert!(absent.contains("t-nope00"), "missing dependent: {absent}");

        let c = s.create_task("orchestrator", "w2", "c", "b", 1).unwrap();
        s.cancel_task(&c).unwrap();
        let refused = s.add_task_dep(&a, &c).unwrap_err().to_string();
        assert!(refused.contains("cancelled"), "names the reason: {refused}");
        assert!(s.task_deps(&a).unwrap().is_empty(), "no edge was written");
    }

    #[test]
    fn block_refuses_non_queued_task() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let b = s.create_task("orchestrator", "w2", "b", "b", 1).unwrap();
        s.claim_task("w2", &b).unwrap(); // b has no deps yet, so the claim is allowed
        let err = s.add_task_dep(&b, &a).unwrap_err().to_string();
        assert!(err.contains("already claimed"), "must name status: {err}");
        assert!(s.task_deps(&b).unwrap().is_empty(), "no edge was written");
    }

    #[test]
    fn block_refuses_direct_and_transitive_cycle() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let b = s.create_task("orchestrator", "w2", "b", "b", 1).unwrap();
        let c = s.create_task("orchestrator", "w1", "c", "b", 1).unwrap();
        // a depends on b, b depends on c.
        s.add_task_dep(&a, &b).unwrap();
        s.add_task_dep(&b, &c).unwrap();

        // direct: b after a would close a → b → a (task_deps(a) already == [b]).
        let direct = s.add_task_dep(&b, &a).unwrap_err().to_string();
        assert!(direct.contains("cycle"), "names the cycle: {direct}");
        // D4: the refusal NAMES the offending path, not just the two endpoints.
        assert!(
            direct.contains(&format!("{b} → {a} → {b}")),
            "must name the closed loop: {direct}"
        );
        // transitive: c after a closes a → b → c → a.
        let trans = s.add_task_dep(&c, &a).unwrap_err().to_string();
        assert!(trans.contains("cycle"), "names the cycle: {trans}");
        assert!(
            trans.contains(&format!("{c} → {a} → {b} → {c}")),
            "must name the whole transitive chain, not just the endpoints: {trans}"
        );
        assert!(s.task_deps(&c).unwrap().is_empty(), "no edge was written");
    }

    #[test]
    fn unblock_removes_edge_and_flips_readiness_live() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let b = s.create_task("orchestrator", "w2", "b", "b", 1).unwrap();
        s.add_task_dep(&b, &a).unwrap();
        assert!(!s.task_ready(&b).unwrap(), "b blocked on a");

        assert_eq!(
            s.remove_task_dep(&b, &a).unwrap(),
            RemoveDepOutcome::Removed
        );
        assert!(s.task_deps(&b).unwrap().is_empty(), "edge gone");
        assert!(s.task_ready(&b).unwrap(), "b ready again, live");
        assert_eq!(event_count(&s, "task_dep_removed"), 1);
    }

    #[test]
    fn unblock_absent_edge_is_noop() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let b = s.create_task("orchestrator", "w2", "b", "b", 1).unwrap();
        assert_eq!(
            s.remove_task_dep(&b, &a).unwrap(),
            RemoveDepOutcome::NotPresent
        );
        assert_eq!(
            event_count(&s, "task_dep_removed"),
            0,
            "no event for a no-op"
        );
    }

    #[test]
    fn unblock_refuses_non_queued_task() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let b = s.create_task("orchestrator", "w2", "b", "b", 1).unwrap();
        s.add_task_dep(&b, &a).unwrap();
        // `claim_task` enforces the DEP-F04 dependency gate (store.rs:1717-1726):
        // `b` cannot be claimed while `a` is unsatisfied. Drive `a` to done first —
        // the (b→a) edge stays in `task_deps`, now satisfied, which is exactly the
        // state D2 must still refuse to edit.
        drive_to_done(&s, "w1", &a);
        s.claim_task("w2", &b).unwrap();
        assert_eq!(
            s.task_deps(&b).unwrap(),
            vec![a.clone()],
            "edge still there"
        );

        let err = s.remove_task_dep(&b, &a).unwrap_err().to_string();
        assert!(err.contains("already claimed"), "must name status: {err}");
        assert_eq!(
            s.task_deps(&b).unwrap(),
            vec![a.clone()],
            "refusal left the edge"
        );
    }

    /// D5's ALLOW half: every non-`cancelled` prereq is legal. A `done` prereq is a
    /// satisfied-from-birth edge (the task stays ready); `claimed`/`review` are
    /// normal pending prereqs. Pins the guard as `== TASK_CANCELLED`, not
    /// `!= TASK_QUEUED` — a one-token over-tightening the rest of the suite misses.
    #[test]
    fn block_accepts_done_claimed_and_review_prereqs() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let d = s.create_task("orchestrator", "w1", "d", "b", 1).unwrap();
        drive_to_done(&s, "w1", &d);
        assert_eq!(s.add_task_dep(&a, &d).unwrap(), AddDepOutcome::Added);
        assert!(
            s.task_ready(&a).unwrap(),
            "a done prereq is satisfied from birth (D5)"
        );

        let c = s.create_task("orchestrator", "w2", "c", "b", 1).unwrap();
        s.claim_task("w2", &c).unwrap();
        assert_eq!(s.add_task_dep(&a, &c).unwrap(), AddDepOutcome::Added);
        assert!(!s.task_ready(&a).unwrap(), "a claimed prereq is pending");

        let r = s.create_task("orchestrator", "w2", "r", "b", 1).unwrap();
        s.claim_task("w2", &r).unwrap();
        s.finish_task("w2", &r, "x").unwrap();
        assert_eq!(s.get_task(&r).unwrap().unwrap().status, TASK_REVIEW);
        assert_eq!(s.add_task_dep(&a, &r).unwrap(), AddDepOutcome::Added);
        // `unsatisfied_deps` is id-ordered, not insertion-ordered.
        let mut want = vec![c, r];
        want.sort();
        assert_eq!(s.task_blockers(&a).unwrap(), want);
    }

    /// A ROUTED task drover already dispatched is still `queued` + assigned, so D2
    /// accepts a post-hoc hold — but `dispatchable_tasks` requires `assigned_to IS
    /// NULL`, so without a pool-return the hold wedges it out of the frontier for
    /// good (the reclaim pass only fires for a STALE assignee). Blocking must
    /// re-pool it and free the live agent's WIP=1 slot immediately.
    #[test]
    fn block_returns_a_dispatched_pooled_task_to_the_pool() {
        let s = dep_env();
        let t = s
            .create_pooled_task_with_deps("orchestrator", "worker", "leaf", "b", 1, &[])
            .unwrap();
        let prereq = s
            .create_task("orchestrator", "w2", "schema", "b", 1)
            .unwrap();
        assert!(s.dispatch_ready(&t, "w1").unwrap(), "dispatch wins");
        assert_eq!(
            s.get_task(&t).unwrap().unwrap().assigned_to.as_deref(),
            Some("w1")
        );

        assert_eq!(s.add_task_dep(&t, &prereq).unwrap(), AddDepOutcome::Added);
        let task = s.get_task(&t).unwrap().unwrap();
        assert_eq!(task.assigned_to, None, "an operator hold re-pools the task");
        assert_eq!(task.status, TASK_QUEUED);
        assert_eq!(
            s.dispatch_attempts(&t).unwrap(),
            0,
            "an operator hold is not a poison cycle — attempts must not bump"
        );
        assert!(
            s.idle_agents(60_000).unwrap().iter().any(|a| a.id == "w1"),
            "the assignee's WIP=1 slot is freed on the spot"
        );
        assert!(
            s.dispatchable_tasks().unwrap().is_empty(),
            "still blocked, so not yet dispatchable"
        );

        drive_to_done(&s, "w2", &prereq);
        assert!(
            s.dispatchable_tasks().unwrap().iter().any(|x| x.id == t),
            "back in the frontier the tick after the prereq lands"
        );
    }

    /// The pool-return is narrow: a PINNED task's assignee is the operator's own
    /// routing choice, and a D5 already-`done` prereq changes nothing.
    #[test]
    fn block_leaves_a_pinned_assignee_and_a_satisfied_edge_alone() {
        let s = dep_env();
        let pinned = s
            .create_task("orchestrator", "w1", "pinned", "b", 1)
            .unwrap();
        let prereq = s
            .create_task("orchestrator", "orchestrator", "schema", "b", 1)
            .unwrap();
        assert_eq!(
            s.add_task_dep(&pinned, &prereq).unwrap(),
            AddDepOutcome::Added
        );
        assert_eq!(
            s.get_task(&pinned).unwrap().unwrap().assigned_to.as_deref(),
            Some("w1"),
            "a pinned assignee survives a hold"
        );

        let routed = s
            .create_pooled_task_with_deps("orchestrator", "worker", "leaf", "b", 1, &[])
            .unwrap();
        let satisfied = s
            .create_task("orchestrator", "w2", "landed", "b", 1)
            .unwrap();
        drive_to_done(&s, "w2", &satisfied);
        assert!(s.dispatch_ready(&routed, "w2").unwrap());
        assert_eq!(
            s.add_task_dep(&routed, &satisfied).unwrap(),
            AddDepOutcome::Added
        );
        assert_eq!(
            s.get_task(&routed).unwrap().unwrap().assigned_to.as_deref(),
            Some("w2"),
            "a satisfied-from-birth edge leaves the live dispatch intact"
        );
    }

    /// A `task block` racing a `task claim` must never produce a `claimed` task
    /// carrying an unsatisfied prereq — the state D2 declares impossible and that
    /// no operator verb can undo (`unblock` refuses a non-queued task). Two
    /// connections = two processes; barrier-synchronised. Cannot flake once the
    /// readiness check is taken under the write lock: the assertion is an
    /// invariant, so a green run is a real green.
    #[test]
    fn block_racing_a_claim_never_lands_claimed_and_blocked() {
        let dir = std::env::temp_dir().join(format!("drover-race-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("herd.db");
        let s = Store::open(&db).unwrap();
        for (id, role) in [("orchestrator", "orchestrator"), ("w1", "worker")] {
            s.register_agent_unique(id, Some(role), None, None).unwrap();
        }
        let mut ids = Vec::new();
        for i in 0..40 {
            let t = s
                .create_task("orchestrator", "w1", &format!("t{i}"), "b", 1)
                .unwrap();
            let p = s
                .create_task("orchestrator", "orchestrator", &format!("p{i}"), "b", 1)
                .unwrap();
            ids.push((t, p));
        }
        for (t, p) in &ids {
            let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
            let (b1, b2) = (barrier.clone(), barrier);
            let (db1, db2) = (db.clone(), db.clone());
            let (t1, p1) = (t.clone(), p.clone());
            let t2 = t.clone();
            let claimer = std::thread::spawn(move || {
                let s = Store::open(&db1).unwrap();
                b1.wait();
                let _ = s.claim_task("w1", &t1);
            });
            let blocker = std::thread::spawn(move || {
                let s = Store::open(&db2).unwrap();
                b2.wait();
                let _ = s.add_task_dep(&t2, &p1);
            });
            claimer.join().unwrap();
            blocker.join().unwrap();
            let task = s.get_task(t).unwrap().unwrap();
            if task.status == TASK_CLAIMED {
                assert!(
                    s.task_blockers(t).unwrap().is_empty(),
                    "task {t} is CLAIMED while blocked on {:?} — D2 says this is impossible",
                    s.task_blockers(t).unwrap()
                );
            }
        }
    }

    // --- P8 STALL A: a pinned assignee is TOLD when its task becomes ready ---

    /// How many `KIND_TASK_ASSIGNED` messages `agent` is holding for `task_id`.
    ///
    /// Counted, never compared to 1: a pinned task carries a create-time assign
    /// message from `Store::create_task_with_deps` from the moment it exists, so
    /// every assertion below is a **delta**. An `assert_eq!(.., 1)` here would be
    /// red for the right reason and tempt the reader into deleting that
    /// create-time message, which is the operator's only record of the pin.
    fn assign_msgs(s: &Store, agent: &str, task_id: &str) -> usize {
        s.all_messages(Some(agent))
            .unwrap()
            .into_iter()
            .filter(|m| {
                m.to_agent == agent
                    && m.kind == KIND_TASK_ASSIGNED
                    && m.task_id.as_deref() == Some(task_id)
            })
            .count()
    }

    /// Every message in the store carrying `task_id`, whoever it is addressed to —
    /// for the pooled case, where there is no assignee to scope the read by.
    fn msgs_about(s: &Store, task_id: &str) -> usize {
        s.all_messages(None)
            .unwrap()
            .into_iter()
            .filter(|m| m.task_id.as_deref() == Some(task_id))
            .count()
    }

    /// STALL A, the `task pass` half: passing the last prerequisite made a pinned
    /// dependent claimable and told nobody. The assignee sat on `receive --wait`
    /// forever, because the one message it ever got was the create-time assign —
    /// sent while the task was still blocked.
    #[test]
    fn passing_the_last_prereq_tells_a_pinned_dependent_its_task_is_ready() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let b = s
            .create_task_with_deps("orchestrator", "w2", "b", "b", 1, std::slice::from_ref(&a))
            .unwrap();
        let before = assign_msgs(&s, "w2", &b);
        assert_eq!(
            before, 1,
            "the create-time assign message is the baseline, not the notification"
        );

        drive_to_done(&s, "w1", &a);

        assert_eq!(
            assign_msgs(&s, "w2", &b),
            before + 1,
            "w2 must be told exactly once that {b} became ready"
        );
        let last = s
            .all_messages(Some("w2"))
            .unwrap()
            .into_iter()
            .rfind(|m| m.to_agent == "w2" && m.task_id.as_deref() == Some(b.as_str()))
            .expect("a message about b");
        assert_eq!(
            last.kind, KIND_TASK_ASSIGNED,
            "reuses the kind `print_received` and `tui:draw_feed` already render"
        );
        assert!(
            last.read_at.is_none(),
            "it must land unread, or `receive` misses it"
        );
        // The discriminator, on `fail_task`'s `REWORK {id}: {reason}` precedent.
        // Byte-identical to the create-time assign (the bare title), an assignee
        // holding both unread saw ONE task rendered twice, each with its own
        // `→ Claim it`, and could not tell "you have a new task" from "your task
        // is now ready".
        assert_eq!(
            last.content,
            format!("READY {b}: b"),
            "the ready notice must not be byte-identical to the create-time assign"
        );
        let create_time = s
            .all_messages(Some("w2"))
            .unwrap()
            .into_iter()
            .find(|m| m.to_agent == "w2" && m.task_id.as_deref() == Some(b.as_str()))
            .expect("the create-time assign");
        assert_ne!(create_time.content, last.content);
    }

    /// STALL A, the `task unblock` half: `Store::remove_task_dep` is the GUI's
    /// unblock button and `drover task unblock`, and it can make a task ready
    /// without any `pass_task` ever running.
    #[test]
    fn removing_the_last_prereq_tells_a_pinned_assignee_its_task_is_ready() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let b = s.create_task("orchestrator", "w2", "b", "b", 1).unwrap();
        s.add_task_dep(&b, &a).unwrap();
        let before = assign_msgs(&s, "w2", &b);

        assert_eq!(
            s.remove_task_dep(&b, &a).unwrap(),
            RemoveDepOutcome::Removed
        );

        assert_eq!(
            assign_msgs(&s, "w2", &b),
            before + 1,
            "w2 must be told {b} is claimable again"
        );
        let last = s
            .all_messages(Some("w2"))
            .unwrap()
            .into_iter()
            .rfind(|m| m.to_agent == "w2" && m.task_id.as_deref() == Some(b.as_str()))
            .expect("a message about b");
        assert_eq!(
            last.content,
            format!("READY {b}: b"),
            "both ready paths carry the same discriminator, or the render differs by path"
        );
    }

    /// The phantom guard. Removing an ALREADY-SATISFIED prereq from an
    /// ALREADY-READY task is legal (`depending_on_a_done_task_is_still_valid`) and
    /// changes nothing about the task — so a post-DELETE readiness read alone would
    /// push a "claim it" at a worker that was never blocked, on the exact path the
    /// GUI's unblock button shells.
    #[test]
    fn removing_a_satisfied_prereq_from_a_ready_task_says_nothing() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        drive_to_done(&s, "w1", &a);
        let b = s
            .create_task_with_deps("orchestrator", "w2", "b", "b", 1, std::slice::from_ref(&a))
            .unwrap();
        assert!(s.task_ready(&b).unwrap(), "born ready — the prereq is done");
        let before = assign_msgs(&s, "w2", &b);

        assert_eq!(
            s.remove_task_dep(&b, &a).unwrap(),
            RemoveDepOutcome::Removed
        );

        assert_eq!(
            assign_msgs(&s, "w2", &b),
            before,
            "nothing became ready, so nothing is announced"
        );
    }

    /// CONTROL — passes on master and is meant to. A ROUTED dependent has
    /// `assigned_to = None` throughout, so the `assigned_to.is_some()` half of the
    /// pinned predicate already suppresses this and the test CANNOT bite. It is a
    /// regression fence against a future author reaching for `target_role`'s
    /// assignee: `Store::dispatch_ready` already messages the winner, and a second
    /// message would double-notify the default path.
    #[test]
    fn a_routed_dependent_is_never_notified_on_either_path() {
        let s = dep_env();
        // pass path
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let routed = s
            .create_pooled_task_with_deps(
                "orchestrator",
                "coder",
                "r",
                "b",
                1,
                std::slice::from_ref(&a),
            )
            .unwrap();
        assert_eq!(msgs_about(&s, &routed), 0, "pooled create sends no message");
        drive_to_done(&s, "w1", &a);
        assert_eq!(
            msgs_about(&s, &routed),
            0,
            "the dispatch pass owns pooled notification, not pass_task"
        );

        // unblock path
        let a2 = s.create_task("orchestrator", "w1", "a2", "b", 1).unwrap();
        let routed2 = s
            .create_pooled_task_with_deps(
                "orchestrator",
                "coder",
                "r2",
                "b",
                1,
                std::slice::from_ref(&a2),
            )
            .unwrap();
        s.remove_task_dep(&routed2, &a2).unwrap();
        assert_eq!(msgs_about(&s, &routed2), 0, "same on the unblock path");
    }

    /// The readiness guard is not decoration: a dependent whose OTHER prerequisite
    /// is still outstanding is not claimable, and telling its assignee otherwise
    /// reproduces STALL A's aggravation (a message whose `→ Claim it` is guaranteed
    /// to error) from the opposite direction.
    #[test]
    fn a_dependent_still_blocked_on_another_prereq_is_not_notified() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let other = s
            .create_task("orchestrator", "w1", "other", "b", 1)
            .unwrap();
        let c = s
            .create_task_with_deps(
                "orchestrator",
                "w2",
                "c",
                "b",
                1,
                &[a.clone(), other.clone()],
            )
            .unwrap();
        let before = assign_msgs(&s, "w2", &c);

        drive_to_done(&s, "w1", &a);

        assert_eq!(
            assign_msgs(&s, "w2", &c),
            before,
            "{c} still waits on {other} — it is not claimable and must not be announced"
        );
    }

    /// The regression that must not ship. `Store::send_message` calls
    /// `require_active_agent(to)`, and inside `pass_task`'s open `ImmediateTx` that
    /// `?` would escape and `ImmediateTx::drop` would roll the whole pass back — so
    /// `drover task pass` would hard-fail whenever a newly-ready dependent's pinned
    /// assignee happens to be archived (three commands away). P4f recorded this for
    /// the sibling verb above `tests/cli.rs:task_block_notes_an_existing_assignee_once`
    /// and the lesson did not transfer itself.
    ///
    /// A message to an archived assignee is the CORRECT outcome: `herd.rs:up`
    /// re-registers the same id and `main.rs:cmd_leave` already promises unread
    /// messages are preserved.
    #[test]
    fn passing_a_prereq_survives_an_archived_pinned_assignee_and_queues_the_notice() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let b = s
            .create_task_with_deps("orchestrator", "w2", "b", "b", 1, std::slice::from_ref(&a))
            .unwrap();
        let before = assign_msgs(&s, "w2", &b);
        // The restart-shaped archive (`Herder::respawn` / `herd::up`), which leaves
        // the pin intact — `retire_agent` would requeue and confuse the assertion.
        s.unregister_agent("w2").unwrap();

        s.claim_task("w1", &a).unwrap();
        s.finish_task("w1", &a, "done").unwrap();
        s.pass_task("orchestrator", &a, None)
            .expect("task pass must not fail because the dependent's assignee left");

        assert_eq!(
            s.get_task(&a).unwrap().unwrap().status,
            TASK_DONE,
            "the pass committed — nothing rolled back"
        );
        assert_eq!(
            assign_msgs(&s, "w2", &b),
            before + 1,
            "the notice waits for w2's rejoin"
        );
    }

    /// Every `KIND_SYSTEM` notice `agent` holds about `task_id` — the one-way
    /// channel both promise-breaking writers use (`notify_pinned_cancelled`,
    /// `notify_pinned_reassigned`), and deliberately NOT the assignment kind:
    /// nothing is being assigned, and `KIND_TASK_ASSIGNED` would put a task block
    /// carrying `Status: cancelled` in front of a worker as though it were work.
    fn system_notices(s: &Store, agent: &str, task_id: &str) -> Vec<MessageRecord> {
        s.all_messages(Some(agent))
            .unwrap()
            .into_iter()
            .filter(|m| {
                m.to_agent == agent
                    && m.kind == KIND_SYSTEM
                    && m.task_id.as_deref() == Some(task_id)
            })
            .collect()
    }

    /// STALL A, manufactured by STALL A's own fix. `print_received` promises a
    /// pinned assignee *"drover will message you when it is ready"* and the three
    /// worker briefs send it back to `receive --wait` on that promise — but a
    /// cascade cancel makes the promised message impossible (the task is terminal,
    /// so no `pass_task`/`remove_task_dep` will ever reach `notify_pinned_ready`)
    /// and told NOBODY. Live-reproduced: the assignee waits forever while
    /// `doctor --herd` prints seven OKs.
    #[test]
    fn cancelling_a_prereq_tells_the_pinned_dependents_assignee() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let b = s
            .create_task_with_deps("orchestrator", "w2", "b", "b", 1, std::slice::from_ref(&a))
            .unwrap();
        assert!(system_notices(&s, "w2", &b).is_empty(), "nothing yet");

        let cancelled = s.cancel_task(&a).unwrap();
        assert!(cancelled.contains(&b), "the cascade reaches {b}");

        let notices = system_notices(&s, "w2", &b);
        assert_eq!(notices.len(), 1, "exactly one notice: {notices:?}");
        assert_eq!(notices[0].from_agent, crate::herd::SUPERVISOR_ID);
        assert!(
            notices[0].read_at.is_none(),
            "unread is what ends the `receive --wait` the brief mandates"
        );
        assert!(
            notices[0].content.contains(&a),
            "it names the CAUSE, or the assignee cannot tell which prerequisite died: {}",
            notices[0].content
        );
        assert!(
            notices[0].content.contains("CANCELLED"),
            "and says plainly that the task is gone: {}",
            notices[0].content
        );
        // The root's own assignee is told too, and by the same rule: it is holding
        // an assignment for a task that can never be claimed now.
        assert_eq!(
            system_notices(&s, "w1", &a).len(),
            1,
            "the directly-cancelled task's assignee is stranded the same way"
        );
    }

    /// CONTROL, mirroring `a_routed_dependent_is_never_notified_on_either_path`: a
    /// ROUTED dependent has no assignee to tell (`assigned_to IS NULL`), and one
    /// drover has dispatched is drover's to re-dispatch. Same pinned predicate as
    /// `notify_pinned_ready`, so the two cannot drift apart.
    #[test]
    fn cancelling_a_prereq_says_nothing_about_a_routed_dependent() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let routed = s
            .create_pooled_task_with_deps(
                "orchestrator",
                "coder",
                "r",
                "b",
                1,
                std::slice::from_ref(&a),
            )
            .unwrap();

        s.cancel_task(&a).unwrap();

        assert_eq!(
            msgs_about(&s, &routed),
            0,
            "a pooled task has nobody waiting on it"
        );
    }

    /// The `send_message` trap, on the verb this fix touches. `require_active_agent`
    /// inside `cancel_task`'s open `ImmediateTx` would `?` out and `ImmediateTx::drop`
    /// would roll the whole cancel back, so `drover task cancel` would hard-fail
    /// whenever a doomed dependent's assignee happens to be archived. The branch
    /// has now written this trap into three verbs; the notice must simply queue.
    #[test]
    fn cancelling_survives_an_archived_pinned_assignee_and_queues_the_notice() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let b = s
            .create_task_with_deps("orchestrator", "w2", "b", "b", 1, std::slice::from_ref(&a))
            .unwrap();
        s.unregister_agent("w2").unwrap();

        let cancelled = s
            .cancel_task(&a)
            .expect("cancel must not fail because a dependent's assignee left");

        assert!(cancelled.contains(&b));
        assert_eq!(
            s.get_task(&b).unwrap().unwrap().status,
            TASK_CANCELLED,
            "the cancel committed — nothing rolled back"
        );
        assert_eq!(
            system_notices(&s, "w2", &b).len(),
            1,
            "the notice waits for w2's rejoin"
        );
    }

    /// STALL A, the THIRD writer. `print_received` promises a pinned assignee
    /// *"drover will message you when it is ready"*; `notify_pinned_ready` keeps
    /// that promise for whoever is pinned **at READY time**. So an operator running
    /// `drover task requeue <id> --to <other>` hands the task — and the promised
    /// message with it — to somebody else, and the agent that read the promise is
    /// told nothing at all. Live-reproduced at HEAD: w1's `receive` says "No new
    /// messages", w2 gets the READY message, and `doctor --herd` prints seven OKs.
    #[test]
    fn requeueing_a_pinned_task_to_somebody_else_tells_the_agent_it_left() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let b = s
            .create_task_with_deps("orchestrator", "w1", "b", "b", 1, std::slice::from_ref(&a))
            .unwrap();
        assert!(system_notices(&s, "w1", &b).is_empty(), "nothing yet");

        s.requeue_task(&b, Some("w2")).unwrap();

        let notices = system_notices(&s, "w1", &b);
        assert_eq!(notices.len(), 1, "exactly one notice: {notices:?}");
        assert_eq!(notices[0].from_agent, crate::herd::SUPERVISOR_ID);
        assert!(
            notices[0].read_at.is_none(),
            "unread is what ends the `receive --wait` the brief mandates"
        );
        assert!(
            notices[0].content.contains("w2"),
            "it names who holds it now, or w1 cannot tell whether to chase it: {}",
            notices[0].content
        );
        assert!(
            system_notices(&s, "w2", &b).is_empty(),
            "the NEW assignee lost nothing — it is told it was assigned, not stranded"
        );
    }

    /// CONTROL, both no-op shapes of the same verb.
    ///
    /// `requeue_task(id, None)` is the supervisor's lease-expiry path: it PRESERVES
    /// the assignee (`requeue_without_to_leaves_target_role_intact`), so nothing was
    /// taken from anybody and a notice there would be a lie told on every expiry.
    /// `--to` naming the agent that already holds it is the same non-event.
    #[test]
    fn a_requeue_that_takes_the_task_from_nobody_says_nothing() {
        let s = dep_env();
        let held = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        s.claim_task("w1", &held).unwrap();

        s.requeue_task(&held, None).unwrap();
        assert!(
            system_notices(&s, "w1", &held).is_empty(),
            "the lease-expiry requeue leaves w1 holding it"
        );

        s.requeue_task(&held, Some("w1")).unwrap();
        assert!(
            system_notices(&s, "w1", &held).is_empty(),
            "re-pinning it to the agent that already has it takes nothing from it"
        );
    }

    /// CONTROL, the same pinned predicate its two siblings use
    /// (`target_role IS NULL AND assigned_to IS NOT NULL`, §7's *pinned*). A ROUTED
    /// task's assignee is drover's dispatch choice, not an operator's promise: it
    /// was never told "drover will message you when it is ready" (`print_received`
    /// withholds that line for a task carrying a `target_role`), so it is owed
    /// nothing when the operator pins the task elsewhere.
    #[test]
    fn requeueing_a_routed_task_says_nothing_to_the_agent_drover_had_dispatched_it_to() {
        let s = dep_env();
        let routed = s
            .create_pooled_task_with_deps("orchestrator", "worker", "r", "b", 1, &[])
            .unwrap();
        assert!(s.dispatch_ready(&routed, "w1").unwrap(), "assigned to w1");

        s.requeue_task(&routed, Some("w2")).unwrap();

        assert!(
            system_notices(&s, "w1", &routed).is_empty(),
            "a routed task's previous holder is a dispatch detail"
        );
    }

    /// The `send_message` trap, on the third verb to hit it. `require_active_agent`
    /// inside the open `ImmediateTx` would `?` out and `ImmediateTx::drop` would
    /// roll the whole requeue back — so `drover task requeue --to` would hard-fail
    /// exactly when it is most useful: recovering a task from an agent that LEFT.
    /// (The `--to` target is still guarded; that refusal is deliberate and is what
    /// `requeue_in_tx_refuses_an_archived_assignee_like_the_public_wrapper` pins.)
    #[test]
    fn requeueing_away_from_an_archived_assignee_still_commits_and_queues_the_notice() {
        let s = dep_env();
        let t = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        s.unregister_agent("w1").unwrap();

        s.requeue_task(&t, Some("w2"))
            .expect("requeue must not fail because the agent it recovers from left");

        assert_eq!(
            s.get_task(&t).unwrap().unwrap().assigned_to.as_deref(),
            Some("w2"),
            "the requeue committed — nothing rolled back"
        );
        assert_eq!(
            system_notices(&s, "w1", &t).len(),
            1,
            "the notice waits for w1's rejoin"
        );
    }
}

#[cfg(test)]
mod store_p4a_tests {
    use super::*;
    use crate::herd::SUPERVISOR_ID;

    fn open_tmp() -> Store {
        // uuid, not now_ms(): cargo runs tests in parallel and two tests
        // landing in the same millisecond would collide on one db file.
        let dir = std::env::temp_dir().join(format!("drover-store-p4a-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Store::open(&dir.join("herd.db")).unwrap()
    }

    #[test]
    fn questions_for_supervisor_is_unanswered_kind_scoped_and_addressed_to_drover() {
        let s = open_tmp();
        s.register_agent_unique(SUPERVISOR_ID, Some("drover"), None, None)
            .unwrap();
        s.register_agent_unique("coder-1", Some("coder"), None, None)
            .unwrap();

        // The one thing the inbox must show.
        let open_q = s
            .send_message(
                "coder-1",
                SUPERVISOR_ID,
                "flag or block?",
                KIND_QUESTION,
                None,
                None,
            )
            .unwrap();
        // Already answered → excluded.
        let answered = s
            .send_message(
                "coder-1",
                SUPERVISOR_ID,
                "old question",
                KIND_QUESTION,
                None,
                None,
            )
            .unwrap();
        assert!(s
            .answer_question(&s.get_message(answered).unwrap().unwrap(), "old answer")
            .unwrap());
        // Merely DELIVERED, not answered → still in the inbox. `drover` is a
        // registered agent, so `drover receive drover` marks its mail read;
        // that must not close a question nobody answered.
        s.mark_read(&[open_q]).unwrap();
        // A plain note to the supervisor → excluded.
        s.send_message(
            "coder-1",
            SUPERVISOR_ID,
            "just a note",
            KIND_NOTE,
            None,
            None,
        )
        .unwrap();
        // An @all broadcast lands on `drover` as a note → excluded (BACK-F13:
        // the orchestrator doctrine broadcasts at every goal completion). The
        // kind scoping is what excludes it: the supervisor's mailbox IS
        // drainable — `drover receive drover` reads it — so an unscoped inbox
        // would show one such note per completed item until somebody did.
        s.broadcast_message("coder-1", "goal complete").unwrap();
        // A question addressed to somebody else → excluded.
        s.send_message(
            SUPERVISOR_ID,
            "coder-1",
            "not for the operator",
            KIND_QUESTION,
            None,
            None,
        )
        .unwrap();

        let questions = s.questions_for_supervisor().unwrap();
        assert_eq!(questions.len(), 1, "got: {questions:?}");
        assert_eq!(questions[0].id, open_q);
        assert_eq!(questions[0].content, "flag or block?");
        assert_eq!(questions[0].from_agent, "coder-1");
        assert_eq!(questions[0].to_agent, SUPERVISOR_ID);
        // The wire value, not the constant: a rename of KIND_QUESTION that
        // changed the stored string would break every already-written row.
        assert_eq!(questions[0].kind, "question");
        assert!(
            questions[0].read_at.is_some(),
            "delivered — and still open: read_at is not the terminal state"
        );
        assert!(questions[0].answered_at.is_none());
    }

    #[test]
    fn answer_question_lets_exactly_one_writer_win() {
        let s = open_tmp();
        s.register_agent_unique(SUPERVISOR_ID, Some("drover"), None, None)
            .unwrap();
        s.register_agent_unique("coder-1", Some("coder"), None, None)
            .unwrap();
        let id = s
            .send_message(
                "coder-1",
                SUPERVISOR_ID,
                "flag or block?",
                KIND_QUESTION,
                None,
                None,
            )
            .unwrap();
        let question = s.get_message(id).unwrap().unwrap();

        assert!(s.answer_question(&question, "behind a flag").unwrap());
        // The SAME pre-read record — which is exactly what a second process
        // holds: it read the row while the question was still open.
        assert!(
            !s.answer_question(&question, "block it").unwrap(),
            "the second writer must lose"
        );

        let delivered: Vec<_> = s
            .all_messages(Some("coder-1"))
            .unwrap()
            .into_iter()
            .filter(|m| m.reply_to == Some(id))
            .collect();
        assert_eq!(delivered.len(), 1, "got: {delivered:?}");
        assert_eq!(delivered[0].content, "behind a flag");
        assert_eq!(delivered[0].kind, "system");
        assert!(s.get_message(id).unwrap().unwrap().answered_at.is_some());
    }

    /// A losing/failing answer writes NOTHING: the stamp, the delivery and the
    /// event are one transaction, so an asker that left rolls the whole thing
    /// back and the question stays answerable (BACK-F14).
    #[test]
    fn answer_question_rolls_back_entirely_when_the_asker_is_gone() {
        let s = open_tmp();
        s.register_agent_unique(SUPERVISOR_ID, Some("drover"), None, None)
            .unwrap();
        s.register_agent_unique("coder-1", Some("coder"), None, None)
            .unwrap();
        let id = s
            .send_message(
                "coder-1",
                SUPERVISOR_ID,
                "flag or block?",
                KIND_QUESTION,
                None,
                None,
            )
            .unwrap();
        let question = s.get_message(id).unwrap().unwrap();
        s.unregister_agent("coder-1").unwrap();

        assert!(s.answer_question(&question, "behind a flag").is_err());
        assert!(
            s.get_message(id).unwrap().unwrap().answered_at.is_none(),
            "a failed answer must leave the question open"
        );
        assert_eq!(s.questions_for_supervisor().unwrap().len(), 1);
    }

    /// The "asker left" wording belongs to the guard that checked it, and to
    /// nothing else. `answer_question` can also fail in the write layer
    /// (SQLITE_BUSY past the timeout, disk full, an I/O error) with the asker
    /// perfectly active; blaming the asker there sends the operator to `drover
    /// join <asker>` for an agent that is already online.
    #[test]
    fn answer_question_blames_the_asker_only_when_the_asker_is_the_reason() {
        let s = open_tmp();
        s.register_agent_unique(SUPERVISOR_ID, Some("drover"), None, None)
            .unwrap();
        s.register_agent_unique("coder-1", Some("coder"), None, None)
            .unwrap();
        let id = s
            .send_message(
                "coder-1",
                SUPERVISOR_ID,
                "flag or block?",
                KIND_QUESTION,
                None,
                None,
            )
            .unwrap();
        let question = s.get_message(id).unwrap().unwrap();

        // Stands in for any write-layer failure inside the transaction: the
        // stamp lands, then the delivery insert fails.
        s.conn
            .execute_batch(
                "CREATE TRIGGER boom BEFORE INSERT ON messages \
                 BEGIN SELECT RAISE(ABORT, 'simulated write failure'); END;",
            )
            .unwrap();
        let err = s.answer_question(&question, "behind a flag").unwrap_err();
        let chain = format!("{err:#}");
        assert!(
            !chain.contains("no longer active"),
            "a write-layer failure must not be reported as a departed asker: {chain}"
        );
        assert!(
            chain.contains("simulated write failure"),
            "the real cause must survive: {chain}"
        );
        s.conn.execute_batch("DROP TRIGGER boom;").unwrap();

        // …and when the asker really did leave, that IS what it says.
        s.unregister_agent("coder-1").unwrap();
        let err = s.answer_question(&question, "behind a flag").unwrap_err();
        let chain = format!("{err:#}");
        assert!(
            chain.contains("no longer active") && chain.contains("coder-1"),
            "a departed asker must be named as the reason: {chain}"
        );
    }

    #[test]
    fn questions_for_supervisor_orders_oldest_first() {
        let s = open_tmp();
        s.register_agent_unique(SUPERVISOR_ID, Some("drover"), None, None)
            .unwrap();
        s.register_agent_unique("coder-1", Some("coder"), None, None)
            .unwrap();
        let first = s
            .send_message("coder-1", SUPERVISOR_ID, "first", KIND_QUESTION, None, None)
            .unwrap();
        let second = s
            .send_message(
                "coder-1",
                SUPERVISOR_ID,
                "second",
                KIND_QUESTION,
                None,
                None,
            )
            .unwrap();
        let ids: Vec<i64> = s
            .questions_for_supervisor()
            .unwrap()
            .iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(ids, vec![first, second]);
    }

    #[test]
    fn get_message_returns_the_row_or_none() {
        let s = open_tmp();
        s.register_agent_unique(SUPERVISOR_ID, Some("drover"), None, None)
            .unwrap();
        s.register_agent_unique("coder-1", Some("coder"), None, None)
            .unwrap();
        let id = s
            .send_message(
                "coder-1",
                SUPERVISOR_ID,
                "flag or block?",
                KIND_QUESTION,
                None,
                None,
            )
            .unwrap();
        let note = s
            .send_message(
                "coder-1",
                SUPERVISOR_ID,
                "just a note",
                KIND_NOTE,
                None,
                None,
            )
            .unwrap();

        let got = s.get_message(id).unwrap().expect("the message exists");
        assert_eq!(got.id, id);
        assert_eq!(got.from_agent, "coder-1");
        assert_eq!(got.to_agent, SUPERVISOR_ID);
        assert_eq!(got.kind, "question");
        assert!(got.read_at.is_none());

        // get_message is NOT kind-scoped — `reply` needs to see a non-question
        // in order to refuse it by kind (BACK-F14 refusal (d)).
        assert_eq!(s.get_message(note).unwrap().unwrap().kind, "note");

        s.mark_read(&[id]).unwrap();
        assert!(s.get_message(id).unwrap().unwrap().read_at.is_some());
        assert!(s.get_message(id + 9_999).unwrap().is_none());
    }

    /// The `messages` table exactly as drover 0.8.0's `Store::open` created it
    /// — nine columns, no `answered_at`. Copied verbatim from the v0.8.0 tag
    /// and verified against a herd.db built by a real 0.8.0 binary.
    fn legacy_0_8_0_db() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("drover-legacy-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("herd.db");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE messages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                from_agent TEXT NOT NULL,
                to_agent TEXT NOT NULL,
                content TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                read_at INTEGER,
                kind TEXT NOT NULL DEFAULT 'note',
                task_id TEXT,
                reply_to INTEGER
             );
             INSERT INTO messages (from_agent, to_agent, content, created_at, kind)
                VALUES ('worker-1', 'worker-2', 'hello from 0.8.0', 1, 'note');",
        )
        .unwrap();
        path
    }

    /// A GUI pointed at a herd.db written by 0.8.0 must still open it.
    /// `open_read_only` never migrates (GUI-N01), so the read-only message
    /// projection has to tolerate a `messages` table without `answered_at`
    /// instead of failing the whole snapshot with `no such column`.
    #[test]
    fn read_only_reads_messages_from_a_db_that_predates_answered_at() {
        let path = legacy_0_8_0_db();
        let ro = Store::open_read_only(&path).unwrap();

        let messages = ro.recent_messages(200).unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].content, "hello from 0.8.0");
        // NULL is what the migration itself would have produced for a row
        // written before the column existed: "not answered".
        assert!(messages[0].answered_at.is_none());

        // …and the column is not silently invented in the operator's file.
        let cols = table_columns(&Connection::open(&path).unwrap(), "messages").unwrap();
        assert!(
            !cols.iter().any(|c| c == "answered_at"),
            "the read-only path must never migrate the operator's database"
        );
    }

    /// The forward case: once a writing drover has opened the same file, the
    /// real column is selected and a stamped `answered_at` reads back.
    #[test]
    fn the_migrated_db_still_reports_a_real_answered_at() {
        let path = legacy_0_8_0_db();
        let w = Store::open(&path).unwrap(); // migrates in place
        w.register_agent_unique(SUPERVISOR_ID, Some("drover"), None, None)
            .unwrap();
        w.register_agent_unique("coder-1", Some("coder"), None, None)
            .unwrap();
        let id = w
            .send_message("coder-1", SUPERVISOR_ID, "flag?", KIND_QUESTION, None, None)
            .unwrap();
        let q = w.get_message(id).unwrap().unwrap();
        assert!(w.answer_question(&q, "flag it").unwrap());

        let ro = Store::open_read_only(&path).unwrap();
        let answered = ro
            .recent_messages(200)
            .unwrap()
            .into_iter()
            .find(|m| m.id == id)
            .expect("the question is in the snapshot");
        assert!(
            answered.answered_at.is_some(),
            "a migrated db must report the real column, not a NULL placeholder"
        );
    }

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

    /// P4d's original exemption test, rehomed in P8 onto
    /// `Store::agent_is_awaiting_answer` when `agent_has_open_question` was
    /// retired. It stays worth its line because it reaches the latch through
    /// the PUBLIC `send_message` path rather than `insert_question` — the two
    /// stamp `created_at` in different places, and the incarnation clause the
    /// new predicate adds keys on that column.
    #[test]
    fn agent_is_awaiting_answer_tracks_unanswered_questions() {
        let s = open_tmp();
        s.register_agent_unique(SUPERVISOR_ID, Some("drover"), None, None)
            .unwrap();
        s.register_agent_unique("orch", Some("orchestrator"), None, None)
            .unwrap();
        assert!(!s.agent_is_awaiting_answer("orch").unwrap(), "none yet");

        let id = s
            .send_message(
                "orch",
                SUPERVISOR_ID,
                "flag or block?",
                KIND_QUESTION,
                None,
                None,
            )
            .unwrap();
        assert!(s.agent_is_awaiting_answer("orch").unwrap(), "open question");

        let q = s.get_message(id).unwrap().unwrap();
        assert!(s.answer_question(&q, "flag").unwrap());
        assert!(
            !s.agent_is_awaiting_answer("orch").unwrap(),
            "answered → cleared"
        );
    }

    #[test]
    fn insert_question_and_open_questions_carry_item_and_default() {
        let s = open_tmp();
        s.register_agent_unique(SUPERVISOR_ID, Some("drover"), None, None)
            .unwrap();
        s.register_agent_unique("orch", Some("orchestrator"), None, None)
            .unwrap();

        let id = s
            .insert_question(
                "orch",
                Some("auth-refresh"),
                "rotate or slide?",
                Some("rotate-on-use"),
            )
            .unwrap();

        let open = s.open_questions().unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].id, id);
        assert_eq!(open[0].from_agent, "orch");
        assert_eq!(open[0].content, "rotate or slide?");
        assert_eq!(open[0].item_id.as_deref(), Some("auth-refresh"));
        assert_eq!(open[0].default_answer.as_deref(), Some("rotate-on-use"));

        // A question with no default/item is still listed, both fields None.
        s.insert_question("orch", None, "clean or backfill?", None)
            .unwrap();
        let open = s.open_questions().unwrap();
        assert_eq!(open.len(), 2);
        assert!(open[1].item_id.is_none() && open[1].default_answer.is_none());

        // Answering removes it from the open set.
        let q = s.get_message(id).unwrap().unwrap();
        assert!(s.answer_question(&q, "rotate-on-use").unwrap());
        assert_eq!(s.open_questions().unwrap().len(), 1);
    }
}

#[cfg(test)]
mod store_disp_tests {
    use super::*;

    fn open_tmp() -> Store {
        // uuid, not now_ms(): cargo runs tests in parallel and two tests
        // landing in the same millisecond would collide on one db file.
        let dir = std::env::temp_dir().join(format!("drover-store-disp-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Store::open(&dir.join("herd.db")).unwrap()
    }

    #[test]
    fn pooled_create_is_unassigned_role_targeted_and_emits_no_assign_message() {
        let s = open_tmp();
        s.register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();

        let id = s
            .create_pooled_task_with_deps("orchestrator", "coder", "leaf", "do it", 2, &[])
            .unwrap();

        let task = s.get_task(&id).unwrap().unwrap();
        assert_eq!(task.assigned_to, None, "a pooled task has no assignee");
        assert_eq!(task.target_role.as_deref(), Some("coder"));
        assert_eq!(task.status, TASK_QUEUED);
        assert_eq!(task.priority, 2);

        // Nobody is assigned yet, so NO task_assigned message may exist.
        let assigned: i64 = s
            .conn
            .query_row(
                "SELECT COUNT(*) FROM messages WHERE kind = 'task_assigned'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            assigned, 0,
            "pooled create must not emit a task_assigned message"
        );

        // A task_create event IS emitted — the chronicle still sees the birth.
        let creates: i64 = s
            .conn
            .query_row(
                "SELECT COUNT(*) FROM events WHERE kind = 'task_create' AND task_id = ?1",
                [id.as_str()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(creates, 1);
    }

    #[test]
    fn pooled_create_validates_prereqs_like_pinned_create() {
        let s = open_tmp();
        s.register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        // A bad --after must leave the store byte-for-byte unchanged and never
        // insert a phantom task (mirrors create_task_with_deps).
        let err = s
            .create_pooled_task_with_deps(
                "orchestrator",
                "coder",
                "leaf",
                "b",
                1,
                &["t-nope00".to_string()],
            )
            .unwrap_err();
        assert!(err.to_string().contains("t-nope00"), "{err}");
        let count: i64 = s
            .conn
            .query_row("SELECT COUNT(*) FROM tasks", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 0, "a rejected prereq must insert nothing");
    }
}

#[cfg(test)]
mod store_dispatch_query_tests {
    use super::*;

    /// Tmp store with the orchestrator + two workers the dispatch queries need.
    fn dispatch_env() -> Store {
        let dir = std::env::temp_dir().join(format!("drover-dispatch-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let s = Store::open(&dir.join("herd.db")).unwrap();
        for (id, role) in [
            ("orchestrator", "orchestrator"),
            ("w1", "worker"),
            ("w2", "worker"),
        ] {
            s.register_agent_unique(id, Some(role), None, None).unwrap();
        }
        s
    }

    /// DISP-F03: dispatchable = ready AND pooled (assigned_to NULL, target_role
    /// set), priority-then-age ordered. A blocked pooled task is excluded; a
    /// pinned (assigned-at-birth) task is never touched.
    #[test]
    fn dispatchable_returns_only_ready_pooled_in_priority_order() {
        let s = dispatch_env();

        // Two ready pooled tasks — high priority created first, low priority second.
        let hi = s
            .create_pooled_task_with_deps("orchestrator", "coder", "hi", "b", 5, &[])
            .unwrap();
        let lo = s
            .create_pooled_task_with_deps("orchestrator", "coder", "lo", "b", 1, &[])
            .unwrap();
        // A pinned task (assigned to w1, no target_role) — dispatch never touches it.
        let pinned = s
            .create_task("orchestrator", "w1", "pinned", "b", 9)
            .unwrap();
        // A pooled task blocked on `hi` — pooled but NOT ready → excluded.
        let blocked = s
            .create_pooled_task_with_deps(
                "orchestrator",
                "coder",
                "blocked",
                "b",
                9,
                std::slice::from_ref(&hi),
            )
            .unwrap();

        let dispatchable = s.dispatchable_tasks().unwrap();
        let ids: Vec<String> = dispatchable.iter().map(|t| t.id.clone()).collect();

        assert_eq!(
            ids,
            vec![hi.clone(), lo.clone()],
            "only ready pooled tasks, highest priority first"
        );
        assert!(
            !ids.contains(&pinned),
            "a pinned task is never dispatchable"
        );
        assert!(!ids.contains(&blocked), "a blocked pooled task is excluded");

        // The frontier record carries its routed role and a null assignee.
        let hi_rec = dispatchable.iter().find(|t| t.id == hi).unwrap();
        assert_eq!(hi_rec.target_role.as_deref(), Some("coder"));
        assert!(
            hi_rec.assigned_to.is_none(),
            "a pooled task has no assignee"
        );
    }

    /// DISP-F04: idle iff active + fresh + owns zero queued/claimed tasks. A
    /// stale agent is out; a queued-holding agent is out; a `review`-only agent
    /// is IN (review has left the worker's hands — WIP=1, decision 7).
    #[test]
    fn idle_agents_excludes_stale_and_loaded_but_includes_reviewing() {
        let s = dispatch_env();

        // Fresh, active, owns nothing → idle.
        s.register_agent_unique("free", Some("coder"), None, None)
            .unwrap();

        // Fresh, active, but owns a queued task → busy (WIP=1).
        s.register_agent_unique("loaded", Some("coder"), None, None)
            .unwrap();
        s.create_task("orchestrator", "loaded", "queued-work", "b", 1)
            .unwrap();

        // Fresh, active, but its only task is in `review` → still idle.
        s.register_agent_unique("reviewing", Some("coder"), None, None)
            .unwrap();
        let rt = s
            .create_task("orchestrator", "reviewing", "to-review", "b", 1)
            .unwrap();
        s.claim_task("reviewing", &rt).unwrap();
        s.finish_task("reviewing", &rt, "done").unwrap();

        // Active but heartbeat far in the past → stale, excluded.
        s.register_agent_unique("stale", Some("coder"), None, None)
            .unwrap();
        s.conn
            .execute(
                "UPDATE agents SET last_seen = ?1 WHERE id = ?2",
                params![now_ms() - 500_000, "stale"],
            )
            .unwrap();

        let stale_after_ms = 120_000;
        let ids: Vec<String> = s
            .idle_agents(stale_after_ms)
            .unwrap()
            .into_iter()
            .map(|a| a.id)
            .collect();

        assert!(
            ids.contains(&"free".to_string()),
            "a fresh, unloaded agent is idle"
        );
        assert!(
            ids.contains(&"reviewing".to_string()),
            "an agent holding only a review task is idle (review not busy)"
        );
        assert!(
            !ids.contains(&"loaded".to_string()),
            "an agent holding a queued task is busy (WIP=1)"
        );
        assert!(
            !ids.contains(&"stale".to_string()),
            "a stale agent is excluded"
        );
    }
}

#[cfg(test)]
mod store_dispatch_ready_tests {
    use super::*;

    /// Tmp store with an orchestrator (pooled-task author) and two idle workers.
    fn dispatch_env() -> Store {
        let dir = std::env::temp_dir().join(format!("drover-disp-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let s = Store::open(&dir.join("herd.db")).unwrap();
        for (id, role) in [
            ("orchestrator", "orchestrator"),
            ("w1", "worker"),
            ("w2", "worker"),
        ] {
            s.register_agent_unique(id, Some(role), None, None).unwrap();
        }
        s
    }

    /// P4f made readiness NON-monotonic, so the frontier read (`dispatchable_tasks`,
    /// taken with no lock one loop earlier in `dispatch_pass`) can be stale by the
    /// time the CAS runs. The guarded UPDATE must re-assert readiness itself, or a
    /// task the operator just held gets an assignee, an assign message and a
    /// `task_dispatch` chronicle line it never earned.
    #[test]
    fn dispatch_ready_refuses_a_task_blocked_after_the_frontier_read() {
        let s = dispatch_env();
        let t = s
            .create_pooled_task_with_deps("orchestrator", "worker", "leaf", "b", 1, &[])
            .unwrap();
        let prereq = s
            .create_task("orchestrator", "w2", "schema", "b", 1)
            .unwrap();
        let frontier = s.dispatchable_tasks().unwrap();
        assert!(
            frontier.iter().any(|x| x.id == t),
            "ready ⇒ in the frontier"
        );

        // The operator holds it between the frontier read and the CAS.
        assert_eq!(s.add_task_dep(&t, &prereq).unwrap(), AddDepOutcome::Added);

        assert!(
            !s.dispatch_ready(&t, "w1").unwrap(),
            "the CAS must lose: the task is no longer ready"
        );
        let task = s.get_task(&t).unwrap().unwrap();
        assert_eq!(task.assigned_to, None, "no phantom assignment");
        assert_eq!(
            s.recent_messages(100)
                .unwrap()
                .iter()
                .filter(|m| m.kind == KIND_TASK_ASSIGNED && m.task_id.as_deref() == Some(t.as_str()))
                .count(),
            0,
            "no phantom assign message"
        );
        assert_eq!(
            s.recent_events(100)
                .unwrap()
                .iter()
                .filter(|e| e.kind == "task_dispatch" && e.task_id.as_deref() == Some(t.as_str()))
                .count(),
            0,
            "no false task_dispatch chronicle entry"
        );
    }

    /// DISP-F05: a win sets `assigned_to`, emits exactly one KIND_TASK_ASSIGNED
    /// message and exactly one `task_dispatch` event — and never an edge (DISP-N05).
    #[test]
    fn dispatch_ready_assigns_and_emits_one_message_and_event() {
        let s = dispatch_env();
        let t = s
            .create_pooled_task_with_deps("orchestrator", "worker", "leaf", "b", 1, &[])
            .unwrap();

        let won = s.dispatch_ready(&t, "w1").unwrap();
        assert!(won, "first dispatch of a pooled task must win");

        let task = s.get_task(&t).unwrap().unwrap();
        assert_eq!(
            task.assigned_to.as_deref(),
            Some("w1"),
            "assignee set to the picked agent"
        );
        assert_eq!(
            task.status, TASK_QUEUED,
            "dispatch assigns but does NOT claim"
        );

        let assigns: Vec<_> = s
            .recent_messages(100)
            .unwrap()
            .into_iter()
            .filter(|m| m.kind == KIND_TASK_ASSIGNED && m.task_id.as_deref() == Some(t.as_str()))
            .collect();
        assert_eq!(assigns.len(), 1, "exactly one assign message");
        assert_eq!(assigns[0].to_agent, "w1", "addressed to the assignee");
        assert_eq!(
            assigns[0].from_agent, "orchestrator",
            "from the pooling author"
        );
        assert_eq!(
            assigns[0].content, "leaf",
            "content mirrors create_task_with_deps (title)"
        );

        let dispatches: Vec<_> = s
            .recent_events(100)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == "task_dispatch" && e.task_id.as_deref() == Some(t.as_str()))
            .collect();
        assert_eq!(dispatches.len(), 1, "exactly one task_dispatch event");
        assert_eq!(dispatches[0].agent.as_deref(), Some("w1"));

        assert!(
            s.task_deps(&t).unwrap().is_empty(),
            "dispatch must never write task_deps (DISP-N05)"
        );
    }

    /// DISP-F05: a second call on the now-assigned task loses the task-side guard,
    /// returns false, and writes NOTHING (no phantom assignment message/event).
    #[test]
    fn second_dispatch_on_assigned_task_is_a_noop_false() {
        let s = dispatch_env();
        let t = s
            .create_pooled_task_with_deps("orchestrator", "worker", "leaf", "b", 1, &[])
            .unwrap();
        assert!(s.dispatch_ready(&t, "w1").unwrap());

        let msgs_before = s.recent_messages(100).unwrap().len();
        let events_before = s.recent_events(100).unwrap().len();

        // Even offered a different idle worker, the task is no longer pooled.
        let won = s.dispatch_ready(&t, "w2").unwrap();
        assert!(!won, "an already-assigned task returns false");

        let task = s.get_task(&t).unwrap().unwrap();
        assert_eq!(
            task.assigned_to.as_deref(),
            Some("w1"),
            "assignee unchanged"
        );
        assert_eq!(
            s.recent_messages(100).unwrap().len(),
            msgs_before,
            "no phantom message"
        );
        assert_eq!(
            s.recent_events(100).unwrap().len(),
            events_before,
            "no phantom event"
        );
    }

    /// DISP-N04 (agent side): the `NOT EXISTS` guard blocks loading an agent that
    /// already holds a queued/claimed task two-deep; a different free agent still wins.
    #[test]
    fn agent_side_guard_blocks_a_second_task_for_a_busy_agent() {
        let s = dispatch_env();
        let t1 = s
            .create_pooled_task_with_deps("orchestrator", "worker", "first", "b", 1, &[])
            .unwrap();
        let t2 = s
            .create_pooled_task_with_deps("orchestrator", "worker", "second", "b", 1, &[])
            .unwrap();

        assert!(
            s.dispatch_ready(&t1, "w1").unwrap(),
            "w1 takes the first task"
        );

        // w1 now owns t1 (status=queued) → the agent-side NOT EXISTS guard fails.
        let won = s.dispatch_ready(&t2, "w1").unwrap();
        assert!(!won, "an agent already one-deep returns false");
        assert_eq!(
            s.get_task(&t2).unwrap().unwrap().assigned_to,
            None,
            "t2 stays pooled"
        );

        let assigns_t2 = s
            .recent_messages(100)
            .unwrap()
            .into_iter()
            .filter(|m| m.kind == KIND_TASK_ASSIGNED && m.task_id.as_deref() == Some(t2.as_str()))
            .count();
        assert_eq!(assigns_t2, 0, "no phantom assign for the blocked task");

        // The guard is per-agent, not global: a free worker still wins t2.
        assert!(
            s.dispatch_ready(&t2, "w2").unwrap(),
            "an idle w2 wins the still-pooled task"
        );
    }
}

#[cfg(test)]
mod dispatch_reclaim_tests {
    use super::*;

    /// Store with the three agents the reclaim tests use, all active/fresh.
    fn reclaim_env() -> Store {
        let dir = std::env::temp_dir().join(format!("drover-reclaim-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let s = Store::open(&dir.join("herd.db")).unwrap();
        for (id, role) in [
            ("orchestrator", "orchestrator"),
            ("w1", "worker"),
            ("reviewer", "reviewer"),
        ] {
            s.register_agent_unique(id, Some(role), None, None).unwrap();
        }
        s
    }

    /// DISP-F07: `return_to_pool` nulls the assignee, bumps the dedicated
    /// `dispatch_attempts` reclaim counter, and leaves the review `attempts`
    /// counter untouched. A PINNED review-reject requeues to the same worker.
    #[test]
    fn return_to_pool_bumps_dispatch_attempts_and_leaves_review_attempts() {
        let s = reclaim_env();
        // A pinned task (no target_role): assign-at-birth to w1.
        let id = s.create_task("orchestrator", "w1", "t", "b", 1).unwrap();
        s.claim_task("w1", &id).unwrap();
        s.finish_task("w1", &id, "did it").unwrap();
        // PINNED review-reject → requeue-to-self, attempts++.
        s.fail_task("reviewer", &id, "redo").unwrap();
        let after_fail = s.get_task(&id).unwrap().unwrap();
        assert_eq!(after_fail.status, TASK_QUEUED);
        assert_eq!(
            after_fail.assigned_to.as_deref(),
            Some("w1"),
            "a pinned task bounces back to its own worker"
        );
        assert_eq!(after_fail.attempts, 1, "review-rework owns `attempts`");
        assert_eq!(
            s.dispatch_attempts(&id).unwrap(),
            0,
            "review-rework never bumps the reclaim counter"
        );

        // Now return it to the pool: unassigned + queued + reclaim counter
        // bumped. The CAS matches on the observed owner `w1` (F1).
        s.return_to_pool(&id, "w1").unwrap();
        let pooled = s.get_task(&id).unwrap().unwrap();
        assert_eq!(
            pooled.assigned_to, None,
            "return_to_pool nulls the assignee"
        );
        assert_eq!(
            pooled.status, TASK_QUEUED,
            "returned task must be dispatchable"
        );
        assert_eq!(
            pooled.attempts, 1,
            "return_to_pool leaves review `attempts` untouched"
        );
        assert_eq!(
            s.dispatch_attempts(&id).unwrap(),
            1,
            "reclaim counter bumped by one"
        );
        // The event narrates THIS row move, so it carries the row's own
        // timestamp. ⚠ A weak guard, deliberately labelled as one: splitting the
        // shared `now` into two `now_ms()` calls only diverges when a
        // millisecond boundary falls between them, so this cannot be relied on
        // to bite. It records the invariant; it does not prove it.
        let reclaim = s
            .recent_events(20)
            .unwrap()
            .into_iter()
            .find(|e| e.kind == "dispatch_reclaim" && e.task_id.as_deref() == Some(id.as_str()))
            .expect("the pool-return is narrated");
        assert_eq!(reclaim.ts, pooled.updated_at);

        // Every reclaim bumps by exactly one. Re-assign to w1 first (the CAS
        // reclaims an OWNED task — an already-pooled one no longer matches).
        assert!(s.dispatch_ready(&id, "w1").unwrap());
        s.return_to_pool(&id, "w1").unwrap();
        assert_eq!(s.dispatch_attempts(&id).unwrap(), 2);
    }

    /// DISP-F07 / decision 8: `fail_task` on a ROUTED task returns it to the
    /// pool (assigned_to NULL) instead of bouncing it back to a worker drover
    /// may have since loaded one-deep. `attempts` still increments; the
    /// `dispatch_attempts` reclaim counter is NOT touched by review-rework.
    #[test]
    fn fail_task_pools_a_routed_task() {
        let s = reclaim_env();
        let id = s
            .create_pooled_task_with_deps("orchestrator", "worker", "t", "b", 1, &[])
            .unwrap();
        // Dispatch the pooled task to w1, then run it through to review.
        assert!(s.dispatch_ready(&id, "w1").unwrap(), "guarded assign to w1");
        s.claim_task("w1", &id).unwrap();
        s.finish_task("w1", &id, "did it").unwrap();
        s.fail_task("reviewer", &id, "redo").unwrap();

        let t = s.get_task(&id).unwrap().unwrap();
        assert_eq!(
            t.assigned_to, None,
            "a routed review-reject returns to the pool"
        );
        assert_eq!(t.status, TASK_QUEUED, "and is immediately re-dispatchable");
        assert_eq!(t.target_role.as_deref(), Some("worker"), "still routed");
        assert_eq!(
            t.attempts, 1,
            "review count still increments (sole attempts+1 site)"
        );
        assert_eq!(
            s.dispatch_attempts(&id).unwrap(),
            0,
            "review-rework is independent of the reclaim counter — a reviewer-failed task is never parked"
        );
    }

    /// DISP-F07 (review finding): the herder's lease-expiry pass reads a
    /// routed task via the *unlocked* `expired_leases()` SELECT. If a slow
    /// worker's `finish_task` (claimed -> review) lands before
    /// `return_to_pool`'s `BEGIN IMMEDIATE` takes the write lock,
    /// `return_to_pool` must not blindly stomp the now-`review` task back to
    /// queued+unassigned — that would discard the just-submitted
    /// `result_summary` and spuriously bump the poison-park counter on a
    /// task review-rework must never touch. The guarded UPDATE turns this
    /// into a safe no-op (an error, not a silent corruption).
    #[test]
    fn return_to_pool_no_ops_when_task_already_moved_past_claimed() {
        let s = reclaim_env();
        let id = s
            .create_pooled_task_with_deps("orchestrator", "worker", "t", "b", 1, &[])
            .unwrap();
        assert!(s.dispatch_ready(&id, "w1").unwrap());
        s.claim_task("w1", &id).unwrap();

        // The herder's lease-expiry pass would have observed this task as
        // `claimed` via the unlocked `expired_leases()` SELECT. Before its
        // `return_to_pool` call takes the write lock, the "slow worker" wins
        // the race and finishes the task.
        s.finish_task("w1", &id, "did it").unwrap();
        let after_finish = s.get_task(&id).unwrap().unwrap();
        assert_eq!(after_finish.status, TASK_REVIEW);

        assert!(
            s.return_to_pool(&id, "w1").is_err(),
            "reclaim must no-op — the task already moved past claimed/queued"
        );

        let t = s.get_task(&id).unwrap().unwrap();
        assert_eq!(
            t.status, TASK_REVIEW,
            "review status is not stomped back to queued"
        );
        assert_eq!(
            t.result_summary.as_deref(),
            Some("did it"),
            "the just-submitted result is preserved"
        );
        assert_eq!(
            t.assigned_to.as_deref(),
            Some("w1"),
            "the assignee is preserved"
        );
        assert_eq!(
            s.dispatch_attempts(&id).unwrap(),
            0,
            "a no-op reclaim must not bump the poison-park counter"
        );
    }

    /// F1 (DISP-F07/N04, decision 8): two concurrent supervisors that both
    /// observed the SAME expired lease reclaim it exactly ONCE. Each opens its
    /// own connection to the same `herd.db` (the two-supervisor topology drover
    /// explicitly supports) and calls `return_to_pool` with the assignee it
    /// observed (`w1`). The `AND assigned_to = ?owner` compare-and-swap makes
    /// the loser a no-op: once the winner has re-pooled the task (`assigned_to
    /// NULL`), the loser matches 0 rows → the `dispatch_attempts` counter is
    /// bumped exactly once and exactly one `dispatch_reclaim` event is logged.
    /// Without the CAS the loser's tautological `updated_at` guard would admit
    /// the already-queued row and double-bump the poison counter.
    #[test]
    fn two_supervisor_lease_expiry_reclaims_exactly_once() {
        let dir =
            std::env::temp_dir().join(format!("drover-reclaim-race-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("herd.db");
        let s1 = Store::open(&path).unwrap();
        for (id, role) in [("orchestrator", "orchestrator"), ("w1", "worker")] {
            s1.register_agent_unique(id, Some(role), None, None)
                .unwrap();
        }
        let id = s1
            .create_pooled_task_with_deps("orchestrator", "worker", "t", "b", 1, &[])
            .unwrap();
        assert!(s1.dispatch_ready(&id, "w1").unwrap());
        s1.claim_task("w1", &id).unwrap(); // claimed, assignee = w1, lease started.

        // A second supervisor on its own connection to the same db.
        let s2 = Store::open(&path).unwrap();

        // Both supervisors observed the same pre-reclaim snapshot: assignee w1.
        let observed_owner = "w1";
        // The first supervisor wins the reclaim.
        s1.return_to_pool(&id, observed_owner).unwrap();
        // The second acts on the SAME stale observation; the task is now pooled
        // (assigned_to NULL), so the CAS on `w1` matches 0 rows → no-op error.
        assert!(
            s2.return_to_pool(&id, observed_owner).is_err(),
            "the losing concurrent reclaim of one expiry must no-op (CAS on the observed owner)"
        );

        assert_eq!(
            s1.dispatch_attempts(&id).unwrap(),
            1,
            "one expiry = exactly one reclaim: the poison counter is bumped once, not twice"
        );
        let reclaims = s1
            .recent_events(50)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == "dispatch_reclaim")
            .count();
        assert_eq!(
            reclaims, 1,
            "exactly one dispatch_reclaim event for one expiry"
        );
    }
}

#[cfg(test)]
mod store_dispatch_gate_tests {
    use super::*;

    fn gate_env() -> Store {
        let dir = std::env::temp_dir().join(format!("drover-gate-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let s = Store::open(&dir.join("herd.db")).unwrap();
        s.register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        s.register_agent_unique("w1", Some("worker"), None, None)
            .unwrap();
        s
    }

    fn kind_count(s: &Store, kind: &str) -> usize {
        s.recent_events(1000)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == kind)
            .count()
    }

    #[test]
    fn required_is_silent_then_approve_emits_exactly_once() {
        let s = gate_env();
        let t = s
            .create_task("orchestrator", "w1", "deploy", "b", 1)
            .unwrap();

        // `required` (the `--gate` create flag) is set with NO audit event.
        s.set_gate(&t, "required").unwrap();
        assert_eq!(s.gate_state(&t).unwrap().as_deref(), Some("required"));
        assert_eq!(kind_count(&s, "gate_approved"), 0);
        assert_eq!(kind_count(&s, "gate_held"), 0);

        // approve → state flips and exactly one gate_approved lands.
        s.set_gate(&t, "approved").unwrap();
        assert_eq!(s.gate_state(&t).unwrap().as_deref(), Some("approved"));
        assert_eq!(kind_count(&s, "gate_approved"), 1);

        // idempotent re-approve: no transition ⇒ no second event.
        s.set_gate(&t, "approved").unwrap();
        assert_eq!(s.gate_state(&t).unwrap().as_deref(), Some("approved"));
        assert_eq!(
            kind_count(&s, "gate_approved"),
            1,
            "re-approve must not re-emit"
        );
    }

    #[test]
    fn hold_sets_held_and_emits_gate_held() {
        let s = gate_env();
        let t = s
            .create_task("orchestrator", "w1", "deploy", "b", 1)
            .unwrap();
        s.set_gate(&t, "required").unwrap();
        s.set_gate(&t, "held").unwrap();
        assert_eq!(s.gate_state(&t).unwrap().as_deref(), Some("held"));
        assert_eq!(kind_count(&s, "gate_held"), 1);
    }

    #[test]
    fn pending_gates_lists_only_required_tasks() {
        let s = gate_env();
        let a = s
            .create_task("orchestrator", "w1", "gated", "b", 1)
            .unwrap();
        let b = s
            .create_task("orchestrator", "w1", "cleared", "b", 1)
            .unwrap();
        let c = s
            .create_task("orchestrator", "w1", "ungated", "b", 1)
            .unwrap();
        s.set_gate(&a, "required").unwrap();
        s.set_gate(&b, "required").unwrap();
        s.set_gate(&b, "approved").unwrap(); // no longer pending
                                             // c is never flagged.
        let pending: Vec<String> = s
            .pending_gates()
            .unwrap()
            .into_iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(pending, vec![a.clone()], "only the still-required gate");
        assert!(!pending.contains(&b), "approved gate is not pending");
        assert!(!pending.contains(&c), "ungated task is not pending");
    }

    #[test]
    fn open_gates_lists_required_and_held_with_state() {
        let s = gate_env();
        let req = s
            .create_task("orchestrator", "w1", "needs-approve", "b", 1)
            .unwrap();
        let held = s
            .create_task("orchestrator", "w1", "parked", "b", 1)
            .unwrap();
        let appr = s
            .create_task("orchestrator", "w1", "cleared", "b", 1)
            .unwrap();
        let none = s
            .create_task("orchestrator", "w1", "ungated", "b", 1)
            .unwrap();
        s.set_gate(&req, "required").unwrap();
        s.set_gate(&held, "required").unwrap();
        s.set_gate(&held, "held").unwrap();
        s.set_gate(&appr, "required").unwrap();
        s.set_gate(&appr, "approved").unwrap();
        // `none` is never flagged.

        let open = s.open_gates().unwrap();
        let pairs: Vec<(&str, &str)> = open
            .iter()
            .map(|g| (g.state.as_str(), g.task.id.as_str()))
            .collect();
        assert!(
            pairs.contains(&("required", req.as_str())),
            "required gate present"
        );
        assert!(
            pairs.contains(&("held", held.as_str())),
            "held gate present WITH its state"
        );
        assert!(
            !open.iter().any(|g| g.task.id == appr),
            "approved gate excluded"
        );
        assert!(
            !open.iter().any(|g| g.task.id == none),
            "ungated task excluded"
        );
    }

    #[test]
    fn open_gates_skips_a_gate_whose_task_is_gone() {
        // DSURF-N05 resilience: a dangling gate marker (its task row deleted out
        // from under it) is silently skipped via the per-row `get_task` (which
        // returns None) — never an error, so it cannot fail the snapshot build.
        let s = gate_env();
        let live = s
            .create_task("orchestrator", "w1", "live-gate", "b", 1)
            .unwrap();
        let gone = s
            .create_task("orchestrator", "w1", "doomed", "b", 1)
            .unwrap();
        s.set_gate(&live, "required").unwrap();
        s.set_gate(&gone, "required").unwrap();
        s.conn
            .execute("DELETE FROM tasks WHERE id = ?1", [&gone])
            .unwrap();

        let ids: Vec<String> = s
            .open_gates()
            .unwrap()
            .into_iter()
            .map(|g| g.task.id)
            .collect();
        assert_eq!(ids, vec![live], "the dangling gate is skipped, not errored");
    }

    #[test]
    fn last_event_detail_for_task_keys_on_kind_and_task() {
        let s = gate_env();
        // Same kind, two tasks → each keeps its own newest detail.
        s.log_event("dispatch_strand", None, Some("t-aaa"), Some("first-a"))
            .unwrap();
        s.log_event("dispatch_strand", None, Some("t-bbb"), Some("for-b"))
            .unwrap();
        s.log_event("dispatch_strand", None, Some("t-aaa"), Some("second-a"))
            .unwrap();
        assert_eq!(
            s.last_event_detail_for_task("dispatch_strand", "t-aaa")
                .unwrap()
                .as_deref(),
            Some("second-a"),
            "newest detail for this task wins"
        );
        assert_eq!(
            s.last_event_detail_for_task("dispatch_strand", "t-bbb")
                .unwrap()
                .as_deref(),
            Some("for-b"),
            "the other task is unaffected by t-aaa's events"
        );
        // Kind-scoped: a different kind on the same task matches nothing.
        assert_eq!(
            s.last_event_detail_for_task("gate_pending", "t-aaa")
                .unwrap(),
            None
        );
        // Unknown task → None.
        assert_eq!(
            s.last_event_detail_for_task("dispatch_strand", "t-zzz")
                .unwrap(),
            None
        );
    }
}

#[cfg(test)]
mod store_p5_requeue_tests {
    use super::*;

    /// Tmp store with the agents the requeue tests move work between.
    fn requeue_env() -> Store {
        let dir = std::env::temp_dir().join(format!("drover-p5rq-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let s = Store::open(&dir.join("herd.db")).unwrap();
        for (id, role) in [
            ("orchestrator", "orchestrator"),
            ("w1", "worker"),
            ("w2", "worker"),
        ] {
            s.register_agent_unique(id, Some(role), None, None).unwrap();
        }
        s
    }

    /// D14: `task requeue <id> --to <agent>` IS a pin, so the routed marker must
    /// not survive it. Without this, a routed task can be left simultaneously
    /// assigned and (later) blocked — the P4F-I2 wedge — through a supported
    /// operator verb, and doctor check (4) could not honestly be a FAIL.
    #[test]
    fn requeue_with_an_explicit_to_clears_target_role() {
        let s = requeue_env();
        let id = s
            .create_pooled_task_with_deps("orchestrator", "worker", "t", "b", 1, &[])
            .unwrap();
        assert!(s.dispatch_ready(&id, "w1").unwrap(), "guarded assign to w1");

        s.requeue_task(&id, Some("w2")).unwrap();

        let t = s.get_task(&id).unwrap().unwrap();
        assert_eq!(
            t.assigned_to.as_deref(),
            Some("w2"),
            "an explicit --to pins the task to that agent"
        );
        assert_eq!(
            t.target_role, None,
            "a pinned task carries no routed marker — D14"
        );
        assert_eq!(t.status, TASK_QUEUED);
    }

    /// The `--to`-less requeue is the supervisor's lease-expiry path for a
    /// PINNED task; it must be untouched, so a routed task requeued without an
    /// assignee stays routed.
    #[test]
    fn requeue_without_to_leaves_target_role_intact() {
        let s = requeue_env();
        let id = s
            .create_pooled_task_with_deps("orchestrator", "worker", "t", "b", 1, &[])
            .unwrap();
        assert!(s.dispatch_ready(&id, "w1").unwrap(), "guarded assign to w1");
        s.claim_task("w1", &id).unwrap();

        s.requeue_task(&id, None).unwrap();

        let t = s.get_task(&id).unwrap().unwrap();
        assert_eq!(
            t.target_role.as_deref(),
            Some("worker"),
            "a --to-less requeue is not a pin — the routed marker survives"
        );
        assert_eq!(
            t.assigned_to.as_deref(),
            Some("w1"),
            "and the existing assignee is preserved"
        );
        assert_eq!(t.status, TASK_QUEUED);
    }
}

#[cfg(test)]
mod store_p7_retire_tests {
    use super::*;

    /// Tmp store with an orchestrator to author tasks and two workers to depart.
    fn retire_env() -> Store {
        let dir = std::env::temp_dir().join(format!("drover-p7retire-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let s = Store::open(&dir.join("herd.db")).unwrap();
        for (id, role) in [
            ("orchestrator", "orchestrator"),
            ("w1", "worker"),
            ("w2", "worker"),
        ] {
            s.register_agent_unique(id, Some(role), None, None).unwrap();
        }
        s
    }

    /// The orphan `drover leave` used to create: archiving an agent left its
    /// `claimed` task claimed, holding a live 15-minute lease no reclaim path
    /// could act on — and after P6's open-question exemption, an agent that
    /// asked and then left held it forever. A PINNED task (no `target_role`)
    /// keeps its assignee: `up` re-registers the same agent ids, and clearing
    /// `assigned_to` on a task with no `target_role` would leave it claimable by
    /// nobody (`claim_task` requires `assigned_to == the claimer`) and
    /// dispatchable by nobody (`dispatchable_tasks` requires a `target_role`).
    #[test]
    fn retiring_an_agent_requeues_its_claimed_task() {
        let s = retire_env();
        let id = s.create_task("orchestrator", "w1", "t", "b", 1).unwrap();
        s.claim_task("w1", &id).unwrap();

        let released = s.retire_agent("w1").unwrap();

        let t = s.get_task(&id).unwrap().unwrap();
        assert_eq!(t.status, TASK_QUEUED, "a departing agent releases its task");
        assert_eq!(
            t.lease_expires_at, None,
            "and the lease dies with the agent that held it"
        );
        assert_eq!(
            t.assigned_to.as_deref(),
            Some("w1"),
            "a PINNED task keeps its assignee — the same id comes back on the next `up`"
        );
        assert_eq!(s.agent_status("w1").unwrap().as_deref(), Some("archived"));
        assert_eq!(released.len(), 1, "{released:?}");
        assert_eq!(released[0].id, id);
        assert!(!released[0].pooled, "pinned tasks are not pooled");
    }

    /// Departure matches the lease-expiry disposition: a ROUTED task (one with a
    /// `target_role`) goes back to the pool for the next dispatch tick, exactly
    /// as `Herder::reclaim_or_park` does it — but WITHOUT the poison bump, see
    /// `retiring_an_agent_never_bumps_the_poison_counter`.
    #[test]
    fn retiring_an_agent_returns_a_routed_task_to_the_pool() {
        let s = retire_env();
        let id = s
            .create_pooled_task_with_deps("orchestrator", "worker", "t", "b", 1, &[])
            .unwrap();
        assert!(s.dispatch_ready(&id, "w1").unwrap(), "guarded assign to w1");
        s.claim_task("w1", &id).unwrap();

        let released = s.retire_agent("w1").unwrap();

        let t = s.get_task(&id).unwrap().unwrap();
        assert_eq!(t.status, TASK_QUEUED);
        assert_eq!(t.lease_expires_at, None);
        assert_eq!(
            t.assigned_to, None,
            "a ROUTED task returns to the pool for a live worker"
        );
        assert_eq!(
            t.target_role.as_deref(),
            Some("worker"),
            "and stays routed, or it would never be dispatched again"
        );
        assert_eq!(released.len(), 1, "{released:?}");
        assert!(released[0].pooled);
        // Silent on the chronicle is not good enough: the lease-expiry path
        // narrates its pool-return, and the operator surface reads events. But
        // it must NOT borrow `dispatch_reclaim` to do it — that kind is WARN
        // (`snapshot::event_severity`) and carries a numeric attempts count in
        // `detail`, so reusing it would fire a warning per routed task on every
        // ordinary `drover down` and break the detail contract. See
        // `snapshot::tests::a_departure_reclaim_is_info_not_a_warning`.
        let events = s.recent_events(50).unwrap();
        let narration: Vec<_> = events
            .iter()
            .filter(|e| e.task_id.as_deref() == Some(id.as_str()))
            .collect();
        assert!(
            narration
                .iter()
                .any(|e| e.kind == "task_reclaim" && e.detail.as_deref() == Some("w1 departed")),
            "the pool-return is narrated: {narration:?}"
        );
        assert!(
            !narration.iter().any(|e| e.kind == "dispatch_reclaim"),
            "a departure is not a dispatch failure: {narration:?}"
        );
    }

    /// THE landmine (`return_to_pool` bumps `dispatch_attempts` unconditionally
    /// and a task parks forever at `max_dispatch_attempts`). An operator
    /// stopping and restarting the herd is not a poison signal, so departure
    /// must reclaim WITHOUT touching the counter — otherwise five `down`/`up`
    /// cycles park the mission's task with no way back.
    #[test]
    fn retiring_an_agent_never_bumps_the_poison_counter() {
        let s = retire_env();
        let id = s
            .create_pooled_task_with_deps("orchestrator", "worker", "t", "b", 1, &[])
            .unwrap();

        // Six departures — one more than the hardcoded `max_dispatch_attempts`
        // of 5 — each time re-dispatching and re-claiming as a fresh `up` would.
        for _ in 0..6 {
            assert!(s.dispatch_ready(&id, "w1").unwrap());
            s.claim_task("w1", &id).unwrap();
            s.retire_agent("w1").unwrap();
            s.register_agent_unique("w1", Some("worker"), None, None)
                .unwrap();
        }

        assert_eq!(
            s.dispatch_attempts(&id).unwrap(),
            0,
            "departure is not a dispatch failure — the poison counter must not move"
        );
        assert_eq!(s.get_task(&id).unwrap().unwrap().status, TASK_QUEUED);
    }

    /// Scope is `claimed` ONLY. A `queued` task pinned to the departing agent is
    /// orphaned too and it is tempting to pool it — but pooled dispatch requires
    /// `target_role IS NOT NULL` (`dispatchable_tasks`), so clearing its assignee
    /// would trade a visible orphan (the doctor advisory reports it, and `drover
    /// task requeue --to <agent>` recovers it) for an invisible one.
    #[test]
    fn retiring_an_agent_leaves_a_task_it_never_claimed_alone() {
        let s = retire_env();
        let queued = s
            .create_task("orchestrator", "w1", "unstarted", "b", 1)
            .unwrap();
        let in_review = s
            .create_task("orchestrator", "w1", "submitted", "b", 1)
            .unwrap();
        s.claim_task("w1", &in_review).unwrap();
        s.finish_task("w1", &in_review, "done").unwrap();

        let released = s.retire_agent("w1").unwrap();

        assert!(released.is_empty(), "{released:?}");
        assert_eq!(
            s.get_task(&queued).unwrap().unwrap().assigned_to.as_deref(),
            Some("w1"),
            "a queued pinned task is left for the operator, not made undispatchable"
        );
        assert_eq!(
            s.get_task(&in_review).unwrap().unwrap().status,
            TASK_REVIEW,
            "a submitted task belongs to the reviewer now — departure must not yank it back"
        );
    }

    /// The distinction Task 1 exists to draw. `Herder::respawn` archives via
    /// `unregister_agent` as part of an archive-then-spawn cycle: the SAME agent
    /// id is coming straight back, so its in-flight task must be left exactly
    /// where it is. Requeuing there could hand a pooled task to a second agent
    /// while the first is mid-restart.
    #[test]
    fn unregister_agent_leaves_the_claimed_task_alone() {
        let s = retire_env();
        let id = s.create_task("orchestrator", "w1", "t", "b", 1).unwrap();
        s.claim_task("w1", &id).unwrap();

        s.unregister_agent("w1").unwrap();

        let t = s.get_task(&id).unwrap().unwrap();
        assert_eq!(
            t.status, TASK_CLAIMED,
            "respawn's archive window must not release the task"
        );
        assert!(
            t.lease_expires_at.is_some(),
            "the lease survives the restart"
        );
    }

    /// The regression that pins the two untouched `unregister_agent` callers —
    /// `herd.rs:Herder::respawn` and `herd.rs:up`'s stale-registration clear.
    /// (The spec and plan said THREE, counting the GUI's leave action; measured,
    /// the GUI has no such call — it shells `drover leave`, so it is a
    /// `retire_agent` caller and its RECALL button now reclaims too.) If a later
    /// refactor "simplifies" `retire_agent` and
    /// `unregister_agent` back together, every respawn would reclaim through
    /// `return_to_pool` and walk the poison counter — five restarts of one flaky
    /// agent parking its task forever. Nothing else in the suite would notice.
    #[test]
    fn repeated_respawns_never_walk_the_poison_counter() {
        let s = retire_env();
        let id = s
            .create_pooled_task_with_deps("orchestrator", "worker", "t", "b", 1, &[])
            .unwrap();
        assert!(s.dispatch_ready(&id, "w1").unwrap());
        s.claim_task("w1", &id).unwrap();

        // Six archive-then-respawn cycles, one more than `max_dispatch_attempts`.
        for _ in 0..6 {
            s.unregister_agent("w1").unwrap();
            s.register_agent_unique("w1", Some("worker"), None, None)
                .unwrap();
        }

        assert_eq!(
            s.dispatch_attempts(&id).unwrap(),
            0,
            "a respawn is not a dispatch attempt"
        );
        let t = s.get_task(&id).unwrap().unwrap();
        assert_eq!(
            t.status, TASK_CLAIMED,
            "the restarted agent resumes its task"
        );
        assert_eq!(t.assigned_to.as_deref(), Some("w1"));
    }

    /// A per-task reclaim that fails must abort the WHOLE retirement.
    ///
    /// The failure it can actually see is a genuine SQL error, never a lost CAS:
    /// both the `list_tasks` read that establishes `assigned_to = id AND status
    /// = claimed` and the `require_task` re-read inside the inner fns happen
    /// under the SAME `BEGIN IMMEDIATE` write lock, so nothing can commit in
    /// between and `updated == 1` is guaranteed. (That is precisely what differs
    /// from `Store::return_to_pool`, whose caller snapshots the owner OUTSIDE
    /// the transaction via `expired_leases()` — there the `assigned_to = ?owner`
    /// clause really is load-bearing and losing it is a normal outcome.)
    ///
    /// So swallowing the error would archive the agent while leaving its task
    /// `claimed` behind a live 15-minute lease — silently recreating the exact
    /// orphan `retire_agent` exists to prevent, with no event, no stderr line
    /// and nothing in the returned report.
    ///
    /// The error is injected with a trigger because nothing reachable through
    /// the public API can produce one — which is the whole point.
    #[test]
    fn a_failed_reclaim_aborts_the_whole_retirement() {
        let s = retire_env();
        let id = s.create_task("orchestrator", "w1", "t", "b", 1).unwrap();
        s.claim_task("w1", &id).unwrap();
        // Installed AFTER the task exists, so only the reclaim's UPDATE trips
        // it. The archival writes to `agents`, which the trigger does not touch
        // — the rollback below is therefore the transaction's, not the trigger's.
        s.conn
            .execute_batch(
                "CREATE TRIGGER p7_block_task_writes BEFORE UPDATE ON tasks
                 BEGIN SELECT RAISE(ABORT, 'injected write fault'); END",
            )
            .unwrap();

        let err = format!("{:#}", s.retire_agent("w1").unwrap_err());
        assert!(err.contains("injected write fault"), "{err}");

        assert_eq!(
            s.agent_status("w1").unwrap().as_deref(),
            Some("active"),
            "the archival rolls back with the reclaim — an archived agent still \
             holding a live lease is the orphan this fn exists to prevent"
        );
        let t = s.get_task(&id).unwrap().unwrap();
        assert_eq!(t.status, TASK_CLAIMED, "and the task is untouched");
        assert!(t.lease_expires_at.is_some());
    }

    /// The inner fn must carry the WHOLE guard set, not just the SQL.
    /// `require_active_agent` used to stay behind in the public `requeue_task`
    /// wrapper, so `requeue_task_in_tx` would happily pin a task to an archived
    /// — or nonexistent — agent. `retire_agent` always passes `None` and so
    /// never noticed, but the parameter is an `Option<&str>` and the next caller
    /// through this seam is `drover down`. A guard applied to one of two copies
    /// of a path is DEP-F07, this codebase's most-repeated defect.
    #[test]
    fn requeue_in_tx_refuses_an_archived_assignee_like_the_public_wrapper() {
        let s = retire_env();
        let id = s.create_task("orchestrator", "w1", "t", "b", 1).unwrap();
        s.unregister_agent("w2").unwrap();

        let tx = ImmediateTx::begin(&s.conn).unwrap();
        let err = format!(
            "{:#}",
            s.requeue_task_in_tx(&tx, &id, Some("w2")).unwrap_err()
        );
        drop(tx);
        assert!(err.contains("w2 is archived"), "{err}");
        assert_eq!(
            s.get_task(&id).unwrap().unwrap().assigned_to.as_deref(),
            Some("w1"),
            "and a refused requeue leaves the task exactly where it was"
        );
    }

    /// `retire_agent` reports the same refusals `unregister_agent` does — the
    /// operator-facing wording behind `drover leave` must not regress. And
    /// because the whole retirement is one transaction, a refusal writes
    /// NOTHING: `ImmediateTx::drop` rolls back.
    #[test]
    fn retire_agent_refuses_an_already_archived_agent_and_writes_nothing() {
        let s = retire_env();
        let id = s.create_task("orchestrator", "w1", "t", "b", 1).unwrap();
        s.claim_task("w1", &id).unwrap();
        s.retire_agent("w1").unwrap();
        let after_first = s.get_task(&id).unwrap().unwrap();

        let err = format!("{:#}", s.retire_agent("w1").unwrap_err());
        assert!(err.contains("already archived"), "{err}");
        let err = format!("{:#}", s.retire_agent("ghost").unwrap_err());
        assert!(err.contains("does not exist"), "{err}");

        let after_refusal = s.get_task(&id).unwrap().unwrap();
        assert_eq!(after_refusal.updated_at, after_first.updated_at);
        assert_eq!(after_refusal.status, after_first.status);
    }
}

#[cfg(test)]
mod store_p8_awaiting_tests {
    use super::*;
    use crate::herd::SUPERVISOR_ID;

    /// A registered supervisor (without it `insert_question` refuses) and one
    /// worker to do the asking. The PATH comes back with the store because
    /// every incarnation test has to backdate a message through a second
    /// connection — see `backdate_question`.
    fn awaiting_env() -> (Store, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("drover-p8await-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("herd.db");
        let s = Store::open(&path).unwrap();
        s.register_agent_unique(SUPERVISOR_ID, Some("drover"), None, None)
            .unwrap();
        s.register_agent_unique("w1", Some("worker"), None, None)
            .unwrap();
        (s, path)
    }

    /// Force a question BEHIND the asker's current `joined_at`.
    ///
    /// Not optional decoration: `util.rs:now_ms` is millisecond-resolution and
    /// `insert_question` and `register_agent_unique` stamp it independently, so
    /// an ask→archive→rejoin sequence lands `created_at >= joined_at` the large
    /// majority of the time. A test that built the "question from a previous
    /// incarnation" state by sequencing alone would therefore pass against a
    /// CORRECT implementation most runs and fail the rest — the flake would be
    /// blamed on the `>=`, and tightening it to `>` breaks the three shipped
    /// exemption tests in `herd.rs` (register and ask land in the same
    /// millisecond too). The skew is forced instead. Same idiom as
    /// `doctor.rs:archived_live_lease_ignores_an_expired_lease` backdating a
    /// lease.
    fn backdate_question(path: &std::path::Path, id: i64) {
        rusqlite::Connection::open(path)
            .unwrap()
            .execute(
                "UPDATE messages SET created_at = created_at - 5000 WHERE id = ?1",
                rusqlite::params![id],
            )
            .unwrap();
    }

    /// The ordinary case the exemption exists for: an agent that asked and is
    /// holding on `receive --wait` must not be nudged, prodded or reclaimed.
    #[test]
    fn a_live_asker_with_a_current_question_is_awaiting_an_answer() {
        let (s, _path) = awaiting_env();
        assert!(
            !s.agent_is_awaiting_answer("w1").unwrap(),
            "nothing asked yet"
        );

        s.insert_question("w1", None, "flag or block?", None)
            .unwrap();

        assert!(s.agent_is_awaiting_answer("w1").unwrap());
    }

    /// STALL B's predicate half. An ARCHIVED agent cannot read an answer, so
    /// its open question must not exempt it from lease-expiry reclaim — that
    /// exemption is what left `w1`'s task `claimed` forever while `w2`, which
    /// had asked nothing, self-healed.
    #[test]
    fn an_archived_asker_is_not_awaiting_an_answer() {
        let (s, _path) = awaiting_env();
        s.insert_question("w1", None, "flag or block?", None)
            .unwrap();

        s.unregister_agent("w1").unwrap();

        assert!(
            !s.agent_is_awaiting_answer("w1").unwrap(),
            "an archived agent is waiting for nothing — nobody can deliver to it"
        );
    }

    /// STALL B′, the one P7 made more reachable: `down` archives every agent
    /// and never touches `messages`, `up` re-registers the SAME ids, so the new
    /// incarnation inherited the old one's exemption — forever, on the strength
    /// of a question a process that no longer exists asked.
    #[test]
    fn a_question_from_a_previous_registration_does_not_exempt_the_new_one() {
        let (s, path) = awaiting_env();
        let id = s
            .insert_question("w1", None, "flag or block?", None)
            .unwrap();

        // The production shape of `down` → `up` for one agent.
        s.unregister_agent("w1").unwrap();
        s.register_agent_unique("w1", Some("worker"), None, None)
            .unwrap();
        backdate_question(&path, id);

        assert!(
            !s.agent_is_awaiting_answer("w1").unwrap(),
            "this incarnation has never seen that question"
        );
    }

    /// P4d's latch still clears the moment the answer is delivered — the
    /// exemption is not permanent for a live agent either.
    #[test]
    fn an_answered_question_ends_the_wait() {
        let (s, _path) = awaiting_env();
        let id = s
            .insert_question("w1", None, "flag or block?", None)
            .unwrap();
        let q = s.get_message(id).unwrap().unwrap();

        assert!(s.answer_question(&q, "flag").unwrap());

        assert!(!s.agent_is_awaiting_answer("w1").unwrap(), "answered");
    }

    /// The incarnation clause must not strand a LIVE waiter: an agent holding
    /// an unanswerable leftover AND a real question of its own is genuinely
    /// blocked, and one fresh question is enough.
    ///
    /// The leftover state is FORCED, not sequenced — there is no
    /// archive-and-rejoin here. `backdate_question` pushes the stale row behind
    /// `w1`'s existing `joined_at`, which is the state a `down` → `up` cycle
    /// leaves, built directly for the reason that helper's doc comment gives.
    /// Without the backdate both rows sit ahead of `joined_at` and this test
    /// asserts nothing.
    #[test]
    fn a_fresh_question_outranks_a_leftover_from_a_previous_registration() {
        let (s, path) = awaiting_env();
        let stale = s
            .insert_question("w1", None, "old and unanswerable", None)
            .unwrap();
        backdate_question(&path, stale);

        s.insert_question("w1", None, "asked just now", None)
            .unwrap();

        assert!(
            s.agent_is_awaiting_answer("w1").unwrap(),
            "a live agent with a current question is waiting, leftovers or not"
        );
    }
}

/// P8 §3.6 — retiring a question nobody can answer, without ever pretending an
/// answer was delivered.
#[cfg(test)]
mod store_p8_close_tests {
    use super::*;
    use crate::herd::SUPERVISOR_ID;

    /// A registered supervisor (`insert_question` refuses without one) and two
    /// workers, so the archived/live fork can be exercised in one store.
    fn close_env() -> Store {
        let dir = std::env::temp_dir().join(format!("drover-p8close-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let s = Store::open(&dir.join("herd.db")).unwrap();
        s.register_agent_unique(SUPERVISOR_ID, Some("drover"), None, None)
            .unwrap();
        s.register_agent_unique("w1", Some("worker"), None, None)
            .unwrap();
        s.register_agent_unique("w2", Some("worker"), None, None)
            .unwrap();
        s
    }

    /// Every message threaded onto `question_id`, i.e. everything the asker
    /// could possibly read as a response to it.
    fn threaded(s: &Store, agent: &str, question_id: i64) -> Vec<MessageRecord> {
        s.all_messages(Some(agent))
            .unwrap()
            .into_iter()
            .filter(|m| m.reply_to == Some(question_id))
            .collect()
    }

    fn events_of_kind(s: &Store, kind: &str) -> Vec<EventRecord> {
        s.recent_events(200)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == kind)
            .collect()
    }

    /// STALL B's tail: a question whose asker is gone was immortal — `reply`
    /// refused it forever and nothing else could touch it, so the inbox stayed
    /// permanently dirty. Closing retires it and delivers NOTHING (BACK-F14).
    #[test]
    fn closing_a_departed_askers_question_retires_it_and_delivers_nothing() {
        let s = close_env();
        let id = s
            .insert_question("w1", None, "flag or block?", None)
            .unwrap();
        s.unregister_agent("w1").unwrap();
        let question = s.get_message(id).unwrap().unwrap();

        // The outcome is the receipt `main.rs:cmd_reply` prints from: an archived
        // asker is woken by NOBODY, and the store is the only thing that knows it
        // (the call decides liveness under its own write lock).
        assert_eq!(
            s.close_orphaned_question(&question, "w1 left; decided without it")
                .unwrap(),
            CloseOutcome::Closed { asker_woken: false }
        );

        assert!(
            s.get_message(id).unwrap().unwrap().answered_at.is_some(),
            "the question is retired"
        );
        assert!(
            s.open_questions().unwrap().is_empty(),
            "and leaves the inbox"
        );
        assert!(
            threaded(&s, "w1", id).is_empty(),
            "an archived asker cannot be delivered to, so nothing may be written for it"
        );

        // A DISTINCT verb, carrying the reason: `question_answered` would make
        // `drover tail` and the chronicle claim an answer was delivered, which
        // is the one thing this path must never say.
        let closed = events_of_kind(&s, "question_closed");
        assert_eq!(closed.len(), 1, "got: {closed:?}");
        assert_eq!(closed[0].agent.as_deref(), Some("w1"));
        assert_eq!(
            closed[0].detail.as_deref(),
            Some("w1 left; decided without it")
        );
        assert!(
            events_of_kind(&s, "question_answered").is_empty(),
            "closing is not answering"
        );
    }

    /// The same CAS `answer_question` runs, for the same reason: two operators
    /// racing on one question must not both write. The loser is told so.
    #[test]
    fn only_the_first_close_wins() {
        let s = close_env();
        let id = s
            .insert_question("w1", None, "flag or block?", None)
            .unwrap();
        s.unregister_agent("w1").unwrap();
        let question = s.get_message(id).unwrap().unwrap();

        assert_eq!(
            s.close_orphaned_question(&question, "first").unwrap(),
            CloseOutcome::Closed { asker_woken: false }
        );
        assert_eq!(
            s.close_orphaned_question(&question, "second").unwrap(),
            CloseOutcome::AlreadyResolved,
            "the second close lost the CAS"
        );

        let closed = events_of_kind(&s, "question_closed");
        assert_eq!(
            closed.len(),
            1,
            "the loser wrote nothing at all: {closed:?}"
        );
        assert_eq!(closed[0].detail.as_deref(), Some("first"));
    }

    /// Closing a LIVE asker's question has to wake it, or the close
    /// manufactures a brand-new permanent stall: `main.rs:cmd_receive`'s wait
    /// loop returns on `has_unread_messages` or the deadline and never observes
    /// `answered_at`, so the asker holds the `receive --wait` its own brief
    /// mandates forever — while P8's narrowed exemption lets the lease-expiry
    /// arm take its task away. The notice is not an answer and must not read as
    /// one (BACK-F14).
    #[test]
    fn closing_a_live_askers_question_wakes_it_and_never_claims_an_answer() {
        let s = close_env();
        let id = s
            .insert_question("w1", None, "flag or block?", None)
            .unwrap();
        let question = s.get_message(id).unwrap().unwrap();

        assert_eq!(
            s.close_orphaned_question(&question, "stale question, moved on")
                .unwrap(),
            CloseOutcome::Closed { asker_woken: true },
            "the store REPORTS the wake it performed — `cmd_reply` prints from this, \
             not from a read of its own"
        );

        let notices = threaded(&s, "w1", id);
        assert_eq!(notices.len(), 1, "exactly one notice: {notices:?}");
        assert_eq!(notices[0].to_agent, "w1");
        assert_eq!(notices[0].from_agent, SUPERVISOR_ID);
        assert_eq!(notices[0].kind, KIND_SYSTEM);
        assert!(
            notices[0].read_at.is_none(),
            "unread is what ends the wait loop"
        );
        assert!(
            notices[0].content.contains("without an answer"),
            "got: {}",
            notices[0].content
        );
        assert!(
            notices[0].content.contains("stale question, moved on"),
            "the asker is told why: {}",
            notices[0].content
        );
    }

    /// The inbox marker's projection. A correlated `EXISTS`, not a join:
    /// `agents` and `messages` both carry an `id` column and `open_questions`
    /// interpolates an unqualified `answer_default_projection()`, so a joined
    /// projection fails at runtime with "ambiguous column name: id".
    #[test]
    fn open_questions_say_whether_the_asker_is_still_there() {
        let s = close_env();
        s.insert_question("w1", None, "live asker", None).unwrap();
        s.insert_question("w2", None, "departed asker", None)
            .unwrap();
        s.unregister_agent("w2").unwrap();

        let open = s.open_questions().unwrap();
        assert_eq!(open.len(), 2);
        let of = |agent: &str| {
            open.iter()
                .find(|q| q.from_agent == agent)
                .unwrap_or_else(|| panic!("{agent}'s question"))
                .asker_active
        };
        assert!(of("w1"), "w1 is still active — answerable as ever");
        assert!(!of("w2"), "w2 has left — an answer cannot be delivered");
    }

    /// Why this predicate exists at all instead of
    /// `require_active_agent(..).is_err()`: that fn BAILS, so a busy timeout or
    /// an I/O error would classify as "the asker left" and silently close a
    /// deliverable question. Absence is `Ok(false)`; only a real store failure
    /// is `Err`.
    #[test]
    fn agent_is_active_answers_false_instead_of_erroring() {
        let s = close_env();
        assert!(s.agent_is_active("w1").unwrap());
        assert!(
            !s.agent_is_active("nobody-here").unwrap(),
            "an unknown agent is a false, not an error"
        );
        s.unregister_agent("w1").unwrap();
        assert!(!s.agent_is_active("w1").unwrap());
    }
}

/// E2E-01-8 / handoff post-v0.20.0 — `default_question` resolves on the
/// deadline, delivers only to a live asker, and loses cleanly to a human reply.
#[cfg(test)]
mod store_default_question_tests {
    use super::*;
    use crate::herd::SUPERVISOR_ID;

    fn default_env() -> Store {
        let dir = std::env::temp_dir().join(format!("drover-default-q-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let s = Store::open(&dir.join("herd.db")).unwrap();
        s.register_agent_unique(SUPERVISOR_ID, Some("drover"), None, None)
            .unwrap();
        s.register_agent_unique("orch", Some("orchestrator"), None, None)
            .unwrap();
        s
    }

    fn threaded(s: &Store, agent: &str, question_id: i64) -> Vec<MessageRecord> {
        s.all_messages(Some(agent))
            .unwrap()
            .into_iter()
            .filter(|m| m.reply_to == Some(question_id))
            .collect()
    }

    fn events_of_kind(s: &Store, kind: &str) -> Vec<EventRecord> {
        s.recent_events(200)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == kind)
            .collect()
    }

    #[test]
    fn default_question_delivers_to_a_live_asker_and_logs_defaulted() {
        let s = default_env();
        let id = s
            .insert_question("orch", None, "power pellet or weapon?", Some("weapon"))
            .unwrap();
        let question = s.get_message(id).unwrap().unwrap();

        assert!(s.default_question(&question, "weapon").unwrap());
        assert!(s.get_message(id).unwrap().unwrap().answered_at.is_some());
        assert!(s.open_questions().unwrap().is_empty());

        let notices = threaded(&s, "orch", id);
        assert_eq!(notices.len(), 1, "got: {notices:?}");
        assert_eq!(notices[0].kind, KIND_SYSTEM);
        assert!(
            notices[0].content.contains("weapon"),
            "got: {}",
            notices[0].content
        );
        assert!(
            notices[0].content.contains("timed out") || notices[0].content.contains("default"),
            "got: {}",
            notices[0].content
        );

        let events = events_of_kind(&s, "question_defaulted");
        assert_eq!(events.len(), 1, "got: {events:?}");
        assert_eq!(events[0].detail.as_deref(), Some("weapon"));

        assert_eq!(
            s.question_resolution(id).unwrap().as_deref(),
            Some(notices[0].content.as_str())
        );
    }

    /// BACK-F14 class: stamp + event unconditional; inbox insert only when
    /// the asker is still active. Leaving a `KIND_SYSTEM` in an archived
    /// inbox is the defect; leaving the question open is the latch.
    #[test]
    fn default_question_skips_inbox_for_a_departed_asker_but_still_resolves() {
        let s = default_env();
        let id = s
            .insert_question("orch", None, "power pellet or weapon?", Some("weapon"))
            .unwrap();
        s.unregister_agent("orch").unwrap();
        let question = s.get_message(id).unwrap().unwrap();

        assert!(s.default_question(&question, "weapon").unwrap());
        assert!(
            s.get_message(id).unwrap().unwrap().answered_at.is_some(),
            "stamp is unconditional — the latch must break"
        );
        assert!(
            threaded(&s, "orch", id).is_empty(),
            "an archived asker must not receive a KIND_SYSTEM"
        );
        let events = events_of_kind(&s, "question_defaulted");
        assert_eq!(events.len(), 1, "event is unconditional: {events:?}");
        assert_eq!(
            s.question_resolution(id).unwrap().as_deref(),
            Some("(resolved, with no reply recorded)"),
            "sentinel so a waiting process does not re-wait a closed question"
        );
    }

    /// Same CAS as `answer_question` / `close_orphaned_question`: an operator
    /// replying in the same instant wins; the timer writes nothing.
    #[test]
    fn default_question_loses_to_a_human_answer_on_the_cas() {
        let s = default_env();
        let id = s
            .insert_question("orch", None, "power pellet or weapon?", Some("weapon"))
            .unwrap();
        let question = s.get_message(id).unwrap().unwrap();

        assert!(s.answer_question(&question, "power pellet").unwrap());
        assert!(
            !s.default_question(&question, "weapon").unwrap(),
            "CAS loser must write nothing"
        );

        let delivered = threaded(&s, "orch", id);
        assert_eq!(delivered.len(), 1, "got: {delivered:?}");
        assert_eq!(delivered[0].content, "power pellet");
        assert!(
            events_of_kind(&s, "question_defaulted").is_empty(),
            "timer must not claim a default that lost"
        );
        assert_eq!(events_of_kind(&s, "question_answered").len(), 1);
        assert_eq!(
            s.question_resolution(id).unwrap().as_deref(),
            Some("power pellet")
        );
    }
}
