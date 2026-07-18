# P3a — Tauri GUI Shell + Read-Only Live Dashboard — Design

> **Status:** Approved-for-planning · **Date:** 2026-07-18 · **Author:** drover team (brainstormed with Albert)
> **Predecessor:** `2026-07-17-p2-observability-design.md` (v0.3.0) and the loadout-subagents spec (v0.4.0)
> **Successor:** P3b flow-graph HUD (React Flow + PixiJS particle edges) → P3c pane grids + role/loadout wiring + herd actions → P3d audio announcer + persona polish
> **Grounding:** `docs/research/p3-gui-context-map-2026-07-18.md` (6-reader context map) and `docs/research/fireworks-tech-graph-2026-07-17.md`

## 1. Context

P3 brings drover a desktop GUI. Albert sliced P3 foundation-first into four sub-phases, each with
its own brainstorm→spec→plan→ship cycle; **this spec covers P3a only**: a Tauri v2 shell with a
read-only, glassmorphic, live dashboard over one drover workspace.

The context map's central finding shapes everything: **the DB is the bus.** drover has no server —
the entire live surface is SQLite/WAL plus polling `PRAGMA data_version` every 25ms (`watch.rs`).
The GUI therefore opens the same `.drover/herd.db` as a *second reader* and needs no new IPC,
socket, or server. The TUI's `Snapshot` read-model, palette, and heartbeat thresholds are reused as
a 1:1 conceptual blueprint; only the rendering is new. Later slices (P3b flow graph, P3c actions,
P3d announcer) build on the pipeline this slice lays down.

## 2. Goals & non-goals

Priority-ordered goals:

1. **Session restore** — launch the app, land on the last workspace, and see the herd's persisted
   state repainted from the DB, herd running or not.
2. **Live dashboard** — a full mirror of the TUI dash (goal banner, persona roster, 4-lane kanban,
   event feed, throughput sparkline, stats) that updates within ~1s of any DB change.
3. **Glass identity** — the glassmorphic theme, seeded from the TUI palette, that the rest of P3
   inherits.
4. **Foundation for P3b–P3d** — the snapshot/event pipeline, workspace gate, and asset delivery
   that later slices consume unchanged.

Non-goals (explicitly deferred): any write or action (nudge, send, task ops — P3c), the flow-graph
HUD (P3b), armory viewing/editing and pane/terminal embedding (P3c), audio announcer and persona
voice (P3d), multi-workspace mission control, auto-respawn on launch, OTLP/telemetry interplay.

## 3. Locked decisions (Albert-approved — do not relitigate)

| # | Decision | Rationale |
|---|----------|-----------|
| D1 | P3 sliced foundation-first: **P3a shell+dashboard → P3b flow HUD → P3c grids/actions → P3d announcer**; each slice its own spec→plan→ship | Safest: foundation before wow; keeps each plan coherent (P1/P2-sized) |
| D2 | **Single workspace per window + persisted recents**; open-dialog picker; auto-open last valid workspace | Matches CLI/TUI model 1:1; a Dock-launched app has no cwd; mission-control can layer on later |
| D3 | **Full TUI-dash mirror** in P3a (no armory) | The `Snapshot` read-model already computes all of it; enough surface for the glass theme to be real |
| D4 | **Sidecar GUI crate** `gui/src-tauri` path-depping the drover lib; **no workspace-ification** of the shipped crate | "Engine lib stands alone" (P1 D6) pays off; zero churn to the v0.4.0 structure |
| D5 | **Snapshot-push** pipeline: watcher thread polls `data_version` @25ms (1s failsafe), reloads `Snapshot`, emits one Tauri event; webview renders latest | Proven by the TUI at ~30fps; consistent reads; frontend stays a dumb renderer |
| D6 | **DTO carries derived state** (presence fresh/stale/dead, per-agent + per-status hex colors, lane bucketing) computed lib-side | Single source of truth with the TUI's thresholds/palette; no logic drift in TS |
| D7 | Event feed tails `events_after` with an **in-memory GUI cursor**; backfill via `recent_events` cap on open | Never touches `telemetry.last_shipped_id` — the OTLP exporter owns that checkpoint |
| D8 | Persona images delivered as **bytes over IPC** (command), resolved from `.drover/personas.yml` with **bundled `include_bytes!` defaults** as fallback | No webview fs scope, no asset-protocol config; works before any personas.yml exists |
| D9 | Frontend = **React 18 + Vite + TS (strict) + zustand**; Vitest + React Testing Library as the frontend TDD runner | Locked vision needs React Flow in P3b; zustand fits snapshot-push; settles the frontend red/green convention |
| D10 | **Read-only is absolute** in P3a: read-only SQLite connection, no write API ever called | The herd must be provably unaffected by an observer |
| D11 | Requirement prefix **GUI-**, target **v0.5.0**, branch `p3a-gui-shell`, commits `feat(gui):` etc. | House conventions continue (P2=OBS-, loadout=SUB-) |

## 4. Requirements

Functional — "shall":

- **GUI-F01 Workspace gate.** The app shall open a workspace chosen via directory picker, validate
  it with the same discovery logic as the CLI (`find_workspace`), persist a recents list, auto-open
  the last valid workspace on launch, and mark/prune recents whose `.drover` vanished.
- **GUI-F02 Snapshot pipeline.** The backend shall watch `herd.db` by polling `data_version` every
  25ms with a 1s failsafe reload, and on change emit a full snapshot DTO as a Tauri event; the
  frontend shall render the latest received snapshot.
- **GUI-F03 Event feed.** On workspace open the backend shall backfill the most recent events
  (capped) and thereafter stream new rows via `events_after` using an in-memory cursor; the feed
  renders severity-tinted entries (reusing the P2 severity map) in a ~500-entry ring buffer.
- **GUI-F04 Dashboard mirror.** The dashboard shall render: goal banner; roster of persona cards
  (persona image, class emblem, role-color accent, presence indicator, unread badge,
  branch/worktree line, relative last-seen); kanban lanes queued/claimed/review/done with cancelled
  collapsed; throughput sparkline; stats strip (agents total/stale, avg delivery ms, done-by-agent).
- **GUI-F05 Presence & palette parity.** The snapshot DTO shall carry derived presence
  (fresh <15s, stale <120s, else dead) and hex colors (per-agent role colors incl. the FNV worker
  shades; per-status colors) computed in the drover lib from the same logic the TUI uses.
- **GUI-F06 Persona images.** A `persona_image(class)` command shall resolve `.drover/personas.yml`
  relative paths against the workspace root and fall back to bundled defaults for the five builtin
  roles plus the staged `security` placeholder.
- **GUI-F07 Session restore.** With no drover/herdr process running, the app shall render the full
  persisted state, a live/idle indicator derived from last-event age, and restore window geometry.
- **GUI-F08 Workspace switch.** Switching workspaces shall stop the old watcher, start a new one,
  and repaint with zero cross-workspace bleed (snapshot, feed, and persona caches all reset).

Non-functional — "must":

- **GUI-N01 Read-only.** The GUI must never write to `herd.db`: it opens with
  `SQLITE_OPEN_READONLY` (falling back to a normal connection that still never writes only if
  read-only open fails on WAL/shm grounds) and calls no write API.
- **GUI-N02 Cursor isolation.** The GUI must not read or advance `telemetry.last_shipped_id`.
- **GUI-N03 State separation.** GUI-local state (recents, last workspace, window geometry) must
  live in Tauri app-data, never in `herd.db`.
- **GUI-N04 Herd unaffected.** GUI reads must not block or starve the herd: WAL reader,
  `busy_timeout` set, no long-lived read transactions.
- **GUI-N05 Herd-down operation.** Every P3a view must function with the herd fully down.
- **GUI-N06 Lib purity.** The drover-lib changes (Snapshot lift, `open_read_only`, presence/palette
  helpers) must add zero new default-feature dependencies; the lean build
  (`--no-default-features --features cli,tui`) is unchanged.
- **GUI-N07 Bounded memory.** Backfill cap, tail batch cap, and the frontend ring buffer must bound
  memory regardless of `events` table size (it grows unbounded by design).
- **GUI-N08 Local-only.** The webview must make no network requests: strict CSP, all assets
  bundled or delivered over IPC.

## 5. Use cases (black-box)

1. **Morning-after restore.** Albert ran a mission yesterday, everything is closed. He launches the
   app: last workspace auto-opens, roster shows all agents dead (dim), kanban shows final lanes,
   feed shows the tail of yesterday's events with ages. No process was spawned. (GUI-F01/F07, N05)
2. **Watch a live mission.** `drover up` is herding in a terminal. In the GUI, persona cards pulse,
   unread badges tick, tasks slide lanes within ~1s of the DB change, sparkline moves. (GUI-F02–F05)
3. **Crash recovery.** The GUI is killed mid-mission and relaunched: it lands on the same
   workspace/geometry and repaints identical state from the DB — nothing was lost because the GUI
   persisted nothing domain-level. (GUI-F07, N03)
4. **Switch prototypes.** Albert switches from `agent-orchestrator` to another workspace via
   recents; the dashboard swaps cleanly. (GUI-F01/F08)
5. **Fresh directory.** He picks a folder with no `.drover`: a guided empty state explains how to
   start a herd; nothing is created. (GUI-F01, N01)

## 6. Architecture & data flow

```
        writes (herd, CLI, TUI)                       reads only (GUI-N01)
drover ─────────────────► .drover/herd.db ◄──────────────────────── gui/src-tauri
(agents, Herder::tick)       SQLite WAL                    Store::open_read_only
                                                                   │
                                                     watcher thread (per open workspace)
                                                     poll data_version @25ms, 1s failsafe
                                                                   │
                                                    Snapshot::load (lifted read-model)
                                                    events_after(gui_cursor) tail
                                                                   │
                                                       EventSink::emit(payload)
                                                    "snapshot" / "events" Tauri events
                                                                   │  JSON DTOs
                                                                   ▼
                                                    webview: React + Vite + TS + zustand
                                                    WorkspaceGate ─► Dashboard
                                                    (TitleBar · GoalBanner · RosterGrid
                                                     · Kanban · EventFeed · Spark · Stats)
```

- **Watcher lifecycle:** `open_workspace` validates, stops any prior watcher (atomic flag),
  opens the read-only Store, sends the initial payload (snapshot + backfill), then loops.
  All emits go through an `EventSink` trait — production impl wraps `app.emit`, tests use a channel.
- **Drover-lib lifts (small, surgical):** (1) promote the `Snapshot` read-model out of
  `tui/data.rs` into a pure-data lib module (no ratatui types) and `derive(Serialize)`;
  (2) add `Store::open_read_only`; (3) expose presence thresholds and palette→hex mapping so the
  DTO is computed once, lib-side. The TUI keeps consuming the same module.

## 7. Data mapping

| Source (lib) | DTO | Panel |
|---|---|---|
| `AgentRecord` + `Persona` + derived presence/color | `AgentCardDto` | RosterGrid / PersonaCard |
| `TaskRecord` + `TaskCounts` | `TaskDto` + lane buckets | KanbanBoard |
| `EventRecord` + severity map (P2 `otlp.rs`) | `FeedItemDto` | EventFeed |
| `throughput(bucket_ms, buckets)` | `SparkDto` | ThroughputSpark |
| meta goal / goal_mode / goal_summary | `GoalDto` | GoalBanner |
| `done_by_agent`, `avg_delivery_ms`, agents total/stale | `StatsDto` | StatsStrip |
| `personas.yml` → resolved bytes (or bundled default) | base64 via `persona_image` | PersonaCard art |

## 8. Config & security

- **No new drover config.** The GUI reads the workspace as-is.
- GUI-local state is a small JSON in Tauri app-data (`recents`, `last_workspace`) plus
  `tauri-plugin-window-state` for geometry. (GUI-N03)
- Strict CSP; no remote origins; persona bytes travel over IPC so the webview needs no filesystem
  scope. No env vars, no secrets, no network. (GUI-N08)
- The GUI does not register as an agent and holds no session token; it is a pure observer in P3a.

## 9. Durability & failure modes

| Failure | Behavior |
|---|---|
| Picked dir has no `.drover` | Guided empty state; nothing created; recents entry marked stale/pruned |
| Read-only open refused (WAL/shm edge) | Fall back to normal connection that never writes; log a warning (GUI-N01 held by discipline + tests) |
| Snapshot reload error mid-session | Keep last snapshot, show a "stale" banner, retry with backoff |
| Herd down / idle | Persisted state renders; live/idle chip from last-event age — this *is* restore (GUI-N05) |
| `events` table huge (unbounded growth) | Capped backfill, capped tail batches, ring buffer (GUI-N07) |
| Stale `pane_id`s after herdr/tmux restart | Harmless: display-only in P3a; presence derives from `last_seen`, not pane liveness |
| Schema drift (GUI vs older/newer DB) | Out of scope: GUI ships lockstep in-repo at the same version; risk-noted in §13 |
| GUI crash | Nothing domain-level lost (GUI-N03); relaunch = use case 3 |

## 10. Command surface (Tauri)

| Command | Does |
|---|---|
| `open_workspace(path)` | Validate via `find_workspace` → swap watcher → return `{snapshot, backfill_events}` |
| `list_recents()` / implicit auto-open | Persisted recents; last valid workspace opens on launch |
| `persona_image(class)` | Resolved or bundled image bytes (base64) |
| events (emitted) | `snapshot` (full DTO), `events` (tail batch), `watcher_error` (stale banner) |

No write-shaped command exists in P3a (GUI-N01); P3c introduces the action pathway (in-proc vs
shell-out decision deferred there on purpose).

## 11. Testing strategy & traceability

Frontend TDD convention (settled here for all of P3): every task is Red→Green→Commit; Rust tasks
use `cargo test`, frontend tasks use **Vitest + React Testing Library** as the red/green runner.
A **golden snapshot-DTO fixture is generated by a Rust test** into `gui/ui/src/fixtures/` so both
sides pin one contract. The final gate joins: `cargo test` (drover crate + gui crate) + `clippy
--all-targets -D warnings` + `fmt --check` + drover lean-build check + `npm test` + `vite build`.
`tauri-driver` e2e is deferred to P3c (first slice with actions worth driving).

| Test | Kind | Covers |
|---|---|---|
| T-01 `open_read_only` opens WAL db; write attempts fail; fallback path never writes | unit | GUI-N01 |
| T-02 Snapshot lift is pure data + serializes (golden JSON) | unit | GUI-F02, GUI-N06 |
| T-03 Presence thresholds (15s/120s boundaries) and hex palette map | unit | GUI-F05 |
| T-04 Watcher against a temp workspace: initial payload, emit-on-change, 1s failsafe | integration | GUI-F02 |
| T-05 Feed backfill cap + `events_after` cursor monotonicity; telemetry checkpoint untouched | integration | GUI-F03, GUI-N02, GUI-N07 |
| T-06 Workspace switch: old watcher stops, no cross-bleed in emitted payloads | integration | GUI-F08 |
| T-07 `persona_image` resolution order: personas.yml path → bundled default → security placeholder | unit | GUI-F06 |
| T-08 Recents persistence + stale pruning; app-data only (no herd.db writes) | unit | GUI-F01, GUI-N03 |
| T-09 Dashboard components render the golden fixture (roster, lanes, feed tint, spark, stats) | Vitest | GUI-F04 |
| T-10 WorkspaceGate empty/invalid states; stale banner on `watcher_error` | Vitest | GUI-F01, GUI-F07 |
| T-11 Ring buffer cap + live/idle chip from last-event age | Vitest | GUI-F03, GUI-F07 |
| T-12 Lean build unchanged; gui crate compiles; joined green gate script | build | GUI-N06 |
| T-13 Herd-down launch renders full persisted state (temp db, no processes) | integration | GUI-F07, GUI-N05 |
| T-14 `busy_timeout` set; reads are short-lived (no open tx across poll ticks) | unit | GUI-N04 |
| T-15 CSP config asserts no remote origins; no network access in webview config | unit | GUI-N08 |

## 12. Module layout

```
drover/
  src/snapshot.rs          # lifted read-model + presence + palette-hex (TUI re-consumes it)
  src/store.rs             # + open_read_only
  gui/
    src-tauri/             # crate "drover-gui" — path-dep on drover lib
      src/main.rs          #   tauri builder + commands
      src/watcher.rs       #   poll loop, EventSink trait (prod=app.emit, test=channel)
      src/dto.rs           #   SnapshotDto/AgentCardDto/FeedItemDto/…
      src/personas.rs      #   resolution + include_bytes! bundled defaults
      src/appstate.rs      #   recents / last-workspace persistence
    ui/                    # Vite + React 18 + TS strict + zustand
      src/store.ts, theme.css
      src/components/{WorkspaceGate,TitleBar,GoalBanner,RosterGrid,PersonaCard,
                      KanbanBoard,EventFeed,ThroughputSpark,StatsStrip}.tsx
      src/fixtures/snapshot.json   # generated by a Rust test (T-02)
```

## 13. Open risks

1. **WAL read-only nuance** — a read-only connection can't create the `-shm` file on some states;
   mitigated by the never-writes fallback (T-01 pins it).
2. **Snapshot lift entanglement** — `tui/data.rs` helpers may lean on ratatui types; the lift must
   keep the module pure-data (palette mapping returns hex strings, not `Color`).
3. **Node toolchain enters the repo** — `package-lock.json` committed, Node ≥20 documented in
   README; CI story deferred.
4. **Tauri v2 macOS dev loop** — dev builds need no signing, but first-run tooling
   (`cargo tauri dev`) adds setup friction; document it.
5. **Glass blur cost** — `backdrop-filter` on many panels can tax weak GPUs; acceptable (mac
   primary target), and panels are few.
6. **Schema lockstep only** — opening a herd.db written by a different drover version is undefined;
   acceptable while the GUI ships in-repo at the same version.
