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
        // stale half-removed worktree: let git clean its bookkeeping first
        let _ = git(ws, &["worktree", "prune"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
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
pub fn prune_agent(ws: &Path, agent_id: &str) -> Result<()> {
    let dir = worktree_dir(ws, agent_id);
    if dir.exists() {
        let _ = git(
            ws,
            &["worktree", "remove", "--force", &dir.to_string_lossy()],
        );
    }
    let _ = git(ws, &["worktree", "prune"]);
    let _ = git(ws, &["branch", "-d", &branch_name(agent_id)]); // keeps unmerged
    Ok(())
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
            match git(ws, &["worktree", "remove", "--force", &p_str]) {
                Ok(_) => lines.push(format!("removed worktree {p_str}")),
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
            Err(_) if !force => lines.push(format!("kept unmerged branch {branch} (use --force)")),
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
        let dir = std::env::temp_dir().join(format!("drover-gitspace-{}", std::process::id()));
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
}
