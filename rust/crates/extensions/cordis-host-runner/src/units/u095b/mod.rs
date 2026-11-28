//! Migration unit `u095b`: process-local dynamic Cordis state, inspect routing, lifecycle, and runner service.

pub mod inspect;
pub mod json_schema;
pub mod lifecycle;
pub mod registry;
pub mod runner;
pub mod runtime;

pub use inspect::{
    CordisInspectRegistryService, HostCordisInspectProviderRegistration,
    HostCordisInspectQueryContext, InspectError, InspectErrorCode, InspectQueryFailure,
    ProviderQuery, ProviderQueryFailure, validate_manifest,
};
pub use json_schema::{validate_json_schema_value, validate_supported_json_schema};
pub use lifecycle::{
    HostActivation, ServiceDirectory, host_startup_error, missing_services, startup_failure_details,
};
pub use registry::*;
pub use runner::{
    DynamicCordisError, DynamicCordisRunnerService, DynamicCordisSnapshotRow,
    DynamicCordisSnapshotRun, HostHalfLauncher, NodeHostHalfLauncher, RunnerConfig,
    format_error_details, missing_plugin_message,
};
pub use runtime::{
    AgentDirectory, AgentHandle, CancellationToken, EventSink, NoAgents, RecordingEventSink,
    UserMessage, emit_json,
};
