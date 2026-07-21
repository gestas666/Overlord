//! GUI-local persistence (spec GUI-N03): a tiny JSON in the Tauri app-data
//! dir. Nothing domain-level ever lives here — herd.db owns the domain.

use serde::{Deserialize, Serialize};
use std::path::Path;

const CAP: usize = 8;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct AppPrefs {
    #[serde(default)]
    pub recents: Vec<String>,
    #[serde(default)]
    pub last: Option<String>,
    /// GUI-local hero selection (spec GUI-N03) — never lands in herd.db.
    #[serde(default)]
    pub selected: Option<String>,
    /// Configured path to the `drover` CLI (N06 binary resolver). None = scan PATH.
    #[serde(default)]
    pub drover_path: Option<String>,
    /// VOX announcer mute (spec VOX-F07 / D9). GUI-local; default unmuted.
    #[serde(default)]
    pub announcer_muted: bool,
    /// Configured path to the `agent-voice` CLI (VOX-N06). None = scan PATH
    /// then `$HOME/.local/bin`.
    #[serde(default)]
    pub agent_voice_path: Option<String>,
}

fn prefs_path(dir: &Path) -> std::path::PathBuf {
    dir.join("prefs.json")
}

pub fn load_prefs(dir: &Path) -> AppPrefs {
    std::fs::read_to_string(prefs_path(dir))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn save_prefs(dir: &Path, prefs: &AppPrefs) {
    let _ = std::fs::create_dir_all(dir);
    if let Ok(json) = serde_json::to_string_pretty(prefs) {
        let _ = std::fs::write(prefs_path(dir), json);
    }
}

pub fn push_recent(prefs: &mut AppPrefs, path: &str) {
    prefs.recents.retain(|p| p != path);
    prefs.recents.insert(0, path.to_string());
    prefs.recents.truncate(CAP);
    prefs.last = Some(path.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("drover-gui-s-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn prefs_roundtrip_and_missing_file_is_default() {
        let dir = tmp();
        assert!(load_prefs(&dir).recents.is_empty());
        let mut prefs = AppPrefs::default();
        push_recent(&mut prefs, "/a");
        push_recent(&mut prefs, "/b");
        push_recent(&mut prefs, "/a"); // re-open → moves to front, no dupe
        save_prefs(&dir, &prefs);
        let loaded = load_prefs(&dir);
        assert_eq!(loaded.recents, vec!["/a".to_string(), "/b".to_string()]);
        assert_eq!(loaded.last.as_deref(), Some("/a"));
    }

    #[test]
    fn recents_cap_at_eight() {
        let mut prefs = AppPrefs::default();
        for i in 0..12 {
            push_recent(&mut prefs, &format!("/ws-{i}"));
        }
        assert_eq!(prefs.recents.len(), 8);
        assert_eq!(prefs.recents[0], "/ws-11");
    }

    #[test]
    fn corrupt_prefs_file_degrades_to_default() {
        let dir = tmp();
        std::fs::write(dir.join("prefs.json"), "{ not json").unwrap();
        assert!(load_prefs(&dir).recents.is_empty());
    }

    #[test]
    // Verbatim plan test keeps the field-reassign shape; the lint is style-only.
    #[allow(clippy::field_reassign_with_default)]
    fn selected_hero_persists_but_is_gui_local_only() {
        let dir = tmp();
        let mut prefs = AppPrefs::default();
        prefs.selected = Some("coder-1".into());
        save_prefs(&dir, &prefs);
        assert_eq!(load_prefs(&dir).selected.as_deref(), Some("coder-1"));
        // it lives in the app-data json, never touching a herd db
        assert!(dir.join("prefs.json").exists());
    }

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
}
