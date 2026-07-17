#!/usr/bin/env python3
"""Scripted stand-in for an AI CLI agent. Speaks the drover protocol:
join -> receive loop -> claim/do/done (workers, coders) or review/pass
(reviewer) or assign/integrate/goal-done (orchestrator).

drover launches each agent in the pane cwd it assigned (workers/coders get
their own git worktree; orchestrator/reviewer run in the shared root tree).

CLI-JSON reality (verified against the real binary):
  * `receive --json`, `agents --json`, `task list --json` all emit
    NEWLINE-DELIMITED JSON (one object per line) — NOT a JSON array. Parse
    every one of them line-by-line (see `ndjson`).
  * `task show --json` does not exist; the doer for a task is read straight
    off `task list --json` (`assigned_to`), so we never need it.
  * `drover goal` reports completion as `STATUS: complete`, and the finished
    goal is set with `drover goal done`.

Integration recipe (Albert-approved correction): the rebase MUST run INSIDE
the doer's worktree — git refuses to check out a branch that is already live
in another worktree — then main fast-forwards from the root tree:
    git -C .drover/worktrees/<doer> rebase main
    git checkout main
    git merge --ff-only drover/<doer>
This matches src/roles/orchestrator.md doctrine.
"""
import json
import os
import pathlib
import subprocess
import sys
import time

# drover binary: explicit env wins; otherwise fall back to the release build
# next to this sim (../target/release/drover) so the agent works even if the
# tmux server did not propagate our environment.
_DEFAULT_BIN = pathlib.Path(__file__).resolve().parent.parent / "target" / "release" / "drover"
DROVER = os.environ.get("DROVER_BIN") or str(_DEFAULT_BIN)

ROLE, AGENT_ID = sys.argv[1], sys.argv[2]

# Workspace root (where the store + .drover/worktrees live). For the
# orchestrator/reviewer the pane cwd already IS the workspace; workers run
# from their worktree but every `drover` call still resolves the workspace by
# walking up to `.drover`, so this only needs to be exact for the orchestrator
# (which integrates via `.drover/worktrees/<doer>` relative to WS).
WS = pathlib.Path(os.environ.get("DROVER_WS") or ".").resolve()

# How many writing agents (worker/coder) the orchestrator must see before it
# assigns — the sim roster has two (worker-1, coder-1).
EXPECTED_DOERS = int(os.environ.get("SIM_DOERS", "2"))

# Whole-mission budget. drover's own default agent lease is 15 min; the sim is
# far quicker, so cap the loops well under that.
DEADLINE = time.time() + int(os.environ.get("SIM_DEADLINE", "120"))
RECV_TIMEOUT = os.environ.get("SIM_RECV_TIMEOUT", "5")


def log(msg):
    print(f"[{AGENT_ID}] {msg}", flush=True)


def drover(*args, check=True):
    r = subprocess.run([DROVER, *args], cwd=str(WS), capture_output=True, text=True)
    if check and r.returncode != 0:
        log(f"drover {' '.join(args)} FAILED: {r.stderr.strip()}")
    return r


def ndjson(text):
    """Parse newline-delimited JSON into a list of objects (drover's --json)."""
    out = []
    for line in (text or "").splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            out.append(json.loads(line))
        except json.JSONDecodeError:
            pass
    return out


def receive():
    """Block briefly for inbox messages; return them as a list of envelopes."""
    r = drover("receive", AGENT_ID, "--wait", "--timeout", RECV_TIMEOUT, "--json", check=False)
    return ndjson(r.stdout)


def all_tasks():
    return ndjson(drover("task", "list", "--json", check=False).stdout)


def my_queued_tasks():
    return [t for t in all_tasks()
            if t.get("status") == "queued" and t.get("assigned_to") == AGENT_ID]


def tasks_in_review():
    return [t for t in all_tasks() if t.get("status") == "review"]


def active_agents():
    return ndjson(drover("agents", "--json", check=False).stdout)


def role_of(agent):
    return agent.get("role")


def find_agent(role):
    for a in active_agents():
        if role_of(a) == role:
            return a.get("id")
    return None


# --------------------------------------------------------------------------

drover("join", AGENT_ID, "--role", ROLE, check=False)
log(f"joined as {ROLE} (cwd={os.getcwd()})")


def run_worker():
    cwd = pathlib.Path.cwd()  # our isolated worktree, provisioned by `drover up`
    while time.time() < DEADLINE:
        try:
            receive()
            for t in my_queued_tasks():
                tid = t["id"]
                drover("task", "claim", AGENT_ID, tid, check=False)
                artifact = cwd / f"{AGENT_ID}-{tid}.txt"
                artifact.write_text(f"work by {AGENT_ID} for {tid}\n")
                subprocess.run(
                    f"git add -A && git commit -m 'feat: {tid} by {AGENT_ID}'",
                    shell=True, cwd=str(cwd),
                    stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                )
                drover("task", "done", AGENT_ID, tid, "--summary",
                       f"committed {artifact.name} on branch drover/{AGENT_ID}", check=False)
                log(f"committed {artifact.name} on drover/{AGENT_ID}")
        except Exception as e:  # transient contention: retry next loop
            log(f"worker loop error (retrying): {e}")


def run_reviewer():
    while time.time() < DEADLINE:
        try:
            receive()
            for t in tasks_in_review():
                drover("task", "pass", AGENT_ID, t["id"],
                       "--note", "verified branch commit exists", check=False)
                log(f"passed {t['id']}")
        except Exception as e:
            log(f"reviewer loop error (retrying): {e}")


def integrate(doer):
    """Fold the doer's branch into main. Rebase runs INSIDE the doer's
    worktree (git refuses to check out a live branch), then main ffs forward."""
    recipe = (
        f"git -C .drover/worktrees/{doer} rebase main && "
        f"git checkout main && "
        f"git merge --ff-only drover/{doer}"
    )
    r = subprocess.run(recipe, shell=True, cwd=str(WS), capture_output=True, text=True)
    if r.returncode != 0:
        log(f"INTEGRATE {doer} FAILED:\n{r.stdout}\n{r.stderr}")
        return False
    log(f"integrated drover/{doer} -> main")
    return True


def run_orchestrator():
    created = {}       # task_id -> doer
    integrated = set()  # doers whose branch is merged into main
    assigned = False

    while time.time() < DEADLINE:
        msgs = receive()

        if not assigned:
            doers = [a["id"] for a in active_agents() if role_of(a) in ("worker", "coder")]
            if len(doers) >= EXPECTED_DOERS:
                for d in sorted(doers):
                    drover("task", "create", AGENT_ID, d,
                           "--title", f"produce artifact ({d})",
                           "--body", "write your file, commit on your branch", check=False)
                # Map the tasks we just created to their doers.
                created = {t["id"]: t["assigned_to"] for t in all_tasks()
                           if t.get("created_by") == AGENT_ID and t.get("assigned_to") in doers}
                assigned = True
                log(f"assigned {len(created)} tasks to {sorted(doers)}")

        for m in msgs:
            body = m.get("content", "")
            if body.startswith("REVIEW"):
                tid = body.split()[1].rstrip(":")
                rev = find_agent("reviewer")
                if rev:
                    drover("send", AGENT_ID, rev, f"review {tid}", check=False)
            elif body.startswith("PASSED"):
                tid = body.split()[1].rstrip(":")
                doer = created.get(tid)
                if doer is None:  # fall back to the live task record
                    doer = next((t.get("assigned_to") for t in all_tasks() if t.get("id") == tid), None)
                if doer and doer not in integrated:
                    if integrate(doer):
                        integrated.add(doer)

        # Done only when every task we created is reviewed-done AND its branch
        # is actually merged. Task status flips to "done" the moment the
        # reviewer passes — BEFORE we integrate — so status alone would let us
        # finish with an un-merged branch. Gate on `integrated` too.
        if assigned and created:
            by_id = {t["id"]: t for t in all_tasks()}
            if all(by_id.get(tid, {}).get("status") in ("done", "cancelled")
                   and doer in integrated
                   for tid, doer in created.items()):
                drover("goal", "done", "sim mission complete", check=False)
                log("goal done")
                return


if ROLE in ("worker", "coder"):
    run_worker()
elif ROLE == "reviewer":
    run_reviewer()
elif ROLE == "orchestrator":
    run_orchestrator()
else:
    log(f"unknown role {ROLE}; idling")

log("exiting")
