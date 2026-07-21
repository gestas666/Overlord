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

    // The plain-text status word and the backlog.yml/JSON status word are the
    // same token, because both come from Status — a rename in backlog.rs can
    // never desync the human output from the file.
    let word = open[0]["status"].as_str().unwrap().to_string();
    drover(tmp.path())
        .args(["backlog", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains(word));

    drover(tmp.path())
        .args(["backlog", "show", "b-done01"])
        .assert()
        .success()
        .stdout(predicate::str::contains("line one"))
        .stdout(predicate::str::contains("line two"))
        .stdout(predicate::str::contains("shipped it"));

    drover(tmp.path())
        .args(["backlog", "show", "b-nope00"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("no backlog item with id b-nope00"));
}
