//! Loadouts: per-class gear for agents. Every role ("class") can carry its
//! own runtime (which AI CLI), model, doctrine (role prompt), perks (standing
//! directives delivered on join), and MCP gear (servers wired into the CLI at
//! spawn). Stored one file per class in `.drover/loadouts/<class>.yml`;
//! edited from the CLI (`drover loadout ...`) or the dash armory (`a`).

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::store::validate_name;
use crate::teams::Runtime;

pub const BUILTIN_CLASSES: &[&str] = &["manager", "worker", "inspector", "researcher"];

/// Model presets the armory cycles through. `None` = inherit CLI default.
pub const MODEL_PRESETS: &[&str] = &["opus", "sonnet", "haiku"];

/// AI CLIs drover knows how to launch (same set `drover setup` targets).
pub const KNOWN_RUNTIMES: &[&str] = &["claude", "gemini", "codex", "opencode"];

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Loadout {
    /// The class this loadout equips (== role name).
    pub class: String,
    /// One glyph shown next to the class everywhere.
    #[serde(default)]
    pub emblem: String,
    /// Which AI CLI this class runs on. None = team runtime.
    #[serde(default)]
    pub runtime: Option<Runtime>,
    /// Model override, passed to the CLI (`--model`). None = CLI default.
    #[serde(default)]
    pub model: Option<String>,
    /// Role prompt to brief on join. None = the class's own role file.
    #[serde(default)]
    pub doctrine: Option<String>,
    /// Standing directives, delivered verbatim in the join briefing.
    #[serde(default)]
    pub perks: Vec<String>,
    /// MCP server names (from ~/.claude.json) wired in at spawn.
    #[serde(default)]
    pub gear: Vec<String>,
}

impl Loadout {
    pub fn new(class: &str) -> Self {
        Self {
            class: class.to_string(),
            emblem: default_emblem(class).to_string(),
            runtime: None,
            model: None,
            doctrine: None,
            perks: Vec::new(),
            gear: Vec::new(),
        }
    }

    pub fn emblem(&self) -> &str {
        if self.emblem.is_empty() {
            default_emblem(&self.class)
        } else {
            &self.emblem
        }
    }

    /// Decorate a base runtime with this loadout's model and MCP gear flags.
    /// The base is chosen by the caller (team-agent override → loadout
    /// runtime → team runtime). `mcp_dir` is where a generated MCP config may
    /// be written (only when gear is equipped and the CLI supports it); pass
    /// the workspace `.drover/mcp` dir.
    pub fn arm(&self, base: &Runtime, mcp_dir: &Path) -> (Runtime, Vec<String>) {
        let mut runtime = base.clone();
        let mut warnings = Vec::new();
        let cli = cli_family(&runtime.command);

        if let Some(model) = &self.model {
            if !runtime.args.iter().any(|a| a == "--model" || a == "-m") {
                let flag = if cli == "gemini" { "-m" } else { "--model" };
                runtime.args.push(flag.to_string());
                runtime.args.push(model.clone());
            }
        }

        if !self.gear.is_empty() {
            if cli == "claude" {
                match write_mcp_config(&self.class, &self.gear, mcp_dir) {
                    Ok(Some(path)) => {
                        runtime.args.push("--mcp-config".to_string());
                        runtime.args.push(path.to_string_lossy().into_owned());
                    }
                    Ok(None) => warnings.push(format!(
                        "{}: none of the equipped MCP gear ({}) is defined in ~/.claude.json — skipped",
                        self.class,
                        self.gear.join(", ")
                    )),
                    Err(e) => warnings.push(format!("{}: MCP gear skipped: {e}", self.class)),
                }
            } else {
                warnings.push(format!(
                    "{}: MCP gear is only auto-wired for the claude CLI (runtime is {})",
                    self.class, runtime.command
                ));
            }
        }
        (runtime, warnings)
    }

    /// The briefing block appended to role instructions on join. Empty
    /// loadouts brief nothing.
    pub fn briefing(&self) -> Option<String> {
        if self.perks.is_empty() && self.gear.is_empty() {
            return None;
        }
        let mut out = String::from("=== Loadout ===\n");
        if !self.perks.is_empty() {
            out.push_str("Perks — standing directives, follow them on every task:\n");
            for perk in &self.perks {
                out.push_str(&format!("  • {perk}\n"));
            }
        }
        if !self.gear.is_empty() {
            out.push_str(&format!(
                "Gear — MCP servers wired into your CLI: {}\n",
                self.gear.join(", ")
            ));
        }
        Some(out.trim_end().to_string())
    }
}

pub fn default_emblem(class: &str) -> &'static str {
    match class {
        "manager" => "♛",
        "worker" => "⚔",
        "inspector" => "◉",
        "researcher" => "✦",
        "drover" => "⚡",
        _ => "◆",
    }
}

fn cli_family(command: &str) -> &str {
    let base = command.rsplit('/').next().unwrap_or(command);
    match base {
        "claude" | "gemini" | "codex" | "opencode" => match base {
            "claude" => "claude",
            "gemini" => "gemini",
            "codex" => "codex",
            _ => "opencode",
        },
        _ => "other",
    }
}

pub fn loadouts_dir(workspace: &Path) -> PathBuf {
    workspace.join(".drover").join("loadouts")
}

pub fn mcp_dir(workspace: &Path) -> PathBuf {
    workspace.join(".drover").join("mcp")
}

fn loadout_path(workspace: &Path, class: &str) -> Result<PathBuf> {
    validate_name("class", class)?;
    Ok(loadouts_dir(workspace).join(format!("{class}.yml")))
}

/// Load a class loadout; a missing file is a bare default (class name +
/// emblem, everything inherited).
pub fn load(workspace: &Path, class: &str) -> Result<Loadout> {
    let class = crate::roles::canonical_role(class);
    let path = loadout_path(workspace, class)?;
    if !path.exists() {
        return Ok(Loadout::new(class));
    }
    let content = std::fs::read_to_string(&path)
        .with_context(|| format!("failed to read {}", path.display()))?;
    let mut loadout: Loadout = serde_yaml::from_str(&content)
        .with_context(|| format!("failed to parse {}", path.display()))?;
    // The filename is the identity; the field just mirrors it.
    loadout.class = class.to_string();
    Ok(loadout)
}

pub fn save(workspace: &Path, loadout: &Loadout) -> Result<()> {
    let path = loadout_path(workspace, &loadout.class)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let yaml = serde_yaml::to_string(loadout)?;
    std::fs::write(&path, yaml).with_context(|| format!("failed to write {}", path.display()))?;
    Ok(())
}

/// All known classes: builtin + any .yml in the loadouts dir, sorted.
pub fn list_classes(workspace: &Path) -> Vec<String> {
    let mut classes: Vec<String> = BUILTIN_CLASSES.iter().map(|s| s.to_string()).collect();
    if let Ok(entries) = std::fs::read_dir(loadouts_dir(workspace)) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "yml" || e == "yaml") {
                if let Some(stem) = path.file_stem() {
                    let name = stem.to_string_lossy().to_string();
                    if validate_name("class", &name).is_ok() && !classes.contains(&name) {
                        classes.push(name);
                    }
                }
            }
        }
    }
    classes.sort();
    classes
}

/// Seed builtin class loadout files (non-destructive).
pub fn init_defaults(workspace: &Path) -> Result<()> {
    std::fs::create_dir_all(loadouts_dir(workspace))?;
    for class in BUILTIN_CLASSES {
        let path = loadout_path(workspace, class)?;
        if !path.exists() {
            save(workspace, &Loadout::new(class))?;
        }
    }
    Ok(())
}

/// AI CLIs actually present on this machine (for the armory runtime cycle).
pub fn installed_runtimes() -> Vec<String> {
    KNOWN_RUNTIMES
        .iter()
        .filter(|bin| crate::setup::is_installed(bin))
        .map(|s| s.to_string())
        .collect()
}

/// MCP server names defined in the user's ~/.claude.json (best effort).
pub fn available_mcp_servers() -> Vec<String> {
    let Some(home) = std::env::var_os("HOME") else {
        return Vec::new();
    };
    let path = PathBuf::from(home).join(".claude.json");
    let Ok(content) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&content) else {
        return Vec::new();
    };
    let mut names: Vec<String> = value
        .get("mcpServers")
        .and_then(|v| v.as_object())
        .map(|map| map.keys().cloned().collect())
        .unwrap_or_default();
    names.sort();
    names
}

/// Extract the selected servers' definitions from ~/.claude.json into a
/// per-class MCP config file. Returns None when no selected server exists.
fn write_mcp_config(class: &str, gear: &[String], mcp_dir: &Path) -> Result<Option<PathBuf>> {
    let Some(home) = std::env::var_os("HOME") else {
        bail!("HOME not set");
    };
    let source = PathBuf::from(home).join(".claude.json");
    let content = std::fs::read_to_string(&source)
        .with_context(|| format!("failed to read {}", source.display()))?;
    let value: serde_json::Value = serde_json::from_str(&content)
        .with_context(|| format!("failed to parse {}", source.display()))?;
    let Some(all) = value.get("mcpServers").and_then(|v| v.as_object()) else {
        return Ok(None);
    };
    let mut selected = serde_json::Map::new();
    for name in gear {
        if let Some(def) = all.get(name) {
            selected.insert(name.clone(), def.clone());
        }
    }
    if selected.is_empty() {
        return Ok(None);
    }
    std::fs::create_dir_all(mcp_dir)?;
    validate_name("class", class)?;
    let path = mcp_dir.join(format!("{class}.json"));
    let config = serde_json::json!({ "mcpServers": selected });
    std::fs::write(&path, serde_json::to_string_pretty(&config)?)?;
    Ok(Some(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arm_adds_model_flag() {
        let mut loadout = Loadout::new("worker");
        loadout.model = Some("sonnet".to_string());
        let base = Runtime {
            command: "claude".to_string(),
            args: vec!["--dangerously-skip-permissions".to_string()],
        };
        let (armed, warnings) = loadout.arm(&base, Path::new("/tmp/unused"));
        assert!(warnings.is_empty());
        assert_eq!(
            armed.args,
            vec!["--dangerously-skip-permissions", "--model", "sonnet"]
        );
    }

    #[test]
    fn arm_respects_existing_model_flag() {
        let mut loadout = Loadout::new("worker");
        loadout.model = Some("sonnet".to_string());
        let base = Runtime {
            command: "claude".to_string(),
            args: vec!["--model".to_string(), "opus".to_string()],
        };
        let (armed, _) = loadout.arm(&base, Path::new("/tmp/unused"));
        assert_eq!(armed.args, vec!["--model", "opus"]);
    }

    #[test]
    fn arm_gemini_uses_short_model_flag() {
        let mut loadout = Loadout::new("worker");
        loadout.model = Some("gemini-2.5-pro".to_string());
        let base = Runtime {
            command: "gemini".to_string(),
            args: vec![],
        };
        let (armed, _) = loadout.arm(&base, Path::new("/tmp/unused"));
        assert_eq!(armed.args, vec!["-m", "gemini-2.5-pro"]);
    }

    #[test]
    fn briefing_only_when_equipped() {
        let mut loadout = Loadout::new("worker");
        assert!(loadout.briefing().is_none());
        loadout.perks.push("Write tests first".to_string());
        let brief = loadout.briefing().unwrap();
        assert!(brief.contains("Write tests first"));
    }

    #[test]
    fn class_names_are_validated() {
        assert!(load(Path::new("/tmp"), "../../evil").is_err());
        assert!(load(Path::new("/tmp"), "worker").is_ok());
    }
}
