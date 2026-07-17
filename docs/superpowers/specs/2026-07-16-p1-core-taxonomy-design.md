# P1 — Core & Taxonomy: drover glue-and-polish, sub-project 1 of 4

- **Date:** 2026-07-16
- **Status:** Approved design, pending implementation plan
- **Owner:** Albert
- **Repo:** `agent-orchestrator/drover` (Rust, single crate)

## Context

drover is a high-speed multi-agent orchestrator (SQLite WAL bus, one-shot CLI
verbs, supervising herder, ratatui dash with IOS palette + armory) that drives
AI CLI agents through [herdr](https://herdr.dev) panes. The "Herdr platform"
requirements document (2026-07-16) was decomposed into four sub-projects:

- **P1 (this spec):** core & taxonomy — roles, git-expert orchestrator, goal
  modes, runtime catalog, prototype mining, repo hygiene.
- **P2:** observability spine — drover events → OTLP → OpenObserve, stats drill-down.
- **P3:** Tauri GUI — session restore, 2/4/6/8 grids, pane→role→loadout flow,
  glassmorphic UX, audio announcer, HUD.
- **P4:** herdr ecosystem adoption (see `docs/research/herdr-ecosystem-2026-07-16.md`).

Each sub-project gets its own spec → plan → implementation cycle.

## Decisions locked during brainstorming

1. **Naming:** the product stays **drover**; "herdr" is the third-party pane
   host (ogulcancelik/herdr, 17.2k★) we drive — collision confirmed real.
2. **Git depth:** doctrine + engine primitives (not doctrine-only, not a
   git-native task machine).
3. **Isolation invariant (hard requirement):** *agents never write over each
   other's work.* No two writing agents share a working tree; all integration
   flows through the orchestrator.
4. **Goal modes:** Plan / Create / Prompt as top-level verbs; **no approval
   gates** — once given, the herd runs to completion.
5. **Legacy fate:** after mining, prototypes are archived under `legacy/`,
   nothing deleted.
6. **Structure:** harden the lib/bin boundary inside the single crate
   (feature-gated `cli`/`tui`); full workspace split deferred until a consumer
   (P3) demands it.

## Non-goals (P1)

- No OTLP/OpenObserve export (P2). No GUI (P3). No herdr-plugin packaging (P4).
- No CI pipeline (deliberate; local `cargo test` + sim harness).
- No new task-machine states — queued/claimed/review/done/cancelled + leases stay.

---

## S1 — Role taxonomy, doctrines & personas

**Builtins:** `orchestrator`, `worker`, `coder`, `reviewer`, `researcher`
(`roles.rs::BUILTIN_ROLES`; prompts embedded from `src/roles/*.md`).
`manager` and `inspector` remain as silent join-aliases (normalized at
`drover join`, team load, and loadout resolution; one deprecation note in
output). Inspector becomes *reviewer* because it is the code-review role
(pass/fail verdicts) — condition in the requirements satisfied.
`worker` is the generalist — it can take coding, research, or review work as
assigned; `coder` takes coding tasks only.

**Doctrines** (rewritten role prompts):

- `orchestrator.md` — decomposes goals, assigns, tracks; **sole integrator**:
  on task pass it integrates the worker's branch (S2); branch discipline,
  conventional commits, never force-pushes shared refs, keeps main green;
  destructive git operations (force-push, reset --hard on shared branches,
  history rewrites) are never delegated and never performed on main.
- `reviewer.md` — reviews worker **branches/diffs**, not the shared tree;
  verdicts via `drover task pass|fail` with reasons; read-only by doctrine.
- `researcher.md` (new) — evidence gathering, docs/API reconnaissance; never
  writes code; delivers findings as task summaries and messages.
- `worker.md` — the generalist: takes whatever task type it's assigned
  (coding, research, review support); lives on its own branch/worktree (S2);
  commits early and often; `task done` ⇒ clean committed branch + summary.
- `coder.md` (new) — coding tasks only; same worktree/branch discipline as
  worker; bounces non-code tasks back to the orchestrator.

**Teams** (`teams.rs::default_team`): `dev` = orchestrator, worker-1, worker-2,
reviewer; `duo` = orchestrator, worker; **new `full`** = dev + researcher.
Default rosters stay worker-based (generalists); `coder` is roster-available
for custom teams and ad-hoc joins (`drover join c1 --role coder`). Loadout
`BUILTIN_CLASSES` mirrors the five roles; armory emblems updated.

**Personas** — new manifest `.drover/personas.yml` (created by
`init_workspace`, workspace-overridable), consumed by pane titles, join
banners, TUI header, and later by P3 (GUI cards + voice announcer):

```yaml
orchestrator: { name: Overlord,  image: assets/personas/overlord-2.jpg, voice: null }
reviewer:     { name: Reviewer,  image: assets/personas/reviewer.png, voice: null }
researcher:   { name: Researcher, image: assets/personas/researcher.png, voice: null }
worker:       { name: Worker,    image: assets/personas/worker.png, voice: null }   # generalist: coding, research, or review work as assigned
coder:        { name: Coder,     image: assets/personas/coder.png, voice: null }   # coding tasks only
security:     { name: Security,  image: assets/personas/security.png, voice: null }   # placeholder — future role, image staged, not in BUILTIN_ROLES yet
```

Overlord→orchestrator binding is fixed (requirement). The four unnamed images
in `~/Pictures/agent-images` are copied to `drover/assets/personas/` during
implementation — **done 2026-07-17**: Claude reviewed the images and assigned
hooded-recon → Researcher, clipboard-verdict → Reviewer, hands-on-operator →
Worker, heads-down-tablet → Coder (`assets/personas/<role>.png`; originals
untouched; swap anytime in the manifest).

## S2 — Git isolation engine

**Invariant:** when the workspace is a git repo, every *writing* agent
(worker and coder classes) gets its own worktree + branch at spawn/respawn:

```
git worktree add .drover/worktrees/<agent-id> -b drover/<agent-id>
```

- `herd.rs::up()` and `Herder::respawn()` provision worktrees; the pane spawns
  with `SpawnSpec.cwd` = the worktree. Orchestrator + reviewer + researcher
  panes stay in the root tree (no worktree; read-only or integrator).
- Reviewer reads worker/coder branches directly (worktrees share the object store).
- **Integration:** on `task pass`, orchestrator integrates per
  `drover.yml [git] integration: rebase | merge` (default `rebase`: rebase
  worker branch onto main, fast-forward merge). On `fail`, rework continues on
  the same branch. Doctrine carries the exact command sequences.
- **Store:** `AgentRecord` gains `branch` + `worktree` columns (additive
  SQLite migration in `Store::open`). Provisioning/integration log as
  `%DROVER-…` events.
- **Herder:** at respawn, verifies the worktree still exists; re-provisions if
  trashed.
- **Fallbacks:** non-git workspace or `drover up --no-isolation` → current
  shared-tree behavior + doctrine warning injected into worker briefings.
- **Cleanup:** `drover clean` prunes worktrees and *merged* branches
  (`--force` for unmerged); optional `git.prune_on_pass`.
- Config: `[git] isolation: auto|off`, `integration: rebase|merge`,
  `prune_on_pass: bool` in `.drover/drover.yml` (`config.rs`).

## S3 — Goal modes: Plan / Create / Prompt

Top-level verbs + palette commands; all usable at launch or mid-flight to
re-aim a live herd; **no approval gates**:

- `drover plan "…"` — briefing instructs the orchestrator to materialize the
  **complete roadmap as tasks first** (dependencies noted in task bodies),
  then dispatch and drive to completion. Observable signature: QUEUED fills
  before work begins.
- `drover create "…"` — decompose-and-dispatch as it goes (today's behavior;
  `up --goal` stays an alias).
- `drover prompt "…"` — scoped directive → exactly the needed task(s), runs
  until that work is done; no goal-scale re-decomposition.

Engine: goal meta gains `goal_mode` (meta key; `Store::set_goal` extended);
mode-specific orchestrator briefing in `herd.rs::up()` / goal verbs; events
log the mode; herder's goal-done reminder mentions it.

## S4 — Runtime catalog

`loadout.rs::KNOWN_RUNTIMES` grows to: `claude`, `codex`, `gemini`,
`opencode`, **`grok`, `agy` (Antigravity), `droid` (Factory), `pi`, `omp`,
`devin`** — binary names verified against Albert's PATH during implementation
(detection stays `installed_runtimes()` PATH scan; armory cycles installed).

- `cli_family()` gains per-family **model-flag mapping** (`--model` / `-m` /
  none); unknown family → model injection skipped, never guessed.
- MCP gear (`--mcp-config`) wired per family where supported, gracefully
  skipped where not.
- `drover doctor` reports detected runtimes + per-family capabilities.
- Team runtime overrides and loadout precedence unchanged.

## S5 — Prototype mining (+EV grafts)

From **orch-suite** (`src/orch_suite/`):

1. **Loop-breaker** (`policy`): herder fingerprints the stalled agent's pane
   tail (hash of `read_tail`) at nudge time; identical fingerprints across
   consecutive nudges ⇒ stop nudging, escalate (respawn or orchestrator
   alert). New fields in nudge bookkeeping; threshold in `PolicyConfig`.
2. **Digest** (digest-only context policy): `drover digest` (CLI + palette) —
   goal, mode, task counts by state, per-agent last activity/summary; sized
   for pasting into an agent context. Orchestrator doctrine references
   digests, never raw logs.
3. **Momentum nudges** (`watch`): herder taxonomy beyond "settled": all idle +
   QUEUED>0 ⇒ prod orchestrator to assign; only REVIEW left ⇒ prod reviewer.

Declared mined-out (→ `legacy/`): **mcp-task-orchestrator** (event journal +
staleness already shaped drover; template system noted as P3/P4 idea, no code
ports) and **thc-orchestrate** (IOS palette already ported).

## S6 — Structure & hygiene

- **lib/bin boundary:** engine modules exported via `lib.rs`; `main.rs`/clap
  behind `cli` feature, `tui/` behind `tui` feature (both default-on);
  ratatui/crossterm/clap feature-scoped. P3 later consumes
  `default-features = false`.
- **Workspace glue:** root `agent-orchestrator/README.md` declares drover the
  product, maps what was mined from where; `legacy/` receives orch-suite,
  thc-orchestrate, mcp-task-orchestrator (its `.git` moves intact); research
  reports live in `drover/docs/research/`.
- **drover repo:** `.gitignore` (`/target`, `.drover/`); baseline commit of
  current state, then P1 lands as conventional-commit slices; version →
  0.2.0; README/QUICKSTART rewritten for new taxonomy/verbs; `CHANGELOG.md`
  started. CI deliberately deferred.

## S7 — Testing & success criteria

- **Unit:** alias mapping; personas manifest load/override; goal-mode meta;
  per-family model flags; worktree/branch naming; loop-breaker fingerprints;
  digest formatting.
- **CLI integration** (`tests/cli.rs`): join-with-alias; plan-mode meta;
  digest output shape.
- **Sim harness → durable:** commit the fake-agent mission pattern as
  `drover/sim/` (previously ephemeral scratchpad). Extended scenario: fake
  workers commit files in their own worktrees; fake orchestrator integrates on
  pass. Asserts: main received the merges; no agent wrote outside its tree;
  full mission green in seconds.

**Definition of done:** `cargo test` green; sim mission green under new
taxonomy + isolation; `drover up` on a fresh git repo provisions
orchestrator/reviewer in root + isolated worker worktrees; docs accurate;
drover repo committed; legacy archived; root README present.

## Risks & mitigations

- **Agent CLIs mishandle cwd-in-worktree** → sim harness exercises the exact
  spawn path; `--no-isolation` escape hatch exists.
- **Rebase conflicts on integration** → doctrine instructs orchestrator to
  resolve or bounce back via `task fail` with conflict details; never
  force-push.
- **Alias drift** (old names in the wild) → aliases normalized at every entry
  point (join, teams, loadouts) with one canonical mapping function.
- **Runtime flag guesses break spawns** → unknown families get *no* injected
  flags; doctor surfaces what was detected.
