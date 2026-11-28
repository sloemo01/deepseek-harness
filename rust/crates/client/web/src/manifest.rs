//! Conversion between the browser boot wire and native static composition rows.

use dsh_client_modules::units::u137c::{BootManifest as ModuleBootManifest, SyncedConfigValues};
use dsh_ui_prelude::serde_json::{Map as JsonMap, Value};

use crate::composition::{StaticCompositionManifest, StaticPluginRow};
use crate::units::u143c::{BootManifest, BootPluginRow};

fn synced_config_value(config: &SyncedConfigValues) -> Value {
    Value::Object(
        config
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect::<JsonMap<_, _>>(),
    )
}

/// Project the module system's parsed boot manifest into the plugin rows consumed
/// by the existing boot orchestration contract.
pub fn boot_manifest_from_modules(manifest: &ModuleBootManifest) -> BootManifest {
    BootManifest {
        rev: manifest.rev.clone(),
        plugins: manifest
            .plugins
            .iter()
            .map(|row| BootPluginRow {
                id: row.id.clone(),
                inject: row.inject.clone(),
                immediately: row.immediately,
                config: row.config.as_ref().map(synced_config_value),
            })
            .collect(),
    }
}

/// Project the same wire rows into the static native composition manifest.
/// Module factories remain in the explicit [`crate::BrowserModuleRegistry`];
/// this projection intentionally carries no URLs, script state, or filesystem data.
pub fn static_manifest_from_modules(
    manifest: &ModuleBootManifest,
) -> Result<StaticCompositionManifest, String> {
    StaticCompositionManifest::new(
        manifest.rev.clone(),
        manifest
            .plugins
            .iter()
            .map(|row| {
                let mut static_row =
                    StaticPluginRow::new(row.id.clone()).injected(row.inject.iter().cloned());
                static_row.immediately = row.immediately;
                static_row.config = row.config.as_ref().map(synced_config_value);
                static_row
            })
            .collect(),
    )
}

/// Project rows already normalized for boot composition into static rows.
pub fn static_manifest_from_boot_rows(
    manifest: &BootManifest,
) -> Result<StaticCompositionManifest, String> {
    StaticCompositionManifest::new(
        manifest.rev.clone(),
        manifest
            .plugins
            .iter()
            .map(|row| {
                let mut static_row =
                    StaticPluginRow::new(row.id.clone()).injected(row.inject.iter().cloned());
                static_row.immediately = row.immediately;
                static_row.config = row.config.clone();
                static_row
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_client_modules::units::u137c::{BootPluginRow as ModulePluginRow, WebBootRelease};
    use dsh_ui_prelude::serde_json::json;

    #[test]
    fn module_rows_preserve_plugin_composition_fields() {
        let mut config = SyncedConfigValues::new();
        config.insert("theme".to_owned(), json!("dark"));
        let source = ModuleBootManifest {
            rev: "graph".to_owned(),
            release: Some(WebBootRelease {
                version: "1".to_owned(),
                commit: None,
            }),
            modules: Vec::new(),
            plugins: vec![
                ModulePluginRow {
                    id: "pkg".to_owned(),
                    inject: vec!["dep".to_owned()],
                    immediately: true,
                    config: Some(config),
                },
                ModulePluginRow {
                    id: "dep".to_owned(),
                    inject: Vec::new(),
                    immediately: false,
                    config: None,
                },
            ],
        };
        let boot = boot_manifest_from_modules(&source);
        assert_eq!(boot.plugins[0].config, Some(json!({"theme":"dark"})));
        let static_manifest = static_manifest_from_modules(&source).unwrap();
        assert_eq!(static_manifest.rows[0].inject, vec!["dep"]);
        assert!(static_manifest.rows[0].immediately);
    }
}
