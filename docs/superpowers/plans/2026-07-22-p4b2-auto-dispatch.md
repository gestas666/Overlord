# Auto-Dispatch & Gate-Aware Scheduling Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** drover schedules the ready frontier itself — matching *pooled* tasks (a `target_role`, no assignee) to idle, role-matched agents each tick, under a per-project dispatch mode (`auto`/`gated`/`manual`), pausing only at per-task approval gates.

**Architecture:** One nullable `target_role` column (on the verified `answered_at` migration template) makes a task "pooled." A new tick pass (`dispatch_pass`) matches ready pooled tasks to idle agents via a single guarded conditional `UPDATE` (`dispatch_ready`, two-process safe). An **independent** dispatch-mode axis gates the behavior; per-task gates live in `meta`. Dispatch writes `assigned_to` only — never `task_deps` edges. Inert on every existing (assign-at-birth) herd, so default `auto` is safe.

**Tech Stack:** Rust, rusqlite (SQLite/WAL), clap CLI; the existing drover `Store`/`Herder`/`Snapshot`. `drover-gui` is a standalone Tauri crate (this slice touches only its additive read-only chronicle mapping).

Source spec: `docs/superpowers/specs/2026-07-22-p4b2-auto-dispatch-design.md` (requirement ids `DISP-F##`/`DISP-N##`). Locked interface contract governed every task's signatures.

## Global Constraints

_Every task's requirements implicitly include this section._

- **Version target `v0.11.0`**; branch `p4b2-auto-dispatch` (off master `fc162a3`, tag `v0.10.0`).
- **No new crates** (DISP-N03 / the BACK-N08 discipline). `cargo fmt` before every commit; `clippy -D warnings` must pass **both** crates.
- **`drover-gui` is standalone:** `cd gui/src-tauri && cargo test` — NEVER `cargo test -p drover-gui`.
- **Backward compatibility (DISP-N01):** existing `create_task_with_deps` stays byte-for-byte; every existing task test stays green; a **pinned** task (`target_role` NULL) is never auto-touched (dispatch updates only rows `WHERE assigned_to IS NULL AND target_role IS NOT NULL`).
- **Terminal success = `TASK_DONE` ("done")**; readiness is the P4b-1 primitive, unchanged.
- **No graph mutation (DISP-N05):** dispatch writes `assigned_to` only, never `task_deps` — the P4b-1 create-time-only edge invariant holds, cycle guard stays correctly dead.
- **Amends** P4b-1 decision 7 (drover-does-not-assign → scoped to `manual`) and P1 decision #4 (no-approval-gates → `gated` is opt-in). See spec §3a.
- **Routed-vs-pinned rule (decision 8):** a *routed* task that involuntarily leaves an agent (lease expiry, pre-claim death, review-reject) returns to the **pool** (`assigned_to = NULL`); only *pinned* tasks requeue-to-self.

## File Structure

- **`src/store.rs`** — `target_role` column/migration/`target_role_projection`; `create_pooled_task_with_deps` (additive); `dispatchable_tasks` + `idle_agents`; the guarded `dispatch_ready`; `return_to_pool` + `dispatch_attempts` + the routed branches of `fail_task`/lease-expiry; gate helpers (`set_gate`/`gate_state`/`pending_gates`) + `last_event_detail_for_task`.
- **`src/config.rs`** — `DISPATCH_MODES` + `declared_dispatch_mode` (mirror of the backlog-mode plumbing).
- **`src/herd.rs`** — `META_DISPATCH_MODE` + `resolve_dispatch_mode`; pure `pick_agent`/`dispatch_disposition`; `dispatch_pass` (new tick pass); `Policy.max_dispatch_attempts`; pooled-scoped momentum suppression; `BRIEF_DISPATCH_LINE`.
- **`src/main.rs`** — `task create --role/--gate` (`<to>` optional); `Dispatch {Mode,Status}`; `Gate {Approve,Hold}`; `cmd_inbox` renders pending gates.
- **`src/snapshot.rs`** — severity/label mapping for the 7 new event kinds (additive, read-only).
- **`src/roles/orchestrator.md`** — the pooling doctrine (paired with the DISP-F11 brief `const`).
- **`tests/cli.rs`** — the two-process double-assign race (validation).
- **`docs/dispatch.md`** — operator documentation.
- **`Cargo.toml` ×2 + `gui/src-tauri/tauri.conf.json` + `gui/ui/package.json` + `gui/ui/package-lock.json`** — the `v0.11.0` bump (the P4a "8-file" lesson).

## Requirements Traceability Matrix (RTM)

| Requirement | Task(s) | Key test / evidence |
|---|---|---|
| DISP-F01 pooled create + `--role` | T2 | pooled create writes NULL assignee + `target_role`, no assign msg; `--role orchestrator` refused |
| DISP-F02 dispatch mode resolution | T6 | precedence meta > drover.yml > default `auto`; independent of backlog mode |
| DISP-F03 match ready pooled → idle role | T3, T8 | `dispatchable_tasks` ordering; `dispatch_pass` assigns to role-match |
| DISP-F04 idle rule (WIP=1) | T3 | `idle_agents` excludes stale/loaded, includes a review-holder |
| DISP-F05 guarded autonomous writer | T4, T12 | `dispatch_ready` CAS; two-process race |
| DISP-F06 per-task gate + surfacing | T7, T8 | gate verbs + `inbox`; gated withhold emits one `gate_pending` |
| DISP-F07 routed return-to-pool + park | T5, T8 | `return_to_pool`/`dispatch_attempts` + routed lease + review-reject (T5); pre-claim stale reclaim + poison-park at `max_dispatch_attempts` in `dispatch_pass` (T8) |
| DISP-F08 stranded-task visibility | T8 | one `dispatch_strand` per unresolved strand |
| DISP-F09 `dispatch mode`/`status` | T6, T10 | mode override write; status renders mode + pending gates + strands |
| DISP-F10 pooled-scoped momentum | T9 | suppressed when all-pooled; fires for a pinned unclaimed task |
| DISP-F11 orchestrator pooling brief | T11 | static assert the composed brief contains the pooling line |
| DISP-N01 backward-compatible | T2, T13 | `create_task_with_deps` untouched; full suite green |
| DISP-N02 migration + read-only tolerance | T1 | `open` migrates; `open_read_only` reads a v0.10.0 db as `target_role=None` |
| DISP-N03 no new crates | (all) | global constraint |
| DISP-N04 two-process safe | T4, T12 | composed guard; zero double-assign / zero two-deep |
| DISP-N05 no graph mutation | T4, T8 | `dispatch_ready` never writes `task_deps` |
| DISP-N06 inert-by-default-safe | T8, T9 | `manual` no-op; pinned project keeps its momentum prod |
| DISP-N07 tick resilience | T8, T9 | a store error degrades to one action line |
| DISP-N08 bounded work per tick | T3, T8 | single-scan queries, no recursion/new lock |

---


### Task 1: `target_role` column + migration + read-only projection

**Files:**
- Modify `src/store.rs`:
  - `TaskRecord` struct — add field (after `completed_at`, store.rs:74)
  - `Store` struct — add `tasks_have_target_role` field (after store.rs:102)
  - `Store::open` — `ensure_column` + struct init (store.rs:260–264)
  - `Store::open_read_only` — column probe + struct init (store.rs:291–297)
  - new `target_role_projection` + `task_select` helpers (insert after `answered_at_projection`, store.rs:322)
  - `TASK_SELECT` const → `TASK_SELECT_COLS` (store.rs:1602–1604)
  - `map_task_row` — read appended col (store.rs:1662)
  - 4 call sites compose the projection: `get_task` (store.rs:1122), `ready_tasks` (store.rs:1188), `list_tasks` (store.rs:1205), `expired_leases` (store.rs:1520)
- Test `src/store.rs` — new `#[cfg(test)] mod store_p4b2_target_role_tests`

**Interfaces:**
- **Consumes** (existing code, unchanged signatures): `fn ensure_column(conn: &Connection, table: &str, column: &str, ddl: &str) -> Result<()>` (store.rs:172); `fn table_columns(conn: &Connection, table: &str) -> Result<Vec<String>>` (store.rs:161); `fn answered_at_projection(&self) -> &'static str` (store.rs:316, the mirror template); `fn map_task_row(row: &rusqlite::Row) -> rusqlite::Result<TaskRecord>` (store.rs:1647).
- **Produces** (names later P4b-2 tasks rely on): field `TaskRecord.target_role: Option<String>`; field `Store.tasks_have_target_role: bool`; `fn target_role_projection(&self) -> &'static str` → `"target_role"` | `"NULL AS target_role"`; `fn task_select(&self) -> String` (the projection-composed `tasks` SELECT that `create_pooled_task_with_deps`, `dispatchable_tasks`, `dispatch_ready`, `return_to_pool` reads flow through); the migrated `tasks.target_role TEXT` column (nullable, no default).

**Trace:** DISP-N02 (migration-safe additive column + read-only projection) — enables DISP-F01 (pooled create writes `target_role`).

---

- [ ] **Step 1: Write the failing test** — append a new module to `src/store.rs` (after the existing `store_p3a_tests` module, i.e. after store.rs:1762):

```rust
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
```

- [ ] **Step 2: Run it, verify it FAILS** — `cargo test --lib store_p4b2_target_role_tests`. Expected: a **compile error**, not a runtime assertion failure — `error[E0609]: no field 'target_role' on type '&TaskRecord'` at the `tasks[0].target_role` / `task.target_role` accesses (the field does not exist yet), so the test binary fails to build. This is the red state.

- [ ] **Step 3: Minimal implementation** — apply the following edits to `src/store.rs`.

**(a)** `TaskRecord` — add the field (after `completed_at: Option<i64>,`, store.rs:74):

```rust
    pub completed_at: Option<i64>,
    /// The worker role a *pooled* task auto-dispatches to (P4b-2). `None` for a
    /// pinned/legacy task — its honest state; the dispatch predicate
    /// (`assigned_to IS NULL AND target_role IS NOT NULL`) never touches it.
    pub target_role: Option<String>,
}
```

**(b)** `Store` — add the open-time flag (after `messages_have_answered_at: bool,`, store.rs:102):

```rust
    messages_have_answered_at: bool,
    /// Whether `tasks.target_role` (DISP-N02) existed at open time — the exact
    /// analog of `messages_have_answered_at`. True through `Store::open` (which
    /// migrates it in); probed in `open_read_only` (which never migrates,
    /// GUI-N01) and consumed by `target_role_projection` so a v0.10.0 herd.db
    /// reads the field as NULL rather than failing the whole snapshot.
    tasks_have_target_role: bool,
}
```

**(c)** `Store::open` — migrate + init (store.rs:260–264):

```rust
        ensure_column(&conn, "messages", "answered_at", "INTEGER")?;
        // A pooled task's target worker role (DISP-N02). Additive, nullable, no
        // default — a legacy/pinned task's honest state is NULL and the dispatch
        // predicate keys on `target_role IS NOT NULL`.
        ensure_column(&conn, "tasks", "target_role", "TEXT")?;
        Ok(Self {
            conn,
            messages_have_answered_at: true,
            tasks_have_target_role: true,
        })
```

**(d)** `Store::open_read_only` — probe + init (store.rs:291–297):

```rust
        let messages_have_answered_at = table_columns(&conn, "messages")?
            .iter()
            .any(|c| c == "answered_at");
        // Same detect-never-repair contract for `tasks.target_role`: a herd.db
        // last written by v0.10.0 lacks it, and this handle must not migrate the
        // operator's file (GUI-N01) — see `target_role_projection`.
        let tasks_have_target_role = table_columns(&conn, "tasks")?
            .iter()
            .any(|c| c == "target_role");
        Ok(Self {
            conn,
            messages_have_answered_at,
            tasks_have_target_role,
        })
```

**(e)** Insert the two helpers immediately after `answered_at_projection` closes (before `data_version`, store.rs:322/324):

```rust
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
```

**(f)** Repurpose the const — drop the `FROM tasks` (now supplied by `task_select`) and rename (store.rs:1602–1604):

```rust
/// The fixed `tasks` column list, up to (not including) the `target_role`
/// projection and the `FROM tasks` clause — both supplied by `Store::task_select`.
const TASK_SELECT_COLS: &str = "SELECT id, title, body, created_by, assigned_to, status, priority,
        lease_expires_at, attempts, result_summary, review_note, created_at, updated_at, completed_at";
```

**(g)** `map_task_row` — read the appended column (store.rs:1662):

```rust
        completed_at: row.get(13)?,
        target_role: row.get(14)?,
    })
```

**(h)** `get_task` (store.rs:1122):

```rust
                &format!("{} WHERE id = ?1", self.task_select()),
```

**(i)** `ready_tasks` (store.rs:1188–1193):

```rust
        let mut stmt = self.conn.prepare(&format!(
            "{} WHERE status = ?1 AND NOT EXISTS (
                SELECT 1 FROM task_deps d JOIN tasks p ON p.id = d.depends_on_id
                WHERE d.task_id = tasks.id AND p.status != ?2)
             ORDER BY priority DESC, created_at, id",
            self.task_select()
        ))?;
```

**(j)** `list_tasks` (store.rs:1205):

```rust
        let mut sql = format!("{} WHERE 1=1", self.task_select());
```

**(k)** `expired_leases` (store.rs:1520–1522):

```rust
        let mut stmt = self.conn.prepare(&format!(
            "{} WHERE status = ?1 AND lease_expires_at IS NOT NULL AND lease_expires_at < ?2",
            self.task_select()
        ))?;
```

- [ ] **Step 4: Run tests, verify PASS** — `cargo test --lib store_p4b2_target_role_tests` (the three new tests pass), then `cargo test --lib store_p1_tests store_p3a_tests` and the full `cargo test` to confirm every existing task/read-only test stays green (DISP-N01), and `cargo clippy --all-targets -- -D warnings`.

- [ ] **Step 5: cargo fmt + commit** —

```bash
cd /Users/gestas/Prototypes/agent-orchestrator/drover
cargo fmt
git add src/store.rs
git commit -m "P4b-2 Task 1: add tasks.target_role column, migration, read-only projection

Additive nullable tasks.target_role on the answered_at ensure_column template
(store.rs:260); TaskRecord gains target_role: Option<String>; Store gains
tasks_have_target_role (true in open, probed in open_read_only). New
target_role_projection() + task_select() compose the projection into every
task SELECT so a v0.10.0 herd.db opened read-only renders target_role=None
instead of failing the GUI snapshot (DISP-N02, the answered_at regression
class). Existing create_task_with_deps and task tests untouched (DISP-N01).

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 2: Pooled task creation + `--role` CLI + validation

**Files:**
- Modify `src/store.rs` — insert `create_pooled_task_with_deps` immediately after `create_task_with_deps` (which ends at line 1116, before `get_task` at 1118); append a new `#[cfg(test)] mod store_disp_tests` at end of file.
- Modify `src/main.rs` — `TaskCommand::Create` enum variant (lines 234–247); the `TaskCommand::Create` match arm (lines 1282–1306); add a private `fn validate_pooled_role` immediately before `fn cmd_task` (line 1278).
- Test `src/store.rs` (`mod store_disp_tests`) + `tests/cli.rs` (append two `#[test]` fns).

**Interfaces:**
- **Consumes** (Task 1 / contract, verified in code):
  - `TaskRecord.target_role: Option<String>` (Task 1 field; read back via `get_task`/`map_task_row`) and the additive `tasks.target_role TEXT` migration column (Task 1) — the pooled `INSERT` sets it.
  - `Store::create_task_with_deps(&self, created_by: &str, assigned_to: &str, title: &str, body: &str, priority: i64, deps: &[String]) -> Result<String>` (store.rs:1047, left byte-for-byte).
  - `Store::require_active_agent(&self, id: &str) -> Result<()>` (store.rs:610); `Store::set_meta(&self, key: &str, value: &str) -> Result<()>` (store.rs:335); `Store::get_task(&self, task_id: &str) -> Result<Option<TaskRecord>>` (store.rs:1118).
  - `roles::canonical_role(role: &str) -> &str` (roles.rs:7); `roles::list_roles(workspace: &Path) -> Vec<String>` (roles.rs:45); `herd::SUPERVISOR_ID: &str` = `"drover"` (herd.rs:26).
  - consts `TASK_QUEUED` (store.rs:18), `TASK_CANCELLED` (store.rs:22), `KIND_TASK_ASSIGNED` (store.rs:9); `ImmediateTx`, `now_ms`, `short_task_id` (store.rs).
- **Produces** (later tasks rely on):
  - `Store::create_pooled_task_with_deps(&self, created_by: &str, target_role: &str, title: &str, body: &str, priority: i64, deps: &[String]) -> Result<String>` — the sole pooled writer (`assigned_to = NULL`, `target_role` set, `status = queued`, `task_create` event only, **no** `task_assigned` message). Consumed by the dispatch pass and any later backlog-settlement rewire.
  - CLI surface `drover task create <from> [<to>] [--role <role>] [--gate] [--after <id>,…]` with `to: Option<String>`, `role: Option<String>`, `gate: bool`.
  - meta `gate:<task_id>` = `"required"` written silently at create (consumed by Task 7's gate readers + the dispatch pass); observationally identical to Task 7's `set_gate(id, "required")`.

**Trace:** DISP-F01, decision 9, DISP-N01 (pinned path + `create_task_with_deps` byte-for-byte).

---

- [ ] **Step 1: Write the failing tests**

  Append to `src/store.rs` (end of file):

  ```rust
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
  ```

  Append to `tests/cli.rs` (end of file):

  ```rust
  #[test]
  fn task_create_pooled_role_targets_a_worker_role() {
      let tmp = tempfile::tempdir().unwrap();
      init_workspace(tmp.path());
      join(tmp.path(), "boss", "orchestrator");

      // --role (no positional <to>) creates a pooled task.
      drover(tmp.path())
          .args([
              "task", "create", "boss", "--role", "coder", "--title", "leaf", "--body", "b",
          ])
          .assert()
          .success()
          .stdout(predicate::str::contains("role coder"));

      // --gate is accepted and marks the pooled task gated (dispatch effect is
      // DISP-F06 / Task 7; here we only assert the flag is honored at create).
      drover(tmp.path())
          .args([
              "task", "create", "boss", "--role", "coder", "--gate", "--title", "deploy",
              "--body", "b",
          ])
          .assert()
          .success()
          .stdout(predicate::str::contains("[gated]"));

      // A pinned create (positional <to>) is byte-for-byte unchanged (DISP-N01).
      join(tmp.path(), "worker-1", "worker");
      drover(tmp.path())
          .args([
              "task", "create", "boss", "worker-1", "--title", "pinned", "--body", "b",
          ])
          .assert()
          .success()
          .stdout(predicate::str::contains("Created task"));
  }

  #[test]
  fn task_create_role_and_to_are_mutually_exclusive_and_role_is_validated() {
      let tmp = tempfile::tempdir().unwrap();
      init_workspace(tmp.path());
      join(tmp.path(), "boss", "orchestrator");

      // Neither <to> nor --role.
      drover(tmp.path())
          .args(["task", "create", "boss", "--title", "x", "--body", "b"])
          .assert()
          .failure()
          .stderr(predicate::str::contains("needs an owner"));

      // Both <to> and --role (worker-1 need not exist — the guard fires first).
      drover(tmp.path())
          .args([
              "task", "create", "boss", "worker-1", "--role", "coder", "--title", "x", "--body",
              "b",
          ])
          .assert()
          .failure()
          .stderr(predicate::str::contains("exactly one"));

      // --role orchestrator refused (decision 9: never a dispatch target).
      drover(tmp.path())
          .args([
              "task", "create", "boss", "--role", "orchestrator", "--title", "x", "--body", "b",
          ])
          .assert()
          .failure()
          .stderr(predicate::str::contains("dispatch target"));

      // --role manager (legacy alias → orchestrator) refused too.
      drover(tmp.path())
          .args([
              "task", "create", "boss", "--role", "manager", "--title", "x", "--body", "b",
          ])
          .assert()
          .failure()
          .stderr(predicate::str::contains("dispatch target"));

      // An unknown role is refused, naming it.
      drover(tmp.path())
          .args([
              "task", "create", "boss", "--role", "wizard", "--title", "x", "--body", "b",
          ])
          .assert()
          .failure()
          .stderr(predicate::str::contains("unknown role 'wizard'"));
  }
  ```

- [ ] **Step 2: Run it, verify it FAILS**

  ```
  cargo test --lib pooled_create_
  ```
  Expected: compile error — `no method named `create_pooled_task_with_deps` found for reference `&Store`` (the lib test cannot build until the store fn exists), so the RED is a missing-method compile failure. (The `tests/cli.rs` cases would additionally fail at runtime against the old binary — clap rejects `--role`/requires the positional `<to>` — but the lib compile error gates the whole `cargo test` first.)

- [ ] **Step 3: Minimal implementation**

  In `src/store.rs`, insert immediately after `create_task_with_deps` (after line 1116, before `pub fn get_task`):

  ```rust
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
  ```

  In `src/main.rs`, replace the `TaskCommand::Create` variant (lines 234–247) with:

  ```rust
      /// Create a task — pinned to an agent (<to>) or pooled to a role (--role)
      Create {
          from: String,
          /// Pin the task to this agent (assigned-at-birth). Exactly one of
          /// <to> or --role is required.
          to: Option<String>,
          /// Pool the task to a worker role for auto-dispatch (leaves it
          /// unassigned). Exactly one of <to> or --role is required.
          #[arg(long)]
          role: Option<String>,
          /// Flag a pooled task as a gate: in `gated` dispatch mode it is
          /// withheld until `drover gate approve <id>`.
          #[arg(long)]
          gate: bool,
          #[arg(long)]
          title: String,
          #[arg(long, default_value = "")]
          body: String,
          /// 0=low 1=normal 2=high 3=critical
          #[arg(long, default_value_t = 1)]
          priority: i64,
          /// Prerequisite task ids — this task cannot be claimed until all are done.
          #[arg(long, value_delimiter = ',')]
          after: Vec<String>,
      },
  ```

  In `src/main.rs`, add this private helper immediately before `fn cmd_task` (line 1278):

  ```rust
  /// Validate a `--role` target for a pooled task. It must be a known role a
  /// worker can actually `claim`: the orchestrator (the WHO-decider) and the
  /// supervisor never claim, so routing to them would strand the task forever
  /// (spec decision 9). Returns the canonical role name to store as `target_role`.
  fn validate_pooled_role(workspace: &Path, role: &str) -> Result<String> {
      let canon = drover::roles::canonical_role(role);
      if canon == "orchestrator" || canon == drover::herd::SUPERVISOR_ID {
          bail!(
              "--role {role} cannot be a dispatch target: the orchestrator and supervisor never claim tasks. Pool to a worker role."
          );
      }
      let poolable: Vec<String> = drover::roles::list_roles(workspace)
          .into_iter()
          .filter(|r| {
              drover::roles::canonical_role(r) != "orchestrator"
                  && r.as_str() != drover::herd::SUPERVISOR_ID
          })
          .collect();
      if !poolable
          .iter()
          .any(|r| drover::roles::canonical_role(r) == canon)
      {
          bail!(
              "unknown role '{role}'. Poolable roles: {}",
              poolable.join(", ")
          );
      }
      Ok(canon.to_string())
  }
  ```

  In `src/main.rs`, replace the `TaskCommand::Create` match arm (lines 1282–1306) with:

  ```rust
          TaskCommand::Create {
              from,
              to,
              role,
              gate,
              title,
              body,
              priority,
              after,
          } => {
              if !(0..=3).contains(&priority) {
                  bail!("priority must be 0-3");
              }
              check_session(&workspace, &store, &from)?;
              store.touch_agent(&from)?;
              match (to, role) {
                  (Some(_), Some(_)) => bail!(
                      "pass exactly one of <to> or --role: a task is either pinned to an agent or pooled to a role"
                  ),
                  (None, None) => bail!(
                      "a task needs an owner: pass a <to> agent (pinned) or --role <role> (pooled)"
                  ),
                  (Some(to), None) => {
                      if gate {
                          bail!(
                              "--gate applies only to pooled tasks (--role); a pinned task is never auto-dispatched"
                          );
                      }
                      let task_id =
                          store.create_task_with_deps(&from, &to, &title, &body, priority, &after)?;
                      if after.is_empty() {
                          println!("Created task {task_id} for {to}: {title}");
                      } else {
                          println!(
                              "Created task {task_id} for {to}: {title} (after {})",
                              after.join(", ")
                          );
                      }
                  }
                  (None, Some(role)) => {
                      let target_role = validate_pooled_role(&workspace, &role)?;
                      let task_id = store.create_pooled_task_with_deps(
                          &from,
                          &target_role,
                          &title,
                          &body,
                          priority,
                          &after,
                      )?;
                      // `required` is set silently at create (no event) — identical
                      // to Task 7's `set_gate(id, "required")`; the approve/hold
                      // verbs and the `gate_pending` emission land there (DISP-F06).
                      if gate {
                          store.set_meta(&format!("gate:{task_id}"), "required")?;
                      }
                      let after_note = if after.is_empty() {
                          String::new()
                      } else {
                          format!(" (after {})", after.join(", "))
                      };
                      let gate_note = if gate { " [gated]" } else { "" };
                      println!(
                          "Pooled task {task_id} → role {target_role}: {title}{after_note}{gate_note}"
                      );
                  }
              }
              Ok(())
          }
  ```

- [ ] **Step 4: Run tests, verify PASS**

  ```
  cargo test --lib pooled_create_
  cargo test --test cli task_create_pooled_role_targets_a_worker_role task_create_role_and_to_are_mutually_exclusive_and_role_is_validated
  cargo test
  cargo clippy --all-targets -- -D warnings
  ```
  Expected: the two new lib tests pass, both new CLI tests pass, the **full** suite stays green (proving `create_task_with_deps` and every existing task test are untouched, DISP-N01), and clippy is clean.

- [ ] **Step 5: cargo fmt + commit**

  ```
  cargo fmt
  git add src/store.rs src/main.rs tests/cli.rs
  git commit -m "$(cat <<'EOF'
  feat(dispatch): pooled task creation + --role/--gate CLI (DISP-F01)

  Add Store::create_pooled_task_with_deps: assigned_to NULL, target_role set,
  status queued, dep-validated like create_task_with_deps, emitting a
  task_create event only (no task_assigned message). Extend `drover task
  create` with an optional positional <to>, --role, and --gate; enforce
  exactly-one-of {<to>, --role} and validate --role against list_roles minus
  orchestrator+supervisor (decision 9). --gate silently sets meta
  gate:<id>=required. Pinned path and existing create_task_with_deps stay
  byte-for-byte (DISP-N01).

  Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>
  EOF
  )"
  ```

---

### Task 3: Dispatch queries — `dispatchable_tasks` + `idle_agents`

**Files:**
- Modify `src/store.rs` — insert `idle_agents` after `stale_agents` (after line 718); insert `dispatchable_tasks` after `ready_tasks` (after line 1198).
- Test `src/store.rs` — append inline module `store_dispatch_query_tests` after the final `}` (line 2451).

**Interfaces:**
- **Consumes** (earlier tasks / existing code):
  - Task 1 — `TaskRecord.target_role: Option<String>` (field 15); `map_task_row(&Row) -> rusqlite::Result<TaskRecord>` reading `row.get(14)` as `target_role`; `fn target_role_projection(&self) -> &'static str` → `"target_role" | "NULL AS target_role"`.
  - Task 2 — `pub fn create_pooled_task_with_deps(&self, created_by: &str, target_role: &str, title: &str, body: &str, priority: i64, deps: &[String]) -> Result<String>`.
  - Existing — `pub struct AgentRecord { pub id: String, pub role: String, pub joined_at: i64, pub last_seen: Option<i64>, pub status: String, .. }` (store.rs:27); `map_agent_row` (store.rs:1617); `fn ready_tasks(&self) -> Result<Vec<TaskRecord>>` readiness SQL (store.rs:1187-1198); consts `TASK_QUEUED="queued"` / `TASK_CLAIMED="claimed"` / `TASK_DONE="done"` (store.rs:18-21); `now_ms()` (util.rs:4, imported store.rs:6); `create_task`, `claim_task`, `finish_task`.
- **Produces** (the dispatch-pass task in herd.rs relies on both):
  - `pub fn dispatchable_tasks(&self) -> Result<Vec<TaskRecord>>` — ready pooled tasks, priority-then-age ordered.
  - `pub fn idle_agents(&self, stale_after_ms: i64) -> Result<Vec<AgentRecord>>` — active, fresh, zero open (`queued`/`claimed`) tasks.

**Trace:** DISP-F03 (match each ready pooled task in priority-then-age order), DISP-F04 (idle-agent eligibility — active + fresh + WIP=1, `review` not busy), DISP-N08 (bounded work per tick — each set read once, matched in memory).

---

- [ ] **Step 1: Write the failing test** — append this module at the end of `src/store.rs` (after line 2451). It exercises the pooled/ready/priority predicate and the idle eligibility rules, including the WIP=1 `review`-not-busy carve-out.

```rust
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
        let pinned = s.create_task("orchestrator", "w1", "pinned", "b", 9).unwrap();
        // A pooled task blocked on `hi` — pooled but NOT ready → excluded.
        let blocked = s
            .create_pooled_task_with_deps("orchestrator", "coder", "blocked", "b", 9, std::slice::from_ref(&hi))
            .unwrap();

        let dispatchable = s.dispatchable_tasks().unwrap();
        let ids: Vec<String> = dispatchable.iter().map(|t| t.id.clone()).collect();

        assert_eq!(
            ids,
            vec![hi.clone(), lo.clone()],
            "only ready pooled tasks, highest priority first"
        );
        assert!(!ids.contains(&pinned), "a pinned task is never dispatchable");
        assert!(!ids.contains(&blocked), "a blocked pooled task is excluded");

        // The frontier record carries its routed role and a null assignee.
        let hi_rec = dispatchable.iter().find(|t| t.id == hi).unwrap();
        assert_eq!(hi_rec.target_role.as_deref(), Some("coder"));
        assert!(hi_rec.assigned_to.is_none(), "a pooled task has no assignee");
    }

    /// DISP-F04: idle iff active + fresh + owns zero queued/claimed tasks. A
    /// stale agent is out; a queued-holding agent is out; a `review`-only agent
    /// is IN (review has left the worker's hands — WIP=1, decision 7).
    #[test]
    fn idle_agents_excludes_stale_and_loaded_but_includes_reviewing() {
        let s = dispatch_env();

        // Fresh, active, owns nothing → idle.
        s.register_agent_unique("free", Some("coder"), None, None).unwrap();

        // Fresh, active, but owns a queued task → busy (WIP=1).
        s.register_agent_unique("loaded", Some("coder"), None, None).unwrap();
        s.create_task("orchestrator", "loaded", "queued-work", "b", 1).unwrap();

        // Fresh, active, but its only task is in `review` → still idle.
        s.register_agent_unique("reviewing", Some("coder"), None, None).unwrap();
        let rt = s.create_task("orchestrator", "reviewing", "to-review", "b", 1).unwrap();
        s.claim_task("reviewing", &rt).unwrap();
        s.finish_task("reviewing", &rt, "done").unwrap();

        // Active but heartbeat far in the past → stale, excluded.
        s.register_agent_unique("stale", Some("coder"), None, None).unwrap();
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

        assert!(ids.contains(&"free".to_string()), "a fresh, unloaded agent is idle");
        assert!(
            ids.contains(&"reviewing".to_string()),
            "an agent holding only a review task is idle (review not busy)"
        );
        assert!(
            !ids.contains(&"loaded".to_string()),
            "an agent holding a queued task is busy (WIP=1)"
        );
        assert!(!ids.contains(&"stale".to_string()), "a stale agent is excluded");
    }
}
```

- [ ] **Step 2: Run it, verify it FAILS** — the two methods don't exist yet, so the module fails to compile.

```
cargo test --lib store_dispatch_query_tests
```

Expected: `error[E0599]: no method named 'dispatchable_tasks' found for struct 'Store'` and `... no method named 'idle_agents' ...`. (`create_pooled_task_with_deps`, `TaskRecord.target_role`, `map_task_row`'s appended column all already resolve — Tasks 1 & 2.)

- [ ] **Step 3: Minimal implementation** — add both queries to `impl Store`.

Insert `idle_agents` immediately after `stale_agents` (after store.rs:718). It mirrors `stale_agents`' agent projection but inverts the freshness test and adds the WIP=1 open-task guard:

```rust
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
```

Insert `dispatchable_tasks` immediately after `ready_tasks` (after store.rs:1198). It reuses `ready_tasks`' readiness `NOT EXISTS` (store.rs:1189-1191) and adds the pooled predicate; it composes the shared `self.task_select()` helper (Task 1: `TASK_SELECT_COLS` + `target_role_projection()` + `FROM tasks`), exactly as `ready_tasks` does, so the column list stays DRY — a future column added to `TASK_SELECT_COLS` is picked up here automatically:

```rust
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
```

- [ ] **Step 4: Run tests, verify PASS** — the new tests plus the untouched suite stay green (DISP-N01).

```
cargo test --lib store_dispatch_query_tests
cargo test --lib
```

Expected: `store_dispatch_query_tests::dispatchable_returns_only_ready_pooled_in_priority_order ... ok`, `store_dispatch_query_tests::idle_agents_excludes_stale_and_loaded_but_includes_reviewing ... ok`, and the full lib suite passing.

- [ ] **Step 5: cargo fmt + commit**

```
cargo fmt
cargo clippy --all-targets -- -D warnings
git add src/store.rs
git commit -m "$(cat <<'EOF'
P4b-2: dispatchable_tasks + idle_agents queries (DISP-F03/F04/N08)

dispatchable_tasks(): ready (P4b-1 readiness) AND status=queued AND
assigned_to IS NULL AND target_role IS NOT NULL, ORDER BY priority DESC,
created_at, id — the pooled frontier the dispatch pass matches.

idle_agents(stale_after_ms): active AND fresh (inverse of stale_agents)
AND owns zero queued/claimed tasks; a review-holding agent stays idle
(WIP=1, decision 7). Role filtering deferred to pick_agent.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>
EOF
)"
```

---

### Task 4: Guarded autonomous writer: `dispatch_ready`

**Files:**
- Modify `src/store.rs` — add `pub fn dispatch_ready` immediately after `create_task_with_deps` (which ends at line 1116, before `get_task` at line 1118).
- Test `src/store.rs` — new `#[cfg(test)] mod store_dispatch_ready_tests` appended at end of file (after line 2451).

**Interfaces:**
- **Consumes** (all in `src/store.rs`/`src/util.rs` today, or the contract):
  - `ImmediateTx::begin(conn: &'c Connection) -> Result<Self>` and `ImmediateTx::commit(self) -> Result<()>` (store.rs:114-124); its `Drop` impl `ROLLBACK`s an uncommitted tx (store.rs:131-137).
  - `pub const KIND_TASK_ASSIGNED: &str = "task_assigned"` (store.rs:9); `pub const TASK_QUEUED: &str = "queued"` (store.rs:18); `pub const TASK_CLAIMED: &str = "claimed"` (store.rs:19).
  - `now_ms() -> i64` (util.rs:4, already imported store.rs:6).
  - The KIND_TASK_ASSIGNED message insert shape to mirror byte-for-byte (store.rs:1105-1109) and the `events` insert shape (store.rs:1110-1113 / `log_event` store.rs:402-405).
  - Event-kind string `"task_dispatch"` (contract: NEW event-kind strings).
  - **Test fixture only** — `pub fn create_pooled_task_with_deps(&self, created_by: &str, target_role: &str, title: &str, body: &str, priority: i64, deps: &[String]) -> Result<String>` (contract §store.rs; from the earlier pooled-create task — emits `task_create` only, `assigned_to=NULL`); `register_agent_unique(&str, Option<&str>, Option<&str>, Option<&str>)` (store.rs:476); `get_task`, `recent_messages(i64)`, `recent_events(i64)`, `task_deps(&str)`.
- **Produces** (later tasks rely on):
  - `pub fn dispatch_ready(&self, task_id: &str, agent_id: &str) -> Result<bool>` — the one guarded autonomous work-graph writer, consumed by the `herd.rs` `dispatch_pass` (Auto arm) in a later task.

**Trace:** DISP-F05 (single-`ImmediateTx` composed two-sided guarded assignment + `KIND_TASK_ASSIGNED` message + `task_dispatch` event; lost race writes nothing), DISP-N04 (unit-level proof of both guard clauses — task-side `assigned_to IS NULL` and agent-side `NOT EXISTS`), DISP-N05 (writes `assigned_to` only, never `task_deps`).

---

- [ ] **Step 1: Write the failing test** — append this module at the end of `src/store.rs`:

```rust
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
        assert_eq!(task.assigned_to.as_deref(), Some("w1"), "assignee set to the picked agent");
        assert_eq!(task.status, TASK_QUEUED, "dispatch assigns but does NOT claim");

        let assigns: Vec<_> = s
            .recent_messages(100)
            .unwrap()
            .into_iter()
            .filter(|m| m.kind == KIND_TASK_ASSIGNED && m.task_id.as_deref() == Some(t.as_str()))
            .collect();
        assert_eq!(assigns.len(), 1, "exactly one assign message");
        assert_eq!(assigns[0].to_agent, "w1", "addressed to the assignee");
        assert_eq!(assigns[0].from_agent, "orchestrator", "from the pooling author");
        assert_eq!(assigns[0].content, "leaf", "content mirrors create_task_with_deps (title)");

        let dispatches: Vec<_> = s
            .recent_events(100)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == "task_dispatch" && e.task_id.as_deref() == Some(t.as_str()))
            .collect();
        assert_eq!(dispatches.len(), 1, "exactly one task_dispatch event");
        assert_eq!(dispatches[0].agent.as_deref(), Some("w1"));

        assert!(s.task_deps(&t).unwrap().is_empty(), "dispatch must never write task_deps (DISP-N05)");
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
        assert_eq!(task.assigned_to.as_deref(), Some("w1"), "assignee unchanged");
        assert_eq!(s.recent_messages(100).unwrap().len(), msgs_before, "no phantom message");
        assert_eq!(s.recent_events(100).unwrap().len(), events_before, "no phantom event");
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

        assert!(s.dispatch_ready(&t1, "w1").unwrap(), "w1 takes the first task");

        // w1 now owns t1 (status=queued) → the agent-side NOT EXISTS guard fails.
        let won = s.dispatch_ready(&t2, "w1").unwrap();
        assert!(!won, "an agent already one-deep returns false");
        assert_eq!(s.get_task(&t2).unwrap().unwrap().assigned_to, None, "t2 stays pooled");

        let assigns_t2 = s
            .recent_messages(100)
            .unwrap()
            .into_iter()
            .filter(|m| m.kind == KIND_TASK_ASSIGNED && m.task_id.as_deref() == Some(t2.as_str()))
            .count();
        assert_eq!(assigns_t2, 0, "no phantom assign for the blocked task");

        // The guard is per-agent, not global: a free worker still wins t2.
        assert!(s.dispatch_ready(&t2, "w2").unwrap(), "an idle w2 wins the still-pooled task");
    }
}
```

- [ ] **Step 2: Run it, verify it FAILS** — `cargo test --lib store_dispatch_ready_tests 2>&1 | head -30`. Expect a compile error: `` error[E0599]: no method named `dispatch_ready` found for struct `Store` `` (`create_pooled_task_with_deps` already exists from the earlier pooled-create task, so `dispatch_ready` is the only missing symbol).

- [ ] **Step 3: Minimal implementation** — insert this method into `impl Store` in `src/store.rs`, immediately after `create_task_with_deps` closes at line 1116 (before `pub fn get_task` at line 1118):

```rust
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
                    WHERE assigned_to = ?1 AND status IN (?4, ?5))",
            params![agent_id, now, task_id, TASK_QUEUED, TASK_CLAIMED],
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
```

- [ ] **Step 4: Run tests, verify PASS** — `cargo test --lib store_dispatch_ready_tests` (all three pass), then `cargo test --lib` (DISP-N01: the full existing task suite stays green — `create_task_with_deps` is untouched), then `cargo clippy --all-targets -- -D warnings`.

- [ ] **Step 5: cargo fmt + commit**
```
cargo fmt
git add src/store.rs
git commit -m "store: dispatch_ready — guarded autonomous pooled-task assignment

One BEGIN IMMEDIATE composed UPDATE guards both the task side
(status=queued AND assigned_to IS NULL) and the agent side
(NOT EXISTS other queued/claimed) so two supervisors can neither
double-assign a task nor load an agent two-deep (DISP-F05/DISP-N04).
A lost race writes nothing; a win emits the KIND_TASK_ASSIGNED message
and a task_dispatch event in the same tx. Writes assigned_to only,
never task_deps (DISP-N05).

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 5: `return_to_pool` + routed lease-expiry + routed review-reject + `dispatch_attempts`

**Files:**
- Modify `src/store.rs` — `fail_task` (lines 1369-1419: routed→pool branch); insert `return_to_pool` + `dispatch_attempts` after `requeue_task` (after line 1465); append a new `#[cfg(test)] mod dispatch_reclaim_tests` at end of file.
- Modify `src/herd.rs` — lease-expiry pass in `Herder::tick` (lines 541-572: routed→`return_to_pool`, pinned→`requeue_task`); add one test to the existing `#[cfg(test)] mod herder_tests` (the `use super::*;` block at line 1559).
- Test: `src/store.rs` (`mod dispatch_reclaim_tests`) + `src/herd.rs` (`mod herder_tests`).

**Interfaces:**
- **Consumes** — `TaskRecord.target_role: Option<String>` (Task 1); `Store::create_pooled_task_with_deps(&self, created_by: &str, target_role: &str, title: &str, body: &str, priority: i64, deps: &[String]) -> Result<String>` (Task 2, test fixture); `Store::dispatch_ready(&self, task_id: &str, agent_id: &str) -> Result<bool>` (Task 4, test fixture); `herd::META_DISPATCH_MODE: &str` (authored by Task 6, which runs before this task — see the execution-order note below) + Task 8's `dispatch_pass` being a no-op in `manual` mode (herd test neutralizes same-tick re-dispatch); existing `ImmediateTx`, `ensure_updated`, `set_meta`/`get_meta`, `requeue_task(&self, task_id, Option<&str>)`, `now_ms`, `TASK_QUEUED`, `TASK_REVIEW`, `KIND_TASK_ASSIGNED`.
- **Produces** — `Store::return_to_pool(&self, task_id: &str) -> Result<()>` (consumed by Task 4's dispatch-pass reclaim step); `Store::dispatch_attempts(&self, task_id: &str) -> Result<i64>` (consumed by Task 4's park threshold + `dispatch status`); modified `fail_task` (routed→pool) and lease-expiry pass (routed→`return_to_pool`); meta key `dispatch_attempts:<task_id>` (integer-as-string); event kind `dispatch_reclaim`.

**Trace:** DISP-F07, decision 8.

> **⚠ Execution order (pre-flight grounding fix — B1):** run Task 6 (the dispatch-mode axis) BEFORE this task. This task's herd test writes `store.set_meta(META_DISPATCH_MODE, "manual")`, and `META_DISPATCH_MODE` is authored by Task 6; Task 6 is independent of Tasks 2–5, so the execution order is **1, 2, 3, 4, 6, 5, 7, …, 13**. At this task's position the `tick` still has no dispatch pass (added in Task 8), so the neutralization line is a harmless no-op here that starts doing its real job once Task 8 wires `dispatch_pass`. (Running Task 5 before Task 6 would fail the whole `--lib` test binary with `E0425: cannot find value 'META_DISPATCH_MODE'`.)

> **Reconciliation (read before Step 3):** the contract pins `return_to_pool` as `UPDATE tasks SET assigned_to=NULL, updated_at=? WHERE id=?`. That is under-specified: the lease-expiry caller returns a task that is in `claimed` status, and the pooled/dispatchable invariant is `status='queued' AND assigned_to IS NULL AND target_role IS NOT NULL` (spec DISP-F01 + DISP-F03). Nulling only `assigned_to` would strand a lease-expired task in `claimed` with no owner — never re-dispatched. So `return_to_pool` additionally sets `status='queued'`, `lease_expires_at=NULL`, `result_summary=NULL` (mirroring `requeue_task`'s reset at store.rs:1439). This is a deliberate correctness superset of the pinned SQL, not a name/signature deviation. For the dispatch-pass reclaim caller (Task 4), whose task is already `queued`, the extra `status='queued'` is a harmless no-op.
>
> **Also (contract line 69 vs spec):** the contract says routed `fail_task` should "call `return_to_pool`", but spec DISP-F07 (lines 172, 359-361) requires `dispatch_attempts` to be bumped on *every* `return_to_pool`/reclaim *and never* by review-rework — a reviewer-failed task must never be parked by the poison counter (`attempts` and `dispatch_attempts` are independent). These reconcile only if the routed `fail_task` branch does its pool-return *inline* (nulling `assigned_to` + resetting to `queued`) **without** calling `return_to_pool`, so the reclaim counter is untouched. That is what Step 3(a) does, and the `fail_task_pools_a_routed_task` test asserts `dispatch_attempts == 0`. Do **not** rewrite `fail_task` to literally call `return_to_pool` — it would bump the counter and violate the spec + fail the test.

- [ ] **Step 1: Write the failing tests**

Append to `src/store.rs` (new module at end of file):

```rust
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
        assert_eq!(s.dispatch_attempts(&id).unwrap(), 0, "review-rework never bumps the reclaim counter");

        // Now return it to the pool: unassigned + queued + reclaim counter bumped.
        s.return_to_pool(&id).unwrap();
        let pooled = s.get_task(&id).unwrap().unwrap();
        assert_eq!(pooled.assigned_to, None, "return_to_pool nulls the assignee");
        assert_eq!(pooled.status, TASK_QUEUED, "returned task must be dispatchable");
        assert_eq!(pooled.attempts, 1, "return_to_pool leaves review `attempts` untouched");
        assert_eq!(s.dispatch_attempts(&id).unwrap(), 1, "reclaim counter bumped by one");

        // Every reclaim bumps by exactly one.
        s.return_to_pool(&id).unwrap();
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
        assert_eq!(t.assigned_to, None, "a routed review-reject returns to the pool");
        assert_eq!(t.status, TASK_QUEUED, "and is immediately re-dispatchable");
        assert_eq!(t.target_role.as_deref(), Some("worker"), "still routed");
        assert_eq!(t.attempts, 1, "review count still increments (sole attempts+1 site)");
        assert_eq!(
            s.dispatch_attempts(&id).unwrap(),
            0,
            "review-rework is independent of the reclaim counter — a reviewer-failed task is never parked"
        );
    }
}
```

Add to `src/herd.rs`'s `#[cfg(test)] mod herder_tests` (the `use super::*;` block at line 1559):

```rust
    /// DISP-F07 / decision 8: on lease expiry, the herder returns a ROUTED task
    /// (target_role set) to the pool (queued + unassigned) while a PINNED task
    /// keeps today's requeue-to-self. Dispatch is set to `manual` so the same
    /// tick's dispatch pass does not immediately re-assign the freed routed task.
    #[test]
    fn lease_expiry_pools_a_routed_task_and_requeues_a_pinned_one() {
        let dir = std::env::temp_dir().join(format!("drover-disp-lease-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("herd.db");
        let store = Store::open(&path).unwrap();
        for (id, role) in [
            (SUPERVISOR_ID, "drover"),
            ("orchestrator", "orchestrator"),
            ("w1", "worker"),
            ("w2", "worker"),
        ] {
            store.register_agent_unique(id, Some(role), None, None).unwrap();
        }
        // Neutralize the dispatch pass so it can't re-assign the freed task this tick.
        store.set_meta(META_DISPATCH_MODE, "manual").unwrap();

        // Routed task: pooled → dispatched to w1 → claimed (lease starts).
        let id_r = store
            .create_pooled_task_with_deps("orchestrator", "worker", "R", "b", 1, &[])
            .unwrap();
        assert!(store.dispatch_ready(&id_r, "w1").unwrap());
        store.claim_task("w1", &id_r).unwrap();

        // Pinned task: assign-at-birth to w2 → claimed (lease starts).
        let id_p = store.create_task("orchestrator", "w2", "P", "b", 1).unwrap();
        store.claim_task("w2", &id_p).unwrap();

        // Force both leases into the past via a second connection (WAL-visible).
        {
            let raw = rusqlite::Connection::open(&path).unwrap();
            raw.execute(
                "UPDATE tasks SET lease_expires_at = 1 WHERE id = ?1",
                rusqlite::params![id_r],
            )
            .unwrap();
            raw.execute(
                "UPDATE tasks SET lease_expires_at = 1 WHERE id = ?1",
                rusqlite::params![id_p],
            )
            .unwrap();
        }
        assert_eq!(store.expired_leases().unwrap().len(), 2, "both leases now expired");

        let mut herder = Herder::new(&dir, None);
        let _ = herder.tick(&store);

        let r = store.get_task(&id_r).unwrap().unwrap();
        assert_eq!(r.assigned_to, None, "routed task returned to the pool");
        assert_eq!(r.status, "queued", "and is re-dispatchable, not stuck claimed");

        let p = store.get_task(&id_p).unwrap().unwrap();
        assert_eq!(
            p.assigned_to.as_deref(),
            Some("w2"),
            "pinned task keeps requeue-to-self"
        );
        assert_eq!(p.status, "queued");
    }
```

- [ ] **Step 2: Run it, verify it FAILS**

```
cargo test --lib return_to_pool fail_task_pools lease_expiry_pools
```

Expected: the store test module fails to compile — `error[E0599]: no method named `return_to_pool` found for struct `Store`` (and the same for `dispatch_attempts`). Because a compile failure blocks the whole `--lib` test build, that is the confirmed red state for all three new tests.

- [ ] **Step 3: Minimal implementation**

**(a)** In `src/store.rs`, replace `fail_task` (lines 1369-1419) with the routed-aware version. The pinned path stays byte-for-byte (identical SQL, REWORK message, creator note text `(requeued to worker)`, `task_fail` event) so every existing task test stays green (DISP-N01):

```rust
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
            let disposition = if routed { "returned to pool" } else { "requeued to worker" };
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
```

**(b)** In `src/store.rs`, insert `return_to_pool` + `dispatch_attempts` immediately after `requeue_task` (after line 1465):

```rust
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
    pub fn return_to_pool(&self, task_id: &str) -> Result<()> {
        let now = now_ms();
        let attempts_key = format!("dispatch_attempts:{task_id}");
        let tx = ImmediateTx::begin(&self.conn)?;
        let updated = tx.execute(
            "UPDATE tasks SET assigned_to = NULL, status = ?1, lease_expires_at = NULL,
                    result_summary = NULL, updated_at = ?2
             WHERE id = ?3",
            params![TASK_QUEUED, now, task_id],
        )?;
        ensure_updated(updated, task_id)?;
        let next = self.dispatch_attempts(task_id)? + 1;
        self.set_meta(&attempts_key, &next.to_string())?;
        self.conn.execute(
            "INSERT INTO events (ts, kind, agent, task_id, detail) VALUES (?1, 'dispatch_reclaim', NULL, ?2, ?3)",
            params![now, task_id, next.to_string()],
        )?;
        tx.commit()?;
        Ok(())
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
```

**(c)** In `src/herd.rs`, replace the lease-expiry pass (lines 541-572) so a routed task pools and a pinned task keeps requeue-to-self. Pinned action/notice strings are unchanged:

```rust
        // 1. Expired leases → recover and tell the orchestrator (by role, not name).
        //    A ROUTED task (target_role set) returns to the POOL so a live idle
        //    worker re-picks it next tick (DISP-F07 / decision 8); a PINNED task
        //    keeps today's requeue-to-self.
        if let Ok(expired) = store.expired_leases() {
            for task in expired {
                let owner = task.assigned_to.clone().unwrap_or_default();
                let routed = task.target_role.is_some();
                let recovered = if routed {
                    store.return_to_pool(&task.id).is_ok()
                } else {
                    store.requeue_task(&task.id, None).is_ok()
                };
                if recovered {
                    let _ = store.log_event("lease_expired", Some(&owner), Some(&task.id), None);
                    let notice = if routed {
                        format!(
                            "Task {} ({}) sat claimed past its lease on {owner}. It is back in the pool for auto-dispatch.",
                            task.id, task.title
                        )
                    } else {
                        format!(
                            "Task {} ({}) sat claimed past its lease on {owner}. It is requeued — reassign if {owner} is gone.",
                            task.id, task.title
                        )
                    };
                    if let Some(orchestrator) = self.find_by_role(store, "orchestrator") {
                        let _ = store.send_message(
                            SUPERVISOR_ID,
                            &orchestrator,
                            &notice,
                            KIND_SYSTEM,
                            Some(&task.id),
                            None,
                        );
                    } else {
                        actions.push(format!(
                            "%DROVER-4-LEASE: no orchestrator online to notify about {}",
                            task.id
                        ));
                    }
                    let disposition = if routed { "returned to pool" } else { "requeued" };
                    actions.push(format!(
                        "%DROVER-4-LEASE: task {} lease expired on {owner}; {disposition}",
                        task.id
                    ));
                }
            }
        }
```

- [ ] **Step 4: Run tests, verify PASS**

```
cargo test --lib return_to_pool fail_task_pools lease_expiry_pools
cargo test --lib
cargo clippy --all-targets -- -D warnings
```

Expected: the three new tests pass, the full `--lib` suite (all existing `fail_task`/task tests) stays green, and clippy is clean.

- [ ] **Step 5: cargo fmt + commit**

```
cargo fmt
git add src/store.rs src/herd.rs
git commit -m "DISP-F07: routed tasks return to the pool via return_to_pool

- store: add return_to_pool (nulls assignee, resets to queued, bumps the
  dedicated dispatch_attempts reclaim counter, emits dispatch_reclaim) and
  dispatch_attempts reader
- store: fail_task pools a routed task (assigned_to NULL) instead of bouncing
  it back to a now-loaded worker; pinned tasks keep requeue-to-self; attempts
  still increments (review count stays independent of dispatch_attempts)
- herd: lease-expiry pass routes routed tasks to return_to_pool and pinned
  tasks to requeue_task(id, None)

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 6: Dispatch mode axis

**Files:**
- Modify `src/config.rs` (insert after `declared_backlog_mode_in` ends at line 206): add `DISPATCH_MODES` const + `declared_dispatch_mode` + private `declared_dispatch_mode_in`.
- Modify `src/herd.rs` (insert `META_DISPATCH_MODE` after `META_BACKLOG_MODE` at line 35; insert `resolve_dispatch_mode` after `effective_mode` at line 175).
- Test: `src/config.rs` — new `#[cfg(test)] mod dispatch_config_tests` appended at EOF (after line 1206). `src/herd.rs` — two new `#[test]` fns inside `mod herder_tests`, appended after `mode_source_labels_are_the_words_backlog_status_prints` (line 1917).

**Interfaces:**
- Consumes (existing, exact):
  - `config::config_path(workspace: &Path) -> PathBuf` (config.rs:168) · `config::declared_backlog_mode(workspace: &Path) -> Option<String>` (config.rs:184) · `config::BACKLOG_MODES: [&str;2]` (config.rs:174) — the mirror templates.
  - `herd::ModeSource { RunOverride, ProjectConfig, Default }` (herd.rs:129), reused unchanged. · `herd::resolve_mode(store, workspace) -> (String, ModeSource)` (herd.rs:157) · `herd::META_BACKLOG_MODE: &str` (herd.rs:35) — the mirror templates.
  - `Store::get_meta(&self, key: &str) -> Result<Option<String>>` (store.rs:344) · `Store::set_meta(&self, key: &str, value: &str) -> Result<()>` (store.rs:335) · `crate::open_store(workspace: &Path) -> Result<Store>` (lib.rs:49).
- Produces (later tasks rely on these EXACT names/types):
  - `pub const config::DISPATCH_MODES: [&str; 3] = ["auto", "gated", "manual"];`
  - `pub fn config::declared_dispatch_mode(workspace: &Path) -> Option<String>`
  - `pub const herd::META_DISPATCH_MODE: &str = "dispatch_mode";`
  - `pub fn herd::resolve_dispatch_mode(store: &Store, workspace: &Path) -> (String, ModeSource)`

**Trace:** DISP-F02 (resolve dispatch mode: meta → `drover.yml` → default `auto`, independent of backlog mode) · DISP-F09 (the `META_DISPATCH_MODE` run-override key + resolver that `drover dispatch mode`/`status` consume).

---

- [ ] **Step 1: Write the failing test**

  Append this test module at the **end** of `src/config.rs` (after the final `}` at line 1206):

  ```rust
  #[cfg(test)]
  mod dispatch_config_tests {
      use super::*;

      #[test]
      fn dispatch_modes_are_the_three_shipped_words() {
          // The gated arm is dispatch-only; backlog never grew it (BACKLOG_MODES
          // stays two-valued). Locking the array guards that split.
          assert_eq!(DISPATCH_MODES, ["auto", "gated", "manual"]);
      }

      #[test]
      fn declared_dispatch_mode_reports_only_what_the_file_actually_says() {
          let dir = tempfile::tempdir().unwrap();
          std::fs::create_dir_all(dir.path().join(".drover")).unwrap();

          // No file at all — nobody declared anything.
          assert_eq!(declared_dispatch_mode(dir.path()), None);

          // A file with no dispatch stanza — still nobody declared anything.
          std::fs::write(config_path(dir.path()), "host: herdr\nteam: dev\n").unwrap();
          assert_eq!(declared_dispatch_mode(dir.path()), None);

          // Every shipped value is honoured.
          std::fs::write(config_path(dir.path()), "dispatch:\n  mode: gated\n").unwrap();
          assert_eq!(declared_dispatch_mode(dir.path()).as_deref(), Some("gated"));
          std::fs::write(config_path(dir.path()), "dispatch:\n  mode: manual\n").unwrap();
          assert_eq!(declared_dispatch_mode(dir.path()).as_deref(), Some("manual"));

          // A value drover does not ship is NOT a tier: it must fall through
          // exactly as resolve_dispatch_mode does, so "which tier spoke" and
          // "what mode is it" can never disagree.
          std::fs::write(config_path(dir.path()), "dispatch:\n  mode: turbo\n").unwrap();
          assert_eq!(declared_dispatch_mode(dir.path()), None);

          // A malformed stanza (scalar where a map is expected) is not a tier.
          std::fs::write(config_path(dir.path()), "dispatch: manual\n").unwrap();
          assert_eq!(declared_dispatch_mode(dir.path()), None);
      }

      #[test]
      fn dispatch_and_backlog_declarations_do_not_bleed_into_each_other() {
          let dir = tempfile::tempdir().unwrap();
          std::fs::create_dir_all(dir.path().join(".drover")).unwrap();

          // Only a backlog stanza → dispatch stays silent.
          std::fs::write(config_path(dir.path()), "backlog:\n  mode: manual\n").unwrap();
          assert_eq!(declared_backlog_mode(dir.path()).as_deref(), Some("manual"));
          assert_eq!(declared_dispatch_mode(dir.path()), None);

          // Only a dispatch stanza → backlog stays silent. `gated` is a valid
          // dispatch mode but NOT a backlog one, so this also proves the two
          // validators key off their own arrays.
          std::fs::write(config_path(dir.path()), "dispatch:\n  mode: gated\n").unwrap();
          assert_eq!(declared_dispatch_mode(dir.path()).as_deref(), Some("gated"));
          assert_eq!(declared_backlog_mode(dir.path()), None);

          // Both stanzas, distinct values → each reads its own.
          std::fs::write(
              config_path(dir.path()),
              "backlog:\n  mode: manual\ndispatch:\n  mode: gated\n",
          )
          .unwrap();
          assert_eq!(declared_backlog_mode(dir.path()).as_deref(), Some("manual"));
          assert_eq!(declared_dispatch_mode(dir.path()).as_deref(), Some("gated"));
      }
  }
  ```

  Append these two tests inside `mod herder_tests` in `src/herd.rs`, immediately after `mode_source_labels_are_the_words_backlog_status_prints` (i.e. before the module's final `}` at line 1918):

  ```rust
      #[test]
      fn dispatch_mode_resolves_meta_then_config_then_default() {
          let ws = tmp_workspace();
          let store = crate::open_store(ws.path()).unwrap();

          // (1) nothing declared anywhere → the built-in default (auto).
          assert_eq!(
              resolve_dispatch_mode(&store, ws.path()),
              ("auto".to_string(), ModeSource::Default)
          );

          // (2) the project-config tier. There is no `MainConfig.dispatch`
          // field — the yml key is read via a standalone probe, exactly like
          // backlog — so a hand-authored stanza is written directly, not via
          // `config::save`.
          std::fs::write(
              crate::config::config_path(ws.path()),
              "dispatch:\n  mode: manual\n",
          )
          .unwrap();
          assert_eq!(
              resolve_dispatch_mode(&store, ws.path()),
              ("manual".to_string(), ModeSource::ProjectConfig)
          );

          // (3) the per-run override beats the project config.
          store.set_meta(META_DISPATCH_MODE, "gated").unwrap();
          assert_eq!(
              resolve_dispatch_mode(&store, ws.path()),
              ("gated".to_string(), ModeSource::RunOverride)
          );

          // (4) a mode drover does not ship falls THROUGH the tier that carries
          // it: a junk meta value must never mask a valid project config.
          store.set_meta(META_DISPATCH_MODE, "turbo").unwrap();
          assert_eq!(
              resolve_dispatch_mode(&store, ws.path()),
              ("manual".to_string(), ModeSource::ProjectConfig)
          );

          // …and junk everywhere degrades to the built-in default.
          std::fs::write(
              crate::config::config_path(ws.path()),
              "dispatch:\n  mode: turbo\n",
          )
          .unwrap();
          assert_eq!(
              resolve_dispatch_mode(&store, ws.path()),
              ("auto".to_string(), ModeSource::Default)
          );
      }

      #[test]
      fn dispatch_mode_is_independent_of_backlog_mode() {
          let ws = tmp_workspace();
          let store = crate::open_store(ws.path()).unwrap();

          // Steer ONLY the backlog axis, at both tiers.
          store.set_meta(META_BACKLOG_MODE, "manual").unwrap();
          std::fs::write(
              crate::config::config_path(ws.path()),
              "backlog:\n  mode: manual\n",
          )
          .unwrap();
          // Dispatch is untouched → still the built-in default.
          assert_eq!(
              resolve_dispatch_mode(&store, ws.path()),
              ("auto".to_string(), ModeSource::Default)
          );

          // Now steer ONLY the dispatch axis via its own override key.
          store.set_meta(META_DISPATCH_MODE, "gated").unwrap();
          // Backlog resolution is unmoved by the dispatch override…
          assert_eq!(
              resolve_mode(&store, ws.path()),
              ("manual".to_string(), ModeSource::RunOverride)
          );
          // …and dispatch answers only to its own key.
          assert_eq!(
              resolve_dispatch_mode(&store, ws.path()),
              ("gated".to_string(), ModeSource::RunOverride)
          );
      }
  ```

- [ ] **Step 2: Run it, verify it FAILS** — the referenced symbols do not exist yet, so this is a compile failure:

  ```
  cargo test --lib dispatch
  ```

  Expected: `error[E0425]: cannot find value 'DISPATCH_MODES' in this scope`, `error[E0425]: cannot find function 'declared_dispatch_mode'`, `error[E0425]: cannot find value 'META_DISPATCH_MODE' in this scope`, and `error[E0425]: cannot find function 'resolve_dispatch_mode'` — the test binary does not build.

- [ ] **Step 3: Minimal implementation**

  In `src/config.rs`, immediately after `declared_backlog_mode_in` ends (line 206), add:

  ```rust
  /// The dispatch (ready→agent assignment) steering modes drover ships — a
  /// SEPARATE axis from `BACKLOG_MODES` (DISP-F02, decision 1). `gated` lives
  /// here and nowhere in the backlog list: the two transitions are orthogonal,
  /// so "auto-feed backlog + gated dispatch" is an honest combination.
  pub const DISPATCH_MODES: [&str; 3] = ["auto", "gated", "manual"];

  /// Did `.drover/drover.yml` actually DECLARE a usable dispatch mode? A
  /// byte-for-byte mirror of [`declared_backlog_mode`]: `load` fills defaults so
  /// the struct alone cannot tell "the file says auto" from "nobody spoke", and
  /// `dispatch status` (DISP-F09) has to name the tier it resolved from.
  ///
  /// A declared-but-unshipped value returns `None`, so this reader and
  /// `herd::resolve_dispatch_mode` can never disagree about whether the project
  /// tier spoke — the same one-answer-one-place discipline as backlog.
  pub fn declared_dispatch_mode(workspace: &Path) -> Option<String> {
      let content = std::fs::read_to_string(config_path(workspace)).ok()?;
      declared_dispatch_mode_in(&content)
  }

  /// The same question asked of config TEXT the caller already holds — mirrors
  /// [`declared_backlog_mode_in`]. The probe deserializes ONLY the `dispatch`
  /// stanza (serde ignores the surrounding keys), so it is wholly independent
  /// of the `backlog` block and of any future `MainConfig` field.
  fn declared_dispatch_mode_in(text: &str) -> Option<String> {
      #[derive(Deserialize)]
      struct ModeProbe {
          mode: Option<String>,
      }
      #[derive(Deserialize)]
      struct ConfigProbe {
          dispatch: Option<ModeProbe>,
      }
      let probe: ConfigProbe = serde_yaml::from_str(text).ok()?;
      let mode = probe.dispatch?.mode?;
      DISPATCH_MODES.contains(&mode.as_str()).then_some(mode)
  }
  ```

  In `src/herd.rs`, immediately after the `META_BACKLOG_MODE` declaration (line 35), add:

  ```rust
  /// Meta key holding the per-run dispatch steering override, set by
  /// `drover dispatch mode` (DISP-F09) and dropped with `herd.db` on
  /// `drover clean` — the same meta-over-config precedent as [`META_BACKLOG_MODE`].
  /// A SEPARATE key from the backlog override: the two mode axes are orthogonal
  /// (decision 1), so steering one never moves the other.
  pub const META_DISPATCH_MODE: &str = "dispatch_mode";
  ```

  In `src/herd.rs`, immediately after `effective_mode` (line 175), add:

  ```rust
  /// The dispatch-mode seam (DISP-F02): `meta` → `drover.yml` → `"auto"`, read
  /// fresh on every call so `drover dispatch mode` takes effect on the next tick
  /// with no restart — a byte-for-byte mirror of [`resolve_mode`] over the
  /// independent [`META_DISPATCH_MODE`] key and `config::DISPATCH_MODES`. A value
  /// drover does not ship falls THROUGH to the next tier rather than steering the
  /// pass into a mode with no arm. A store read error degrades to "this tier said
  /// nothing" instead of propagating: the tick must never fail (DISP-N07).
  pub fn resolve_dispatch_mode(store: &Store, workspace: &Path) -> (String, ModeSource) {
      if let Some(mode) = store
          .get_meta(META_DISPATCH_MODE)
          .ok()
          .flatten()
          .filter(|m| crate::config::DISPATCH_MODES.contains(&m.as_str()))
      {
          return (mode, ModeSource::RunOverride);
      }
      if let Some(mode) = crate::config::declared_dispatch_mode(workspace) {
          return (mode, ModeSource::ProjectConfig);
      }
      ("auto".to_string(), ModeSource::Default)
  }
  ```

- [ ] **Step 4: Run tests, verify PASS**

  ```
  cargo test --lib dispatch
  ```

  Expected: all five new tests pass — `dispatch_modes_are_the_three_shipped_words`, `declared_dispatch_mode_reports_only_what_the_file_actually_says`, `dispatch_and_backlog_declarations_do_not_bleed_into_each_other`, `dispatch_mode_resolves_meta_then_config_then_default`, `dispatch_mode_is_independent_of_backlog_mode`. Then confirm nothing else regressed and lint is clean:

  ```
  cargo test --lib && cargo clippy --all-targets -- -D warnings
  ```

- [ ] **Step 5: cargo fmt + commit**

  ```
  cargo fmt
  git add src/config.rs src/herd.rs
  git commit -m "DISP-F02: independent dispatch mode axis (meta→yml→auto)

  Add config::DISPATCH_MODES + declared_dispatch_mode (mirror of BACKLOG_MODES/
  declared_backlog_mode) and herd::META_DISPATCH_MODE + resolve_dispatch_mode
  (mirror of resolve_mode). Dispatch mode {auto,gated,manual} resolves meta
  override -> .drover/drover.yml dispatch.mode -> default auto, on its own key so
  it is orthogonal to the backlog feed mode (decision 1). Feeds DISP-F09
  dispatch mode/status.

  Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
  ```

---

### Task 7: Gate state + verbs + inbox surfacing + task-keyed latch

**Files:**
- Modify `src/store.rs` — insert gate helpers (`set_gate`/`gate_state`/`pending_gates`) after `goal_mode` (L387-391); insert `last_event_detail_for_task` right after `last_event_detail` (L412-421); add a `store_dispatch_gate_tests` module beside the existing test modules (after L1809).
- Modify `src/main.rs` — add `Gate(GateCommand)` to `Command` (after the `Backlog` variant, L120-124); add `enum GateCommand` (beside `BacklogCommand`, L347); in the pooled arm of `TaskCommand::Create`'s handler (L1282-1306), swap Task 2's `set_meta("gate:{task_id}", "required")` write for `set_gate(&task_id, "required")` (the `gate` field is **already added by Task 2 / DISP-F01** — do NOT re-declare it); dispatch arm `Command::Gate(gate) => cmd_gate(gate)` (near L497); add `cmd_gate`; rewrite `cmd_inbox` (L2462-2491) to render a pending-gates section.
- Test `src/store.rs` (`#[cfg(test)] mod store_dispatch_gate_tests`) and `tests/cli.rs` (two appended CLI tests).

**Interfaces:**
- **Consumes** —
  - From Task 1 (store.rs): `TaskRecord.target_role: Option<String>`; `Store::get_task(&self, task_id: &str) -> Result<Option<TaskRecord>>` and `map_task_row` already return the appended `target_role` column.
  - From the DISP-F01 create task (main.rs): `TaskCommand::Create` is already restructured so `to: Option<String>`, a `role: Option<String>` (`--role`) field exists, **the `gate: bool` field already exists**, and the pooled arm already writes the gate marker via `store.set_meta(&format!("gate:{task_id}"), "required")`. This task does **not** re-declare the field or the write; it **swaps** that single `set_meta` line for `store.set_gate(&task_id, "required")` (observationally identical — `set_gate("required")` writes the marker silently), so the create-time write routes through the new helper. Pinned `--gate` still bails (Task 2), per DISP-N06/decision 9: only pooled tasks can be gated.
  - Existing: `Store::set_meta/get_meta` (store.rs:335/344), `Store::log_event(kind, Option<&str> agent, Option<&str> task_id, Option<&str> detail)` (store.rs:395), `Store::recent_events(limit)` (store.rs:434), `Store::questions_for_supervisor()` (store.rs:958), `drover::open_store`/`find_workspace`, `fmt_ago`, `now_ms`, clap `Subcommand`.
- **Produces** (later tasks rely on these exact names) —
  - `pub fn Store::set_gate(&self, task_id: &str, state: &str) -> Result<()>`
  - `pub fn Store::gate_state(&self, task_id: &str) -> Result<Option<String>>`
  - `pub fn Store::pending_gates(&self) -> Result<Vec<TaskRecord>>`
  - `pub fn Store::last_event_detail_for_task(&self, kind: &str, task_id: &str) -> Result<Option<String>>` — the task-keyed "surface once" latch the `dispatch_pass` task (DISP-F06 `gate_pending`, DISP-F08 `dispatch_strand`) dedups on.
  - CLI: `drover gate approve|hold <id>`; `task create … --gate`.
  - Event kinds emitted: `gate_approved`, `gate_held`.

**Trace:** DISP-F06 (gate flag → `required` at create, `gate approve`/`hold` verbs, inbox surfacing) and the task-keyed `last_event_detail_for_task` latch that DISP-F06/DISP-F08 consume.

---

- [ ] **Step 1: Write the failing tests**

  Append this module to `src/store.rs` (beside `store_backlog_scope_tests`/`task_dep_tests`):

  ```rust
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
          let t = s.create_task("orchestrator", "w1", "deploy", "b", 1).unwrap();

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
          assert_eq!(kind_count(&s, "gate_approved"), 1, "re-approve must not re-emit");
      }

      #[test]
      fn hold_sets_held_and_emits_gate_held() {
          let s = gate_env();
          let t = s.create_task("orchestrator", "w1", "deploy", "b", 1).unwrap();
          s.set_gate(&t, "required").unwrap();
          s.set_gate(&t, "held").unwrap();
          assert_eq!(s.gate_state(&t).unwrap().as_deref(), Some("held"));
          assert_eq!(kind_count(&s, "gate_held"), 1);
      }

      #[test]
      fn pending_gates_lists_only_required_tasks() {
          let s = gate_env();
          let a = s.create_task("orchestrator", "w1", "gated", "b", 1).unwrap();
          let b = s.create_task("orchestrator", "w1", "cleared", "b", 1).unwrap();
          let c = s.create_task("orchestrator", "w1", "ungated", "b", 1).unwrap();
          s.set_gate(&a, "required").unwrap();
          s.set_gate(&b, "required").unwrap();
          s.set_gate(&b, "approved").unwrap(); // no longer pending
          // c is never flagged.
          let pending: Vec<String> =
              s.pending_gates().unwrap().into_iter().map(|t| t.id).collect();
          assert_eq!(pending, vec![a.clone()], "only the still-required gate");
          assert!(!pending.contains(&b), "approved gate is not pending");
          assert!(!pending.contains(&c), "ungated task is not pending");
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
              s.last_event_detail_for_task("gate_pending", "t-aaa").unwrap(),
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
  ```

  Append these two CLI tests to `tests/cli.rs` (they reuse the file's `drover`, `init_workspace`, `join` helpers and `predicate`):

  ```rust
  #[test]
  fn gate_flag_marks_task_and_inbox_surfaces_it() {
      let tmp = tempfile::tempdir().unwrap();
      init_workspace(tmp.path());
      join(tmp.path(), "manager", "manager");
      join(tmp.path(), "worker-1", "worker");

      // `--gate` at create flags the task; the operator inbox lists it.
      let out = drover(tmp.path())
          .args([
              "task", "create", "manager", "--role", "coder", "--title", "deploy", "--gate",
          ])
          .output()
          .unwrap();
      assert!(
          out.status.success(),
          "create failed: {}",
          String::from_utf8_lossy(&out.stderr)
      );
      let stdout = String::from_utf8_lossy(&out.stdout).to_string();
      let task_id = stdout
          .split_whitespace()
          .find(|w| w.starts_with("t-"))
          .expect("task id in output")
          .to_string();

      let inbox = drover(tmp.path()).args(["inbox"]).output().unwrap();
      let text = String::from_utf8_lossy(&inbox.stdout).to_string();
      assert!(text.contains("GATES PENDING"), "no gates section: {text}");
      assert!(text.contains(&task_id), "gate task id missing: {text}");

      // Approving clears it from the pending surface.
      drover(tmp.path())
          .args(["gate", "approve", &task_id])
          .assert()
          .success()
          .stdout(predicate::str::contains("Gate approved"));
      let inbox = drover(tmp.path()).args(["inbox"]).output().unwrap();
      let text = String::from_utf8_lossy(&inbox.stdout).to_string();
      assert!(
          !text.contains("GATES PENDING"),
          "gate still pending after approve: {text}"
      );
  }

  #[test]
  fn gate_hold_withholds_until_reapproved() {
      let tmp = tempfile::tempdir().unwrap();
      init_workspace(tmp.path());
      join(tmp.path(), "manager", "manager");
      join(tmp.path(), "worker-1", "worker");

      let out = drover(tmp.path())
          .args([
              "task", "create", "manager", "--role", "coder", "--title", "deploy", "--gate",
          ])
          .output()
          .unwrap();
      assert!(out.status.success());
      let stdout = String::from_utf8_lossy(&out.stdout).to_string();
      let task_id = stdout
          .split_whitespace()
          .find(|w| w.starts_with("t-"))
          .expect("task id in output")
          .to_string();

      drover(tmp.path())
          .args(["gate", "hold", &task_id])
          .assert()
          .success()
          .stdout(predicate::str::contains("Gate held"));

      // `held` ≠ `required`, so it drops off the pending-gate inbox surface.
      let inbox = drover(tmp.path()).args(["inbox"]).output().unwrap();
      let text = String::from_utf8_lossy(&inbox.stdout).to_string();
      assert!(!text.contains(&task_id), "held gate still shown: {text}");
  }
  ```

- [ ] **Step 2: Run it, verify it FAILS**

  ```
  cargo test --lib store_dispatch_gate_tests
  cargo test --test cli gate_
  ```
  Expected: the lib run fails to compile with `E0599: no method named set_gate / gate_state / pending_gates / last_event_detail_for_task found for struct Store`; the CLI run fails because the `gate` subcommand is unrecognized (`gate approve` → `unrecognized subcommand`, a non-zero exit → `assert().success()` panics) and `drover inbox` does not yet render a `GATES PENDING` section (the `contains("GATES PENDING")` assertion fails). Note `--gate` at create is **already accepted** (Task 2/DISP-F01), so the pooled create itself succeeds — the RED is the missing gate verbs + inbox section, not the create.

- [ ] **Step 3: Minimal implementation**

  **`src/store.rs`** — insert the gate helpers immediately after `goal_mode` (L391), before the `// --- events ---` comment:

  ```rust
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
              stmt.query_map([], |row| row.get::<_, String>(0))?
                  .collect::<Result<Vec<_>, _>>()?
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
  ```

  Insert the task-keyed latch directly after `last_event_detail` (after L421):

  ```rust
      /// The task-keyed twin of `last_event_detail`: the latest `detail` logged
      /// for `kind` on `task_id`. The `gate_pending` (DISP-F06) and
      /// `dispatch_strand` (DISP-F08) "surface once" latches key on the task,
      /// because a pooled task has no `agent` for the agent-keyed
      /// `last_event_detail` to match on.
      pub fn last_event_detail_for_task(
          &self,
          kind: &str,
          task_id: &str,
      ) -> Result<Option<String>> {
          let mut stmt = self.conn.prepare(
              "SELECT detail FROM events WHERE kind = ?1 AND task_id = ?2 ORDER BY id DESC LIMIT 1",
          )?;
          let mut rows = stmt.query(params![kind, task_id])?;
          match rows.next()? {
              Some(row) => Ok(row.get(0)?),
              None => Ok(None),
          }
      }
  ```

  **`src/main.rs`** — add the `Gate` variant to `Command` (right after the `Backlog { … }` variant, L124):

  ```rust
      /// Approve or hold a dispatch gate (gated mode)
      #[command(subcommand)]
      Gate(GateCommand),
  ```

  Add the `GateCommand` enum beside `BacklogCommand` (after L347):

  ```rust
  #[derive(Subcommand)]
  enum GateCommand {
      /// Approve a gated task so dispatch resumes on the next tick
      Approve { task_id: String },
      /// Withhold a gated task until it is re-approved
      Hold { task_id: String },
  }
  ```

  Add the dispatch arm beside the other subcommand arms (after `Command::Backlog { cmd } => cmd_backlog(cmd),`, L497):

  ```rust
          Command::Gate(gate) => cmd_gate(gate),
  ```

  Add the `cmd_gate` handler (place it directly before `cmd_inbox`):

  ```rust
  fn cmd_gate(cmd: GateCommand) -> Result<()> {
      let workspace = drover::find_workspace()?;
      let store = drover::open_store(&workspace)?;
      match cmd {
          GateCommand::Approve { task_id } => {
              store.set_gate(&task_id, "approved")?;
              println!("Gate approved for {task_id} — dispatches on the next tick.");
              Ok(())
          }
          GateCommand::Hold { task_id } => {
              store.set_gate(&task_id, "held")?;
              println!("Gate held for {task_id} — withheld until re-approved.");
              Ok(())
          }
      }
  }
  ```

  Wire `--gate` into create — **reconcile with Task 2, do NOT re-add anything.** Task 2 (DISP-F01) already (a) declared the `gate: bool` field on `TaskCommand::Create`, (b) destructures `gate` in the handler, and (c) in the **pooled** arm writes the marker with `set_meta` when `gate` is set. Make exactly ONE change — in that pooled arm, replace

  ```rust
              if gate {
                  store.set_meta(&format!("gate:{task_id}"), "required")?;
              }
  ```

  with the new helper (observationally identical — `set_gate("required")` writes the marker silently, no event):

  ```rust
              if gate {
                  store.set_gate(&task_id, "required")?;
              }
  ```

  Do NOT re-declare the `gate` field (E0124 duplicate) and do NOT touch the pinned arm — it correctly bails on `--gate` per DISP-N06 / decision 9 (only pooled tasks can be gated).

  Replace `cmd_inbox` (L2462-2491) so it renders a pending-gates section alongside questions. The `--json` branch stays questions-only (the `inbox --json` JSONL contract and its existing 2-line test are unchanged):

  ```rust
  fn cmd_inbox(json: bool) -> Result<()> {
      let workspace = drover::find_workspace()?;
      let store = drover::open_store(&workspace)?;
      let questions = store.questions_for_supervisor()?;
      if json {
          // JSONL, one object per line — the `task list --json` convention.
          // Gates are a human-readable surface only; the JSON stays questions-only.
          for question in &questions {
              println!("{}", serde_json::to_string(question)?);
          }
          return Ok(());
      }
      let gates = store.pending_gates()?;
      if questions.is_empty() && gates.is_empty() {
          println!("No open questions.");
          return Ok(());
      }
      let now = now_ms();
      if !questions.is_empty() {
          println!("OPEN QUESTIONS  (answer: drover reply <id> \"<text>\")");
          for question in &questions {
              println!(
                  "\n  #{} from {} ({} ago)",
                  question.id,
                  question.from_agent,
                  fmt_ago(question.created_at, now)
              );
              for line in question.content.lines() {
                  println!("    {line}");
              }
          }
      }
      if !gates.is_empty() {
          if !questions.is_empty() {
              println!();
          }
          println!("GATES PENDING  (approve: drover gate approve <id>)");
          for gate in &gates {
              println!("\n  {}  {}", gate.id, gate.title);
          }
      }
      Ok(())
  }
  ```

- [ ] **Step 4: Run tests, verify PASS**

  ```
  cargo test --lib store_dispatch_gate_tests
  cargo test --test cli gate_
  cargo test --test cli inbox_lists_only_unanswered_questions_for_the_supervisor
  cargo clippy --all-targets -- -D warnings
  ```
  All green; the existing `inbox_lists_only_unanswered_questions_for_the_supervisor` (which asserts `inbox --json` is exactly two lines) stays passing.

- [ ] **Step 5: cargo fmt + commit**

  ```
  cargo fmt
  git add src/store.rs src/main.rs tests/cli.rs
  git commit -m "DISP-F06: gate state, approve/hold verbs, inbox surfacing, task-keyed latch

  Add Store::set_gate/gate_state/pending_gates (meta gate:<id> ∈
  required/approved/held; approved/held emit audit events, required set
  silently, re-approve idempotent) and last_event_detail_for_task — the
  task-keyed dedup latch DISP-F06/F08 need since a pooled task has no agent.
  Wire drover gate approve|hold, task create --gate → required, and render a
  GATES PENDING section in drover inbox alongside open questions.

  Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
  ```

---

### Task 8: `dispatch_pass` + `pick_agent` + `dispatch_disposition` + tick wiring

**Files:**
- Modify `src/herd.rs`:14 (extend the `store` import with `AgentRecord`, `TaskRecord`)
- Modify `src/herd.rs`:443 (insert `surface_once`, `pick_agent`, `DispatchDisposition`, `dispatch_disposition` after the `latch` helper)
- Modify `src/herd.rs`:446-459 (add `Policy.max_dispatch_attempts`), :461-472 (`Default for Policy`), :521-528 (`Herder::new` Policy build)
- Modify `src/herd.rs`:669-671 (insert tick step 2b `actions.extend(self.dispatch_pass(store));`)
- Modify `src/herd.rs`:~882 (add the `dispatch_pass` method to `impl Herder`, right after `momentum_pass`)
- Test: `src/herd.rs` `#[cfg(test)] mod herder_tests` (append the seven tests below, ~:1917)

**Interfaces:**
- **Consumes** (earlier tasks / contract):
  - `Store::dispatchable_tasks(&self) -> Result<Vec<TaskRecord>>` · `Store::idle_agents(&self, stale_after_ms: i64) -> Result<Vec<AgentRecord>>` · `Store::dispatch_ready(&self, task_id: &str, agent_id: &str) -> Result<bool>` · `Store::return_to_pool(&self, task_id: &str) -> Result<()>` · `Store::dispatch_attempts(&self, task_id: &str) -> Result<i64>` · `Store::gate_state(&self, task_id: &str) -> Result<Option<String>>` · `Store::last_event_detail_for_task(&self, kind: &str, task_id: &str) -> Result<Option<String>>`
  - `Store::set_gate(&self, task_id: &str, state: &str) -> Result<()>` · `Store::create_pooled_task_with_deps(&self, created_by: &str, target_role: &str, title: &str, body: &str, priority: i64, deps: &[String]) -> Result<String>` (tests)
  - `herd::resolve_dispatch_mode(store: &Store, workspace: &Path) -> (String, ModeSource)` · `pub const herd::META_DISPATCH_MODE: &str` (tests)
  - `TaskRecord.target_role: Option<String>` (Task 1) · `pub struct AgentRecord { id, role, last_seen, status, .. }` (`store.rs:27`)
  - existing: `Store::stale_agents`, `Store::list_tasks(assigned_to, status)` (`store.rs:1200`), `Store::log_event`, `Store::send_message`, `Store::recent_events`, `roles::canonical_role` (`roles.rs:7`), `Herder::find_by_role` (`herd.rs:760`), `SUPERVISOR_ID`, `KIND_SYSTEM`, the `latch` helper (`herd.rs:437`)
- **Produces** (later tasks rely on):
  - `Herder::dispatch_pass(&self, store: &Store) -> Vec<String>` — the tick pass; the DISP-F10 momentum task (later) runs after it in the same tick
  - `fn pick_agent(task: &TaskRecord, idle: &mut Vec<AgentRecord>) -> Option<AgentRecord>` (pure)
  - `enum DispatchDisposition { Auto, Gated, Skip }` · `fn dispatch_disposition(task: &TaskRecord, mode: &str, store: &Store) -> DispatchDisposition` (pure)
  - `fn surface_once(store: &Store, kind: &str, task_id: &str, sig: &str) -> bool` (task-keyed event latch)
  - `Policy.max_dispatch_attempts: i64` (default 5)

**Trace:** DISP-F03, DISP-F06, DISP-F08, DISP-N06 (plus the dispatch-pass reclaim/park wiring of DISP-F07).

---

- [ ] **Step 1: Write the failing tests** — append to `mod herder_tests` in `src/herd.rs`. These reuse the module's `tmp_store()` helper (`herd.rs:1561`) and the `register_agent_unique`/`create_pooled_task_with_deps` idioms.

```rust
    /// A store with an orchestrator (task creator + ping target) and the
    /// dispatch mode pinned via the run-override meta, so these tests never
    /// depend on a stray /tmp/.drover/drover.yml.
    fn dispatch_fixture(mode: &str) -> crate::store::Store {
        let store = tmp_store();
        store
            .register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        store.set_meta(META_DISPATCH_MODE, mode).unwrap();
        store
    }

    #[test]
    fn auto_dispatches_ready_pooled_task_to_role_matched_idle_agent() {
        let store = dispatch_fixture("auto");
        store
            .register_agent_unique("coder-1", Some("coder"), None, None)
            .unwrap();
        let task = store
            .create_pooled_task_with_deps("orchestrator", "coder", "build", "b", 1, &[])
            .unwrap();
        let herder = Herder::new(std::path::Path::new("/tmp"), None);

        let actions = herder.dispatch_pass(&store);

        assert_eq!(
            store.get_task(&task).unwrap().unwrap().assigned_to.as_deref(),
            Some("coder-1"),
            "ready pooled task must be assigned to the idle coder: {actions:?}"
        );
        assert!(
            actions
                .iter()
                .any(|a| a.contains("dispatched") && a.contains("coder-1")),
            "{actions:?}"
        );
        let dispatches = store
            .recent_events(50)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == "task_dispatch")
            .count();
        assert_eq!(dispatches, 1, "exactly one task_dispatch event");
    }

    #[test]
    fn gated_withholds_required_task_and_emits_one_gate_pending() {
        let store = dispatch_fixture("gated");
        store
            .register_agent_unique("coder-1", Some("coder"), None, None)
            .unwrap();
        let task = store
            .create_pooled_task_with_deps("orchestrator", "coder", "deploy", "b", 1, &[])
            .unwrap();
        store.set_gate(&task, "required").unwrap();
        let herder = Herder::new(std::path::Path::new("/tmp"), None);

        // Two ticks: the gate holds across both and surfaces exactly once.
        let _ = herder.dispatch_pass(&store);
        let _ = herder.dispatch_pass(&store);

        assert!(
            store.get_task(&task).unwrap().unwrap().assigned_to.is_none(),
            "a gated `required` task must NOT be dispatched"
        );
        let pendings = store
            .recent_events(50)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == "gate_pending")
            .count();
        assert_eq!(pendings, 1, "gate_pending surfaces once per unresolved gate");
    }

    #[test]
    fn ready_pooled_task_with_no_idle_role_match_strands_once() {
        let store = dispatch_fixture("auto");
        // A reviewer is idle, but the task wants a coder — no match.
        store
            .register_agent_unique("reviewer-1", Some("reviewer"), None, None)
            .unwrap();
        let task = store
            .create_pooled_task_with_deps("orchestrator", "coder", "build", "b", 1, &[])
            .unwrap();
        let herder = Herder::new(std::path::Path::new("/tmp"), None);

        let first = herder.dispatch_pass(&store);
        let second = herder.dispatch_pass(&store);

        assert!(
            store.get_task(&task).unwrap().unwrap().assigned_to.is_none(),
            "an unroutable task stays pooled"
        );
        assert!(
            first
                .iter()
                .any(|a| a.contains("%DROVER-4-DISPATCH") && a.contains("coder")),
            "first tick names the missing role: {first:?}"
        );
        assert!(
            !second.iter().any(|a| a.contains("no idle")),
            "strand is deduped on the second tick: {second:?}"
        );
        let strands = store
            .recent_events(50)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == "dispatch_strand")
            .count();
        assert_eq!(strands, 1, "dispatch_strand surfaces once per unresolved strand");
    }

    #[test]
    fn manual_mode_is_a_noop() {
        let store = dispatch_fixture("manual");
        store
            .register_agent_unique("coder-1", Some("coder"), None, None)
            .unwrap();
        let task = store
            .create_pooled_task_with_deps("orchestrator", "coder", "build", "b", 1, &[])
            .unwrap();
        let herder = Herder::new(std::path::Path::new("/tmp"), None);

        let actions = herder.dispatch_pass(&store);

        assert!(actions.is_empty(), "manual dispatch is a no-op: {actions:?}");
        assert!(
            store.get_task(&task).unwrap().unwrap().assigned_to.is_none(),
            "manual mode must not assign a pooled task"
        );
        assert_eq!(
            store
                .recent_events(50)
                .unwrap()
                .into_iter()
                .filter(|e| e.kind == "task_dispatch")
                .count(),
            0,
            "manual mode writes nothing"
        );
    }

    #[test]
    fn at_most_one_assignment_per_agent_per_tick() {
        let store = dispatch_fixture("auto");
        store
            .register_agent_unique("coder-1", Some("coder"), None, None)
            .unwrap();
        let t1 = store
            .create_pooled_task_with_deps("orchestrator", "coder", "one", "b", 1, &[])
            .unwrap();
        let t2 = store
            .create_pooled_task_with_deps("orchestrator", "coder", "two", "b", 1, &[])
            .unwrap();
        let herder = Herder::new(std::path::Path::new("/tmp"), None);

        let _ = herder.dispatch_pass(&store);

        let a1 = store.get_task(&t1).unwrap().unwrap().assigned_to;
        let a2 = store.get_task(&t2).unwrap().unwrap().assigned_to;
        let slots = [a1.as_deref(), a2.as_deref()];
        let assigned = slots.iter().filter(|a| **a == Some("coder-1")).count();
        let pooled = slots.iter().filter(|a| a.is_none()).count();
        assert_eq!(assigned, 1, "the one idle coder takes exactly one task this tick");
        assert_eq!(pooled, 1, "the other stays pooled for a later tick");
    }

    #[test]
    fn reclaims_routed_task_from_a_stale_assignee() {
        let store = dispatch_fixture("auto");
        store
            .register_agent_unique("coder-1", Some("coder"), None, None)
            .unwrap();
        let task = store
            .create_pooled_task_with_deps("orchestrator", "coder", "build", "b", 1, &[])
            .unwrap();
        // Assign it, then treat every agent as stale so the assignee is unreachable.
        assert!(store.dispatch_ready(&task, "coder-1").unwrap());
        let mut herder = Herder::new(std::path::Path::new("/tmp"), None);
        herder.policy.stale_after_ms = -1; // now - last_seen >= -1 ⇒ everyone stale

        let actions = herder.dispatch_pass(&store);

        assert!(
            store.get_task(&task).unwrap().unwrap().assigned_to.is_none(),
            "a routed task with a stale assignee returns to the pool: {actions:?}"
        );
        assert_eq!(
            store.dispatch_attempts(&task).unwrap(),
            1,
            "reclaim bumps the dispatch-cycle counter once"
        );
        assert!(
            store
                .recent_events(50)
                .unwrap()
                .iter()
                .any(|e| e.kind == "dispatch_reclaim"),
            "reclaim logs a dispatch_reclaim event"
        );
    }

    #[test]
    fn parks_a_task_once_past_max_dispatch_attempts() {
        let store = dispatch_fixture("auto");
        store
            .register_agent_unique("coder-1", Some("coder"), None, None)
            .unwrap();
        let task = store
            .create_pooled_task_with_deps("orchestrator", "coder", "build", "b", 1, &[])
            .unwrap();
        assert!(store.dispatch_ready(&task, "coder-1").unwrap());
        let mut herder = Herder::new(std::path::Path::new("/tmp"), None);
        herder.policy.stale_after_ms = -1; // assignee is stale
        herder.policy.max_dispatch_attempts = 0; // already at the park threshold

        let first = herder.dispatch_pass(&store);
        let second = herder.dispatch_pass(&store);

        // Parked, NOT reclaimed: the assignment stays, the counter is untouched,
        // and the park is announced exactly once.
        assert_eq!(
            store.get_task(&task).unwrap().unwrap().assigned_to.as_deref(),
            Some("coder-1"),
            "a parked task is not returned to the pool"
        );
        assert_eq!(
            store.dispatch_attempts(&task).unwrap(),
            0,
            "parking never bumps the counter"
        );
        assert!(first.iter().any(|a| a.contains("parked")), "{first:?}");
        assert!(
            !second.iter().any(|a| a.contains("parked")),
            "park is announced once: {second:?}"
        );
        assert_eq!(
            store
                .recent_events(50)
                .unwrap()
                .into_iter()
                .filter(|e| e.kind == "dispatch_parked")
                .count(),
            1,
            "dispatch_parked fires once"
        );
    }

    /// DISP-F06 decision 3b (pre-flight grounding fix N3): an *approved* gate
    /// persists across a reclaim — a routed gated task that was approved,
    /// dispatched, then returned to the pool (stale assignee) re-dispatches
    /// WITHOUT re-gating, and its gate stays `approved` (you approved the work,
    /// not the worker). `return_to_pool` never touches `meta[gate:<id>]`, so this
    /// is correct-by-construction; this test is the regression guard the spec's
    /// DISP-F06 testing strategy enumerates. (Adapt the freshness-reset helper
    /// calls to the module's actual fixtures if signatures differ — the three
    /// load-bearing assertions are the invariant.)
    #[test]
    fn approved_gate_persists_across_reclaim() {
        let store = dispatch_fixture("gated");
        store
            .register_agent_unique("coder-1", Some("coder"), None, None)
            .unwrap();
        let task = store
            .create_pooled_task_with_deps("orchestrator", "coder", "deploy", "b", 1, &[])
            .unwrap();
        store.set_gate(&task, "required").unwrap();
        store.set_gate(&task, "approved").unwrap();

        let mut herder = Herder::new(std::path::Path::new("/tmp"), None);
        // An approved gate dispatches even in gated mode.
        let _ = herder.dispatch_pass(&store);
        assert_eq!(
            store.get_task(&task).unwrap().unwrap().assigned_to.as_deref(),
            Some("coder-1"),
            "an approved gate dispatches in gated mode"
        );

        // Assignee goes stale → the still-queued routed task returns to the pool.
        herder.policy.stale_after_ms = -1;
        let _ = herder.dispatch_pass(&store);
        assert!(
            store.get_task(&task).unwrap().unwrap().assigned_to.is_none(),
            "a stale assignee returns the routed task to the pool"
        );
        assert_eq!(
            store.gate_state(&task).unwrap().as_deref(),
            Some("approved"),
            "the approval survives the reclaim — never reset to required"
        );

        // Fresh coder again → re-dispatches WITHOUT re-withholding (decision 3b).
        herder.policy.stale_after_ms = 60_000;
        store.touch_agent("coder-1").unwrap();
        let _ = herder.dispatch_pass(&store);
        assert_eq!(
            store.get_task(&task).unwrap().unwrap().assigned_to.as_deref(),
            Some("coder-1"),
            "an already-approved gate does not re-gate after a reclaim"
        );
    }
```

- [ ] **Step 2: Run it, verify it FAILS** — `cargo test --lib herder_tests` fails to **compile**: `error[E0599]: no method named 'dispatch_pass' found for struct 'Herder'`, `cannot find function 'pick_agent'`/`'dispatch_disposition'`, `cannot find value 'DispatchDisposition'`, and `no field 'max_dispatch_attempts' on type 'Policy'` (in the two `.policy.max_dispatch_attempts` writes). Zero of the eight new tests run (seven original + the N3 `approved_gate_persists_across_reclaim` regression guard).

- [ ] **Step 3: Minimal implementation** — in `src/herd.rs`.

First extend the import at line 14:

```rust
use crate::store::{AgentRecord, Store, TaskRecord, KIND_NUDGE, KIND_SYSTEM};
```

Add `max_dispatch_attempts` to `Policy` (after `momentum_cooldown_ms`, `herd.rs:458`):

```rust
    /// Minimum gap between momentum nudges (queue-unclaimed / review-bottleneck) sent to the same role.
    pub momentum_cooldown_ms: i64,
    /// A routed task returned to the pool this many times without completing is
    /// PARKED (logged once, orchestrator pinged) instead of cycled forever
    /// through the herd — poison protection on the dedicated
    /// `dispatch_attempts` counter, never review's `attempts` (DISP-F07).
    pub max_dispatch_attempts: i64,
```

Add it to `Default for Policy` (after `momentum_cooldown_ms: 300_000,`):

```rust
            momentum_cooldown_ms: 300_000,
            max_dispatch_attempts: 5,
```

Add it to the `Herder::new` Policy build (after `momentum_cooldown_ms: cfg.momentum_cooldown_s * 1000,`, `herd.rs:527`) — hardcoded, no config knob in the first cut (YAGNI):

```rust
                momentum_cooldown_ms: cfg.momentum_cooldown_s * 1000,
                max_dispatch_attempts: 5,
```

Insert the pure seams + the task-keyed latch immediately after the `latch` fn (after `herd.rs:443`):

```rust
/// Emit a task-keyed chronicle event at most once per distinct `sig` — the
/// event-log analogue of [`latch`], keyed on `(kind, task_id)` instead of meta
/// because a pooled task has no agent for the agent-keyed `last_event_detail`
/// (`store.rs:412`) to key on (DISP-F06 / DISP-F08). Returns `true` when this
/// call actually emitted (so the caller pushes its action line), `false` when
/// `sig` is already the latest detail for that kind+task. Best-effort: a read
/// error emits, the safe (noisy, never silent) direction.
fn surface_once(store: &Store, kind: &str, task_id: &str, sig: &str) -> bool {
    if store
        .last_event_detail_for_task(kind, task_id)
        .ok()
        .flatten()
        .as_deref()
        == Some(sig)
    {
        return false;
    }
    let _ = store.log_event(kind, None, Some(task_id), Some(sig));
    true
}

/// Pure routing seam (locked decision 3): return the FIRST idle agent whose
/// `canonical_role` matches the task's `target_role`, removing it from `idle`
/// so one agent takes at most one assignment per tick (DISP-F03). Never an
/// orchestrator-role agent (decision 9) — a pooled task routes only to an agent
/// that will `claim` it, and the orchestrator never claims. A richer policy
/// (least-loaded, affinity, skills) is a later refinement of this body alone.
fn pick_agent(task: &TaskRecord, idle: &mut Vec<AgentRecord>) -> Option<AgentRecord> {
    let want = crate::roles::canonical_role(task.target_role.as_deref()?);
    if want == "orchestrator" {
        return None;
    }
    let pos = idle
        .iter()
        .position(|a| crate::roles::canonical_role(&a.role) == want)?;
    Some(idle.remove(pos))
}

/// How the dispatch pass should treat one ready pooled task under the resolved
/// mode (DISP-F06). Pure — no writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DispatchDisposition {
    /// Assign it now (auto, or gated with no unmet gate).
    Auto,
    /// Withhold it and surface the pending gate (gated + `required`).
    Gated,
    /// Do nothing (manual mode, or an operator `hold`).
    Skip,
}

/// Pure gate predicate: `manual` never dispatches; a `held` gate is withheld in
/// EVERY mode (an operator's explicit stop); a `required` gate is withheld only
/// in `gated` (auto treats the `--gate` flag as advisory — decision 3b);
/// everything else auto-dispatches.
fn dispatch_disposition(task: &TaskRecord, mode: &str, store: &Store) -> DispatchDisposition {
    if mode == "manual" {
        return DispatchDisposition::Skip;
    }
    let gate = store.gate_state(&task.id).ok().flatten();
    if gate.as_deref() == Some("held") {
        return DispatchDisposition::Skip;
    }
    if mode == "gated" && gate.as_deref() == Some("required") {
        return DispatchDisposition::Gated;
    }
    DispatchDisposition::Auto
}
```

Wire the pass into `tick`, between the stale-agent block and the settle block (after `herd.rs:669`, before the `// 3. All tasks settled` comment):

```rust
        // 2b. Auto-dispatch (DISP-F03/F06/F07/F08): reclaim routed tasks whose
        //     assignee went stale before claiming, then assign ready pooled
        //     tasks to idle role-matched agents. Placed after the stale-agent
        //     pass so a just-known-stale assignee is reclaimed this tick, and
        //     before momentum so momentum sees post-dispatch state.
        actions.extend(self.dispatch_pass(store));
```

Add the `dispatch_pass` method to `impl Herder`, right after `momentum_pass` (after `herd.rs:882`):

```rust
    /// Tick step 2b (DISP-F03/F06/F07/F08): drover's own scheduler. In `auto`
    /// or `gated` dispatch mode it (1) reclaims a routed task whose assignee
    /// went stale before claiming and (2) assigns every ready pooled task to an
    /// idle role-matched agent — one per agent per tick, withholding
    /// gate-flagged tasks in `gated` and surfacing anything it cannot place. In
    /// `manual` it is a no-op, exactly v0.10.0 (DISP-N06: inert until a task is
    /// pooled). Every store error degrades to one action line; this never
    /// returns `Err` and never fails the tick (DISP-N07).
    fn dispatch_pass(&self, store: &Store) -> Vec<String> {
        let mut actions = Vec::new();
        let mode = resolve_dispatch_mode(store, &self.workspace).0;
        if mode == "manual" {
            return actions;
        }

        // (1) Reclaim: a routed task still `queued` (assigned but not yet
        //     claimed — no lease exists, so lease-expiry cannot see it) whose
        //     assignee has gone stale returns to the pool for a live agent next
        //     tick (DISP-F07 assign→claim gap; UC-3). Past max_dispatch_attempts
        //     it is parked once instead of re-cycled (no auto-cancel).
        let stale_ids: Vec<String> = store
            .stale_agents(self.policy.stale_after_ms)
            .unwrap_or_default()
            .into_iter()
            .map(|a| a.id)
            .collect();
        for task in store.list_tasks(None, Some("queued")).unwrap_or_default() {
            if task.target_role.is_none() {
                continue; // pinned — the dispatcher never touches it (DISP-N01).
            }
            let Some(assignee) = task.assigned_to.as_deref() else {
                continue; // already pooled — the match step below handles it.
            };
            if !stale_ids.iter().any(|id| id == assignee) {
                continue; // assignee is alive; leave its claim window open.
            }
            let attempts = store.dispatch_attempts(&task.id).unwrap_or(0);
            if attempts >= self.policy.max_dispatch_attempts {
                if surface_once(store, "dispatch_parked", &task.id, "parked") {
                    if let Some(orch) = self.find_by_role(store, "orchestrator") {
                        let _ = store.send_message(
                            SUPERVISOR_ID,
                            &orch,
                            &format!(
                                "Task {} ({}) cycled the herd {attempts} times without completing — parked. Reassign by hand or cancel it.",
                                task.id, task.title
                            ),
                            KIND_SYSTEM,
                            Some(&task.id),
                            None,
                        );
                    }
                    actions.push(format!(
                        "%DROVER-3-DISPATCH: task {} parked after {attempts} dispatch attempts",
                        task.id
                    ));
                }
                continue;
            }
            match store.return_to_pool(&task.id) {
                Ok(()) => actions.push(format!(
                    "%DROVER-5-DISPATCH: reclaimed {} from stale {assignee} — returned to pool",
                    task.id
                )),
                Err(e) => {
                    actions.push(format!("%DROVER-4-DISPATCH: could not reclaim {} ({e})", task.id))
                }
            }
        }

        // (2) Match: ready pooled tasks × idle role-matched agents, in
        //     priority-then-age order, one assignment per agent per tick.
        let mut idle = store
            .idle_agents(self.policy.stale_after_ms)
            .unwrap_or_default();
        for task in store.dispatchable_tasks().unwrap_or_default() {
            match dispatch_disposition(&task, &mode, store) {
                DispatchDisposition::Skip => {}
                DispatchDisposition::Gated => {
                    if surface_once(store, "gate_pending", &task.id, "required") {
                        actions.push(format!(
                            "%DROVER-5-GATE: {} is gated — approve with `drover gate approve {}`",
                            task.id, task.id
                        ));
                    }
                }
                DispatchDisposition::Auto => match pick_agent(&task, &mut idle) {
                    Some(agent) => match store.dispatch_ready(&task.id, &agent.id) {
                        Ok(true) => actions.push(format!(
                            "%DROVER-5-DISPATCH: dispatched {} to {}",
                            task.id, agent.id
                        )),
                        // Lost race: the guarded UPDATE wrote nothing. The agent
                        // is left consumed for this tick (WIP=1); a later tick
                        // retries the still-pooled task.
                        Ok(false) => {}
                        Err(e) => actions.push(format!(
                            "%DROVER-4-DISPATCH: could not assign {} to {} ({e})",
                            task.id, agent.id
                        )),
                    },
                    None => {
                        let role = task.target_role.as_deref().unwrap_or("");
                        let attempts = store.dispatch_attempts(&task.id).unwrap_or(0);
                        // Sig carries the dispatch generation so a re-strand
                        // after a reclaim (attempts bumped) re-fires, while a
                        // repeat strand in the same generation stays quiet.
                        let sig = format!("{role}#{attempts}");
                        if surface_once(store, "dispatch_strand", &task.id, &sig) {
                            if let Some(orch) = self.find_by_role(store, "orchestrator") {
                                let _ = store.send_message(
                                    SUPERVISOR_ID,
                                    &orch,
                                    &format!(
                                        "Task {} is ready but no idle {role} agent can take it. Add or free a {role}.",
                                        task.id
                                    ),
                                    KIND_SYSTEM,
                                    Some(&task.id),
                                    None,
                                );
                            }
                            actions.push(format!(
                                "%DROVER-4-DISPATCH: task {} ready but no idle {role} — left pooled",
                                task.id
                            ));
                        }
                    }
                },
            }
        }
        actions
    }
```

- [ ] **Step 4: Run tests, verify PASS** — `cargo test --lib herder_tests` — all seven new tests plus every pre-existing `herder_tests` case pass. Then confirm the whole suite and lints are green: `cargo test --lib` and `cargo clippy --all-targets -- -D warnings`.

- [ ] **Step 5: cargo fmt + commit**

```bash
cargo fmt
git add src/herd.rs
git commit -m "feat(dispatch): auto-dispatch pass — match/reclaim/gate ready pooled tasks

dispatch_pass (tick step 2b): reclaims routed tasks whose assignee went
stale before claiming (parks past max_dispatch_attempts), then assigns
each ready pooled task to an idle role-matched agent, withholding gated
tasks and surfacing strands — one assignment per agent per tick. Pure
pick_agent / dispatch_disposition seams; task-keyed surface_once latch;
Policy.max_dispatch_attempts (default 5). manual = no-op.

DISP-F03, DISP-F06, DISP-F08, DISP-N06

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 9: Momentum suppression (pooled-scoped) + tick resilience

**Files:**
- Modify `src/store.rs` — add `pinned_queued_count()` after `tasks_created_since` (store.rs:1566), beside the other count helpers.
- Modify `src/herd.rs` — rewrite the "queue unclaimed → prod orchestrator" arm of `momentum_pass` (herd.rs:830, arm at herd.rs:843-860).
- Test `src/herd.rs` — three momentum cases + one resilience case in the existing `#[cfg(test)] mod herder_tests` (herd.rs:1557, `use super::*`), beside `momentum_prods_orchestrator_when_idle_with_queue` (herd.rs:1576) and `tmp_store` (herd.rs:1561).

**Interfaces:**
- Consumes ·
  `Store::create_task(&self, created_by: &str, assigned_to: &str, title: &str, body: &str, priority: i64) -> Result<String>` (store.rs:1036, pinned fixture) ·
  `Store::create_pooled_task_with_deps(&self, created_by: &str, target_role: &str, title: &str, body: &str, priority: i64, deps: &[String]) -> Result<String>` (contract, pooled fixture) ·
  `Store::open_read_only(path: &Path) -> Result<Store>` (store.rs:273, sets `query_only=ON`) ·
  `Store::dispatchable_tasks(&self) -> Result<Vec<TaskRecord>>` (contract) ·
  `Herder::dispatch_pass(&self, store: &Store) -> Vec<String>` (Task 8, contract herd.rs:88) ·
  `resolve_dispatch_mode(store: &Store, workspace: &Path) -> (String, ModeSource)` (contract herd.rs:79) ·
  `herd::META_DISPATCH_MODE: &str` (contract herd.rs:78) ·
  existing `Store::register_agent_unique` (store.rs:476), `Store::set_goal` (store.rs:368), `Store::set_meta` (store.rs:335), `Herder::new` (herd.rs:502), `Herder::momentum_pass` (herd.rs:830), `Herder::find_by_role` (herd.rs:760).
- Produces ·
  `Store::pinned_queued_count(&self) -> Result<i64>` — count of `status='queued' AND assigned_to IS NOT NULL` (consumed only by `momentum_pass`) ·
  behavior change to `Herder::momentum_pass` (signature unchanged: `fn momentum_pass(&self, store: &Store) -> Result<Vec<String>>`).

**Trace:** DISP-F10, DISP-N06, DISP-N07.

---

- [ ] **Step 1: Write the failing test** — add these four tests to `src/herd.rs`'s `mod herder_tests` (immediately after `momentum_prods_orchestrator_when_idle_with_queue`, herd.rs:1595):

```rust
    #[test]
    fn momentum_suppressed_when_queue_is_wholly_pooled() {
        // DISP-F10 / DISP-N06: on default `auto`, a queue of only POOLED
        // (assigned_to NULL) tasks is the dispatch pass's job — the saturate
        // arm must NOT prod the orchestrator about it.
        let store = tmp_store();
        store
            .register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        store.set_goal("drover", "g").unwrap();
        store
            .create_pooled_task_with_deps("orchestrator", "worker", "t", "b", 1, &[])
            .unwrap();
        let ws = std::env::temp_dir().join(format!("drover-ws-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&ws).unwrap();
        let herder = Herder::new(&ws, None);
        let actions = herder.momentum_pass(&store).unwrap();
        assert!(
            !actions.iter().any(|a| a.contains("queue unclaimed")),
            "wholly-pooled queue must not prod the orchestrator: {actions:?}"
        );
    }

    #[test]
    fn momentum_still_fires_for_a_pinned_unclaimed_task() {
        // DISP-N06 backward-compat: a PINNED (assigned_to set) queued task on
        // default `auto` still gets today's stuck-queue prod — the shipped
        // all-pinned project's behavior is unchanged.
        let store = tmp_store();
        store
            .register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        store
            .register_agent_unique("worker-1", Some("worker"), None, None)
            .unwrap();
        store.set_goal("drover", "g").unwrap();
        store
            .create_task("orchestrator", "worker-1", "t", "b", 1)
            .unwrap();
        let ws = std::env::temp_dir().join(format!("drover-ws-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&ws).unwrap();
        let herder = Herder::new(&ws, None);
        let actions = herder.momentum_pass(&store).unwrap();
        assert!(
            actions.iter().any(|a| a.contains("queue unclaimed")),
            "a pinned unclaimed task must still prod the orchestrator: {actions:?}"
        );
    }

    #[test]
    fn momentum_unchanged_in_manual_dispatch_mode() {
        // DISP-F10: manual dispatch sweeps nothing, so momentum keeps prodding
        // on the whole queued count — a POOLED task still fires the arm.
        let store = tmp_store();
        store
            .register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        store.set_goal("drover", "g").unwrap();
        store
            .create_pooled_task_with_deps("orchestrator", "worker", "t", "b", 1, &[])
            .unwrap();
        store.set_meta(META_DISPATCH_MODE, "manual").unwrap();
        let ws = std::env::temp_dir().join(format!("drover-ws-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&ws).unwrap();
        let herder = Herder::new(&ws, None);
        let actions = herder.momentum_pass(&store).unwrap();
        assert!(
            actions.iter().any(|a| a.contains("queue unclaimed")),
            "manual dispatch must leave momentum fully unchanged: {actions:?}"
        );
    }

    #[test]
    fn dispatch_pass_degrades_when_store_cannot_write() {
        // DISP-N07: any store error inside the dispatch pass degrades — the
        // tick never fails because of dispatch. A read-only Store (query_only)
        // makes dispatch_ready's write fail; the pass must return without
        // panicking or propagating, leaving the task still pooled.
        let dir = std::env::temp_dir().join(format!("drover-herd-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("herd.db");
        {
            let store = crate::store::Store::open(&db).unwrap();
            store
                .register_agent_unique("orchestrator", Some("orchestrator"), None, None)
                .unwrap();
            store
                .register_agent_unique("worker-1", Some("worker"), None, None)
                .unwrap();
            store
                .create_pooled_task_with_deps("orchestrator", "worker", "t", "b", 1, &[])
                .unwrap();
        }
        // Read-only handle: every write inside the pass fails (PRAGMA query_only).
        let ro = crate::store::Store::open_read_only(&db).unwrap();
        let herder = Herder::new(&dir, None);
        // Returns (no panic, no propagation) despite the failed dispatch write...
        let _actions = herder.dispatch_pass(&ro);
        // ...and the un-writable assignment left the task pooled, not assigned.
        assert_eq!(
            ro.dispatchable_tasks().unwrap().len(),
            1,
            "a failed dispatch write must leave the task pooled, not assigned"
        );
    }
```

- [ ] **Step 2: Run it, verify it FAILS** —
  `cargo test --lib momentum_suppressed_when_queue_is_wholly_pooled`
  Expected: **FAIL** with `wholly-pooled queue must not prod the orchestrator: ["%DROVER-5-MOMENTUM: queue unclaimed — prodded the orchestrator"]` — the unmodified arm fires on the global `counts.queued`, which counts the pooled task. This is the driver.
  (The other three already pass — `momentum_still_fires_for_a_pinned_unclaimed_task`, `momentum_unchanged_in_manual_dispatch_mode`, and `dispatch_pass_degrades_when_store_cannot_write` guard behavior the change must preserve; confirm with `cargo test --lib momentum dispatch_pass_degrades_when_store_cannot_write`.)

- [ ] **Step 3: Minimal implementation** —

**(a)** In `src/store.rs`, add after `tasks_created_since` closes (store.rs:1566), before `completed_by_agent`:

```rust
    /// Count of PINNED unclaimed queued tasks — a queued task with an assignee
    /// (`assigned_to IS NOT NULL`): the orchestrator's hand-assignment or a
    /// routed task already dispatched-not-yet-claimed. The momentum saturate
    /// arm (DISP-F10) keys its "queue unclaimed → prod orchestrator"
    /// suppression on this: a wholly POOLED queue (this count 0) is the dispatch
    /// pass's responsibility, not the orchestrator's.
    pub fn pinned_queued_count(&self) -> Result<i64> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM tasks WHERE status = 'queued' AND assigned_to IS NOT NULL",
            [],
            |row| row.get(0),
        )?;
        Ok(n)
    }
```

**(b)** In `src/herd.rs momentum_pass`, replace the arm at herd.rs:843-860 — the `// Queue is loaded but nobody is claiming` comment plus its `if counts.queued > 0 && counts.claimed == 0 && …` block — with:

```rust
        // DISP-F10: in auto/gated the dispatch pass sweeps the POOLED portion
        // of the queue itself, so only a PINNED unclaimed queued task
        // (`assigned_to IS NOT NULL`) is still the orchestrator's to move; a
        // wholly-pooled queue is left to dispatch and suppressed here. In manual
        // dispatch mode nothing is swept, so momentum keeps prodding on the
        // whole queued count exactly as v0.10.0. Keying on pooled-ness (not
        // mode) keeps DISP-N06 true: an all-pinned project on default `auto`
        // gets today's stuck-queue prod unchanged. A count error degrades to the
        // global queued count — prod-if-in-doubt, never drop throughput.
        let dispatch_mode = resolve_dispatch_mode(store, &self.workspace).0;
        let orch_backlog = if dispatch_mode == "manual" {
            counts.queued
        } else {
            store.pinned_queued_count().unwrap_or(counts.queued)
        };
        // Queue is loaded but nobody is claiming — prod the orchestrator.
        if orch_backlog > 0 && counts.claimed == 0 && now - last("momentum_orch_at") > cooldown_ms
        {
            if let Some(orch) = self.find_by_role(store, "orchestrator") {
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
                actions
                    .push("%DROVER-5-MOMENTUM: queue unclaimed — prodded the orchestrator".into());
            }
        }
```

The reviewer-bottleneck arm (herd.rs:861-880) and the `Ok(actions)` return are untouched. No signature changes; `momentum_pass` still returns `Result<Vec<String>>` and stays `.unwrap_or_default()`-consumed at the tick call site (herd.rs:745).

- [ ] **Step 4: Run tests, verify PASS** —
  `cargo test --lib momentum dispatch_pass_degrades_when_store_cannot_write` → all four new tests + the existing `momentum_prods_orchestrator_when_idle_with_queue` pass.
  Then the full guard: `cargo test` (whole workspace green, DISP-N01) and `cargo clippy --all-targets -- -D warnings`.

- [ ] **Step 5: cargo fmt + commit** —
```bash
cargo fmt
git add src/store.rs src/herd.rs
git commit -m "DISP-F10: scope momentum saturate-arm to pinned queue; assert dispatch tick resilience

Suppress the 'queue unclaimed -> prod orchestrator' momentum arm only when
the whole unclaimed queue is pooled (assigned_to NULL); still prod when any
pinned queued task is unclaimed (DISP-N06 backward-compat) and keep it fully
unchanged in manual dispatch mode. Add Store::pinned_queued_count; degrade a
count error to the global queued count. Assert dispatch_pass degrades a store
write error without propagating (DISP-N07).

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 10: dispatch status + observability events → snapshot

**Files:**
- **Modify** `src/main.rs` — add `Dispatch { cmd: DispatchCommand }` to the top-level `Command` enum (after the `Backlog` variant, ~line 124); add `enum DispatchCommand` (beside `BacklogCommand`, after line 347); wire `Command::Dispatch { cmd } => cmd_dispatch(cmd)` into the `main` match (after line 497); add `fn cmd_dispatch` (after `cmd_backlog`, after line 1964).
- **Modify** `src/snapshot.rs` — extend `event_severity` (lines 132–138) for the 7 new kinds; add `pub fn event_label` immediately after it.
- **Modify** `gui/src-tauri/src/dto.rs` — `verb_of`'s `_` arm (line 43) delegates to `snapshot::event_label` so the GUI chronicle renders the new kinds (this is the `_ => ("PULSE","v-dim")` fallthrough the plan calls out; it lives here, not in snapshot.rs).
- **Test** `tests/cli.rs` (append 2 assert_cmd tests) · `src/snapshot.rs` `#[cfg(test)]` (1 unit test) · `gui/src-tauri/src/dto.rs` `#[cfg(test)]` (1 delegation guard test).

**Interfaces:**
- **Consumes** (earlier tasks / contract, exact signatures):
  - `drover::herd::resolve_dispatch_mode(store: &Store, workspace: &Path) -> (String, herd::ModeSource)` · `drover::herd::META_DISPATCH_MODE: &str`
  - `drover::herd::ModeSource::label(self) -> &'static str` (existing `herd.rs:140`) · `drover::herd::Policy::default().stale_after_ms: i64` (existing `herd.rs:461/464`, 120_000)
  - `drover::config::DISPATCH_MODES: [&str; 3]`
  - `Store::pending_gates(&self) -> Result<Vec<TaskRecord>>` · `Store::dispatchable_tasks(&self) -> Result<Vec<TaskRecord>>` · `Store::idle_agents(&self, stale_after_ms: i64) -> Result<Vec<AgentRecord>>` · `Store::set_meta(&self, key: &str, value: &str) -> Result<()>` (existing)
  - `drover::store::TaskRecord.target_role: Option<String>` (Task: store field) · `AgentRecord.role: String` (existing `store.rs:27`) · `drover::roles::canonical_role(role: &str) -> &str` (existing `roles.rs:7`)
  - CLI-test setup path only: `drover task create <from> --role <role> --gate` (DISP-F01/F06 tasks) — pooled+gated create writes `meta[gate:<id>]="required"`.
- **Produces** (later tasks / surfaces rely on):
  - `main.rs`: `enum DispatchCommand { Mode { mode: String }, Status }`; `Command::Dispatch { cmd: DispatchCommand }`; `fn cmd_dispatch(cmd: DispatchCommand) -> Result<()>`.
  - `snapshot.rs`: `pub fn event_label(kind: &str) -> (&'static str, &'static str)` (single source for the dispatch chronicle labels); extended `pub fn event_severity`.

**Trace:** DISP-F09 (`dispatch mode`/`dispatch status`, incl. resolved mode+source, pending-gate list, stranded list) · DISP-F08 (stranded surfacing in `status`) · chronicle/§12 (snapshot severity+label for the 7 new event kinds; GUI chronicle renders them instead of dim PULSE).

---

- [ ] **Step 1: Write the failing tests**

  **`tests/cli.rs`** — append (the `drover`/`init_workspace`/`join` helpers already exist, `tests/cli.rs:5/14/40`):
  ```rust
  #[test]
  fn dispatch_mode_writes_override_and_status_reflects_it() {
      let tmp = tempfile::tempdir().unwrap();
      init_workspace(tmp.path());

      // Fresh workspace: no run-override, no drover.yml stanza → default auto.
      drover(tmp.path())
          .args(["dispatch", "status"])
          .assert()
          .success()
          .stdout(predicate::str::contains("mode:    auto (default)"));

      // Write the run-override meta (DISP-F09).
      drover(tmp.path())
          .args(["dispatch", "mode", "gated"])
          .assert()
          .success()
          .stdout(predicate::str::contains("Dispatch mode set to gated"));

      // Status now resolves the override and names its source.
      drover(tmp.path())
          .args(["dispatch", "status"])
          .assert()
          .success()
          .stdout(predicate::str::contains("mode:    gated (run override)"));

      // An unknown mode is refused, naming the valid set (validated against DISPATCH_MODES).
      drover(tmp.path())
          .args(["dispatch", "mode", "turbo"])
          .assert()
          .failure()
          .stderr(predicate::str::contains("auto, gated, or manual"));
  }

  #[test]
  fn dispatch_status_lists_a_pending_gate() {
      let tmp = tempfile::tempdir().unwrap();
      init_workspace(tmp.path());
      // A creator to author the pooled task, and an idle coder so the GATE — not
      // a missing agent — is why status surfaces the task.
      join(tmp.path(), "orchestrator", "orchestrator");
      join(tmp.path(), "coder-1", "coder");

      // Pooled + gated: assigned_to NULL, target_role=coder, meta[gate:<id>]=required.
      drover(tmp.path())
          .args([
              "task", "create", "orchestrator", "--role", "coder", "--gate", "--title",
              "deploygate", "--body", "ship it",
          ])
          .assert()
          .success();

      drover(tmp.path())
          .args(["dispatch", "status"])
          .assert()
          .success()
          .stdout(predicate::str::contains("1 pending"))
          .stdout(predicate::str::contains("deploygate"));
  }
  ```

  **`src/snapshot.rs`** — add inside the existing `#[cfg(test)] mod tests` (after `severity_is_the_p2_map`, ~line 219):
  ```rust
  #[test]
  fn dispatch_events_get_a_label_and_severity_not_the_default() {
      // The 7 P4b-2 kinds must NOT fall through to the dim PULSE default — this
      // is the guard for the `_ => ("PULSE","v-dim")` chronicle fallthrough.
      for kind in [
          "task_dispatch",
          "dispatch_reclaim",
          "gate_pending",
          "gate_approved",
          "gate_held",
          "dispatch_strand",
          "dispatch_parked",
      ] {
          assert_ne!(event_label(kind), ("PULSE", "v-dim"), "{kind} fell through");
      }
      // Explicit pins for the two the plan calls out.
      assert_eq!(event_label("task_dispatch"), ("DISPATCHED", "v-cyan"));
      assert_eq!(event_label("gate_pending"), ("GATE PENDING", "v-amber"));
      // A genuinely unknown kind still dims to PULSE.
      assert_eq!(event_label("heartbeat"), ("PULSE", "v-dim"));

      // Severity mapping (the OTLP export tier) is likewise additive + non-default.
      assert_eq!(event_severity("dispatch_parked"), (17, "ERROR"));
      assert_eq!(event_severity("gate_pending"), (13, "WARN"));
      assert_eq!(event_severity("task_dispatch"), (9, "INFO"));
  }
  ```

  **`gui/src-tauri/src/dto.rs`** — add inside its `#[cfg(test)] mod tests` (beside `feed_items_map_kind_to_verb_and_color`, ~line 1077):
  ```rust
  #[test]
  fn dispatch_kinds_render_in_the_chronicle_not_as_pulse() {
      // `verb_of`'s `_` arm now delegates to `snapshot::event_label`, so the 7
      // dispatch kinds render with a real verb instead of the dim PULSE default.
      assert_ne!(verb_of_public("task_dispatch"), ("PULSE", "v-dim"));
      assert_eq!(verb_of_public("gate_pending"), ("GATE PENDING", "v-amber"));
      // Kinds `verb_of` already owns are untouched.
      assert_eq!(verb_of_public("task_done"), ("MISSION COMPLETE", "v-green"));
      // A genuinely unknown kind still falls through to PULSE.
      assert_eq!(verb_of_public("heartbeat"), ("PULSE", "v-dim"));
  }
  ```

- [ ] **Step 2: Run them, verify they FAIL**
  ```
  cargo test --lib dispatch_events_get_a_label_and_severity_not_the_default
  ```
  Expected: lib test binary fails to compile — `error[E0425]: cannot find function `event_label` in this scope`.
  ```
  cargo test --test cli dispatch_
  ```
  Expected: both CLI tests fail — `drover dispatch …` exits non-zero (`error: unrecognized subcommand 'dispatch'`), so `.assert().success()` panics.
  ```
  (cd gui/src-tauri && cargo test dispatch_kinds_render_in_the_chronicle_not_as_pulse)
  ```
  Expected: assertion failure — `verb_of_public("task_dispatch")` currently returns `("PULSE","v-dim")` (the `assert_ne!` fails).

- [ ] **Step 3: Minimal implementation**

  **`src/snapshot.rs`** — replace `event_severity` (lines 132–138) and append `event_label`:
  ```rust
  /// (severityNumber, severityText) per spec OBS-F03 — shared by the OTLP
  /// exporter and the GUI feed tinting. P4b-2 adds the dispatch/gate kinds.
  pub fn event_severity(kind: &str) -> (i64, &'static str) {
      match kind {
          "task_fail" | "dispatch_parked" => (17, "ERROR"),
          "loop_break" | "lease_expired" | "dispatch_reclaim" | "gate_pending" | "gate_held"
          | "dispatch_strand" => (13, "WARN"),
          _ => (9, "INFO"),
      }
  }

  /// Chronicle kind → (verb, CSS color-class) — the single source the GUI
  /// chronicle (`dto::verb_of`) derives the P4b-2 dispatch labels from, so a
  /// `task_dispatch`/`gate_*`/`dispatch_*` event renders with a real verb rather
  /// than the dim `PULSE` fallback. Additive (the P3b/P4a chronicle pattern);
  /// unknown kinds keep the PULSE default that `verb_of` used to hardcode.
  pub fn event_label(kind: &str) -> (&'static str, &'static str) {
      match kind {
          "task_dispatch" => ("DISPATCHED", "v-cyan"),
          "dispatch_reclaim" => ("RECLAIMED", "v-amber"),
          "gate_pending" => ("GATE PENDING", "v-amber"),
          "gate_approved" => ("GATE OPEN", "v-green"),
          "gate_held" => ("GATE HELD", "v-amber"),
          "dispatch_strand" => ("STRANDED", "v-amber"),
          "dispatch_parked" => ("PARKED", "v-red"),
          _ => ("PULSE", "v-dim"),
      }
  }
  ```

  **`gui/src-tauri/src/dto.rs`** — in `verb_of` (line 43) replace the default arm so the chronicle delegates to the single source:
  ```rust
          _ => snapshot::event_label(kind), // dispatch kinds + heartbeat/PULSE default
  ```
  (`use drover::snapshot::{self, …}` is already imported at `dto.rs:14`. Existing arms — `task_done`, `task_claim`, `task_fail`, `loop_break`, `lease_expired`, `send`, `nudge`, `agent_join`, `task_review` — match before `_`, so their behavior is unchanged; the VOX announcer filters on `SPOKEN_KINDS` before calling `verb_of_public`, so the new kinds are never spoken.)

  **`src/main.rs`** — (a) top-level `Command` enum, after the `Backlog { … }` variant (line 124):
  ```rust
      /// Auto-dispatch: set the mode, or show mode + pending gates + stranded tasks
      Dispatch {
          #[command(subcommand)]
          cmd: DispatchCommand,
      },
  ```
  (b) new subcommand enum, after `BacklogCommand` closes (after line 347):
  ```rust
  #[derive(Subcommand)]
  enum DispatchCommand {
      /// Set the dispatch mode for the running herd: auto | gated | manual
      Mode {
          /// auto | gated | manual
          mode: String,
      },
      /// Resolved mode + source, pending gates, and any stranded tasks
      Status,
  }
  ```
  (c) wire the `main` match, after line 497 (`Command::Backlog { cmd } => cmd_backlog(cmd),`):
  ```rust
          Command::Dispatch { cmd } => cmd_dispatch(cmd),
  ```
  (d) the handler, after `cmd_backlog` closes (after line 1964):
  ```rust
  fn cmd_dispatch(cmd: DispatchCommand) -> Result<()> {
      let workspace = drover::find_workspace()?;
      match cmd {
          DispatchCommand::Mode { mode } => {
              // Validated against the same list the seam resolves against (DISP-F02),
              // so a mode this command accepts is always one the tick can steer by.
              if !drover::config::DISPATCH_MODES.contains(&mode.as_str()) {
                  bail!("mode must be auto, gated, or manual (got '{mode}')");
              }
              let store = drover::open_store(&workspace)?;
              store.set_meta(drover::herd::META_DISPATCH_MODE, &mode)?;
              println!(
                  "Dispatch mode set to {mode} for the running herd — takes effect on the next \
                   tick, no restart needed (cleared by `drover clean`)."
              );
              Ok(())
          }
          DispatchCommand::Status => {
              let store = drover::open_store(&workspace)?;
              // ONE read of the one seam (mirrors `backlog status`): meta →
              // drover.yml → "auto", so the printed mode and source never disagree.
              let (mode, source) = drover::herd::resolve_dispatch_mode(&store, &workspace);
              println!("DISPATCH");
              println!("  mode:    {mode} ({})", source.label());

              // Gates the operator must clear (DISP-F06/F09) — the meta gate scan.
              let gates = store.pending_gates()?;
              if gates.is_empty() {
                  println!("  gates:   none pending");
              } else {
                  println!(
                      "  gates:   {} pending — `drover gate approve <id>`",
                      gates.len()
                  );
                  for t in &gates {
                      println!("    {} — {}", t.id, t.title);
                  }
              }

              // Stranded = ready pooled tasks with no idle, role-matched worker
              // (DISP-F08/F09). Read-only mirror of the dispatch pass's match:
              // a role-matched idle agent that is not an orchestrator.
              let stale_after_ms = drover::herd::Policy::default().stale_after_ms;
              let idle = store.idle_agents(stale_after_ms)?;
              let dispatchable = store.dispatchable_tasks()?;
              let stranded: Vec<&drover::store::TaskRecord> = dispatchable
                  .iter()
                  .filter(|t| {
                      let want = t.target_role.as_deref().map(drover::roles::canonical_role);
                      !idle.iter().any(|a| {
                          let have = drover::roles::canonical_role(&a.role);
                          Some(have) == want && have != "orchestrator"
                      })
                  })
                  .collect();
              if stranded.is_empty() {
                  println!("  stranded: none");
              } else {
                  println!(
                      "  stranded: {} (ready, but no idle agent of the target role)",
                      stranded.len()
                  );
                  for t in &stranded {
                      let role = t.target_role.as_deref().unwrap_or("?");
                      println!("    {role}: {} — {}", t.id, t.title);
                  }
              }
              Ok(())
          }
      }
  }
  ```

- [ ] **Step 4: Run tests, verify PASS**
  ```
  cargo test --lib dispatch_events_get_a_label_and_severity_not_the_default severity_is_the_p2_map
  cargo test --test cli dispatch_
  (cd gui/src-tauri && cargo test dispatch_kinds_render_in_the_chronicle_not_as_pulse feed_items_map_kind_to_verb_and_color)
  cargo clippy --all-targets -- -D warnings
  ```
  Expected: all named tests pass. `severity_is_the_p2_map` (snapshot) and `feed_items_map_kind_to_verb_and_color` (GUI) stay green — the `event_severity`/`verb_of` changes are strictly additive to arms those tests assert. clippy clean.

- [ ] **Step 5: cargo fmt + commit**
  ```
  cargo fmt
  git add src/main.rs src/snapshot.rs gui/src-tauri/src/dto.rs tests/cli.rs
  git commit -m "$(cat <<'EOF'
  P4b-2 Task 10: dispatch mode/status CLI + chronicle labels for dispatch events

  - main.rs: `drover dispatch mode <auto|gated|manual>` writes META_DISPATCH_MODE
    (run-override); `drover dispatch status` prints resolved mode+source, pending
    gates, and stranded ready-pooled tasks (no idle role-match) — mirrors
    `backlog mode`/`status` (DISP-F09/F08).
  - snapshot.rs: extend event_severity + add single-source event_label for the 7
    new dispatch event kinds so the read-only chronicle renders them (additive).
  - gui/src-tauri/dto.rs: verb_of's `_` arm delegates to snapshot::event_label so
    the GUI chronicle shows a real verb instead of the dim PULSE default.

  Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>
  EOF
  )"
  ```

---

### Task 11: Orchestrator brief pooling line + doctrine

**Files:**
- Modify `src/herd.rs` — add `const BRIEF_DISPATCH_LINE` beside `BRIEF_ASK_LINE`/`BRIEF_BACKLOG_LINE` (after line 195); push it into `brief_orchestrator` after line 244; update the exact-match brief pin `brief_is_pinned_with_and_without_an_item` (lines 1733-1737) so it accounts for the new standing line.
- Modify `src/roles/orchestrator.md` — insert the fuller doctrine section after the Mission loop (after line 25, before `## Git protocol`).
- Test `src/herd.rs` (module `herder_tests`, near line 1764) — new `brief_carries_the_dispatch_pooling_line`.

**Interfaces:**
- Consumes · `pub fn brief_orchestrator(store: &Store, workspace: &Path, detail: Option<&str>, item_id: Option<&str>) -> Result<bool>` (herd.rs:209); `const BRIEF_ASK_LINE: &str` (herd.rs:191); `const BRIEF_BACKLOG_LINE: &str` (herd.rs:195); test helper `tmp_store() -> Store` (herd.rs:1561); `SUPERVISOR_ID`.
- Produces · `const BRIEF_DISPATCH_LINE: &str` (herd.rs, private module const) — the compile-time, statically-tested carrier of the pooling guidance. No later task depends on it (leaf deliverable); it is emitted into every composed orchestrator brief.

**Trace:** DISP-F11.

- [ ] **Step 1: Write the failing test** — add this presence test inside `mod herder_tests`, immediately after the closing brace of `brief_is_pinned_with_and_without_an_item` (herd.rs:1764):

```rust
    /// DISP-F11: the composed orchestrator brief carries the pooling-guidance
    /// line, so the auto-dispatch primitive is taught end-to-end and can never
    /// be silently under-delivered (the DEP-F07 lesson — a requirement-less
    /// deliverable gets under-delivered). Presence only; the byte-for-byte pin
    /// is owned by `brief_is_pinned_with_and_without_an_item`.
    #[test]
    fn brief_carries_the_dispatch_pooling_line() {
        let store = tmp_store();
        store
            .register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        store.set_goal(SUPERVISOR_ID, "ship the thing").unwrap();
        store.set_goal_mode("plan").unwrap();

        assert!(brief_orchestrator(&store, std::path::Path::new("/tmp"), None, None).unwrap());
        let brief = store
            .all_messages(Some("orchestrator"))
            .unwrap()
            .pop()
            .unwrap()
            .content;
        assert!(
            brief.contains(BRIEF_DISPATCH_LINE),
            "orchestrator brief must carry the pooling-guidance line; got:\n{brief}"
        );
        // The load-bearing tokens, not merely some prose: pooled create + gate.
        assert!(brief.contains("--role"), "{brief}");
        assert!(brief.contains("--gate"), "{brief}");
    }
```

- [ ] **Step 2: Run it, verify it FAILS** — `cargo test --lib brief_carries_the_dispatch_pooling_line`. Expected: the crate fails to compile with `error[E0425]: cannot find value `BRIEF_DISPATCH_LINE` in this scope` (the const does not exist yet). That compile error is the red state.

- [ ] **Step 3: Minimal implementation** — three edits plus the doctrine.

  **(a)** Define the const in `src/herd.rs`, immediately after `BRIEF_BACKLOG_LINE` (after line 195):

```rust
/// Standing brief line (DISP-F11): under auto/gated dispatch drover assigns the
/// ready frontier itself, so the orchestrator POOLs tasks by role rather than
/// hand-picking an agent, and marks human checkpoints with `--gate`. The fuller
/// doctrine lives in `src/roles/orchestrator.md`; this compile-time line is the
/// statically-tested carrier so the guidance can never silently drop (DEP-F07).
const BRIEF_DISPATCH_LINE: &str = "Under auto/gated dispatch, POOL the ready frontier instead of hand-assigning: `drover task create <you> --role <worker-role> --after <prereq-ids>` (no assignee — drover matches an idle role-matched agent and assigns it), and add `--gate` on any checkpoint that must wait for `drover gate approve`.";
```

  **(b)** Push it into `brief_orchestrator`, right after the `BRIEF_BACKLOG_LINE` push (herd.rs:244), so the standing lines stay grouped (ASK, BACKLOG, DISPATCH) before the conditional item/plan blocks:

```rust
    brief.push_str(BRIEF_BACKLOG_LINE);
    brief.push('\n');
    brief.push_str(BRIEF_DISPATCH_LINE);
```

  **(c)** Update the exact-match pin `brief_is_pinned_with_and_without_an_item` so the new fourth standing line is accounted for. Replace the `expected_plain` literal (herd.rs:1733-1736) — turn it into a `format!` that appends the const, keeping the pin byte-exact without hand-duplicating the string:

```rust
        let expected_plain = format!(
            "GOAL (plan mode): ship the thing\n\
Team: orchestrator (orchestrator). PLAN MODE: materialize the COMPLETE roadmap first — `drover task create ... --after <prereq-ids>` for every step so dependencies are ENFORCED, not just noted — BEFORE any dispatch. `drover task ready` shows what is claimable now. Then assign it all and drive to completion without stopping.\n\
BLOCKED on a decision only the human can make? Ask directly: `drover ask \"<question>\" --as <your agent id>` — the answer lands in your inbox.\n\
Adding work to the backlog? Always pass `--as <your agent id>`: `drover backlog add \"<title>\" --file <path> --as <your agent id>`.\n\
{BRIEF_DISPATCH_LINE}"
        );
```

  (`expected_plain` becomes a `String`; `assert_eq!(plain, expected_plain)` and `format!("{expected_plain}\n…")` for `expected_rich` both still hold — `String == String` and `Display`-interpolation of a `String` are unchanged.)

  **(d)** Add the fuller doctrine to `src/roles/orchestrator.md`, inserting this section after line 25 (`IMMEDIATELY. Never sit idle.`) and before `## Git protocol`:

```markdown
## Pooling the ready frontier (auto/gated dispatch)
Check the mode with `drover dispatch status`. In **auto** or **gated** dispatch
you do NOT hand-pick which agent runs each task — you POOL the ready frontier
and let drover assign it:
`drover task create <you> --role <worker-role> --after <prereq-ids>` creates an
UNASSIGNED task bound to a role. Every tick drover matches each ready pooled
task to an idle, role-matched agent (WIP=1 — one open task per agent) and
assigns it, so the frontier sweeps the dependency graph with nobody driving.
`--role` takes a WORKER role only (coder / worker / reviewer / researcher) —
never `orchestrator`, which never claims and would strand the task forever.
Mark any checkpoint a human must approve with `--gate`: in **gated** mode drover
withholds that task (visible in `drover inbox` and `drover dispatch status`)
until `drover gate approve <id>`, while every non-gated branch keeps flowing.
In **manual** mode — or to pin one specific agent — use the positional form
`drover task create <you> <agent>` exactly as before; the dispatcher never
touches a pinned task.
```

- [ ] **Step 4: Run tests, verify PASS** — `cargo test --lib brief_`. Both `brief_carries_the_dispatch_pooling_line` and `brief_is_pinned_with_and_without_an_item` pass (the presence assertion is satisfied by (a)+(b); the exact pin is satisfied by (c)). Then `cargo clippy --all-targets -- -D warnings` stays clean.

- [ ] **Step 5: cargo fmt + commit** — 
```
cargo fmt
git add src/herd.rs src/roles/orchestrator.md
git commit -m "feat(herd): teach the orchestrator to pool the ready frontier (DISP-F11)

Add BRIEF_DISPATCH_LINE beside BRIEF_ASK_LINE/BRIEF_BACKLOG_LINE and push
it into every composed brief_orchestrator brief, instructing the orchestrator
to create ready-frontier tasks with --role (pooled) and --gate at checkpoints
under auto/gated dispatch instead of hand-assigning. Fuller doctrine added to
roles/orchestrator.md. Static presence test + updated exact-match brief pin.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 12: Validation — two-process double-assign race (DISP-N04 / DISP-F05 end-to-end)

**Files:**
- Modify: `tests/cli.rs` — append two `#[test]` fns at EOF (file is currently 2961 lines; append after line 2961). No production code changes.
- Test: `tests/cli.rs` (the two appended tests: `two_process_dispatch_saturation_race`, `dispatch_race_child`).

**Interfaces:**
- **Consumes** (all already produced by earlier tasks / the contract — Task 12 adds no new production surface):
  - `drover::open_store(&Path) -> anyhow::Result<Store>` (lib.rs:49) · `drover::util::now_ms() -> i64` (util.rs:4, already used in tests at cli.rs:2658)
  - `Store::ensure_fixed_agent(&self, id: &str, role: &str) -> Result<()>` (existing, store.rs:537)
  - `Store::create_pooled_task_with_deps(&self, created_by: &str, target_role: &str, title: &str, body: &str, priority: i64, deps: &[String]) -> Result<String>` (contract, store.rs)
  - `Store::dispatchable_tasks(&self) -> Result<Vec<TaskRecord>>` (contract, store.rs)
  - `Store::dispatch_ready(&self, task_id: &str, agent_id: &str) -> Result<bool>` — the guarded autonomous writer under one `BEGIN IMMEDIATE` (contract DISP-F05, store.rs)
  - `Store::list_tasks(&self, Option<&str>, Option<&str>) -> Result<Vec<TaskRecord>>` (store.rs:1200) · `Store::recent_events(&self, i64) -> Result<Vec<EventRecord>>` (store.rs:434)
  - `TaskRecord.assigned_to: Option<String>`, `TaskRecord.status: String` (store.rs:60) · `EventRecord.kind: String`, `EventRecord.task_id: Option<String>` (store.rs:78) · event-kind string `"task_dispatch"` (contract)
- **Produces:** nothing later tasks consume — this is the terminal validation beat. It ships two regression-guard tests plus the D9 two-process harness (`dispatch_race_child` re-exec pattern) that later slices can reuse.

**Trace:** DISP-N04 (two-process safe: no task to two agents, no agent two-deep), DISP-F05 (composed guarded assignment) — the requirement-gap validation beat (engineering-software Ch 9), distinct from Task 4's single-process unit guards.

**Design of the harness (mirrors the existing D9 two-process tests):** `tests/cli.rs` already races real OS processes against one shared `herd.db` — `concurrent_asks_do_not_leave_phantom_supervisors` (cli.rs:2095) and `concurrent_replies_deliver_exactly_one_answer` (cli.rs:2302) both `std::process::Command::new(&bin)` … `.current_dir` … `.env("HOME", …)` … `.spawn()`, collect the children, `wait_with_output().status.success()` (the spawn/wait loop at cli.rs:2101-2124), then assert against a fresh `drover::open_store` read (cli.rs:2333, in `concurrent_replies`). There is no single-tick dispatch CLI verb, and inventing one is out of contract scope, so the "second supervisor" here is **this very test binary re-executed** (`std::env::current_exe()`, the same primitive the herder respawn uses at herd.rs:1355) filtered to the child-only test `dispatch_race_child` — which, with no `DROVER_RACE_*` env, is an inert no-op in a normal suite run, and with the env set becomes a second process opening its **own** `Store` connection (its own SQLite handle, `PRAGMA busy_timeout=5000` at store.rs:190) and hammering `dispatch_ready` against the shared pool. The two children sweep every `(task, agent)` pair in **opposite** nesting orders so both guard clauses — task-side `assigned_to IS NULL` and agent-side `NOT EXISTS(…queued/claimed)` — are contended, released together by a shared start-instant barrier onto a fully-unassigned pool.

- [ ] **Step 1: Write the failing test.** Append to `tests/cli.rs`:

```rust
/// DISP-N04 / DISP-F05 — the two-process double-assign race: the requirement-gap
/// VALIDATION beat, distinct from Task 4's single-process unit guards. Two OS
/// processes tick `dispatch_ready` against a saturated pool (N ready pooled tasks
/// × N idle role-matched agents), released together onto the still-unassigned
/// pool. The composed `BEGIN IMMEDIATE` guard — task-side `assigned_to IS NULL`,
/// agent-side `NOT EXISTS(… queued/claimed)` — must let no task reach two agents
/// and no agent reach two open tasks, while still saturating the pool. Mirrors the
/// D9 harness of `concurrent_asks_do_not_leave_phantom_supervisors` (cli.rs:2095):
/// the second supervisor is this very test binary re-executed with
/// `--exact dispatch_race_child`.
#[test]
fn two_process_dispatch_saturation_race() {
    const N: usize = 20;

    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());

    // Saturated pool: one creator, N idle coders, N ready pooled coder tasks
    // (no deps → every one is immediately dispatchable, assigned_to NULL).
    let mut task_ids: Vec<String> = Vec::with_capacity(N);
    {
        let store = drover::open_store(tmp.path()).unwrap();
        store.ensure_fixed_agent("boss", "orchestrator").unwrap();
        for i in 1..=N {
            store
                .ensure_fixed_agent(&format!("coder-{i}"), "coder")
                .unwrap();
        }
        for i in 1..=N {
            let id = store
                .create_pooled_task_with_deps("boss", "coder", &format!("task-{i}"), "body", 1, &[])
                .unwrap();
            task_ids.push(id);
        }
        // Pre-race: the whole pool is dispatchable and nothing is assigned yet.
        assert_eq!(
            store.dispatchable_tasks().unwrap().len(),
            N,
            "all {N} pooled tasks must be dispatchable before the race"
        );
    } // drop the writer handle before the children open their own connections.

    let agent_ids: Vec<String> = (1..=N).map(|i| format!("coder-{i}")).collect();

    // Barrier: a shared start instant so both processes hit the UNassigned pool
    // together — the only window in which the guards are actually contended.
    let start_ms = drover::util::now_ms() + 300;
    let bin = std::env::current_exe().unwrap();
    let children: Vec<_> = ["task", "agent"]
        .iter()
        .map(|order| {
            std::process::Command::new(&bin)
                .args(["dispatch_race_child", "--exact", "--nocapture", "--test-threads=1"])
                .env("HOME", tmp.path())
                .env("DROVER_RACE_WORKSPACE", tmp.path())
                .env("DROVER_RACE_TASKS", task_ids.join(","))
                .env("DROVER_RACE_AGENTS", agent_ids.join(","))
                .env("DROVER_RACE_ORDER", *order)
                .env("DROVER_RACE_START_MS", start_ms.to_string())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap()
        })
        .collect();
    for child in children {
        assert!(
            child.wait_with_output().unwrap().status.success(),
            "a race child process exited non-zero"
        );
    }

    // --- Invariants against the single committed final state. No task is ever
    // freed in this test, so the final rows ARE the cumulative history. ---
    let store = drover::open_store(tmp.path()).unwrap();
    let tasks = store.list_tasks(None, None).unwrap();

    // (1) Zero agent holding two queued/claimed tasks (agent-side NOT EXISTS guard).
    let mut load: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut assigned = 0usize;
    for t in &tasks {
        if let Some(agent) = &t.assigned_to {
            if t.status == "queued" || t.status == "claimed" {
                *load.entry(agent.clone()).or_default() += 1;
                assigned += 1;
            }
        }
    }
    for (agent, n) in &load {
        assert!(*n <= 1, "agent {agent} loaded {n}-deep — WIP=1 (DISP-N04) violated");
    }

    // (2) The pool saturated fully: every task assigned, each to a distinct agent.
    assert_eq!(assigned, N, "expected all {N} pooled tasks assigned exactly once");
    assert_eq!(load.len(), N, "expected {N} distinct assignees — no throughput lost");

    // (3) Zero task assigned to two agents: exactly one durable `task_dispatch`
    //     event per task (task-side `assigned_to IS NULL` guard). A broken guard
    //     leaves a second, permanent dispatch event even if the final row looks
    //     clean.
    let dispatches: Vec<_> = store
        .recent_events(100_000)
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == "task_dispatch")
        .collect();
    assert_eq!(dispatches.len(), N, "expected exactly {N} task_dispatch events");
    let uniq_tasks: std::collections::HashSet<_> =
        dispatches.iter().filter_map(|e| e.task_id.clone()).collect();
    assert_eq!(uniq_tasks.len(), N, "a task was dispatched more than once (double-assign)");
}

/// The child half of `two_process_dispatch_saturation_race` (the D9 two-process
/// method). With no `DROVER_RACE_*` env it is an inert no-op, harmless in a normal
/// suite run; the parent re-execs this very binary with `--exact dispatch_race_child`
/// and the env set, turning it into a second supervisor ticking `dispatch_ready`.
#[test]
fn dispatch_race_child() {
    let workspace = match std::env::var("DROVER_RACE_WORKSPACE") {
        Ok(w) => w,
        Err(_) => return, // normal suite run — not the child invocation.
    };
    let tasks: Vec<String> = std::env::var("DROVER_RACE_TASKS")
        .unwrap()
        .split(',')
        .map(str::to_string)
        .collect();
    let agents: Vec<String> = std::env::var("DROVER_RACE_AGENTS")
        .unwrap()
        .split(',')
        .map(str::to_string)
        .collect();
    let order = std::env::var("DROVER_RACE_ORDER").unwrap();
    let start_ms: i64 = std::env::var("DROVER_RACE_START_MS").unwrap().parse().unwrap();

    let store = drover::open_store(std::path::Path::new(&workspace)).unwrap();

    // Both processes wait to the same instant, then begin on the unassigned pool.
    while drover::util::now_ms() < start_ms {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }

    // Sweep every (task, agent) pair; the two processes nest in opposite orders so
    // the task-side and agent-side guards are both contended. A lost race returns
    // Ok(false) writing nothing; a transient lock error is retried by the next
    // sweep. The parent checks the invariants against the final committed state.
    const SWEEPS: usize = 6;
    for _ in 0..SWEEPS {
        if order == "agent" {
            for agent in &agents {
                for task in &tasks {
                    let _ = store.dispatch_ready(task, agent);
                }
            }
        } else {
            for task in &tasks {
                for agent in &agents {
                    let _ = store.dispatch_ready(task, agent);
                }
            }
        }
    }
}
```

- [ ] **Step 2: Run it, and prove it has teeth (RED).** A validation beat adds no production code, so the guarded `dispatch_ready` from the earlier store task already makes it green — which is worthless unless the test can actually catch a broken guard. Temporarily delete the **agent-side** clause in `dispatch_ready` (src/store.rs) so agents can be loaded two-deep — change the composed `WHERE` from
  `… AND assigned_to IS NULL AND NOT EXISTS (SELECT 1 FROM tasks WHERE assigned_to = ?agent AND status IN ('queued','claimed'))`
  to just `… AND assigned_to IS NULL`, **and drop the now-unused `TASK_CLAIMED` from the `params!` array** so it becomes `params![agent_id, now, task_id, TASK_QUEUED]`. (Otherwise `?5` loses its placeholder and rusqlite errors `InvalidParameterCount(5, 4)`, which the child's `let _ = store.dispatch_ready(…)` swallows — so the run would panic on the *count* assertion rather than the two-deep `WIP=1` assertion this beat is meant to demonstrate.) Then run:

  ```
  cargo test --test cli two_process_dispatch_saturation_race -- --nocapture
  ```

  Expected FAILURE: with no agent-side guard, every task's inner sweep assigns to the first free agent, so one coder is loaded N-deep — the run panics at `agent coder-1 loaded N-deep — WIP=1 (DISP-N04) violated` (and `expected 20 distinct assignees`). This confirms the test genuinely detects a two-deep load. **Revert the store edit before Step 3.**

- [ ] **Step 3: Minimal implementation (GREEN).** Restore `dispatch_ready`'s composed guard — this task ships **no** new production code; the green path is the guard produced by the earlier store task, which under one `BEGIN IMMEDIATE` (store.rs, `ImmediateTx`) runs exactly (contract DISP-F05):

  ```sql
  UPDATE tasks SET assigned_to = ?agent, updated_at = ?now
   WHERE id = ?task AND status = 'queued' AND assigned_to IS NULL
     AND NOT EXISTS (SELECT 1 FROM tasks
                     WHERE assigned_to = ?agent AND status IN ('queued','claimed'));
  ```

  with `rows == 0 → Ok(false)` (writes nothing, no phantom message) and `rows == 1 →` emit the `KIND_TASK_ASSIGNED` message + the `task_dispatch` event, then `Ok(true)`. The task-side `assigned_to IS NULL` clause bounds `task_dispatch` events to one per task (invariant 3); the agent-side `NOT EXISTS` clause bounds each agent to one queued/claimed task (invariant 1). Confirm the source matches this before proceeding.

- [ ] **Step 4: Run tests, verify PASS.**

  ```
  cargo test --test cli two_process_dispatch_saturation_race dispatch_race_child -- --nocapture
  ```

  Both tests pass: all 20 tasks assigned to 20 distinct agents, no agent two-deep, exactly 20 `task_dispatch` events across 20 distinct tasks. Then run the full suite to confirm the inert no-op child does not perturb it and every existing task test stays green (DISP-N01):

  ```
  cargo test --test cli
  ```

- [ ] **Step 5: cargo fmt + commit.**

  ```
  cargo fmt
  cargo clippy --all-targets -- -D warnings
  git add tests/cli.rs
  git commit -m "test(dispatch): two-process double-assign race (DISP-N04/F05)

Validation beat (engineering-software Ch 9): two OS processes tick
dispatch_ready against a saturated pool (20 ready pooled tasks × 20 idle
coders) via the D9 re-exec harness, released together by a start barrier.
Asserts zero task assigned to two agents (one task_dispatch per task) and
zero agent loaded two-deep — the composed BEGIN IMMEDIATE guard's both
clauses. Distinct from Task 4's single-process unit guards.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
  ```

---

### Task 13: Docs + v0.11.0 bump + gate + manual smoke + merge

**Files:**
- Create: `docs/dispatch.md` (new) — pooled create, dispatch modes, gates, reclaim.
- Modify: `CHANGELOG.md:1-2` (prepend a `## [0.11.0]` entry).
- Modify (version bump — the P4a 8-file set, confirmed by `git show --stat v0.10.0` and `git show 1dba663`): `Cargo.toml:3`, `Cargo.lock:482` (the `name = "drover"` block; regenerated by build), `gui/src-tauri/Cargo.toml:3`, `gui/src-tauri/Cargo.lock:646` + `:659` (drover + drover-gui blocks; regenerated by build), `gui/src-tauri/tauri.conf.json:4`, `gui/ui/package.json:4`, `gui/ui/package-lock.json:3` + `:9`.
- Modify (Test): `tests/cli.rs:2703` (doc comment) and `tests/cli.rs:2719-2737` (`version_and_dependency_surface_pinned` — the two `"0.10.0"` literals → `"0.11.0"`).

**Interfaces:**
- Consumes (the completed slice this release ships — nothing new is authored here): `store::create_pooled_task_with_deps(&self, created_by:&str, target_role:&str, title:&str, body:&str, priority:i64, deps:&[String]) -> Result<String>`; `store::dispatchable_tasks(&self) -> Result<Vec<TaskRecord>>`; `store::idle_agents(&self, stale_after_ms:i64) -> Result<Vec<AgentRecord>>`; `store::dispatch_ready(&self, task_id:&str, agent_id:&str) -> Result<bool>`; `store::return_to_pool`, `store::dispatch_attempts`, `store::set_gate`, `store::gate_state`, `store::pending_gates`, `store::last_event_detail_for_task`; `config::DISPATCH_MODES: [&str;3]`, `config::declared_dispatch_mode`; `herd::META_DISPATCH_MODE`, `herd::resolve_dispatch_mode`, `herd::BRIEF_DISPATCH_LINE`, `Herder::dispatch_pass`; `main::{DispatchCommand::{Mode,Status}, GateCommand::{Approve,Hold}}` and `task create --role/--gate`.
- Produces: the tagged **v0.11.0** release (both crates in lockstep) and `docs/dispatch.md`. Terminal task — no later task consumes it.

**Trace:** DISP-N01 (the full suite green in both crates — the ship gate). Ships the whole DISP- slice as v0.11.0; documents the DISP-F01/F06/F09 command surface (§10).

- [ ] **Step 1: Write the failing test** — retarget the existing version-consistency pin to v0.11.0. This is a real red→green: the two `assert_eq!`s in `version_and_dependency_surface_pinned` fail while the manifests still say `0.10.0`. The dependency-surface `expected` array is **left byte-for-byte** — DISP-N03 forbids a new crate, so if that half fails, an earlier task leaked a dependency and the release is blocked.

  In `tests/cli.rs`, edit the doc comment at line 2703. Replace:
  ```rust
  /// T-20 / BACK-N08 / D10 — P4b-1 ships as v0.10.0 in **both** crates, and adds
  /// **no** dependency.
  ```
  with:
  ```rust
  /// DISP-N01 / DISP-N03 — P4b-2 ships as v0.11.0 in **both** crates, and adds
  /// **no** dependency.
  ```
  Then update the lockstep-rationale sentence in the same doc comment. Replace:
  ```rust
  /// v0.7.0, and leaving drover-gui at 0.9.0 would put a 0.10.0 drover inside a
  /// 0.9.0 GUI.
  ```
  with:
  ```rust
  /// v0.7.0, and leaving drover-gui at 0.10.0 would put a 0.11.0 drover inside a
  /// 0.10.0 GUI.
  ```
  Then the drover-crate assertion. Replace:
  ```rust
      assert_eq!(
          env!("CARGO_PKG_VERSION"),
          "0.10.0",
          "P4b-1 ships as v0.10.0 (spec D10) — bump [package] version in Cargo.toml"
      );
  ```
  with:
  ```rust
      assert_eq!(
          env!("CARGO_PKG_VERSION"),
          "0.11.0",
          "P4b-2 ships as v0.11.0 (DISP-N01) — bump [package] version in Cargo.toml"
      );
  ```
  Then the drover-gui assertion. Replace:
  ```rust
      assert_eq!(
          gui_version.trim().trim_matches('"'),
          "0.10.0",
          "drover-gui moves with drover (it depends on drover by path) — \
           bump [package] version in gui/src-tauri/Cargo.toml"
      );
  ```
  with:
  ```rust
      assert_eq!(
          gui_version.trim().trim_matches('"'),
          "0.11.0",
          "drover-gui moves with drover (it depends on drover by path) — \
           bump [package] version in gui/src-tauri/Cargo.toml"
      );
  ```

- [ ] **Step 2: Run it, verify it FAILS**

  Run: `cargo test --features telemetry version_and_dependency_surface_pinned 2>&1 | tail -20`
  Expected: FAIL on `assertion \`left == right\` failed: P4b-2 ships as v0.11.0 (DISP-N01)` — `left: "0.10.0"`, `right: "0.11.0"` (the crate manifest still declares 0.10.0). The `gui_version` assert would fail identically once the first is fixed.

- [ ] **Step 3: Minimal implementation** — bump all 8 version sites, regenerate both lockfiles, write `docs/dispatch.md`, prepend the CHANGELOG entry.

  **(a) Bump the human-authored version files** (one literal each; exact current lines confirmed by grep):

  `Cargo.toml:3` — `version = "0.10.0"` → `version = "0.11.0"`
  `gui/src-tauri/Cargo.toml:3` — `version = "0.10.0"` → `version = "0.11.0"`
  `gui/src-tauri/tauri.conf.json:4` — `  "version": "0.10.0",` → `  "version": "0.11.0",`
  `gui/ui/package.json:4` — `  "version": "0.10.0",` → `  "version": "0.11.0",`
  `gui/ui/package-lock.json:3` — `  "version": "0.10.0",` → `  "version": "0.11.0",`
  `gui/ui/package-lock.json:9` — `      "version": "0.10.0",` → `      "version": "0.11.0",` (the self-referential `packages.""` entry; npm does not rewrite this from a bare `package.json` edit — hand-edit it, per the P4a lesson).

  **(b) Regenerate the two `Cargo.lock` files** so the `drover`/`drover-gui` blocks track the new package versions (do NOT hand-edit — let cargo write them so hashes stay consistent):
  ```bash
  cargo build --no-default-features --features cli,tui --quiet
  (cd gui/src-tauri && cargo build --quiet)
  ```
  Confirm: `Cargo.lock:482` and `gui/src-tauri/Cargo.lock:646`/`:659` now read `version = "0.11.0"`.

  **(c) Write `docs/dispatch.md`** (complete file):
  ```markdown
  # Auto-dispatch

  drover schedules the ready frontier itself. Where P4b-1 gave the herd a
  dependency graph (`task_deps`, computed readiness, the `task ready` view),
  P4b-2 makes something *consume* it: each tick, drover matches every ready
  **pooled** task to an idle, role-matched agent and assigns it, so the frontier
  sweeps the DAG with no operator driving — pausing only at the checkpoints the
  plan marked as gates.

  The division of labour is fixed: **the orchestrator owns the WHO** (it chooses
  a task's `target_role` and whether to pool it at all); **drover owns the WHEN**
  (readiness + idle timing) **and which idle agent of that already-chosen role**
  gets it. A **pinned** task — one created with a positional `<to>` and no
  `target_role` — is exactly today's hand-assignment, and the dispatcher never
  touches it.

  ## Pooled tasks

  ```
  drover task create <from> [<to>] [--role <role>] [--gate] [--after <id>,…]
  ```

  The positional `<to>` is now optional; **exactly one of `{<to>, --role}`** is
  required.

  - `drover task create orch w1 --title build` — **pinned** (assigned at birth to
    `w1`), byte-for-byte identical to v0.10.0.
  - `drover task create orch --role coder --title build` — **pooled**:
    `assigned_to = NULL`, `target_role = coder`, `status = queued`. Emits a
    `task_create` event only — nobody is assigned yet, so there is no
    assignment message.

  `--role` is validated against `roles list` for the workspace, **minus
  `orchestrator` and the supervisor role**: a pooled task may only route to an
  agent that will actually `claim` it, and the orchestrator never claims, so
  routing a task there would strand it forever. An unknown or non-worker role is
  refused, naming it.

  `--after <id>,…` (P4b-1) composes unchanged: a pooled task can carry
  prerequisites and is only dispatchable once they are `done`.

  A **pooled** task is the emergent triple
  `status='queued' AND assigned_to IS NULL AND target_role IS NOT NULL`. No new
  "pooled" column exists — `assigned_to` was always nullable; the create path
  simply never wrote NULL before.

  ## Dispatch mode

  A per-project **dispatch mode** governs assignment. It is **independent** of
  the P4a *backlog* mode (which governs the goal feed) — "auto-feed +
  gated-dispatch" is an honest, orthogonal combination.

  | mode | behaviour |
  |---|---|
  | `auto` (default) | drover matches ready pooled tasks to idle agents every tick; gate flags are advisory (ignored). |
  | `gated` | same, but a `--gate` task is withheld until `drover gate approve`; every non-gated branch keeps flowing. |
  | `manual` | the dispatch pass is a **no-op** — pooled tasks sit untouched and the orchestrator hand-assigns exactly as v0.10.0. |

  Resolution precedence (a mirror of `drover backlog mode`):

  1. a run-override set with `drover dispatch mode <auto|gated|manual>` (stored in
     the `dispatch_mode` meta key);
  2. the project `.drover/drover.yml` → `dispatch.mode:`;
  3. else the default, `auto`.

  ```yaml
  # .drover/drover.yml
  dispatch:
    mode: gated
  ```

  ```
  drover dispatch mode gated     # set the run-override
  drover dispatch status         # resolved mode + its source, pending gates, stranded tasks
  ```

  `auto` is safe as the default because dispatch is **inert until a task is
  pooled**: no v0.10.0 project pools (every task is assigned at birth), so the
  default reverses nothing observable — while the first pooled plan showcases the
  self-saturating herd out of the box.

  ## The dispatch pass (WIP = 1)

  Each tick, after the lease-requeue and stale-agent passes and before momentum,
  drover runs one bounded pass:

  1. **Reclaim** — a routed task whose assignee has gone stale is returned to the
     pool (see below).
  2. **Match** — for each ready pooled task in `priority DESC, created_at ASC`
     order, drover finds one **idle** agent whose `canonical_role` equals the
     task's `target_role` and assigns it in a single guarded transaction.

  An agent is **idle** iff, against committed DB state, it is `active`, *fresh*
  (heartbeat within `stale_after_ms`), role-matches, and owns **zero** tasks in
  `queued`/`claimed`. A task in `review` does **not** count as busy — it has left
  the worker's hands, so the worker is free for the next frontier task. Each
  agent is loaded exactly one-deep, and **one assignment per agent per tick** —
  the whole anti-thrash mechanism.

  Two concurrent supervisors are safe: the assignment is one `BEGIN IMMEDIATE`
  transaction whose `UPDATE` guards both the task side
  (`assigned_to IS NULL`) and the agent side
  (`NOT EXISTS (… assigned_to = agent AND status IN ('queued','claimed'))`), so
  no task is assigned twice and no agent is loaded two-deep. A lost race writes
  nothing.

  ### Stranded tasks

  A ready pooled task with **no** idle role-match is left pooled and surfaced
  **once** — a `dispatch_strand` event, a `%DROVER-4-DISPATCH` action line naming
  the role and task id, and an orchestrator ping — so you see the herd needs (say)
  a `deployer` rather than the task silently vanishing. It re-fires only after the
  strand clears and recurs. Silent throughput loss is the one failure mode this
  feature must never have.

  ## Gates (steering)

  In `gated` mode, a task created `--gate` (meta `gate:<id> = required`) is
  withheld by dispatch and surfaced three ways:

  - a `gate_pending` chronicle event, emitted **once per unresolved gate**;
  - a **GATES PENDING** section in `drover inbox`, alongside questions;
  - the pending list in `drover dispatch status`.

  Resolve it with two idempotent, race-guarded verbs:

  ```
  drover gate approve <id>    # meta -> approved; next tick it dispatches normally
  drover gate hold <id>       # meta -> held; withheld until re-approved
  ```

  Gates only bite in `gated` mode — `auto` ignores the flag (full trust; select
  `gated` if you want checkpoints). An **approval persists** across a
  reclaim/redispatch: you approved the work, not the worker, so a redispatched
  gated task that was already `approved` does not re-gate. Gate granularity is
  per-task; every richer granularity (per-stage, per-risk) is policy the
  orchestrator expresses by choosing which tasks to flag — zero engine change.

  ## Reclaim, review-reject, and poison protection

  A **routed** task (`target_role IS NOT NULL`) that involuntarily leaves an
  agent's hands is always returned to the **pool** (`assigned_to = NULL`), never
  requeued to that agent — so the one-deep dispatcher re-picks a live worker.
  This covers three gaps:

  - **post-claim** — the lease-expiry pass nulls a routed task's assignee (a
    **pinned** task keeps today's requeue-to-self);
  - **assign→claim** — a routed task still `queued` (no lease yet) whose assignee
    has gone stale is reclaimed by the dispatch pass;
  - **review-reject** — `drover task fail` returns a routed task to the pool
    instead of bouncing it back to a worker drover has since loaded, preserving
    WIP = 1 across the bounce.

  Every return-to-pool bumps a **dedicated** meta counter,
  `dispatch_attempts:<id>` (independent of review's `attempts`). At
  `dispatch_attempts ≥ max_dispatch_attempts` drover **parks** the task (logs
  `dispatch_parked` once, pings the orchestrator) rather than cycling a poison
  task through the whole herd — no auto-cancel.

  ## Backward compatibility

  Fully backward-compatible. A task created with a positional `<to>` behaves
  exactly as v0.10.0 and the dispatch pass never touches it (it updates only rows
  `WHERE assigned_to IS NULL AND target_role IS NOT NULL`). A v0.10.0 `herd.db`
  opens cleanly: the migration adds `target_role` as NULL to every row, all
  existing tasks are pinned/depless, and the read-only GUI path tolerates the
  pre-migration schema.
  ```

  **(d) Prepend the CHANGELOG entry.** In `CHANGELOG.md`, after the `# Changelog`
  header (line 1), insert:
  ```markdown

  ## [0.11.0] — 2026-07-22 — P4b-2 auto-dispatch & gate-aware scheduling

  - **drover schedules the ready frontier itself.** A new tick pass matches every
    ready **pooled** task (`assigned_to IS NULL AND target_role IS NOT NULL`) to
    an idle, role-matched agent and assigns it in one `BEGIN IMMEDIATE`
    transaction that two concurrent supervisors cannot race — no task assigned
    twice, no agent loaded two-deep. The P4b-1 DAG now *does* something.
  - **Pooled create.** `drover task create <from> --role <role> [--gate]` creates
    a task with no assignee and a target role; `<to>` is now optional (exactly one
    of `{<to>, --role}`). `--role` excludes `orchestrator` and the supervisor —
    a pooled task may only route to an agent that will claim it. Pinned
    (`<to>`-assigned) tasks are byte-for-byte v0.10.0 and are never auto-touched.
  - **A per-project dispatch mode `{auto, gated, manual}`**, independent of the
    backlog feed mode, resolved run-override → `.drover/drover.yml`
    (`dispatch.mode:`) → default `auto`. `drover dispatch mode`/`status`.
  - **Steering at checkpoints.** `--gate` withholds a task in `gated` mode until
    `drover gate approve <id>` (`gate hold` re-withholds); pending gates surface
    in `drover inbox` and `dispatch status`. Non-gated branches keep flowing.
  - **Honest scheduling.** Routed tasks always return to the pool on lease
    expiry, pre-claim worker death, or review-reject (WIP = 1 preserved); a
    stranded task with no idle role-match is surfaced once; a poison task is
    parked after `max_dispatch_attempts` — never silently dropped.
  - **Inert-by-default-safe, migration-safe, no new dependency** (DISP-N02/N03/N06).
  ```

  **(e) Confirm the version test now passes** and the dependency-surface pin still holds (no crate leaked):

  Run: `cargo test --features telemetry version_and_dependency_surface_pinned 2>&1 | grep "test result"`
  Expected: `test result: ok. 1 passed`.

- [ ] **Step 4: Run tests, verify PASS** — the full two-crate green gate (DISP-N01), then record the manual smoke beats.

  Run: `./gate.sh 2>&1 | tail -3`
  Expected: `GATE GREEN` (drover `cargo test --features telemetry`, clippy `-D warnings`, fmt, lean + lib-alone builds; the standalone **drover-gui** crate `cd gui/src-tauri && cargo test` + clippy + fmt; `gui/ui` vitest + vite build).

  **Manual smoke beats — RUN-BY-HAND** (require a live tmux + model host; the primitive is fully verified headless by Tasks 1–12, but a real model *honoring* the brief and the end-to-end sweep are conceded manual beats, per the P4a/P4b-1 honesty rule — do **not** claim these as automated):

  1. **Orchestrator honors the pooling brief (DISP-F11).** `drover up` a real plan under `dispatch.mode: auto`. Confirm the orchestrator emits `drover task create … --role <worker-role>` (and `--gate` at checkpoints) rather than hand-assigning. Presence of `BRIEF_DISPATCH_LINE` in the brief is statically asserted; a model *acting* on it is the manual beat.
  2. **End-to-end self-saturation (UC-1).** Three idle `coder`s + one `reviewer`; orchestrator materializes a fan-out/fan-in DAG pooled (`--role`, `--after`). Watch tick N assign all three leaves (one each, WIP = 1) with no operator touch; as leaves reach `done` the join unblocks and dispatches to the reviewer; join done → `deploy` dispatches. The frontier sweeps the DAG on its own.
  3. **The gate pause in a real pane (UC-2).** Same plan, `deploy --gate`, `dispatch.mode: gated`. Everything up to `deploy` flows; when `deploy` becomes ready, dispatch withholds it, emits one `gate_pending`, and it appears in a live `drover inbox` pane. `drover gate approve deploy` → next tick it dispatches; `drover gate hold deploy` re-parks it.

- [ ] **Step 5: cargo fmt + commit + merge --no-ff + tag** (the P4b-1 recipe: commit the slice on the branch, `git merge --no-ff` to master producing a two-parent merge commit, annotated tag).

  ```bash
  cargo fmt
  (cd gui/src-tauri && cargo fmt)
  git add -A
  git commit -m "chore(p4b2): docs/dispatch.md, bump v0.11.0, gate green

  Docs for pooled create (--role/--gate), dispatch mode/status, gate
  approve/hold, and the auto/gated/manual semantics. Version bumped to
  v0.11.0 across both crates in lockstep (Cargo.toml x2 + locks,
  tauri.conf.json, package.json, package-lock.json lines 3+9). ./gate.sh
  GREEN. Self-saturation and the gated pane are RUN-BY-HAND smoke beats.

  Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"

  git checkout master
  git merge --no-ff p4b2-auto-dispatch -m "Merge P4b-2: auto-dispatch & gate-aware scheduling (v0.11.0)

  drover schedules the ready frontier: each tick it matches every ready
  pooled task to an idle role-matched agent and assigns it in one guarded
  ImmediateTx (two-process safe — no double-assign, no two-deep agent).

  - Pooled create: task create --role <role> [--gate]; <to> optional
  - Dispatch mode {auto,gated,manual}, independent of backlog mode
  - Gates: --gate + gate approve/hold; pending gates in inbox + dispatch status
  - Routed tasks always return to the pool (lease-expiry, pre-claim, review-reject)
  - Stranded/parked tasks surfaced once; poison park at max_dispatch_attempts
  - Migration-safe target_role column + read-only projection; no new crate

  drover owns WHEN + which idle agent of the chosen role; the orchestrator
  owns WHO (target_role, whether to pool). Pinned tasks are byte-for-byte
  v0.10.0 and never auto-touched.

  Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"

  git tag -a v0.11.0 -m "v0.11.0 — P4b-2: auto-dispatch & gate-aware scheduling (the herd runs the DAG)"
  ```

  Verify: `git log --oneline -1 master` shows the merge commit; `git tag | grep v0.11.0` lists the tag; `git show v0.11.0 --stat | head -3` confirms it points at the merge.
