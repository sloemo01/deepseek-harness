//! Environment-independent backend interfaces for inspected JavaScript realms.
//!
//! Rust does not have a JavaScript `node:inspector` object model in-process, so the
//! executable realm objects live behind these narrow traits. The method sets and
//! capability states are the exact contract from `shared/cdp/realm.ts`; native Host
//! transport and browser Client transports are supplied by adapters in `u047c` and by
//! cross-lane endpoint code.

use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value};
use std::fmt;

use crate::units::u046a::cdp::{
    RuntimeAwaitPromiseRequest, RuntimeCallFunctionRequest, RuntimeCompletion,
    RuntimeEvaluateRequest, RuntimeExecutionContext, RuntimeGetPropertiesRequest,
    RuntimeProperties, RuntimeScript,
};
use crate::units::u046a::ids::RuntimeBackendObjectHandle;

use super::debugger_types::{
    RuntimeCallFrameEvaluationRequest, RuntimeConsoleBackendEvent, RuntimeDebuggerEnableRequest,
    RuntimeDebuggerEvent, RuntimeDebuggerResumeRequest,
};

/// Errors are carried as exact user-visible/backend-visible message text. Structured
/// remote error categories stay in the transport-specific error types.
pub type RealmBackendResult<T> = Result<T, String>;

/// Validate and brand a string id allocated or accepted by the CDP adapter.
pub fn validate_cdp_string_id(value: &str, label: &str) -> Result<(), String> {
    if value.is_empty() || value.encode_utf16().count() > 16_384 {
        return Err(format!(
            "inspector CDP: {label} must contain 1 to 16384 characters"
        ));
    }
    Ok(())
}

macro_rules! cdp_id_type {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(String);

        impl $name {
            pub fn new(value: impl Into<String>, label: &str) -> Result<Self, String> {
                let value = value.into();
                validate_cdp_string_id(&value, label)?;
                Ok(Self(value))
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }

            pub fn into_string(self) -> String {
                self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(&self.0)
            }
        }

        impl TryFrom<String> for $name {
            type Error = String;

            fn try_from(value: String) -> Result<Self, Self::Error> {
                Self::new(value, stringify!($name))
            }
        }

        impl From<$name> for String {
            fn from(value: $name) -> Self {
                value.0
            }
        }
    };
}

cdp_id_type!(
    InspectorConnectionId,
    "Identity of one DevTools connection inside the Worker."
);
cdp_id_type!(
    CdpRemoteObjectId,
    "Runtime object id scoped to one DevTools connection."
);
cdp_id_type!(
    CdpScriptId,
    "Debugger script id scoped to one DevTools connection."
);
cdp_id_type!(
    CdpCallFrameId,
    "Debugger call-frame id scoped to one paused DevTools session."
);

/// Validate a positive numeric id allocated by the CDP adapter.
pub fn cdp_numeric_id(value: u64, label: &str) -> Result<u64, String> {
    if value == 0 || value > 9_007_199_254_740_991 {
        return Err(format!("inspector CDP: {label} must be a positive integer"));
    }
    Ok(value)
}

/// Raw notification emitted by a native engine protocol backend.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeProtocolNotification {
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Map<String, Value>>,
}

/// Explicitly supported or unsupported realm capability.
#[derive(Clone, Debug, PartialEq)]
pub enum RealmCapability<Backend> {
    Supported { backend: Backend },
    Unsupported { reason: String },
}

impl<Backend> RealmCapability<Backend> {
    pub fn supported(backend: Backend) -> Self {
        Self::Supported { backend }
    }

    pub fn unsupported(reason: impl Into<String>) -> Self {
        Self::Unsupported {
            reason: reason.into(),
        }
    }

    pub fn is_supported(&self) -> bool {
        matches!(self, Self::Supported { .. })
    }

    pub fn backend(&self) -> Option<&Backend> {
        match self {
            Self::Supported { backend } => Some(backend),
            Self::Unsupported { .. } => None,
        }
    }

    pub fn unsupported_reason(&self) -> Option<&str> {
        match self {
            Self::Supported { .. } => None,
            Self::Unsupported { reason } => Some(reason),
        }
    }
}

/// Runtime operations implemented inside one per-connection realm session.
#[async_trait]
pub trait RuntimeBackend: Send + Sync {
    /// Prepare Runtime events and execution state for this connection.
    async fn enable(&self) -> RealmBackendResult<()>;
    /// Disable Runtime events and release backend session state.
    async fn disable(&self) -> RealmBackendResult<()>;
    /// Evaluate source in this realm.
    async fn evaluate(
        &self,
        request: &RuntimeEvaluateRequest,
    ) -> RealmBackendResult<RuntimeCompletion<RuntimeBackendObjectHandle>>;
    /// Enumerate one retained object's properties.
    async fn get_properties(
        &self,
        request: &RuntimeGetPropertiesRequest<RuntimeBackendObjectHandle>,
    ) -> RealmBackendResult<RuntimeProperties<RuntimeBackendObjectHandle>>;
    /// Invoke a function with references owned by this realm session.
    async fn call_function(
        &self,
        request: &RuntimeCallFunctionRequest<RuntimeBackendObjectHandle>,
    ) -> RealmBackendResult<RuntimeCompletion<RuntimeBackendObjectHandle>>;
    /// Await one retained Promise.
    async fn await_promise(
        &self,
        request: &RuntimeAwaitPromiseRequest<RuntimeBackendObjectHandle>,
    ) -> RealmBackendResult<RuntimeCompletion<RuntimeBackendObjectHandle>>;
    /// Read names visible in one backend execution context's global lexical scope.
    async fn global_lexical_scope_names(
        &self,
        context: Option<&RuntimeExecutionContext>,
    ) -> RealmBackendResult<Vec<String>>;
    /// Release one backend object reference.
    async fn release_object(&self, handle: &RuntimeBackendObjectHandle) -> RealmBackendResult<()>;
    /// Release every backend object retained under one group.
    async fn release_object_group(&self, group: &str) -> RealmBackendResult<()>;
}

/// Disposer returned by backend event subscriptions.
pub type BackendDisposer = Box<dyn FnOnce() + Send>;

/// Realm Console event source.
#[async_trait]
pub trait ConsoleBackend: Send + Sync {
    /// Subscribe to Console and uncaught-exception events.
    fn subscribe(
        &self,
        listener: Box<dyn Fn(RuntimeConsoleBackendEvent<RuntimeBackendObjectHandle>) + Send + Sync>,
    ) -> BackendDisposer;
    /// Clear backend-owned Console history when supported.
    async fn clear(&self) -> RealmBackendResult<()>;
}

/// Realm script catalog independent of CDP ScriptId allocation.
#[async_trait]
pub trait SourceBackend: Send + Sync {
    /// Every script currently known to this realm.
    async fn list_scripts(&self) -> RealmBackendResult<Vec<RuntimeScript>>;
    /// Read source text for one realm-local script key.
    async fn get_script_source(
        &self,
        script_key: &crate::units::u046a::ids::RuntimeScriptKey,
    ) -> RealmBackendResult<String>;
    /// Read an optional source map for one realm-local script key.
    async fn get_source_map(
        &self,
        script_key: &crate::units::u046a::ids::RuntimeScriptKey,
    ) -> RealmBackendResult<Option<String>>;
    /// Subscribe to scripts discovered after the initial catalog read.
    fn subscribe(&self, listener: Box<dyn Fn(RuntimeScript) + Send + Sync>) -> BackendDisposer;
}

/// Active JavaScript debugging backend for one realm session.
#[async_trait]
pub trait DebuggerBackend: Send + Sync {
    /// Enable debugger events for this connection.
    async fn enable(
        &self,
        request: &RuntimeDebuggerEnableRequest,
    ) -> RealmBackendResult<Map<String, Value>>;
    /// Disable debugger events for this connection.
    async fn disable(&self) -> RealmBackendResult<Map<String, Value>>;
    /// Pause this realm.
    async fn pause(&self) -> RealmBackendResult<Map<String, Value>>;
    /// Resume this realm.
    async fn resume(
        &self,
        request: &RuntimeDebuggerResumeRequest,
    ) -> RealmBackendResult<Map<String, Value>>;
    /// Evaluate an expression in one paused frame.
    async fn evaluate_on_call_frame(
        &self,
        request: &RuntimeCallFrameEvaluationRequest,
    ) -> RealmBackendResult<RuntimeCompletion<RuntimeBackendObjectHandle>>;
    /// Subscribe to paused, resumed, and breakpoint events.
    fn subscribe(
        &self,
        listener: Box<dyn Fn(RuntimeDebuggerEvent<RuntimeBackendObjectHandle>) + Send + Sync>,
    ) -> BackendDisposer;
}

/// Explicit Host-only native protocol adapter for domains not yet normalized.
#[async_trait]
pub trait NativeDomainBackend: Send + Sync {
    /// Execute one native protocol request.
    async fn request(
        &self,
        method: &str,
        params: &Map<String, Value>,
    ) -> RealmBackendResult<Map<String, Value>>;
    /// Subscribe to native protocol notifications.
    fn subscribe(
        &self,
        listener: Box<dyn Fn(NativeProtocolNotification) + Send + Sync>,
    ) -> BackendDisposer;
}
