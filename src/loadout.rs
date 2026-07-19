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

pub const BUILTIN_CLASSES: &[&str] = &["orchestrator", "worker", "coder", "reviewer", "researcher"];

/// Model presets the armory cycles through. `None` = inherit CLI default.
pub const MODEL_PRESETS: &[&str] = &["opus", "sonnet", "haiku"];

/// AI CLIs drover knows how to launch (same set `drover setup` targets).
pub const KNOWN_RUNTIMES: &[&str] = &[
    "claude", "codex", "gemini", "opencode", "grok", "agy", "droid", "pi", "omp", "devin",
];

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
    /// Claude Code subagent names (from the merged library) wired in at spawn
    /// via `claude --agents`. Empty = none.
    #[serde(default)]
    pub subagents: Vec<String>,
}

/// Pure-data projection of a class loadout for the GUI (spec GUI-F04). Reads
/// the real `Loadout` and layers the honest gamification (level/xp/tier)
/// computed by the snapshot helpers — invents no field the model lacks.
#[derive(Debug, Clone, serde::Serialize)]
pub struct LoadoutDto {
    pub class: String,
    pub emblem: String,
    pub runtime: Option<String>,
    pub model: Option<String>,
    pub model_tier: String,
    pub tier_pips: u8,
    pub tier_sub: String,
    pub doctrine: Option<String>,
    pub perks: Vec<String>,
    pub gear: Vec<String>,
    pub subagents: Vec<String>,
    pub missions: i64,
    pub level: i64,
    pub xp_pct: i64,
}

impl LoadoutDto {
    pub fn from(lo: &Loadout, missions: i64) -> Self {
        let (tier, pips, sub) = crate::snapshot::model_tier(lo.model.as_deref());
        Self {
            class: lo.class.clone(),
            emblem: lo.emblem().to_string(),
            runtime: lo.runtime.as_ref().map(|r| r.command.clone()),
            model: lo.model.clone(),
            model_tier: tier.to_string(),
            tier_pips: pips,
            tier_sub: sub.to_string(),
            doctrine: lo.doctrine.clone(),
            perks: lo.perks.clone(),
            gear: lo.gear.clone(),
            subagents: lo.subagents.clone(),
            missions,
            level: crate::snapshot::level_of(missions),
            xp_pct: crate::snapshot::xp_pct(missions),
        }
    }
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
            subagents: default_subagents(class),
        }
    }

    pub fn emblem(&self) -> &str {
        if self.emblem.is_empty() {
            default_emblem(&self.class)
        } else {
            &self.emblem
        }
    }

    /// Decorate a base runtime with this loadout's model, MCP gear, and
    /// subagent flags. The base is chosen by the caller (team-agent
    /// override → loadout runtime → team runtime). `workspace` is the
    /// project root; the MCP config dir and subagent search dirs are both
    /// derived from it.
    pub fn arm(&self, base: &Runtime, workspace: &Path) -> (Runtime, Vec<String>) {
        let mut runtime = base.clone();
        let mut warnings = Vec::new();
        let caps = cli_caps(&runtime.command);
        let mcp_dir = mcp_dir(workspace);

        if let (Some(model), Some(flag)) = (&self.model, caps.model_flag) {
            if !runtime.args.iter().any(|a| a == "--model" || a == "-m") {
                runtime.args.push(flag.to_string());
                runtime.args.push(model.clone());
            }
        }

        if !self.gear.is_empty() {
            if caps.mcp {
                match write_mcp_config(&self.class, &self.gear, &mcp_dir) {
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
                    self.class, caps.family
                ));
            }
        }

        if !self.subagents.is_empty() {
            if caps.subagents {
                let mut defs = Vec::new();
                for name in &self.subagents {
                    match resolve_subagent(workspace, name) {
                        Some(def) => defs.push(def),
                        None => warnings.push(format!(
                            "{}: subagent '{name}' not found in .claude/agents or the bundled set — skipped",
                            self.class
                        )),
                    }
                }
                if !defs.is_empty() {
                    runtime.args.push("--agents".to_string());
                    runtime.args.push(agents_json(&defs).to_string());
                }
            } else {
                warnings.push(format!(
                    "{}: subagents are only wired for the claude CLI (runtime is {})",
                    self.class, caps.family
                ));
            }
        }
        (runtime, warnings)
    }

    /// The briefing block appended to role instructions on join. Empty
    /// loadouts brief nothing.
    pub fn briefing(&self) -> Option<String> {
        if self.perks.is_empty() && self.gear.is_empty() && self.subagents.is_empty() {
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
        if !self.subagents.is_empty() {
            out.push_str(&format!(
                "Subagents — specialists you can dispatch for sub-tasks: {}\n",
                self.subagents.join(", ")
            ));
        }
        Some(out.trim_end().to_string())
    }
}

pub fn default_emblem(class: &str) -> &'static str {
    match class {
        "orchestrator" => "♛",
        "worker" => "⚔",
        "coder" => "λ",
        "reviewer" => "◉",
        "researcher" => "✦",
        "drover" => "⚡",
        _ => "◆",
    }
}

/// Role-respecting default subagents for a class. Worker/coder/reviewer stay
/// empty on purpose — their job IS the herd role, so defaulting them to a
/// code-reviewer/test-runner would duplicate the dedicated reviewer agent.
pub fn default_subagents(class: &str) -> Vec<String> {
    match class {
        "orchestrator" => vec!["code-architect".to_string()],
        "researcher" => vec!["web-researcher".to_string()],
        _ => Vec::new(),
    }
}

/// What drover knows about a CLI family. model_flag None = never inject
/// (unknown flags break spawns); mcp = supports --mcp-config wiring.
pub struct CliCaps {
    pub family: &'static str,
    pub model_flag: Option<&'static str>,
    pub mcp: bool,
    pub subagents: bool,
}

/// Verified 2026-07-17 against `<bin> --help 2>&1 | grep -iE "model"` for
/// every runtime actually present on this machine's PATH — all ten of
/// KNOWN_RUNTIMES were installed, so nothing below is an unverified guess.
/// claude, gemini, codex, opencode, grok, agy, pi, and omp each document an
/// explicit `--model`/`-m` flag. Two entries flip the plan's assumption:
/// devin documents `--model <MODEL>` (env `DEVIN_MODEL`) — it DOES take one;
/// droid's --help has zero mentions of "model" anywhere — it does NOT.
pub fn cli_caps(command: &str) -> CliCaps {
    let base = command.rsplit('/').next().unwrap_or(command);
    let caps = |family, model_flag, mcp, subagents| CliCaps {
        family,
        model_flag,
        mcp,
        subagents,
    };
    match base {
        "claude" => caps("claude", Some("--model"), true, true),
        "gemini" => caps("gemini", Some("-m"), false, false),
        "codex" => caps("codex", Some("-m"), false, false),
        "opencode" => caps("opencode", Some("--model"), false, false),
        "grok" => caps("grok", Some("--model"), false, false),
        "agy" => caps("agy", Some("--model"), false, false),
        "droid" => caps("droid", None, false, false),
        "pi" => caps("pi", Some("--model"), false, false),
        "omp" => caps("omp", Some("--model"), false, false),
        "devin" => caps("devin", Some("--model"), false, false),
        _ => caps("other", None, false, false),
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
                    let raw = stem.to_string_lossy().to_string();
                    if validate_name("class", &raw).is_ok() {
                        let name = crate::roles::canonical_role(&raw).to_string();
                        if !classes.contains(&name) {
                            classes.push(name);
                        }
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

/// A parsed subagent definition: `name` (frontmatter `name` or file stem),
/// the raw frontmatter mapping (description, tools, model, …), and the body
/// (the Markdown system prompt).
#[derive(Debug, Clone)]
pub struct SubagentDef {
    pub name: String,
    pub frontmatter: serde_yaml::Mapping,
    pub body: String,
}

/// Parse a `.claude/agents/*.md` file: optional `---`-delimited YAML
/// frontmatter followed by a Markdown body. `stem` is the fallback name when
/// frontmatter has no `name`.
pub fn parse_subagent_md(stem: &str, content: &str) -> SubagentDef {
    let (frontmatter, body) = split_frontmatter(content);
    let name = frontmatter
        .get("name")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| stem.to_string());
    SubagentDef {
        name,
        frontmatter,
        body,
    }
}

fn split_frontmatter(content: &str) -> (serde_yaml::Mapping, String) {
    // Strip a leading BOM, then normalize CRLF -> LF into an owned string so
    // the fence logic below only ever has to handle LF input, and the
    // no-frontmatter fallback never leaks a BOM into the body.
    let no_bom = content.strip_prefix('\u{feff}').unwrap_or(content);
    let normalized = no_bom.replace("\r\n", "\n");
    if let Some(rest) = normalized.strip_prefix("---\n") {
        if let Some(end) = find_closing_fence(rest) {
            let yaml = &rest[..end];
            let body = rest[end + 4..].trim_start_matches('\n').to_string();
            if let Ok(serde_yaml::Value::Mapping(map)) = serde_yaml::from_str(yaml) {
                return (map, body);
            }
        }
    }
    (serde_yaml::Mapping::new(), normalized.trim().to_string())
}

/// Find the byte offset of a line-anchored `\n---` closing fence in `rest`.
/// The `---` must be immediately followed by a newline or end-of-input, so
/// a glued line like `\n---description` is rejected rather than treated as
/// a terminator.
fn find_closing_fence(rest: &str) -> Option<usize> {
    let mut search_from = 0;
    while let Some(rel) = rest[search_from..].find("\n---") {
        let idx = search_from + rel;
        let after = idx + 4;
        if after == rest.len() || rest[after..].starts_with('\n') {
            return Some(idx);
        }
        search_from = idx + 1;
    }
    None
}

/// Subagents drover ships, embedded at compile time so they resolve in any
/// install (no runtime asset path). These are the role-respecting defaults.
pub fn bundled_subagents() -> Vec<(&'static str, &'static str)> {
    vec![
        (
            "code-architect",
            include_str!("../assets/subagents/code-architect.md"),
        ),
        (
            "web-researcher",
            include_str!("../assets/subagents/web-researcher.md"),
        ),
    ]
}

/// Directories to scan for `.claude/agents/*.md`, highest precedence first:
/// project workspace, then the user's home library.
fn subagent_dirs(workspace: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![workspace.join(".claude").join("agents")];
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".claude").join("agents"));
    }
    dirs
}

fn read_agent_stems(dir: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "md") {
                if let Some(stem) = path.file_stem().map(|s| s.to_string_lossy().into_owned()) {
                    if let Ok(content) = std::fs::read_to_string(&path) {
                        out.push((stem, content));
                    }
                }
            }
        }
    }
    out
}

/// All subagent names selectable for a loadout: project `.claude/agents/`,
/// then user `~/.claude/agents/`, then drover-bundled — deduped (highest
/// precedence kept) and sorted for display.
pub fn available_subagents(workspace: &Path) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut push = |name: String| {
        if seen.insert(name.clone()) {
            names.push(name);
        }
    };
    for dir in subagent_dirs(workspace) {
        for (stem, content) in read_agent_stems(&dir) {
            push(parse_subagent_md(&stem, &content).name);
        }
    }
    for (name, _) in bundled_subagents() {
        push(name.to_string());
    }
    names.sort();
    names
}

/// Resolve a subagent name to its definition from the highest-precedence
/// source that defines it (project > user > bundled). None if undefined.
pub fn resolve_subagent(workspace: &Path, name: &str) -> Option<SubagentDef> {
    for dir in subagent_dirs(workspace) {
        for (stem, content) in read_agent_stems(&dir) {
            let def = parse_subagent_md(&stem, &content);
            if def.name == name {
                return Some(def);
            }
        }
    }
    bundled_subagents()
        .into_iter()
        .find(|(n, _)| *n == name)
        .map(|(n, md)| parse_subagent_md(n, md))
}

/// Build the JSON object for `claude --agents`: one entry per subagent, keyed
/// by name, carrying `prompt` (the body) plus every frontmatter field except
/// `name`, with `tools` normalized to an array.
pub fn agents_json(defs: &[SubagentDef]) -> serde_json::Value {
    let mut root = serde_json::Map::new();
    for def in defs {
        // Frontmatter (serde_yaml) -> JSON object.
        let mut entry = serde_json::to_value(&def.frontmatter)
            .ok()
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        entry.remove("name");
        // Normalize `tools`: a comma-separated string becomes an array.
        if let Some(serde_json::Value::String(s)) = entry.get("tools").cloned() {
            let arr: Vec<serde_json::Value> = s
                .split(',')
                .map(|t| serde_json::Value::String(t.trim().to_string()))
                .filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
                .collect();
            entry.insert("tools".to_string(), serde_json::Value::Array(arr));
        }
        entry.insert(
            "prompt".to_string(),
            serde_json::Value::String(def.body.clone()),
        );
        root.insert(def.name.clone(), serde_json::Value::Object(entry));
    }
    serde_json::Value::Object(root)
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

    #[test]
    fn classes_are_the_five_roles() {
        assert_eq!(
            BUILTIN_CLASSES,
            &["orchestrator", "worker", "coder", "reviewer", "researcher"]
        );
    }

    #[test]
    fn list_classes_canonicalizes_legacy_stems() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = loadouts_dir(tmp.path());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("inspector.yml"), "class: inspector\n").unwrap();
        let classes = list_classes(tmp.path());
        assert!(classes.contains(&"reviewer".to_string()));
        assert!(!classes.contains(&"inspector".to_string()));
    }

    #[test]
    fn caps_cover_the_catalog() {
        assert_eq!(KNOWN_RUNTIMES.len(), 10);
        assert_eq!(cli_caps("claude").model_flag, Some("--model"));
        assert!(cli_caps("claude").mcp);
        assert_eq!(cli_caps("gemini").model_flag, Some("-m"));
        assert_eq!(cli_caps("/usr/local/bin/codex").model_flag, Some("-m"));
        // Verified live against --help (see comment above cli_caps): devin
        // DOES take --model, droid does NOT — the inverse of the plan's guess.
        assert_eq!(cli_caps("devin").model_flag, Some("--model"));
        assert_eq!(cli_caps("droid").model_flag, None);
        assert_eq!(cli_caps("mystery-cli").family, "other");
        assert_eq!(cli_caps("mystery-cli").model_flag, None);
        // Lock the remaining five KNOWN_RUNTIMES entries too (all use --model).
        assert_eq!(cli_caps("opencode").model_flag, Some("--model"));
        assert_eq!(cli_caps("grok").model_flag, Some("--model"));
        assert_eq!(cli_caps("agy").model_flag, Some("--model"));
        assert_eq!(cli_caps("pi").model_flag, Some("--model"));
        assert_eq!(cli_caps("omp").model_flag, Some("--model"));
    }

    #[test]
    fn arm_skips_model_for_unknown_family() {
        let mut loadout = Loadout::new("worker");
        loadout.model = Some("sonnet".to_string());
        let base = Runtime {
            command: "mystery-cli".to_string(),
            args: vec![],
        };
        let (armed, _) = loadout.arm(&base, Path::new("/tmp/unused"));
        assert!(
            armed.args.is_empty(),
            "must not guess flags: {:?}",
            armed.args
        );
    }

    #[test]
    fn defaults_are_role_respecting() {
        assert_eq!(
            Loadout::new("orchestrator").subagents,
            vec!["code-architect"]
        );
        assert_eq!(Loadout::new("researcher").subagents, vec!["web-researcher"]);
        assert!(Loadout::new("worker").subagents.is_empty());
        assert!(Loadout::new("coder").subagents.is_empty());
        assert!(Loadout::new("reviewer").subagents.is_empty());
        assert!(Loadout::new("custom").subagents.is_empty());
    }

    #[test]
    fn missing_subagents_key_loads_empty() {
        let y = "class: worker\n";
        let l: Loadout = serde_yaml::from_str(y).unwrap();
        assert!(l.subagents.is_empty());
    }

    #[test]
    fn briefing_lists_subagents() {
        let mut l = Loadout::new("worker");
        assert!(l.briefing().is_none());
        l.subagents.push("code-architect".to_string());
        let b = l.briefing().unwrap();
        assert!(b.contains("Subagents"));
        assert!(b.contains("code-architect"));
    }

    #[test]
    fn parse_md_splits_frontmatter_and_body() {
        let md = "---\nname: x\ndescription: does x\ntools: Read, Grep\nmodel: opus\n---\nYou are X.\nDo the thing.\n";
        let def = parse_subagent_md("fallback", md);
        assert_eq!(def.name, "x");
        assert_eq!(def.body.trim(), "You are X.\nDo the thing.");
        assert_eq!(
            def.frontmatter.get("description").and_then(|v| v.as_str()),
            Some("does x")
        );
    }

    #[test]
    fn parse_md_without_frontmatter_uses_stem_and_whole_body() {
        let def = parse_subagent_md("planner", "just a prompt, no frontmatter");
        assert_eq!(def.name, "planner");
        assert_eq!(def.body.trim(), "just a prompt, no frontmatter");
        assert!(def.frontmatter.is_empty());
    }

    #[test]
    fn parse_md_handles_crlf_frontmatter() {
        let md = "---\r\nname: x\r\n---\r\nBody\r\n";
        let def = parse_subagent_md("fallback", md);
        assert_eq!(
            def.frontmatter.get("name").and_then(|v| v.as_str()),
            Some("x")
        );
        assert_eq!(def.body.trim(), "Body");
        assert!(!def.body.contains('\r'));
    }

    #[test]
    fn parse_md_strips_bom_with_no_frontmatter() {
        let def = parse_subagent_md("planner", "\u{feff}just a prompt, no frontmatter");
        assert!(!def.body.starts_with('\u{feff}'));
        assert_eq!(def.body, "just a prompt, no frontmatter");
    }

    #[test]
    fn parse_md_rejects_glued_terminator() {
        // "---description" has no newline after the fence, so it is not a
        // valid closing terminator; the whole input falls back to the
        // no-frontmatter body (empty frontmatter, name from stem).
        let md = "---\nname: x\n---description\nBody\n";
        let def = parse_subagent_md("fallback", md);
        assert!(def.frontmatter.is_empty());
        assert_eq!(def.name, "fallback");
        assert_eq!(def.body, md.trim());
    }

    #[test]
    fn bundled_set_ships_the_defaults_and_parses() {
        let bundled = bundled_subagents();
        let names: Vec<&str> = bundled.iter().map(|(n, _)| *n).collect();
        assert!(names.contains(&"code-architect"));
        assert!(names.contains(&"web-researcher"));
        for (name, md) in bundled {
            let def = parse_subagent_md(name, md);
            assert_eq!(def.name, name, "frontmatter name must match file stem");
            assert!(!def.body.trim().is_empty());
        }
    }

    #[test]
    fn available_merges_project_and_bundled_deduped() {
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join(".claude").join("agents");
        std::fs::create_dir_all(&proj).unwrap();
        std::fs::write(
            proj.join("my-helper.md"),
            "---\nname: my-helper\ndescription: mine\n---\nhi",
        )
        .unwrap();
        // A project file overriding a bundled name.
        std::fs::write(
            proj.join("code-architect.md"),
            "---\nname: code-architect\ndescription: MINE\n---\nlocal",
        )
        .unwrap();

        let names = available_subagents(tmp.path());
        assert!(names.contains(&"my-helper".to_string()));
        assert!(names.contains(&"code-architect".to_string()));
        assert!(names.contains(&"web-researcher".to_string())); // bundled still present
                                                                // deduped: code-architect appears once
        assert_eq!(names.iter().filter(|n| *n == "code-architect").count(), 1);
        // sorted
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);
    }

    #[test]
    fn resolve_prefers_project_over_bundled() {
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join(".claude").join("agents");
        std::fs::create_dir_all(&proj).unwrap();
        std::fs::write(
            proj.join("code-architect.md"),
            "---\nname: code-architect\ndescription: MINE\n---\nlocal body",
        )
        .unwrap();

        let def = resolve_subagent(tmp.path(), "code-architect").unwrap();
        assert_eq!(def.body.trim(), "local body");
        assert_eq!(
            def.frontmatter.get("description").and_then(|v| v.as_str()),
            Some("MINE")
        );

        // A name that exists only in the bundled set resolves to the bundled def.
        assert!(resolve_subagent(tmp.path(), "web-researcher").is_some());
        // An unknown name resolves to None.
        assert!(resolve_subagent(tmp.path(), "nope").is_none());
    }

    #[test]
    fn agents_json_shape_and_tools_normalization() {
        let a = parse_subagent_md(
            "a",
            "---\nname: a\ndescription: da\ntools: Read, Grep, Glob\nmodel: opus\n---\nbody-a",
        );
        let b = parse_subagent_md(
            "b",
            "---\nname: b\ndescription: db\ntools:\n  - WebFetch\n  - Read\n---\nbody-b",
        );
        let v = agents_json(&[a, b]);
        // top-level object keyed by name
        assert_eq!(v["a"]["prompt"], "body-a");
        assert_eq!(v["a"]["description"], "da");
        assert_eq!(v["a"]["model"], "opus");
        // comma-string tools -> array
        assert_eq!(v["a"]["tools"], serde_json::json!(["Read", "Grep", "Glob"]));
        // list tools -> array (unchanged)
        assert_eq!(v["b"]["tools"], serde_json::json!(["WebFetch", "Read"]));
        // `name` is the KEY, not duplicated inside the value
        assert!(v["a"].get("name").is_none());
    }

    #[test]
    fn caps_subagents_only_for_claude() {
        assert!(cli_caps("claude").subagents);
        for other in [
            "gemini", "codex", "opencode", "grok", "agy", "droid", "pi", "omp", "devin", "mystery",
        ] {
            assert!(
                !cli_caps(other).subagents,
                "{other} must not claim subagents"
            );
        }
    }

    #[test]
    fn arm_injects_agents_for_claude() {
        let mut l = Loadout::new("worker");
        l.subagents = vec!["code-architect".to_string(), "web-researcher".to_string()];
        let base = Runtime {
            command: "claude".to_string(),
            args: vec![],
        };
        let (armed, warnings) = l.arm(&base, Path::new("/tmp/no-such-ws"));
        assert!(warnings.is_empty(), "{warnings:?}");
        let i = armed
            .args
            .iter()
            .position(|a| a == "--agents")
            .expect("--agents present");
        let json: serde_json::Value = serde_json::from_str(&armed.args[i + 1]).unwrap();
        assert!(json.get("code-architect").is_some());
        assert!(json.get("web-researcher").is_some());
    }

    #[test]
    fn arm_skips_agents_for_non_claude_with_warning() {
        let mut l = Loadout::new("worker");
        l.subagents = vec!["code-architect".to_string()];
        let base = Runtime {
            command: "gemini".to_string(),
            args: vec![],
        };
        let (armed, warnings) = l.arm(&base, Path::new("/tmp/no-such-ws"));
        assert!(!armed.args.iter().any(|a| a == "--agents"));
        assert!(warnings.iter().any(|w| w.contains("subagents")));
    }

    #[test]
    fn arm_drops_unknown_subagent_with_warning() {
        let mut l = Loadout::new("worker");
        l.subagents = vec!["code-architect".to_string(), "ghost".to_string()];
        let base = Runtime {
            command: "claude".to_string(),
            args: vec![],
        };
        let (armed, warnings) = l.arm(&base, Path::new("/tmp/no-such-ws"));
        let i = armed.args.iter().position(|a| a == "--agents").unwrap();
        let json: serde_json::Value = serde_json::from_str(&armed.args[i + 1]).unwrap();
        assert!(json.get("code-architect").is_some());
        assert!(json.get("ghost").is_none());
        assert!(warnings.iter().any(|w| w.contains("ghost")));
    }
}

#[cfg(test)]
mod dto_tests {
    use super::*;

    #[test]
    fn loadout_dto_reads_the_real_model_and_derives_honestly() {
        let mut lo = Loadout::new("coder"); // real builtin class
        lo.model = Some("opus".into());
        lo.gear = vec!["context7".into(), "socraticode".into()];
        lo.perks = vec!["Strict red→green→commit".into()];
        let dto = LoadoutDto::from(&lo, 4); // 4 class missions
        assert_eq!(dto.class, "coder");
        assert_eq!(dto.emblem, "λ"); // Loadout::emblem default
        assert_eq!(dto.model.as_deref(), Some("opus"));
        assert_eq!(dto.model_tier, "APEX");
        assert_eq!(dto.tier_pips, 3);
        assert_eq!(
            dto.gear,
            vec!["context7".to_string(), "socraticode".to_string()]
        );
        assert_eq!(dto.missions, 4);
        assert_eq!(dto.level, 3); // 4 missions → L3 @ 0% (curve, not fabricated)
        assert_eq!(dto.xp_pct, 0);
        // A bare default class is honest, not blank-crashed: STANDARD tier, empty build.
        let bare = LoadoutDto::from(&Loadout::new("worker"), 0);
        assert_eq!(bare.model_tier, "STANDARD");
        assert_eq!(bare.level, 1);
        assert!(bare.gear.is_empty());
    }
}
