# P3a — Tauri GUI Shell + Read-Only Live ARENA (hero-select + armory) — Design

> **Status:** Approved-for-planning · **Date:** 2026-07-18 · **Author:** drover team (brainstormed with Albert)
> **Predecessor:** `2026-07-17-p2-observability-design.md` (v0.3.0) and the loadout-subagents spec (v0.4.0)
> **Supersedes:** `2026-07-18-p3a-gui-shell-design.md` **D3** ("full TUI-dash mirror, no armory") — Albert
> rejected the dashboard build ("cool but a glorified kanban") and approved the gamified ARENA direction.
> All BACKEND decisions and every **GUI-N\*** non-functional requirement of that spec are carried forward here.
> **Successor:** P3b flow-graph HUD (React Flow + PixiJS particle edges) → P3c pane grids + herd actions (re-arm/nudge/send) → P3d audio announcer + persona voice
> **Visual source of truth:** `gui/design/arena-blend.html` (approved mockup) · brief `gui/design/BRIEF.md` · patterns `gui/design/PATTERNS.md`
> **Grounding:** `docs/research/p3-gui-context-map-2026-07-18.md` (6-reader context map)

## 1. Context

P3 brings drover a desktop GUI. Albert sliced P3 foundation-first into four sub-phases; **this spec covers
P3a only**. The superseded shell spec proposed a faithful mirror of the TUI dashboard. Albert rejected that
surface as "a glorified kanban" and approved a **gamified ARENA**: a hero-shooter / MOBA / action-RPG
**hero-select + loadout/armory** interface over one drover workspace — read-only and live. drover's own code
already frames this world (`tui/armory.rs`: *"a full-screen class loadout editor with action-RPG energy … Pick
a class on the left, equip its build on the right — runtime, model, doctrine, perks, MCP gear. Missions
completed feed each class's level."*), so the theme is real product vocabulary, not decoration.

The backend is **unchanged from the superseded spec**: **the DB is the bus.** drover has no server — the live
surface is SQLite/WAL plus polling `PRAGMA data_version` (`watch.rs`). The GUI opens the same `.drover/herd.db`
as a *second, read-only reader* and needs no new IPC, socket, or server. The TUI's `Snapshot` read-model,
palette, and heartbeat thresholds are reused as the conceptual blueprint; only the rendering is new — and now
the rendering is two AAA game screens instead of a dashboard. Later slices (P3b flow graph, P3c actions incl.
the "re-arm" pathway teased in the ARMORY, P3d announcer) build on the pipeline this slice lays down.

**Data-honesty is a hard rule.** Albert rejects fabricated numbers (we already had to kill a fake stat bar).
Every gamified value on screen — level, XP fill, rarity tier, DEPLOYED/HOLDING/DOWN state, match progress, OPS
TEMPO, contribution — **must derive from real data via a documented formula** (§4 GUI-F04, §7). The per-agent
`level`/`xp%` literals baked into `arena-blend.html` are **illustrative mock values**; the shipped DTO
recomputes them lib-side from the derivations locked below.

## 2. Goals & non-goals

Priority-ordered goals:

1. **Session restore** — launch, land on the last workspace, and see the herd's persisted state repainted from
   the DB, herd running or not.
2. **ARENA hero-select** — a cinematic hero-select over the live herd: grouped roster, hero splash + big
   lower-third, objective header with match progress + OPS TEMPO, CHRONICLE kill-feed, loadout preview.
   Updates within ~1s of any DB change.
3. **ARMORY character-sheet** — the selected hero's full build screen: level plate + missions→XP, equipped
   build (runtime / model-tier / doctrine), passive runes (perks), MCP gear, summons (subagents), combat stats,
   engine roster, re-arm CTA (ghosted in P3a).
4. **Honest gamification** — a lib-derived loadout/gamification DTO where every displayed number is sourced.
5. **Glass/AAA identity + foundation for P3b–P3d** — the theme, snapshot/event pipeline, workspace gate, and
   asset delivery that later slices consume unchanged.

Non-goals (explicitly deferred): any write or action — **including the "re-arm / equip / respawn" the ARMORY
advertises** (P3c); nudge/send/task ops (P3c); the flow-graph HUD (P3b); loadout *editing* and pane/terminal
embedding (P3c); audio announcer and persona voice (P3d); multi-workspace mission control; auto-respawn on
launch; OTLP/telemetry interplay.

## 3. Locked decisions (Albert-approved — do not relitigate)

| # | Decision | Rationale |
|---|----------|-----------|
| D1 | P3 sliced foundation-first: **P3a shell+arena → P3b flow HUD → P3c grids/actions → P3d announcer**; each slice its own spec→plan→ship | Safest: foundation before wow; keeps each plan coherent (P1/P2-sized) |
| D2 | **Single workspace per window + persisted recents**; open-dialog picker; auto-open last valid workspace | Matches CLI/TUI model 1:1; a Dock-launched app has no cwd; mission-control can layer on later |
| **D3** | **~~Full TUI-dash mirror (no armory)~~ → SUPERSEDED. P3a ships a gamified ARENA: two read-only views — (1) ARENA hero-select over the live herd, (2) ARMORY class character-sheet — faithful React port of `gui/design/arena-blend.html`** | Albert rejected the dashboard ("glorified kanban"); drover already frames agents as classes/heroes with loadouts and mission-fed levels — the armory is real product surface |
| D4 | **Sidecar GUI crate** `gui/src-tauri` path-depping the drover lib; **no workspace-ification** of the shipped crate | "Engine lib stands alone" (P1 D6) pays off; zero churn to the v0.4.0 structure |
| D5 | **Snapshot-push** pipeline: watcher thread polls `data_version` @25ms (1s failsafe), reloads `Snapshot`, emits one Tauri event carrying the full DTO (roster + loadouts + objective); webview renders latest | Proven by the TUI at ~30fps; consistent reads; frontend stays a dumb renderer; live missions → live levels |
| D6 | **DTO carries all derived state** (presence state, per-agent/per-status hex colors, lane buckets, **level/xp, rarity tier, match progress, OPS-TEMPO**) computed lib-side | Single source of truth with the TUI's thresholds/palette; the honest formulas live in Rust, never in TS |
| D7 | Event feed (CHRONICLE) tails `events_after` with an **in-memory GUI cursor**; backfill via `recent_events` cap on open | Never touches `telemetry.last_shipped_id` — the OTLP exporter owns that checkpoint |
| D8 | Persona images delivered as **bytes over IPC** (command), resolved from `.drover/personas.yml` with **bundled `include_bytes!` defaults** as fallback | No webview fs scope, no asset-protocol config; works before any personas.yml exists |
| D9 | Frontend = **React 18 + Vite + TS (strict) + zustand**; Vitest + React Testing Library as the frontend TDD runner | Locked vision needs React Flow in P3b; zustand fits snapshot-push; settles the frontend red/green convention |
| D10 | **Read-only is absolute** in P3a: read-only SQLite connection, no write API ever called; the ARMORY "re-arm" CTA is a **ghosted, non-wired affordance** | The herd must be provably unaffected by an observer; P3c owns the first write pathway |
| D11 | Requirement prefix **GUI-**, target **v0.5.0**, branch **`p3a-gui-arena`**, commits `feat(gui):` etc. | House conventions continue (P2=OBS-, loadout=SUB-) |
| D12 | **Honest gamification.** Every gamified value derives from real data by a locked formula (§7): `state` from the 15s/120s thresholds; `level`/`xp%` from `done_by_agent` (missions) via a quadratic XP curve; rarity `tier` from `model` (opus=APEX / sonnet=ELITE / haiku=SCOUT); velocity/contribution/reaction from real counts. **No invented totals, no arbitrary bar fills.** The `level`/`xp%` in `arena-blend.html` are illustrative — the DTO recomputes them | Albert rejects fabricated numbers; we already killed one fake stat bar |
| D13 | **Two-view SPA** with `[ARENA] [ARMORY]` nav; selecting/locking a hero in the ARENA opens that hero's ARMORY. Roster keyed by **agent** (live `AgentRecord`); loadouts keyed by **class** (`loadout::load`) | Mirrors the game references and drover's own class-vs-agent split (many agents share one class build) |

## 4. Requirements

Functional — "shall":

- **GUI-F01 Workspace gate.** The app shall open a workspace chosen via directory picker, validate it with the
  same discovery logic as the CLI (`find_workspace`), persist a recents list, auto-open the last valid
  workspace on launch, and mark/prune recents whose `.drover` vanished.
- **GUI-F02 Snapshot pipeline.** The backend shall watch `herd.db` by polling `data_version` every 25ms with a
  1s failsafe reload, and on change emit a full **arena DTO** (roster + loadouts + objective + tempo) as a Tauri
  event; the frontend shall render the latest received DTO.
- **GUI-F03 CHRONICLE kill-feed.** On workspace open the backend shall backfill the most recent events (capped)
  and thereafter stream new rows via `events_after` using an in-memory cursor; the frontend shall render them
  newest-first as a combat log, mapping each `kind` to a verb + color (`task_done→MISSION COMPLETE` green,
  `task_claim→CLAIMED` cyan, `task_fail→FAILED` red, `loop_break→LOOP GUARD` amber, `lease_expired→LEASE
  EXPIRED` amber, `send→COMMS` dim, `nudge→NUDGE` amber, `agent_join→DEPLOYED` green, `task_review→REVIEW`
  magenta, `heartbeat→PULSE` dim) while carrying the real agent + detail + relative age, in a ~500-entry ring
  buffer.
- **GUI-F04 Loadout / gamification DTO.** The drover lib shall expose a pure-data `LoadoutDto` per class, built
  from the real `loadout::load(workspace, class)` model — `class`, `emblem` (via `Loadout::emblem`), `runtime`
  (`Option<Runtime>`), `model`, **`model_tier`** (rarity, §7), `doctrine`, `perks`, `gear` (MCP), `subagents`
  — plus the honest gamification fields `missions`, `level`, `xp_pct` (§7); and per-agent gamification
  (`state`, `level`, `xp_pct`, `missions`) on each `AgentCardDto`. It shall invent no field the models do not
  carry.
- **GUI-F05 Presence, palette & rarity parity.** The DTO shall carry, computed in the drover lib from the same
  logic the TUI uses: derived **state** `DEPLOYED` (fresh, `now − (last_seen OR joined_at) < 15s`) / `HOLDING` (stale, `< 120s`)
  / `DOWN` (dead, else); per-agent role hex colors (incl. the FNV worker shades) and per-status hex colors; and
  the model→rarity tier map (`opus`→APEX gold, `sonnet`→ELITE violet/cyan, `haiku`→SCOUT green, `None`/other→
  STANDARD).
- **GUI-F06 Persona images.** A `persona_image(class)` command shall resolve `.drover/personas.yml` relative
  paths against the workspace root and fall back to bundled defaults for the five builtin roles plus the staged
  `security` placeholder; bytes are returned base64 and rendered as a `data:` URL (feature splash + roster
  crop from the one art per persona).
- **GUI-F07 ARENA hero-select.** The ARENA view shall render: a **grouped roster rail** (COMMAND = orchestrator;
  OPERATIVES = worker, coder; RECON = researcher, reviewer — by a role→squad map, extensible) of selectable
  hero cards (persona crop, emblem, role-color rim, state pip, unread alert pip); a **cinematic hero splash** of
  the selected/hovered agent (full persona art, vignette, role-colored rim light) with a **STRIKE-style big-name
  lower-third** (persona name, class, level, DEPLOYED/HOLDING/DOWN status); and a compact **loadout preview**
  (runtime · model-tier · doctrine) with a CTA into the ARMORY.
- **GUI-F08 ARMORY character-sheet.** For the selected hero's class the ARMORY view shall render: a **level
  plate** (level number + missions→XP bar, §7); **EQUIPPED BUILD** slots — RUNTIME, MODEL (rarity gauge),
  DOCTRINE (ultimate); **PASSIVE RUNES** = perks chips; **MCP GEAR** = gear slots; **SUMMONS** = subagents
  tiles; a **combat-stats** block (missions, velocity, contribution, tenure, reaction, unread — all §7); the
  **engine roster** (`KNOWN_RUNTIMES`, equipped + installed highlighted); and a **re-arm CTA** that is present
  but ghosted/disabled (read-only, GUI-F10-deferred to P3c).
- **GUI-F09 Objective header + OPS TEMPO.** The ARENA shall render an objective header from the snapshot meta:
  mission text (`goal`), mode (`goal_mode`, e.g. CREATE), herd LIVE/idle chip, a **mission clock**
  (`goal_set_at`→now), a **match-progress bar** (`done / total` from `TaskCounts`), per-lane counts
  (queued/claimed/review/done/cancelled), and an **OPS TEMPO momentum meter** (the `throughput(2000,60)` 60-bucket
  series).
- **GUI-F10 OBJECTIVE-BOARD toggle.** The CHRONICLE panel shall offer a toggle to an OBJECTIVE-BOARD that shows
  tasks grouped as objectives by lane (queued / claimed / review / done, with **cancelled** as its own muted
  terminal group — never merged into done), each objective carrying its assignee.
- **GUI-F11 Session restore.** With no drover/herdr process running, the app shall render the full persisted
  state, a live/idle indicator derived from last-event age, and restore window geometry; DOWN heroes render
  desaturated/cold.
- **GUI-F12 Workspace switch.** Switching workspaces shall stop the old watcher, start a new one, and repaint
  with zero cross-workspace bleed (snapshot, feed, loadout, and persona caches all reset).

Non-functional — "must" (carried over verbatim from the superseded spec):

- **GUI-N01 Read-only.** The GUI must never write to `herd.db`: it opens with `SQLITE_OPEN_READONLY` (falling
  back to a normal connection that still never writes only if read-only open fails on WAL/shm grounds) and
  calls no write API.
- **GUI-N02 Cursor isolation.** The GUI must not read or advance `telemetry.last_shipped_id`.
- **GUI-N03 State separation.** GUI-local state (recents, last workspace, window geometry, selected hero) must
  live in Tauri app-data, never in `herd.db`.
- **GUI-N04 Herd unaffected.** GUI reads must not block or starve the herd: WAL reader, `busy_timeout` set, no
  long-lived read transactions.
- **GUI-N05 Herd-down operation.** Every P3a view must function with the herd fully down.
- **GUI-N06 Lib purity.** The drover-lib changes (Snapshot lift, `open_read_only`, presence/palette/rarity and
  level/xp helpers, `LoadoutDto`) must add zero new default-feature dependencies; the lean build
  (`--no-default-features --features cli,tui`) is unchanged.
- **GUI-N07 Bounded memory.** Backfill cap, tail batch cap, and the frontend ring buffer must bound memory
  regardless of `events` table size (it grows unbounded by design).
- **GUI-N08 Local-only.** The webview must make no network requests: strict CSP, all assets bundled or
  delivered over IPC.

## 5. Use cases (black-box)

1. **Morning-after restore.** Albert ran a mission yesterday, everything is closed. He launches the app: last
   workspace auto-opens, the ARENA shows the herd as heroes with DOWN (cold/desaturated) status, the objective
   header shows the final match progress, the CHRONICLE shows the tail of yesterday's events with ages. No
   process was spawned. (GUI-F01/F07/F09/F11, N05)
2. **Watch a live mission.** `drover up` is herding in a terminal. In the ARENA, hero cards pulse on DEPLOYED
   state, unread alert pips tick, the match-progress bar and OPS TEMPO climb within ~1s of a DB change, and the
   CHRONICLE streams new "MISSION COMPLETE / CLAIMED / FAILED" entries. (GUI-F02/F03/F07/F09)
3. **Inspect a build.** Albert selects `coder-1`, clicks into the ARMORY: it shows the coder class's equipped
   build (claude · opus/APEX · doctrine), passive runes, MCP gear, summons, the level plate with the coder's
   missions-derived level/XP, and the engine roster. The re-arm CTA is visibly ghosted. (GUI-F04/F08, D10)
4. **Honest levels.** A worker completes a task; on the next snapshot its `missions` increments, its level plate
   and XP bar recompute lib-side, and both the ARENA lower-third and ARMORY reflect the new number — no value
   was hand-authored. (GUI-F04/F05, D12)
5. **Objectives at a glance.** He toggles the CHRONICLE to the OBJECTIVE-BOARD to see which tasks sit in
   queued/claimed/review/done and who owns them, with the two cancelled tasks in their own muted group.
   (GUI-F10)
6. **Switch prototypes.** He switches workspaces via recents; the ARENA swaps cleanly, no cross-bleed.
   (GUI-F01/F12)
7. **Fresh directory.** He picks a folder with no `.drover`: a guided empty state explains how to start a herd;
   nothing is created. (GUI-F01, N01)

## 6. Architecture & data flow

```
        writes (herd, CLI, TUI)                       reads only (GUI-N01)
drover ─────────────────► .drover/herd.db ◄──────────────────────── gui/src-tauri
(agents, Herder::tick)       SQLite WAL                    Store::open_read_only
                                                                   │
                                                     watcher thread (per open workspace)
                                                     poll data_version @25ms, 1s failsafe
                                                                   │
                                       ┌───────────────────────────┼───────────────────────────┐
                                Snapshot::load (lifted read-model)  │            loadout::load(class) ×N classes
                                events_after(gui_cursor) tail        │            personas::load(workspace)
                                       │                             │                     │
                                       ▼    honest derivations (lib, D6/D12)               ▼
                                AgentCardDto{state,level,xp,accent}  LoadoutDto{runtime,model_tier,doctrine,
                                ObjectiveDto{progress,counts,tempo}  perks,gear,subagents,missions,level,xp}
                                       └───────────────────────────┬───────────────────────────┘
                                                       EventSink::emit(ArenaDto)
                                                    "snapshot" / "events" Tauri events
                                                                   │  JSON DTOs
                                                                   ▼
                                                    webview: React + Vite + TS + zustand
                                                    WorkspaceGate ─► [ARENA] │ [ARMORY]
                                                    ARENA:  RosterRail · HeroSplash · LowerThird
                                                            · ObjectiveHeader(OpsTempo) · Chronicle/ObjectiveBoard
                                                    ARMORY: LevelPlate · EquippedBuild · PassiveRunes
                                                            · McpGear · Summons · CombatStats · EngineRoster · ReArmCTA(ghost)
```

- **Watcher lifecycle:** `open_workspace` validates, stops any prior watcher (atomic flag), opens the read-only
  Store, loads the loadouts + personas once, sends the initial payload (arena DTO + backfill), then loops.
  Loadout files change rarely (re-read on `data_version` move is cheap); the live gamification (missions →
  level/xp, state) rides every snapshot so levels move within ~1s. All emits go through an `EventSink` trait —
  production impl wraps `app.emit`, tests use a channel.
- **Drover-lib lifts (small, surgical):** (1) promote the `Snapshot` read-model out of `tui/data.rs` into a
  pure-data lib module (no ratatui types) and `derive(Serialize)`; (2) add `Store::open_read_only`; (3) expose
  presence thresholds, palette→hex mapping, the **rarity tier** map, and the **level/xp** derivation so the DTO
  is computed once, lib-side; (4) add `LoadoutDto::from(&Loadout, missions)`. The TUI keeps consuming the same
  modules.

## 7. Data mapping & honest derivations

Panel → source map:

| Source (lib) | DTO | View / panel |
|---|---|---|
| `AgentRecord` + `Persona` + derived state/level/xp/color | `AgentCardDto` | ARENA RosterRail / HeroSplash / LowerThird |
| `loadout::load(class)` + class missions + rarity/level | `LoadoutDto` | ARMORY EquippedBuild / Runes / Gear / Summons / LevelPlate |
| `EventRecord` + verb/color map (GUI-F03) | `FeedItemDto` | ARENA Chronicle (kill-feed) |
| `TaskRecord` + `TaskCounts` (lane buckets, cancelled separate) | `TaskDto` | ARENA ObjectiveBoard (GUI-F10) |
| `goal` / `goal_mode` / `goal_set_at` + `TaskCounts` + `throughput(2000,60)` | `ObjectiveDto` | ARENA ObjectiveHeader + OpsTempo |
| `done_by_agent`, `avg_delivery_ms`, agents total/stale | `StatsDto` / `CombatStatsDto` | ARMORY CombatStats |
| `KNOWN_RUNTIMES` + `installed_runtimes()` | `EngineRosterDto` | ARMORY EngineRoster |
| `personas.yml` → resolved bytes (or bundled default) | base64 via `persona_image` | HeroSplash / roster art |

**Honest derivations (locked, D12 — every value below is computed in the drover lib from real rows):**

- **`missions(a)`** = `done_by_agent[a.id]` (0 if absent) — the *same* `completed_by_agent` count the stats
  strip uses; not a new number. For the **orchestrator**, this is its recorded completions/integrations (sole
  merge authority). **Class missions** (ARMORY) = Σ `missions(a)` over agents whose `role` == class.
- **`state`** from `now − (last_seen OR joined_at)`: `< 15s` → **DEPLOYED** / `< 120s` → **HOLDING** / else
  **DOWN** — identical to the TUI (`presence()`, `let seen = last_seen.unwrap_or(joined_at)` at `tui/mod.rs`),
  including the `last_seen == None → joined_at` fallback: a never-heartbeat agent falls back to `joined_at`,
  not straight to DOWN.
- **`level` / `xp_pct`** from missions via a standard **quadratic XP curve** (fast early ranks, slowing later —
  the most common RPG curve; fully stated so it can be unit-pinned):
  - `total_xp = 100 * missions` (100 XP per completed mission — a real, integer count).
  - cumulative XP to *reach* level `L` is `100 * (L − 1)²`, so `level = 1 + floor( sqrt(missions) )`.
  - `xp_pct = round( 100 * (total_xp − xp_at(level)) / (xp_at(level+1) − xp_at(level)) )`, where
    `xp_at(L) = 100 * (L − 1)²`. Bounded 0–100; a level-1 agent with 0 missions is `L1, 0%`.
  - *(Worked: 6 missions → L3 @ 40%; 4 → L3 @ 0%; 3 → L2 @ 66%; 1 → L2 @ 0%.)*
- **`model_tier`** (rarity) from `Loadout.model`: `opus` → **APEX** (gold/amber, legendary), `sonnet` →
  **ELITE** (violet/cyan, epic), `haiku` → **SCOUT** (green, rare); `None` or any other string → **STANDARD**
  (neutral, "inherits CLI default"). Cross-checked against `MODEL_PRESETS = [opus, sonnet, haiku]`.
- **Combat stats** (ARMORY, all sourced): `missions` (above); `velocity` = `missions / tenure_days` where
  `tenure_days = max(ε, (now − joined_at)/86_400_000)` — this is the brief's *done-by-agent ÷ tenure*;
  `contribution` = `missions / max(1, Σ all missions)` as a %; `tenure` = `now − joined_at` (humanized);
  `reaction` = herd `avg_delivery_ms` (the snapshot exposes only the herd-wide average — labelled as such, not
  faked per-agent); `unread` = `snapshot.unread[a.id]`.
- **Match progress / OPS TEMPO** are not derived, they are *reads*: progress = `counts.done / counts.total`;
  tempo = the `throughput(2000, 60)` bucket series rendered as a momentum meter; mission clock = `now −
  goal_set_at`.

**No field is invented.** Where the model cannot supply a value (e.g. per-agent reaction time), the view shows
the herd-wide real value with an honest label or omits it — never a placeholder.

## 8. Config & security

- **No new drover config.** The GUI reads the workspace as-is (herd.db, loadouts/*.yml, personas.yml).
- GUI-local state is a small JSON in Tauri app-data (`recents`, `last_workspace`, `selected_hero`) plus
  `tauri-plugin-window-state` for geometry. (GUI-N03)
- Strict CSP; no remote origins; persona bytes travel over IPC so the webview needs no filesystem scope. No env
  vars, no secrets, no network. (GUI-N08) The mockup already survives
  `default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'` — the React port must too.
- The GUI does not register as an agent and holds no session token; it is a pure observer in P3a. The ARMORY
  "re-arm" CTA renders but is inert (GUI-F08, D10).

## 9. Durability & failure modes

| Failure | Behavior |
|---|---|
| Picked dir has no `.drover` | Guided empty state; nothing created; recents entry marked stale/pruned |
| Read-only open refused (WAL/shm edge) | Fall back to normal connection that never writes; log a warning (GUI-N01 held by discipline + tests) |
| Snapshot reload error mid-session | Keep last DTO, show a "stale" banner, retry with backoff |
| Herd down / idle | Persisted state renders; DOWN heroes cold/desaturated; live/idle chip from last-event age — this *is* restore (GUI-N05) |
| `events` table huge (unbounded growth) | Capped backfill, capped tail batches, ring buffer (GUI-N07) |
| No loadout file for a class | `loadout::load` returns a bare default (class + emblem, everything inherited); DTO renders STANDARD tier, empty runes/gear/summons — honest, not blank-crashed |
| `model` is `None` or unknown string | `model_tier` = STANDARD; no rarity glow claimed |
| Missing persona / personas.yml | Bundled `include_bytes!` default art; `security` placeholder for the staged role |
| Stale `pane_id`s after herdr/tmux restart | Harmless: display-only in P3a; state derives from `last_seen`, not pane liveness |
| Schema/loadout drift (GUI vs older/newer DB) | Out of scope: GUI ships lockstep in-repo at the same version; risk-noted in §13 |
| GUI crash | Nothing domain-level lost (GUI-N03); relaunch = use case 1 |

## 10. Command surface (Tauri)

| Command | Does |
|---|---|
| `open_workspace(path)` | Validate via `find_workspace` → swap watcher → return `{ arena_dto, backfill_events }` |
| `list_recents()` / implicit auto-open | Persisted recents; last valid workspace opens on launch |
| `persona_image(class)` | Resolved or bundled image bytes (base64) |
| events (emitted) | `snapshot` (full arena DTO: roster + loadouts + objective + tempo), `events` (chronicle tail batch), `watcher_error` (stale banner) |

No write-shaped command exists in P3a (GUI-N01, D10); P3c introduces the action pathway (the ARMORY re-arm,
nudge, send — in-proc vs shell-out decision deferred there on purpose).

## 11. Testing strategy & traceability

Frontend TDD convention (settled here for all of P3): every task is Red→Green→Commit; Rust tasks use
`cargo test`, frontend tasks use **Vitest + React Testing Library**. A **golden arena-DTO fixture is generated
by a Rust test** into `gui/ui/src/fixtures/` so both sides pin one contract (roster + loadouts + objective).
The final gate joins: `cargo test` (drover crate + gui crate) + `clippy --all-targets -D warnings` +
`fmt --check` + drover lean-build check + `npm test` + `vite build`. `tauri-driver` e2e is deferred to P3c.

| Test | Kind | Covers |
|---|---|---|
| T-01 `open_read_only` opens WAL db; write attempts fail; fallback path never writes | unit | GUI-N01 |
| T-02 Snapshot lift is pure data + serializes; golden arena-DTO JSON | unit | GUI-F02, GUI-N06 |
| T-03 State thresholds (15s/120s boundaries) + hex palette map | unit | GUI-F05 |
| T-04 **Level/XP curve**: `missions→(level,xp_pct)` at 0,1,3,4,6,… pins the quadratic derivation | unit | GUI-F04, D12 |
| T-05 **Rarity tier** map: opus→APEX, sonnet→ELITE, haiku→SCOUT, None/other→STANDARD | unit | GUI-F05, D12 |
| T-06 `LoadoutDto::from` a real `loadout::load` (runtime/model/doctrine/perks/gear/subagents + class missions) — no invented field | unit | GUI-F04 |
| T-07 Watcher against a temp workspace: initial payload, emit-on-change, 1s failsafe | integration | GUI-F02 |
| T-08 CHRONICLE backfill cap + `events_after` cursor monotonicity + verb/color map; telemetry checkpoint untouched | integration | GUI-F03, GUI-N02, GUI-N07 |
| T-09 Objective DTO: match progress `done/total`, per-lane counts (cancelled separate), OPS-TEMPO series | unit | GUI-F09, GUI-F10 |
| T-10 Workspace switch: old watcher stops, no cross-bleed (roster/feed/loadout/persona reset) | integration | GUI-F12 |
| T-11 `persona_image` resolution order: personas.yml path → bundled default → security placeholder | unit | GUI-F06 |
| T-12 Recents persistence + stale pruning; app-data only (no herd.db writes) | unit | GUI-F01, GUI-N03 |
| T-13 ARENA renders the golden fixture (grouped roster, hero splash + lower-third, objective header, tempo, chronicle) | Vitest | GUI-F07, GUI-F09 |
| T-14 ARMORY renders the golden fixture (level plate, equipped build, runes, gear, summons, combat stats, engine roster, ghosted re-arm) | Vitest | GUI-F08 |
| T-15 WorkspaceGate empty/invalid states; stale banner on `watcher_error`; OBJECTIVE-BOARD toggle | Vitest | GUI-F01, GUI-F10, GUI-F11 |
| T-16 Chronicle ring-buffer cap + live/idle chip from last-event age | Vitest | GUI-F03, GUI-F11 |
| T-17 Lean build unchanged; gui crate compiles; joined green gate script | build | GUI-N06 |
| T-18 Herd-down launch renders full persisted state, DOWN heroes cold (temp db, no processes) | integration | GUI-F11, GUI-N05 |
| T-19 `busy_timeout` set; reads short-lived (no open tx across poll ticks) | unit | GUI-N04 |
| T-20 CSP config asserts no remote origins; no network access in webview config | unit | GUI-N08 |

## 12. Module layout

```
drover/
  src/snapshot.rs          # lifted read-model + state/palette-hex + rarity tier + level/xp (TUI re-consumes it)
  src/loadout.rs           # + LoadoutDto::from(&Loadout, missions) (pure data, Serialize)
  src/store.rs             # + open_read_only
  gui/
    design/arena-blend.html  # APPROVED visual source of truth (the React port mirrors this)
    src-tauri/               # crate "drover-gui" — path-dep on drover lib
      src/main.rs            #   tauri builder + commands
      src/watcher.rs         #   poll loop, EventSink trait (prod=app.emit, test=channel)
      src/dto.rs             #   ArenaDto/AgentCardDto/LoadoutDto/ObjectiveDto/FeedItemDto/…
      src/personas.rs        #   resolution + include_bytes! bundled defaults
      src/appstate.rs        #   recents / last-workspace / selected-hero persistence
    ui/                      # Vite + React 18 + TS strict + zustand
      src/store.ts, theme.css
      src/views/{Arena,Armory}.tsx
      src/components/{WorkspaceGate,TopNav,RosterRail,HeroCard,HeroSplash,LowerThird,
                      ObjectiveHeader,OpsTempo,Chronicle,ObjectiveBoard,
                      LevelPlate,EquippedBuild,PassiveRunes,McpGear,Summons,
                      CombatStats,EngineRoster,ReArmCTA}.tsx
      src/fixtures/arena.json   # generated by a Rust test (T-02)
```

## 13. Open risks

1. **WAL read-only nuance** — a read-only connection can't create the `-shm` file on some states; mitigated by
   the never-writes fallback (T-01 pins it).
2. **Snapshot lift entanglement** — `tui/data.rs` helpers may lean on ratatui types; the lift must keep the
   module pure-data (palette/rarity mapping returns hex strings + enum, not `Color`).
3. **Gamification honesty drift** — the temptation to inflate levels to match the mock's illustrative numbers;
   guarded by D12 + the curve unit tests (T-04/T-05) being the single source, and by labelling herd-wide stats
   (reaction) honestly rather than faking per-agent values.
4. **Class-vs-agent split confusion** — the ARMORY is per-class, the roster per-agent; the DTO must key them
   distinctly (D13) so multiple workers sharing one class-build don't multiply the loadout.
5. **AAA feel in React under CSP** — the mockup's rim-light/parallax/particle motion must survive the strict CSP
   and the `prefers-reduced-motion` path when ported; keep all CSS/JS inline-equivalent (Vite-bundled), no CDNs.
6. **Node toolchain enters the repo** — `package-lock.json` committed, Node ≥20 documented; CI story deferred.
7. **Tauri v2 macOS dev loop** — first-run `cargo tauri dev` setup friction; document it.
8. **Schema/loadout lockstep only** — opening a herd.db or loadout dir written by a different drover version is
   undefined; acceptable while the GUI ships in-repo at the same version.
