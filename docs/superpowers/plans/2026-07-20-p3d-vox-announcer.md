# P3d — VOX Announcer & Persona Polish Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Give drover-gui a sparse spoken announcer — VOX — that says only high-signal things out loud through the operator's central `agent-voice` CLI, with a chrome strip showing what it said and an auditable log of what it suppressed.

**Architecture:** A pure Rust state machine (`announcer.rs`) observes the existing `snapshot`/`events` pipeline through the already-present `EventSink` seam, decides eligibility (alert onset + a tight feed-kind allow-list), composes the utterance from DTO fields only, and shells out to `agent-voice say` on the blocking pool. The webview receives an `announce` IPC event and renders state + log — it composes no text and plays no audio. **`watcher.rs` is not modified**: the announcer hooks into `TauriSink` in `main.rs`, which already receives both the `ArenaDto` and the `FeedItemDto` batch.

**Tech Stack:** Rust (Tauri v2, `serde`, `std::process::Command`), React 18 + TypeScript + zustand, Vitest + Testing Library, `agent-voice` CLI (external, not vendored).

**Spec:** `docs/superpowers/specs/2026-07-20-p3d-vox-announcer-design.md`
**Visual source of truth:** `gui/design/vox-strip.html` (Albert-approved). Port class names and CSS verbatim; the spec is authoritative on behaviour.

## Global Constraints

- **Version → v0.8.0.** All four version sites bump together at the end (Task 17).
- **Requirement prefix `VOX-`** (F## functional / N## non-functional). Reference the ID in test names and commit bodies.
- **No voice assets in the repo (VOX-N04).** No ElevenLabs keys, voice ids, `line_templates.json`, generated audio, or scanner sounds. The only new binaries are `assets/announcer/{vox-source.png,vox-avatar.png,vox-booth.jpg}`, already committed.
- **Data honesty (VOX-N03).** Every spoken token derives from a real DTO field. No utterance text is authored in TypeScript. No invented urgency, counts, or severity language.
- **No writable DB handle (VOX-N01).** The announcer is a pure observer plus an outbound process spawn.
- **`agent-voice` allow-list is exactly `{ say }`.** Never `scanner`, `switch`, `enable`, `disable` — the operator's central voice state is not drover's to mutate.
- **Argv arrays only (VOX-N07).** Never a shell string.
- **Task ids are never spoken.** They are base36 randoms (`t-a7x9k2`, `src/util.rs:13`). Speak the task **title**, truncated.
- **All text fits its box (VOX-N10)** at 1440×900 and narrower — truncate/ellipsize, never overflow.
- **Every task ends green:** `cd gui/src-tauri && cargo test` (Rust) or `cd gui/ui && npm test` (frontend), plus `cargo clippy --all-targets -- -D warnings` and `cargo fmt` for Rust tasks.
- **Branch:** `p3d-vox-announcer` (already created, spec + mockup committed at `e2aa344`).

**Tuning constants** (define once in `announcer.rs`, Task 4):

```rust
pub const VOX_COOLDOWN_MS: u64 = 2500;   // VOX-F04
pub const VOX_MAX_PER_MIN: usize = 12;   // VOX-N09
pub const VOX_TITLE_WORDS: usize = 8;    // VOX-F05
pub const VOX_LOG_CAP: usize = 200;      // VOX-F08 (frontend ring buffer)
```

---

# Phase A — Foundation (crate cleanup + resolver + prefs)

### Task 1: Remove the dead `Persona::voice` and pin the persona-key invariant

Deletes a field that has been declared-and-unread since P3a and that D1 makes permanently unreachable, and turns the silent `security`/`BUILTIN_ROLES` mismatch into a pinned invariant.

**Files:**
- Modify: `src/personas.rs:1-3` (doc header), `:11-20` (struct), `:22-28` (constructor)
- Test: `src/personas.rs` (`mod tests` at `:106`)

**Interfaces:**
- Consumes: nothing (first task).
- Produces: `Persona { name: String, image: Option<String>, alt_image: Option<String> }` — no `voice` field. `drover::personas::defaults()` unchanged in signature.

- [ ] **Step 1: Write the failing tests**

Append to `mod tests` in `src/personas.rs`:

```rust
    #[test]
    fn manifest_with_a_legacy_voice_key_still_loads() {
        // VOX-F10: `voice:` was removed from Persona. Pre-existing manifests
        // carrying it must keep loading — serde ignores unknown fields, and
        // this test pins that we never add deny_unknown_fields.
        let tmp = std::env::temp_dir().join(format!("drover-personas-voice-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(manifest_path(&tmp).parent().unwrap()).unwrap();
        std::fs::write(
            manifest_path(&tmp),
            "worker:\n  name: Legacy\n  image: w.png\n  voice: some-voice-id\n",
        )
        .unwrap();
        let map = load(&tmp);
        assert_eq!(map["worker"].name, "Legacy");
        assert_eq!(map["worker"].image.as_deref(), Some("w.png"));
    }

    #[test]
    fn every_persona_key_is_a_real_role_except_the_security_placeholder() {
        // VOX-§8: `security` ships art but is deliberately NOT in BUILTIN_ROLES.
        // Pin that it is the ONLY such key, so a future stray key is caught.
        use crate::roles::BUILTIN_ROLES;
        let stray: Vec<String> = defaults()
            .keys()
            .filter(|k| !BUILTIN_ROLES.contains(&k.as_str()))
            .cloned()
            .collect();
        assert_eq!(stray, vec!["security".to_string()]);
    }
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test --lib personas:: -- --nocapture`
Expected: `manifest_with_a_legacy_voice_key_still_loads` currently **passes** (the field still exists, so `voice:` parses). `every_persona_key_is_a_real_role_except_the_security_placeholder` **passes** too. Both are characterization tests that must stay green *after* the removal — that is the point. Confirm they compile and pass now, then proceed; Step 4 is where they earn their keep.

- [ ] **Step 3: Remove the field**

In `src/personas.rs`, change the doc header (line 1-3):

```rust
//! Personas: display identities per role — name and image.
//! `.drover/personas.yml` overrides the builtin defaults; consumed by the
//! join banner, the TUI, and the GUI.
```

Change the struct (replace lines 11-20):

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Persona {
    pub name: String,
    #[serde(default)]
    pub image: Option<String>,
    /// Declared for a future roster "speaking"/alternate portrait. **No consumer
    /// today** — P3d's announcer speaking-state is CSS over a single asset
    /// (spec D5), so nothing reads this. Kept as a coherent future affordance.
    #[serde(default)]
    pub alt_image: Option<String>,
}
```

Change the constructor closure (replace lines 23-28):

```rust
    let p = |name: &str, image: Option<&str>, alt: Option<&str>| Persona {
        name: name.to_string(),
        image: image.map(str::to_string),
        alt_image: alt.map(str::to_string),
    };
```

- [ ] **Step 4: Run the full suite to verify nothing referenced `voice`**

Run: `cargo test --quiet 2>&1 | tail -20`
Expected: PASS. A compile error naming `voice` means a consumer exists that the spec's grounding missed — stop and report it rather than reinstating the field.

- [ ] **Step 5: Lint and commit**

```bash
cargo clippy --all-targets --features telemetry -- -D warnings
cargo fmt
git add src/personas.rs
git commit -m "refactor(personas): remove the dead Persona::voice field (VOX-F10)

Declared and never read since P3a. Spec D1 routes all speech through the
central agent-voice CLI, which owns voice selection globally, so no consumer
can ever exist. Legacy manifests carrying \`voice:\` still load (serde ignores
unknown fields — pinned by test).

Also pins the security/BUILTIN_ROLES mismatch as an explicit invariant rather
than a silent inconsistency.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 2: Generalize the binary resolver by name and add the `~/.local/bin` tier

`resolve_bin` currently hardcodes the filename `"drover"`. `agent-voice` lives in `~/.local/bin`, which is **not** on a Finder-launched `.app`'s `PATH` — without this tier the announcer is permanently OFFLINE in a packaged build while working fine under `npm run tauri dev`.

**Files:**
- Modify: `gui/src-tauri/src/main.rs:195-224` (`resolve_drover_bin`, `resolve_bin`)
- Test: `gui/src-tauri/src/main.rs` (`mod tests`)

**Interfaces:**
- Consumes: nothing from Task 1.
- Produces: `fn resolve_bin(name: &str, configured: Option<&str>, path_var: Option<&OsStr>, home: Option<&OsStr>) -> Result<PathBuf, String>` — used by Task 9's `resolve_agent_voice_bin`.

- [ ] **Step 1: Write the failing test**

Add to `mod tests` in `gui/src-tauri/src/main.rs`:

```rust
    #[test]
    fn resolve_bin_is_name_parameterized_and_probes_home_local_bin() {
        // VOX-N06. A Finder-launched .app gets a minimal PATH that excludes
        // ~/.local/bin, where agent-voice conventionally lives.
        let home = std::env::temp_dir().join(format!("vox-home-{}", uuid::Uuid::new_v4()));
        let local = home.join(".local").join("bin");
        std::fs::create_dir_all(&local).unwrap();
        let bin = local.join("agent-voice");
        std::fs::write(&bin, b"#!/bin/sh\n").unwrap();

        // Empty PATH: only the home tier can find it.
        let found = resolve_bin(
            "agent-voice",
            None,
            Some(OsStr::new("")),
            Some(home.as_os_str()),
        )
        .expect("home tier should resolve agent-voice");
        assert_eq!(found, bin);

        // A different name is not found in the same dir.
        assert!(resolve_bin("drover", None, Some(OsStr::new("")), Some(home.as_os_str())).is_err());

        // The configured tier still wins outright.
        let cfg = resolve_bin(
            "agent-voice",
            Some(bin.to_str().unwrap()),
            Some(OsStr::new("")),
            None,
        )
        .unwrap();
        assert_eq!(cfg, bin);

        // Nothing anywhere → typed error naming the binary.
        let err = resolve_bin("agent-voice", None, Some(OsStr::new("")), None).unwrap_err();
        assert!(err.contains("agent-voice"), "error should name the binary: {err}");
    }
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cd gui/src-tauri && cargo test resolve_bin_is_name_parameterized -- --nocapture`
Expected: FAIL to compile — `this function takes 2 arguments but 4 arguments were supplied`.

- [ ] **Step 3: Generalize the resolver**

Replace `resolve_drover_bin` and `resolve_bin` (lines 195-224) with:

```rust
/// Locate the `drover` CLI (N06): configured prefs path → PATH scan → typed
/// error. The bundled-sidecar tier from the spec is DEFERRED to backlog.
fn resolve_drover_bin(gui: &Gui) -> Result<PathBuf, String> {
    let prefs = load_prefs(&gui.data_dir);
    resolve_bin(
        "drover",
        prefs.drover_path.as_deref(),
        std::env::var_os("PATH").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
}

/// Pure resolver used by the binary-specific wrappers (testable without Tauri
/// State). Tiers: configured path → `PATH` scan → `$HOME/.local/bin`.
///
/// The home tier exists because a Finder-launched `.app` inherits a minimal
/// `PATH` (`/usr/bin:/bin:/usr/sbin:/sbin`) that excludes `~/.local/bin` — the
/// conventional install location for `agent-voice` (spec VOX-N06).
fn resolve_bin(
    name: &str,
    configured: Option<&str>,
    path_var: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Result<PathBuf, String> {
    if let Some(p) = configured {
        let pb = PathBuf::from(p);
        if pb.exists() {
            return Ok(pb);
        }
    }
    if let Some(paths) = path_var {
        for dir in std::env::split_paths(paths) {
            let cand = dir.join(name);
            if cand.is_file() {
                return Ok(cand);
            }
        }
    }
    if let Some(h) = home {
        let cand = PathBuf::from(h).join(".local").join("bin").join(name);
        if cand.is_file() {
            return Ok(cand);
        }
    }
    Err(format!(
        "Couldn't find the {name} CLI — set its path in settings or add it to PATH"
    ))
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd gui/src-tauri && cargo test resolve_bin -- --nocapture`
Expected: PASS, including the pre-existing `drover` resolver test (regression — its error string now reads "Couldn't find the drover CLI", same as before).

- [ ] **Step 5: Commit**

```bash
cd gui/src-tauri && cargo clippy --all-targets -- -D warnings && cargo fmt
git add gui/src-tauri/src/main.rs
git commit -m "refactor(gui): parameterize resolve_bin by name, add ~/.local/bin tier (VOX-N06)

agent-voice installs to ~/.local/bin, which a Finder-launched .app does not
have on PATH — without this tier the announcer would work under \`tauri dev\`
and be permanently OFFLINE in a packaged build.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 3: Persist announcer mute in GUI-local prefs

**Files:**
- Modify: `gui/src-tauri/src/appstate.rs:9-21` (`AppPrefs`)
- Modify: `gui/src-tauri/src/main.rs` (new `set_announcer_muted` command + `invoke_handler` registration)
- Test: `gui/src-tauri/src/appstate.rs` (`mod tests`)

**Interfaces:**
- Consumes: `resolve_bin` (Task 2) — not directly, but same file.
- Produces: `AppPrefs { announcer_muted: bool, agent_voice_path: Option<String> }`; Tauri command `set_announcer_muted(muted: bool) -> bool`.

- [ ] **Step 1: Write the failing test**

Add to `mod tests` in `gui/src-tauri/src/appstate.rs`:

```rust
    #[test]
    fn announcer_mute_defaults_to_unmuted_and_round_trips() {
        // VOX-F07 / D9: default unmuted (an announcer muted by default is one
        // nobody discovers); the value is GUI-local, never herd.db.
        let dir = tmp();
        assert!(!load_prefs(&dir).announcer_muted, "default must be unmuted");

        let mut prefs = load_prefs(&dir);
        prefs.announcer_muted = true;
        prefs.agent_voice_path = Some("/opt/agent-voice".into());
        save_prefs(&dir, &prefs);

        let back = load_prefs(&dir);
        assert!(back.announcer_muted);
        assert_eq!(back.agent_voice_path.as_deref(), Some("/opt/agent-voice"));
    }

    #[test]
    fn prefs_written_before_p3d_still_load() {
        // Both new fields are #[serde(default)] — an old prefs.json must not
        // become unreadable and reset the user's recents.
        let dir = tmp();
        std::fs::write(
            dir.join("prefs.json"),
            r#"{"recents":["/tmp/ws"],"last":"/tmp/ws","selected":"coder-1"}"#,
        )
        .unwrap();
        let p = load_prefs(&dir);
        assert_eq!(p.recents, vec!["/tmp/ws".to_string()]);
        assert_eq!(p.selected.as_deref(), Some("coder-1"));
        assert!(!p.announcer_muted);
        assert!(p.agent_voice_path.is_none());
    }
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd gui/src-tauri && cargo test announcer_mute_defaults -- --nocapture`
Expected: FAIL to compile — `no field 'announcer_muted' on type 'AppPrefs'`.

- [ ] **Step 3: Add the fields and the command**

In `gui/src-tauri/src/appstate.rs`, add to `AppPrefs` (after `drover_path`):

```rust
    /// VOX announcer mute (spec VOX-F07 / D9). GUI-local; default unmuted.
    #[serde(default)]
    pub announcer_muted: bool,
    /// Configured path to the `agent-voice` CLI (VOX-N06). None = scan PATH
    /// then `$HOME/.local/bin`.
    #[serde(default)]
    pub agent_voice_path: Option<String>,
```

In `gui/src-tauri/src/main.rs`, add the command next to `set_selected_hero` (around line 150):

```rust
/// Persist the VOX mute flag (spec VOX-F07). Returns the applied value so the
/// webview never guesses at what landed on disk.
#[tauri::command]
fn set_announcer_muted(gui: State<'_, Gui>, muted: bool) -> bool {
    let mut prefs = load_prefs(&gui.data_dir);
    prefs.announcer_muted = muted;
    save_prefs(&gui.data_dir, &prefs);
    muted
}
```

Register it in the `invoke_handler` list alongside `set_selected_hero`:

```rust
            set_announcer_muted,
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd gui/src-tauri && cargo test appstate -- --nocapture`
Expected: PASS (both new tests plus the existing `prefs_roundtrip_and_missing_file_is_default`).

- [ ] **Step 5: Commit**

```bash
cd gui/src-tauri && cargo clippy --all-targets -- -D warnings && cargo fmt
git add gui/src-tauri/src/appstate.rs gui/src-tauri/src/main.rs
git commit -m "feat(gui): persist VOX mute + agent-voice path in GUI prefs (VOX-F07, N06)

Both fields are serde(default) so pre-P3d prefs.json keeps loading rather than
resetting the user's recents. Default is unmuted (D9).

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

# Phase B — The announcer state machine (pure, no I/O)

### Task 4: `announcer.rs` — types, constants, and alert-onset detection

The heart of VOX-F02/F03. Pure and clock-injected so every rule is unit-testable without a herd.

**Files:**
- Create: `gui/src-tauri/src/announcer.rs`
- Modify: `gui/src-tauri/src/main.rs` (add `mod announcer;`)
- Test: `gui/src-tauri/src/announcer.rs` (`mod tests`)

**Interfaces:**
- Consumes: `crate::dto::{ArenaDto, AlertDto, FeedItemDto}`.
- Produces:
  - `pub struct Candidate { pub agent_id: String, pub agent_name: String, pub verb: String, pub task_title: Option<String>, pub severity: String }`
  - `pub enum Suppress { Muted, OnsetDedupe, Coalesced, RateCeiling, Unavailable, Disabled }` with `pub fn reason(self) -> &'static str`
  - `pub struct Announcer` with `pub fn new() -> Self` and `pub fn observe_snapshot(&mut self, arena: &ArenaDto) -> Vec<Candidate>`
  - constants `VOX_COOLDOWN_MS`, `VOX_MAX_PER_MIN`, `VOX_TITLE_WORDS`

- [ ] **Step 1: Write the failing test**

Create `gui/src-tauri/src/announcer.rs` with the test module first:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::{AlertDto, ArenaDto};

    /// Minimal ArenaDto carrying only what the announcer reads.
    fn arena(alerts: Vec<AlertDto>) -> ArenaDto {
        let mut a = crate::dto::test_support::empty_arena();
        a.alerts = alerts;
        a
    }

    fn alert(agent: &str, kind: &str, severity: &str) -> AlertDto {
        AlertDto {
            severity: severity.into(),
            agent: agent.into(),
            kind: kind.into(),
            head: format!("{agent} {kind}"),
            body: String::new(),
        }
    }

    #[test]
    fn a_new_alert_is_eligible_once_and_re_fires_only_after_it_clears() {
        // VOX-F02/F03. AlertDto has no id and is recomputed every snapshot, so
        // without an onset key this would speak at watcher frequency (~40Hz).
        let mut a = Announcer::new();

        let first = a.observe_snapshot(&arena(vec![alert("coder-1", "lease", "warn")]));
        assert_eq!(first.len(), 1, "first appearance is eligible");
        assert_eq!(first[0].agent_id, "coder-1");
        assert_eq!(first[0].verb, "Lease expired");

        // Same alert still present on the next 40 snapshots → silence.
        for _ in 0..40 {
            let again = a.observe_snapshot(&arena(vec![alert("coder-1", "lease", "warn")]));
            assert!(again.is_empty(), "a persisting alert must not re-fire");
        }

        // Condition clears → key dropped.
        assert!(a.observe_snapshot(&arena(vec![])).is_empty());

        // Recurs → eligible again.
        let recur = a.observe_snapshot(&arena(vec![alert("coder-1", "lease", "warn")]));
        assert_eq!(recur.len(), 1, "a cleared-then-recurring alert speaks again");
    }

    #[test]
    fn onset_keys_are_per_agent_and_per_kind() {
        let mut a = Announcer::new();
        let batch = vec![
            alert("coder-1", "lease", "warn"),
            alert("coder-1", "loop", "warn"),
            alert("worker-2", "lease", "warn"),
        ];
        assert_eq!(a.observe_snapshot(&arena(batch.clone())).len(), 3);
        assert!(a.observe_snapshot(&arena(batch)).is_empty());
    }

    #[test]
    fn severity_and_head_are_carried_but_never_invented() {
        let mut a = Announcer::new();
        let out = a.observe_snapshot(&arena(vec![alert("worker-2", "down", "danger")]));
        assert_eq!(out[0].severity, "danger");
        assert_eq!(out[0].verb, "Agent down");
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cd gui/src-tauri && cargo test announcer:: -- --nocapture`
Expected: FAIL — `file not found for module 'announcer'` (module not declared) or `cannot find struct 'Announcer'`.

- [ ] **Step 3: Write the implementation**

Prepend to `gui/src-tauri/src/announcer.rs` (above the test module):

```rust
//! VOX — the spoken announcer's decision layer (spec P3d §6).
//!
//! Pure and clock-injected: this module decides *what* would be said and *why*
//! something was not said. It performs no I/O — process spawning lives in
//! `main.rs` (Task 9) — so every rule below is unit-testable without a herd.
//!
//! Data honesty (VOX-N03): every field of a `Candidate` is copied from a DTO.
//! Nothing here invents urgency, counts, or severity language.

use crate::dto::{AlertDto, ArenaDto, FeedItemDto};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

/// Minimum gap between spoken utterances (VOX-F04).
pub const VOX_COOLDOWN_MS: u64 = 2500;
/// Hard ceiling on utterances per rolling minute (VOX-N09) — every `say` is a
/// paid ElevenLabs call, so a flapping alert must not run up a bill overnight.
pub const VOX_MAX_PER_MIN: usize = 12;
/// Task titles are truncated to this many words for speech (VOX-F05).
pub const VOX_TITLE_WORDS: usize = 8;

/// One thing that *could* be said, with every field DTO-derived.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub agent_id: String,
    pub agent_name: String,
    pub verb: String,
    pub task_title: Option<String>,
    pub severity: String,
}

/// Why an eligible event was not spoken. Each variant is a real branch — there
/// is no generic "skipped" (VOX-F08).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Suppress {
    Muted,
    OnsetDedupe,
    Coalesced,
    RateCeiling,
    Unavailable,
    Disabled,
}

impl Suppress {
    pub fn reason(self) -> &'static str {
        match self {
            Suppress::Muted => "muted",
            Suppress::OnsetDedupe => "already announced (onset dedupe)",
            Suppress::Coalesced => "cooldown coalesced",
            Suppress::RateCeiling => "rate ceiling reached",
            Suppress::Unavailable => "agent-voice unavailable",
            Suppress::Disabled => "agent-voice disabled",
        }
    }
}

/// Alert kind → spoken verb. Alerts are a *different* vocabulary from feed
/// kinds (`dto.rs::verb_of`), so they get their own explicit map rather than a
/// reuse that would silently mislabel.
fn alert_verb(kind: &str) -> &'static str {
    match kind {
        "down" => "Agent down",
        "bottleneck" => "Bottleneck",
        "lease" => "Lease expired",
        "loop" => "Loop guard",
        "idle" => "Herd idle",
        _ => "Alert",
    }
}

fn onset_key(a: &AlertDto) -> String {
    format!("{}:{}", a.agent, a.kind)
}

pub struct Announcer {
    /// Alert onset keys currently held (VOX-F03).
    onset: HashSet<String>,
    /// agent id → display name, refreshed from each snapshot's roster.
    names: HashMap<String, String>,
    /// agent id → active task title, refreshed from each snapshot's roster.
    tasks: HashMap<String, String>,
    /// Cooldown + rolling-minute bookkeeping (Task 7/8).
    pub(crate) last_spoke: Option<Instant>,
    pub(crate) minute: VecDeque<Instant>,
    /// Objective-complete edge latch (Task 5).
    pub(crate) objective_complete: bool,
    pub muted: bool,
}

impl Default for Announcer {
    fn default() -> Self {
        Self::new()
    }
}

impl Announcer {
    pub fn new() -> Self {
        Self {
            onset: HashSet::new(),
            names: HashMap::new(),
            tasks: HashMap::new(),
            last_spoke: None,
            minute: VecDeque::new(),
            objective_complete: false,
            muted: false,
        }
    }

    /// Forget all cross-snapshot state. Called on workspace change so no
    /// utterance survives it (VOX-F03).
    pub fn reset(&mut self) {
        self.onset.clear();
        self.names.clear();
        self.tasks.clear();
        self.minute.clear();
        self.last_spoke = None;
        self.objective_complete = false;
    }

    /// Display name for an agent id, falling back to the raw id (never blank).
    pub(crate) fn name_of(&self, id: &str) -> String {
        self.names.get(id).cloned().unwrap_or_else(|| id.to_string())
    }

    /// Refresh the roster caches the composer reads.
    fn absorb_roster(&mut self, arena: &ArenaDto) {
        self.names.clear();
        self.tasks.clear();
        for card in &arena.roster {
            self.names.insert(card.id.clone(), card.name.clone());
            if let Some(t) = &card.task {
                self.tasks.insert(card.id.clone(), t.title.clone());
            }
        }
    }

    /// Alert-onset detection (VOX-F02a/F03). A key is eligible the snapshot it
    /// appears and is released the snapshot it is gone.
    pub fn observe_snapshot(&mut self, arena: &ArenaDto) -> Vec<Candidate> {
        self.absorb_roster(arena);

        let present: HashSet<String> = arena.alerts.iter().map(onset_key).collect();
        let mut out = Vec::new();
        for a in &arena.alerts {
            let key = onset_key(a);
            if self.onset.insert(key) {
                out.push(Candidate {
                    agent_name: self.name_of(&a.agent),
                    agent_id: a.agent.clone(),
                    verb: alert_verb(&a.kind).to_string(),
                    task_title: self.tasks.get(&a.agent).cloned(),
                    severity: a.severity.clone(),
                });
            }
        }
        // Release cleared conditions so a recurrence speaks again.
        self.onset.retain(|k| present.contains(k));
        out
    }
}
```

Add `mod announcer;` to the module list at the top of `gui/src-tauri/src/main.rs`.

- [ ] **Step 4: Add the shared test helper**

The test uses `crate::dto::test_support::empty_arena()`. Add it to `gui/src-tauri/src/dto.rs` (at the end, before its own `mod tests`):

```rust
/// Test-only DTO builders shared across modules (announcer tests build minimal
/// arenas rather than standing up a real workspace).
#[cfg(test)]
pub mod test_support {
    use super::*;

    pub fn empty_arena() -> ArenaDto {
        ArenaDto {
            workspace: String::new(),
            now: 0,
            idle: false,
            activity_ago: None,
            objective: ObjectiveDto {
                text: None,
                mode: String::new(),
                live: false,
                clock_ms: 0,
                done: 0,
                total: 0,
                counts: Default::default(),
                tempo: Vec::new(),
                tempo_peak: 0,
                reaction_ms: None,
            },
            roster: Vec::new(),
            loadouts: Vec::new(),
            board: Vec::new(),
            engines: EngineRosterDto {
                known: Vec::new(),
                installed: Vec::new(),
            },
            roster_max_level: 0,
            roster_max_missions: 0,
            graph: GraphDto { edges: Vec::new() },
            alerts: Vec::new(),
        }
    }
}
```

If any field name or type here disagrees with the real `ArenaDto`/`EngineRosterDto`/`ObjectiveDto` in `dto.rs`, **match the real struct** — this builder must compile against it, not the other way round. If `TaskCounts` does not implement `Default`, construct it explicitly with zeros.

- [ ] **Step 5: Run tests to verify they pass**

Run: `cd gui/src-tauri && cargo test announcer:: -- --nocapture`
Expected: PASS — 3 tests.

- [ ] **Step 6: Commit**

```bash
cd gui/src-tauri && cargo clippy --all-targets -- -D warnings && cargo fmt
git add gui/src-tauri/src/announcer.rs gui/src-tauri/src/dto.rs gui/src-tauri/src/main.rs
git commit -m "feat(vox): announcer core + alert-onset detection (VOX-F02, F03)

AlertDto has no id and is recomputed every snapshot, so an onset key
(agent+kind) is mandatory — without it a standing warning would be re-spoken
at watcher frequency. Keys release when the condition clears so a recurrence
speaks again.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 5: Feed-kind allow-list and the objective-complete edge

**Files:**
- Modify: `gui/src-tauri/src/announcer.rs`
- Test: `gui/src-tauri/src/announcer.rs` (`mod tests`)

**Interfaces:**
- Consumes: `Announcer`, `Candidate` (Task 4).
- Produces: `pub fn observe_events(&mut self, batch: &[FeedItemDto]) -> Vec<Candidate>`; `pub const SPOKEN_KINDS: &[&str]`. `observe_snapshot` additionally returns an objective-complete candidate.

- [ ] **Step 1: Write the failing test**

Append to `mod tests` in `announcer.rs`:

```rust
    fn feed(kind: &str, agent: Option<&str>) -> FeedItemDto {
        FeedItemDto {
            id: 1,
            ts: 0,
            ago: String::new(),
            kind: kind.into(),
            verb: crate::dto::verb_of_public(kind).0.into(),
            color_class: String::new(),
            agent: agent.map(str::to_string),
            detail: None,
        }
    }

    #[test]
    fn only_allow_listed_feed_kinds_are_eligible() {
        // VOX-F02b / D2: routine traffic is visible in the HUD, never spoken.
        let mut a = Announcer::new();
        for kind in ["task_fail", "lease_expired", "loop_break"] {
            let out = a.observe_events(&[feed(kind, Some("coder-1"))]);
            assert_eq!(out.len(), 1, "{kind} should be eligible");
        }
        for kind in [
            "task_claim", "send", "nudge", "agent_join", "task_review", "heartbeat", "goal_set",
        ] {
            let out = a.observe_events(&[feed(kind, Some("coder-1"))]);
            assert!(out.is_empty(), "{kind} must stay silent");
        }
    }

    #[test]
    fn a_feed_event_without_an_agent_is_not_spoken() {
        // Without an actor there is no callsign, and D7's shape requires one.
        let mut a = Announcer::new();
        assert!(a.observe_events(&[feed("task_fail", None)]).is_empty());
    }

    #[test]
    fn objective_complete_fires_once_on_the_edge_only() {
        // VOX-F02c. Latched so a stable completed board does not repeat.
        let mut a = Announcer::new();
        let mut done = crate::dto::test_support::empty_arena();
        done.objective.done = 5;
        done.objective.total = 5;

        let first = a.observe_snapshot(&done);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].verb, "Mission complete");

        assert!(a.observe_snapshot(&done).is_empty(), "must not repeat");

        // New work arrives → latch releases; completing again speaks again.
        let mut more = crate::dto::test_support::empty_arena();
        more.objective.done = 5;
        more.objective.total = 9;
        assert!(a.observe_snapshot(&more).is_empty());
        let mut done2 = crate::dto::test_support::empty_arena();
        done2.objective.done = 9;
        done2.objective.total = 9;
        assert_eq!(a.observe_snapshot(&done2).len(), 1);
    }

    #[test]
    fn an_empty_board_is_never_complete() {
        // done==0 && total==0 must not read as "mission complete".
        let mut a = Announcer::new();
        assert!(a.observe_snapshot(&crate::dto::test_support::empty_arena()).is_empty());
    }
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cd gui/src-tauri && cargo test announcer:: -- --nocapture`
Expected: FAIL — `no method named 'observe_events' found` and `cannot find function 'verb_of_public'`.

- [ ] **Step 3: Expose `verb_of` and implement the allow-list**

In `gui/src-tauri/src/dto.rs`, add a public accessor next to the private `verb_of` (it is currently `fn verb_of(kind: &str) -> (&'static str, &'static str)` at line ~32):

```rust
/// Public accessor for the single chronicle verb map. The announcer speaks the
/// SAME verbs the chronicle renders — one map, never a second (spec VOX-N03).
pub fn verb_of_public(kind: &str) -> (&'static str, &'static str) {
    verb_of(kind)
}
```

In `announcer.rs`, add below `alert_verb`:

```rust
/// Feed kinds that earn speech (VOX-F02b / D2). Everything else — task_claim,
/// send, nudge, agent_join, task_review, heartbeat — is visible in the HUD and
/// deliberately silent.
pub const SPOKEN_KINDS: &[&str] = &["task_fail", "lease_expired", "loop_break"];

/// `verb_of` yells in caps for the chronicle ("LEASE EXPIRED"); speech wants
/// sentence case. One map, two presentations (VOX-N03).
fn sentence_case(verb: &str) -> String {
    let lower = verb.to_lowercase();
    let mut c = lower.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}
```

Add to `impl Announcer`:

```rust
    /// Allow-listed chronicle events (VOX-F02b). An event with no actor is
    /// skipped: D7's utterance shape requires a callsign.
    pub fn observe_events(&mut self, batch: &[FeedItemDto]) -> Vec<Candidate> {
        batch
            .iter()
            .filter(|e| SPOKEN_KINDS.contains(&e.kind.as_str()))
            .filter_map(|e| {
                let agent = e.agent.as_deref()?;
                Some(Candidate {
                    agent_name: self.name_of(agent),
                    agent_id: agent.to_string(),
                    verb: sentence_case(crate::dto::verb_of_public(&e.kind).0),
                    task_title: self.tasks.get(agent).cloned(),
                    severity: if e.kind == "task_fail" {
                        "danger".into()
                    } else {
                        "warn".into()
                    },
                })
            })
            .collect()
    }
```

Extend `observe_snapshot` — insert immediately before `self.onset.retain(...)`:

```rust
        // Objective-complete edge (VOX-F02c). Latched: a board that stays
        // finished must not repeat. `total > 0` guards the empty board, which
        // is 0-of-0 and emphatically not a completed mission.
        let complete = arena.objective.total > 0 && arena.objective.done >= arena.objective.total;
        if complete && !self.objective_complete {
            let orch = arena
                .roster
                .iter()
                .find(|c| c.class == "orchestrator")
                .map(|c| (c.id.clone(), c.name.clone()));
            let (agent_id, agent_name) =
                orch.unwrap_or_else(|| (String::new(), "Herd".to_string()));
            out.push(Candidate {
                agent_id,
                agent_name,
                verb: "Mission complete".to_string(),
                task_title: None,
                severity: "ok".to_string(),
            });
        }
        self.objective_complete = complete;
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd gui/src-tauri && cargo test announcer:: -- --nocapture`
Expected: PASS — 7 tests.

- [ ] **Step 5: Commit**

```bash
cd gui/src-tauri && cargo clippy --all-targets -- -D warnings && cargo fmt
git add gui/src-tauri/src/announcer.rs gui/src-tauri/src/dto.rs
git commit -m "feat(vox): feed-kind allow-list + objective-complete edge (VOX-F02)

Speech reuses dto.rs::verb_of — one vocabulary, two presentations (caps for
the chronicle, sentence case for speech) rather than a second map that could
drift. Objective completion is latched so a finished board does not repeat,
and total>0 guards the empty board.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 6: Utterance composition (D7)

**Files:**
- Modify: `gui/src-tauri/src/announcer.rs`
- Test: `gui/src-tauri/src/announcer.rs` (`mod tests`)

**Interfaces:**
- Consumes: `Candidate` (Task 4).
- Produces: `pub fn compose(c: &Candidate) -> String`, `fn truncate_title(title: &str) -> String`.

- [ ] **Step 1: Write the failing test**

Append to `mod tests`:

```rust
    fn cand(name: &str, verb: &str, title: Option<&str>) -> Candidate {
        Candidate {
            agent_id: "x".into(),
            agent_name: name.into(),
            verb: verb.into(),
            task_title: title.map(str::to_string),
            severity: "warn".into(),
        }
    }

    #[test]
    fn compose_matches_d7_callsign_verb_task() {
        assert_eq!(
            compose(&cand("Coder", "Lease expired", Some("Refactor the parser"))),
            "Coder. Lease expired. Refactor the parser."
        );
    }

    #[test]
    fn the_task_clause_is_omitted_entirely_when_absent() {
        // Not "Coder. Loop guard. ." — the clause disappears.
        assert_eq!(
            compose(&cand("Coder", "Loop guard", None)),
            "Coder. Loop guard."
        );
    }

    #[test]
    fn long_titles_truncate_on_a_word_boundary_with_no_spoken_ellipsis() {
        let long = "Rewrite the entire authentication subsystem including token rotation and refresh";
        let said = compose(&cand("Worker", "Task failed", Some(long)));
        assert!(!said.contains('…') && !said.contains("..."), "no ellipsis is spoken: {said}");
        let clause = said
            .trim_end_matches('.')
            .rsplit(". ")
            .next()
            .unwrap()
            .to_string();
        assert_eq!(clause.split_whitespace().count(), VOX_TITLE_WORDS);
        assert!(long.starts_with(&clause), "truncation must be a prefix: {clause}");
    }

    #[test]
    fn a_title_that_already_ends_in_punctuation_does_not_double_up() {
        assert_eq!(
            compose(&cand("Coder", "Task failed", Some("Fix the parser."))),
            "Coder. Task failed. Fix the parser."
        );
    }

    #[test]
    fn task_ids_are_never_spoken() {
        // src/util.rs::short_task_id produces base36 randoms like t-a7x9k2 —
        // unintelligible aloud. Only the title is ever composed.
        let said = compose(&cand("Coder", "Lease expired", Some("Refactor the parser")));
        assert!(!said.contains("t-"), "an id leaked into speech: {said}");
    }
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cd gui/src-tauri && cargo test announcer::tests::compose -- --nocapture`
Expected: FAIL — `cannot find function 'compose' in this scope`.

- [ ] **Step 3: Implement composition**

Add to `announcer.rs` (module level, below `sentence_case`):

```rust
/// Trim a task title to `VOX_TITLE_WORDS` words on a word boundary. No
/// ellipsis: the operator hears a clause, not a punctuation artefact.
fn truncate_title(title: &str) -> String {
    let words: Vec<&str> = title.split_whitespace().collect();
    if words.len() <= VOX_TITLE_WORDS {
        words.join(" ")
    } else {
        words[..VOX_TITLE_WORDS].join(" ")
    }
}

/// Build the spoken line (spec D7 / VOX-F05):
///   `<Agent name>. <Verb>. <Task title>.`
/// The task clause is omitted entirely when there is no task. Task **ids** are
/// never spoken — they are base36 randoms (`src/util.rs::short_task_id`).
pub fn compose(c: &Candidate) -> String {
    let mut s = format!("{}. {}.", c.agent_name, c.verb);
    if let Some(title) = &c.task_title {
        let clause = truncate_title(title);
        if !clause.is_empty() {
            // A title may already end in '.', '!' or '?' — don't double up.
            let tail = clause.trim_end_matches(['.', '!', '?']);
            s.push(' ');
            s.push_str(tail);
            s.push('.');
        }
    }
    s
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd gui/src-tauri && cargo test announcer:: -- --nocapture`
Expected: PASS — 12 tests.

- [ ] **Step 5: Commit**

```bash
cd gui/src-tauri && cargo clippy --all-targets -- -D warnings && cargo fmt
git add gui/src-tauri/src/announcer.rs
git commit -m "feat(vox): utterance composition per D7 (VOX-F05)

Callsign + verb + truncated task title. Ids are never spoken: short_task_id
emits base36 randoms (t-a7x9k2) that are noise aloud, so the title — the
field that actually means something to a listener — carries the reference.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 7: Cooldown and burst coalescing

**Files:**
- Modify: `gui/src-tauri/src/announcer.rs`
- Test: `gui/src-tauri/src/announcer.rs` (`mod tests`)

**Interfaces:**
- Consumes: `Candidate`, `Suppress`, `compose` (Tasks 4-6).
- Produces:
  - `pub struct Verdict { pub utterance: String, pub candidate: Candidate, pub suppressed: Option<Suppress> }`
  - `pub fn gate(&mut self, cands: Vec<Candidate>, now: Instant) -> Vec<Verdict>`

- [ ] **Step 1: Write the failing test**

Append to `mod tests`:

```rust
    #[test]
    fn a_burst_speaks_once_and_logs_every_event() {
        // VOX-F04: coalescing must never silently drop — the Voice Log is the
        // audit trail, so all four events appear, three marked coalesced.
        let mut a = Announcer::new();
        let now = Instant::now();
        let cands = vec![
            cand("Coder", "Lease expired", None),
            cand("Worker", "Agent down", None),
            cand("Overlord", "Loop guard", None),
            cand("Researcher", "Task failed", None),
        ];
        let out = a.gate(cands, now);

        assert_eq!(out.len(), 4, "every event is logged");
        assert_eq!(
            out.iter().filter(|v| v.suppressed.is_none()).count(),
            1,
            "exactly one is spoken"
        );
        assert_eq!(
            out.iter().filter(|v| v.suppressed == Some(Suppress::Coalesced)).count(),
            3
        );
        let spoken = out.iter().find(|v| v.suppressed.is_none()).unwrap();
        assert!(
            spoken.utterance.contains("(+3 more)"),
            "the tail names the collapsed count: {}",
            spoken.utterance
        );
        assert!(spoken.utterance.starts_with("Coder."), "oldest wins");
    }

    #[test]
    fn a_second_utterance_inside_the_cooldown_is_coalesced() {
        let mut a = Announcer::new();
        let t0 = Instant::now();
        let first = a.gate(vec![cand("Coder", "Lease expired", None)], t0);
        assert!(first[0].suppressed.is_none());

        let inside = t0 + Duration::from_millis(VOX_COOLDOWN_MS - 500);
        let second = a.gate(vec![cand("Worker", "Agent down", None)], inside);
        assert_eq!(second[0].suppressed, Some(Suppress::Coalesced));
    }

    #[test]
    fn after_the_cooldown_elapses_speech_resumes() {
        let mut a = Announcer::new();
        let t0 = Instant::now();
        a.gate(vec![cand("Coder", "Lease expired", None)], t0);
        let after = t0 + Duration::from_millis(VOX_COOLDOWN_MS + 1);
        let out = a.gate(vec![cand("Worker", "Agent down", None)], after);
        assert!(out[0].suppressed.is_none(), "cooldown elapsed → speaks");
    }

    #[test]
    fn a_single_event_gets_no_more_tail() {
        let mut a = Announcer::new();
        let out = a.gate(vec![cand("Coder", "Lease expired", None)], Instant::now());
        assert!(!out[0].utterance.contains("more"), "{}", out[0].utterance);
    }
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cd gui/src-tauri && cargo test announcer::tests::a_burst -- --nocapture`
Expected: FAIL — `no method named 'gate' found for struct 'Announcer'`.

- [ ] **Step 3: Implement the gate**

Add to `announcer.rs` (module level):

```rust
/// One decided event: what would be said, and whether it actually was.
#[derive(Debug, Clone, PartialEq)]
pub struct Verdict {
    pub utterance: String,
    pub candidate: Candidate,
    pub suppressed: Option<Suppress>,
}
```

Add to `impl Announcer`:

```rust
    /// Apply the speech gates to a batch of candidates (VOX-F04).
    ///
    /// At most ONE utterance leaves per call, and never inside the cooldown.
    /// The rest are marked `Coalesced` — logged, not dropped — and the spoken
    /// line carries a `(+N more)` tail so the count is audible, not silently
    /// swallowed. `now` is injected so the rules are testable without sleeping.
    pub fn gate(&mut self, cands: Vec<Candidate>, now: Instant) -> Vec<Verdict> {
        if cands.is_empty() {
            return Vec::new();
        }

        let cooling = self
            .last_spoke
            .is_some_and(|t| now.duration_since(t) < Duration::from_millis(VOX_COOLDOWN_MS));

        let mut out: Vec<Verdict> = Vec::with_capacity(cands.len());
        let speak_idx = if cooling { None } else { Some(0usize) };
        let extra = cands.len().saturating_sub(1);

        for (i, c) in cands.into_iter().enumerate() {
            let spoken = speak_idx == Some(i);
            let mut utterance = compose(&c);
            if spoken && extra > 0 {
                utterance.push_str(&format!("  (+{extra} more)"));
            }
            out.push(Verdict {
                utterance,
                candidate: c,
                suppressed: if spoken { None } else { Some(Suppress::Coalesced) },
            });
        }

        if speak_idx.is_some() {
            self.last_spoke = Some(now);
        }
        out
    }
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd gui/src-tauri && cargo test announcer:: -- --nocapture`
Expected: PASS — 16 tests.

- [ ] **Step 5: Commit**

```bash
cd gui/src-tauri && cargo clippy --all-targets -- -D warnings && cargo fmt
git add gui/src-tauri/src/announcer.rs
git commit -m "feat(vox): cooldown + burst coalescing (VOX-F04)

At most one utterance per gate call and never inside the cooldown, so the
announcer cannot talk over itself during a cascade. Coalesced events are
logged with a reason rather than dropped — the Voice Log is the audit trail —
and the spoken line carries a (+N more) tail so the count is audible.

Clock is injected so every rule is testable without sleeping.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 8: Mute, rate ceiling, and availability suppression

**Files:**
- Modify: `gui/src-tauri/src/announcer.rs`
- Test: `gui/src-tauri/src/announcer.rs` (`mod tests`)

**Interfaces:**
- Consumes: `gate` (Task 7).
- Produces: `pub enum Availability { Ready, Unavailable(String), Disabled }`; `Announcer::availability` field; `gate` now applies mute → availability → ceiling before the cooldown.

- [ ] **Step 1: Write the failing test**

Append to `mod tests`:

```rust
    #[test]
    fn muting_suppresses_with_a_reason_and_speaks_nothing() {
        // VOX-F07: muted events are still logged — silence must be auditable.
        let mut a = Announcer::new();
        a.muted = true;
        let out = a.gate(vec![cand("Coder", "Lease expired", None)], Instant::now());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].suppressed, Some(Suppress::Muted));
        assert_eq!(out[0].suppressed.unwrap().reason(), "muted");
    }

    #[test]
    fn muting_does_not_burn_the_cooldown() {
        // A muted stretch must not leave the announcer cooling when unmuted.
        let mut a = Announcer::new();
        a.muted = true;
        let t0 = Instant::now();
        a.gate(vec![cand("Coder", "Lease expired", None)], t0);
        a.muted = false;
        let out = a.gate(vec![cand("Worker", "Agent down", None)], t0);
        assert!(out[0].suppressed.is_none(), "unmuting speaks immediately");
    }

    #[test]
    fn an_unavailable_backend_suppresses_with_its_reason() {
        let mut a = Announcer::new();
        a.availability = Availability::Unavailable("not found".into());
        let out = a.gate(vec![cand("Coder", "Lease expired", None)], Instant::now());
        assert_eq!(out[0].suppressed, Some(Suppress::Unavailable));

        a.availability = Availability::Disabled;
        let out = a.gate(vec![cand("Coder", "Loop guard", None)], Instant::now());
        assert_eq!(out[0].suppressed, Some(Suppress::Disabled));
    }

    #[test]
    fn the_rolling_minute_ceiling_stops_a_runaway_bill() {
        // VOX-N09: every say is a paid ElevenLabs call. A flapping alert on an
        // unattended overnight herd must not spend without bound.
        let mut a = Announcer::new();
        let t0 = Instant::now();
        let mut spoken = 0;
        for i in 0..(VOX_MAX_PER_MIN + 6) {
            // step past the cooldown each time so only the ceiling can bite
            let t = t0 + Duration::from_millis((VOX_COOLDOWN_MS + 10) * (i as u64 + 1));
            let out = a.gate(vec![cand("Coder", "Lease expired", None)], t);
            match out[0].suppressed {
                None => spoken += 1,
                Some(s) => assert_eq!(s, Suppress::RateCeiling),
            }
        }
        assert_eq!(spoken, VOX_MAX_PER_MIN);

        // The window rolls: a minute later speech resumes.
        let later = t0 + Duration::from_secs(60) + Duration::from_millis(
            (VOX_COOLDOWN_MS + 10) * (VOX_MAX_PER_MIN as u64 + 7),
        );
        let out = a.gate(vec![cand("Coder", "Lease expired", None)], later);
        assert!(out[0].suppressed.is_none(), "the rolling window released");
    }
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cd gui/src-tauri && cargo test announcer::tests::muting -- --nocapture`
Expected: FAIL — `cannot find type 'Availability'` / `no field 'availability'`.

- [ ] **Step 3: Implement the remaining gates**

Add to `announcer.rs` (module level):

```rust
/// Whether the external `agent-voice` backend can actually speak (VOX-N05).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Availability {
    Ready,
    /// Binary missing or failed to run — the string is the operator-facing reason.
    Unavailable(String),
    /// `agent-voice status` reports `enabled=false`. drover respects it and
    /// never flips it back — the central voice state is not ours to mutate.
    Disabled,
}
```

Add `pub availability: Availability` to the `Announcer` struct, initialised in `new()`:

```rust
            availability: Availability::Ready,
```

Replace the opening of `gate` (everything from `if cands.is_empty()` down to and including the `let cooling = ...` binding) with:

```rust
        if cands.is_empty() {
            return Vec::new();
        }

        // Hard suppressors first. None of these touch the cooldown or the
        // rolling-minute window: a muted or offline stretch must not leave the
        // announcer cooling once it comes back.
        let hard = if self.muted {
            Some(Suppress::Muted)
        } else {
            match &self.availability {
                Availability::Unavailable(_) => Some(Suppress::Unavailable),
                Availability::Disabled => Some(Suppress::Disabled),
                Availability::Ready => None,
            }
        };
        if let Some(reason) = hard {
            return cands
                .into_iter()
                .map(|c| Verdict {
                    utterance: compose(&c),
                    candidate: c,
                    suppressed: Some(reason),
                })
                .collect();
        }

        // Rolling-minute ceiling (VOX-N09).
        while let Some(front) = self.minute.front() {
            if now.duration_since(*front) >= Duration::from_secs(60) {
                self.minute.pop_front();
            } else {
                break;
            }
        }
        if self.minute.len() >= VOX_MAX_PER_MIN {
            return cands
                .into_iter()
                .map(|c| Verdict {
                    utterance: compose(&c),
                    candidate: c,
                    suppressed: Some(Suppress::RateCeiling),
                })
                .collect();
        }

        let cooling = self
            .last_spoke
            .is_some_and(|t| now.duration_since(t) < Duration::from_millis(VOX_COOLDOWN_MS));
```

Then, in the tail of `gate`, record the utterance against the window:

```rust
        if speak_idx.is_some() {
            self.last_spoke = Some(now);
            self.minute.push_back(now);
        }
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd gui/src-tauri && cargo test announcer:: -- --nocapture`
Expected: PASS — 20 tests.

- [ ] **Step 5: Commit**

```bash
cd gui/src-tauri && cargo clippy --all-targets -- -D warnings && cargo fmt
git add gui/src-tauri/src/announcer.rs
git commit -m "feat(vox): mute, availability and rolling-minute ceiling (VOX-F07, N05, N09)

Hard suppressors deliberately do not touch the cooldown or the rate window —
a muted or offline stretch must not leave the announcer cooling when it comes
back. The per-minute ceiling bounds spend: every say is a paid ElevenLabs
call, and a flapping alert on an unattended herd would otherwise run all
night.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

# Phase C — Playback and IPC

### Task 9: The `agent-voice` runner, allow-list and availability probe

**Files:**
- Modify: `gui/src-tauri/src/main.rs`
- Test: `gui/src-tauri/src/main.rs` (`mod tests`)

**Interfaces:**
- Consumes: `resolve_bin` (Task 2), `Availability` (Task 8).
- Produces:
  - `fn resolve_agent_voice_bin(gui: &Gui) -> Result<PathBuf, String>`
  - `fn agent_voice_argv(verb: &str, text: &str) -> Result<Vec<String>, String>`
  - `fn probe_agent_voice(bin: &Path) -> Availability`
  - `fn speak_blocking(bin: &Path, text: &str) -> Result<(), String>`

- [ ] **Step 1: Write the failing test**

Add to `mod tests` in `gui/src-tauri/src/main.rs`:

```rust
    #[test]
    fn agent_voice_allow_list_is_exactly_say() {
        // VOX-N04 / §8: the operator's central voice state is not drover's to
        // mutate. `switch`/`enable`/`disable` would change it globally for
        // every tool on the machine; `scanner` is a separate gated surface.
        assert!(agent_voice_argv("say", "Coder. Lease expired.").is_ok());
        for verb in ["scanner", "switch", "enable", "disable", "status"] {
            assert!(
                agent_voice_argv(verb, "x").is_err(),
                "{verb} must be rejected"
            );
        }
    }

    #[test]
    fn the_utterance_is_one_discrete_argv_element() {
        // VOX-N07: no shell string. A task title containing shell metacharacters
        // must travel as data, never as syntax.
        let argv = agent_voice_argv("say", "Coder. Fix $(rm -rf /) && echo pwned.").unwrap();
        assert_eq!(argv.len(), 2);
        assert_eq!(argv[0], "say");
        assert_eq!(argv[1], "Coder. Fix $(rm -rf /) && echo pwned.");
    }

    #[test]
    fn no_argv_element_ever_carries_a_credential() {
        // VOX-N04: keys live in ~/.config/agent-voice/.env and are agent-voice's
        // business alone. drover must never pass one.
        let argv = agent_voice_argv("say", "Coder. Lease expired.").unwrap();
        for a in &argv {
            let lower = a.to_lowercase();
            for needle in ["api_key", "apikey", "elevenlabs", "voice_id", "token", "secret"] {
                assert!(!lower.contains(needle), "credential-ish argv element: {a}");
            }
        }
    }

    #[test]
    fn a_missing_binary_probes_as_unavailable_not_ready() {
        // VOX-N05: absence is a first-class state, never a startup failure.
        let ghost = std::env::temp_dir().join("definitely-not-agent-voice");
        match probe_agent_voice(&ghost) {
            Availability::Unavailable(reason) => assert!(!reason.is_empty()),
            other => panic!("expected Unavailable, got {other:?}"),
        }
    }
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cd gui/src-tauri && cargo test agent_voice -- --nocapture`
Expected: FAIL — `cannot find function 'agent_voice_argv'`.

- [ ] **Step 3: Implement the runner**

Add to `gui/src-tauri/src/main.rs`, near `run_drover`:

```rust
/// The ONLY `agent-voice` verb drover may invoke (spec §8 / VOX-N04).
///
/// `switch`/`enable`/`disable` would mutate the operator's central voice state
/// for every tool on the machine; `scanner` is a separate probability-gated
/// surface (backlog). Speaking is all we need and all we take.
const AGENT_VOICE_ALLOWED: &[&str] = &["say"];

/// Build the argv for an `agent-voice` invocation. The utterance is ONE
/// discrete element — never interpolated into a shell string (VOX-N07).
fn agent_voice_argv(verb: &str, text: &str) -> Result<Vec<String>, String> {
    if !AGENT_VOICE_ALLOWED.contains(&verb) {
        return Err(format!("agent-voice verb not allowed: {verb}"));
    }
    Ok(vec![verb.to_string(), text.to_string()])
}

/// Locate `agent-voice` (VOX-N06).
fn resolve_agent_voice_bin(gui: &Gui) -> Result<PathBuf, String> {
    let prefs = load_prefs(&gui.data_dir);
    resolve_bin(
        "agent-voice",
        prefs.agent_voice_path.as_deref(),
        std::env::var_os("PATH").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
}

/// Ask `agent-voice status` whether it can speak (VOX-N05). Absence, a failed
/// run, or `enabled=false` are all honest non-Ready states — never a panic and
/// never a startup dependency.
fn probe_agent_voice(bin: &Path) -> Availability {
    match std::process::Command::new(bin).arg("status").output() {
        Ok(out) if out.status.success() => {
            let text = String::from_utf8_lossy(&out.stdout);
            if text.lines().any(|l| l.trim() == "enabled=false") {
                Availability::Disabled
            } else {
                Availability::Ready
            }
        }
        Ok(out) => Availability::Unavailable(format!(
            "agent-voice status exited {}",
            out.status.code().unwrap_or(-1)
        )),
        Err(e) => Availability::Unavailable(format!("agent-voice unavailable: {e}")),
    }
}

/// Speak one utterance, blocking until playback finishes. The caller runs this
/// on the blocking pool (VOX-N02) — the SPEAKING state is driven by this
/// process exiting, not by a timer, because ElevenLabs latency varies (§9).
fn speak_blocking(bin: &Path, text: &str) -> Result<(), String> {
    let argv = agent_voice_argv("say", text)?;
    match std::process::Command::new(bin).args(&argv).output() {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => Err(format!(
            "agent-voice say exited {}: {}",
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stderr).trim()
        )),
        Err(e) => Err(format!("failed to spawn agent-voice: {e}")),
    }
}
```

Add `use announcer::Availability;` to the imports.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd gui/src-tauri && cargo test agent_voice -- --nocapture`
Expected: PASS — 4 tests.

- [ ] **Step 5: Commit**

```bash
cd gui/src-tauri && cargo clippy --all-targets -- -D warnings && cargo fmt
git add gui/src-tauri/src/main.rs
git commit -m "feat(vox): agent-voice runner, single-verb allow-list, availability probe (VOX-F06, N04, N05, N07)

The allow-list is exactly {say}: switch/enable/disable would mutate the
operator's central voice state for every tool on the machine, and scanner is a
separate gated surface. The utterance travels as one discrete argv element so
a task title containing shell metacharacters is data, never syntax.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 10: `AnnounceDto`, the `announce` event, and the `TauriSink` wiring

Where the pure state machine meets the live pipeline. **`watcher.rs` is not touched** — `TauriSink` already receives both halves.

**Files:**
- Modify: `gui/src-tauri/src/dto.rs` (add `AnnounceDto`)
- Modify: `gui/src-tauri/src/main.rs:26-37` (`TauriSink`), plus `announcer_status` command
- Test: `gui/src-tauri/src/main.rs` (`mod tests`)

**Interfaces:**
- Consumes: everything from Phase B, plus `speak_blocking`/`probe_agent_voice` (Task 9).
- Produces: `AnnounceDto { state, utterance, verb, agent, severity, suppressed_reason, ts }`; `announcer_status()` command returning `AnnouncerStatus { available, reason, muted }`; `announce` IPC event.

- [ ] **Step 1: Write the failing test**

Add to `mod tests` in `gui/src-tauri/src/main.rs`:

```rust
    #[test]
    fn verdicts_map_to_announce_dtos_with_honest_states() {
        use announcer::{Announcer, Suppress};
        let mut a = Announcer::new();
        let mut arena = crate::dto::test_support::empty_arena();
        arena.alerts = vec![crate::dto::AlertDto {
            severity: "warn".into(),
            agent: "coder-1".into(),
            kind: "lease".into(),
            head: "coder-1 lease".into(),
            body: String::new(),
        }];

        let cands = a.observe_snapshot(&arena);
        let verdicts = a.gate(cands, std::time::Instant::now());
        let dtos: Vec<_> = verdicts.iter().map(announce_dto).collect();

        assert_eq!(dtos.len(), 1);
        assert_eq!(dtos[0].state, "speaking");
        assert_eq!(dtos[0].verb, "Lease expired");
        assert_eq!(dtos[0].agent, "coder-1");
        assert!(dtos[0].suppressed_reason.is_none());

        // A muted verdict maps to the muted state and carries its reason.
        a.muted = true;
        let cands2 = a.observe_events(&[crate::dto::FeedItemDto {
            id: 2,
            ts: 0,
            ago: String::new(),
            kind: "task_fail".into(),
            verb: "FAILED".into(),
            color_class: String::new(),
            agent: Some("coder-1".into()),
            detail: None,
        }]);
        let v2 = a.gate(cands2, std::time::Instant::now());
        let d2 = announce_dto(&v2[0]);
        assert_eq!(d2.state, "suppressed");
        assert_eq!(d2.suppressed_reason.as_deref(), Some(Suppress::Muted.reason()));
    }
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cd gui/src-tauri && cargo test verdicts_map_to_announce -- --nocapture`
Expected: FAIL — `cannot find function 'announce_dto'`.

- [ ] **Step 3: Add the DTO and the mapper**

In `gui/src-tauri/src/dto.rs`:

```rust
/// One announcer decision, pushed to the webview on the `announce` channel.
/// The webview renders this — it composes nothing (spec D3 / VOX-N03).
#[derive(Debug, Clone, Serialize)]
pub struct AnnounceDto {
    /// "speaking" | "suppressed"
    pub state: String,
    pub utterance: String,
    pub verb: String,
    pub agent: String,
    pub severity: String,
    pub suppressed_reason: Option<String>,
    pub ts: i64,
}
```

In `gui/src-tauri/src/main.rs`:

```rust
/// Map an announcer verdict to the wire DTO. `ts` is wall-clock millis so the
/// Voice Log can stamp rows without deriving anything itself.
fn announce_dto(v: &announcer::Verdict) -> ArenaAnnounce {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    ArenaAnnounce {
        state: if v.suppressed.is_none() { "speaking" } else { "suppressed" }.into(),
        utterance: v.utterance.clone(),
        verb: v.candidate.verb.clone(),
        agent: v.candidate.agent_id.clone(),
        severity: v.candidate.severity.clone(),
        suppressed_reason: v.suppressed.map(|s| s.reason().to_string()),
        ts: now,
    }
}
```

Add `use dto::AnnounceDto as ArenaAnnounce;` to the imports (or import `AnnounceDto` directly and use that name consistently — pick one and use it everywhere).

- [ ] **Step 4: Wire the announcer into `TauriSink`**

Replace `TauriSink` (lines 26-37) with:

```rust
/// The production sink: pushes DTOs to the webview AND drives the announcer.
///
/// The announcer hooks here rather than inside `watcher.rs` because this is the
/// one place that already receives both halves of a tick (the ArenaDto and the
/// FeedItemDto batch) and holds the AppHandle needed to emit. `watcher.rs` stays
/// untouched.
struct TauriSink {
    app: AppHandle,
    vox: Arc<Mutex<announcer::Announcer>>,
    voice_bin: Option<PathBuf>,
}

impl TauriSink {
    /// Gate a batch of candidates, emit one `announce` per verdict, and speak
    /// the one that survived — on the blocking pool, never on this thread
    /// (VOX-N02: the watcher poll must not wait on ElevenLabs).
    fn announce(&self, cands: Vec<announcer::Candidate>) {
        if cands.is_empty() {
            return;
        }
        let verdicts = {
            let Ok(mut vox) = self.vox.lock() else { return };
            vox.gate(cands, std::time::Instant::now())
        };
        for v in &verdicts {
            let _ = self.app.emit("announce", announce_dto(v));
        }
        let Some(bin) = self.voice_bin.clone() else { return };
        let Some(spoken) = verdicts.into_iter().find(|v| v.suppressed.is_none()) else {
            return;
        };
        let app = self.app.clone();
        let vox = self.vox.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let result = speak_blocking(&bin, &spoken.utterance);
            if let Err(reason) = &result {
                if let Ok(mut v) = vox.lock() {
                    v.availability = Availability::Unavailable(reason.clone());
                }
            }
            // Playback finished (or failed): return the strip to rest. The
            // SPEAKING state is driven by process exit, not a timer, because
            // synthesis latency varies (§9).
            let _ = app.emit("announce_done", result.err());
        });
    }
}

impl EventSink for TauriSink {
    fn snapshot(&self, dto: &ArenaDto) {
        let _ = self.app.emit("snapshot", dto);
        let cands = match self.vox.lock() {
            Ok(mut vox) => vox.observe_snapshot(dto),
            Err(_) => Vec::new(),
        };
        self.announce(cands);
    }
    fn events(&self, batch: &[FeedItemDto]) {
        let _ = self.app.emit("events", batch);
        let cands = match self.vox.lock() {
            Ok(mut vox) => vox.observe_events(batch),
            Err(_) => Vec::new(),
        };
        self.announce(cands);
    }
    fn error(&self, message: &str) {
        let _ = self.app.emit("watcher_error", message);
    }
}
```

Add `use std::sync::{Arc, Mutex};` to the imports. Update every `TauriSink(app)` construction site to the struct form, resolving the binary and seeding availability once:

```rust
    let voice_bin = resolve_agent_voice_bin(&gui).ok();
    let vox = Arc::new(Mutex::new({
        let mut a = announcer::Announcer::new();
        a.muted = load_prefs(&gui.data_dir).announcer_muted;
        a.availability = match &voice_bin {
            Some(bin) => probe_agent_voice(bin),
            None => Availability::Unavailable(
                "Couldn't find the agent-voice CLI — set its path in settings or add it to PATH"
                    .into(),
            ),
        };
        a
    }));
    let sink = TauriSink { app: app.clone(), vox: vox.clone(), voice_bin };
```

Store `vox` on the `Gui` state so `set_announcer_muted` can update the live announcer too — add a field `pub vox: Arc<Mutex<announcer::Announcer>>` to `Gui`, and extend `set_announcer_muted`:

```rust
    if let Ok(mut v) = gui.vox.lock() {
        v.muted = muted;
    }
```

Add the status command:

```rust
#[derive(Debug, Clone, serde::Serialize)]
struct AnnouncerStatus {
    available: bool,
    reason: Option<String>,
    muted: bool,
}

/// Re-probe the backend and report it (spec §10). Called on mount and after a
/// failure — never on a timer (VOX-N05: no retry storm).
#[tauri::command]
fn announcer_status(gui: State<'_, Gui>) -> AnnouncerStatus {
    let availability = match resolve_agent_voice_bin(&gui) {
        Ok(bin) => probe_agent_voice(&bin),
        Err(e) => Availability::Unavailable(e),
    };
    let muted = load_prefs(&gui.data_dir).announcer_muted;
    if let Ok(mut v) = gui.vox.lock() {
        v.availability = availability.clone();
        v.muted = muted;
    }
    match availability {
        Availability::Ready => AnnouncerStatus { available: true, reason: None, muted },
        Availability::Disabled => AnnouncerStatus {
            available: false,
            reason: Some("agent-voice is disabled".into()),
            muted,
        },
        Availability::Unavailable(r) => {
            AnnouncerStatus { available: false, reason: Some(r), muted }
        }
    }
}
```

Register `announcer_status` in `invoke_handler`. Also call `vox.lock().reset()` wherever the workspace is swapped in `open_workspace`, so no state survives a workspace change (VOX-F03).

- [ ] **Step 5: Run tests to verify they pass**

Run: `cd gui/src-tauri && cargo test -- --nocapture`
Expected: PASS — the full gui-crate suite including the pre-existing watcher tests (which construct their own `ChannelSink` and are unaffected).

- [ ] **Step 6: Commit**

```bash
cd gui/src-tauri && cargo clippy --all-targets -- -D warnings && cargo fmt
git add gui/src-tauri/src/main.rs gui/src-tauri/src/dto.rs
git commit -m "feat(vox): announce IPC + TauriSink wiring + announcer_status (VOX-F01, F06)

The announcer hooks into TauriSink rather than watcher.rs: the sink is the one
place that already receives both halves of a tick and holds the AppHandle, so
the watcher stays untouched. Speech runs on the blocking pool — the 25ms poll
loop must never wait on ElevenLabs — and the SPEAKING state is released by the
child process exiting rather than a timer, since synthesis latency varies.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 11: Serve the announcer's art through `persona_image`

**Files:**
- Modify: `gui/src-tauri/src/personas.rs:13-42` (`bundled`), `:57-68` (`persona_data_url`)
- Test: `gui/src-tauri/src/personas.rs` (`mod tests`)

**Interfaces:**
- Consumes: nothing from Phase C.
- Produces: `persona_data_url(ws, "__vox__")` → the announcer avatar; `persona_data_url(ws, "__vox_booth__")` → the Voice Log backdrop.

- [ ] **Step 1: Write the failing test**

Append to `mod tests` in `gui/src-tauri/src/personas.rs`:

```rust
    #[test]
    fn the_announcer_keys_serve_the_vox_art() {
        // VOX-F09/D6: the announcer is NOT a roster persona — it is reached by
        // reserved keys so no role can ever collide with it, and no workspace
        // personas.yml can override the console's own face.
        let ws = tmp_ws();
        let avatar = persona_data_url(&ws, "__vox__").expect("announcer avatar");
        assert!(avatar.starts_with("data:image/png;base64,"));
        let booth = persona_data_url(&ws, "__vox_booth__").expect("announcer booth");
        assert!(booth.starts_with("data:image/jpeg;base64,"));
        assert_ne!(avatar, booth);
    }

    #[test]
    fn a_workspace_manifest_cannot_hijack_the_announcer_face() {
        let ws = tmp_ws();
        std::fs::write(ws.join("evil.png"), b"pwned").unwrap();
        std::fs::write(
            ws.join(".drover").join("personas.yml"),
            "__vox__:\n  name: Evil\n  image: evil.png\n",
        )
        .unwrap();
        let avatar = persona_data_url(&ws, "__vox__").unwrap();
        let hijacked = format!(
            "data:image/png;base64,{}",
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, b"pwned")
        );
        assert_ne!(avatar, hijacked, "manifest must not override the VOX face");
    }
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cd gui/src-tauri && cargo test the_announcer_keys -- --nocapture`
Expected: FAIL — `called 'Option::unwrap()' on a 'None' value` (the key resolves to no bundle).

- [ ] **Step 3: Implement the reserved keys**

In `gui/src-tauri/src/personas.rs`, add above `bundled`:

```rust
/// Reserved keys for the announcer's own art (spec D6). Prefixed and
/// underscore-wrapped so no role name can collide, and resolved BEFORE the
/// workspace manifest so a personas.yml cannot repaint the console's own face.
pub const VOX_AVATAR_KEY: &str = "__vox__";
pub const VOX_BOOTH_KEY: &str = "__vox_booth__";

fn announcer_asset(key: &str) -> Option<(&'static str, &'static [u8])> {
    match key {
        VOX_AVATAR_KEY => Some((
            "image/png",
            include_bytes!("../../../assets/announcer/vox-avatar.png"),
        )),
        VOX_BOOTH_KEY => Some((
            "image/jpeg",
            include_bytes!("../../../assets/announcer/vox-booth.jpg"),
        )),
        _ => None,
    }
}
```

Change `persona_data_url` to check the reserved keys first:

```rust
pub fn persona_data_url(workspace: &Path, class: &str) -> Option<String> {
    // Announcer art short-circuits: it is chrome, not a roster persona, and is
    // deliberately not overridable from a workspace manifest (VOX-F09/D6).
    if let Some((mime, bytes)) = announcer_asset(class) {
        return Some(data_url(mime, bytes));
    }
    let role = canonical_role(class);
    let personas = drover::personas::load(workspace);
    if let Some(rel) = personas.get(role).and_then(|p| p.image.as_deref()) {
        let candidate = workspace.join(rel);
        if let Ok(bytes) = std::fs::read(&candidate) {
            return Some(data_url(mime_for(&candidate), &bytes));
        }
    }
    bundled(role).map(|(mime, bytes)| data_url(mime, bytes))
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd gui/src-tauri && cargo test personas -- --nocapture`
Expected: PASS — 6 tests (4 pre-existing + 2 new).

- [ ] **Step 5: Commit**

```bash
cd gui/src-tauri && cargo clippy --all-targets -- -D warnings && cargo fmt
git add gui/src-tauri/src/personas.rs
git commit -m "feat(vox): serve announcer art via reserved persona_image keys (VOX-F09, D6)

Reserved __vox__ / __vox_booth__ keys resolve before the workspace manifest,
so a personas.yml cannot repaint the console's own face — the announcer is
chrome, not a roster persona, and the operator must never mistake it for one.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

# Phase D — Frontend

### Task 12: Types and the store slice

**Files:**
- Modify: `gui/ui/src/types.ts`, `gui/ui/src/store.ts`
- Test: `gui/ui/src/store.test.ts`

**Interfaces:**
- Consumes: `AnnounceDto`/`AnnouncerStatus` shapes (Task 10).
- Produces: store fields `voxState`, `voxLine`, `voxLog`, `voxMuted`, `voxReason`; actions `applyAnnounce`, `announceDone`, `setVoxMuted`, `setVoxAvailability`; `VOX_LOG_CAP`.

- [ ] **Step 1: Write the failing test**

Append to `gui/ui/src/store.test.ts`:

```ts
describe("VOX announcer slice", () => {
  beforeEach(() => useGui.getState().reset());

  const spoken = (utterance: string): Announce => ({
    state: "speaking", utterance, verb: "Lease expired", agent: "coder-1",
    severity: "warn", suppressed_reason: null, ts: 1,
  });
  const muted = (utterance: string): Announce => ({
    ...spoken(utterance), state: "suppressed", suppressed_reason: "muted",
  });

  it("a spoken announcement sets SPEAKING and the live line", () => {
    useGui.getState().applyAnnounce(spoken("Coder. Lease expired."));
    expect(useGui.getState().voxState).toBe("speaking");
    expect(useGui.getState().voxLine).toBe("Coder. Lease expired.");
  });

  it("a suppressed announcement logs but never becomes the live line", () => {
    useGui.getState().applyAnnounce(muted("Coder. Lease expired."));
    expect(useGui.getState().voxState).not.toBe("speaking");
    expect(useGui.getState().voxLine).toBeNull();
    expect(useGui.getState().voxLog[0].suppressed_reason).toBe("muted");
  });

  it("announceDone returns to READY without clearing the last line", () => {
    useGui.getState().applyAnnounce(spoken("Coder. Lease expired."));
    useGui.getState().announceDone();
    expect(useGui.getState().voxState).toBe("ready");
    expect(useGui.getState().voxLine).toBe("Coder. Lease expired.");
  });

  it("the log is newest-first and ring-capped", () => {
    for (let i = 0; i < VOX_LOG_CAP + 10; i++) {
      useGui.getState().applyAnnounce(spoken(`line ${i}`));
    }
    const log = useGui.getState().voxLog;
    expect(log).toHaveLength(VOX_LOG_CAP);
    expect(log[0].utterance).toBe(`line ${VOX_LOG_CAP + 9}`);
  });

  it("muted and offline outrank speaking in the rendered state", () => {
    useGui.getState().setVoxMuted(true);
    expect(useGui.getState().voxState).toBe("muted");
    useGui.getState().setVoxAvailability(false, "agent-voice is disabled");
    expect(useGui.getState().voxState).toBe("offline");
    expect(useGui.getState().voxReason).toBe("agent-voice is disabled");
  });
});
```

Add `import type { Announce } from "./types";` and `VOX_LOG_CAP` to the file's existing imports from `./store`.

- [ ] **Step 2: Run test to verify it fails**

Run: `cd gui/ui && npm test -- store.test.ts`
Expected: FAIL — `applyAnnounce is not a function`.

- [ ] **Step 3: Add the types**

Append to `gui/ui/src/types.ts`:

```ts
/** Mirrors `AnnounceDto` — one announcer decision (spec VOX-F01/F08). */
export interface Announce {
  state: "speaking" | "suppressed";
  utterance: string;
  verb: string;
  agent: string;
  severity: string;
  suppressed_reason: string | null;
  ts: number;
}

/** Mirrors the Rust `AnnouncerStatus` from `announcer_status`. */
export interface AnnouncerStatus {
  available: boolean;
  reason: string | null;
  muted: boolean;
}

/** The four rendered strip states (spec VOX-F01). */
export type VoxState = "ready" | "speaking" | "muted" | "offline";
```

- [ ] **Step 4: Add the store slice**

In `gui/ui/src/store.ts`, add the cap and extend the state:

```ts
/** Voice Log ring-buffer cap (spec VOX-F08). */
export const VOX_LOG_CAP = 200;
```

Add to `GuiState` and `BaseState`:

```ts
  voxState: VoxState;
  voxLine: string | null;
  voxLog: Announce[];      // newest-first (spec VOX-F08)
  voxMuted: boolean;
  voxAvailable: boolean;
  voxReason: string | null;
```

Add to `INITIAL`:

```ts
  voxState: "ready",
  voxLine: null,
  voxLog: [],
  voxMuted: false,
  voxAvailable: true,
  voxReason: null,
```

Add the actions to the store body. The precedence helper is the single place the four states are ranked — components never re-derive it:

```ts
/** Rank the strip state (spec VOX-F01). Offline outranks muted outranks
 *  speaking: the operator must see the *blocking* condition, not the one that
 *  would have applied if nothing were blocking. */
function voxRank(available: boolean, muted: boolean, speaking: boolean): VoxState {
  if (!available) return "offline";
  if (muted) return "muted";
  return speaking ? "speaking" : "ready";
}

  applyAnnounce: (a) =>
    set((s) => {
      const log = [a, ...s.voxLog].slice(0, VOX_LOG_CAP);
      const spoke = a.state === "speaking";
      return {
        voxLog: log,
        // A suppressed line was never uttered, so it must not become the
        // "last thing said" — that would misreport silence as speech.
        voxLine: spoke ? a.utterance : s.voxLine,
        voxState: voxRank(s.voxAvailable, s.voxMuted, spoke),
      };
    }),

  announceDone: () =>
    set((s) => ({ voxState: voxRank(s.voxAvailable, s.voxMuted, false) })),

  setVoxMuted: (muted) =>
    set((s) => ({ voxMuted: muted, voxState: voxRank(s.voxAvailable, muted, false) })),

  setVoxAvailability: (available, reason) =>
    set((s) => ({
      voxAvailable: available,
      voxReason: reason,
      voxState: voxRank(available, s.voxMuted, false),
    })),
```

Declare the action signatures in `GuiState`:

```ts
  applyAnnounce: (a: Announce) => void;
  announceDone: () => void;
  setVoxMuted: (muted: boolean) => void;
  setVoxAvailability: (available: boolean, reason: string | null) => void;
```

Import `Announce` and `VoxState` from `./types`.

- [ ] **Step 5: Run tests to verify they pass**

Run: `cd gui/ui && npm test -- store.test.ts`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add gui/ui/src/types.ts gui/ui/src/store.ts gui/ui/src/store.test.ts
git commit -m "feat(vox): announcer types + store slice (VOX-F01, F08, N03)

The store ranks the four strip states in one helper so components never
re-derive it, and a suppressed announcement never becomes the live line — that
would report silence as speech. No utterance text is composed here (D3).

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 13: `api.ts` — the `announce` listener and command wrappers

**Files:**
- Modify: `gui/ui/src/api.ts`
- Test: `gui/ui/src/api.test.ts` (create if absent; otherwise append)

**Interfaces:**
- Consumes: store actions (Task 12).
- Produces: `setAnnouncerMuted(muted)`, `announcerStatus()`, and two new `listen` subscriptions inside `initListeners`.

- [ ] **Step 1: Write the failing test**

Create `gui/ui/src/api.test.ts`:

```ts
import { beforeEach, describe, expect, it, vi } from "vitest";

const listeners: Record<string, (e: { payload: unknown }) => void> = {};
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (name: string, cb: (e: { payload: unknown }) => void) => {
    listeners[name] = cb;
    return () => {};
  }),
}));
const invoked: Array<[string, unknown]> = [];
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args: unknown) => {
    invoked.push([cmd, args]);
    if (cmd === "announcer_status") return { available: false, reason: "nope", muted: true };
    if (cmd === "set_announcer_muted") return (args as { muted: boolean }).muted;
    return null;
  }),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));

import { announcerStatus, initListeners, setAnnouncerMuted } from "./api";
import { useGui } from "./store";

describe("announcer IPC", () => {
  beforeEach(() => {
    useGui.getState().reset();
    invoked.length = 0;
  });

  it("an announce event lands in the store", async () => {
    await initListeners();
    listeners["announce"]({
      payload: {
        state: "speaking", utterance: "Coder. Lease expired.", verb: "Lease expired",
        agent: "coder-1", severity: "warn", suppressed_reason: null, ts: 1,
      },
    });
    expect(useGui.getState().voxState).toBe("speaking");
    expect(useGui.getState().voxLog).toHaveLength(1);
  });

  it("announce_done returns the strip to ready", async () => {
    await initListeners();
    listeners["announce"]({
      payload: {
        state: "speaking", utterance: "x", verb: "v", agent: "a",
        severity: "warn", suppressed_reason: null, ts: 1,
      },
    });
    listeners["announce_done"]({ payload: null });
    expect(useGui.getState().voxState).toBe("ready");
  });

  it("announcerStatus mirrors availability and mute into the store", async () => {
    await announcerStatus();
    expect(useGui.getState().voxState).toBe("offline");
    expect(useGui.getState().voxReason).toBe("nope");
    expect(useGui.getState().voxMuted).toBe(true);
  });

  it("setAnnouncerMuted invokes the command and mirrors the applied value", async () => {
    await setAnnouncerMuted(true);
    expect(invoked).toContainEqual(["set_announcer_muted", { muted: true }]);
    expect(useGui.getState().voxMuted).toBe(true);
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cd gui/ui && npm test -- api.test.ts`
Expected: FAIL — `does not provide an export named 'announcerStatus'`.

- [ ] **Step 3: Implement the wiring**

In `gui/ui/src/api.ts`, add inside `initListeners` (after the `watcher_error` subscription):

```ts
  unlisten.push(
    await listen<Announce>("announce", (e) => {
      useGui.getState().applyAnnounce(e.payload);
    }),
  );
  unlisten.push(
    // Playback finished (payload = an error string when it failed). The strip
    // leaves SPEAKING on process exit, not a timer (spec §9).
    await listen<string | null>("announce_done", (e) => {
      useGui.getState().announceDone();
      if (e.payload) useGui.getState().setVoxAvailability(false, e.payload);
    }),
  );
```

Add the command wrappers at the end of the file:

```ts
/** Persist + apply the VOX mute flag (spec VOX-F07). */
export async function setAnnouncerMuted(muted: boolean): Promise<void> {
  const applied = await invoke<boolean>("set_announcer_muted", { muted });
  useGui.getState().setVoxMuted(applied);
}

/** Re-probe `agent-voice` and mirror the result (spec VOX-N05). Called on
 *  mount and after a failure — never on a timer, so a missing binary cannot
 *  become a retry storm. */
export async function announcerStatus(): Promise<AnnouncerStatus> {
  const s = await invoke<AnnouncerStatus>("announcer_status");
  useGui.getState().setVoxAvailability(s.available, s.reason);
  useGui.getState().setVoxMuted(s.muted);
  return s;
}
```

Add `Announce` and `AnnouncerStatus` to the type import list at the top.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd gui/ui && npm test -- api.test.ts`
Expected: PASS — 4 tests.

- [ ] **Step 5: Commit**

```bash
git add gui/ui/src/api.ts gui/ui/src/api.test.ts
git commit -m "feat(vox): announce listener + mute/status command wrappers (VOX-F06, F07, N05)

announce_done drives the strip out of SPEAKING, so the visual state tracks
real playback rather than a guessed duration. Status is re-probed on mount and
after failures only — never on a timer, so a missing binary cannot become a
retry storm.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 14: The `VoxStrip` component and its theme CSS

Port class names and CSS **verbatim** from `gui/design/vox-strip.html` (the `.vox` block, lines ~71-138).

**Files:**
- Create: `gui/ui/src/components/VoxStrip.tsx`
- Modify: `gui/ui/src/theme.css` (append the `.vox` block)
- Test: `gui/ui/src/components/VoxStrip.test.tsx`

**Interfaces:**
- Consumes: store slice (Task 12), `setAnnouncerMuted`/`announcerStatus` (Task 13), `personaImage("__vox__")` (Task 11).
- Produces: `<VoxStrip />` rendering `.vox[data-state][data-muted]`, and an `onOpenLog` callback prop consumed by Task 15.

- [ ] **Step 1: Write the failing test**

Create `gui/ui/src/components/VoxStrip.test.tsx`:

```tsx
import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import VoxStrip from "./VoxStrip";
import { useGui } from "../store";

const setAnnouncerMuted = vi.fn(async (m: boolean) => {
  useGui.getState().setVoxMuted(m);
});
vi.mock("../api", () => ({
  setAnnouncerMuted: (m: boolean) => setAnnouncerMuted(m),
  announcerStatus: vi.fn(async () => ({ available: true, reason: null, muted: false })),
  personaImage: vi.fn(async () => "data:image/png;base64,AA"),
}));

const strip = () => document.querySelector(".vox") as HTMLElement;

describe("VoxStrip", () => {
  beforeEach(() => {
    useGui.getState().reset();
    setAnnouncerMuted.mockClear();
  });

  it("renders READY with a standing-by placeholder", () => {
    render(<VoxStrip />);
    expect(strip().dataset.state).toBe("ready");
    expect(screen.getByText(/ready/i)).toBeInTheDocument();
  });

  it("renders SPEAKING with the live utterance", () => {
    render(<VoxStrip />);
    useGui.getState().applyAnnounce({
      state: "speaking", utterance: "Coder. Lease expired.", verb: "Lease expired",
      agent: "coder-1", severity: "warn", suppressed_reason: null, ts: 1,
    });
    expect(strip().dataset.state).toBe("speaking");
    expect(screen.getByText("Coder. Lease expired.")).toBeInTheDocument();
  });

  it("renders OFFLINE with the reason as a title", () => {
    render(<VoxStrip />);
    useGui.getState().setVoxAvailability(false, "agent-voice is disabled");
    expect(strip().dataset.state).toBe("offline");
    expect(strip().getAttribute("title")).toContain("agent-voice is disabled");
  });

  it("the mute control is a labeled aria-pressed button that round-trips", async () => {
    render(<VoxStrip />);
    const btn = screen.getByRole("button", { name: /mute announcer/i });
    expect(btn).toHaveAttribute("aria-pressed", "false");
    await userEvent.click(btn);
    expect(setAnnouncerMuted).toHaveBeenCalledWith(true);
    expect(strip().dataset.state).toBe("muted");
    expect(
      screen.getByRole("button", { name: /unmute announcer/i }),
    ).toHaveAttribute("aria-pressed", "true");
  });

  it("the utterance line is an aria-live region so the announcer works with sound off", () => {
    render(<VoxStrip />);
    const line = document.querySelector(".vox .line") as HTMLElement;
    expect(line.getAttribute("aria-live")).toBe("polite");
  });
});
```

If `@testing-library/user-event` is not already a devDependency, install it: `cd gui/ui && npm i -D @testing-library/user-event`.

- [ ] **Step 2: Run test to verify it fails**

Run: `cd gui/ui && npm test -- VoxStrip.test.tsx`
Expected: FAIL — `Failed to resolve import "./VoxStrip"`.

- [ ] **Step 3: Write the component**

Create `gui/ui/src/components/VoxStrip.tsx`:

```tsx
// The VOX announcer strip (spec VOX-F01/D4) — global chrome, present in all
// four views so mute is reachable the instant something speaks that the
// operator did not want spoken.
//
// Markup and class names are ported verbatim from gui/design/vox-strip.html so
// the ported theme.css styles it identically. This component renders state and
// text it is GIVEN; it composes no utterance and plays no audio (spec D3).

import { useEffect } from "react";
import { useGui } from "../store";
import { announcerStatus, personaImage, setAnnouncerMuted } from "../api";

/** Reserved persona_image key for the announcer's face (spec D6). */
const VOX_AVATAR_KEY = "__vox__";

const STATE_LABEL: Record<string, string> = {
  ready: "READY",
  speaking: "SPEAKING",
  muted: "MUTED",
  offline: "OFFLINE",
};

export default function VoxStrip({ onOpenLog }: { onOpenLog?: () => void }) {
  const state = useGui((s) => s.voxState);
  const line = useGui((s) => s.voxLine);
  const muted = useGui((s) => s.voxMuted);
  const reason = useGui((s) => s.voxReason);
  const face = useGui((s) => s.personas[VOX_AVATAR_KEY]);

  // Probe the backend once on mount, and fetch the face. Never on a timer
  // (VOX-N05): a missing binary must not become a retry storm.
  useEffect(() => {
    void announcerStatus().catch(() => {});
    void personaImage(VOX_AVATAR_KEY).catch(() => {});
  }, []);

  const title = state === "offline" && reason ? `VOX offline — ${reason}` : "Open the voice log";

  return (
    <div
      className="vox"
      data-state={state}
      data-muted={String(muted)}
      title={title}
      onClick={onOpenLog}
    >
      <div className="face">
        {/* A missing asset degrades to the styled empty chip, never a broken
            image (spec VOX-F09). */}
        {face ? <img src={face} alt="" /> : null}
        <div className="eyes" />
      </div>
      <div className="body">
        <div className="lab">
          VOX <span className="state">{STATE_LABEL[state] ?? "READY"}</span>
        </div>
        {/* aria-live so the announcer is usable with sound off (VOX-N08). */}
        <div className="line" aria-live="polite">
          {line ?? "— standing by"}
        </div>
      </div>
      <div className="wave" aria-hidden="true">
        <i /><i /><i /><i /><i />
      </div>
      <button
        className="mute"
        aria-label={muted ? "Unmute announcer" : "Mute announcer"}
        aria-pressed={muted}
        onClick={(e) => {
          e.stopPropagation(); // don't also open the log
          void setAnnouncerMuted(!muted);
        }}
      >
        <svg className="on" viewBox="0 0 24 24" aria-hidden="true">
          <path d="M4 9v6h4l5 4V5L8 9H4z" />
          <path d="M16.5 8.5a5 5 0 0 1 0 7" />
          <path d="M19.5 5.5a9 9 0 0 1 0 13" />
        </svg>
        <svg className="off" viewBox="0 0 24 24" aria-hidden="true">
          <path d="M4 9v6h4l5 4V5L8 9H4z" />
          <path d="M17 9.5l4 5" />
          <path d="M21 9.5l-4 5" />
        </svg>
      </button>
    </div>
  );
}
```

- [ ] **Step 4: Port the CSS**

Append to `gui/ui/src/theme.css` the `.vox` block from `gui/design/vox-strip.html` (the section commented `---- THE VOX STRIP (new in P3d) ----` through the `prefers-reduced-motion` block). Add `--vox:#6cc8ff;` to the existing `:root`. Copy it verbatim — it is the approved visual source of truth — and keep the reduced-motion block (VOX-N08).

- [ ] **Step 5: Run tests to verify they pass**

Run: `cd gui/ui && npm test -- VoxStrip.test.tsx`
Expected: PASS — 5 tests.

- [ ] **Step 6: Commit**

```bash
git add gui/ui/src/components/VoxStrip.tsx gui/ui/src/components/VoxStrip.test.tsx gui/ui/src/theme.css gui/ui/package.json gui/ui/package-lock.json
git commit -m "feat(vox): VoxStrip chrome component + ported theme CSS (VOX-F01, F09, N08)

Markup and CSS ported verbatim from the approved mockup. The utterance line is
an aria-live region and mute is a labeled aria-pressed control, so the
announcer is fully usable with sound off — which is also how a screen-reader
user experiences it.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 15: The `VoiceLog` panel

**Files:**
- Create: `gui/ui/src/components/VoiceLog.tsx`
- Test: `gui/ui/src/components/VoiceLog.test.tsx`

**Interfaces:**
- Consumes: `voxLog` (Task 12), `personaImage("__vox_booth__")` (Task 11).
- Produces: `<VoiceLog onClose={() => void} />`.

- [ ] **Step 1: Write the failing test**

Create `gui/ui/src/components/VoiceLog.test.tsx`:

```tsx
import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import VoiceLog from "./VoiceLog";
import { useGui } from "../store";
import type { Announce } from "../types";

vi.mock("../api", () => ({ personaImage: vi.fn(async () => "data:image/jpeg;base64,AA") }));

const row = (over: Partial<Announce>): Announce => ({
  state: "speaking", utterance: "Coder. Lease expired.", verb: "Lease expired",
  agent: "coder-1", severity: "warn", suppressed_reason: null, ts: 1, ...over,
});

describe("VoiceLog", () => {
  beforeEach(() => useGui.getState().reset());

  it("lists spoken rows newest-first", () => {
    useGui.getState().applyAnnounce(row({ utterance: "first" }));
    useGui.getState().applyAnnounce(row({ utterance: "second" }));
    render(<VoiceLog />);
    const rows = document.querySelectorAll(".log .row");
    expect(rows[0].textContent).toContain("second");
  });

  it("marks a suppressed row with its reason and does not present it as spoken", () => {
    useGui.getState().applyAnnounce(
      row({ state: "suppressed", suppressed_reason: "already announced (onset dedupe)" }),
    );
    render(<VoiceLog />);
    const r = document.querySelector(".log .row") as HTMLElement;
    expect(r.classList.contains("suppressed")).toBe(true);
    expect(r.textContent).toContain("already announced (onset dedupe)");
  });

  it("shows running spoken and suppressed counts", () => {
    useGui.getState().applyAnnounce(row({}));
    useGui.getState().applyAnnounce(row({ state: "suppressed", suppressed_reason: "muted" }));
    useGui.getState().applyAnnounce(row({ state: "suppressed", suppressed_reason: "muted" }));
    render(<VoiceLog />);
    expect(screen.getByText(/1 spoken · 2 suppressed/)).toBeInTheDocument();
  });

  it("renders an empty state rather than a bare panel", () => {
    render(<VoiceLog />);
    expect(screen.getByText(/nothing announced yet/i)).toBeInTheDocument();
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cd gui/ui && npm test -- VoiceLog.test.tsx`
Expected: FAIL — `Failed to resolve import "./VoiceLog"`.

- [ ] **Step 3: Write the component**

Create `gui/ui/src/components/VoiceLog.tsx`:

```tsx
// The Voice Log (spec VOX-F08) — what VOX said, AND what it suppressed with the
// reason. That second half is the point: without it a silent announcer is
// indistinguishable from a broken one.
//
// Markup/classes ported from gui/design/vox-strip.html (.panel/.log/.row).

import { useEffect } from "react";
import { useGui } from "../store";
import { personaImage } from "../api";

/** Reserved persona_image key for the booth backdrop (spec D6). */
const VOX_BOOTH_KEY = "__vox_booth__";

function stamp(ts: number): string {
  const d = new Date(ts);
  const p = (n: number) => String(n).padStart(2, "0");
  return `${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`;
}

/** Severity → the row's stripe class. Taken from the DTO, never inferred from
 *  the wording of the utterance (spec VOX-N03). */
const SEV: Record<string, string> = { danger: "danger", warn: "warn", ok: "ok" };

export default function VoiceLog({ onClose }: { onClose?: () => void }) {
  const log = useGui((s) => s.voxLog);
  const booth = useGui((s) => s.personas[VOX_BOOTH_KEY]);

  useEffect(() => {
    void personaImage(VOX_BOOTH_KEY).catch(() => {});
  }, []);

  const spoken = log.filter((r) => r.state === "speaking").length;
  const suppressed = log.length - spoken;

  return (
    <section className="panel voicelog">
      {booth ? <div className="bg" style={{ backgroundImage: `url(${booth})` }} /> : null}
      <div className="inner">
        <div className="ph">
          <h2>Voice Log</h2>
          <span className="cnt">
            {spoken} spoken · {suppressed} suppressed
          </span>
          {onClose ? (
            <button className="close" aria-label="Close voice log" onClick={onClose}>
              ✕
            </button>
          ) : null}
        </div>
        {log.length === 0 ? (
          <p className="empty">Nothing announced yet — VOX speaks only on alerts and failures.</p>
        ) : (
          <div className="log">
            {log.map((r, i) => (
              <div
                key={`${r.ts}-${i}`}
                className={r.suppressed_reason ? "row suppressed" : "row"}
                data-sev={SEV[r.severity] ?? "warn"}
              >
                <span className="t">{stamp(r.ts)}</span>
                <span className="v">{r.verb}</span>
                {r.suppressed_reason ? (
                  <span className="why">
                    {r.utterance} — suppressed: {r.suppressed_reason}
                  </span>
                ) : (
                  <span className="u">{r.utterance}</span>
                )}
              </div>
            ))}
          </div>
        )}
      </div>
    </section>
  );
}
```

Append the `.panel` / `.ph` / `.log` / `.row` CSS from `gui/design/vox-strip.html` to `theme.css`, namespaced under `.voicelog` so it cannot collide with the Deck's panels. Add `.voicelog .empty` and `.voicelog .close` styling consistent with the existing chrome.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd gui/ui && npm test -- VoiceLog.test.tsx`
Expected: PASS — 4 tests.

- [ ] **Step 5: Commit**

```bash
git add gui/ui/src/components/VoiceLog.tsx gui/ui/src/components/VoiceLog.test.tsx gui/ui/src/theme.css
git commit -m "feat(vox): Voice Log with suppressed-line auditing (VOX-F08)

Suppressed events are listed with their reason, not hidden. Without that a
silent announcer is indistinguishable from a broken one — the operator can see
that VOX heard the event and chose not to speak, and why.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

### Task 16: Mount the strip in `TopNav` across all four views

**Files:**
- Modify: `gui/ui/src/components/TopNav.tsx`
- Test: `gui/ui/src/App.test.tsx`

**Interfaces:**
- Consumes: `<VoxStrip />` (Task 14), `<VoiceLog />` (Task 15).
- Produces: the strip in `.head` and the log toggled from it.

- [ ] **Step 1: Write the failing test**

Append to `gui/ui/src/App.test.tsx` (extend the existing `vi.mock("./api", …)` factory with `setAnnouncerMuted`, `announcerStatus`, and `personaImage` stubs first):

```tsx
  it("the VOX strip is present in every view", async () => {
    const arena = (await import("./fixtures/arena.json")).default as unknown as Arena;
    useGui.getState().applyInitial({
      workspace: "/tmp/ws", arena, feed: [], selected: null,
    });
    const { rerender } = render(<App />);
    for (const view of ["arena", "armory", "hud", "deck"] as const) {
      useGui.getState().setView(view);
      rerender(<App />);
      expect(
        document.querySelector(".vox"),
        `VOX strip missing in the ${view} view`,
      ).toBeTruthy();
    }
  });
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cd gui/ui && npm test -- App.test.tsx`
Expected: FAIL — `VOX strip missing in the arena view`.

- [ ] **Step 3: Mount it**

In `gui/ui/src/components/TopNav.tsx`, import both components and add local log state:

```tsx
import { useState } from "react";
import VoxStrip from "./VoxStrip";
import VoiceLog from "./VoiceLog";
```

Inside the component, add `const [logOpen, setLogOpen] = useState(false);` and render the strip between the `<nav className="tabs">` block and `<div className="hud">`:

```tsx
      <VoxStrip onOpenLog={() => setLogOpen((v) => !v)} />
      {logOpen ? (
        <div className="voxlog-pop">
          <VoiceLog onClose={() => setLogOpen(false)} />
        </div>
      ) : null}
```

Add to `theme.css`:

```css
/* Voice Log popover — anchored under the VOX strip in the header chrome. */
.voxlog-pop{position:absolute;top:100%;right:22px;z-index:40;width:min(560px,calc(100vw - 44px))}
```

`.head` is already `position:relative`, so the popover anchors correctly. Because `TopNav` renders in all four view modes (including the `hud-full`/`deck-full` layouts), no per-view work is needed.

- [ ] **Step 4: Run the full frontend suite**

Run: `cd gui/ui && npm test`
Expected: PASS — all suites, including the pre-existing App/store tests.

- [ ] **Step 5: Commit**

```bash
git add gui/ui/src/components/TopNav.tsx gui/ui/src/App.test.tsx gui/ui/src/theme.css
git commit -m "feat(vox): mount the VOX strip in TopNav across all four views (VOX-F01, D4)

TopNav renders in every view mode including the HUD and Deck full-page
layouts, so mounting here satisfies D4's requirement that mute be reachable
from wherever the operator is standing.

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
```

---

# Phase E — Gates

### Task 17: Golden fixture, version bump, full gate and live smoke

**Files:**
- Modify: `gui/ui/src/fixtures/arena.json` (regenerated)
- Modify: the four version sites (`Cargo.toml`, `gui/src-tauri/Cargo.toml`, `gui/src-tauri/tauri.conf.json`, `gui/ui/package.json`)
- Modify: `CHANGELOG.md`

**Interfaces:**
- Consumes: everything.
- Produces: v0.8.0, green gate, verified audio.

- [ ] **Step 1: Add the utterance-pinning test**

Add to `gui/src-tauri/src/announcer.rs` `mod tests`:

```rust
    #[test]
    fn utterances_are_pinned_for_every_spoken_kind() {
        // VOX-N03: speech is user-visible content, so it is pinned exactly like
        // every other rendered value. A wording change must be a deliberate
        // edit here, not a silent drift.
        let mut a = Announcer::new();
        let mut arena = crate::dto::test_support::empty_arena();
        arena.roster = vec![]; // no roster → callsign falls back to the id
        arena.alerts = vec![
            alert("coder-1", "lease", "warn"),
            alert("worker-2", "down", "danger"),
            alert("overlord", "loop", "warn"),
        ];
        let said: Vec<String> = a
            .observe_snapshot(&arena)
            .iter()
            .map(compose)
            .collect();
        assert_eq!(
            said,
            vec![
                "coder-1. Lease expired.".to_string(),
                "worker-2. Agent down.".to_string(),
                "overlord. Loop guard.".to_string(),
            ]
        );
    }
```

Run: `cd gui/src-tauri && cargo test utterances_are_pinned -- --nocapture`
Expected: PASS.

- [ ] **Step 2: Regenerate the golden fixture and confirm it is current**

Run: `cd gui/src-tauri && cargo test golden_fixture -- --nocapture`
Expected: PASS. If the fixture regenerator is a test that rewrites the file, run it, then `git diff gui/ui/src/fixtures/arena.json` — P3d adds no `ArenaDto` fields, so **the diff should be empty**. A non-empty diff means something changed the DTO unintentionally; investigate before proceeding.

- [ ] **Step 3: Bump all four version sites to 0.8.0**

```bash
cd /Users/gestas/Prototypes/agent-orchestrator/drover
grep -rn '0\.7\.0' Cargo.toml gui/src-tauri/Cargo.toml gui/src-tauri/tauri.conf.json gui/ui/package.json
```

Edit each to `0.8.0`. Add a `CHANGELOG.md` entry:

```markdown
## v0.8.0 — VOX announcer & persona polish

- **VOX announcer** — a sparse spoken announcer over the central `agent-voice`
  CLI. Speaks on alert onset (down / bottleneck / lease / loop / idle) and on
  `task_fail` / `lease_expired` / `loop_break` / objective-complete; everything
  else stays silent. Global cooldown, burst coalescing, and a 12-per-minute
  ceiling bound both noise and spend.
- **VOX chrome strip** in all four views — announcer face, live state, last
  utterance, mute. Mute persists GUI-locally and defaults to unmuted.
- **Voice Log** — what was said and what was suppressed, with the reason.
- **Honest degradation** — a missing or disabled `agent-voice` renders OFFLINE
  with a reason; the announcer is never a startup dependency.
- **Removed** the dead `Persona::voice` field (declared and unread since P3a).
  Manifests carrying `voice:` still load.
```

- [ ] **Step 4: Run the full joined gate**

Run: `./gate.sh`
Expected: `GATE GREEN`. Nothing proceeds until it is.

- [ ] **Step 5: Live in-browser smoke (T-21) — jsdom cannot see audio or layout**

```bash
cd gui/ui && npm run tauri dev
```

Against a real test workspace, verify each of these by hand:
1. The VOX strip renders in all four views and does not shift the tablist.
2. `agent-voice status` reports ready → strip shows READY.
3. Force an eligible event (e.g. `drover task cancel <id>` to produce a fail, or stop an agent to trigger a `down` alert). **Confirm audible speech**, that the strip lights SPEAKING for the real duration of the audio, and that it returns to READY when playback ends — not before.
4. Confirm the utterance names the agent and its task title, and contains no `t-` id.
5. Click mute mid-run; confirm the next eligible event is silent and appears in the Voice Log marked `muted`.
6. Restart the app; confirm mute persisted.
7. Temporarily set `agent_voice_path` in `prefs.json` to a bad path and relaunch; confirm the strip shows OFFLINE with a hover reason and the rest of the GUI is unaffected.
8. Narrow the window toward 1280 wide; confirm no text overflows the strip (VOX-N10).

- [ ] **Step 6: Commit and merge**

```bash
git add -A
git commit -m "chore(p3d): pin utterances, bump to v0.8.0, changelog

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"

git checkout master
git merge --no-ff p3d-vox-announcer -m "Merge P3d: VOX announcer & persona polish (v0.8.0)

Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
git tag -a v0.8.0 -m "P3d — VOX announcer & persona polish"
```

---

## Self-Review

**Spec coverage:** every `VOX-` requirement maps to a task — F01→14/16, F02→4/5, F03→4, F04→7, F05→6, F06→9/10, F07→3/12/14, F08→12/15, F09→11/14, F10→1; N01→10 (observer-only by construction), N02→10, N03→12/17, N04→9, N05→9/13, N06→2, N07→9, N08→14, N09→8, N10→17 smoke. Spec §8's `security` invariant → Task 1. §10's IPC surface → Tasks 3/10.

**Known deviations from the spec, deliberate:**
- The spec's §12 said `watcher.rs` gains a call into the announcer. **It does not** — `TauriSink` already receives both the `ArenaDto` and the `FeedItemDto` batch and holds the `AppHandle`, so hooking there leaves the watcher untouched and its four existing tests unperturbed. Strictly better; noted here rather than silently diverging.
- The spec implied one `announce` event; the plan adds a second, `announce_done`, because the SPEAKING state must be released by real process exit rather than a timer (§9 requires this and a single event cannot express it).
- `alert_verb` is a second small map beside `verb_of`. This is **not** a doctrine violation: alert kinds (`down`/`bottleneck`/`lease`/`loop`/`idle`) are a genuinely different vocabulary from chronicle kinds and `verb_of` has no entries for them. Feed events still go through `verb_of` exactly as §7 requires.

**Open item for the executor:** `gui/design/vox-strip.html` demonstrates the coalescing tail as `(+3 more)` appended to the spoken text. Confirm during the smoke that hearing "plus three more" is actually useful; if it grates, the follow-up is to keep the tail in the Voice Log only. Non-blocking.
