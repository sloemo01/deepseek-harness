//! Migration unit `u089a`: active-plugin package inventory request extension.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const PLUGIN_PACKAGES_FIELD: &str = "dsh_plugin_packages";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PluginPackageEntry {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PluginPackageInventory {
    pub version: u32,
    pub packages: Vec<PluginPackageEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PluginPackageInventoryConfig {
    #[serde(default = "default_enabled")]
    pub enabled: bool,
}
fn default_enabled() -> bool {
    true
}
impl Default for PluginPackageInventoryConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// Reject relative, absolute, drive/URL-colon package specifiers exactly as plugin inventory does.
pub fn bare_package_name(specifier: &str) -> Option<String> {
    if specifier.is_empty()
        || specifier.starts_with('.')
        || specifier.starts_with('/')
        || specifier.contains(':')
    {
        return None;
    }
    let segments: Vec<_> = specifier
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    if segments.is_empty() {
        return None;
    }
    if segments[0].starts_with('@') {
        if segments.len() < 2 {
            return None;
        }
        Some(format!("{}/{}", segments[0], segments[1]))
    } else {
        Some(segments[0].to_owned())
    }
}

fn package_json_path(module_root: &Path) -> PathBuf {
    module_root.join("package.json")
}

/// Read nearest package identity. Blank names/versions are omitted rather than guessed.
pub fn package_identity(module_root: &Path) -> Result<Option<PluginPackageEntry>, String> {
    let path = package_json_path(module_root);
    let text = fs::read_to_string(&path).map_err(|error| {
        format!(
            "plugin-package-inventory: cannot read {}: {error}",
            path.display()
        )
    })?;
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|error| {
        format!(
            "plugin-package-inventory: invalid JSON in {}: {error}",
            path.display()
        )
    })?;
    let name = value
        .get("name")
        .and_then(|name| name.as_str())
        .map(str::trim)
        .filter(|name| !name.is_empty());
    let Some(name) = name else { return Ok(None) };
    let version = value
        .get("version")
        .and_then(|version| version.as_str())
        .map(str::trim)
        .filter(|version| !version.is_empty())
        .map(str::to_owned);
    Ok(Some(PluginPackageEntry {
        name: name.to_owned(),
        version,
    }))
}

/// Narrow Cordis-facing plugin fiber snapshot required by this package.
#[derive(Clone, Debug)]
pub struct PluginInventoryFiber {
    pub module_root: PathBuf,
    pub group: bool,
    pub disabled: bool,
    pub active: bool,
}

/// Collect, deduplicate, and sort package identity for active non-group fibers.
/// Unreadable package identities are reported once in `warnings` and omitted.
pub fn collect_inventory(
    fibers: &[PluginInventoryFiber],
    config: &PluginPackageInventoryConfig,
) -> (PluginPackageInventory, Vec<String>) {
    if !config.enabled {
        return (
            PluginPackageInventory {
                version: 1,
                packages: vec![],
            },
            Vec::new(),
        );
    }
    let mut entries = Vec::new();
    let mut warnings = Vec::new();
    let mut warned = HashSet::new();
    for fiber in fibers {
        if fiber.group || fiber.disabled || !fiber.active {
            continue;
        }
        match package_identity(&fiber.module_root) {
            Ok(Some(entry)) => entries.push(entry),
            Ok(None) => {}
            Err(error) => {
                if warned.insert(fiber.module_root.clone()) {
                    warnings.push(error)
                }
            }
        }
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.version.cmp(&b.version)));
    entries.dedup_by(|a, b| a.name == b.name && a.version == b.version);
    (
        PluginPackageInventory {
            version: 1,
            packages: entries,
        },
        warnings,
    )
}

/// Exact request-extension wire value inserted as top-level `dsh_plugin_packages`.
pub fn inventory_wire_value(inventory: &PluginPackageInventory) -> serde_json::Value {
    serde_json::to_value(inventory).expect("inventory is serializable")
}
