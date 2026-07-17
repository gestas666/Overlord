use anyhow::{Context, Result};
use std::path::Path;

pub const BUILTIN_ROLES: &[&str] = &["orchestrator", "worker", "coder", "reviewer", "researcher"];

/// Legacy names keep working everywhere: normalize before any lookup.
pub fn canonical_role(role: &str) -> &str {
    match role {
        "manager" => "orchestrator",
        "inspector" => "reviewer",
        other => other,
    }
}

pub fn default_role_prompt(role: &str) -> Option<String> {
    match canonical_role(role) {
        "orchestrator" => Some(include_str!("roles/orchestrator.md").to_string()),
        "worker" => Some(include_str!("roles/worker.md").to_string()),
        "coder" => Some(include_str!("roles/coder.md").to_string()),
        "reviewer" => Some(include_str!("roles/reviewer.md").to_string()),
        "researcher" => Some(include_str!("roles/researcher.md").to_string()),
        _ => None,
    }
}

/// Workspace override at .drover/roles/<role>.md wins over builtins.
pub fn load_role(workspace: &Path, role: &str) -> Result<String> {
    let role = canonical_role(role);
    let custom_path = workspace
        .join(".drover")
        .join("roles")
        .join(format!("{role}.md"));
    if custom_path.exists() {
        return std::fs::read_to_string(&custom_path)
            .with_context(|| format!("failed to read role: {}", custom_path.display()));
    }
    default_role_prompt(role).with_context(|| {
        format!(
            "unknown role: {role}. Available: {}",
            BUILTIN_ROLES.join(", ")
        )
    })
}

pub fn list_roles(workspace: &Path) -> Vec<String> {
    let mut roles: Vec<String> = BUILTIN_ROLES.iter().map(|s| s.to_string()).collect();
    let custom_dir = workspace.join(".drover").join("roles");
    if let Ok(entries) = std::fs::read_dir(&custom_dir) {
        for entry in entries.flatten() {
            if let Some(name) = entry.path().file_stem() {
                let name = name.to_string_lossy().to_string();
                if !roles.contains(&name) {
                    roles.push(name);
                }
            }
        }
    }
    roles.sort();
    roles
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_maps_legacy_names() {
        assert_eq!(canonical_role("manager"), "orchestrator");
        assert_eq!(canonical_role("inspector"), "reviewer");
        assert_eq!(canonical_role("worker"), "worker");
        assert_eq!(canonical_role("cto"), "cto");
    }

    #[test]
    fn builtins_are_the_five_roles() {
        assert_eq!(
            BUILTIN_ROLES,
            &["orchestrator", "worker", "coder", "reviewer", "researcher"]
        );
    }

    #[test]
    fn alias_loads_builtin_prompt() {
        // load_role with an alias must return the canonical prompt.
        let tmp = std::env::temp_dir().join("drover-roles-test");
        let _ = std::fs::create_dir_all(&tmp);
        let via_alias = load_role(&tmp, "manager").unwrap();
        let direct = load_role(&tmp, "orchestrator").unwrap();
        assert_eq!(via_alias, direct);
        assert!(direct.contains("orchestrator"));
    }

    #[test]
    fn alias_resolves_to_canonical_workspace_override() {
        // The ONE observable effect of canonicalizing inside load_role: a
        // legacy alias must resolve to the CANONICAL override file. Removing
        // `let role = canonical_role(role);` makes this fail — load_role would
        // look for manager.md, miss, and fall back to the builtin prompt.
        let tmp = tempfile::tempdir().unwrap();
        let roles = tmp.path().join(".drover/roles");
        std::fs::create_dir_all(&roles).unwrap();
        std::fs::write(roles.join("orchestrator.md"), "CUSTOM").unwrap();
        assert_eq!(load_role(tmp.path(), "manager").unwrap(), "CUSTOM");
    }

    #[test]
    fn every_builtin_has_a_prompt() {
        for role in BUILTIN_ROLES {
            assert!(
                default_role_prompt(role).is_some(),
                "missing prompt for {role}"
            );
        }
    }
}
