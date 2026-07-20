#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! drover-gui: a read-only observer of one drover workspace (P3a).
//! The DB is the bus — this backend is a second reader of .drover/herd.db.
//! No write-shaped command exists in this slice (spec GUI-N01).

mod announcer;
mod appstate;
mod dto;
mod personas;
mod watcher;

use announcer::Availability;
use appstate::{load_prefs, push_recent, save_prefs, AppPrefs};
use drover::util::fmt_ago;
use dto::{
    build_arena_dto, feed_item, AnnounceDto as ArenaAnnounce, ArenaDto, FeedItemDto, BACKFILL_CAP,
};
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager, State};
use watcher::{spawn_watcher, EventSink, WatcherHandle};

struct Gui {
    watcher: Mutex<Option<WatcherHandle>>,
    data_dir: PathBuf,
    pub vox: Arc<Mutex<announcer::Announcer>>,
}

/// Map an announcer verdict to the wire DTO. `ts` is wall-clock millis so the
/// Voice Log can stamp rows without deriving anything itself.
fn announce_dto(v: &announcer::Verdict) -> ArenaAnnounce {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    ArenaAnnounce {
        state: if v.suppressed.is_none() {
            "speaking"
        } else {
            "suppressed"
        }
        .into(),
        utterance: v.utterance.clone(),
        verb: v.candidate.verb.clone(),
        agent: v.candidate.agent_id.clone(),
        severity: v.candidate.severity.clone(),
        suppressed_reason: v.suppressed.map(|s| s.reason().to_string()),
        ts: now,
    }
}

/// Gate a candidate batch against the shared announcer and resolve the bin to
/// speak the survivor with, in one lock — pure aside from the mutex, so it is
/// testable without an `AppHandle`. Two review findings drove this shape:
///
/// - The bin comes from the SAME locked `Announcer` that produced the
///   verdicts, not a separately-resolved field on the caller. That makes the
///   old `TauriSink.voice_bin`/`Announcer.availability` split-brain
///   structurally impossible: a verdict can only be `speaking` (i.e.
///   `availability == Ready`) when `voice_bin` was set at the same call site
///   that set `availability`, so a resolved bin always accompanies it.
/// - `cands` is passed to `gate` UNCONDITIONALLY, including when empty.
///   `Announcer::gate` deliberately flushes its `pending` backlog on an
///   empty batch too (its own doc comment: "so a muted/offline/rate-
///   ceilinged/coalesced stretch never permanently silences a standing
///   condition"); short-circuiting before calling it — as the previous
///   `TauriSink::announce` did — meant a backlog built up while muted could
///   only ever flush on the NEXT new candidate, not promptly once the gate
///   lifted.
fn gate_and_resolve(
    vox: &Mutex<announcer::Announcer>,
    cands: Vec<announcer::Candidate>,
) -> (Vec<announcer::Verdict>, Option<PathBuf>) {
    // Recover from a poisoned lock rather than dropping every future
    // candidate silently: a panic on some OTHER thread while holding this
    // lock must not permanently disable the announcer with no operator-
    // facing signal (review finding: every `vox` lock failure was swallowed).
    let mut v = vox.lock().unwrap_or_else(|e| e.into_inner());
    let verdicts = v.gate(cands, std::time::Instant::now());
    (verdicts, v.voice_bin.clone())
}

/// The production sink: pushes DTOs to the webview AND drives the announcer.
///
/// The announcer hooks here rather than inside `watcher.rs` because this is the
/// one place that already receives both halves of a tick (the ArenaDto and the
/// FeedItemDto batch) and holds the AppHandle needed to emit. `watcher.rs` stays
/// untouched.
struct TauriSink {
    app: AppHandle,
    vox: Arc<Mutex<announcer::Announcer>>,
}

impl TauriSink {
    /// Gate a batch of candidates, emit one `announce` per verdict, and speak
    /// the one that survived — on the blocking pool, never on this thread
    /// (VOX-N02: the watcher poll must not wait on ElevenLabs).
    fn announce(&self, cands: Vec<announcer::Candidate>) {
        let (verdicts, bin) = gate_and_resolve(&self.vox, cands);
        for v in &verdicts {
            let _ = self.app.emit("announce", announce_dto(v));
        }
        let Some(spoken) = verdicts.into_iter().find(|v| v.suppressed.is_none()) else {
            return;
        };
        let Some(bin) = bin else {
            // Should not happen — `availability` and `voice_bin` are set
            // together everywhere — but a `speaking` DTO was just emitted,
            // so the strip must not be left stuck in SPEAKING forever with
            // no matching `announce_done` (VOX-N03 data honesty). No child
            // process was ever spawned for this verdict, so the in-flight
            // flag `gate` set for it (Important review finding) must be
            // cleared here too, or `gate` would refuse to pop `pending`
            // forever waiting for a `speech_finished()` that would never
            // come.
            {
                let mut v = self.vox.lock().unwrap_or_else(|e| e.into_inner());
                v.speech_finished();
            }
            let _ = self.app.emit(
                "announce_done",
                Some("agent-voice binary not resolved".to_string()),
            );
            return;
        };
        let app = self.app.clone();
        let vox = self.vox.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let result = speak_blocking(&bin, &spoken.utterance);
            {
                let mut v = vox.lock().unwrap_or_else(|e| e.into_inner());
                if let Err(reason) = &result {
                    v.availability = Availability::Unavailable(reason.clone());
                }
                // The child process has now actually exited (success or
                // failure) — only now may `gate` pop another item off
                // `pending` (Important review finding: no in-flight guard
                // let a second `agent-voice say` start once the fixed
                // VOX_COOLDOWN_MS cooldown timer alone ran out, while this
                // one was still audibly playing).
                v.speech_finished();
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
        let cands = {
            let mut vox = self.vox.lock().unwrap_or_else(|e| e.into_inner());
            vox.observe_snapshot(dto, std::time::Instant::now())
        };
        self.announce(cands);
    }
    fn events(&self, batch: &[FeedItemDto]) {
        let _ = self.app.emit("events", batch);
        let cands = {
            let mut vox = self.vox.lock().unwrap_or_else(|e| e.into_inner());
            vox.observe_events(batch)
        };
        self.announce(cands);
    }
    fn error(&self, message: &str) {
        let _ = self.app.emit("watcher_error", message);
    }
}

#[derive(Serialize)]
struct RecentsDto {
    recents: Vec<String>,
    last_valid: Option<String>,
}

#[derive(Serialize)]
struct InitialPayload {
    workspace: String,
    arena: ArenaDto,
    feed: Vec<FeedItemDto>,
    /// The GUI-local persisted hero selection (spec GUI-N03), if any — the
    /// webview re-anchors it against the fresh roster (app-data only, read-only).
    selected: Option<String>,
}

fn valid_workspace(path: &str) -> bool {
    Path::new(path).join(".drover").exists()
}

/// Recents pruned to still-valid workspaces (GUI-F01).
#[tauri::command]
fn list_recents(gui: State<'_, Gui>) -> RecentsDto {
    let prefs = load_prefs(&gui.data_dir);
    let recents: Vec<String> = prefs
        .recents
        .into_iter()
        .filter(|p| valid_workspace(p))
        .collect();
    let last_valid = prefs.last.filter(|p| valid_workspace(p));
    save_prefs(
        &gui.data_dir,
        &AppPrefs {
            recents: recents.clone(),
            last: last_valid.clone(),
            selected: prefs.selected,
            drover_path: prefs.drover_path,
            announcer_muted: prefs.announcer_muted,
            agent_voice_path: prefs.agent_voice_path,
        },
    );
    RecentsDto {
        recents,
        last_valid,
    }
}

/// Validate → swap watcher → return the initial paint (GUI-F01/F02/F08).
#[tauri::command]
fn open_workspace(
    app: AppHandle,
    gui: State<'_, Gui>,
    path: String,
) -> Result<InitialPayload, String> {
    let workspace = drover::find_workspace_from(Path::new(&path)).map_err(|e| format!("{e:#}"))?;
    let store = drover::store::Store::open_read_only(&drover::db_path(&workspace))
        .map_err(|e| format!("{e:#}"))?;
    let snap =
        drover::snapshot::Snapshot::load(&store, &workspace).map_err(|e| format!("{e:#}"))?;
    let arena = build_arena_dto(&snap, &workspace);
    // Backfill the chronicle with the most-recent events, each ago-stamped
    // against the same `now` the arena snapshot derived (spec D7).
    let events = store
        .recent_events(BACKFILL_CAP)
        .map_err(|e| format!("{e:#}"))?;
    // The backfill's max event id — handed to the watcher so it seeds its
    // cursor from here, not the live max. Closes the event-gap race: anything
    // written between this read and the watcher's first read is still tailed.
    let backfill_max = events.last().map(|e| e.id).unwrap_or(0);
    let feed: Vec<FeedItemDto> = events
        .iter()
        .map(|ev| {
            let mut f = feed_item(ev);
            f.ago = fmt_ago(f.ts, arena.now);
            f
        })
        .collect();
    drop(store); // the watcher opens its own read-only connection

    // Swap: old watcher stops (join) before the new one starts — no bleed.
    let mut slot = gui.watcher.lock().unwrap();
    if let Some(old) = slot.take() {
        old.stop();
    }
    // Re-resolve AND re-probe together (review finding: the bin used to be
    // resolved fresh here but only `voice_bin` was updated — `availability`
    // stayed whatever startup had probed, so a binary that appeared/vanished
    // between launch and this open was misreported until some unrelated
    // later `announcer_status` call happened to catch up). Both land on the
    // announcer in the same lock as `reset()`, so no announcer state (VOX-F03)
    // and no stale availability/bin pairing survives a workspace change.
    let vox = gui.vox.clone();
    {
        let mut v = vox.lock().unwrap_or_else(|e| e.into_inner());
        v.reset();
        probe_and_seed_voice(&gui, &mut v);
    }
    *slot = Some(spawn_watcher(
        workspace.clone(),
        backfill_max,
        Box::new(TauriSink { app, vox }),
    ));

    let mut prefs = load_prefs(&gui.data_dir);
    let selected = prefs.selected.clone();
    push_recent(&mut prefs, &workspace.display().to_string());
    save_prefs(&gui.data_dir, &prefs);

    Ok(InitialPayload {
        workspace: workspace.display().to_string(),
        arena,
        feed,
        selected,
    })
}

#[tauri::command]
fn persona_image(gui: State<'_, Gui>, class: String) -> Option<String> {
    let prefs = load_prefs(&gui.data_dir);
    let workspace = prefs.last.as_deref().map(PathBuf::from)?;
    personas::persona_data_url(&workspace, &class)
}

/// Persist the GUI-local hero selection (spec GUI-N03 — never in herd.db).
#[tauri::command]
fn set_selected_hero(gui: State<'_, Gui>, id: String) {
    let mut prefs = load_prefs(&gui.data_dir);
    prefs.selected = Some(id);
    save_prefs(&gui.data_dir, &prefs);
}

/// Persist the VOX mute flag (spec VOX-F07). Returns the applied value so the
/// webview never guesses at what landed on disk.
#[tauri::command]
fn set_announcer_muted(gui: State<'_, Gui>, muted: bool) -> bool {
    let mut prefs = load_prefs(&gui.data_dir);
    prefs.announcer_muted = muted;
    save_prefs(&gui.data_dir, &prefs);
    let mut v = gui.vox.lock().unwrap_or_else(|e| e.into_inner());
    v.muted = muted;
    muted
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
struct AnnouncerStatus {
    available: bool,
    reason: Option<String>,
    muted: bool,
}

/// Pure `Availability` -> `AnnouncerStatus` mapping, extracted so a swapped
/// bool or a mis-mapped arm is caught by a test instead of being invisible
/// behind the `State<'_, Gui>` parameter on the command (review finding:
/// `announcer_status` had zero test coverage for this three-arm mapping).
fn announcer_status_of(availability: Availability, muted: bool) -> AnnouncerStatus {
    match availability {
        Availability::Ready => AnnouncerStatus {
            available: true,
            reason: None,
            muted,
        },
        Availability::Disabled => AnnouncerStatus {
            available: false,
            reason: Some("agent-voice is disabled".into()),
            muted,
        },
        Availability::Unavailable(r) => AnnouncerStatus {
            available: false,
            reason: Some(r),
            muted,
        },
    }
}

/// Re-probe the backend and report it (spec §10). Called on mount and after a
/// failure — never on a timer (VOX-N05: no retry storm).
#[tauri::command]
fn announcer_status(gui: State<'_, Gui>) -> AnnouncerStatus {
    let muted = load_prefs(&gui.data_dir).announcer_muted;
    let availability = {
        let mut v = gui.vox.lock().unwrap_or_else(|e| e.into_inner());
        probe_and_seed_voice(&gui, &mut v);
        v.muted = muted;
        v.availability.clone()
    };
    announcer_status_of(availability, muted)
}

/// Token-free supervisor verbs the GUI may shell out (spec D9). Maps a stable
/// action KEY to its `drover` argv prefix. Deliberately EXCLUDES every
/// session-token-gated agent-identity/integration verb (send/receive/claim/
/// done/pass/fail) — N02.
const ALLOWED: &[(&str, &[&str])] = &[
    ("goal_set", &["goal", "set"]),
    ("goal_done", &["goal", "done"]),
    ("plan", &["plan"]),
    ("create", &["create"]),
    ("prompt", &["prompt"]),
    ("nudge", &["nudge"]),
    ("respawn", &["respawn"]),
    ("task_requeue", &["task", "requeue"]),
    ("task_cancel", &["task", "cancel"]),
    ("leave", &["leave"]),
    ("up", &["up"]),
    ("up_fresh", &["up", "--fresh"]),
];

fn lookup_allowed(verb: &str) -> Option<&'static [&'static str]> {
    ALLOWED.iter().find(|(k, _)| *k == verb).map(|(_, p)| *p)
}

#[derive(Serialize)]
struct ActionOutcome {
    ok: bool,
    code: i32,
    stdout: String,
    stderr: String,
}

/// The open workspace (from GUI prefs). Err when none is open.
fn workspace_path(gui: &Gui) -> Result<PathBuf, String> {
    load_prefs(&gui.data_dir)
        .last
        .map(PathBuf::from)
        .ok_or_else(|| "no workspace open".to_string())
}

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
///
/// The `enabled=` line is matched by prefix + case-insensitive value rather
/// than an exact-line string, so a future spacing/casing change in the script
/// fails loudly (probe reports `Unavailable`/`Ready` honestly) instead of
/// silently missing the match and reporting `Ready` for a disabled voice
/// (review finding: probe_agent_voice enabled=false detection).
fn probe_agent_voice(bin: &Path) -> Availability {
    match std::process::Command::new(bin).arg("status").output() {
        Ok(out) if out.status.success() => {
            let text = String::from_utf8_lossy(&out.stdout);
            let disabled = text.lines().any(|l| {
                l.trim()
                    .to_ascii_lowercase()
                    .strip_prefix("enabled=")
                    .map(|v| v == "false")
                    .unwrap_or(false)
            });
            if disabled {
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

/// Resolve `agent-voice` and probe it, writing `availability` and `voice_bin`
/// into the SAME `Announcer` lock TOGETHER, from the one place that ever does
/// so. `main()`'s `.setup()`, `open_workspace`, and `announcer_status` all
/// call this rather than each independently resolving+probing+assigning —
/// review finding: with three separate call sites doing the same two
/// assignments, the pairing `gate_and_resolve` depends on ("a `speaking`
/// verdict always has a bin") was only a convention, unpinned by any test at
/// the sites themselves; dropping one field's write at any ONE of the three
/// would have silently reopened the split-brain. Centralizing makes that
/// structurally impossible instead.
fn probe_and_seed_voice(gui: &Gui, v: &mut announcer::Announcer) {
    let bin = resolve_agent_voice_bin(gui);
    let availability = match &bin {
        Ok(b) => probe_agent_voice(b),
        Err(e) => Availability::Unavailable(e.clone()),
    };
    v.availability = availability;
    v.voice_bin = bin.ok();
}

/// Speak one utterance, blocking until playback finishes. The caller runs this
/// on the blocking pool (VOX-N02) — the SPEAKING state is driven by this
/// process exiting, not by a timer, because ElevenLabs latency varies (§9).
///
/// `agent-voice say` exits 0 and prints `voice_disabled=true` on stdout
/// instead of speaking when the operator's central voice is off (script
/// `command_say`: `if not voice_enabled(): print("voice_disabled=true");
/// return 0`) — that is a silent refusal, not success, so it must not be
/// mapped to `Ok(())` (review finding: speak_blocking reports success when
/// agent-voice silently refused to speak).
fn speak_blocking(bin: &Path, text: &str) -> Result<(), String> {
    let argv = agent_voice_argv("say", text)?;
    match std::process::Command::new(bin).args(&argv).output() {
        Ok(out) if out.status.success() => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            if stdout.lines().any(|l| l.trim() == "voice_disabled=true") {
                Err("agent-voice say: voice_disabled=true (central voice is disabled; nothing was spoken)".to_string())
            } else {
                Ok(())
            }
        }
        Ok(out) => Err(format!(
            "agent-voice say exited {}: {}",
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stderr).trim()
        )),
        Err(e) => Err(format!("failed to spawn agent-voice: {e}")),
    }
}

/// Spawn `drover` with an argv array (NO shell interpolation). `cwd` is the
/// workspace so the child's `find_workspace()` resolves. A spawn failure is
/// itself an honest failed outcome (N07), never a silent no-op.
fn run_drover(bin: &Path, cwd: Option<&Path>, prefix: &[&str], args: &[String]) -> ActionOutcome {
    let mut cmd = std::process::Command::new(bin);
    if let Some(d) = cwd {
        cmd.current_dir(d);
    }
    cmd.args(prefix).args(args);
    match cmd.output() {
        Ok(out) => ActionOutcome {
            ok: out.status.success(),
            code: out.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        },
        Err(e) => ActionOutcome {
            ok: false,
            code: -1,
            stdout: String::new(),
            stderr: format!("failed to spawn drover: {e}"),
        },
    }
}

/// Allow-listed supervisor-verb runner (spec D3/D9). async so long verbs
/// (up/respawn) don't block the webview; the blocking spawn runs on the
/// Tauri blocking pool.
#[tauri::command]
async fn herd_action(
    gui: State<'_, Gui>,
    verb: String,
    args: Vec<String>,
) -> Result<ActionOutcome, String> {
    let prefix = lookup_allowed(&verb).ok_or_else(|| format!("action not allowed: {verb}"))?;
    let bin = resolve_drover_bin(&gui)?;
    let ws = workspace_path(&gui)?;
    tauri::async_runtime::spawn_blocking(move || run_drover(&bin, Some(&ws), prefix, &args))
        .await
        .map_err(|e| format!("action task failed: {e}"))
}

#[derive(Deserialize)]
struct AgentSpec {
    id: String,
    role: String,
    runtime: Option<String>,
}

/// Write a composed squad to `.drover/teams/<name>.yaml` in-proc (D3 — no DB
/// handle). Returns the written path.
#[tauri::command]
fn save_team(gui: State<'_, Gui>, name: String, agents: Vec<AgentSpec>) -> Result<String, String> {
    let ws = workspace_path(&gui)?;
    let team = drover::teams::TeamConfig {
        name,
        runtime: drover::teams::Runtime::default(),
        agents: agents
            .into_iter()
            .map(|a| drover::teams::TeamAgent {
                id: a.id,
                role: a.role,
                runtime: a.runtime.map(|c| drover::teams::runtime_for(&c)),
            })
            .collect(),
    };
    drover::teams::save_team(&ws, &team)
        .map(|p| p.display().to_string())
        .map_err(|e| format!("{e:#}"))
}

#[derive(Deserialize)]
struct LoadoutSpec {
    class: String,
    runtime: Option<String>,
    model: Option<String>,
    doctrine: Option<String>,
    perks: Vec<String>,
    gear: Vec<String>,
    subagents: Vec<String>,
}

/// Persist a whole class loadout atomically via `loadout::save` (D3 — no DB).
#[tauri::command]
fn save_loadout(gui: State<'_, Gui>, spec: LoadoutSpec) -> Result<(), String> {
    let ws = workspace_path(&gui)?;
    let lo = drover::loadout::Loadout {
        class: spec.class.clone(),
        emblem: drover::loadout::default_emblem(&spec.class).to_string(),
        runtime: spec.runtime.map(|c| drover::teams::runtime_for(&c)),
        model: spec.model,
        doctrine: spec.doctrine,
        perks: spec.perks,
        gear: spec.gear,
        subagents: spec.subagents,
    };
    drover::loadout::save(&ws, &lo).map_err(|e| format!("{e:#}"))
}

/// Per-runtime capability flags derived from `loadout::cli_caps` (N09) — the ONE
/// source the compose slot + loadout editor gate on (never a re-encoded table).
/// `model` is true iff the CLI exposes a `--model` flag (droid ⇒ false).
#[derive(Serialize)]
struct Caps {
    model: bool,
    mcp: bool,
    subagents: bool,
}

#[derive(Serialize)]
struct OptionSources {
    roles: Vec<String>,
    runtimes: Vec<String>,
    models: Vec<String>,
    mcp: Vec<String>,
    subagents: Vec<String>,
    caps: std::collections::BTreeMap<String, Caps>,
}

/// Option sources for the compose slot + loadout editor — the SAME pub crate
/// reads the TUI armory uses (N09), never a re-encoded copy. `caps` carries the
/// per-runtime cli_caps flags so the webview gates model/gear/subagents honestly.
#[tauri::command]
fn loadout_options(gui: State<'_, Gui>) -> Result<OptionSources, String> {
    let ws = workspace_path(&gui)?;
    let runtimes = drover::loadout::installed_runtimes();
    let caps = runtimes
        .iter()
        .map(|rt| {
            let c = drover::loadout::cli_caps(rt);
            (
                rt.clone(),
                Caps {
                    model: c.model_flag.is_some(),
                    mcp: c.mcp,
                    subagents: c.subagents,
                },
            )
        })
        .collect();
    Ok(OptionSources {
        roles: drover::roles::list_roles(&ws),
        runtimes,
        models: drover::loadout::MODEL_PRESETS
            .iter()
            .map(|s| s.to_string())
            .collect(),
        mcp: drover::loadout::available_mcp_servers(),
        subagents: drover::loadout::available_subagents(&ws),
        caps,
    })
}

/// The named team files under `.drover/teams/` — backs the DEPLOY overwrite
/// warning (Task 11). Wraps the EXISTING crate fn `drover::teams::list_teams`.
#[tauri::command]
fn list_teams(gui: State<'_, Gui>) -> Result<Vec<String>, String> {
    let ws = workspace_path(&gui)?;
    Ok(drover::teams::list_teams(&ws))
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .setup(|app| {
            let data_dir = app
                .path()
                .app_data_dir()
                .expect("no app-data dir on this platform");
            let gui = Gui {
                watcher: Mutex::new(None),
                data_dir,
                vox: Arc::new(Mutex::new(announcer::Announcer::new())),
            };
            // Seed the announcer's mute flag and probe agent-voice once at
            // startup — never a startup DEPENDENCY (VOX-N05): a missing or
            // broken binary degrades to an honest Unavailable, not a failure
            // to launch. `announcer_status` re-probes later, on mount.
            {
                let mut v = gui.vox.lock().unwrap_or_else(|e| e.into_inner());
                v.muted = load_prefs(&gui.data_dir).announcer_muted;
                probe_and_seed_voice(&gui, &mut v);
            }
            app.manage(gui);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_recents,
            open_workspace,
            persona_image,
            set_selected_hero,
            set_announcer_muted,
            announcer_status,
            herd_action,
            save_team,
            save_loadout,
            loadout_options,
            list_teams
        ])
        .run(tauri::generate_context!())
        .expect("error while running drover-gui");
}

#[cfg(test)]
mod deck_tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn allow_list_includes_goal_done_and_rejects_agent_verbs() {
        // supervisor verbs present
        assert_eq!(lookup_allowed("goal_done"), Some(&["goal", "done"][..]));
        assert_eq!(lookup_allowed("respawn"), Some(&["respawn"][..]));
        assert_eq!(lookup_allowed("up_fresh"), Some(&["up", "--fresh"][..]));
        // session-token-gated agent-identity/integration verbs are NOT keys (N02/D9)
        for banned in [
            "send",
            "receive",
            "claim",
            "done",
            "pass",
            "fail",
            "task_claim",
            "task_done",
            "task_pass",
            "task_fail",
        ] {
            assert!(
                lookup_allowed(banned).is_none(),
                "{banned} must not be allow-listed"
            );
        }
    }

    #[test]
    fn resolve_bin_prefers_configured_then_path_then_errors() {
        let tmp = tempfile::tempdir().unwrap();
        // a fake `drover` executable file
        let bin = tmp.path().join("drover");
        std::fs::write(&bin, "#!/bin/sh\n").unwrap();
        let bin_str = bin.to_string_lossy().to_string();

        // configured path that exists wins
        assert_eq!(
            resolve_bin("drover", Some(&bin_str), None, None).unwrap(),
            bin
        );
        // PATH scan finds it when unconfigured
        assert_eq!(
            resolve_bin("drover", None, Some(tmp.path().as_os_str()), None).unwrap(),
            bin
        );
        // missing everywhere → typed, actionable error
        let empty = tempfile::tempdir().unwrap();
        let err = resolve_bin("drover", None, Some(empty.path().as_os_str()), None).unwrap_err();
        assert!(err.contains("Couldn't find the drover CLI"), "got {err}");
    }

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
        assert!(
            err.contains("agent-voice"),
            "error should name the binary: {err}"
        );
    }

    #[test]
    fn run_drover_surfaces_nonzero_exit_and_stderr() {
        // drive `sh` as a stand-in child: prefix ++ args form the argv (no shell string).
        let boom = run_drover(
            Path::new("sh"),
            None,
            &["-c"],
            &["echo boom >&2; exit 2".to_string()],
        );
        assert!(!boom.ok);
        assert_eq!(boom.code, 2);
        assert!(boom.stderr.contains("boom"));
        // positive control
        let ok = run_drover(Path::new("sh"), None, &["-c"], &["echo hi".to_string()]);
        assert!(ok.ok);
        assert_eq!(ok.code, 0);
        assert!(ok.stdout.contains("hi"));
    }

    #[test]
    fn caps_map_reflects_cli_caps_per_runtime() {
        // The caps map `loadout_options` builds mirrors `loadout::cli_caps`
        // exactly (N09) — claude is fully capable; droid exposes no --model flag
        // and no gear/subagents. Drives the SAME derivation the command uses.
        let claude = drover::loadout::cli_caps("claude");
        let c = Caps {
            model: claude.model_flag.is_some(),
            mcp: claude.mcp,
            subagents: claude.subagents,
        };
        assert!(
            c.model && c.mcp && c.subagents,
            "claude caps should be {{true,true,true}}"
        );

        let droid = drover::loadout::cli_caps("droid");
        let d = Caps {
            model: droid.model_flag.is_some(),
            mcp: droid.mcp,
            subagents: droid.subagents,
        };
        assert!(!d.model, "droid exposes no --model flag");
        assert!(!d.mcp && !d.subagents, "droid has no gear/subagents");
    }

    #[test]
    fn list_teams_returns_saved_team_names() {
        // `list_teams` wraps the EXISTING crate fn; a team written by save_team
        // (Task 1) shows up in the listing.
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        std::fs::create_dir_all(ws.join(".drover")).unwrap();
        let team = drover::teams::TeamConfig {
            name: "strike".into(),
            runtime: drover::teams::Runtime::default(),
            agents: vec![drover::teams::TeamAgent {
                id: "orchestrator".into(),
                role: "orchestrator".into(),
                runtime: None,
            }],
        };
        drover::teams::save_team(ws, &team).unwrap();
        let names = drover::teams::list_teams(ws);
        assert!(names.iter().any(|n| n == "strike"), "got {names:?}");
    }

    #[test]
    fn save_team_command_maps_writer_error_to_err_string() {
        // The save_team command maps any in-proc-writer error to Err(String)
        // (T-06 / N07 — no silent no-op). Drive the writer's failure path with
        // the SAME formatting the command uses and confirm a message surfaces.
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        std::fs::create_dir_all(ws.join(".drover")).unwrap();
        let bad = drover::teams::TeamConfig {
            name: "bad".into(),
            runtime: drover::teams::Runtime::default(),
            agents: vec![drover::teams::TeamAgent {
                id: "x".into(),
                role: "wizard".into(),
                runtime: None,
            }],
        };
        let out: Result<String, String> = drover::teams::save_team(ws, &bad)
            .map(|p| p.display().to_string())
            .map_err(|e| format!("{e:#}"));
        let msg = out.unwrap_err();
        assert!(msg.contains("unknown role"), "got {msg}");
    }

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
            for needle in [
                "api_key",
                "apikey",
                "elevenlabs",
                "voice_id",
                "token",
                "secret",
            ] {
                assert!(!lower.contains(needle), "credential-ish argv element: {a}");
            }
        }
    }

    #[test]
    fn a_missing_binary_probes_as_unavailable_not_ready() {
        // VOX-N05: absence is a first-class state, never a startup failure.
        // Uses a TempDir-scoped path (owner-only permissions, unique per run)
        // rather than a bare std::env::temp_dir() join: on a world-writable
        // /tmp (the default on Linux) a planted file at a predictable shared
        // path would actually be spawned by this test instead of hitting the
        // "missing binary" branch (review finding: shared temp dir probe test).
        let dir = tempfile::tempdir().unwrap();
        let ghost = dir.path().join("definitely-not-agent-voice");
        match probe_agent_voice(&ghost) {
            Availability::Unavailable(reason) => assert!(!reason.is_empty()),
            other => panic!("expected Unavailable, got {other:?}"),
        }
    }

    #[test]
    fn probe_agent_voice_treats_disabled_value_case_insensitively() {
        // Strengthened matching (review finding: enabled=false detection was
        // an exact-line match with no fallback): prefix + case-insensitive
        // value, so a harmless future casing change in the script still gates
        // correctly instead of silently reporting Ready for a disabled voice.
        let tmp = tempfile::tempdir().unwrap();
        let bin = write_fake_agent_voice(
            tmp.path(),
            "#!/bin/sh\necho active=default\necho Enabled=FALSE\nexit 0\n",
        );
        assert_eq!(probe_agent_voice(&bin), Availability::Disabled);
    }

    /// Write an executable stub standing in for `agent-voice` (VOX safety
    /// rule: the real `agent-voice say` is a paid ElevenLabs call and must
    /// never run in a test). Unix-only — this crate targets macOS/Linux dev
    /// machines, matching the rest of the announcer test suite.
    #[cfg(unix)]
    fn write_fake_agent_voice(dir: &Path, script: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let bin = dir.join("agent-voice");
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        bin
    }

    #[test]
    #[cfg(unix)]
    fn speak_blocking_treats_voice_disabled_stdout_as_a_failure_not_success() {
        // Regression for the Important review finding: speak_blocking reports
        // success when agent-voice silently refused to speak. The real
        // `command_say` (script lines 228-230) prints `voice_disabled=true`
        // and exits 0 — a stub reproduces exactly that shape.
        let tmp = tempfile::tempdir().unwrap();
        let bin =
            write_fake_agent_voice(tmp.path(), "#!/bin/sh\necho voice_disabled=true\nexit 0\n");
        let err = speak_blocking(&bin, "Coder. Lease expired.").expect_err(
            "a voice_disabled=true stdout line must not be reported as a spoken utterance",
        );
        assert!(err.contains("voice_disabled"), "got {err}");
    }

    #[test]
    #[cfg(unix)]
    fn speak_blocking_reports_ok_when_the_stub_actually_speaks() {
        // Positive control for the fix above: a normal exit-0 run (no
        // voice_disabled marker) still reports success.
        let tmp = tempfile::tempdir().unwrap();
        let bin = write_fake_agent_voice(tmp.path(), "#!/bin/sh\necho spoken=true\nexit 0\n");
        speak_blocking(&bin, "Coder. Lease expired.").expect("stub run should report success");
    }

    #[test]
    fn verdicts_map_to_announce_dtos_with_honest_states() {
        use announcer::{Announcer, Suppress};
        let mut a = Announcer::new();
        // Prime the announcer on an alert-free baseline first (VOX-F02c): the
        // very first `observe_snapshot` call always adopts whatever it sees
        // as silent baseline state rather than announcing it (see
        // `announcer::tests::the_first_observation_after_construction_primes_silently`),
        // so the lease alert below must arrive on the SECOND observation to
        // be a genuine transition and actually produce a candidate.
        a.observe_snapshot(
            &crate::dto::test_support::empty_arena(),
            std::time::Instant::now(),
        );

        let mut arena = crate::dto::test_support::empty_arena();
        arena.alerts = vec![crate::dto::AlertDto {
            severity: "warn".into(),
            agent: "coder-1".into(),
            kind: "lease".into(),
            head: "coder-1 lease".into(),
            body: String::new(),
        }];

        let cands = a.observe_snapshot(&arena, std::time::Instant::now());
        let verdicts = a.gate(cands, std::time::Instant::now());
        let dtos: Vec<_> = verdicts.iter().map(announce_dto).collect();

        assert_eq!(dtos.len(), 1);
        assert_eq!(dtos[0].state, "speaking");
        assert_eq!(dtos[0].verb, "Lease expiring");
        assert_eq!(dtos[0].agent, "coder-1");
        assert!(dtos[0].suppressed_reason.is_none());
        // Minor finding: half of announce_dto's mapping (utterance, severity,
        // ts) previously went unasserted — a dropped composed line, a
        // wrong-field severity, or a hard-coded ts: 0 would all have stayed
        // green.
        assert_eq!(dtos[0].utterance, "coder-1. Lease expiring.");
        assert_eq!(dtos[0].severity, "warn");
        assert!(dtos[0].ts > 0, "ts should be a real wall-clock stamp");

        // A muted verdict maps to the muted state and carries its reason.
        a.muted = true;
        let cands2 = a.observe_events(&[crate::dto::FeedItemDto {
            id: 2,
            ts: 0,
            ago: String::new(),
            kind: "lease_expired".into(),
            verb: "LEASE EXPIRED".into(),
            color_class: String::new(),
            agent: Some("coder-1".into()),
            detail: None,
            task_id: None,
        }]);
        let v2 = a.gate(cands2, std::time::Instant::now());
        let d2 = announce_dto(&v2[0]);
        assert_eq!(d2.state, "suppressed");
        assert_eq!(
            d2.suppressed_reason.as_deref(),
            Some(Suppress::Muted.reason())
        );
    }

    #[test]
    fn gate_and_resolve_flushes_a_muted_backlog_on_a_later_empty_batch() {
        // Important finding: TauriSink::announce used to early-return before
        // ever calling `gate` when the incoming batch was empty — which is
        // the overwhelming majority of watcher ticks. That defeated
        // Announcer::gate's documented backlog invariant (VOX-F03): a
        // standing condition swallowed while muted only flushed once some
        // UNRELATED new candidate happened to arrive, not promptly once the
        // gate lifted. `gate_and_resolve` must call `gate` unconditionally,
        // so a later call with an EMPTY batch (no new candidate at all)
        // still flushes what was backlogged while muted.
        let vox: Mutex<announcer::Announcer> = Mutex::new(announcer::Announcer::new());
        let cand = announcer::Candidate {
            agent_id: "coder-1".into(),
            agent_name: "Coder".into(),
            verb: "Lease expiring".into(),
            task_title: None,
            severity: "warn".into(),
        };
        {
            let mut v = vox.lock().unwrap();
            v.muted = true;
        }
        let (first, _) = gate_and_resolve(&vox, vec![cand.clone()]);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].suppressed, Some(announcer::Suppress::Muted));

        {
            let mut v = vox.lock().unwrap();
            v.muted = false;
        }
        // No new candidate arrives — this mirrors the watcher's ordinary
        // empty tick.
        let (second, _) = gate_and_resolve(&vox, Vec::new());
        assert_eq!(
            second.len(),
            1,
            "the muted backlog must flush on an empty batch once unmuted, not wait for a new candidate"
        );
        assert!(second[0].suppressed.is_none());
        assert_eq!(second[0].candidate.agent_id, "coder-1");
    }

    #[test]
    fn gate_and_resolve_only_reports_speaking_when_a_bin_is_resolved() {
        // Important finding: TauriSink.voice_bin and Announcer.availability
        // used to be resolved independently, so `gate` could return a
        // `speaking` verdict (availability caught up via announcer_status)
        // while the sink's own cached voice_bin was still None from
        // construction time — announce() would then return before
        // spawn_blocking, and no announce_done would ever be emitted,
        // sticking the strip in SPEAKING forever. gate_and_resolve reads the
        // bin from the SAME locked Announcer it gates against, so the two
        // can never diverge.
        let vox: Mutex<announcer::Announcer> = Mutex::new(announcer::Announcer::new());
        let bin_path = PathBuf::from("/usr/local/bin/agent-voice");
        {
            let mut v = vox.lock().unwrap();
            v.availability = Availability::Ready;
            v.voice_bin = Some(bin_path.clone());
        }
        let cand = announcer::Candidate {
            agent_id: "coder-1".into(),
            agent_name: "Coder".into(),
            verb: "Lease expiring".into(),
            task_title: None,
            severity: "warn".into(),
        };
        let (verdicts, bin) = gate_and_resolve(&vox, vec![cand]);
        assert_eq!(verdicts.len(), 1);
        assert!(
            verdicts[0].suppressed.is_none(),
            "availability is Ready, so this verdict is speaking"
        );
        assert_eq!(
            bin,
            Some(bin_path),
            "a speaking verdict must be paired with the resolved bin, from the same lock"
        );
    }

    #[test]
    fn gate_and_resolve_reports_unavailable_and_no_bin_when_the_binary_is_unresolved() {
        // Companion/negative control: when `availability` is Unavailable
        // (the honest state when resolve_agent_voice_bin fails), gate must
        // suppress and no bin should be reported either — the two fields
        // move together.
        let vox: Mutex<announcer::Announcer> = Mutex::new(announcer::Announcer::new());
        {
            let mut v = vox.lock().unwrap();
            v.availability = Availability::Unavailable("no agent-voice on this machine".into());
            v.voice_bin = None;
        }
        let cand = announcer::Candidate {
            agent_id: "coder-1".into(),
            agent_name: "Coder".into(),
            verb: "Lease expiring".into(),
            task_title: None,
            severity: "warn".into(),
        };
        let (verdicts, bin) = gate_and_resolve(&vox, vec![cand]);
        assert_eq!(verdicts.len(), 1);
        assert_eq!(
            verdicts[0].suppressed,
            Some(announcer::Suppress::Unavailable)
        );
        assert!(bin.is_none());
    }

    #[test]
    fn announcer_status_of_maps_all_three_availability_arms_honestly() {
        // Minor finding: the three-arm Availability -> AnnouncerStatus
        // mapping had zero test coverage; a swapped bool or a Disabled arm
        // reporting available: true would have been invisible.
        let ready = announcer_status_of(Availability::Ready, false);
        assert_eq!(
            ready,
            AnnouncerStatus {
                available: true,
                reason: None,
                muted: false,
            }
        );

        let disabled = announcer_status_of(Availability::Disabled, true);
        assert_eq!(
            disabled,
            AnnouncerStatus {
                available: false,
                reason: Some("agent-voice is disabled".into()),
                muted: true,
            }
        );

        let unavailable =
            announcer_status_of(Availability::Unavailable("no binary found".into()), false);
        assert_eq!(
            unavailable,
            AnnouncerStatus {
                available: false,
                reason: Some("no binary found".into()),
                muted: false,
            }
        );
    }

    #[test]
    fn resolve_agent_voice_bin_reads_the_agent_voice_prefs_field_not_drover_path() {
        // resolve_agent_voice_bin's body is a copy of resolve_drover_bin
        // differing only by name/prefs-field; neither had a test, so a
        // copy-paste that read prefs.drover_path instead would be invisible
        // (review finding: resolve_agent_voice_bin has zero test coverage).
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("data");
        let bin_dir = tmp.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let bin = bin_dir.join("agent-voice");
        std::fs::write(&bin, "#!/bin/sh\n").unwrap();

        save_prefs(
            &data_dir,
            &AppPrefs {
                agent_voice_path: Some(bin.to_string_lossy().to_string()),
                drover_path: Some("/definitely/not/agent-voice".to_string()),
                ..Default::default()
            },
        );

        let gui = Gui {
            watcher: Mutex::new(None),
            data_dir,
            vox: Arc::new(Mutex::new(announcer::Announcer::new())),
        };
        assert_eq!(resolve_agent_voice_bin(&gui).unwrap(), bin);
    }

    #[test]
    #[cfg(unix)]
    fn probe_and_seed_voice_writes_availability_and_voice_bin_together() {
        // Minor finding: `availability`/`voice_bin` were previously set
        // together by convention at THREE independent call sites (main()'s
        // `.setup()`, `open_workspace`, `announcer_status`) with no test
        // pinning the pairing at any of them — dropping one field's write at
        // any single site would have silently reopened the split-brain
        // `gate_and_resolve` exists to make impossible. All three now go
        // through this ONE function, so pinning it here covers all three.
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("data");
        let bin = write_fake_agent_voice(
            tmp.path(),
            "#!/bin/sh\necho active=default\necho enabled=true\nexit 0\n",
        );
        save_prefs(
            &data_dir,
            &AppPrefs {
                agent_voice_path: Some(bin.to_string_lossy().to_string()),
                ..Default::default()
            },
        );
        let gui = Gui {
            watcher: Mutex::new(None),
            data_dir,
            vox: Arc::new(Mutex::new(announcer::Announcer::new())),
        };

        let mut v = announcer::Announcer::new();
        probe_and_seed_voice(&gui, &mut v);
        assert_eq!(
            v.voice_bin,
            Some(bin),
            "a resolvable, working bin must be recorded"
        );
        assert_eq!(v.availability, Availability::Ready);
    }
}
