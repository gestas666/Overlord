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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager, State};
use watcher::{spawn_watcher, EventSink, WatcherHandle};

struct Gui {
    watcher: Mutex<Option<WatcherHandle>>,
    data_dir: PathBuf,
    pub vox: Arc<Mutex<announcer::Announcer>>,
    /// Guards against overlapping `agent-voice status` probes piling up on
    /// Tauri's blocking pool (see `reprobe_if_stale`). `Arc<AtomicBool>`
    /// rather than a plain field behind `vox`'s lock: the spawned probe
    /// task must be able to clear it from a different thread, after the
    /// subprocess exits, without re-taking the announcer lock for that.
    probe_in_flight: Arc<AtomicBool>,
}

/// Map an announcer verdict to the wire DTO. `ts` is wall-clock millis so the
/// Voice Log can stamp rows without deriving anything itself.
fn announce_dto(v: &announcer::Verdict) -> ArenaAnnounce {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    ArenaAnnounce {
        id: v.id,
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

/// Re-probe `agent-voice` if the announcer's availability is stale
/// (`Unavailable` or `Disabled`) and there is at least one eligible
/// candidate to speak in this batch (MUST-FIX 1, whole-branch review: a
/// single transient `agent-voice say` failure — or a startup probe that
/// happened to miss a not-yet-mounted binary — used to latch
/// `Availability` one-way; nothing ever re-probed, so VOX stayed silent
/// for the rest of the session with no in-app recovery beyond quitting).
///
/// Gated on `cands` being non-empty rather than run unconditionally is
/// what makes this "a re-probe on the next eligible utterance, not a
/// timer" (VOX-N05 forbids polling): `TauriSink::snapshot`/`events` call
/// `announce` on every ~25ms watcher tick, almost all of them with an
/// EMPTY candidate batch, so gating here means this does not run on those
/// ticks at all.
///
/// THREADING (round-2 independent-verifier finding: this doc comment used
/// to claim the probe "never blocks the watcher thread for longer than
/// the two short lock acquisitions below" — false. `probe_voice` spawns
/// `agent-voice status` SYNCHRONOUSLY (measured ~67ms on the verifier's
/// machine, ~2.7 poll ticks) and this function used to call it INLINE.
/// The caller is `TauriSink::announce`, which is called from
/// `EventSink::snapshot`/`events` — both run on the `drover-gui-watcher`
/// poll thread (see `watcher.rs::run`'s `emit_all` closure). So the
/// watcher thread sat blocked for the whole child lifetime on every
/// eligible batch, forever when availability is `Disabled` — agent-voice's
/// documented default, so this was the COMMON case, not an edge. That is
/// exactly the class of defect Phase C fixed for the *other* three call
/// sites (`.setup()`, `open_workspace`, `announcer_status_for`) by moving
/// the spawn out of the mutex; this call site never got the equivalent fix
/// because it did not exist yet.
///
/// The fix: the two lock acquisitions in the body below (reading
/// `availability` to decide `stale`, and `probe_in_flight`'s
/// `compare_exchange`) still run on the CALLER's thread, but they are
/// only a mutex lock and an atomic op — never a subprocess wait. The
/// `agent-voice status` spawn itself, and the `seed_voice` write of its
/// result, run inside a `tauri::async_runtime::spawn_blocking` closure —
/// i.e. on Tauri's blocking-pool thread, never on this function's caller.
/// `reprobe_if_stale` returns as soon as the closure is scheduled, without
/// waiting for it, so an eligible-but-stale tick now costs this function
/// two lock/atomic ops, not a child-process lifetime. The probed result
/// lands whenever the pool thread finishes — usually within a tick or two
/// of the watcher's ~25ms cadence — so recovery costs at most a small,
/// bounded amount of latency instead of zero (there is no promise it
/// lands before the CURRENT batch is gated; see the call site's comment
/// in `TauriSink::announce`).
///
/// `probe_in_flight` (an `Arc<AtomicBool>` on `Gui`, not a bool behind
/// `vox`'s lock) guards against ticks piling up overlapping probes while
/// one is already in flight: watcher ticks arrive every ~25ms, much
/// faster than a subprocess spawn resolves, so without this guard every
/// stale tick between the first spawn and its completion would schedule
/// its own redundant `agent-voice status` child. `compare_exchange` lets
/// exactly one tick claim the right to probe; every other stale tick in
/// between is a no-op that falls through to `gate_and_resolve` against
/// whatever availability was already latched, same as before this fix.
/// The spawned closure clears the flag after `seed_voice` writes the
/// result, from the blocking-pool thread, which is why it is an `Arc`
/// rather than a plain field guarded by the SAME lock `reprobe_if_stale`
/// already had to take for `stale` — using that lock instead would have
/// meant either holding it across the whole spawn (defeating the point)
/// or a second, separate critical section with the same race the atomic
/// avoids for free.
///
/// Re-probing a `Disabled` availability too, not just `Unavailable`, is
/// safe under spec §8: `agent-voice status` is read-only, so the only
/// thing this can ever discover is that the operator re-enabled the
/// central voice themselves — drover still never flips that state itself.
fn reprobe_if_stale(gui: &Gui, cands: &[announcer::Candidate]) {
    if cands.is_empty() {
        return;
    }
    let stale = {
        let v = gui.vox.lock().unwrap_or_else(|e| e.into_inner());
        matches!(
            v.availability,
            Availability::Unavailable(_) | Availability::Disabled
        )
    };
    if !stale {
        return;
    }
    // Claim the right to probe. If another tick already claimed it and
    // hasn't finished yet, this tick is a no-op — it falls through to
    // `gate_and_resolve` against the still-stale availability, same as
    // any tick before a probe has ever landed.
    if gui
        .probe_in_flight
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let data_dir = gui.data_dir.clone();
    let vox = gui.vox.clone();
    let in_flight = gui.probe_in_flight.clone();
    // Runs on Tauri's blocking pool (VOX-N02), never on this function's
    // caller — `reprobe_if_stale` returns immediately without waiting for
    // this closure.
    tauri::async_runtime::spawn_blocking(move || {
        let probed = probe_voice_at(&data_dir);
        {
            let mut v = vox.lock().unwrap_or_else(|e| e.into_inner());
            seed_voice(&mut v, probed);
        }
        in_flight.store(false, Ordering::Release);
    });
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

/// Payload for the `announce_done` event. Carries the SAME correlation id as
/// the `announce` event for the utterance that just finished (Important
/// review finding — see `AnnounceDto::id`'s doc comment): the two events are
/// emitted from different threads (the watcher thread emits `announce`; the
/// blocking-pool closure emits `announce_done`) with no ordering guarantee
/// between a slow utterance's `announce_done` and a newer utterance's
/// `announce`, so the webview needs the id to tell them apart.
#[derive(Debug, Clone, Serialize)]
struct AnnounceDoneDto {
    id: u64,
    error: Option<String>,
}

impl TauriSink {
    /// Gate a batch of candidates, emit one `announce` per verdict, and speak
    /// the one that survived — on the blocking pool, never on this thread
    /// (VOX-N02: the watcher poll must not wait on ElevenLabs).
    fn announce(&self, cands: Vec<announcer::Candidate>) {
        // MUST-FIX 1: give a latched Availability a recovery path. This
        // SCHEDULES an off-thread re-probe when stale and returns
        // immediately — it does not block THIS thread on the subprocess.
        // Recovery normally lands for a LATER batch, but that is a
        // likelihood, not a guarantee: if this thread is preempted for
        // longer than the probe's child lifetime, the pool thread's
        // `seed_voice` can land before `gate_and_resolve` acquires the
        // lock below, and this batch is gated against the fresh state.
        // Benign either way — no correctness here depends on which.
        // See `reprobe_if_stale`'s doc comment for the full threading
        // account and why gating on a non-empty batch is what keeps this
        // off the ~25ms empty-tick hot path.
        reprobe_if_stale(&self.app.state::<Gui>(), &cands);
        let (verdicts, bin) = gate_and_resolve(&self.vox, cands);
        for v in &verdicts {
            let _ = self.app.emit("announce", announce_dto(v));
        }
        let Some(spoken) = verdicts.into_iter().find(|v| v.suppressed.is_none()) else {
            return;
        };
        let spoken_id = spoken.id;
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
                AnnounceDoneDto {
                    id: spoken_id,
                    error: Some("agent-voice binary not resolved".to_string()),
                },
            );
            return;
        };
        let app = self.app.clone();
        let vox = self.vox.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let result = speak_blocking(&bin, &spoken.utterance);
            // Release the in-flight guard exactly once, and classify the
            // outcome honestly — extracted to `finish_speech` so this
            // contract is exercised by a test that doesn't need a live
            // `AppHandle` (Important review finding: nothing exercised
            // TauriSink::announce, so deleting the `speech_finished()` call
            // here — or an early return above it — left the whole suite
            // green while permanently silencing VOX at runtime).
            finish_speech(&vox, &result);
            // Playback finished (or failed): return the strip to rest. The
            // SPEAKING state is driven by process exit, not a timer, because
            // synthesis latency varies (§9).
            let _ = app.emit(
                "announce_done",
                AnnounceDoneDto {
                    id: spoken_id,
                    error: result.err().map(|e| e.message()),
                },
            );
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
    // later `announcer_status` call happened to catch up). The subprocess
    // probe itself runs BEFORE the lock is taken (Important review finding:
    // it used to run while holding `gui.vox`'s lock, stalling every watcher
    // tick that also needs it) — only the quick assignment happens locked,
    // in the same critical section as `reset()`, so no announcer state
    // (VOX-F03) and no stale availability/bin pairing survives a workspace
    // change.
    let probed = probe_voice(&gui);
    let vox = gui.vox.clone();
    {
        let mut v = vox.lock().unwrap_or_else(|e| e.into_inner());
        v.reset();
        seed_voice(&mut v, probed);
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
    match prefs.last.as_deref().map(PathBuf::from) {
        Some(workspace) => personas::persona_data_url(&workspace, &class),
        // First run: no workspace is remembered yet, and the gate — the first
        // screen there is — asks for the overseer's portrait. Bundled art needs
        // no workspace, and a manifest override cannot exist before one does.
        None => personas::bundled_data_url(&class),
    }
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

/// Re-probe the backend and report it (spec §10) — pulled out of the
/// `#[tauri::command]` wrapper so it is callable from a test with a plain
/// `Gui` and no `State`/`AppHandle` (used by
/// `probing_agent_voice_status_does_not_hold_the_announcer_lock` to prove
/// the subprocess call below no longer runs under `gui.vox`'s lock —
/// Important review finding).
fn announcer_status_for(gui: &Gui) -> AnnouncerStatus {
    let muted = load_prefs(&gui.data_dir).announcer_muted;
    let probed = probe_voice(gui);
    let availability = {
        let mut v = gui.vox.lock().unwrap_or_else(|e| e.into_inner());
        seed_voice(&mut v, probed);
        v.muted = muted;
        v.availability.clone()
    };
    announcer_status_of(availability, muted)
}

/// Called on mount and after a failure — never on a timer (VOX-N05: no retry
/// storm).
#[tauri::command]
fn announcer_status(gui: State<'_, Gui>) -> AnnouncerStatus {
    announcer_status_for(&gui)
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
    ("task_block", &["task", "block"]),
    ("task_unblock", &["task", "unblock"]),
    ("gate_approve", &["gate", "approve"]),
    ("gate_hold", &["gate", "hold"]),
    ("reply", &["reply"]),
    ("dispatch_mode", &["dispatch", "mode"]),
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

/// Locate `agent-voice` (VOX-N06). Takes `data_dir` rather than `&Gui`
/// (the one field this actually reads) because `reprobe_if_stale`'s
/// `spawn_blocking` closure must be `'static` and so cannot borrow `&Gui`
/// across the pool-thread boundary — it owns a cloned `PathBuf` instead
/// (`Gui` itself is not `Clone`: `watcher: Mutex<Option<WatcherHandle>>`
/// isn't, and shouldn't be — a watcher handle is a live thread join, not
/// data). `probe_voice` (the `&Gui`-taking convenience wrapper the three
/// synchronous call sites use) forwards here.
fn resolve_agent_voice_bin_at(data_dir: &Path) -> Result<PathBuf, String> {
    let prefs = load_prefs(data_dir);
    resolve_bin(
        "agent-voice",
        prefs.agent_voice_path.as_deref(),
        std::env::var_os("PATH").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
}

/// The only verb `probe_agent_voice` may invoke, named so any OTHER verb
/// added there is a deliberate, reviewable one-line change (Minor review
/// finding: `probe_agent_voice` used to build `Command::new(bin).arg(
/// "status")` inline, bypassing `AGENT_VOICE_ALLOWED`/`agent_voice_argv`
/// entirely — the allow-list test's claim that drover can only ever invoke
/// `say` was not actually enforced for this, the one other call site. Kept
/// as a SEPARATE constant/constructor from `AGENT_VOICE_ALLOWED` rather than
/// folded into it: `agent_voice_allow_list_is_exactly_say` pins
/// `agent_voice_argv` — the utterance-carrying constructor `speak_blocking`
/// uses — to reject `status` outright, and that pin must keep holding).
/// `status` is read-only: it inspects, never mutates, the operator's
/// central voice state.
const AGENT_VOICE_STATUS_VERB: &str = "status";

/// The ONLY place that builds a `Command` for an `agent-voice status` probe.
fn agent_voice_status_cmd(bin: &Path) -> std::process::Command {
    let mut cmd = std::process::Command::new(bin);
    cmd.arg(AGENT_VOICE_STATUS_VERB);
    cmd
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
    match agent_voice_status_cmd(bin).output() {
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

/// Resolve + probe `agent-voice` WITHOUT touching the announcer lock
/// (Important review finding: the combined resolve+probe+assign used to run
/// entirely inside the `Arc<Mutex<Announcer>>` lock, including the blocking
/// `agent-voice status` subprocess spawn — stalling every watcher tick
/// (`TauriSink::snapshot`/`events`, which also lock `vox` on every ~25ms
/// poll) for the life of the subprocess, and blocking `.setup()` itself at
/// startup the same way). The subprocess call happens here, entirely
/// outside any lock; the caller takes the lock only to assign the paired
/// result (see `seed_voice`).
///
/// NOT touching any lock is necessary but not sufficient for a caller that
/// must never block on the subprocess itself — that is a property of WHERE
/// this runs, not just what it holds. `.setup()`, `open_workspace` and
/// `announcer_status_for` call this directly and synchronously because
/// blocking their own callers (app startup, a `#[tauri::command]` handler)
/// for one subprocess is the accepted cost at those three sites. The
/// `drover-gui-watcher` poll thread is different — it must never wait on a
/// subprocess at all (VOX-N02) — which is why `reprobe_if_stale` does not
/// call this directly; see `probe_voice_at` and that function's own doc
/// comment.
fn probe_voice(gui: &Gui) -> (Availability, Option<PathBuf>) {
    probe_voice_at(&gui.data_dir)
}

/// Same as `probe_voice`, taking just `data_dir` so it can run inside a
/// `'static` `spawn_blocking` closure (`reprobe_if_stale`'s fix for MUST-FIX
/// 1's threading follow-up) instead of borrowing `&Gui`.
fn probe_voice_at(data_dir: &Path) -> (Availability, Option<PathBuf>) {
    let bin = resolve_agent_voice_bin_at(data_dir);
    let availability = match &bin {
        Ok(b) => probe_agent_voice(b),
        Err(e) => Availability::Unavailable(e.clone()),
    };
    (availability, bin.ok())
}

/// Write a `probe_voice`/`probe_voice_at` result into an already-locked
/// `Announcer`, keeping `availability` and `voice_bin` paired (see
/// `voice_bin`'s doc comment) — the only place a PROBE RESULT is written.
/// (`finish_speech` also assigns `availability`, on its own, when a
/// `say` fails: it downgrades to `Disabled`/`Unavailable` and deliberately
/// leaves `voice_bin` alone, since the binary it just ran is still the one
/// to retry. So the pairing invariant this fn upholds is "a probe result
/// never lands half-applied", not "nothing else ever touches availability".)
/// Originally centralized because three call sites (`main()`'s `.setup()`,
/// `open_workspace`, `announcer_status_for`) used to do so independently via
/// the old combined `probe_and_seed_voice` — review finding: with three
/// separate call sites doing the same two assignments, the pairing
/// `gate_and_resolve` depends on ("a `speaking` verdict always has a bin")
/// was only a convention, unpinned by any test at the sites themselves;
/// dropping one field's write at any ONE of the three would have silently
/// reopened the split-brain. Centralizing makes that structurally
/// impossible instead. A fourth caller was added later: `reprobe_if_stale`'s
/// `spawn_blocking` closure, on the blocking-pool thread — same contract,
/// so those four are the only places a probe result reaches the announcer.
fn seed_voice(v: &mut announcer::Announcer, probed: (Availability, Option<PathBuf>)) {
    v.availability = probed.0;
    v.voice_bin = probed.1;
}

/// Why `speak_blocking` did not result in audible speech (Important review
/// finding: a durable "central voice disabled" state and a genuinely
/// transient failure used to travel through the SAME `Result<(), String>`
/// channel, so the `spawn_blocking` closure mapped BOTH to
/// `Availability::Unavailable` — contradicting `Availability::Disabled`'s
/// own contract ("drover respects it and never flips it back") the first
/// time a `say` actually ran against a centrally-disabled voice, and
/// contradicting `announcer_status`'s own, correct classification of the
/// identical underlying condition).
#[derive(Debug)]
enum SpeakFailure {
    /// `agent-voice say` printed `voice_disabled=true` and exited 0 — a
    /// durable, respected state (VOX-F08), never a malfunction.
    Disabled,
    /// Any other failure: spawn error, nonzero exit, ElevenLabs error.
    Failed(String),
}

impl SpeakFailure {
    fn message(&self) -> String {
        match self {
            SpeakFailure::Disabled => "agent-voice say: voice_disabled=true (central voice is disabled; nothing was spoken)".to_string(),
            SpeakFailure::Failed(s) => s.clone(),
        }
    }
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
/// agent-voice silently refused to speak). The marker is matched by prefix +
/// case-insensitive value, mirroring `probe_agent_voice`'s `enabled=`
/// matching (Minor review finding: this used to be a brittle exact-line
/// match, so Python's own `str(bool)` casing — `voice_disabled=True` —
/// would have slipped through it undetected).
fn speak_blocking(bin: &Path, text: &str) -> Result<(), SpeakFailure> {
    let argv = agent_voice_argv("say", text).map_err(SpeakFailure::Failed)?;
    match std::process::Command::new(bin).args(&argv).output() {
        Ok(out) if out.status.success() => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let voice_disabled = stdout.lines().any(|l| {
                l.trim()
                    .to_ascii_lowercase()
                    .strip_prefix("voice_disabled=")
                    .map(|v| v == "true")
                    .unwrap_or(false)
            });
            if voice_disabled {
                Err(SpeakFailure::Disabled)
            } else {
                Ok(())
            }
        }
        Ok(out) => Err(SpeakFailure::Failed(format!(
            "agent-voice say exited {}: {}",
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stderr).trim()
        ))),
        Err(e) => Err(SpeakFailure::Failed(format!(
            "failed to spawn agent-voice: {e}"
        ))),
    }
}

/// Apply the outcome of a completed `speak_blocking` call to the announcer:
/// release the in-flight guard exactly once, and classify a real failure
/// honestly (see `SpeakFailure`). Extracted from the `spawn_blocking`
/// closure tail so this exactly-once, honestly-classified contract is
/// exercised by a test that doesn't need a live `AppHandle` (Important
/// review finding: nothing in the suite constructed a `TauriSink` or called
/// `TauriSink::announce`, so deleting the `speech_finished()` call in that
/// closure — or a future early return above it — left every test green
/// while permanently silencing VOX at runtime).
fn finish_speech(vox: &Mutex<announcer::Announcer>, result: &Result<(), SpeakFailure>) {
    let mut v = vox.lock().unwrap_or_else(|e| e.into_inner());
    match result {
        Err(SpeakFailure::Disabled) => v.availability = Availability::Disabled,
        Err(SpeakFailure::Failed(reason)) => {
            v.availability = Availability::Unavailable(reason.clone())
        }
        Ok(()) => {}
    }
    v.speech_finished();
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

/// Can we open a TCP connection to `host:port` within `timeout`?
///
/// The whole of the dev-server preflight that is worth testing. Split out
/// because `main` cannot be called from a test and a preflight nobody can
/// exercise is the shape this project keeps shipping by accident.
#[cfg(debug_assertions)]
fn dev_server_reachable(host: &str, port: u16, timeout: std::time::Duration) -> bool {
    use std::net::ToSocketAddrs;
    let Ok(addrs) = (host, port).to_socket_addrs() else {
        return false;
    };
    addrs
        .into_iter()
        .any(|a| std::net::TcpStream::connect_timeout(&a, timeout).is_ok())
}

/// **A debug build embeds NO frontend.** `tauri.conf.json`'s `build.devUrl`
/// points the webview at the vite dev server, and `frontendDist` is used only by
/// a release build — verified against the compiled binary, which contains one
/// reference to `localhost:1420` and zero references to any built `index-*.js`.
///
/// So `cargo run` without that server open shows a **white window and nothing
/// else**: no dialog, no log line, no failed request the user can see. That is
/// the first thing a new contributor tries, and drover's own thesis is that a
/// thing which stops should say so. Refuse to launch instead, and name the two
/// commands that work.
///
/// Debug-only by construction: a release build has a frontend inside it and no
/// dev server to want.
#[cfg(debug_assertions)]
fn require_dev_server(config: &tauri::Config) {
    let Some(url) = config.build.dev_url.as_ref() else {
        return; // No devUrl configured: this build serves its own assets.
    };
    let host = url.host_str().unwrap_or("localhost");
    let Some(port) = url.port_or_known_default() else {
        return;
    };
    if dev_server_reachable(host, port, std::time::Duration::from_millis(750)) {
        return;
    }
    eprintln!(
        "\n\x1b[31m✗ drover-gui cannot start: no dev server at {url}\x1b[0m\n\n\
         A DEBUG build loads the frontend from that URL and embeds nothing, so it \n\
         would open a blank white window. Two ways to run it:\n\n\
         \x20   cd gui/src-tauri && cargo tauri dev      # starts vite for you\n\
         \x20   cd gui/src-tauri && cargo tauri build    # standalone, embeds gui/ui/dist\n\n\
         (Or leave `npm --prefix gui/ui run dev` running and re-run this binary.)\n"
    );
    std::process::exit(1);
}

fn main() {
    let context = tauri::generate_context!();
    // Before the Builder, so the check happens before any window exists — a
    // white window that flashes and vanishes is still a white window.
    #[cfg(debug_assertions)]
    require_dev_server(context.config());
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
                probe_in_flight: Arc::new(AtomicBool::new(false)),
            };
            // Seed the announcer's mute flag and probe agent-voice once at
            // startup — never a startup DEPENDENCY (VOX-N05): a missing or
            // broken binary degrades to an honest Unavailable, not a failure
            // to launch. `announcer_status` re-probes later, on mount. The
            // subprocess probe runs BEFORE the lock is taken (Important
            // review finding: it used to run inside `.setup()` while
            // holding `gui.vox`'s lock, needlessly delaying the window
            // paint for the life of the subprocess).
            let probed = probe_voice(&gui);
            {
                let mut v = gui.vox.lock().unwrap_or_else(|e| e.into_inner());
                v.muted = load_prefs(&gui.data_dir).announcer_muted;
                seed_voice(&mut v, probed);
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
        .run(context)
        .expect("error while running drover-gui");
}

#[cfg(test)]
#[cfg(debug_assertions)]
mod dev_server_preflight_tests {
    use super::dev_server_reachable;
    use std::time::Duration;

    /// A socket that is listening must probe as reachable. Port 0 asks the OS
    /// for a free port, so this cannot collide with a real vite on 1420.
    #[test]
    fn a_listening_port_is_reachable() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral port");
        let port = listener.local_addr().unwrap().port();
        assert!(
            dev_server_reachable("127.0.0.1", port, Duration::from_millis(750)),
            "a bound, listening port must be reachable"
        );
    }

    /// The refusal branch — the one that stops the blank white window.
    ///
    /// ⚠ The obvious way to write this is to bind an ephemeral port, drop the
    /// listener, and probe it. **That version failed in the full suite while
    /// passing alone**: with ~126 tests in flight the OS can hand the freed port
    /// to something else between the drop and the probe, and the closed port
    /// answers. Port 1 is privileged — nothing can listen there without root —
    /// so the refusal does not depend on what else the machine is running.
    /// (The author wrote the racy version first, in the same session as fixing
    /// an ETXTBSY flake. The lesson does not transfer itself.)
    #[test]
    fn a_port_nothing_can_listen_on_is_refused() {
        assert!(
            !dev_server_reachable("127.0.0.1", 1, Duration::from_millis(250)),
            "with nothing listening the preflight must refuse — this is the case \
             that would otherwise open a blank white window"
        );
    }

    /// A hostname that cannot resolve must be a refusal, not a panic: the
    /// preflight runs before the window exists and a panic there is a crash on
    /// launch, which is worse than the white screen it replaces.
    #[test]
    fn an_unresolvable_host_is_refused_rather_than_panicking() {
        assert!(!dev_server_reachable(
            "drover-no-such-host.invalid",
            1420,
            Duration::from_millis(250)
        ));
    }
}

/// The two commands that launch this app must actually resolve.
///
/// `cargo tauri dev` AND `cargo tauri build` both shipped broken for nine
/// releases, and the refusal in `require_dev_server` above — added in v0.19.0
/// precisely so the GUI would stop failing silently — named both of them as the
/// fix. Measured: each died with `ENOENT ... drover/ui/package.json`, exit 254,
/// before any window existed.
///
/// The cause is that `tauri.conf.json` resolves its two kinds of value against
/// two DIFFERENT base directories, and nothing checked either one:
///
/// | key | resolved against | `../ui` meant |
/// |---|---|---|
/// | `frontendDist` | the **config file** (`gui/src-tauri/`) | `gui/ui` ✅ |
/// | `before*Command` | the **app dir** (`gui/`), as a shell cwd | `drover/ui` ❌ |
///
/// No existing test could see it: CI runs `npm run build` with
/// `working-directory: gui/ui` (`.github/workflows/gate.yml`), and `gate.sh`
/// does the same with a `cd` — neither ever invokes the tauri CLI, so the whole
/// launch path was exercised by nobody. These tests read the shipped config and
/// check that the paths in it point at files that exist, from the directory each
/// is actually resolved against.
#[cfg(test)]
mod launch_command_tests {
    use std::path::{Path, PathBuf};

    fn config() -> serde_json::Value {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tauri.conf.json");
        let raw = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        serde_json::from_str(&raw).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
    }

    /// Where Tauri runs `before*Command`: the parent of `src-tauri/`.
    fn app_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("the crate dir always has a parent")
            .to_path_buf()
    }

    /// Pull the `--prefix <dir>` argument out of an npm command.
    ///
    /// An unreadable probe is a FAIL, never a skip: if the command stops using
    /// `--prefix`, this panics and asks for the test to be updated rather than
    /// silently asserting nothing — which is the failure mode that let the
    /// original defect live.
    fn npm_prefix(key: &str, command: &str) -> String {
        let mut parts = command.split_whitespace();
        while let Some(tok) = parts.next() {
            if tok == "--prefix" {
                return parts
                    .next()
                    .unwrap_or_else(|| panic!("{key}: `--prefix` has no argument: {command:?}"))
                    .to_string();
            }
        }
        panic!(
            "{key} = {command:?} no longer uses `--prefix`. This test asserts the \
             frontend directory it names really exists — update the parser to match \
             the new form rather than deleting the check."
        );
    }

    /// The regression. Both hooks run from the app dir, so the directory they
    /// name must contain a `package.json` **relative to that directory**.
    #[test]
    fn before_commands_point_at_the_real_frontend_directory() {
        let cfg = config();
        for key in ["beforeDevCommand", "beforeBuildCommand"] {
            let command = cfg["build"][key]
                .as_str()
                .unwrap_or_else(|| panic!("build.{key} missing from tauri.conf.json"));
            let prefix = npm_prefix(key, command);
            let manifest = app_dir().join(&prefix).join("package.json");
            assert!(
                manifest.is_file(),
                "build.{key} = {command:?} would run `npm --prefix {prefix}` from {}, \
                 where it resolves to {} — which does not exist. `cargo tauri dev` and \
                 `cargo tauri build` both fail with ENOENT before opening a window.",
                app_dir().display(),
                manifest.display()
            );
        }
    }

    /// The other half of the asymmetry: path keys ARE config-relative, so
    /// `frontendDist` legitimately keeps its `../`. Pinning both halves is what
    /// stops someone "fixing" this one to match the commands and breaking a
    /// release build instead.
    #[test]
    fn frontend_dist_resolves_against_the_config_file_not_the_app_dir() {
        let cfg = config();
        let dist = cfg["build"]["frontendDist"]
            .as_str()
            .expect("build.frontendDist missing from tauri.conf.json");
        // `dist/` itself only exists after a frontend build, so assert against
        // the source directory that produces it.
        let ui = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(dist)
            .parent()
            .expect("frontendDist always has a parent")
            .to_path_buf();
        assert!(
            ui.join("package.json").is_file(),
            "build.frontendDist = {dist:?} resolves against the config file to {} — \
             which is not a frontend source directory.",
            ui.display()
        );
    }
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
    fn allow_list_includes_p4c_dispatch_write_verbs() {
        assert_eq!(
            lookup_allowed("gate_approve"),
            Some(&["gate", "approve"][..])
        );
        assert_eq!(lookup_allowed("gate_hold"), Some(&["gate", "hold"][..]));
        assert_eq!(
            lookup_allowed("dispatch_mode"),
            Some(&["dispatch", "mode"][..])
        );
        // the bare verb stems are NOT keys — only the exact composed keys route.
        assert!(lookup_allowed("gate").is_none());
        assert!(lookup_allowed("dispatch").is_none());
    }

    #[test]
    fn allow_list_includes_p4d_reply_verb() {
        assert_eq!(lookup_allowed("reply"), Some(&["reply"][..]));
    }

    #[test]
    fn task_block_verbs_map_to_cli() {
        assert_eq!(lookup_allowed("task_block"), Some(&["task", "block"][..]));
        assert_eq!(
            lookup_allowed("task_unblock"),
            Some(&["task", "unblock"][..])
        );
        // the bare stem is NOT a key — only the exact composed keys route (spec §6).
        assert!(lookup_allowed("task").is_none());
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
    /// Write an executable stub and **do not return until it can actually be
    /// executed**.
    ///
    /// The wait is not superstition. `cargo test` runs these tests as threads in
    /// ONE process, so a sibling test's `Command::spawn` forks while this thread
    /// still holds the write descriptor for this file. The forked child inherits
    /// a copy, and Linux refuses to `exec` any file that some process holds open
    /// for writing — `ETXTBSY`, *"Text file busy"* — until that child reaches its
    /// own `exec` and the inherited descriptor closes. The window is microseconds
    /// and the file is perfectly valid on both sides of it.
    ///
    /// **macOS does not enforce ETXTBSY, so this can never fail locally.** It
    /// failed exactly once, on CI, on a docs-only commit — the third
    /// "green on the author's machine" defect this repo has found, after the
    /// golden fixture that scanned `PATH` and the `@types/node` that resolved
    /// from `$HOME`. A retry belongs here, in the test scaffolding, and not in
    /// `speak_blocking`, which has no such race in production: nothing writes
    /// `agent-voice` while drover runs it.
    /// ⚠ The probe run must NOT reach the caller's script body. The first
    /// version of this helper assumed it was harmless — *"every stub is an
    /// argument-ignoring echo, so probing is free"* — and
    /// `reprobe_if_stale_does_not_pile_up_overlapping_probes` failed
    /// immediately: its stub appends one line per invocation to a `calls` file
    /// and the test asserts the count. So every stub is wrapped with an
    /// early-exit guard rather than trusted to ignore the argument.
    fn write_fake_agent_voice(dir: &Path, script: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let bin = dir.join("agent-voice");
        let body = script
            .strip_prefix("#!/bin/sh\n")
            .expect("every agent-voice stub starts with a /bin/sh shebang");
        let guarded = format!(
            "#!/bin/sh\n\
             # The scaffolding execs this to wait out ETXTBSY; that probe must not\n\
             # reach the body — one test counts invocations.\n\
             [ \"$1\" = \"--etxtbsy-probe\" ] && exit 0\n\
             {body}"
        );
        std::fs::write(&bin, guarded).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        // 26 is ETXTBSY on both Linux and macOS. Spelled numerically because
        // adding a `libc` dependency to this crate to name one errno in a test
        // helper is a worse trade than a comment.
        const ETXTBSY: i32 = 26;
        for attempt in 0..200 {
            match std::process::Command::new(&bin)
                .arg("--etxtbsy-probe")
                .output()
            {
                Err(e) if e.raw_os_error() == Some(ETXTBSY) => {
                    assert!(attempt < 199, "agent-voice stub stayed ETXTBSY for 1s");
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                _ => break,
            }
        }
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
        assert!(
            matches!(err, SpeakFailure::Disabled),
            "voice_disabled=true must classify as SpeakFailure::Disabled, got {err:?}"
        );
    }

    #[test]
    #[cfg(unix)]
    fn a_disabled_central_voice_reports_as_disabled_not_unavailable() {
        // Important finding: speak_blocking's voice_disabled=true detection
        // was correct, but the ONLY channel back to the caller used to be
        // Result<(), String>, so the spawn_blocking closure mapped it to
        // Availability::Unavailable exactly like a genuine transient
        // failure — contradicting Availability::Disabled's own contract
        // ("respects it and never flips it back") the first time a `say`
        // actually ran against a centrally-disabled voice, and
        // contradicting announcer_status's own, correct Disabled
        // classification for the identical underlying condition.
        let tmp = tempfile::tempdir().unwrap();
        let bin =
            write_fake_agent_voice(tmp.path(), "#!/bin/sh\necho voice_disabled=true\nexit 0\n");
        let err = speak_blocking(&bin, "Coder. Lease expired.").unwrap_err();

        // finish_speech is what TauriSink's spawn_blocking closure calls —
        // it must translate this into Availability::Disabled specifically,
        // not Availability::Unavailable.
        let vox: Mutex<announcer::Announcer> = Mutex::new(announcer::Announcer::new());
        finish_speech(&vox, &Err(err));
        assert_eq!(vox.lock().unwrap().availability, Availability::Disabled);
    }

    #[test]
    #[cfg(unix)]
    fn speak_blocking_detects_voice_disabled_case_insensitively_like_the_probe_does() {
        // Minor finding: speak_blocking's voice_disabled=true detection was
        // an exact-line match, while probe_agent_voice was deliberately
        // hardened (commit c978ef3) to prefix + case-insensitive matching
        // of the SAME script's output, specifically so a future
        // casing/spacing change in agent-voice could not silently degrade
        // detection. The say path was left on the brittle form — Python's
        // own str(bool) casing (`voice_disabled=True`) would slip through
        // it undetected, reporting a silently-refused utterance as spoken.
        let tmp = tempfile::tempdir().unwrap();
        let bin =
            write_fake_agent_voice(tmp.path(), "#!/bin/sh\necho voice_disabled=True\nexit 0\n");
        let err = speak_blocking(&bin, "Coder. Lease expired.").unwrap_err();
        assert!(
            matches!(err, SpeakFailure::Disabled),
            "voice_disabled=True (Python casing) must still be detected, got {err:?}"
        );
    }

    #[test]
    fn finish_speech_clears_the_in_flight_guard_so_gate_can_speak_again() {
        // Important finding: nothing in the suite exercised the
        // spawn_blocking closure tail that clears `speaking` — deleting the
        // `speech_finished()` call there (or a future early return above
        // it) left every test green while permanently silencing VOX at
        // runtime: `gate` refuses to pop `pending` forever once `speaking`
        // latches true with no matching release. Pin the extracted,
        // directly-testable function `TauriSink::announce`'s spawn_blocking
        // closure actually calls.
        let vox: Mutex<announcer::Announcer> = Mutex::new(announcer::Announcer::new());
        let cand1 = announcer::Candidate {
            agent_id: "coder-1".into(),
            agent_name: "Coder".into(),
            verb: "Lease expiring".into(),
            task_title: None,
            severity: "warn".into(),
        };
        let t0 = std::time::Instant::now();
        {
            let mut v = vox.lock().unwrap();
            let out = v.gate(vec![cand1.clone()], t0);
            assert!(out[0].suppressed.is_none(), "first candidate should speak");
        }

        // Well past the cooldown, but speech_finished has not been called
        // yet: gate must refuse to pop pending (still "speaking").
        let later = t0 + std::time::Duration::from_millis(announcer::VOX_COOLDOWN_MS * 10);
        {
            let mut v = vox.lock().unwrap();
            let out = v.gate(vec![cand1.clone()], later);
            assert_eq!(out[0].suppressed, Some(announcer::Suppress::Speaking));
        }

        // finish_speech — the function TauriSink's spawn_blocking closure
        // calls — must release the guard exactly like a direct
        // speech_finished() call.
        finish_speech(&vox, &Ok(()));

        let out = {
            let mut v = vox.lock().unwrap();
            v.gate(Vec::new(), later + std::time::Duration::from_millis(1))
        };
        assert_eq!(
            out.len(),
            1,
            "backlog must flush now that speech has finished"
        );
        assert!(out[0].suppressed.is_none());
    }

    #[test]
    #[cfg(unix)]
    fn probing_agent_voice_status_does_not_hold_the_announcer_lock() {
        // Important finding: probe_and_seed_voice used to run the blocking
        // `agent-voice status` subprocess call WHILE holding `gui.vox`'s
        // lock — stalling every watcher tick (TauriSink::snapshot/events,
        // which also lock `vox` on every ~25ms poll) for however long the
        // subprocess took to start and exit. Prove the fix by racing a
        // background thread that repeatedly locks/unlocks `vox` (standing
        // in for the watcher) against a deliberately slow probe subprocess;
        // the background thread must land many acquisitions WHILE the probe
        // subprocess is still running.
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("data");
        // Sleeps well past a single watcher tick before answering —
        // simulates a slow/loaded `agent-voice status` (VOX-N02 is the same
        // class of requirement this defends: no blocking subprocess may
        // starve the poll loop).
        let bin = write_fake_agent_voice(
            tmp.path(),
            "#!/bin/sh\nsleep 0.3\necho enabled=true\nexit 0\n",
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
            probe_in_flight: Arc::new(AtomicBool::new(false)),
        };
        let vox = gui.vox.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let count = Arc::new(AtomicUsize::new(0));
        let (stop2, count2) = (stop.clone(), count.clone());
        let watcher_stand_in = std::thread::spawn(move || {
            while !stop2.load(Ordering::Relaxed) {
                if let Ok(_g) = vox.try_lock() {
                    count2.fetch_add(1, Ordering::Relaxed);
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        });

        let status = announcer_status_for(&gui);
        stop.store(true, Ordering::Relaxed);
        watcher_stand_in.join().unwrap();

        assert!(
            status.available,
            "the slow-but-working probe should still report Ready"
        );
        assert!(
            count.load(Ordering::Relaxed) > 20,
            "the watcher stand-in should have freely acquired the announcer \
             lock many times WHILE the probe subprocess was running, got {}",
            count.load(Ordering::Relaxed)
        );
    }

    #[test]
    #[cfg(unix)]
    fn probe_agent_voice_spawns_through_the_dedicated_status_constructor() {
        // Minor finding: probe_agent_voice used to build its Command inline
        // (`Command::new(bin).arg("status")`), bypassing any allow-list
        // chokepoint — a future call site could append `.arg("disable")`
        // right next to it and the whole suite, including
        // agent_voice_allow_list_is_exactly_say, would stay green while it
        // silently mutated the operator's machine-wide voice state. Route
        // it through the one named, documented constructor instead, and pin
        // the argv it produces.
        let tmp = tempfile::tempdir().unwrap();
        let bin = write_fake_agent_voice(tmp.path(), "#!/bin/sh\necho enabled=true\nexit 0\n");
        let cmd = agent_voice_status_cmd(&bin);
        let args: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args, vec!["status".to_string()]);
    }

    /// LIVE AUDIO SMOKE (T-21). `#[ignore]`d: every run is a PAID ElevenLabs
    /// call, so a normal `cargo test` / `./gate.sh` must never trigger it.
    /// Run deliberately:
    ///   cd gui/src-tauri && cargo test live_audio_smoke -- --ignored --nocapture
    ///
    /// This is the one claim no stub can settle: that a real utterance,
    /// composed by the real `compose` from a real `Candidate`, reaches a real
    /// speaker — and that `speak_blocking` genuinely blocks for the DURATION
    /// OF THE AUDIO rather than returning at spawn. The whole SPEAKING-state
    /// design (VOX-F06, `announce_done` on process exit rather than a timer)
    /// rests on that second property.
    #[test]
    #[ignore = "PAID ElevenLabs call — run explicitly with --ignored"]
    fn live_audio_smoke() {
        use announcer::{compose, Candidate};

        let bin =
            resolve_agent_voice_bin_at(std::path::Path::new(&std::env::var("HOME").expect("HOME")))
                .expect("agent-voice must be resolvable for the live smoke");
        eprintln!("resolved agent-voice: {}", bin.display());
        match probe_agent_voice(&bin) {
            Availability::Ready => eprintln!("probe: Ready"),
            other => panic!("probe is not Ready ({other:?}) — nothing would be spoken"),
        }

        // Real production composition, not a hand-written string: an alert
        // onset candidate and a feed candidate, exactly as the announcer
        // builds them.
        let cands = vec![
            Candidate {
                agent_id: "coder-1".into(),
                agent_name: "Coder".into(),
                verb: "Lease expiring".into(),
                task_title: None,
                severity: "warn".into(),
            },
            Candidate {
                agent_id: "worker-2".into(),
                agent_name: "Worker".into(),
                verb: "Agent down".into(),
                task_title: None,
                severity: "danger".into(),
            },
        ];

        for c in &cands {
            let utterance = compose(c);
            eprintln!("speaking: {utterance:?}");
            let t0 = std::time::Instant::now();
            let res = speak_blocking(&bin, &utterance);
            let elapsed = t0.elapsed();
            eprintln!("  -> {res:?} after {elapsed:?}");
            assert!(res.is_ok(), "live speak failed: {res:?}");
            // Synthesis + playback of a short line cannot plausibly complete
            // in under 300ms; if it does, speak_blocking returned at spawn
            // and the SPEAKING state would clear while audio still played.
            assert!(
                elapsed >= std::time::Duration::from_millis(300),
                "speak_blocking returned in {elapsed:?} — it is not blocking \
                 until playback finishes, which breaks the announce_done \
                 contract"
            );
        }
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
        // Important finding: announce_dto must faithfully carry the
        // verdict's correlation id through to the wire DTO (see
        // `AnnounceDto::id`'s doc comment) — otherwise the frontend has no
        // way to tell a stale `announce_done` apart from the verdict it is
        // currently showing.
        assert_eq!(dtos[0].id, verdicts[0].id);
        assert!(dtos[0].id > 0);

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
        // resolve_agent_voice_bin_at's body is a copy of resolve_drover_bin
        // differing only by name/prefs-field; neither had a test, so a
        // copy-paste that read prefs.drover_path instead would be invisible
        // (review finding: resolve_agent_voice_bin had zero test coverage).
        // Calls `_at` directly (data_dir only) rather than building a whole
        // `Gui` — `probe_voice`'s `&Gui` wrapper exists for the three
        // production call sites that already have one; it has nothing left
        // to test at this function once `probe_voice_at` is pinned too.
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

        assert_eq!(resolve_agent_voice_bin_at(&data_dir).unwrap(), bin);
    }

    #[test]
    #[cfg(unix)]
    fn probe_voice_and_seed_voice_together_write_availability_and_voice_bin() {
        // Minor finding: `availability`/`voice_bin` were previously set
        // together by convention at THREE independent call sites (main()'s
        // `.setup()`, `open_workspace`, `announcer_status`) with no test
        // pinning the pairing at any of them — dropping one field's write at
        // any single site would have silently reopened the split-brain
        // `gate_and_resolve` exists to make impossible. All three now go
        // through this SAME pair of functions (probe outside the lock,
        // assign inside it — Important review finding), so pinning it here
        // covers all three.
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
            probe_in_flight: Arc::new(AtomicBool::new(false)),
        };

        let mut v = announcer::Announcer::new();
        let probed = probe_voice(&gui);
        seed_voice(&mut v, probed);
        assert_eq!(
            v.voice_bin,
            Some(bin),
            "a resolvable, working bin must be recorded"
        );
        assert_eq!(v.availability, Availability::Ready);
    }

    #[test]
    #[cfg(unix)]
    fn reprobe_if_stale_recovers_availability_once_a_working_binary_is_findable_again() {
        // MUST-FIX 1 (whole-branch review): Availability::Unavailable used to
        // be a one-way latch — nothing ever re-probed once set, so a single
        // transient `agent-voice say` failure silenced VOX for the rest of
        // the session with no in-app recovery. reprobe_if_stale must clear a
        // stale latch the next time there is an eligible candidate to speak.
        //
        // Round-2 threading fix: the probe now runs on Tauri's blocking pool
        // and the result lands asynchronously (see reprobe_if_stale's doc
        // comment), so this test polls with a generous timeout instead of
        // asserting the moment `reprobe_if_stale` returns.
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
            probe_in_flight: Arc::new(AtomicBool::new(false)),
        };
        {
            let mut v = gui.vox.lock().unwrap();
            v.availability = Availability::Unavailable("agent-voice unavailable: boom".into());
        }
        let cand = announcer::Candidate {
            agent_id: "coder-1".into(),
            agent_name: "Coder".into(),
            verb: "Lease expiring".into(),
            task_title: None,
            severity: "warn".into(),
        };

        let start = std::time::Instant::now();
        reprobe_if_stale(&gui, std::slice::from_ref(&cand));
        assert!(
            start.elapsed() < std::time::Duration::from_millis(100),
            "reprobe_if_stale must not block waiting for the probe"
        );

        // A generous cap: this is polling for an async blocking-pool task to
        // land, not timing a fast path, and the full suite's default
        // parallelism forks many concurrent subprocesses across the other
        // tests in this module — observed to occasionally push a single
        // `/bin/sh` probe's actual completion past 2s on a loaded/throttled
        // CPU quota, with no logic bug involved (verified serially and in
        // isolation, both 100% reliable; only full-parallelism runs showed
        // the delay).
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let v = gui.vox.lock().unwrap();
            if v.availability == Availability::Ready {
                assert_eq!(v.voice_bin, Some(bin));
                break;
            }
            drop(v);
            assert!(
                std::time::Instant::now() < deadline,
                "a working binary must clear the latch, once the async probe lands, \
                 for the next eligible candidate"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    #[test]
    #[cfg(unix)]
    fn reprobe_if_stale_does_not_probe_on_an_empty_batch() {
        // VOX-N05 forbids polling: gating on a non-empty candidate batch is
        // what makes this "re-probe on the next eligible utterance", not a
        // timer. `TauriSink::announce` runs on every ~25ms watcher tick,
        // almost all of them with an empty batch, so a probe here would
        // reintroduce the Phase C subprocess-under-lock problem. Use a fake
        // binary that WOULD flip availability to Ready if this probed it, so
        // an accidental probe on an empty batch is caught positively rather
        // than by a mere absence of change.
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
            probe_in_flight: Arc::new(AtomicBool::new(false)),
        };
        {
            let mut v = gui.vox.lock().unwrap();
            v.availability = Availability::Unavailable("boom".into());
        }

        reprobe_if_stale(&gui, &[]);

        assert_eq!(
            gui.vox.lock().unwrap().availability,
            Availability::Unavailable("boom".into()),
            "an empty batch must not trigger a re-probe"
        );
    }

    #[test]
    #[cfg(unix)]
    fn reprobe_if_stale_never_blocks_its_caller_on_the_subprocess() {
        // Round-2 independent-verifier finding 1: `reprobe_if_stale` used to
        // call `probe_voice` INLINE, so the caller — `TauriSink::announce`,
        // itself called from `EventSink::snapshot`/`events` on the
        // `drover-gui-watcher` poll thread — sat blocked for the entire
        // `agent-voice status` child lifetime on every eligible batch
        // (measured ~67ms on the verifier's machine; forever, i.e. every
        // single eligible batch, when availability is `Disabled`, which is
        // agent-voice's documented default). Pin the fix directly: even
        // with a probe binary that is deliberately much slower than one
        // watcher tick (300ms vs. ~25ms), the call returns almost
        // instantly. Recovery landing eventually is pinned separately by
        // `reprobe_if_stale_recovers_availability_once_a_working_binary_is_findable_again`.
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("data");
        let bin = write_fake_agent_voice(
            tmp.path(),
            "#!/bin/sh\nsleep 0.3\necho enabled=true\nexit 0\n",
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
            probe_in_flight: Arc::new(AtomicBool::new(false)),
        };
        {
            let mut v = gui.vox.lock().unwrap();
            v.availability = Availability::Unavailable("boom".into());
        }
        let cand = announcer::Candidate {
            agent_id: "coder-1".into(),
            agent_name: "Coder".into(),
            verb: "Lease expiring".into(),
            task_title: None,
            severity: "warn".into(),
        };

        let start = std::time::Instant::now();
        reprobe_if_stale(&gui, std::slice::from_ref(&cand));
        let elapsed = start.elapsed();

        assert!(
            elapsed < std::time::Duration::from_millis(100),
            "reprobe_if_stale must return without waiting on the probe \
             subprocess (took {elapsed:?}; the fake binary sleeps 300ms) — \
             the watcher thread must never block on `agent-voice status`"
        );
    }

    #[test]
    #[cfg(unix)]
    fn reprobe_if_stale_does_not_pile_up_overlapping_probes() {
        // Ticks arrive every ~25ms. If several land while availability is
        // stale and a probe from an earlier tick is still running on the
        // blocking pool, only the FIRST may actually spawn `agent-voice
        // status` — otherwise a burst of eligible batches during an outage
        // (or just the normal steady state while `Disabled`) piles up one
        // concurrent subprocess per tick, unboundedly. `probe_in_flight`
        // (an `Arc<AtomicBool>`, not a plain field behind `vox`'s lock, so
        // the spawned task can clear it from off-thread) is the guard.
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("data");
        let calls = tmp.path().join("calls"); // one line appended per invocation
        let bin = write_fake_agent_voice(
            tmp.path(),
            &format!(
                "#!/bin/sh\necho x >> {}\nsleep 0.3\necho enabled=true\nexit 0\n",
                calls.display()
            ),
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
            probe_in_flight: Arc::new(AtomicBool::new(false)),
        };
        {
            let mut v = gui.vox.lock().unwrap();
            v.availability = Availability::Unavailable("boom".into());
        }
        let cand = announcer::Candidate {
            agent_id: "coder-1".into(),
            agent_name: "Coder".into(),
            verb: "Lease expiring".into(),
            task_title: None,
            severity: "warn".into(),
        };

        // Five ticks back-to-back, all well inside the 300ms the fake
        // binary takes to answer the first probe.
        for _ in 0..5 {
            reprobe_if_stale(&gui, std::slice::from_ref(&cand));
        }

        // A generous cap: this is polling for an async blocking-pool task to
        // land, not timing a fast path, and the full suite's default
        // parallelism forks many concurrent subprocesses across the other
        // tests in this module — observed to occasionally push a single
        // `/bin/sh` probe's actual completion past 2s on a loaded/throttled
        // CPU quota, with no logic bug involved (verified serially and in
        // isolation, both 100% reliable; only full-parallelism runs showed
        // the delay).
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while gui.probe_in_flight.load(Ordering::Acquire) {
            assert!(
                std::time::Instant::now() < deadline,
                "the in-flight probe never finished"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let invocations = std::fs::read_to_string(&calls).unwrap_or_default();
        assert_eq!(
            invocations.lines().count(),
            1,
            "overlapping stale ticks must not pile up concurrent agent-voice \
             status spawns, got: {invocations:?}"
        );
    }
}
