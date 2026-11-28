//! Rust port of `packages/experimental/session-search` (unit `u076a`).
//!
//! Session search profile layer. In TypeScript the runtime entries are declared
//! in `cordis.patch.yml`; the native port embeds the same composition as typed
//! data so the Rust boot layer can expand it identically, and keeps the
//! verbatim YAML for byte-exact comparison with the authored source.

/// Verbatim `cordis.patch.yml` of the TypeScript bundle, kept so the boot
/// layer's YAML expansion path can consume byte-identical input.
pub const PATCH_YAML: &str =
    include_str!("../../../../../../../packages/experimental/session-search/cordis.patch.yml");

/// One plugin entry of the bundle composition, in insertion order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompositionEntry {
    /// Stable entry id within the patch.
    pub id: &'static str,
    /// Plugin or group name as the loader resolves it.
    pub name: &'static str,
    /// Whether the entry is a composition group.
    pub group: bool,
}

/// The ordered composition this bundle layer inserts: one
/// `optional-session-search` group isolating the session query service,
/// containing the lazy in-memory SQLite index provider and the session query
/// tool plugin.
pub const COMPOSITION: &[CompositionEntry] = &[CompositionEntry {
    id: "optional-session-search",
    name: "cordis:group",
    group: true,
}];

/// Services the group isolates (`isolate` keys of the composition).
pub const ISOLATED_SERVICES: &[&str] = &["sessionQuery"];

/// Config of the `optional-session-search` group: the nested entries with
/// their authored plugin configuration as JSON. The SQLite provider opens its
/// `:memory:` index at the first search rather than at application startup.
pub fn group_config() -> dsh_prelude::serde_json::Value {
    dsh_prelude::serde_json::json!([
        {
            "id": "optional-session-query-sqlite",
            "name": "@deepseek-ai/dsh-session-query-sqlite",
            "config": {
                "path": ":memory:",
                "openAt": "first-search",
            },
        },
        {
            "id": "optional-tool-session-query",
            "name": "@deepseek-ai/dsh-tool-session-query",
        },
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_yaml_matches_composition() {
        assert!(PATCH_YAML.contains("- insert:"));
        assert!(PATCH_YAML.contains("optional-session-search"));
        assert!(PATCH_YAML.contains("cordis:group"));
        assert!(PATCH_YAML.contains("sessionQuery: true"));
        assert!(PATCH_YAML.contains("optional-session-query-sqlite"));
        assert!(PATCH_YAML.contains("@deepseek-ai/dsh-session-query-sqlite"));
        assert!(PATCH_YAML.contains("path: ':memory:'"));
        assert!(PATCH_YAML.contains("openAt: first-search"));
        assert!(PATCH_YAML.contains("optional-tool-session-query"));
        assert!(PATCH_YAML.contains("@deepseek-ai/dsh-tool-session-query"));
    }

    #[test]
    fn group_config_preserves_authored_values() {
        let config = group_config();
        let entries = config.as_array().expect("group config is an array");
        assert_eq!(entries.len(), 2);
        assert_eq!(config[0]["id"], "optional-session-query-sqlite");
        assert_eq!(config[0]["config"]["path"], ":memory:");
        assert_eq!(config[0]["config"]["openAt"], "first-search");
        assert_eq!(config[1]["id"], "optional-tool-session-query");
        assert!(config[1].get("config").is_none());
    }

    #[test]
    fn composition_is_one_isolated_group() {
        assert_eq!(COMPOSITION.len(), 1);
        assert_eq!(COMPOSITION[0].id, "optional-session-search");
        assert_eq!(COMPOSITION[0].name, "cordis:group");
        assert!(COMPOSITION[0].group);
        assert_eq!(ISOLATED_SERVICES, &["sessionQuery"]);
    }
}
