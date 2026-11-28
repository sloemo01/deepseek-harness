//! Rust port of `packages/experimental/inspector-profile` (unit `u083a`).
//!
//! Inspector profile layer; the TypeScript runtime composition lives in
//! `cordis.patch.yml`. The native port embeds the same insertion rows as typed
//! data plus the verbatim YAML.

/// Verbatim `cordis.patch.yml` of the TypeScript bundle.
pub const PATCH_YAML: &str =
    include_str!("../../../../../../../packages/experimental/inspector-profile/cordis.patch.yml");

/// One inserted plugin row of the profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileEntry {
    /// Stable entry id within the patch.
    pub id: &'static str,
    /// Plugin package name the loader resolves.
    pub name: &'static str,
    /// Whether the row is explicitly enabled (`disabled: false` in the patch).
    pub explicitly_enabled: bool,
}

/// The ordered rows this profile inserts: the inspector capture plugin with
/// `captureFetch: true`, the session inspector, and the stats client module.
pub const COMPOSITION: &[ProfileEntry] = &[
    ProfileEntry {
        id: "experimental-inspector",
        name: "@deepseek-ai/dsh-experimental-inspector",
        explicitly_enabled: true,
    },
    ProfileEntry {
        id: "session-inspector",
        name: "@deepseek-ai/dsh-experimental-session-inspector",
        explicitly_enabled: false,
    },
    ProfileEntry {
        id: "client-ui-stats",
        name: "@deepseek-ai/dsh-experimental-client-ui-stats",
        explicitly_enabled: false,
    },
];

/// Authored config of the `experimental-inspector` row.
pub fn inspector_config() -> dsh_prelude::serde_json::Value {
    dsh_prelude::serde_json::json!({ "captureFetch": true })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_yaml_covers_every_row() {
        for entry in COMPOSITION {
            assert!(PATCH_YAML.contains(entry.id), "{} in patch", entry.id);
            assert!(PATCH_YAML.contains(entry.name), "{} in patch", entry.name);
        }
        assert!(PATCH_YAML.contains("captureFetch: true"));
    }
}
