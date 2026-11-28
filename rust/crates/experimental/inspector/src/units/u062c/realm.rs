//! Narrow realm and backend facades required by the Runtime domain router.
//!
//! The realm-session owner belongs to another migration unit. These traits expose only
//! the operations `worker/cdp/domains/runtime/session.ts` consumes, while preserving the
//! source contract's explicit supported/unsupported capability split and per-connection
//! object identity.

use std::sync::Arc;

use dsh_prelude::async_trait;
use dsh_prelude::serde_json::{Map, Value};

use crate::units::u046a::cdp::{RuntimeCompletion, RuntimeProperties, RuntimeRemoteObject};
use crate::units::u046a::ids::{
    InspectorRealmId, InspectorSourceGeneration, InspectorSourceId, RuntimeBackendObjectHandle,
};
use crate::units::u046a::protocol::InspectorSourceDescriptor;

use super::cdp_params::CdpCallArgument;

/// Backend-local selector for a native execution context within one realm.
///
/// Unlike the shared wire projection currently present in `u046a`, CDP context selectors
/// can be negative while they are being routed to synthetic Client contexts, so the
/// facade retains the exact ECMAScript integer shape.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RuntimeExecutionContext {
    Numeric { id: i64 },
    Unique { id: String },
}

/// Engine-independent evaluation options supported by Runtime backends.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RuntimeEvaluateRequest {
    pub expression: String,
    pub context: Option<RuntimeExecutionContext>,
    pub object_group: Option<String>,
    pub include_command_line_api: Option<bool>,
    pub silent: Option<bool>,
    pub return_by_value: Option<bool>,
    pub generate_preview: Option<bool>,
    pub user_gesture: Option<bool>,
    pub await_promise: Option<bool>,
    pub disable_breaks: Option<bool>,
    pub repl_mode: Option<bool>,
    pub allow_unsafe_eval_blocked_by_csp: Option<bool>,
    pub throw_on_side_effect: Option<bool>,
    pub serialization_options: Option<Map<String, Value>>,
    pub timeout_ms: Option<f64>,
}

/// Property enumeration request for one backend object.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RuntimeGetPropertiesRequest {
    pub own_properties: Option<bool>,
    pub accessor_properties_only: Option<bool>,
    pub generate_preview: Option<bool>,
    pub non_indexed_properties_only: Option<bool>,
}

/// Function invocation request within one inspected realm.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RuntimeCallFunctionRequest {
    pub function_declaration: String,
    pub context: Option<RuntimeExecutionContext>,
    pub receiver: Option<RuntimeBackendObjectHandle>,
    pub arguments: Option<Vec<crate::units::u046a::cdp::RuntimeCallArgument>>,
    pub object_group: Option<String>,
    pub silent: Option<bool>,
    pub return_by_value: Option<bool>,
    pub generate_preview: Option<bool>,
    pub user_gesture: Option<bool>,
    pub await_promise: Option<bool>,
    pub throw_on_side_effect: Option<bool>,
    pub serialization_options: Option<Map<String, Value>>,
}

/// Promise-await request for one retained backend object.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RuntimeAwaitPromiseRequest {
    pub return_by_value: Option<bool>,
    pub generate_preview: Option<bool>,
}

/// Runtime operations implemented inside one per-connection realm session.
#[async_trait]
pub trait RuntimeBackend: Send + Sync {
    async fn enable(&self) -> Result<(), String>;
    async fn disable(&self) -> Result<(), String>;
    async fn evaluate(&self, request: RuntimeEvaluateRequest) -> Result<RuntimeCompletion, String>;
    async fn get_properties(
        &self,
        handle: RuntimeBackendObjectHandle,
        request: RuntimeGetPropertiesRequest,
    ) -> Result<RuntimeProperties, String>;
    async fn call_function(
        &self,
        request: RuntimeCallFunctionRequest,
    ) -> Result<RuntimeCompletion, String>;
    async fn await_promise(
        &self,
        promise: RuntimeBackendObjectHandle,
        request: RuntimeAwaitPromiseRequest,
    ) -> Result<RuntimeCompletion, String>;
    async fn global_lexical_scope_names(
        &self,
        context: Option<RuntimeExecutionContext>,
    ) -> Result<Vec<String>, String>;
    async fn release_object(&self, handle: RuntimeBackendObjectHandle) -> Result<(), String>;
    async fn release_object_group(&self, group: String) -> Result<(), String>;
}

/// Realm-neutral Console event emitted by a backend.
#[derive(Clone, Debug, PartialEq)]
pub enum RuntimeConsoleBackendEvent {
    ConsoleApi {
        kind: crate::units::u046a::cdp::RuntimeConsoleType,
        arguments: Vec<RuntimeRemoteObject>,
        timestamp: f64,
        context_id: Option<i64>,
        stack_trace: Option<crate::units::u046a::cdp::RuntimeStackTrace>,
    },
    Exception {
        timestamp: f64,
        context_id: Option<i64>,
        details: crate::units::u046a::cdp::RuntimeExceptionDetails,
    },
}

/// Realm Console event source.
#[async_trait]
pub trait ConsoleBackend: Send + Sync {
    fn subscribe(
        &self,
        listener: Arc<dyn Fn(RuntimeConsoleBackendEvent) + Send + Sync>,
    ) -> Box<dyn FnOnce() + Send>;
    async fn clear(&self) -> Result<(), String>;
}

/// Stable description of one active realm generation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InspectorRealmDescriptor {
    pub realm_id: InspectorRealmId,
    pub source_id: InspectorSourceId,
    pub generation: InspectorSourceGeneration,
    pub kind: crate::units::u046a::cordis::CordisRuntimeSourceKind,
    pub label: String,
}

/// Execution-context ownership for one realm.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum InspectorRealmContext {
    Native,
    Synthetic {
        id: i64,
        unique_id: String,
        origin: String,
    },
}

/// Capabilities bound to one realm and one DevTools connection.
pub trait InspectorRealmSession: Send + Sync {
    /// Identity of this per-connection backend state; object routes compare this key,
    /// not only the realm id, because two DevTools connections retain disjoint handles.
    fn session_key(&self) -> usize;
    fn descriptor(&self) -> InspectorRealmDescriptor;
    fn context(&self) -> InspectorRealmContext;
    /// Runtime backend or the exact unsupported reason.
    fn runtime(&self) -> Result<Arc<dyn RuntimeBackend>, String>;
    /// Console backend or the exact unsupported reason.
    fn console(&self) -> Result<Arc<dyn ConsoleBackend>, String>;
    /// `Some(reason)` when Host-only native domains are unavailable for this realm.
    fn native_domains_unsupported_reason(&self) -> Option<String>;
    /// Release every connection-owned backend resource.
    fn close(&self);
}

/// Realm lifecycle event observed by one DevTools connection.
#[derive(Clone)]
pub enum InspectorRealmSessionEvent {
    Opened {
        session: Arc<dyn InspectorRealmSession>,
    },
    Closed {
        session: Arc<dyn InspectorRealmSession>,
    },
}

/// Active realm sessions visible to one DevTools connection.
pub trait InspectorRealmSessionSet: Send + Sync {
    fn connection_id(&self) -> String;
    fn all(&self) -> Vec<Arc<dyn InspectorRealmSession>>;
    fn host(&self) -> Arc<dyn InspectorRealmSession>;
    fn by_source(
        &self,
        source: &InspectorSourceDescriptor,
    ) -> Option<Arc<dyn InspectorRealmSession>>;
    fn by_context_id(&self, context_id: i64) -> Option<Arc<dyn InspectorRealmSession>>;
    fn by_unique_context_id(&self, unique_id: &str) -> Option<Arc<dyn InspectorRealmSession>>;
    fn subscribe(
        &self,
        listener: Arc<dyn Fn(InspectorRealmSessionEvent) + Send + Sync>,
    ) -> Box<dyn FnOnce() + Send>;
}

/// Convert parsed Client-independent call arguments after object-id routing.
pub fn routed_argument(
    argument: &CdpCallArgument,
    handle: RuntimeBackendObjectHandle,
) -> crate::units::u046a::cdp::RuntimeCallArgument {
    match argument {
        CdpCallArgument::Value { value } => crate::units::u046a::cdp::RuntimeCallArgument::Value {
            value: value.clone(),
        },
        CdpCallArgument::Unserializable { value } => {
            crate::units::u046a::cdp::RuntimeCallArgument::Unserializable {
                value: value.clone(),
            }
        }
        CdpCallArgument::Object { .. } => {
            crate::units::u046a::cdp::RuntimeCallArgument::Object { handle }
        }
        CdpCallArgument::Undefined => crate::units::u046a::cdp::RuntimeCallArgument::Undefined,
    }
}
