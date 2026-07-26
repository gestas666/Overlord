use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

pub struct Platform {
    pub name: &'static str,
    pub binary: &'static str,
    pub command_path: &'static str, // relative to home dir
    pub content: &'static str,
}

pub const PLATFORMS: &[Platform] = &[
    Platform {
        name: "claude",
        binary: "claude",
        command_path: ".claude/commands/drover.md",
        content: DROVER_MD_CONTENT,
    },
    Platform {
        name: "gemini",
        binary: "gemini",
        command_path: ".gemini/commands/drover.toml",
        content: DROVER_TOML_CONTENT,
    },
    Platform {
        name: "codex",
        binary: "codex",
        command_path: ".codex/skills/drover/SKILL.md",
        content: DROVER_CODEX_CONTENT,
    },
    Platform {
        name: "opencode",
        binary: "opencode",
        command_path: ".config/opencode/commands/drover.md",
        content: DROVER_MD_CONTENT,
    },
];

pub const JOIN_BODY: &str = r#"You are joining a drover multi-agent herd.

Your join arguments: __DROVER_ARGS__

**IMPORTANT:** Do NOT run `drover __DROVER_ARGS__` as a CLI subcommand. Follow the steps below.

## Phase 1: Setup (once)

1. Run `drover init` (safe — never overwrites existing state).

2. Parse your join arguments above.
   - **Empty/missing:** run `drover roles`, ask the user which role to join as, and wait.
   - **Role name** (1-2 words, e.g. "worker", "worker worker-2"): first word is your
     role (ANY string works — "cto", "reviewer", ...), optional second word is a custom
     agent ID (defaults to the role name).
   - **Natural language:** extract a short English role name from the text and use it
     as role and ID; ask if genuinely unclear.

3. Run `drover join <id> --role <role> --client __DROVER_CLIENT__`.
   - The output line "Joined as ..." confirms your ACTUAL agent ID (it may be suffixed,
     e.g. worker-2, if the requested ID was taken). Use that ID in every command.
   - Follow the printed role instructions (=== Role Instructions ===). If none exist,
     interpret the role yourself.

4. Run `drover agents` to see the team. Run `drover goal` to see the mission.

5. If any drover command says "Session replaced": another terminal took your ID —
   re-join with a suffixed ID (e.g. `drover join <id>-2 --role <role>`).

## Phase 2: Receive mode (MANDATORY — enter it immediately)

Run `drover receive <your-id> --wait` NOW. Do not wait to be told.

After each batch of messages:
1. Act on them per your role (claim tasks, do work, review, reply).
2. Report via `drover task ...` / `drover send ...`.
3. Run `drover receive <your-id> --wait` again. On timeout, re-run immediately.

The drover (supervisor) watches heartbeats. If you stall, it will nudge you with a
reminder — when that happens, just run `drover receive <your-id>` and continue.

Command reference:
- `drover send <you> <to> "<msg>"` — message an agent (@all broadcasts)
- `drover task claim <you> <task-id>` — claim an assigned task
- `drover task done <you> <task-id> --summary "<what+how verified>"` — submit for review
- `drover task pass <you> <task-id> --note "<what you verified>"` — reviewer PASS
- `drover task fail <you> <task-id> --reason "<numbered issues>"` — reviewer FAIL
- `drover task list` / `drover task show <id>` — task state
- `drover agents` / `drover goal` / `drover pending` / `drover history`
"#;

/// Markdown format for Claude Code, OpenCode ($ARGUMENTS)
pub const DROVER_MD_CONTENT: &str = r#"---
description: Join the drover multi-agent herd. Usage: /drover <role> [custom-id]
---

__DROVER_BODY__
"#;

/// Codex Skills format
pub const DROVER_CODEX_CONTENT: &str = r#"---
name: drover
description: "Join the drover multi-agent herd. Usage: $drover <role> [custom-id]"
---

__DROVER_BODY__
"#;

/// TOML format for Gemini CLI ({{args}})
pub const DROVER_TOML_CONTENT: &str = r#"description = "Join the drover multi-agent herd. Usage: /drover <role> [custom-id]"

prompt = """
__DROVER_BODY__
"""
"#;

const VERSION_MARKER: &str = "drover-version:";

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn extract_version(content: &str) -> Option<&str> {
    for line in content.lines() {
        let trimmed = line.trim().trim_start_matches('#').trim();
        if let Some(rest) = trimmed.strip_prefix(VERSION_MARKER) {
            return Some(rest.trim());
        }
    }
    None
}

pub fn diagnose_templates_for_platforms(
    platforms: &[&Platform],
    home: &Path,
) -> Result<Vec<String>> {
    if platforms.is_empty() {
        return Ok(vec!["OK: no installed slash templates detected".to_string()]);
    }
    let version = current_version();
    let mut warnings: Vec<(String, String)> = Vec::new();
    for platform in platforms {
        let path = home.join(platform.command_path);
        if !path.exists() {
            warnings.push((
                platform.name.to_string(),
                format!(
                    "WARN: slash template {} is missing; run drover setup",
                    platform.name
                ),
            ));
            continue;
        }
        let content = std::fs::read_to_string(&path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        match extract_version(&content) {
            None => warnings.push((
                platform.name.to_string(),
                format!(
                    "WARN: slash template {} has no drover-version marker; run drover setup",
                    platform.name
                ),
            )),
            Some(v) if v != version => warnings.push((
                platform.name.to_string(),
                format!(
                    "WARN: slash template {} is outdated (installed={}, current={}); run drover setup",
                    platform.name, v, version
                ),
            )),
            Some(_) => {}
        }
    }
    if warnings.is_empty() {
        Ok(vec!["OK: slash templates are current".to_string()])
    } else {
        warnings.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(warnings.into_iter().map(|(_, msg)| msg).collect())
    }
}

/// Update outdated/missing slash commands for detected platforms.
pub fn check_and_update_commands() -> Vec<(String, PathBuf)> {
    let version = current_version();
    let mut updated = Vec::new();
    for platform in PLATFORMS {
        if !is_installed(platform.binary) {
            continue;
        }
        let Ok(path) = command_path(platform) else {
            continue;
        };
        let needs_update = if path.exists() {
            let current = std::fs::read_to_string(&path).unwrap_or_default();
            extract_version(&current) != Some(version)
        } else {
            true
        };
        if needs_update {
            let content = versioned_content(&command_content(platform), version);
            if install_command(&path, &content).is_ok() {
                updated.push((platform.name.to_string(), path));
            }
        }
    }
    updated
}

pub fn cleanup_commands() -> Vec<(String, PathBuf)> {
    let mut removed = Vec::new();
    for platform in PLATFORMS {
        let Ok(path) = command_path(platform) else {
            continue;
        };
        if path.exists() && std::fs::remove_file(&path).is_ok() {
            removed.push((platform.name.to_string(), path));
        }
    }
    removed
}

fn versioned_content(content: &str, version: &str) -> String {
    if let Some(rest) = content.strip_prefix("---") {
        if let Some(end) = rest.find("---") {
            return format!(
                "---{}drover-version: {}\n{}",
                &rest[..end],
                version,
                &rest[end..]
            );
        }
    }
    format!("# drover-version: {}\n{}", version, content)
}

pub fn command_content(platform: &Platform) -> String {
    let args_placeholder = match platform.name {
        "gemini" => "{{args}}",
        _ => "$ARGUMENTS",
    };
    platform
        .content
        .replace("__DROVER_BODY__", JOIN_BODY.trim_end())
        .replace("__DROVER_ARGS__", args_placeholder)
        .replace("__DROVER_CLIENT__", platform.name)
}

pub fn is_installed(binary: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    for dir in std::env::split_paths(&path) {
        if is_command_file(&dir.join(binary)) {
            return true;
        }
    }
    false
}

fn is_command_file(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    is_executable(path)
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .map(|metadata| metadata.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

pub fn detect_platforms() -> Vec<&'static Platform> {
    PLATFORMS
        .iter()
        .filter(|p| is_installed(p.binary))
        .collect()
}

pub fn command_path(platform: &Platform) -> Result<PathBuf> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .context("HOME or USERPROFILE not set")?;
    Ok(PathBuf::from(home).join(platform.command_path))
}

pub fn install_command(path: &Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    std::fs::write(path, content).with_context(|| format!("failed to write {}", path.display()))?;
    Ok(())
}

pub fn install_for_platform(platform: &Platform) -> Result<PathBuf> {
    let path = command_path(platform)?;
    let content = versioned_content(&command_content(platform), current_version());
    install_command(&path, &content)?;
    Ok(path)
}

pub fn run_setup() -> Vec<(String, PathBuf, Result<()>)> {
    let mut results = Vec::new();
    for platform in PLATFORMS {
        if !is_installed(platform.binary) {
            continue;
        }
        match install_for_platform(platform) {
            Ok(path) => results.push((platform.name.to_string(), path, Ok(()))),
            Err(e) => results.push((platform.name.to_string(), PathBuf::new(), Err(e))),
        }
    }
    results
}
