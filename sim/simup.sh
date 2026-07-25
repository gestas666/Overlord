#!/usr/bin/env bash
# End-to-end sim: the REAL drover binary, a real tmux pane host, and scripted
# python agents (sim/fake_agent.py). It proves three things at once:
#   1. the mission completes  — `drover goal` reaches STATUS: complete
#   2. integration works      — worker-1 AND coder-1 commits land on main
#   3. isolation holds        — no agent wrote outside its own worktree, so
#                               the root tree is clean after integration
# Durable: a fresh temp workspace + fresh tmux session every run, so it can be
# run back-to-back. Prints `SIM PASS: isolation + integration verified`.
#
# Shares sim/lib.sh with the live tier, so the two cannot drift apart. The three
# asserts below stay HERE: two are fake_agent.py-specific, and the strict
# whole-root-tree clean form is honest only because this orchestrator is
# deterministic (live.sh uses the allow-list form instead).
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$HERE/.." && pwd)"
# shellcheck source=lib.sh
. "$HERE/lib.sh"

HOST=tmux
export HOST
lib::require_bin tmux    "install tmux"
lib::require_bin git     "install git"
lib::require_bin python3 "install python3"
python3 -c 'import yaml' 2>/dev/null || { echo "FAIL: need python3 + pyyaml" >&2; exit 1; }
lib::build_and_pin_binary

lib::make_workspace sim
export DROVER_WS="$WS"        # a fake_agent.py convention; not a drover variable
SESSION="$(lib::session_name)"
trap lib::teardown EXIT

lib::seed_root_repo
echo "# sim" >"$WS/README.md"
lib::commit_all "chore: root"

# Each agent's runtime is `env DROVER_BIN=… DROVER_WS=… python3 fake_agent.py
# <role> <id>`. Wrapping in `env` bakes the vars into the pane command itself,
# so they reach the agent regardless of pane-host environment propagation.
python3 -c '
import json, sys
b, ws, fake = sys.argv[1:4]
def rt(role, aid):
    return {"command": "env",
            "args": [f"DROVER_BIN={b}", f"DROVER_WS={ws}", "python3", fake, role, aid]}
print(json.dumps({"name": "sim", "agents": [
    {"id": "orchestrator", "role": "orchestrator", "runtime": rt("orchestrator", "orchestrator")},
    {"id": "coder-1",      "role": "coder",        "runtime": rt("coder", "coder-1")},
    {"id": "worker-1",     "role": "worker",       "runtime": rt("worker", "worker-1")},
    {"id": "reviewer",     "role": "reviewer",     "runtime": rt("reviewer", "reviewer")}]}))
' "$DROVER_BIN" "$WS" "$HERE/fake_agent.py" | lib::write_team sim

lib::init_and_baseline

echo ">> launching herd (tmux host, no-attach)…"
"$DROVER_BIN" up --host tmux --team sim --goal "produce artifacts" --fresh --no-attach

# --- Wait for the mission to complete (goal reaches STATUS: complete) ---
# Capture into a var rather than `drover goal | grep -q`: under `set -o
# pipefail`, grep -q closing the pipe early makes drover exit on SIGPIPE, so
# the pipeline would report failure even on a match.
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
  # Every lib::report_* writer is a no-op while REPORT is unset, so open one
  # here (and cat it) or lib::dump_forensics silently does nothing at all.
  lib::report_open "$(mktemp "${TMPDIR:-/tmp}/drover-simup-forensics.XXXXXX")" "simup failure forensics"
  lib::dump_forensics
  cat "$REPORT"
  "$DROVER_BIN" goal            || true
  "$DROVER_BIN" agents --all    || true
  "$DROVER_BIN" task list       || true
  "$DROVER_BIN" digest          || true
  "$DROVER_BIN" tail --limit 60 || true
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
LOG="$(git log --oneline main)"
case "$LOG" in
  *"by worker-1"*) : ;;
  *) echo "FAIL: worker-1 commit not on main"; echo "$LOG"; exit 1 ;;
esac
case "$LOG" in
  *"by coder-1"*) : ;;
  *) echo "FAIL: coder-1 commit not on main"; echo "$LOG"; exit 1 ;;
esac

# 3. No agent wrote outside its worktree: the root tree is STRICTLY clean.
# Deliberately stricter than live.sh's allow-list form — this orchestrator is
# deterministic, so the strict assert is honest here and not there.
if [ -n "$(git status --porcelain)" ]; then
  echo "FAIL: dirty root tree — an agent wrote outside its worktree"
  git status
  exit 1
fi

echo "SIM PASS: isolation + integration verified"
