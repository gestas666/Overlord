# P2 — Observability: Design Spec

> **Status:** Approved-for-planning · **Date:** 2026-07-17 · **Author:** drover team (brainstormed with Albert)
> **Predecessor:** P1 Core & Taxonomy (v0.2.0, `f353abe`). **Successor:** P3 Tauri GUI.
> **Frames:** durable post-mortems, ad-hoc analytics, proactive alerting for the drover herd.

## 1. Context

drover is a single-crate Rust multi-agent orchestrator. Its coordination bus is a
SQLite database in `.drover/`, and that database already contains everything an
observability layer needs:

- An **`events` table** — `(id, ts, kind, agent, task_id, detail)` — that is a
  durable, monotonically-ordered journal. Event kinds already emitted:
  `task_create`, `task_done`, `task_pass`, `task_fail`, `task_requeue`,
  `lease_expired`, `nudge`, `loop_break`, `herd_settled`, `broadcast`, `prompt`.
- **Pre-computed statistics**: `throughput()`, `task_counts()`,
  `avg_delivery_ms()`, `completed_by_agent()`, `stale_agents()`.
- A **cursor**: `events_after(after_id, limit)` for incremental reads, and
  `set_meta`/`get_meta` for a durable checkpoint.
- A **long-lived supervisor**: `Herder::tick(&mut self, store)` runs every poll,
  and already detects the conditions worth alerting on (`loop_break`,
  `lease_expired`, `herd_settled`).
- A **severity convention**: console lines are tagged Cisco-IOS style
  (`%DROVER-2-LOOP`, `%DROVER-5-NUDGE`) — numeric severity already exists.

**Through-line:** the raw material is built. P2 is plumbing what exists to an
external sink and adding a thin terminal query path — *not* new machinery. This
keeps P2 a true MVP (per the 80/20 rule: the vital few event kinds and stats
already carry the value).

**Sink:** OpenObserve — a single self-hostable Rust binary (UI + API on `:5080`)
that ingests OpenTelemetry over HTTP and exposes a PostgreSQL-syntax `_search`
SQL API. It provides dashboards, ad-hoc SQL, and native alerting out of the box,
so drover does not rebuild any of those. (Research:
`docs/research/herdr-ecosystem-2026-07-16.md`, §"Deep dive 2".)

## 2. Goals & non-goals

### Goals (in priority order)
1. **Durable post-mortems** — every mission's full event history reaches
   OpenObserve and survives `drover clean` of the local workspace.
2. **Ad-hoc analytics** — query the retained history: OpenObserve's UI/SQL for
   deep work, plus a thin `drover stats --remote` for fast terminal checks.
3. **Proactive alerting** — OpenObserve alert rules fire on drover's own
   high-severity events; P2 ships working example alert + dashboard definitions.

### Non-goals (deliberately deferred — YAGNI)
- **Traces/spans.** Modelling task/agent/mission lifecycle as spans is deferred
  to feed the P3 GUI flow-graph. P2 emits logs + metrics only.
- **Fleet aggregation** across multiple concurrent herds.
- **drover-hosted dashboards.** Use OpenObserve's UI; drover only queries.
- **OTLP/gRPC** (`:5081`). HTTP/JSON only for P2.
- **Managing OpenObserve's lifecycle.** The user runs the single binary; drover
  only checks reachability (`drover doctor`).

## 3. Locked decisions (Albert-approved — do not relitigate)

| # | Decision | Rationale |
|---|----------|-----------|
| D1 | Priorities: durable post-mortems + ad-hoc analytics + proactive alerting. Fleet deferred. | Clearest gaps over today's live in-workspace view. |
| D2 | Hybrid surface: OpenObserve UI for deep dashboards + native alerting; thin `drover stats --remote` over `_search` for terminal checks. | Lean; don't rebuild a 20k★ tool. |
| D3 | Emit **logs + metrics**; traces deferred. | Covers all three goals without span-lifecycle complexity. |
| D4 | **Tail the `events` table** from the supervisor tick; checkpoint `last_shipped_id` in `meta`. | Fits SQLite-as-bus; never blocks the herd; durability is inherent. |
| D5 | **Hand-rolled OTLP/HTTP JSON** + a light **sync** HTTP client (`ureq`). No tokio. | Keeps the sync engine lean; portable OTLP; trivially testable against a mock. |
| D6 | Export is **automatic and continuous** during a mission, **auto-flushes on exit**; no separate daemon. | Zero user cognitive load. |
| D7 | `drover clean` **auto-flushes then deletes** (best effort); warns once if the sink is unreachable, never blocks. | Smooth; protects durability without friction. |
| D8 | Ship **example alert + dashboard JSON** in P2. | Alerting belongs to the observability phase. |
| D9 | Compiled behind a `telemetry` cargo feature (in the default set); **runtime-disabled by default**. | Lean/no-network build stays available; opt-in per workspace. |

## 4. Requirements

Format: `shall` = functional, `must` = non-functional. Each is testable
("if it isn't testable, it isn't a requirement"). Tags trace to tests in §11.

### Functional

- **OBS-F01** — When telemetry is enabled, the exporter **shall** read every new
  `events` row via `events_after(last_shipped_id, batch_size)` and emit one OTLP
  log record per row.
- **OBS-F02** — Each log record **shall** carry `timeUnixNano` from `ts`, a body
  derived from `detail`, and attributes `drover.kind`, `drover.agent`,
  `drover.task_id`, `drover.event_id`; with resource attributes `service.name=drover`,
  `service.version`, `drover.workspace`, `drover.mission`.
- **OBS-F03** — Each log record's `severityNumber` **shall** be derived from the
  event kind via a fixed mapping: `task_fail` → ERROR; `loop_break`,
  `lease_expired` → WARN; all other kinds (`task_create`, `task_done`,
  `task_pass`, `task_requeue`, `nudge`, `herd_settled`, `broadcast`, `prompt`)
  → INFO. (OTLP has no NOTICE level; drover's Cisco level 5 maps to INFO.)
- **OBS-F04** — On each tick the exporter **shall** emit an OTLP metrics snapshot:
  `drover.tasks.{pending,claimed,done,failed}`, `drover.throughput`,
  `drover.delivery.avg_ms`, `drover.agents.{active,stale}`, and counters for
  `nudge`/`loop_break`/`lease_expired`.
- **OBS-F05** — The exporter **shall** advance the `last_shipped_id` checkpoint in
  the `meta` table **only** after the sink returns 2xx for that batch.
- **OBS-F06** — On sink failure (network error or non-2xx) the exporter **shall**
  leave the checkpoint unchanged, log the failure locally, and retry the backlog
  on the next tick — without propagating the error to the herd.
- **OBS-F07** — On supervisor shutdown the exporter **shall** attempt a final
  flush of unshipped events.
- **OBS-F08** — `drover export [--flush]` **shall** drain unshipped events on
  demand and report how many were shipped.
- **OBS-F09** — `drover stats --remote [--since <dur>]` **shall** POST a SQL query
  to `/api/{org}/_search` and render a compact terminal table; when `--remote` is
  omitted it renders the existing local-SQLite stats; when the sink is unreachable
  it **shall** fall back to local stats with a one-line warning.
- **OBS-F10** — `drover clean` **shall** attempt a flush before deleting; if the
  sink is unreachable it **shall** warn once and proceed with deletion.
- **OBS-F11** — `drover doctor` **shall** report OTLP endpoint reachability and
  whether auth credentials are present.
- **OBS-F12** — P2 **shall** ship importable OpenObserve alert + dashboard
  definitions (JSON) under `docs/` for: "no throughput for N minutes",
  "loop_break spike", "task_fail spike".

### Non-functional

- **OBS-N01** — Telemetry **must** be disabled by default; a fresh workspace with
  no `[telemetry]` config emits nothing and behaves exactly as in v0.2.0.
- **OBS-N02** — The exporter **must not** block or slow the herd hot path: no
  synchronous network call on any agent-facing operation; export happens only
  within the supervisor tick / explicit CLI commands.
- **OBS-N03** — No telemetry event **may** be lost while it remains in the local
  `events` table; durability equals SQLite durability (the table is the buffer).
- **OBS-N04** — Auth credentials **must not** be read from or written to the
  config file; they come only from environment variables
  (`DROVER_OTLP_USER`/`DROVER_OTLP_PASSWORD`, falling back to `ZO_ROOT_USER_*`).
- **OBS-N05** — The `telemetry` feature **must** be compile-gated; building
  without it **must** produce a binary with no OTLP/HTTP dependencies.
- **OBS-N06** — OTLP payloads **must** conform to the OTLP/HTTP JSON encoding so
  any OTLP-compatible backend (not only OpenObserve) accepts them.

## 5. Use cases (black-box)

- **UC1 — Retain a mission for post-mortem.** Actor: operator. Runs a mission with
  telemetry enabled; after completion (and even after `drover clean`) the full
  event timeline and metrics are queryable in OpenObserve. *(OBS-F01–F07, F10)*
- **UC2 — Quick terminal drill-down.** Actor: operator. Runs `drover stats
  --remote --since 2h`; sees throughput, task outcomes, and delivery latency for
  the window without leaving the terminal. *(OBS-F09)*
- **UC3 — Get alerted on a stall.** Actor: operator. Imports the shipped alert
  definitions; when the herd stops producing throughput or loop_breaks spike,
  OpenObserve notifies. *(OBS-F03, F04, F12)*
- **UC4 — Sink outage tolerance.** Actor: operator. OpenObserve is down for
  several minutes mid-mission; events accumulate locally and are shipped intact
  once it returns; the herd is unaffected. *(OBS-F05, F06, OBS-N02, N03)*

## 6. Architecture & data flow

```
 herd agents ──writes──► events table (SQLite, source of truth)
                              │
      supervisor tick ────────┤  events_after(last_shipped_id, batch_size)
   (Herder::tick, always       │  metrics snapshot (existing stat fns)
    running during a mission)   ▼
                          telemetry::export_tick
                              │  serialize → OTLP/HTTP JSON  (otlp.rs, pure)
                              ▼
                       ureq POST, Basic auth   (client.rs)
                        ├─► /api/{org}/v1/logs      (event journal)
                        └─► /api/{org}/v1/metrics   (throughput, counts, latency…)
                              ▼   advance meta.last_shipped_id on 2xx
                         OpenObserve (:5080)
                        ├─ UI dashboards + SQL   ◄── operator (deep analytics)
                        ├─ native alert rules    ─── fire on WARN/ERROR events
                        └─ _search SQL API       ◄── drover stats --remote
```

The exporter is a **step folded into the existing supervisor tick**, not a new
process. The engine stays synchronous and network-free; all HTTP/OTLP is confined
to the `telemetry` module.

## 7. Data mapping

**Event row → OTLP LogRecord** — see OBS-F02/F03. Severity mapping reuses drover's
existing numeric levels so alert rules key on the same semantics the TUI already
shows.

**Stats → OTLP Metrics** — gauges/counters per OBS-F04, sourced from the existing
`store` functions (no new query logic invented for the MVP).

## 8. Config & security

New `[telemetry]` stanza, disabled by default (OBS-N01):

```toml
[telemetry]
enabled    = false
endpoint   = "http://localhost:5080"   # self-hosted single binary
org        = "default"
stream     = "drover"
batch_size = 500
```

Auth is **never** in this file (OBS-N04): Basic-auth email/password come from
`DROVER_OTLP_USER`/`DROVER_OTLP_PASSWORD`, falling back to OpenObserve's own
`ZO_ROOT_USER_EMAIL`/`ZO_ROOT_USER_PASSWORD`.

## 9. Durability & failure modes

"Survives `clean`" holds by construction: SQLite is the buffer. The checkpoint
only advances on confirmed delivery (OBS-F05); on outage, events accumulate and
the next tick drains the backlog (OBS-F06). `clean` auto-flushes first (OBS-F10);
`export --flush` forces a drain (OBS-F08). Export failures are logged locally and
never reach the herd (OBS-N02).

## 10. CLI surface

- `drover stats --remote [--since <dur>]` — remote SQL drill-down; local fallback.
- `drover export [--flush]` — force a drain now.
- `drover doctor` — adds OTLP reachability + auth-presence check.
- `drover clean` — unchanged UX; now auto-flushes first.

## 11. Testing strategy & traceability

Validation (right product) vs verification (product right) are both covered.

| Test | Kind | Covers |
|------|------|--------|
| T-01 event-row → OTLP-JSON serializer | unit (pure) | OBS-F01, F02, OBS-N06 |
| T-02 severity mapping table | unit (pure) | OBS-F03 |
| T-03 metrics snapshot → OTLP-JSON | unit (pure) | OBS-F04 |
| T-04 checkpoint advances only on 2xx | unit | OBS-F05 |
| T-05 shipper vs mock HTTP server: payloads + retry on 5xx + backlog drain | integration | OBS-F01, F06, OBS-N02, N03 |
| T-06 flush on shutdown / `export --flush` | integration | OBS-F07, F08 |
| T-07 `stats --remote` vs canned `_search` response + local fallback | integration | OBS-F09 |
| T-08 `clean` auto-flush then delete; warns on unreachable | integration | OBS-F10 |
| T-09 `doctor` reachability/auth report | integration | OBS-F11 |
| T-10 default build has no OTLP deps; disabled config emits nothing | build/unit | OBS-N01, N05 |
| T-11 sim mission with telemetry → mock asserts every event shipped | sim | OBS-F01, F07, OBS-N03 |
| T-12 example alert/dashboard JSON validate + import-shape check | unit | OBS-F12 |
| T-13 config rejects/ignores auth keys; auth read only from env | unit | OBS-N04 |

## 12. Module layout

```
src/telemetry/
  mod.rs      — export_tick(): drain + push + checkpoint; shutdown flush
  otlp.rs     — event→LogRecord, stats→Metrics, severity map (pure, no I/O)
  client.rs   — ureq POST logs/metrics/_search + Basic auth (only network unit)
  config.rs   — TelemetryConfig (or extend src/config.rs)
```
One call site in `herd.rs` (the tick); new CLI verbs in `main.rs`; example
OpenObserve JSON under `docs/observability/`. Each unit answers cleanly: what it
does, how you use it, what it depends on — and tests in isolation
(single-responsibility, do-one-thing-well).

## 13. Open risks

- **OTLP JSON drift.** We hand-roll the encoding; if OpenObserve tightens
  validation the payload shape may need adjustment. Mitigation: T-05 against a
  real OpenObserve in CI when available; keep serialization in one module.
- **Metrics cadence.** Pushing a full snapshot every tick may be chattier than
  needed; if noticed, add a metrics-interval throttle (config). Not premature-
  optimized now (measure first).
- **`_search` time units.** OpenObserve expects microsecond timestamps; the
  `stats --remote` query builder must convert. Covered by T-07.
