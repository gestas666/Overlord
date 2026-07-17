use anyhow::{Context, Result};
use std::path::Path;

use crate::roles;
use crate::teams;

pub fn init_workspace(workspace: &Path, refresh_roles: bool) -> Result<()> {
    let drover_dir = workspace.join(".drover");
    let roles_dir = drover_dir.join("roles");
    let teams_dir = drover_dir.join("teams");
    let sessions_dir = drover_dir.join("sessions");
    let locks_dir = drover_dir.join("locks");

    for dir in [&roles_dir, &teams_dir, &sessions_dir, &locks_dir] {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("failed to create {}", dir.display()))?;
    }

    // Main config + per-class loadouts (both non-destructive).
    crate::config::write_default_if_missing(workspace)?;
    crate::loadout::init_defaults(workspace)?;

    // Builtin role templates: plain init is non-destructive; --refresh-roles rewrites builtins.
    for role in roles::BUILTIN_ROLES {
        let path = roles_dir.join(format!("{role}.md"));
        if !path.exists() || refresh_roles {
            if let Some(content) = roles::default_role_prompt(role) {
                std::fs::write(&path, content)
                    .with_context(|| format!("failed to write {}", path.display()))?;
            }
        }
    }

    // Personas manifest: display identities per role; non-destructive.
    let personas_path = drover_dir.join("personas.yml");
    if !personas_path.exists() {
        let content = serde_yaml::to_string(&crate::personas::defaults())
            .context("failed to serialize personas manifest")?;
        std::fs::write(&personas_path, content)
            .with_context(|| format!("failed to write {}", personas_path.display()))?;
    }

    for team_name in teams::BUILTIN_TEAMS {
        let path = teams_dir.join(format!("{team_name}.yaml"));
        if !path.exists() {
            if let Some(team) = teams::default_team(team_name) {
                let content = serde_yaml::to_string(&team)
                    .with_context(|| format!("failed to serialize team: {team_name}"))?;
                std::fs::write(&path, content)
                    .with_context(|| format!("failed to write {}", path.display()))?;
            }
        }
    }

    append_if_missing(workspace, ".gitignore", ".drover/")?;

    let marker = "## Drover Collaboration";
    for filename in &["CLAUDE.md", "AGENTS.md", "GEMINI.md"] {
        append_section_if_missing(workspace, filename, marker, DROVER_AGENT_INSTRUCTIONS)?;
    }

    Ok(())
}

const DROVER_AGENT_INSTRUCTIONS: &str = "\
## Drover Collaboration

This project uses drover for multi-agent collaboration. Run `drover help` for all commands.
Agents coordinate via `drover send`/`drover receive` and the `drover task` lifecycle
(create → claim → done → pass/fail). A supervisor (the drover) watches heartbeats and
nudges stalled agents.\n";

fn append_if_missing(workspace: &Path, filename: &str, entry: &str) -> Result<()> {
    let path = workspace.join(filename);
    let needs_add = if path.exists() {
        let content = std::fs::read_to_string(&path)?;
        !content.lines().any(|line| line.trim() == entry)
    } else {
        true
    };
    if needs_add {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;
        writeln!(file, "{entry}")?;
    }
    Ok(())
}

fn append_section_if_missing(
    workspace: &Path,
    filename: &str,
    marker: &str,
    content: &str,
) -> Result<()> {
    let path = workspace.join(filename);
    if path.exists() {
        let existing = std::fs::read_to_string(&path)?;
        if existing.contains(marker) {
            return Ok(());
        }
    } else {
        // Only append to agent config files that already exist, except CLAUDE.md
        // which we create so at least one agent brief is guaranteed.
        if filename != "CLAUDE.md" {
            return Ok(());
        }
    }
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)?;
    writeln!(file, "\n{content}")?;
    Ok(())
}
