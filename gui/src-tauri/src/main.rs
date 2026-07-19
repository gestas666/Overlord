#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! drover-gui: a read-only observer of one drover workspace (P3a).
//! The DB is the bus — this backend is a second reader of .drover/herd.db.
//! No write-shaped command exists in this slice (spec GUI-N01).

mod appstate;
mod dto;
mod personas;
mod watcher;

use appstate::{load_prefs, push_recent, save_prefs, AppPrefs};
use drover::util::fmt_ago;
use dto::{build_arena_dto, feed_item, ArenaDto, FeedItemDto, BACKFILL_CAP};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State};
use watcher::{spawn_watcher, EventSink, WatcherHandle};

struct Gui {
    watcher: Mutex<Option<WatcherHandle>>,
    data_dir: PathBuf,
}

struct TauriSink(AppHandle);

impl EventSink for TauriSink {
    fn snapshot(&self, dto: &ArenaDto) {
        let _ = self.0.emit("snapshot", dto);
    }
    fn events(&self, batch: &[FeedItemDto]) {
        let _ = self.0.emit("events", batch);
    }
    fn error(&self, message: &str) {
        let _ = self.0.emit("watcher_error", message);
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
    *slot = Some(spawn_watcher(
        workspace.clone(),
        backfill_max,
        Box::new(TauriSink(app)),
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

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .setup(|app| {
            let data_dir = app
                .path()
                .app_data_dir()
                .expect("no app-data dir on this platform");
            app.manage(Gui {
                watcher: Mutex::new(None),
                data_dir,
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_recents,
            open_workspace,
            persona_image,
            set_selected_hero
        ])
        .run(tauri::generate_context!())
        .expect("error while running drover-gui");
}
