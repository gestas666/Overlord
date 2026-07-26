# Lifecycle — `up` → `down` → `up` → `clean`

`drover up` spawns unattended AI agents that run with
`--dangerously-skip-permissions` on your money. Since v0.18.0 the three verbs
that bracket that fact are honest about it: `up` checks the environment before
it spawns and reports what actually joined, `down` stops the herd, and `clean`
refuses to wipe a herd that is still running.

| verb | panes | state (goal, backlog, tasks, messages, chronicle) |
|---|---|---|
| `drover up` | opens them | preserved — a non-`--fresh` `up` **resumes** |
| `drover down` | closes every one drover holds an id for | **untouched** |
| `drover up --fresh` | closes the old ones, then opens new | preserved |
| `drover clean` | closes **nothing** — refuses while any are alive | **wiped** (DB + sessions; roles/teams/loadouts survive) |

The one-line rule: **`down` is the off switch, `clean` is the wipe.** Reach for
`clean` only when you want the mission itself gone, and run `down` first.

## `drover up` — the preflight

Three preconditions, verified **before the first spawn and before `--fresh`
tears anything down**, so a refused launch never destroys the herd it declined
to replace:

1. **A matching `drover` is installed.** Every line of join doctrine — and the
   injected `/drover <role> <id>` slash command that drives each agent — shells
   bare `drover`. Without it the agents start fine and can never reach the herd.
   The search is `PATH`, then `~/.local/bin`, then `~/.cargo/bin`: a
   Finder-launched GUI inherits a minimal `PATH` that excludes both, so a
   PATH-only check would refuse the GUI's DEPLOY button on every `cargo
   install`ed drover.
2. **Every distinct runtime CLI the roster needs is installed.**
3. **A pane host is reachable** (herdr, or `--host tmux`).

A failure is refused in under a second, naming the fix. Before this, `up` spent
`wait_ready` (90 s) plus the join deadline (120 s) per agent discovering the same
thing — about eight minutes for the default four-agent team — and then printed a
success banner anyway.

**Check (1) is conditional.** It applies only when at least one agent's resolved
runtime command is one drover knows (`loadout::KNOWN_RUNTIMES`: `claude`,
`codex`, `gemini`, `opencode`, `grok`, `agy`, `droid`, `pi`, `omp`, `devin`).
The PATH requirement exists *because* those agents are driven by the injected
slash command; an agent on a scripted runtime reaches drover another way and does
not need it. That is what exempts drover's own simulation harness — whose runtime
command is `env` — with no flag and no special case.

`--skip-preflight` exists as a documented last resort. Nothing in-tree needs it.

**What the preflight does not prove.** Presence, not health: an installed
`drover` that is broken, or a runtime CLI that is installed but unauthenticated,
still reaches the spawn loop. And it cannot see the **pane's** environment — herdr
panes inherit the herdr *server's* environment, not your shell's — so a `drover`
here does not guarantee one there. It catches the common case, which is the whole
claim.

## `drover up` — what the banner means

The closing banner counts the agents that **joined**, not the number requested:

```
  🐑 herd is live — 4 agents in 6.4s          all four registered
  🐑 herd is live — 2 of 4 agents joined      partial, exit 0
  🚫 no agent joined — 0 of 4 in 486.2s       exit 1
```

The asymmetry is deliberate. A partial herd is a real, supported state — late
joiners keep working, and drover logs `join_pending` for exactly that — so it
stays exit 0 with an explicit `N of M` line rather than breaking scripted
callers. A herd nobody joined is never anything but a failure.

Before v0.18.0 the banner printed the *requested* count unconditionally and
always exited 0, so a herd where every agent failed to register reported itself
live.

## `drover down` — the off switch

```
drover down
```

Closes every pane the herd owns — agent panes, the dashboard, or the whole tmux
session — archives every active agent, and **releases every task still claimed**
so no live lease outlives its agent. Nothing else is touched: the goal, the
backlog, the task graph, the chronicle and every message all survive, and
`drover up` picks the mission back up.

It is idempotent and exits 0 when there is nothing to stop, because that is how
an off switch gets typed — twice, or after a crash.

**It reports the truth rather than asserting success.** If the pane host cannot
be reached, nothing was closed *and nothing was even checked*, so it says so and
keeps the pane ids for a later attempt. If a pane is still alive after being
closed, it names it instead of claiming victory.

Two honest limits:

- **`down` closes panes; it does not verify the agent process died.** A runtime
  that survives its pane is out of reach of this interface.
- **`down` can only close panes drover still has an id for.** A respawn
  overwrites the previous pane id, so a herd that has been through failed
  respawns can leave strays behind.

### What `up` resumes, and what it does not

The **mission** is fully preserved. The **roster** is not pinned: a later `up`
selects its team the way it always has, so `down`/`up` is a round-trip of the
work, not necessarily of which agents existed.

## `drover clean` — the wipe

```
drover clean                  # refuses while agent panes are alive
drover clean --force          # also deletes unmerged drover/* branches
drover clean --orphan-panes   # wipe anyway; the panes keep running
```

`clean` deletes the herd database and the session tokens. It closes nothing — so
over a live herd it used to leave every agent running against a database that no
longer existed, silently, while QUICKSTART's "start over completely" row pointed
straight at it. It now refuses and names `drover down`.

Two deliberate details:

- **The opt-out is its own flag.** `--force` means "also delete unmerged
  `drover/*` branches"; overloading it would have made the only escape from this
  refusal a command that also destroys the agents' work.
- **The probe degrades, it never hard-fails.** `clean` is the documented recovery
  for a broken workspace, so a database that will not open or a pane host that
  will not answer means there is nothing live to protect — it proceeds. Refusing
  on an unanswerable probe would break `clean` on exactly the case it exists to
  rescue.

The refusal sees panes whose agent never joined, too. `up` records an agent's
pane on its row only once the agent registers, so a herd that spawned and never
joined has no rows at all — and that is precisely the herd a wipe would orphan.

## `drover doctor` — before any of it

`drover doctor` runs on a fresh clone, before `drover init` has ever been run:
the machine half (slash-command templates, runtime capabilities, pane-host
verdict) needs no workspace, and the herd half prints one line pointing at
`drover init`. That is the moment the diagnosis is most wanted, and until v0.18.0
it was the one moment `doctor` refused to run.

`drover doctor --herd` is inherently workspace-scoped and still errors without
one — printing an empty herd report would read as "clean". See
[doctor.md](doctor.md).
