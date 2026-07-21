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
    /// OpenTelemetry export to OpenObserve. Disabled by default.
    #[serde(default)]
    pub telemetry: TelemetryConfig,
    /// Backlog steering: how the next queued item reaches the orchestrator.
    /// Skipped on write while it still holds the built-in default, so a
    /// starter config drover wrote itself does not fake a project-tier
    /// declaration that no operator ever made (see `declared_backlog_mode`).
    #[serde(default, skip_serializing_if = "BacklogConfig::is_default")]
    pub backlog: BacklogConfig,
}

impl Default for MainConfig {
    fn default() -> Self {
        Self {
            host: "herdr".to_string(),
            team: "dev".to_string(),
            policy: PolicyConfig::default(),
            git: GitConfig::default(),
            telemetry: TelemetryConfig::default(),
            backlog: BacklogConfig::default(),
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

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct TelemetryConfig {
    /// Master switch. When false, drover emits nothing (v0.2.0 behavior).
    pub enabled: bool,
    /// OpenObserve base URL; the exporter appends `/api/{org}/v1/{logs,metrics}`.
    pub endpoint: String,
    /// OpenObserve organization.
    pub org: String,
    /// Target stream name (also the SQL table in `_search`).
    pub stream: String,
    /// Max event rows per OTLP POST.
    pub batch_size: i64,
}

impl Default for TelemetryConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            endpoint: "http://localhost:5080".into(),
            org: "default".into(),
            stream: "drover".into(),
            batch_size: 500,
        }
    }
}

/// Steering for the persistent backlog at `.drover/backlog.yml`. This is the
/// PROJECT tier of the mode resolution — a running herd overrides it with
/// `drover backlog mode` (meta), and an absent stanza falls through to "auto".
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(default)]
pub struct BacklogConfig {
    /// "auto" — the next pending item is briefed as soon as the herd settles
    /// the active one; "manual" — advance only on `drover backlog next`.
    pub mode: String,
}

impl Default for BacklogConfig {
    fn default() -> Self {
        Self {
            mode: "auto".into(),
        }
    }
}

impl BacklogConfig {
    /// Is this still exactly the built-in default? `MainConfig` uses it to
    /// leave the stanza OUT of a written config, which is what keeps
    /// [`declared_backlog_mode`] honest: `drover init` calls
    /// `write_default_if_missing`, so if the default stanza were serialized
    /// every initialised workspace would claim the project tier spoke.
    fn is_default(&self) -> bool {
        self == &Self::default()
    }
}

/// Basic-auth credentials for OpenObserve, read ONLY from the environment.
/// Never stored in `drover.yml`. Prefers DROVER_* then ZO_ROOT_USER_*.
pub fn telemetry_auth_from_env() -> Option<(String, String)> {
    let user = std::env::var("DROVER_OTLP_USER")
        .or_else(|_| std::env::var("ZO_ROOT_USER_EMAIL"))
        .ok()?;
    let pass = std::env::var("DROVER_OTLP_PASSWORD")
        .or_else(|_| std::env::var("ZO_ROOT_USER_PASSWORD"))
        .ok()?;
    Some((user, pass))
}

pub fn config_path(workspace: &Path) -> PathBuf {
    workspace.join(".drover").join(CONFIG_FILE)
}

/// The steering modes drover ships. P4b's `gated` arm extends this list and
/// `herd::resolve_mode`, and nothing else.
pub const BACKLOG_MODES: [&str; 2] = ["auto", "manual"];

/// Did `.drover/drover.yml` actually DECLARE a usable backlog mode? `load` is
/// infallible and fills in defaults, so the returned struct alone cannot tell
/// "the file says auto" from "nobody said anything" — and `backlog status`
/// (BACK-F07) has to name the tier it resolved from.
///
/// A declared-but-unshipped value (`mode: gated`) returns `None`, so this
/// reader and `herd::resolve_mode` can never disagree about whether the
/// project tier spoke (BACK-N07: one answer, one place).
pub fn declared_backlog_mode(workspace: &Path) -> Option<String> {
    #[derive(Deserialize)]
    struct ModeProbe {
        mode: Option<String>,
    }
    #[derive(Deserialize)]
    struct ConfigProbe {
        backlog: Option<ModeProbe>,
    }
    let content = std::fs::read_to_string(config_path(workspace)).ok()?;
    let probe: ConfigProbe = serde_yaml::from_str(&content).ok()?;
    let mode = probe.backlog?.mode?;
    BACKLOG_MODES.contains(&mode.as_str()).then_some(mode)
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
# `backlog.mode` (auto|manual) picks whether the next `.drover/backlog.yml`
# item is briefed automatically when the herd settles the active one, or waits
# for `drover backlog next`. Override for one run with `drover backlog mode`.
"
    .to_string()
}

#[cfg(test)]
mod telemetry_config_tests {
    use super::*;

    #[test]
    fn telemetry_defaults_disabled_and_localhost() {
        let c = TelemetryConfig::default();
        assert!(!c.enabled);
        assert_eq!(c.endpoint, "http://localhost:5080");
        assert_eq!(c.org, "default");
        assert_eq!(c.stream, "drover");
        assert_eq!(c.batch_size, 500);
    }

    #[test]
    fn missing_telemetry_block_yields_defaults() {
        let c: MainConfig = serde_yaml::from_str("host: herdr\nteam: dev\n").unwrap();
        assert!(!c.telemetry.enabled);
    }

    #[test]
    fn serialized_config_has_no_auth_keys() {
        let yaml = serde_yaml::to_string(&MainConfig::default()).unwrap();
        assert!(
            !yaml.contains("user"),
            "auth must never serialize into config"
        );
        assert!(!yaml.contains("password"));
    }
}

#[cfg(test)]
mod backlog_config_tests {
    use super::*;

    #[test]
    fn backlog_mode_defaults_to_auto() {
        assert_eq!(BacklogConfig::default().mode, "auto");
        assert_eq!(MainConfig::default().backlog.mode, "auto");
    }

    #[test]
    fn missing_backlog_block_yields_auto() {
        let c: MainConfig = serde_yaml::from_str("host: herdr\nteam: dev\n").unwrap();
        assert_eq!(c.backlog.mode, "auto");
    }

    #[test]
    fn explicit_backlog_mode_round_trips() {
        let c: MainConfig = serde_yaml::from_str("backlog:\n  mode: manual\n").unwrap();
        assert_eq!(c.backlog.mode, "manual");
        let yaml = serde_yaml::to_string(&c).unwrap();
        assert!(yaml.contains("backlog:"), "{yaml}");
        assert!(yaml.contains("mode: manual"), "{yaml}");
    }

    #[test]
    fn declared_backlog_mode_reports_only_what_the_file_actually_says() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".drover")).unwrap();

        // No file at all — nobody declared anything.
        assert_eq!(declared_backlog_mode(dir.path()), None);

        // A file with no backlog stanza — still nobody declared anything.
        std::fs::write(config_path(dir.path()), "host: herdr\nteam: dev\n").unwrap();
        assert_eq!(declared_backlog_mode(dir.path()), None);

        // A declared value.
        std::fs::write(config_path(dir.path()), "backlog:\n  mode: manual\n").unwrap();
        assert_eq!(declared_backlog_mode(dir.path()).as_deref(), Some("manual"));

        // A declared value drover does not ship is NOT a tier: it must fall
        // through exactly as herd::resolve_mode does, so the "which tier
        // spoke" answer and the "what mode is it" answer can never disagree.
        std::fs::write(config_path(dir.path()), "backlog:\n  mode: gated\n").unwrap();
        assert_eq!(declared_backlog_mode(dir.path()), None);

        // A malformed stanza is not a tier either.
        std::fs::write(config_path(dir.path()), "backlog: manual\n").unwrap();
        assert_eq!(declared_backlog_mode(dir.path()), None);
    }

    #[test]
    fn starter_config_does_not_declare_a_backlog_mode() {
        // `drover init` → `write_default_if_missing` → `save(MainConfig::default())`.
        // If that wrote a `backlog:\n  mode: auto` stanza, every initialised
        // workspace would report the project-config tier for a line nobody
        // authored, and `ModeSource::Default` would be unreachable.
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
        write_default_if_missing(dir.path()).unwrap();

        let written = std::fs::read_to_string(config_path(dir.path())).unwrap();
        assert!(
            !written.contains("backlog:"),
            "starter config must not declare a backlog stanza: {written}"
        );
        assert_eq!(declared_backlog_mode(dir.path()), None);
        // …and the stanza is still understood when read back.
        assert_eq!(load(dir.path()).backlog.mode, "auto");
    }

    #[test]
    fn starter_config_documents_the_backlog_stanza() {
        let header = header_comment();
        assert!(header.contains("backlog.mode"), "{header}");
        assert!(header.contains("auto|manual"), "{header}");
    }
}
