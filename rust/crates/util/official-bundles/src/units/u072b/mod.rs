//! Installation-owned official bundle lists, protected packages, ordering, and
//! offline on-demand discovery metadata.

use std::collections::{HashMap, HashSet};

use dsh_util_package_manifest::units::u079b::LocalizedText;

/// Installation-owned defaults used when a shipped profile is first opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileTemplate {
    /// Ordered bundle layer list.
    pub bundles: &'static [&'static str],
}

/// Offline discovery metadata; installation state and requested versions belong to the running host.
#[derive(Debug, Clone, PartialEq)]
pub struct OfficialBundleCatalogEntry {
    /// Exact npm package name accepted by the existing bundle installer.
    pub package_name: &'static str,
    /// Package-owned Host platform declaration, available before installation.
    pub platforms: Option<&'static [&'static str]>,
    /// Package-owned localized title, description, and self-contained icon.
    pub title: HashMap<&'static str, &'static str>,
    pub description: HashMap<&'static str, &'static str>,
    pub icon: &'static str,
}

/// The shipped profile templates auto-initialized on first use, by name.
pub fn profile_templates() -> HashMap<&'static str, ProfileTemplate> {
    HashMap::from([
        (
            "acp",
            ProfileTemplate {
                bundles: &["@deepseek-ai/dsh-base", "@deepseek-ai/dsh-acp-app"],
            },
        ),
        (
            "web",
            ProfileTemplate {
                bundles: &["@deepseek-ai/dsh-base", "@deepseek-ai/dsh-web-app"],
            },
        ),
        (
            "headless",
            ProfileTemplate {
                bundles: &["@deepseek-ai/dsh-base", "@deepseek-ai/dsh-headless"],
            },
        ),
        (
            "sdk",
            ProfileTemplate {
                bundles: &["@deepseek-ai/dsh-base", "@deepseek-ai/dsh-sdk-app"],
            },
        ),
        (
            "sdk-minimal",
            ProfileTemplate {
                bundles: &["@deepseek-ai/dsh-sdk-minimal"],
            },
        ),
    ])
}

/// Installation-owned bundle tuples written by an earlier release.
pub const INSTALLATION_OWNED_PROFILE_TUPLES: &[(&str, &[&str])] = &[(
    "headless",
    &[
        "@deepseek-ai/dsh-base",
        "@deepseek-ai/dsh-web-app",
        "@deepseek-ai/dsh-headless",
    ],
)];

/// Bundles an earlier release shipped and the installation no longer carries.
pub const RETIRED_BUNDLES: &[&str] = &[
    "@deepseek-ai/dsh-experimental-schedule-bundle",
    "@deepseek-ai/dsh-experimental-agent-team-profile",
    "@deepseek-ai/dsh-personalized-recommendations",
];

/// The bundle list a `dsh plugin` init uses for a name with no shipped template.
pub const DEFAULT_PROFILE_BUNDLES: &[&str] = &["@deepseek-ai/dsh-base"];

/// Bundles shipped for a person to switch on.
pub const OPTIONAL_BUNDLES: &[&str] = &[
    "@deepseek-ai/dsh-cua-bundle",
    "@deepseek-ai/dsh-cua-mcp",
    "@deepseek-ai/dsh-timeline",
    "@deepseek-ai/dsh-experimental-session-search",
    "@deepseek-ai/dsh-experimental-ralph-bundle",
    "@deepseek-ai/dsh-experimental-terminal-bundle",
    "@deepseek-ai/dsh-experimental-badge-skill-bundle",
    "@deepseek-ai/dsh-experimental-session-titles-bundle",
    "@deepseek-ai/dsh-experimental-voice-input-bundle",
    "@deepseek-ai/dsh-experimental-cot-translation-bundle",
    "@deepseek-ai/dsh-experimental-auto-review",
    "@deepseek-ai/dsh-experimental-inspector-profile",
    "@deepseek-ai/dsh-experimental-liveshare",
    "@deepseek-ai/dsh-experimental-plugin-market-bundle",
    "@deepseek-ai/dsh-experimental-tool-worktree",
    "@deepseek-ai/dsh-experimental-forge-bundle",
    "@deepseek-ai/dsh-deepseek-chat-import",
];

/// Public DSH release members available through the ordinary on-demand bundle installer.
pub const ON_DEMAND_BUNDLES: &[&str] = &[
    "@deepseek-ai/dsh-subagent-claude-code",
    "@deepseek-ai/dsh-subagent-codex",
];

/// Plugin packages the plugin manager refuses to disable or remove.
pub const PROTECTED_PLUGINS: &[&str] = &[
    "@deepseek-ai/dsh-plugin-manager",
    "@deepseek-ai/cordis-plugin-loader",
    "@deepseek-ai/cordis-plugin-include",
    "@deepseek-ai/dsh-api-gateway",
    "@deepseek-ai/dsh-host-webserver",
    "@deepseek-ai/dsh-client-modules",
    "@deepseek-ai/dsh-client-ui-plugin-manager",
    "@deepseek-ai/dsh-host-plugin-inventory",
    "@deepseek-ai/dsh-typert-registry",
    "@deepseek-ai/dsh-api-remotes",
    "@deepseek-ai/dsh-api-remote-access",
    "@deepseek-ai/cordis-plugin-timer",
    "@deepseek-ai/dsh-client-connection",
    "@deepseek-ai/dsh-host-frontend-static",
    "@deepseek-ai/dsh-tools",
    "@deepseek-ai/dsh-hmr",
];

/// Built-in profile bundles and special-purpose bundles with no plugin manager page.
pub const HIDDEN_BUNDLES: &[&str] = &[
    "@deepseek-ai/dsh-base",
    "@deepseek-ai/dsh-web-app",
    "@deepseek-ai/dsh-headless",
    "@deepseek-ai/dsh-sdk-app",
    "@deepseek-ai/dsh-acp-app",
    "@deepseek-ai/dsh-sdk-minimal",
    "@deepseek-ai/dsh-experimental-tool-worktree",
    "@deepseek-ai/dsh-cua-mcp",
];

/// Optional bundles the plugin manager main and More lists rank first.
pub const EXTENSION_BUNDLES: &[&str] = &[
    "@deepseek-ai/dsh-experimental-voice-input-bundle",
    "@deepseek-ai/dsh-experimental-plugin-market-bundle",
    "@deepseek-ai/dsh-experimental-auto-review",
];

/// Optional bundles excluded from the main list until enabled; More ranks them last in this order.
pub const MORE_BUNDLES: &[&str] = &[
    "@deepseek-ai/dsh-experimental-inspector-profile",
    "@deepseek-ai/dsh-cua-bundle",
    "@deepseek-ai/dsh-timeline",
    "@deepseek-ai/dsh-experimental-terminal-bundle",
    "@deepseek-ai/dsh-experimental-cot-translation-bundle",
    "@deepseek-ai/dsh-experimental-session-search",
    "@deepseek-ai/dsh-experimental-session-titles-bundle",
    "@deepseek-ai/dsh-experimental-badge-skill-bundle",
    "@deepseek-ai/dsh-experimental-ralph-bundle",
    "@deepseek-ai/dsh-deepseek-chat-import",
    "@deepseek-ai/dsh-subagent-codex",
    "@deepseek-ai/dsh-subagent-claude-code",
];

/// Official bundles the plugin manager marks with the Experimental badge.
pub const EXPERIMENTAL_BUNDLES: &[&str] = &[
    "@deepseek-ai/dsh-cua-bundle",
    "@deepseek-ai/dsh-cua-mcp",
    "@deepseek-ai/dsh-timeline",
    "@deepseek-ai/dsh-experimental-terminal-bundle",
    "@deepseek-ai/dsh-experimental-voice-input-bundle",
    "@deepseek-ai/dsh-experimental-auto-review",
    "@deepseek-ai/dsh-experimental-inspector-profile",
    "@deepseek-ai/dsh-experimental-forge-bundle",
    "@deepseek-ai/dsh-experimental-tool-worktree",
    "@deepseek-ai/dsh-experimental-cot-translation-bundle",
    "@deepseek-ai/dsh-experimental-session-search",
    "@deepseek-ai/dsh-experimental-session-titles-bundle",
    "@deepseek-ai/dsh-experimental-badge-skill-bundle",
    "@deepseek-ai/dsh-experimental-ralph-bundle",
    "@deepseek-ai/dsh-experimental-plugin-market-bundle",
    "@deepseek-ai/dsh-experimental-liveshare",
    "@deepseek-ai/dsh-deepseek-chat-import",
];

pub fn protected_plugin_set() -> HashSet<&'static str> {
    PROTECTED_PLUGINS.iter().copied().collect()
}

pub fn hidden_bundle_set() -> HashSet<&'static str> {
    HIDDEN_BUNDLES.iter().copied().collect()
}

pub fn experimental_bundle_set() -> HashSet<&'static str> {
    EXPERIMENTAL_BUNDLES.iter().copied().collect()
}

fn localized(en: &'static str, zh: &'static str) -> HashMap<&'static str, &'static str> {
    HashMap::from([("en", en), ("zh", zh)])
}

const SUBAGENT_ICON: &str = "data:image/svg+xml;base64,PHN2ZyB3aWR0aD0iMzYiIGhlaWdodD0iMzYiIHZpZXdCb3g9IjAgMCAzNiAzNiIgZmlsbD0ibm9uZSIgeG1sbnM9Imh0dHA6Ly93d3cudzMub3JnLzIwMDAvc3ZnIj48cmVjdCB4PSIxNC45ODkzIiB5PSIxNS4xODc3IiB3aWR0aD0iMTIuMjM2NSIgaGVpZ2h0PSIxMi4yMzY1IiByeD0iMiIgZmlsbD0idXJsKCNkc2hfcGx1Z2luX2FydF9SMGEpIiBmaWxsLW9wYWNpdHk9IjAuOCI+PC9yZWN0PjxyZWN0IHg9IjguODcxMDkiIHk9IjkuMDY5NyIgd2lkdGg9IjEyLjIzNjUiIGhlaWdodD0iMTIuMjM2NSIgcng9IjIiIGZpbGw9InVybCgjZHNoX3BsdWdpbl9hcnRfUjBiKSIgZmlsbC1vcGFjaXR5PSIwLjgiPjwvcmVjdD48ZGVmcz48bGluZWFyR3JhZGllbnQgaWQ9ImRzaF9wbHVnaW5fYXJ0X1IwYSIgeDE9IjIxLjEwNzUiIHkxPSIxNS4xODc3IiB4Mj0iMjEuMTA3NSIgeTI9IjI3LjQyNDMiIGdyYWRpZW50VW5pdHM9InVzZXJTcGFjZU9uVXNlIj48c3RvcCBzdG9wLWNvbG9yPSIjNDVFN0E0Ij48L3N0b3A+PHN0b3Agb2Zmc2V0PSIxIiBzdG9wLWNvbG9yPSIjMDU5MDlEIj48L3N0b3A+PC9saW5lYXJHcmFkaWVudD48bGluZWFyR3JhZGllbnQgaWQ9ImRzaF9wbHVnaW5fYXJ0X1IwYiIgeDE9IjE0Ljk4OTQiIHkxPSI5LjA2OTciIHgyPSIxNC45ODk0IiB5Mj0iMjEuMzA2MyIgZ3JhZGllbnRVbml0cz0idXNlclNwYWNlT25Vc2UiPjxzdG9wIHN0b3AtY29sb3I9IiM2OUI5RkYiPjwvc3RvcD48c3RvcCBvZmZzZXQ9IjEiIHN0b3AtY29sb3I9IiMzMjRERTIiPjwvc3RvcD48L2xpbmVhckdyYWRpZW50PjwvZGVmcz48L3N2Zz4K";

/// Official on-demand entries, independent of installed packages and registry availability.
/// The Rust migration currently embeds complete English and Chinese copy and the
/// exact official SVG artwork payload shared by both subagent entries.
pub fn official_on_demand_catalog() -> Vec<OfficialBundleCatalogEntry> {
    vec![
        OfficialBundleCatalogEntry {
            package_name: "@deepseek-ai/dsh-subagent-claude-code",
            platforms: None,
            title: localized("Claude Code subagent", "Claude Code 子智能体"),
            description: localized(
                "Delegate one task to Claude Code using its native authentication and settings.",
                "使用 Claude Code 原生认证和设置委派单个任务。",
            ),
            icon: SUBAGENT_ICON,
        },
        OfficialBundleCatalogEntry {
            package_name: "@deepseek-ai/dsh-subagent-codex",
            platforms: None,
            title: localized("Codex subagent", "Codex 子智能体"),
            description: localized(
                "Delegate one task to Codex using its native authentication and settings.",
                "使用 Codex 原生认证和设置委派单个任务。",
            ),
            icon: SUBAGENT_ICON,
        },
    ]
}

/// Convert embedded catalog copy into the shared localized-text representation.
pub fn localized_text(map: &HashMap<&'static str, &'static str>) -> LocalizedText {
    LocalizedText::Translations(
        map.iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_lists_have_expected_membership_and_order() {
        assert_eq!(DEFAULT_PROFILE_BUNDLES, &["@deepseek-ai/dsh-base"]);
        assert!(RETIRED_BUNDLES.contains(&"@deepseek-ai/dsh-personalized-recommendations"));
        assert_eq!(
            EXTENSION_BUNDLES[0],
            "@deepseek-ai/dsh-experimental-voice-input-bundle"
        );
        assert!(protected_plugin_set().contains("@deepseek-ai/dsh-plugin-manager"));
        assert!(hidden_bundle_set().contains("@deepseek-ai/dsh-base"));
        assert!(experimental_bundle_set().contains("@deepseek-ai/dsh-timeline"));
        assert_eq!(
            profile_templates()["sdk-minimal"].bundles,
            &["@deepseek-ai/dsh-sdk-minimal"]
        );
    }

    #[test]
    fn catalog_contains_both_on_demand_agents() {
        let catalog = official_on_demand_catalog();
        assert_eq!(catalog.len(), 2);
        assert_eq!(
            catalog[0].package_name,
            "@deepseek-ai/dsh-subagent-claude-code"
        );
        assert!(catalog[0].icon.starts_with("data:image/svg+xml;base64,"));
        assert_eq!(
            localized_text(&catalog[0].title).resolve("zh"),
            Some("Claude Code 子智能体")
        );
    }
}
