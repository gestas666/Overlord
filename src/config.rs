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
    /// How long a blocking `drover ask` waits before falling back to its
    /// `--default` (E2E-01-8). Overridable per call with `--timeout`.
    ///
    /// The asker is stopped for this long, and the asker is usually the
    /// orchestrator — so this is not "how long should a human get", it is "how
    /// long may the herd starve". 300 s matches `stale_after_s`, which is the
    /// other place a number stands for *how long silence is still normal*, and
    /// it bounds the damage: the live run's operator answered in 4m30s, so a
    /// present operator lands inside it and an absent one costs five minutes,
    /// not the four hours E2E-01 actually cost.
    pub ask_timeout_s: u64,
    /// A hard wall-clock ceiling on one herd run, in seconds. `None` (the
    /// default) means no ceiling. Armed at `drover up`, which stamps the
    /// resulting absolute deadline; `up --deadline <duration>` overrides it for
    /// one run, and `--deadline 0` disarms it.
    ///
    /// **This is a spend limit, and it is here because a spend limit that lives
    /// in a person's attention is not a limit.** E2E-01 agreed a 45-minute
    /// ceiling and ran ~5 hours (`23:27:06` → `04:42:13`): a blocking question
    /// went unanswered, the operator was asleep, and four agents kept running
    /// against it. Nothing in the system was wrong — nothing in the system was
    /// watching the clock, because the clock was the human's job.
    ///
    /// Off by default because a ceiling that fires on someone who did not ask
    /// for one destroys work, and because the safe default for a supervisor is
    /// to supervise, not to kill. Turning it on is the operator saying "stop
    /// this even if I am not here to say so".
    /// Absent from a written config when unset, rather than `max_runtime_s:
    /// null`. The header tells the operator to ADD this line; emitting a null
    /// one made that instruction produce a DUPLICATE key, which `serde_yaml`
    /// rejects — and `load` swallows a parse error into `unwrap_or_default()`,
    /// so the ceiling would be unarmed AND every other tuned policy value
    /// silently reset, with no output at all. Found by review.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_runtime_s: Option<u64>,
}

impl Default for PolicyConfig {
    /// Defaults tuned against a measured live run, not guessed.
    ///
    /// The first real 4-agent session (E2E-01, a 4-hour Pong build) produced
    /// **61 nudge events in a 682-row chronicle — 9% of the entire event log was
    /// the supervisor poking agents that were working.** worker-1 alone was
    /// nudged 31 times. The clearest instance, from the chronicle:
    ///
    /// ```text
    /// 23:57:04  send   worker-1 → orchestrator: Confirming the trap and adding a refinement...
    /// 23:57:29  broadcast orchestrator → @all: REFINEMENT — worker-1 measured the headless throttl...
    /// 23:59:06  send   drover → worker-1: You have been silent for 2m. Run `drover receive worker-1` now...
    /// ```
    ///
    /// worker-1 had demonstrably been alive 2 minutes earlier, and the whole
    /// herd was acting on its measurement. `last_seen` only advances when an
    /// agent touches the drover CLI, so an agent that is *working* — running a
    /// test suite, editing a file, thinking — is indistinguishable from one that
    /// has died. At 120 s that is not an edge case, it is the normal case.
    ///
    /// The cost is not just noise: every nudge is a message delivered into an
    /// agent's context (tokens), and `max_nudges_before_restart` meant working
    /// agents were being queued for respawn.
    ///
    /// So the staleness window is the time an agent may legitimately spend
    /// heads-down, not the time a human is willing to wait. 300 s covers a test
    /// run or a multi-file edit. `nudge_cooldown_s` rises with it so a stale
    /// agent is not re-poked three times inside one window.
    ///
    /// ⚠ **What this costs, stated plainly.** A genuinely dead agent is caught
    /// LATER — and by exactly the same amount. There is no independent
    /// pane-death detector: the only runtime `PaneHost::is_alive` probe on the
    /// tick path sits INSIDE `for agent in store.stale_agents(stale_after_ms)`
    /// (`herd.rs:Herder::tick`), so an agent is not even considered for respawn
    /// until this window has already elapsed. Respawn then additionally needs
    /// `max_nudges_before_restart` nudges at `nudge_cooldown_s` apart, so the
    /// floor moves from `120 + 2×90` ≈ 300 s to `300 + 2×300` ≈ 900 s.
    ///
    /// That trade is deliberate — E2E-01-10 measured 61 nudges in a 682-row
    /// chronicle against ZERO agents that were actually dead — but it is a
    /// trade, not a free win. An earlier version of this comment claimed a dead
    /// pane was "detected directly, not by this timer"; it is not, and nothing
    /// in the suite would have caught the claim. If 900 s is too slow, the fix
    /// is to hoist the `pane_known && !pane_alive` probe out of the staleness
    /// loop into an unconditional per-tick sweep — not to shrink this window
    /// back onto working agents.
    fn default() -> Self {
        Self {
            stale_after_s: 300,
            nudge_cooldown_s: 300,
            max_nudges_before_restart: 2,
            restart_cooldown_s: 300,
            loop_break_after: 2,
            momentum_cooldown_s: 300,
            ask_timeout_s: 300,
            max_runtime_s: None,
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
    let content = std::fs::read_to_string(config_path(workspace)).ok()?;
    declared_backlog_mode_in(&content)
}

/// The same question asked of config TEXT the caller already holds.
/// [`set_backlog_mode`] has the bytes in hand and must not re-read the file
/// between its own parse and its own write, but the answer it needs is
/// literally this one — so there is still exactly one implementation of "did
/// the project tier speak, and with what" (BACK-N07).
fn declared_backlog_mode_in(text: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct ModeProbe {
        mode: Option<String>,
    }
    #[derive(Deserialize)]
    struct ConfigProbe {
        backlog: Option<ModeProbe>,
    }
    let probe: ConfigProbe = serde_yaml::from_str(text).ok()?;
    let mode = probe.backlog?.mode?;
    BACKLOG_MODES.contains(&mode.as_str()).then_some(mode)
}

/// The dispatch (ready→agent assignment) steering modes drover ships — a
/// SEPARATE axis from `BACKLOG_MODES` (DISP-F02, decision 1). `gated` lives
/// here and nowhere in the backlog list: the two transitions are orthogonal,
/// so "auto-feed backlog + gated dispatch" is an honest combination.
pub const DISPATCH_MODES: [&str; 3] = ["auto", "gated", "manual"];

/// Did `.drover/drover.yml` actually DECLARE a usable dispatch mode? A
/// byte-for-byte mirror of [`declared_backlog_mode`]: `load` fills defaults so
/// the struct alone cannot tell "the file says auto" from "nobody spoke", and
/// `dispatch status` (DISP-F09) has to name the tier it resolved from.
///
/// A declared-but-unshipped value returns `None`, so this reader and
/// `herd::resolve_dispatch_mode` can never disagree about whether the project
/// tier spoke — the same one-answer-one-place discipline as backlog.
pub fn declared_dispatch_mode(workspace: &Path) -> Option<String> {
    let content = std::fs::read_to_string(config_path(workspace)).ok()?;
    declared_dispatch_mode_in(&content)
}

/// The same question asked of config TEXT the caller already holds — mirrors
/// [`declared_backlog_mode_in`]. The probe deserializes ONLY the `dispatch`
/// stanza (serde ignores the surrounding keys), so it is wholly independent
/// of the `backlog` block and of any future `MainConfig` field.
fn declared_dispatch_mode_in(text: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct ModeProbe {
        mode: Option<String>,
    }
    #[derive(Deserialize)]
    struct ConfigProbe {
        dispatch: Option<ModeProbe>,
    }
    let probe: ConfigProbe = serde_yaml::from_str(text).ok()?;
    let mode = probe.dispatch?.mode?;
    DISPATCH_MODES.contains(&mode.as_str()).then_some(mode)
}

/// What [`set_backlog_mode`] did to `.drover/drover.yml`. The caller prints a
/// different sentence for each, because they are different facts about the
/// operator's file and only one of them touched it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeWrite {
    /// The stanza was added, or its value changed. The file was rewritten.
    Wrote,
    /// The project tier ALREADY declared the requested mode, so the intended
    /// edit was nil and nothing was written — see [`set_backlog_mode`].
    AlreadyDeclared,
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
///    textual and surgical: one line is rewritten — the stanza's OWN `mode:`
///    key, not a `mode:` nested under it — keeping its trailing comment and its
///    line ending, and the result is checked against the original as a whole
///    document ([`only_backlog_mode_changed`], total over everything YAML
///    models) before anything is written.
/// 3. `MainConfig::backlog` is `skip_serializing_if = "BacklogConfig::is_default"`,
///    so a serializer round trip cannot express `mode: auto` at all — it would
///    silently DELETE an existing stanza. A textual splice is immune.
///
/// A request for the mode the project tier ALREADY declares writes nothing at
/// all (`ModeWrite::AlreadyDeclared`). The intended edit is nil, so the only
/// honest thing to do with the file is leave it: re-splicing an unchanged value
/// still re-emits that line, which normalises whatever the operator wrote there
/// (`mode: auto       # aligned` becomes `mode: auto # aligned`), and it is the
/// one arm in which a mis-located splice could satisfy both halves of the guard
/// — the whole document compares equal on anything YAML does not model, and the
/// stanza already holds the requested value. Skipping it makes that arm
/// byte-identical by construction rather than by careful formatting.
///
/// DECLARED, not resolved. A workspace whose effective mode comes from the
/// `meta` run override or from the built-in default has said nothing at the
/// project tier, and `--project` must still write the stanza there — that is
/// the entire point of the flag ([`declared_backlog_mode`] answers the
/// narrower question, and a declared-but-unshipped `mode: gated` counts as not
/// having spoken, so it is overwritten rather than skipped).
///
/// The write is temp+rename (`.drover/drover.yml` has concurrent readers:
/// [`load`] runs on every `Herder` tick), matching `backlog::save`.
pub fn set_backlog_mode(workspace: &Path, mode: &str) -> Result<ModeWrite> {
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

    // Nothing to do — and doing nothing is the whole point. See the doc above:
    // the no-op arm is the only one where a wrongly-placed splice can pass both
    // halves of the guard, and it is also the arm where the operator's own
    // formatting has the most to lose and nothing to gain.
    if declared_backlog_mode_in(&original).as_deref() == Some(mode) {
        return Ok(ModeWrite::AlreadyDeclared);
    }

    // Deliberately NO `if updated == original { return Ok(()) }` shortcut here.
    // Now that the genuine no-op is answered above, text that comes back
    // unchanged means the splice did not land the edit — a decoy line rewritten
    // to the bytes it already had. That must reach the guard and be refused,
    // not reported as success.
    let updated = splice_backlog_mode(&original, mode);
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
    write_atomic(&path, &updated)?;
    Ok(ModeWrite::Wrote)
}

/// The splice's guard, and the reason the line scanner is allowed to be
/// approximate: both texts are parsed as whole YAML documents and required to
/// be identical everywhere except the one path being set. A line-oriented
/// scanner cannot know which column-0 `backlog:` is a key — one can sit inside
/// another key's multi-line scalar — so a wrong guess is not prevented here, it
/// is *caught*, by construction rather than by anticipating the shape. If
/// anything but `backlog.mode` moved, the caller refuses and the file is left
/// exactly as the operator wrote it.
///
/// It is total over everything `serde_yaml::Value` MODELS: no key, value, order
/// or key `MainConfig` does not model can move undetected. It is not total over
/// the text. Comments and non-semantic whitespace are outside the value model —
/// two documents differing only in a comment, or in whitespace YAML folds away,
/// compare equal here and always will. What protects those is elsewhere: the
/// splice rewrites exactly one line, [`set_backlog_mode`] declines to rewrite
/// any line when the requested mode is the one already declared, and
/// `replace_scalar_value` keeps the edited line's indent and trailing comment.
/// Text-level totality would need a round-trip-preserving YAML parser, which
/// BACK-N08 (no new dependencies) forbids.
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
    // Not redundant with the comparison below: a splice that rewrote a DECOY
    // line the value model cannot see (trailing whitespace inside another key's
    // multi-line scalar, which YAML folds away) leaves the two documents equal
    // while the real stanza still holds the OTHER mode. This conjunct is the
    // only thing that refuses it — see
    // `set_backlog_mode_refuses_a_splice_that_missed_the_stanza_it_aimed_at`.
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

/// Replace (or add) the `mode:` value under a top-level `backlog:` stanza.
/// EXACTLY ONE line of the text is rewritten (or one inserted), keeping its
/// indent, its trailing comment and its own line ending; every other line is
/// copied through byte-for-byte, so no key order, no comment on another line
/// and no key `MainConfig` does not model can move.
///
/// That is a claim about how many lines move, not a proof that the right one
/// moved. [`only_backlog_mode_changed`] is what checks *which* — and it checks
/// it over the YAML value model, so it can see any key, value or ordering that
/// shifted, but not a comment or a run of whitespace YAML folds away. The one
/// line this function rewrites is therefore the one place a comment or an
/// alignment can be disturbed; when that line is the stanza's own `mode:` line
/// it is the intended edit, and [`set_backlog_mode`] does not call this at all
/// when the requested mode is the one already declared.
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
# `policy.max_runtime_s` is a HARD spend ceiling: the supervisor stops the herd
# when it is reached, whether or not anyone is watching. Off unless you set it.
# Add it under `policy:` (e.g. `max_runtime_s: 2700` for 45 minutes), or pass
# `drover up --deadline 45m` for one run.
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

        // `auto` is also the EFFECTIVE mode of this file already (nobody
        // declared anything, so the built-in default applies). The no-op
        // short-circuit must not fire on that: the project tier has not
        // spoken, and making it speak is what `--project` is for.
        assert_eq!(
            set_backlog_mode(dir.path(), "auto").unwrap(),
            ModeWrite::Wrote
        );
        let after = std::fs::read_to_string(config_path(dir.path())).unwrap();
        assert!(after.starts_with("host: herdr\nteam: dev\n"), "{after}");
        assert_eq!(
            declared_backlog_mode(dir.path()).as_deref(),
            Some("auto"),
            "the project tier must actually have spoken:\n{after}"
        );

        // …and setting it again writes nothing at all, rather than appending a
        // second stanza (which would make the file unparseable) or re-emitting
        // the line it already agrees with.
        assert_eq!(
            set_backlog_mode(dir.path(), "auto").unwrap(),
            ModeWrite::AlreadyDeclared
        );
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
        // Both arms matter. The requested mode EQUALS the stanza's current one
        // here, which the splice never even sees now — `set_backlog_mode`
        // answers a request for the declared mode by writing nothing (the arm
        // where a nested-key rewrite used to land on disk reporting success,
        // because `parsed.backlog.mode` read correct either way).
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
        std::fs::write(config_path(dir.path()), NESTED_SUBMAP).unwrap();

        assert_eq!(
            set_backlog_mode(dir.path(), "auto").unwrap(),
            ModeWrite::AlreadyDeclared
        );
        assert_eq!(
            std::fs::read_to_string(config_path(dir.path())).unwrap(),
            NESTED_SUBMAP,
            "re-asserting the mode must not rewrite the nested sub-map's key"
        );
        // The depth pin itself, exercised where the no-op arm no longer can:
        // asked to splice `auto` into this text, the function must still pick
        // the stanza's own line and produce the text unchanged, not rewrite
        // `gate.mode`.
        assert_eq!(splice_backlog_mode(NESTED_SUBMAP, "auto"), NESTED_SUBMAP);

        // …and when it differs, the line that moves is the stanza's own.
        assert_eq!(
            set_backlog_mode(dir.path(), "manual").unwrap(),
            ModeWrite::Wrote
        );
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

        // Asked for the mode this file already declares, the splice is never
        // reached at all: nothing is written and the file cannot be disturbed.
        assert_eq!(
            set_backlog_mode(dir.path(), "auto").unwrap(),
            ModeWrite::AlreadyDeclared
        );
        assert_eq!(
            std::fs::read_to_string(config_path(dir.path())).unwrap(),
            BACKLOG_INSIDE_A_SCALAR,
            "an unmodelled key's value is not drover's to rewrite"
        );
        // …and the guard still refuses that splice on its own terms, which is
        // what protects every shape the short-circuit does NOT cover.
        assert!(!only_backlog_mode_changed(
            BACKLOG_INSIDE_A_SCALAR,
            &splice_backlog_mode(BACKLOG_INSIDE_A_SCALAR, "auto"),
            "auto"
        ));

        // The same file, asked for the OTHER mode, must refuse rather than
        // half-land: the intended stanza is never reached either way.
        let err = set_backlog_mode(dir.path(), "manual").unwrap_err();
        assert!(format!("{err:#}").contains("by hand"), "{err:#}");
        assert_eq!(
            std::fs::read_to_string(config_path(dir.path())).unwrap(),
            BACKLOG_INSIDE_A_SCALAR
        );
    }

    /// The same decoy, one shape further out: the line the splice rewrites
    /// differs from its original only in TRAILING WHITESPACE, and it sits
    /// inside a multi-line quoted scalar where YAML folds that whitespace away.
    /// The two documents therefore compare EQUAL as values — the whole-document
    /// guard is total over what YAML models, and this difference is not in it.
    /// The real stanza holds the other mode, which is the only trace left.
    /// Written with escapes rather than as a block literal because the three
    /// spaces after `auto` ARE the fixture — a source-formatting pass that
    /// trimmed them would quietly retire the test.
    const DECOY_TRAILING_WS: &str = "host: herdr\nmotd: \"note\nbacklog:\n  mode: auto   \n\"\n\
                                     backlog:\n  mode: manual\nteam: dev\n";

    #[test]
    fn set_backlog_mode_refuses_a_splice_that_missed_the_stanza_it_aimed_at() {
        // `only_backlog_mode_changed`'s `landed` conjunct is the whole defence
        // here: erase-and-compare sees nothing (the folded scalar is
        // unchanged), so if `landed` is dropped this write lands — stripping
        // whitespace from inside an unmodelled key's string while leaving
        // `backlog.mode` on `manual` and reporting that it set `auto`.
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
        std::fs::write(config_path(dir.path()), DECOY_TRAILING_WS).unwrap();

        // The premise, asserted rather than assumed: the splice really does
        // move a byte, and the value model really cannot see it.
        let spliced = splice_backlog_mode(DECOY_TRAILING_WS, "auto");
        assert_ne!(
            spliced, DECOY_TRAILING_WS,
            "the splice must have moved a byte"
        );
        assert_eq!(
            without_backlog_mode(serde_yaml::from_str(DECOY_TRAILING_WS).unwrap()),
            without_backlog_mode(serde_yaml::from_str(&spliced).unwrap()),
            "the folded scalar must be invisible to the value comparison"
        );

        let err = set_backlog_mode(dir.path(), "auto").unwrap_err();
        assert!(format!("{err:#}").contains("by hand"), "{err:#}");
        assert_eq!(
            std::fs::read_to_string(config_path(dir.path())).unwrap(),
            DECOY_TRAILING_WS,
            "a splice that never reached the stanza must not reach the disk"
        );
        assert_eq!(
            declared_backlog_mode(dir.path()).as_deref(),
            Some("manual"),
            "the declared mode must be untouched by a refused write"
        );
    }

    #[test]
    fn set_backlog_mode_writes_nothing_when_the_file_already_declares_the_mode() {
        // The intended edit is nil, so the file must be byte-identical — not
        // "semantically equal". Re-splicing an unchanged value re-emits the
        // line through `replace_scalar_value`, which normalises the operator's
        // alignment to a single space before the `#`; that is a diff in their
        // config produced by a command that changed nothing.
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
        let aligned = "host: herdr\nbacklog:\n  mode: auto   # aligned\n";
        std::fs::write(config_path(dir.path()), aligned).unwrap();

        assert_eq!(
            set_backlog_mode(dir.path(), "auto").unwrap(),
            ModeWrite::AlreadyDeclared
        );
        assert_eq!(
            std::fs::read_to_string(config_path(dir.path())).unwrap(),
            aligned,
            "a no-op edit must leave every byte, including the alignment"
        );

        // The same holds for the module's own hand-edited fixture, whose
        // `mode:` line carries a comment the operator aligned by hand.
        let dir2 = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir2.path().join(".drover")).unwrap();
        std::fs::write(config_path(dir2.path()), HAND_EDITED).unwrap();
        assert_eq!(
            set_backlog_mode(dir2.path(), "auto").unwrap(),
            ModeWrite::AlreadyDeclared
        );
        assert_eq!(
            std::fs::read_to_string(config_path(dir2.path())).unwrap(),
            HAND_EDITED,
            "the operator's alignment survives a no-op"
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

#[cfg(test)]
mod dispatch_config_tests {
    use super::*;

    #[test]
    fn dispatch_modes_are_the_three_shipped_words() {
        // The gated arm is dispatch-only; backlog never grew it (BACKLOG_MODES
        // stays two-valued). Locking the array guards that split.
        assert_eq!(DISPATCH_MODES, ["auto", "gated", "manual"]);
    }

    #[test]
    fn declared_dispatch_mode_reports_only_what_the_file_actually_says() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".drover")).unwrap();

        // No file at all — nobody declared anything.
        assert_eq!(declared_dispatch_mode(dir.path()), None);

        // A file with no dispatch stanza — still nobody declared anything.
        std::fs::write(config_path(dir.path()), "host: herdr\nteam: dev\n").unwrap();
        assert_eq!(declared_dispatch_mode(dir.path()), None);

        // Every shipped value is honoured.
        std::fs::write(config_path(dir.path()), "dispatch:\n  mode: gated\n").unwrap();
        assert_eq!(declared_dispatch_mode(dir.path()).as_deref(), Some("gated"));
        std::fs::write(config_path(dir.path()), "dispatch:\n  mode: manual\n").unwrap();
        assert_eq!(
            declared_dispatch_mode(dir.path()).as_deref(),
            Some("manual")
        );

        // A value drover does not ship is NOT a tier: it must fall through
        // exactly as resolve_dispatch_mode does, so "which tier spoke" and
        // "what mode is it" can never disagree.
        std::fs::write(config_path(dir.path()), "dispatch:\n  mode: turbo\n").unwrap();
        assert_eq!(declared_dispatch_mode(dir.path()), None);

        // A malformed stanza (scalar where a map is expected) is not a tier.
        std::fs::write(config_path(dir.path()), "dispatch: manual\n").unwrap();
        assert_eq!(declared_dispatch_mode(dir.path()), None);
    }

    #[test]
    fn dispatch_and_backlog_declarations_do_not_bleed_into_each_other() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".drover")).unwrap();

        // Only a backlog stanza → dispatch stays silent.
        std::fs::write(config_path(dir.path()), "backlog:\n  mode: manual\n").unwrap();
        assert_eq!(declared_backlog_mode(dir.path()).as_deref(), Some("manual"));
        assert_eq!(declared_dispatch_mode(dir.path()), None);

        // Only a dispatch stanza → backlog stays silent. `gated` is a valid
        // dispatch mode but NOT a backlog one, so this also proves the two
        // validators key off their own arrays.
        std::fs::write(config_path(dir.path()), "dispatch:\n  mode: gated\n").unwrap();
        assert_eq!(declared_dispatch_mode(dir.path()).as_deref(), Some("gated"));
        assert_eq!(declared_backlog_mode(dir.path()), None);

        // Both stanzas, distinct values → each reads its own.
        std::fs::write(
            config_path(dir.path()),
            "backlog:\n  mode: manual\ndispatch:\n  mode: gated\n",
        )
        .unwrap();
        assert_eq!(declared_backlog_mode(dir.path()).as_deref(), Some("manual"));
        assert_eq!(declared_dispatch_mode(dir.path()).as_deref(), Some("gated"));
    }
}

/// The spend ceiling's config surface — specifically, that following the
/// header's own instruction cannot break the file.
#[cfg(test)]
mod ceiling_config_tests {
    use super::*;

    fn tmp_ws() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
        dir
    }

    /// The header tells the operator to ADD `max_runtime_s:` under `policy:`.
    /// If `save` also emitted a `max_runtime_s: null` line, doing exactly that
    /// would produce a DUPLICATE key — which `serde_yaml` rejects, and which
    /// `load` swallows into `unwrap_or_default()`. The ceiling would be
    /// unarmed, every other tuned policy value would silently revert, and
    /// nothing would be printed. Found by review, not by the gate.
    #[test]
    fn a_written_config_omits_the_ceiling_so_the_headers_instruction_is_safe() {
        let ws = tmp_ws();
        write_default_if_missing(ws.path()).unwrap();
        let text = std::fs::read_to_string(config_path(ws.path())).unwrap();
        assert!(
            text.contains("# Add it under `policy:`"),
            "the instruction this test exists to protect is gone: {text}"
        );
        // The header PROSE names the key on purpose; it is the YAML BODY that
        // must not already declare it.
        let body: String = text
            .lines()
            .skip_while(|l| l.starts_with('#'))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !body.contains("max_runtime_s"),
            "a written config must not already carry the key the header tells \
             the operator to add — that is a duplicate-key trap:\n{body}"
        );
    }

    /// And following the instruction actually arms a ceiling.
    #[test]
    fn adding_the_line_by_hand_parses_and_arms() {
        let ws = tmp_ws();
        write_default_if_missing(ws.path()).unwrap();
        let path = config_path(ws.path());
        let text = std::fs::read_to_string(&path).unwrap();
        let edited = text.replace(
            "  ask_timeout_s: 300",
            "  ask_timeout_s: 300\n  max_runtime_s: 2700",
        );
        assert_ne!(edited, text, "anchor moved — update this test");
        std::fs::write(&path, edited).unwrap();

        let cfg = load(ws.path());
        assert_eq!(cfg.policy.max_runtime_s, Some(2700));
        // and nothing else silently reverted to defaults on the way through
        assert_eq!(cfg.policy.ask_timeout_s, 300);
        assert_eq!(cfg.host, "herdr");
    }
}
