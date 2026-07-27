use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// A team file is both the roster and the launch config for `drover up`.
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TeamConfig {
    pub name: String,
    #[serde(default)]
    pub runtime: Runtime,
    pub agents: Vec<TeamAgent>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Runtime {
    /// Command used to launch each agent's AI CLI.
    #[serde(default = "default_command")]
    pub command: String,
    #[serde(default = "default_args")]
    pub args: Vec<String>,
}

impl Default for Runtime {
    fn default() -> Self {
        Self {
            command: default_command(),
            args: default_args(),
        }
    }
}

fn default_command() -> String {
    "claude".to_string()
}

fn default_args() -> Vec<String> {
    vec!["--dangerously-skip-permissions".to_string()]
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TeamAgent {
    pub id: String,
    pub role: String,
    /// Per-agent runtime override (e.g. run the reviewer on a different CLI).
    #[serde(default)]
    pub runtime: Option<Runtime>,
}

pub const BUILTIN_TEAMS: &[&str] = &["dev", "duo", "full"];

pub fn default_team(name: &str) -> Option<TeamConfig> {
    let agent = |id: &str, role: &str| TeamAgent {
        id: id.to_string(),
        role: role.to_string(),
        runtime: None,
    };
    match name {
        "dev" => Some(TeamConfig {
            name: "dev".to_string(),
            runtime: Runtime::default(),
            agents: vec![
                agent("orchestrator", "orchestrator"),
                agent("worker-1", "worker"),
                agent("worker-2", "worker"),
                agent("reviewer", "reviewer"),
            ],
        }),
        "duo" => Some(TeamConfig {
            name: "duo".to_string(),
            runtime: Runtime::default(),
            agents: vec![
                agent("orchestrator", "orchestrator"),
                agent("worker-1", "worker"),
            ],
        }),
        "full" => Some(TeamConfig {
            name: "full".to_string(),
            runtime: Runtime::default(),
            agents: vec![
                agent("orchestrator", "orchestrator"),
                agent("worker-1", "worker"),
                agent("worker-2", "worker"),
                agent("reviewer", "reviewer"),
                agent("researcher", "researcher"),
            ],
        }),
        _ => None,
    }
}

/// Team-file extensions, in precedence order. ONE list, read by both
/// [`load_team`] and [`list_teams`], because two lists is exactly how the cliff
/// this const closes was built: `list_teams` advertised `.yml`, `load_team`
/// opened only `.yaml`, and a hand-written `.yml` team was therefore listed by
/// `drover teams` and then refused *by an error that named it in its own
/// `Available:` line*. `.yaml` stays first because that is what [`save_team`]
/// writes, so a workspace holding both still resolves to the roster the dash
/// composed.
const TEAM_EXTS: [&str; 2] = ["yaml", "yml"];

/// Load a named team: a workspace file at `.drover/teams/<name>.{yaml,yml}` if
/// one exists, else the built-in roster from [`default_team`].
///
/// Both extensions are honoured (see [`TEAM_EXTS`]). `.yml` is not an exotic
/// spelling here — every other YAML file drover owns is `.yml` (`drover.yml`,
/// `backlog.yml`, `personas.yml`, `loadouts/*.yml`); the team file is the sole
/// `.yaml`, because that is what [`save_team`] writes. So an operator writing
/// their first team by hand lands on the extension this fn used to refuse, and
/// the refusal listed the team they had just written.
pub fn load_team(workspace: &Path, name: &str) -> Result<TeamConfig> {
    let teams_dir = workspace.join(".drover").join("teams");
    let custom_path = TEAM_EXTS
        .iter()
        .map(|ext| teams_dir.join(format!("{name}.{ext}")))
        .find(|path| path.exists());
    let mut config = if let Some(custom_path) = custom_path {
        let content = std::fs::read_to_string(&custom_path)
            .with_context(|| format!("failed to read team: {}", custom_path.display()))?;
        serde_yaml::from_str(&content)
            .with_context(|| format!("failed to parse team: {}", custom_path.display()))?
    } else {
        default_team(name).with_context(|| {
            format!(
                "unknown team: {name}. Available: {}",
                list_teams(workspace).join(", ")
            )
        })?
    };
    // `load_team`'s contract is "returns canonical roles" regardless of source —
    // both the custom-YAML branch and the built-in default_team() fallback must
    // be normalized so callers (e.g. herd.rs stage-6 brief) can match on canonical names.
    for a in &mut config.agents {
        a.role = crate::roles::canonical_role(&a.role).to_string();
    }
    Ok(config)
}

/// Build a per-pane `Runtime` for a runtime-override command. Only `claude`
/// carries drover's default args (`--dangerously-skip-permissions`); every
/// other CLI gets EMPTY args so a non-claude override never inherits a flag it
/// does not understand.
pub fn runtime_for(command: &str) -> Runtime {
    Runtime {
        command: command.to_string(),
        args: if command == "claude" {
            default_args()
        } else {
            Vec::new()
        },
    }
}

/// Persist a composed roster as a named team file at
/// `.drover/teams/<name>.yaml`. Validates every agent's role by membership in
/// `roles::list_roles(workspace)` (after `canonical_role` normalization) BEFORE
/// writing, so an invalid roster leaves no partial file. Returns the path.
pub fn save_team(workspace: &Path, team: &TeamConfig) -> Result<std::path::PathBuf> {
    // The name becomes a file stem under `.drover/teams/<name>.yaml`, so guard it
    // BEFORE any filesystem work: reject blank/whitespace-only names and anything
    // that could escape the teams dir or create a hidden/empty file — a path
    // separator, "..", or a leading dot. (A blank name also surfaces as a clear
    // DEPLOY error instead of silently writing ".yaml".)
    let name = team.name.trim();
    if name.is_empty() {
        anyhow::bail!("team name must not be empty");
    }
    if name.contains('/') || name.contains('\\') || name.contains("..") || name.starts_with('.') {
        anyhow::bail!(
            "invalid team name {:?}: names cannot contain a path separator, \"..\", or a leading dot",
            team.name
        );
    }
    let known = crate::roles::list_roles(workspace);
    for a in &team.agents {
        let r = crate::roles::canonical_role(&a.role);
        if !known.iter().any(|x| x == r) {
            anyhow::bail!("unknown role: {r}");
        }
    }
    let dir = workspace.join(".drover").join("teams");
    std::fs::create_dir_all(&dir).with_context(|| format!("failed to create {}", dir.display()))?;
    let path = dir.join(format!("{}.yaml", team.name));
    let yaml = serde_yaml::to_string(team)?;
    std::fs::write(&path, yaml)
        .with_context(|| format!("failed to write team: {}", path.display()))?;
    Ok(path)
}

pub fn list_teams(workspace: &Path) -> Vec<String> {
    let mut teams: Vec<String> = BUILTIN_TEAMS.iter().map(|s| s.to_string()).collect();
    let custom_dir = workspace.join(".drover").join("teams");
    if let Ok(entries) = std::fs::read_dir(&custom_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path
                .extension()
                .is_some_and(|e| TEAM_EXTS.iter().any(|ext| e == *ext))
            {
                if let Some(name) = path.file_stem() {
                    let name = name.to_string_lossy().to_string();
                    if !teams.contains(&name) {
                        teams.push(name);
                    }
                }
            }
        }
    }
    teams.sort();
    teams
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_teams_use_new_roles() {
        let dev = default_team("dev").unwrap();
        let roles: Vec<&str> = dev.agents.iter().map(|a| a.role.as_str()).collect();
        assert_eq!(roles, vec!["orchestrator", "worker", "worker", "reviewer"]);
        let full = default_team("full").unwrap();
        assert_eq!(full.agents.len(), 5);
        assert!(full.agents.iter().any(|a| a.role == "researcher"));
        assert!(BUILTIN_TEAMS.contains(&"full"));
    }

    #[test]
    fn full_matches_dev_plus_researcher() {
        // Guard against dev/full silently drifting apart: full must be
        // exactly dev's roster plus a trailing researcher.
        let dev = default_team("dev").unwrap();
        let dev_roles: Vec<&str> = dev.agents.iter().map(|a| a.role.as_str()).collect();
        let full = default_team("full").unwrap();
        let full_roles: Vec<&str> = full.agents.iter().map(|a| a.role.as_str()).collect();
        let mut expected = dev_roles.clone();
        expected.push("researcher");
        assert_eq!(full_roles, expected);
    }

    #[test]
    fn save_team_round_trips_and_sets_runtime_args() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        std::fs::create_dir_all(ws.join(".drover")).unwrap();
        let team = TeamConfig {
            name: "strike".into(),
            runtime: Runtime::default(),
            agents: vec![
                TeamAgent {
                    id: "orchestrator".into(),
                    role: "orchestrator".into(),
                    runtime: None,
                },
                // per-pane non-claude override
                TeamAgent {
                    id: "worker-1".into(),
                    role: "worker".into(),
                    runtime: Some(runtime_for("codex")),
                },
                // per-pane claude override
                TeamAgent {
                    id: "worker-2".into(),
                    role: "worker".into(),
                    runtime: Some(runtime_for("claude")),
                },
            ],
        };
        let path = save_team(ws, &team).unwrap();
        assert!(
            path.ends_with(".drover/teams/strike.yaml"),
            "wrote {}",
            path.display()
        );
        assert!(path.exists());

        // Round-trips through the canonical loader (roles unchanged for builtins).
        let loaded = load_team(ws, "strike").unwrap();
        assert_eq!(loaded.agents.len(), 3);
        assert_eq!(loaded.agents[1].role, "worker");

        // non-claude override must NOT inherit claude's --dangerously-skip-permissions.
        let codex = loaded.agents[1].runtime.as_ref().unwrap();
        assert_eq!(codex.command, "codex");
        assert!(
            codex.args.is_empty(),
            "non-claude args must be empty, got {:?}",
            codex.args
        );
        // claude override DOES carry the default arg.
        let claude = loaded.agents[2].runtime.as_ref().unwrap();
        assert_eq!(
            claude.args,
            vec!["--dangerously-skip-permissions".to_string()]
        );
    }

    #[test]
    fn a_yml_team_loads_like_a_yaml_one() {
        // `list_teams` has always advertised `.yml`, so a hand-written
        // `.drover/teams/<name>.yml` appears in `drover teams` and in the
        // "Available:" list of `load_team`'s own unknown-team error — an error
        // that named the very file it was refusing to read. The repo is public
        // and this is a first-run cliff.
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        std::fs::create_dir_all(ws.join(".drover").join("teams")).unwrap();
        std::fs::write(
            ws.join(".drover/teams/strike.yml"),
            "name: strike\nagents:\n  - id: orchestrator\n    role: orchestrator\n  - id: reviewer\n    role: inspector\n",
        )
        .unwrap();

        assert!(
            list_teams(ws).contains(&"strike".to_string()),
            "a .yml team is advertised: {:?}",
            list_teams(ws)
        );
        let loaded = load_team(ws, "strike").unwrap();
        assert_eq!(loaded.name, "strike");
        assert_eq!(loaded.agents.len(), 2);
        // The `.yml` branch must run the same canonicalization as `.yaml`:
        // "inspector" is a legacy alias (`roles::canonical_role`), and a caller
        // matching on canonical names (herd.rs's stage-6 brief) would silently
        // miss it otherwise.
        assert_eq!(loaded.agents[1].role, "reviewer");
    }

    #[test]
    fn yaml_wins_over_yml_for_the_same_team_name() {
        // CONTROL — passes on master, where `.yml` is not read at all. It is a
        // fence against the fallback being written the other way round: a
        // workspace holding both extensions must keep resolving to the file
        // `save_team` writes, or `drover up` would silently launch a roster the
        // dash never wrote.
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        std::fs::create_dir_all(ws.join(".drover").join("teams")).unwrap();
        std::fs::write(
            ws.join(".drover/teams/strike.yaml"),
            "name: strike\nagents:\n  - id: orchestrator\n    role: orchestrator\n",
        )
        .unwrap();
        std::fs::write(
            ws.join(".drover/teams/strike.yml"),
            "name: strike\nagents:\n  - id: orchestrator\n    role: orchestrator\n  - id: worker-1\n    role: worker\n",
        )
        .unwrap();

        let loaded = load_team(ws, "strike").unwrap();
        assert_eq!(
            loaded.agents.len(),
            1,
            "the .yaml file save_team writes must win"
        );
    }

    #[test]
    fn save_team_rejects_unknown_role_and_writes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        std::fs::create_dir_all(ws.join(".drover")).unwrap();
        let team = TeamConfig {
            name: "bad".into(),
            runtime: Runtime::default(),
            agents: vec![TeamAgent {
                id: "x".into(),
                role: "wizard".into(),
                runtime: None,
            }],
        };
        let err = save_team(ws, &team).unwrap_err();
        assert!(
            err.to_string().contains("unknown role: wizard"),
            "got {err}"
        );
        // validation runs before any write — no partial file.
        assert!(!ws.join(".drover/teams/bad.yaml").exists());
    }

    #[test]
    fn save_team_rejects_unsafe_names_and_writes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        std::fs::create_dir_all(ws.join(".drover")).unwrap();
        let mk = |name: &str| TeamConfig {
            name: name.into(),
            runtime: Runtime::default(),
            agents: vec![TeamAgent {
                id: "orchestrator".into(),
                role: "orchestrator".into(),
                runtime: None,
            }],
        };
        // blank/whitespace-only and traversal/hidden names are all rejected before
        // any filesystem write (guards the DEPLOY write path, DECK-N06/N07).
        for bad in ["", "   ", "../evil", ".hidden", "a/b", "a\\b", "a..b"] {
            let err = save_team(ws, &mk(bad)).unwrap_err();
            assert!(
                err.to_string().to_lowercase().contains("name"),
                "expected a name error for {bad:?}, got: {err}"
            );
        }
        // nothing was written (the teams dir is never even created for a bad name).
        let count = std::fs::read_dir(ws.join(".drover/teams"))
            .map(|d| d.count())
            .unwrap_or(0);
        assert_eq!(
            count, 0,
            "no team file should be written for an invalid name"
        );
    }
}
