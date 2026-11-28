//! Injected faces and the Package-owned `tool.view.cordis` slot vocabulary.

use serde::{Deserialize, Serialize};

use super::events::{CordisDynamicPackageId, CordisDynamicPluginId, CordisDynamicPluginRunId};

/// Slot name shared by dynamic Package business-view registrations and Run cards.
pub const TOOL_VIEW_CORDIS_SLOT: &str = "tool.view.cordis";
/// Dynamic Client registrations use this key before the guard binds identity.
pub const SELF_ENTRY_KEY: &str = "self";

/// Owner currency delivered to a dynamic Package's business view.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisToolViewOwnerProps {
    pub plugin_id: CordisDynamicPluginId,
    pub package_id: CordisDynamicPackageId,
    pub plugin_run_id: CordisDynamicPluginRunId,
}

/// Static description of the keyed session-scoped child slot. The actual slot
/// registry is owned by `dsh-client-ui-slots`; this value is the exact contract
/// consumed at that integration boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CordisToolViewSlotDeclaration {
    pub name: &'static str,
    pub kind: &'static str,
    pub scope: &'static str,
}

pub const CORDIS_TOOL_VIEW_SLOT: CordisToolViewSlotDeclaration = CordisToolViewSlotDeclaration {
    name: TOOL_VIEW_CORDIS_SLOT,
    kind: "keyed",
    scope: "session",
};
