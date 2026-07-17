//! `.drover/drover.yml` — the main config. Everything here has a sane
//! default, so the file is optional; `drover init` writes a commented
//! starter copy. Loadouts (per-class gear) live in `.drover/loadouts/`.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const CONFIG_FILE: &str = "drover.yml";

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct MainConfig {
    /// Pane host: "herdr" (the default — drover boots the server if needed)
    /// or "tmux" (legacy escape hatch).
    pub host: String,
    /// Default team for `drover up`.
    pub team: String,
    /// Supervision tuning for the drover.
    pub policy: PolicyConfig,
    /// Git worktree isolation for writing agents.
    #[serde(default)]
    pub git: GitConfig,
}

impl Default for MainConfig {
    fn default() -> Self {
        Self {
            host: "herdr".to_string(),
            team: "dev".to_string(),
            policy: PolicyConfig::default(),
            git: GitConfig::default(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct PolicyConfig {
    /// No heartbeat for this long → agent counts as stale.
    pub stale_after_s: i64,
    /// Minimum gap between nudges to the same agent.
    pub nudge_cooldown_s: i64,
    /// Stale + this many unanswered nudges + dead pane → respawn.
    pub max_nudges_before_restart: i64,
    /// Minimum gap between respawns of the same agent.
    pub restart_cooldown_s: i64,
    /// After this many identical-fingerprint nudges, escalate to the orchestrator instead of nudging forever.
    pub loop_break_after: i64,
    /// Minimum gap between momentum nudges (queue-unclaimed / review-bottleneck) sent to the same role.
    pub momentum_cooldown_s: i64,
}

impl Default for PolicyConfig {
    fn default() -> Self {
        Self {
            stale_after_s: 120,
            nudge_cooldown_s: 90,
            max_nudges_before_restart: 2,
            restart_cooldown_s: 300,
            loop_break_after: 2,
            momentum_cooldown_s: 300,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct GitConfig {
    /// "auto" = isolate writing agents when the workspace is a git repo; "off" = never.
    pub isolation: String,
    /// "rebase" (rebase branch onto main, ff-merge) or "merge" (--no-ff). Doctrine-enforced.
    pub integration: String,
    /// Prune an agent's worktree+branch right after its task passes.
    pub prune_on_pass: bool,
}

impl Default for GitConfig {
    fn default() -> Self {
        Self {
            isolation: "auto".into(),
            integration: "rebase".into(),
            prune_on_pass: false,
        }
    }
}

pub fn config_path(workspace: &Path) -> PathBuf {
    workspace.join(".drover").join(CONFIG_FILE)
}

/// Load the main config; a missing or empty file is the defaults.
pub fn load(workspace: &Path) -> MainConfig {
    let path = config_path(workspace);
    let Ok(content) = std::fs::read_to_string(&path) else {
        return MainConfig::default();
    };
    serde_yaml::from_str(&content).unwrap_or_default()
}

pub fn save(workspace: &Path, config: &MainConfig) -> Result<()> {
    let path = config_path(workspace);
    let yaml = serde_yaml::to_string(config)?;
    std::fs::write(&path, header_comment() + &yaml)
        .with_context(|| format!("failed to write {}", path.display()))?;
    Ok(())
}

/// Write a commented starter config if none exists yet.
pub fn write_default_if_missing(workspace: &Path) -> Result<()> {
    let path = config_path(workspace);
    if path.exists() {
        return Ok(());
    }
    save(workspace, &MainConfig::default())
}

fn header_comment() -> String {
    "\
# drover main config. Every field is optional; delete a line to fall back
# to the default. Per-class loadouts (runtime, model, perks, MCP gear) live
# in .drover/loadouts/<class>.yml — edit them there or in the dash armory
# (press `a` in `drover dash`).
# `git.isolation` (auto|off) gives every worker/coder its own worktree.
# `git.integration` (rebase|merge) picks how a finished branch folds back into main.
"
    .to_string()
}
