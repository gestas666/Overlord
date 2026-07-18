# P3 Tauri GUI — Context Map (grounded)

> Built 2026-07-18 by a 6-reader parallel exploration workflow during the P3 brainstorm.
> Every fact below was cross-checked against source with `file:line` refs. **Purpose:** so a
> fresh session can brainstorm→spec→plan P3 without re-running the exploration. Companion to
> `docs/research/fireworks-tech-graph-2026-07-17.md` (the flow-graph recipe).

## TL;DR — the findings that reshape the design

1. **The DB is the bus.** drover has *no* server (no HTTP/socket/websocket/IPC anywhere). The
   entire live surface is SQLite/WAL + polling `PRAGMA data_version` every 25ms — that's
   `watch.rs` (`POLL_INTERVAL=25ms`, "what makes drover feel instant"). A Tauri Rust backend
   opens the **same** `.drover/herd.db` as a second reader, polls `data_version()`, and emits
   Tauri events to the webview. No new IPC/socket/server needed.
2. **Zero DTO layer.** `AgentRecord`, `TaskRecord`, `MessageRecord`, `EventRecord`, `TaskCounts`,
   `Loadout`, `Persona` **all already `derive(Serialize, Deserialize)`** → a Tauri command hands
   them to the webview as JSON directly.
3. **The `events` table is the flow-graph spine.** Append-only; `events_after(cursor, limit)` is
   the incremental tail. The P2 telemetry exporter already does this exact checkpointed-tail loop
   — the GUI copies it but keeps its **OWN** cursor (do NOT reuse `telemetry.last_shipped_id` or
   you fight the OTLP exporter).
4. **Nodes = agents; edges = messages + task-assignment.** "git flow" edges named in the vision
   have **no backing data** — defer them (or add branch/merge instrumentation later).
5. **Personas were built for P3.** `Persona{name, image, alt_image, voice}` fields exist but are
   *declared-not-yet-consumed* — the code comment literally says "by the GUI + announcer in P3."
6. **The TUI is a 1:1 conceptual blueprint.** Reuse the `Snapshot` read-model + `data_version`
   refresh + Armory loadout editor + role→color palette + heartbeat thresholds + 4-lane kanban.
   **Reinvent the rendering** — do NOT port the cc=129 `event_loop` (tui/mod.rs:106).
7. **herdr owns the terminals, not the GUI.** Follow `observer_host(boot=false)` (herd.rs:610):
   read-mostly supervisor, degrade to DB-only view when herdr is down.

---

## Reader 1 — Flow-graph research (the HUD centerpiece)

- **Recipe (from `fireworks-tech-graph-2026-07-17.md`):** React Flow (`@xyflow/react`, MIT) owns
  node/edge state + custom agent-node components (persona image, status, spinner); a **PixiJS**
  WebGL 2D particle layer overlays edges for dense message traffic + glow trails.
- **Message particles:** simple case = custom React Flow edge with SVG `animateMotion` / rAF dots
  along the edge path; dense case = escalate to the PixiJS overlay.
- **Auto-layout:** dagre/elkjs for orchestrator→worker hierarchy, or d3-force for organic motion.
- **Lower-effort alt:** AntV G6 (MIT) has built-in edge-flow animations (marching dashes, running
  circles) + force layouts out of the box. Cytoscape.js (MIT) scales past a few hundred nodes.
- **CAVEAT:** the GitHub repo Albert pointed at (`yizhiyanhua-ai/fireworks-tech-graph`, 8,784★,
  MIT, Python ~75%) is a **STATIC diagram generator** (SVG/PNG/GIF/offline HTML) — no particle
  effect ("fireworks" is just the publisher's brand 一支烟花), no instrumentation, no embeddable
  JS runtime. Only its static SVG outputs could embed; it is NOT the live engine.
- **Feed is fully local + CSP-friendly:** Rust core `app.emit` → webview `listen`.
- **Gap:** an event-kind → graph-delta mapping layer does NOT exist yet — events are logged but
  nothing translates them into node-status changes / edge-particle spawns. P3 must add it.

## Reader 2 — Event / telemetry surface (the feed)

- **`EventRecord`** (store.rs:67-74): `{ id:i64, ts:i64 (ms epoch), kind:String, agent:Option<String>,
  task_id:Option<String>, detail:Option<String> }`. Serde-serializable.
- **`events` DDL** (store.rs:207-215): `events(id INTEGER PK AUTOINCREMENT, ts, kind, agent, task_id,
  detail)`, one index `idx_events_ts`. No FK, **no retention/pruning — grows unbounded.**
- **~29 event kinds:** task lifecycle `task_create|task_claim|task_done|task_pass|task_fail|
  task_requeue|task_cancel`; messaging `send|broadcast`; agent lifecycle `join|rejoin|leave|
  join_pending|restart|restart_join_pending`; supervision `nudge|nudge_fp|loop_break|momentum|
  herd_settled|lease_expired`; goal `goal_set|goal_complete`; provisioning `workspace_provisioned|
  workspace_provision_failed|isolation_off|loadout_warn|up|prompt`.
- **Write path:** `log_event(kind, agent, task_id, detail) -> i64` (store.rs:293); transactional
  changes inline `INSERT INTO events` inside their `ImmediateTx` so the event commits atomically.
- **Read/query API (store.rs):** `events_after(after_id, limit)` (321, ORDER BY id ASC — the
  cursor); `recent_events(limit)` (332, backfill); `last_event_detail(kind, agent)` (310);
  `throughput(bucket_ms, buckets)` (346, counts only `send|broadcast|task_create`); `nudge_state`.
- **Change-detection:** `data_version()` (store.rs:224) wraps `PRAGMA data_version`; `watch.rs`
  `wait_for_change` loops at 25ms. This — not any pub/sub — is drover's live-stream mechanism.
- **P2 checkpoint pattern to copy:** `CHECKPOINT_KEY="telemetry.last_shipped_id"` in `meta`;
  `Exporter::export_tick` (telemetry/mod.rs:69) reads it, loops `events_after`, advances only after
  2xx. Severity map (otlp.rs:13): `task_fail`→ERROR, `loop_break|lease_expired`→WARN, else INFO —
  a ready-made edge/node coloring signal.
- **Metrics already computed** (telemetry/mod.rs:103 gather): `tasks.{queued,claimed,review,done,
  cancelled,total}`, `throughput`, `agents.{total,stale}`, `delivery.avg_ms` — HUD stat feed, no
  new SQL.

## Reader 3 — Current TUI (the conceptual blueprint)

- **`drover dash`** renders 4 bands (header / 3-col HERD+TASKS+FEED / throughput sparkline+LOG /
  footer) + 3 overlays (Armory, command Palette, celebration/help). All from one immutable
  `Snapshot`.
- **`Snapshot`** (tui/data.rs:15-30): now, goal fields, `agents Vec<AgentRecord>`, unread map,
  `tasks`, `TaskCounts`, `throughput`, `messages`, `events`, `done_by_agent`, `avg_delivery_ms`,
  `personas BTreeMap`. `Snapshot::load` (data.rs:32) calls ~13 Store methods in one consistent read;
  reloaded only when `data_version` moves (1s failsafe). Helpers `role_of()`, `persona_of()`.
- **Refresh model** (tui/mod.rs:106 `event_loop`, **cc=129 — do NOT port**): `event::poll(33ms)`
  ~30fps; re-query only on version change or >1s; animations render from cached snapshot.
- **Heartbeat thresholds** (roster renderer): silence `<15_000ms` fresh (pulsing dot), `<120_000ms`
  stale (hollow ◐), else dead (○ danger). Hardcoded.
- **Kanban lanes:** queued→claimed→review→done (+cancelled). `TASK_LEASE_MS=15min`.
- **Armory RPG mechanics** (tui/armory.rs): `class_stats` → missions (Σ done for class agents),
  retries (Σ attempts), online count; level = 1 + missions/5; XP bar = missions%5; PASS RATE =
  missions/(missions+retries). Edits in-memory `HashMap<class,Loadout>` w/ dirty flags; `s` saves;
  **apply on next spawn, never live.**
- **Theme** (tui/palette.rs + theme.rs): amber hero ACCENT `Rgb(245,158,11)`; neutral TEXT/DIM/
  FAINT; OK green / WARN amber / DANGER red. `agent_color(id,role)`: orchestrator amber / reviewer
  fuchsia / drover green, else FNV-1a hash → 1 of 5 worker shades (cyan/blue). `status_color`:
  queued slate / claimed cyan / review fuchsia / done green. SHIMMER + PULSE braille frames.
- **Command surface** (tui/palette.rs, ~30 verbs): show agents/tasks/goal/stats/events/loadouts,
  send, nudge, task create/pass/fail/requeue/cancel, goal set/done, plan/create/prompt, digest,
  armory, pause/resume, clear/help/exit. Typed Arg kinds (Agent/AgentOrAll/Task/OptClass/Text).
  **This is the full action surface a GUI must expose as buttons/commands.**
- **Supervisor runs OFF the render thread** (mod.rs `spawn_herd_thread`): background thread, own
  Store connection, `Herder::tick` every ~3s, log lines over mpsc. A wedged pane never freezes UI.

## Reader 4 — Role → loadout → subagent wiring (pane assignment)

- **No first-class `Pane` struct.** Binding: `TeamAgent{id, role, runtime}` roster entry (teams.rs)
  maps 1:1 to a spawned host pane. "Assign a pane a role" = set that entry's role.
- Role name is simultaneously (a) doctrine key → `roles/<role>.md`, (b) loadout key →
  `.drover/loadouts/<class>.yml`, (c) persona key → name+image.
- **5 builtin roles** (roles.rs:4): orchestrator, worker, coder, reviewer, researcher. Aliases
  (roles.rs:7-12): manager→orchestrator, inspector→reviewer. `canonical_role()` before any lookup.
- **`Loadout`** (loadout.rs:24-52): `class, emblem, runtime:Option<Runtime>, model:Option<String>,
  doctrine:Option<String>, perks:Vec<String>, gear:Vec<String> (MCP servers), subagents:Vec<String>`.
  All `serde(default)`. Emblems: orchestrator ♛ / worker ⚔ / coder λ / reviewer ◉ / researcher ✦ /
  drover ⚡ / fallback ◆.
- **Default subagents** (loadout.rs:198-204): orchestrator→`[code-architect]`, researcher→
  `[web-researcher]`, others empty.
- **`Loadout::arm(base, workspace) -> (Runtime, Vec<String> warnings)`** (loadout.rs:87-149): appends
  `--model` if CLI supports it; writes `.drover/mcp/<class>.json` + `--mcp-config`; resolves each
  subagent + `--agents <json>`. Returns human warnings.
- **CLI capability gate** `cli_caps()` (loadout.rs:222-250): **only `claude` has mcp=true AND
  subagents=true.** claude/opencode/grok/agy/pi/omp/devin use `--model`; gemini/codex use `-m`;
  droid has NO model flag. MCP gear + subagents are **claude-ONLY** — GUI must gray/warn otherwise.
- **Subagent precedence:** project `.claude/agents/*.md` > user `~/.claude/agents/*.md` >
  drover-bundled (`assets/subagents/{code-architect,web-researcher}.md` via `include_str!`).
- **Persona** (personas.rs:12-21): `name, image, alt_image, voice` — all `Option`. `defaults()`
  maps the 5 roles to images + a **staged `security`→security.png that is NOT a builtin role.**
  Override via `.drover/personas.yml`. Persona paths are **relative strings with NO resolution
  helper yet** — P3 must decide how the webview obtains bytes (bundle / Tauri asset protocol /
  include_bytes!).
- **Teams** (teams.rs): `BUILTIN_TEAMS=[dev,duo,full]`. dev = orchestrator+worker-1+worker-2+
  reviewer; duo = orchestrator+worker-1; full = dev+researcher. Custom `.drover/teams/<name>.yaml`.
- **Spawn wiring** (herd.rs up() 830-848, respawn() 505-519): base runtime = agent.runtime OR
  loadout.runtime OR team.runtime; `loadout.arm()` → `SpawnSpec{agent_id,cwd,command,args}` →
  `host.spawn_agent()`. Writing roles (worker/coder) get a git worktree. Warnings → `loadout_warn`.
- **The Armory (tui/armory.rs) is a 1:1 spec for the GUI loadout editor.** Reuse its option
  sources: `installed_runtimes()`, `MODEL_PRESETS=[opus,sonnet,haiku]`, `available_mcp_servers()`
  (reads `~/.claude.json` mcpServers), `available_subagents(workspace)`, `list_roles()`.

## Reader 5 — Session + host lifecycle (session restore)

- **"Session restore" = re-open the DB and repaint.** Everything domain-level (agents w/ role/
  status/pane_id/branch/worktree/last_seen, tasks, messages, events, meta goal/team) is re-derivable
  from `.drover/herd.db`. On startup mirror `lib.rs find_workspace`, open DB, rehydrate — zero
  bespoke serialization.
- **GUI persists only its OWN small state:** watched workspace path(s)/recents, window+panel layout,
  selected agent/task. A crash/restore loses nothing important.
- **Meta persistence** (store.rs meta table): `META_TEAM='team_config'` (roster that launched;
  respawns read it), `META_DASH_PANE='dash_pane'`, goal/goal_mode/goal_set_at/goal_summary/
  goal_done_at, momentum timestamps.
- **Pane host** (host.rs:14-44): `SpawnSpec{agent_id,cwd,command,args}`; `PaneHost` trait
  `spawn_agent→pane_id, inject, is_alive, is_ready, read_tail, close, attach_hint`. Backends:
  **HerdrHost (herdr.dev) default**, TmuxHost legacy.
- **Stale pane_ids:** tmux `%N` ids are unique only per server lifetime; `pane_in_session()`
  (host.rs:346) guards every inject/close. **A stored pane_id may be stale after a herdr/tmux
  restart** — gate pane actions behind `is_alive()`; show `attach_hint()` rather than raw ids.
- **`observer_host(workspace)`** (herd.rs:610) builds a PaneHost with `boot=false` — never boots a
  down herdr server, degrades to DB-only nudges. The pattern a read-mostly GUI supervisor follows.
- **Worktree isolation invariant:** writing agents (worker/coder) never share a tree — each gets
  branch `drover/<id>` + own worktree. GUI visualizes branch state read-only; **never auto-merges**
  (integration is the orchestrator's job by doctrine).
- **Single-owner session token:** if the GUI ever registers as an agent it must honor the token
  (`.drover/sessions/<id>` + DB token) or be locked out ("Session replaced"). More likely it
  registers `client_type='tauri'` as observer/supervisor, not a worker.
- **Recovery maps to existing primitives:** "relaunch dead agent" = supervisor `respawn()` (or
  `drover up` non-fresh); "fresh start" = `up --fresh`. GUI needs no bespoke recovery logic.

## Reader 6 — Spec / plan house conventions (so the P3 spec matches)

- **File naming:** spec = `docs/superpowers/specs/YYYY-MM-DD-<slug>-design.md`; plan =
  `docs/superpowers/plans/YYYY-MM-DD-<slug>.md` (same date+slug; spec adds `-design`).
- **Spec header blockquote:** `> **Status:** Approved-for-planning · **Date:** … · **Author:**
  drover team (brainstormed with Albert)` + `> **Predecessor:** …` / `> **Successor:** …`.
- **Spec section order (P2, fuller template):** 1 Context · 2 Goals & non-goals (priority-ordered +
  YAGNI) · 3 Locked decisions (Albert-approved — do not relitigate) · 4 Requirements · 5 Use cases
  (black-box) · 6 Architecture & data flow (ASCII, not mermaid) · 7 Data mapping · 8 Config &
  security · 9 Durability & failure modes · 10 CLI surface · 11 Testing strategy & traceability ·
  12 Module layout · 13 Open risks.
- **Requirement tagging:** per-phase PREFIX + `-F0N` (functional, "shall") / `-N0N` (non-functional,
  "must"), each testable, each traced to `T-0N` in §11. P2=OBS-, loadout=SUB- → **P3 coins its own
  (e.g. GUI-).**
- **Locked decisions:** P2 uses a `| # | Decision | Rationale |` table (D1..D9); loadout uses a
  numbered list. Use the table if P3 has many trade-offs (it will).
- **Traceability:** P2 = `| Test | Kind | Covers |` table (T-01..T-13, Kind ∈ unit/integration/
  build/sim). ~10-20 requirements, 1:≥1 requirement→test.
- **Plan:** opens with the `superpowers:subagent-driven-development` blockquote + **Goal/
  Architecture/Tech Stack** triple; a "Global Constraints — Copied verbatim from <spec>" block; a
  File Structure list; then `### Task N` blocks each Red→verify-fail→Green→verify-pass→Commit
  (Conventional Commit, scope e.g. `feat(gui):`). Final task = full-lifecycle e2e + docs +
  green-suite gate + README/CHANGELOG `## [x.y.z]`. Closes with `## Self-Review` (Spec coverage
  per-tag→Task, Deviations, Placeholder scan "none", Type consistency).
- **OPEN convention questions P3 must settle:** (1) requirement prefix (GUI-/TAURI-/DASH-);
  (2) frontend TDD convention — P3 crosses Rust↔web; each frontend task still Red→Green→Commit but
  with a JS/TS runner (Vitest/Playwright), and the final gate joins that to `cargo test`/`clippy`/
  `fmt`; (3) whether a GUI phase warrants a wireframe/component-map artifact between Architecture
  and UI surface; (4) version — P2=v0.3.0, loadout=v0.4.0 → **P3 targets v0.5.0**.

---

## Open design questions for the brainstorm (carried forward)

These are the substantive decisions Albert still needs to make, surfaced by the readers:

1. **Integration shape:** Tauri backend links the drover crate **in-process** (fast, couples to
   crate) vs **shells out to the `drover` CLI** for actions (safest, reuses all invariants). Reads
   are DB-direct either way.
2. **Terminal embedding:** does a GUI "pane" = an embedded **live terminal** (GUI must host PTYs /
   xterm.js / a 3rd PaneHost) or an **agent card/tile** (persona image, status, loadout, tail
   preview) with the real terminal still in herdr? Huge scope fork.
3. **Single- vs multi-workspace:** one `.drover/herd.db` or a mission-control watching several.
4. **Restore behavior:** reflect persisted DB state (show dead panes, user clicks relaunch) vs
   proactively respawn/up on launch (risks double-spawn).
5. **Flow-graph node/edge taxonomy:** nodes = agents only, or agents + tasks + panes as distinct
   node types? Edges = messages + task-assignment now; git-flow edges deferred (no data).
6. **Particle threshold:** expected messages/sec envelope — when does SVG animateMotion give way to
   the PixiJS WebGL overlay? Determines if Pixi is mandatory day-one.
7. **Audio announcer:** `Persona.voice` is declared-not-consumed and `tts` CLI is absent in this
   env (it's OMP-only). Web Speech API in the webview? Bundled TTS? Needs a decision + a defined
   contract for `voice` / `alt_image` (speaking vs resting state).
8. **Persona asset delivery:** relative image paths have no resolver — bundle into the app / Tauri
   asset protocol / `include_bytes!`?
9. **Frontend framework:** research points to React + React Flow + PixiJS (Vite + TS). Confirm vs
   AntV G6 (lower effort, built-in edge-flow animation).
