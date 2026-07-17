//! Git isolation primitives: every writing agent gets its own worktree on
//! its own branch under .drover/worktrees/<agent-id>. The engine ONLY
//! provisions and prunes; integration is the orchestrator's job (doctrine).

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::roles::canonical_role;

pub fn is_git_repo(ws: &Path) -> bool {
    ws.join(".git").exists()
}

/// Roles that mutate the codebase and therefore need isolation.
pub fn writing_role(role: &str) -> bool {
    matches!(canonical_role(role), "worker" | "coder")
}

fn git(ws: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .current_dir(ws)
        .args(args)
        .output()
        .with_context(|| format!("failed to run git {args:?}"))?;
    if !out.status.success() {
        bail!(
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub fn branch_name(agent_id: &str) -> String {
    format!("drover/{agent_id}")
}

pub fn worktree_dir(ws: &Path, agent_id: &str) -> PathBuf {
    ws.join(".drover").join("worktrees").join(agent_id)
}

/// Create (or reuse) the agent's worktree + branch. Idempotent:
/// - worktree exists → reuse
/// - branch exists but worktree missing → re-add worktree on that branch
/// - neither → create branch off HEAD and add worktree
pub fn provision(ws: &Path, agent_id: &str) -> Result<PathBuf> {
    if !is_git_repo(ws) {
        bail!("{} is not a git repository", ws.display());
    }
    crate::store::validate_name("agent", agent_id)?;
    let dir = worktree_dir(ws, agent_id);
    if dir.join(".git").exists() {
        return Ok(dir);
    }
    if dir.exists() {
        // stale half-removed worktree: clear leftovers before pruning bookkeeping
        let _ = std::fs::remove_dir_all(&dir);
    }
    // Always clear stale registered-but-missing worktree bookkeeping first. This
    // covers both an in-place half-removed dir (above) AND an out-of-band `rm -rf`
    // that left git still thinking the worktree exists — without this, `git
    // worktree add` fails with "missing but already registered worktree".
    let _ = git(ws, &["worktree", "prune"]);
    std::fs::create_dir_all(dir.parent().expect("worktrees dir"))?;
    let branch = branch_name(agent_id);
    let dir_str = dir.to_string_lossy();
    let exists = git(ws, &["branch", "--list", &branch])?;
    if exists.is_empty() {
        git(ws, &["worktree", "add", "-b", &branch, &dir_str])?;
    } else {
        git(ws, &["worktree", "add", &dir_str, &branch])?;
    }
    Ok(dir)
}

/// Remove ONE agent's worktree and its branch when merged — the
/// `git.prune_on_pass` hook (Task 8 wires it into `task pass`).
/// Safe-by-default: never force-removes a worktree — uncommitted tracked
/// work is left in place instead of destroyed. Returns human-readable lines
/// describing what happened, for the caller to print.
pub fn prune_agent(ws: &Path, agent_id: &str) -> Result<Vec<String>> {
    let mut lines = Vec::new();
    let dir = worktree_dir(ws, agent_id);
    if dir.exists() {
        match git(ws, &["worktree", "remove", &dir.to_string_lossy()]) {
            Ok(_) => lines.push(format!("removed worktree for {agent_id}")),
            Err(e) => lines.push(format!("kept {agent_id} worktree (uncommitted work): {e}")),
        }
    }
    let _ = git(ws, &["worktree", "prune"]);
    let branch = branch_name(agent_id);
    match git(ws, &["branch", "-d", &branch]) {
        Ok(_) => lines.push(format!("deleted merged branch {branch}")),
        Err(_) => lines.push(format!("kept branch {branch} (unmerged or in use)")),
    }
    Ok(lines)
}

/// Remove all drover worktrees; delete fully-merged drover/* branches
/// (all of them when force). Returns human lines for the caller to print.
pub fn prune(ws: &Path, force: bool) -> Result<Vec<String>> {
    let mut lines = Vec::new();
    if !is_git_repo(ws) {
        return Ok(lines);
    }
    let root = ws.join(".drover").join("worktrees");
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.flatten() {
            let p = entry.path();
            let p_str = p.to_string_lossy().into_owned();
            let mut wt_args = vec!["worktree", "remove"];
            if force {
                wt_args.push("--force");
            }
            wt_args.push(&p_str);
            match git(ws, &wt_args) {
                Ok(_) => lines.push(format!("removed worktree {p_str}")),
                Err(e) if !force => lines.push(format!(
                    "kept worktree {p_str} (uncommitted work; use --force): {e}"
                )),
                Err(e) => lines.push(format!("worktree {p_str}: {e}")),
            }
        }
    }
    let _ = git(ws, &["worktree", "prune"]);
    let branches = git(
        ws,
        &["branch", "--list", "drover/*", "--format=%(refname:short)"],
    )?;
    for branch in branches.lines().filter(|l| !l.is_empty()) {
        let flag = if force { "-D" } else { "-d" };
        match git(ws, &["branch", flag, branch]) {
            Ok(_) => lines.push(format!("deleted branch {branch}")),
            Err(e) if !force && e.to_string().contains("not fully merged") => {
                lines.push(format!("kept unmerged branch {branch} (use --force)"))
            }
            Err(e) => lines.push(format!("branch {branch}: {e}")),
        }
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn init_repo() -> std::path::PathBuf {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("drover-gitspace-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for args in [
            vec!["init", "-b", "main"],
            vec!["config", "user.email", "t@t"],
            vec!["config", "user.name", "t"],
            vec!["commit", "--allow-empty", "-m", "root"],
        ] {
            assert!(Command::new("git")
                .current_dir(&dir)
                .args(&args)
                .status()
                .unwrap()
                .success());
        }
        dir
    }

    #[test]
    fn writing_roles_are_worker_and_coder() {
        assert!(writing_role("worker"));
        assert!(writing_role("coder"));
        assert!(!writing_role("orchestrator"));
        assert!(!writing_role("reviewer"));
        assert!(!writing_role("researcher"));
    }

    #[test]
    fn provision_is_idempotent_and_branched() {
        let ws = init_repo();
        let wt = provision(&ws, "worker-1").unwrap();
        assert!(wt.ends_with(".drover/worktrees/worker-1"));
        assert!(wt.join(".git").exists()); // worktree marker file
        let again = provision(&ws, "worker-1").unwrap();
        assert_eq!(wt, again);
        let out = Command::new("git")
            .current_dir(&ws)
            .args(["branch", "--list", "drover/worker-1"])
            .output()
            .unwrap();
        assert!(!out.stdout.is_empty(), "branch drover/worker-1 must exist");
    }

    #[test]
    fn non_repo_provision_errors() {
        let dir = std::env::temp_dir().join("drover-gitspace-norepo");
        let _ = std::fs::create_dir_all(&dir);
        assert!(!is_git_repo(&dir));
        assert!(provision(&dir, "w").is_err());
    }

    #[test]
    fn provision_readds_after_out_of_band_removal() {
        let ws = init_repo();
        let wt = provision(&ws, "w").unwrap();
        assert!(wt.join(".git").exists());
        std::fs::remove_dir_all(&wt).unwrap();
        let again = provision(&ws, "w").unwrap();
        assert_eq!(wt, again);
        assert!(again.exists());
        assert!(again.join(".git").exists());
    }

    #[test]
    fn prune_without_force_keeps_dirty_worktree() {
        let ws = init_repo();
        let wt = provision(&ws, "w").unwrap();
        std::fs::write(wt.join("new.txt"), "data").unwrap();
        assert!(Command::new("git")
            .current_dir(&wt)
            .args(["add", "new.txt"])
            .status()
            .unwrap()
            .success());
        let _ = prune(&ws, false).unwrap();
        assert!(
            wt.exists(),
            "prune(force=false) must not destroy uncommitted work"
        );
        let _ = prune(&ws, true).unwrap();
        assert!(!wt.exists(), "prune(force=true) should remove the worktree");
    }

    #[test]
    fn prune_agent_keeps_worktree_with_uncommitted_work() {
        let ws = init_repo();
        let wt = provision(&ws, "w").unwrap();
        std::fs::write(wt.join("new.txt"), "data").unwrap();
        assert!(Command::new("git")
            .current_dir(&wt)
            .args(["add", "new.txt"])
            .status()
            .unwrap()
            .success());
        let lines = prune_agent(&ws, "w").unwrap();
        assert!(wt.exists(), "worktree with uncommitted work must be kept");
        assert!(lines
            .iter()
            .any(|l| l.contains("kept") && l.contains("uncommitted work")));
    }

    #[test]
    fn prune_agent_removes_clean_worktree() {
        let ws = init_repo();
        let wt = provision(&ws, "w").unwrap();
        let lines = prune_agent(&ws, "w").unwrap();
        assert!(!wt.exists(), "clean worktree should be removed");
        assert!(lines.iter().any(|l| l.contains("removed worktree for w")));
    }
}
