#!/usr/bin/env bash
# sim/lib.sh — everything the two sim tiers share, so they cannot drift apart.
#
#   sim/simup.sh  fake tier   scripted python agents, tmux host, zero tokens
#   sim/live.sh   live tier   real `claude` agents, herdr host, real tokens
#
# Sourced, never executed. Callers set (or let these functions set): REPO_ROOT,
# DROVER_BIN, WS, SESSION, HOST, TEAM_IDS, REPORT.
#
# TWO SIDE EFFECTS, DECLARED. (1) `drover up` writes `/drover` slash commands
# into $HOME for every AI CLI on PATH (herd.rs:1632 -> setup.rs:179-203). The
# harness deliberately does NOT sandbox $HOME: the live run DEPENDS on that file
# existing and being version-current, and sandboxing only the fake tier would
# defeat the point of having a fake tier. (2) The temp workspace is PRESERVED on
# every path (D10) — nothing here deletes it.
#
# NOT a drover variable: DROVER_WS has zero references in the Rust tree. drover
# resolves its workspace by walking up from cwd. It is a fake_agent.py
# convention and stays in the fake tier.

REPO_ROOT="${REPO_ROOT:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)}"

# --- preflight -------------------------------------------------------------

lib::require_bin() { # NAME HINT
  command -v "$1" >/dev/null 2>&1 || {
    echo "FAIL: need $1 — $2" >&2
    exit 1
  }
}

# `simup.sh` only ever tested `-x` on the release binary, and the on-disk one was
# found five minors stale (v0.10.0 — no `gate`, no `dispatch`, no `task block`),
# which would have silently proven nothing.
lib::build_and_pin_binary() {
  (cd "$REPO_ROOT" && cargo build --release --quiet)
  export DROVER_BIN="${DROVER_BIN:-$REPO_ROOT/target/release/drover}"
  [ -x "$DROVER_BIN" ] || {
    echo "FAIL: no drover binary at $DROVER_BIN" >&2
    exit 1
  }
  local want got
  want="$(awk -F'"' '/^version = /{v=$2} END{print v}' "$REPO_ROOT/Cargo.toml")"
  got="$("$DROVER_BIN" --version | awk '{print $2}')"
  [ "$want" = "$got" ] || {
    echo "FAIL: binary is v$got but Cargo.toml says v$want — stale build" >&2
    exit 1
  }
  echo "   drover v$got — $DROVER_BIN"
}

# --- workspace -------------------------------------------------------------

lib::make_workspace() { # PREFIX
  WS="$(mktemp -d "${TMPDIR:-/tmp}/drover-${1:-sim}.XXXXXX")"
  export WS
  cd "$WS"
  echo "   workspace $WS"
}

lib::seed_root_repo() {
  git -C "$WS" init -b main -q
  git -C "$WS" config user.email sim@drover
  git -C "$WS" config user.name sim
}

lib::commit_all() { # MESSAGE
  git -C "$WS" add -A
  git -C "$WS" commit -qm "$1"
}

# `drover init` writes .gitignore + CLAUDE.md into the root tree (init.rs:55-60)
# and `drover up` does it again every launch. Commit them, so the post-run
# isolation assert measures what the AGENTS did, not what setup did.
lib::init_and_baseline() {
  "$DROVER_BIN" init >/dev/null
  lib::commit_all "chore: drover workspace setup"
}

# Team JSON arrives on stdin; only `name`, `runtime{command,args}` and
# `agents[{id,role,runtime?}]` exist in the schema (teams.rs:5-47) — there is no
# `model` field on a team, so per-class models go through `drover loadout set`.
lib::write_team() { # NAME  (JSON on stdin)
  python3 -c '
import json, pathlib, sys, yaml
ws, name = sys.argv[1], sys.argv[2]
team = json.load(sys.stdin)
p = pathlib.Path(ws, ".drover", "teams", f"{name}.yaml")
p.parent.mkdir(parents=True, exist_ok=True)
p.write_text(yaml.safe_dump(team, sort_keys=False))
' "$WS" "$1"
}

# Mirror of crate::session_name (src/lib.rs:62-78), in ONE place: the workspace
# basename with every char outside [A-Za-z0-9_-] mapped to '-', prefixed
# `drover-`. Bash parameter expansion, not `tr`, so no trailing newline becomes
# a stray '-'. NOTE it is not injective — `a.b` and `a-b` collide.
lib::session_name() {
  local base
  base="$(basename "$WS")"
  printf 'drover-%s' "${base//[^A-Za-z0-9_-]/-}"
}

# --- quiescence ------------------------------------------------------------

# No CLI exposes an event id or cursor: `drover tail` prints no id, has no
# --since and no --json, and --follow never terminates. So read the DB directly.
#
# Supervisor prods are EXCLUDED, and that is load-bearing rather than cosmetic:
# the prod nearest any sane quiet window is the per-agent stale nudge
# (nudge_cooldown_ms 90_000, herd.rs:597-598) — NOT momentum's 300s — so four
# independently nudged agents can space `nudge` events below a 45s window and
# starve quiescence forever. D9 requires that a stalled herd still yield a valid
# invariant verdict; supervisor noise about a stuck herd must not stop the
# harness declaring it stuck.
lib::events_max_id() {
  # `${WS:-}`, not `$WS`: the EXIT trap can fire from a pre-flight refusal
  # before make_workspace ever ran, and `set -u` would kill the trap itself.
  local db="${WS:-}/.drover/herd.db"
  [ -f "$db" ] || {
    printf '0'
    return 0
  }
  sqlite3 -readonly "$db" \
    "SELECT COALESCE(MAX(id),0) FROM events
      WHERE kind NOT IN ('nudge','nudge_fp','loop_break','momentum','herd_settled');" \
    2>/dev/null || printf '0'
}

# Prints `quiescent` or `cap`. ALWAYS returns 0 — both are valid verdicts (D9),
# and there is no retry loop, ever.
lib::wait_quiescent() { # QUIET_S MAX_S
  local quiet="$1" max="$2" start last last_change now now_id
  start="$(date +%s)"
  last="$(lib::events_max_id)"
  last_change="$start"
  while :; do
    sleep 2
    now_id="$(lib::events_max_id)"
    now="$(date +%s)"
    if [ "$now_id" != "$last" ]; then
      last="$now_id"
      last_change="$now"
    fi
    if [ $((now - last_change)) -ge "$quiet" ]; then
      printf 'quiescent'
      return 0
    fi
    if [ $((now - start)) -ge "$max" ]; then
      printf 'cap'
      return 0
    fi
  done
}

# --- panes -----------------------------------------------------------------

# The in-repo read_tail hardcodes `--source recent` (host.rs:188-201), which was
# observed returning empty; try recent-unwrapped first, fall back to visible,
# and RECORD which source produced the text and how many lines. A pane whose
# capture is empty is reported `capture unavailable` — never silently counted as
# evidence of anything (the "no panic" assert only counts non-empty captures).

# `herdr agent read` prints a single-line JSON ENVELOPE on stdout, not the pane
# text: {"id":"cli:agent:read","result":{"read":{…,"text":"<escaped>",…}}}.
# Reading it raw is worse than useless — the envelope is non-empty for ANY live
# agent even when `text` is "", so the `--source visible` fallback below would be
# dead code, `wc -l` would always report 1, and a pane with zero scrollback would
# be counted as "no panic" evidence. A real `claude` TUI on the alternate screen
# produces exactly that empty `text`, so in the live tier the flagship assert
# would print PASS over nothing. Decode first; empty decode means unavailable.
lib::pane_text() { # AGENT_ID SOURCE LINES
  herdr agent read "$1" --source "$2" --lines "$3" 2>/dev/null |
    python3 -c 'import json,sys
try:
    d = json.load(sys.stdin)
except Exception:
    sys.exit(0)
sys.stdout.write(d.get("result", {}).get("read", {}).get("text", "") or "")' 2>/dev/null || true
}

lib::capture_panes() { # AGENT_IDS...
  local lines="${PANE_LINES:-200}" id text src n
  for id in "$@"; do
    src="recent-unwrapped"
    text="$(lib::pane_text "$id" recent-unwrapped "$lines")"
    if [ -z "$text" ]; then
      src="visible"
      text="$(lib::pane_text "$id" visible "$lines")"
    fi
    if [ -z "$text" ]; then
      lib::report_section "pane $id — capture unavailable"
      continue
    fi
    n="$(printf '%s\n' "$text" | wc -l | tr -d ' ')"
    lib::report_section "pane $id (source: $src, $n lines)"
    lib::report_code "$text"
    # Persist the EXACT bytes the report shows, so the "no panic" assert scans
    # them rather than issuing a second, differently-sourced read — a re-read
    # with only `recent-unwrapped` would come back empty for any pane that only
    # yielded to `visible`, and silently launder it into "no panic".
    mkdir -p "$WS/.drover/panes"
    printf '%s\n' "$text" >"$WS/.drover/panes/$id.txt"
    PANES_CAPTURED="${PANES_CAPTURED:-} $id"
  done
}

# Close by NAME as well as by recorded pane id. `drover up` writes
# `agents.pane_id` only on the join branch (herd.rs:1857, inside `if joined`);
# an agent that spawned but never joined logs its pane into an event detail and
# nowhere else, and a late `drover join` cannot repair it either
# (register_agent_unique passes pane_id = None). So a DB-only sweep leaks a live
# `claude` process — and because herdr agent names are a GLOBAL namespace, that
# leaked pane then wedges the next run against this harness's own B3 pre-flight.
lib::close_herdr_panes() {
  local db="${WS:-}/.drover/herd.db" panes p id
  [ -n "${WS:-}" ] || return 0
  if [ -f "$db" ]; then
    panes="$(sqlite3 -readonly "$db" \
      "SELECT pane_id FROM agents WHERE pane_id IS NOT NULL
       UNION SELECT value FROM meta WHERE key = 'dash_pane';" 2>/dev/null || true)"
    for p in $panes; do
      herdr pane close "$p" >/dev/null 2>&1 || true
    done
  fi
  # Belt and braces: herdr targets accept unique agent NAMES, so this reaches
  # the spawned-but-never-joined panes the DB never learned about.
  for id in ${TEAM_IDS:-} dash; do
    herdr pane close "$id" >/dev/null 2>&1 || true
  done
}

# Trap body. Capture BEFORE teardown, on every path — simup.sh's trap destroyed
# the only evidence a live run has.
lib::teardown() {
  set +e
  # A beat-1 pre-flight refusal exits before make_workspace, so there is no
  # workspace, no panes and no report — say so and get out without shelling to
  # herdr four times.
  if [ -z "${WS:-}" ]; then
    return 0
  fi
  # Only if the run did not already capture them itself — live.sh captures early
  # so its "no panic" assert can read the scrollback, and a second read after
  # the panes are gone would overwrite good captures with empty ones.
  if [ -n "${TEAM_IDS:-}" ] && [ -z "${PANES_CAPTURED:-}" ] && [ "${HOST:-herdr}" != "tmux" ]; then
    lib::report_section "PANE SCROLLBACK"
    # shellcheck disable=SC2086
    lib::capture_panes $TEAM_IDS
  fi
  case "${HOST:-herdr}" in
  tmux) tmux kill-session -t "${SESSION:-none}" 2>/dev/null ;;
  *) lib::close_herdr_panes ;;
  esac
  echo
  echo "   workspace PRESERVED: ${WS:-<none>}"
  [ -n "${REPORT:-}" ] && echo "   report:              $REPORT"
  return 0
}

# --- forensics & asserts ---------------------------------------------------

lib::dump_forensics() {
  lib::report_cmd "goal" "$DROVER_BIN" goal
  lib::report_cmd "agents --all" "$DROVER_BIN" agents --all
  lib::report_cmd "task list" "$DROVER_BIN" task list
  lib::report_cmd "digest" "$DROVER_BIN" digest
  lib::report_cmd "dispatch status" "$DROVER_BIN" dispatch status
  lib::report_cmd "tail" "$DROVER_BIN" tail --limit 120
  lib::report_cmd "doctor --herd" "$DROVER_BIN" doctor --herd
}

# Root tree clean MODULO a documented noise allow-list. The allow-list is what
# keeps this an ISOLATION assert rather than a model-git-hygiene assert: the
# orchestrator and reviewer are non-writing roles with cwd = workspace
# (gitspace.rs:16-18, herd.rs:1795-1815) and the orchestrator is DOCTRINALLY
# REQUIRED to mutate that tree (`git checkout main && git merge --ff-only`,
# orchestrator.md:58). A worker dropping a source file in the root still fails.
# Sets ISOLATION_RAW to the unfiltered porcelain, which the report prints verbatim.
#
# AN ASSERT THAT COULD NOT RUN MUST NEVER READ AS SATISFIED. `git status` is
# checked for its EXIT CODE, not merely its output: a bare
# `ISOLATION_RAW="$(git ...)"` yields "" on failure, "" survives the filter, and
# `[ -z "$filtered" ]` then returns 0 = ISOLATED — laundering "could not
# measure" into "measured clean" while a leaked file sits in the tree. Errexit
# cannot save it, because the call site is `if lib::assert_worker_isolation;`
# and bash suspends `set -e` for the whole function body in a tested context.
# `require_bin git` closes only the git-missing path; a removed/corrupted .git,
# a reaped TMPDIR workspace and a `safe.directory` dubious-ownership refusal all
# keep git on PATH and still exit non-zero. So an unmeasurable tree returns 1.
#
# stderr goes to a temp file rather than `2>&1`, so the success path's
# ISOLATION_RAW stays byte-exact porcelain — a git warning printed alongside a
# rc=0 status would otherwise miss the noise allow-list and fake a FAIL. The
# temp file is in TMPDIR, never in $WS: writing into the tree under measurement
# would dirty the very thing being asserted.
lib::assert_worker_isolation() {
  local git_rc=0 err_file err_txt filtered
  # `${WS:-}`: unset is unmeasurable too, and under `set -u` a bare "$WS" would
  # kill the command-substitution subshell instead of reporting anything.
  if [ -z "${WS:-}" ]; then
    ISOLATION_RAW="<UNMEASURABLE: WS is unset — no workspace to measure>"
    return 1
  fi
  err_file="$(mktemp "${TMPDIR:-/tmp}/drover-isolation-err.XXXXXX")" || err_file=/dev/null
  ISOLATION_RAW="$(git -C "$WS" status --porcelain 2>"$err_file")" || git_rc=$?
  err_txt="$(cat "$err_file" 2>/dev/null || true)"
  [ "$err_file" = /dev/null ] || rm -f "$err_file"
  if [ "$git_rc" -ne 0 ]; then
    ISOLATION_RAW="<UNMEASURABLE: \`git -C $WS status --porcelain\` exited $git_rc>
$err_txt"
    return 1
  fi
  filtered="$(printf '%s\n' "$ISOLATION_RAW" |
    grep -Ev '(^[[:space:]]*$|__pycache__/|\.pytest_cache/|\.pyc$|\.orig$)' || true)"
  [ -z "$filtered" ]
}

# --- report ----------------------------------------------------------------
# Every one of these is a silent no-op when REPORT is unset, so the fake tier
# and simup.sh can call them freely.

lib::report_open() { # PATH TITLE
  REPORT="$1"
  export REPORT
  mkdir -p "$(dirname "$REPORT")"
  {
    echo "# $2"
    echo
  } >"$REPORT"
}

lib::report_section() { # HEADING
  [ -n "${REPORT:-}" ] || return 0
  {
    echo
    echo "## $1"
    echo
  } >>"$REPORT"
}

lib::report_line() { # TEXT
  [ -n "${REPORT:-}" ] || return 0
  echo "$1" >>"$REPORT"
}

lib::report_code() { # TEXT
  [ -n "${REPORT:-}" ] || return 0
  {
    echo '```'
    printf '%s\n' "$1"
    echo '```'
  } >>"$REPORT"
}

lib::report_cmd() { # LABEL CMD...
  [ -n "${REPORT:-}" ] || return 0
  local label="$1"
  shift
  local out rc=0
  # `out=$(...)` on its own line, then `rc=$?`, would abort the WHOLE script
  # under `set -e` the instant the recorded command failed — i.e. exactly when
  # the forensics matter. An `||` list is exempt from errexit, so a failing
  # command becomes DATA. This is also what carries spec 4c's
  # `doctor --herd || true` and beat 2's `drover doctor || true`: evidence,
  # never a gate. After Task 7, `doctor --herd` exits non-zero by design.
  out="$("$@" 2>&1)" || rc=$?
  lib::report_section "$label (exit $rc)"
  lib::report_code "$out"
}
