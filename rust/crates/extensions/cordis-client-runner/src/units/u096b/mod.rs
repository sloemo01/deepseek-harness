//! Migration unit `u096b` for the generated Client API catalog, closure
//! evaluation, dynamic context guard, and client plugin entry assembly.

pub mod api_catalog;
pub mod evaluator;
pub mod guard;
pub mod node_evaluator;
pub mod plugin;

pub use api_catalog::{
    CatalogQueryError, ClientApiParameter, client_catalog, event_api, inherited_ctx_api,
    query_event_api, query_service_api, service_api, type_api,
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
pub use node_evaluator::{
    NodeApplyReport, NodeClientHalfEvaluator, NodeDisposeReport, NodeDynamicEvaluatorConfig,
    NodeDynamicWorker, NodePreparedPlugin,
};
pub use plugin::{
    CordisClientRunnerAssembly, CordisRunnerFace, DynamicCordisRunnerEvents,
    DynamicCordisRunnerRemote, INJECT, NAME, RemoteAnswer, RemoteCarrierError, RemoteCordisRunHost,
    RemoteDynamicHostInvoker, RemoteInspectHost, invoke_failure, wire_failure,
};
