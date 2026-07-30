use assert_cmd::Command;
use predicates::prelude::*;
use std::path::Path;

fn drover(dir: &Path) -> Command {
    let mut cmd = Command::cargo_bin("drover").unwrap();
    cmd.current_dir(dir);
    // Keep setup from touching the real home directory during tests.
    cmd.env("HOME", dir);
    cmd.env("PATH", std::env::var("PATH").unwrap_or_default());
    cmd
}

fn init_workspace(dir: &Path) {
    drover(dir).arg("init").assert().success();
}

/// A workspace that is both a drover workspace AND a git repo — isolation
/// (`gitspace::provision`) requires a real `.git`, so plain `tempdir()` +
/// `init_workspace()` (used by every other test) is not enough here.
fn temp_git_workspace() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    for args in [
        vec!["init", "-b", "main"],
        vec!["config", "user.email", "t@t"],
        vec!["config", "user.name", "t"],
        vec!["commit", "--allow-empty", "-m", "root"],
    ] {
        assert!(std::process::Command::new("git")
            .current_dir(tmp.path())
            .args(&args)
            .status()
            .unwrap()
            .success());
    }
    init_workspace(tmp.path());
    tmp
}

fn join(dir: &Path, id: &str, role: &str) {
    drover(dir)
        .args(["join", id, "--role", role])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!("Joined as {id}")));
}

fn create_task(dir: &Path, from: &str, to: &str, title: &str) -> String {
    let output = drover(dir)
        .args([
            "task", "create", from, to, "--title", title, "--body", "body",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    // "Created task t-xxxxxx for ..."
    stdout
        .split_whitespace()
        .find(|w| w.starts_with("t-"))
        .expect("task id in output")
        .to_string()
}

/// `backlog list --json` is JSONL — one object per line, like `task list --json`.
fn backlog_json(dir: &Path, all: bool) -> Vec<serde_json::Value> {
    let mut cmd = drover(dir);
    cmd.args(["backlog", "list", "--json"]);
    if all {
        cmd.arg("--all");
    }
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "backlog list failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("one JSON object per line"))
        .collect()
}

#[test]
fn init_creates_workspace_layout() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    assert!(tmp.path().join(".drover/roles/orchestrator.md").exists());
    assert!(tmp.path().join(".drover/teams/dev.yaml").exists());
    assert!(tmp.path().join(".gitignore").exists());
    let gitignore = std::fs::read_to_string(tmp.path().join(".gitignore")).unwrap();
    assert!(gitignore.contains(".drover/"));
}

#[test]
fn join_prints_role_instructions_and_suffixes_duplicates() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    drover(tmp.path())
        .args(["join", "worker-1", "--role", "worker"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Role Instructions"));
    // Same ID again from a "different terminal" → suffixed.
    drover(tmp.path())
        .args(["join", "worker-1", "--role", "worker"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Joined as worker-1-2"));
}

#[test]
fn unknown_subcommand_joins_as_that_role() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    drover(tmp.path())
        .arg("cto")
        .assert()
        .success()
        .stdout(predicate::str::contains("Joined as cto (role: cto)"));
}

/// E2E-01-7. Measured in the first live run: an operator typed `drover tasks`
/// against a running four-agent herd and it registered a SIXTH agent. Nothing
/// failed — `doctor --herd` printed seven OKs with the phantom among them.
///
/// The assertion that matters is the ABSENCE: no agent row is created. A
/// refusal that still joined would pass a message-only test.
#[test]
fn a_mistyped_verb_is_refused_instead_of_joining_the_herd() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "worker-1", "worker");

    drover(tmp.path())
        .arg("tasks")
        .assert()
        .failure()
        .stderr(predicate::str::contains("did you mean `drover task`"))
        .stderr(predicate::str::contains("drover join tasks --role"));

    // The herd is exactly as composed — `tasks` is not on it.
    drover(tmp.path())
        .arg("agents")
        .assert()
        .success()
        .stdout(predicate::str::contains("worker-1"))
        .stdout(predicate::str::contains("tasks").not());
}

/// The complement, and the reason the threshold is 1: `drover <role>` is a
/// shipped feature, and refusing a legitimate role would trade one silent
/// defect for a loud one.
#[test]
fn a_role_that_merely_resembles_a_verb_still_joins() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    for role in ["qa", "ops", "lead", "docs"] {
        drover(tmp.path())
            .arg(role)
            .assert()
            .success()
            .stdout(predicate::str::contains(format!("Joined as {role}")));
    }
}

/// E2E-01-8. `roles/orchestrator.md` step 6 has said "DO NOT compile further
/// until the answer arrives" since v0.19.0, and P8 built
/// `Store::agent_is_awaiting_answer` on the assumption that askers block. In the
/// live run the orchestrator asked at 23:28:04 and was answered at 23:32:34 —
/// and in between published a full plan, took two ACKs, and let worker-2 commit
/// T1 against it. Nothing enforced the wait, so it was advice, and the model
/// took the other option.
///
/// The assertion is the WAIT itself, not the message: the process must still be
/// running after the answer would have been useful, and must exit only once the
/// reply lands.
#[test]
fn ask_blocks_until_the_operator_answers() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "orch", "orchestrator");

    let bin = assert_cmd::cargo::cargo_bin("drover");
    let mut child = std::process::Command::new(&bin)
        .current_dir(tmp.path())
        .env("HOME", tmp.path())
        .args([
            "ask",
            "arcade physics or realistic?",
            "--as",
            "orch",
            "--default",
            "arcade",
            "--timeout",
            "60",
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();

    // Still blocked well after the old `ask` would have returned. 60s is the
    // deadline, so this window cannot reach the default.
    std::thread::sleep(std::time::Duration::from_millis(1500));
    assert!(
        child.try_wait().unwrap().is_none(),
        "ask returned before the answer — this is the defect"
    );

    let id = open_question_id(tmp.path());
    drover(tmp.path())
        .args(["reply", &id.to_string(), "realistic"])
        .assert()
        .success();

    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("ANSWER: realistic"),
        "the blocked asker must be handed the answer: {}",
        String::from_utf8_lossy(&out.stdout)
    );
}

/// The deadline half. Blocking with no way out is what let one unanswered
/// question hold the live herd four hours past an agreed 45-minute ceiling, so
/// the wait always terminates — on the value the asker itself nominated.
#[test]
fn an_unanswered_ask_falls_back_to_its_default_and_says_so() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "orch", "orchestrator");

    drover(tmp.path())
        .args([
            "ask",
            "arcade physics or realistic?",
            "--as",
            "orch",
            "--default",
            "arcade",
            "--timeout",
            "1",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("TIMED OUT"))
        .stdout(predicate::str::contains("arcade"));

    // Resolved, not abandoned: an open question keeps exempting its asker from
    // every staleness sweep, and lets an operator deliver a decision minutes
    // after the herd has built on the other one.
    drover(tmp.path())
        .args(["inbox"])
        .assert()
        .success()
        .stdout(predicate::str::contains("arcade physics or realistic?").not());

    // And the chronicle says a TIMER decided it, not a human — the operator has
    // to be able to find every decision made in their absence. `question_answered`
    // here would make `drover tail`, the dash and the GUI feed all claim a person
    // chose something nobody chose.
    drover(tmp.path())
        .args(["tail"])
        .assert()
        .success()
        .stdout(predicate::str::contains("question_defaulted"))
        .stdout(predicate::str::contains("question_answered").not());
}

/// A blocking call with no fallback is the failure mode, so the pair is refused
/// at the CLI rather than left to doctrine — which had already asked for a
/// default in every carrier, and been ignored.
#[test]
fn a_waiting_ask_refuses_to_run_without_a_fallback() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "orch", "orchestrator");

    drover(tmp.path())
        .args(["ask", "arcade or realistic?", "--as", "orch"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--default"))
        .stderr(predicate::str::contains("--no-wait"));

    // Refused means nothing was recorded — no half-asked question left behind.
    drover(tmp.path())
        .args(["inbox"])
        .assert()
        .success()
        .stdout(predicate::str::contains("arcade or realistic?").not());
}

/// The id of the single open question, read the way an operator would.
/// `inbox --json` emits NDJSON — one object per line, not an array.
fn open_question_id(dir: &Path) -> i64 {
    let out = drover(dir).args(["inbox", "--json"]).output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<&str> = stdout.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(
        lines.len(),
        1,
        "expected exactly one open question:\n{stdout}"
    );
    let v: serde_json::Value = serde_json::from_str(lines[0]).expect("inbox --json shape");
    v["id"].as_i64().expect("question id")
}

#[test]
fn send_receive_cycle() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "manager", "manager");
    join(tmp.path(), "worker-1", "worker");

    drover(tmp.path())
        .args(["send", "manager", "worker-1", "hello", "there"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Sent to worker-1"));

    drover(tmp.path())
        .args(["receive", "worker-1"])
        .assert()
        .success()
        .stdout(predicate::str::contains("hello there"));

    // Second receive: inbox is drained.
    drover(tmp.path())
        .args(["receive", "worker-1"])
        .assert()
        .success()
        .stdout(predicate::str::contains("No new messages"));
}

#[test]
fn broadcast_reaches_everyone_but_sender() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "manager", "manager");
    join(tmp.path(), "worker-1", "worker");
    join(tmp.path(), "worker-2", "worker");

    drover(tmp.path())
        .args(["send", "manager", "@all", "rally"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Broadcast to 2 agents"));
}

#[test]
fn full_task_lifecycle_pass() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "manager", "manager");
    join(tmp.path(), "worker-1", "worker");
    join(tmp.path(), "inspector", "inspector");

    let task_id = create_task(tmp.path(), "manager", "worker-1", "build feature");

    drover(tmp.path())
        .args(["task", "claim", "worker-1", &task_id])
        .assert()
        .success();
    drover(tmp.path())
        .args(["task", "done", "worker-1", &task_id, "--summary", "done"])
        .assert()
        .success();

    // The creator hears about the finish automatically.
    drover(tmp.path())
        .args(["receive", "manager"])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!("REVIEW {task_id}")));

    drover(tmp.path())
        .args(["task", "pass", "inspector", &task_id, "--note", "verified"])
        .assert()
        .success();

    // Both manager and worker hear the verdict automatically.
    drover(tmp.path())
        .args(["receive", "manager"])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!("PASSED {task_id}")));
    drover(tmp.path())
        .args(["receive", "worker-1"])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!("PASSED {task_id}")));

    drover(tmp.path())
        .args(["task", "show", &task_id])
        .assert()
        .success()
        .stdout(predicate::str::contains("status:    done"));
}

#[test]
fn failed_review_requeues_with_attempt_bump() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "manager", "manager");
    join(tmp.path(), "worker-1", "worker");
    join(tmp.path(), "inspector", "inspector");

    let task_id = create_task(tmp.path(), "manager", "worker-1", "build feature");
    drover(tmp.path())
        .args(["task", "claim", "worker-1", &task_id])
        .assert()
        .success();
    drover(tmp.path())
        .args(["task", "done", "worker-1", &task_id, "--summary", "done"])
        .assert()
        .success();
    drover(tmp.path())
        .args([
            "task",
            "fail",
            "inspector",
            &task_id,
            "--reason",
            "no tests",
        ])
        .assert()
        .success();

    // Requeued to the worker with attempts bumped, and a REWORK message waiting.
    drover(tmp.path())
        .args(["task", "show", &task_id])
        .assert()
        .success()
        .stdout(predicate::str::contains("status:    queued"))
        .stdout(predicate::str::contains("attempts:  1"));
    drover(tmp.path())
        .args(["receive", "worker-1"])
        .assert()
        .success()
        .stdout(predicate::str::contains("REWORK"));
}

#[test]
fn wrong_agent_cannot_claim() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "manager", "manager");
    join(tmp.path(), "worker-1", "worker");
    join(tmp.path(), "worker-2", "worker");

    let task_id = create_task(tmp.path(), "manager", "worker-1", "build feature");
    drover(tmp.path())
        .args(["task", "claim", "worker-2", &task_id])
        .assert()
        .failure()
        .stderr(predicate::str::contains("assigned to worker-1"));
}

#[test]
fn goal_flow_and_stats() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "manager", "manager");

    drover(tmp.path())
        .args(["goal", "set", "ship", "it"])
        .assert()
        .success();
    drover(tmp.path())
        .args(["goal"])
        .assert()
        .success()
        .stdout(predicate::str::contains("GOAL: ship it"));
    drover(tmp.path())
        .args(["goal", "done", "shipped"])
        .assert()
        .success()
        .stdout(predicate::str::contains("GOAL COMPLETE"));
    drover(tmp.path())
        .arg("stats")
        .assert()
        .success()
        .stdout(predicate::str::contains("HERD STATS"));
}

#[test]
fn session_replacement_detected() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "manager", "manager");
    join(tmp.path(), "worker-1", "worker");
    // Simulate a second terminal stealing the ID: overwrite the DB token by
    // re-registering, but keep the OLD session file? drover writes the new
    // token to the same file, so instead corrupt the local file directly.
    std::fs::write(tmp.path().join(".drover/sessions/worker-1"), "stolen").unwrap();
    drover(tmp.path())
        .args(["send", "worker-1", "manager", "hi"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("Session replaced"));
}

#[test]
fn leave_archives_and_rejoin_reclaims_id() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "worker-1", "worker");
    drover(tmp.path())
        .args(["leave", "worker-1"])
        .assert()
        .success()
        .stdout(predicate::str::contains("archived"));
    // Re-join reactivates the SAME id (not worker-1-2), and a plain re-join
    // WITHOUT --role keeps the stored role instead of rewriting it to the id.
    drover(tmp.path())
        .args(["join", "worker-1"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Joined as worker-1 (role: worker)",
        ));
}

/// `leave` means the agent is GONE, so the task it was holding must not be left
/// `claimed` behind a live 15-minute lease. The store test
/// (`store_p7_retire_tests`) pins the disposition; this pins the WIRING — that
/// `cmd_leave` calls `retire_agent` and not `unregister_agent` (the
/// restart-shaped archive `Herder::respawn` still uses). Nothing else in the
/// suite would notice that one-word regression, and the old output line —
/// "Unread work was preserved" — was exactly the lie it produced.
#[test]
fn leave_requeues_the_departing_agents_claimed_task() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "manager", "manager");
    join(tmp.path(), "worker-1", "worker");
    let task_id = create_task(tmp.path(), "manager", "worker-1", "build feature");
    drover(tmp.path())
        .args(["task", "claim", "worker-1", &task_id])
        .assert()
        .success();

    drover(tmp.path())
        .args(["leave", "worker-1"])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!("{task_id} requeued")));

    // Pinned (no target_role): back to queued with the lease dropped, still
    // assigned to worker-1 so the same id picks it up on its next join.
    drover(tmp.path())
        .args(["task", "show", &task_id])
        .assert()
        .success()
        .stdout(predicate::str::contains("status:    queued"))
        .stdout(predicate::str::contains("worker-1"));
}

/// The off switch, end to end. Until P7 the word `down` was NOT free: an
/// unrecognised subcommand is routed to clap's `external_subcommand`, so
/// `drover down` printed "Joined as down (role: down)." and wrote an agent row.
/// This pins the reclaimed meaning.
///
/// Deliberately host-independent. Agents joined from the CLI have `pane_id =
/// NULL` (`main.rs:cmd_join` passes `None`) and nothing recorded a dashboard or
/// spawn-time pane, so `herd.rs:teardown_panes` has zero candidates whether or
/// not a herdr server happens to be running on the machine under test — the
/// pane arm is covered by the unit tests with the recording fake. What is
/// asserted here is the half `down` owns outright: every agent archived, every
/// claimed task released, and the mission left intact.
///
/// ⚠ That extends to the **banner**, which is a claim about panes: it stays
/// `herd stopped` here on a machine with no herdr server only because
/// `herd.rs:StopReport::wholly_stopped` asks whether any KNOWN pane went
/// unaccounted for, not whether a pane host answered. A predicate keyed on the
/// host would make this assertion flip with the tester's environment — and
/// would report a partial stop over a pane that never existed.
#[test]
fn down_archives_the_herd_and_releases_its_claimed_tasks() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "manager", "manager");
    join(tmp.path(), "worker-1", "worker");
    let task_id = create_task(tmp.path(), "manager", "worker-1", "build feature");
    drover(tmp.path())
        .args(["task", "claim", "worker-1", &task_id])
        .assert()
        .success();

    drover(tmp.path())
        .arg("down")
        .assert()
        .success()
        .stdout(predicate::str::contains("herd stopped"))
        .stdout(predicate::str::contains("worker-1 archived"))
        .stdout(predicate::str::contains("manager archived"))
        .stdout(predicate::str::contains(format!("{task_id} requeued")));

    // No agent may be left `active`: the supervisor respawns dead-paned active
    // agents, so a `down` that skipped the archival would be undone by the very
    // next herder tick.
    drover(tmp.path())
        .args(["agents"])
        .assert()
        .success()
        .stdout(predicate::str::contains("worker-1").not());

    // State preserved — this is the whole difference between `down` and
    // `clean`. The task is still there, just released from its dead lease.
    drover(tmp.path())
        .args(["task", "show", &task_id])
        .assert()
        .success()
        .stdout(predicate::str::contains("status:    queued"));

    // Idempotent, and a genuine no-op rather than a tolerated failure. The
    // second `down` sees an all-archived herd, and `unregister_agent`
    // hard-errors on an already-archived id — a loop that retired those rows
    // anyway would report "partially stopped" and a per-agent warning here,
    // every time an operator typed the command twice.
    drover(tmp.path())
        .arg("down")
        .assert()
        .success()
        .stdout(predicate::str::contains("Nothing to stop"));
}

/// Exit 0 with nothing running. `down` will most often be typed exactly here —
/// twice in a row, or after a crash — and `herd.rs:observer_host` returns `None`
/// whenever the herdr server is down. That is "nothing to stop", not an error;
/// an off switch that errors when the thing is already off is not trustworthy.
#[test]
fn down_on_a_workspace_that_never_started_exits_zero() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    drover(tmp.path())
        .arg("down")
        .assert()
        .success()
        .stdout(predicate::str::contains("Nothing to stop"));
}

/// `down` resolves its workspace with `find_workspace()`, which walks UP, and
/// not with `std::env::current_dir()` — the call `Command::Up` uses.
///
/// Measured with `current_dir()` substituted in: this exact case dies with
/// *"failed to open database: …/crate/src/.drover/herd.db … unable to open
/// database file"*, because sqlite will not create a file in a directory that
/// does not exist. The quieter half of the same bug is the one that matters in
/// the field — an agent's worktree DOES have a nested `.drover/` (join doctrine
/// has every agent run `drover init`, see `main.rs:cmd_init`), so there
/// `open_store` would succeed against a fresh empty database and `down` would
/// report a herd of nobody while the real one kept running.
#[test]
fn down_finds_the_workspace_from_a_subdirectory() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "worker-1", "worker");
    let sub = tmp.path().join("crate").join("src");
    std::fs::create_dir_all(&sub).unwrap();

    drover(&sub)
        .arg("down")
        .assert()
        .success()
        .stdout(predicate::str::contains("worker-1 archived"));

    // And it did not leave a decoy workspace behind in the subdirectory.
    assert!(!sub.join(".drover").exists());
}

#[test]
fn traversal_and_junk_agent_ids_are_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    for bad in ["../../evil", "/etc/passwd", "a/b", "-flag", "@all", ""] {
        drover(tmp.path())
            .args(["join", bad, "--role", "worker"])
            .assert()
            .failure();
    }
    // Nothing escaped the sessions dir.
    assert!(!tmp.path().join("evil").exists());
}

#[test]
fn done_tasks_cannot_be_requeued() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "manager", "manager");
    join(tmp.path(), "worker-1", "worker");
    let task_id = create_task(tmp.path(), "manager", "worker-1", "feature");
    drover(tmp.path())
        .args(["task", "claim", "worker-1", &task_id])
        .assert()
        .success();
    drover(tmp.path())
        .args(["task", "done", "worker-1", &task_id, "--summary", "ok"])
        .assert()
        .success();
    drover(tmp.path())
        .args(["task", "pass", "manager", &task_id])
        .assert()
        .success();
    drover(tmp.path())
        .args(["task", "requeue", &task_id])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot requeue"));
}

#[test]
fn goal_reopen_clears_completion() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "manager", "manager");
    drover(tmp.path())
        .args(["goal", "set", "first"])
        .assert()
        .success();
    drover(tmp.path())
        .args(["goal", "done", "shipped"])
        .assert()
        .success();
    drover(tmp.path())
        .args(["goal", "set", "second"])
        .assert()
        .success();
    // The new goal must NOT report complete (and never complete-in-1970).
    drover(tmp.path())
        .args(["goal"])
        .assert()
        .success()
        .stdout(predicate::str::contains("GOAL: second"))
        .stdout(predicate::str::contains("complete").not());
}

#[test]
fn plan_sets_goal_and_mode() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    drover(tmp.path())
        .args(["plan", "ship the demo"])
        .assert()
        .success();
    let out = drover(tmp.path()).args(["goal"]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("ship the demo"));
    assert!(
        text.contains("mode: plan"),
        "goal should print its mode: {text}"
    );
}

#[test]
fn prompt_without_orchestrator_fails_helpfully() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    drover(tmp.path())
        .args(["prompt", "fix the login flow"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("no orchestrator online"));
}

#[test]
fn archived_agent_cannot_act() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "manager", "manager");
    join(tmp.path(), "worker-1", "worker");
    drover(tmp.path())
        .args(["leave", "worker-1"])
        .assert()
        .success();
    drover(tmp.path())
        .args(["send", "worker-1", "manager", "hi"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("archived"));
}

#[test]
fn tail_shows_events() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "manager", "manager");
    drover(tmp.path())
        .args(["tail", "--limit", "10"])
        .assert()
        .success()
        .stdout(predicate::str::contains("join"));
}

#[test]
fn clean_wipes_state() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "manager", "manager");
    drover(tmp.path()).arg("clean").assert().success();
    assert!(!tmp.path().join(".drover/herd.db").exists());
    drover(tmp.path())
        .arg("agents")
        .assert()
        .success()
        .stdout(predicate::str::contains("No agents online"));
}

/// The live-herd refusal has its OWN escape hatch, kept distinct from `--force`
/// (which means "also delete unmerged `drover/*` branches" — overloading it
/// would have made the only escape a command that destroys the agents' work).
/// This pins that the flag exists and still wipes; the refusal itself is
/// unit-tested against a recording pane host in `herd.rs`, because a CLI test
/// cannot fabricate a live pane without a real pane host.
#[test]
fn clean_orphan_panes_is_a_separate_flag_from_force() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "manager", "manager");
    drover(tmp.path())
        .args(["clean", "--orphan-panes"])
        .assert()
        .success();
    assert!(!tmp.path().join(".drover/herd.db").exists());
}

#[test]
fn init_creates_config_and_loadouts() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    assert!(tmp.path().join(".drover/drover.yml").exists());
    assert!(tmp.path().join(".drover/loadouts/worker.yml").exists());
    assert!(tmp
        .path()
        .join(".drover/loadouts/orchestrator.yml")
        .exists());
    drover(tmp.path())
        .arg("config")
        .assert()
        .success()
        .stdout(predicate::str::contains("host: herdr"));
}

#[test]
fn loadout_set_show_and_join_briefing() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    drover(tmp.path())
        .args(["loadout", "set", "worker", "--model", "sonnet"])
        .assert()
        .success();
    drover(tmp.path())
        .args(["loadout", "perk-add", "worker", "Ship", "with", "tests"])
        .assert()
        .success();
    drover(tmp.path())
        .args(["loadout", "show", "worker"])
        .assert()
        .success()
        .stdout(predicate::str::contains("sonnet"))
        .stdout(predicate::str::contains("Ship with tests"));
    // The perk is briefed on join, after the role instructions.
    drover(tmp.path())
        .args(["join", "worker-1", "--role", "worker"])
        .assert()
        .success()
        .stdout(predicate::str::contains("=== Loadout ==="))
        .stdout(predicate::str::contains("Ship with tests"));
    // Removing it by number un-equips.
    drover(tmp.path())
        .args(["loadout", "perk-rm", "worker", "1"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Unequipped"));
}

#[test]
fn loadout_rejects_traversal_class_names() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    for bad in ["../../evil", "a/b", "..", "-flag"] {
        drover(tmp.path())
            .args(["loadout", "show", bad])
            .assert()
            .failure();
    }
}

#[test]
fn join_normalizes_legacy_role_names() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    drover(tmp.path())
        .args(["join", "m1", "--role", "manager"])
        .assert()
        .success();
    let out = drover(tmp.path())
        .args(["agents", "--json"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("\"role\":\"orchestrator\""), "got: {text}");
}

#[test]
fn clean_prunes_worktrees_and_reports() {
    let ws = temp_git_workspace();
    // Provision directly through the library path `up()` uses for writing agents.
    let dir = drover::gitspace::provision(ws.path(), "worker-1").unwrap();
    assert!(dir.exists());
    drover(ws.path())
        .args(["clean", "--force"])
        .assert()
        .success();
    assert!(!dir.exists(), "worktree must be pruned by clean");
}

#[test]
fn doctor_prints_runtime_capability_table() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    drover(tmp.path())
        .arg("doctor")
        .assert()
        .success()
        .stdout(predicate::str::contains("RUNTIME CAPABILITIES"))
        .stdout(predicate::str::contains("claude"));
}

/// `doctor --herd` narrows to the herd-state section and exits 0 on a clean
/// workspace. It must print every OK: line and none of the environment sections.
///
/// ⚠ P8 — it asserted FIVE while its comment claimed completeness, and the
/// sixth line it was missing is not one of `doctor::herd_checks`' at all:
/// `main.rs:cmd_doctor` prints `OK: no orphaned tasks on archived agents`
/// inline, above the loop, so a regression there was invisible here. All seven
/// now, and the count is the reason this comment names the source of each.
#[test]
fn doctor_herd_narrows_output_and_succeeds_on_a_clean_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    drover(tmp.path())
        .args(["doctor", "--herd"])
        .assert()
        .success()
        .stdout(predicate::str::contains("HERD"))
        // `cmd_doctor`'s own inline advisory, not a `herd_checks` entry.
        .stdout(predicate::str::contains(
            "OK: no orphaned tasks on archived agents",
        ))
        // Spec section 6 requires this test to prove EVERY OK: line prints,
        // so assert all six checks rather than a sample.
        .stdout(predicate::str::contains(
            "OK: no started task has an unsatisfied prerequisite",
        ))
        .stdout(predicate::str::contains(
            "OK: no agent holds more than one open task",
        ))
        .stdout(predicate::str::contains(
            "OK: no archived agent holds a live lease",
        ))
        .stdout(predicate::str::contains(
            "OK: no routed task is both assigned and blocked",
        ))
        .stdout(predicate::str::contains("OK: no dependency cycles"))
        .stdout(predicate::str::contains(
            "OK: every unanswered question still has an agent waiting for it",
        ))
        .stdout(predicate::str::contains("RUNTIME CAPABILITIES").not());
}

/// Plain `doctor` is unchanged: it still prints the environment sections and
/// still succeeds.
#[test]
fn plain_doctor_still_prints_the_environment_sections() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    drover(tmp.path())
        .args(["doctor"])
        .assert()
        .success()
        .stdout(predicate::str::contains("RUNTIME CAPABILITIES"))
        .stdout(predicate::str::contains("HERD"));
}

/// A FAIL-tier violation exits NON-ZERO with the FAIL: line on stdout and the
/// summary on stderr. This is new behaviour — before P5 no logical check in the
/// codebase could produce a non-zero exit.
#[test]
fn doctor_herd_exits_non_zero_on_a_fail_tier_violation() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "orchestrator", "orchestrator");
    join(tmp.path(), "worker-1", "worker");

    let prereq = create_task(tmp.path(), "orchestrator", "worker-1", "prereq");
    let out = drover(tmp.path())
        .args([
            "task",
            "create",
            "orchestrator",
            "worker-1",
            "--title",
            "blocked",
            "--body",
            "b",
            "--after",
            &prereq,
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "create failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let blocked = String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .find(|w| w.starts_with("t-"))
        .expect("task id in output")
        .to_string();

    // claim_task refuses a blocked claim, so force the illegal state directly.
    let store = drover::open_store(tmp.path()).unwrap();
    drop(store);
    let db = tmp.path().join(".drover").join("herd.db");
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute(
            "UPDATE tasks SET status = 'claimed' WHERE id = ?1",
            rusqlite::params![blocked],
        )
        .unwrap();

    drover(tmp.path())
        .args(["doctor", "--herd"])
        .assert()
        .failure()
        .stdout(predicate::str::contains(format!("FAIL: task {blocked}")))
        .stderr(predicate::str::contains("herd invariant violation"));
}

/// C8's regression guard at the CLI boundary: two tasks pinned to one agent is
/// a doctrine-sanctioned state (orchestrator.md instructs the pinned form), so
/// it prints WARN: and STILL EXITS 0. If this ever fails, someone has promoted
/// a WARN to the FAIL tier and `doctor --herd` now refuses a legitimate herd.
#[test]
fn doctor_herd_warns_but_still_succeeds_on_two_tasks_pinned_to_one_agent() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "orchestrator", "orchestrator");
    join(tmp.path(), "worker-1", "worker");
    create_task(tmp.path(), "orchestrator", "worker-1", "one");
    create_task(tmp.path(), "orchestrator", "worker-1", "two");

    drover(tmp.path())
        .args(["doctor", "--herd"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "WARN: agent worker-1 holds 2 open tasks",
        ));
}

/// P6 §6.5: an on-disk brief that differs from this binary's builtin is an
/// ADVISORY. It names the role, points at `drover init --refresh-roles`, and
/// `doctor` still exits 0 — drover cannot tell "customized on purpose" from
/// "predates the upgrade", and customization is a documented feature, so per the
/// P5 doctrine this can never touch the exit code.
#[test]
fn doctor_warns_on_a_customized_on_disk_brief_and_still_exits_zero() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    let brief = tmp.path().join(".drover").join("roles").join("worker.md");
    let original = std::fs::read_to_string(&brief).unwrap();
    std::fs::write(
        &brief,
        format!("{original}\nLocal house rule: ship small.\n"),
    )
    .unwrap();

    drover(tmp.path())
        .args(["doctor"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "WARN: on-disk brief .drover/roles/worker.md differs from this binary's builtin",
        ))
        .stdout(predicate::str::contains("drover init --refresh-roles"));
}

/// The other half of the claim: an untouched workspace is silent. Asserted on
/// the SPECIFIC line — `contains("WARN")` is unconditionally true of plain
/// `doctor` output (the pane-host advisory), so it would pass either way.
#[test]
fn doctor_is_silent_about_briefs_on_an_untouched_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    drover(tmp.path())
        .args(["doctor"])
        .assert()
        .success()
        .stdout(predicate::str::contains("on-disk brief").not());
}

/// `--herd` narrows to the herd-state section, and the brief advisory is an
/// environment check: it must not print there.
#[test]
fn doctor_herd_does_not_print_the_brief_advisory() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    let brief = tmp.path().join(".drover").join("roles").join("coder.md");
    std::fs::write(&brief, "rewritten from scratch\n").unwrap();

    drover(tmp.path())
        .args(["doctor", "--herd"])
        .assert()
        .success()
        .stdout(predicate::str::contains("on-disk brief").not());
}

/// ⚠ `find_workspace()` walks UP, and `/private/tmp/.drover` exists on at least
/// one developer machine. A "no workspace" test that merely runs somewhere
/// temporary can silently find a real workspace and pass for the wrong reason,
/// so the precondition is ASSERTED, not assumed.
fn assert_no_workspace_above(dir: &Path) {
    let mut probe = dir.to_path_buf();
    loop {
        assert!(
            !probe.join(".drover").exists(),
            "precondition failed: {} contains a .drover, so find_workspace() would find it",
            probe.display()
        );
        if !probe.pop() {
            break;
        }
    }
}

/// `doctor` on a fresh clone — the moment the diagnosis is most wanted — used to
/// exit 1 with "Not a drover workspace" and print nothing at all. The machine
/// half now runs anywhere; only the herd half needs a workspace.
#[test]
fn doctor_without_a_workspace_still_diagnoses_the_machine() {
    let tmp = tempfile::tempdir().unwrap();
    assert_no_workspace_above(tmp.path());
    drover(tmp.path())
        .arg("doctor")
        .assert()
        .success()
        .stdout(predicate::str::contains("RUNTIME CAPABILITIES"))
        .stdout(predicate::str::contains("drover init"));
}

/// `doctor --herd` is inherently workspace-scoped, so with no workspace it still
/// errors — printing an empty herd report would be worse than refusing.
#[test]
fn doctor_herd_without_a_workspace_still_errors() {
    let tmp = tempfile::tempdir().unwrap();
    assert_no_workspace_above(tmp.path());
    drover(tmp.path())
        .args(["doctor", "--herd"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("drover init"));
}

/// The machine half must not CREATE the workspace it did not find. `open_store`
/// mutates disk — a bare `drover doctor --herd` in a directory with an empty
/// `.drover/` leaves a fresh 61440-byte herd.db behind — so a doctor that ran it
/// speculatively would turn a diagnosis into a write.
#[test]
fn doctor_without_a_workspace_creates_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    assert_no_workspace_above(tmp.path());
    drover(tmp.path()).arg("doctor").assert().success();
    assert!(
        !tmp.path().join(".drover").exists(),
        "doctor is a diagnosis, not an init"
    );
}

/// The advisory is INFALLIBLE: an unreadable brief (here, invalid UTF-8) warns
/// naming the role and still exits 0. A `?` on the read would have surfaced as
/// an `Err` — a channel the WARN/FAIL severity tier does not govern — and would
/// have changed the exit code through the back door.
#[test]
fn doctor_survives_a_brief_that_is_not_valid_utf8() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    let brief = tmp.path().join(".drover").join("roles").join("reviewer.md");
    std::fs::write(&brief, [0x68, 0x69, 0xff, 0xfe, 0x0a]).unwrap();

    drover(tmp.path())
        .args(["doctor"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "WARN: on-disk brief .drover/roles/reviewer.md differs from this binary's builtin",
        ));
}

#[test]
fn loadout_subagent_add_rm_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".drover")).unwrap();

    // add a bundled subagent to coder
    assert_cmd::Command::cargo_bin("drover")
        .unwrap()
        .args(["loadout", "subagent-add", "coder", "code-architect"])
        .current_dir(dir.path())
        .assert()
        .success();

    // show reflects it
    assert_cmd::Command::cargo_bin("drover")
        .unwrap()
        .args(["loadout", "show", "coder"])
        .current_dir(dir.path())
        .assert()
        .success()
        .stdout(predicates::str::contains("code-architect"));

    // remove it
    assert_cmd::Command::cargo_bin("drover")
        .unwrap()
        .args(["loadout", "subagent-rm", "coder", "code-architect"])
        .current_dir(dir.path())
        .assert()
        .success();

    // available lists the bundled names
    assert_cmd::Command::cargo_bin("drover")
        .unwrap()
        .args(["loadout", "subagents"])
        .current_dir(dir.path())
        .assert()
        .success()
        .stdout(predicates::str::contains("web-researcher"));
}

#[test]
fn backlog_add_takes_its_body_from_flag_file_or_stdin() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());

    drover(tmp.path())
        .args(["backlog", "add", "Inline", "--body", "from the flag"])
        .assert()
        .success()
        .stdout(predicate::str::contains("pending"));

    let plan = tmp.path().join("plan.md");
    std::fs::write(&plan, "from the file").unwrap();
    drover(tmp.path())
        .args(["backlog", "add", "Filed", "--file", plan.to_str().unwrap()])
        .assert()
        .success();

    drover(tmp.path())
        .args(["backlog", "add", "Piped", "--file", "-"])
        .write_stdin("from stdin")
        .assert()
        .success();

    // Neither flag: the body IS the title, and nothing is read from stdin —
    // the interactive form must never block on a terminal read (BACK-F03).
    drover(tmp.path())
        .args(["backlog", "add", "Bare", "--mode", "create"])
        .assert()
        .success();

    // An unquoted multi-word title joins, like `drover plan`/`create`/`prompt`.
    drover(tmp.path())
        .args(["backlog", "add", "compiler", "dependency", "extraction"])
        .assert()
        .success();

    let items = backlog_json(tmp.path(), true);
    assert_eq!(items.len(), 5);
    assert_eq!(items[0]["title"], "Inline");
    assert_eq!(items[0]["body"], "from the flag");
    assert_eq!(items[0]["mode"], "plan");
    assert!(items[0]["created_at"].is_i64(), "{:?}", items[0]);
    assert!(items[0].get("completed_at").is_none());
    assert!(items[0].get("result").is_none());
    assert!(items[0].get("started_goal_at").is_none());
    assert_eq!(items[1]["body"], "from the file");
    assert_eq!(items[2]["body"], "from stdin");
    assert_eq!(items[3]["body"], "Bare");
    assert_eq!(items[3]["mode"], "create");
    assert_eq!(items[4]["title"], "compiler dependency extraction");
    assert_eq!(items[4]["body"], "compiler dependency extraction");

    let id = items[0]["id"].as_str().unwrap();
    assert!(
        id.starts_with("b-") && id.len() == 8,
        "id must be b- + 6 base36 chars, got {id}"
    );

    // Bad mode is rejected before anything is written.
    drover(tmp.path())
        .args(["backlog", "add", "Nope", "--mode", "gated"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("plan or create"));
    assert_eq!(backlog_json(tmp.path(), true).len(), 5);

    // --body and --file together is a usage error, not a silent precedence.
    drover(tmp.path())
        .args(["backlog", "add", "Both", "--body", "x", "--file", "-"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("not both"));
    assert_eq!(backlog_json(tmp.path(), true).len(), 5);

    // `--file` failures name THIS flag and THIS content. The reader is shared
    // with `drover send`, and inheriting its "message file" / "message content"
    // wording sends the operator looking for a message they never sent.
    drover(tmp.path())
        .args(["backlog", "add", "Missing", "--file", "no-such-file.md"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--file"))
        .stderr(predicate::str::contains("no-such-file.md"))
        .stderr(predicate::str::contains("item body"))
        .stderr(predicate::str::contains("message").not());
    drover(tmp.path())
        .args(["backlog", "add", "Empty", "--file", "-"])
        .write_stdin("")
        .assert()
        .failure()
        .stderr(predicate::str::contains("--file"))
        .stderr(predicate::str::contains("item body"))
        .stderr(predicate::str::contains("message").not());
    assert_eq!(backlog_json(tmp.path(), true).len(), 5);
}

#[test]
fn backlog_add_holds_agent_created_items() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());

    drover(tmp.path())
        .args(["backlog", "add", "Operator item"])
        .assert()
        .success();
    drover(tmp.path())
        .args(["backlog", "add", "Agent item", "--as", "orchestrator-1"])
        .assert()
        .success()
        .stdout(predicate::str::contains("held"));

    let items = backlog_json(tmp.path(), true);
    // The held item comes with the advisory that names who queued it and the
    // one verb that promotes it — the operator's only cue that it will never
    // start on its own (D8).
    drover(tmp.path())
        .args(["backlog", "add", "Second agent item", "--as", "coder-2"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "agent-created by coder-2: run `drover backlog resume",
        ))
        .stdout(predicate::str::contains("to queue it."));
    // …and an operator-created item gets no such line.
    drover(tmp.path())
        .args(["backlog", "add", "Second operator item"])
        .assert()
        .success()
        .stdout(predicate::str::contains("agent-created").not());
    assert_eq!(items[0]["created_by"], "drover");
    assert_eq!(items[0]["status"], "pending");
    assert_eq!(items[1]["created_by"], "orchestrator-1");
    assert_eq!(items[1]["status"], "held");

    // D8: "Creation is logged either way" — for the operator AND the agent.
    // A best-effort log that nothing checks would make that claim untestable.
    drover(tmp.path())
        .args(["tail"])
        .assert()
        .success()
        .stdout(predicate::str::contains("backlog_item_added"))
        .stdout(predicate::str::contains("Operator item"))
        .stdout(predicate::str::contains("orchestrator-1"));
}

#[test]
fn backlog_list_hides_done_and_show_prints_the_full_body() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    std::fs::write(
        tmp.path().join(".drover").join("backlog.yml"),
        "version: 1\nitems:\n  - id: b-done01\n    title: Shipped thing\n    body: |\n      line one\n      line two\n    mode: plan\n    status: done\n    created_by: drover\n    created_at: 1753000000000\n    completed_at: 1753003600000\n    result: shipped it\n  - id: b-next01\n    title: Next thing\n    body: do the next thing\n    mode: create\n    status: pending\n    created_by: drover\n    created_at: 1753000100000\n",
    )
    .unwrap();

    // BACK-F04: the plain line carries id, status, mode, title AND creator.
    drover(tmp.path())
        .args(["backlog", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains("b-next01"))
        .stdout(predicate::str::contains("pending"))
        .stdout(predicate::str::contains("create"))
        .stdout(predicate::str::contains("Next thing"))
        .stdout(predicate::str::contains("drover"))
        .stdout(predicate::str::contains("b-done01").not());
    drover(tmp.path())
        .args(["backlog", "list", "--all"])
        .assert()
        .success()
        .stdout(predicate::str::contains("b-done01"));

    let open = backlog_json(tmp.path(), false);
    assert_eq!(open.len(), 1);
    let all = backlog_json(tmp.path(), true);
    assert_eq!(all.len(), 2);
    assert_eq!(all[0]["result"], "shipped it");
    assert!(all[0]["completed_at"].is_i64(), "{:?}", all[0]);
    assert!(all[0]["created_at"].is_i64(), "{:?}", all[0]);

    // The plain-text status word and the JSON status word are the SAME token,
    // because both come from `Status` — a rename in backlog.rs can never desync
    // the human column from the file. Cross-checked by pulling the column out
    // of the plain output and comparing it to the JSON field for the same item,
    // rather than by asserting a hardcoded word that is already pinned above:
    // a substring assertion would survive the column being dropped entirely.
    let plain = drover(tmp.path())
        .args(["backlog", "list", "--all"])
        .output()
        .unwrap()
        .stdout;
    let plain = String::from_utf8(plain).unwrap();
    for item in &all {
        let id = item["id"].as_str().unwrap();
        let line = plain
            .lines()
            .find(|l| l.contains(id))
            .unwrap_or_else(|| panic!("no plain line for {id}:\n{plain}"));
        // "[b-done01] done    plan   Shipped thing (by drover)"
        let column = line.split_whitespace().nth(1).unwrap();
        assert_eq!(
            column,
            item["status"].as_str().unwrap(),
            "plain-text status column and JSON status must be one token: {line}"
        );
    }

    // BACK-F05: the body is printed IN FULL, and the line structure of a
    // multi-line body survives. Two `contains` checks would also pass if the
    // body were joined onto one line, which is exactly the drift to catch.
    let shown = drover(tmp.path())
        .args(["backlog", "show", "b-done01"])
        .output()
        .unwrap()
        .stdout;
    let shown = String::from_utf8(shown).unwrap();
    assert!(
        shown.contains("  body:\n    line one\n    line two\n"),
        "body must keep its lines:\n{shown}"
    );
    assert!(shown.contains("shipped it"), "{shown}");

    drover(tmp.path())
        .args(["backlog", "show", "b-nope00"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("no backlog item with id b-nope00"));
}

#[test]
fn backlog_move_hold_resume_and_rm_reorder_the_queue() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    for title in ["First", "Second", "Third"] {
        drover(tmp.path())
            .args(["backlog", "add", title])
            .assert()
            .success();
    }
    let items = backlog_json(tmp.path(), true);
    let a = items[0]["id"].as_str().unwrap().to_string();
    let b = items[1]["id"].as_str().unwrap().to_string();
    let c = items[2]["id"].as_str().unwrap().to_string();

    // Positions are a 0-based index into `items`: 0 means the front.
    drover(tmp.path())
        .args(["backlog", "move", c.as_str(), "0"])
        .assert()
        .success();
    let ids: Vec<String> = backlog_json(tmp.path(), true)
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids, vec![c.clone(), a.clone(), b.clone()]);

    // A position past the end moves to the back rather than erroring — and the
    // success line reports the position the item is AT, not the one that was
    // asked for. `move_to` clamps deliberately (BACK-F06), so echoing the
    // request would name an index that does not exist.
    drover(tmp.path())
        .args(["backlog", "move", c.as_str(), "99"])
        .assert()
        .success()
        .stdout(predicate::str::contains("position 2."))
        .stdout(predicate::str::contains("99").not());
    let ids: Vec<String> = backlog_json(tmp.path(), true)
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids, vec![a.clone(), b.clone(), c.clone()]);

    drover(tmp.path())
        .args(["backlog", "hold", a.as_str()])
        .assert()
        .success()
        .stdout(predicate::str::contains("held"));
    assert_eq!(backlog_json(tmp.path(), true)[0]["status"], "held");

    drover(tmp.path())
        .args(["backlog", "resume", a.as_str()])
        .assert()
        .success()
        .stdout(predicate::str::contains("pending"));
    assert_eq!(backlog_json(tmp.path(), true)[0]["status"], "pending");

    drover(tmp.path())
        .args(["backlog", "rm", b.as_str()])
        .assert()
        .success();
    let ids: Vec<String> = backlog_json(tmp.path(), true)
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids, vec![a, c]);

    drover(tmp.path())
        .args(["backlog", "rm", "b-nope00"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("no backlog item with id b-nope00"));
    drover(tmp.path())
        .args(["backlog", "move", "b-nope00", "0"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("no backlog item with id b-nope00"));
}

/// Seed an `active` item — Phase B has no verb that can produce one, and
/// hand-editing `backlog.yml` is a supported operator action anyway.
fn seed_active_item(dir: &Path, started_goal_at: i64) {
    std::fs::write(
        dir.join(".drover").join("backlog.yml"),
        format!(
            "version: 1\nitems:\n  - id: b-live01\n    title: Running item\n    body: the plan\n    mode: plan\n    status: active\n    created_by: drover\n    created_at: 1753000000000\n    started_goal_at: {started_goal_at}\n  - id: b-wait01\n    title: Waiting item\n    body: later\n    mode: plan\n    status: pending\n    created_by: drover\n    created_at: 1753000100000\n"
        ),
    )
    .unwrap();
}

#[test]
fn backlog_rm_hold_and_resume_refuse_the_active_item() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    seed_active_item(tmp.path(), 4242);

    // All three name the item and point at `release` (BACK-F18)…
    for verb in ["rm", "hold", "resume"] {
        drover(tmp.path())
            .args(["backlog", verb, "b-live01"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("active item"))
            .stderr(predicate::str::contains("drover backlog release b-live01"));
    }
    // …but they are refused by DIFFERENT layers, and the two texts are kept in
    // step by hand (`refuse_active`'s doc comment). Pin the phrase unique to
    // each, or a collapse of one into the other would go unnoticed: the
    // library text says `drover goal done` bare, the CLI's `resume` copy
    // spells out the argument and the precondition for `release`.
    for verb in ["rm", "hold"] {
        drover(tmp.path())
            .args(["backlog", verb, "b-live01"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("return it to the queue with"))
            .stderr(predicate::str::contains("<summary>").not());
    }
    drover(tmp.path())
        .args(["backlog", "resume", "b-live01"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("drover goal done \"<summary>\""))
        .stderr(predicate::str::contains("free a stamp-mismatched item"));
    // Nothing was mutated.
    let items = backlog_json(tmp.path(), true);
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["status"], "active");
    assert_eq!(items[1]["status"], "pending");
}

#[test]
fn backlog_release_frees_a_stamp_mismatched_item() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    seed_active_item(tmp.path(), 4242);
    // The goal was retargeted by hand: a fresh stamp that can never be 4242.
    let store = drover::open_store(tmp.path()).unwrap();
    store.set_meta("goal_set_at", "9999").unwrap();
    // Seed the meta cache `advance_backlog` would have written, so the release
    // has something real to clear (the cross-phase invariant above).
    store
        .set_meta(drover::herd::META_ACTIVE_ITEM, "b-live01")
        .unwrap();
    store
        .set_meta(drover::herd::META_ACTIVE_ITEM_SINCE, "4242")
        .unwrap();
    store
        .set_meta(drover::herd::META_SETTLE_PRODDED_FOR, "b-live01")
        .unwrap();
    drop(store);

    plant_stale_lock(tmp.path());
    drover(tmp.path())
        .args(["backlog", "release", "b-live01"])
        .assert()
        .success()
        .stdout(predicate::str::contains("b-live01"))
        // The line states a REASON, so it has to be the reason that applied:
        // this item carried 4242 against a live 9999.
        .stdout(predicate::str::contains("its goal stamp no longer matched"))
        .stderr(predicate::str::contains("stale backlog lock"));

    let items = backlog_json(tmp.path(), true);
    assert_eq!(items[0]["status"], "pending");
    assert!(items[0].get("started_goal_at").is_none());
    assert!(
        items[0].get("result").is_none(),
        "release must never write a result"
    );
    assert!(items[0].get("completed_at").is_none());

    // The active-item meta cache is cleared, or the settle prod would keep
    // scoping itself to a released item's stamp forever.
    let store = drover::open_store(tmp.path()).unwrap();
    assert!(
        store
            .get_meta(drover::herd::META_ACTIVE_ITEM)
            .unwrap()
            .is_none(),
        "release must clear META_ACTIVE_ITEM"
    );
    assert!(
        store
            .get_meta(drover::herd::META_ACTIVE_ITEM_SINCE)
            .unwrap()
            .is_none(),
        "release must clear META_ACTIVE_ITEM_SINCE"
    );
    assert!(
        store
            .get_meta(drover::herd::META_SETTLE_PRODDED_FOR)
            .unwrap()
            .is_none(),
        "release must clear META_SETTLE_PRODDED_FOR"
    );
    drop(store);

    drover(tmp.path())
        .args(["tail"])
        .assert()
        .success()
        .stdout(predicate::str::contains("backlog_item_released"));
}

/// BACK-F17 at the ORIGINAL site, and the primary operator goal-write path:
/// `drover goal set`. The call was present and correct and pinned by nothing —
/// deleting it left the whole suite green (Phase C residual 3).
///
/// What silently disappears without it: with `b-live01` active and all three
/// prod keys naming it, `drover goal set "something else"` leaves the cache
/// pointing at the abandoned item, so the next `Herder` tick counts b-live01's
/// already-terminal tasks, fires a premature `%DROVER-5-SETTLED` for an
/// objective with no tasks of its own, and re-latches `settle_prodded_for` to
/// the old id — after which the new objective's genuine settle is never
/// prodded at all. Byte for byte the palette defect this phase fixed.
#[test]
fn goal_set_re_arms_the_settle_prod_over_an_active_item() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    seed_active_item(tmp.path(), 4242);
    let store = drover::open_store(tmp.path()).unwrap();
    store.set_goal("human", "Running item").unwrap();
    store
        .set_meta(drover::herd::META_ACTIVE_ITEM, "b-live01")
        .unwrap();
    store
        .set_meta(drover::herd::META_ACTIVE_ITEM_SINCE, "4242")
        .unwrap();
    store
        .set_meta(drover::herd::META_SETTLE_PRODDED_FOR, "b-live01")
        .unwrap();
    store
        .set_meta(drover::herd::META_STARTING_ITEM, "b-live01")
        .unwrap();
    drop(store);

    drover(tmp.path())
        .args(["goal", "set", "something", "else"])
        .assert()
        .success();

    let store = drover::open_store(tmp.path()).unwrap();
    assert_eq!(store.goal().unwrap().as_deref(), Some("something else"));
    for key in [
        drover::herd::META_SETTLE_PRODDED_FOR,
        drover::herd::META_ACTIVE_ITEM,
        drover::herd::META_ACTIVE_ITEM_SINCE,
        drover::herd::META_STARTING_ITEM,
    ] {
        assert!(
            store.get_meta(key).unwrap().is_none(),
            "a hand-typed goal must re-arm the prod: {key} survived"
        );
    }
    // The item itself is untouched — D5a parks it on the mismatch branch until
    // `drover backlog release`, which is a different mechanism entirely.
    assert_eq!(backlog_json(tmp.path(), true)[0]["status"], "active");
}

/// The other half of the tick's error advice (Phase C residual 4): `release`
/// is NOT a remedy for a backlog the pass could not load. It begins with
/// `backlog::load` — the very call that failed — so it exits 1 with the
/// identical message, for every one of the load errors §9 enumerates. The tick
/// used to advise it in as many words; `Herder::backlog_pass`'s line no longer
/// mentions `release` at all, and this is why.
#[test]
fn backlog_release_cannot_clear_a_backlog_the_pass_could_not_load() {
    for (label, body) in [
        ("malformed", "version: 1\nitems: [ this is not: valid: yaml\n"),
        (
            "duplicate id",
            "version: 1\nitems:\n  - id: b-dupdup\n    title: One\n    body: x\n    mode: plan\n    \
             status: pending\n    created_by: drover\n    created_at: 1753000000000\n  \
             - id: b-dupdup\n    title: Two\n    body: x\n    mode: plan\n    status: pending\n    \
             created_by: drover\n    created_at: 1753000000000\n",
        ),
        ("future version", "version: 99\nitems: []\n"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        init_workspace(tmp.path());
        std::fs::write(tmp.path().join(".drover").join("backlog.yml"), body).unwrap();
        drover(tmp.path())
            .args(["backlog", "release", "b-dupdup"])
            .assert()
            .failure()
            .stderr(
                predicate::str::contains("failed to parse backlog")
                    .or(predicate::str::contains("duplicate backlog id"))
                    .or(predicate::str::contains("upgrade drover")),
            );
        let _ = label;
    }
}

#[test]
fn backlog_release_says_which_reason_actually_applied() {
    // The guard only bails on `active && stamp.is_some() && stamp == live`, so
    // an active item carrying NO stamp is released too — by a different route.
    // `Backlog::parse` forbids only the converse (a stamp on a non-active
    // item), so this state is loadable, and hand-editing `backlog.yml` is a
    // supported operator action (see `seed_active_item`'s callers).
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    std::fs::write(
        tmp.path().join(".drover").join("backlog.yml"),
        "version: 1\nitems:\n  - id: b-nostmp\n    title: Stampless item\n    body: x\n    \
         mode: plan\n    status: active\n    created_by: drover\n    created_at: 1753000000000\n",
    )
    .unwrap();
    let store = drover::open_store(tmp.path()).unwrap();
    store.set_meta("goal_set_at", "9999").unwrap();
    drop(store);

    drover(tmp.path())
        .args(["backlog", "release", "b-nostmp"])
        .assert()
        .success()
        .stdout(predicate::str::contains("carried no goal stamp"))
        // …and NOT the mismatch wording: there was no stamp to mismatch, and
        // telling an operator otherwise sends them hunting a false cause.
        .stdout(predicate::str::contains("no longer matched").not());
    assert_eq!(backlog_json(tmp.path(), true)[0]["status"], "pending");
}

#[test]
fn backlog_release_does_not_claim_a_mismatch_when_there_is_no_live_goal() {
    // The third state that reaches the success line: the item DOES carry a
    // stamp, but no goal was ever set, so `goal_set_at` is absent. `stamp !=
    // live_stamp` is true, yet "no longer matched" names a comparison that
    // never happened — `drover goal show` says "No goal set."
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    seed_active_item(tmp.path(), 4242);
    // Deliberately NO `goal_set_at` meta.

    drover(tmp.path())
        .args(["goal", "show"])
        .assert()
        .success()
        .stdout(predicate::str::contains("No goal set"));

    drover(tmp.path())
        .args(["backlog", "release", "b-live01"])
        .assert()
        .success()
        .stdout(predicate::str::contains("no live goal"))
        .stdout(predicate::str::contains("no longer matched").not())
        .stdout(predicate::str::contains("carried no goal stamp").not());
    assert_eq!(backlog_json(tmp.path(), true)[0]["status"], "pending");
}

#[test]
fn backlog_release_refuses_an_item_that_still_owns_the_goal() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    seed_active_item(tmp.path(), 4242);
    let store = drover::open_store(tmp.path()).unwrap();
    store.set_meta("goal_set_at", "4242").unwrap();
    drop(store);

    drover(tmp.path())
        .args(["backlog", "release", "b-live01"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("goal done"))
        .stderr(predicate::str::contains("backlog next"));
    assert_eq!(backlog_json(tmp.path(), true)[0]["status"], "active");

    // A non-active item is not releasable at all.
    drover(tmp.path())
        .args(["backlog", "release", "b-wait01"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "only an active item can be released",
        ));
    drover(tmp.path())
        .args(["backlog", "release", "b-nope00"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("no backlog item with id b-nope00"));
}

#[test]
fn backlog_mode_resolves_meta_then_config_then_default() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    let cfg = tmp.path().join(".drover").join("drover.yml");

    // (1) the file carries no backlog stanza at all → the built-in default.
    // Written explicitly rather than leaned on: `drover init` happens to omit
    // the default stanza today, so this pins the hand-trimmed shape the config
    // header invites ("delete a line to fall back to the default") instead of
    // silently testing whatever `init` last wrote.
    std::fs::write(&cfg, "host: herdr\nteam: dev\n").unwrap();
    drover(tmp.path())
        .args(["backlog", "status"])
        .assert()
        .success()
        .stdout(predicate::str::contains("auto (default)"));

    // (2) --project writes drover.yml, which beats the default
    drover(tmp.path())
        .args(["backlog", "mode", "manual", "--project"])
        .assert()
        .success()
        .stdout(predicate::str::contains("drover.yml"));
    assert_eq!(drover::config::load(tmp.path()).backlog.mode, "manual");
    drover(tmp.path())
        .args(["backlog", "status"])
        .assert()
        .success()
        .stdout(predicate::str::contains("manual (project config)"));

    // (3) the per-run override in meta beats the project config
    drover(tmp.path())
        .args(["backlog", "mode", "auto"])
        .assert()
        .success();
    let store = drover::open_store(tmp.path()).unwrap();
    assert_eq!(
        store.get_meta("backlog_mode").unwrap().as_deref(),
        Some("auto")
    );
    drop(store);
    drover(tmp.path())
        .args(["backlog", "status"])
        .assert()
        .success()
        .stdout(predicate::str::contains("auto (run override)"));

    // (4) only the two shipped modes are accepted, and nothing is written
    drover(tmp.path())
        .args(["backlog", "mode", "gated"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("auto or manual"));
    drover(tmp.path())
        .args(["backlog", "mode", "gated", "--project"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("auto or manual"));
    assert_eq!(drover::config::load(tmp.path()).backlog.mode, "manual");
    let store = drover::open_store(tmp.path()).unwrap();
    assert_eq!(
        store.get_meta("backlog_mode").unwrap().as_deref(),
        Some("auto")
    );
}

/// Plant a lockfile older than `backlog::LOCK_STALE_MS`, exactly as a drover
/// killed mid-write leaves behind. Staleness is judged from the ms stamp on
/// line 1 (`backlog.rs:650`), so this needs no mtime games.
fn plant_stale_lock(dir: &Path) {
    let locks = dir.join(".drover").join("locks");
    std::fs::create_dir_all(&locks).unwrap();
    std::fs::write(locks.join("backlog.lock"), "1\n999999\ndead-token\n").unwrap();
}

#[test]
fn mutating_backlog_verbs_report_a_broken_stale_lock() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());

    // `add` breaks the corpse and SAYS so — spec §9's "broken and reported".
    plant_stale_lock(tmp.path());
    drover(tmp.path())
        .args(["backlog", "add", "First"])
        .assert()
        .success()
        .stderr(predicate::str::contains("stale backlog lock"))
        .stderr(predicate::str::contains("crashed mid-write"))
        // …on stderr, so `backlog add`'s stdout stays machine-readable.
        .stdout(predicate::str::contains("stale").not());
    let id = backlog_json(tmp.path(), true)[0]["id"]
        .as_str()
        .unwrap()
        .to_string();

    // Every other mutating verb reports it too — one helper, not six.
    for args in [
        vec!["backlog", "move", id.as_str(), "0"],
        vec!["backlog", "hold", id.as_str()],
        vec!["backlog", "resume", id.as_str()],
        vec!["backlog", "rm", id.as_str()],
    ] {
        plant_stale_lock(tmp.path());
        drover(tmp.path())
            .args(&args)
            .assert()
            .success()
            .stderr(predicate::str::contains("stale backlog lock"));
    }

    // A clean acquisition says nothing at all.
    drover(tmp.path())
        .args(["backlog", "add", "Second"])
        .assert()
        .success()
        .stderr(predicate::str::is_empty());

    // `backlog next` is the FOURTH silent verb (Phase C residual 6) and the
    // only mutating one, because it holds no guard: it delegates straight to
    // `advance_backlog`, which takes the lock itself. It is silent on stderr
    // BY DESIGN, and the design is only honest if the break still reaches the
    // operator — so assert both halves, or `warn_if_broke_stale`'s doc is
    // describing a coverage it does not have.
    plant_stale_lock(tmp.path());
    drover(tmp.path())
        .args(["backlog", "next"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Started"))
        .stderr(predicate::str::is_empty());
    drover(tmp.path())
        .args(["tail"])
        .assert()
        .success()
        .stdout(predicate::str::contains("backlog_lock_broken"));

    // Read-only verbs stay silent by design: nothing they do is at risk from a
    // crashed writer, and `backlog list` is scripted against.
    plant_stale_lock(tmp.path());
    drover(tmp.path())
        .args(["backlog", "list"])
        .assert()
        .success()
        .stderr(predicate::str::is_empty());
}

#[test]
fn backlog_mode_project_edits_drover_yml_without_destroying_it() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    let cfg = tmp.path().join(".drover").join("drover.yml");

    // A config the operator has hand-edited, as `drover init`'s own header
    // invites ("delete a line to fall back to the default").
    let hand_edited = "\
# our settings — keep the comments
host: herdr
git:
  isolation: off      # this repo is not a git repo
  integration: merge
telemetry:
  enabled: true
  endpoint: http://otel.internal:5080
";
    std::fs::write(&cfg, hand_edited).unwrap();

    drover(tmp.path())
        .args(["backlog", "mode", "manual", "--project"])
        .assert()
        .success();

    let after = std::fs::read_to_string(&cfg).unwrap();
    // The mode landed…
    assert_eq!(drover::config::load(tmp.path()).backlog.mode, "manual");
    // …and NOTHING else moved: comments, unmodelled-by-default settings and
    // key order are all still there. A `load`/`save` round trip would have
    // replaced every one of these with a default.
    assert!(after.starts_with(hand_edited), "{after}");
    assert!(
        after.contains("# our settings — keep the comments"),
        "{after}"
    );
    assert!(
        after.contains("isolation: off      # this repo is not a git repo"),
        "{after}"
    );
    assert!(after.contains("integration: merge"), "{after}");
    assert!(
        after.contains("endpoint: http://otel.internal:5080"),
        "{after}"
    );

    // `auto` must WRITE the declaration, not silently drop the stanza: the
    // project tier has to actually speak for `backlog status` to name it.
    drover(tmp.path())
        .args(["backlog", "mode", "auto", "--project"])
        .assert()
        .success();
    let after = std::fs::read_to_string(&cfg).unwrap();
    assert!(
        after.contains("backlog:"),
        "auto must still declare: {after}"
    );
    assert!(after.contains("mode: auto"), "{after}");
    assert!(
        after.contains("endpoint: http://otel.internal:5080"),
        "{after}"
    );
    drover(tmp.path())
        .args(["backlog", "status"])
        .assert()
        .success()
        .stdout(predicate::str::contains("auto (project config)"));

    // Asking again for the mode the file now DECLARES writes nothing at all,
    // and says so. Re-splicing a value that is not changing would re-emit that
    // line — a diff in the operator's config produced by a command that
    // changed no setting.
    drover(tmp.path())
        .args(["backlog", "mode", "auto", "--project"])
        .assert()
        .success()
        .stdout(predicate::str::contains("already auto"))
        .stdout(predicate::str::contains("left unchanged"))
        .stdout(predicate::str::contains("set to").not());
    assert_eq!(
        std::fs::read_to_string(&cfg).unwrap(),
        after,
        "a no-op must leave the file byte-identical"
    );

    // A drover.yml drover cannot parse is REFUSED, not overwritten from
    // defaults — the operator's whole configuration is at stake.
    let broken = format!("{hand_edited}policy:\n  stale_after_s: not-a-number\n");
    std::fs::write(&cfg, &broken).unwrap();
    drover(tmp.path())
        .args(["backlog", "mode", "manual", "--project"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("drover.yml"))
        .stderr(predicate::str::contains("refusing to overwrite"));
    assert_eq!(std::fs::read_to_string(&cfg).unwrap(), broken);
}

#[test]
fn backlog_status_reports_the_active_item_and_counts() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    std::fs::write(
        tmp.path().join(".drover").join("backlog.yml"),
        // PAIRWISE-DISTINCT counts per status: 2 pending, 1 active, 4 done,
        // 3 held. No two are equal, so every one of the 4! permutations of the
        // counter arms changes the printed line. Equal counts anywhere (one
        // item each, or the earlier 2/1/3/2) leave the matching swap invisible.
        {
            let mut yaml = String::from("version: 1\nitems:\n");
            let rows: [(&str, &str, i64); 10] = [
                ("b-live01", "active", 4242),
                ("b-wait01", "pending", 0),
                ("b-wait02", "pending", 0),
                ("b-done01", "done", 0),
                ("b-done02", "done", 0),
                ("b-done03", "done", 0),
                ("b-done04", "done", 0),
                ("b-held01", "held", 0),
                ("b-held02", "held", 0),
                ("b-held03", "held", 0),
            ];
            for (i, (id, status, stamp)) in rows.iter().enumerate() {
                yaml.push_str(&format!(
                    "  - id: {id}\n    title: Item {id}\n    body: x\n    mode: plan\n    \
                     status: {status}\n    created_by: drover\n    created_at: {}\n",
                    1753000000000i64 + i as i64
                ));
                if *stamp != 0 {
                    yaml.push_str(&format!("    started_goal_at: {stamp}\n"));
                }
                if *status == "done" {
                    yaml.push_str("    completed_at: 1753003600000\n");
                }
            }
            yaml
        },
    )
    .unwrap();

    drover(tmp.path())
        .args(["backlog", "status"])
        .assert()
        .success()
        .stdout(predicate::str::contains("b-live01"))
        .stdout(predicate::str::contains("Item b-live01"))
        .stdout(predicate::str::contains(
            "2 pending, 1 active, 4 done, 3 held",
        ))
        // The held advisory names the count and the verb that clears it.
        .stdout(predicate::str::contains(
            "3 held (agent-created or parked) — `drover backlog resume <id>`",
        ))
        // …and in auto mode there is no manual-mode advisory to print.
        .stdout(predicate::str::contains("waiting for").not());

    // The manual-mode advisory fires only when the queue is genuinely stalled:
    // manual mode, nothing active, something pending.
    drover(tmp.path())
        .args(["backlog", "mode", "manual"])
        .assert()
        .success()
        .stdout(predicate::str::contains("takes effect on the next"));
    drover(tmp.path())
        .args(["backlog", "status"])
        .assert()
        .success()
        // An item is still active, so nothing is waiting.
        .stdout(predicate::str::contains("waiting for").not());
    drover(tmp.path())
        .args(["backlog", "release", "b-live01"])
        .assert()
        .success();
    drover(tmp.path())
        .args(["backlog", "status"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "waiting for `drover backlog next` (manual mode).",
        ));

    // With no backlog file at all, status is still a clean report.
    let bare = tempfile::tempdir().unwrap();
    init_workspace(bare.path());
    drover(bare.path())
        .args(["backlog", "status"])
        .assert()
        .success()
        .stdout(predicate::str::contains("active:  none"))
        .stdout(predicate::str::contains(
            "0 pending, 0 active, 0 done, 0 held",
        ));
}

/// T-11 / BACK-F10: `backlog next` runs the same settle-then-start sequence
/// once, regardless of steering mode, and reports what it started. The second
/// invocation proves it started EXACTLY one item.
#[test]
fn backlog_next_starts_exactly_one_item_in_manual_mode() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    drover(tmp.path())
        .args(["backlog", "mode", "manual"])
        .assert()
        .success();
    drover(tmp.path())
        .args([
            "backlog",
            "add",
            "first item",
            "--body",
            "do the first thing",
        ])
        .assert()
        .success();
    drover(tmp.path())
        .args([
            "backlog",
            "add",
            "second item",
            "--body",
            "do the second thing",
        ])
        .assert()
        .success();

    drover(tmp.path())
        .args(["backlog", "next"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Started"))
        .stdout(predicate::str::contains("first item"));

    // The TITLE is the goal — never the body (D2a).
    drover(tmp.path())
        .args(["goal", "show"])
        .assert()
        .success()
        .stdout(predicate::str::contains("GOAL: first item"))
        .stdout(predicate::str::contains("do the first thing").not());

    // The first item is still running, so a second `next` starts nothing.
    drover(tmp.path())
        .args(["backlog", "next"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Nothing to start"));
    drover(tmp.path())
        .args(["goal", "show"])
        .assert()
        .success()
        .stdout(predicate::str::contains("GOAL: first item"));
}

/// Finding 16 / spec §9: the remedy `backlog next` prints on the stamp-mismatch
/// branch has to be one that can actually work. It used to say "let the
/// orchestrator finish it with `drover goal done`" — but `StampMismatch` is only
/// REACHABLE once `goal_done_at` is already set, and the mismatch is on
/// `goal_set_at`, which `goal done` never touches. `backlog release` is the only
/// escape that exists, and the file must be left untouched either way.
#[test]
fn backlog_next_names_a_remedy_that_can_work_on_a_stamp_mismatch() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    drover(tmp.path())
        .args(["backlog", "mode", "manual"])
        .assert()
        .success();
    drover(tmp.path())
        .args(["backlog", "add", "the item", "--body", "the plan"])
        .assert()
        .success();
    drover(tmp.path())
        .args(["backlog", "next"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Started"));

    // Retarget by hand mid-item, then close the NEW objective out — the only
    // way to reach the mismatch arm at all.
    drover(tmp.path())
        .args(["goal", "set", "something else entirely"])
        .assert()
        .success();
    drover(tmp.path())
        .args(["goal", "done", "shipped the other thing"])
        .assert()
        .success();

    drover(tmp.path())
        .args(["backlog", "next"])
        .assert()
        .success()
        .stdout(predicate::str::contains("backlog release b-"))
        .stdout(predicate::str::contains("goal done").not());

    // Untouched: still active, no result, no foreign summary recorded.
    let items = backlog_json(tmp.path(), true);
    assert_eq!(items[0]["status"], "active");
    assert!(items[0]["result"].is_null(), "{items:?}");
}

#[test]
fn ask_attributes_the_question_to_the_named_agent() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "coder-1", "coder");

    drover(tmp.path())
        .args([
            "ask",
            "--no-wait",
            "ship the migration behind a flag?",
            "--as",
            "coder-1",
        ])
        .assert()
        .success();

    // The supervisor is registered on the way in, so the message actually
    // lands (send_message calls require_active_agent on the recipient).
    drover(tmp.path())
        .args(["pending"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "coder-1 → drover: ship the migration behind a flag?",
        ));

    // The event names the ASKER, not `drover` (BACK-F12/D7).
    drover(tmp.path())
        .args(["tail", "--limit", "100"])
        .assert()
        .success()
        .stdout(predicate::str::contains("question_asked coder-1"));

    // The whole point of BACK-F12 is the KIND, and no CLI surface prints it:
    // `pending` prints "from → to: content" only. Without this assertion an
    // implementation that sent KIND_NOTE would be green here and would only
    // blow up in Task 15.
    let store = drover::open_store(tmp.path()).unwrap();
    let question = store
        .all_messages(Some("coder-1"))
        .unwrap()
        .into_iter()
        .find(|m| m.content == "ship the migration behind a flag?")
        .expect("the question was stored");
    assert_eq!(question.kind, "question");
    assert_eq!(question.from_agent, "coder-1");
    assert_eq!(question.to_agent, "drover");
    assert!(question.read_at.is_none(), "a fresh question is unanswered");
    assert!(question.reply_to.is_none());
}

/// Spec §1.4 / §3.5 — the orphan guard for `herd::ASK_WAIT_LINE`.
///
/// `herd.rs:the_brief_promises_the_block_and_the_no_wait_line_does_not` pins the
/// const against `BRIEF_ASK_LINE`, but nothing in the lib proves the BINARY
/// prints it — and a doctrine const the shipped command never emits teaches
/// nobody anything. `tests/cli.rs` cannot import from `main.rs` (binary crate),
/// so the builder in the lib is the only anchor both sides can share; this
/// asserts real `drover ask` stdout carries it verbatim, and that the
/// fire-and-forget line it replaced ("Keep working — the answer arrives on your
/// next `drover receive <you>`") is gone rather than merely joined.
#[test]
fn ask_no_wait_prints_the_no_wait_line() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "coder-1", "coder");

    drover(tmp.path())
        .args(["ask", "--no-wait", "flag or block?", "--as", "coder-1"])
        .assert()
        .success()
        .stdout(predicate::str::contains(drover::herd::ask_wait_line(
            "coder-1",
        )))
        .stdout(predicate::str::contains("Keep working").not());
}

#[test]
fn ask_defaults_to_the_online_orchestrator_and_errors_when_none_is() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());

    // No orchestrator online: refuse rather than silently attributing the
    // question to `drover`, which would make the reply go drover → drover.
    drover(tmp.path())
        .args(["ask", "--no-wait", "who decides this?"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("no orchestrator online"));

    // …and refusing must leave the herd untouched: registering the supervisor
    // on a failing command would add a permanently-active `drover` agent that
    // then receives every @all broadcast.
    drover(tmp.path())
        .args(["agents"])
        .assert()
        .success()
        .stdout(predicate::str::contains("No agents online"));

    join(tmp.path(), "orchestrator-1", "orchestrator");
    drover(tmp.path())
        .args(["ask", "--no-wait", "who decides this?"])
        .assert()
        .success();

    drover(tmp.path())
        .args(["pending"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "orchestrator-1 → drover: who decides this?",
        ));

    let store = drover::open_store(tmp.path()).unwrap();
    let question = store
        .all_messages(Some("orchestrator-1"))
        .unwrap()
        .into_iter()
        .find(|m| m.content == "who decides this?")
        .expect("the question was stored");
    assert_eq!(question.kind, "question");
    assert_eq!(question.from_agent, "orchestrator-1");
    assert_eq!(question.to_agent, "drover");
}

#[test]
fn ask_records_default_and_inbox_shows_it() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "orch", "orchestrator");

    drover(tmp.path())
        .args([
            "ask",
            "--no-wait",
            "rotate or slide?",
            "--as",
            "orch",
            "--default",
            "rotate-on-use",
            "--about",
            "auth-refresh",
        ])
        .assert()
        .success();

    // The stored question carries the item (task_id) and the default.
    let store = drover::open_store(tmp.path()).unwrap();
    let q = store
        .open_questions()
        .unwrap()
        .pop()
        .expect("one open question");
    assert_eq!(q.item_id.as_deref(), Some("auth-refresh"));
    assert_eq!(q.default_answer.as_deref(), Some("rotate-on-use"));

    // inbox surfaces the recommended default to the operator.
    drover(tmp.path())
        .args(["inbox"])
        .assert()
        .success()
        .stdout(predicate::str::contains("rotate-on-use"));
}

#[test]
fn inbox_lists_only_unanswered_questions_for_the_supervisor() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "coder-1", "coder");

    drover(tmp.path())
        .args(["ask", "--no-wait", "flag or block?", "--as", "coder-1"])
        .assert()
        .success();
    drover(tmp.path())
        .args([
            "ask",
            "--no-wait",
            "opus or sonnet for the reviewer?",
            "--as",
            "coder-1",
        ])
        .assert()
        .success();
    // A plain note to the supervisor and an @all broadcast that reaches it:
    // neither is a question, so neither may show up (BACK-F13).
    drover(tmp.path())
        .args(["send", "coder-1", "drover", "just a note"])
        .assert()
        .success();
    drover(tmp.path())
        .args(["send", "coder-1", "@all", "goal complete"])
        .assert()
        .success();

    let out = drover(tmp.path()).args(["inbox"]).output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(out.status.success(), "inbox failed: {stdout}");
    assert!(stdout.contains("flag or block?"), "got: {stdout}");
    assert!(
        stdout.contains("opus or sonnet for the reviewer?"),
        "got: {stdout}"
    );
    assert!(stdout.contains("coder-1"), "got: {stdout}");
    assert!(!stdout.contains("just a note"), "note leaked: {stdout}");
    assert!(
        !stdout.contains("goal complete"),
        "broadcast leaked: {stdout}"
    );

    // --json is one object per line, oldest first, and carries all ten
    // MessageRecord fields — including `kind`, which is the whole of BACK-F13,
    // and `answered_at`, which is what BACK-F13a scopes on.
    let out = drover(tmp.path())
        .args(["inbox", "--json"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let lines: Vec<&str> = stdout.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(lines.len(), 2, "got: {stdout}");
    let first: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
    let second: serde_json::Value = serde_json::from_str(lines[1]).unwrap();
    assert!(first["id"].is_i64(), "got: {first}");
    assert!(first["created_at"].is_i64(), "got: {first}");
    assert_eq!(first["content"], "flag or block?");
    assert_eq!(first["kind"], "question");
    assert_eq!(first["from_agent"], "coder-1");
    assert_eq!(first["to_agent"], "drover");
    assert!(first["read_at"].is_null());
    assert!(first["task_id"].is_null());
    assert!(first["reply_to"].is_null());
    assert!(first["answered_at"].is_null());
    assert_eq!(second["content"], "opus or sonnet for the reviewer?");
    assert!(
        second["id"].as_i64().unwrap() > first["id"].as_i64().unwrap(),
        "oldest first: {stdout}"
    );

    // …and the scoping column is `answered_at`: answering the first drops it
    // from the inbox, and only answering does (BACK-F13a — `read_at` is set
    // independently by delivery and never closes a question).
    let first_id = first["id"].as_i64().unwrap().to_string();
    drover(tmp.path())
        .args(["reply", &first_id, "behind a flag"])
        .assert()
        .success();
    drover(tmp.path())
        .args(["inbox"])
        .assert()
        .success()
        .stdout(predicate::str::contains("flag or block?").not())
        .stdout(predicate::str::contains("opus or sonnet for the reviewer?"));
}

#[test]
fn reply_threads_answers_and_refuses_everything_else() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "coder-1", "coder");

    // Message rowids are deterministic here: nothing but these three commands
    // writes to `messages` in a fresh workspace (init and join write none).
    //   #1 the question (coder-1 → drover, kind=question)
    //   #2 a note addressed to coder-1
    //   #3 a note addressed to drover
    drover(tmp.path())
        .args(["ask", "--no-wait", "flag or block?", "--as", "coder-1"])
        .assert()
        .success();
    drover(tmp.path())
        .args(["send", "coder-1", "coder-1", "self note"])
        .assert()
        .success();
    drover(tmp.path())
        .args(["send", "coder-1", "drover", "just a note"])
        .assert()
        .success();

    let out = drover(tmp.path())
        .args(["inbox", "--json"])
        .output()
        .unwrap();
    let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let question: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(question["id"], 1, "rowid assumption broke: {line}");
    assert_eq!(question["kind"], "question");

    // (a) unknown id
    drover(tmp.path())
        .args(["reply", "9999", "nope"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("no message #9999"));
    // (b) not addressed to the supervisor
    drover(tmp.path())
        .args(["reply", "2", "nope"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("addressed to coder-1"));
    // (d) addressed to the supervisor, but not a question
    drover(tmp.path())
        .args(["reply", "3", "nope"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("not a question"));

    // Nothing was consumed by the refusals.
    drover(tmp.path())
        .args(["inbox"])
        .assert()
        .success()
        .stdout(predicate::str::contains("flag or block?"));

    // The real answer.
    drover(tmp.path())
        .args(["reply", "1", "behind a flag"])
        .assert()
        .success()
        .stdout(predicate::str::contains("coder-1"));

    let store = drover::open_store(tmp.path()).unwrap();
    let answer = store
        .all_messages(Some("coder-1"))
        .unwrap()
        .into_iter()
        .find(|m| m.content == "behind a flag")
        .expect("the answer was delivered");
    assert_eq!(answer.from_agent, "drover");
    assert_eq!(answer.to_agent, "coder-1");
    // The wire value, not the constant — the same omission the ask side was
    // explicitly guarded against. An answer sent as a `question` would land in
    // the operator's own inbox as a question from `drover`.
    assert_eq!(answer.kind, "system");
    assert_eq!(
        answer.reply_to,
        Some(1),
        "the answer must thread via reply_to"
    );
    assert!(
        store.get_message(1).unwrap().unwrap().answered_at.is_some(),
        "answering must stamp the question answered"
    );
    drop(store);

    drover(tmp.path())
        .args(["inbox"])
        .assert()
        .success()
        .stdout(predicate::str::contains("No open questions."));
    drover(tmp.path())
        .args(["tail", "--limit", "100"])
        .assert()
        .success()
        .stdout(predicate::str::contains("question_answered coder-1"));

    // (c) already resolved. The refusal is neutral about WHICH path stamped
    // `answered_at`, because `--close` stamps the same latch and never
    // delivered an answer.
    drover(tmp.path())
        .args(["reply", "1", "again"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("already resolved"));
}

/// The `require_active_agent(&asker)` guard in `cmd_ask` was exercised by
/// nothing: both `ask` tests passed an id that had just joined, and the
/// negative test bailed on the no-orchestrator path before the guard was
/// reached. It is not decoration — `--as` is self-declared (D8a), so a typo is
/// the normal way to hit it, and a question from an id that cannot receive the
/// answer is a question the operator can never close.
#[test]
fn ask_refuses_an_asker_that_is_not_an_active_agent() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    // An orchestrator IS online, so the default-attribution path cannot bail
    // first: the only thing that can refuse this is the asker guard.
    join(tmp.path(), "orchestrator-1", "orchestrator");

    drover(tmp.path())
        .args(["ask", "--no-wait", "flag or block?", "--as", "ghost-1"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("ghost-1 does not exist"));

    // An archived agent is refused too — and named as archived, because the
    // remedy (`drover join`) differs from the typo's.
    join(tmp.path(), "coder-1", "coder");
    drover(tmp.path())
        .args(["leave", "coder-1"])
        .assert()
        .success();
    drover(tmp.path())
        .args(["ask", "--no-wait", "flag or block?", "--as", "coder-1"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("coder-1 is archived"));

    // A refused ask writes nothing at all: no question, and no supervisor
    // registration (which would add a permanently active `drover` that then
    // collects every @all broadcast).
    drover(tmp.path())
        .args(["pending"])
        .assert()
        .success()
        .stdout(predicate::str::contains("No pending messages."));
    drover(tmp.path())
        .args(["agents"])
        .assert()
        .success()
        .stdout(predicate::str::contains("drover").not());
}

/// Both empty-input guards, which had no assertion of any kind. Whitespace
/// counts as empty on both sides: the guards trim.
#[test]
fn ask_and_reply_refuse_empty_input() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "coder-1", "coder");

    drover(tmp.path())
        .args(["ask", "--no-wait", "   ", "--as", "coder-1"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("empty question"));
    drover(tmp.path())
        .args(["agents"])
        .assert()
        .success()
        .stdout(predicate::str::contains("drover").not());

    drover(tmp.path())
        .args(["ask", "--no-wait", "flag or block?", "--as", "coder-1"])
        .assert()
        .success();
    drover(tmp.path())
        .args(["reply", "1", "  "])
        .assert()
        .failure()
        .stderr(predicate::str::contains("empty reply"));
    // …and the question it refused to answer is still open.
    drover(tmp.path())
        .args(["inbox"])
        .assert()
        .success()
        .stdout(predicate::str::contains("flag or block?"));
}

/// Every other agent-facing verb refreshes the caller's heartbeat — `send`,
/// `receive` and all five `task` subcommands. `ask` did not, so an agent that
/// had just proved it was alive by calling drover looked silent to the
/// supervisor's stale sweep — and the answer is asynchronous by design, so
/// this is precisely the agent that then waits quietly.
#[test]
fn ask_refreshes_the_askers_heartbeat() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "coder-1", "coder");

    let store = drover::open_store(tmp.path()).unwrap();
    let before = store.get_agent("coder-1").unwrap().unwrap().last_seen;
    drop(store);
    assert!(before.is_some(), "join sets last_seen");
    std::thread::sleep(std::time::Duration::from_millis(20));

    drover(tmp.path())
        .args(["ask", "--no-wait", "flag or block?", "--as", "coder-1"])
        .assert()
        .success();

    let store = drover::open_store(tmp.path()).unwrap();
    let after = store.get_agent("coder-1").unwrap().unwrap().last_seen;
    assert!(
        after > before,
        "ask must touch the asker: {before:?} → {after:?}"
    );
}

/// `ask` is the first verb that calls `ensure_supervisor_registered` from
/// outside the supervisor process, so many agents can race the supervisor's
/// cold-start registration at once. A lost race used to fall through to the
/// `drover-2` candidate, insert it and then ARCHIVE it — leaving a permanent
/// phantom supervisor in `drover agents --all`, one per race.
#[test]
fn concurrent_asks_do_not_leave_phantom_supervisors() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "coder-1", "coder");
    join(tmp.path(), "coder-2", "coder");

    let bin = assert_cmd::cargo::cargo_bin("drover");
    let children: Vec<_> = ["coder-1", "coder-2", "coder-1", "coder-2"]
        .iter()
        .map(|asker| {
            std::process::Command::new(&bin)
                .current_dir(tmp.path())
                .env("HOME", tmp.path())
                .args(["ask", "--no-wait", "flag or block?", "--as", asker])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap()
        })
        .collect();
    for child in children {
        assert!(child.wait_with_output().unwrap().status.success());
    }

    drover(tmp.path())
        .args(["agents", "--all"])
        .assert()
        .success()
        .stdout(predicate::str::contains("drover-2").not())
        .stdout(predicate::str::contains("drover-3").not());
}

/// The remedy `drover receive drover` prints for a question has to be the one
/// that closes it. `drover send` writes a plain note with no `reply_to` and
/// never stamps `answered_at`, so an operator obeying a `drover send` hint
/// delivers an unattributable answer AND leaves the question open in `drover
/// inbox` forever — where a second operator can answer it again.
#[test]
fn receiving_as_the_supervisor_names_reply_not_send_as_the_remedy() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "coder-1", "coder");
    drover(tmp.path())
        .args(["ask", "--no-wait", "flag or block?", "--as", "coder-1"])
        .assert()
        .success();

    drover(tmp.path())
        .args(["receive", "drover"])
        .assert()
        .success()
        .stdout(predicate::str::contains("flag or block?"))
        .stdout(predicate::str::contains("drover reply 1"))
        // The hint that does not close the question must not be offered.
        .stdout(predicate::str::contains("drover send drover coder-1").not());
}

/// BACK-F13a — a question is closed by being ANSWERED, not by being read.
///
/// `drover` is a fully registered agent, so `drover receive drover` is a legal
/// command that marks every message addressed to the supervisor read. While
/// the inbox was scoped on `read_at IS NULL`, one such call silently destroyed
/// every open question: they vanished from `drover inbox`, unanswered and
/// unrecoverable, and `reply` then refused them as "already answered".
#[test]
fn receiving_as_the_supervisor_does_not_close_open_questions() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "coder-1", "coder");

    drover(tmp.path())
        .args(["ask", "--no-wait", "flag or block?", "--as", "coder-1"])
        .assert()
        .success();

    // The one command that reproduces it. It is not exotic: `drover` is in
    // `drover agents`, and reading the supervisor's mail is the obvious way
    // for an operator to look at what the herd has sent it.
    drover(tmp.path())
        .args(["receive", "drover"])
        .assert()
        .success()
        .stdout(predicate::str::contains("flag or block?"));

    // Delivery is not an answer.
    drover(tmp.path())
        .args(["inbox"])
        .assert()
        .success()
        .stdout(predicate::str::contains("flag or block?"));

    // …and it is still answerable, which is the half that cannot be recovered
    // once the question has been consumed.
    drover(tmp.path())
        .args(["reply", "1", "behind a flag"])
        .assert()
        .success()
        .stdout(predicate::str::contains("coder-1"));

    drover(tmp.path())
        .args(["inbox"])
        .assert()
        .success()
        .stdout(predicate::str::contains("No open questions."));

    let store = drover::open_store(tmp.path()).unwrap();
    let question = store.get_message(1).unwrap().unwrap();
    assert!(
        question.answered_at.is_some(),
        "answering stamps the terminal column"
    );
    assert!(
        question.read_at.is_some(),
        "delivery still marks the row read — the two lifecycles are separate"
    );
}

/// BACK-F14 — an answer has to be matchable to its question.
///
/// `reply` threads via `reply_to`, but the non-JSON `receive` path rendered
/// neither the id nor a quote: the answer arrived as a bare
/// `[from drover] <text>`. With more than one question outstanding — the normal
/// case for a clarification round — it was unattributable.
#[test]
fn a_delivered_answer_quotes_the_question_it_answers() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "coder-1", "coder");

    for question in ["flag or block?", "opus or sonnet for the reviewer?"] {
        drover(tmp.path())
            .args(["ask", "--no-wait", question, "--as", "coder-1"])
            .assert()
            .success();
    }
    drover(tmp.path())
        .args(["reply", "1", "behind a flag"])
        .assert()
        .success();
    drover(tmp.path())
        .args(["reply", "2", "sonnet"])
        .assert()
        .success();

    let out = drover(tmp.path())
        .args(["receive", "coder-1"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(out.status.success(), "receive failed: {stdout}");
    assert!(
        stdout.contains(r#"in reply to #1: "flag or block?""#),
        "got: {stdout}"
    );
    assert!(
        stdout.contains(r#"in reply to #2: "opus or sonnet for the reviewer?""#),
        "got: {stdout}"
    );
    // The two answers are still distinguishable by their own text.
    assert!(stdout.contains("behind a flag"), "got: {stdout}");
    assert!(stdout.contains("sonnet"), "got: {stdout}");
}

/// A quote is only ever of a message the receiver was party to — `get_message`
/// is deliberately unscoped (BACK-F14 needs it that way to refuse accurately),
/// so `receive` does the scoping itself rather than echoing a stranger's text.
#[test]
fn a_reply_pointer_never_quotes_a_message_the_receiver_was_not_party_to() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "coder-1", "coder");
    join(tmp.path(), "coder-2", "coder");

    // #1 is between two other agents; #2 threads it at coder-2 anyway.
    drover(tmp.path())
        .args(["send", "coder-1", "coder-1", "private to coder-1"])
        .assert()
        .success();
    drover(tmp.path())
        .args([
            "send",
            "coder-1",
            "coder-2",
            "look at this",
            "--reply-to",
            "1",
        ])
        .assert()
        .success();

    drover(tmp.path())
        .args(["receive", "coder-2"])
        .assert()
        .success()
        .stdout(predicate::str::contains("in reply to #1"))
        .stdout(predicate::str::contains("private to coder-1").not());
}

/// BACK-F14 — two operators (or one operator and the dash pane) answering the
/// same question must not both get through.
///
/// `cmd_reply` used to be three unsynchronised statements — read `answered_at`,
/// insert the answer, stamp the question — so both processes observed the
/// question open, both delivered an answer, and the loser's stamp was a silent
/// no-op. The orchestrator then acted on whichever it read last, with nothing
/// marking either as authoritative.
#[test]
fn concurrent_replies_deliver_exactly_one_answer() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "coder-1", "coder");
    drover(tmp.path())
        .args(["ask", "--no-wait", "flag or block?", "--as", "coder-1"])
        .assert()
        .success();

    let bin = assert_cmd::cargo::cargo_bin("drover");
    let spawn = |text: &str| {
        std::process::Command::new(&bin)
            .current_dir(tmp.path())
            .env("HOME", tmp.path())
            .args(["reply", "1", text])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap()
    };
    // Both are already running before either can finish: the window between
    // reading `answered_at` and stamping it is what this test aims at.
    let a = spawn("ANSWER-A");
    let b = spawn("ANSWER-B");
    let ok_a = a.wait_with_output().unwrap().status.success();
    let ok_b = b.wait_with_output().unwrap().status.success();

    assert!(
        ok_a ^ ok_b,
        "exactly one reply may succeed (a={ok_a}, b={ok_b})"
    );
    let store = drover::open_store(tmp.path()).unwrap();
    let answers: Vec<_> = store
        .all_messages(Some("coder-1"))
        .unwrap()
        .into_iter()
        .filter(|m| m.reply_to == Some(1))
        .collect();
    assert_eq!(
        answers.len(),
        1,
        "the asker must receive exactly one answer, got: {answers:?}"
    );
    assert!(store.get_message(1).unwrap().unwrap().answered_at.is_some());
}

/// This test's OLD NAME was its own assertion: a question whose asker had left
/// was refused *and left open forever*, with no verb anywhere that could clean
/// it — the tail of P8's STALL B. Flagless `reply` still refuses, on purpose
/// (the Deck's QuestionsTray shells it flagless and `Deck.tsx:fire` reads only
/// `.ok`, so an automatic close would turn today's loud `REPLY · failed` into a
/// green `REPLY · fired` with nothing delivered). What changes is that the
/// refusal, and the inbox, now name the exit — and `--close` takes it without
/// inventing a delivery (BACK-F14).
#[test]
fn reply_refuses_a_departed_asker_and_names_close_which_retires_the_question() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "coder-1", "coder");
    drover(tmp.path())
        .args(["ask", "--no-wait", "flag or block?", "--as", "coder-1"])
        .assert()
        .success();
    drover(tmp.path())
        .args(["leave", "coder-1"])
        .assert()
        .success();

    // `Store::answer_question` calls `require_active_agent(asker)` inside the
    // same transaction as the stamp, so a departed asker rolls the whole answer
    // back — and that guard, not a blanket wrapper in `cmd_reply`, is what
    // attaches the "no longer active" wording (BACK-F14).
    drover(tmp.path())
        .args(["reply", "1", "behind a flag"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("coder-1"))
        .stderr(predicate::str::contains("no longer active"))
        .stderr(predicate::str::contains("--close"));

    // Both surfaces name the NON-destructive exit first. `--close` throws the
    // question away, and it is recoverable until then — offering it as THE exit
    // (as all three departed-asker surfaces used to) tells the operator to
    // destroy work they could have had back with `drover join`.
    let rejoin_leads = |s: &str| {
        let out = s.to_string();
        match (out.find("drover join coder-1"), out.find("--close")) {
            (Some(join_at), Some(close_at)) => join_at < close_at,
            _ => false,
        }
    };
    drover(tmp.path())
        .args(["reply", "1", "behind a flag"])
        .assert()
        .failure()
        .stderr(predicate::function(|s: &[u8]| {
            rejoin_leads(&String::from_utf8_lossy(s))
        }));

    // The inbox says so too: an unanswerable question used to be rendered
    // byte-for-byte like an answerable one, so the operator could only find out
    // by trying to answer it.
    drover(tmp.path())
        .args(["inbox"])
        .assert()
        .success()
        .stdout(predicate::str::contains("flag or block?"))
        .stdout(predicate::str::contains("no longer active"))
        .stdout(predicate::str::contains("--close"))
        .stdout(predicate::function(|s: &[u8]| {
            rejoin_leads(&String::from_utf8_lossy(s))
        }));

    drover(tmp.path())
        .args(["reply", "1", "--close", "coder-1 left; decided without it"])
        .assert()
        .success()
        .stdout(predicate::str::contains("#1"));

    let store = drover::open_store(tmp.path()).unwrap();
    assert!(
        store.get_message(1).unwrap().unwrap().answered_at.is_some(),
        "--close retires the question"
    );
    // BACK-F14 at CLI level, and the assertion the whole flag hangs on: closing
    // never manufactures a delivery. Without it `--close` could ship as a
    // silently-renamed `answer_question` and every other assertion here would
    // still pass.
    let delivered: Vec<_> = store
        .all_messages(Some("coder-1"))
        .unwrap()
        .into_iter()
        .filter(|m| m.reply_to == Some(1))
        .collect();
    assert!(
        delivered.is_empty(),
        "nothing may be delivered to a departed asker, got: {delivered:?}"
    );

    // …and it leaves the inbox, which is the point of the flag.
    drover(tmp.path())
        .args(["inbox"])
        .assert()
        .success()
        .stdout(predicate::str::contains("flag or block?").not());
}

/// `--close` on a question whose asker is still ALIVE has to WAKE it, or the
/// close manufactures a brand-new permanent stall: the asker is sitting on the
/// `drover receive --wait` its own brief mandates, and `cmd_receive`'s wait loop
/// returns only on `has_unread_messages` or the deadline — it never observes
/// `answered_at`. Meanwhile P8's narrowed exemption no longer protects its lease.
///
/// The notice is not an answer and must never read as one (BACK-F14).
#[test]
fn reply_close_wakes_a_live_asker_without_delivering_an_answer() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "coder-1", "coder");
    drover(tmp.path())
        .args(["ask", "--no-wait", "flag or block?", "--as", "coder-1"])
        .assert()
        .success();

    drover(tmp.path())
        .args(["reply", "1", "--close", "stale question, moved on"])
        .assert()
        .success()
        .stdout(predicate::str::contains("coder-1"));

    let store = drover::open_store(tmp.path()).unwrap();
    assert!(
        store.get_message(1).unwrap().unwrap().answered_at.is_some(),
        "--close retires the question for a live asker too"
    );
    let threaded: Vec<_> = store
        .all_messages(Some("coder-1"))
        .unwrap()
        .into_iter()
        .filter(|m| m.reply_to == Some(1))
        .collect();
    assert_eq!(
        threaded.len(),
        1,
        "a live asker gets exactly one notice, got: {threaded:?}"
    );
    assert!(
        threaded[0].read_at.is_none(),
        "it must be unread — that is what ends the wait"
    );
    assert!(
        threaded[0].content.contains("without an answer"),
        "the notice must not read as an answer, got: {}",
        threaded[0].content
    );
    assert!(
        threaded[0].content.contains("stale question, moved on"),
        "the asker is told WHY, got: {}",
        threaded[0].content
    );

    // End to end: the wait the brief mandates now ends, and what lands says
    // plainly that no answer is coming.
    //
    // …and does NOT then tell the agent to reply to it. The notice says "nobody
    // is going to reply to it" and the renderer's generic arm used to append
    // `→ Reply: drover send <you> drover` on the very next line — a contradiction
    // that also sends the agent somewhere nothing reads: `drover inbox` shows
    // only `kind = question`.
    drover(tmp.path())
        .args(["receive", "coder-1"])
        .assert()
        .success()
        .stdout(predicate::str::contains("without an answer"))
        .stdout(predicate::str::contains("in reply to #1"))
        .stdout(predicate::str::contains("→ Reply").not());
}

/// `cmd_leave`'s one promise — "Unread messages were preserved" — is true of
/// messages and false of the question the departing agent is still waiting on.
/// The instant `leave` returns, [`Store::answer_question`]'s BACK-F14 guard
/// refuses to stamp an answer nobody can receive, so the question is frozen —
/// and nothing said so.
///
/// Nothing else covers it either: `doctor.rs:check_stranded_question` is
/// deliberately silent once no non-supervisor agent is active, so on the way to
/// an empty herd the command that strands the question is the only surface that
/// can name it.
#[test]
fn leave_names_the_question_it_makes_unanswerable() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "coder-1", "coder");
    drover(tmp.path())
        .args(["ask", "--no-wait", "flag or block?", "--as", "coder-1"])
        .assert()
        .success();

    drover(tmp.path())
        .args(["leave", "coder-1"])
        .assert()
        .success()
        // The id, because `drover reply <id> --close` needs it and the operator
        // has no other way to learn it once the asker is out of `inbox`'s reach.
        .stdout(predicate::str::contains("question #1"))
        // Both exits, and neither is a lie: rejoining makes it answerable again
        // (measured — `ask` → `leave` → `join` → `reply` delivers and threads).
        .stdout(predicate::str::contains(
            "unanswerable until coder-1 rejoins",
        ))
        .stdout(predicate::str::contains("drover reply 1 --close"));
}

/// The slice's thesis applied to the verb that stops the herd: `down` archived
/// every asker and printed `State preserved`, while `drover inbox` immediately
/// after still listed the question. The state really is preserved — that is why
/// the notice says the questions survive `drover up` rather than telling the
/// operator to retire them.
#[test]
fn down_counts_the_questions_it_leaves_behind() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "manager", "manager");
    join(tmp.path(), "worker-1", "worker");
    drover(tmp.path())
        .args(["ask", "--no-wait", "ship it or hold?", "--as", "worker-1"])
        .assert()
        .success();

    drover(tmp.path())
        .arg("down")
        .assert()
        .success()
        .stdout(predicate::str::contains("1 unanswered question(s) remain"))
        .stdout(predicate::str::contains("drover inbox"))
        .stdout(predicate::str::contains("survive"));
}

/// The other half of a notice: it has to be absent when there is nothing to
/// notice. A `down` that warned about questions on every stop would be noise,
/// and noise is how a warning gets ignored (the rule recorded on
/// `doctor.rs:brief_drift_is_silent_on_missing_briefs_and_cosmetic_whitespace`)
/// — this is the assertion that keeps the line keyed on the store rather than
/// printed unconditionally.
///
/// ⚠ **A CONTROL, and it is not coverage.** It passes with the production
/// change reverted — a `leave`/`down` that prints nothing about questions
/// satisfies every assertion here, because there are no questions to print
/// about. The bite lives in `leave_names_the_question_it_makes_unanswerable`
/// and `down_counts_the_questions_it_leaves_behind`; this one only proves those
/// two are keyed on the store. The plan forbids counting a control as coverage
/// (§"Prove the test bites"), so do not read a green run here as protection.
#[test]
fn a_question_free_herd_is_stopped_without_a_question_notice() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "manager", "manager");
    join(tmp.path(), "worker-1", "worker");

    drover(tmp.path())
        .args(["leave", "worker-1"])
        .assert()
        .success()
        .stdout(predicate::str::contains("worker-1 archived"))
        .stdout(predicate::str::contains("unanswerable").not());

    drover(tmp.path())
        .arg("down")
        .assert()
        .success()
        .stdout(predicate::str::contains("manager archived"))
        .stdout(predicate::str::contains("unanswered question").not());
}

/// Exactly the shipped file format (spec §7), hand-written so the join tests
/// do not depend on the herder tick.
///
/// The active item is deliberately **second**: with it first, a pointer that
/// simply printed `items[0]` — ignoring status entirely — would satisfy every
/// assertion below. That matters more now that the pointer also has to check
/// which item owns the live goal (D5a).
///
/// `STARTED_GOAL_AT` is substituted by the writer, because the D5a ownership
/// link is a comparison against the store's `meta["goal_set_at"]` and a
/// hard-coded stamp can never match a goal set at test time.
const ACTIVE_BACKLOG_YML: &str = r#"version: 1
items:
  - id: b-a91m4c
    title: Later work
    body: later
    mode: plan
    status: pending
    created_by: drover
    created_at: 1753000100000
  - id: b-x22p0d
    title: Wire the review loop
    body: |
      Read docs/ and wire the review to stdin.
    mode: plan
    status: active
    created_by: drover
    created_at: 1753000000000
    started_goal_at: STARTED_GOAL_AT
"#;

/// The store's live `goal_set_at`, set by `drover goal set`.
fn live_goal_stamp(dir: &Path) -> i64 {
    let store = drover::open_store(dir).unwrap();
    store.meta_timestamp("goal_set_at").unwrap().unwrap()
}

/// A backlog whose active item OWNS the live goal: its `started_goal_at` is
/// the store's `meta["goal_set_at"]`, exactly as `stamp_active` writes it.
fn write_active_backlog(dir: &Path) {
    drover(dir)
        .args(["goal", "set", "Wire the review loop"])
        .assert()
        .success();
    write_backlog_stamped(dir, live_goal_stamp(dir));
}

fn write_backlog_stamped(dir: &Path, stamp: i64) {
    std::fs::write(
        dir.join(".drover").join("backlog.yml"),
        ACTIVE_BACKLOG_YML.replace("STARTED_GOAL_AT", &stamp.to_string()),
    )
    .unwrap();
}

#[test]
fn join_prints_the_active_backlog_item_pointer() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    write_active_backlog(tmp.path());

    // `Herder::respawn` never re-briefs, so join is the only thing that can
    // hand a respawned orchestrator its way back to the body (BACK-F15).
    drover(tmp.path())
        .args(["join", "orchestrator-1", "--role", "orchestrator"])
        .assert()
        .success()
        .stdout(predicate::str::contains("BACKLOG ITEM: b-x22p0d"))
        .stdout(predicate::str::contains("drover backlog show b-x22p0d"))
        .stdout(predicate::str::contains("b-a91m4c").not());

    // A workspace with no backlog.yml prints no pointer at all (BACK-N02).
    let bare = tempfile::tempdir().unwrap();
    init_workspace(bare.path());
    drover(bare.path())
        .args(["join", "orchestrator-1", "--role", "orchestrator"])
        .assert()
        .success()
        .stdout(predicate::str::contains("BACKLOG ITEM").not());
}

/// D5a — the pointer is the ONLY thing a respawned orchestrator gets (respawn
/// never re-briefs), so pointing it at an item that does not own the live goal
/// is worse than printing nothing at all.
#[test]
fn join_does_not_point_at_an_item_that_does_not_own_the_live_goal() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    // The item carries a stamp from a goal that has since been replaced —
    // exactly the state `drover backlog release` exists to clean up.
    write_active_backlog(tmp.path());
    drover(tmp.path())
        .args(["goal", "set", "something else entirely"])
        .assert()
        .success();

    drover(tmp.path())
        .args(["join", "orchestrator-1", "--role", "orchestrator"])
        .assert()
        .success()
        .stdout(predicate::str::contains("GOAL: something else entirely"))
        .stdout(predicate::str::contains("does not own the live goal"))
        .stdout(predicate::str::contains("b-x22p0d"))
        .stdout(predicate::str::contains("drover backlog show b-x22p0d").not());
}

/// The other half of the same check: an item stamped for a goal that no longer
/// exists at all. Nothing to compare against is not ownership — and the banner
/// must not refer the joiner to a `GOAL:` line that `cmd_join` never printed
/// (it prints one only when `store.goal()` is `Some`).
#[test]
fn join_does_not_point_at_a_stamped_item_when_there_is_no_live_goal() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    write_backlog_stamped(tmp.path(), 1_753_000_005_000);

    drover(tmp.path())
        .args(["join", "orchestrator-1", "--role", "orchestrator"])
        .assert()
        .success()
        .stdout(predicate::str::contains("there is no live goal"))
        .stdout(predicate::str::contains("b-x22p0d"))
        .stdout(predicate::str::contains("drover backlog show b-x22p0d").not())
        // The only briefing line a respawned orchestrator gets must not point
        // at text that was never printed.
        .stdout(predicate::str::contains("GOAL above").not())
        .stdout(predicate::str::contains("GOAL:").not());
}

/// The commonest way to reach the no-live-goal state in the field: `drover
/// clean` wipes `herd.db` (goal and all) and leaves `.drover/backlog.yml`
/// standing with its `active`, stamped item.
#[test]
fn join_after_a_clean_says_there_is_no_live_goal_rather_than_pointing_at_a_goal() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    write_active_backlog(tmp.path());
    drover(tmp.path())
        .args(["clean", "--force"])
        .assert()
        .success();

    drover(tmp.path())
        .args(["join", "orchestrator-1", "--role", "orchestrator"])
        .assert()
        .success()
        .stdout(predicate::str::contains("there is no live goal"))
        .stdout(predicate::str::contains("drover backlog release b-x22p0d"))
        .stdout(predicate::str::contains("GOAL above").not());
}

/// D5a's other boundary, the one `resume_goal` (herd.rs:815) and
/// `heal_interrupted_start` (herd.rs:554) already pair with the stamp
/// comparison: `drover goal done` leaves `goal` and `goal_set_at` untouched, so
/// the stamps still match for a mission that is finished. Until a `backlog_pass`
/// settles the item — never, in manual mode, and unboundedly long whenever the
/// supervisor is down, which is precisely the respawn context this line serves —
/// ownership alone would hand a respawned orchestrator the plan body of work
/// that is already recorded done.
#[test]
fn join_does_not_offer_a_finished_goals_item_as_the_joiners_work() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    write_active_backlog(tmp.path());
    drover(tmp.path())
        .args(["goal", "done", "wired it, merged"])
        .assert()
        .success();

    drover(tmp.path())
        .args(["join", "orchestrator-1", "--role", "orchestrator"])
        .assert()
        .success()
        .stdout(predicate::str::contains("GOAL: Wire the review loop"))
        .stdout(predicate::str::contains("already recorded complete"))
        .stdout(predicate::str::contains("b-x22p0d"))
        // The plan body must not be offered: reading it is how the orchestrator
        // redoes finished work.
        .stdout(predicate::str::contains("drover backlog show b-x22p0d").not());
}

/// The case the `Finished` arm does NOT reach: a completed goal with no active
/// backlog item to name — the ordinary shape for a herd that never used a
/// backlog at all, and for one whose queue has drained. `drover goal done`
/// leaves `goal` and `goal_set_at` untouched, so `join` keeps printing the
/// closed-out text as `GOAL:` while `drover goal show` says `STATUS: complete`.
/// Nothing on the joiner's page contradicted it, so a respawned orchestrator
/// read the previous mission's goal as its live assignment and redid finished
/// work.
#[test]
fn join_says_a_completed_goal_is_complete_even_with_no_backlog_item() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    // No backlog.yml at all: ItemPointer::None, so no BACKLOG ITEM line runs.
    drover(tmp.path())
        .args(["goal", "set", "Wire the review loop"])
        .assert()
        .success();
    drover(tmp.path())
        .args(["goal", "done", "wired it, merged"])
        .assert()
        .success();

    drover(tmp.path())
        .args(["join", "orchestrator-1", "--role", "orchestrator"])
        .assert()
        .success()
        .stdout(predicate::str::contains("GOAL: Wire the review loop"))
        .stdout(predicate::str::contains("already recorded complete"))
        .stdout(predicate::str::contains("BACKLOG ITEM").not());

    // …and the caveat is not printed on a goal that is merely live: a warning
    // that fires on every join teaches the reader to skip it.
    drover(tmp.path())
        .args(["goal", "set", "Ship the migration"])
        .assert()
        .success();
    drover(tmp.path())
        .args(["join", "orchestrator-2", "--role", "orchestrator"])
        .assert()
        .success()
        .stdout(predicate::str::contains("GOAL: Ship the migration"))
        .stdout(predicate::str::contains("already recorded complete").not());
}

/// The same gap on the other arm that prints a `GOAL:` line it does not own:
/// a disowned item must not tell the joiner to "work from GOAL above" when the
/// goal above is already closed out.
#[test]
fn join_does_not_send_a_disowned_items_joiner_to_a_completed_goal() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    write_active_backlog(tmp.path());
    // Retarget, which disowns the item, then close the new goal out.
    drover(tmp.path())
        .args(["goal", "set", "something else entirely"])
        .assert()
        .success();
    drover(tmp.path())
        .args(["goal", "done", "shipped it"])
        .assert()
        .success();

    drover(tmp.path())
        .args(["join", "orchestrator-1", "--role", "orchestrator"])
        .assert()
        .success()
        .stdout(predicate::str::contains("GOAL: something else entirely"))
        .stdout(predicate::str::contains("already recorded complete"))
        .stdout(predicate::str::contains("b-x22p0d"))
        .stdout(predicate::str::contains("drover backlog show b-x22p0d").not())
        // The one instruction that would be wrong here.
        .stdout(predicate::str::contains("work from GOAL above").not());
}

#[test]
fn join_prints_the_pointer_even_while_the_backlog_lock_is_held() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    write_active_backlog(tmp.path());

    // Simulate a ticking herder mid-`backlog_pass`: a live, NOT-stale lockfile
    // (first line is the acquisition stamp, well inside the 60s window).
    // A respawn-triggered join is precisely a join concurrent with a ticking
    // herder, so if the pointer needed the lock it would vanish exactly when
    // BACK-F15 exists to serve it.
    std::fs::write(
        tmp.path()
            .join(".drover")
            .join("locks")
            .join("backlog.lock"),
        format!("{}\n{}\n", drover::util::now_ms(), std::process::id()),
    )
    .unwrap();

    drover(tmp.path())
        .args(["join", "orchestrator-1", "--role", "orchestrator"])
        .assert()
        .success()
        .stdout(predicate::str::contains("BACKLOG ITEM: b-x22p0d"))
        .stdout(predicate::str::contains("drover backlog show b-x22p0d"));

    // And the join did not take, break or remove the other writer's lock.
    assert!(
        tmp.path()
            .join(".drover")
            .join("locks")
            .join("backlog.lock")
            .exists(),
        "a read-only join must not disturb a live writer's lock"
    );
}

#[test]
fn join_warns_but_succeeds_when_the_backlog_is_unreadable() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    // Not YAML the backlog schema can accept: `peek` fails naming the file
    // (BACK-N06). The join must still come online — but it must not go silent,
    // or a broken file is indistinguishable from "no active item" exactly when
    // a respawned orchestrator needs the pointer (BACK-F15).
    std::fs::write(
        tmp.path().join(".drover").join("backlog.yml"),
        "version: [not, a, number\nitems: {{{\n",
    )
    .unwrap();

    drover(tmp.path())
        .args(["join", "orchestrator-1", "--role", "orchestrator"])
        .assert()
        .success()
        .stdout(predicate::str::contains("BACKLOG ITEM").not())
        .stderr(predicate::str::contains("could not read backlog"))
        .stderr(predicate::str::contains("backlog.yml"));
}

/// The `drover deadline` slice ships as v0.22.0 in **both** crates, and adds
/// **no** dependency.
///
/// Two crates, because `gui/src-tauri` is a separate workspace with its own
/// lockfile that depends on drover by path (`gui/src-tauri/Cargo.toml:15`,
/// `drover = { path = "../.." }`); the two crates have moved in lockstep since
/// v0.7.0, and leaving drover-gui at 0.10.0 would put a 0.11.0 drover inside a
/// 0.10.0 GUI.
///
/// The dependency surface is pinned as an exact sorted set so a stray `cargo add`
/// during the slice fails the suite instead of quietly landing in the release.
/// Every table whose name contains `dependencies` is scanned — inline
/// `[dependencies]`, `[dependencies.foo]`, `[build-dependencies]` and
/// `[target.'cfg(..)'.dependencies]` alike — so the pin cannot be sidestepped by
/// choosing a different table form. `[dev-dependencies]` is deliberately excluded:
/// it never ships in the binary.
#[test]
fn version_and_dependency_surface_pinned() {
    assert_eq!(
        env!("CARGO_PKG_VERSION"),
        "0.22.0",
        "this slice ships as v0.22.0 — bump [package] version in Cargo.toml"
    );

    let gui_manifest = include_str!("../gui/src-tauri/Cargo.toml");
    let gui_version = gui_manifest
        .lines()
        .find_map(|l| l.trim().strip_prefix("version = "))
        .expect("gui/src-tauri/Cargo.toml declares a [package] version");
    assert_eq!(
        gui_version.trim().trim_matches('"'),
        "0.22.0",
        "drover-gui moves with drover (it depends on drover by path) — \
         bump [package] version in gui/src-tauri/Cargo.toml"
    );

    let manifest = include_str!("../Cargo.toml");
    let mut deps: Vec<&str> = Vec::new();
    let mut in_deps = false;
    for raw in manifest.lines() {
        let line = raw.trim();
        if line.starts_with('[') {
            let table = line.trim_start_matches('[').trim_end_matches(']');
            if table.contains("dev-dependencies") {
                // test-only; never linked into the shipped binary
                in_deps = false;
            } else if let Some(name) = table.strip_prefix("dependencies.") {
                // `[dependencies.foo]` IS the declaration of `foo`; the keys
                // inside it are foo's fields, not further dependencies.
                deps.push(name);
                in_deps = false;
            } else {
                // any other `…dependencies…` table (inline `[dependencies]`,
                // `[build-dependencies]`, `[target.'cfg(..)'.dependencies]`)
                // opens a scan; anything else closes it.
                in_deps = table.contains("dependencies");
            }
            continue;
        }
        if !in_deps || line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((name, _)) = line.split_once('=') {
            deps.push(name.trim());
        }
    }
    deps.sort_unstable();

    let expected = [
        "anyhow",
        "chrono",
        "clap",
        "fs2",
        "ratatui",
        "rusqlite",
        "serde",
        "serde_json",
        "serde_yaml",
        "ureq",
        "uuid",
    ];
    assert_eq!(
        deps, expected,
        "BACK-N08: the backlog is serde + serde_yaml + anyhow + std — no new crate may enter"
    );
}

#[test]
fn after_blocks_claim_until_prereq_done_via_cli() {
    let ws = temp_git_workspace();
    let d = ws.path();
    join(d, "orchestrator", "orchestrator");
    join(d, "w1", "worker");

    // a (no deps), then b --after a
    let a = create_task(d, "orchestrator", "w1", "a");
    drover(d)
        .args([
            "task",
            "create",
            "orchestrator",
            "w1",
            "--title",
            "b",
            "--after",
            &a,
        ])
        .assert()
        .success();

    // `task ready` lists only a — b is blocked and must be absent.
    let ready_out =
        String::from_utf8(drover(d).args(["task", "ready"]).output().unwrap().stdout).unwrap();
    assert!(ready_out.contains(&a), "a is ready: {ready_out}");
    // Find b's id from `task list` — real output is
    // "[t-xxxxxx] b — queued (assignee: w1, attempts: 0)", so the id is the
    // first whitespace token with its brackets trimmed off.
    let list =
        String::from_utf8(drover(d).args(["task", "list"]).output().unwrap().stdout).unwrap();
    let b = list
        .lines()
        .find(|l| l.contains(" b "))
        .and_then(|l| l.split_whitespace().next())
        .map(|w| w.trim_start_matches('[').trim_end_matches(']').to_string())
        .unwrap();
    assert!(
        !ready_out.contains(&b),
        "b is blocked and must not appear in `task ready`: {ready_out}"
    );
    drover(d)
        .args(["task", "claim", "w1", &b])
        .assert()
        .failure()
        .stderr(predicate::str::contains("blocked"));
}

#[test]
fn task_show_and_list_render_blocked_prereqs_dep_f07() {
    let ws = temp_git_workspace();
    let d = ws.path();
    join(d, "orchestrator", "orchestrator");
    join(d, "w1", "worker");

    let a = create_task(d, "orchestrator", "w1", "a");
    drover(d)
        .args([
            "task",
            "create",
            "orchestrator",
            "w1",
            "--title",
            "b",
            "--after",
            &a,
        ])
        .assert()
        .success();

    let list =
        String::from_utf8(drover(d).args(["task", "list"]).output().unwrap().stdout).unwrap();
    let b = list
        .lines()
        .find(|l| l.contains(" b "))
        .and_then(|l| l.split_whitespace().next())
        .map(|w| w.trim_start_matches('[').trim_end_matches(']').to_string())
        .unwrap();

    // `task show <b>` names the specific unsatisfied prereq.
    drover(d)
        .args(["task", "show", &b])
        .assert()
        .success()
        .stdout(predicate::str::contains("blocked").and(predicate::str::contains(a.as_str())));

    // `task list`'s row for b also renders the blocked state.
    let b_row = list.lines().find(|l| l.contains(" b ")).unwrap();
    assert!(
        b_row.contains("blocked"),
        "b's `task list` row must render blocked: {b_row}"
    );
}

#[test]
fn task_cancel_cascade_message_names_dependents_not_root_dep_f07_c() {
    let ws = temp_git_workspace();
    let d = ws.path();
    join(d, "orchestrator", "orchestrator");
    join(d, "w1", "worker");

    let a = create_task(d, "orchestrator", "w1", "a");

    drover(d)
        .args([
            "task",
            "create",
            "orchestrator",
            "w1",
            "--title",
            "b",
            "--after",
            &a,
        ])
        .assert()
        .success();
    let list =
        String::from_utf8(drover(d).args(["task", "list"]).output().unwrap().stdout).unwrap();
    let b = list
        .lines()
        .find(|l| l.contains(" b "))
        .and_then(|l| l.split_whitespace().next())
        .map(|w| w.trim_start_matches('[').trim_end_matches(']').to_string())
        .unwrap();

    drover(d)
        .args([
            "task",
            "create",
            "orchestrator",
            "w1",
            "--title",
            "c",
            "--after",
            &b,
        ])
        .assert()
        .success();
    let list =
        String::from_utf8(drover(d).args(["task", "list"]).output().unwrap().stdout).unwrap();
    let c = list
        .lines()
        .find(|l| l.contains(" c "))
        .and_then(|l| l.split_whitespace().next())
        .map(|w| w.trim_start_matches('[').trim_end_matches(']').to_string())
        .unwrap();

    let out = drover(d).args(["task", "cancel", &a]).output().unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("dependent task(s)"),
        "names the cascade: {stdout}"
    );
    assert!(stdout.contains(&b), "names dependent b: {stdout}");
    assert!(stdout.contains(&c), "names dependent c: {stdout}");
    // The root must not be presented as one of the dependents (off-by-one fix):
    // the "Cancelled <a> and N dependent task(s): <ids>" ids list must not
    // repeat <a> itself.
    let ids_part = stdout.split(':').nth(1).unwrap_or("");
    assert!(
        !ids_part.contains(&a),
        "root {a} must not be listed among the dependents: {stdout}"
    );

    drover(d)
        .args(["task", "cancel", &a])
        .assert()
        .success()
        .stdout(predicate::str::contains("Nothing to cancel"));
}

#[test]
fn task_block_and_unblock_edit_prereqs() {
    // No git repo and no `drover up`: `task block/unblock/show/ready/claim` need
    // only a drover workspace plus the agents named in `task create`
    // (`require_active_agent`, store.rs:1375-1376; `check_session`, main.rs:3033).
    // Same shape as `full_task_lifecycle_pass` (tests/cli.rs:167).
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    init_workspace(d);
    join(d, "orchestrator", "orchestrator");
    join(d, "w1", "worker");

    let a = create_task(d, "orchestrator", "w1", "alpha");
    let b = create_task(d, "orchestrator", "w1", "bravo");
    let c = create_task(d, "orchestrator", "w1", "charlie");

    // --- success lines (spec §6) ---
    drover(d)
        .args(["task", "block", &a, "--after", &b])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!("Blocked {a} on {b}")));

    // Live readiness with zero engine change: the new edge drops `a` out of the
    // claimable frontier on the very next read (`ready_tasks` is SQL NOT EXISTS).
    drover(d)
        .args(["task", "ready"])
        .assert()
        .success()
        .stdout(predicate::str::contains(a.as_str()).not())
        .stdout(predicate::str::contains(b.as_str()));

    // Re-adding the same edge is honest and still exit 0 (D6).
    drover(d)
        .args(["task", "block", &a, "--after", &b])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!(
            "{a} already blocked on {b}"
        )));

    // `task show` renders the post-hoc edge as a real, unsatisfied prereq.
    drover(d)
        .args(["task", "show", &a])
        .assert()
        .success()
        .stdout(
            predicate::str::contains(format!("after: {b}"))
                .and(predicate::str::contains("blocked")),
        );

    drover(d)
        .args(["task", "unblock", &a, "--after", &b])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!("Unblocked {a} from {b}")));
    drover(d)
        .args(["task", "ready"])
        .assert()
        .success()
        .stdout(predicate::str::contains(a.as_str()));
    // Removing an absent edge is a no-op, not an error (D6).
    drover(d)
        .args(["task", "unblock", &a, "--after", &b])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!(
            "{a} was not blocked on {b}"
        )));

    // multi-prereq in ONE comma-delimited `--after` (spec §6): a line per edge.
    // This is the only assertion in the repo that exercises `value_delimiter`.
    drover(d)
        .args(["task", "block", &a, "--after", &format!("{b},{c}")])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!("Blocked {a} on {b}")))
        .stdout(predicate::str::contains(format!("Blocked {a} on {c}")));

    // --- every refusal: message on stderr + non-zero exit (spec §6) ---
    // cycle (D4): a depends on b, so b-after-a would close a → b → a.
    drover(d)
        .args(["task", "block", &b, "--after", &a])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cycle"));
    drover(d)
        .args(["task", "block", &a, "--after", &a])
        .assert()
        .failure()
        .stderr(predicate::str::contains("itself"));
    drover(d)
        .args(["task", "block", &a, "--after", "t-nope00"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("t-nope00"));
    // empty `--after` on BOTH verbs (guards a silent exit-0 no-op).
    drover(d)
        .args(["task", "block", &a])
        .assert()
        .failure()
        .stderr(predicate::str::contains("at least one prerequisite"));
    drover(d)
        .args(["task", "unblock", &a])
        .assert()
        .failure()
        .stderr(predicate::str::contains("at least one prerequisite"));

    // A BLANK `--after` segment is refused by name, before the store is touched:
    // `value_delimiter = ','` turns `--after ""` and a trailing comma into empty
    // ids, which used to reach `require_task` and come back as the invisible
    // `task  does not exist`. BOTH verbs, both shapes.
    for verb in ["block", "unblock"] {
        drover(d)
            .args(["task", verb, &a, "--after", ""])
            .assert()
            .failure()
            .stderr(
                predicate::str::contains("--after").and(predicate::str::contains("blank task id")),
            );
        drover(d)
            .args(["task", verb, &a, "--after", &format!("{b},")])
            .assert()
            .failure()
            .stderr(predicate::str::contains("blank task id"));
    }
    // The blank check runs BEFORE any store write, so the `unblock --after "{b},"`
    // refusal above did NOT strip the `b` edge on its way to the bad segment —
    // both prereqs from the multi-prereq block are still there.
    drover(d)
        .args(["task", "show", &a])
        .assert()
        .success()
        .stdout(predicate::str::contains(b.as_str()))
        .stdout(predicate::str::contains(c.as_str()))
        .stdout(predicate::str::contains("blocked on"));

    // cancelled prereq refused (D5). `delta` has no dependents, so `task cancel`
    // cannot cascade into a/b/c (`cancel_task` cascades, store.rs:2079).
    let f = create_task(d, "orchestrator", "w1", "delta");
    drover(d).args(["task", "cancel", &f]).assert().success();
    drover(d)
        .args(["task", "block", &a, "--after", &f])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot depend on cancelled task"));

    // non-queued refused (D2) — BOTH verbs, on a freshly claimed task.
    let e = create_task(d, "orchestrator", "w1", "echo");
    drover(d)
        .args(["task", "claim", "w1", &e])
        .assert()
        .success();
    drover(d)
        .args(["task", "block", &e, "--after", &b])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "prerequisites only affect queued tasks",
        ));
    drover(d)
        .args(["task", "unblock", &e, "--after", &b])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "prerequisites only affect queued tasks",
        ));

    // Both edits are chronicled under their own kinds (`tail` prints raw kinds).
    drover(d)
        .args(["tail", "--limit", "50"])
        .assert()
        .success()
        .stdout(predicate::str::contains("task_blocked"))
        .stdout(predicate::str::contains("task_dep_removed"));
}

#[test]
fn task_block_names_applied_and_unattempted_ids_on_a_mid_list_failure() {
    // `--after` is per-edge and deliberately NON-atomic (spec §4b), unlike
    // `task create --after`, which validates the whole list under one write lock.
    // So a mid-list refusal KEEPS the earlier edges and never even attempts the
    // later ids — and the operator used to be told about neither half. The
    // refusal must name both, keep the per-edge success lines verbatim, and still
    // exit non-zero carrying the store's own error. Same setup shape as
    // `task_block_and_unblock_edit_prereqs`.
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    init_workspace(d);
    join(d, "orchestrator", "orchestrator");
    join(d, "w1", "worker");

    let a = create_task(d, "orchestrator", "w1", "alpha");
    let b = create_task(d, "orchestrator", "w1", "bravo");
    let c = create_task(d, "orchestrator", "w1", "charlie");

    // b commits · t-nope00 refuses · c is never attempted.
    drover(d)
        .args(["task", "block", &a, "--after", &format!("{b},t-nope00,{c}")])
        .assert()
        .failure()
        // the store's original error is still what drives the non-zero exit
        .stderr(predicate::str::contains("t-nope00"))
        .stderr(predicate::str::contains(format!(
            "already applied before t-nope00 failed (and kept): {b}"
        )))
        .stderr(predicate::str::contains(format!(
            "never attempted because t-nope00 failed: {c}"
        )))
        // the per-edge success line for the committed edge is unchanged
        .stdout(predicate::str::contains(format!("Blocked {a} on {b}")));

    // The accounting is TRUE, not decorative: b really is a prereq now and c is
    // really absent.
    drover(d)
        .args(["task", "show", &a])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!("after: {b}")))
        .stdout(predicate::str::contains(c.as_str()).not());

    // Failure on the LAST id: say so, rather than leaving the operator to wonder
    // whether something was skipped.
    drover(d)
        .args(["task", "block", &a, "--after", &format!("{c},t-nope00")])
        .assert()
        .failure()
        .stderr(predicate::str::contains(format!(
            "already applied before t-nope00 failed (and kept): {c}"
        )))
        .stderr(predicate::str::contains(
            "was the last id — nothing was skipped",
        ));

    // Failure on the FIRST of several: nothing was applied, the rest was skipped.
    drover(d)
        .args(["task", "block", &a, "--after", &format!("t-nope00,{b}")])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "nothing was applied before t-nope00 failed",
        ))
        .stderr(predicate::str::contains(format!(
            "never attempted because t-nope00 failed: {b}"
        )));

    // A single-id `--after` cannot be partial, so it stays as terse as it was —
    // the refusal alone says everything.
    drover(d)
        .args(["task", "block", &a, "--after", "t-nope00"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("t-nope00"))
        .stderr(predicate::str::contains("note:").not());

    // `unblock` shares the same reporting helper. Its only reachable mid-list
    // failure is a concurrent claim flipping the task out of `queued` (D2)
    // BETWEEN two edges — `remove_task_dep` never validates the prereq id, so a
    // bogus one is a no-op `NotPresent` at exit 0. That race cannot be staged
    // deterministically from the CLI, so what is pinned here is the no-op
    // half: nothing is reported when nothing was skipped.
    drover(d)
        .args(["task", "unblock", &a, "--after", &format!("{b},t-nope00")])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!("Unblocked {a} from {b}")))
        .stdout(predicate::str::contains(format!(
            "{a} was not blocked on t-nope00"
        )))
        .stderr(predicate::str::contains("note:").not());
}

#[test]
fn task_block_notes_an_existing_assignee_once() {
    // Review minor 9: the board renders the owner chip 27 lines above the edit
    // rail, but a CLI operator saw nothing — and an assignee that already
    // consumed its assign message gets no stand-down from a hold. One `note:`
    // line after the loop. Deliberately NOT a message to the assignee:
    // `send_message` calls `require_active_agent`, which would make `task block`
    // hard-fail and roll the edge back whenever the assignee has gone inactive.
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    init_workspace(d);
    join(d, "orchestrator", "orchestrator");
    join(d, "w1", "worker");

    let prereq = create_task(d, "orchestrator", "w1", "schema");
    let pinned = create_task(d, "orchestrator", "w1", "held");

    drover(d)
        .args(["task", "block", &pinned, "--after", &prereq])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!(
            "Blocked {pinned} on {prereq}"
        )))
        .stdout(predicate::str::contains(format!(
            "note: {pinned} is assigned to w1"
        )));

    // `unblock` carries no note — removing a prereq cannot leave a worker
    // pointed at forbidden work.
    drover(d)
        .args(["task", "unblock", &pinned, "--after", &prereq])
        .assert()
        .success()
        .stdout(predicate::str::contains("note:").not());

    // The note DISCRIMINATES: a pooled task has no assignee yet, so there is
    // nobody to name and no note is printed.
    let out = drover(d)
        .args([
            "task",
            "create",
            "orchestrator",
            "--role",
            "coder",
            "--title",
            "pooled",
            "--body",
            "body",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    let pooled = stdout
        .split_whitespace()
        .find(|w| w.starts_with("t-"))
        .expect("pooled task id in output")
        .to_string();
    drover(d)
        .args(["task", "block", &pooled, "--after", &prereq])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!(
            "Blocked {pooled} on {prereq}"
        )))
        .stdout(predicate::str::contains("note:").not());
}

/// STALL A end to end, at the only surface the worker ever reads.
///
/// A pinned dependent's assignee is messaged once, at create time, while the
/// task is still blocked — and `main.rs:print_received` rendered that message
/// with an unconditional `→ Claim it` for a task `Store::claim_task`'s
/// dependency gate is guaranteed to refuse (`task … is blocked — waiting on …`).
/// The worker's first act on its first message was a certain error, and the
/// only signal it ever got about the task was wrong at the moment it was read.
///
/// Both halves of the stall are pinned here, because each is worthless without
/// the other: the blocked render must name the blocker and offer no claim, and
/// the message `Store::notify_pinned_ready` sends when the prerequisite passes
/// must offer the claim — otherwise "drover will message you when it is ready"
/// is a promise nothing keeps.
#[test]
fn a_blocked_assignment_names_its_blocker_and_the_ready_one_says_claim_it() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    init_workspace(d);
    join(d, "orchestrator", "orchestrator");
    join(d, "w1", "worker");
    join(d, "w2", "worker");

    let prereq = create_task(d, "orchestrator", "w1", "schema");
    let out = drover(d)
        .args([
            "task",
            "create",
            "orchestrator",
            "w2",
            "--title",
            "api",
            "--body",
            "body",
            "--after",
            &prereq,
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    // "Created task t-xxxxxx for w2: api (after t-yyyyyy)" — the FIRST `t-`
    // token is the new id; the prerequisite trails it.
    let dependent = String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .find(|w| w.starts_with("t-"))
        .expect("task id in output")
        .to_string();

    // w2 does exactly what `roles/worker.md` step 1 tells it to do.
    drover(d)
        .args(["receive", "w2"])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!("blocked on: {prereq}")))
        .stdout(predicate::str::contains("Claim it").not());

    // The prerequisite completes …
    drover(d)
        .args(["task", "claim", "w1", &prereq])
        .assert()
        .success();
    drover(d)
        .args(["task", "done", "w1", &prereq, "--summary", "built"])
        .assert()
        .success();
    drover(d)
        .args(["task", "pass", "orchestrator", &prereq, "--note", "ok"])
        .assert()
        .success();

    // … and the message that transition pushes is the one that says claim it —
    // and says which of the two it is. Byte-identical to the create-time assign
    // (the bare title), an assignee holding both unread saw ONE task rendered
    // twice with two `→ Claim it` lines; `READY <id>:` is the discriminator, on
    // `Store::fail_task`'s shipped `REWORK <id>:` precedent.
    drover(d)
        .args(["receive", "w2"])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!("READY {dependent}: api")))
        .stdout(predicate::str::contains(format!(
            "→ Claim it: drover task claim w2 {dependent}"
        )))
        .stdout(predicate::str::contains("blocked on").not());
}

/// The promise is printed only where drover COULD keep it.
///
/// `Store::notify_pinned_ready` sends to PINNED assignees — `target_role IS NULL
/// AND assigned_to = you` — but `print_received` printed "drover will message you
/// when it is ready" for any blocked task, including one that is no longer this
/// receiver's at all. The three worker briefs now send the agent back to
/// `receive --wait` on the strength of that line, so a promise made where nobody
/// will ever message is a permanent stall dressed as guidance.
///
/// ⚠ What is pinned here is a READ-TIME check, not delivery. It proves only that
/// the line is withheld from an agent the task has left; whether the agent that
/// HOLDS it is ever messaged is decided by the writers listed in the register on
/// `Store::notify_pinned_ready`, and `requeueing_a_promised_task_tells_the_assignee_it_was_taken_from`
/// is the test that pins this same requeue's other half.
///
/// One flow, both sides: the same blocked task, read by the agent it left and by
/// the agent it moved to.
#[test]
fn the_ready_promise_is_printed_only_to_the_agent_currently_pinned_to_the_task() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    init_workspace(d);
    join(d, "orchestrator", "orchestrator");
    join(d, "w1", "worker");
    join(d, "w2", "worker");

    let prereq = create_task(d, "orchestrator", "w1", "schema");
    let out = drover(d)
        .args([
            "task",
            "create",
            "orchestrator",
            "w1",
            "--title",
            "api",
            "--body",
            "body",
            "--after",
            &prereq,
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let dependent = String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .find(|w| w.starts_with("t-"))
        .expect("task id in output")
        .to_string();

    // The task moves to w2 while w1's assignment message is still unread.
    drover(d)
        .args(["task", "requeue", &dependent, "--to", "w2"])
        .assert()
        .success();

    // w1 still holds the assignment. It is blocked — and nothing will ever
    // message w1 about it, so it is named WITHOUT the promise. (w1 also holds
    // the prerequisite, which is genuinely its own and genuinely claimable, so
    // the claim assertion is scoped to the dependent.)
    drover(d)
        .args(["receive", "w1"])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!("blocked on: {prereq}")))
        .stdout(predicate::str::contains("drover will message you").not())
        .stdout(predicate::str::contains(format!("claim w1 {dependent}")).not());

    // w2 owns it now, so w2 gets the promise — and `Store::notify_pinned_ready`
    // is what keeps it.
    drover(d)
        .args(["receive", "w2"])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!("blocked on: {prereq}")))
        .stdout(predicate::str::contains(
            "drover will message you when it is ready",
        ));
}

/// The fourth arm `→ Claim it` still lied in: a `queued` task, unblocked and
/// perfectly claimable — by somebody else.
///
/// `Store::claim_task` requires `assigned_to == you` and refuses everything else
/// with `task … is assigned to X, not you`, so an unread assignment that has
/// since been requeued sent the reader straight into a guaranteed error. That is
/// the exact defect class this slice exists to kill, and the amended briefs now
/// teach agents to trust the line.
#[test]
fn an_assignment_that_moved_to_another_agent_says_so_instead_of_claim_it() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    init_workspace(d);
    join(d, "orchestrator", "orchestrator");
    join(d, "w1", "worker");
    join(d, "w2", "worker");

    let task = create_task(d, "orchestrator", "w1", "api");
    drover(d)
        .args(["task", "requeue", &task, "--to", "w2"])
        .assert()
        .success();

    drover(d)
        .args(["receive", "w1"])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!("[task {task}]")))
        .stdout(predicate::str::contains("Claim it").not())
        .stdout(predicate::str::contains(format!(
            "{task} is assigned to w2 now, not you"
        )));

    // The control: for the agent it IS assigned to, nothing changed.
    drover(d)
        .args(["receive", "w2"])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!(
            "→ Claim it: drover task claim w2 {task}"
        )));
}

/// The third arm: a task that is not claimable offers no claim.
///
/// `→ Claim it` was a sibling of the task lookup, so it also fired for a task
/// that had been cancelled out from under an unread assignment — an instruction
/// `Store::claim_task` refuses just as flatly (`task … is not queued`). The
/// assignment itself must still render, or the worker cannot tell WHICH task it
/// was told about.
///
/// The cancellation notice `Store::notify_pinned_cancelled` now sends lands in
/// the same `receive`, and it is the half that ends the wait: without it the
/// worker holds a blocked assignment, is told nothing, and sits on
/// `receive --wait` for a message that can never come.
#[test]
fn an_assignment_whose_task_is_no_longer_claimable_offers_no_claim() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    init_workspace(d);
    join(d, "orchestrator", "orchestrator");
    join(d, "w1", "worker");

    let task = create_task(d, "orchestrator", "w1", "api");
    drover(d).args(["task", "cancel", &task]).assert().success();

    drover(d)
        .args(["receive", "w1"])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!("[task {task}]")))
        .stdout(predicate::str::contains("Status: cancelled"))
        .stdout(predicate::str::contains("Claim it").not())
        .stdout(predicate::str::contains("blocked on").not())
        .stdout(predicate::str::contains(format!("CANCELLED {task}: api")));
}

/// STALL A, manufactured by STALL A's own fix, end to end at the surface the
/// worker reads.
///
/// `print_received` promises a pinned assignee that drover will message it when
/// its blocked task is ready, and the three worker briefs send it back to
/// `receive --wait` on that promise. `Store::cancel_task` cascades into the
/// dependent — which can then NEVER become ready — and told nobody, so the
/// assignee waited forever while `doctor --herd` printed OK on every check.
///
/// The notice is a one-way `KIND_SYSTEM` message from the supervisor, so it also
/// pins the renderer's other half: no `→ Reply` hint, because `drover inbox` is
/// kind-scoped (`questions_for_supervisor` reads `kind = question`) and would
/// never show that reply. It would not vanish — `drover pending`, `drover history`
/// and `drover tail` all carry it — it would just sit there as chatter while the
/// agent believed it had answered the operator. That channel is `drover ask`.
#[test]
fn cancelling_a_prereq_tells_the_dependents_assignee_the_wait_is_over() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    init_workspace(d);
    join(d, "orchestrator", "orchestrator");
    join(d, "w1", "worker");
    join(d, "w2", "worker");

    let prereq = create_task(d, "orchestrator", "w1", "schema");
    let out = drover(d)
        .args([
            "task",
            "create",
            "orchestrator",
            "w2",
            "--title",
            "api",
            "--body",
            "body",
            "--after",
            &prereq,
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let dependent = String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .find(|w| w.starts_with("t-"))
        .expect("task id in output")
        .to_string();

    // w2 reads the promise and goes back to waiting, exactly as its brief says.
    drover(d)
        .args(["receive", "w2"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "drover will message you when it is ready",
        ));

    drover(d)
        .args(["task", "cancel", &prereq])
        .assert()
        .success();

    // The message the promise implied can never come. This one comes instead,
    // and it names the cause.
    drover(d)
        .args(["receive", "w2"])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!("CANCELLED {dependent}")))
        .stdout(predicate::str::contains(&prereq))
        .stdout(predicate::str::contains("→ Reply").not());
}

/// STALL A, the THIRD writer, end to end at the surface the worker reads.
///
/// `Store::notify_pinned_ready` sends to whoever is pinned **at READY time**, so
/// `drover task requeue <id> --to <other>` hands the promised message to somebody
/// else. Live-reproduced at HEAD on this transcript: w1 reads *"drover will
/// message you when it is ready"*, the operator moves the task, the prerequisite
/// passes — and the only thing w1 ever hears again is a `PASSED` note about the
/// PREREQUISITE it happened to be holding. Not one word about the task it was told
/// to wait for; w2 gets the READY message and `doctor --herd` prints all seven OKs.
///
/// One flow, both sides, because the fix is only half a fix without either: the
/// agent that LOST the task must be told, and the agent that GAINED it must still
/// get the promise kept.
#[test]
fn requeueing_a_promised_task_tells_the_assignee_it_was_taken_from() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    init_workspace(d);
    join(d, "orchestrator", "orchestrator");
    join(d, "w1", "worker");
    join(d, "w2", "worker");

    let prereq = create_task(d, "orchestrator", "w1", "schema");
    let out = drover(d)
        .args([
            "task",
            "create",
            "orchestrator",
            "w1",
            "--title",
            "api",
            "--body",
            "body",
            "--after",
            &prereq,
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let dependent = String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .find(|w| w.starts_with("t-"))
        .expect("task id in output")
        .to_string();

    // w1 reads the promise and goes back to waiting, exactly as its brief says.
    drover(d)
        .args(["receive", "w1"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "drover will message you when it is ready",
        ));

    // The operator moves the task to w2.
    drover(d)
        .args(["task", "requeue", &dependent, "--to", "w2"])
        .assert()
        .success();

    // w1 is told the wait is over THEN — not whenever the prerequisite happens to
    // land — and it is told who has it. A one-way `KIND_SYSTEM` notice from the
    // supervisor, so this also pins the renderer's other half: no `→ Reply` hint,
    // because `drover inbox` is kind-scoped and would never show that reply.
    // (w1's mailbox holds nothing else at this point, so the negative is exact.)
    drover(d)
        .args(["receive", "w1"])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!("REASSIGNED {dependent}")))
        .stdout(predicate::str::contains("w2"))
        .stdout(predicate::str::contains("→ Reply").not());

    // The prerequisite lands, which is the moment the promise came due.
    drover(d)
        .args(["task", "claim", "w1", &prereq])
        .assert()
        .success();
    drover(d)
        .args(["task", "done", "w1", &prereq, "--summary", "built"])
        .assert()
        .success();
    drover(d)
        .args(["task", "pass", "orchestrator", &prereq, "--note", "ok"])
        .assert()
        .success();

    // The promise itself is still kept — for the agent that holds it now.
    drover(d)
        .args(["receive", "w2"])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!("READY {dependent}: api")))
        .stdout(predicate::str::contains(format!(
            "→ Claim it: drover task claim w2 {dependent}"
        )));

    // And only for that agent. w1 hears about the prerequisite it worked on and
    // nothing whatever about the task it no longer holds.
    drover(d)
        .args(["receive", "w1"])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!("PASSED {prereq}")))
        .stdout(predicate::str::contains(&dependent).not());
}

#[test]
fn task_create_pooled_role_targets_a_worker_role() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "boss", "orchestrator");

    // --role (no positional <to>) creates a pooled task.
    drover(tmp.path())
        .args([
            "task", "create", "boss", "--role", "coder", "--title", "leaf", "--body", "b",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("role coder"));

    // --gate is accepted and marks the pooled task gated (dispatch effect is
    // DISP-F06 / Task 7; here we only assert the flag is honored at create).
    drover(tmp.path())
        .args([
            "task", "create", "boss", "--role", "coder", "--gate", "--title", "deploy", "--body",
            "b",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("[gated]"));

    // A pinned create (positional <to>) is byte-for-byte unchanged (DISP-N01).
    join(tmp.path(), "worker-1", "worker");
    drover(tmp.path())
        .args([
            "task", "create", "boss", "worker-1", "--title", "pinned", "--body", "b",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("Created task"));
}

#[test]
fn task_create_role_and_to_are_mutually_exclusive_and_role_is_validated() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "boss", "orchestrator");

    // Neither <to> nor --role.
    drover(tmp.path())
        .args(["task", "create", "boss", "--title", "x", "--body", "b"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("needs an owner"));

    // Both <to> and --role (worker-1 need not exist — the guard fires first).
    drover(tmp.path())
        .args([
            "task", "create", "boss", "worker-1", "--role", "coder", "--title", "x", "--body", "b",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("exactly one"));

    // --role orchestrator refused (decision 9: never a dispatch target).
    drover(tmp.path())
        .args([
            "task",
            "create",
            "boss",
            "--role",
            "orchestrator",
            "--title",
            "x",
            "--body",
            "b",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("dispatch target"));

    // --role manager (legacy alias → orchestrator) refused too.
    drover(tmp.path())
        .args([
            "task", "create", "boss", "--role", "manager", "--title", "x", "--body", "b",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("dispatch target"));

    // An unknown role is refused, naming it.
    drover(tmp.path())
        .args([
            "task", "create", "boss", "--role", "wizard", "--title", "x", "--body", "b",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("unknown role 'wizard'"));
}

#[test]
fn gate_flag_marks_task_and_inbox_surfaces_it() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "manager", "manager");
    join(tmp.path(), "worker-1", "worker");

    // `--gate` at create flags the task; the operator inbox lists it.
    let out = drover(tmp.path())
        .args([
            "task", "create", "manager", "--role", "coder", "--title", "deploy", "--gate",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "create failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let task_id = stdout
        .split_whitespace()
        .find(|w| w.starts_with("t-"))
        .expect("task id in output")
        .to_string();

    let inbox = drover(tmp.path()).args(["inbox"]).output().unwrap();
    let text = String::from_utf8_lossy(&inbox.stdout).to_string();
    assert!(text.contains("GATES PENDING"), "no gates section: {text}");
    assert!(text.contains(&task_id), "gate task id missing: {text}");

    // Approving clears it from the pending surface.
    drover(tmp.path())
        .args(["gate", "approve", &task_id])
        .assert()
        .success()
        .stdout(predicate::str::contains("Gate approved"));
    let inbox = drover(tmp.path()).args(["inbox"]).output().unwrap();
    let text = String::from_utf8_lossy(&inbox.stdout).to_string();
    assert!(
        !text.contains("GATES PENDING"),
        "gate still pending after approve: {text}"
    );
}

#[test]
fn gate_hold_withholds_until_reapproved() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    join(tmp.path(), "manager", "manager");
    join(tmp.path(), "worker-1", "worker");

    let out = drover(tmp.path())
        .args([
            "task", "create", "manager", "--role", "coder", "--title", "deploy", "--gate",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let task_id = stdout
        .split_whitespace()
        .find(|w| w.starts_with("t-"))
        .expect("task id in output")
        .to_string();

    drover(tmp.path())
        .args(["gate", "hold", &task_id])
        .assert()
        .success()
        .stdout(predicate::str::contains("Gate held"));

    // `held` ≠ `required`, so it drops off the pending-gate inbox surface.
    let inbox = drover(tmp.path()).args(["inbox"]).output().unwrap();
    let text = String::from_utf8_lossy(&inbox.stdout).to_string();
    assert!(!text.contains(&task_id), "held gate still shown: {text}");
}

/// F5 (DISP-F06 robustness): `drover gate approve|hold <bogus-id>` must fail
/// loudly and write NOTHING — no orphan `meta[gate:<id>]` and no phantom
/// `gate_*` chronicle event referencing a task that does not exist. Without the
/// `require_task` guard the verb wrote the meta + logged a phantom
/// `gate_approved`, corrupting the very audit trail this slice adds.
#[test]
fn gate_verb_rejects_a_bogus_task_id_and_writes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());

    let bogus = "t-does-not-exist";
    // Both verbs are guarded by the same existence check.
    drover(tmp.path())
        .args(["gate", "approve", bogus])
        .assert()
        .failure()
        .stderr(predicate::str::contains("does not exist"));
    drover(tmp.path())
        .args(["gate", "hold", bogus])
        .assert()
        .failure()
        .stderr(predicate::str::contains("does not exist"));

    // No orphan meta and no phantom gate_* event were written.
    let store = drover::open_store(tmp.path()).unwrap();
    assert!(
        store.gate_state(bogus).unwrap().is_none(),
        "a rejected gate verb must not write meta[gate:<id>]"
    );
    let gate_events = store
        .recent_events(1000)
        .unwrap()
        .into_iter()
        .filter(|e| e.kind.starts_with("gate_"))
        .count();
    assert_eq!(
        gate_events, 0,
        "no phantom gate_* event for a bogus task id"
    );
}

#[test]
fn dispatch_mode_writes_override_and_status_reflects_it() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());

    // Fresh workspace: no run-override, no drover.yml stanza → default auto.
    drover(tmp.path())
        .args(["dispatch", "status"])
        .assert()
        .success()
        .stdout(predicate::str::contains("mode:    auto (default)"));

    // Write the run-override meta (DISP-F09).
    drover(tmp.path())
        .args(["dispatch", "mode", "gated"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Dispatch mode set to gated"));

    // Status now resolves the override and names its source.
    drover(tmp.path())
        .args(["dispatch", "status"])
        .assert()
        .success()
        .stdout(predicate::str::contains("mode:    gated (run override)"));

    // An unknown mode is refused, naming the valid set (validated against DISPATCH_MODES).
    drover(tmp.path())
        .args(["dispatch", "mode", "turbo"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("auto, gated, or manual"));
}

#[test]
fn dispatch_status_lists_a_pending_gate() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    // A creator to author the pooled task, and an idle coder so the GATE — not
    // a missing agent — is why status surfaces the task.
    join(tmp.path(), "orchestrator", "orchestrator");
    join(tmp.path(), "coder-1", "coder");

    // Pooled + gated: assigned_to NULL, target_role=coder, meta[gate:<id>]=required.
    drover(tmp.path())
        .args([
            "task",
            "create",
            "orchestrator",
            "--role",
            "coder",
            "--gate",
            "--title",
            "deploygate",
            "--body",
            "ship it",
        ])
        .assert()
        .success();

    drover(tmp.path())
        .args(["dispatch", "status"])
        .assert()
        .success()
        .stdout(predicate::str::contains("1 pending"))
        .stdout(predicate::str::contains("deploygate"));
}

/// DISP-N04 / DISP-F05 — the two-process double-assign race: the requirement-gap
/// VALIDATION beat, distinct from Task 4's single-process unit guards. Two OS
/// processes tick `dispatch_ready` against a saturated pool (N ready pooled tasks
/// × N idle role-matched agents), released together onto the still-unassigned
/// pool. The composed `BEGIN IMMEDIATE` guard — task-side `assigned_to IS NULL`,
/// agent-side `NOT EXISTS(… queued/claimed)` — must let no task reach two agents
/// and no agent reach two open tasks, while still saturating the pool. Mirrors the
/// D9 harness of `concurrent_asks_do_not_leave_phantom_supervisors` (cli.rs:2095):
/// the second supervisor is this very test binary re-executed with
/// `--exact dispatch_race_child`.
#[test]
fn two_process_dispatch_saturation_race() {
    const N: usize = 20;

    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());

    // Saturated pool: one creator, N idle coders, N ready pooled coder tasks
    // (no deps → every one is immediately dispatchable, assigned_to NULL).
    let mut task_ids: Vec<String> = Vec::with_capacity(N);
    {
        let store = drover::open_store(tmp.path()).unwrap();
        store.ensure_fixed_agent("boss", "orchestrator").unwrap();
        for i in 1..=N {
            store
                .ensure_fixed_agent(&format!("coder-{i}"), "coder")
                .unwrap();
        }
        for i in 1..=N {
            let id = store
                .create_pooled_task_with_deps("boss", "coder", &format!("task-{i}"), "body", 1, &[])
                .unwrap();
            task_ids.push(id);
        }
        // Pre-race: the whole pool is dispatchable and nothing is assigned yet.
        assert_eq!(
            store.dispatchable_tasks().unwrap().len(),
            N,
            "all {N} pooled tasks must be dispatchable before the race"
        );
    } // drop the writer handle before the children open their own connections.

    let agent_ids: Vec<String> = (1..=N).map(|i| format!("coder-{i}")).collect();

    // Barrier: a shared start instant so both processes hit the UNassigned pool
    // together — the only window in which the guards are actually contended.
    let start_ms = drover::util::now_ms() + 300;
    let bin = std::env::current_exe().unwrap();
    let children: Vec<_> = ["task", "agent"]
        .iter()
        .map(|order| {
            std::process::Command::new(&bin)
                .args([
                    "dispatch_race_child",
                    "--exact",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env("HOME", tmp.path())
                .env("DROVER_RACE_WORKSPACE", tmp.path())
                .env("DROVER_RACE_TASKS", task_ids.join(","))
                .env("DROVER_RACE_AGENTS", agent_ids.join(","))
                .env("DROVER_RACE_ORDER", *order)
                .env("DROVER_RACE_START_MS", start_ms.to_string())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap()
        })
        .collect();
    for child in children {
        assert!(
            child.wait_with_output().unwrap().status.success(),
            "a race child process exited non-zero"
        );
    }

    // --- Invariants against the single committed final state. No task is ever
    // freed in this test, so the final rows ARE the cumulative history. ---
    let store = drover::open_store(tmp.path()).unwrap();
    let tasks = store.list_tasks(None, None).unwrap();

    // (1) Zero agent holding two queued/claimed tasks (agent-side NOT EXISTS guard).
    let mut load: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut assigned = 0usize;
    for t in &tasks {
        if let Some(agent) = &t.assigned_to {
            if t.status == "queued" || t.status == "claimed" {
                *load.entry(agent.clone()).or_default() += 1;
                assigned += 1;
            }
        }
    }
    for (agent, n) in &load {
        assert!(
            *n <= 1,
            "agent {agent} loaded {n}-deep — WIP=1 (DISP-N04) violated"
        );
    }

    // (2) The pool saturated fully: every task assigned, each to a distinct agent.
    assert_eq!(
        assigned, N,
        "expected all {N} pooled tasks assigned exactly once"
    );
    assert_eq!(
        load.len(),
        N,
        "expected {N} distinct assignees — no throughput lost"
    );

    // (3) Zero task assigned to two agents: exactly one durable `task_dispatch`
    //     event per task (task-side `assigned_to IS NULL` guard). A broken guard
    //     leaves a second, permanent dispatch event even if the final row looks
    //     clean.
    let dispatches: Vec<_> = store
        .recent_events(100_000)
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == "task_dispatch")
        .collect();
    assert_eq!(
        dispatches.len(),
        N,
        "expected exactly {N} task_dispatch events"
    );
    let uniq_tasks: std::collections::HashSet<_> = dispatches
        .iter()
        .filter_map(|e| e.task_id.clone())
        .collect();
    assert_eq!(
        uniq_tasks.len(),
        N,
        "a task was dispatched more than once (double-assign)"
    );
}

/// The child half of `two_process_dispatch_saturation_race` (the D9 two-process
/// method). With no `DROVER_RACE_*` env it is an inert no-op, harmless in a normal
/// suite run; the parent re-execs this very binary with `--exact dispatch_race_child`
/// and the env set, turning it into a second supervisor ticking `dispatch_ready`.
#[test]
fn dispatch_race_child() {
    let workspace = match std::env::var("DROVER_RACE_WORKSPACE") {
        Ok(w) => w,
        Err(_) => return, // normal suite run — not the child invocation.
    };
    let tasks: Vec<String> = std::env::var("DROVER_RACE_TASKS")
        .unwrap()
        .split(',')
        .map(str::to_string)
        .collect();
    let agents: Vec<String> = std::env::var("DROVER_RACE_AGENTS")
        .unwrap()
        .split(',')
        .map(str::to_string)
        .collect();
    let order = std::env::var("DROVER_RACE_ORDER").unwrap();
    let start_ms: i64 = std::env::var("DROVER_RACE_START_MS")
        .unwrap()
        .parse()
        .unwrap();

    let store = drover::open_store(std::path::Path::new(&workspace)).unwrap();

    // Both processes wait to the same instant, then begin on the unassigned pool.
    while drover::util::now_ms() < start_ms {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }

    // Sweep every (task, agent) pair; the two processes nest in opposite orders so
    // the task-side and agent-side guards are both contended. A lost race returns
    // Ok(false) writing nothing; a transient lock error is retried by the next
    // sweep. The parent checks the invariants against the final committed state.
    const SWEEPS: usize = 6;
    for _ in 0..SWEEPS {
        if order == "agent" {
            for agent in &agents {
                for task in &tasks {
                    let _ = store.dispatch_ready(task, agent);
                }
            }
        } else {
            for task in &tasks {
                for agent in &agents {
                    let _ = store.dispatch_ready(task, agent);
                }
            }
        }
    }
}

/// D13 / blocker B1: join doctrine orders EVERY agent to run `drover init`, and
/// a worker's pane cwd is its worktree — which lives inside the herd's own
/// `.drover/`. A plain `current_dir()` init there creates a nested workspace
/// with its own empty herd.db, `find_workspace` then stops at the nearest one,
/// and the agent registers into a database nobody is watching. Both workers
/// would fail to join and `up` would time out.
#[test]
fn init_inside_the_dot_drover_subtree_refreshes_the_enclosing_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    let ws = std::fs::canonicalize(tmp.path()).unwrap();

    // Exactly the shape `herd.rs:1796-1807` hands a writing agent.
    let worktree = ws.join(".drover").join("worktrees").join("worker-1");
    std::fs::create_dir_all(&worktree).unwrap();

    drover(&worktree)
        .arg("init")
        .assert()
        .success()
        .stdout(predicate::str::contains(ws.display().to_string()));

    assert!(
        !worktree.join(".drover").exists(),
        "a nested workspace inside .drover/ would split the herd"
    );
}

/// D13 is narrowly scoped on purpose: a plain SIBLING subdirectory is not inside
/// the herd's `.drover/`, so it still gets its own workspace and subproject
/// herds keep working.
#[test]
fn init_in_a_plain_subdirectory_still_creates_its_own_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    let ws = std::fs::canonicalize(tmp.path()).unwrap();

    let sub = ws.join("sub");
    std::fs::create_dir_all(&sub).unwrap();

    drover(&sub)
        .arg("init")
        .assert()
        .success()
        .stdout(predicate::str::contains(sub.display().to_string()));

    assert!(
        sub.join(".drover").exists(),
        "a subproject directory still gets its own workspace"
    );
}

/// The hard spend ceiling (`up --deadline`), at the command line.
///
/// A ceiling exists to bound what a herd spends while nobody is watching, so
/// the one thing a typo must never do is produce an UNBOUNDED run that reports
/// itself as protected. `--deadline 45x` has to fail here, in front of the
/// person who typed it, before a single agent is spawned.
#[test]
fn a_malformed_spend_ceiling_refuses_the_launch_and_names_the_flag() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    drover(tmp.path())
        .args(["up", "--team", "dev", "--deadline", "45x"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("45x"));
    // and nothing was launched on the way to failing
    drover(tmp.path())
        .arg("agents")
        .assert()
        .success()
        .stdout(predicate::str::contains("orchestrator").not());
}

#[test]
fn the_spend_ceiling_flag_is_documented_in_up_help() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    drover(tmp.path())
        .args(["up", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("--deadline"))
        // The help text has to say the part that matters: it fires unattended.
        .stdout(predicate::str::contains("watching"));
}

/// A refused `drover up` must not touch the running herd's spend ceiling.
///
/// Found by review, not by the gate. The arm/disarm used to sit beside the
/// `up` event — above the preflight, above `choose_host`, above the tmux and
/// herdr "already running" bails — so an `up` typed into the wrong window
/// against a LIVE herd printed its stages, rewrote that herd's ceiling, and
/// then refused. Silently disarming a 45-minute limit, or arming a 5-minute
/// one on a herd nobody asked to bound. Nothing surfaces this key — it is in
/// no snapshot, no dash, no `doctor` — so it could never have been noticed.
///
/// ⚠ The refusal has to land INSIDE the window, or the test proves nothing.
/// An unknown `--team` is refused while loading the roster, which is ABOVE the
/// old position too — that version of this test passed with the defect fully
/// restored. A PATH without `drover` fails the PREFLIGHT, which sits between
/// the old position (beside the `up` event) and the new one (after the host is
/// resolved, before any pane), so it bites in exactly the right place.
#[test]
fn a_refused_up_leaves_the_spend_ceiling_exactly_as_it_found_it() {
    let tmp = tempfile::tempdir().unwrap();
    init_workspace(tmp.path());
    let db = tmp.path().join(".drover").join("herd.db");

    // A ceiling armed by the run that IS live.
    let armed = drover::util::now_ms() + 45 * 60 * 1000;
    {
        let store = drover::store::Store::open(&db).unwrap();
        store
            .set_meta(drover::herd::META_DEADLINE_AT, &armed.to_string())
            .unwrap();
    }

    // PATH without `drover` on it → preflight refuses the launch.
    let out = drover(tmp.path())
        .env("PATH", "/usr/bin:/bin")
        .args(["up", "--team", "dev", "--deadline", "5m"])
        .assert()
        .failure();
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(
        stderr.contains("cargo install --path ."),
        "the refusal must be the PREFLIGHT (inside the window), not an earlier \
         one — otherwise this test cannot see the defect: {stderr}"
    );

    let store = drover::store::Store::open(&db).unwrap();
    assert_eq!(
        drover::herd::herd_deadline_at(&store),
        Some(armed),
        "a launch that refused must not re-arm — or disarm — the ceiling of a \
         herd it did not start"
    );
}

/// `drover deadline` — the read surface and the live control the ceiling
/// shipped without.
///
/// v0.21.0 gave the ceiling exactly one writer (`drover up`) and no reader at
/// all: it lived in a meta row absent from every snapshot, the dash and
/// `doctor`. The first real use hit both halves in one session — a live run
/// needed extending and the only way was to edit the database by hand, and
/// nothing could answer "is this run bounded".
mod deadline_verb {
    use super::*;

    fn ws() -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        init_workspace(tmp.path());
        tmp
    }

    #[test]
    fn with_no_argument_it_reports_an_unarmed_herd_and_says_how_to_arm_one() {
        let tmp = ws();
        drover(tmp.path())
            .arg("deadline")
            .assert()
            .success()
            .stdout(predicate::str::contains("No spend ceiling armed"))
            .stdout(predicate::str::contains("drover deadline 45m"));
    }

    #[test]
    fn arming_then_reading_back_reports_the_remaining_time() {
        let tmp = ws();
        drover(tmp.path())
            .args(["deadline", "45m"])
            .assert()
            .success()
            .stdout(predicate::str::contains("Ceiling armed"));
        // The read surface: the whole reason the verb exists.
        drover(tmp.path())
            .arg("deadline")
            .assert()
            .success()
            .stdout(predicate::str::contains("Spend ceiling:"))
            .stdout(predicate::str::contains("remaining"));
    }

    #[test]
    fn clear_disarms_and_is_idempotent() {
        let tmp = ws();
        drover(tmp.path())
            .args(["deadline", "45m"])
            .assert()
            .success();
        drover(tmp.path())
            .args(["deadline", "--clear"])
            .assert()
            .success()
            .stdout(predicate::str::contains("Ceiling cleared"));
        // Typing it twice is how an off switch gets used.
        drover(tmp.path())
            .args(["deadline", "--clear"])
            .assert()
            .success()
            .stdout(predicate::str::contains("Nothing to clear"));
        drover(tmp.path())
            .arg("deadline")
            .assert()
            .success()
            .stdout(predicate::str::contains("No spend ceiling armed"));
    }

    /// A ceiling already in the past is not "0s remaining" — that reads as
    /// still running. It is the supervisor's next tick.
    #[test]
    fn a_passed_ceiling_reports_as_passed_not_as_remaining() {
        let tmp = ws();
        {
            let store = drover::store::Store::open(&tmp.path().join(".drover/herd.db")).unwrap();
            store
                .set_meta(
                    drover::herd::META_DEADLINE_AT,
                    &(drover::util::now_ms() - 60_000).to_string(),
                )
                .unwrap();
        }
        drover(tmp.path())
            .arg("deadline")
            .assert()
            .success()
            .stdout(predicate::str::contains("PASSED"))
            .stdout(predicate::str::contains("remaining").not());
    }

    /// Same strictness as `up --deadline`: a typo must refuse, never read as
    /// "no ceiling", and must not disturb the ceiling already armed.
    #[test]
    fn a_malformed_duration_refuses_and_leaves_the_existing_ceiling_alone() {
        let tmp = ws();
        drover(tmp.path())
            .args(["deadline", "45m"])
            .assert()
            .success();
        let before = {
            let store = drover::store::Store::open(&tmp.path().join(".drover/herd.db")).unwrap();
            drover::herd::herd_deadline_at(&store)
        };
        drover(tmp.path())
            .args(["deadline", "45x"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("45x"));
        let store = drover::store::Store::open(&tmp.path().join(".drover/herd.db")).unwrap();
        assert_eq!(
            drover::herd::herd_deadline_at(&store),
            before,
            "a refused edit must not disturb the ceiling that was already armed"
        );
    }

    /// Arming is recorded. The run that motivated this verb had its ceiling
    /// extended by hand and nothing anywhere said so.
    #[test]
    fn arming_and_clearing_both_land_in_the_chronicle() {
        let tmp = ws();
        drover(tmp.path())
            .args(["deadline", "45m"])
            .assert()
            .success();
        drover(tmp.path())
            .args(["deadline", "--clear"])
            .assert()
            .success();
        let store = drover::store::Store::open(&tmp.path().join(".drover/herd.db")).unwrap();
        let rows: Vec<_> = store
            .recent_events(50)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == "herd_deadline_set")
            .collect();
        assert_eq!(
            rows.len(),
            2,
            "arm and clear are both operator decisions: {rows:?}"
        );
        assert_eq!(
            drover::snapshot::event_label("herd_deadline_set"),
            ("CEILING", "v-cyan"),
            "and neither renders as the anonymous dim PULSE"
        );
    }
}
