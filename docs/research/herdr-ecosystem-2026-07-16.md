# herdr Ecosystem & OpenObserve — Verified Research Report

> Gathered 2026-07-16/17 via GitHub API, herdr.dev, and openobserve.ai docs, by a
> background research agent during the drover "glue & polish" brainstorming session.
> Feeds sub-projects: P2 (observability), P3 (Tauri GUI), P4 (ecosystem adoption).
> All 8 resources verified to exist; caveats at the end.

## Verification summary

| Resource | Exists | Stars | Language | Last push | Created |
|---|---|---|---|---|---|
| herdr.dev/docs/cli-reference | Yes, real content | — | — | — | — |
| ogulcancelik/herdr (main repo) | Yes | 17,228 | Rust | 2026-07-17 | 2026-03-27 |
| smarzban/herdr-file-viewer | Yes | 148 | Rust | 2026-07-16 | 2026-06-18 |
| persiyanov/herdr-reviewr | Yes | 117 | Rust | 2026-07-16 | 2026-06-26 |
| yuk1ty/herdr-spreader | Yes | 36 | Rust | 2026-07-16 | 2026-07-03 |
| 0xGosu/herdr-auto-pilot | Yes | 2 | Go | 2026-07-17 | 2026-07-09 |
| Phoobobo/herdr-agent-config-manager | Yes | 3 | Python | 2026-07-06 | 2026-07-02 |
| nelsonPires5/herdr-board | Yes | 2 | Rust | 2026-07-16 | 2026-07-14 |
| openobserve/openobserve | Yes | 20,175 | Rust backend, Vue/TS UI | 2026-07-17 | 2023-02-02 |

## Deep dive 1: herdr itself

- **What it is**: "Agent multiplexer that lives in your terminal" — a tmux-class
  terminal multiplexer purpose-built for running many coding agents at once.
  17.2k stars in ~3.5 months, very active. Single binary; install via
  `curl herdr.dev/install.sh` or Homebrew.
- **Multiplexer, not a task orchestrator**: hosts agents in persistent PTY panes,
  tracks semantic state, exposes control APIs. Orchestration logic lives in
  plugins (e.g. herdr-board) — or in drover.
- **Supported agents**: Claude Code, Codex, OpenCode, Cursor, Copilot, Devin,
  Droid, Amp, Grok CLI, Hermes, Antigravity, Kimi, Kiro, Qoder CLI, MastraCode,
  Pi, Omp, Kilo — "any terminal agent works out of the box."
- **Session model**: sessions → workspaces → tabs → panes. Sessions are
  persistent PTYs surviving terminal close; reattach from any terminal or over
  SSH. **Git worktrees are a first-class CLI object.** Agent semantic states:
  **blocked / working / done / idle**. No "role" concept found in fetched docs —
  the model is integrations (agent manifests) + states, not roles.
- **Language / license**: Rust. README states dual **AGPL-3.0-or-later +
  commercial**; GitHub license field is NOASSERTION (custom file).
- **Integration surface**:
  1. CLI over a **local socket API — the same API agents and plugins use**
     ("agents can use herdr too": spawn panes, read output, wait on each other);
  2. plugin marketplace via `herdr plugin install owner/repo`
     (topic convention `herdr-plugin`), prebuilt binaries + SHA256 verification;
  3. `~/.config/herdr/config.toml` keybindings;
  4. CLI wait-conditions (block until output matches or agent status changes),
     pane send-text/read-output, token reporting.
- **Standout for drover**: persistent-PTY + reattach; blocked/working/done/idle
  state vocabulary; one-socket-API-for-everything design; `wait` primitives;
  plugin-slug install with binary verification.

## The plugin ecosystem

**smarzban/herdr-file-viewer** — 148★, Rust/ratatui, active. Git-aware
**read-only** file viewer plugin: tree + content pane, auto-picks view per file
(diff for changed files, rendered markdown, syntax-highlighted code), git status
markers, baseline flip between merge-base and HEAD, changed-files filter.
Delegates rendering to `glow`/`delta`/`bat` when installed. *Adopt: contextual
per-file rendering and read-only hardening — directly reusable in a Tauri file pane.*

**persiyanov/herdr-reviewr** — 117★, Rust, active. Code-review sidebar for agent
diffs: line-range comments as visible cards, then **one keystroke sends all
comments into the agent's input** as `path:start-end — comment` suggestions.
Read-only GitHub PR view via optional `gh`. Three diff scopes: uncommitted /
branch / **agent's last turn** — tracked with a private `refs/reviewr/last-turn`
ref; never modifies the worktree; polls at 2s. Requires herdr ≥ 0.7.
*Adopt: last-turn baseline ref + review→agent-stdin feedback loop.*

**yuk1ty/herdr-spreader** — 36★, Rust, active. tmuxinator/tmuxp for herdr: one
YAML declares workspaces → tabs → panes with commands, splits + ratios, env,
cwd composition, focus control, `wait_for` output-pattern sync, `--dry-run`.
Drives herdr's **public CLI only**. *Adopt: declarative fleet-layout files with
strict validation and dry-run — ideal saved-layout format a GUI can read/write.*

**0xGosu/herdr-auto-pilot** — 2★, 1 week old, Go + SQLite (+ optional
llama.cpp). Auto-responder for agent prompts: **shadow/training mode** observes
answers, builds masked "signatures"; after 5 consecutive identical confirmations
a signature graduates to autonomous **Full-Self Prompting**. Guards: never-auto
patterns (force-push, destructive ops, credential changes), per-type confidence
thresholds, global kill switch, runaway-loop/retry ceilings, local-only storage,
audit log with demotion on correction. Subscribes to herdr status events, replies
through herdr. *Adopt the concept (approval graduation + guardrails), not the dep.*

**Phoobobo/herdr-agent-config-manager** — 3★, Python 3.11+ zero-deps, slightly
stale. Hybrid CLI (`agentcfg`) + plugin scanning ~10 per-agent config dirs
(`.claude`, `.codex`, `.cursor`, `.pi`, `.omp`, `.hermes`, `.trae`, …) to detect
and centrally manage skills, MCP servers, plugins, hooks; consolidates duplicate
skills via symlinks into `~/.agents/skills/`; dry-run by default; TUI browser.
*Adopt: cross-agent capability-detection matrix — a "what can each agent do" panel.*

**nelsonPires5/herdr-board** — 2★, 2 days old, Rust (ratatui, rusqlite, tokio).
Kanban above herdr: **cards are prompts** (title + description + harness/model/
effort/permissions metadata), columns are pipeline stages; moving a card into an
auto-transition column dispatches a real agent into a visible pane; agents
**comment back on their own card** via CLI subcommands; a daemon advances cards
until a human-gated stage. One binary = TUI + daemon + CLI; own SQLite state;
pluggable harnesses. *Adopt: closest analog to a drover GUI — card-as-prompt,
per-column system prompts, human gates, agent-writes-back-to-card.*

Bonus repos (verified via GitHub search): `cloudmanic/herdr-plus` (124★, Go),
`dcolinmorgan/herdr-remote` (83★, Swift — phone/menu-bar/Telegram approvals),
`yigitkonur/awesome-herdr` (69★), `kcosr/herdr-web` (46★, TS web client).

## Deep dive 2: OpenObserve

- **What it is**: open-source observability platform (logs, metrics, traces,
  RUM, pipelines, **LLM observability**), Datadog/Splunk alternative claiming
  ~140x lower storage cost. 20.2k★, AGPL-3.0, active. Server is **Rust**
  (GitHub top-language reads TypeScript only because the Vue UI dominates by bytes).
- **Shipping telemetry from Rust** (`opentelemetry-otlp` crate):
  - **OTLP/HTTP**: base endpoint `http(s)://host:5080/api/{org}` — exporter
    appends `/v1/logs` (docs say both protocols carry logs, metrics, traces via
    unified OTLP endpoints). Headers: `Authorization: Basic base64(email:password)`
    + `stream-name`.
  - **OTLP/gRPC**: `host:5081` (`ZO_GRPC_PORT`), headers `Authorization` (Basic),
    `organization`, `stream-name`.
  - **Non-OTLP fallback for logs**: ES-style `_json`, `_bulk`, `_multi`, plus
    syslog and Prometheus/Loki-compatible inputs.
- **Self-hosting**: true **single binary** (Linux/macOS/Windows) — set
  `ZO_ROOT_USER_EMAIL`/`ZO_ROOT_USER_PASSWORD`, UI+API on port **5080**, data on
  local disk (`ZO_DATA_DIR`) or S3-compatible storage; Docker/K8s manifests and
  a separate HA/cluster mode exist.
- **Custom HUD story**: **query the API, don't embed.** REST with HTTP Basic:
  `POST /api/{organization}/_search` body `{query: {sql, start_time, end_time,
  from, size}}` — PostgreSQL-syntax SQL, times in **microseconds**, response
  `{took, hits[], total, scan_size}`; plus `around`/`value` endpoints, a
  trace-search API, and a **Dashboards API** (programmatic CRUD, JSON
  export/import). **No built-in iframe embedding found** — a drover HUD should
  hit `_search` directly.

## Could not verify / caveats

- herdr dual licensing is from its README; LICENSE file not read (NOASSERTION).
- herdr "no roles" claim limited to homepage, README, CLI reference fetched.
- OpenObserve OTLP paths: `/v1/logs` verified explicitly; `/v1/traces` and
  `/v1/metrics` implied by "unified OTLP endpoints" + OTLP spec.
- Star counts point-in-time; activity judged by `pushed_at`.
- No embeddable-dashboard feature found for OpenObserve — "not found in docs",
  not proof of absence in the Enterprise tier.

## Strategic note

The drover-not-herdr naming decision is validated: herdr is a 17k-star Rust
project occupying exactly the multi-agent-terminal niche, with a fast-growing
plugin ecosystem. Its socket-API + plugin-slug-install pattern and herdr-board's
card/pipeline model are the two most directly transferable designs for drover's
Tauri GUI.
