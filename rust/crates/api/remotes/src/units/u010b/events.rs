//! Narrow native facades for the Cordis event plane used by this assembly.
//!
//! The TypeScript oracle reads `ctx.on`, scoped listener `this`, live `Agent`
//! object identity, `agent.ctx`, and arbitrary thrown values directly from
//! Cordis. Those primitives belong to the core/agent migration lanes rather
//! than to this crate. This module therefore defines only the exact surface the
//! forwarding adapter needs; the integration lane must back it with the real
//! native event plane rather than duplicating forwarding behavior elsewhere.

use dsh_api_gateway::units::u001::protocol::RemoteEventRejection;
use dsh_api_gateway::units::u001::types::CancelToken;
use serde_json::{Map, Value};
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// Test whether a JSON value survives the JavaScript JSON round trip required
/// by the oracle. Rust `serde_json::Value` already excludes non-finite numbers,
/// cycles, sparse arrays, symbols, class instances, and non-string keys; the
/// one representable value JavaScript still does not round-trip is negative
/// zero, which JSON text does not distinguish from positive zero.
pub fn is_lossless_json_value(value: &Value) -> bool {
    match value {
        Value::Number(number) => number
            .as_f64()
            .is_none_or(|number| !(number == 0.0 && number.is_sign_negative())),
        Value::Array(items) => items.iter().all(is_lossless_json_value),
        Value::Object(fields) => fields.values().all(is_lossless_json_value),
        Value::Null | Value::Bool(_) | Value::String(_) => true,
    }
}

/// Future returned by a Host waterfall continuation or listener.
pub type WaterfallFuture =
    Pin<Box<dyn Future<Output = Result<Option<Value>, HostWaterfallError>> + Send>>;
/// One-shot Cordis `next` continuation. Dropping it short-circuits the chain.
pub type WaterfallNext = Box<dyn FnOnce() -> WaterfallFuture + Send>;

/// Live Agent handle used only for scoped-event identity and lifetime.
///
/// `same_agent` is the native replacement for JavaScript object identity. The
/// agent-owning lane must cancel `context_released` exactly when the Agent
/// Context is disposed; the Gateway depends on that signal to reject an
/// in-flight scoped waterfall.
#[derive(Clone, Debug)]
pub struct AgentHandle {
    inner: Arc<AgentHandleInner>,
}

#[derive(Debug)]
struct AgentHandleInner {
    id: String,
    context_released: CancelToken,
}

impl AgentHandle {
    /// Construct the native scoped-event subject.
    pub fn new(id: impl Into<String>, context_released: CancelToken) -> Self {
        Self {
            inner: Arc::new(AgentHandleInner {
                id: id.into(),
                context_released,
            }),
        }
    }

    /// Stable Agent identity read from the scoped subject.
    pub fn id(&self) -> &str {
        &self.inner.id
    }

    /// Cancellation fired by release of the Agent Context.
    pub fn context_released(&self) -> CancelToken {
        self.inner.context_released.clone()
    }

    /// Whether both handles denote the same live Agent object.
    pub fn same_agent(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

/// Native representation of the sole waterfall request argument.
///
/// `fields` are the JSON-owning properties other than the reserved live `agent`
/// and `signal` fields. Rust's typed boundary makes the oracle's non-JSON and
/// invalid-signal cases unrepresentable; the agent identity check remains
/// dynamic because it is object identity, not data shape.
#[derive(Clone, Debug)]
pub struct ForwardedWaterfallRequest {
    /// JSON-safe request fields after the reserved live fields are separated.
    pub fields: Map<String, Value>,
    /// Live Agent carried directly by the request.
    pub agent: Option<AgentHandle>,
    /// Optional Host cancellation carried by the request.
    pub signal: Option<CancelToken>,
}

impl ForwardedWaterfallRequest {
    /// Construct a request with no live fields.
    pub fn new(fields: Map<String, Value>) -> Self {
        Self {
            fields,
            agent: None,
            signal: None,
        }
    }
}

/// Inputs to one registered waterfall listener, including the scope carrier
/// that JavaScript supplies implicitly as listener `this`.
#[derive(Clone, Debug)]
pub struct WaterfallCall {
    /// Agent recovered from the listener scope carrier; absent means the event
    /// was not emitted in an Agent-carried scope and must delegate immediately.
    pub carrier_agent: Option<AgentHandle>,
    /// Sole waterfall request argument.
    pub request: ForwardedWaterfallRequest,
}

/// Listener interface the native Cordis waterfall plane invokes.
pub trait WaterfallListener: Send + Sync {
    /// Handle one waterfall. Implementations that delegate must invoke `next`;
    /// returning without it intentionally short-circuits the Host chain.
    fn call(&self, call: WaterfallCall, next: WaterfallNext) -> WaterfallFuture;
}

/// Synchronous failure raised while accepting one ordinary Host event.
///
/// The event plane must propagate this failure to the emitter exactly as a
/// Cordis listener throw is propagated by `ctx.emit`; it must not poison the
/// queue or later events.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmitEventError {
    /// Stable error name (`Error` in the oracle).
    pub name: String,
    /// Validation diagnostic.
    pub message: String,
}

impl EmitEventError {
    /// Construct the oracle's ordinary `Error` validation failure.
    pub fn error(message: impl Into<String>) -> Self {
        Self {
            name: "Error".to_owned(),
            message: message.into(),
        }
    }
}

impl fmt::Display for EmitEventError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(&self.message)
    }
}

impl std::error::Error for EmitEventError {}

/// Fire-and-forget Host event listener. Arguments are JSON data, but the
/// listener still rejects numeric values JavaScript cannot round-trip (notably
/// negative zero) before enqueueing them.
pub type EmitListener = Arc<dyn Fn(Vec<Value>) -> Result<(), EmitEventError> + Send + Sync>;

/// Registration disposal returned by the event plane.
pub struct EventListenerDisposer(Box<dyn FnOnce() + Send>);

impl EventListenerDisposer {
    /// Construct from the plane's removal callback.
    pub fn new(dispose: impl FnOnce() + Send + 'static) -> Self {
        Self(Box::new(dispose))
    }

    /// Remove exactly this registration.
    pub fn dispose(self) {
        (self.0)()
    }
}

impl fmt::Debug for EventListenerDisposer {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output
            .debug_struct("EventListenerDisposer")
            .finish_non_exhaustive()
    }
}

/// Event-plane capability consumed by this package.
///
/// Registrations are scoped exactly like Cordis `ctx.on`: disposing must remove
/// only that listener, and listener order remains the event plane's concern.
/// The two waterfall allowlist entries are approval and user questions; all
/// other entries use `on_emit`.
pub trait HostEventRegistry: Send + Sync {
    /// Attach one positional-argument notification listener before returning.
    fn on_emit(&self, event: &'static str, listener: EmitListener) -> EventListenerDisposer;

    /// Attach one waterfall listener before returning.
    fn on_waterfall(
        &self,
        event: &'static str,
        listener: Arc<dyn WaterfallListener>,
    ) -> EventListenerDisposer;
}

/// Host-local waterfall failure preserving wire-safe remote rejection fields.
#[derive(Clone, Debug, PartialEq)]
pub struct HostWaterfallError {
    /// Stable error name (`TypeError` for local type failures).
    pub name: String,
    /// Correction-oriented message.
    pub message: String,
    /// Optional machine-readable code propagated from a Client rejection.
    pub code: Option<String>,
    /// Optional JSON details propagated from a Client rejection.
    pub details: Option<Value>,
}

impl HostWaterfallError {
    /// Construct an ordinary Host error.
    pub fn error(message: impl Into<String>) -> Self {
        Self {
            name: "Error".to_owned(),
            message: message.into(),
            code: None,
            details: None,
        }
    }

    /// Construct the exact local type failure used by the oracle.
    pub fn type_error(message: impl Into<String>) -> Self {
        Self {
            name: "TypeError".to_owned(),
            message: message.into(),
            code: None,
            details: None,
        }
    }

    /// Preserve a Client or Gateway rejection across the Host continuation.
    pub fn from_rejection(rejection: RemoteEventRejection) -> Self {
        Self {
            name: rejection.name,
            message: rejection.message,
            code: rejection.code,
            details: rejection.details,
        }
    }

    /// Project this failure back to the Gateway rejection vocabulary.
    pub fn to_rejection(&self) -> RemoteEventRejection {
        RemoteEventRejection {
            name: self.name.clone(),
            message: self.message.clone(),
            code: self.code.clone(),
            details: self.details.clone(),
        }
    }
}

impl fmt::Display for HostWaterfallError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(&self.message)
    }
}

impl std::error::Error for HostWaterfallError {}
