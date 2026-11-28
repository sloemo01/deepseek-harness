//! Private teardown ladder for the runtime subprocess: stdin EOF (cooperative
//! quiesce), then SIGTERM, then SIGKILL, resolving only after the process has
//! actually exited. POSIX sends `SIGTERM` before `SIGKILL`; Windows skips
//! directly to forced termination because both signals map to
//! `TerminateProcess`.

use std::sync::Arc;

use tokio::io::AsyncWriteExt;
use tokio::process::{Child, ChildStdin};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{Duration, timeout};

use super::types::SdkClientError;

/// How the runtime exited: exit code when it exited normally, `None` when it
/// was signaled (mirroring Node's nullable `exitCode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExitOutcome {
    /// The process exit code, or `None` when terminated by a signal.
    pub code: Option<i32>,
}

/// Shared exit edge publication: set exactly once by the reaper task. The
/// watch channel makes edge waits race-free — a publish between the state
/// check and the wait registration is still observed.
pub struct ExitWatch {
    sender: watch::Sender<Option<ExitOutcome>>,
}

impl ExitWatch {
    fn new() -> Self {
        let (sender, _) = watch::channel(None);
        Self { sender }
    }

    /// The exit outcome when the process has exited.
    pub fn outcome(&self) -> Option<ExitOutcome> {
        *self.sender.borrow()
    }

    /// Whether the process has reported its exit edge.
    pub fn exited(&self) -> bool {
        self.outcome().is_some()
    }

    /// Await the exit edge; returns immediately when already exited.
    pub async fn wait_exited(&self) {
        let mut receiver = self.sender.subscribe();
        loop {
            if receiver.borrow().is_some() {
                return;
            }
            if receiver.changed().await.is_err() {
                return;
            }
        }
    }

    fn publish(&self, outcome: ExitOutcome) {
        if self.exited() {
            return;
        }
        let _ = self.sender.send(Some(outcome));
    }
}

enum StdinCommand {
    Write(Vec<u8>),
    Eof,
}

/// `AsyncWrite` adapter feeding the runtime's stdin through its writer task:
/// writes never block the transport on pipe backpressure, and a broken pipe
/// (runtime already dead) surfaces as an I/O error the transport treats as
/// fatal, matching the oracle's stream-error tolerance.
pub struct StdinWriter {
    sender: mpsc::UnboundedSender<StdinCommand>,
}

impl tokio::io::AsyncWrite for StdinWriter {
    fn poll_write(
        self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        match self.sender.send(StdinCommand::Write(buf.to_vec())) {
            Ok(()) => std::task::Poll::Ready(Ok(buf.len())),
            Err(_) => std::task::Poll::Ready(Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "runtime stdin closed",
            ))),
        }
    }

    fn poll_flush(
        self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::task::Poll::Ready(Ok(()))
    }

    fn poll_shutdown(
        self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::task::Poll::Ready(Ok(()))
    }
}

enum ReaperCommand {
    /// Graceful signal tier (POSIX SIGTERM semantics).
    Sigterm,
    /// Forced termination; reports whether the kill was accepted, refused
    /// (process already gone), or errored.
    Sigkill(oneshot::Sender<KillDisposition>),
}

/// The oracle's kill acceptance trinary behind the SIGKILL diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KillDisposition {
    /// The kill call was accepted by the host.
    Accepted,
    /// The process was already gone, so no signal was delivered.
    Refused,
    /// The kill call itself errored.
    Failed,
}

/// Handle to one spawned runtime child: stdin ownership, the exit edge, and
/// signal delivery. The reaper task owns the `Child` so the process is always
/// reaped; signals route through its control channel (SIGTERM uses the raw
/// pid on POSIX, matching Node's `kill` semantics).
pub struct RuntimeProcess {
    /// The child's pid, retained for POSIX signal delivery.
    pub pid: Option<u32>,
    stdin: mpsc::UnboundedSender<StdinCommand>,
    exit: Arc<ExitWatch>,
    commands: mpsc::UnboundedSender<ReaperCommand>,
}

impl std::fmt::Debug for RuntimeProcess {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeProcess")
            .field("pid", &self.pid)
            .field("exited", &self.exited())
            .finish()
    }
}

impl RuntimeProcess {
    /// Take ownership of one spawned child: its stdin is owned by a writer
    /// task (the shared `StdinWriter` adapts the transport onto it), and a
    /// reaper task publishes the exit edge and executes signal commands.
    pub fn new(mut child: Child, mut stdin: ChildStdin) -> Self {
        let pid = child.id();
        let exit = Arc::new(ExitWatch::new());
        let (commands, mut receiver) = mpsc::unbounded_channel::<ReaperCommand>();
        let (stdin_sender, mut stdin_receiver) = mpsc::unbounded_channel::<StdinCommand>();
        tokio::spawn(async move {
            while let Some(command) = stdin_receiver.recv().await {
                match command {
                    StdinCommand::Write(bytes) => {
                        // Writes racing the runtime's death EPIPE on stdin; the
                        // exit edge is the real signal, so stream-level failure
                        // only ends the writer (dropping stdin is a harmless EOF).
                        if stdin.write_all(&bytes).await.is_err() {
                            break;
                        }
                        if stdin.flush().await.is_err() {
                            break;
                        }
                    }
                    StdinCommand::Eof => break,
                }
            }
            // Channel close or explicit EOF: dropping stdin delivers the
            // cooperative-quiesce edge to the runtime.
            drop(stdin);
        });
        {
            let exit = exit.clone();
            tokio::spawn(async move {
                let mut commands_open = true;
                let outcome = loop {
                    tokio::select! {
                        status = child.wait() => {
                            let code = match status {
                                Ok(status) => status.code(),
                                Err(_) => None,
                            };
                            break ExitOutcome { code };
                        }
                        command = receiver.recv(), if commands_open => {
                            match command {
                                Some(ReaperCommand::Sigterm) => sigterm(child.id()),
                                Some(ReaperCommand::Sigkill(respond)) => {
                                    let disposition = if child.try_wait().ok().flatten().is_some() {
                                        KillDisposition::Refused
                                    } else {
                                        match child.start_kill() {
                                            Ok(()) => KillDisposition::Accepted,
                                            Err(_) => KillDisposition::Failed,
                                        }
                                    };
                                    let _ = respond.send(disposition);
                                }
                                // Handle dropped without close(): stop listening
                                // so the child is still reaped without spinning.
                                None => commands_open = false,
                            }
                        }
                    }
                };
                exit.publish(outcome);
            });
        }
        Self {
            pid,
            stdin: stdin_sender,
            exit,
            commands,
        }
    }

    /// The transport-facing stdin writer.
    pub fn stdin_writer(&self) -> StdinWriter {
        StdinWriter {
            sender: self.stdin.clone(),
        }
    }

    /// Whether the process has already exited (or been signaled).
    pub fn exited(&self) -> bool {
        self.exit.exited()
    }

    /// The exit outcome when exited.
    pub fn outcome(&self) -> Option<ExitOutcome> {
        self.exit.outcome()
    }

    /// The shared exit watch for edge waits outside the ladder.
    pub fn exit_watch(&self) -> Arc<ExitWatch> {
        self.exit.clone()
    }

    /// Close stdin, delivering the cooperative-quiesce EOF edge.
    pub async fn end_stdin(&self) {
        let _ = self.stdin.send(StdinCommand::Eof);
    }

    /// Send the graceful signal tier. POSIX delivers SIGTERM; Windows never
    /// reaches this tier because the ladder skips it there.
    pub fn send_sigterm(&self) {
        let _ = self.commands.send(ReaperCommand::Sigterm);
    }

    /// Force-terminate; resolves to the kill acceptance disposition.
    async fn send_sigkill(&self) -> KillDisposition {
        let (respond, answer) = oneshot::channel();
        if self.commands.send(ReaperCommand::Sigkill(respond)).is_err() {
            return KillDisposition::Refused;
        }
        answer.await.unwrap_or(KillDisposition::Refused)
    }
}

#[cfg(unix)]
fn sigterm(pid: Option<u32>) {
    if let Some(pid) = pid {
        // Node `child.kill('SIGTERM')` semantics: a bare signal delivery whose
        // result the ladder does not inspect.
        unsafe {
            libc::kill(pid as i32, libc::SIGTERM);
        }
    }
}

#[cfg(not(unix))]
fn sigterm(_pid: Option<u32>) {
    // Non-POSIX hosts map termination to forced semantics; the ladder skips
    // this tier there, so delivery here is a best-effort no-op.
}

/// The host platform, injectable for unit coverage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisposePlatform {
    /// POSIX: SIGTERM tier before SIGKILL.
    Posix,
    /// Windows: both signals force-terminate, so the SIGTERM tier is skipped.
    Win32,
}

impl DisposePlatform {
    /// The platform of this host.
    pub fn current() -> Self {
        if cfg!(windows) {
            Self::Win32
        } else {
            Self::Posix
        }
    }
}

/// EOF and termination-confirmation windows (ms) for the ladder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisposeGraces {
    /// Grace for the runtime's stdin-EOF quiesce.
    pub dispose_eof_grace_ms: u64,
    /// Termination confirmation window after SIGTERM/SIGKILL.
    pub dispose_grace_ms: u64,
}

/// Race the child's exit edge against a timer.
async fn exits_within(process: &RuntimeProcess, ms: u64) -> bool {
    if process.exited() {
        return true;
    }
    timeout(Duration::from_millis(ms), process.exit.wait_exited())
        .await
        .is_ok()
}

/// Force-terminate the runtime and reject if no exit edge arrives within the grace.
async fn force_terminate_within(process: &RuntimeProcess, ms: u64) -> Result<(), SdkClientError> {
    if process.exited() {
        return Ok(());
    }
    let disposition = process.send_sigkill().await;
    if let KillDisposition::Failed = disposition {
        return Err(SdkClientError::Dispose("SIGKILL failed".to_owned()));
    }
    if process.exited() {
        return Ok(());
    }
    if exits_within(process, ms).await {
        return Ok(());
    }
    let text = match disposition {
        KillDisposition::Accepted => "accepted",
        KillDisposition::Refused | KillDisposition::Failed => "refused",
    };
    Err(SdkClientError::Dispose(format!(
        "runtime process did not exit within {ms}ms after SIGKILL was {text}"
    )))
}

/// Tear the runtime down to quiescence, resolving only after exit: close
/// stdin and allow cooperative flush, then use the host's graceful and forced
/// termination semantics.
pub async fn dispose_runtime_process(
    process: &RuntimeProcess,
    graces: DisposeGraces,
    platform: DisposePlatform,
) -> Result<(), SdkClientError> {
    // Already gone: nothing to reap.
    if process.exited() {
        return Ok(());
    }
    // 1. Close stdin and allow cooperative teardown and durable-state flush.
    process.end_stdin().await;
    if exits_within(process, graces.dispose_eof_grace_ms).await {
        return Ok(());
    }
    // 2. POSIX gets a catchable graceful signal; Windows signals all force-terminate.
    if platform != DisposePlatform::Win32 {
        process.send_sigterm();
        if exits_within(process, graces.dispose_grace_ms).await {
            return Ok(());
        }
    }
    // 3. Force-kill and await a bounded exit edge.
    force_terminate_within(process, graces.dispose_grace_ms).await
}
