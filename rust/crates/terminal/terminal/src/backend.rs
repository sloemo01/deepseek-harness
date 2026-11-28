use crate::ScrollbackPage;
use dsh_subprocess_subprocess::CancellationToken;
use std::future::Future;
use std::io;
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::pin::Pin;

pub type TerminalFuture<'a, T> = Pin<Box<dyn Future<Output = io::Result<T>> + Send + 'a>>;

pub struct TerminalSpawnSpec {
    pub cwd: PathBuf,
    pub cancellation: CancellationToken,
}

pub struct TerminalSendRequest {
    pub text: String,
    pub submit: bool,
    pub cancellation: CancellationToken,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalSignal {
    Interrupt,
    Terminate,
    Kill,
    Suspend,
    Hangup,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalStatus {
    Running,
    Exited {
        exit_code: Option<i32>,
        signal: Option<i32>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitReason {
    StdinRead,
    InferredIdle,
    Timeout,
    SessionExit,
}

pub struct SendOutput {
    pub text: String,
    pub truncated: bool,
}

pub struct SendResult {
    pub viewport: SendOutput,
    pub reason: WaitReason,
    pub status: TerminalStatus,
}

pub trait TerminalSend: Send {
    fn read_output(&mut self) -> SendOutput;
    /// Request an interrupt of the foreground command, not of the PTY owner.
    fn cancel(&self) -> bool;
    fn wait(self: Box<Self>) -> TerminalFuture<'static, SendResult>;
}

pub trait TerminalSession: Send + Sync {
    fn motd(&self) -> &str;
    fn pid(&self) -> Option<u32>;
    fn status(&self) -> TerminalStatus;
    /// Reject a send if another send is still active.
    fn start_send(&self, request: TerminalSendRequest) -> io::Result<Box<dyn TerminalSend>>;
    fn read(&self, offset: usize, count: NonZeroUsize) -> ScrollbackPage;
    /// Deliver to the verified foreground process group; return its ID.
    fn signal(&self, signal: TerminalSignal) -> TerminalFuture<'_, u32>;
    fn close(&self) -> TerminalFuture<'_, ()>;
}

pub trait TerminalBackend: Send + Sync {
    fn kind(&self) -> &str;
    fn spawn(&self, spec: TerminalSpawnSpec) -> TerminalFuture<'_, Box<dyn TerminalSession>>;
}
