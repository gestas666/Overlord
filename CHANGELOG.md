# Changelog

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
