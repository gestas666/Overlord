use anyhow::{bail, Context, Result};
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::Path;

use crate::util::{now_ms, short_task_id};

pub const KIND_NOTE: &str = "note";
pub const KIND_TASK_ASSIGNED: &str = "task_assigned";
pub const KIND_NUDGE: &str = "nudge";
pub const KIND_SYSTEM: &str = "system";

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

/// Additive column migration: adds `column` to `table` if not already present,
/// so existing databases upgrade in place without a destructive rebuild.
fn ensure_column(conn: &Connection, table: &str, column: &str, ddl: &str) -> Result<()> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let cols: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .filter_map(|r| r.ok())
        .collect();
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
        Ok(Self { conn })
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
        Ok(Self { conn })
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
            "SELECT id, from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to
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

    /// Atomically read and mark messages as read (peek + mark in one write
    /// transaction). Use `peek_unread`/`mark_read` when delivery can fail.
    pub fn receive_messages(&self, agent_id: &str) -> Result<Vec<MessageRecord>> {
        self.require_active_agent(agent_id)?;
        let tx = ImmediateTx::begin(&self.conn)?;
        let mut stmt = self.conn.prepare(
            "SELECT id, from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to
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
            "SELECT id, from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to
             FROM messages WHERE read_at IS NULL ORDER BY created_at, id",
        )?;
        let messages = stmt
            .query_map([], map_message_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(messages)
    }

    pub fn all_messages(&self, agent_id: Option<&str>) -> Result<Vec<MessageRecord>> {
        let messages = match agent_id {
            Some(id) => {
                let mut stmt = self.conn.prepare(
                    "SELECT id, from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to
                     FROM messages WHERE from_agent = ?1 OR to_agent = ?1 ORDER BY created_at, id",
                )?;
                let rows = stmt
                    .query_map([id], map_message_row)?
                    .collect::<Result<Vec<_>, _>>()?;
                rows
            }
            None => {
                let mut stmt = self.conn.prepare(
                    "SELECT id, from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to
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

    pub fn recent_messages(&self, limit: i64) -> Result<Vec<MessageRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to
             FROM messages ORDER BY id DESC LIMIT ?1",
        )?;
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
        self.require_active_agent(created_by)?;
        self.require_active_agent(assigned_to)?;
        let now = now_ms();
        let tx = ImmediateTx::begin(&self.conn)?;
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

    pub fn get_task(&self, task_id: &str) -> Result<Option<TaskRecord>> {
        let task = self
            .conn
            .query_row(
                &format!("{TASK_SELECT} WHERE id = ?1"),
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

    pub fn list_tasks(
        &self,
        assigned_to: Option<&str>,
        status: Option<&str>,
    ) -> Result<Vec<TaskRecord>> {
        let mut sql = format!("{TASK_SELECT} WHERE 1=1");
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
        let now = now_ms();
        let updated = self.conn.execute(
            "UPDATE tasks SET status = ?1, lease_expires_at = ?2, updated_at = ?3
             WHERE id = ?4 AND status = ?5 AND assigned_to = ?6",
            params![
                TASK_CLAIMED,
                now + TASK_LEASE_MS,
                now,
                task_id,
                TASK_QUEUED,
                agent_id
            ],
        )?;
        ensure_updated(updated, task_id)?;
        self.log_event(
            "task_claim",
            Some(agent_id),
            Some(task_id),
            Some(&task.title),
        )?;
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

    /// Reviewer rejects → back to `queued` with attempts++ and a message to the worker.
    pub fn fail_task(&self, agent_id: &str, task_id: &str, reason: &str) -> Result<()> {
        self.require_active_agent(agent_id)?;
        let task = self.require_task(task_id)?;
        if task.status != TASK_REVIEW {
            bail!("task {task_id} is not in review (status: {})", task.status);
        }
        let now = now_ms();
        let tx = ImmediateTx::begin(&self.conn)?;
        let updated = tx.execute(
            "UPDATE tasks SET status = ?1, review_note = ?2, attempts = attempts + 1,
                    result_summary = NULL, updated_at = ?3
             WHERE id = ?4 AND status = ?5",
            params![TASK_QUEUED, reason, now, task_id, TASK_REVIEW],
        )?;
        ensure_updated(updated, task_id)?;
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
        if task.created_by != agent_id
            && task.created_by.as_str() != task.assigned_to.as_deref().unwrap_or("")
        {
            self.conn.execute(
                "INSERT INTO messages (from_agent, to_agent, content, created_at, read_at, kind, task_id, reply_to)
                 VALUES (?1, ?2, ?3, ?4, NULL, 'note', ?5, NULL)",
                params![
                    agent_id,
                    task.created_by,
                    format!("FAILED {task_id}: {reason} (requeued to worker)"),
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
        if let Some(agent) = new_assignee {
            self.require_active_agent(agent)?;
        }
        let now = now_ms();
        // Read the task UNDER the write lock: BEGIN IMMEDIATE serializes this
        // against a concurrent `task done`/`task pass`, so a requeue can never
        // stomp a task that just moved on (the herder's lease-expiry path
        // races exactly the workers it polices).
        let tx = ImmediateTx::begin(&self.conn)?;
        let task = self.require_task(task_id)?;
        if task.status == TASK_DONE || task.status == TASK_CANCELLED {
            bail!("task {task_id} is already {} — cannot requeue", task.status);
        }
        let assignee = new_assignee
            .map(str::to_string)
            .or(task.assigned_to.clone());
        let updated = tx.execute(
            "UPDATE tasks SET assigned_to = ?1, status = ?2, lease_expires_at = NULL,
                    result_summary = NULL, updated_at = ?3
             WHERE id = ?4 AND status = ?5 AND updated_at = ?6",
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
        }
        self.conn.execute(
            "INSERT INTO events (ts, kind, agent, task_id, detail) VALUES (?1, 'task_requeue', ?2, ?3, ?4)",
            params![now, assignee, task_id, task.title],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn cancel_task(&self, task_id: &str) -> Result<()> {
        let task = self.require_task(task_id)?;
        if task.status == TASK_DONE {
            bail!("task {task_id} is already done — cannot cancel");
        }
        let now = now_ms();
        let updated = self.conn.execute(
            "UPDATE tasks SET status = ?1, updated_at = ?2, lease_expires_at = NULL
             WHERE id = ?3 AND status != ?1 AND status != ?4",
            params![TASK_CANCELLED, now, task_id, TASK_DONE],
        )?;
        ensure_updated(updated, task_id)?;
        self.log_event("task_cancel", None, Some(task_id), Some(&task.title))?;
        Ok(())
    }

    /// Claimed tasks whose lease has expired — herder requeues these.
    pub fn expired_leases(&self) -> Result<Vec<TaskRecord>> {
        let mut stmt = self.conn.prepare(&format!(
            "{TASK_SELECT} WHERE status = ?1 AND lease_expires_at IS NOT NULL AND lease_expires_at < ?2"
        ))?;
        let tasks = stmt
            .query_map(params![TASK_CLAIMED, now_ms()], map_task_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(tasks)
    }

    /// (total, queued, claimed, review, done, cancelled)
    pub fn task_counts(&self) -> Result<TaskCounts> {
        let mut stmt = self
            .conn
            .prepare("SELECT status, COUNT(*) FROM tasks GROUP BY status")?;
        let rows = stmt
            .query_map([], |row| {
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

const TASK_SELECT: &str = "SELECT id, title, body, created_by, assigned_to, status, priority,
        lease_expires_at, attempts, result_summary, review_note, created_at, updated_at, completed_at
 FROM tasks";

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
