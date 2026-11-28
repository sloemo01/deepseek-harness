use crate::{ProcessOutcome, SpawnSpec};
use std::{future::Future, io, pin::Pin, sync::Arc};
use tokio::io::{AsyncRead, AsyncWrite};

pub type InteractiveRead = Box<dyn AsyncRead + Unpin + Send>;
pub type InteractiveWrite = Box<dyn AsyncWrite + Unpin + Send>;

pub trait ManagedProcess: Send + Sync {
    /// Request termination of the entire managed process range, idempotently.
    fn terminate(&self);

    /// Wait for the process and its managed range to exit. Multiple callers may await it.
    fn wait(&self) -> Pin<Box<dyn Future<Output = io::Result<ProcessOutcome>> + Send + '_>>;
}

pub struct InteractiveChild {
    pub stdin: InteractiveWrite,
    pub stdout: InteractiveRead,
    pub stderr: InteractiveRead,
    pub process: Arc<dyn ManagedProcess>,
}

pub trait InteractiveProvider: Send + Sync {
    /// Open writable stdin and independent lossless stdout/stderr streams. The caller
    /// owns draining the streams; the provider owns cancellation, reaping and range cleanup.
    fn spawn_interactive(&self, spec: SpawnSpec) -> io::Result<InteractiveChild>;
}
