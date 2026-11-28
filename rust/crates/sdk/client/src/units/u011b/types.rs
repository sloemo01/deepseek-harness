//! Shared types for the SDK client: wire notification shapes, launch/timeout
//! options, error classes, and owned activity results.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use dsh_prelude::futures::future::BoxFuture;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value};
use tokio_util::sync::CancellationToken;

/// One server-to-client notification as received off the wire.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HarnessNotification {
    /// The JSON-RPC notification method name.
    pub method: String,
    /// The raw params object; shapes per method mirror `HarnessSdkNotificationMap`.
    pub params: Map<String, Value>,
}

/// Predicate deciding whether a subscription receives a notification.
pub type NotificationFilter = Arc<dyn Fn(&HarnessNotification) -> bool + Send + Sync>;

/// The runtime subprocess is gone or unusable, a request exceeded its bound,
/// or the runtime answered outside its documented protocol. The displayed
/// message is the exact oracle message text; the variant is the error class.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SdkClientError {
    /// `TransportClosedError`: the runtime exited, its stdio closed, or it
    /// was never launchable. The message carries the exit code and a stderr
    /// tail when available.
    #[error("{0}")]
    TransportClosed(String),
    /// `RequestTimeoutError`: a request exceeded `requestTimeoutMs`.
    #[error("{0}")]
    RequestTimeout(String),
    /// `SdkProtocolError`: the runtime answered outside its documented
    /// protocol.
    #[error("{0}")]
    Protocol(String),
    /// A JSON-RPC error response (`JsonRpcResponseError`), rethrown verbatim.
    #[error("{message}")]
    Response {
        /// Response error code when the peer supplied one.
        code: Option<i64>,
        /// Response error message text.
        message: String,
        /// Response error data payload when present.
        data: Option<Value>,
    },
    /// The dispose ladder failed to reap the runtime.
    #[error("{0}")]
    Dispose(String),
    /// Launch resolution failed before any spawn.
    #[error("{0}")]
    Launch(String),
}

impl SdkClientError {
    /// The bare message text, matching the oracle `Error.message`.
    pub fn message(&self) -> String {
        match self {
            Self::TransportClosed(message)
            | Self::RequestTimeout(message)
            | Self::Protocol(message)
            | Self::Dispose(message)
            | Self::Launch(message) => message.clone(),
            Self::Response { message, .. } => message.clone(),
        }
    }
}

/// A throwing filter failure normalized like the oracle's `String(error)`
/// fallback for non-`Error` throws.
pub(crate) fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "notification filter panicked".to_owned()
    }
}

/// Context passed to the user-question callback: observe the token to release
/// host work when the runtime cancels the question.
pub struct UserQuestionContext {
    /// Cancellation signaled when the runtime sends `user-question.cancelled`
    /// or the client closes.
    pub signal: CancellationToken,
}

/// Answer or dismiss runtime questions; observe the context signal to release
/// host work on runtime cancellation.
pub type UserQuestionHandler = Arc<
    dyn Fn(Value, UserQuestionContext) -> BoxFuture<'static, Result<Value, String>> + Send + Sync,
>;

/// Launch and timeout options for [`crate::units::u011b::HarnessClient`].
#[derive(Default)]
pub struct HarnessClientOptions {
    /// Answer or dismiss runtime questions.
    pub on_user_question: Option<UserQuestionHandler>,
    /// Absolute or caller-relative dsh CLI module; omitted resolves the
    /// same-version installed dsh.
    pub dsh_bin: Option<PathBuf>,
    /// Named profile serving the SDK protocol (default `sdk`).
    pub profile: Option<String>,
    /// Ordered per-launch profile patches; relative paths resolve before spawn.
    pub patches: Vec<PathBuf>,
    /// Explicit Harness home for this child; relative paths resolve before spawn.
    pub dsh_home: Option<PathBuf>,
    /// Working directory for the dsh process itself.
    pub process_cwd: Option<PathBuf>,
    /// The complete child environment, read when the client spawns. `None`
    /// reads the parent env at that time; `Some` replaces the parent
    /// environment entirely, so callers own credential policy.
    pub env: Option<HashMap<String, String>>,
    /// Bound (ms) on the initial profile handshake (default 10000).
    pub initialize_timeout_ms: Option<u64>,
    /// Per-request timeout (ms); `None` waits indefinitely.
    pub request_timeout_ms: Option<u64>,
    /// Bound (ms) on the protocol `shutdown` exchange inside `close()` (default 1000).
    pub shutdown_timeout_ms: Option<u64>,
    /// Grace (ms) for the runtime's stdin-EOF quiesce during `close()` (default 6000).
    pub dispose_eof_grace_ms: Option<u64>,
    /// Termination confirmation window (ms) after SIGTERM/SIGKILL during
    /// `close()` (default 3000).
    pub dispose_grace_ms: Option<u64>,
}

impl std::fmt::Debug for HarnessClientOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HarnessClientOptions")
            .field("dsh_bin", &self.dsh_bin)
            .field("profile", &self.profile)
            .field("patches", &self.patches)
            .field("dsh_home", &self.dsh_home)
            .field("process_cwd", &self.process_cwd)
            .field("env", &self.env)
            .field("initialize_timeout_ms", &self.initialize_timeout_ms)
            .field("request_timeout_ms", &self.request_timeout_ms)
            .field("shutdown_timeout_ms", &self.shutdown_timeout_ms)
            .field("dispose_eof_grace_ms", &self.dispose_eof_grace_ms)
            .field("dispose_grace_ms", &self.dispose_grace_ms)
            .finish_non_exhaustive()
    }
}

/// Options for the high-level `DeepSeekHarness` wrapper.
#[derive(Default)]
pub struct DeepSeekHarnessOptions {
    /// Low-level launch and timeout options.
    #[doc(hidden)]
    pub client: HarnessClientOptions,
    /// Workspace cwd recorded on every SDK-created session (default: the
    /// process cwd, else the current process cwd).
    pub cwd: Option<PathBuf>,
    /// Provider route for SDK-created agents (default `deepseek-official`).
    pub provider: Option<String>,
    /// Model for SDK-created agents (default `deepseek-v4-flash`).
    pub model: Option<String>,
    /// Adapter-owned reasoning effort for the selected provider/model route.
    pub reasoning_effort: Option<String>,
    /// Maximum output tokens for each conversation-model request.
    pub max_tokens: Option<u64>,
    /// Enable server approval requests.
    pub approval_requests: Option<bool>,
}

/// Result of one SDK input, including the model activity or native operation
/// it owns.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunResult {
    /// The session the activity ran on.
    pub session_id: String,
    /// Final assistant text (empty when absent), native state-only result
    /// text, or a failure diagnostic.
    pub final_response: String,
    /// Model turn ending or native operation outcome; null when no terminal
    /// reason was recorded.
    pub finish_reason: Option<String>,
    /// Every `session.event` payload for the root session, in wire order.
    pub events: Vec<Value>,
    /// Every notification for the root session and discovered descendants, in
    /// wire order.
    pub notifications: Vec<HarnessNotification>,
}
