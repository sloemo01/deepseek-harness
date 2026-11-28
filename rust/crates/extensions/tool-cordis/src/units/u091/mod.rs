//! Migration unit `u091` for `packages/extensions/tool-cordis`.
//!
//! This unit contains the complete Host-side inspection tool behavior owned by
//! the TypeScript package: generated API catalogs, progressive catalog queries,
//! live Config inspection orchestration, first-party provider manifests, and the
//! model-facing `cordis_inspect` tool contract.

pub mod catalog;
pub mod config;
pub mod inspect;
pub mod json;
pub mod providers;
pub mod tool;

pub use catalog::{
    ApiCatalog, ApiParameter, CatalogQueryError, EventApiEntry, InheritedApiEntry, ServiceApiEntry,
    ServiceApiMethod, TypeApiEntry, event_api, host_catalog, inherited_ctx_api, query_event_api,
    query_event_api_with_types, query_service_api, query_service_api_with_types,
    referenced_type_closure, referenced_type_closure_with, service_api, type_api,
};
pub use config::{
    ConfigQuery, ConfigSchemaProjector, ConfigStatus, EntryConfigState, LiveConfigError,
    LiveLoaderEntry, LiveLoaderFacade, NativeConfigProjection, loader_expression_schema,
    parse_query, query_live_config,
};
pub use inspect::{
    CordisInspectMethodManifest, CordisInspectProviderManifest, HostInspectQueryContext,
    InspectError, InspectErrorCode, ToolArgsError, ToolContextUnavailableError,
};
pub use json::to_js_json_pretty;
pub use providers::{
    CORDIS_INSPECT_PROVIDERS_INJECT, CORDIS_INSPECT_PROVIDERS_PLUGIN_NAME,
    HostCordisInspectProviderRegistration, HostInspectProviderDeps, ProviderQueryFailure,
    ProviderQueryFailureKind, host_inspect_providers,
};
pub use tool::{
    CordisInspectRouter, CordisInspectToolDefinition, CordisInspectToolError, GenericCallView,
    InspectPlatform, TOOL_CORDIS_INJECT, TOOL_CORDIS_PLUGIN_NAME, cordis_inspect_concurrency_safe,
    cordis_inspect_tool_definition, execute_cordis_inspect, present_inspect_call,
    present_inspect_call_checked, render_cordis_inspect_output, validate_cordis_inspect_arguments,
};
