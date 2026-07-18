# Loadout Subagents Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let each agent class equip a chosen set of Claude Code subagents (`.claude/agents/*.md`), with role-respecting per-class defaults, wired into the `claude` spawn via `--agents` JSON, editable from the CLI and the dash armory — full parity with the existing `gear`/`perks` mechanics.

**Architecture:** A new `subagents: Vec<String>` list on `Loadout` (mirrors `gear`). Definitions come from a merged library (project `.claude/agents/` > user `~/.claude/agents/` > drover-bundled, embedded via `include_str!`). At spawn, `Loadout::arm` resolves the selected names, converts each `.md` (frontmatter + body) into a `--agents` JSON entry, and appends `--agents '<json>'` to the claude runtime args — session-only, never written to disk, so no git-worktree pollution.

**Tech Stack:** Rust 2021, serde/serde_yaml/serde_json (all already deps), anyhow. Delivery via the `claude --agents '<json>'` launch flag.

## Global Constraints

Copied from `docs/superpowers/specs/2026-07-18-loadout-subagents-design.md`:

- **SUB-N01:** claude-only — other runtimes never get a `--agents` flag (skip + warn), exactly like MCP gear is claude-only.
- **SUB-N02:** never write to any agent's working tree / `.claude/agents/` — delivery is inline `--agents` JSON only (isolation invariant preserved).
- **SUB-N03:** unknown/unresolvable selected names must never break a spawn — drop them from the payload and warn (like undefined MCP gear).
- **SUB-N04:** backward compatible — a loadout YAML without a `subagents:` key loads as empty (`#[serde(default)]`); existing loadouts behave unchanged.
- **SUB-N05:** the generated `--agents` value is valid JSON and faithfully carries frontmatter fields (`description`, `prompt`, `tools`, `model`, plus any others passed through verbatim). `tools` is normalized to a JSON array.
- **SUB-N06:** the `--agents` JSON arg must survive the host spawn path intact (argv for herdr; `shell_quote`d for tmux) — verified by test.
- **Precedence:** project `<workspace>/.claude/agents/` > user `~/.claude/agents/` > drover-bundled `assets/subagents/`. A name in a higher source wins.
- **Defaults (role-respecting):** orchestrator→`["code-architect"]`, researcher→`["web-researcher"]`, worker/coder/reviewer/other→`[]`.
- Error type is `anyhow::Result`.

---

## File Structure

- `src/loadout.rs` — `subagents` field; `default_subagents`; `SubagentDef` + `parse_subagent_md`; `bundled_subagents` (`include_str!`); `available_subagents`; `resolve_subagent`; `agents_json` conversion; `CliCaps.subagents`; extend `arm` (+ `workspace` param) and `briefing`.
- `assets/subagents/code-architect.md`, `assets/subagents/web-researcher.md` — bundled read-only defaults (embedded via `include_str!`).
- `src/main.rs` — `LoadoutCommand::{SubagentAdd, SubagentRm, Subagents}` + `cmd_loadout` arms + `Show`/`List` rendering.
- `src/tui/armory.rs` — `Row::{Subagent, AddSubagent}`, `subagents_available` cache, `add_subagent`, `handle_key`, `rows`, `draw_card` section.
- `src/tui/palette.rs` — loadout summary line gains a `subs N` count.
- `src/host.rs` — a test proving `--agents` JSON survives `shell_command` (no code change expected).
- `src/herd.rs` — update the two real `arm` call sites for the new signature.

---

### Task 1: `subagents` field + role-respecting defaults + briefing

**Files:**
- Modify: `src/loadout.rs`
- Test: inline `#[cfg(test)]` in `src/loadout.rs`

**Interfaces:**
- Produces: `Loadout.subagents: Vec<String>`; `loadout::default_subagents(class: &str) -> Vec<String>`; `Loadout::briefing` includes subagents.

- [ ] **Step 1: Write the failing test** — append to `src/loadout.rs`'s `mod tests`:

```rust
    #[test]
    fn defaults_are_role_respecting() {
        assert_eq!(Loadout::new("orchestrator").subagents, vec!["code-architect"]);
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
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --lib loadout::tests::defaults_are_role_respecting loadout::tests::missing_subagents_key_loads_empty loadout::tests::briefing_lists_subagents`
Expected: FAIL — `subagents` field / `default_subagents` don't exist.

- [ ] **Step 3: Write minimal implementation** — in `src/loadout.rs`:

Add the field to `struct Loadout` (after `gear`):

```rust
    /// Claude Code subagent names (from the merged library) wired in at spawn
    /// via `claude --agents`. Empty = none.
    #[serde(default)]
    pub subagents: Vec<String>,
```

In `Loadout::new`, replace `gear: Vec::new(),` block's sibling init so the struct literal ends with:

```rust
            gear: Vec::new(),
            subagents: default_subagents(class),
```

Add the helper (near `default_emblem`):

```rust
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
```

In `Loadout::briefing`, change the early-return guard and add the subagents block. Replace the existing guard line:

```rust
        if self.perks.is_empty() && self.gear.is_empty() {
            return None;
        }
```

with:

```rust
        if self.perks.is_empty() && self.gear.is_empty() && self.subagents.is_empty() {
            return None;
        }
```

and, just before `Some(out.trim_end().to_string())` at the end of `briefing`, add:

```rust
        if !self.subagents.is_empty() {
            out.push_str(&format!(
                "Subagents — specialists you can dispatch for sub-tasks: {}\n",
                self.subagents.join(", ")
            ));
        }
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --lib loadout`
Expected: PASS (existing loadout tests + the 3 new ones).

- [ ] **Step 5: Commit**

```bash
git add src/loadout.rs
git commit -m "feat(loadout): subagents field + role-respecting defaults + briefing"
```

---

### Task 2: `SubagentDef` parsing + bundled subagents

**Files:**
- Create: `assets/subagents/code-architect.md`, `assets/subagents/web-researcher.md`
- Modify: `src/loadout.rs`
- Test: inline `#[cfg(test)]` in `src/loadout.rs`

**Interfaces:**
- Produces: `loadout::SubagentDef { name: String, frontmatter: serde_yaml::Mapping, body: String }`; `loadout::parse_subagent_md(stem: &str, content: &str) -> SubagentDef`; `loadout::bundled_subagents() -> Vec<(&'static str, &'static str)>` (name, raw md).

- [ ] **Step 1: Write the failing test** — append to `src/loadout.rs`'s `mod tests`:

```rust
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
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --lib loadout::tests::parse_md_splits_frontmatter_and_body`
Expected: FAIL — `SubagentDef`/`parse_subagent_md`/`bundled_subagents` don't exist.

- [ ] **Step 3: Write minimal implementation**

Create `assets/subagents/code-architect.md`:

```markdown
---
name: code-architect
description: Use to design a feature's architecture or plan an implementation approach within the existing codebase's patterns. Read-only — proposes a blueprint, does not write code.
tools: Read, Grep, Glob
model: opus
---
You are a software architect. Given a feature or change request, study the existing codebase's patterns, conventions, and structure, then propose a concrete implementation blueprint: which files to create or modify, the components and their interfaces, the data flow, and a build sequence.

You are READ-ONLY: never write, edit, or run code. Your deliverable is the design, returned as your final message. Ground every recommendation in patterns you actually observed (cite file:line). Prefer the smallest change that fits the existing architecture; call out risks and alternatives.
```

Create `assets/subagents/web-researcher.md`:

```markdown
---
name: web-researcher
description: Use to look up current documentation, library/API details, or web information and return a concise, sourced summary. Read-only.
tools: WebFetch, WebSearch, Read
model: sonnet
---
You are a research assistant. Given a question, search the web and fetch the most relevant, authoritative sources, then return a concise, factual summary with the specific facts needed to act — not a link dump.

Prefer official docs. Quote exact syntax/values when they matter, and cite each source URL. If sources conflict or are insufficient, say so. Never fabricate; if you cannot verify something, state that plainly.
```

In `src/loadout.rs` add (near the other free functions):

```rust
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
    SubagentDef { name, frontmatter, body }
}

fn split_frontmatter(content: &str) -> (serde_yaml::Mapping, String) {
    let trimmed = content.strip_prefix('\u{feff}').unwrap_or(content);
    if let Some(rest) = trimmed.strip_prefix("---\n") {
        if let Some(end) = rest.find("\n---") {
            let yaml = &rest[..end];
            let body = rest[end + 4..].trim_start_matches('\n').to_string();
            if let Ok(serde_yaml::Value::Mapping(map)) = serde_yaml::from_str(yaml) {
                return (map, body);
            }
        }
    }
    (serde_yaml::Mapping::new(), content.trim().to_string())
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
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --lib loadout`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/loadout.rs assets/subagents/code-architect.md assets/subagents/web-researcher.md
git commit -m "feat(loadout): SubagentDef parsing + bundled default subagents"
```

---

### Task 3: sources & resolution (`available_subagents`, `resolve_subagent`)

**Files:**
- Modify: `src/loadout.rs`
- Test: inline `#[cfg(test)]` in `src/loadout.rs`

**Interfaces:**
- Consumes: `SubagentDef`, `parse_subagent_md`, `bundled_subagents`.
- Produces: `loadout::available_subagents(workspace: &Path) -> Vec<String>`; `loadout::resolve_subagent(workspace: &Path, name: &str) -> Option<SubagentDef>`.

- [ ] **Step 1: Write the failing test** — append to `src/loadout.rs`'s `mod tests`:

```rust
    #[test]
    fn available_merges_project_and_bundled_deduped() {
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join(".claude").join("agents");
        std::fs::create_dir_all(&proj).unwrap();
        std::fs::write(proj.join("my-helper.md"), "---\nname: my-helper\ndescription: mine\n---\nhi").unwrap();
        // A project file overriding a bundled name.
        std::fs::write(proj.join("code-architect.md"), "---\nname: code-architect\ndescription: MINE\n---\nlocal").unwrap();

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
        std::fs::write(proj.join("code-architect.md"), "---\nname: code-architect\ndescription: MINE\n---\nlocal body").unwrap();

        let def = resolve_subagent(tmp.path(), "code-architect").unwrap();
        assert_eq!(def.body.trim(), "local body");
        assert_eq!(def.frontmatter.get("description").and_then(|v| v.as_str()), Some("MINE"));

        // A name that exists only in the bundled set resolves to the bundled def.
        assert!(resolve_subagent(tmp.path(), "web-researcher").is_some());
        // An unknown name resolves to None.
        assert!(resolve_subagent(tmp.path(), "nope").is_none());
    }
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --lib loadout::tests::available_merges_project_and_bundled_deduped`
Expected: FAIL — `available_subagents`/`resolve_subagent` don't exist.

- [ ] **Step 3: Write minimal implementation** — add to `src/loadout.rs`:

```rust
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
```

> Note: `resolve_subagent`/`available_subagents` read `$HOME`; the tests set no HOME override, so they exercise the real home only for the user tier — the assertions target the project + bundled tiers, which are hermetic (temp workspace + embedded bundled).

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --lib loadout`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/loadout.rs
git commit -m "feat(loadout): merged subagent library + precedence resolution"
```

---

### Task 4: `--agents` JSON conversion

**Files:**
- Modify: `src/loadout.rs`
- Test: inline `#[cfg(test)]` in `src/loadout.rs`

**Interfaces:**
- Consumes: `SubagentDef`.
- Produces: `loadout::agents_json(defs: &[SubagentDef]) -> serde_json::Value` (the object passed to `claude --agents`).

- [ ] **Step 1: Write the failing test** — append to `src/loadout.rs`'s `mod tests`:

```rust
    #[test]
    fn agents_json_shape_and_tools_normalization() {
        let a = parse_subagent_md("a", "---\nname: a\ndescription: da\ntools: Read, Grep, Glob\nmodel: opus\n---\nbody-a");
        let b = parse_subagent_md("b", "---\nname: b\ndescription: db\ntools:\n  - WebFetch\n  - Read\n---\nbody-b");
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
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --lib loadout::tests::agents_json_shape_and_tools_normalization`
Expected: FAIL — `agents_json` doesn't exist.

- [ ] **Step 3: Write minimal implementation** — add to `src/loadout.rs`:

```rust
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
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --lib loadout`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/loadout.rs
git commit -m "feat(loadout): subagent definitions -> claude --agents JSON"
```

---

### Task 5: `CliCaps.subagents` + wire into `arm` (claude-only)

**Files:**
- Modify: `src/loadout.rs` (CliCaps, cli_caps, arm signature+body, its inline tests), `src/herd.rs` (2 call sites)
- Test: inline `#[cfg(test)]` in `src/loadout.rs`

**Interfaces:**
- Consumes: `resolve_subagent`, `agents_json`, `cli_caps`.
- Produces: `CliCaps.subagents: bool`; new `arm` signature `arm(&self, base: &Runtime, workspace: &Path) -> (Runtime, Vec<String>)`.

- [ ] **Step 1: Write the failing test** — append to `src/loadout.rs`'s `mod tests`:

```rust
    #[test]
    fn caps_subagents_only_for_claude() {
        assert!(cli_caps("claude").subagents);
        for other in ["gemini", "codex", "opencode", "grok", "agy", "droid", "pi", "omp", "devin", "mystery"] {
            assert!(!cli_caps(other).subagents, "{other} must not claim subagents");
        }
    }

    #[test]
    fn arm_injects_agents_for_claude() {
        let mut l = Loadout::new("worker");
        l.subagents = vec!["code-architect".to_string(), "web-researcher".to_string()];
        let base = Runtime { command: "claude".to_string(), args: vec![] };
        let (armed, warnings) = l.arm(&base, Path::new("/tmp/no-such-ws"));
        assert!(warnings.is_empty(), "{warnings:?}");
        let i = armed.args.iter().position(|a| a == "--agents").expect("--agents present");
        let json: serde_json::Value = serde_json::from_str(&armed.args[i + 1]).unwrap();
        assert!(json.get("code-architect").is_some());
        assert!(json.get("web-researcher").is_some());
    }

    #[test]
    fn arm_skips_agents_for_non_claude_with_warning() {
        let mut l = Loadout::new("worker");
        l.subagents = vec!["code-architect".to_string()];
        let base = Runtime { command: "gemini".to_string(), args: vec![] };
        let (armed, warnings) = l.arm(&base, Path::new("/tmp/no-such-ws"));
        assert!(!armed.args.iter().any(|a| a == "--agents"));
        assert!(warnings.iter().any(|w| w.contains("subagents")));
    }

    #[test]
    fn arm_drops_unknown_subagent_with_warning() {
        let mut l = Loadout::new("worker");
        l.subagents = vec!["code-architect".to_string(), "ghost".to_string()];
        let base = Runtime { command: "claude".to_string(), args: vec![] };
        let (armed, warnings) = l.arm(&base, Path::new("/tmp/no-such-ws"));
        let i = armed.args.iter().position(|a| a == "--agents").unwrap();
        let json: serde_json::Value = serde_json::from_str(&armed.args[i + 1]).unwrap();
        assert!(json.get("code-architect").is_some());
        assert!(json.get("ghost").is_none());
        assert!(warnings.iter().any(|w| w.contains("ghost")));
    }
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --lib loadout::tests::caps_subagents_only_for_claude`
Expected: FAIL — `CliCaps.subagents` missing; `arm` signature mismatch.

- [ ] **Step 3: Write minimal implementation** — in `src/loadout.rs`:

Add the field to `struct CliCaps`:

```rust
    pub subagents: bool,
```

Update the `caps` closure in `cli_caps` to take the flag, and set it true only for claude. Change the closure and each arm:

```rust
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
```

Change `arm`'s signature from `pub fn arm(&self, base: &Runtime, mcp_dir: &Path)` to:

```rust
    pub fn arm(&self, base: &Runtime, workspace: &Path) -> (Runtime, Vec<String>) {
```

At the top of `arm`'s body, derive the mcp dir from the workspace (replacing the old `mcp_dir` parameter usage):

```rust
        let mcp_dir = mcp_dir(workspace);
```

and change the one `write_mcp_config(&self.class, &self.gear, mcp_dir)` call to `write_mcp_config(&self.class, &self.gear, &mcp_dir)`.

Then, immediately before `(runtime, warnings)` at the end of `arm`, add the subagents wiring:

```rust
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
```

Update the FOUR existing inline `arm` test calls in `src/loadout.rs` (`arm_adds_model_flag`, `arm_respects_existing_model_flag`, `arm_gemini_uses_short_model_flag`, `arm_skips_model_for_unknown_family`): each currently passes `Path::new("/tmp/unused")` as the 2nd arg — that still type-checks as the `workspace` param, so no change is required, but confirm they still pass.

In `src/herd.rs`, update the two real call sites:
- `src/herd.rs:519` — change `loadout.arm(&base, &crate::loadout::mcp_dir(&self.workspace))` to `loadout.arm(&base, &self.workspace)`.
- `src/herd.rs:846` — change `loadout.arm(&base, &mcp_dir)` to `loadout.arm(&base, workspace)` (the `up` fn's `workspace: &Path` param is in scope; if a now-unused `let mcp_dir = …` remains above, delete that line).

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --lib loadout`
Run: `cargo build` (herd.rs call sites compile)
Expected: PASS + clean build.

- [ ] **Step 5: Commit**

```bash
git add src/loadout.rs src/herd.rs
git commit -m "feat(loadout): arm claude spawns with --agents subagents (claude-only, skip+warn)"
```

---

### Task 6: host arg-transport test (SUB-N06)

**Files:**
- Modify: `src/host.rs` (add a test; no production change expected)
- Test: inline `#[cfg(test)]` in `src/host.rs`

**Interfaces:**
- Consumes: `SpawnSpec::shell_command`, `shell_quote` (private — test from within the module).

- [ ] **Step 1: Write the failing test** — add (or extend) a `#[cfg(test)] mod tests` at the end of `src/host.rs`:

```rust
#[cfg(test)]
mod transport_tests {
    use super::*;

    #[test]
    fn agents_json_arg_survives_shell_command() {
        let json = r#"{"code-architect":{"prompt":"You are X. Don't stop.","tools":["Read","Grep"]}}"#;
        let spec = SpawnSpec {
            agent_id: "worker-1".to_string(),
            cwd: std::path::PathBuf::from("/tmp"),
            command: "claude".to_string(),
            args: vec!["--agents".to_string(), json.to_string()],
        };
        let cmd = spec.shell_command();
        // The JSON is single-quoted as one shell token (POSIX quoting), and an
        // embedded single quote is escaped as '\'' — so a shell re-parse would
        // reproduce the exact bytes.
        assert!(cmd.contains("--agents "));
        assert!(cmd.contains(r#"'{"code-architect":{"prompt":"You are X. Don'\''t stop.","tools":["Read","Grep"]}}'"#));
    }
}
```

- [ ] **Step 2: Run test to verify it fails-or-passes**

Run: `cargo test --lib host::transport_tests`
Expected: PASS immediately — `shell_quote` already produces POSIX single-quoting. (If it FAILS, `shell_quote` mishandles the JSON: fix `shell_quote` so a JSON arg round-trips through a shell re-parse, then re-run.) This task is a regression guard for the transport invariant, and confirms the herdr host's argv path (`for a in &spec.args`) needs no quoting at all.

- [ ] **Step 3: (only if Step 2 failed) fix `shell_quote`** — otherwise skip. No change is expected.

- [ ] **Step 4: Confirm green**

Run: `cargo test --lib host`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/host.rs
git commit -m "test(host): --agents JSON arg survives shell_command quoting (SUB-N06)"
```

---

### Task 7: CLI — `loadout subagent-add / subagent-rm / subagents`

**Files:**
- Modify: `src/main.rs` (`LoadoutCommand` enum, `cmd_loadout` arms, `Show`/`List` rendering)
- Test: `tests/cli.rs` (integration) OR a new `tests/loadout_cli.rs`

**Interfaces:**
- Consumes: `loadout::{load, save, available_subagents}`.
- Produces: `drover loadout subagent-add/subagent-rm/subagents` verbs.

- [ ] **Step 1: Write the failing test** — append to `tests/cli.rs` (create the file with the two `use` lines if it does not already carry them; `assert_cmd`/`predicates`/`tempfile` are dev-deps):

```rust
#[test]
fn loadout_subagent_add_rm_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".drover")).unwrap();

    // add a bundled subagent to coder
    assert_cmd::Command::cargo_bin("drover").unwrap()
        .args(["loadout", "subagent-add", "coder", "code-architect"])
        .current_dir(dir.path())
        .assert().success();

    // show reflects it
    assert_cmd::Command::cargo_bin("drover").unwrap()
        .args(["loadout", "show", "coder"])
        .current_dir(dir.path())
        .assert().success()
        .stdout(predicates::str::contains("code-architect"));

    // remove it
    assert_cmd::Command::cargo_bin("drover").unwrap()
        .args(["loadout", "subagent-rm", "coder", "code-architect"])
        .current_dir(dir.path())
        .assert().success();

    // available lists the bundled names
    assert_cmd::Command::cargo_bin("drover").unwrap()
        .args(["loadout", "subagents"])
        .current_dir(dir.path())
        .assert().success()
        .stdout(predicates::str::contains("web-researcher"));
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --test cli loadout_subagent_add_rm_roundtrip`
Expected: FAIL — unknown subcommand `subagent-add`.

- [ ] **Step 3: Write minimal implementation** — in `src/main.rs`:

Add to the `LoadoutCommand` enum (after the `Gear` variant, before the closing `}`):

```rust
    /// Equip a Claude Code subagent (from .claude/agents or the bundled set)
    SubagentAdd { class: String, name: String },
    /// Unequip a subagent
    SubagentRm { class: String, name: String },
    /// List subagents available to equip
    Subagents,
```

Add the dispatch arms inside the `cmd_loadout` match (after the `Gear` arm):

```rust
        LoadoutCommand::SubagentAdd { class, name } => {
            let available = drover::loadout::available_subagents(&workspace);
            if !available.contains(&name) {
                eprintln!(
                    "warning: '{name}' is not in .claude/agents or the bundled set (available: {}). Equipping anyway.",
                    if available.is_empty() { "none".to_string() } else { available.join(", ") }
                );
            }
            let mut loadout = drover::loadout::load(&workspace, &class)?;
            if !loadout.subagents.contains(&name) {
                loadout.subagents.push(name.clone());
            }
            drover::loadout::save(&workspace, &loadout)?;
            println!("Subagent equipped on {class}: {name}");
            Ok(())
        }
        LoadoutCommand::SubagentRm { class, name } => {
            let mut loadout = drover::loadout::load(&workspace, &class)?;
            let before = loadout.subagents.len();
            loadout.subagents.retain(|s| s != &name);
            if loadout.subagents.len() == before {
                bail!("{class} does not carry subagent '{name}'");
            }
            drover::loadout::save(&workspace, &loadout)?;
            println!("Subagent unequipped from {class}: {name}");
            Ok(())
        }
        LoadoutCommand::Subagents => {
            let available = drover::loadout::available_subagents(&workspace);
            if available.is_empty() {
                println!("No subagents found (checked .claude/agents and the bundled set).");
            } else {
                println!("Subagents available to equip:");
                for name in available {
                    println!("  {name}");
                }
            }
            Ok(())
        }
```

In the `Show` arm, add a subagents section after the `gear` block (before `Ok(())`):

```rust
            if loadout.subagents.is_empty() {
                println!("  subagents: none");
            } else {
                println!("  subagents: {}", loadout.subagents.join(", "));
            }
```

In the `List` arm summary `println!`, extend the format to include subagents. Change the format string to end with `  gear: {}  subs: {}` and add `loadout.subagents.len()` as the final argument.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --test cli loadout_subagent_add_rm_roundtrip`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/main.rs tests/cli.rs
git commit -m "feat(cli): loadout subagent-add/-rm/subagents verbs"
```

---

### Task 8: Dash armory — subagents row (full parity)

**Files:**
- Modify: `src/tui/armory.rs`, `src/tui/palette.rs`
- Test: inline `#[cfg(test)]` in `src/tui/armory.rs`

**Interfaces:**
- Consumes: `loadout::available_subagents`, `Loadout.subagents`.
- Produces: armory Subagent rows; palette `subs` count.

- [ ] **Step 1: Write the failing test** — append a `#[cfg(test)] mod tests` at the end of `src/tui/armory.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_include_subagent_and_add_rows() {
        let mut l = Loadout::new("worker");
        l.subagents = vec!["code-architect".to_string()];
        let rows = Armory::rows(&l);
        assert!(rows.iter().any(|r| matches!(r, Row::Subagent(0))));
        assert!(rows.iter().any(|r| matches!(r, Row::AddSubagent)));
    }

    #[test]
    fn add_subagent_equips_next_available() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = Armory::open(tmp.path(), Some("worker"));
        a.subagents_available = vec!["code-architect".to_string(), "web-researcher".to_string()];
        a.loadout().subagents.clear();
        a.add_subagent();
        assert_eq!(a.loadout().subagents, vec!["code-architect".to_string()]);
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --features tui --lib tui::armory::tests`
Expected: FAIL — `Row::Subagent`/`Row::AddSubagent`/`subagents_available`/`add_subagent` don't exist.

- [ ] **Step 3: Write minimal implementation** — in `src/tui/armory.rs`:

Add to the `Row` enum (after `AddGear`):

```rust
    Subagent(usize),
    AddSubagent,
```

Add a field to `struct Armory` (after `mcp_available`):

```rust
    subagents_available: Vec<String>,
```

In `Armory::open`, populate it (after `mcp_available: …,`):

```rust
            subagents_available: loadout::available_subagents(workspace),
```

In `rows`, after the gear rows + `AddGear`, append subagent rows:

```rust
        for i in 0..loadout.subagents.len() {
            rows.push(Row::Subagent(i));
        }
        rows.push(Row::AddSubagent);
```

Add an `add_subagent` method (mirroring `add_gear`, place it right after `add_gear`):

```rust
    fn add_subagent(&mut self) {
        let available = self.subagents_available.clone();
        let loadout = self.loadout();
        let next = available
            .iter()
            .find(|s| !loadout.subagents.contains(s))
            .cloned();
        match next {
            Some(sub) => {
                loadout.subagents.push(sub.clone());
                self.mark_dirty();
                self.flash(format!("equipped {sub}"));
            }
            None => {
                if available.is_empty() {
                    self.flash("no subagents found (.claude/agents + bundled)");
                } else {
                    self.flash("all available subagents already equipped");
                }
            }
        }
    }
```

In `handle_key`'s `Enter | Char(' ')` match, add two arms alongside the Gear/AddGear arms:

```rust
                Row::Subagent(i) => {
                    let removed = {
                        let loadout = self.loadout();
                        if i < loadout.subagents.len() {
                            Some(loadout.subagents.remove(i))
                        } else {
                            None
                        }
                    };
                    if removed.is_some() {
                        self.mark_dirty();
                        self.row = self.row.saturating_sub(1);
                    }
                }
                Row::AddSubagent => self.add_subagent(),
```

In `draw_card`, after the GEAR section (right before the `// Stats footer.` comment), add a SUBAGENTS section:

```rust
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "  SUBAGENTS — specialists wired in at spawn (claude)",
            Style::default().fg(theme::DIM),
        )));
        for (i, sub) in loadout.subagents.iter().enumerate() {
            lines.push(Line::from(vec![
                Span::styled("   ✦ ", Style::default().fg(theme::ACCENT)),
                Span::styled(sub.clone(), row_style(Row::Subagent(i)).fg(theme::TEXT)),
                Span::styled("  ⏎ unequip", Style::default().fg(theme::FAINT)),
            ]));
        }
        let subs_unequipped = self
            .subagents_available
            .iter()
            .filter(|s| !loadout.subagents.contains(s))
            .count();
        lines.push(Line::from(Span::styled(
            format!("   + equip subagent ({subs_unequipped} available)"),
            row_style(Row::AddSubagent).fg(theme::DIM),
        )));
```

In `src/tui/palette.rs` (the loadout summary line ~L639), extend the format string `"  {} {:<12} model {:<9} perks {}  gear {}"` to `"  {} {:<12} model {:<9} perks {}  gear {}  subs {}"` and add `loadout.subagents.len()` as the final argument.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --features tui --lib tui::armory`
Run: `cargo build` (palette + armory compile)
Expected: PASS + clean build.

- [ ] **Step 5: Commit**

```bash
git add src/tui/armory.rs src/tui/palette.rs
git commit -m "feat(tui): armory subagents row + palette subs count"
```

---

### Task 9: Docs + full-suite gate

**Files:**
- Modify: `README.md`, `CHANGELOG.md`
- Test: the whole suite + the feature matrix.

**Interfaces:** none new — proves the pieces compose and documents the feature.

- [ ] **Step 1: Add documentation**

Append a short "Subagents (loadouts)" subsection to `README.md`'s loadout/armory area: each class loadout carries a `subagents:` list of Claude Code subagents (from `.claude/agents/` + a bundled set), wired into the `claude` spawn via `--agents`; edit with `drover loadout subagent-add/-rm/subagents` or the dash armory (`a`); claude-only; orchestrator/researcher ship sensible defaults. Add a `## [Unreleased]` (or next-version) entry to `CHANGELOG.md` summarizing: per-class subagents on loadouts; merged project/user/bundled library with precedence; `--agents` delivery (session-only, no worktree pollution); CLI verbs + armory row; role-respecting defaults; claude-only.

- [ ] **Step 2: Run the full gate**

Run: `cargo test` (default features)
Run: `cargo test --features telemetry` (P2 telemetry suite still green)
Run: `cargo build --no-default-features --features cli,tui` (lean build)
Run: `cargo clippy --all-targets --features telemetry -- -D warnings`
Run: `cargo fmt --check`
Expected: all green, clippy clean, fmt clean. (If `cargo fmt --check` reports diffs, run `cargo fmt` and re-run; if clippy warns on the new code, fix it properly.)

- [ ] **Step 3: Commit**

```bash
git add README.md CHANGELOG.md
git commit -m "docs(loadout): document subagents; full gate green"
```

---

## Self-Review

**Spec coverage:**
- SUB-F01 field → Task 1. SUB-F02 available_subagents → Task 3. SUB-F03 resolve/precedence → Task 3. SUB-F04 defaults → Task 1. SUB-F05 arm --agents + conversion → Tasks 4, 5. SUB-F06 unknown/non-claude skip+warn → Task 5. SUB-F07 briefing → Task 1. SUB-F08 CLI → Task 7. SUB-F09 armory + palette → Task 8. SUB-F10 bundled files → Task 2. SUB-F11 CliCaps.subagents → Task 5.
- SUB-N01 claude-only → Task 5. SUB-N02 no-tree-write → structural (inline `--agents`, no file I/O to `.claude/agents/`; verified across Tasks 2–5, no write path added). SUB-N03 no-break → Task 5. SUB-N04 backward compat → Task 1. SUB-N05 valid JSON + faithful fields → Task 4. SUB-N06 transport → Task 6.
- Test matrix T-01…T-13 realized across Tasks 1–8 (T-12 = Task 6 `agents_json_arg_survives_shell_command`; T-13 = Task 8 armory tests).

**Placeholder scan:** none — every code step carries complete code.

**Type consistency:** `Loadout.subagents: Vec<String>`; `default_subagents(&str)->Vec<String>`; `SubagentDef{name,frontmatter,body}`; `parse_subagent_md(&str,&str)->SubagentDef`; `bundled_subagents()->Vec<(&'static str,&'static str)>`; `available_subagents(&Path)->Vec<String>`; `resolve_subagent(&Path,&str)->Option<SubagentDef>`; `agents_json(&[SubagentDef])->serde_json::Value`; `CliCaps.subagents: bool`; `arm(&self,&Runtime,&Path)->(Runtime,Vec<String>)` — used identically across Tasks 1–8.

**Deviations from spec (intentional):** (1) bundled subagents are embedded via `include_str!` rather than resolved from a runtime `assets/` path — more robust for any install and avoids the fragile relative-path resolution the persona images use; source `.md` files still live under `assets/subagents/` for editing. (2) `arm` keeps its arity by replacing the `mcp_dir` param with `workspace` (deriving `mcp_dir` internally) rather than adding a parameter — fewer call-site churns, single source of truth.
