//! `.drover/drover.yml` — the main config. Everything here has a sane
//! default, so the file is optional; `drover init` writes a commented
//! starter copy. Loadouts (per-class gear) live in `.drover/loadouts/`.

use anyhow::{bail, Context, Result};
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

/// Set `backlog.mode` in `.drover/drover.yml` — the one read-modify-write of
/// the main config anywhere in drover, and therefore the one place that has to
/// take the file itself seriously rather than the struct it deserializes into.
///
/// It deliberately does NOT go `load` → mutate → [`save`]. All three steps of
/// that shape are unsafe here:
///
/// 1. [`load`] is infallible by design (every other caller reads on a hot path
///    and must not fail). It answers a `drover.yml` with one bad indent with
///    `MainConfig::default()` — so a `load`/`save` round trip would silently
///    replace git isolation, integration mode, telemetry and policy with
///    defaults while reporting that it set one field. Here the file is parsed
///    *fallibly* and a file drover cannot read is refused, never rewritten.
/// 2. Re-emitting from the struct destroys every comment and drops every key
///    `MainConfig` does not model — and `drover init` ships this file as a
///    commented template whose own header invites hand-editing. So the edit is
///    textual and surgical: only the value of the stanza's OWN `mode:` key
///    changes — not a `mode:` nested under it, not a line ending — and the
///    result is checked against the original as a whole document
///    ([`only_backlog_mode_changed`]) before anything is written.
/// 3. `MainConfig::backlog` is `skip_serializing_if = "BacklogConfig::is_default"`,
///    so a serializer round trip cannot express `mode: auto` at all — it would
///    silently DELETE an existing stanza. A textual splice is immune.
///
/// The write is temp+rename (`.drover/drover.yml` has concurrent readers:
/// [`load`] runs on every `Herder` tick), matching `backlog::save`.
pub fn set_backlog_mode(workspace: &Path, mode: &str) -> Result<()> {
    let path = config_path(workspace);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("failed to create {}", dir.display()))?;
    }
    // No file yet: lay down the documented starter template first, so the
    // operator's config still arrives commented rather than as one bare stanza.
    if !path.exists() {
        write_default_if_missing(workspace)?;
    }
    let original = std::fs::read_to_string(&path)
        .with_context(|| format!("failed to read {}", path.display()))?;
    // Named before the parser gets it: serde_yaml answers a BOM with
    // "deserializing from YAML containing more than one document is not
    // supported", which points the operator at a second document that does not
    // exist. The BOM is one editor setting away on Windows.
    if original.starts_with('\u{feff}') {
        bail!(
            "{} starts with a UTF-8 byte-order mark, which YAML does not permit — \
             re-save it without a BOM, then re-run; the file was left alone",
            path.display()
        );
    }
    // Fallible on purpose — see the doc comment. A parse error names the file
    // and says the file was left alone.
    serde_yaml::from_str::<MainConfig>(&original).map_err(|e| {
        anyhow::anyhow!(
            "{} is not valid drover config YAML ({e}) — refusing to overwrite it; \
             fix the file by hand, then re-run",
            path.display()
        )
    })?;

    let updated = splice_backlog_mode(&original, mode);
    if updated == original {
        return Ok(());
    }
    // Prove the splice landed, and that it landed NOWHERE ELSE, before it
    // reaches disk. The struct re-parse alone cannot do that: `parsed.backlog
    // .mode == mode` is satisfied whenever the stanza already said `mode`, no
    // matter which line the splice actually rewrote. The document comparison
    // is what makes the check total — see [`only_backlog_mode_changed`].
    // Two independent properties. `MainConfig` still parses: drover must never
    // write a file its own infallible `load` would answer with DEFAULTS (a
    // duplicate key or a mistyped value would do that, and neither is visible
    // to an untyped document comparison). And nothing but the one path moved.
    let landed = serde_yaml::from_str::<MainConfig>(&updated).is_ok()
        && only_backlog_mode_changed(&original, &updated, mode);
    if !landed {
        bail!(
            "could not set backlog.mode in {} without disturbing the rest of the file \
             — set the `backlog: mode:` stanza by hand",
            path.display()
        );
    }
    write_atomic(&path, &updated)
}

/// The splice's TOTAL guard, and the reason the line scanner is allowed to be
/// approximate: both texts are parsed as whole YAML documents and required to
/// be identical everywhere except the one path being set. A line-oriented
/// scanner cannot know which column-0 `backlog:` is a key — one can sit inside
/// another key's multi-line scalar — so a wrong guess is not prevented here, it
/// is *caught*, by construction rather than by anticipating the shape. If
/// anything but `backlog.mode` moved, the caller refuses and the file is left
/// exactly as the operator wrote it.
///
/// A missing `backlog:` key, `backlog:` with no body, and a stanza whose only
/// key was `mode:` all normalise to the same thing — they are the same
/// configuration, and adding the stanza is precisely what this edit is for.
/// Everything else, including every key `MainConfig` does not model, must
/// compare byte-for-byte in YAML terms.
fn only_backlog_mode_changed(original: &str, updated: &str, mode: &str) -> bool {
    let (Ok(before), Ok(after)) = (
        serde_yaml::from_str::<serde_yaml::Value>(original),
        serde_yaml::from_str::<serde_yaml::Value>(updated),
    ) else {
        return false;
    };
    // The intended path must actually hold the requested value afterwards.
    let landed = after
        .get("backlog")
        .and_then(|b| b.get("mode"))
        .and_then(|m| m.as_str())
        == Some(mode);
    landed && without_backlog_mode(before) == without_backlog_mode(after)
}

/// One document with `backlog.mode` erased, normalised so that "no stanza",
/// "empty stanza" and "stanza holding only `mode:`" are indistinguishable.
fn without_backlog_mode(doc: serde_yaml::Value) -> serde_yaml::Value {
    use serde_yaml::{Mapping, Value};
    // An all-comments file parses to null; the same file with a stanza appended
    // parses to a mapping. They must still be comparable.
    let mut doc = match doc {
        Value::Null => Value::Mapping(Mapping::new()),
        other => other,
    };
    let Value::Mapping(map) = &mut doc else {
        return doc;
    };
    let rest = match map.remove(Value::from("backlog")) {
        Some(Value::Mapping(mut inner)) => {
            inner.remove(Value::from("mode"));
            if inner.is_empty() {
                Value::Null
            } else {
                Value::Mapping(inner)
            }
        }
        // Not a mapping (`backlog: manual`, a sequence, …): keep it as it is,
        // so a splice that changed it is seen as a change.
        Some(other) => other,
        None => Value::Null,
    };
    map.insert(Value::from("backlog"), rest);
    doc
}

/// One source line and the terminator it was written with, kept apart so the
/// join can put each line's OWN ending back. `str::lines()` swallows a
/// trailing `\r`; rejoining with a bare `\n` would rewrite every byte of a
/// CRLF config while claiming to have set one field.
struct Line {
    text: String,
    term: String,
}

fn split_lines(text: &str) -> Vec<Line> {
    let mut out = Vec::new();
    let mut start = 0usize;
    for (i, _) in text.match_indices('\n') {
        let mut content_end = i;
        if content_end > start && text.as_bytes()[content_end - 1] == b'\r' {
            content_end -= 1;
        }
        out.push(Line {
            text: text[start..content_end].to_string(),
            term: text[content_end..=i].to_string(),
        });
        start = i + 1;
    }
    if start < text.len() {
        out.push(Line {
            text: text[start..].to_string(),
            term: String::new(),
        });
    }
    out
}

/// The indent of a line, as the bytes themselves — tabs and spaces are not
/// interchangeable here, and comparing the strings is what keeps a nested key
/// out of the match.
fn indent_of(line: &str) -> &str {
    &line[..line.len() - line.trim_start().len()]
}

/// Replace (or add) the `mode:` value under a top-level `backlog:` stanza,
/// changing nothing else in the text — not one comment, not one key order, not
/// one key `MainConfig` does not model, not one line's ending.
///
/// The key search is pinned to the stanza's OWN key depth. A `mode:` sitting
/// deeper belongs to a sub-map drover does not model (P4b is slated to add
/// keys under this very stanza). The struct re-parse cannot tell the two
/// apart, because `parsed.backlog.mode` reads correct either way; the depth
/// pin is what makes the ordinary file SUCCEED. Correctness itself does not
/// rest on it — [`only_backlog_mode_changed`] compares the whole document, so
/// any wrong guess this function makes becomes a refusal, never a corrupted
/// config.
fn splice_backlog_mode(text: &str, mode: &str) -> String {
    let ends_with_newline = text.is_empty() || text.ends_with('\n');
    let mut lines: Vec<Line> = split_lines(text);
    // What to terminate a line we ADD with: whatever this file already uses.
    let nl = lines
        .iter()
        .find(|l| !l.term.is_empty())
        .map(|l| l.term.clone())
        .unwrap_or_else(|| "\n".to_string());

    // A top-level stanza only: column 0, not inside a comment.
    let stanza = lines
        .iter()
        .position(|l| l.text.starts_with("backlog:") || l.text.trim_end() == "backlog:");
    let Some(stanza) = stanza else {
        let mut out = finish(lines, ends_with_newline, &nl);
        if !out.is_empty() && !out.ends_with('\n') {
            out.push_str(&nl);
        }
        out.push_str(&format!("backlog:{nl}  mode: {mode}"));
        if ends_with_newline {
            out.push_str(&nl);
        }
        return out;
    };

    // The stanza's body is the run of indented (or blank) lines after it —
    // plus comments at ANY column. A comment ends no block in YAML, and this
    // file ships as a commented, hand-editable template, so an operator note
    // written flush left sits inside the stanza it annotates. Stopping there
    // would insert a second `mode:` above the real one.
    let mut end = stanza + 1;
    while end < lines.len()
        && (lines[end].text.trim().is_empty()
            || lines[end].text.starts_with([' ', '\t'])
            || lines[end].text.trim_start().starts_with('#'))
    {
        end += 1;
    }
    // The body's own key depth: the shallowest indent any real (non-blank,
    // non-comment) body line sits at. Anything deeper is nested structure.
    let body_indent: String = lines[stanza + 1..end]
        .iter()
        .filter(|l| !l.text.trim().is_empty() && !l.text.trim_start().starts_with('#'))
        .map(|l| indent_of(&l.text))
        .min_by_key(|i| i.len())
        .unwrap_or("  ")
        .to_string();

    for i in stanza + 1..end {
        let line = lines[i].text.clone();
        let trimmed = line.trim_start();
        if trimmed.starts_with('#') || !trimmed.starts_with("mode:") {
            continue;
        }
        // EXACT indent match, not "somewhere in the body": a `mode:` under a
        // sub-map is a different key that happens to share a name.
        if indent_of(&line) != body_indent {
            continue;
        }
        lines[i].text = replace_scalar_value(&line, "mode:", mode);
        return finish(lines, ends_with_newline, &nl);
    }
    // Stanza present, key absent: insert it at the body's own indent.
    lines.insert(
        stanza + 1,
        Line {
            text: format!("{body_indent}mode: {mode}"),
            term: nl.clone(),
        },
    );
    finish(lines, ends_with_newline, &nl)
}

fn finish(mut lines: Vec<Line>, ends_with_newline: bool, nl: &str) -> String {
    if let Some(last) = lines.last_mut() {
        // The file's trailing newline is preserved as it was found: adding one
        // would show up as a changed final line in `git diff`.
        if ends_with_newline {
            if last.term.is_empty() {
                last.term = nl.to_string();
            }
        } else {
            last.term.clear();
        }
    }
    lines
        .into_iter()
        .map(|l| l.text + &l.term)
        .collect::<String>()
}

/// Rewrite `key: <value>` in one line, keeping the line's indent and any
/// trailing `#` comment the operator wrote on it.
fn replace_scalar_value(line: &str, key: &str, value: &str) -> String {
    let at = line.find(key).expect("caller matched the key");
    let (head, rest) = line.split_at(at + key.len());
    match rest.find('#') {
        Some(hash) => format!("{head} {value} {}", &rest[hash..]),
        None => format!("{head} {value}"),
    }
}

/// Temp+rename, so a killed writer leaves either the old config or the new one
/// — never a truncated one. `save` is a plain `fs::write` (truncate in place),
/// which was safe while nothing but `init` wrote this file; `backlog mode
/// --project` makes it a runtime writer with concurrent readers.
fn write_atomic(path: &Path, content: &str) -> Result<()> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| CONFIG_FILE.to_string());
    let tmp = path.with_file_name(format!("{name}.{}.tmp", std::process::id()));
    {
        use std::io::Write;
        let mut file = std::fs::File::create(&tmp)
            .with_context(|| format!("failed to write {}", tmp.display()))?;
        if let Err(e) = file
            .write_all(content.as_bytes())
            .and_then(|()| file.sync_all())
        {
            drop(file);
            let _ = std::fs::remove_file(&tmp);
            return Err(e).with_context(|| format!("failed to write {}", tmp.display()));
        }
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        anyhow::Error::from(e).context(format!("failed to replace {}", path.display()))
    })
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

    /// A hand-edited `drover.yml`: comments the operator wrote, a key
    /// `MainConfig` does not model, and a `backlog.mode` to change.
    const HAND_EDITED: &str = "\
# my project's drover config — do not re-generate
host: herdr
team: dev          # the small team

# steering
backlog:
  # auto is too eager while the migration is in flight
  mode: auto       # flip me back after the cutover

policy:
  stale_after_s: 45
experimental_thing: 7
";

    #[test]
    fn set_backlog_mode_edits_one_line_and_leaves_every_other_byte_alone() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
        std::fs::write(config_path(dir.path()), HAND_EDITED).unwrap();

        set_backlog_mode(dir.path(), "manual").unwrap();
        let after = std::fs::read_to_string(config_path(dir.path())).unwrap();

        // Exactly one line differs, and it is the `mode:` line.
        let before_lines: Vec<&str> = HAND_EDITED.lines().collect();
        let after_lines: Vec<&str> = after.lines().collect();
        assert_eq!(
            before_lines.len(),
            after_lines.len(),
            "no line may be added or removed:\n{after}"
        );
        let changed: Vec<usize> = (0..before_lines.len())
            .filter(|&i| before_lines[i] != after_lines[i])
            .collect();
        assert_eq!(changed.len(), 1, "exactly one line changes:\n{after}");
        let line = after_lines[changed[0]];
        assert!(line.contains("mode: manual"), "{line}");
        // The operator's inline comment on that very line survives too.
        assert!(line.contains("flip me back after the cutover"), "{line}");

        // Every comment and the unmodelled key are still there byte-for-byte.
        for kept in [
            "# my project's drover config — do not re-generate",
            "team: dev          # the small team",
            "# steering",
            "  # auto is too eager while the migration is in flight",
            "experimental_thing: 7",
            "  stale_after_s: 45",
        ] {
            assert!(after.contains(kept), "lost {kept:?}:\n{after}");
        }
        assert_eq!(load(dir.path()).backlog.mode, "manual");
        assert_eq!(declared_backlog_mode(dir.path()).as_deref(), Some("manual"));
    }

    #[test]
    fn set_backlog_mode_auto_still_writes_a_declaration() {
        // The write must not go through `MainConfig`'s serializer: `auto` is
        // the built-in default and `skip_serializing_if` would drop the stanza
        // entirely, so the command would print success having written nothing.
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
        std::fs::write(config_path(dir.path()), "host: herdr\nteam: dev\n").unwrap();

        set_backlog_mode(dir.path(), "auto").unwrap();
        let after = std::fs::read_to_string(config_path(dir.path())).unwrap();
        assert!(after.starts_with("host: herdr\nteam: dev\n"), "{after}");
        assert_eq!(
            declared_backlog_mode(dir.path()).as_deref(),
            Some("auto"),
            "the project tier must actually have spoken:\n{after}"
        );

        // …and setting it again is idempotent rather than appending a second
        // stanza (which would make the file unparseable).
        set_backlog_mode(dir.path(), "auto").unwrap();
        assert_eq!(
            std::fs::read_to_string(config_path(dir.path())).unwrap(),
            after
        );
    }

    #[test]
    fn set_backlog_mode_creates_the_starter_config_when_none_exists() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
        set_backlog_mode(dir.path(), "manual").unwrap();
        let after = std::fs::read_to_string(config_path(dir.path())).unwrap();
        assert!(after.starts_with("# drover main config."), "{after}");
        assert_eq!(declared_backlog_mode(dir.path()).as_deref(), Some("manual"));
    }

    /// A stanza whose body carries an unmodelled SUB-MAP with its own `mode:`
    /// key, sitting AHEAD of the stanza's real `mode:`. `MainConfig` does not
    /// model `backlog.gate`, so nothing but the text itself protects it.
    const NESTED_SUBMAP: &str = "\
host: herdr
backlog:
  # P4b knobs I pre-seeded by hand
  gate:
    mode: review-required
  mode: auto

policy:
  stale_after_s: 45
";

    #[test]
    fn set_backlog_mode_never_edits_a_mode_key_nested_under_the_stanza() {
        // Both arms matter, and they fail differently. When the requested mode
        // EQUALS the stanza's current one the post-splice re-parse cannot see
        // the damage (`parsed.backlog.mode` is the requested value either
        // way), so a nested-key rewrite lands on disk reporting success.
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
        std::fs::write(config_path(dir.path()), NESTED_SUBMAP).unwrap();

        set_backlog_mode(dir.path(), "auto").unwrap();
        assert_eq!(
            std::fs::read_to_string(config_path(dir.path())).unwrap(),
            NESTED_SUBMAP,
            // Scoped to THIS fixture, whose `mode: auto` line carries no
            // trailing comment. Re-asserting the declared mode is not
            // byte-identical in general: `replace_scalar_value` re-emits the
            // line with a single space before any `#`, so `HAND_EDITED`'s
            // `mode: auto       # flip me back` loses its alignment. What must
            // hold everywhere is the sentence below it — no line but the
            // stanza's own may move.
            "re-asserting the mode must not rewrite the nested sub-map's key"
        );

        // …and when it differs, the line that moves is the stanza's own.
        set_backlog_mode(dir.path(), "manual").unwrap();
        let after = std::fs::read_to_string(config_path(dir.path())).unwrap();
        assert_eq!(
            after,
            NESTED_SUBMAP.replace("  mode: auto", "  mode: manual"),
            "only the stanza's own key may move:\n{after}"
        );
        assert!(
            after.contains("    mode: review-required"),
            "the nested sub-map's mode is not drover's to touch:\n{after}"
        );
        assert_eq!(load(dir.path()).backlog.mode, "manual");
    }

    #[test]
    fn set_backlog_mode_preserves_crlf_and_a_missing_trailing_newline() {
        // The splice round-trips the file through a line iterator. If it
        // rejoins with a bare `\n`, a CRLF checkout has EVERY line's bytes
        // rewritten by a command that reported setting one field — `git diff`
        // then shows the whole config as changed.
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
        let crlf = HAND_EDITED.replace('\n', "\r\n");
        std::fs::write(config_path(dir.path()), &crlf).unwrap();

        set_backlog_mode(dir.path(), "manual").unwrap();
        let after = std::fs::read_to_string(config_path(dir.path())).unwrap();

        // Byte-for-byte identical outside the single edited line.
        let expected: String = crlf
            .split_inclusive('\n')
            .map(|l| {
                if l.trim_start().starts_with("mode:") {
                    "  mode: manual # flip me back after the cutover\r\n".to_string()
                } else {
                    l.to_string()
                }
            })
            .collect();
        assert_eq!(after, expected, "CRLF must survive the edit");
        assert_eq!(
            after.matches('\r').count(),
            crlf.matches('\r').count(),
            "not one CR may be dropped"
        );

        // A file with no trailing newline must not grow one.
        let bare = dir.path().join("bare");
        std::fs::create_dir_all(bare.join(".drover")).unwrap();
        let no_eol = "host: herdr\r\nbacklog:\r\n  mode: auto";
        std::fs::write(config_path(&bare), no_eol).unwrap();
        set_backlog_mode(&bare, "manual").unwrap();
        assert_eq!(
            std::fs::read_to_string(config_path(&bare)).unwrap(),
            "host: herdr\r\nbacklog:\r\n  mode: manual"
        );
    }

    /// A `backlog:` line at column 0 that is not a key at all — it is a line
    /// INSIDE another key's multi-line quoted scalar. Valid YAML; `motd` is a
    /// key `MainConfig` does not model, which is exactly what the textual
    /// splice exists to protect.
    const BACKLOG_INSIDE_A_SCALAR: &str = "\
host: herdr
motd: \"note
backlog:
  mode: 'auto'
\"
backlog:
  mode: auto
team: dev
";

    #[test]
    fn set_backlog_mode_refuses_when_the_splice_moved_anything_but_the_mode() {
        // The line scanner takes the FIRST column-0 `backlog:` line, which here
        // sits inside `motd`'s value, so it rewrites the operator's string. The
        // old guard (`parsed.backlog.mode == mode`) passed anyway: the real
        // stanza already said `auto`, so it was satisfied for the wrong reason.
        // Only a whole-document comparison can see this, and it sees every
        // other shape of the same mistake with it.
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
        std::fs::write(config_path(dir.path()), BACKLOG_INSIDE_A_SCALAR).unwrap();

        let err = set_backlog_mode(dir.path(), "auto").unwrap_err();
        assert!(format!("{err:#}").contains("by hand"), "{err:#}");
        assert_eq!(
            std::fs::read_to_string(config_path(dir.path())).unwrap(),
            BACKLOG_INSIDE_A_SCALAR,
            "an unmodelled key's value is not drover's to rewrite"
        );

        // The same file, asked for the OTHER mode, must also refuse rather than
        // half-land: the intended stanza is never reached either way.
        let err = set_backlog_mode(dir.path(), "manual").unwrap_err();
        assert!(format!("{err:#}").contains("by hand"), "{err:#}");
        assert_eq!(
            std::fs::read_to_string(config_path(dir.path())).unwrap(),
            BACKLOG_INSIDE_A_SCALAR
        );
    }

    /// `drover init` ships this file as a commented, hand-editable template, so
    /// an operator note at column 0 inside the stanza is an ordinary thing to
    /// find — and it is still part of the stanza's body.
    const COLUMN_ZERO_COMMENT: &str = "\
host: herdr
backlog:
# operator note at column 0
  mode: auto
team: dev
";

    #[test]
    fn set_backlog_mode_reads_past_a_column_zero_comment_inside_the_stanza() {
        // A comment ends no block in YAML, so the body scan must not stop at
        // one. Stopping inserted a second `mode:` above the real one and the
        // duplicate-key re-parse then refused the whole command — fail-safe,
        // but the feature simply did not work on a legal file.
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
        std::fs::write(config_path(dir.path()), COLUMN_ZERO_COMMENT).unwrap();

        set_backlog_mode(dir.path(), "manual").unwrap();
        let after = std::fs::read_to_string(config_path(dir.path())).unwrap();
        assert_eq!(
            after,
            COLUMN_ZERO_COMMENT.replace("mode: auto", "mode: manual"),
            "only the stanza's own key may move:\n{after}"
        );
        assert_eq!(declared_backlog_mode(dir.path()).as_deref(), Some("manual"));
    }

    #[test]
    fn set_backlog_mode_refuses_a_config_it_cannot_parse() {
        // `load` is infallible — it answers a broken file with the DEFAULTS.
        // A read-modify-write built on it would therefore replace the
        // operator's whole configuration with drover's defaults while claiming
        // to have set one field. Refuse instead.
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
        let broken = "host: herdr\ngit:\n  isolation: auto\n isolation: off\n";
        std::fs::write(config_path(dir.path()), broken).unwrap();

        let err = set_backlog_mode(dir.path(), "manual").unwrap_err();
        let text = format!("{err:#}");
        assert!(text.contains("drover.yml"), "{text}");
        assert!(
            text.contains("refusing to overwrite"),
            "the error must say the file was left alone: {text}"
        );
        assert_eq!(
            std::fs::read_to_string(config_path(dir.path())).unwrap(),
            broken,
            "a config drover cannot parse must survive untouched"
        );
    }

    #[test]
    fn set_backlog_mode_names_a_byte_order_mark_as_the_cause() {
        // Left to serde_yaml, a BOM reports "more than one document is not
        // supported" — a cause the operator cannot act on, about a second
        // document their file does not contain.
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
        let bom = format!("\u{feff}{HAND_EDITED}");
        std::fs::write(config_path(dir.path()), &bom).unwrap();

        let err = set_backlog_mode(dir.path(), "manual").unwrap_err();
        let text = format!("{err:#}");
        assert!(text.contains("byte-order mark"), "{text}");
        assert!(
            !text.contains("more than one document"),
            "the misleading cause must not survive: {text}"
        );
        assert_eq!(
            std::fs::read_to_string(config_path(dir.path())).unwrap(),
            bom,
            "the file must be left alone"
        );
    }

    #[test]
    fn set_backlog_mode_refuses_rather_than_write_a_file_it_could_not_verify() {
        // A flow-style stanza is valid YAML that the line splice cannot edit.
        // The post-splice re-parse catches it, so the operator gets a refusal
        // instead of a corrupted config.
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
        let flow = "host: herdr\nbacklog: { }\n";
        std::fs::write(config_path(dir.path()), flow).unwrap();
        let err = set_backlog_mode(dir.path(), "manual").unwrap_err();
        assert!(format!("{err:#}").contains("by hand"), "{err:#}");
        assert_eq!(
            std::fs::read_to_string(config_path(dir.path())).unwrap(),
            flow
        );
    }
}
