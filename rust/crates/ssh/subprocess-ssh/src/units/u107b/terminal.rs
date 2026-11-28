use dsh_prelude::{
    serde_json::{Value, json},
    tokio::{
        self,
        io::{self as tokio_io, AsyncReadExt, AsyncWriteExt},
        sync::{Mutex as AsyncMutex, watch},
    },
};
use std::sync::{Arc, Mutex};

use super::process::{Completion, StreamTracker, wait_completion};
use super::signal::tokio_spawn;
use super::stream::{ChannelReader, CloseNotification, byte_channel};
use super::{
    AbortSignal, Error, Result, SshConnection, StreamName, SubprocessOutcome,
    SubprocessTerminalActivity, SubprocessTerminalForeground, SubprocessTerminalSignal,
    SubprocessTerminalSpawnSpec, parse_done, parse_foreground, parse_null, parse_positive_u32,
    parse_prepared, parse_terminal_activity, parse_terminal_start, terminal_prepare_payload,
};

const TERMINAL_PIPE_CAPACITY: usize = 16 * 1024;

type CloseCallback = Arc<dyn Fn(&str) + Send + Sync>;

enum TerminalTermination {
    NotStarted,
    Pending(watch::Sender<Completion<()>>),
    Closed,
}

pub(crate) struct TerminalInner {
    ssh: Arc<dyn SshConnection>,
    pub(crate) id: String,
    pub(crate) pid: u32,
    done: watch::Sender<Completion<SubprocessOutcome>>,
    termination: AsyncMutex<TerminalTermination>,
    stream_close: AbortSignal,
    stream_tracker: StreamTracker,
    abort_listener: Mutex<Option<tokio::task::JoinHandle<()>>>,
    on_closed: CloseCallback,
}

impl TerminalInner {
    fn detach_abort(&self) {
        if let Some(listener) = self
            .abort_listener
            .lock()
            .expect("terminal abort listener poisoned")
            .take()
        {
            listener.abort();
        }
    }
}

/// One live remote terminal process and its owned OS session.
pub struct TerminalHandle {
    inner: Arc<TerminalInner>,
    pub pid: u32,
    pub output: ChannelReader,
}

impl TerminalHandle {
    fn new(inner: Arc<TerminalInner>, output: ChannelReader) -> Self {
        Self {
            pid: inner.pid,
            inner,
            output,
        }
    }

    pub async fn done(&self) -> Result<SubprocessOutcome> {
        wait_completion(&self.inner.done).await
    }

    pub async fn write(&self, data: &str) -> Result<()> {
        let value = self
            .inner
            .ssh
            .request(
                "terminal.write",
                json!({"id": self.inner.id, "value": data}),
                None,
                false,
            )
            .await?;
        parse_null(value, "terminal write")
    }

    /// Resize in the TypeScript method's argument order: columns, then rows.
    pub async fn resize(&self, cols: u32, rows: u32) -> Result<()> {
        let value = self
            .inner
            .ssh
            .request(
                "terminal.resize",
                json!({"id": self.inner.id, "cols": cols, "rows": rows}),
                None,
                false,
            )
            .await?;
        parse_null(value, "terminal resize")
    }

    pub async fn inspect_foreground(&self) -> Result<Option<SubprocessTerminalForeground>> {
        let value = self
            .inner
            .ssh
            .request(
                "terminal.inspect",
                json!({"id": self.inner.id}),
                None,
                false,
            )
            .await?;
        parse_foreground(value)
    }

    pub async fn inspect_activity(&self) -> Result<SubprocessTerminalActivity> {
        let value = self
            .inner
            .ssh
            .request(
                "terminal.activity",
                json!({"id": self.inner.id}),
                None,
                false,
            )
            .await?;
        parse_terminal_activity(value)
    }

    pub async fn signal_foreground(&self, signal: SubprocessTerminalSignal) -> Result<u32> {
        let value = self
            .inner
            .ssh
            .request(
                "terminal.signal",
                json!({"id": self.inner.id, "value": signal.as_str()}),
                None,
                false,
            )
            .await?;
        parse_positive_u32(value, "terminal signal")
    }

    /// Idempotent while an attempt is pending or after success. A failed
    /// attempt becomes retryable, matching the JavaScript `closing ??=` reset.
    pub async fn terminate(&self) -> Result<()> {
        terminate_terminal(self.inner.clone()).await
    }

    pub(crate) fn inner(&self) -> Arc<TerminalInner> {
        self.inner.clone()
    }
}

fn start_terminal_termination(
    inner: Arc<TerminalInner>,
    completion: watch::Sender<Completion<()>>,
) {
    tokio_spawn(async move {
        let result = inner
            .ssh
            .request("process.terminate", json!({"id": inner.id}), None, true)
            .await
            .and_then(|value| parse_null(value, "terminal termination"));
        let stored = match result {
            Ok(()) => {
                inner.stream_close.abort("SSH terminal closed");
                inner.stream_tracker.wait_zero().await;
                inner.detach_abort();
                (inner.on_closed)(&inner.id);
                *inner.termination.lock().await = TerminalTermination::Closed;
                Ok(())
            }
            Err(error) => {
                *inner.termination.lock().await = TerminalTermination::NotStarted;
                Err(error)
            }
        };
        completion.send_replace(Completion::Ready(stored));
    });
}

pub(crate) async fn terminate_terminal(inner: Arc<TerminalInner>) -> Result<()> {
    let receiver = {
        let mut state = inner.termination.lock().await;
        match &*state {
            TerminalTermination::Closed => return Ok(()),
            TerminalTermination::Pending(sender) => sender.clone(),
            TerminalTermination::NotStarted => {
                let sender = watch::Sender::new(Completion::Pending);
                *state = TerminalTermination::Pending(sender.clone());
                start_terminal_termination(inner.clone(), sender.clone());
                sender
            }
        }
    };
    wait_completion(&receiver).await
}

fn terminate_for_abort(inner: &Arc<TerminalInner>) {
    let inner = inner.clone();
    tokio_spawn(async move {
        if terminate_terminal(inner.clone()).await.is_err() {
            let _ = inner.ssh.dispose().await;
        }
    });
}

/// Allocate and start one terminal. Every failure after reservation attempts
/// remote cleanup; an unconfirmed cleanup is reported as an aggregate-shaped
/// error containing both failures.
pub(crate) async fn allocate_terminal(
    ssh: Arc<dyn SshConnection>,
    spec: SubprocessTerminalSpawnSpec,
    signal: AbortSignal,
    on_closed: CloseCallback,
) -> Result<TerminalHandle> {
    signal.throw_if_aborted()?;
    let prepared = match ssh
        .request(
            "process.prepare",
            terminal_prepare_payload(&spec),
            Some(signal.clone()),
            false,
        )
        .await
    {
        Ok(value) => match parse_prepared(value) {
            Ok(prepared) => prepared,
            Err(error) => return Err(error),
        },
        Err(error) => return Err(error),
    };
    let id = prepared.id.clone();
    match finish_terminal_allocation(ssh.clone(), prepared, spec, signal, on_closed).await {
        Ok(handle) => Ok(handle),
        Err(error) => {
            let cleanup = ssh
                .request("process.terminate", json!({"id": id}), None, true)
                .await
                .and_then(|value| parse_null(value, "terminal cleanup"));
            match cleanup {
                Ok(()) => Err(error),
                Err(cleanup_error) => {
                    let dispose = ssh.clone();
                    tokio_spawn(async move {
                        let _ = dispose.dispose().await;
                    });
                    Err(Error::remote_cleanup(error, cleanup_error))
                }
            }
        }
    }
}

async fn wait_terminal_output_closed(notification: Option<CloseNotification>) {
    match notification {
        Some(notification) => notification.wait().await,
        None => std::future::pending::<()>().await,
    }
}

async fn finish_terminal_allocation(
    ssh: Arc<dyn SshConnection>,
    prepared: super::PreparedProcess,
    spec: SubprocessTerminalSpawnSpec,
    signal: AbortSignal,
    on_closed: CloseCallback,
) -> Result<TerminalHandle> {
    let stream_close = AbortSignal::new();
    let result = finish_terminal_allocation_inner(
        ssh,
        prepared,
        spec,
        signal,
        on_closed,
        stream_close.clone(),
    )
    .await;
    if result.is_err() {
        stream_close.abort("SSH terminal allocation failed");
    }
    result
}

async fn finish_terminal_allocation_inner(
    ssh: Arc<dyn SshConnection>,
    prepared: super::PreparedProcess,
    _spec: SubprocessTerminalSpawnSpec,
    signal: AbortSignal,
    on_closed: CloseCallback,
    stream_close: AbortSignal,
) -> Result<TerminalHandle> {
    signal.throw_if_aborted()?;
    let endpoint = prepared
        .streams
        .get(&StreamName::Terminal)
        .cloned()
        .ok_or_else(|| {
            Error::protocol(
                "invalid terminal preparation response: missing terminal stream endpoint",
            )
        })?;
    let socket = ssh.connect_stream(endpoint, Some(signal.clone())).await?;
    signal.throw_if_aborted()?;

    let (socket_read, mut socket_write) = tokio_io::split(socket);
    socket_write.shutdown().await.map_err(Error::from)?;
    drop(socket_write);
    let (output_internal, output_read) = byte_channel();

    let stream_tracker = StreamTracker::new(0);
    let stream_guard = stream_tracker.begin();
    let close = stream_close.clone();
    tokio_spawn(async move {
        let _stream_guard = stream_guard;
        let mut reader = socket_read;
        let mut writer = output_internal;
        let mut chunk = vec![0_u8; TERMINAL_PIPE_CAPACITY];
        loop {
            if writer.peer_closed() {
                break;
            }
            let peer_closed = writer.close_notification();
            tokio::select! {
                result = reader.read(&mut chunk) => match result {
                    Ok(0) => break,
                    Ok(count) => {
                        if writer.write_all(&chunk[..count]).await.is_err() {
                            break;
                        }
                    }
                    Err(error) => {
                        writer.send_error(error);
                        break;
                    }
                },
                _ = close.wait() => break,
                _ = wait_terminal_output_closed(peer_closed) => break,
            }
        }
        let _ = writer.shutdown().await;
    });

    let started = ssh
        .request(
            "process.start",
            json!({"id": prepared.id}),
            Some(signal.clone()),
            false,
        )
        .await?;
    let pid = parse_terminal_start(started)?;
    signal.throw_if_aborted()?;

    let done = watch::Sender::new(Completion::Pending);
    let inner = Arc::new(TerminalInner {
        ssh: ssh.clone(),
        id: prepared.id,
        pid,
        done: done.clone(),
        termination: AsyncMutex::new(TerminalTermination::NotStarted),
        stream_close,
        stream_tracker,
        abort_listener: Mutex::new(None),
        on_closed,
    });
    tokio_spawn(run_terminal_done(inner.clone()));
    let weak = Arc::downgrade(&inner);
    let abort_signal = signal.clone();
    let listener = tokio_spawn(async move {
        abort_signal.wait().await;
        if let Some(inner) = weak.upgrade() {
            terminate_for_abort(&inner);
        }
    });
    *inner
        .abort_listener
        .lock()
        .expect("terminal abort listener poisoned") = Some(listener);
    Ok(TerminalHandle::new(inner, output_read))
}

async fn run_terminal_done(inner: Arc<TerminalInner>) {
    let result = inner
        .ssh
        .request("process.done", json!({"id": inner.id}), None, true)
        .await
        .and_then(parse_done)
        .map(|done| done.outcome);
    inner.done.send_replace(Completion::Ready(result));
}

#[allow(dead_code)]
fn assert_value_static(_: &Value) {}
