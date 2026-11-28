//! Migration unit `u008c` for `packages/host/plugin-inventory`.
//!
//! Read-only inventory projection types and pure lifecycle mapping. Loader and
//! preset-roster integration supply entries through the documented facade;
//! this unit owns no second runtime cache.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PluginEntryId(String);

pub fn plugin_entry_id(value: impl Into<String>) -> PluginEntryId {
    PluginEntryId(value.into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginFiberPhase {
    Pending,
    Loading,
    Active,
    Failed,
    Unloading,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FiberState {
    Pending,
    Loading,
    Active,
    Failed,
    Disposed,
    Unloading,
}

pub fn fiber_phase(state: FiberState) -> Option<PluginFiberPhase> {
    match state {
        FiberState::Pending => Some(PluginFiberPhase::Pending),
        FiberState::Loading => Some(PluginFiberPhase::Loading),
        FiberState::Active => Some(PluginFiberPhase::Active),
        FiberState::Failed => Some(PluginFiberPhase::Failed),
        FiberState::Disposed => None,
        FiberState::Unloading => Some(PluginFiberPhase::Unloading),
    }
}

/// One non-group Loader entry exposed to trusted clients.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginInventoryEntry {
    pub entry_id: PluginEntryId,
    pub module_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
    pub enabled: bool,
    pub fiber_phase: Option<PluginFiberPhase>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PresetPluginEnablement {
    Enabled(bool),
    Conditional(ConditionalEnablement),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConditionalEnablement {
    #[serde(rename = "conditional")]
    Conditional,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPresetPluginRow {
    pub entry_id: Option<String>,
    pub module_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
    pub enabled: PresetPluginEnablement,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    pub fiber_phase: Option<PluginFiberPhase>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPresetPluginGroup {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub is_default: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub broken: Option<String>,
    pub rows: Vec<AgentPresetPluginRow>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginInventorySnapshot {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub management_available: Option<bool>,
    pub entries: Vec<PluginInventoryEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_presets: Option<Vec<AgentPresetPluginGroup>>,
}

/// Input facade supplied by the Loader owner. The inventory projection reads
/// this current state on every call rather than caching a second truth.
#[derive(Debug, Clone, PartialEq)]
pub struct LoaderEntryProjection {
    pub entry_id: String,
    pub module_name: String,
    pub enabled: bool,
    pub fiber_state: Option<FiberState>,
    pub failure_diagnostic: Option<String>,
    pub meta: Option<Value>,
    pub group: bool,
}

/// Pure projection of current Loader entries in Loader order.
pub fn project_plugin_inventory(
    loader_entries: &[LoaderEntryProjection],
    agent_presets: Option<Vec<AgentPresetPluginGroup>>,
    management_available: bool,
) -> PluginInventorySnapshot {
    PluginInventorySnapshot {
        management_available: management_available.then_some(true),
        entries: loader_entries
            .iter()
            .filter(|entry| !entry.group)
            .map(|entry| PluginInventoryEntry {
                entry_id: plugin_entry_id(&entry.entry_id),
                module_name: entry.module_name.clone(),
                meta: entry.meta.clone(),
                enabled: entry.enabled,
                fiber_phase: entry.fiber_state.and_then(fiber_phase),
                diagnostic: entry.failure_diagnostic.clone(),
            })
            .collect(),
        agent_presets,
    }
}
