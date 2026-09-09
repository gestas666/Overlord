# ⚡ drover - overlord

**Herd a team of AI CLI agents at full gallop.**

![The Command Deck — the live herd, each agent's action rail, and the chronicle](assets/screens/deck-command.jpg)

<sub>The Command Deck: seven agents on one objective, per-unit orders (RALLY / REQUEUE /
ABORT / RE-ARM / RECALL), and a live chronicle. Every label maps 1:1 to a real `drover`
verb — nothing on screen is hand-authored.</sub>

drover is a high-speed multi-agent orchestrator in a single Rust binary. It spawns a
team of AI CLI agents (Claude Code, Gemini CLI, Codex, OpenCode) inside
[herdr](https://herdr.dev) — booting the herdr server itself if it's down —
coordinates them through one SQLite file, supervises them like a real herder —
nudging the stalled, restarting the dead, requeuing abandoned work — and shows you
everything on a live mission-control dashboard with an IOS-style command palette
and a per-class loadout armory.

```
╭──────────────────────────────────────────────────────────────────────────────────────╮
│ ⚡ DROVER  GOAL Build the demo API                                  ⏱ 4m 12s  ⚡6ms  ◩ 4│
╰──────────────────────────────────────────────────────────────────────────────────────╯
╭ HERD ──────────────╮╭ TASKS ──────────────────────────────╮╭ LIVE FEED ─────────────────────╮
│● orchestrator      ││QUEUED 1   CLAIMED 2  REVIEW 1  DONE 4││12:01:03 ▶ orchestrator→worker-1│
│   t-9fk2xq api spec││                                      ││12:01:07 ⚡ drover→worker-2      │
│   seen 3s · 0✓     ││ !x2c auth  9fk api   k3j docs  ✓ ✓ ✓ ││12:01:09   worker-1→orchestrator│
│● worker-1  worker  ││    └ w-1      └ w-2                  ││12:01:11   reviewer→orchestrator│
│   t-x2cave auth    ││                                      ││…                               │
│   seen 1s · 2✓     ││                                      ││                                │
╰────────────────────╯╰──────────────────────────────────────╯╰────────────────────────────────╯
╭ FLOW /2min ────────╮╭ DROVER LOG ──────────────────────────────────────────────────────╮
│  ▂▃▅▂▇▆▃▂▁▂▅▇█▅▃▂  ││12:01:07 %DROVER-5-NUDGE: nudged worker-2 (silent 2m, nudge #1)   │
╰────────────────────╯╰──────────────────────────────────────────────────────────────────╯
  ⠹ HERDING  : cmd  a armory  tab select  n nudge  p pause  j/k scroll  ? help  q quit
```

## Why

[squad](https://github.com/mco-org/squad) proved that multi-agent coordination needs
nothing more than a SQLite file and one-shot CLI commands — no daemon, no protocol
server. drover keeps that soul and fixes what squad leaves on the table:

| | squad | drover |
|---|---|---|
| message wake latency | ~250 ms avg (500 ms poll) | **4–19 ms** (25 ms `data_version` checks) |
| supervision | prompt conventions only | **real herder**: nudge → restart → requeue |
| launch | 756-line bash+ruby script | **`drover up`** — one command, native |
| visibility | `squad pending` by hand | **live TUI dashboard** + event stream |
| review flow | freeform messages | **first-class**: claim → done → pass/fail, attempts tracked |
| timestamps | seconds | milliseconds (delivery latency is measured, not vibes) |
| pane host | tmux only | **herdr** (herdr.dev), server auto-boot — tmux kept only as `--host tmux` legacy |
| per-agent config | one runtime per team | **class loadouts**: runtime, model, perks, MCP gear |

## Quick start

> Full walkthrough with keys, palette examples, and troubleshooting:
> **[QUICKSTART.md](QUICKSTART.md)**

```bash
# 1. Build and install (agents shell bare `drover`, so it must be on PATH —
#    `drover up` checks this before it spawns anything)
cargo install --path .

# 2. In your project directory: spawn the whole herd
drover up --goal "add JWT auth with tests to this API"

# 3. When you're done for the day: stop it. State is kept; `up` resumes.
drover down
```

That's it. `drover up`:

1. initializes `.drover/` and installs the `/drover` slash command for every AI CLI on your machine
2. boots the herdr server if it isn't running, then spawns herdr panes —
   dashboard + orchestrator + 2 workers + reviewer — each armed with its class loadout
3. injects `/drover <role>` into each pane; agents self-register and read their role
4. briefs the orchestrator with your goal
5. run `herdr` to attach to the live herd

Before any of that it runs a **preflight** — `drover` on PATH at the matching
version, every runtime CLI the roster needs, a reachable pane host — and refuses
in under a second rather than spending the 120 s join deadline per agent finding
out. The closing banner counts the agents that actually **joined**, and `up`
exits non-zero when none did.

**`drover down`** is the off switch: it closes every pane the herd owns and
leaves every byte of state intact, releasing any task still claimed. `drover up`
picks the mission back up. `drover clean` is the *wipe*, and it now refuses to
run over a live herd instead of silently orphaning it. Full lifecycle:
**[docs/lifecycle.md](docs/lifecycle.md)**.

The orchestrator decomposes the goal, assigns tasks, workers claim and build, the
reviewer signs off, and the drover supervises everyone. When the goal completes,
you get the banner.

### Watch and steer

```bash
drover dash          # mission control (embeds the supervisor)
drover herd          # headless supervision, if you prefer logs
drover tail --follow # raw event stream
drover stats         # velocity, leaderboard, delivery latency
drover nudge worker-2 "status?"   # manual cattle prod
drover doctor        # diagnose the machine (works before `drover init`, too)
drover down          # stop the herd; state is kept
```

### The command palette (`:` in the dash)

Press `:` and you're at a Cisco-IOS-style exec line — `drover#`. Tab completes,
`?` lists what can come next (with live agent ids, open task ids, classes),
unique prefixes execute, Up/Down walk history, and errors speak fluent IOS
(`% Ambiguous command.`).

```
drover# sh ag                      → show agents
drover# task c worker-1 fix auth   → task create
drover# send @all rebase on main
drover# goal done shipped it
drover# armory worker              → jump straight to the armory
```

### The armory (`a` in the dash)

Every role is a **class**, and every class carries a **loadout** — like an
action-RPG character screen for your agents:

- **RUNTIME** — which AI CLI this class runs on (cycle through installed ones)
- **MODEL** — opus / sonnet / haiku / inherit
- **DOCTRINE** — which role prompt briefs it on join
- **PERKS** — standing directives delivered verbatim with the role briefing
  ("Ship with tests, always")
- **GEAR** — MCP servers from your `~/.claude.json`, wired into the CLI at
  spawn via a generated `--mcp-config`
- **SUBAGENTS** — Claude Code subagents from `.claude/agents/` plus a bundled
  set, wired into the `claude` spawn via `--agents` (session-only — nothing is
  written to the worktree); claude-only, other runtimes skip with a warning.
  Orchestrator and researcher ship sensible defaults (`code-architect`,
  `web-researcher`); other classes start empty.

Classes level up as they complete missions; pass rate is tracked per class.
`s` saves to `.drover/loadouts/<class>.yml` — the next spawn or respawn arms
with it. Same controls from the CLI: `drover loadout list|show|set|perk-add|gear-add|subagent-add|subagent-rm|subagents`.

## Goal modes

Once a goal is set, the herd runs to completion — there's no approval gate to click
through. Three ways to set one by hand — and a fourth, the backlog, which sets one
for you (below):

- **`drover plan "<goal>"`** — the orchestrator roadmaps *every* task before dispatching
  any of them.
- **`drover create "<goal>"`** — the orchestrator decomposes and dispatches as it goes,
  one task at a time.
- **`drover prompt "<text>"`** — a scoped directive to the already-running orchestrator:
  exactly the task(s) this needs, no goal-scale replanning.

`drover goal` shows the goal **and** which mode it's running in.

## The backlog (P4a)

A goal dies with the mission. A **backlog** doesn't: `.drover/backlog.yml` is an
ordered, hand-editable list of work items that outlives any single mission and
survives `drover clean`. When the orchestrator declares the active item complete
with `drover goal done "<summary>"`, the herder settles it — recording that
summary as the item's `result` — and briefs the next pending item, with no human
action. The herd is never idle just because you're asleep.

```bash
drover backlog add "Wire the review→stdin loop" --file plan.md   # --body <text>; --file - reads stdin
drover backlog list                  # the queue in order (done hidden; --all shows it, --json is JSONL)
drover backlog show b-7fk2xq         # the full plan body, and the result once it's done
drover backlog move b-7fk2xq 0       # order in the file IS the priority
drover backlog hold|resume b-7fk2xq  # park an item / put it back in the queue
drover backlog next                  # settle the active item and start exactly one more
drover backlog status                # effective mode + where it came from, active item, counts
drover backlog mode manual [--project]
```

- **The title becomes the goal; the body becomes the brief.** The dash header and
  the GUI objective bar stay one line long no matter how big the plan is, and the
  brief carries the item id plus a `drover backlog show <id>` pointer — the route
  back to the plan for an orchestrator that has lost it from its own context
  mid-mission. (After a *respawn* the pointer comes from `drover join` instead,
  which prints it under `GOAL:` — but **only while that item still owns the live
  goal**; otherwise `join` says which of the other states it is in, and offers no
  pointer to a body that is not your work.)
- **Two steering modes.** `auto` (default) advances on the herder tick; `manual`
  advances only on `drover backlog next`. Resolution is `drover backlog mode`
  (this herd) → `backlog.mode` in `.drover/drover.yml` (this project) → `auto`,
  re-read every tick — a mode change needs no restart. The run override lives in
  the DB, so `drover clean` drops it; there is no separate "unset" verb.
- **The backlog never touches a goal it did not set, in either direction.** A
  hand-typed `drover plan|create` is left alone; and an item whose goal you
  retargeted mid-flight is neither settled nor skipped nor given someone else's
  summary — the pass says so, and `drover backlog release <id>` returns it to the
  queue.
- **Agents may queue work, but not start it.** `drover backlog add … --as <agent>`
  lands the item **`held`**, not `pending` — captured and visible, promoted only
  by your own `drover backlog resume <id>`. `--as` is self-declared, not
  authenticated: an honest default, not a security boundary.
- **`drover clean` leaves it alone**, and `drover up` re-briefs whatever was
  active when you tidied up.
- **A workspace with no `backlog.yml` behaves exactly as before** — absent file =
  empty backlog = no-op pass.

Full reference: [`docs/backlog.md`](docs/backlog.md).

### Asking you a question

The orchestrator can now reach *you*, not just the other way round:

```bash
drover ask "flag it, or block release?" --as orchestrator --default "behind a flag"
drover inbox                       # unanswered questions addressed to the drover
drover reply 412 "behind a flag"   # threaded back to the asker, marks it answered
```

**`drover ask` blocks.** It returns when you answer, or falls back to its
`--default` after `policy.ask_timeout_s` (300s) — so an agent cannot outrun its
own question, and an unanswered one cannot hold the herd indefinitely. Pass
`--no-wait` for fire-and-forget; then the answer may arrive after the work it
should have shaped, which is exactly what the first live run measured.

All three outcomes log events (`question_asked` / `question_answered` /
`question_defaulted`), so a question shows up in `drover tail` and in the GUI
chronicle with no extra wiring — and a decision a timer made is never recorded as
one a person made. Only the asker blocks on an unanswered question — the rest of
the herd keeps working.

## The hard spend ceiling

```bash
drover up --team dev --deadline 45m   # this run stops at 45 minutes, watched or not
```

Off by default. Set `policy.max_runtime_s` in `.drover/drover.yml` to arm it for
every run, or pass `--deadline` per run (`--deadline 0` disarms a configured
one). When the ceiling is reached the supervisor archives the crew and closes
the panes itself, and logs a red `HARD STOP` row saying why.

```bash
drover deadline            # is this run bounded, and for how much longer?
drover deadline 45m        # arm or re-arm it on a herd already running
drover deadline --clear    # remove it
```

`up` is not the only writer any more, and — more to the point — the ceiling can
now be **read**. It shipped with no reader at all, living in a row that appeared
in no snapshot, no dash and no `doctor`; the first live run that used it needed
extending, and the only way was to edit the database by hand. A limit nobody can
see is a limit nobody can trust. Arming, re-arming and clearing all land in the
chronicle as `CEILING`, because extending a spend limit is a decision worth
finding later.

It exists because the first real four-agent run agreed a 45-minute ceiling and
ran about five hours. Nothing malfunctioned — a blocking question went
unanswered overnight, and the only thing enforcing the ceiling was a person who
was asleep. **A limit that lives in someone's attention is not a limit.**

## The task lifecycle

```
create ──▶ queued ──claim──▶ claimed ──done──▶ review ──pass──▶ done ✓
              ▲                                   │
              └────────── fail (attempts++) ──────┘
```

- Claims carry a **15-minute lease** — abandoned work requeues automatically.
- A **fail** bounces the task back to the worker with the reviewer's reasons attached.
- Every transition is an event; the dashboard and `drover tail` see everything live.

## Git isolation

Every writing agent (`worker`, `coder`) gets its own git worktree on its own branch
`drover/<agent-id>` under `.drover/worktrees/<id>` the moment it spawns; non-writing
roles (`orchestrator`, `reviewer`, `researcher`) stay in the shared root tree. The
orchestrator is the **sole integrator** — on a passed task it rebases *inside* the
agent's worktree, then fast-forwards `main`:

```bash
git -C .drover/worktrees/<id> rebase main
git checkout main
git merge --ff-only drover/<id>
```

Configure it under the `git:` block in `.drover/drover.yml`:

- `isolation` — `auto` (default: isolate whenever the workspace is a git repo) or `off`
- `integration` — `rebase` (default) or `merge` (`--no-ff`)
- `prune_on_pass` — prune the worktree + branch right after the task passes (default `false`)

`drover up --no-isolation` skips worktrees for that run. `drover clean --force` prunes
worktrees for good — `clean` alone is safe by default and leaves any worktree with
uncommitted work in place. `drover doctor` prints the runtime capability table (which
CLIs are installed, whether each supports `--model` / MCP) alongside isolation status.

## The herder

Every few seconds the drover checks the herd:

- **Silent > 2 min** → nudge: a message in the agent's inbox *and* text injected
  straight into its pane (`herdr pane run` / tmux `paste-buffer`+Enter).
- **Two nudges ignored + pane dead** → respawn the pane, re-join the agent under
  the same ID; unread work survives.
- **Lease expired** → requeue the task and tell the orchestrator.
- **Everything settled** → remind the orchestrator to declare `drover goal done`.

All of it lands in the event log as `%DROVER-…` lines. Pause it any time with `p`.

Beyond the automatic loop you can respawn on demand: **`drover respawn <agent>`**
re-arms one pane (or **`drover respawn --class <class>`** every live agent of a
class) with the current loadout. And **`drover up --fresh`** now restarts the
roster that actually launched (`META_TEAM`) rather than `config.team` when no
`--team` is given — a fresh restart restarts the *running* herd.

## Agent-facing commands

Agents need nothing installed beyond the `drover` binary — every command is a
one-shot process against `.drover/herd.db` (SQLite WAL):

```bash
drover join worker-1 --role worker    # register + print role instructions
drover receive worker-1 --wait        # block until work arrives (~12ms wake)
drover task claim worker-1 t-9fk2xq
drover task done worker-1 t-9fk2xq --summary "shipped, tests green"
drover task pass reviewer t-9fk2xq --note "verified"
drover send worker-1 orchestrator "BLOCKED: need the API schema"
drover send orchestrator @all "rebase on main"
drover ask "which auth scheme?" --as orchestrator --default "OIDC"   # blocks until you answer
drover backlog add "Compiler: dep extraction" --file plan.md --as orchestrator   # queues it HELD
```

That block is an illustrative sample, hand-maintained, and it is **not** the
source of truth for who may run what — it names 8 of the 24 agent-facing paths.
Since v0.17.0 the inventory in `src/verbs.rs` is: it classifies all 79 shipped
verb paths as namespace / operator-only / agent-facing, and `gate.sh` fails if an
agent-facing verb is not named in the doctrine of every role meant to run it.
Full reference: [`docs/doctrine.md`](docs/doctrine.md).

`drover <anything>` joins as that role: `drover cto` gets you a CTO agent.

`drover join` prints the goal — and, when the active backlog item is the one
that set that goal, its id and a `drover backlog show <id>` pointer beneath it.
That is the recovery route after a respawn: the drover re-injects the join
command but never re-briefs, so an orchestrator that came back from the dead
finds its plan through `join`, not through a second briefing message it will
never receive.

The pointer is offered only while the item owns the live goal, because it is the
*only* thing a respawned orchestrator reads: an item stamped for a goal that has
since been replaced, an item left standing after `drover clean` wiped the goal,
and an item whose goal you have already closed with `drover goal done` each get a
line saying which of those it is — and no `backlog show` pointer to a body that
is not your work.

A completed goal is called out on its own line too, backlog or no backlog.
`drover goal done` records the mission complete but leaves the goal text in
place, so `join` keeps printing it; without that line a respawned orchestrator
would read the last mission's goal as its assignment and do it again.

## Customize the herd

- **Main config** — `.drover/drover.yml`: default host, default team, and the
  herder's supervision policy (stale threshold, nudge cooldown, restart rules).
- **Backlog** — `.drover/backlog.yml`: the ordered work queue (`drover backlog …`,
  or edit it by hand), plus the `backlog:` block in `drover.yml` — `mode: auto`
  or `manual`.
- **Loadouts** — `.drover/loadouts/<class>.yml`: per-class runtime, model,
  doctrine, perks, MCP gear, and subagents. Edit in the armory (`a`), via
  `drover loadout …`, or by hand.
- **Roles** — five builtins: `orchestrator`, `worker`, `coder`, `reviewer`, `researcher`
  (legacy `manager` / `inspector` still work everywhere as aliases for
  `orchestrator` / `reviewer`). Edit `.drover/roles/<role>.md` (created on init, yours
  to rewrite) — new file = new role: `.drover/roles/researcher.md` +
  `drover join r1 --role researcher`.
- **Teams** — builtin presets: `dev` (orchestrator + worker-1 + worker-2 + reviewer),
  `duo` (orchestrator + worker-1), `full` (`dev` + researcher). Edit
  `.drover/teams/<name>.yaml` (or `.yml` — both are listed and both load) — agent
  ids, roles, per-agent runtime (a team-level override beats the class loadout's).
- **Workers** — `drover up --workers 4` overrides the count.
- **Goal** — `drover goal set|show|done`.
- **Personas** — display identity per role (name + image): Overlord (orchestrator),
  Worker, Coder, Reviewer, Researcher, plus a staged Security placeholder. Override in
  `.drover/personas.yml`; images live in `assets/personas/`.

```yaml
# .drover/teams/dev.yaml
name: dev
runtime:
  command: claude
  args: ["--dangerously-skip-permissions"]
agents:
  - id: orchestrator
    role: orchestrator
  - id: worker-1
    role: worker
  - id: reviewer
    role: reviewer
    runtime:
      command: codex
      args: []
```

## Architecture

```
                 ┌────────────────────────────────────────────┐
                 │              .drover/herd.db               │
                 │   SQLite WAL — agents · messages · tasks   │
                 │              · events · meta               │
                 └───────▲──────────▲──────────▲──────────────┘
       one-shot writes   │          │          │   25ms data_version polls
                 ┌───────┴──┐  ┌────┴────┐  ┌──┴────────────────┐
                 │ agent CLIs│  │ drover  │  │   drover dash     │
                 │ join/send │  │  herd   │  │  (TUI + herder)   │
                 │ recv/task │  │(headless│  └──▲────────────────┘
                 └───────▲───┘  │ herder) │     │ inject/nudge/respawn
                         │      └────▲────┘     │
                 ┌───────┴───────────┴──────────┴───┐
                 │        pane host (trait)          │
                 │  herdr (herdr.dev socket CLI,     │
                 │         server auto-boot)         │
                 │  tmux  (legacy --host tmux only)  │
                 └───────────────────────────────────┘
```

Design notes:

- **No daemon.** Agent commands are one-shot; the dashboard/herder is just another
  process on the same DB. Kill anything, restart it, nothing is lost.
- **`PRAGMA data_version`** is the speed trick: a sub-microsecond in-memory check
  that flips when another connection commits. `receive --wait` and the TUI poll it
  every 25 ms and only touch tables when it moves.
- **Events are the spine.** Every mutation logs to the `events` table in the same
  transaction — the dashboard ticker, sparkline, `tail --follow`, and stats all
  derive from it.
- **Millisecond read receipts.** `messages.read_at - created_at` = real delivery
  latency, shown in the header.

## Observability (P2)

drover can export its event log to an OTLP-compatible backend (OpenObserve) for
alerts and dashboards — off by default. Full docs: **[docs/observability/README.md](docs/observability/README.md)**.

- `drover stats --remote` — query the configured OpenObserve stream for aggregate
  stats (`--since`), instead of the local SQLite events table.
- `drover export [--flush]` — drain the local events backlog to the OTLP endpoint
  on demand (also runs automatically each herder tick, and before `drover clean`).
- `drover doctor` — prints a telemetry line: enabled/disabled, endpoint
  reachability, and whether env credentials are present.
- `telemetry:` block in `.drover/drover.yml` — `enabled` (default `false`),
  `endpoint`, `org`, `stream`, `batch_size`. Auth is env-only
  (`DROVER_OTLP_USER`/`DROVER_OTLP_PASSWORD`, or `ZO_ROOT_USER_*`), never stored
  in the config file.

## GUI (P3a — the arena)

drover-gui is a Tauri v2 desktop app over any drover workspace: a cinematic view
that **reads** `.drover/herd.db` read-only and — with the P3c Command Deck —
**acts** on the herd through an allow-listed set of supervisor verbs. Four views:

- **ARENA** — a hero-select roster grouped into squads, a splash + lower-third
  for the selected agent, the objective header with match progress + OPS TEMPO,
  and a CHRONICLE kill-feed you can toggle to an OBJECTIVE-BOARD, plus a live
  loadout preview.
- **ARMORY** — a full character sheet for the selected agent: level plate + XP,
  equipped build, doctrine ultimate, passive runes, MCP gear, summons, combat
  stats, and the engine roster (re-arm is ghosted — the GUI never writes).
- **HUD** (P3b — the live flow-graph, key `3`) — a fixed squad-card grid
  (COMMAND / OPERATIVES / RECON) with an SVG track/particle overlay: one routed
  path per real message/assignment edge, ambient dots on message tracks, and a
  one-shot burst on each live event that flashes the target card. A side panel
  toggles between an overview (SYSTEM ALERTS danger-first, HERD PULSE, CHRONICLE)
  and a per-agent inspector (current task, loadout, comms); click a card or alert
  to inspect, `Esc` to return. `prefers-reduced-motion` freezes all particles
  (the tracks still draw), and an empty workspace shows an honest empty state.
  The visual source of truth is the approved mockup `gui/design/hud-flow.html`;
  every value on screen is DTO-derived (no fabricated topology).
- **Command Deck** (P3c — the write-capable console, key `4`) — the GUI now
  *acts*. **Compose** builds a 2/4/6/8 squad (pick roles, name it, set an
  objective + PLAN/CREATE) and DEPLOYs a real herd; **Command** is a live
  agent-card grid with per-unit action rails (RALLY / RE-ARM / REQUEUE / ABORT /
  RECALL) and a herd-wide mission-control bar. Every gamified label maps 1:1 to a
  real `drover` verb and surfaces it; an irreversible order routes through a
  confirm modal that names the exact consequence + command, and a session **Order
  Ledger** records each order + outcome. The **loadout editor** (RE-ARM) edits the
  six real fields with live `cli_caps` gating (gear/subagents claude-only; model
  off for runtimes with no `--model` flag), an atomic apply-on-next-spawn save,
  and a guarded RE-ARM NOW. Source of truth: `gui/design/deck.html`.

![Compose — build a squad, name it, set an objective, and deploy a real herd](assets/screens/deck-compose.jpg)

<sub>**Compose.** Pick roles into a 2/4/6/8 grid, name the team, set the objective, choose
PLAN or CREATE — and DEPLOY runs the chain shown on the button, in that order: write the team
file, record the goal (`drover plan|create`), then launch (`drover up --team …`). The goal goes
first because `up` briefs the orchestrator the moment it joins, and a brief composed before the
goal exists tells a herd that has a mission to go and ask for one. The squad you draft is
written to `.drover/teams/<name>.yaml`, so the CLI and the GUI are looking at the same file.</sub>

![An irreversible order routes through a confirm modal naming the exact consequence and command](assets/screens/deck-modal.jpg)

<sub>**No order lies about what it does.** An irreversible action names its consequence in
plain words — *"kills all 7 running panes … unmerged work in agent worktrees is lost"* — and
shows the exact command it is about to run. The gamified label is a skin over a real verb, never
a substitute for it.</sub>

**Honest gamification.** Every number is derived lib-side from the real herd:
level/XP from missions completed (a quadratic curve), model → rarity tier
(APEX/ELITE/SCOUT), presence → state from heartbeat thresholds. Nothing on
screen is hand-authored — the mockup's illustrative values are not reproduced.

**Write pathway (P3c).** Reads stay in-proc and read-only (`query_only=ON`, the
unchanged 25 ms watcher) — the observer never opens a writable/schema-migrating
DB handle. Deck actions that affect the herd or DB **shell out** to an
allow-listed set of token-free supervisor verbs (`goal set`/`goal done`, `plan`,
`create`, `prompt`, `nudge`, `respawn`, `task requeue`/`task cancel`,
`task block`/`task unblock`, `leave`, `up [--fresh]`) — never `send`/`receive`
or `task claim`/`done`/`pass`/`fail` —
while team + loadout files are authored through the crate's own in-proc writers
(`teams::save_team`, `loadout::save`). Worktree isolation and the
orchestrator-sole-integrator invariant stay intact.

Prerequisites: **Node ≥ 20** and `cargo install tauri-cli --version "^2"`.

```bash
cd gui/src-tauri && cargo tauri dev
```

Pick a workspace in the gate (recents are remembered); the arena renders the
persisted state even with no drover process running.

## Credits

- [mco-org/squad](https://github.com/mco-org/squad) (MIT) — the coordination model
  drover is forked from in spirit: SQLite bus, one-shot commands, role prompts,
  session-token displacement detection.
- [herdr](https://herdr.dev) — the terminal workspace manager drover drives its
  herd through.

MIT.
