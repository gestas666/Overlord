# Changelog

## [0.5.0] — 2026-07-18 — P3a GUI ARENA

- drover-gui (Tauri v2): read-only cinematic ARENA + ARMORY over `.drover/herd.db` —
  workspace gate with recents + session restore; grouped hero-select roster, hero splash +
  lower-third, objective header with match progress + OPS TEMPO, CHRONICLE kill-feed +
  OBJECTIVE-BOARD toggle, loadout preview; ARMORY character sheet (level plate + XP,
  equipped build, doctrine ultimate, passive runes, MCP gear, summons, combat stats,
  engine roster, ghosted re-arm).
- Honest gamification: level/XP from missions (quadratic curve), model→rarity tier
  (APEX/ELITE/SCOUT), presence→state — all derived lib-side; nothing fabricated.
- lib: Snapshot read-model lifted to `drover::snapshot` (+presence/palette-hex/severity
  +level-xp/rarity), `LoadoutDto`, `Store::open_read_only`, `find_workspace_from`.
- New joined gate: `./gate.sh` (cargo suites + clippy + fmt + lean build + Vitest + Vite build).

## [0.4.0] — 2026-07-18
- Loadouts: per-class `subagents:` list — Claude Code subagents wired into the
  `claude` spawn via `--agents`
- Merged subagent library: project (`.claude/agents/`), user, and bundled
  defaults, resolved with project > user > bundled precedence
- Delivery is session-only — `--agents` is passed inline at spawn, nothing is
  ever written into a worktree
- CLI: `drover loadout subagent-add|subagent-rm|subagents`; dash armory (`a`)
  gained a SUBAGENTS row and a subs count in the class palette
- Role-respecting defaults: `orchestrator` → `code-architect`, `researcher` →
  `web-researcher`; `worker`/`coder`/`reviewer` start empty
- Claude-only: other runtimes skip `--agents` with a warning instead of
  failing the spawn

## [0.3.0] — 2026-07-18
- Observability: OTLP logs+metrics export by tailing the `events` table from the
  supervisor tick (off by default; `telemetry.enabled: false` unless configured)
- `drover stats --remote` — aggregate stats queried straight from the configured
  OpenObserve stream
- `drover export [--flush]` — drain the local events backlog to the OTLP endpoint
  on demand
- `drover doctor` — reports telemetry enablement, endpoint reachability, and
  whether env auth credentials are present
- `drover clean` flushes the pending backlog before deleting `herd.db`, so no
  events are silently dropped
- Example OpenObserve alerts (no-throughput, loop-break spike, task-fail spike)
  and an overview dashboard under `docs/observability/`
- HTTP-only by default; HTTPS endpoints require building with ureq's `tls`
  feature enabled

## 0.2.0 — 2026-07-17
- Role taxonomy: orchestrator / worker / coder / reviewer / researcher (manager & inspector stay as aliases)
- Personas: Overlord, Reviewer, Researcher, Worker, Coder + staged security placeholder (.drover/personas.yml + assets/personas/)
- Git isolation: worktree + branch per writing agent; orchestrator is sole integrator; clean --force prunes
- Goal modes: drover plan / create / prompt
- Runtime catalog: 10 CLIs with per-family capability table (doctor shows it)
- Herder grafts: loop-breaker fingerprints, momentum nudges, drover digest
- Structure: engine lib feature-gated from cli/tui
- Durable sim harness under sim/

## 0.1.0 — 2026-07-16
- Initial drover: SQLite bus, one-shot verbs, herder supervision, ratatui dash, palette, armory, herdr host
