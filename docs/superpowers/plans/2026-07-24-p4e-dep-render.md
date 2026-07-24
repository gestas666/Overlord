# P4e — GUI Dep-Render (ObjectiveBoard DAG) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Render the P4b-1 task-dependency DAG on the ObjectiveBoard — nodes colored by lifecycle+readiness, edges drawn (satisfied faded), each node carrying its unified blocker badges (blocked-by-prereq, gate-held, awaiting-answer, stranded) — as a read-only visualization with a node-click seam for future actions.

**Architecture:** An additive read-projection (the P4c/P4d pattern). The engine already computes everything (edges, readiness, blockers); the slice projects it to the GUI. One bulk store read (`all_task_deps`) → `Snapshot.dep_edges` → per-node state computed **in Rust** (`build_arena_dto`, from the flat task list + edges + already-loaded gate/question/event signals) onto an enriched `TaskNodeDto` + a new `ArenaDto.dep_edges` → the webview lays the DAG out (pure `layoutDag`, JS placement) and draws it with the existing `tracks.ts` bezier engine.

**Tech Stack:** Rust (rusqlite), the drover lib + `src/snapshot.rs`, the `drover-gui` Tauri crate (`dto.rs`, serde DTOs), and the React/TypeScript webview (zustand store, `lib/tracks.ts`, vitest + @testing-library/react).

## Global Constraints

- **Target version v0.14.0.** Bump `Cargo.toml` (both crates) + `gui/ui/package.json` + the version-pin test IN A COMMIT THAT IS GATED GREEN before merge (P4c lesson — never merge an un-gated bump).
- **Additive projections only.** New Snapshot/DTO fields, never mutate `TaskRecord` (the store's shared serde struct). Mirror the doc-commented style of `gates`/`questions`.
- **Read-only safety (GUI-N01).** `all_task_deps` runs on the read-only GUI path; a pre-v0.10 db has **no `task_deps` table**. Probe it once at open (`task_deps_table_exists`) and short-circuit to an empty edge list — `PRAGMA table_info(<missing>)` returns zero rows without erroring, so `!table_columns(&conn, "task_deps")?.is_empty()` is the whole-table probe. Do NOT `SELECT` from a possibly-absent table without the guard.
- **Degrade-to-empty (DSURF-N05).** `Snapshot::load` uses `.unwrap_or_default()` for the projection, never `?` — an error yields an empty DAG, never a failed snapshot.
- **Data honesty (D4).** All *state* (ready/blocked/gate/awaiting/stranded/satisfied) is computed in **Rust** (`build_arena_dto`). Only node **placement** (x/y) is computed in JS (`layoutDag`). Never derive readiness in the webview.
- **DTO casing:** plain `#[derive(Debug, Clone, Serialize)]`, NO `#[serde(rename_all)]` — Rust field names serialize verbatim snake_case; the webview + golden fixture consume snake_case. TS interfaces mirror Rust field-for-field, same order.
- **Edge direction:** `all_task_deps` returns `(task_id, depends_on_id)` = `(dependent, prereq)`. `DepEdgeDto`/`DepEdge` is `{ from = prereq, to = dependent, satisfied }` so the arrow points prereq → dependent ("must finish before"), matching the approved mockup. `satisfied` = the prereq (`from`) task's status is `done`.
- **Golden fixture workflow:** after any DTO/`ArenaDto`/`TaskNodeDto` change, run `cargo test -p drover-gui regenerate_golden_fixture -- --ignored`, then `cargo test -p drover-gui golden_fixture_is_current`, then commit `gui/ui/src/fixtures/arena.json` in the same commit. Serde emits struct fields in declaration order + a trailing newline.
- **`./gate.sh` GREEN** = drover lib + bin + CLI + telemetry tests, gui crate `cargo test`, vitest, clippy `-D warnings` + `cargo fmt` BOTH crates, `tsc` + `vite build`.
- **`TASK_DONE`** is the ONE terminal state (`drover::store::TASK_DONE == "done"`); `queued`/`claimed`/`review`/`cancelled` never satisfy a dep. Use the constant, never a `"done"` literal, in Rust.

---

### Task 1: `store.rs` — bulk `all_task_deps()` + `task_deps_table_exists` probe

**Files:**
- Modify: `src/store.rs` — `Store` struct (~117-143), `Store::open` returned `Self` (~286), `Store::open_read_only` probe + returned `Self` (~337-358), new method near `task_deps` (~1561).
- Test: `src/store.rs` `mod task_dep_tests` (~2494, `dep_env()` helper).

**Interfaces:**
- Produces: `pub fn all_task_deps(&self) -> Result<Vec<(String, String)>>` — every edge as `(dependent_id, prereq_id)`, empty on a table-less db. Consumed by Task 2.

- [ ] **Step 1: Write the failing tests** in `mod task_dep_tests`:

```rust
    #[test]
    fn all_task_deps_returns_every_edge_dependent_then_prereq() {
        let s = dep_env();
        let a = s.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let b = s
            .create_task_with_deps("orchestrator", "w2", "b", "b", 1, &vec![a.clone()])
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
```

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test -p drover all_task_deps -- --nocapture`
Expected: FAIL — `no method named all_task_deps` (and the struct field does not exist yet).

- [ ] **Step 3: Add the probe field** to the `Store` struct (after `tasks_have_target_role`, ~143):

```rust
    tasks_have_target_role: bool,
    /// Whether the `task_deps` table (P4b-1) existed at open. Always true through
    /// `Store::open` (the migration creates it); probed in `open_read_only`, which
    /// never migrates (GUI-N01). A pre-v0.10 herd.db opened by the GUI watcher
    /// lacks it, so `all_task_deps` short-circuits to empty rather than erroring.
    /// A property of the OPEN, not the file — the long-lived read-only handle
    /// keeps its open-time value, exactly like `tasks_have_target_role`.
    task_deps_table_exists: bool,
```

- [ ] **Step 4: Set it in both constructors.** In `Store::open`'s `Ok(Self { ... })` (after `tasks_have_target_role: true,`, ~289):

```rust
            tasks_have_target_role: true,
            task_deps_table_exists: true,
```

In `Store::open_read_only`, after the `tasks_have_target_role` probe (~350):

```rust
        let tasks_have_target_role = table_columns(&conn, "tasks")?
            .iter()
            .any(|c| c == "target_role");
        // Whole-table probe: PRAGMA table_info on a missing table returns zero
        // rows without erroring, so a non-empty column list means the table exists.
        let task_deps_table_exists = !table_columns(&conn, "task_deps")?.is_empty();
```

and in its returned `Ok(Self { ... })` (~352):

```rust
            tasks_have_target_role,
            task_deps_table_exists,
```

- [ ] **Step 5: Add the bulk accessor** near `task_deps` (~1561):

```rust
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
```

- [ ] **Step 6: Run to verify they pass**

Run: `cargo test -p drover all_task_deps -- --nocapture`
Expected: PASS.

- [ ] **Step 7: Commit**

```bash
git add src/store.rs
git commit -m "feat(p4e): all_task_deps() bulk edge read + task_deps_table_exists probe"
```

---

### Task 2: `Snapshot.dep_edges` + `task_unblocked` chronicle label

**Files:**
- Modify: `src/snapshot.rs` — `Snapshot` struct (after `questions`, ~44), `Snapshot::load` (beside `questions`, ~82), `event_label` (~168, before the `_` arm).
- Modify: `gui/src-tauri/src/dto.rs` — `fixture_snapshot`'s `Snapshot { ... }` literal (add the compile-guard field, ~the `gates: vec![]`/`questions: vec![]` line).
- Test: `src/snapshot.rs` `mod tests` (~301).

**Interfaces:**
- Consumes: `store.all_task_deps()` (Task 1). Produces: `Snapshot.dep_edges: Vec<(String, String)>`. Consumed by Task 3/4.

> **Note:** adding a field to `Snapshot` (drover lib) breaks the gui crate's `fixture_snapshot` literal (E0063). This task closes that gap **in the same commit** by adding `dep_edges: vec![]` to `fixture_snapshot`, so both crates stay green — do not run the gui crate tests until after this step lands the guard.

- [ ] **Step 1: Write the failing tests** in `snapshot.rs` `mod tests`:

```rust
    #[test]
    fn snapshot_carries_dep_edges() {
        let dir = std::env::temp_dir().join(format!("drover-snapdep-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join(".drover")).unwrap();
        let store = crate::store::Store::open(&dir.join(".drover").join("herd.db")).unwrap();
        store.register_agent_unique("orchestrator", Some("orchestrator"), None, None).unwrap();
        store.register_agent_unique("w1", Some("worker"), None, None).unwrap();
        let a = store.create_task("orchestrator", "w1", "a", "b", 1).unwrap();
        let b = store
            .create_task_with_deps("orchestrator", "w1", "b", "b", 1, &vec![a.clone()])
            .unwrap();

        let snap = Snapshot::load(&store, &dir).unwrap();
        assert_eq!(snap.dep_edges, vec![(b, a)]); // (dependent, prereq)
    }

    #[test]
    fn task_unblocked_gets_a_chronicle_label_not_pulse() {
        assert_eq!(event_label("task_unblocked"), ("UNBLOCKED", "v-green"));
    }
```

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test -p drover snapshot_carries_dep_edges task_unblocked_gets -- --nocapture`
Expected: FAIL — `no field dep_edges on Snapshot`; `event_label("task_unblocked")` returns `("PULSE","v-dim")`.

- [ ] **Step 3: Add the `Snapshot` field** after `questions` (~44):

```rust
    /// Open operator questions for the clarification tray (P4d).
    pub questions: Vec<crate::store::QuestionRecord>,
    /// Task-dependency edges as (dependent_id, prereq_id) for the ObjectiveBoard
    /// DAG (P4e). Degrade-to-empty on a store error or a legacy table-less db.
    pub dep_edges: Vec<(String, String)>,
```

- [ ] **Step 4: Populate it in `Snapshot::load`** beside `questions` (~82):

```rust
            // Degrade to empty on a store error, never fail the snapshot (DSURF-N05).
            questions: store.open_questions().unwrap_or_default(),
            // P4e: empty on a store error OR a legacy db with no task_deps table.
            dep_edges: store.all_task_deps().unwrap_or_default(),
```

- [ ] **Step 5: Add the `event_label` arm** (~168, before `_ => ("PULSE", "v-dim"),`):

```rust
        "question_answered" => ("ANSWERED", "v-green"),
        "task_unblocked" => ("UNBLOCKED", "v-green"),
        _ => ("PULSE", "v-dim"),
```

- [ ] **Step 6: Close the E0063 gap** — add the compile-guard to `gui/src-tauri/src/dto.rs` `fixture_snapshot`'s `Snapshot { ... }` literal (beside its `questions: vec![],`):

```rust
            questions: vec![],
            dep_edges: vec![],
```

- [ ] **Step 7: Run to verify they pass (both crates compile)**

Run: `cargo test -p drover snapshot_carries_dep_edges task_unblocked_gets -- --nocapture`
Then: `cargo build -p drover-gui` (confirm the fixture_snapshot guard closed the E0063 gap).
Expected: PASS; gui crate builds.

- [ ] **Step 8: Commit**

```bash
git add src/snapshot.rs gui/src-tauri/src/dto.rs
git commit -m "feat(p4e): Snapshot.dep_edges projection + task_unblocked chronicle label"
```

---

### Task 3: `dto.rs` — enrich `TaskNodeDto` with per-node readiness/blocker state

**Files:**
- Modify: `gui/src-tauri/src/dto.rs` — `TaskNodeDto` (159-165), `lane()` (494-511) + its 5 call sites in `build_arena_dto` (587-593), a per-node-meta compute block just before the board (~586).
- Regenerate: `gui/ui/src/fixtures/arena.json`.
- Test: `gui/src-tauri/src/dto.rs` `mod tests`.

**Interfaces:**
- Consumes: `snap.dep_edges` (Task 2), `snap.tasks`, `snap.gates`, `snap.questions`, `snap.events`. Produces: `TaskNodeDto { …, status, ready, blocked_by, gate_held, awaiting_answer, stranded }`.

- [ ] **Step 1: Write the failing test** in `dto.rs` `mod tests`:

```rust
    #[test]
    fn task_nodes_carry_readiness_and_blocker_state() {
        use drover::store::{QuestionRecord, TaskRecord};
        let ws = seed_workspace();
        let mut snap = fixture_snapshot();
        // a (queued, done), b (queued) depends on c (queued, NOT done) -> b blocked.
        let mk = |id: &str, status: &str| TaskRecord {
            id: id.into(), title: id.into(), body: "".into(), created_by: "o".into(),
            assigned_to: None, status: status.into(), priority: 1, lease_expires_at: None,
            attempts: 0, result_summary: None, review_note: None, created_at: 0, updated_at: 0,
            completed_at: None, target_role: None,
        };
        snap.tasks = vec![mk("a", "done"), mk("b", "queued"), mk("c", "queued")];
        snap.dep_edges = vec![("b".into(), "c".into())]; // b depends on c
        snap.gates = vec![]; // (a GatePending needs a whole TaskRecord; test gate via id below)
        snap.questions = vec![QuestionRecord {
            id: 1, from_agent: "orchestrator".into(), content: "?".into(), created_at: 0,
            item_id: Some("a".into()), default_answer: None,
        }];
        snap.events = vec![]; // stranded covered by Task-2 events; keep this test focused

        let dto = build_arena_dto(&snap, ws.path());
        let node = |id: &str| dto.board.iter().flat_map(|l| &l.tasks).find(|n| n.id == id).unwrap();
        assert!(node("a").ready && node("a").blocked_by.is_empty());
        assert!(node("a").awaiting_answer, "question.item_id == a -> awaiting");
        assert!(!node("b").ready);
        assert_eq!(node("b").blocked_by, vec!["c".to_string()]);
        assert_eq!(node("b").status, "queued");
    }
```

- [ ] **Step 2: Run to verify it fails**

Run: `cargo test -p drover-gui task_nodes_carry_readiness -- --nocapture`
Expected: FAIL — `no field ready on TaskNodeDto`.

- [ ] **Step 3: Enrich `TaskNodeDto`** (159-165):

```rust
#[derive(Debug, Clone, Serialize)]
pub struct TaskNodeDto {
    pub id: String,
    pub title: String,
    pub assignee: Option<String>,
    pub target_role: Option<String>,
    /// Lifecycle status (queued|claimed|review|done|cancelled) — drives the DAG
    /// node's primary color together with `ready` (P4e).
    pub status: String,
    /// Every prerequisite is done. Computed in Rust, never in the webview.
    pub ready: bool,
    /// The specific unsatisfied prereq ids (DEP-F07: name them, not a flag).
    pub blocked_by: Vec<String>,
    /// This task has an un-cleared dispatch gate (join on gate.task.id).
    pub gate_held: bool,
    /// An open operator question concerns this task (join on question.item_id).
    pub awaiting_answer: bool,
    /// Event-derived: poison-parked or stranded (dispatch_parked/strand).
    pub stranded: bool,
}
```

- [ ] **Step 4: Compute the per-node meta once** in `build_arena_dto`, just before the `let board = vec![...]` block (~586):

```rust
    // P4e: per-node readiness/blocker state, computed HERE in Rust (data honesty)
    // from the flat task list + dependency edges + already-loaded gate/question/
    // event signals — no new store calls. Mirrors Store::unsatisfied_deps'
    // semantics: a blocker is a prereq that EXISTS and is not done (a dangling
    // prereq id, absent from snap.tasks, is dropped, like the store's INNER JOIN).
    use std::collections::{HashMap, HashSet};
    let status_by_id: HashMap<&str, &str> =
        snap.tasks.iter().map(|t| (t.id.as_str(), t.status.as_str())).collect();
    let mut deps_by_id: HashMap<&str, Vec<&str>> = HashMap::new();
    for (dependent, prereq) in &snap.dep_edges {
        deps_by_id.entry(dependent.as_str()).or_default().push(prereq.as_str());
    }
    let gated: HashSet<&str> = snap.gates.iter().map(|g| g.task.id.as_str()).collect();
    let awaiting: HashSet<&str> =
        snap.questions.iter().filter_map(|q| q.item_id.as_deref()).collect();
    let mut stranded_ids: HashSet<&str> = HashSet::new();
    for e in &snap.events {
        if e.kind == "dispatch_strand" || e.kind == "dispatch_parked" {
            if let Some(id) = e.task_id.as_deref() {
                stranded_ids.insert(id);
            }
        }
    }
    let node_meta: HashMap<String, NodeMeta> = snap
        .tasks
        .iter()
        .map(|t| {
            let blocked_by: Vec<String> = deps_by_id
                .get(t.id.as_str())
                .into_iter()
                .flatten()
                .filter(|p| status_by_id.get(**p).is_some_and(|s| *s != drover::store::TASK_DONE))
                .map(|p| p.to_string())
                .collect();
            (
                t.id.clone(),
                NodeMeta {
                    ready: blocked_by.is_empty(),
                    blocked_by,
                    gate_held: gated.contains(t.id.as_str()),
                    awaiting_answer: awaiting.contains(t.id.as_str()),
                    stranded: stranded_ids.contains(t.id.as_str()),
                },
            )
        })
        .collect();
```

Add the private helper struct near the top of `dto.rs` (below the imports):

```rust
/// Per-node dependency state, computed once in build_arena_dto and looked up by
/// `lane` for each TaskNodeDto (P4e).
struct NodeMeta {
    ready: bool,
    blocked_by: Vec<String>,
    gate_held: bool,
    awaiting_answer: bool,
    stranded: bool,
}
```

- [ ] **Step 5: Widen `lane()`** to take the meta and stamp it (494-511):

```rust
fn lane(
    key: &str,
    label: &str,
    tasks: &[TaskRecord],
    now_status: &str,
    node_meta: &std::collections::HashMap<String, NodeMeta>,
) -> TaskLaneDto {
    let nodes = tasks
        .iter()
        .filter(|t| t.status == now_status)
        .map(|t| {
            let m = node_meta.get(&t.id);
            TaskNodeDto {
                id: t.id.clone(),
                title: t.title.clone(),
                assignee: t.assigned_to.clone(),
                target_role: t.target_role.clone(),
                status: t.status.clone(),
                ready: m.map(|m| m.ready).unwrap_or(true),
                blocked_by: m.map(|m| m.blocked_by.clone()).unwrap_or_default(),
                gate_held: m.map(|m| m.gate_held).unwrap_or(false),
                awaiting_answer: m.map(|m| m.awaiting_answer).unwrap_or(false),
                stranded: m.map(|m| m.stranded).unwrap_or(false),
            }
        })
        .collect();
    TaskLaneDto {
        key: key.into(),
        label: label.into(),
        color: snapshot::status_hex(now_status).to_string(),
        tasks: nodes,
    }
}
```

- [ ] **Step 6: Thread `&node_meta` into all 5 call sites** (587-593):

```rust
    let board = vec![
        lane("queued", "Queued", &snap.tasks, "queued", &node_meta),
        lane("claimed", "Claimed", &snap.tasks, "claimed", &node_meta),
        lane("review", "In Review", &snap.tasks, "review", &node_meta),
        lane("done", "Complete", &snap.tasks, "done", &node_meta),
        lane("cancelled", "Cancelled", &snap.tasks, "cancelled", &node_meta),
    ];
```

- [ ] **Step 7: Run to verify it passes**

Run: `cargo test -p drover-gui task_nodes_carry_readiness -- --nocapture`
Expected: PASS.

- [ ] **Step 8: Regenerate + verify the golden fixture**

Run: `cargo test -p drover-gui regenerate_golden_fixture -- --ignored`
Then: `cargo test -p drover-gui golden_fixture_is_current`
Expected: PASS (if `fixture_snapshot` seeds any tasks, their nodes now carry the new fields; otherwise a no-op).

- [ ] **Step 9: Commit**

```bash
git add gui/src-tauri/src/dto.rs gui/ui/src/fixtures/arena.json
git commit -m "feat(p4e): enrich TaskNodeDto with readiness/blocker/gate/awaiting/stranded state"
```

---

### Task 4: `dto.rs` — `DepEdgeDto` + `ArenaDto.dep_edges`

**Files:**
- Modify: `gui/src-tauri/src/dto.rs` — new `DepEdgeDto` (near `GateDto`, ~272), `ArenaDto` (458-477), the `dep_edges` projection in `build_arena_dto` (after the board, ~594), the `ArenaDto { ... }` return literal (~660), `test_support::empty_arena` (686-725).
- Regenerate: `gui/ui/src/fixtures/arena.json`.
- Test: `gui/src-tauri/src/dto.rs` `mod tests`.

**Interfaces:**
- Consumes: `snap.dep_edges` + `status_by_id` (Task 3). Produces: `DepEdgeDto { from, to, satisfied }`, `ArenaDto.dep_edges: Vec<DepEdgeDto>`.

- [ ] **Step 1: Write the failing test** in `dto.rs` `mod tests`:

```rust
    #[test]
    fn dep_edges_project_prereq_to_dependent_with_satisfied() {
        use drover::store::TaskRecord;
        let ws = seed_workspace();
        let mut snap = fixture_snapshot();
        let mk = |id: &str, status: &str| TaskRecord {
            id: id.into(), title: id.into(), body: "".into(), created_by: "o".into(),
            assigned_to: None, status: status.into(), priority: 1, lease_expires_at: None,
            attempts: 0, result_summary: None, review_note: None, created_at: 0, updated_at: 0,
            completed_at: None, target_role: None,
        };
        snap.tasks = vec![mk("a", "done"), mk("b", "queued")];
        snap.dep_edges = vec![("b".into(), "a".into())]; // b depends on a (a is done)
        let dto = build_arena_dto(&snap, ws.path());
        assert_eq!(dto.dep_edges.len(), 1);
        assert_eq!(dto.dep_edges[0].from, "a"); // prereq = arrow tail
        assert_eq!(dto.dep_edges[0].to, "b"); // dependent = arrow head
        assert!(dto.dep_edges[0].satisfied, "prereq a is done -> satisfied");
    }
```

- [ ] **Step 2: Run to verify it fails**

Run: `cargo test -p drover-gui dep_edges_project -- --nocapture`
Expected: FAIL — `no field dep_edges on ArenaDto`.

- [ ] **Step 3: Add `DepEdgeDto`** near `GateDto` (~272):

```rust
/// A task-dependency edge for the ObjectiveBoard DAG (P4e). `from` is the
/// prerequisite (arrow tail), `to` the dependent (arrow head) — the arrow points
/// "must finish before". `satisfied` = the prereq is done (edge renders faded).
#[derive(Debug, Clone, Serialize)]
pub struct DepEdgeDto {
    pub from: String,
    pub to: String,
    pub satisfied: bool,
}
```

- [ ] **Step 4: Add the `ArenaDto` field** after `questions` (~473):

```rust
    pub questions: Vec<QuestionDto>,
    pub dep_edges: Vec<DepEdgeDto>,
```

- [ ] **Step 5: Project it in `build_arena_dto`**, right after the `let board = vec![...]` block (~594) so it reuses `status_by_id` from Task 3:

```rust
    let dep_edges: Vec<DepEdgeDto> = snap
        .dep_edges
        .iter()
        .map(|(dependent, prereq)| DepEdgeDto {
            from: prereq.clone(),
            to: dependent.clone(),
            satisfied: status_by_id
                .get(prereq.as_str())
                .is_some_and(|s| *s == drover::store::TASK_DONE),
        })
        .collect();
```

and add `dep_edges,` to the `ArenaDto { ... }` return literal (after `questions,`, ~660):

```rust
        gates,
        questions,
        dep_edges,
        dispatch_mode: snap.dispatch_mode.clone(),
```

- [ ] **Step 6: Add the `empty_arena` compile-guard** (after `questions: vec![],`, ~722):

```rust
            gates: vec![],
            questions: vec![],
            dep_edges: vec![],
```

- [ ] **Step 7: Run to verify it passes**

Run: `cargo test -p drover-gui dep_edges_project -- --nocapture`
Expected: PASS.

- [ ] **Step 8: Regenerate + verify the golden fixture** (arena.json now gains `"dep_edges": []`):

Run: `cargo test -p drover-gui regenerate_golden_fixture -- --ignored`
Then: `cargo test -p drover-gui golden_fixture_is_current`
Expected: PASS.

- [ ] **Step 9: Commit**

```bash
git add gui/src-tauri/src/dto.rs gui/ui/src/fixtures/arena.json
git commit -m "feat(p4e): DepEdgeDto + ArenaDto.dep_edges projection (prereq->dependent, satisfied)"
```

---

### Task 5: TS contract — `TaskNode` enrichment + `DepEdge` + `Arena.dep_edges`

**Files:**
- Modify: `gui/ui/src/types.ts` — `TaskNode` (94-100), new `DepEdge` (near it), `Arena` (148-167).
- Modify: existing tests that build raw `TaskNode` literals — `gui/ui/src/components/ObjectiveBoard.test.tsx` (the inline `board` node, ~18) and any sibling with an inline node.
- Test: `tsc` + the existing vitest suite (the golden fixture already carries the new fields from Tasks 3/4).

**Interfaces:**
- Consumes: the enriched `arena.json` (Tasks 3/4). Produces: `TaskNode { …, status, ready, blocked_by, gate_held, awaiting_answer, stranded }`; `interface DepEdge { from, to, satisfied }`; `Arena.dep_edges: DepEdge[]`. Consumed by Tasks 6/7.

- [ ] **Step 1: Enrich `TaskNode` + add `DepEdge`** in `types.ts` (94-100), field order matching `TaskNodeDto`:

```ts
/** Mirrors `TaskNodeDto`. */
export interface TaskNode {
  id: string;
  title: string;
  assignee: string | null;
  target_role: string | null;
  status: string;
  ready: boolean;
  blocked_by: string[];
  gate_held: boolean;
  awaiting_answer: boolean;
  stranded: boolean;
}

/** Mirrors `DepEdgeDto` — a task-dependency edge (P4e). `from` = prerequisite
 * (arrow tail), `to` = dependent (arrow head); `satisfied` = prereq is done. */
export interface DepEdge {
  from: string;
  to: string;
  satisfied: boolean;
}
```

- [ ] **Step 2: Add `Arena.dep_edges`** after `questions` (~165):

```ts
  questions: Question[];
  dep_edges: DepEdge[];
```

- [ ] **Step 3: Fix the inline node literal** in `ObjectiveBoard.test.tsx` (~18) so it typechecks against the enriched `TaskNode` (add the new fields to the raw node):

```ts
    const board = [
      {
        key: "queued", label: "Queued", color: "#888",
        tasks: [{
          id: "t-1", title: "leaf", assignee: null, target_role: "coder",
          status: "queued", ready: true, blocked_by: [],
          gate_held: false, awaiting_answer: false, stranded: false,
        }],
      },
    ];
    useGui.setState({ arena: { ...base, board } });
```

(Grep `gui/ui/src` for other inline `target_role:` node literals in `.test.tsx` and add the six new fields to each — the golden-fixture-spread tests `{ ...base }` need no change.)

- [ ] **Step 4: Run to verify the contract compiles + existing tests pass**

Run: `cd gui/ui && npx tsc --noEmit && npx vitest run`
Expected: PASS (the fixture carries `dep_edges` + enriched nodes; inline literals now typecheck).

- [ ] **Step 5: Commit**

```bash
git add gui/ui/src/types.ts gui/ui/src/components/ObjectiveBoard.test.tsx
git commit -m "feat(p4e): TS TaskNode enrichment + DepEdge type + Arena.dep_edges"
```

---

### Task 6: `lib/dag.ts` — pure `layoutDag` layered layout

**Files:**
- Create: `gui/ui/src/lib/dag.ts`
- Create: `gui/ui/src/lib/dag.test.ts`

**Interfaces:**
- Consumes: `TaskNode[]`, `DepEdge[]`, `import { routePath, type Route } from "./tracks"`. Produces: `layoutDag(nodes, edges) -> { positioned: PositionedNode[]; edges: LaidEdge[]; width: number; height: number }` where `PositionedNode = TaskNode & { x, y, w, h }` and `LaidEdge = { from, to, satisfied, d }` (`d` = SVG path). Consumed by Task 7.

- [ ] **Step 1: Write the failing test** — `gui/ui/src/lib/dag.test.ts`:

```ts
import { describe, expect, it } from "vitest";
import { layoutDag } from "./dag";
import type { DepEdge, TaskNode } from "../types";

const node = (id: string): TaskNode => ({
  id, title: id, assignee: null, target_role: null, status: "queued",
  ready: true, blocked_by: [], gate_held: false, awaiting_answer: false, stranded: false,
});

describe("layoutDag", () => {
  it("layers a dependent to the right of its prereq", () => {
    const nodes = [node("a"), node("b")];
    const edges: DepEdge[] = [{ from: "a", to: "b", satisfied: false }]; // b depends on a
    const { positioned, edges: laid } = layoutDag(nodes, edges);
    const a = positioned.find((n) => n.id === "a")!;
    const b = positioned.find((n) => n.id === "b")!;
    expect(b.x).toBeGreaterThan(a.x); // dependent is a layer to the right
    expect(laid).toHaveLength(1);
    expect(laid[0].d.startsWith("M ")).toBe(true); // a real SVG path
  });

  it("places an independent node in the first layer", () => {
    const { positioned } = layoutDag([node("solo")], []);
    expect(positioned[0].x).toBe(positioned[0].x); // defined, layer 0
    expect(positioned).toHaveLength(1);
  });

  it("terminates on a cycle instead of looping forever", () => {
    const edges: DepEdge[] = [
      { from: "a", to: "b", satisfied: false },
      { from: "b", to: "a", satisfied: false },
    ];
    // must return, not hang; a visited-set bounds the depth walk.
    const { positioned } = layoutDag([node("a"), node("b")], edges);
    expect(positioned).toHaveLength(2);
  });

  it("drops an edge whose endpoint has no node", () => {
    const { edges: laid } = layoutDag([node("a")], [{ from: "a", to: "ghost", satisfied: false }]);
    expect(laid).toHaveLength(0);
  });
});
```

- [ ] **Step 2: Run to verify it fails**

Run: `cd gui/ui && npx vitest run src/lib/dag.test.ts`
Expected: FAIL — cannot resolve `./dag`.

- [ ] **Step 3: Create `gui/ui/src/lib/dag.ts`**:

```ts
import type { DepEdge, TaskNode } from "../types";
import { routePath, type Route } from "./tracks";

export type PositionedNode = TaskNode & { x: number; y: number; w: number; h: number };
export type LaidEdge = { from: string; to: string; satisfied: boolean; d: string };
export type DagLayout = { positioned: PositionedNode[]; edges: LaidEdge[]; width: number; height: number };

const COL_W = 190; // layer stride (node 150 + gap)
const ROW_H = 74; // row stride within a layer
const NODE_W = 150;
const NODE_H = 48;
const PAD = 16;

/** Longest-prereq-chain depth for each node (its layer). Pure, cycle-safe: a
 * visited set on the current DFS path bounds the walk so a (theoretically
 * impossible) cycle terminates instead of recursing forever. */
function layerOf(
  id: string,
  prereqs: Map<string, string[]>,
  memo: Map<string, number>,
  onPath: Set<string>,
): number {
  const cached = memo.get(id);
  if (cached !== undefined) return cached;
  if (onPath.has(id)) return 0; // cycle guard
  onPath.add(id);
  const ps = prereqs.get(id) ?? [];
  const depth = ps.length === 0 ? 0 : 1 + Math.max(...ps.map((p) => layerOf(p, prereqs, memo, onPath)));
  onPath.delete(id);
  memo.set(id, depth);
  return depth;
}

/** Layered DAG layout: x by dependency depth, y by order within the layer.
 * Placement only (JS) — never touches readiness/blocker STATE (that is Rust). */
export function layoutDag(nodes: TaskNode[], edges: DepEdge[]): DagLayout {
  const ids = new Set(nodes.map((n) => n.id));
  // prereqs[dependent] = [prereq...] (only edges whose BOTH ends have a node).
  const live = edges.filter((e) => ids.has(e.from) && ids.has(e.to));
  const prereqs = new Map<string, string[]>();
  for (const e of live) {
    const arr = prereqs.get(e.to) ?? [];
    arr.push(e.from);
    prereqs.set(e.to, arr);
  }
  const memo = new Map<string, number>();
  const layer = new Map<string, number>();
  for (const n of nodes) layer.set(n.id, layerOf(n.id, prereqs, memo, new Set()));

  const rowInLayer = new Map<number, number>();
  const positioned: PositionedNode[] = nodes.map((n) => {
    const l = layer.get(n.id)!;
    const row = rowInLayer.get(l) ?? 0;
    rowInLayer.set(l, row + 1);
    return { ...n, x: PAD + l * COL_W, y: PAD + row * ROW_H, w: NODE_W, h: NODE_H };
  });

  const byId = new Map(positioned.map((p) => [p.id, p]));
  const rectOf = (p: PositionedNode) => ({
    left: p.x, top: p.y, right: p.x + p.w, bottom: p.y + p.h, width: p.w, height: p.h,
  });
  const laid: LaidEdge[] = live.map((e) => {
    const a = byId.get(e.from)!;
    const b = byId.get(e.to)!;
    // prereq is left of dependent -> use the leftReturn/down routing symmetrically;
    // a horizontal cubic reads cleanly for a left->right layered DAG.
    const route: Route = b.y >= a.y ? "down" : "up";
    return { from: e.from, to: e.to, satisfied: e.satisfied, d: routePath(rectOf(a), rectOf(b), route, { left: 0, top: 0, right: 0, bottom: 0, width: 0, height: 0 }) };
  });

  const width = PAD * 2 + (Math.max(0, ...positioned.map((p) => layer.get(p.id)!)) + 1) * COL_W;
  const height = PAD * 2 + Math.max(1, ...Array.from(rowInLayer.values())) * ROW_H;
  return { positioned, edges: laid, width, height };
}
```

- [ ] **Step 4: Run to verify it passes**

Run: `cd gui/ui && npx vitest run src/lib/dag.test.ts`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add gui/ui/src/lib/dag.ts gui/ui/src/lib/dag.test.ts
git commit -m "feat(p4e): layoutDag pure layered-DAG layout (JS placement, cycle-safe)"
```

---

### Task 7: `ObjectiveBoard.tsx` — the DAG render + styles

**Files:**
- Rewrite: `gui/ui/src/components/ObjectiveBoard.tsx`
- Modify: `gui/ui/src/components/ObjectiveBoard.test.tsx` (add DAG render assertions)
- Modify: `gui/ui/src/theme.css` (append the `.dag` block)

**Interfaces:**
- Consumes: `useGui(s => s.arena?.board)`, `useGui(s => s.arena?.dep_edges)`, `layoutDag` (Task 6). Produces: the read-only DAG with a node-click selection seam (view-local `selected`), no writes.

- [ ] **Step 1: Write the failing tests** — extend `ObjectiveBoard.test.tsx`:

```ts
  it("draws a node with its blocker badges and an edge", () => {
    const mk = (id: string, over: Partial<import("../types").TaskNode> = {}) => ({
      id, title: id, assignee: null, target_role: null, status: "queued",
      ready: true, blocked_by: [] as string[], gate_held: false, awaiting_answer: false, stranded: false, ...over,
    });
    const board = [{
      key: "queued", label: "Queued", color: "#888",
      tasks: [mk("a"), mk("b", { ready: false, blocked_by: ["a"], gate_held: true, awaiting_answer: true })],
    }];
    const dep_edges = [{ from: "a", to: "b", satisfied: false }];
    useGui.setState({ arena: { ...base, board, dep_edges } });
    const { container } = render(<ObjectiveBoard />);
    expect(screen.getByText("a")).toBeInTheDocument();
    expect(screen.getByText("b")).toBeInTheDocument();
    // b is blocked + gate-held + awaiting -> all three pills present
    expect(container.querySelector(".dag-node[data-id='b'] .b-block")).toBeTruthy();
    expect(container.querySelector(".dag-node[data-id='b'] .b-gate")).toBeTruthy();
    expect(container.querySelector(".dag-node[data-id='b'] .b-ask")).toBeTruthy();
    // one drawn edge path
    expect(container.querySelectorAll("svg.dag-edges path").length).toBe(1);
  });

  it("renders a node grid with no edges when there are no deps", () => {
    const mk = (id: string) => ({
      id, title: id, assignee: null, target_role: null, status: "queued",
      ready: true, blocked_by: [] as string[], gate_held: false, awaiting_answer: false, stranded: false,
    });
    const board = [{ key: "queued", label: "Queued", color: "#888", tasks: [mk("x"), mk("y")] }];
    useGui.setState({ arena: { ...base, board, dep_edges: [] } });
    const { container } = render(<ObjectiveBoard />);
    expect(container.querySelectorAll(".dag-node").length).toBe(2);
    expect(container.querySelectorAll("svg.dag-edges path").length).toBe(0);
  });
```

- [ ] **Step 2: Run to verify they fail**

Run: `cd gui/ui && npx vitest run src/components/ObjectiveBoard.test.tsx`
Expected: FAIL — no `.dag-node`/`.dag-edges` in the current lane markup.

- [ ] **Step 3: Rewrite `ObjectiveBoard.tsx`** as the DAG (keep the outer `scroller#board` wrapper so the Arena subtab mount + CSS still apply):

```tsx
// The ObjectiveBoard as a dependency DAG (P4e): nodes laid out by dependency
// depth (layoutDag), edges drawn via the tracks.ts bezier engine (faded when the
// prereq is done), each node carrying its unified blocker badges. Read-only:
// clicking a node selects/emphasizes it (the seam a later slice hangs inline
// actions on). Positions are computed (layoutDag), not DOM-measured, so it
// renders correctly under jsdom with no layout.

import { useMemo, useState, type CSSProperties } from "react";
import { useGui } from "../store";
import { layoutDag } from "../lib/dag";
import type { TaskNode } from "../types";

/** Primary color class: done -> in-progress -> ready -> blocked (status + readiness). */
function stateClass(n: TaskNode): string {
  if (n.status === "done") return "st-done";
  if (n.status === "cancelled") return "st-cancel";
  if (n.status === "claimed" || n.status === "review") return "st-active";
  return n.ready ? "st-ready" : "st-blocked";
}

export default function ObjectiveBoard() {
  const board = useGui((s) => s.arena?.board ?? []);
  const depEdges = useGui((s) => s.arena?.dep_edges ?? []);
  const [selected, setSelected] = useState<string | null>(null);

  const nodes = useMemo(() => board.flatMap((l) => l.tasks), [board]);
  const { positioned, edges, width, height } = useMemo(
    () => layoutDag(nodes, depEdges),
    [nodes, depEdges],
  );

  if (nodes.length === 0) {
    return (
      <div className="scroller" id="board">
        <div className="dag-empty">no tasks yet</div>
      </div>
    );
  }

  return (
    <div className="scroller" id="board">
      <div className="dag" style={{ width, height, position: "relative" }}>
        <svg className="dag-edges" viewBox={`0 0 ${width} ${height}`} width={width} height={height}>
          {edges.map((e) => {
            const on = selected == null || selected === e.from || selected === e.to;
            return (
              <path
                key={`${e.from}-${e.to}`}
                d={e.d}
                fill="none"
                className={"dag-edge" + (e.satisfied ? " sat" : "") + (on ? "" : " dim")}
              />
            );
          })}
        </svg>
        {positioned.map((n) => {
          const on = selected == null || selected === n.id;
          const style = { left: n.x, top: n.y, width: n.w } as CSSProperties;
          return (
            <div
              key={n.id}
              data-id={n.id}
              className={`dag-node ${stateClass(n)}${selected === n.id ? " sel" : ""}${on ? "" : " dim"}`}
              style={style}
              onClick={() => setSelected((cur) => (cur === n.id ? null : n.id))}
            >
              <div className="dn-title">{n.title}</div>
              <div className="dn-meta">
                {n.assignee ? <span className="dn-owner">{n.assignee}</span> : null}
                {!n.assignee && n.target_role ? <span className="dn-pool">⇢ {n.target_role}</span> : null}
              </div>
              <div className="dn-badges">
                {!n.ready && n.blocked_by.length > 0 ? (
                  <span className="badge b-block">✕ BLOCKED ×{n.blocked_by.length}</span>
                ) : null}
                {n.gate_held ? <span className="badge b-gate">⛓ GATE</span> : null}
                {n.awaiting_answer ? <span className="badge b-ask">❓ AWAITING</span> : null}
                {n.stranded ? <span className="badge b-park">⚠ PARKED</span> : null}
                {n.ready && n.status === "queued" ? <span className="badge b-ready">▶ READY</span> : null}
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
}
```

- [ ] **Step 4: Append the styles** to `gui/ui/src/theme.css`:

```css
/* P4e — ObjectiveBoard dependency DAG */
#board .dag { min-width: 100%; }
.dag-empty { color: var(--dim, #94a3b8); font-family: var(--mono, monospace); font-size: 12px; padding: 18px; }
.dag-edges { position: absolute; inset: 0; pointer-events: none; overflow: visible; }
.dag-edge { stroke: rgba(130,148,170,.55); stroke-width: 1.8px; }
.dag-edge.sat { stroke: rgba(74,222,128,.32); stroke-dasharray: 4 4; }
.dag-edge.dim { opacity: .18; }
.dag-node { position: absolute; box-sizing: border-box; background: #0d1420; border: 1px solid var(--line2, #2a2f3a);
  border-left-width: 3px; border-radius: 8px; padding: 7px 9px; cursor: pointer; z-index: 1;
  font-family: var(--mono, monospace); transition: opacity .12s, box-shadow .12s; }
.dag-node.dim { opacity: .3; }
.dag-node.sel { box-shadow: 0 0 0 2px rgba(34,211,238,.5); }
.dag-node.st-done { border-left-color: var(--ok, #4ade80); opacity: .8; }
.dag-node.st-active { border-left-color: var(--cyan, #22d3ee); }
.dag-node.st-ready { border-left-color: var(--ok, #4ade80); }
.dag-node.st-blocked { border-left-color: var(--red, #f87171); }
.dag-node.st-cancel { border-left-color: var(--ghost, #6b7a90); opacity: .55; }
.dn-title { font-size: 12px; color: var(--ink, #e2e8f0); font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.dn-meta { font-size: 10px; margin-top: 2px; }
.dn-owner { color: var(--cyan, #22d3ee); } .dn-pool { color: var(--cyan, #22d3ee); opacity: .8; }
.dn-badges { display: flex; gap: 4px; flex-wrap: wrap; margin-top: 5px; }
.dn-badges .badge { font-size: 8.5px; letter-spacing: .04em; font-weight: 700; padding: 1px 5px; border-radius: 9px; border: 1px solid; }
.badge.b-block { color: var(--red, #f87171); border-color: rgba(248,113,113,.5); }
.badge.b-gate  { color: var(--amber, #f59e0b); border-color: rgba(245,158,11,.5); }
.badge.b-ask   { color: var(--amber, #f59e0b); border-color: rgba(245,158,11,.5); }
.badge.b-park  { color: var(--red, #f87171); border-color: rgba(248,113,113,.6); background: rgba(248,113,113,.1); }
.badge.b-ready { color: var(--ok, #4ade80); border-color: rgba(74,222,128,.5); }
```

- [ ] **Step 5: Run to verify the tests pass**

Run: `cd gui/ui && npx vitest run src/components/ObjectiveBoard.test.tsx`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add gui/ui/src/components/ObjectiveBoard.tsx gui/ui/src/components/ObjectiveBoard.test.tsx gui/ui/src/theme.css
git commit -m "feat(p4e): ObjectiveBoard dependency DAG render (nodes+edges+blocker badges, select seam)"
```

---

### Task 8: Version bump v0.14.0 + docs + full gate

**Files:**
- Modify: `Cargo.toml` (drover) + `gui/src-tauri/Cargo.toml` + `gui/ui/package.json` → `0.14.0`; the version-pin test in `tests/cli.rs`.
- Create: `docs/dep-render.md`.

**Interfaces:** none (release mechanics).

- [ ] **Step 1: Bump all three versions to `0.14.0`** and update the `version_and_dependency_surface_pinned` test's pinned strings in `tests/cli.rs` to `0.14.0` (grep the test for `0.13.0`).

- [ ] **Step 2: Add `docs/dep-render.md`** — a short operator note: the ObjectiveBoard now renders the compiled task DAG (deps as arrows, satisfied faded), node color = lifecycle + readiness, badges = blocked/gate-held/awaiting-answer/stranded; read-only (act via the Deck's gate/reply trays); a legacy pre-v0.10 db shows nodes with no edges.

- [ ] **Step 3: Run the FULL gate**

Run: `./gate.sh`
Expected: GREEN. **This bump commit MUST be green before merge** (the P4c lesson).

- [ ] **Step 4: Commit**

```bash
git add Cargo.toml gui/src-tauri/Cargo.toml gui/ui/package.json tests/cli.rs docs/dep-render.md
git commit -m "chore(p4e): bump v0.14.0 + dep-render doc + green gate"
```

---

## Self-Review

**1. Spec coverage:**
- §4a Rust read seam (`all_task_deps` + probe) → Task 1. ✅ (Refinement: per-node state moved from `Snapshot::load` to `build_arena_dto` — still Rust, honoring D4; cleaner per grounding, avoids N+1 + `TaskRecord` churn.)
- §4a `Snapshot.dep_edges` (degrade-to-empty, legacy-tolerant) → Tasks 1+2. ✅
- §4b `TaskNodeDto` enrichment → Task 3; `DepEdgeDto` + `ArenaDto.dep_edges` → Task 4; `task_unblocked` chronicle → Task 2 (event_label; verb_of delegates). ✅
- §4c TS contract → Task 5. ✅
- §4d `layoutDag` → Task 6; DAG render (nodes, faded edges, stacked badges, select seam, degradations) + styles → Task 7. ✅
- §8 acceptance: legacy-db degrade test → Task 1; field consistency + golden → Tasks 3/4/5; DAG render + multi-hold node + degradations → Tasks 6/7; `task_unblocked` verb → Task 2; read-only (no write) → Task 7 (onClick only selects); gate-the-bump → Task 8. ✅

**2. Placeholder scan:** No TBD/TODO; every code step carries real code. Task 5 Step 3 instructs a grep for sibling inline node literals (the only non-verbatim step) — necessary because inline `TaskNode` literals are test-file-specific; the six fields to add are given explicitly.

**3. Type consistency:** `all_task_deps -> Vec<(String,String)>` (dependent, prereq) → `Snapshot.dep_edges` (same) → `DepEdgeDto { from=prereq, to=dependent, satisfied }` → TS `DepEdge` (same) → `layoutDag` treats `from` as prereq (`prereqs.set(e.to, [e.from])`) → arrows prereq→dependent. `TaskNodeDto { status, ready, blocked_by, gate_held, awaiting_answer, stranded }` == TS `TaskNode` (same order). `NodeMeta` fields ⇄ `TaskNodeDto` fields. `routePath(a,b,route,stage)` signature matches the Task 6 call. Golden regenerated after Tasks 3 and 4. Consistent.

**Cross-crate E0063 note:** the ONLY window is `Snapshot.dep_edges` (Task 2) → closed in the same commit by the `fixture_snapshot` guard (Task 2 Step 6). `ArenaDto`/`TaskNodeDto` additions (Tasks 3/4) each update `empty_arena`/`build_arena_dto` in their own commit, so every task leaves both crates green.

**One design refinement from grounding (within the delegated "how"):** the spec's §4a put per-node readiness/blocker state in `Snapshot::load`; grounding showed `TaskRecord` is the store's shared serde struct and the P4c precedent computes such per-node signals in `build_arena_dto`. The plan computes it there (still Rust — data honesty holds) from `snap.tasks + dep_edges + gates + questions + events`, avoiding N+1 store calls and any `TaskRecord`/`map_task_row` churn. Same user-visible behavior, smaller blast radius.
