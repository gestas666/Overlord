# Changelog

## [0.8.0] — 2026-07-20 — P3d VOX announcer & persona polish

- **VOX announcer** — a sparse spoken announcer over the central `agent-voice`
  CLI (allow-list: `say` only — never `scanner`/`switch`/`enable`/`disable`,
  which stay the operator's own to change). Speaks on alert onset (down /
  bottleneck / lease / loop / idle) and on `task_fail` / `lease_expired` /
  `loop_break` / objective-complete; everything else stays silent. A global
  2.5s cooldown, burst coalescing with a truthful `(+N more)` tail, and a
  12-per-minute ceiling bound both noise and spend.
- **Persistent pending queue, not a per-batch gate.** Coalescing is tracked
  across the announcer's full lifetime, not just within one 25ms watcher
  batch, so a muted/offline/rate-ceilinged stretch never permanently drops a
  standing condition — it re-announces once the gate lifts. The backlog is
  bounded on two independent axes so it can never become an unbounded,
  hours-stale replay: a hard cap (`VOX_PENDING_CAP = 50`, oldest evicted
  first) and a staleness TTL (`VOX_PENDING_TTL_MS = 60s`) that silently
  drops anything too old to still be worth narrating — a genuinely standing
  condition re-arms on its own via onset hysteresis instead.
- **45s onset hysteresis** (`VOX_ONSET_HYSTERESIS_MS`) on alert release: a
  presence-derived alert (`idle`/`down`) can blip absent for one heartbeat
  cycle without the condition having actually cleared; releasing on the
  first missed tick would re-announce a healthy, regularly-heartbeating
  agent roughly every 30 seconds. An alert now must be continuously absent
  for the full window before it can legitimately recur.
- **`task_fail` speaks the real assignee, not the caller.** `drover task
  fail` logs the reviewer who rejected the work, not the worker whose task
  failed — the announcer instead resolves the task's live board assignee
  and stays silent if it can't, rather than misnaming the reviewer as the
  one who failed (VOX-N03).
- **`announce`/`announce_done` correlation id.** `announce_done` fires from
  a separate blocking-pool thread with no ordering guarantee relative to a
  newer `announce`; each verdict now carries a monotonic id so a stale
  `announce_done` from a slow utterance can never drop the strip out of
  SPEAKING mid-audio for a newer one.
- **VOX chrome strip** in all four views — announcer face, live state, last
  utterance, mute. Mute persists GUI-locally and defaults to unmuted; the
  strip collapses gracefully in narrow windows instead of clipping the
  header (VOX-N10).
- **Voice Log** — what was said and what was suppressed, with the reason:
  one of `muted`, `cooldown coalesced`, `rate ceiling reached`, `previous
  utterance still playing`, `agent-voice unavailable`, or `agent-voice
  disabled` — never a generic "skipped".
- **Honest degradation** — a missing or disabled `agent-voice` renders OFFLINE
  with a reason; the announcer is never a startup dependency. Availability
  re-probes automatically the next time there is something eligible to
  speak (never on a timer, per VOX-N05), so a transient failure does not
  latch VOX silent for the rest of the session.
- **Removed** the dead `Persona::voice` field (declared and unread since P3a).
  Manifests carrying `voice:` still load.
- **`FeedItemDto` gains `task_id: Option<String>`** (mirrored as `FeedItem.task_id`
  in the TypeScript types) — the one schema change P3d makes to a shared DTO.
  Purely additive; it is what lets `task_fail` resolve its real assignee.
- **Known limitation — spoken callsigns are per ROLE, not per agent.** They come
  from the persona name, and the default teams carry two `worker` agents, so
  "Worker. Agent down." does not say *which* worker. Speech stays consistent
  with what the roster cards show; the real fix is per-instance personas in
  `personas.rs`/`teams.rs` and is deliberately out of P3d's scope.

## [0.7.0] — 2026-07-19 — P3c Command Deck (compose · command · re-arm)

- drover-gui: new **Command Deck** view (key `4`) — the GUI now *acts*. Two modes:
  **Compose** (build a 2/4/6/8 squad, name it, set an objective + PLAN/CREATE, and DEPLOY a
  real herd) and **Command** (a live agent-card grid with per-unit action rails + a
  herd-wide mission-control bar). Every gamified label maps 1:1 to a real `drover` verb and
  surfaces it; a session **Order Ledger** records each issued order + outcome.
- **Write pathway** (spec D3): reads stay in-proc (25ms watcher, unchanged); herd/DB writes
  **shell out** to an allow-listed supervisor-verb runner (`herd_action`, argv array, no
  shell); config authoring (`teams::save_team`, `loadout::save`) uses the crate's own
  writers in-proc — no writable DB handle is ever opened in the observer (N01).
- **Loadout editor** (RE-ARM): the six real fields (runtime · model · doctrine · perks ·
  gear · subagents) with live `cli_caps` gating — gear/subagents greyed off-claude, the
  model control disabled for runtimes with no `--model` flag (e.g. droid) — an atomic
  in-proc save (apply-on-next-spawn) and a guarded **RE-ARM NOW**. Reachable from the Armory
  (class scope, replaces the old ghosted CTA) and a Deck card (agent scope).
- **drover CLI (additive):** new `drover respawn <agent>` / `drover respawn --class <class>`
  (public wrapper over `Herder::respawn`); **behavior change** — `drover up --fresh` now
  prefers `META_TEAM` (the roster that actually launched) over `config.team` when no
  `--team` is given, so a fresh restart restarts the *running* herd.
- Absolute data honesty preserved: consequence readouts are arithmetically correct
  (live = DEPLOYED+HOLDING, down = DOWN, in-flight = queued+claimed+review); FRESH RESTART
  names the team the deck deployed when known, else "the running herd" — never a fabricated
  name. All text truncates/ellipsizes (N05); reduced-motion + a11y honored.

## [0.6.0] — 2026-07-19 — P3b GUI HUD (live flow-graph)

- drover-gui: new **HUD** view (key `3`) — a live flow-graph over the same read-only
  `snapshot` push. A fixed squad-card grid (COMMAND / OPERATIVES / RECON) paints one
  persona card per agent with full-res persona art, tier/level/XP, DOWN desaturation and
  alert badges — all values DTO-derived (spec HUD-D11, nothing hand-authored).
- **Flow tracks**: an SVG overlay draws one routed path per real `arena.graph.edge`
  (message tracks colored by source, assignment tracks faint dashed); ambient particles
  ride message edges and each live feed event fires a one-shot burst that flashes the
  target card. Topology and colors are derived from `Snapshot`, never fabricated.
- **HUD panel**: overview (SYSTEM ALERTS danger-first, HERD PULSE, CHRONICLE) vs. an
  agent inspector (current task, loadout, comms) selected by clicking a card or alert;
  `Esc` returns to overview.
- **Reduced motion** (HUD-N06): `prefers-reduced-motion: reduce` suppresses all ambient
  and burst particle motion — tracks still draw — and the 0-agent workspace shows an
  honest empty state.
- Backend: enlarged `ArenaDto` (graph edges + alerts + per-card task/comms) rides the
  existing `snapshot` channel — no new IPC channel, no second watcher, DB still read-only.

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
