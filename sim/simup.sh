#!/usr/bin/env bash
# End-to-end sim: the REAL drover binary, a real tmux pane host, and scripted
# python agents (sim/fake_agent.py). It proves three things at once:
#   1. the mission completes  — `drover goal` reaches STATUS: complete
#   2. integration works      — worker-1 AND coder-1 commits land on main
#   3. isolation holds        — no agent wrote outside its own worktree, so
#                               the root tree is clean after integration
# Durable: a fresh temp workspace + fresh tmux session every run, so it can be
# run back-to-back. Prints `SIM PASS: isolation + integration verified`.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
export DROVER_BIN="${DROVER_BIN:-$HERE/../target/release/drover}"
[ -x "$DROVER_BIN" ] || { echo "build first: cargo build --release"; exit 1; }
command -v tmux >/dev/null    || { echo "need tmux";               exit 1; }
python3 -c 'import yaml' 2>/dev/null || { echo "need python3 + pyyaml"; exit 1; }

WS="$(mktemp -d "${TMPDIR:-/tmp}/drover-sim.XXXXXX")"
export DROVER_WS="$WS"
# drover derives its tmux session name from the workspace basename, replacing
# every char that is NOT [A-Za-z0-9_-] with '-', prefixed with `drover-`.
# Mirror that EXACTLY (bash param-expansion; command-subst strips the trailing
# newline that `tr` would otherwise turn into a stray '-') so the trap targets
# the real session.
_base="$(basename "$WS")"
SESSION="drover-${_base//[^A-Za-z0-9_-]/-}"
cleanup() { tmux kill-session -t "$SESSION" 2>/dev/null || true; }
trap cleanup EXIT

cd "$WS"

# --- Root repo the whole herd forks from ---
git init -b main -q
git config user.email sim@drover
git config user.name  sim
echo "# sim" > README.md
git add . && git commit -qm "chore: root"

# --- drover workspace + a team whose runtime is our fake agent ---
"$DROVER_BIN" init >/dev/null
# Each agent's runtime is `env DROVER_BIN=.. DROVER_WS=.. python3 fake_agent.py
# <role> <id>`. Wrapping in `env` bakes the vars into the pane command itself,
# so they reach the agent regardless of tmux environment propagation.
python3 - "$HERE/fake_agent.py" "$DROVER_BIN" "$WS" <<'PY'
import sys, yaml, pathlib
fake, drover_bin, ws = sys.argv[1], sys.argv[2], sys.argv[3]

def runtime(role, aid):
    return {"command": "env",
            "args": [f"DROVER_BIN={drover_bin}", f"DROVER_WS={ws}",
                     "python3", fake, role, aid]}

team = {
    "name": "sim",
    "agents": [
        {"id": "orchestrator", "role": "orchestrator", "runtime": runtime("orchestrator", "orchestrator")},
        {"id": "coder-1",      "role": "coder",        "runtime": runtime("coder", "coder-1")},
        {"id": "worker-1",     "role": "worker",       "runtime": runtime("worker", "worker-1")},
        {"id": "reviewer",     "role": "reviewer",     "runtime": runtime("reviewer", "reviewer")},
    ],
}
p = pathlib.Path(ws, ".drover", "teams", "sim.yaml")
p.parent.mkdir(parents=True, exist_ok=True)
p.write_text(yaml.safe_dump(team, sort_keys=False))
PY

# `drover init` seeded .gitignore + CLAUDE.md in the root tree. Commit them so
# the post-mission "root tree clean" assert measures what the AGENTS did, not
# the workspace setup. (.drover/ is gitignored, so this only stages those two.)
git add -A && git commit -qm "chore: drover workspace setup"

echo ">> launching herd (tmux host, no-attach)…"
"$DROVER_BIN" up --host tmux --team sim --goal "produce artifacts" --fresh --no-attach

# --- Wait for the mission to complete (goal reaches STATUS: complete) ---
# Capture into a var rather than `drover goal | grep -q`: under `set -o
# pipefail`, grep -q closing the pipe early makes drover exit on SIGPIPE, so
# the pipeline would report failure even on a match (and drover panics on the
# broken pipe). String-matching a captured value sidesteps both.
done=""
for _ in $(seq 1 150); do
  goal_out="$("$DROVER_BIN" goal 2>/dev/null || true)"
  case "$goal_out" in
    *"STATUS: complete"*) done=1; break ;;
  esac
  sleep 1
done
if [ -z "$done" ]; then
  echo "FAIL: goal never completed within 150s"
  echo "--- goal ---";   "$DROVER_BIN" goal            || true
  echo "--- agents ---"; "$DROVER_BIN" agents --all    || true
  echo "--- tasks ---";  "$DROVER_BIN" task list       || true
  echo "--- digest ---"; "$DROVER_BIN" digest          || true
  echo "--- tail ---";   "$DROVER_BIN" tail --limit 60 || true
  exit 1
fi

# --- Assertions on the root tree ---
cd "$WS"
git checkout -q main

# 1. Both doers' artifacts merged into main.
if ! ls worker-1-*.txt >/dev/null 2>&1 || ! ls coder-1-*.txt >/dev/null 2>&1; then
  echo "FAIL: doer artifacts are not present on main"
  git log --oneline --all
  ls -la
  exit 1
fi

# 2. Both doer commits are actually on main's history (integration, not a copy).
# Capture the log and string-match (no `| grep -q`, see wait loop rationale).
LOG="$(git log --oneline main)"
case "$LOG" in
  *"by worker-1"*) : ;;
  *) echo "FAIL: worker-1 commit not on main"; echo "$LOG"; exit 1 ;;
esac
case "$LOG" in
  *"by coder-1"*) : ;;
  *) echo "FAIL: coder-1 commit not on main"; echo "$LOG"; exit 1 ;;
esac

# 3. No agent wrote outside its worktree: the root tree is clean.
if [ -n "$(git status --porcelain)" ]; then
  echo "FAIL: dirty root tree — an agent wrote outside its worktree"
  git status
  exit 1
fi

echo "SIM PASS: isolation + integration verified"
