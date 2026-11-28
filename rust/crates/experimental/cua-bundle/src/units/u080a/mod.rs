//! Rust port of `packages/experimental/cua-bundle` (unit `u080a`).
//!
//! The TypeScript module intentionally exports no runtime symbols. Its product
//! behavior is the optional Computer Use composition declared in
//! `cordis.patch.yml`: the shared provider registry, exactly one native
//! provider selected by `process.platform`, and the Computer Use UI plugin.
//! This unit preserves the authored YAML, package manifest, static assets,
//! localized metadata, and platform admission data byte-for-byte where the
//! TypeScript package treats them as data, and exposes the composition rows as
//! typed data for the native boot layer.

pub mod assets;
pub mod locale;

/// Package name used in profile bundle selection.
pub const NAME: &str = "@deepseek-ai/dsh-cua-bundle";

/// Verbatim `package.json` of the TypeScript bundle.
pub const PACKAGE_JSON: &str = include_str!("package/package.json");

/// Verbatim `cordis.patch.yml` of the TypeScript bundle, kept so a YAML-based
/// composition path consumes byte-identical input.
pub const PATCH_YAML: &str = include_str!("package/cordis.patch.yml");

/// Patch files in the shape consumed by the native boot layer's embedded
/// bundle hook.
pub const PATCHES: &[(&str, &str)] = &[("cordis.patch.yml", PATCH_YAML)];

/// Node Host platforms admitted by `dsh.bundle.platforms` in `package.json`.
pub const SUPPORTED_PLATFORMS: &[&str] = &[MACOS_PLATFORM, WINDOWS_PLATFORM];

/// Node's `process.platform` value for macOS.
pub const MACOS_PLATFORM: &str = "darwin";

/// Node's `process.platform` value for Windows.
pub const WINDOWS_PLATFORM: &str = "win32";

/// Agent preset configured for both native Computer Use providers.
pub const AGENT_PRESET: &str = "ptc";

/// One plugin row inserted by the bundle, in authored insertion order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompositionEntry {
    /// Stable entry id within the patch.
    pub id: &'static str,
    /// Plugin package name the loader resolves.
    pub name: &'static str,
    /// Node platform on which a native provider is enabled. `None` means the
    /// row has no platform gate.
    pub native_platform: Option<&'static str>,
    /// Whether the row carries `config: { agentPreset: "ptc" }`.
    pub has_agent_preset_config: bool,
}

impl CompositionEntry {
    /// Evaluate the row's `!!js process.platform !== '<platform>'` disabled
    /// expression exactly as the TypeScript loader interpolation does.
    ///
    /// Rows without a `disabled` expression interpolate to `undefined`; the
    /// TypeScript composition harness coerces that value with `Boolean`, so
    /// they are enabled on every platform.
    pub fn is_disabled_on_platform(&self, platform: &str) -> bool {
        match self.native_platform {
            Some(expected) => platform != expected,
            None => false,
        }
    }

    /// Whether the row is imported for `platform`.
    pub fn is_enabled_on_platform(&self, platform: &str) -> bool {
        !self.is_disabled_on_platform(platform)
    }

    /// Authored plugin configuration. Only the two native provider rows have
    /// one, and both use the same `agentPreset` value.
    pub fn config(&self) -> Option<dsh_prelude::serde_json::Value> {
        self.has_agent_preset_config.then(|| {
            dsh_prelude::serde_json::json!({
                "agentPreset": AGENT_PRESET,
            })
        })
    }
}

/// The ordered rows inserted by the bundle.
pub const COMPOSITION: &[CompositionEntry] = &[
    CompositionEntry {
        id: "cua-provider-registry",
        name: "@deepseek-ai/dsh-computer-use",
        native_platform: None,
        has_agent_preset_config: false,
    },
    CompositionEntry {
        id: "cua-macos",
        name: "@deepseek-ai/dsh-cua-macos",
        native_platform: Some(MACOS_PLATFORM),
        has_agent_preset_config: true,
    },
    CompositionEntry {
        id: "cua-windows",
        name: "@deepseek-ai/dsh-cua-windows",
        native_platform: Some(WINDOWS_PLATFORM),
        has_agent_preset_config: true,
    },
    CompositionEntry {
        id: "ui-cua",
        name: "@deepseek-ai/dsh-cua",
        native_platform: None,
        has_agent_preset_config: false,
    },
];

/// Loader rows after the patch's platform interpolation and the composition
/// harness's `Boolean(disabled)` coercion.
///
/// The returned values preserve insertion order, row ids, package names,
/// authored config, and an explicit boolean `disabled` field on every row.
pub fn loader_rows_for_platform(platform: &str) -> Vec<dsh_prelude::serde_json::Value> {
    COMPOSITION
        .iter()
        .map(|entry| {
            let mut row = dsh_prelude::serde_json::json!({
                "id": entry.id,
                "name": entry.name,
                "disabled": entry.is_disabled_on_platform(platform),
            });
            if let Some(config) = entry.config() {
                row["config"] = config;
            }
            row
        })
        .collect()
}

/// Names of plugins imported after disabled rows are skipped for `platform`.
pub fn imported_plugin_names_for_platform(platform: &str) -> Vec<&'static str> {
    COMPOSITION
        .iter()
        .filter(|entry| entry.is_enabled_on_platform(platform))
        .map(|entry| entry.name)
        .collect()
}

/// Whether bundle admission accepts a Host platform.
///
/// This mirrors the boot layer's Node-platform rule: the platform must be
/// listed explicitly, while WSL is admitted only when the bundle lists `wsl`.
/// This bundle does not list `wsl`, so a Linux Node platform remains rejected
/// even when the host is WSL.
pub fn admits_host_platform(platform: &str, is_wsl: bool) -> bool {
    SUPPORTED_PLATFORMS.contains(&platform) || (is_wsl && SUPPORTED_PLATFORMS.contains(&"wsl"))
}

/// Parsed `package.json` manifest. The static asset is valid JSON by package
/// construction, so parse failure cannot occur for the shipped bytes.
pub fn package_manifest() -> dsh_prelude::serde_json::Value {
    dsh_prelude::serde_json::from_str(PACKAGE_JSON)
        .expect("embedded cua-bundle package.json must be valid JSON")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composition_preserves_authored_order_and_names() {
        assert_eq!(
            COMPOSITION
                .iter()
                .map(|entry| (entry.id, entry.name))
                .collect::<Vec<_>>(),
            [
                ("cua-provider-registry", "@deepseek-ai/dsh-computer-use"),
                ("cua-macos", "@deepseek-ai/dsh-cua-macos"),
                ("cua-windows", "@deepseek-ai/dsh-cua-windows"),
                ("ui-cua", "@deepseek-ai/dsh-cua"),
            ]
        );
    }

    #[test]
    fn platform_gate_matches_node_interpolation() {
        assert!(COMPOSITION[1].is_enabled_on_platform("darwin"));
        assert!(!COMPOSITION[1].is_enabled_on_platform("win32"));
        assert!(!COMPOSITION[1].is_enabled_on_platform("linux"));

        assert!(!COMPOSITION[2].is_enabled_on_platform("darwin"));
        assert!(COMPOSITION[2].is_enabled_on_platform("win32"));
        assert!(!COMPOSITION[2].is_enabled_on_platform("linux"));

        assert!(COMPOSITION[0].is_enabled_on_platform("freebsd"));
        assert!(COMPOSITION[3].is_enabled_on_platform("freebsd"));
    }

    #[test]
    fn imported_plugins_match_typescript_platform_spec() {
        for (platform, native) in [
            ("darwin", Some("@deepseek-ai/dsh-cua-macos")),
            ("win32", Some("@deepseek-ai/dsh-cua-windows")),
            ("linux", None),
        ] {
            let imports = imported_plugin_names_for_platform(platform);
            assert!(imports.contains(&"@deepseek-ai/dsh-cua"));
            assert!(imports.contains(&"@deepseek-ai/dsh-computer-use"));
            assert_eq!(
                imports.contains(&"@deepseek-ai/dsh-cua-macos"),
                native == Some("@deepseek-ai/dsh-cua-macos")
            );
            assert_eq!(
                imports.contains(&"@deepseek-ai/dsh-cua-windows"),
                native == Some("@deepseek-ai/dsh-cua-windows")
            );
        }
    }

    #[test]
    fn loader_rows_carry_boolean_disabled_and_authored_config() {
        let rows = loader_rows_for_platform("darwin");
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0]["disabled"], false);
        assert!(rows[0].get("config").is_none());
        assert_eq!(rows[1]["disabled"], false);
        assert_eq!(rows[1]["config"]["agentPreset"], "ptc");
        assert_eq!(rows[2]["disabled"], true);
        assert_eq!(rows[2]["config"]["agentPreset"], "ptc");
        assert_eq!(rows[3]["disabled"], false);
        assert!(rows[3].get("config").is_none());
    }

    #[test]
    fn embedded_yaml_contains_authored_rows_and_directives() {
        for entry in COMPOSITION {
            assert!(PATCH_YAML.contains(entry.id), "{} in patch", entry.id);
            assert!(PATCH_YAML.contains(entry.name), "{} in patch", entry.name);
        }
        assert!(PATCH_YAML.contains("disabled: !!js process.platform !== 'darwin'"));
        assert!(PATCH_YAML.contains("disabled: !!js process.platform !== 'win32'"));
        assert_eq!(PATCH_YAML.matches("agentPreset: ptc").count(), 2);
    }

    #[test]
    fn bundle_manifest_preserves_name_patch_and_platform_admission() {
        let manifest = package_manifest();
        assert_eq!(manifest["name"], NAME);
        assert_eq!(manifest["dsh"]["bundle"]["patch"], "./cordis.patch.yml");
        assert_eq!(
            manifest["dsh"]["bundle"]["platforms"],
            dsh_prelude::serde_json::json!(["darwin", "win32"])
        );
        assert!(admits_host_platform("darwin", false));
        assert!(admits_host_platform("win32", false));
        assert!(!admits_host_platform("linux", false));
        assert!(!admits_host_platform("linux", true));
    }

    #[test]
    fn embedded_bundle_hook_shape_matches_native_boot_convention() {
        assert_eq!(PATCHES.len(), 1);
        assert_eq!(PATCHES[0].0, "cordis.patch.yml");
        assert_eq!(PATCHES[0].1, PATCH_YAML);
    }

    #[test]
    fn locale_catalog_preserves_every_asset_language() {
        assert_eq!(locale::ALL.len(), 8);
        assert_eq!(locale::get("en"), Some(locale::EN));
        assert_eq!(locale::get("zh"), Some(locale::ZH));
        assert_eq!(locale::get("missing"), None);
        assert_eq!(locale::ZH.detail, "docs/DETAIL.zh.md");
        for entry in locale::ALL {
            let path = format!("locale/{}.json", entry.language);
            let raw = assets::asset(&path).expect("locale asset exists");
            let text = std::str::from_utf8(raw).expect("locale assets are utf-8");
            let value: dsh_prelude::serde_json::Value =
                dsh_prelude::serde_json::from_str(text).expect("locale assets are json");
            assert_eq!(value["meta"]["title"], entry.title);
            assert_eq!(value["meta"]["description"], entry.description);
            assert_eq!(value["meta"]["detail"], entry.detail);
        }
    }

    #[test]
    fn static_assets_cover_metadata_detail_and_preview_files() {
        for path in [
            "package.json",
            "cordis.patch.yml",
            "icon.svg",
            "docs/DETAIL.md",
            "docs/DETAIL.zh.md",
            "docs/preview.svg",
            "docs/preview.zh.svg",
        ] {
            assert!(
                !assets::asset(path).unwrap_or_default().is_empty(),
                "{path}"
            );
        }
        assert_eq!(assets::asset("missing"), None);
        assert_eq!(
            assets::asset("cordis.patch.yml"),
            Some(PATCH_YAML.as_bytes())
        );
    }
}
