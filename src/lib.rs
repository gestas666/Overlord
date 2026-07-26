pub mod backlog;
pub mod config;
pub mod digest;
pub mod doctor;
pub mod gitspace;
pub mod herd;
pub mod host;
pub mod init;
pub mod loadout;
pub mod personas;
pub mod roles;
pub mod session;
pub mod setup;
pub mod snapshot;
pub mod store;
pub mod teams;
#[cfg(feature = "telemetry")]
pub mod telemetry;
#[cfg(feature = "tui")]
pub mod tui;
pub mod util;
pub mod verbs;
pub mod watch;

use anyhow::{bail, Result};
use std::path::{Path, PathBuf};

/// Walk up from cwd looking for a .drover workspace.
pub fn find_workspace() -> Result<PathBuf> {
    find_workspace_from(&std::env::current_dir()?)
}

/// Walk up from `start` looking for a .drover workspace — the GUI hands a
/// picked directory in here (a Dock-launched app has no meaningful cwd).
pub fn find_workspace_from(start: &Path) -> Result<PathBuf> {
    let mut dir = start.to_path_buf();
    loop {
        if dir.join(".drover").exists() {
            return Ok(dir);
        }
        if !dir.pop() {
            bail!("Not a drover workspace. Run `drover init` first.");
        }
    }
}

pub fn db_path(workspace: &Path) -> PathBuf {
    workspace.join(".drover").join("herd.db")
}

pub fn open_store(workspace: &Path) -> Result<store::Store> {
    store::Store::open(&db_path(workspace))
}

pub fn sessions_dir(workspace: &Path) -> PathBuf {
    workspace.join(".drover").join("sessions")
}

pub fn locks_dir(workspace: &Path) -> PathBuf {
    workspace.join(".drover").join("locks")
}

/// tmux session name for this workspace's herd.
pub fn session_name(workspace: &Path) -> String {
    let raw = workspace
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "herd".to_string());
    let safe: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    format!("drover-{safe}")
}

#[cfg(test)]
mod lib_tests {
    #[test]
    fn find_workspace_from_walks_up() {
        let root = std::env::temp_dir().join(format!("drover-ws-{}", uuid::Uuid::new_v4()));
        let nested = root.join("a").join("b");
        std::fs::create_dir_all(root.join(".drover")).unwrap();
        std::fs::create_dir_all(&nested).unwrap();
        assert_eq!(super::find_workspace_from(&nested).unwrap(), root);
        let stray = std::env::temp_dir().join(format!("drover-none-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&stray).unwrap();
        assert!(super::find_workspace_from(&stray).is_err());
    }
}
