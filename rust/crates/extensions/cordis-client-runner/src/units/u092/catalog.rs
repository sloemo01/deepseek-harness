//! Exact generated Client API and Slot catalogs.

use dsh_extensions_tool_cordis::units::u091::catalog::{
    ApiCatalog, ApiParameter, EventApiEntry, InheritedApiEntry, ServiceApiEntry, TypeApiEntry,
    query_event_api_with_types, query_service_api_with_types,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::OnceLock;

pub use dsh_extensions_tool_cordis::units::u091::catalog::CatalogQueryError;

static CLIENT_CATALOG: OnceLock<ApiCatalog> = OnceLock::new();

/// The generated browser-plane API catalog, deserialized once from data
/// extracted verbatim from the TypeScript oracle.
pub fn client_catalog() -> &'static ApiCatalog {
    CLIENT_CATALOG.get_or_init(|| {
        serde_json::from_str(include_str!("data/api-catalog.json"))
            .expect("embedded Client Cordis API catalog must be valid generated JSON")
    })
}

/// Every Client-visible service entry.
pub fn service_api() -> &'static [ServiceApiEntry] {
    &client_catalog().services
}

/// Every Client-visible event entry.
pub fn event_api() -> &'static [EventApiEntry] {
    &client_catalog().events
}

/// Every Client catalog type declaration.
pub fn type_api() -> &'static [TypeApiEntry] {
    &client_catalog().types
}

/// Inherited context API entries shared by the two planes.
pub fn inherited_ctx_api() -> &'static [InheritedApiEntry] {
    &client_catalog().inherited
}

/// Project the Client Service Catalog as a compact directory or exact contract.
pub fn query_service_api(key: Option<&str>) -> Result<Value, CatalogQueryError> {
    query_service_api_with_types(key, service_api(), type_api())
}

/// Project the Client Event Catalog as a compact directory or exact contract.
pub fn query_event_api(name: Option<&str>) -> Result<Value, CatalogQueryError> {
    query_event_api_with_types(name, event_api(), type_api())
}

/// Re-export parameter type for consumers of generated contracts.
pub type ClientApiParameter = ApiParameter;

/// One option a register call passes for a given slot cardinality.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientSlotOption {
    /// Option name as written in the register options object.
    pub name: String,
    /// Whether the cardinality requires it.
    pub requirement: String,
    /// Accepted type, in source spelling.
    #[serde(rename = "type")]
    pub type_: String,
    /// What it does, from the registrant's side.
    pub doc: String,
}

/// One browser-half slot a dynamic package can contribute UI into.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientSlotEntry {
    /// SlotMap key passed as the register call's `name`.
    pub key: String,
    /// Cardinality: `single`, `list`, `keyed`, `chain`, or `hoc`.
    pub kind: String,
    /// Data scope: `root`, `session`, or `session-maybe`.
    pub scope: String,
    /// First sentence of the contract prose.
    pub summary: String,
    /// Full contract prose from the SlotMap declaration.
    pub doc: String,
    /// Options this cardinality accepts (beyond `name`).
    #[serde(default, rename = "registerOptions")]
    pub register_options: Vec<ClientSlotOption>,
    /// Declarations of the props the owner passes down.
    #[serde(default, rename = "ownerProps")]
    pub owner_props: Vec<String>,
    /// Names of the shapes those props reference.
    #[serde(default, rename = "ownerPropsReferences")]
    pub owner_props_references: Vec<String>,
    /// Framework-supplied component props for this scope.
    #[serde(default, rename = "standardProps")]
    pub standard_props: Vec<String>,
    /// For keyed slots: how the key set is constrained and which keys are taken.
    #[serde(default, rename = "keyDomain")]
    pub key_domain: String,
    /// Opaque per-render-site context passed to slot-level hooks.
    #[serde(default, rename = "hookContext")]
    pub hook_context: String,
    /// Slot-level inject face every entry receives.
    #[serde(default, rename = "slotInject")]
    pub slot_inject: String,
    /// Which mounted entry makes this slot exist.
    #[serde(default, rename = "declaredBy")]
    pub declared_by: String,
    /// Entries the shipped composition already registered here.
    #[serde(default)]
    pub occupants: Vec<String>,
    /// Replacement risk classification.
    #[serde(default, rename = "replaceRisk")]
    pub replace_risk: String,
    /// A minimal browser half that registers into this slot.
    #[serde(default)]
    pub example: String,
    /// Source pointer of the contract declaration.
    #[serde(default)]
    pub source: String,
}

/// Generated Slot catalog payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientSlotCatalog {
    /// Rules that apply to every browser-half contribution, in reading order.
    pub notes: Vec<String>,
    /// Every slot the shipped bundle declares, sorted by key.
    pub slots: Vec<ClientSlotEntry>,
}

static SLOT_CATALOG: OnceLock<ClientSlotCatalog> = OnceLock::new();

/// The exact compile-time slot surface of the shipped product composition.
pub fn client_slot_catalog() -> &'static ClientSlotCatalog {
    SLOT_CATALOG.get_or_init(|| {
        serde_json::from_str(include_str!("data/slot-catalog.json"))
            .expect("embedded Client Slot catalog must be valid generated JSON")
    })
}

/// Rules applying to every browser-half contribution.
pub fn client_notes() -> &'static [String] {
    &client_slot_catalog().notes
}

/// Every shipped slot contract.
pub fn client_slot_api() -> &'static [ClientSlotEntry] {
    &client_slot_catalog().slots
}

/// Find one slot contract by exact key.
pub fn slot_entry(key: &str) -> Option<&'static ClientSlotEntry> {
    client_slot_api().iter().find(|entry| entry.key == key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_client_catalog_shape() {
        assert_eq!(service_api().len(), 8);
        assert_eq!(event_api().len(), 4);
        assert_eq!(type_api().len(), 159);
        assert_eq!(inherited_ctx_api().len(), 9);
        assert_eq!(client_slot_api().len(), 131);
        assert_eq!(client_notes().len(), 6);
    }

    #[test]
    fn exact_workspace_contract_matches_oracle_shape() {
        let value = query_service_api(Some("uiWorkspace")).unwrap();
        assert_eq!(value["mode"], "service");
        let names: Vec<&str> = value["referencedTypes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|entry| entry["name"].as_str())
            .collect();
        assert!(names.contains(&"StartSessionOptions"));
        assert!(names.contains(&"DraftInitializationOptions"));
        assert!(!names.contains(&"DraftInput"));
    }
}
