//! Migration unit `u092` for `packages/extensions/cordis-client-runner`.
//!
//! Complete Client-side dynamic Cordis runner behavior: generated catalogs,
//! inspect providers/registry, approval orchestration, lifecycle convergence,
//! guard decisions, stylesheet ownership, and the narrow persistent JavaScript
//! compatibility bridge for legacy dynamic package source.

pub mod catalog;
pub mod evaluator;
pub mod guard;
pub mod inspect_registry;
pub mod node_evaluator;
pub mod node_runtime;
pub mod orchestrator;
pub mod plugin;
pub mod providers;
pub mod runtime;
pub mod wire;

pub use catalog::{
    ClientSlotCatalog, ClientSlotEntry, ClientSlotOption, client_catalog, client_notes,
    client_slot_api, client_slot_catalog, event_api, inherited_ctx_api, query_event_api,
    query_service_api, service_api, slot_entry, type_api,
};
pub use evaluator::{
    ClientHalfEvaluator, DynamicCordisClosureEnv, DynamicCordisEvaluatedPlugin,
    DynamicCordisStyles, DynamicStyleInsertion, DynamicStyleSink, PreparedDynamicPlugin,
    StyleRecord, closure_trap_message, console_error_text, dynamic_client_redirects,
    harness_trap_message, is_dynamic_cordis_plugin, mirrored_console_error,
    non_plugin_return_message, parse_failure_message, redirect_for_render_message,
    undefined_return_message,
};
pub use guard::{
    CTX_VERBS, DynamicCordisGuard, DynamicGuardRejection, PreparedSlotRegistration, ServiceAccess,
    ServiceSeat, TIMER_VERBS,
};
pub use inspect_registry::{
    ClientCordisInspectHost, ClientCordisInspectProviderRegistration,
    ClientCordisInspectQueryContext, ClientCordisInspectRegistry, InspectCancellation,
};
pub use node_evaluator::{
    NodeApplyReport, NodeClientHalfEvaluator, NodeDisposeReport, NodeDynamicEvaluatorConfig,
    NodeDynamicWorker, NodePreparedPlugin,
};
pub use node_runtime::{
    InMemoryDynamicContributionBackend, NativeDynamicContributionBackend, NodeDynamicRuntimeBackend,
};
pub use orchestrator::{
    CordisRunActivity, CordisRunFailure, CordisRunFailureReason, CordisRunHostSeam,
    CordisRunOrchestrator, CordisRunRequest, CordisUserRunRequest, DynamicClientHalfLoader,
    DynamicCordisClientHalf, DynamicCordisLoadErrorCause, DynamicCordisLoadResult,
};
pub use plugin::{
    CordisClientRunnerAssembly, CordisRunnerFace, DynamicCordisRunnerEvents,
    DynamicCordisRunnerRemote, RemoteAnswer, RemoteCarrierError, RemoteCordisRunHost,
    RemoteDynamicHostInvoker, RemoteInspectHost, invoke_failure, wire_failure,
};
pub use providers::{
    ClientInspectProviderDeps, ClientSlotsInspectionFacade, ClientThemeInspectionFacade,
    LiveCompositionNode, client_builtin_inspection, client_inspect_providers,
};
pub use runtime::{
    CordisObservable, DynamicCordisLivePackage, DynamicCordisPackageRunner, DynamicCordisRunnerEnv,
    DynamicCordisSlotLedgerRow, DynamicFiber, DynamicGuardHooks, DynamicHostInvoker,
    DynamicModuleRegistration, DynamicRuntimeBackend, PackageRunnerLoader, SlotCrashEvent,
    SlotCrashSupervisor, module_id_of, render_failure_message,
};
pub use wire::*;
