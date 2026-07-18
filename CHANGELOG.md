# Changelog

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
