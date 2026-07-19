> **Status:** Approved-for-planning · **Date:** 2026-07-19 · **Author:** drover team (brainstormed with Albert)
> **Predecessor:** `docs/superpowers/specs/2026-07-18-p3a-gui-arena-design.md` (P3a arena, shipped v0.5.0 @ `dc5f7c3`)
> **Successor:** P3c (pane grids + role/loadout wiring + herd actions)
> **Visual source of truth:** `gui/design/hud-flow.html` (Albert-approved animated mockup — the command-view card grid)

# P3b — Live Herd Flow-Graph HUD — Design

## 1. Context

P3a shipped the **arena** (hero-select) and **armory** (loadout character-sheet) as a two-view read-only
Tauri app over one drover workspace. The live pipeline already exists: `watcher.rs` polls `PRAGMA
data_version` @25ms (1s failsafe), reloads the `Snapshot` read-model, and pushes a fully-derived
`ArenaDto` on the `snapshot` IPC channel plus a tail of `FeedItemDto` on `events`. The webview is a dumb
renderer (spec P3a-D6); every gamified value is pinned to real data by Rust tests (P3a-D12).

P3b adds the **HUD** — the third view and the centerpiece Albert originally asked for ("you get the visual
of the flow"). It is a **command console** for a running herd: a grid of portrait persona cards (one per
agent, herdr-pane style) with animated **flow tracks** routed between them (messages + task assignment),
and a context-sensitive right rail that shows **herd overview** (system alerts + pulse + live chronicle)
by default and a deep **agent inspector** when a card is selected.

The brainstorm rejected two earlier shapes: a bare node-graph of small circles in open canvas ("doesn't say
much — doesn't warrant a full page") and a toggle/overlay. The approved shape is a full-page card-grid
command-view; its look is fixed by `gui/design/hud-flow.html`.

Grounding: `docs/research/p3-gui-context-map-2026-07-18.md` (the DB-is-the-bus map) and
`docs/research/fireworks-tech-graph-2026-07-17.md` (the flow-graph recipe). Both predate the card-grid
redirect; where they assume a free-form React-Flow node graph, this spec supersedes them (§3 D7).

## 2. Goals & non-goals

**Goals (priority order):**
1. A full-page HUD view (tab 3) showing every herd agent as a portrait card, grouped by squad, filling the canvas.
2. Live flow tracks between cards — message edges (who is talking to whom) and task-assignment edges — with
   animated particles keyed to the real event stream.
3. A herd-health overview (system alerts + pulse + chronicle) that tells an operator what needs attention at a glance.
4. A per-agent inspector (current task, loadout, comms, activity, stats) — the herd's live debugger.
5. Absolute data honesty: every node, edge, alert, and inspector field derives from real `Snapshot` data.

**Non-goals (YAGNI):**
- No write actions (nudge/spawn/task verbs) — reads only; actions are P3c.
- No terminal embedding — herdr owns the panes (P3a-N01 stands).
- No git-flow edges — no backing data yet (defer; add branch/merge instrumentation later).
- No PixiJS/WebGL particle layer — drover herds are human-paced and small; SVG particles suffice (D6).
- No React Flow / AntV G6 / pan-zoom / node dragging / auto-layout — the layout is a fixed squad grid (D7).
- No multi-workspace mission control — one workspace, as P3a.
- No audio announcer / persona voice — that is P3d.

## 3. Locked decisions (Albert-approved — do not relitigate)

| #   | Decision | Rationale |
|-----|----------|-----------|
| D1  | HUD is a **full page, third view** (tab 3, key `3`), alongside Arena + Armory. | Only a full canvas gives the flow room; drops into the shipped view-router; keeps the arena hero-select intact. Rejected: integrated (cramped, displaces arena) and toggle/overlay (no depth). |
| D2  | Main stage = **portrait persona-card grid**, grouped in squad bands **COMMAND / OPERATIVES / RECON**, filling the canvas — not circle nodes. | Albert: cards "as they are in the herdr screen." Denser + on-brand (real persona art, tier, task per card) vs. circles floating in empty space. |
| D3  | **Flow tracks routed between the cards** — message edges + task-assignment edges — with animated particles. | The "visual of the flow" is the thesis; tracks are the connective tissue of the grid. |
| D4  | Right rail is **context-sensitive**: default = HERD OVERVIEW (system alerts → herd pulse → live chronicle); on card-select = AGENT INSPECTOR. | The overview answers "what needs me?"; the inspector is the depth that earns a full page. Albert: "side menu is good for me." |
| D5  | **Node/edge taxonomy:** nodes = agent cards (the existing roster); edges = **messages** (`MessageRecord.from_agent → to_agent`, aggregated w/ count + last kind) **+ task-assignment** (`TaskRecord.created_by → assigned_to`). Git-flow edges deferred (no data). | Both have real backing in `Snapshot`; honours P3a-D12. |
| D6  | **Particles = SVG `animateMotion`** along the track paths (mockup-proven), colored by source/event kind. **PixiJS deferred.** | Herds are ≤ ~8–12 agents, human-paced comms — WebGL is unwarranted weight day-one. Revisit only if message rate ever saturates SVG. |
| D7  | **Rendering = custom CSS-grid + a runtime-measured SVG track/particle overlay** (the mockup's approach). **No React Flow / G6.** | The layout is a *fixed* squad grid, not a free-form graph — a graph-layout engine adds weight and fights the fixed grid. Reconsider only if zoomable free-form topology is ever needed. Supersedes the research's React-Flow assumption (which predated the card-grid redirect). |
| D8  | Backend grows `ArenaDto` in place: add `graph` (edges), `alerts`, and enrich each `AgentCardDto` with `task` + `comms`. All derived in Rust; webview stays logic-free. | Reuse the one `snapshot` IPC channel + the existing watcher; no new commands, no new pipeline (D11). |
| D9  | **Reuse the existing live pipeline** — no new watcher, no new IPC channel. The enlarged `ArenaDto` rides the same `snapshot` push; the unchanged `events` stream drives particle bursts. | The context map's core finding: the DB is the bus; the watcher already tails it. |
| D10 | **Prod persona art is full-resolution**, served by the existing `persona_image` IPC (`personas.rs::persona_data_url`: manifest → bundled `include_bytes!`). The mockup's small crops exist only to keep the standalone HTML self-contained. | The HUD cards reuse the same `personaImage()` the arena/armory already use — resolution is a non-issue in prod. |
| D11 | **Data honesty is absolute** (inherit P3a-D12): every card field, edge weight, alert, and inspector value derives from real data; no fabricated topology or numbers. Pinned by Rust tests against a golden fixture. | The project's no-fabrication doctrine. |
| D12 | Visual values are fixed by `gui/design/hud-flow.html`: card height ≈184px (COMMAND 196px), inter-card gutter 76px, inter-band gap 42px, message tracks colored by source, assignment tracks faint dashed, DOWN cards desaturated, alert badge on flagged cards, tier badges APEX/ELITE/SCOUT. | Albert iterated these live (esp. wide gutters); the mockup is the reference. |
| D13 | Version bump **v0.5.0 → v0.6.0**. | P3b is the next minor slice. |

## 4. Requirements

Functional (`shall`), each traced to a test in §11:

- **HUD-F01** — The app shall expose a third view "HUD" reachable by nav tab and key `3`; keys `1`/`2`/`3` switch Arena/Armory/HUD.
- **HUD-F02** — The HUD shall render one portrait card per roster agent, grouped into squad bands COMMAND (orchestrator), OPERATIVES (worker, coder), RECON (reviewer, researcher, future security), from `AgentCardDto.group`.
- **HUD-F03** — Each card shall show: persona art (full-res via `persona_image`), name, emblem, squad, tier badge, state pill (DEPLOYED/HOLDING/DOWN), current-task line, and level + xp bar — all from the DTO. DOWN agents render desaturated.
- **HUD-F04** — The DTO shall carry a `graph.edges` list where each edge is a message edge (`from_agent→to_agent`, with `count` and `last_kind`) or a task-assignment edge (`created_by→assigned_to`), derived from `Snapshot.messages` / `Snapshot.tasks`.
- **HUD-F05** — The HUD shall render each edge as a track routed between the two cards, and shall animate particles along message tracks colored by the source agent; assignment tracks render faint + dashed without ambient particles.
- **HUD-F06** — On each incoming `events` batch, the HUD shall spawn a bright particle burst along the matching edge (by agent + kind) and flash the target card.
- **HUD-F07** — The right rail shall default to HERD OVERVIEW: a `SystemAlerts` list (from `ArenaDto.alerts`), a HerdPulse block (throughput/avg-delivery/tasks/agents-live), and the live Chronicle.
- **HUD-F08** — `ArenaDto.alerts` shall be derived in Rust from real state: agent DOWN (danger), review bottleneck, lease expiring, loop-guard tripped, agent idle/nudged (warn) — ordered danger-first. Clicking an alert selects its agent.
- **HUD-F09** — Selecting a card (click, or via an alert) shall switch the rail to AGENT INSPECTOR showing: current task (title/id/status/lease), loadout (tier, runtime·model, gear, summons, doctrine, branch), recent comms (in/out, from enriched `AgentCardDto.comms`), stats (level·xp, missions, pass rate), and recent activity (client-filtered from the live feed by agent).
- **HUD-F10** — Selecting a card shall emphasize its incident tracks and dim non-adjacent cards; `Esc` (or the alerts chip / close) returns to overview.

Non-functional (`must`), each traced in §11:

- **HUD-N01** — Read-only absolute: P3b adds no write-shaped command or IPC; the DB is opened read-only (P3a-N01 stands).
- **HUD-N02** — All derivation happens in Rust (`build_arena_dto`); the webview computes no domain state (P3a-D6). Client-side is limited to layout, presentation, particle animation, and filtering the already-pushed feed.
- **HUD-N03** — Self-contained + CSP-safe: no external hosts/fonts/CDNs; particles are SVG/rAF; persona bytes arrive over IPC as data URLs.
- **HUD-N04** — No new IPC channel and no second watcher: the enlarged `ArenaDto` rides the existing `snapshot` push; `events` is unchanged.
- **HUD-N05** — Honesty pins: Rust tests assert every edge, alert, and enriched card field derives from the fixture `Snapshot` (no literals); the golden fixture `ui/src/fixtures/arena.json` regenerates deterministically.
- **HUD-N06** — Motion budget: particle animation must hold ~60fps for a full herd and must freeze/degrade under `prefers-reduced-motion`.
- **HUD-N07** — The HUD must degrade gracefully: 0 agents → empty-state; a DOWN/idle herd still paints (failsafe tick); a missing persona image → bundled fallback (existing `persona_image` behavior).

## 5. Use cases (black-box)

1. **Watch the flow.** Operator opens tab 3; sees the squad grid, message particles streaming
   orchestrator→operative→reviewer→orchestrator, and the ops-tempo/pulse — confirms the herd is moving.
2. **Triage.** An alert appears (reviewer bottleneck / agent idle / loop guard). Operator clicks it → the
   card is selected and the inspector shows that agent's task, comms, and recent activity.
3. **Inspect an agent.** Operator clicks a card → inspector shows the live loadout + current task + lease
   countdown + last comms; the card's tracks light up so its collaborators are obvious.
4. **Spot a stall.** A card goes DOWN (desaturated) or a lease bar drains to red; the alert list surfaces it
   danger-first; recent activity shows the last events before silence.

## 6. Architecture & data flow

```
 .drover/herd.db  (WAL, single reader #2)
        │  PRAGMA data_version @25ms / 1s failsafe        [UNCHANGED — watcher.rs]
        ▼
 Snapshot::load  ──►  build_arena_dto(snap, ws)  ──►  ArenaDto  { objective, roster*, loadouts,
        │                     │  (EXTENDED)                board, engines,
        │                     │                            graph{edges[]},   ← NEW (F04)
        │                     │                            alerts[] }        ← NEW (F08)
        │                     └─ roster cards enriched with task + comms      ← NEW (F03/F09)
        │
        ├─ emit "snapshot"  (ArenaDto)   ──►  webview store  ──►  Hud.tsx
        └─ emit "events"    (FeedItemDto[]) ─►  store.feed   ──►  particle bursts (F06) + Chronicle
                                                              ─►  inspector "recent activity" (F09)

 Hud.tsx
   ├─ CardGrid       squad bands → AgentGridCard[] (F02/F03)
   ├─ FlowTracks     runtime-measures card rects → SVG track paths (F05) + animateMotion particles (F05/F06)
   └─ HudPanel       overview {SystemAlerts, HerdPulse, Chronicle}  |  AgentInspector  (F07/F09/F10)
```

The webview obtains full-res persona art exactly as the arena does: `personaImage(class)` → `persona_image`
IPC → `persona_data_url` (D10). No filesystem scope in the webview.

## 7. Data mapping (honest sources)

| DTO field (new) | Rust source | Notes |
|---|---|---|
| `graph.edges[msg]` | aggregate `Snapshot.messages` by `(from_agent,to_agent)` → `{from,to,kind:"msg",count,last_kind,color:agent_hex(from)}` | one edge per ordered pair; count = #messages |
| `graph.edges[assign]` | distinct `(t.created_by, t.assigned_to)` over active `Snapshot.tasks` (assigned_to = Some) → `{from,to,kind:"assign"}` | dedup; skip self / null |
| `alerts[]` | `presence()==dead`→danger DOWN; review-lane tasks grouped by assignee ≥2 → bottleneck; `task.lease_expires_at` near `now` → lease; last `loop_break` event per agent → loop; presence==stale ∧ recent `nudge` → idle | ordered danger-first, then warn |
| `AgentCardDto.task` | the agent's `assigned_to` task in claimed/review status → `{title,id,status,lease_pct}` | `lease_pct` from `lease_expires_at` vs `TASK_LEASE_MS` |
| `AgentCardDto.comms` | recent `Snapshot.messages` where agent is from/to → `[{dir,peer,text,ago}]` capped ~4 | honest in/out lines |
| edge/card colors | existing `snapshot::agent_hex` / `status_hex` | palette parity with arena/TUI |

Nodes reuse the existing `AgentCardDto` (id, class, emblem, color, group, state, level, xp_pct, branch, …).

## 8. Config & security

No new config. Read-only (`Store::open_read_only`, `PRAGMA query_only=ON`). No new IPC surface (HUD-N04).
Persona bytes over IPC (no webview fs scope). CSP unchanged from P3a (self-contained, no external hosts).

## 9. Durability & failure modes

- **Idle/DOWN herd:** the 1s failsafe tick keeps ago-strings/alerts fresh; cards paint from the last snapshot.
- **0 agents / empty graph:** CardGrid shows an empty-state; FlowTracks draws nothing; no crash.
- **Missing message/task backing:** an edge simply isn't emitted (no fabrication) — never a placeholder edge.
- **Watcher read error mid-write:** existing recover-and-retry loop; HUD shows stale conn state (P3a `conn`).
- **Resize:** FlowTracks re-measures card rects and rebuilds paths (debounced); particles re-attach.
- **Reduced motion:** particles freeze; a static snapshot of the flow renders (HUD-N06).

## 10. Command / IPC surface

**Unchanged.** Commands stay `list_recents`, `open_workspace`, `persona_image`, `set_selected_hero`. The
enlarged `ArenaDto` (graph + alerts + enriched cards) rides the existing `snapshot` emit; `events` is
unchanged. No new Tauri command (HUD-N04). `set_selected_hero` already persists the GUI-local selection.

## 11. Testing strategy & traceability

Frontend TDD runner = Vitest (as P3a); backend = `cargo test`. The final gate joins both + clippy + fmt +
`vite build` + a live in-browser smoke.

| Test | Kind | Covers |
|---|---|---|
| T-01 `dto::graph_edges_derive_from_messages_and_tasks` | unit (rust) | HUD-F04, HUD-N05 |
| T-02 `dto::alerts_derive_danger_first_from_state` | unit (rust) | HUD-F08, HUD-N05 |
| T-03 `dto::card_task_and_comms_enrich_from_snapshot` | unit (rust) | HUD-F03, HUD-F09, HUD-N05 |
| T-04 `dto::golden_fixture_is_current` (extended) | unit (rust) | HUD-N05 (fixture bridge) |
| T-05 `hud: grid renders squad bands + cards from fixture` | vitest | HUD-F02, HUD-F03 |
| T-06 `hud: tracks build between cards from graph.edges` | vitest | HUD-F05 |
| T-07 `hud: events batch spawns a burst + flashes target` | vitest | HUD-F06 |
| T-08 `hud: overview shows alerts + pulse + chronicle` | vitest | HUD-F07 |
| T-09 `hud: alert click selects agent → inspector` | vitest | HUD-F08, HUD-F09 |
| T-10 `hud: select card → inspector fields + track emphasis + esc` | vitest | HUD-F09, HUD-F10 |
| T-11 `app: key 3 routes to HUD; 1/2/3 switch` | vitest | HUD-F01 |
| T-12 `hud: reduced-motion freezes particles; 0-agent empty state` | vitest | HUD-N06, HUD-N07 |
| T-13 build+lean-link gate (`cargo test`, clippy `-D warnings`, fmt, `vite build`) | build | HUD-N01..N04 |
| T-14 live in-browser smoke (real app, real art, honest edges/alerts) | sim | all (integration) |

## 12. Module layout

**Backend (`gui/src-tauri/src/`):**
- `dto.rs` — add `GraphDto`, `EdgeDto`, `AlertDto`, `AgentTaskDto`, `CommDto`; enrich `AgentCardDto` (`task`, `comms`); extend `build_arena_dto` to derive edges/alerts/enrichment; extend the golden-fixture test + regen.
- No change to `watcher.rs`, `main.rs`, `personas.rs`, `appstate.rs` (the DTO just grows on the same channel).

**Frontend (`gui/ui/src/`):**
- `types.ts` — add `Graph`, `Edge`, `Alert`, `AgentTask`, `Comm`; enrich `AgentCard`; extend `Arena`.
- `store.ts` — extend `View` to `'arena'|'armory'|'hud'`.
- `App.tsx` — key `3` + a third `<section>` mounting `views/Hud.tsx`; TopNav gains the HUD tab.
- `views/Hud.tsx` — HUD orchestrator: `CardGrid` + `FlowTracks` + `HudPanel`.
- `components/` (new): `CardGrid.tsx`, `AgentGridCard.tsx`, `FlowTracks.tsx`, `HudPanel.tsx`, `AgentInspector.tsx`, `SystemAlerts.tsx`, `HerdPulse.tsx`. Reuse `OpsTempo`, `Chronicle`.
- `theme.css` (or `hud.css`) — HUD tokens/classes per the mockup's values (D12).
- Vitest suites per §11.

**Gate:** extend the P3a gate script (cargo test + clippy + fmt + vitest + vite build), live smoke, bump
`Cargo.toml`/`package.json` to **v0.6.0**, update README/CHANGELOG.

Visual reference committed at `gui/design/hud-flow.html` (+ `hud-flow.template.html`).

## 13. Open risks

- **R1 — Edge routing in a fixed grid.** Downward tracks cross the inter-band gap cleanly; the reviewer→
  orchestrator "return" and researcher→operative "up" edges route around a side channel (mockup does this
  with a measured elbow). Risk: many cross-row edges could tangle. Mitigation: route by relative band
  position; cap ambient particles; the herd sizes are small.
- **R2 — DTO growth vs. cadence.** Enriching every card with `comms` grows the 25ms snapshot payload.
  Mitigation: cap comms (~4/agent) and edge count; measure; if needed, move inspector detail to a lazy
  `agent_detail(id)` command (deferred — not day-one).
- **R3 — Fixture churn.** Extending `ArenaDto` changes the golden fixture; the deterministic
  `regenerate_golden_fixture` test keeps cargo↔Vitest in sync (as P3a).
- **R4 — velocity/tenure honesty (carried from P3a backlog).** `velocity_per_day` still inflates for
  sub-1-day tenure; not surfaced on the card face — guard if ever displayed in the inspector.
