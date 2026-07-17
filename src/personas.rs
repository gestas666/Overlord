//! Personas: display identities per role — name, image, (future) voice.
//! `.drover/personas.yml` overrides the builtin defaults; consumed by the
//! join banner and TUI today, by the GUI + announcer in P3.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

use crate::roles::canonical_role;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Persona {
    pub name: String,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub alt_image: Option<String>,
    #[serde(default)]
    pub voice: Option<String>,
}

pub fn defaults() -> BTreeMap<String, Persona> {
    let p = |name: &str, image: Option<&str>, alt: Option<&str>| Persona {
        name: name.to_string(),
        image: image.map(str::to_string),
        alt_image: alt.map(str::to_string),
        voice: None,
    };
    BTreeMap::from([
        (
            "orchestrator".into(),
            p("Overlord", Some("assets/personas/overlord-2.jpg"), None),
        ),
        (
            "reviewer".into(),
            p("Reviewer", Some("assets/personas/reviewer.png"), None),
        ),
        (
            "researcher".into(),
            p("Researcher", Some("assets/personas/researcher.png"), None),
        ),
        (
            "worker".into(),
            p("Worker", Some("assets/personas/worker.png"), None),
        ),
        (
            "coder".into(),
            p("Coder", Some("assets/personas/coder.png"), None),
        ),
        // Placeholder for a future security role — image staged, role NOT in BUILTIN_ROLES yet:
        (
            "security".into(),
            p("Security", Some("assets/personas/security.png"), None),
        ),
    ])
}

pub fn manifest_path(workspace: &Path) -> std::path::PathBuf {
    workspace.join(".drover").join("personas.yml")
}

/// Workspace manifest merged over defaults (per-role replacement).
pub fn load(workspace: &Path) -> BTreeMap<String, Persona> {
    let mut map = defaults();
    let path = manifest_path(workspace);
    match std::fs::read_to_string(&path) {
        Ok(text) => match serde_yaml::from_str::<BTreeMap<String, Persona>>(&text) {
            Ok(over) => {
                for (role, persona) in over {
                    map.insert(canonical_role(&role).to_string(), persona);
                }
            }
            Err(e) => {
                eprintln!("warning: failed to parse {}: {e}", path.display());
            }
        },
        // A missing manifest is the normal case: stay silent and use defaults.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            eprintln!("warning: failed to read {}: {e}", path.display());
        }
    }
    map
}

/// Resolve a display name from an already-loaded manifest, falling back to
/// the capitalized role when unknown. Public so the TUI can reuse it against
/// a manifest it batch-loaded once per refresh, instead of hitting disk on
/// every render frame (see `persona_name` for the disk-backed version).
pub fn resolve_name(map: &BTreeMap<String, Persona>, role: &str) -> String {
    let role = canonical_role(role);
    if let Some(p) = map.get(role) {
        return p.name.clone();
    }
    let mut chars = role.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => role.to_string(),
    }
}

pub fn persona_name(workspace: &Path, role: &str) -> String {
    resolve_name(&load(workspace), role)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_bind_overlord_to_orchestrator() {
        let map = defaults();
        assert_eq!(map["orchestrator"].name, "Overlord");
        assert_eq!(map["researcher"].name, "Researcher");
        assert_eq!(map["coder"].name, "Coder");
        assert_eq!(
            map["orchestrator"].image.as_deref(),
            Some("assets/personas/overlord-2.jpg")
        );
    }

    #[test]
    fn malformed_manifest_falls_back_to_defaults() {
        let tmp = std::env::temp_dir().join("drover-personas-malformed");
        let _ = std::fs::create_dir_all(&tmp);
        std::fs::create_dir_all(manifest_path(&tmp).parent().unwrap()).unwrap();
        std::fs::write(manifest_path(&tmp), "{").unwrap();
        let map = load(&tmp);
        assert_eq!(map["orchestrator"].name, "Overlord");
    }

    #[test]
    fn persona_name_falls_back_and_canonicalizes() {
        let tmp = std::env::temp_dir().join("drover-personas-none");
        let _ = std::fs::create_dir_all(&tmp);
        assert_eq!(persona_name(&tmp, "manager"), "Overlord"); // alias → orchestrator
        assert_eq!(persona_name(&tmp, "cto"), "Cto"); // unknown role → capitalized
    }
}
