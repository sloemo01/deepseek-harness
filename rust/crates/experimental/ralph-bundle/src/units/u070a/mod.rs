//! Rust port of `packages/experimental/ralph-bundle` (unit `u070a`).
//!
//! Ralph loops profile layer. In TypeScript the runtime entries are declared
//! in `cordis.patch.yml`; the native port embeds the same composition as typed
//! data so the Rust boot layer expands it identically, and keeps the verbatim
//! YAML for byte-exact comparison with the authored source.

/// Verbatim `cordis.patch.yml` of the TypeScript bundle, kept so the boot
/// layer's YAML expansion path can consume byte-identical input.
pub const PATCH_YAML: &str =
    include_str!("../../../../../../../packages/experimental/ralph-bundle/cordis.patch.yml");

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

/// The ordered composition this bundle layer inserts: one `optional-ralph`
/// group isolating the workflow engine, containing the PTC workflow engine
/// and the Ralph loop tool with their authored config (`provider: spawn`,
/// `subagentProvider: spawn`, `maxRounds: 64`).
pub const COMPOSITION: &[CompositionEntry] = &[CompositionEntry {
    id: "optional-ralph",
    name: "cordis:group",
    group: true,
}];

/// Config of the `optional-ralph` group: the nested entries with their
/// authored plugin configuration as JSON.
pub fn group_config() -> dsh_prelude::serde_json::Value {
    dsh_prelude::serde_json::json!([
        {
            "id": "optional-ralph-workflow",
            "name": "@deepseek-ai/dsh-workflow-ptc",
            "config": { "provider": "spawn" },
        },
        {
            "id": "tool-ralph",
            "name": "@deepseek-ai/dsh-tool-ralph",
            "config": { "subagentProvider": "spawn", "maxRounds": 64 },
        },
    ])
}

/// Services the group isolates (`isolate` keys of the composition).
pub const ISOLATED_SERVICES: &[&str] = &["workflowEngine"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_yaml_matches_composition() {
        assert!(PATCH_YAML.contains("optional-ralph"));
        assert!(PATCH_YAML.contains("@deepseek-ai/dsh-tool-ralph"));
        assert!(PATCH_YAML.contains("maxRounds: 64"));
        assert!(PATCH_YAML.contains("workflowEngine: true"));
    }

    #[test]
    fn group_config_preserves_authored_values() {
        let config = group_config();
        assert_eq!(config[1]["config"]["maxRounds"], 64);
        assert_eq!(config[0]["config"]["provider"], "spawn");
    }
}
