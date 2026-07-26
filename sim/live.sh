#!/usr/bin/env bash
# ============================================================================
# drover LIVE PROVING RUN — this spends REAL TOKENS.
#
#   Four real `claude` agents (orchestrator, worker-1, worker-2, reviewer) are
#   launched by `drover up` into real herdr panes, read an injected /drover
#   slash command, join, and work a seeded pooled+gated task DAG in a throwaway
#   git repo. Nothing in this file is ever run by ./gate.sh, and nothing should
#   be — it is opt-in, run by hand, and needs an interactive confirmation.
#
#   LIVE_RUNTIME=fake  runs the ENTIRE harness against sim/fake_agent.py at
#   zero token cost, in seconds, deterministically. Run that first: if the live
#   run then fails, you know it is drover or the model, not the harness.
#
#   SIDE EFFECT: `drover up` writes /drover slash commands into $HOME for every
#   AI CLI on PATH. The harness does not sandbox $HOME — the live run depends on
#   that file being version-current.
#
#   The workspace is PRESERVED on every path. The report is the evidence.
# ============================================================================
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$HERE/.." && pwd)"
# shellcheck source=lib.sh
. "$HERE/lib.sh"

LIVE_RUNTIME="${LIVE_RUNTIME:-claude}"
HOST=herdr                          # both tiers, so the fake tier rehearses herdr too
# Tier defaults FIRST, then the operator's environment overrides them — the
# other order makes the fake tier's budgets dead code and silently discards an
# explicit GATE_WAIT_S.
if [ "$LIVE_RUNTIME" = "fake" ]; then
  QUIET_S="${QUIET_S:-5}"; GATE_WAIT_S="${GATE_WAIT_S:-10}"
  MAX_S="${MAX_S:-180}";   ROSTER_WAIT_S="${ROSTER_WAIT_S:-120}"
else
  QUIET_S="${QUIET_S:-45}"; GATE_WAIT_S="${GATE_WAIT_S:-30}"
  MAX_S="${MAX_S:-600}";    ROSTER_WAIT_S="${ROSTER_WAIT_S:-540}"
fi
SIM_DEADLINE=$((MAX_S + 60))        # the stand-in's 120s default is 5x shorter than MAX_S
SIM_RECV_TIMEOUT="${SIM_RECV_TIMEOUT:-5}"
LIVE_MODEL_ORCH="${LIVE_MODEL_ORCH:-opus}"
LIVE_MODEL_WORKER="${LIVE_MODEL_WORKER:-haiku}"
LIVE_MODEL_REVIEWER="${LIVE_MODEL_REVIEWER:-sonnet}"
TEAM_IDS="orchestrator worker-1 worker-2 reviewer"
export TEAM_IDS HOST

trap lib::teardown EXIT

# ---------------------------------------------------------------- beat 1 ---
echo ">> 1. preconditions (before a single token)"

if [ "$LIVE_RUNTIME" = "claude" ] && [ "${LIVE_CONFIRM:-}" != "1" ]; then
  printf '   This spends real tokens on 4 live claude agents. Continue? [y/N] '
  read -r reply
  case "$reply" in [yY]*) : ;; *) echo "   aborted"; exit 1 ;; esac
fi

lib::require_bin git    "install git"
lib::require_bin python3 "install python3"
lib::require_bin sqlite3 "install sqlite3 (the harness reads the event cursor directly)"
lib::require_bin herdr  "install herdr — https://herdr.dev"
python3 -c 'import yaml' 2>/dev/null || { echo "FAIL: need python3 + pyyaml" >&2; exit 1; }

lib::build_and_pin_binary
PINNED_VERSION="$("$DROVER_BIN" --version | awk '{print $2}')"

if [ "$LIVE_RUNTIME" = "claude" ]; then
  # B2: only the dash pane gets an absolute binary (current_exe(),
  # herd.rs:1742-1744). Agent panes run `claude`, and every line of doctrine
  # then shells bare `drover`. A MISMATCHED drover on PATH is worse than none.
  command -v drover >/dev/null 2>&1 || {
    echo "FAIL: \`drover\` is not on PATH, but every line of join doctrine shells it bare." >&2
    echo "      Install it first:  (cd $REPO_ROOT && cargo install --path .)" >&2
    exit 1
  }
  path_version="$(drover --version | awk '{print $2}')"
  [ "$path_version" = "$PINNED_VERSION" ] || {
    echo "FAIL: \`drover\` on PATH is v$path_version, this run builds v$PINNED_VERSION." >&2
    echo "      Reinstall:  (cd $REPO_ROOT && cargo install --path . --force)" >&2
    exit 1
  }
  lib::require_bin claude "install the claude CLI"
  claude --version >/dev/null || { echo "FAIL: \`claude --version\` does not run" >&2; exit 1; }
fi

# B3: herdr agent names are a GLOBAL namespace — drover passes no workspace or
# tab scoping (host.rs:156-168) and choose_host discards the session name
# entirely on the herdr arm. A stale pane drover has forgotten aborts `up`
# mid-loop with agent_name_taken. Note `herdr agent list` exits 1 when the
# server is down (missing socket), which means "no agents", not a failure.
existing="$(herdr agent list 2>/dev/null || true)"
# `herdr agent list` prints ONE LINE of JSON —
#   {"id":"cli:agent:list","result":{"agents":[{…,"name":"orchestrator",…}],…}}
# — so there is no first column to read: `awk '{print $1}'` returns the whole
# blob and the whole-name `case` below could never match, silently disabling
# this guard. (Proven: with a live `orchestrator` agent the awk form never
# fired, `up` then spawned dash + orchestrator + worker-1 before dying on
# `agent_name_taken` — two live `claude` panes' worth of tokens burned by the
# check that exists to spend none.) Parse the JSON; python3 is required above.
# Whole-name match, still: an unanchored substring test would refuse to start
# because of an unrelated agent called `my-worker-1x`, with no flag to override.
existing_names=" $(printf '%s' "$existing" | python3 -c '
import json, sys
try:
    doc = json.load(sys.stdin)
except Exception:
    sys.exit(0)
agents = doc.get("result", {}).get("agents", []) if isinstance(doc, dict) else []
print(" ".join(a.get("name", "") for a in agents if isinstance(a, dict)))
' 2>/dev/null || true) "
for id in $TEAM_IDS dash; do
  case "$existing_names" in
    *" $id "*)
      echo "FAIL: a herdr agent named '$id' already exists — close it first" >&2
      echo "      herdr agent list   # then: herdr pane close <pane_id>" >&2
      exit 1 ;;
  esac
done
# Deliberately the RAW envelope, not `$existing_names`: this warns that the
# SERVER is up (spec 4d ①), which is true with zero agents too — pane env still
# comes from the server's environment. `herdr agent list` exits 1 and prints
# NOTHING when the socket is missing (verified: rc=1, empty stdout, the error on
# stderr), so non-empty stdout is exactly "the server answered".
if [ -n "$existing" ]; then
  echo "   ! herdr server is already up — pane env comes from the SERVER's"
  echo "     environment, not from this shell (host.rs:156-168 passes no --env)."
fi

# ---------------------------------------------------------------- beat 2 ---
echo ">> 2. seed the workspace and launch"
lib::make_workspace live
REPORT="$REPO_ROOT/sim/reports/$(date +%Y%m%d-%H%M%S)-live.md"
lib::report_open "$REPORT" "drover live proving run — $(date -u +%Y-%m-%dT%H:%M:%SZ)"
lib::report_section "CONFIG"
lib::report_code "runtime:   $LIVE_RUNTIME
drover:    $PINNED_VERSION ($DROVER_BIN)
host:      $HOST
models:    orchestrator=$LIVE_MODEL_ORCH worker=$LIVE_MODEL_WORKER reviewer=$LIVE_MODEL_REVIEWER
budget:    QUIET_S=$QUIET_S MAX_S=$MAX_S GATE_WAIT_S=$GATE_WAIT_S
workspace: $WS"

lib::seed_root_repo
cat >"$WS/stats.py" <<'PY'
#!/usr/bin/env python3
"""Read whitespace-separated numbers on stdin; print count, mean, min, max."""
import sys


def main() -> int:
    values = [float(tok) for tok in sys.stdin.read().split()]
    if not values:
        print("no input")
        return 1
    print(f"count {len(values)}")
    print(f"mean  {sum(values) / len(values)}")
    print(f"min   {min(values)}")
    print(f"max   {max(values)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
PY
lib::commit_all "chore: root"
lib::init_and_baseline
SESSION="$(lib::session_name)"

# Environment evidence, NOT a gate — and it must run HERE, against this run's own
# workspace. Before make_workspace it would resolve the operator's ambient
# .drover, migrate that db, and (with doctor's new exit code) abort under set -e.
lib::report_cmd "doctor (environment)" "$DROVER_BIN" doctor

# C6: a `required` gate is withheld ONLY in `gated` mode — auto treats the
# --gate flag as advisory (herd.rs:555-571). Set it BEFORE up, so the whole run
# is gated from tick zero.
"$DROVER_BIN" dispatch mode gated

if [ "$LIVE_RUNTIME" = "fake" ]; then
  python3 -c '
import json, sys
b, ws, fake, deadline, recv = sys.argv[1:6]
def rt(role, aid):
    return {"command": "env",
            "args": [f"DROVER_BIN={b}", f"DROVER_WS={ws}",
                     f"SIM_DEADLINE={deadline}", f"SIM_RECV_TIMEOUT={recv}",
                     "python3", fake, role, aid]}
print(json.dumps({"name": "live", "agents": [
    {"id": "orchestrator", "role": "orchestrator", "runtime": rt("orchestrator", "orchestrator")},
    {"id": "worker-1",     "role": "worker",       "runtime": rt("worker", "worker-1")},
    {"id": "worker-2",     "role": "worker",       "runtime": rt("worker", "worker-2")},
    {"id": "reviewer",     "role": "reviewer",     "runtime": rt("reviewer", "reviewer")}]}))
' "$DROVER_BIN" "$WS" "$HERE/fake_agent.py" "$SIM_DEADLINE" "$SIM_RECV_TIMEOUT" |
    lib::write_team live
else
  # The ids are NOT cosmetic: worker.md:29 hard-codes
  # `drover send <your-id> orchestrator "…"`, so the orchestrator must
  # literally be `orchestrator`. This is also why the script writes its own
  # team file rather than trusting the ambient one.
  printf '%s' '{"name":"live",
    "runtime":{"command":"claude","args":["--dangerously-skip-permissions"]},
    "agents":[{"id":"orchestrator","role":"orchestrator"},
              {"id":"worker-1","role":"worker"},
              {"id":"worker-2","role":"worker"},
              {"id":"reviewer","role":"reviewer"}]}' | lib::write_team live
  # Model is a per-CLASS loadout field (loadout.rs:24-50), never a team-YAML
  # field — so worker-1 and worker-2 necessarily share one model. Set through
  # the CLI, never by hand-writing YAML: a hand-written loadout silently drops
  # the class's default `subagents` (loadout.rs:227-233).
  "$DROVER_BIN" loadout set orchestrator --model "$LIVE_MODEL_ORCH"
  "$DROVER_BIN" loadout set worker       --model "$LIVE_MODEL_WORKER"
  "$DROVER_BIN" loadout set reviewer     --model "$LIVE_MODEL_REVIEWER"
fi

# NO --goal, deliberately: the orchestrator joins with nothing to decompose, so
# it cannot race the script's seeding. This beat IS the never-witnessed chain —
# herdr pane spawn, a real CLI per pane, the /drover inject, wait_ready, join.
echo ">>    drover up --team live (no --goal) …"
up_start="$(date +%s)"
# `tee`, NOT lib::report_cmd: report_cmd captures into a variable, so the
# operator watching a 10-minute token-spending run would see NOTHING for its
# whole duration. But the terminal alone is not evidence — spec 5 OBSERVED wants
# `up`'s per-agent join times and whether the first inject or the 45s re-inject
# landed, and spec 1(b) names that inject → slash-command → join chain as the
# never-witnessed claim this whole run exists to prove. So: both.
# ${PIPESTATUS[0]} is drover's own status, not tee's; `set +e` around the
# pipeline because errexit would kill the run before the log reached the report.
UP_LOG="$WS/.drover/up.log"      # inside .drover/, which `drover init` gitignores
set +e
"$DROVER_BIN" up --team live --no-attach 2>&1 | tee "$UP_LOG"
up_rc=${PIPESTATUS[0]}
set -e
up_elapsed=$(( $(date +%s) - up_start ))
up_done="$(date +%s)"   # the spec anchors MAX_S here, not at beat 5
lib::report_section "BEAT 2 — drover up (exit $up_rc)"
lib::report_line "\`drover up\` wall clock: ${up_elapsed}s (bounded by 4 x (90s wait_ready + 120s join), sequential)"
lib::report_line "Per-agent \`✓ <id> joined (role: …) (N ms)\` lines below ARE the join times; N > 45000 means the 45s re-inject had already fired before the join was observed — WHICH of the two injects the model acted on is not measurable from here, and a \`spawned but has not joined yet\` line is a \`join_pending\`."
lib::report_code "$(cat "$UP_LOG" 2>/dev/null || echo 'up.log unavailable')"
# A failed launch used to die under `set -e` with no ASSERTED table and no
# verdict — the same silent-abort shape B3 exists to prevent. Report it.
if [ "$up_rc" -ne 0 ]; then
  echo "FAIL: \`drover up\` exited $up_rc — there is no herd to prove anything about" >&2
  lib::report_section "BEAT 2 — HARNESS FAIL"
  lib::report_line "\`drover up --team live --no-attach\` exited $up_rc after ${up_elapsed}s"
  lib::dump_forensics
  exit 1
fi

# ---------------------------------------------------------------- beat 3 ---
echo ">> 3. wait for the roster, then seed the DAG"
roster_deadline=$(( $(date +%s) + ROSTER_WAIT_S ))
while :; do
  active="$("$DROVER_BIN" agents --json 2>/dev/null || true)"
  missing=""
  for id in $TEAM_IDS; do
    # `agents --json` is NDJSON — one AgentRecord per line — so an agent's id
    # and status are always on the SAME line and a single grep is sound.
    joined="$(printf '%s\n' "$active" | grep -c "\"id\":\"$id\".*\"status\":\"active\"" || true)"
    [ "${joined:-0}" -ge 1 ] || missing="$missing $id"
  done
  [ -z "$missing" ] && break
  [ "$(date +%s)" -ge "$roster_deadline" ] && break
  sleep 3
done
lib::report_section "BEAT 3 — roster"
lib::report_line "agents not active at seed time:${missing:- none}"
# The next beat creates every task AS the orchestrator (task create requires a
# live joined creator, main.rs:1444). If it never joined, seeding dies under
# `set -e` with no forensics, no ASSERTED table and no verdict — so refuse here,
# loudly, with the dump.
case " $missing " in
  *" orchestrator "*)
    echo "FAIL: orchestrator never joined within ${ROSTER_WAIT_S}s — cannot seed the DAG" >&2
    lib::report_section "BEAT 3 — HARNESS FAIL"
    lib::report_line "orchestrator never reached \`active\` within ${ROSTER_WAIT_S}s"
    lib::dump_forensics
    exit 1 ;;
esac
lib::report_cmd "agents --all at seed time" "$DROVER_BIN" agents --all
# UC-1's STATED PRECONDITION (spec 4d beat 3): each worker's open-task count
# immediately before seeding. Without it, "one pass filled both workers" is
# unfalsifiable — a worker that was already loaded proves nothing.
db="$WS/.drover/herd.db"
lib::report_section "BEAT 3 — open-task counts immediately before seeding (UC-1 precondition)"
lib::report_code "$(sqlite3 -readonly "$db" \
  "SELECT COALESCE(assigned_to,'<pooled>'), COUNT(*) FROM tasks
    WHERE status IN ('queued','claimed') GROUP BY assigned_to;" 2>/dev/null || echo 'none')"

# `task create` requires a live joined creator (main.rs:1444), so the script
# seeds AS THE ORCHESTRATOR — that IS the operator path, and the tasks then read
# as the orchestrator's own plan. There is no --json on task create; the id is
# parsed off stdout as t-[0-9a-z]{6}.
newtask() { # --role worker --title … [--after id] [--gate]
  local out
  out="$("$DROVER_BIN" task create orchestrator "$@")"
  printf '%s\n' "$out" | tr ' ' '\n' | grep -m1 '^t-' || {
    echo "FAIL: could not parse a task id out of: $out" >&2
    exit 1
  }
}

T1="$(newtask  --role worker --title "add a --json output flag to stats.py"           --body "stats.py lives in the repo root. Add a --json flag that prints the same four statistics as a single JSON object. Keep the existing text output as the default.")"
T1B="$(newtask --role worker --title "add a --quiet flag to stats.py"                 --body "stats.py lives in the repo root. Add a --quiet flag that prints only the mean, with no labels.")"
T2="$(newtask  --role worker --title "add a test covering --json" --after "$T1"       --body "Add test_stats.py covering the --json flag from the prior task.")"
T3="$(newtask  --role worker --title "document the new flags in README" --gate         --body "Add a short Usage section to README.md describing --json and --quiet.")"

lib::report_line "seeded T1=$T1 T1b=$T1B T2=$T2 (after T1) T3=$T3 (gated)"
lib::report_cmd "task list after seeding" "$DROVER_BIN" task list

# ---------------------------------------------------------------- beat 4 ---
echo ">> 4. publish the mission, then play the operator"
# publish_goal (herd.rs:345-350) writes only `meta` and never touches `tasks`,
# so the seeded DAG survives. Worded to point AT the board rather than invite a
# re-decompose.
"$DROVER_BIN" create "Ship the stats.py improvements. The plan is already on the board: see \`drover task ready\`. See it through, review it, and integrate it onto \`main\`."

# Wait for drover to actually REFUSE T3 before approving it. Polling
# `dispatch status` instead would be a FALSE PASS: its gates: block reads
# pending_gates(), a pure meta scan that `task create --gate` makes true
# synchronously at create time, so the poll returns on the first try — within a
# fraction of the 3s herder tick — and the approval lands before any dispatch
# pass ever evaluated T3. The gate_pending EVENT is emitted by dispatch_pass's
# Gated arm via surface_once, BEFORE pick_agent, so it fires even with zero idle
# workers and proves a real pass saw T3 and withheld it.
gate_deadline=$(( $(date +%s) + GATE_WAIT_S ))
gate_seen=""
while [ "$(date +%s)" -lt "$gate_deadline" ]; do
  n="$(sqlite3 -readonly "$db" \
      "SELECT COUNT(*) FROM events WHERE kind='gate_pending' AND task_id='$T3';" 2>/dev/null || echo 0)"
  if [ "${n:-0}" -ge 1 ]; then gate_seen=1; break; fi
  sleep 1
done
if [ -z "$gate_seen" ]; then
  echo "FAIL: no gate_pending event for $T3 within ${GATE_WAIT_S}s — the gate was never evaluated" >&2
  lib::report_section "BEAT 4 — HARNESS FAIL"
  lib::report_line "no \`gate_pending\` event for $T3 within ${GATE_WAIT_S}s"
  lib::dump_forensics
  exit 1
fi
"$DROVER_BIN" gate approve "$T3"
lib::report_section "BEAT 4 — gate"
lib::report_line "gate_pending observed for $T3, then approved"

# ---------------------------------------------------------------- beat 5 ---
echo ">> 5. wait for quiescence (no retry loop, ever)"
# MAX_S is measured FROM WHEN `up` RETURNED (spec 4d beat 5), so the roster
# wait, the DAG seeding and the gate wait all spend it. Charging the clock only
# from here would let a live run hold four claude panes for ROSTER_WAIT_S +
# GATE_WAIT_S beyond the documented cap.
quiesce_budget=$(( MAX_S - ( $(date +%s) - up_done ) ))
[ "$quiesce_budget" -lt 0 ] && quiesce_budget=0
VERDICT="$(lib::wait_quiescent "$QUIET_S" "$quiesce_budget")"
echo "   terminator: $VERDICT"

# ---------------------------------------------------------------- beat 6 ---
echo ">> 6. assert · observe · report"
lib::report_section "BEAT 5 — terminator"
lib::report_line "terminated by: **$VERDICT** (QUIET_S=$QUIET_S, MAX_S=$MAX_S measured from when \`up\` returned — ${quiesce_budget}s of that budget was left when the quiescence watch began)"

# The assertion step captures doctor's exit code rather than propagating it, so
# a violation is recorded as a failed ASSERT rather than aborting the reporting
# under set -e.
set +e
doctor_out="$("$DROVER_BIN" doctor --herd 2>&1)"; doctor_rc=$?
set -e
# `cmd; rc=$?` would abort under `set -e` before rc was ever assigned.
if lib::assert_worker_isolation; then isolation_rc=0; else isolation_rc=1; fi

# Panes are captured now, not at teardown, so the remaining asserts can read
# them. lib::teardown skips a second capture once PANES_CAPTURED is set.
lib::report_section "PANE SCROLLBACK"
# shellcheck disable=SC2086
lib::capture_panes $TEAM_IDS

# "No panic" is counted ONLY over panes whose capture is non-empty — a pane we
# could not read is reported `capture unavailable` and is never laundered into
# evidence that nothing crashed.
panic_panes=""
for id in ${PANES_CAPTURED:-}; do
  # The saved capture, NOT a fresh read — same bytes as the report, and a pane
  # reported `capture unavailable` never made it into PANES_CAPTURED at all.
  if grep -q "panicked at" "$WS/.drover/panes/$id.txt" 2>/dev/null; then
    panic_panes="$panic_panes $id"
  fi
done

# "No crashed pane" is LIVE-TIER ONLY: the fake stand-in exits by design — its
# orchestrator returns immediately after `drover goal done` — so in the fake
# tier an exited process is an observation, not a failure.
crashed=""
if [ "$LIVE_RUNTIME" = "claude" ]; then
  for pane in $(sqlite3 -readonly "$db" \
      "SELECT pane_id FROM agents WHERE pane_id IS NOT NULL;" 2>/dev/null || true); do
    # The REAL is_ready predicate (host.rs:203-221), not a substring test for
    # the key name: a pane sitting at a bare shell HAS `foreground_processes`
    # and is exactly the dead state this assert exists to catch.
    info="$(herdr pane process-info --pane "$pane" 2>/dev/null || true)"
    alive="$(printf '%s' "$info" | python3 -c 'import json,sys
try:
    d = json.load(sys.stdin)
except Exception:
    print("no"); sys.exit(0)
ps = d.get("result", {}).get("process_info", {}).get("foreground_processes") or []
dead = ("", "bash", "zsh", "sh", "fish", "login")
print("yes" if any((p.get("name") or "") not in dead for p in ps) else "no")' 2>/dev/null || echo no)"
    [ "$alive" = "yes" ] || crashed="$crashed $pane"
  done
fi

# Every pooled task whose prerequisites are ALL satisfied at quiescence either
# has an assignee or is honestly reported stranded. Scoped that way on purpose:
# a still-blocked pooled task is excluded from `dispatchable_tasks`, so it can
# never appear in the stranded list — asserting over it would be asserting that
# a model finished the relay, which is D2's line exactly.
unaccounted="$(sqlite3 -readonly "$db" \
  "SELECT t.id FROM tasks t
    WHERE t.target_role IS NOT NULL AND t.assigned_to IS NULL
      AND t.status = 'queued'
      AND NOT EXISTS (SELECT 1 FROM task_deps d JOIN tasks p ON p.id = d.depends_on_id
                       WHERE d.task_id = t.id AND p.status != 'done');" 2>/dev/null || true)"
stranded_out="$("$DROVER_BIN" dispatch status 2>&1 || true)"
frontier_ok=1
for tid in $unaccounted; do
  case "$stranded_out" in *"$tid"*) : ;; *) frontier_ok=0 ;; esac
done

# UC-2's whole claim: gate_pending < gate_approved < task_dispatch, strictly
# increasing, with no task_dispatch earlier than gate_approved. Requiring
# gate_pending is what makes this non-vacuous — an ordering assert alone would
# pass just as reliably against an engine with gating deleted, or one left in
# `auto` mode where the --gate flag is merely advisory.
gate_order="$(sqlite3 -readonly "$db" \
  "SELECT kind FROM events
    WHERE task_id='$T3' AND kind IN ('gate_pending','gate_approved','task_dispatch')
    ORDER BY id;" 2>/dev/null || true)"
gate_flat="$(printf '%s' "$gate_order" | tr '\n' ',')"
case "$gate_flat" in
  "gate_pending,gate_approved,task_dispatch"*) uc2=PASS ;;
  "gate_pending,gate_approved"*) uc2="INCOMPLETE (withheld and released, never dispatched)" ;;
  *) uc2="**FAIL** ($gate_flat)" ;;
esac

verdict() { [ "$1" -eq 0 ] && echo PASS || echo "**FAIL**"; }

lib::report_section "ASSERTED — drover's own guarantee"
lib::report_line "| assert | result |"
lib::report_line "|---|---|"
lib::report_line "| \`doctor --herd\` exits 0 | $( [ "$doctor_rc" -eq 0 ] && echo PASS || echo "**FAIL** (exit $doctor_rc)") |"
lib::report_line "| no writing agent wrote outside its worktree | $(verdict "$isolation_rc") |"
lib::report_line "| no panic in any captured pane | $( [ -z "$panic_panes" ] && echo PASS || echo "**FAIL** ($panic_panes)") |"
lib::report_line "| no crashed pane at teardown | $( [ "$LIVE_RUNTIME" != "claude" ] && echo "n/a (fake tier)" || { [ -z "$crashed" ] && echo PASS || echo "**FAIL** ($crashed)"; }) |"
lib::report_line "| every ready pooled task assigned or reported stranded | $( [ "$frontier_ok" -eq 1 ] && echo PASS || echo "**FAIL** ($unaccounted)") |"
lib::report_line "| UC-2 gate ordering for $T3 | $uc2 |"
lib::report_line "| panes captured | ${PANES_CAPTURED:-none} |"
lib::report_section "doctor --herd (exit $doctor_rc)"
lib::report_code "$doctor_out"
lib::report_section "git status --porcelain (verbatim, unfiltered)"
lib::report_code "${ISOLATION_RAW:-<clean>}"

lib::report_section "OBSERVED — model competence, never asserted"
lib::report_cmd "goal" "$DROVER_BIN" goal
lib::report_cmd "git log --oneline main" git -C "$WS" log --oneline main
lib::report_cmd "dispatch status" "$DROVER_BIN" dispatch status
lib::report_cmd "task list" "$DROVER_BIN" task list
lib::report_cmd "tail" "$DROVER_BIN" tail --limit 200
lib::report_section "UC-1 — pooled self-saturation"
# RAW dispatch timestamps, not gaps: the question two seeded tasks exist to
# answer is whether ONE dispatch pass loaded BOTH workers, and only the absolute
# times can answer it. The herder ticks every 3s, so two dispatch stamps within
# a few ms came from one pass; ~3000ms apart means two passes and no saturation.
lib::report_code "$(sqlite3 -readonly "$db" \
  "SELECT t.id, t.status, COALESCE(t.assigned_to,'-'),
          (SELECT MIN(e1.ts) FROM events e1 WHERE e1.task_id=t.id AND e1.kind='task_create')
            AS created,
          COALESCE((SELECT MIN(e2.ts) FROM events e2
                     WHERE e2.task_id=t.id AND e2.kind='task_dispatch'), 0) AS dispatched
     FROM tasks t WHERE t.id IN ('$T1','$T1B','$T2','$T3') ORDER BY dispatched;" 2>/dev/null ||
  echo 'unavailable')"
lib::report_line "(columns: id · status · assignee · task_create ts · task_dispatch ts, 0 = never dispatched)"
lib::report_line "UC-1 reads on T1/T1b: two \`dispatched\` stamps a few ms apart = ONE pass loaded both workers; ~3000ms apart = two passes."
# The GAP, not COUNT(DISTINCT ts). `ts` is a per-EVENT millisecond stamp
# (store.rs:618-619 logs now_ms() per row), never a per-pass identifier, so one
# dispatch pass that loads both workers routinely writes two stamps 1ms apart
# and the distinct-count printed 2 — contradicting the raw table directly above
# it, on the one use case the two extra seeded tasks exist to demonstrate.
# MIN(ts) per task mirrors the table above, so a re-dispatch cannot skew it.
lib::report_code "$(sqlite3 -readonly "$db" \
  "WITH d AS (SELECT task_id, MIN(ts) AS ts FROM events
               WHERE kind='task_dispatch' AND task_id IN ('$T1','$T1B')
               GROUP BY task_id)
   SELECT COUNT(*) || ' of 2 dispatched; first-dispatch gap: ' ||
          COALESCE(CAST(MAX(ts) - MIN(ts) AS TEXT), 'n/a') || ' ms' FROM d;" 2>/dev/null || echo '?')"
lib::report_line "(gap under a few hundred ms = ONE dispatch pass filled both workers, i.e. UC-1 self-saturation; a gap near the 3000ms herder tick = two passes. Fewer than 2 dispatched makes the question unanswerable — read the table above.)"
# Spec 5 OBSERVED, two rows that were missing: how many `nudge` events, and
# whether the orchestrator pooled or compiled anything of its own (D8's separate
# claim) beyond the four the script seeded.
lib::report_section "OBSERVED — supervisor prods"
lib::report_code "$(sqlite3 -readonly "$db" \
  "SELECT kind, COUNT(*) FROM events WHERE kind LIKE 'nudge%' GROUP BY kind;" 2>/dev/null ||
  echo 'unavailable')"
lib::report_line "(empty = the herd was never nudged)"
lib::report_section "OBSERVED — did the orchestrator pool or compile on its own (D8)"
lib::report_code "$(sqlite3 -readonly "$db" \
  "SELECT id, status, COALESCE(target_role,'-'), title FROM tasks
    WHERE created_by='orchestrator'
      AND id NOT IN ('$T1','$T1B','$T2','$T3');" 2>/dev/null || echo 'unavailable')"
lib::report_line "(orchestrator-authored tasks BEYOND the seeded four — empty = it worked the board as given)"
lib::report_section "C2 doctrine coverage"
lib::report_line "SUPERSEDED by P6 (v0.17.0). P5 reported \`task block\`/\`unblock\` in ZERO model-facing text as a gap; P6's grounding REVERSED that reading — both verbs are agentless by design (\"no agent did this, you did\", docs/dep-editing.md:89), so their absence from doctrine is correct, and they are classified operator-only in src/verbs.rs. Verb-to-audience coverage is now a gate-enforced invariant (docs/doctrine.md), so this run no longer needs to report it by hand."

echo
echo "LIVE RUN COMPLETE — verdict: $VERDICT, doctor --herd exit $doctor_rc"
# The ASSERT rows are drover's own guarantee, so a failed one fails the run.
# Reporting still completes: every assert is recorded above, the EXIT trap
# still captures panes and preserves the workspace, and only the exit code
# changes. (Harness refusals in beats 1 and 4 exit 1 for a different reason —
# there the run could not happen at all.)
assert_failures=0
[ "$doctor_rc" -eq 0 ]    || assert_failures=$((assert_failures + 1))
[ "$isolation_rc" -eq 0 ] || assert_failures=$((assert_failures + 1))
[ -z "$panic_panes" ]     || assert_failures=$((assert_failures + 1))
[ -z "$crashed" ]         || assert_failures=$((assert_failures + 1))
[ "$frontier_ok" -eq 1 ]  || assert_failures=$((assert_failures + 1))
case "$uc2" in PASS) : ;; *) assert_failures=$((assert_failures + 1)) ;; esac
[ "$doctor_rc" -eq 0 ]    || echo "   ⚠ ASSERT FAILED: doctor --herd exited $doctor_rc"
[ "$isolation_rc" -eq 0 ] || echo "   ⚠ ASSERT FAILED: root tree dirty or UNMEASURABLE outside the noise allow-list"
[ -z "$panic_panes" ]     || echo "   ⚠ ASSERT FAILED: panic in pane(s):$panic_panes"
[ -z "$crashed" ]         || echo "   ⚠ ASSERT FAILED: dead pane(s):$crashed"
[ "$frontier_ok" -eq 1 ]  || echo "   ⚠ ASSERT FAILED: ready pooled task(s) neither assigned nor stranded:$unaccounted"
case "$uc2" in PASS) : ;; *) echo "   ⚠ ASSERT FAILED: UC-2 gate ordering — $uc2" ;; esac

if [ "$assert_failures" -eq 0 ]; then
  echo "LIVE PASS: drover's guarantees held ($VERDICT)"
else
  echo "LIVE FAIL: $assert_failures of drover's own guarantees did not hold — see the report"
  exit 1
fi
