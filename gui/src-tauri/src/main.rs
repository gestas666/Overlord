#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! drover-gui: a read-only observer of one drover workspace (P3a).
//! The DB is the bus — this backend is a second reader of .drover/herd.db.

mod dto;
mod personas;
mod watcher;

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .run(tauri::generate_context!())
        .expect("error while running drover-gui");
}
