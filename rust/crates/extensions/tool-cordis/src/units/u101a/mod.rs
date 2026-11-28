//! Migration unit `u101a` for `packages/extensions/tool-cordis`.
//!
//! This unit owns the package's non-catalog behavior: live Config inspection,
//! first-party Host provider construction, exact tool validation/execution and
//! presentation, source locale dictionaries, and the two Cordis plugin rows.
//! API catalog data and projection algorithms remain in unit `u091`, whose
//! generated catalog this unit consumes.

pub mod config;
pub mod errors;
pub mod facades;
pub mod locale;
pub mod plugin;
pub mod present;
pub mod providers;
pub mod tool;

pub use config::{
    AcceptsMissing, ConfigQuery, ConfigSchemaProjector, ConfigSchemaProjectorFactory, ConfigStatus,
    EntryConfigState, LiveConfigError, LiveLoaderEntry, LiveLoaderFacade, LiveLoaderHandle,
    NativeConfigProjection, NativeConfigSchema, SharedConfigSchemaProjectorFactory,
    loader_expression_schema, parse_query, query_live_config,
};
pub use errors::{
    InspectError, InspectErrorCode, InspectQueryFailure, ProviderQueryError, ToolArgsError,
    ToolContextUnavailableError,
};
pub use facades::{
    AbortSignal, AgentHandle, CordisInspectFacade, CordisInspectHandle,
    CordisInspectMethodManifest, CordisInspectProviderManifest, CordisInspectProviderView,
    CordisToolsFacade, CordisToolsHandle, InspectPlatform, RegistrationDisposer,
};
pub use plugin::{
    CordisInspectProvidersPlugin, HOST_PLUGIN_INJECT, HOST_PLUGIN_NAME, HostProviderEnvironment,
    HostProvidersRegistration, SESSION_PLUGIN_INJECT, SESSION_PLUGIN_NAME, ToolCordisPlugin,
    register_host_providers,
};
pub use present::{GenericCallView, InspectCallArgs, InspectCallTarget, present_inspect_call};
pub use providers::{
    HostCordisInspectProviderRegistration, HostInspectProviderDeps, HostInspectQueryContext,
    ProviderFuture, host_inspect_providers, provider_failure_is_harness,
};
pub use tool::{
    CordisInspectTool, CordisInspectToolError, CordisInspectToolSchema, TOOL_DESCRIPTION,
    TOOL_NAME, ToolExecutionContext, cordis_inspect_parameters, render_cordis_inspect_output,
    validate_cordis_inspect_args,
};
