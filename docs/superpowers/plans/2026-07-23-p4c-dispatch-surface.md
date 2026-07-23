# P4c — Dispatch & Gate Command Surface Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Surface drover's P4b-2 auto-dispatch/gate engine in the GUI — a pending-gates tray, dispatch-mode indicator + selector, strand/parked alerts, and pooled `target_role` badges — plus token-free approve/hold + mode writes, all additive.

**Architecture:** The read seam is additive DTO state carried on `Snapshot` (populated in `Snapshot::load`, which holds `&Store` + `&Path`) and copied into `ArenaDto` by `build_arena_dto` (a pure snap→dto transform with no `Store` handle). Strand/parked alerts derive from the `dispatch_strand`/`dispatch_parked` events already in `snap.events` (readiness/attempt operands are not on the read-only `Snapshot`). Writes reuse the existing `herd_action` shell-out funnel (3 new `ALLOWED` rows) via `Deck.fire`; the gates tray lives on the write-capable Command Deck (the HUD is a separate read-only view), strand/parked alerts render read-only in the HUD's `SystemAlerts`, the mode selector on `MissionControlBar`.

**Tech Stack:** Rust (drover lib + `drover-gui` Tauri crate), TypeScript/React + zustand + Vite (`gui/ui`), vitest + @testing-library/react.

## Global Constraints

- **No new dependencies** (BACK-N08/DISP-N03 discipline) — plain queries + additive DTO fields only.
- **No new Tauri `#[command]`, no `generate_handler!` edit, no new `api.ts` function** — writes reuse `herd_action` (`ALLOWED` table rows only).
- **No optimistic UI update** — `Deck.fire` shells the verb, ledgers, toasts on failure, and relies on the next watcher tick to repaint (DSURF-N04). New verbs follow the same fire-then-observe path.
- **Read-only DB model preserved** — the GUI holds no writable DB handle; new reads go through `Snapshot::load`/read-only `Store`; new writes are token-free supervisor CLI verbs.
- **Golden fixture is byte-asserted** — `gui/ui/src/fixtures/arena.json` is round-tripped by `golden_fixture_is_current` (dto.rs). Any additive `ArenaDto`/`TaskNodeDto` field changes it; regenerate with `(cd gui/src-tauri && cargo test regenerate_golden_fixture -- --ignored)` in the same task and commit the fixture. The `test_support::empty_arena()` builder (dto.rs) must also gain every new `ArenaDto` field or it won't compile.
- **Gate/mode state strings are bare literals** (no consts): `"required"`/`"approved"`/`"held"`, `"auto"`/`"gated"`/`"manual"`; the gate meta key is `format!("gate:{task_id}")`.
- **Test commands:** drover lib — `cargo test <name>` (from repo root `drover/`); gui crate — `(cd gui/src-tauri && cargo test <name>)`; frontend — `(cd gui/ui && npx vitest run <path>)`. Full gate — `./gate.sh`.

---

### Task 1: `store.open_gates()` + `GatePending`

**Files:**
- Modify: `src/store.rs` (add `GatePending` after `TaskRecord`, ~line 79; add `open_gates` after `pending_gates`, ~line 499)
- Test: `src/store.rs` (in `mod store_dispatch_gate_tests`, ~line 3563)

**Interfaces:**
- Consumes: `Store::get_task`, `Store::set_gate` (existing).
- Produces: `pub struct GatePending { pub state: String, pub task: TaskRecord }`; `Store::open_gates(&self) -> Result<Vec<GatePending>>`.

- [ ] **Step 1: Write the failing test** — add to `mod store_dispatch_gate_tests`:

```rust
    #[test]
    fn open_gates_lists_required_and_held_with_state() {
        let s = gate_env();
        let req = s.create_task("orchestrator", "w1", "needs-approve", "b", 1).unwrap();
        let held = s.create_task("orchestrator", "w1", "parked", "b", 1).unwrap();
        let appr = s.create_task("orchestrator", "w1", "cleared", "b", 1).unwrap();
        let none = s.create_task("orchestrator", "w1", "ungated", "b", 1).unwrap();
        s.set_gate(&req, "required").unwrap();
        s.set_gate(&held, "required").unwrap();
        s.set_gate(&held, "held").unwrap();
        s.set_gate(&appr, "required").unwrap();
        s.set_gate(&appr, "approved").unwrap();
        // `none` is never flagged.

        let open = s.open_gates().unwrap();
        let pairs: Vec<(&str, &str)> =
            open.iter().map(|g| (g.state.as_str(), g.task.id.as_str())).collect();
        assert!(pairs.contains(&("required", req.as_str())), "required gate present");
        assert!(pairs.contains(&("held", held.as_str())), "held gate present WITH its state");
        assert!(!open.iter().any(|g| g.task.id == appr), "approved gate excluded");
        assert!(!open.iter().any(|g| g.task.id == none), "ungated task excluded");
    }
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test open_gates_lists_required_and_held_with_state`
Expected: FAIL — `no method named open_gates` / `cannot find struct GatePending`.

- [ ] **Step 3: Add `GatePending` (after `TaskRecord`, ~line 79) and `open_gates` (after `pending_gates`, ~line 499)**

```rust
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
```

```rust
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
            stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?
                .collect::<Result<Vec<_>, _>>()?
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
```

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test open_gates_lists_required_and_held_with_state`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/store.rs
git commit -m "feat(p4c): store.open_gates() — required+held gates for the GUI tray (DSURF-F01)"
```

---

### Task 2: Extend `Snapshot` with dispatch state

**Files:**
- Modify: `src/snapshot.rs` (`Snapshot` struct ~lines 22-39; `Snapshot::load` ~lines 42-66)
- Modify: `gui/src-tauri/src/dto.rs` (`fixture_snapshot()` `Snapshot{…}` literal — the tail after `personas: personas::defaults(),`, ~line 929)
- Test: `src/snapshot.rs` (`#[cfg(test)] mod` — mirror `snapshot_serializes_with_goal_mode`, ~line 267)

**Interfaces:**
- Consumes: `Store::open_gates` (Task 1), `crate::herd::resolve_dispatch_mode(&Store, &Path) -> (String, ModeSource)`, `ModeSource::label`, `crate::herd::META_DISPATCH_MODE`.
- Produces: `Snapshot.gates: Vec<crate::store::GatePending>`, `Snapshot.dispatch_mode: String`, `Snapshot.dispatch_mode_source: String`.

- [ ] **Step 1: Write the failing test** — add to `snapshot.rs` tests:

```rust
    #[test]
    fn snapshot_carries_open_gates_and_dispatch_mode() {
        let dir = std::env::temp_dir().join(format!("drover-snap-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join(".drover")).unwrap();
        let store = crate::store::Store::open(&dir.join(".drover").join("herd.db")).unwrap();
        store.register_agent_unique("orchestrator", Some("orchestrator"), None, None).unwrap();
        store.register_agent_unique("w1", Some("worker"), None, None).unwrap();
        let t = store.create_task("orchestrator", "w1", "deploy", "b", 1).unwrap();
        store.set_gate(&t, "required").unwrap();
        store.set_meta(crate::herd::META_DISPATCH_MODE, "gated").unwrap();

        let snap = Snapshot::load(&store, &dir).unwrap();
        assert_eq!(snap.gates.len(), 1);
        assert_eq!(snap.gates[0].state, "required");
        assert_eq!(snap.gates[0].task.id, t);
        assert_eq!(snap.dispatch_mode, "gated");
        assert_eq!(snap.dispatch_mode_source, "run override");
    }
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test snapshot_carries_open_gates_and_dispatch_mode`
Expected: FAIL — `no field gates on Snapshot`.

- [ ] **Step 3: Add the fields + populate them**

In `src/snapshot.rs`, append to the `Snapshot` struct (after `pub personas: BTreeMap<String, Persona>,`):

```rust
    /// Un-cleared dispatch gates (required|held) for the GUI tray (P4c, DSURF-F01).
    pub gates: Vec<crate::store::GatePending>,
    /// Resolved dispatch mode + the tier that answered (P4c, DSURF-F02).
    pub dispatch_mode: String,
    pub dispatch_mode_source: String,
```

In `Snapshot::load`, immediately before `Ok(Self {`:

```rust
        let (dispatch_mode, dispatch_mode_source) = {
            let (m, src) = crate::herd::resolve_dispatch_mode(store, workspace);
            (m, src.label().to_string())
        };
```

and inside the `Ok(Self { … })` literal, after `personas: crate::personas::load(workspace),`:

```rust
            gates: store.open_gates()?,
            dispatch_mode,
            dispatch_mode_source,
```

In `gui/src-tauri/src/dto.rs`, `fixture_snapshot()` — inside the returned `Snapshot { … }` literal, after `personas: personas::defaults(),`:

```rust
            gates: vec![],
            dispatch_mode: "auto".into(),
            dispatch_mode_source: "default".into(),
```

- [ ] **Step 4: Run test + confirm the gui crate still compiles**

Run: `cargo test snapshot_carries_open_gates_and_dispatch_mode`
Expected: PASS.
Run: `(cd gui/src-tauri && cargo build)`
Expected: builds (the `fixture_snapshot` literal now has all fields).

- [ ] **Step 5: Commit**

```bash
git add src/snapshot.rs gui/src-tauri/src/dto.rs
git commit -m "feat(p4c): Snapshot carries open gates + resolved dispatch mode (DSURF-F01/F02)"
```

---

### Task 3: `GateDto` + `ArenaDto.gates`

**Files:**
- Modify: `gui/src-tauri/src/dto.rs` (`GateDto` near `AlertDto` ~line 267; `ArenaDto` struct ~lines 380-395; `build_arena_dto` assembly ~lines 512-554; `test_support::empty_arena` ~lines 582-612)
- Modify: `gui/ui/src/fixtures/arena.json` (regenerated)
- Test: `gui/src-tauri/src/dto.rs` (`#[cfg(test)] mod tests`)

**Interfaces:**
- Consumes: `Snapshot.gates` (Task 2).
- Produces: `pub struct GateDto { task_id, title, state }`; `ArenaDto.gates: Vec<GateDto>`.

- [ ] **Step 1: Write the failing test** — add to `mod tests`:

```rust
    #[test]
    fn gates_project_open_dispatch_gates() {
        let ws = seed_workspace();
        let mut snap = fixture_snapshot();
        let t = snap.tasks[0].clone();
        snap.gates = vec![drover::store::GatePending { state: "held".into(), task: t.clone() }];
        let dto = build_arena_dto(&snap, ws.path());
        assert_eq!(dto.gates.len(), 1);
        assert_eq!(dto.gates[0].task_id, t.id);
        assert_eq!(dto.gates[0].title, t.title);
        assert_eq!(dto.gates[0].state, "held");
    }
```

- [ ] **Step 2: Run test to verify it fails**

Run: `(cd gui/src-tauri && cargo test gates_project_open_dispatch_gates)`
Expected: FAIL — `no field gates on ArenaDto` / `cannot find GateDto`.

- [ ] **Step 3: Add `GateDto`, the `ArenaDto` field, the projection, and the `empty_arena` default**

`GateDto` (near `AlertDto`):

```rust
/// A still-open dispatch gate for the operator's tray (DSURF-F01). `state` is
/// `"required"` or `"held"`; an `approved` gate never appears.
#[derive(Debug, Clone, Serialize)]
pub struct GateDto {
    pub task_id: String,
    pub title: String,
    pub state: String,
}
```

`ArenaDto` — add after `pub alerts: Vec<AlertDto>,`:

```rust
    pub gates: Vec<GateDto>,
```

`build_arena_dto` — before the `ArenaDto { … }` literal (near `let alerts = alerts_of(snap);`):

```rust
    let gates = snap
        .gates
        .iter()
        .map(|g| GateDto {
            task_id: g.task.id.clone(),
            title: g.task.title.clone(),
            state: g.state.clone(),
        })
        .collect();
```

and inside the literal, after `alerts,`:

```rust
        gates,
```

`test_support::empty_arena` — add `gates: vec![],` to its `ArenaDto { … }` literal.

- [ ] **Step 4: Run the test, then regenerate + verify the golden fixture**

Run: `(cd gui/src-tauri && cargo test gates_project_open_dispatch_gates)`
Expected: PASS.
Run: `(cd gui/src-tauri && cargo test regenerate_golden_fixture -- --ignored)` then `(cd gui/src-tauri && cargo test golden_fixture_is_current)`
Expected: `arena.json` now contains `"gates": []`; golden test PASS.

- [ ] **Step 5: Commit**

```bash
git add gui/src-tauri/src/dto.rs gui/ui/src/fixtures/arena.json
git commit -m "feat(p4c): GateDto + ArenaDto.gates projection (DSURF-F01)"
```

---

### Task 4: `ArenaDto.dispatch_mode` + `dispatch_mode_source`

**Files:**
- Modify: `gui/src-tauri/src/dto.rs` (`ArenaDto` struct; `build_arena_dto` literal; `test_support::empty_arena`)
- Modify: `gui/ui/src/fixtures/arena.json` (regenerated)
- Test: `gui/src-tauri/src/dto.rs`

**Interfaces:**
- Consumes: `Snapshot.dispatch_mode`, `Snapshot.dispatch_mode_source` (Task 2).
- Produces: `ArenaDto.dispatch_mode: String`, `ArenaDto.dispatch_mode_source: String`.

- [ ] **Step 1: Write the failing test**

```rust
    #[test]
    fn dispatch_mode_projects_from_snapshot() {
        let ws = seed_workspace();
        let mut snap = fixture_snapshot();
        snap.dispatch_mode = "gated".into();
        snap.dispatch_mode_source = "run override".into();
        let dto = build_arena_dto(&snap, ws.path());
        assert_eq!(dto.dispatch_mode, "gated");
        assert_eq!(dto.dispatch_mode_source, "run override");
    }
```

- [ ] **Step 2: Run test to verify it fails**

Run: `(cd gui/src-tauri && cargo test dispatch_mode_projects_from_snapshot)`
Expected: FAIL — `no field dispatch_mode on ArenaDto`.

- [ ] **Step 3: Add the fields, copy them, default them**

`ArenaDto` — after `pub gates: Vec<GateDto>,`:

```rust
    pub dispatch_mode: String,
    pub dispatch_mode_source: String,
```

`build_arena_dto` literal — after `gates,`:

```rust
        dispatch_mode: snap.dispatch_mode.clone(),
        dispatch_mode_source: snap.dispatch_mode_source.clone(),
```

`test_support::empty_arena` — add:

```rust
        dispatch_mode: "auto".into(),
        dispatch_mode_source: "default".into(),
```

- [ ] **Step 4: Run the test, then regenerate + verify the golden fixture**

Run: `(cd gui/src-tauri && cargo test dispatch_mode_projects_from_snapshot)`
Expected: PASS.
Run: `(cd gui/src-tauri && cargo test regenerate_golden_fixture -- --ignored)` then `(cd gui/src-tauri && cargo test golden_fixture_is_current)`
Expected: fixture gains `"dispatch_mode": "auto"` + `"dispatch_mode_source": "default"`; golden PASS.

- [ ] **Step 5: Commit**

```bash
git add gui/src-tauri/src/dto.rs gui/ui/src/fixtures/arena.json
git commit -m "feat(p4c): ArenaDto.dispatch_mode + source projection (DSURF-F02)"
```

---

### Task 5: `TaskNodeDto.target_role`

**Files:**
- Modify: `gui/src-tauri/src/dto.rs` (`TaskNodeDto` struct ~lines 157-162; `lane()` closure ~lines 415-420)
- Modify: `gui/ui/src/fixtures/arena.json` (regenerated)
- Test: `gui/src-tauri/src/dto.rs`

**Interfaces:**
- Consumes: `TaskRecord.target_role` (already on `snap.tasks`).
- Produces: `TaskNodeDto.target_role: Option<String>`.

- [ ] **Step 1: Write the failing test**

```rust
    #[test]
    fn task_nodes_carry_target_role_for_pooled_tasks() {
        let ws = seed_workspace();
        let mut snap = fixture_snapshot();
        if let Some(t) = snap.tasks.iter_mut().find(|t| t.status == "queued") {
            t.target_role = Some("coder".into());
        }
        let dto = build_arena_dto(&snap, ws.path());
        let queued = dto.board.iter().find(|l| l.key == "queued").unwrap();
        assert!(queued.tasks.iter().any(|n| n.target_role.as_deref() == Some("coder")));
        // a pinned/legacy task stays None (no badge) — the read-only-tolerance guard.
        let done = dto.board.iter().find(|l| l.key == "done").unwrap();
        assert!(done.tasks.iter().all(|n| n.target_role.is_none()));
    }
```

- [ ] **Step 2: Run test to verify it fails**

Run: `(cd gui/src-tauri && cargo test task_nodes_carry_target_role_for_pooled_tasks)`
Expected: FAIL — `no field target_role on TaskNodeDto`.

- [ ] **Step 3: Add the field + copy it in `lane()`**

`TaskNodeDto` — after `pub assignee: Option<String>,`:

```rust
    pub target_role: Option<String>,
```

`lane()` — in the `.map(|t| TaskNodeDto { … })` closure, after `assignee: t.assigned_to.clone(),`:

```rust
            target_role: t.target_role.clone(),
```

- [ ] **Step 4: Run the test, then regenerate + verify the golden fixture**

Run: `(cd gui/src-tauri && cargo test task_nodes_carry_target_role_for_pooled_tasks)`
Expected: PASS.
Run: `(cd gui/src-tauri && cargo test regenerate_golden_fixture -- --ignored)` then `(cd gui/src-tauri && cargo test golden_fixture_is_current)`
Expected: each board task node gains `"target_role": null`; golden PASS.

- [ ] **Step 5: Commit**

```bash
git add gui/src-tauri/src/dto.rs gui/ui/src/fixtures/arena.json
git commit -m "feat(p4c): TaskNodeDto.target_role passthrough (DSURF-F04)"
```

---

### Task 6: strand + parked alerts (event-derived)

**Files:**
- Modify: `gui/src-tauri/src/dto.rs` (`alerts_of` — add two blocks before the final `out.sort_by_key`, ~line 369)
- Test: `gui/src-tauri/src/dto.rs`

**Interfaces:**
- Consumes: `snap.events` (`EventRecord { kind, task_id, detail, … }`); `dispatch_parked` (detail `"parked"`), `dispatch_strand` (detail `"{role}#{attempts}"`).
- Produces: `AlertDto` entries with `kind: "parked"` (danger) and `kind: "strand"` (warn).

- [ ] **Step 1: Write the failing test**

```rust
    #[test]
    fn strand_and_parked_alerts_derive_from_events() {
        let ws = seed_workspace();
        let mut snap = fixture_snapshot();
        snap.events.push(EventRecord {
            id: 900, ts: snap.now - 1000, kind: "dispatch_parked".into(),
            agent: None, task_id: Some("t-poison".into()), detail: Some("parked".into()),
        });
        snap.events.push(EventRecord {
            id: 901, ts: snap.now - 500, kind: "dispatch_strand".into(),
            agent: None, task_id: Some("t-wait".into()), detail: Some("deployer#0".into()),
        });
        let dto = build_arena_dto(&snap, ws.path());
        let parked = dto.alerts.iter().find(|a| a.kind == "parked").expect("parked alert");
        assert_eq!(parked.severity, "danger");
        assert!(parked.body.contains("t-poison"));
        let strand = dto.alerts.iter().find(|a| a.kind == "strand").expect("strand alert");
        assert_eq!(strand.severity, "warn");
        assert!(strand.body.contains("deployer"), "names the role parsed from the event detail");
        // danger sorts before warn
        let pi = dto.alerts.iter().position(|a| a.kind == "parked").unwrap();
        let si = dto.alerts.iter().position(|a| a.kind == "strand").unwrap();
        assert!(pi < si);
    }
```

- [ ] **Step 2: Run test to verify it fails**

Run: `(cd gui/src-tauri && cargo test strand_and_parked_alerts_derive_from_events)`
Expected: FAIL — `.expect("parked alert")` panics.

- [ ] **Step 3: Add the two events-sourced blocks in `alerts_of`** (immediately before `out.sort_by_key(|x| …)`):

```rust
    // parked (danger): a task poison-parked at max dispatch attempts (DSURF-F03).
    // Event-sourced — dispatch_attempts/max_dispatch_attempts live off the
    // read-only Snapshot; the dispatch_parked event is the reachable signal.
    {
        use std::collections::BTreeSet;
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for e in &snap.events {
            if e.kind == "dispatch_parked" {
                if let Some(id) = &e.task_id {
                    if seen.insert(id.as_str()) {
                        out.push(AlertDto {
                            severity: "danger".into(),
                            agent: id.clone(),
                            kind: "parked".into(),
                            head: "Task parked".into(),
                            body: format!("{id} · hit max dispatch attempts · orchestrator pinged"),
                        });
                    }
                }
            }
        }
    }
    // stranded (warn): a ready pooled task with no idle role-match (DSURF-F03).
    // Event-sourced so it matches `drover dispatch status` (the engine computed
    // readiness when it emitted); detail is "{role}#{attempts}".
    {
        use std::collections::BTreeSet;
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for e in &snap.events {
            if e.kind == "dispatch_strand" {
                if let Some(id) = &e.task_id {
                    if seen.insert(id.as_str()) {
                        let role = e
                            .detail
                            .as_deref()
                            .and_then(|d| d.split('#').next())
                            .filter(|r| !r.is_empty())
                            .unwrap_or("a worker");
                        out.push(AlertDto {
                            severity: "warn".into(),
                            agent: id.clone(),
                            kind: "strand".into(),
                            head: "Task stranded".into(),
                            body: format!("{id} · no idle {role}"),
                        });
                    }
                }
            }
        }
    }
```

- [ ] **Step 4: Run the test + confirm the golden fixture is unaffected**

Run: `(cd gui/src-tauri && cargo test strand_and_parked_alerts_derive_from_events)`
Expected: PASS.
Run: `(cd gui/src-tauri && cargo test golden_fixture_is_current)`
Expected: PASS unchanged (the fixture has no `dispatch_parked`/`dispatch_strand` events, so `alerts` is unchanged — no regen needed).

- [ ] **Step 5: Commit**

```bash
git add gui/src-tauri/src/dto.rs
git commit -m "feat(p4c): strand + parked alerts, event-derived (DSURF-F03)"
```

---

### Task 7: dispatch write verbs — 3 `ALLOWED` rows

**Files:**
- Modify: `gui/src-tauri/src/main.rs` (`ALLOWED` table ~lines 532-544; `mod deck_tests` ~line 1066)
- Test: `gui/src-tauri/src/main.rs` (`mod deck_tests`)

**Interfaces:**
- Produces: `herd_action` keys `gate_approve → ["gate","approve"]`, `gate_hold → ["gate","hold"]`, `dispatch_mode → ["dispatch","mode"]`.

- [ ] **Step 1: Write the failing test** — add to `mod deck_tests`:

```rust
    #[test]
    fn allow_list_includes_p4c_dispatch_write_verbs() {
        assert_eq!(lookup_allowed("gate_approve"), Some(&["gate", "approve"][..]));
        assert_eq!(lookup_allowed("gate_hold"), Some(&["gate", "hold"][..]));
        assert_eq!(lookup_allowed("dispatch_mode"), Some(&["dispatch", "mode"][..]));
        // the bare verb stems are NOT keys — only the exact composed keys route.
        assert!(lookup_allowed("gate").is_none());
        assert!(lookup_allowed("dispatch").is_none());
    }
```

- [ ] **Step 2: Run test to verify it fails**

Run: `(cd gui/src-tauri && cargo test allow_list_includes_p4c_dispatch_write_verbs)`
Expected: FAIL — `lookup_allowed("gate_approve")` returns `None`.

- [ ] **Step 3: Add the three rows to `ALLOWED`** (after the `task_cancel` row):

```rust
    ("task_cancel", &["task", "cancel"]),
    ("gate_approve", &["gate", "approve"]),
    ("gate_hold", &["gate", "hold"]),
    ("dispatch_mode", &["dispatch", "mode"]),
    ("leave", &["leave"]),
```

- [ ] **Step 4: Run test to verify it passes**

Run: `(cd gui/src-tauri && cargo test allow_list_includes_p4c_dispatch_write_verbs)`
Expected: PASS. (No `generate_handler!` change — `herd_action` dispatches all keys.)

- [ ] **Step 5: Commit**

```bash
git add gui/src-tauri/src/main.rs
git commit -m "feat(p4c): allow-list gate approve/hold + dispatch mode writes (DSURF-F07/F08)"
```

---

### Task 8: TS DTO types + action registry

**Files:**
- Modify: `gui/ui/src/types.ts` (add `Gate`; extend `Arena`, `TaskNode`)
- Modify: `gui/ui/src/lib/actions.ts` (`ACTIONS` + `VERB_WORDS`)
- Test: `gui/ui/src/lib/actions.test.ts` (new)

**Interfaces:**
- Produces: `Gate { task_id, title, state }`; `Arena.gates`, `Arena.dispatch_mode`, `Arena.dispatch_mode_source`; `TaskNode.target_role`; `ACTIONS.GATE_APPROVE/GATE_HOLD/DISPATCH_MODE`; `VERB_WORDS` entries.

- [ ] **Step 1: Write the failing test** — create `gui/ui/src/lib/actions.test.ts`:

```ts
import { describe, expect, it } from "vitest";
import { ACTIONS, VERB_WORDS, commandLabel } from "./actions";

describe("p4c dispatch write verbs", () => {
  it("registers gate + dispatch-mode verbs with their drover argv words", () => {
    expect(VERB_WORDS.gate_approve).toEqual(["gate", "approve"]);
    expect(VERB_WORDS.gate_hold).toEqual(["gate", "hold"]);
    expect(VERB_WORDS.dispatch_mode).toEqual(["dispatch", "mode"]);
    expect(commandLabel(ACTIONS.GATE_APPROVE, ["t-1"])).toBe("drover gate approve t-1");
    expect(commandLabel(ACTIONS.DISPATCH_MODE, ["gated"])).toBe("drover dispatch mode gated");
    expect(ACTIONS.GATE_APPROVE.irreversible).toBe(false);
    expect(ACTIONS.GATE_APPROVE.needsText).toBe(false);
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

Run: `(cd gui/ui && npx vitest run src/lib/actions.test.ts)`
Expected: FAIL — `ACTIONS.GATE_APPROVE` is undefined.

- [ ] **Step 3: Add the types + registry entries**

`gui/ui/src/types.ts` — add the `Gate` interface (near `Alert`):

```ts
/** Mirrors `GateDto` — an un-cleared dispatch gate (required|held). */
export interface Gate {
  task_id: string;
  title: string;
  state: string;
}
```

extend `TaskNode`:

```ts
export interface TaskNode {
  id: string;
  title: string;
  assignee: string | null;
  target_role: string | null;
}
```

extend `Arena` (after `alerts: Alert[];`):

```ts
  gates: Gate[];
  dispatch_mode: string;
  dispatch_mode_source: string;
```

`gui/ui/src/lib/actions.ts` — add to `ACTIONS` (before the closing `} satisfies …`):

```ts
  GATE_APPROVE:  { key: "gate_approve",  label: "APPROVE",  irreversible: false, needsText: false },
  GATE_HOLD:     { key: "gate_hold",     label: "HOLD",     irreversible: false, needsText: false },
  DISPATCH_MODE: { key: "dispatch_mode", label: "DISPATCH", irreversible: false, needsText: false },
```

and to `VERB_WORDS`:

```ts
  gate_approve: ["gate", "approve"], gate_hold: ["gate", "hold"], dispatch_mode: ["dispatch", "mode"],
```

- [ ] **Step 4: Run the new test + the full frontend suite + typecheck**

Run: `(cd gui/ui && npx vitest run src/lib/actions.test.ts)`
Expected: PASS.
Run: `(cd gui/ui && npx vitest run && npx tsc --noEmit)`
Expected: existing suite PASS; `tsc` clean (the regenerated `arena.json` already carries the new fields the `Arena` type now requires).

- [ ] **Step 5: Commit**

```bash
git add gui/ui/src/types.ts gui/ui/src/lib/actions.ts gui/ui/src/lib/actions.test.ts
git commit -m "feat(p4c): TS DTO types + gate/dispatch action registry (DSURF-F01/F02/F04/F07/F08)"
```

---

### Task 9: `GatesTray` component + mount on the Command Deck

**Files:**
- Create: `gui/ui/src/components/GatesTray.tsx`
- Modify: `gui/ui/src/views/Deck.tsx` (import + mount in the `.dock` aside, ~line 134)
- Modify: `gui/ui/src/theme.css` (tray styles)
- Test: `gui/ui/src/components/GatesTray.test.tsx` (new)

**Interfaces:**
- Consumes: `Arena.gates`, `ACTIONS.GATE_APPROVE/GATE_HOLD`, `useGui`, Deck's `onOrder`.
- Props: `onGate: (action: ActionDef, taskId: string) => void`.

- [ ] **Step 1: Write the failing test** — create `gui/ui/src/components/GatesTray.test.tsx`:

```tsx
import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import GatesTray from "./GatesTray";
import { ACTIONS } from "../lib/actions";
import { useGui } from "../store";
import type { Arena } from "../types";
import arenaFixture from "../fixtures/arena.json";

const base = arenaFixture as unknown as Arena;

describe("GatesTray", () => {
  beforeEach(() => useGui.getState().reset());

  it("renders nothing when there are no gates", () => {
    useGui.setState({ arena: { ...base, gates: [] } });
    const { container } = render(<GatesTray onGate={() => {}} />);
    expect(container.firstChild).toBeNull();
  });

  it("lists open gates and fires APPROVE/HOLD with the task id", () => {
    const onGate = vi.fn();
    useGui.setState({
      arena: { ...base, gates: [{ task_id: "t-9", title: "deploy prod", state: "required" }] },
    });
    render(<GatesTray onGate={onGate} />);
    expect(screen.getByText("deploy prod")).toBeInTheDocument();
    expect(screen.getByText(/1 awaiting you/)).toBeInTheDocument();
    fireEvent.click(screen.getByText("APPROVE"));
    expect(onGate).toHaveBeenCalledWith(ACTIONS.GATE_APPROVE, "t-9");
    fireEvent.click(screen.getByText("HOLD"));
    expect(onGate).toHaveBeenCalledWith(ACTIONS.GATE_HOLD, "t-9");
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

Run: `(cd gui/ui && npx vitest run src/components/GatesTray.test.tsx)`
Expected: FAIL — cannot resolve `./GatesTray`.

- [ ] **Step 3: Create the component, mount it, add styles**

`gui/ui/src/components/GatesTray.tsx`:

```tsx
import { ACTIONS, type ActionDef } from "../lib/actions";
import { useGui } from "../store";

/** The pending-gates tray (DSURF-F05): every un-cleared dispatch gate with a
 * one-click APPROVE (and a HOLD to re-withhold / undo an approve). Lives on the
 * write-capable Command Deck; empty → renders nothing (no idle clutter). A
 * self-contained `.psec` so a future questions tray can sit beside it. */
export default function GatesTray({
  onGate,
}: {
  onGate: (action: ActionDef, taskId: string) => void;
}) {
  const gates = useGui((s) => s.arena?.gates ?? []);
  if (gates.length === 0) return null;
  return (
    <div className="psec gates">
      <h4>
        Gates <span className="r">{gates.length} awaiting you</span>
      </h4>
      <div className="gaterows">
        {gates.map((g) => (
          <div className={`gaterow ${g.state}`} key={g.task_id}>
            <span className="gt">
              <b>{g.title}</b>
              <span className="gi">
                {g.task_id}
                {g.state === "held" ? " · HELD" : ""}
              </span>
            </span>
            <span className="gbtns">
              <button
                type="button"
                className="gbtn approve"
                onClick={() => onGate(ACTIONS.GATE_APPROVE, g.task_id)}
              >
                APPROVE
              </button>
              <button
                type="button"
                className="gbtn hold"
                onClick={() => onGate(ACTIONS.GATE_HOLD, g.task_id)}
              >
                HOLD
              </button>
            </span>
          </div>
        ))}
      </div>
    </div>
  );
}
```

`gui/ui/src/views/Deck.tsx` — add the import near the other component imports (with `MissionControlBar`):

```tsx
import GatesTray from "../components/GatesTray";
```

and replace the `.dock` aside (currently `<aside className="dock"><OrderLedger /></aside>`) with:

```tsx
          <aside className="dock">
            <GatesTray onGate={(a, id) => onOrder(a, [id])} />
            <OrderLedger />
          </aside>
```

`gui/ui/src/theme.css` — append (reuses existing `.psec`/`.r` tokens):

```css
/* P4c — pending-gates tray (DSURF-F05) */
.psec.gates .gaterows { display: flex; flex-direction: column; gap: 6px; }
.psec.gates .gaterow {
  display: flex; align-items: center; justify-content: space-between; gap: 8px;
  padding: 6px 8px; border: 1px solid var(--line, #2a2f3a); border-radius: 6px;
  background: rgba(255, 200, 0, 0.04);
}
.psec.gates .gaterow.held { background: rgba(160, 160, 160, 0.06); }
.psec.gates .gt { display: flex; flex-direction: column; min-width: 0; }
.psec.gates .gt b { font-size: 12px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.psec.gates .gi { font-size: 10px; opacity: 0.6; font-family: var(--mono, monospace); }
.psec.gates .gbtns { display: flex; gap: 4px; flex: none; }
.psec.gates .gbtn {
  font-size: 10px; letter-spacing: 0.04em; padding: 3px 8px; border-radius: 4px;
  border: 1px solid var(--line, #2a2f3a); cursor: pointer; background: transparent; color: inherit;
}
.psec.gates .gbtn.approve { border-color: var(--green, #3fb950); color: var(--green, #3fb950); }
.psec.gates .gbtn.hold { border-color: var(--amber, #d29922); color: var(--amber, #d29922); }
```

- [ ] **Step 4: Run test to verify it passes**

Run: `(cd gui/ui && npx vitest run src/components/GatesTray.test.tsx)`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add gui/ui/src/components/GatesTray.tsx gui/ui/src/components/GatesTray.test.tsx gui/ui/src/views/Deck.tsx gui/ui/src/theme.css
git commit -m "feat(p4c): pending-gates tray on the Command Deck (DSURF-F05)"
```

---

### Task 10: dispatch-mode indicator + selector, TopNav relabel

**Files:**
- Modify: `gui/ui/src/components/MissionControlBar.tsx` (add the segmented control + indicator)
- Modify: `gui/ui/src/components/TopNav.tsx` (relabel the goal-mode cell)
- Modify: `gui/ui/src/theme.css` (segmented-control styles)
- Test: `gui/ui/src/components/MissionControlBar.test.tsx` (new); `gui/ui/src/components/TopNav.test.tsx` (new)

**Interfaces:**
- Consumes: `Arena.dispatch_mode`, `Arena.dispatch_mode_source`, `ACTIONS.DISPATCH_MODE`, the existing `onOrder` prop.
- Produces: a herd-wide dispatch-mode control that fires `onOrder(ACTIONS.DISPATCH_MODE, [mode])`.

- [ ] **Step 1: Write the failing tests**

`gui/ui/src/components/MissionControlBar.test.tsx`:

```tsx
import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import MissionControlBar from "./MissionControlBar";
import { ACTIONS } from "../lib/actions";
import { useGui } from "../store";
import type { Arena } from "../types";
import arenaFixture from "../fixtures/arena.json";

const base = arenaFixture as unknown as Arena;

describe("MissionControlBar dispatch mode", () => {
  beforeEach(() => useGui.getState().reset());

  it("shows the resolved mode + source and fires dispatch_mode on select", () => {
    const onOrder = vi.fn();
    useGui.setState({
      arena: {
        ...base,
        objective: { ...base.objective, live: true },
        dispatch_mode: "gated",
        dispatch_mode_source: "run override",
      },
    });
    render(<MissionControlBar onText={() => {}} onOrder={onOrder} />);
    expect(screen.getByText("(run override)")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "gated" })).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(screen.getByRole("button", { name: "manual" }));
    expect(onOrder).toHaveBeenCalledWith(ACTIONS.DISPATCH_MODE, ["manual"]);
  });
});
```

`gui/ui/src/components/TopNav.test.tsx`:

```tsx
import { beforeEach, describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import TopNav from "./TopNav";
import { useGui } from "../store";
import type { Arena } from "../types";
import arenaFixture from "../fixtures/arena.json";

const base = arenaFixture as unknown as Arena;

describe("TopNav", () => {
  beforeEach(() => useGui.getState().reset());

  it("labels the goal-mode cell 'Goal' (not 'Mode')", () => {
    useGui.setState({ arena: base });
    render(<TopNav />);
    expect(screen.getByText("Goal")).toBeInTheDocument();
    expect(screen.queryByText("Mode")).not.toBeInTheDocument();
  });
});
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `(cd gui/ui && npx vitest run src/components/MissionControlBar.test.tsx src/components/TopNav.test.tsx)`
Expected: FAIL — no "(run override)" text / no "gated" button; "Goal" not found (cell still reads "Mode").

- [ ] **Step 3: Add the mode control + relabel**

`gui/ui/src/components/MissionControlBar.tsx` — after the existing `const reason = …;` line, add:

```tsx
  const dispatchMode = arena?.dispatch_mode ?? "auto";
  const dispatchSource = arena?.dispatch_mode_source ?? "default";
  const MODES = ["auto", "gated", "manual"] as const;
```

and inside the returned `<div className="herdbar">…</div>`, after the `FRESH_RESTART` button, add:

```tsx
      <div className="dispatchmode" role="group" aria-label="Dispatch mode">
        <span className="dm-k">Dispatch</span>
        {MODES.map((m) => (
          <button
            key={m}
            type="button"
            className={"dm-seg" + (m === dispatchMode ? " on" : "")}
            aria-pressed={m === dispatchMode}
            disabled={!herdLive}
            title={reason}
            onClick={() => onOrder(ACTIONS.DISPATCH_MODE, [m])}
          >
            {m}
          </button>
        ))}
        <span className="dm-src">({dispatchSource})</span>
      </div>
```

(`ACTIONS` is already imported in this file.)

`gui/ui/src/components/TopNav.tsx` — change the first `.cell`'s label:

```tsx
          <div className="k">Goal</div>
```

`gui/ui/src/theme.css` — append:

```css
/* P4c — herd-wide dispatch-mode selector (DSURF-F08) */
.herdbar .dispatchmode { display: inline-flex; align-items: center; gap: 4px; margin-left: 8px; }
.herdbar .dispatchmode .dm-k { font-size: 10px; letter-spacing: 0.06em; opacity: 0.6; text-transform: uppercase; }
.herdbar .dispatchmode .dm-seg {
  font-size: 10px; text-transform: uppercase; letter-spacing: 0.04em; padding: 3px 8px;
  border: 1px solid var(--line, #2a2f3a); background: transparent; color: inherit; cursor: pointer;
}
.herdbar .dispatchmode .dm-seg:first-of-type { border-radius: 4px 0 0 4px; }
.herdbar .dispatchmode .dm-seg:last-of-type { border-radius: 0 4px 4px 0; }
.herdbar .dispatchmode .dm-seg + .dm-seg { border-left: none; }
.herdbar .dispatchmode .dm-seg.on { background: var(--amber, #d29922); color: #1a1a1a; }
.herdbar .dispatchmode .dm-seg:disabled { opacity: 0.4; cursor: not-allowed; }
.herdbar .dispatchmode .dm-src { font-size: 10px; opacity: 0.5; }
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `(cd gui/ui && npx vitest run src/components/MissionControlBar.test.tsx src/components/TopNav.test.tsx)`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add gui/ui/src/components/MissionControlBar.tsx gui/ui/src/components/MissionControlBar.test.tsx gui/ui/src/components/TopNav.tsx gui/ui/src/components/TopNav.test.tsx gui/ui/src/theme.css
git commit -m "feat(p4c): dispatch-mode selector on MissionControlBar + TopNav Goal relabel (DSURF-F08/F09)"
```

---

### Task 11: pooled `target_role` badge on the board

**Files:**
- Modify: `gui/ui/src/components/ObjectiveBoard.tsx` (`.obj-node` render, ~line 40)
- Modify: `gui/ui/src/theme.css` (badge style)
- Test: `gui/ui/src/components/ObjectiveBoard.test.tsx` (new)

**Interfaces:**
- Consumes: `TaskNode.target_role`.
- Produces: a "⇢ {role}" badge on a pooled task node (target_role set, no assignee).

- [ ] **Step 1: Write the failing test** — create `gui/ui/src/components/ObjectiveBoard.test.tsx`:

```tsx
import { beforeEach, describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import ObjectiveBoard from "./ObjectiveBoard";
import { useGui } from "../store";
import type { Arena } from "../types";
import arenaFixture from "../fixtures/arena.json";

const base = arenaFixture as unknown as Arena;

describe("ObjectiveBoard target_role badge", () => {
  beforeEach(() => useGui.getState().reset());

  it("shows a pooled task's target role", () => {
    const board = [
      {
        key: "queued", label: "Queued", color: "#888",
        tasks: [{ id: "t-1", title: "leaf", assignee: null, target_role: "coder" }],
      },
    ];
    useGui.setState({ arena: { ...base, board } });
    render(<ObjectiveBoard />);
    expect(screen.getByText(/coder/)).toBeInTheDocument();
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

Run: `(cd gui/ui && npx vitest run src/components/ObjectiveBoard.test.tsx)`
Expected: FAIL — no element with "coder".

- [ ] **Step 3: Render the badge**

`gui/ui/src/components/ObjectiveBoard.tsx` — inside the `.obj-node`, after the assignee span, add a pooled badge:

```tsx
                  <span className="dot" />
                  <span>{label}</span>
                  {task.assignee ? <span className="owner">{task.assignee}</span> : null}
                  {!task.assignee && task.target_role ? (
                    <span className="pool">⇢ {task.target_role}</span>
                  ) : null}
```

`gui/ui/src/theme.css` — append:

```css
/* P4c — pooled target-role badge (DSURF-F04) */
.obj-node .pool {
  margin-left: auto; font-size: 10px; letter-spacing: 0.03em; padding: 1px 6px;
  border: 1px dashed var(--cyan, #39c5cf); border-radius: 10px; color: var(--cyan, #39c5cf); opacity: 0.9;
}
```

- [ ] **Step 4: Run test to verify it passes**

Run: `(cd gui/ui && npx vitest run src/components/ObjectiveBoard.test.tsx)`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add gui/ui/src/components/ObjectiveBoard.tsx gui/ui/src/components/ObjectiveBoard.test.tsx gui/ui/src/theme.css
git commit -m "feat(p4c): pooled target_role badge on the objective board (DSURF-F04)"
```

---

### Task 12: full gate + consistency verification

**Files:** none (verification only; fix-and-commit if the gate surfaces anything)

- [ ] **Step 1: Run the full project gate**

Run: `./gate.sh`
Expected: GREEN — drover lib + bin + CLI tests, `drover-gui` crate tests (incl. `golden_fixture_is_current`), vitest, `clippy -D warnings` + `fmt` both crates, `tsc`, and `vite build` all pass.

- [ ] **Step 2: If `tsc`/`vite build` flags an `Arena` literal missing the new fields**

Any test/helper that builds a full `Arena` object literal (rather than casting the fixture) must gain `gates: []`, `dispatch_mode: "auto"`, `dispatch_mode_source: "default"`, and `target_role: null` on its `TaskNode`s. Fix each spot, then re-run `./gate.sh`.

- [ ] **Step 3: Confirm the golden fixture is committed and current**

Run: `git status --porcelain gui/ui/src/fixtures/arena.json` (expect empty — already committed) and `(cd gui/src-tauri && cargo test golden_fixture_is_current)` (PASS).

- [ ] **Step 4: Commit any fixes**

```bash
git add -A
git commit -m "chore(p4c): gate green — Arena-literal + fixture consistency"
```

---

## Self-Review

**1. Spec coverage** (each DSURF requirement → task):
- DSURF-F01 (gates DTO + `open_gates`) → Tasks 1, 2, 3, 8. **DSURF-F02** (dispatch mode DTO) → Tasks 2, 4, 8. **DSURF-F03** (strand/parked alerts, event-derived) → Task 6. **DSURF-F04** (`target_role` passthrough + badge) → Tasks 5, 8, 11. **DSURF-F05** (gates tray) → Task 9. **DSURF-F06** (strand/parked render) → automatic via `SystemAlerts` (Task 6 emits `AlertDto`s; no frontend change). **DSURF-F07** (gate approve/hold write) → Tasks 7, 8, 9. **DSURF-F08** (mode selector) → Tasks 7, 8, 10. **DSURF-F09** (TopNav relabel) → Task 10.
- DSURF-N01 (additive/back-compat) → Tasks 3-5 regen fixture; Task 12 gate. **N02** (read-only model) → no writable handle added (all tasks). **N03** (no new command/dep) → Task 7 (rows only). **N04** (no optimistic update) → Tasks 9-10 route through `Deck.fire`/`onOrder`. **N05** (projection resilience) → `Snapshot::load` reads degrade per existing `resolve_dispatch_mode` `.ok()`; `open_gates` errors propagate through `Snapshot::load`'s `Result` (the watcher already `match`es `Snapshot::load` and skips on `Err` — `watcher.rs:83`). **N06** (engine untouched) → no `herd.rs`/dispatch-pass edit. **N07** (projection ↔ CLI) → Task 6 mirrors `dispatch status`'s event source.

**2. Placeholder scan:** No TBD/TODO; every code step shows complete code and exact run/expected lines. The one spec "open detail" (parked read-source) is resolved concretely in Task 6 (event-sourced).

**3. Type consistency:** `GatePending { state, task }` (Task 1) is consumed by `Snapshot.gates` (Task 2) and mapped to `GateDto { task_id, title, state }` (Task 3), mirrored as TS `Gate` (Task 8), read by `GatesTray` (Task 9). `ACTIONS.GATE_APPROVE/GATE_HOLD/DISPATCH_MODE` (Task 8) are used by `GatesTray`/`MissionControlBar` (Tasks 9, 10) and match the `ALLOWED` keys `gate_approve`/`gate_hold`/`dispatch_mode` (Task 7). `Arena.dispatch_mode`/`dispatch_mode_source` (Task 8) match `ArenaDto` (Task 4). `TaskNode.target_role` (Task 8) matches `TaskNodeDto` (Task 5).

## Notes for the implementer

- **Task order matters for the fixture:** Tasks 3-5 regenerate `arena.json` (each adds a field); run them before Task 8 so the TS `Arena` type matches the fixture the frontend tests import.
- **`git commit` trailers:** end each real commit message with the repo's `Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>` trailer.
- **After the branch is green,** hand back for the whole-branch adversarial review (the P4a/P4b pattern — the grounding pass and the spec-verbatim review each catch a class the green gate misses).
