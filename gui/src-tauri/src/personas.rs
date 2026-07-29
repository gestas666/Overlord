//! Persona image delivery (spec D8): bytes travel over IPC as data URLs, so
//! the webview needs no filesystem scope and no asset-protocol config.
//! Resolution: workspace-relative manifest path → bundled default → None.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use drover::roles::canonical_role;
use std::path::Path;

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

/// Bundled defaults — same files `drover/assets/personas/` ships in-repo.
fn bundled(role: &str) -> Option<(&'static str, &'static [u8])> {
    match role {
        // The supervisor. It is NOT a crew member — it runs no AI runtime and
        // claims no tasks (`drover agents` shows a runtime tag on every agent
        // except this one) — so it is rendered as the arena's overseer rather
        // than as a bay card. It still needs a face: before this arm existed it
        // was the only row in the roster with no art at all, which read as
        // missing rather than deliberate.
        "drover" => Some((
            "image/png",
            include_bytes!("../../../assets/personas/drover.png"),
        )),
        "orchestrator" => Some((
            "image/jpeg",
            include_bytes!("../../../assets/personas/overlord-2.jpg"),
        )),
        "worker" => Some((
            "image/png",
            include_bytes!("../../../assets/personas/worker.png"),
        )),
        "coder" => Some((
            "image/png",
            include_bytes!("../../../assets/personas/coder.png"),
        )),
        "reviewer" => Some((
            "image/png",
            include_bytes!("../../../assets/personas/reviewer.png"),
        )),
        "researcher" => Some((
            "image/png",
            include_bytes!("../../../assets/personas/researcher.png"),
        )),
        "security" => Some((
            "image/png",
            include_bytes!("../../../assets/personas/security.png"),
        )),
        _ => None,
    }
}

fn mime_for(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        _ => "image/png",
    }
}

fn data_url(mime: &str, bytes: &[u8]) -> String {
    format!("data:{mime};base64,{}", STANDARD.encode(bytes))
}

/// Resolve the display image for `class` against a workspace.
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
    bundled_data_url(role)
}

/// The bundled art for `class`, with no workspace consulted at all.
///
/// The workspace gate is the FIRST screen the app shows, and it now shows the
/// overseer's portrait — but on a genuinely first run there is no remembered
/// workspace for `persona_data_url` to resolve against, so the gate would have
/// rendered art-less on exactly the launch that most wants it. Bundled bytes
/// need no workspace by definition; a manifest override is meaningless before a
/// workspace exists, so nothing is lost by skipping the lookup.
pub fn bundled_data_url(class: &str) -> Option<String> {
    if let Some((mime, bytes)) = announcer_asset(class) {
        return Some(data_url(mime, bytes));
    }
    bundled(canonical_role(class)).map(|(mime, bytes)| data_url(mime, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_ws() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("drover-gui-p-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join(".drover")).unwrap();
        dir
    }

    #[test]
    fn bundled_defaults_cover_all_roles_and_the_security_placeholder() {
        let ws = tmp_ws(); // no personas.yml, no local files → bundled bytes
        for role in [
            "orchestrator",
            "worker",
            "coder",
            "reviewer",
            "researcher",
            "security",
        ] {
            let url = persona_data_url(&ws, role).unwrap_or_else(|| panic!("no image for {role}"));
            assert!(url.starts_with("data:image/"), "{role}: {url:.32}");
        }
        // orchestrator ships as jpg, the rest as png
        assert!(persona_data_url(&ws, "orchestrator")
            .unwrap()
            .starts_with("data:image/jpeg;base64,"));
        assert!(persona_data_url(&ws, "worker")
            .unwrap()
            .starts_with("data:image/png;base64,"));
        // alias resolves through canonical_role
        assert_eq!(
            persona_data_url(&ws, "manager"),
            persona_data_url(&ws, "orchestrator")
        );
    }

    #[test]
    fn workspace_manifest_image_wins_over_bundled() {
        let ws = tmp_ws();
        std::fs::write(ws.join("custom.png"), b"not-a-real-png-but-bytes").unwrap();
        std::fs::write(
            ws.join(".drover").join("personas.yml"),
            "worker:\n  name: Custom\n  image: custom.png\n",
        )
        .unwrap();
        let url = persona_data_url(&ws, "worker").unwrap();
        let expected = format!(
            "data:image/png;base64,{}",
            base64::Engine::encode(
                &base64::engine::general_purpose::STANDARD,
                b"not-a-real-png-but-bytes"
            )
        );
        assert_eq!(url, expected);
    }

    #[test]
    fn missing_manifest_file_falls_back_to_bundled() {
        let ws = tmp_ws();
        std::fs::write(
            ws.join(".drover").join("personas.yml"),
            "worker:\n  name: Ghost\n  image: does-not-exist.png\n",
        )
        .unwrap();
        // manifest path is dead → bundled worker.png, not None
        assert!(persona_data_url(&ws, "worker")
            .unwrap()
            .starts_with("data:image/png;base64,"));
    }

    #[test]
    fn unknown_role_without_bundle_is_none() {
        assert!(persona_data_url(&tmp_ws(), "cto").is_none());
    }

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
}
