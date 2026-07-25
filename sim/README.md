# drover sim harness

Two tiers, one shared library (`lib.sh`), so they cannot drift apart.

| tier | script | agents | pane host | tokens |
|---|---|---|---|---|
| **fake** | `./sim/simup.sh` | scripted `fake_agent.py` | tmux | none |
| **live** | `./sim/live.sh` | real `claude` | herdr | **real** |
| **live, dry** | `LIVE_RUNTIME=fake ./sim/live.sh` | scripted `fake_agent.py` | herdr | none |

## `simup.sh` — the durable plumbing proof

Runs a real mission end to end and asserts: the goal completes, both writing
agents' commits are integrated onto `main`, and no agent wrote outside its own
worktree. Prints `SIM PASS: isolation + integration verified`. ~13 s.

## `live.sh` — the live proving run

What `simup.sh` structurally *cannot* prove: `drover up` against the real herdr
host, a language model reading an injected `/drover` slash command and executing
it, a real model honouring its role brief, pooled self-saturation (UC-1) and the
gated pane pause (UC-2).

**Run the dry tier first.** `LIVE_RUNTIME=fake ./sim/live.sh` exercises the whole
harness — preconditions, DAG seeding, the `gate_pending` wait, approval,
quiescence, `doctor --herd`, the report — at zero token cost in seconds. If the
live run then fails, you know it is drover or the model, not the harness.

**Cost.** Four live `claude` agents for up to `MAX_S` (default 600 s), on
`opus` / `haiku` / `sonnet` per class. Assume real money.

Requires an interactive `y/N` confirmation, or `LIVE_CONFIRM=1`.

### Knobs

`LIVE_RUNTIME` (`claude`|`fake`) · `MAX_S` · `QUIET_S` · `GATE_WAIT_S` ·
`ROSTER_WAIT_S` · `LIVE_MODEL_ORCH` · `LIVE_MODEL_WORKER` (shared by both
workers — model is a per-*class* loadout field) · `LIVE_MODEL_REVIEWER` ·
`PANE_LINES`.

### Exit codes

`live.sh` prints `LIVE PASS:` and exits 0 only when every ASSERT row held. A
failed assert prints `LIVE FAIL:` and exits **1** — but the report is written and
the workspace preserved either way, because the asserts are recorded rather than
propagated (D10). Beats ① and ④ also exit 1, for a different reason: there the
run could not happen at all. `simup.sh` uses the same convention with its own
`SIM PASS:` sentinel.

### The evidence

`sim/reports/<ts>-live.md` — the resolved config, the assert/observe table,
per-beat timings, `drover doctor --herd` verbatim with its exit code, the
forensic dump, and per-pane scrollback with its capture source and line count.
`sim/reports/` is gitignored; commit a keeper by hand with `git add -f`.

## Prerequisites

Both tiers: `git`, `python3` + `pyyaml`, and a release build
(`cargo build --release` — the harness asserts the binary's version matches
`Cargo.toml`). `simup.sh` also needs `tmux`; `live.sh` needs `herdr` and
`sqlite3` (it reads the event cursor directly — no CLI exposes one), and the
live tier additionally needs the `claude` CLI **and `drover` installed on
`PATH`** (`cargo install --path .`) — every line of join doctrine shells `drover`
bare, and only the dashboard pane gets an absolute path.

## Side effects, declared

- **`$HOME` is not sandboxed.** `drover up` writes `/drover` slash commands into
  `$HOME` for every AI CLI on `PATH`. The live run *depends* on that file being
  version-current, and sandboxing only the fake tier would defeat the point of
  having a fake tier.
- **The temp workspace is preserved** on every path, and its location is printed.
  Nothing here deletes it.
- **herdr agent names are a global namespace.** `live.sh` refuses to start if a
  herdr agent named `orchestrator`, `worker-1`, `worker-2`, `reviewer` or `dash`
  already exists.

## Never in `gate.sh`

Neither tier is part of the green gate, and neither should be. `gate.sh` is ~18 s
and hermetic; these are not.

## Debug

On failure both tiers dump `goal` / `agents --all` / `task list` / `digest` /
`dispatch status` / `tail` / `doctor --herd`. Live, attach with `herdr` (or
`tmux attach -t drover-<ws-basename>` for `simup.sh`), or watch with `drover tail`.
