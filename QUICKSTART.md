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

> **There is also a desktop app.** Everything below can be done from a GUI — the
> Command Deck composes and deploys a squad, answers clarification questions, and
> fires supervisor orders. It needs **Node ≥ 20** and
> `cargo install tauri-cli --version "^2"`, then:
>
> ```bash
> cd gui/src-tauri && cargo tauri dev
> ```
>
> Pick a workspace in the gate; it renders persisted state even with no drover
> process running. See the GUI section of `README.md` for what each view does.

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

## 8. The backlog — queue work and walk away

A goal dies with the mission; `.drover/backlog.yml` doesn't. It's an ordered list
of work items that survives `drover clean`, and the herd pulls the next one on its
own the moment the orchestrator declares the current one done.

```bash
drover backlog add "Add rate limiting" --body "token bucket, 100 rps, tests"
drover backlog add "Ship the migration" --file plan.md --mode create
cat plan.md | drover backlog add "Refactor the store" --file -
drover backlog list                                   # the queue, in order
drover backlog show b-7fk2xq                          # the full plan body
drover backlog status                                 # mode + source, active item, counts
```

Then just start the herd — `drover up` with **no** `--goal`. On the next tick the
first item goes active, the orchestrator is briefed with its plan, and when it runs
`drover goal done "…"` the next item starts. Come back later to
`drover backlog list` and read the results.

| Verb | Does |
|---|---|
| `backlog add "<title>" [--body <t>\|--file <p>] [--mode plan\|create] [--as <agent>]` | queue an item (`--file -` reads stdin; no flag = body is the title) |
| `backlog list [--all] [--json]` | the queue; `--all` includes done, `--json` is one object per line |
| `backlog show <id>` | the full body, plus the result once done |
| `backlog rm <id>` · `backlog move <id> <pos>` | delete · reorder (order **is** the priority) |
| `backlog hold <id>` · `backlog resume <id>` | park an item · put it back in the queue |
| `backlog release <id>` | un-stick an item whose goal was retargeted by hand |
| `backlog next` | settle the active item and start exactly one more (works in any mode) |
| `backlog status` | effective mode + where it came from, active item, counts |
| `backlog mode auto\|manual [--project]` | this herd (run override) or this project (`drover.yml`) |

Deliberate mode, for work that produces something you want to eyeball:

```bash
drover backlog mode manual --project   # nothing starts on its own
drover backlog next                    # you advance the queue, one item at a time
```

The run override (`drover backlog mode …` without `--project`) beats the project
setting and lives in the herd DB — set it back explicitly with
`drover backlog mode auto`, or drop it entirely with `drover clean`. There is no
separate "unset" verb.

Two rules worth knowing:

- **A hand-typed goal always wins.** `drover plan|create` is never overwritten by
  the backlog, and an item whose goal you retargeted mid-flight is neither
  completed nor skipped — `drover backlog status` still shows it `active` with
  nothing advancing behind it, the herder says so once in its log, and
  `drover backlog release <id>` puts it back in the queue.
- **Agent-added items land `held`.** `drover backlog add … --as orchestrator`
  captures the plan but will not start itself; you promote it with
  `drover backlog resume <id>`.

### The orchestrator can ask you things

```bash
drover inbox                        # questions waiting for you
drover reply 412 "behind a flag"    # threaded answer, delivered on its next receive
```

The agent side is `drover ask "<question>" --as <agent> --default "<value>"`, and
it **blocks** — it returns when you reply, or falls back to the default after
`policy.ask_timeout_s` (300s). Both halves land in the event log, so `drover tail
--follow` shows the whole exchange.

v0.19.0 made `drover ask` *say* wait instead of "keep working"; the first live run
then showed an orchestrator publish a whole plan between asking and being
answered, so it now waits rather than advising it. `--default` is required for
that reason — a block with no way out is what held that run four hours past its
ceiling. `--no-wait` opts out for scripts and one-way notifications.

**When the asker is gone.** An answer is only ever stamped if it can be delivered,
so a question whose asker has left cannot be answered — `drover inbox` marks it
`⚠ no longer active`, and the fix is usually to bring the agent back (`drover up`,
or `drover join <asker>`), which makes the question answerable again. If you would
rather retire it:

```bash
drover reply 412 --close "shipped without it"   # closes it; delivers NO answer
```

`--close` stamps the question closed and records your reason in the chronicle. It
never claims an answer was delivered. If the asker is still alive it is told the
question was closed without one, so it stops waiting.

Full reference: `docs/backlog.md`.

## 9. Customize

| File | Controls |
|---|---|
| `.drover/drover.yml` | default host & team, herder policy (stale/nudge/restart timing) |
| `.drover/backlog.yml` | the work queue — items, order, status (`drover backlog …`) |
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

## 10. Troubleshooting

| Symptom | Fix |
|---|---|
| "X is already running in herdr" | attach with `herdr`, or relaunch with `drover up --fresh` |
| herdr server won't boot | check `~/.config/herdr/herdr-server.log`; `herdr status` |
| "Session replaced" in an agent pane | another terminal took that id — rejoin as `<id>-2` |
| agent ignores everything | select it in the dash, press `n`; the drover escalates to respawn on its own |
| stop the herd | `drover down` — closes every pane, keeps every byte of state; `drover up` resumes |
| start over completely | `drover down`, then `drover clean` (wipes DB + sessions; roles/teams/loadouts survive) |
| `clean` refuses: "agent pane(s) still running" | that is the point — run `drover down` first, or `drover clean --orphan-panes` to wipe anyway and leave them running |
| `up` fails instantly: "`drover` is not on PATH" | preflight caught it before spawning — `cargo install --path .` (without it every agent burns its 120 s join deadline) |
| `up` exits non-zero: "no agent joined" | the herd is not live; read the panes, then `drover down` before retrying |
| an agent is idle and its task looks ready | it should have been messaged — `drover doctor --herd`, then `drover task show <id>`; since v0.19.0 a pinned assignee is told when its task readies, is cancelled, or is reassigned |
| `reply` refuses: "no answer can be delivered" | the asker left — bring it back (`drover up` / `drover join <asker>`), or `drover reply <id> --close "<reason>"` to retire the question |
| `doctor --herd` warns about a stranded question | nobody is waiting on it any more; answer it if the asker rejoined, otherwise `--close` it |
| herd idle with items still queued | `drover backlog status` — `manual` mode waits for `drover backlog next` |
| an item stuck `active`, nothing advances | you retargeted the goal by hand; `drover backlog release <id>` requeues it |
| slash command outdated | `drover setup` (also auto-refreshed by `drover up`) |

Full lifecycle reference (`up` → `down` → `up` → `clean`, and what each one
keeps): `docs/lifecycle.md`.

## 11. Cheat sheet

```
drover up --goal "…"        launch everything        drover dash        mission control
herdr                       attach to the panes      :  then sh ag      palette: show agents
a                           armory (loadouts)        drover stats       how fast are we
drover goal done "…"        declare victory          drover down        stop the herd
drover clean                hard reset (after down)
drover backlog add "…"      queue work               drover backlog next   advance one item
drover inbox                questions for you        drover backlog status mode + active item
```
