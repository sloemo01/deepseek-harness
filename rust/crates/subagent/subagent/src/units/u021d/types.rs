//! Consumer-facing subagent contracts migrated from `types.ts`.
//!
//! The surrounding Cordis/agent runtime is still being migrated, so process
//! identity and cancellation are represented by small native values here. All
//! durable and wire-visible fields keep the TypeScript names and JSON shape.

use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use dsh_prelude::async_trait;
use dsh_prelude::futures;
use dsh_prelude::futures::future::BoxFuture;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Value};
use dsh_prelude::tokio::{self, sync::Notify};
use dsh_prelude::uuid;

pub type SessionId = String;
pub type MessageId = String;
pub type SessionSeq = u64;
pub type SessionLogOffset = usize;
pub type ContentBlock = Value;
pub type ObjectJsonSchema = Value;
pub type AgentOptions = Value;

/// Machine-routable subagent failure code (`SubagentErrorCode` in the oracle).
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SubagentErrorCode {
    UnsupportedCapability,
    DuplicateProvider,
    NoProvider,
    ProviderChanged,
    PresetUnavailable,
    PresetSelectionDisabled,
    PresetNotAllowed,
    ModelSelectionDisabled,
    InvalidModelSelectionSettings,
    ModelRouteNotAllowed,
    LlmProviderNotFound,
    ModelDoesNotSupportImages,
    DepthExceeded,
    InvalidDepth,
    InvalidCwd,
    WorkingDirectoryUnavailable,
    Unauthorized,
    ActivationLimitReached,
    ActivationClosing,
    ActivationTeardownFailed,
    DuplicateChild,
    Draining,
    InputClosed,
    StructuredOutputPendingInput,
    Cancelled,
    NotResumable,
    NotContinuable,
    ContinuationUnavailable,
    PersistenceUnavailable,
    InvalidAgentName,
    DuplicateAgentName,
    AgentNameNotFound,
    SubagentControlQueryUnavailable,
    SubagentControlProjectionsUnavailable,
    SubagentControlSessionStoreUnavailable,
}

impl SubagentErrorCode {
    /// Exact wire spelling used by the TypeScript `HarnessError.code` field.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UnsupportedCapability => "UNSUPPORTED_CAPABILITY",
            Self::DuplicateProvider => "DUPLICATE_PROVIDER",
            Self::NoProvider => "NO_PROVIDER",
            Self::ProviderChanged => "PROVIDER_CHANGED",
            Self::PresetUnavailable => "PRESET_UNAVAILABLE",
            Self::PresetSelectionDisabled => "PRESET_SELECTION_DISABLED",
            Self::PresetNotAllowed => "PRESET_NOT_ALLOWED",
            Self::ModelSelectionDisabled => "MODEL_SELECTION_DISABLED",
            Self::InvalidModelSelectionSettings => "INVALID_MODEL_SELECTION_SETTINGS",
            Self::ModelRouteNotAllowed => "MODEL_ROUTE_NOT_ALLOWED",
            Self::LlmProviderNotFound => "LLM_PROVIDER_NOT_FOUND",
            Self::ModelDoesNotSupportImages => "MODEL_DOES_NOT_SUPPORT_IMAGES",
            Self::DepthExceeded => "DEPTH_EXCEEDED",
            Self::InvalidDepth => "INVALID_DEPTH",
            Self::InvalidCwd => "INVALID_CWD",
            Self::WorkingDirectoryUnavailable => "WORKING_DIRECTORY_UNAVAILABLE",
            Self::Unauthorized => "UNAUTHORIZED",
            Self::ActivationLimitReached => "ACTIVATION_LIMIT_REACHED",
            Self::ActivationClosing => "ACTIVATION_CLOSING",
            Self::ActivationTeardownFailed => "ACTIVATION_TEARDOWN_FAILED",
            Self::DuplicateChild => "DUPLICATE_CHILD",
            Self::Draining => "DRAINING",
            Self::InputClosed => "INPUT_CLOSED",
            Self::StructuredOutputPendingInput => "STRUCTURED_OUTPUT_PENDING_INPUT",
            Self::Cancelled => "CANCELLED",
            Self::NotResumable => "NOT_RESUMABLE",
            Self::NotContinuable => "NOT_CONTINUABLE",
            Self::ContinuationUnavailable => "CONTINUATION_UNAVAILABLE",
            Self::PersistenceUnavailable => "PERSISTENCE_UNAVAILABLE",
            Self::InvalidAgentName => "INVALID_AGENT_NAME",
            Self::DuplicateAgentName => "DUPLICATE_AGENT_NAME",
            Self::AgentNameNotFound => "AGENT_NAME_NOT_FOUND",
            Self::SubagentControlQueryUnavailable => "SUBAGENT_CONTROL_QUERY_UNAVAILABLE",
            Self::SubagentControlProjectionsUnavailable => {
                "SUBAGENT_CONTROL_PROJECTIONS_UNAVAILABLE"
            }
            Self::SubagentControlSessionStoreUnavailable => {
                "SUBAGENT_CONTROL_SESSION_STORE_UNAVAILABLE"
            }
        }
    }
}

/// Typed failure shared by service and provider operations.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct SubagentError {
    pub message: String,
    pub code: String,
}

impl SubagentError {
    pub fn new(message: impl Into<String>, code: SubagentErrorCode) -> Self {
        Self {
            message: message.into(),
            code: code.as_str().to_owned(),
        }
    }

    pub fn cancelled(message: impl Into<String>) -> Self {
        Self::new(message, SubagentErrorCode::Cancelled)
    }
}

impl fmt::Display for SubagentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for SubagentError {}

pub type SubagentResult<T> = Result<T, SubagentError>;

/// Cooperative pre-publication/admission cancellation.
///
/// This is the native counterpart of the oracle's `AbortSignal` at this seam:
/// cancellation is monotonic, synchronous to observe, and waitable.
#[derive(Clone, Default)]
pub struct CancellationToken {
    inner: Arc<CancellationInner>,
}

#[derive(Default)]
struct CancellationInner {
    cancelled: AtomicBool,
    notify: Notify,
    listeners: Mutex<Vec<(usize, Arc<dyn Fn() + Send + Sync>)>>,
    next_listener: AtomicUsize,
}

impl fmt::Debug for CancellationToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CancellationToken")
            .field("cancelled", &self.is_cancelled())
            .finish()
    }
}

impl CancellationToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancelled() -> Self {
        let token = Self::new();
        token.cancel();
        token
    }

    pub fn cancel(&self) {
        if !self.inner.cancelled.swap(true, Ordering::SeqCst) {
            self.inner.notify.notify_waiters();
            let listeners = self
                .inner
                .listeners
                .lock()
                .expect("cancellation listener mutex poisoned")
                .iter()
                .map(|(_, callback)| callback.clone())
                .collect::<Vec<_>>();
            for callback in listeners {
                callback();
            }
        }
    }

    /// Register a cancellation callback. Dropping the registration removes it,
    /// mirroring `removeEventListener` in the TypeScript API.
    pub fn on_cancel(&self, callback: Arc<dyn Fn() + Send + Sync>) -> AbortRegistration {
        let id = self.inner.next_listener.fetch_add(1, Ordering::SeqCst);
        let mut invoke_now = self.is_cancelled();
        if !invoke_now {
            self.inner
                .listeners
                .lock()
                .expect("cancellation listener mutex poisoned")
                .push((id, callback.clone()));
            if self.is_cancelled() && self.remove_cancel_listener(id) {
                invoke_now = true;
            }
        }
        if invoke_now {
            callback();
        }
        AbortRegistration {
            token: self.clone(),
            id,
            active: AtomicBool::new(true),
        }
    }

    fn remove_cancel_listener(&self, id: usize) -> bool {
        let mut listeners = self
            .inner
            .listeners
            .lock()
            .expect("cancellation listener mutex poisoned");
        let before = listeners.len();
        listeners.retain(|(registered, _)| *registered != id);
        listeners.len() != before
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.cancelled.load(Ordering::SeqCst)
    }

    pub async fn wait(&self) {
        if self.is_cancelled() {
            return;
        }
        let (sender, receiver) = tokio::sync::oneshot::channel::<()>();
        let sender = Arc::new(Mutex::new(Some(sender)));
        let registration = self.on_cancel(Arc::new(move || {
            if let Some(sender) = sender
                .lock()
                .expect("cancellation sender mutex poisoned")
                .take()
            {
                let _ = sender.send(());
            }
        }));
        let _ = receiver.await;
        registration.remove();
    }

    pub fn throw_if_cancelled(&self) -> SubagentResult<()> {
        if self.is_cancelled() {
            Err(SubagentError::cancelled("the operation was cancelled"))
        } else {
            Ok(())
        }
    }
}

/// RAII removal of one cancellation callback.
pub struct AbortRegistration {
    token: CancellationToken,
    id: usize,
    active: AtomicBool,
}

impl AbortRegistration {
    pub fn remove(&self) {
        if self.active.swap(false, Ordering::SeqCst) {
            self.token.remove_cancel_listener(self.id);
        }
    }
}

impl Drop for AbortRegistration {
    fn drop(&mut self) {
        if self.active.swap(false, Ordering::SeqCst) {
            self.token.remove_cancel_listener(self.id);
        }
    }
}

/// Current concurrency capacity of one subagent tree; observing it reserves no slots.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
pub struct SubagentCapacity {
    pub running: usize,
    pub limit: usize,
}

/// Identifies one subagent residency epoch across its lifecycle event pair.
pub type SubagentRunId = String;

/// Brand a string as a `SubagentRunId` (identity in Rust as in TypeScript).
pub fn subagent_run_id(id: impl Into<String>) -> SubagentRunId {
    id.into()
}

/// Native representation of an exact live Agent at this migration boundary.
///
/// Equality and hashing are pointer identity, matching the oracle's exact-object
/// checks rather than comparing only durable ids. Runtime integration supplies
/// the real implementation behind the same identity semantics.
#[derive(Clone, Debug)]
pub struct AgentRef {
    inner: Arc<AgentInner>,
}

#[derive(Debug)]
struct AgentInner {
    id: SessionId,
    session_id: SessionId,
    parent_session_id: Option<SessionId>,
    cwd: String,
    status: AtomicUsize,
    next_turn: AtomicUsize,
    next_step: AtomicUsize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentStatus {
    Idle,
    Running,
}

impl AgentRef {
    pub fn new(
        id: impl Into<SessionId>,
        session_id: impl Into<SessionId>,
        parent_session_id: Option<SessionId>,
        cwd: impl Into<String>,
    ) -> Self {
        Self {
            inner: Arc::new(AgentInner {
                id: id.into(),
                session_id: session_id.into(),
                parent_session_id,
                cwd: cwd.into(),
                status: AtomicUsize::new(0),
                next_turn: AtomicUsize::new(0),
                next_step: AtomicUsize::new(0),
            }),
        }
    }

    pub fn root(id: impl Into<SessionId>, cwd: impl Into<String>) -> Self {
        let id = id.into();
        Self::new(id.clone(), id, None, cwd)
    }

    pub fn id(&self) -> &SessionId {
        &self.inner.id
    }

    pub fn session_id(&self) -> &SessionId {
        &self.inner.session_id
    }

    pub fn parent_session_id(&self) -> Option<&SessionId> {
        self.inner.parent_session_id.as_ref()
    }

    pub fn cwd(&self) -> &str {
        &self.inner.cwd
    }

    pub fn same_agent(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }

    pub fn status(&self) -> AgentStatus {
        if self.inner.status.load(Ordering::SeqCst) == 0 {
            AgentStatus::Idle
        } else {
            AgentStatus::Running
        }
    }

    pub fn set_status(&self, status: AgentStatus) {
        self.inner.status.store(
            match status {
                AgentStatus::Idle => 0,
                AgentStatus::Running => 1,
            },
            Ordering::SeqCst,
        );
    }

    pub fn next_turn_len(&self) -> usize {
        self.inner.next_turn.load(Ordering::SeqCst)
    }

    pub fn next_step_len(&self) -> usize {
        self.inner.next_step.load(Ordering::SeqCst)
    }

    /// Queue input for a later turn (`followup` in the Agent API).
    pub fn followup(&self) -> MessageId {
        self.inner.next_turn.fetch_add(1, Ordering::SeqCst);
        uuid::Uuid::new_v4().to_string()
    }

    /// Steer input toward the nearest step (`steer` in the Agent API).
    pub fn steer(&self) -> MessageId {
        self.inner.next_step.fetch_add(1, Ordering::SeqCst);
        uuid::Uuid::new_v4().to_string()
    }

    /// Test/integration hook consumed by the eventual Agent runtime adapter.
    pub fn mark_input_claimed(&self) {
        self.inner.next_turn.store(0, Ordering::SeqCst);
        self.inner.next_step.store(0, Ordering::SeqCst);
    }
}

impl PartialEq for AgentRef {
    fn eq(&self, other: &Self) -> bool {
        self.same_agent(other)
    }
}
impl Eq for AgentRef {}
impl std::hash::Hash for AgentRef {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.inner).hash(state);
    }
}

impl fmt::Display for AgentRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

/// Delivery recipient selected when an activation is created.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "lowercase")]
pub enum SubagentResultDelivery {
    Parent,
    Caller,
}

/// One managed child execution and its result delivery policy.
#[derive(Clone, Debug)]
pub struct SubagentActivationSpec {
    pub provider: String,
    pub label: String,
    pub name: Option<String>,
    pub child_id: Option<SessionId>,
    pub signal: CancellationToken,
    pub delivery: SubagentResultDelivery,
    pub cwd: Option<String>,
    pub agent_preset: Option<String>,
    pub prompt: Vec<ContentBlock>,
    pub parent: AgentRef,
    pub agent_options: Option<AgentOptions>,
    pub output_schema: Option<ObjectJsonSchema>,
    pub max_depth: Option<u64>,
}

/// A managed execution; disposal addresses this exact activation epoch.
pub struct SubagentActivation {
    pub child_id: SessionId,
    pub name: String,
    pub message_id: Option<MessageId>,
    pub result: futures::future::Shared<BoxFuture<'static, SubagentResult<SubagentRunResult>>>,
    dispose: Arc<dyn Fn() -> BoxFuture<'static, SubagentResult<()>> + Send + Sync>,
}

impl SubagentActivation {
    pub fn new(
        child_id: SessionId,
        name: String,
        message_id: Option<MessageId>,
        result: futures::future::Shared<BoxFuture<'static, SubagentResult<SubagentRunResult>>>,
        dispose: Arc<dyn Fn() -> BoxFuture<'static, SubagentResult<()>> + Send + Sync>,
    ) -> Self {
        Self {
            child_id,
            name,
            message_id,
            result,
            dispose,
        }
    }

    pub async fn dispose(&self) -> SubagentResult<()> {
        (self.dispose)().await
    }
}

/// Model-facing names of one live tree member and its direct creator.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct SubagentMemberNames {
    #[serde(rename = "self")]
    pub self_name: String,
    pub parent: Option<String>,
}

/// Authority under which one interrupt request is admitted.
#[derive(Clone, Debug)]
pub enum SubagentInterruptAuthority {
    User,
    Ancestor { agent: AgentRef },
}

/// Options for one model-authored message within a subagent tree.
#[derive(Clone, Debug)]
pub struct SubagentSendMessageOptions {
    pub signal: CancellationToken,
}

/// Observe-only identifying detail for a published subagent run.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
pub struct SubagentRunInfo {
    pub run_id: SubagentRunId,
    pub provider: String,
    pub parent_session_id: SessionId,
    pub id: SessionId,
    pub local: bool,
}

/// Why a subagent run ended. The representation remains open for backend extensions.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(transparent)]
pub struct SubagentStopReason(pub String);

impl SubagentStopReason {
    pub const COMPLETED: &'static str = "completed";
    pub const ABORTED: &'static str = "aborted";
    pub const ERROR: &'static str = "error";
    pub const MAX_TOKENS: &'static str = "max-tokens";
    pub const REFUSAL: &'static str = "refusal";

    pub fn completed() -> Self {
        Self(Self::COMPLETED.to_owned())
    }
    pub fn aborted() -> Self {
        Self(Self::ABORTED.to_owned())
    }
    pub fn error() -> Self {
        Self(Self::ERROR.to_owned())
    }
    pub fn max_tokens() -> Self {
        Self(Self::MAX_TOKENS.to_owned())
    }
    pub fn refusal() -> Self {
        Self(Self::REFUSAL.to_owned())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SubagentStopReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The terminal outcome of a subagent run.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
pub struct SubagentRunResult {
    pub output: Vec<ContentBlock>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub structured: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<String>,
    pub stop_reason: SubagentStopReason,
}

/// Alias using the oracle's public type name.
pub type SubagentResultData = SubagentRunResult;

/// Observe-only outcome detail for a settled subagent run.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
pub struct SubagentRunEndInfo {
    #[serde(flatten)]
    pub info: SubagentRunInfo,
    pub stop_reason: SubagentStopReason,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_assistant_message: Option<Vec<ContentBlock>>,
}

/// Start-time options supported by a registered backend.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
pub struct SubagentCapabilities {
    pub agent_options: bool,
    pub agent_preset: bool,
    pub output_schema: bool,
    pub depth_limit: bool,
}

/// Task and optional capabilities supplied to a backend.
#[derive(Clone, Debug)]
pub struct SubagentStartRequest {
    pub cwd: Option<String>,
    pub agent_preset: Option<String>,
    pub label: Option<String>,
    pub prompt: Vec<ContentBlock>,
    pub parent: AgentRef,
    pub signal: CancellationToken,
    pub agent_options: Option<AgentOptions>,
    pub output_schema: Option<ObjectJsonSchema>,
    pub max_depth: Option<u64>,
}

/// Provider-facing request with an absolute directory selected before startup.
#[derive(Clone, Debug)]
pub struct ResolvedSubagentStartRequest {
    pub cwd: String,
    pub agent_preset: Option<String>,
    pub label: Option<String>,
    pub prompt: Vec<ContentBlock>,
    pub parent: AgentRef,
    pub signal: CancellationToken,
    pub agent_options: Option<AgentOptions>,
    pub output_schema: Option<ObjectJsonSchema>,
    pub max_depth: Option<u64>,
}

/// Creation input for a continuable child.
#[derive(Clone, Debug)]
pub struct ContinuableCreateRequest {
    pub cwd: String,
    pub session_id: SessionId,
    pub parent: AgentRef,
    pub signal: CancellationToken,
}

/// Detached provider contribution to continuable creation.
#[derive(Clone, Debug, Default)]
pub struct ContinuableCreateSpec {
    pub seed: Option<Vec<SessionEvent>>,
}

/// One Session event. `data` retains the complete typed payload losslessly;
/// unknown top-level event fields remain in `extra` for forward compatibility.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct SessionEvent {
    pub seq: SessionSeq,
    pub time: i64,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub data: Value,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

impl SessionEvent {
    pub fn new(seq: SessionSeq, time: i64, kind: impl Into<String>, data: Value) -> Self {
        Self {
            seq,
            time,
            kind: kind.into(),
            data,
            extra: Default::default(),
        }
    }
}

/// Backend execution handle owned directly by the activation registry.
#[async_trait]
pub trait SubagentRun: Send + Sync {
    fn id(&self) -> SessionId;
    /// Resolve the terminal result. Child-level failures resolve as error
    /// results; only infrastructure faults may return `Err`.
    async fn result(&self) -> SubagentResult<SubagentRunResult>;
    /// Cancel remaining work, reach quiescence, and release resources. Idempotent.
    async fn dispose(&self) -> SubagentResult<()>;
}

/// Provider/model route statically owned by a provider.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct SubagentAgentRouteDefaults {
    pub provider: String,
    pub model: String,
}

/// One registered transport for running child agents.
#[async_trait]
pub trait SubagentProvider: Send + Sync {
    fn name(&self) -> &str;
    fn capabilities(&self) -> SubagentCapabilities;
    fn inherits_parent_context(&self) -> bool;
    fn agent_route_defaults(&self) -> Option<SubagentAgentRouteDefaults> {
        None
    }

    async fn start(
        &self,
        _request: ResolvedSubagentStartRequest,
    ) -> SubagentResult<Arc<dyn SubagentRun>> {
        Err(SubagentError::new(
            format!(
                "subagent provider \"{}\" does not implement start",
                self.name()
            ),
            SubagentErrorCode::UnsupportedCapability,
        ))
    }

    async fn prepare_continuable(
        &self,
        _request: ContinuableCreateRequest,
    ) -> SubagentResult<ContinuableCreateSpec> {
        Err(SubagentError::new(
            format!(
                "subagent provider \"{}\" does not implement prepareContinuable",
                self.name()
            ),
            SubagentErrorCode::UnsupportedCapability,
        ))
    }

    /// Whether the optional `start` execution capability is present.
    fn supports_start(&self) -> bool;
    /// Whether the optional continuable-creation capability is present.
    fn supports_local(&self) -> bool;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_is_monotonic() {
        let token = CancellationToken::new();
        assert!(!token.is_cancelled());
        token.cancel();
        assert!(token.is_cancelled());
        assert!(token.throw_if_cancelled().is_err());
    }

    #[test]
    fn serde_names_match_wire_contract() {
        let result = SubagentRunResult {
            output: vec![],
            structured: None,
            diagnostic: Some("x".into()),
            stop_reason: SubagentStopReason::error(),
        };
        let value = serde_json::to_value(result).unwrap();
        assert_eq!(value["stopReason"], "error");
        assert!(value.get("structured").is_none());
    }
}
