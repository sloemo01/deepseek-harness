//! `__DSH_BOOT__` wire manifest parsing, validation, and normalized views.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::release::WebBootRelease;
use super::synced_config::SyncedConfigValues;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WebBootEntry {
    pub id: String,
    pub url: String,
    pub rev: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inject: Vec<String>,
    #[serde(default)]
    pub immediately: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub external: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<SyncedConfigValues>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WebBootBatchPhase {
    Bootstrap,
    Application,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WebBootBatch {
    pub phase: WebBootBatchPhase,
    pub url: String,
    pub rev: String,
    pub entries: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WebBootGraph {
    pub rev: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<WebBootRelease>,
    pub entries: Vec<WebBootEntry>,
    pub batches: Vec<WebBootBatch>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BootModuleRow {
    pub id: String,
    pub url: String,
    pub initial_url: String,
    pub rev: String,
    pub inject: Vec<String>,
    pub external: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BootPluginRow {
    pub id: String,
    pub immediately: bool,
    pub config: Option<SyncedConfigValues>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BootManifest {
    pub release: Option<WebBootRelease>,
    pub modules: Vec<BootModuleRow>,
    pub plugins: Vec<BootPluginRow>,
}

pub fn strip_client_suffix(spec: &str) -> &str {
    spec.strip_suffix("/client").unwrap_or(spec)
}

/// Parse the boot graph at the wire boundary. Malformed input fails loud: the
/// shell cannot boot a page without a valid manifest.
pub fn parse_boot_manifest(wire: &Value) -> Result<BootManifest, String> {
    let graph: WebBootGraph = serde_json::from_value(wire.clone())
        .map_err(|error| format!("client-modules: malformed boot manifest: {error}"))?;
    if graph.rev.is_empty() {
        return Err("client-modules: boot manifest rev must be a non-empty string".into());
    }
    let mut ids = std::collections::BTreeSet::new();
    let mut module_rows = Vec::new();
    let mut plugin_rows = Vec::new();
    for entry in &graph.entries {
        if entry.id.is_empty() || entry.url.is_empty() || entry.rev.is_empty() {
            return Err(format!(
                "client-modules: boot manifest entry {:?} must carry non-empty string id/url/rev",
                entry.id
            ));
        }
        if !ids.insert(entry.id.clone()) {
            return Err(format!(
                "client-modules: duplicate graph entry {:?}",
                entry.id
            ));
        }
        module_rows.push(BootModuleRow {
            id: entry.id.clone(),
            url: entry.url.clone(),
            initial_url: entry.url.clone(),
            rev: entry.rev.clone(),
            inject: entry.inject.clone(),
            external: entry.external.clone(),
        });
        plugin_rows.push(BootPluginRow {
            id: entry.id.clone(),
            immediately: entry.immediately,
            config: entry.config.clone(),
        });
    }
    let mut batch_membership = std::collections::BTreeMap::new();
    for batch in &graph.batches {
        if batch.url.is_empty() || batch.rev.is_empty() {
            return Err("client-modules: boot manifest batch must carry non-empty url/rev".into());
        }
        for id in &batch.entries {
            if !ids.contains(id) {
                return Err(format!(
                    "client-modules: batch {:?} references unknown entry {id:?}",
                    batch.url
                ));
            }
            if batch_membership.insert(id.clone(), batch).is_some() {
                return Err(format!(
                    "client-modules: entry {id:?} belongs to multiple boot batches"
                ));
            }
        }
    }
    if batch_membership.len() != ids.len() {
        return Err("client-modules: every boot entry must belong to exactly one batch".into());
    }
    // Initial combo URLs replace row URLs wherever the entry is delivered by one combo.
    for row in &mut module_rows {
        if let Some(batch) = batch_membership.get(&row.id) {
            row.initial_url = batch.url.clone();
        }
    }
    Ok(BootManifest {
        release: graph.release,
        modules: module_rows,
        plugins: plugin_rows,
    })
}

/// Read just the release identity without validating the rest. A malformed graph
/// counts as none so an unknown future release cannot be mistaken for the boot release.
pub fn read_release(wire: &Value) -> Option<WebBootRelease> {
    wire.get("release")
        .and_then(|release| serde_json::from_value(release.clone()).ok())
}
