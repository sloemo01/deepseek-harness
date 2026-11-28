mod registry;

pub use registry::{BackendRegistration, TerminalService};

pub use dsh_fs_fs::units::u113a::tool_facade::CancellationToken;
use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use std::{
    fmt,
    path::PathBuf,
    str::FromStr,
    sync::{Arc, Mutex},
};

/// Machine-routable PTY service and backend failure codes.
pub mod error_codes {
    pub const CLEANUP_FAILED: &str = "CLEANUP_FAILED";
    pub const DUPLICATE_BACKEND: &str = "DUPLICATE_BACKEND";
    pub const DUPLICATE_NAME: &str = "DUPLICATE_NAME";
    pub const FOREIGN_SESSION: &str = "FOREIGN_SESSION";
    pub const INIT_REJECTED: &str = "INIT_REJECTED";
    pub const NO_BACKEND: &str = "NO_BACKEND";
    pub const NO_SANDBOX: &str = "NO_SANDBOX";
    pub const NO_SESSION: &str = "NO_SESSION";
    pub const OWNER_NOT_LIVE: &str = "OWNER_NOT_LIVE";
    pub const SEND_ACTIVE: &str = "SEND_ACTIVE";
    pub const SERVICE_DISPOSING: &str = "SERVICE_DISPOSING";
    pub const SESSION_CLOSING: &str = "SESSION_CLOSING";
    pub const SESSION_EXITED: &str = "SESSION_EXITED";
    pub const STARTUP_EXITED: &str = "STARTUP_EXITED";
    pub const STARTUP_TIMEOUT: &str = "STARTUP_TIMEOUT";
    pub const ABORTED: &str = "ABORTED";
}

/// Machine-routable PTY service and backend failure.
///
/// JavaScript permits arbitrary thrown values and aggregate causes. Rust
/// represents those values in one cloneable error tree so a failure can be
/// shared by concurrent waiters without losing the original routing code,
/// message, cleanup failure, or aggregate members.
#[derive(Debug, Clone)]
pub struct TerminalError {
    pub name: &'static str,
    pub code: &'static str,
    pub message: String,
    errors: Vec<TerminalError>,
    cleanup_error: Option<Box<TerminalError>>,
    cause: Option<Box<TerminalError>>,
}

impl TerminalError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            name: "TerminalError",
            code,
            message: message.into(),
            errors: Vec::new(),
            cleanup_error: None,
            cause: None,
        }
    }

    /// Non-coded failure corresponding to a plain JavaScript `Error`.
    pub fn plain(message: impl Into<String>) -> Self {
        Self {
            name: "Error",
            code: "",
            message: message.into(),
            errors: Vec::new(),
            cleanup_error: None,
            cause: None,
        }
    }

    /// Caller cancellation. The token does not carry a user object, so the
    /// portable Rust representation is the standard abort failure.
    pub fn aborted() -> Self {
        Self {
            name: "AbortError",
            code: error_codes::ABORTED,
            message: "tool call aborted".into(),
            errors: Vec::new(),
            cleanup_error: None,
            cause: None,
        }
    }

    /// Backend-reported failure to clean partial resources after unpublished
    /// setup failed. `errors` is the setup failure followed by the cleanup
    /// failure and `cause` is their aggregate, matching the TypeScript class.
    pub fn backend_cleanup(spawn_error: Self, cleanup_error: Self) -> Self {
        let message = "PTY backend startup and cleanup both failed";
        let aggregate = Self::aggregate(vec![spawn_error.clone(), cleanup_error.clone()], message);
        Self {
            name: "TerminalBackendCleanupError",
            code: error_codes::CLEANUP_FAILED,
            message: message.into(),
            errors: vec![spawn_error, cleanup_error.clone()],
            cleanup_error: Some(Box::new(cleanup_error)),
            cause: Some(Box::new(aggregate)),
        }
    }

    /// Failure containing every member failure after all independent cleanup
    /// work has been attempted.
    pub fn aggregate(errors: Vec<Self>, message: impl Into<String>) -> Self {
        Self {
            name: "AggregateError",
            code: "",
            message: message.into(),
            errors,
            cleanup_error: None,
            cause: None,
        }
    }

    pub fn errors(&self) -> &[Self] {
        &self.errors
    }

    pub fn cleanup_error(&self) -> Option<&Self> {
        self.cleanup_error.as_deref()
    }

    pub fn is_backend_cleanup(&self) -> bool {
        self.name == "TerminalBackendCleanupError" && self.code == error_codes::CLEANUP_FAILED
    }
}

impl fmt::Display for TerminalError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&self.message)
    }
}
impl std::error::Error for TerminalError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.cause
            .as_deref()
            .map(|cause| cause as &(dyn std::error::Error + 'static))
    }
}

/// Backend-reported failure to clean partial resources after unpublished setup
/// failed. This wrapper preserves the source error class as a distinct public
/// type while converting to the cloneable service error carried by trait results.
#[derive(Debug, Clone)]
pub struct TerminalBackendCleanupError {
    inner: TerminalError,
}

impl TerminalBackendCleanupError {
    pub fn new(spawn_error: TerminalError, cleanup_error: TerminalError) -> Self {
        Self {
            inner: TerminalError::backend_cleanup(spawn_error, cleanup_error),
        }
    }

    pub fn spawn_error(&self) -> &TerminalError {
        &self.inner.errors()[0]
    }

    pub fn cleanup_error(&self) -> &TerminalError {
        self.inner
            .cleanup_error()
            .expect("backend cleanup errors always retain the cleanup failure")
    }

    pub fn errors(&self) -> &[TerminalError] {
        self.inner.errors()
    }

    pub fn as_terminal_error(&self) -> &TerminalError {
        &self.inner
    }

    pub fn into_terminal_error(self) -> TerminalError {
        self.inner
    }
}

impl fmt::Display for TerminalBackendCleanupError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.inner.fmt(out)
    }
}

impl std::error::Error for TerminalBackendCleanupError {}

impl From<TerminalBackendCleanupError> for TerminalError {
    fn from(error: TerminalBackendCleanupError) -> Self {
        error.into_terminal_error()
    }
}

/// Exact owner identity accepted by the owner-scoped registry.
///
/// The TypeScript service uses object identity of a live `Agent`. The Rust
/// migration does not yet have the Cordis agent object seam at this boundary,
/// so integration supplies the agent's unique stable identity and retires it
/// through `dispose_owner`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", transparent)]
pub struct OwnerId(pub String);

/// Opaque registry-minted PTY session identity.
///
/// Values display and serialize in the source wire format `pty-<n>`. The
/// numeric representation is private; only the registry mints production ids.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionId(u64);

impl SessionId {
    pub(crate) fn mint(value: u64) -> Self {
        Self(value)
    }
}

impl fmt::Display for SessionId {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "pty-{}", self.0)
    }
}

impl FromStr for SessionId {
    type Err = TerminalError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let number = value
            .strip_prefix("pty-")
            .and_then(|suffix| suffix.parse::<u64>().ok())
            .filter(|number| *number > 0)
            .ok_or_else(|| {
                TerminalError::plain(format!(
                    "PTY session id {value:?} was not minted by the terminal registry"
                ))
            })?;
        Ok(Self(number))
    }
}

impl Serialize for SessionId {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: dsh_prelude::serde::Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for SessionId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: dsh_prelude::serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        value.parse().map_err(dsh_prelude::serde::de::Error::custom)
    }
}

/// Brand one registry-minted string as a terminal session id.
///
/// The input contract is a raw registry-issued `pty-<n>` value, exactly as in
/// TypeScript. Unlike the TypeScript compile-time cast, invalid input is
/// rejected because Rust cannot attach the brand without representation.
pub fn terminal_session_id(value: impl AsRef<str>) -> Result<SessionId, TerminalError> {
    value.as_ref().parse()
}

/// Why one interactive send returned control to its caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "snake_case")]
pub enum WaitReason {
    StdinRead,
    InferredIdle,
    Timeout,
    SessionExit,
}

/// Signals the model-facing PTY surface permits for foreground process groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub enum Signal {
    #[serde(rename = "SIGINT")]
    Int,
    #[serde(rename = "SIGTERM")]
    Term,
    #[serde(rename = "SIGKILL")]
    Kill,
    #[serde(rename = "SIGTSTP")]
    Tstp,
    #[serde(rename = "SIGHUP")]
    Hup,
}

impl Signal {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Int => "SIGINT",
            Self::Term => "SIGTERM",
            Self::Kill => "SIGKILL",
            Self::Tstp => "SIGTSTP",
            Self::Hup => "SIGHUP",
        }
    }
}

/// Top-level PTY process status, independent of a send's wait reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "kind")]
pub enum Status {
    #[serde(rename = "running")]
    Running,
    #[serde(rename = "exited")]
    Exited {
        #[serde(rename = "exitCode")]
        exit_code: Option<i32>,
        signal: Option<String>,
    },
}

/// Request to create one owner-scoped PTY session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SpawnRequest {
    /// Registered backend type. This Rust field avoids the `type` keyword but
    /// serializes under the source field name.
    #[serde(rename = "type")]
    pub backend: String,
    /// Optional owner-local display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Optional initial working directory interpreted by the backend.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<PathBuf>,
}

/// Cancellation signal passed to unpublished backend setup.
///
/// This mirrors the parts of `AbortSignal` that backend implementations rely
/// on: cancellation observation plus the first abort reason. The legacy Rust
/// token parameter remains available beside it for migration consumers whose
/// cancellation plumbing is reasonless.
#[derive(Clone)]
pub struct TerminalAbortSignal {
    state: Arc<AbortSignalState>,
}

struct AbortSignalState {
    token: CancellationToken,
    reason: Mutex<Option<TerminalError>>,
}

impl TerminalAbortSignal {
    fn new() -> Self {
        Self {
            state: Arc::new(AbortSignalState {
                token: CancellationToken::new(),
                reason: Mutex::new(None),
            }),
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.state.token.is_cancelled()
    }

    pub(crate) fn token(&self) -> &CancellationToken {
        &self.state.token
    }

    pub async fn cancelled(&self) {
        self.state.token.cancelled().await;
    }

    /// First reason used to abort unpublished backend setup.
    pub fn reason(&self) -> Option<TerminalError> {
        self.state
            .reason
            .lock()
            .expect("terminal abort reason")
            .clone()
    }

    fn abort(&self, reason: TerminalError) {
        {
            let mut stored = self.state.reason.lock().expect("terminal abort reason");
            if stored.is_none() {
                *stored = Some(reason);
            }
        }
        self.state.token.cancel();
    }
}

/// Fully identified request handed from the registry to a backend.
///
/// The fields are flattened exactly as in the source backend contract; `type`
/// uses Rust's raw-identifier spelling because it is a keyword.
pub struct SpawnSpec {
    /// Registry-minted session identity.
    pub session_id: SessionId,
    /// Exact live owner for authority-aware backend setup.
    pub owner: OwnerId,
    /// Registered backend type selected by the caller.
    pub r#type: String,
    /// Optional owner-local display name.
    pub name: Option<String>,
    /// Optional initial working directory interpreted by the backend.
    pub cwd: Option<PathBuf>,
    /// Combined caller/registry cancellation signal, including the first abort reason.
    pub signal: TerminalAbortSignal,
}

/// Input for one line-oriented terminal interaction.
pub struct SendRequest {
    /// UTF-8 text to write.
    pub text: String,
    /// Whether to write the backend's Enter sequence after `text`.
    pub submit: bool,
    /// Cancellation for the wait; backends also interrupt the foreground command.
    pub cancellation: CancellationToken,
}

/// Incremental output consumed from one live send operation.
#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SendRead {
    pub delta: String,
    pub truncated: bool,
}

/// Settled result for one foreground or background send.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SendResult {
    /// Bounded rendered terminal delta remaining at settlement.
    pub viewport: String,
    /// Why the wait returned; this does not imply arbitrary child-process exit.
    pub wait_reason: WaitReason,
    /// Top-level session status observed at settlement.
    pub session_status: Status,
    /// Whether output was dropped from the operation or retained scrollback.
    pub truncated: bool,
}

/// Request for one backward scrollback page.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ReadRequest {
    /// Offset from the newest retained line; defaults are backend-owned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<usize>,
    /// Requested line count; backend limits still apply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
}

/// Bounded scrollback page.
#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ReadResult {
    /// Retained text in chronological order.
    pub text: String,
    /// Number of lines currently retained.
    pub total_lines: usize,
    /// Inclusive newest-relative offset of the first returned line.
    pub line_begin: usize,
    /// Exclusive newest-relative offset after the returned page.
    pub line_end: usize,
    /// Whether older retained output or the requested result exceeded a bound.
    pub truncated: bool,
}

/// Result of delivering a signal to a verified foreground process group.
///
/// In the service and backend traits an `Ok` result is the `delivered: true`
/// proof, so the fallible Rust methods return only the target process-group id.
/// This value is the exact wire/state representation for integration layers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct TerminalSignalResult {
    pub delivered: bool,
    pub target_pgid: u32,
}

impl TerminalSignalResult {
    pub fn delivered(target_pgid: u32) -> Self {
        Self {
            delivered: true,
            target_pgid,
        }
    }
}

/// Owner-visible summary of one published PTY session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionSnapshot {
    /// Registry-minted identity used by every operation.
    #[serde(rename = "sessionId")]
    pub id: SessionId,
    /// Optional owner-local display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Backend type that created the session.
    #[serde(rename = "type")]
    pub backend: String,
    /// Top-level process id when the backend has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    /// Current top-level process status.
    pub status: Status,
}

/// Successful publication returned by `TerminalService::spawn`. The Rust
/// representation nests the snapshot; serde flattens it to the source object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SpawnResult {
    #[serde(flatten)]
    pub session: SessionSnapshot,
    /// Initial bounded output captured before publication.
    pub motd: String,
}

/// Live backend-owned send; exactly one may be active per PTY session.
#[async_trait]
pub trait SendOperation: Send + Sync {
    /// Resolves after readiness, timeout, cancellation, or top-level process exit.
    async fn done(&self) -> Result<SendResult, TerminalError>;
    /// Consume output produced since the prior call.
    fn read_output(&self) -> SendRead;
    /// Request `SIGINT`; returns false after the operation settled.
    fn cancel(&self) -> bool;
}

/// Backend-owned live session retained by `TerminalService`.
#[async_trait]
pub trait BackendSession: Send + Sync {
    /// Initial bounded terminal output returned from opening the session.
    fn motd(&self) -> &str;
    /// Top-level process id when one exists.
    fn pid(&self) -> Option<u32>;
    /// Start one exclusive send operation.
    fn start_send(&self, request: SendRequest) -> Result<Arc<dyn SendOperation>, TerminalError>;
    /// Read one bounded page from retained scrollback.
    fn read(&self, request: ReadRequest) -> ReadResult;
    /// Signal the verified foreground process group and return its process-group id.
    async fn signal(&self, signal: Signal) -> Result<u32, TerminalError>;
    /// Observe top-level process status.
    fn status(&self) -> Status;
    /// Idempotently close the captured owned process tree and await quiescence.
    async fn close(&self, reason: &str) -> Result<(), TerminalError>;
}

/// Replaceable provider for one PTY session type.
#[async_trait]
pub trait Backend: Send + Sync {
    /// Stable type selected by `SpawnRequest::backend` (`type` on the wire).
    fn kind(&self) -> &str;
    /// Create an unpublished session or reject after cleaning partial resources.
    /// Cleanup failure uses `TerminalError::backend_cleanup`.
    async fn spawn(
        &self,
        spec: SpawnSpec,
        cancellation: &CancellationToken,
    ) -> Result<Arc<dyn BackendSession>, TerminalError>;
}

// Source-compatible names for integration surfaces that mirror TypeScript.
pub type TerminalErrorCode = &'static str;
pub type TerminalSessionIdValue = SessionId;
pub type TerminalSpawnRequest = SpawnRequest;
pub type TerminalBackendSpawnSpec = SpawnSpec;
pub type TerminalSendRequest = SendRequest;
pub type TerminalSendRead = SendRead;
pub type TerminalSendResult = SendResult;
pub type TerminalReadRequest = ReadRequest;
pub type TerminalReadResult = ReadResult;
pub type TerminalSessionSnapshot = SessionSnapshot;
pub type TerminalSpawnResult = SpawnResult;
pub type TerminalSessionStatus = Status;
pub type TerminalSignal = Signal;
pub type TerminalWaitReason = WaitReason;
pub type TerminalSessionId = SessionId;
pub type TerminalBackend = dyn Backend;
pub type TerminalBackendSession = dyn BackendSession;
pub type TerminalSendOperation = dyn SendOperation;
