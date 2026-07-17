# ⚡ drover — Quick Start Manual

Herd a team of AI CLI agents at full gallop, through [herdr](https://herdr.dev).
This is the 10-minute path from zero to a live, supervised multi-agent mission.

---

## 1. Prerequisites

| Need | Check | Get it |
|---|---|---|
| herdr (the pane host) — tested with v0.7.3 | `herdr --version` | https://herdr.dev |
| At least one AI CLI | `claude --version` (or gemini / codex / opencode) | their installers |
| Rust toolchain (to build) | `cargo --version` | https://rustup.rs |

> herdr's server does **not** need to be running — `drover up` boots it headless
> automatically.

## 2. Install

```bash
cd drover
cargo build --release
# put it on your PATH:
cp target/release/drover ~/.local/bin/
```

Optional sanity check:

```bash
drover setup      # installs the /drover slash command for every AI CLI found
drover doctor     # verifies slash templates + pane host
```

## 3. Your first herd (60 seconds)

```bash
cd ~/code/my-project
drover up --goal "add JWT auth with tests to this API"
```

What happens, in order (you'll see each step tick with millisecond timings):

1. `.drover/` is initialized — config, roles, teams, loadouts, and the `/drover`
   slash command for your AI CLIs
2. the herdr server is booted if it's down
3. panes spawn inside herdr: **dashboard + orchestrator + worker-1 + worker-2 + reviewer**,
   each armed with its class loadout
4. `/drover <role> <id>` is injected into each pane; agents self-register
5. the orchestrator is briefed with your goal and starts decomposing it into tasks

Then attach and watch:

```bash
herdr          # attach to the live herd (all panes)
# or just the dashboard from any terminal:
drover dash
```

Workers claim tasks, the reviewer signs off, the drover (supervisor) nudges anyone
who stalls. When the orchestrator declares the goal done you get the 🏁 banner.

## 4. The dashboard

`drover dash` — redraws at 30fps, re-queries only when the DB actually changes.

| Key | Does |
|---|---|
| `:` | **command palette** (IOS-style exec line) |
| `a` | **armory** (class loadouts) |
| `tab` / `shift-tab` | select agent |
| `n` | nudge the selected agent |
| `p` | pause / resume supervision |
| `j` / `k` | scroll the live feed |
| `?` | help overlay |
| `q` / `ctrl-c` | quit (the herd keeps running) |

## 5. The command palette (`:`)

A Cisco-IOS exec line: **Tab completes**, **`?` shows what can come next**
(with live agent ids, task ids, classes), and **unique prefixes execute**.

```
drover# sh ag                        show agents
drover# sh t                         show tasks
drover# send worker-1 focus on the login flow first
drover# send @all rebase on main
drover# task create worker-2 write integration tests
drover# task pass t-9fk2xq looks great
drover# nudge worker-1
drover# goal done shipped and reviewed
drover# armory worker                jump into the armory
drover# help                         every command
drover# exit                         close the palette
```

Type `?` at any point for candidates; errors speak IOS
(`% Ambiguous command.`, `% Incomplete command.`).

## 6. The armory (`a`)

Each role is a **class**; each class carries a **loadout** applied at spawn:

| Field | Meaning |
|---|---|
| RUNTIME | which AI CLI this class runs (cycle through installed ones) |
| MODEL | opus / sonnet / haiku / inherit — passed as `--model` |
| DOCTRINE | which role prompt briefs it on join |
| PERKS | standing directives, delivered verbatim in the join briefing |
| GEAR | MCP servers from `~/.claude.json`, wired in via a generated `--mcp-config` |

Controls: `←/→` switch class · `j/k` move rows · `⏎` cycle / equip / unequip ·
`s` save (**⚡ LOADOUT EQUIPPED**) · `esc` back. Classes level up with completed
missions; pass rate is tracked per class.

Same thing from the shell:

```bash
drover loadout list
drover loadout show worker
drover loadout set worker --model sonnet
drover loadout perk-add worker "Ship with tests, always"
drover loadout gear             # MCP servers available to equip
drover loadout gear-add worker playwright
```

Loadouts apply on the **next** spawn or respawn — restart with
`drover up --fresh` to re-arm everyone now.

## 7. Steering from any terminal

```bash
drover goal set "new mission"       # re-aim the herd
drover goal                          # where are we?
drover stats                         # velocity, leaderboard, delivery latency
drover agents                        # who's online
drover task list                     # the board
drover tail --follow                 # raw event stream
drover nudge worker-2 "status?"      # manual cattle prod
drover herd                          # headless supervision (no TUI)
```

The task lifecycle every agent follows:

```
create ──▶ queued ──claim──▶ claimed ──done──▶ review ──pass──▶ done ✓
              ▲                                   │
              └────────── fail (attempts++) ──────┘
```

Claims carry a 15-minute lease — abandoned work requeues automatically.

## 8. Customize

| File | Controls |
|---|---|
| `.drover/drover.yml` | default host & team, herder policy (stale/nudge/restart timing) |
| `.drover/loadouts/<class>.yml` | per-class runtime, model, doctrine, perks, gear |
| `.drover/teams/dev.yaml` | roster: agent ids, roles, per-agent runtime override |
| `.drover/roles/<role>.md` | the actual role prompts — yours to rewrite |

Quick variants:

```bash
drover up --team duo --goal "..."      # orchestrator + 1 worker
drover up --team full --goal "..."     # dev + researcher
drover up --workers 4 --goal "..."     # override worker count
drover up --host tmux ...              # legacy escape hatch (no herdr)
```

New role = new file: create `.drover/roles/researcher.md`, then
`drover join r1 --role researcher` — or just `drover cto` to improvise one.

## 9. Troubleshooting

| Symptom | Fix |
|---|---|
| "X is already running in herdr" | attach with `herdr`, or relaunch with `drover up --fresh` |
| herdr server won't boot | check `~/.config/herdr/herdr-server.log`; `herdr status` |
| "Session replaced" in an agent pane | another terminal took that id — rejoin as `<id>-2` |
| agent ignores everything | select it in the dash, press `n`; the drover escalates to respawn on its own |
| start over completely | `drover clean` (wipes DB + sessions; roles/teams/loadouts survive) |
| slash command outdated | `drover setup` (also auto-refreshed by `drover up`) |

## 10. Cheat sheet

```
drover up --goal "…"        launch everything        drover dash        mission control
herdr                       attach to the panes      :  then sh ag      palette: show agents
a                           armory (loadouts)        drover stats       how fast are we
drover goal done "…"        declare victory          drover clean       hard reset
```
