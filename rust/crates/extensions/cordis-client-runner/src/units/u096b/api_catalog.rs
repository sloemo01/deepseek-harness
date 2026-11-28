//! Generated Client Cordis API catalog and progressive query projections.
//!
//! The payload is generated verbatim from the TypeScript oracle's generated
//! `api-catalog.ts`; keeping it as data preserves source-owned documentation
//! and type declarations byte-for-byte while the query behavior is native Rust.

use dsh_extensions_tool_cordis::units::u091::catalog::{
    ApiCatalog, ApiParameter, EventApiEntry, InheritedApiEntry, ServiceApiEntry, TypeApiEntry,
    query_event_api_with_types, query_service_api_with_types,
};
use serde_json::Value;
use std::sync::OnceLock;

pub use dsh_extensions_tool_cordis::units::u091::catalog::CatalogQueryError;

static CLIENT_CATALOG: OnceLock<ApiCatalog> = OnceLock::new();

/// The generated browser-plane API catalog, deserialized once from embedded
/// source-owned data.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_client_catalog_shape() {
        assert_eq!(service_api().len(), 8);
        assert_eq!(event_api().len(), 4);
        assert_eq!(type_api().len(), 159);
        assert_eq!(inherited_ctx_api().len(), 9);
    }

    #[test]
    fn service_directory_and_exact_contract_match_oracle_projection() {
        let directory = query_service_api(None).unwrap();
        assert_eq!(directory["mode"], "catalog");
        assert_eq!(directory["services"].as_array().unwrap().len(), 8);

        let value = query_service_api(Some("uiWorkspace")).unwrap();
        assert_eq!(value["mode"], "service");
        assert_eq!(
            value["service"]["access"]["optional"]["expression"],
            "ctx.get(\"uiWorkspace\")"
        );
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

    #[test]
    fn event_exact_contract_and_unknown_errors_are_exact() {
        let directory = query_event_api(None).unwrap();
        assert_eq!(directory["mode"], "catalog");
        assert_eq!(directory["events"].as_array().unwrap().len(), 4);
        assert_eq!(
            query_event_api(Some("missing/event"))
                .unwrap_err()
                .to_string(),
            "no catalogued Event named \"missing/event\""
        );
    }
}
