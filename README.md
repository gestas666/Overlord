# ⚡ drover

**Herd a team of AI CLI agents at full gallop.**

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
╭ HERD ──────────────╮╭ TASKS ──────────────────────────────╮╭ LIVE FEED ───────────────╮
│● manager   manager ││QUEUED 1   CLAIMED 2  REVIEW 1  DONE 4││12:01:03 ▶ manager→worker-1│
│   t-9fk2xq api spec││                                      ││12:01:07 ⚡ drover→worker-2 │
│   seen 3s · 0✓     ││ !x2c auth  9fk api   k3j docs  ✓ ✓ ✓ ││12:01:09   worker-1→manager│
│● worker-1  worker  ││    └ w-1      └ w-2                  ││12:01:11   inspector→manage│
│   t-x2cave auth    ││                                      ││…                          │
│   seen 1s · 2✓     ││                                      ││                           │
╰────────────────────╯╰──────────────────────────────────────╯╰──────────────────────────╯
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
# 1. Build
cargo build --release   # → target/release/drover, add it to PATH

# 2. In your project directory: spawn the whole herd
drover up --goal "add JWT auth with tests to this API"
```

That's it. `drover up`:

1. initializes `.drover/` and installs the `/drover` slash command for every AI CLI on your machine
2. boots the herdr server if it isn't running, then spawns herdr panes —
   dashboard + manager + 2 workers + inspector — each armed with its class loadout
3. injects `/drover <role>` into each pane; agents self-register and read their role
4. briefs the manager with your goal
5. run `herdr` to attach to the live herd

The manager decomposes the goal, assigns tasks, workers claim and build, the
inspector reviews, and the drover supervises everyone. When the goal completes,
you get the banner.

### Watch and steer

```bash
drover dash          # mission control (embeds the supervisor)
drover herd          # headless supervision, if you prefer logs
drover tail --follow # raw event stream
drover stats         # velocity, leaderboard, delivery latency
drover nudge worker-2 "status?"   # manual cattle prod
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

Classes level up as they complete missions; pass rate is tracked per class.
`s` saves to `.drover/loadouts/<class>.yml` — the next spawn or respawn arms
with it. Same controls from the CLI: `drover loadout list|show|set|perk-add|gear-add`.

## The task lifecycle

```
create ──▶ queued ──claim──▶ claimed ──done──▶ review ──pass──▶ done ✓
              ▲                                   │
              └────────── fail (attempts++) ──────┘
```

- Claims carry a **15-minute lease** — abandoned work requeues automatically.
- A **fail** bounces the task back to the worker with the reviewer's reasons attached.
- Every transition is an event; the dashboard and `drover tail` see everything live.

## The herder

Every few seconds the drover checks the herd:

- **Silent > 2 min** → nudge: a message in the agent's inbox *and* text injected
  straight into its pane (`herdr pane run` / tmux `paste-buffer`+Enter).
- **Two nudges ignored + pane dead** → respawn the pane, re-join the agent under
  the same ID; unread work survives.
- **Lease expired** → requeue the task and tell the manager.
- **Everything settled** → remind the manager to declare `drover goal done`.

All of it lands in the event log as `%DROVER-…` lines. Pause it any time with `p`.

## Agent-facing commands

Agents need nothing installed beyond the `drover` binary — every command is a
one-shot process against `.drover/herd.db` (SQLite WAL):

```bash
drover join worker-1 --role worker    # register + print role instructions
drover receive worker-1 --wait        # block until work arrives (~12ms wake)
drover task claim worker-1 t-9fk2xq
drover task done worker-1 t-9fk2xq --summary "shipped, tests green"
drover task pass inspector t-9fk2xq --note "verified"
drover send worker-1 manager "BLOCKED: need the API schema"
drover send manager @all "rebase on main"
```

`drover <anything>` joins as that role: `drover cto` gets you a CTO agent.

## Customize the herd

- **Main config** — `.drover/drover.yml`: default host, default team, and the
  herder's supervision policy (stale threshold, nudge cooldown, restart rules).
- **Loadouts** — `.drover/loadouts/<class>.yml`: per-class runtime, model,
  doctrine, perks, MCP gear. Edit in the armory (`a`), via
  `drover loadout …`, or by hand.
- **Roles** — edit `.drover/roles/<role>.md` (created on init, yours to rewrite).
  New file = new role: `.drover/roles/researcher.md` + `drover join r1 --role researcher`.
- **Teams** — edit `.drover/teams/dev.yaml`: agent ids, roles, per-agent runtime
  (a team-level runtime override beats the class loadout's).
- **Workers** — `drover up --workers 4` overrides the count.
- **Goal** — `drover goal set|show|done`.

```yaml
# .drover/teams/dev.yaml
name: dev
runtime:
  command: claude
  args: ["--dangerously-skip-permissions"]
agents:
  - id: manager
    role: manager
  - id: worker-1
    role: worker
  - id: inspector
    role: inspector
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

## Credits

- [mco-org/squad](https://github.com/mco-org/squad) (MIT) — the coordination model
  drover is forked from in spirit: SQLite bus, one-shot commands, role prompts,
  session-token displacement detection.
- [herdr](https://herdr.dev) — the terminal workspace manager drover drives its
  herd through.

MIT.
