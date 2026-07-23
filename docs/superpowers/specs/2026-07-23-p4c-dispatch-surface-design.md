<!--
P4c — Dispatch & Gate Command Surface (GUI) — Design
Prefix: DSURF-  ·  Version target: v0.12.0  ·  Branch: p4c-dispatch-surface (off master 9da3064, tag v0.11.0)
-->

# P4c — Dispatch & Gate Command Surface (GUI) — Design

## 1. Context

P4b-2 (v0.11.0) shipped the dispatch/gate **engine**: drover schedules the ready frontier, matching ready
pooled tasks (`assigned_to NULL AND target_role NOT NULL`) to idle role-matched agents; an independent dispatch
mode (`auto`/`gated`/`manual`); per-task gates (`meta[gate:<id>] ∈ {required, approved, held}`) that pause
dispatch pending `drover gate approve`; and stranded/parked surfacing so no task is silently dropped. All of it
is **CLI-only.** The `drover-gui` crate (P3a→P3d) renders a live command deck — an HUD card grid + SVG flow
tracks + alerts + chronicle, a write-capable Command Deck (P3c's D3 shell-out pathway), and VOX narration — but
it knows nothing of dispatch: the operator cannot see a pending gate, the resolved dispatch mode, a stranded
task, or which queued task is pooled, and cannot approve a gate or change mode without dropping to a terminal.

**The precise state of play (grounded by a four-reader map of the crate).** There are two GUI read paths:
**(A)** the kind-agnostic `events` IPC channel and **(B)** the `snapshot` channel = `ArenaDto` (`dto.rs:381-395`).
All eight dispatch/gate event *kinds* already arrive over (A) — labeled, colored, severity-tiered, VOX-spoken,
pinned by a test (`snapshot.rs:146-157`; `dto.rs:1080-1090`). **The chronicle/kill-feed half is done.** But
**(B) carries no dispatch/gate STATE**: no pending-gate list, no resolved dispatch mode (`ObjectiveDto.mode` is
the *goal* mode, unrelated — `dto.rs:523-527`), no strand/parked set (`alerts_of` covers only
down/bottleneck/lease/loop/idle — `dto.rs:273-372`), and `target_role` is dropped at the DTO layer
(`dto.rs:414-421`) though it rides on `snap.tasks`. A UI that renders *current* state ("3 gates awaiting you," a
mode indicator, a pooled lane) **cannot** derive it from a 200-event window (a gate resolved before/beyond the
window leaves no trace). **Events flow; state does not.**

**So P4c is two seams of very different weight.** The **read seam is the real work**: additive `ArenaDto`
projections, each fed by the exact reads `drover dispatch status` / `drover inbox` already perform. The **write
seam is trivial and already-patterned**: `gate approve|hold` and `dispatch mode` are token-free supervisor verbs
that bind onto P3c's existing `herd_action` shell-out funnel — **zero new Tauri commands, zero new `api.ts`
functions**, the delta is three `ALLOWED`-table rows plus a frontend action-registry entry.

**Design principle for this slice** (Albert's standing rule): get the *seams* right for future growth — the
gates tray as an isolated `.psec` a future questions tray can sit beside — while honoring YAGNI on the first cut
(no shared "operator-inbox" abstraction, no board-lane rework, no dependency-graph rendering; those are named,
separately-deferred slices).

## 2. Goals & non-goals

**Goals.** The operator, without leaving the deck, can **see** the herd's dispatch state — every gate awaiting a
decision, the resolved dispatch mode and its source, every stranded/parked task, and which queued tasks are
pooled (and for which role) — and can **act** on it with token-free writes: approve/hold a gate and change the
dispatch mode. Monitoring lives in the HUD overview (reusing the `SystemAlerts` idiom); controls live where their
scope says they belong (gate actions on the write-capable Deck; the herd-wide mode toggle on
`MissionControlBar`). Every new read is an additive `ArenaDto` projection; every new write is one row on the
existing `herd_action` funnel. The dispatch engine (P4b-2) is untouched.

**Non-goals (deferred — YAGNI; each is a named, separate slice).**
- **A shared "operator-inbox" component** unifying gates + clarification questions — the clarify-Q&A slice is
  separately deferred and its shape is unknown. The gate tray reads `pending_gates()` directly (not `inbox
  --json`, which is questions-only — `main.rs:2688-2693`). The tray is built as an isolated `.psec` so a future
  questions tray drops in beside it with no rework (§1 principle), but no abstraction is built now.
- **Dependency / readiness graph rendering** on the board (the deferred "GUI dep-render" slice). P4c adds only
  the `target_role` badge (a pure passthrough already on `snap.tasks`), not edges or readiness lanes.
- **Board lanes** for stranded/parked tasks — surfaced as alerts only (v1); a "stranded" `ObjectiveBoard` lane
  is a later refinement.
- **Owner-side gate authorship** (`gate set`) and **batch approval** (`gate approve --all`) — CLI-side deferrals
  from P4b-2 §2; the tray approves one gate at a time.
- **A confirm modal** on any P4c write — both verbs are reversible (§3 dec. 3); reversible verbs are instant +
  ledgered, matching the shipped `deckMode`/`task_requeue` bar.
- **Any dispatch-engine change** — no new event kind, no new store write path, no CLI semantics. P4c reads
  existing state and invokes existing verbs.

## 3. Locked decisions (settled — do NOT relitigate)

1. **Read seam = additive DTO projections; write seam = the existing `herd_action` funnel.** All new *state*
   goes on `ArenaDto` through the one plumbing seam `Snapshot::load → build_arena_dto` (`watcher.rs:83-85` and
   the identical `open_workspace` call `main.rs:380-382`). All new *writes* resolve an action KEY against the
   `ALLOWED` table (`main.rs:531-544`) → argv via `std::process::Command` (no shell, no interpolation). **No new
   `#[tauri::command]`, no new `api.ts` function** (write-pathway map).
2. **Monitoring in the HUD overview, controls by scope.** The pending-gates tray and strand/parked alerts are
   `.psec` blocks / `SystemAlerts` rows in `HudPanel` overview (read). Gate APPROVE/HOLD live on the
   write-capable **Command Deck** (which already owns every write path). The dispatch-mode toggle lives on
   **`MissionControlBar`** — dispatch mode is herd-wide durable state (it governs the whole herd's
   auto-dispatch), so it sits with the herd-wide verbs (REDIRECT/COMPLETE), **not** the Deck's COMMAND/COMPOSE
   *view* toggle (which is a per-view UI mode; conflating a view-mode with a herd-state-mode would mislead).
3. **Both writes are reversible → instant + ledgered, no confirm modal.** `gate hold` is the inverse of `gate
   approve` (and a GUI undo for a mis-click); a mode flip is reversible by flipping back. Both route through
   `Deck.fire()` (`Deck.tsx:80-92`) → Order Ledger + toast, like the shipped reversible verbs. **No optimistic
   update** — the next watcher tick repaints after the CLI bumps `data_version` (N04). The `auto→manual`
   blast-radius (silently halts herd-wide auto-dispatch) is real but reversible and ledgered; the resolved-mode
   indicator makes the current state unmissable.
4. **The gates tray shows every *un-cleared* gate (required **and** held), not just `required`.** A held gate
   must stay visible with an APPROVE to release it — otherwise HOLD would remove a row with no in-GUI way back
   (a trap). This needs a sibling read `store.open_gates()` returning gates whose state ∈ {required, held} —
   **each paired with its state**, since `TaskRecord` carries no gate-state field;
   `pending_gates()` (`store.rs:475-499`) scans only `required`. APPROVE clears either state; an `approved` gate
   leaves the tray (and, per P4b-2 dec. 3b, its approval persists across reclaim/redispatch — the tray never
   re-shows it).
5. **Dispatch mode is projected fresh from `resolve_dispatch_mode` (`herd.rs:191-204`), not reconstructed from
   events** (a mode change is not itself an event). The projection reports both the resolved mode and its
   **source** tier (run-override meta / project config / default), mirroring what `drover dispatch status`
   prints.
6. **`target_role` is a pure DTO passthrough.** It already rides on `snap.tasks`; P4c stops dropping it at
   `lane()` (`dto.rs:414-421`) and adds it to `TaskNodeDto`. No new read. Read-only tolerance is already handled
   by DISP-N02's `target_role_projection` — a legacy db simply yields `None`.
7. **The engine is untouched.** P4c introduces no new dispatch semantics, event kind, or store write. Its only
   writes are invocations of the existing `gate`/`dispatch mode` verbs; its only reads are the existing dispatch
   reads. If a P4c projection and `drover dispatch status` ever disagree, `dispatch status` is authoritative and
   the projection is the bug.

## 4. Requirements

### Functional — read seam (additive `ArenaDto` projections)

- **DSURF-F01** — `ArenaDto` **shall** gain `gates: Vec<GateDto>` where `GateDto { task_id, title, state }` and
  `state ∈ {"required","held"}`, populated in `build_arena_dto` from a new read `store.open_gates()` — a
  gate-meta scan (`SELECT key,value … WHERE key LIKE 'gate:%' AND value IN ('required','held')`) returning each
  gate's **state paired with its task** (`TaskRecord` has **no** gate-state field, so the state must be carried
  alongside, e.g. `Vec<(GateState, TaskRecord)>`); the `title` is read from the task record **per row** (there
  is no gate↔title SQL join). An `approved` gate is **absent** (dec. 4). On a legacy/gate-free db the vector is
  empty. The read is read-only (GUI holds no writable handle).
- **DSURF-F02** — `ArenaDto` **shall** gain `dispatch_mode: String` (∈ `{auto,gated,manual}`) and
  `dispatch_mode_source: String` (the winning precedence tier), from `resolve_dispatch_mode(&store, workspace)
  -> (String, ModeSource)` (`herd.rs:191-204`) — which **already returns both** mode and source, so the
  projection reuses the precedence logic with zero re-implementation. It needs the workspace `&Path` (the
  ProjectConfig tier reads `.drover/drover.yml` via `declared_dispatch_mode`), which `build_arena_dto` already
  holds. **Distinct** from `ObjectiveDto.mode` (the goal mode). Default `auto` on any db.
- **DSURF-F03** — `alerts_of` (`dto.rs:273-372`) **shall** gain two cases: a **strand** alert (WARN) per ready
  pooled task with no idle role-match, naming the role — computed from current `Snapshot` state
  (`snap.tasks.target_role` × `snap.agents` presence/role, the same join `agent_task` already does, matching
  `drover dispatch status` at `main.rs:2622-2636`); and a **parked** alert (ERROR) **derived from `snap.events`
  filtered on `kind == 'dispatch_parked'`** — the once-per-park `surface_once` signal (`herd.rs:1095`) already
  in `recent_events` — mirroring the existing events-sourced `loop_break` case in `alerts_of`. Parked-by-event
  is deliberate: neither `dispatch_attempts` (a meta counter) nor `max_dispatch_attempts` (a `Policy` field) is
  on the read-only `Snapshot`, and `alerts_of(&Snapshot)`/`build_arena_dto` hold **no** `Store` handle — the
  event is the only park signal reachable without new plumbing. Bounded by the `recent_events` window (a park
  older than the window is not re-detected; each park surfaces once) — acceptable for a live current-alerts
  tray; the durable-recompute path is the §13 growth seam.
- **DSURF-F04** — `TaskNodeDto` (`dto.rs:157-162`) **shall** carry `target_role: Option<String>`, copied in
  `lane()` (`dto.rs:414-421`) from `snap.tasks`, and the frontend `TaskNode` type (`types.ts:79-83`) **shall**
  gain the field. It is read-only-tolerant via the existing `target_role_projection` (DISP-N02): a legacy db
  yields `None` and no badge.

### Functional — render (monitoring)

- **DSURF-F05** — The HUD overview rail **shall** render a **pending-gates tray** — a new `.psec` block in
  `HudPanel` (`HudPanel.tsx:46-64`) — headed with the count ("N gates awaiting you") and one row per
  `arena.gates` entry (`task_id — title`, plus a HELD marker when `state="held"`), each row carrying an
  **APPROVE** and a **HOLD** button (DSURF-F06). Empty `gates` → the tray is absent (no empty-state clutter).
  It is a self-contained block a future questions tray can sit beside (§2, §3 principle).
- **DSURF-F06** — Strand and parked alerts (DSURF-F03) **shall** render as `SystemAlerts` rows in
  the `HudPanel` overview (WARN / ERROR), and the pooled `target_role` (DSURF-F04) **shall** render as a
  "waiting for {role}" badge on the relevant `ObjectiveBoard` task node — both reusing existing components with
  no new severity/render machinery.

### Functional — control (token-free writes)

- **DSURF-F07** — `gate approve`/`gate hold` **shall** bind onto the existing write funnel with **two** new
  `ALLOWED` rows (`main.rs:531-544`) — `("gate_approve", &["gate","approve"])`, `("gate_hold",
  &["gate","hold"])` — plus matching `deck_tests` guards, registered in `lib/actions.ts` (`ACTIONS` +
  `VERB_WORDS`, `actions.ts:10-36`) and fired via `Deck.fire()` as `herd_action("gate_approve",[taskId])` /
  `herd_action("gate_hold",[taskId])` → Order Ledger + toast, **no confirm modal, no optimistic update** (dec.
  3). No new Tauri command, no new `api.ts` function.
- **DSURF-F08** — The dispatch-mode control **shall** be a 3-way segmented selector on `MissionControlBar`
  (`MissionControlBar.tsx:26-37`) that fires `herd_action("dispatch_mode",[mode])` (a **third** new `ALLOWED`
  row `("dispatch_mode", &["dispatch","mode"])`) through `Deck.fire()`, instant + ledgered (dec. 3), beside a
  read-only indicator showing `dispatch_mode` + `dispatch_mode_source` (DSURF-F02).
- **DSURF-F09** — The existing TopNav "Mode" cell (`TopNav.tsx:99-105`, the *goal* mode) **shall** be relabeled
  **"Goal"** to disambiguate; no second "Mode" cell is added (dispatch mode's read+write are co-located on
  `MissionControlBar`, DSURF-F08).

### Non-functional

- **DSURF-N01** **Additive & backward-compatible.** Every new DTO field is additive; no existing field changes
  meaning (the TopNav relabel is cosmetic copy). `open_gates()` on a gate-free db returns empty; `target_role`
  is legacy-tolerant via the existing projection (DISP-N02). Every existing DTO/store/vitest test stays green
  unchanged.
- **DSURF-N02** **Read-only DB model preserved (the D3/D9 invariant).** The GUI holds **no** writable DB handle:
  all new reads go through the read-only Snapshot/Store; all new writes are token-free supervisor CLI verbs shelled
  via `herd_action`. No writable handle is introduced.
- **DSURF-N03** **No new Tauri commands, no new `api.ts` functions, no new dependencies** (the BACK-N08 / DISP-N03
  discipline continues). The entire backend write delta is 3 `ALLOWED` rows + guards; the frontend write delta is
  registry entries.
- **DSURF-N04** **No optimistic update — repaint is authoritative.** A write reflects in the UI only after the
  next watcher tick repaints (the CLI bumps `data_version`); the UI never fabricates post-write state (P3c N04).
- **DSURF-N05** **Projection resilience.** A store error while projecting `gates`/`dispatch_mode`/strand/parked
  **shall** degrade that field to empty/default and never fail the snapshot build — the watcher tick must never
  crash on a dispatch projection (the BACK-N04 / DISP-N07 discipline).
- **DSURF-N06** **Engine-untouched.** P4c adds no dispatch semantics, event kind, or store write path; the P4b-2
  engine and its tests are unchanged (dec. 7).
- **DSURF-N07** **Consistency with the CLI.** A P4c projection **shall** show what the corresponding
  `drover dispatch status` / `drover inbox` read shows for the same db state; where feasible, a test seeds a
  store and asserts the projection matches the CLI read (dec. 7).

## 5. Use cases (black-box)

- **UC-1 — Approve a gate from the deck.** Three `--gate` tasks are `required` under `gated` mode. The tray shows
  "3 gates awaiting you," one row each. The operator clicks **APPROVE** on one → `herd_action("gate_approve",
  [id])` → Order Ledger + toast; the next watcher tick repaints and the row is gone (its gate is `approved`, so
  `open_gates` no longer returns it); the engine dispatches the task on its next tick.
- **UC-2 — Change dispatch mode.** The `MissionControlBar` indicator reads "Dispatch: auto (default)." The
  operator selects **gated** → `herd_action("dispatch_mode",["gated"])`, ledgered, no modal; next tick the
  indicator reads "gated (run-override)" and the engine honors it.
- **UC-3 — A stranded task is visible.** A ready `--role deployer` task has no idle deployer; a WARN strand alert
  ("ready, no idle deployer") appears in the HUD overview. The operator brings a deployer up; the next tick
  clears the alert (the task dispatched).
- **UC-4 — A poison-parked task is visible.** A task hits `max_dispatch_attempts`; an ERROR parked alert appears
  in the overview. (The `dispatch_parked` event also shows in the chronicle; the alert is the persistent
  current-state surface.)
- **UC-5 — Undo an accidental approve / park a gate.** The operator mis-approves, or wants to park a `required`
  gate; they click **HOLD** on that task's tray row → the gate becomes `held` and **stays in the tray** (dec.
  4, `open_gates` returns held) with an APPROVE to release it later.
- **UC-6 — Legacy / pre-P4b workspace.** A db without gate meta or `target_role` opens read-only: the gates tray
  is absent (empty `gates`), the mode indicator reads "auto (default)," no `target_role` badges render, and no
  projection crashes (DSURF-N01/N05).
- **UC-7 — A write fails.** `drover gate approve <id>` returns nonzero (e.g. unknown id): `herd_action` returns
  `{ok:false, stderr}`; the toast shows the stderr and the tray is unchanged — no phantom state (DSURF-N04).

## 6. Architecture & data flow

```
drover herd.db (read-only)                         drover-gui
  watcher tick (25ms/1s) ─► Snapshot::load ─► build_arena_dto:
                                              │  DSURF-F01 gates   ← store.open_gates()
                                              │  DSURF-F02 mode    ← resolve_dispatch_mode()
                                              │  DSURF-F03 strand/parked → alerts_of()
                                              │  DSURF-F04 target_role  ← snap.tasks (passthrough)
                                              └► ArenaDto ──(snapshot IPC)──► zustand store ──► HUD / Deck / Board

  operator clicks APPROVE / HOLD / mode ──► Deck.fire() ──► invoke herd_action(key,args)
                                              │  std::process::Command "drover gate approve <id>" | "drover dispatch mode <m>"
                                              │  (workspace cwd, no shell) ─► ActionOutcome{ok,code,stdout,stderr}
                                              └► Order Ledger + toast; CLI bumps data_version ─► next tick repaints (no optimistic update)
```

The webview stays a dumb renderer (`types.ts:5`): all dispatch state is projected server-side and all writes
funnel through one shell-out. drover gains **one** read (`open_gates`) and **zero** new write paths; the GUI
gains **zero** Tauri commands. Both the live-watcher path (`watcher.rs:83`) and the initial `open_workspace`
path (`main.rs:380`) call `build_arena_dto`, so the projections appear on first paint and every tick.

## 7. Data model

**No schema change.** All state read by P4c already exists:

- **Gates** — `meta[gate:<task_id>] ∈ {required, approved, held}` (P4b-2). `open_gates()` is a new **read** over
  this same meta, returning `{task_id, title, state}` for state ∈ {required, held} (dec. 4). No column, no write.
- **Dispatch mode** — resolved from `META_DISPATCH_MODE` (run-override) → `.drover/drover.yml` `dispatch.mode:`
  → default `auto` by the existing `resolve_dispatch_mode` (`herd.rs:191`); P4c only reads it.
- **Strand / parked** — strands recomputed from the ready-pooled × idle-agent sets on the `Snapshot` (as
  `dispatch status` does, `main.rs:2622-2636`); **parked derived from the `dispatch_parked` event** in
  `snap.events` (resolved in DSURF-F03) — the meta counter `dispatch_attempts:<id>` and the
  `max_dispatch_attempts` `Policy` are **not** on the read-only `Snapshot`, so the event is the reachable signal.
- **`target_role`** — already on `TaskRecord`/`snap.tasks` (`store.rs:78`), legacy-tolerant via
  `target_role_projection` (DISP-N02). Pure passthrough.

## 8. Config & security

No new config, no new capability or trust surface. `gate approve`/`gate hold`/`dispatch mode` are the existing
token-free supervisor verbs; P4c merely lets the operator invoke them from the deck through the same
`herd_action` shell-out that already runs `task_requeue`/`task_cancel`. The argv is built from a fixed `ALLOWED`
prefix + the task id / mode word (no shell, no interpolation — `main.rs:855-878`); an out-of-range mode word is
refused CLI-side. The GUI still holds no writable DB handle (DSURF-N02). No new autonomous authority is granted:
every write is an explicit operator click that maps 1:1 to a CLI verb the operator could already run.

## 9. Durability & failure modes

| Condition | Behaviour |
|---|---|
| Store error projecting gates/mode/strand/parked | That field degrades to empty/default; snapshot build never fails (DSURF-N05). |
| Legacy db (no gate meta / no `target_role`) | Empty tray, "auto (default)" indicator, no badges, no crash (DSURF-N01, UC-6). |
| Write verb returns nonzero (unknown id, bad mode) | `herd_action` returns `{ok:false,stderr}`; toast shows stderr; no state change (DSURF-N04, UC-7). |
| Two clicks before a repaint (double-approve) | Idempotent CLI verb (P4b-2); second is a no-op; no optimistic state to desync (DSURF-N04). |
| Gate approved then reclaimed/redispatched | Approval persists (P4b-2 dec. 3b); tray never re-shows it (dec. 4). |
| Accidental approve / desire to park | HOLD re-withholds; the held gate stays in the tray (dec. 4, UC-5). |
| Projection disagrees with `dispatch status` | `dispatch status` is authoritative; the projection is the bug (dec. 7, DSURF-N07). |

## 10. Command / IPC surface (all additive)

- **DTO (backend → GUI):** `ArenaDto.gates: Vec<GateDto>`, `ArenaDto.dispatch_mode`,
  `ArenaDto.dispatch_mode_source`, two new `alerts_of` cases, `TaskNodeDto.target_role`. No field removed or
  repurposed.
- **Writes (GUI → drover):** three `herd_action` keys — `gate_approve`, `gate_hold`, `dispatch_mode` — over the
  existing funnel. **No new Tauri command, no new `api.ts` function.**
- **CLI:** unchanged. P4c adds no drover verb; it invokes the P4b-2 verbs (`gate approve|hold`, `dispatch
  mode`).

## 11. Testing strategy & traceability

Every requirement gets ≥1 test; the read-only tolerance and write-binding seams get dedicated ones.

- **DSURF-F01** (Rust) — `open_gates()` returns required+held (not approved), joined to titles; `build_arena_dto`
  projects `gates` from a seeded store; empty on a gate-free db.
- **DSURF-F02** (Rust) — `dispatch_mode`/`dispatch_mode_source` projected with correct precedence (meta >
  config > default); distinct from goal mode.
- **DSURF-F03** (Rust) — a seeded ready-pooled-no-idle `Snapshot` yields a strand alert naming the role
  (matching `dispatch status`, DSURF-N07); a `Snapshot` whose `events` include a `dispatch_parked` entry yields
  a parked ERROR alert and one without does not (the events-sourced path, mirroring the `loop_break` alert test).
- **DSURF-F04** (Rust) — `TaskNodeDto.target_role` populated for a pooled task; `None` for a pinned one and for a
  legacy read-only db (the `answered_at`-class regression guard).
- **DSURF-F07 / F08** (Rust) — the three new `ALLOWED` rows resolve to the correct argv (`deck_tests` guard,
  `main.rs:1071+`); no other action key is affected.
- **DSURF-F05 / F06 / F08 / F09** (vitest) — the store ingests the new DTO fields; the gates tray renders one row
  per gate with the count header and fires `herd_action("gate_approve"|"gate_hold",[id])`; the mode selector
  fires `herd_action("dispatch_mode",[mode])`; strand/parked render as SystemAlerts rows; the `target_role`
  badge renders; the TopNav cell reads "Goal."
- **DSURF-N01** — full existing DTO/store/vitest suite green; no existing field changed.
- **DSURF-N04** — a mocked failing `herd_action` surfaces the stderr toast and leaves the tray unchanged (no
  optimistic update).
- **DSURF-N05** — a projection error path degrades to empty/default without failing the snapshot build.

## 12. Module layout

- **`src/store.rs`** — `open_gates()` (the one new read: gate-meta scan `value IN ('required','held')`,
  returning each gate's **state paired with its `TaskRecord`** — `TaskRecord` has no gate-state field — with the
  title read per row, no gate↔title JOIN). The only drover-crate change.
- **`gui/src-tauri/src/dto.rs`** — `GateDto` + `ArenaDto.gates`; `ArenaDto.dispatch_mode`/`dispatch_mode_source`;
  two `alerts_of` cases (strand/parked); `TaskNodeDto.target_role` + the `lane()` copy. The projections in
  `build_arena_dto`, each guarded per DSURF-N05.
- **`gui/src-tauri/src/main.rs`** — three `ALLOWED` rows (`gate_approve`, `gate_hold`, `dispatch_mode`) +
  `deck_tests` guards. **No `generate_handler!` edit.**
- **`gui/ui/src/`** — `types.ts` (DTO field mirrors: `gates`, `dispatch_mode`, `dispatch_mode_source`,
  `TaskNode.target_role`); `lib/actions.ts` (`ACTIONS` + `VERB_WORDS` entries for the three verbs); a
  `GatesTray` `.psec` in `components/HudPanel.tsx`; the mode selector + indicator in
  `components/MissionControlBar.tsx`; the `target_role` badge in `views/ObjectiveBoard.tsx`; the TopNav relabel
  in `components/TopNav.tsx`; strand/parked flow through the existing `SystemAlerts`.

**Resolved during spec verification (formerly the one open detail):**
- **Parked read-source (DSURF-F03) — RESOLVED to the event source.** The parked alert derives from
  `snap.events` filtered on `kind == 'dispatch_parked'`, **not** a `dispatch_attempts ≥ max` formula: neither
  operand is on the read-only `Snapshot` and `alerts_of`/`build_arena_dto` hold no `Store` handle. It mirrors
  the existing `loop_break` alert. The plan implements exactly this + its test; the durable-recompute
  alternative is the §13 growth seam.

## 13. Open risks

- **The read-only projection is the known landmine (again).** Any new read of `target_role`/gate meta against a
  pre-migration db must tolerate a missing column/row — the exact `answered_at` GUI-regression class P4a
  shipped-then-fixed and P4b-2 guarded. DSURF-F04 reuses the existing `target_role_projection`; DSURF-N01's
  legacy-db test is mandatory, not optional.
- **Projection ↔ CLI drift & the parked window.** If the **strand** projection recomputes state differently
  from `dispatch status`, the deck lies — mitigated by DSURF-N07 (assert the projection matches the CLI read)
  and dec. 7 (`dispatch status` authoritative). The **parked** alert instead mirrors the `dispatch_parked`
  event and is bounded by the `recent_events` window: a park older than the window won't re-surface. Accepted
  for a live current-alerts tray; the durable-recompute upgrade — surface `dispatch_attempts` + the
  `max_dispatch_attempts` const onto `Snapshot` for a true `≥max` test — is the named YAGNI growth seam.
- **`MissionControlBar` scope legibility.** Putting the mode toggle there asserts it is herd-wide; if operators
  read it as per-session it could surprise. The resolved-mode indicator (mode + source) is the mitigation —
  it always shows the true current state.
- **Tray/questions seam.** Building the gates tray as an isolated `.psec` bets the future questions tray fits
  the same shape. Low-cost bet: if it doesn't, the tray stands alone unchanged and the questions slice picks its
  own home.
