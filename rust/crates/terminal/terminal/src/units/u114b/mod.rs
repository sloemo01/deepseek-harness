mod registry;

pub use registry::{BackendRegistration, TerminalService};

pub use dsh_fs_fs::units::u113a::tool_facade::CancellationToken;
use dsh_prelude::async_trait;
use std::{fmt, path::PathBuf, sync::Arc};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct OwnerId(pub String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SessionId(u64);

impl fmt::Display for SessionId {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "pty-{}", self.0)
    }
}

#[derive(Debug, Clone)]
pub struct TerminalError {
    pub code: &'static str,
    pub message: String,
}

impl TerminalError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}
impl fmt::Display for TerminalError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&self.message)
    }
}
impl std::error::Error for TerminalError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Running,
    Exited {
        exit_code: Option<i32>,
        signal: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitReason {
    StdinRead,
    InferredIdle,
    Timeout,
    SessionExit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    Int,
    Term,
    Kill,
    Tstp,
    Hup,
}

pub struct SpawnRequest {
    pub backend: String,
    pub name: Option<String>,
    pub cwd: Option<PathBuf>,
}

pub struct SpawnSpec {
    pub id: SessionId,
    pub owner: OwnerId,
    pub request: SpawnRequest,
}

pub struct SendRequest {
    pub text: String,
    pub submit: bool,
    pub cancellation: CancellationToken,
}

#[derive(Default)]
pub struct SendRead {
    pub delta: String,
    pub truncated: bool,
}

#[derive(Clone)]
pub struct SendResult {
    pub viewport: String,
    pub wait_reason: WaitReason,
    pub session_status: Status,
    pub truncated: bool,
}

#[derive(Default)]
pub struct ReadRequest {
    pub offset: Option<usize>,
    pub count: Option<usize>,
}

#[derive(Default)]
pub struct ReadResult {
    pub text: String,
    pub total_lines: usize,
    pub line_begin: usize,
    pub line_end: usize,
    pub truncated: bool,
}

pub struct SessionSnapshot {
    pub id: SessionId,
    pub name: Option<String>,
    pub backend: String,
    pub pid: Option<u32>,
    pub status: Status,
}

pub struct SpawnResult {
    pub session: SessionSnapshot,
    pub motd: String,
}

#[async_trait]
pub trait SendOperation: Send + Sync {
    async fn done(&self) -> Result<SendResult, TerminalError>;
    fn read_output(&self) -> SendRead;
    fn cancel(&self) -> bool;
}

#[async_trait]
pub trait BackendSession: Send + Sync {
    fn motd(&self) -> &str;
    fn pid(&self) -> Option<u32>;
    fn start_send(&self, request: SendRequest) -> Result<Arc<dyn SendOperation>, TerminalError>;
    fn read(&self, request: ReadRequest) -> ReadResult;
    async fn signal(&self, signal: Signal) -> Result<u32, TerminalError>;
    fn status(&self) -> Status;
    async fn close(&self, reason: &str) -> Result<(), TerminalError>;
}

#[async_trait]
pub trait Backend: Send + Sync {
    fn kind(&self) -> &str;
    async fn spawn(
        &self,
        spec: SpawnSpec,
        cancellation: &CancellationToken,
    ) -> Result<Arc<dyn BackendSession>, TerminalError>;
}
