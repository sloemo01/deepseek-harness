use dsh_prelude::{
    futures::{self, FutureExt},
    serde_json::{Map, Value, json},
    tokio::{
        self,
        io::{self as tokio_io, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
        sync::watch,
        time::Duration,
    },
};
use std::{
    collections::BTreeMap,
    io,
    sync::{Arc, Mutex},
};

use super::signal::tokio_spawn;
use super::stream::{
    ChannelReader, ChannelWriter, CloseNotification, ControlEndpoint, byte_channel, control_pair,
};
use super::{
    AbortSignal, ByteDuplex, Error, OutputSnapshot, PreparedProcess, RemoteCollectedOutput, Result,
    SshConnection, StreamName, SubprocessOutcome, SubprocessOutputMode, SubprocessSpawnSpec,
    ordinary_prepare_payload, output_snapshot_frame_limit, parse_done, parse_empty_object,
    parse_prepared,
};

const PIPE_CAPACITY: usize = 16 * 1024;

#[derive(Clone)]
pub(crate) enum Completion<T> {
    Pending,
    Ready(Result<T>),
}

pub(crate) async fn wait_completion<T: Clone>(sender: &watch::Sender<Completion<T>>) -> Result<T> {
    if let Completion::Ready(value) = &*sender.borrow() {
        return value.clone();
    }
    let mut receiver = sender.subscribe();
    let value = receiver
        .wait_for(|value| matches!(value, Completion::Ready(_)))
        .await
        .map_err(|_| Error::new("SSH process observation task stopped"))?;
    match &*value {
        Completion::Ready(value) => value.clone(),
        Completion::Pending => unreachable!(),
    }
}

#[derive(Clone, PartialEq, Eq)]
enum TerminationStatus {
    NotStarted,
    Pending,
    Ready(Result<()>),
}

#[derive(Clone)]
pub(crate) struct StreamTracker {
    count: watch::Sender<usize>,
}

impl StreamTracker {
    pub(crate) fn new(initial: usize) -> Self {
        Self {
            count: watch::Sender::new(initial),
        }
    }

    pub(crate) fn begin(&self) -> StreamGuard {
        self.count.send_modify(|count| *count += 1);
        StreamGuard {
            count: self.count.clone(),
        }
    }

    fn finish_initial(&self) {
        self.count
            .send_modify(|count| *count = count.saturating_sub(1));
    }

    pub(crate) async fn wait_zero(&self) {
        if *self.count.borrow() == 0 {
            return;
        }
        let mut receiver = self.count.subscribe();
        let _ = receiver.wait_for(|count| *count == 0).await;
    }
}

pub(crate) struct StreamGuard {
    count: watch::Sender<usize>,
}

impl Drop for StreamGuard {
    fn drop(&mut self) {
        self.count
            .send_modify(|count| *count = count.saturating_sub(1));
    }
}

/// Cursor-independent readers for collect-mode stdout and stderr.
#[derive(Clone, Default)]
pub struct SubprocessCollectedOutputs {
    pub stdout: Option<RemoteCollectedOutput>,
    pub stderr: Option<RemoteCollectedOutput>,
}

struct OrdinaryPipes {
    stdin: ChannelReader,
    stdout: ChannelWriter,
    stderr: ChannelWriter,
    control: ControlEndpoint,
}

enum PipeResource {
    Reader(ChannelReader),
    Writer(ChannelWriter),
    Control(ControlEndpoint),
}

struct ProcessMutable {
    id: Option<String>,
    committed: bool,
    quiescent: bool,
}

pub(crate) struct RemoteProcessInner {
    pub(crate) ssh: Arc<dyn SshConnection>,
    spec: SubprocessSpawnSpec,
    controller: AbortSignal,
    stream_close: AbortSignal,
    stream_tracker: StreamTracker,
    output_tracker: StreamTracker,
    started: watch::Sender<Completion<()>>,
    done: watch::Sender<Completion<SubprocessOutcome>>,
    termination: watch::Sender<TerminationStatus>,
    mutable: Mutex<ProcessMutable>,
    collected: SubprocessCollectedOutputs,
    abort_listener: Mutex<Option<tokio::task::JoinHandle<()>>>,
    unwired_pipes: Mutex<Vec<PipeResource>>,
    stream_failure: Mutex<Option<String>>,
}

impl RemoteProcessInner {
    fn id(&self) -> Option<String> {
        self.mutable
            .lock()
            .expect("process state poisoned")
            .id
            .clone()
    }

    fn set_id(&self, id: String) {
        self.mutable.lock().expect("process state poisoned").id = Some(id);
    }

    fn committed(&self) -> bool {
        self.mutable
            .lock()
            .expect("process state poisoned")
            .committed
    }

    fn set_committed(&self) {
        self.mutable
            .lock()
            .expect("process state poisoned")
            .committed = true;
    }

    pub(crate) fn quiescent(&self) -> bool {
        self.mutable
            .lock()
            .expect("process state poisoned")
            .quiescent
    }

    pub(crate) fn set_quiescent(&self) {
        self.mutable
            .lock()
            .expect("process state poisoned")
            .quiescent = true;
    }

    pub(crate) fn detach_abort(&self) {
        if let Some(listener) = self
            .abort_listener
            .lock()
            .expect("abort listener poisoned")
            .take()
        {
            listener.abort();
        }
    }
}

/// A live remote ordinary process. Piped endpoints are available immediately
/// while SSH allocation proceeds, matching the JavaScript handle contract.
pub struct RemoteProcess {
    inner: Arc<RemoteProcessInner>,
    pub stdin: Option<ChannelWriter>,
    pub stdout: Option<ChannelReader>,
    pub stderr: Option<ChannelReader>,
    pub control: Option<ControlEndpoint>,
}

impl RemoteProcess {
    pub(crate) fn new(ssh: Arc<dyn SshConnection>, spec: SubprocessSpawnSpec) -> Self {
        let (stdin_public, stdin_internal) = byte_channel();
        let (stdout_internal, stdout_public) = byte_channel();
        let (stderr_internal, stderr_public) = byte_channel();
        let (control_public, control_internal) = control_pair();

        let collected = SubprocessCollectedOutputs {
            stdout: spec
                .stdio
                .stdout
                .collect()
                .map(|collect| RemoteCollectedOutput::new(collect.max_bytes)),
            stderr: spec
                .stdio
                .stderr
                .collect()
                .map(|collect| RemoteCollectedOutput::new(collect.max_bytes)),
        };
        let inner = Arc::new(RemoteProcessInner {
            ssh,
            spec,
            controller: AbortSignal::new(),
            stream_close: AbortSignal::new(),
            stream_tracker: StreamTracker::new(1),
            output_tracker: StreamTracker::new(0),
            started: watch::Sender::new(Completion::Pending),
            done: watch::Sender::new(Completion::Pending),
            termination: watch::Sender::new(TerminationStatus::NotStarted),
            mutable: Mutex::new(ProcessMutable {
                id: None,
                committed: false,
                quiescent: false,
            }),
            collected,
            abort_listener: Mutex::new(None),
            unwired_pipes: Mutex::new(Vec::new()),
            stream_failure: Mutex::new(None),
        });

        if let Some(signal) = inner.spec.signal.clone() {
            let weak = Arc::downgrade(&inner);
            let listener = tokio_spawn(async move {
                signal.wait().await;
                if let Some(inner) = weak.upgrade() {
                    terminate_process(&inner);
                }
            });
            *inner
                .abort_listener
                .lock()
                .expect("abort listener poisoned") = Some(listener);
        }

        let pipes = OrdinaryPipes {
            stdin: stdin_internal,
            stdout: stdout_internal,
            stderr: stderr_internal,
            control: control_internal,
        };
        let expose_stdin = spec_stdin_pipe(&inner.spec);
        let expose_stdout = matches!(&inner.spec.stdio.stdout, SubprocessOutputMode::Pipe);
        let expose_stderr = matches!(&inner.spec.stdio.stderr, SubprocessOutputMode::Pipe);
        let expose_control = inner.spec.stdio.control;
        let stdin_public = if expose_stdin {
            Some(stdin_public)
        } else {
            inner
                .unwired_pipes
                .lock()
                .expect("unwired process pipes poisoned")
                .push(PipeResource::Writer(stdin_public));
            None
        };
        let control_public = if expose_control {
            Some(control_public)
        } else {
            inner
                .unwired_pipes
                .lock()
                .expect("unwired process pipes poisoned")
                .push(PipeResource::Control(control_public));
            None
        };
        tokio_spawn(run_start(inner.clone(), pipes));
        tokio_spawn(run_done(inner.clone()));
        Self {
            inner,
            stdin: stdin_public,
            stdout: expose_stdout.then_some(stdout_public),
            stderr: expose_stderr.then_some(stderr_public),
            control: control_public,
        }
    }

    pub fn collected(&self) -> SubprocessCollectedOutputs {
        self.inner.collected.clone()
    }

    pub async fn done(&self) -> Result<SubprocessOutcome> {
        wait_completion(&self.inner.done).await
    }

    pub async fn streams_closed(&self) {
        self.inner.stream_tracker.wait_zero().await
    }

    pub fn terminate(&self) {
        terminate_process(&self.inner);
    }

    pub fn close_streams(&self) {
        close_process_streams(&self.inner);
    }

    /// Wait until the remote managed process range is empty. Caller
    /// cancellation produces `false` without terminating the process.
    pub async fn wait_for_exit(&self, signal: Option<AbortSignal>) -> Result<bool> {
        if self.inner.quiescent() {
            return Ok(true);
        }
        if let Some(signal) = signal {
            if signal.is_aborted() {
                return Ok(false);
            }
            let observation = observe_exit(self.inner.clone(), Some(signal.clone())).fuse();
            let cancellation = {
                let signal = signal.clone();
                async move {
                    signal.wait().await;
                }
                .fuse()
            };
            tokio::pin!(observation);
            tokio::pin!(cancellation);
            tokio::select! {
                result = &mut observation => result,
                _ = &mut cancellation => Ok(false),
            }
        } else {
            observe_exit(self.inner.clone(), None).await
        }
    }

    pub(crate) fn inner(&self) -> Arc<RemoteProcessInner> {
        self.inner.clone()
    }
}

fn spec_stdin_pipe(spec: &SubprocessSpawnSpec) -> bool {
    matches!(spec.stdio.stdin, super::SubprocessStdinMode::Pipe)
}

pub(crate) fn close_process_streams(inner: &Arc<RemoteProcessInner>) {
    inner.stream_close.abort("SSH process streams closed");
    inner
        .unwired_pipes
        .lock()
        .expect("unwired process pipes poisoned")
        .clear();
}

fn fail_process_streams(inner: &Arc<RemoteProcessInner>, error: &Error) {
    *inner
        .stream_failure
        .lock()
        .expect("process stream failure poisoned") = Some(error.message.clone());
    close_process_streams(inner);
}

pub(crate) async fn process_done(inner: &Arc<RemoteProcessInner>) -> Result<SubprocessOutcome> {
    wait_completion(&inner.done).await
}

pub(crate) async fn process_streams_closed(inner: &Arc<RemoteProcessInner>) {
    inner.stream_tracker.wait_zero().await
}

pub(crate) fn terminate_process(inner: &Arc<RemoteProcessInner>) {
    if inner.quiescent() {
        return;
    }
    if !matches!(&*inner.termination.borrow(), TerminationStatus::NotStarted) {
        return;
    }
    if !inner.committed() {
        inner
            .controller
            .abort("SSH process terminated before launch acknowledgement");
    }
    let Some(id) = inner.id() else {
        return;
    };
    inner.termination.send_replace(TerminationStatus::Pending);
    let inner = inner.clone();
    tokio_spawn(async move {
        let result = inner
            .ssh
            .request("process.terminate", json!({"id": id}), None, false)
            .await
            .and_then(|value| super::parse_null(value, "process termination"));
        let stored = match result {
            Ok(()) => {
                inner.set_quiescent();
                inner.detach_abort();
                Ok(())
            }
            Err(error) => {
                let ssh = inner.ssh.clone();
                tokio_spawn(async move {
                    let _ = ssh.dispose().await;
                });
                Err(error)
            }
        };
        inner
            .termination
            .send_replace(TerminationStatus::Ready(stored));
    });
}

async fn await_termination(inner: &Arc<RemoteProcessInner>) -> Result<()> {
    if let TerminationStatus::Ready(value) = &*inner.termination.borrow() {
        return value.clone();
    }
    let mut receiver = inner.termination.subscribe();
    let value = receiver
        .wait_for(|value| matches!(value, TerminationStatus::Ready(_)))
        .await
        .map_err(|_| Error::new("SSH process termination observation stopped"))?;
    match &*value {
        TerminationStatus::Ready(value) => value.clone(),
        _ => unreachable!(),
    }
}

async fn run_start(inner: Arc<RemoteProcessInner>, pipes: OrdinaryPipes) {
    let result = start_process(inner.clone(), pipes).await;
    if result.is_err() {
        terminate_process(&inner);
        if !matches!(&*inner.termination.borrow(), TerminationStatus::NotStarted) {
            let _ = await_termination(&inner).await;
        }
        close_process_streams(&inner);
    }
    inner.started.send_replace(Completion::Ready(result));
    inner.stream_tracker.finish_initial();
}

async fn start_process(inner: Arc<RemoteProcessInner>, pipes: OrdinaryPipes) -> Result<()> {
    if let Some(signal) = &inner.spec.signal {
        signal.throw_if_aborted()?;
    }
    inner.controller.throw_if_aborted()?;
    let prepared = inner
        .ssh
        .request(
            "process.prepare",
            ordinary_prepare_payload(&inner.spec),
            Some(inner.controller.clone()),
            false,
        )
        .await
        .and_then(parse_prepared)?;
    inner.set_id(prepared.id.clone());
    connect_and_start(&inner, prepared, pipes).await
}

async fn connect_and_start(
    inner: &Arc<RemoteProcessInner>,
    prepared: PreparedProcess,
    pipes: OrdinaryPipes,
) -> Result<()> {
    let order = [
        StreamName::Stdout,
        StreamName::Stderr,
        StreamName::Stdin,
        StreamName::Control,
    ];
    let mut connections = Vec::new();
    for name in order {
        if let Some(endpoint) = prepared.streams.get(&name) {
            let ssh = inner.ssh.clone();
            let endpoint = endpoint.clone();
            let signal = inner.controller.clone();
            connections
                .push(async move { (name, ssh.connect_stream(endpoint, Some(signal)).await) });
        }
    }
    let mut first_error = None;
    let mut sockets = BTreeMap::new();
    for (name, socket) in futures::future::join_all(connections).await {
        match socket {
            Ok(socket) => {
                sockets.insert(name, socket);
            }
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
    }
    if let Some(error) = first_error {
        terminate_process(inner);
        if !matches!(&*inner.termination.borrow(), TerminationStatus::NotStarted) {
            let _ = await_termination(inner).await;
        }
        close_process_streams(inner);
        return Err(error);
    }

    let OrdinaryPipes {
        stdin,
        stdout,
        stderr,
        control,
    } = pipes;
    let mut stdin = Some(stdin);
    let mut stdout = Some(stdout);
    let mut stderr = Some(stderr);
    let mut control = Some(control);
    for (name, socket) in sockets {
        match name {
            StreamName::Stdout => {
                wire_output(
                    inner,
                    socket,
                    StreamName::Stdout,
                    stdout.take().expect("stdout pipe wired once"),
                )
                .await?;
            }
            StreamName::Stderr => {
                wire_output(
                    inner,
                    socket,
                    StreamName::Stderr,
                    stderr.take().expect("stderr pipe wired once"),
                )
                .await?;
            }
            StreamName::Stdin => {
                wire_stdin(inner, socket, stdin.take().expect("stdin pipe wired once")).await?
            }
            StreamName::Control => {
                wire_control(
                    inner,
                    socket,
                    control.take().expect("control pipe wired once"),
                )
                .await?
            }
            StreamName::Terminal => {}
        }
    }
    inner
        .unwired_pipes
        .lock()
        .expect("unwired process pipes poisoned")
        .extend(
            [
                stdin.map(PipeResource::Reader),
                stdout.map(PipeResource::Writer),
                stderr.map(PipeResource::Writer),
                control.map(PipeResource::Control),
            ]
            .into_iter()
            .flatten(),
        );
    inner.controller.throw_if_aborted()?;
    let started = inner
        .ssh
        .request(
            "process.start",
            json!({"id": prepared.id}),
            Some(inner.controller.clone()),
            false,
        )
        .await?;
    parse_empty_object(started, "process start")?;
    inner.set_committed();
    Ok(())
}

async fn wire_output(
    inner: &Arc<RemoteProcessInner>,
    socket: Box<dyn ByteDuplex>,
    name: StreamName,
    pipe: ChannelWriter,
) -> Result<()> {
    let mode = match name {
        StreamName::Stdout => &inner.spec.stdio.stdout,
        StreamName::Stderr => &inner.spec.stdio.stderr,
        _ => unreachable!(),
    };
    if let SubprocessOutputMode::Collect(collect) = mode {
        let collector = match name {
            StreamName::Stdout => inner.collected.stdout.clone(),
            StreamName::Stderr => inner.collected.stderr.clone(),
            _ => unreachable!(),
        }
        .expect("collect mode has a collector");
        spawn_output_rpc(inner, socket, collector, collect.max_bytes);
        return Ok(());
    }

    let (socket_read, mut socket_write) = tokio_io::split(socket);
    socket_write.shutdown().await?;
    match mode {
        SubprocessOutputMode::Pipe => spawn_pipe_output_copy(inner, socket_read, pipe, true),
        SubprocessOutputMode::Inherit => {
            if name == StreamName::Stdout {
                spawn_copy(inner, socket_read, tokio_io::stdout(), true);
            } else {
                spawn_copy(inner, socket_read, tokio_io::stderr(), true);
            }
        }
        SubprocessOutputMode::Collect(_) => unreachable!(),
    }
    Ok(())
}

async fn wire_stdin(
    inner: &Arc<RemoteProcessInner>,
    socket: Box<dyn ByteDuplex>,
    pipe: ChannelReader,
) -> Result<()> {
    let (_socket_read, socket_write) = tokio_io::split(socket);
    spawn_copy(inner, pipe, socket_write, false);
    Ok(())
}

async fn wire_control(
    inner: &Arc<RemoteProcessInner>,
    socket: Box<dyn ByteDuplex>,
    pipe: ControlEndpoint,
) -> Result<()> {
    let (socket_read, socket_write) = tokio_io::split(socket);
    let (pipe_read, pipe_write) = pipe.into_split();
    spawn_copy(inner, pipe_read, socket_write, false);
    spawn_pipe_output_copy(inner, socket_read, pipe_write, false);
    Ok(())
}

async fn wait_close_notification(notification: Option<CloseNotification>) {
    match notification {
        Some(notification) => notification.wait().await,
        None => std::future::pending::<()>().await,
    }
}

fn spawn_pipe_output_copy<R>(
    inner: &Arc<RemoteProcessInner>,
    mut reader: R,
    mut writer: ChannelWriter,
    output: bool,
) where
    R: AsyncRead + Unpin + Send + 'static,
{
    let stream_guard = inner.stream_tracker.begin();
    let output_guard = output.then(|| inner.output_tracker.begin());
    let close = inner.stream_close.clone();
    let failure_inner = inner.clone();
    tokio_spawn(async move {
        let _stream_guard = stream_guard;
        let _output_guard = output_guard;
        let mut chunk = vec![0_u8; PIPE_CAPACITY];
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
                _ = wait_close_notification(peer_closed) => break,
            }
        }
        if let Some(message) = failure_inner
            .stream_failure
            .lock()
            .expect("process stream failure poisoned")
            .clone()
        {
            writer.send_error(io::Error::new(io::ErrorKind::Other, message));
        }
        let _ = writer.shutdown().await;
    });
}

fn spawn_copy<R, W>(inner: &Arc<RemoteProcessInner>, mut reader: R, mut writer: W, output: bool)
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let stream_guard = inner.stream_tracker.begin();
    let output_guard = output.then(|| inner.output_tracker.begin());
    let close = inner.stream_close.clone();
    tokio_spawn(async move {
        let _stream_guard = stream_guard;
        let _output_guard = output_guard;
        tokio::select! {
            result = tokio_io::copy(&mut reader, &mut writer) => {
                let _ = result;
            }
            _ = close.wait() => {}
        }
        let _ = writer.shutdown().await;
    });
}

fn spawn_output_rpc(
    inner: &Arc<RemoteProcessInner>,
    socket: Box<dyn ByteDuplex>,
    collector: RemoteCollectedOutput,
    max_bytes: u64,
) {
    let stream_guard = inner.stream_tracker.begin();
    let close = inner.stream_close.clone();
    let frame_limit = output_snapshot_frame_limit(max_bytes);
    let (socket_read, mut socket_write) = tokio_io::split(socket);
    tokio_spawn(async move {
        let _stream_guard = stream_guard;
        tokio::select! {
            result = output_rpc_loop(socket_read, &mut socket_write, collector, frame_limit) => {
                let _ = result;
            }
            _ = close.wait() => {}
        }
        let _ = socket_write.shutdown().await;
    });
}

async fn output_rpc_loop<R>(
    mut reader: R,
    writer: &mut (impl AsyncWrite + Unpin),
    collector: RemoteCollectedOutput,
    frame_limit: u64,
) -> Result<()>
where
    R: AsyncRead + Unpin,
{
    loop {
        let mut header = [0_u8; 4];
        match reader.read_exact(&mut header).await {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(error) => return Err(error.into()),
        }
        let size = u32::from_be_bytes(header) as u64;
        if size == 0 || size > frame_limit {
            return Err(Error::new("SSH helper sent an invalid frame length"));
        }
        let mut payload = vec![0_u8; size as usize];
        reader.read_exact(&mut payload).await.map_err(Error::from)?;
        let frame: Value = serde_json::from_slice(&payload).map_err(Error::from)?;
        let Some(object) = frame.as_object() else {
            return Err(Error::new("SSH helper sent a malformed RPC frame"));
        };
        match object.get("type").and_then(Value::as_str) {
            Some("request") => {
                reject_frame_fields(object, &["type", "id", "method", "params"])?;
                let id = object
                    .get("id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| Error::new("SSH helper sent a request without a string id"))?;
                let method = object
                    .get("method")
                    .and_then(Value::as_str)
                    .ok_or_else(|| Error::new("SSH helper sent a malformed RPC frame"))?;
                let result = if method != "snapshot" {
                    Err(Error::new("Unexpected SSH output-stream operation"))
                } else {
                    OutputSnapshot::parse(object.get("params").unwrap_or(&Value::Null))
                        .and_then(|snapshot| collector.update(&snapshot, false))
                };
                match result {
                    Ok(()) => write_frame(writer, &json!({"type":"result","id":id,"value":null})).await?,
                    Err(error) => {
                        write_frame(
                            writer,
                            &json!({"type":"error","id":id,"error":{"name":"Error","message":error.message}}),
                        )
                        .await?
                    }
                }
            }
            Some("result") => {
                reject_frame_fields(object, &["type", "id", "value"])?;
                if object.get("id").and_then(Value::as_str).is_none() {
                    return Err(Error::new("SSH helper sent a malformed RPC frame"));
                }
            }
            Some("error") => {
                reject_frame_fields(object, &["type", "id", "error"])?;
                let valid_error =
                    object
                        .get("error")
                        .and_then(Value::as_object)
                        .is_some_and(|error| {
                            error.get("name").and_then(Value::as_str).is_some()
                                && error.get("message").and_then(Value::as_str).is_some()
                                && error.get("code").is_none_or(|code| code.as_str().is_some())
                                && error
                                    .keys()
                                    .all(|key| matches!(key.as_str(), "name" | "message" | "code"))
                        });
                if object.get("id").and_then(Value::as_str).is_none() || !valid_error {
                    return Err(Error::new("SSH helper sent a malformed RPC frame"));
                }
            }
            Some("cancel") => {
                reject_frame_fields(object, &["type", "id"])?;
                if object.get("id").and_then(Value::as_str).is_none() {
                    return Err(Error::new("SSH helper sent a malformed RPC frame"));
                }
            }
            _ => return Err(Error::new("SSH helper sent a malformed RPC frame")),
        }
    }
}

fn reject_frame_fields(object: &Map<String, Value>, allowed: &[&str]) -> Result<()> {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(Error::new("SSH helper sent a malformed RPC frame"));
        }
    }
    Ok(())
}

async fn write_frame(writer: &mut (impl AsyncWrite + Unpin), value: &Value) -> Result<()> {
    let payload = serde_json::to_vec(value).map_err(Error::from)?;
    writer
        .write_all(&(payload.len() as u32).to_be_bytes())
        .await
        .map_err(Error::from)?;
    writer.write_all(&payload).await.map_err(Error::from)?;
    writer.flush().await.map_err(Error::from)
}

async fn run_done(inner: Arc<RemoteProcessInner>) {
    let result = observe_done(inner.clone()).await;
    if result.is_err() {
        terminate_process(&inner);
        fail_process_streams(&inner, result.as_ref().err().expect("error result"));
    }
    inner.done.send_replace(Completion::Ready(result));
}

async fn observe_done(inner: Arc<RemoteProcessInner>) -> Result<SubprocessOutcome> {
    wait_completion(&inner.started).await?;
    let id = inner
        .id()
        .ok_or_else(|| Error::new("SSH process start finished without a process id"))?;
    let done = inner
        .ssh
        .request("process.done", json!({"id": id}), None, true)
        .await
        .and_then(parse_done)?;
    drain_output(&inner).await;
    if let Some(collector) = &inner.collected.stdout {
        collector.set_spill_path(done.spills.get(&StreamName::Stdout).cloned());
    }
    if let Some(collector) = &inner.collected.stderr {
        collector.set_spill_path(done.spills.get(&StreamName::Stderr).cloned());
    }
    for (stream, collector) in [
        (StreamName::Stdout, &inner.collected.stdout),
        (StreamName::Stderr, &inner.collected.stderr),
    ] {
        let snapshot = done.collected.get(&stream);
        if snapshot.is_some() != collector.is_some() {
            return Err(Error::new(
                "SSH helper returned mismatched output collection modes",
            ));
        }
        if let (Some(snapshot), Some(collector)) = (snapshot, collector) {
            collector.update(snapshot, true)?;
        }
    }
    Ok(done.outcome)
}

async fn drain_output(inner: &Arc<RemoteProcessInner>) {
    let raw_stdout = inner.spec.stdio.stdout.collect().is_none();
    let raw_stderr = inner.spec.stdio.stderr.collect().is_none();
    if !raw_stdout && !raw_stderr {
        return;
    }
    let _ = tokio::time::timeout(
        Duration::from_millis(inner.spec.grace_ms),
        inner.output_tracker.wait_zero(),
    )
    .await;
}

pub(crate) async fn wait_process_exit(
    inner: Arc<RemoteProcessInner>,
    signal: Option<AbortSignal>,
) -> Result<bool> {
    if inner.quiescent() {
        return Ok(true);
    }
    if let Some(signal) = signal {
        if signal.is_aborted() {
            return Ok(false);
        }
        let observation = observe_exit(inner, Some(signal.clone())).fuse();
        let cancellation = async move {
            signal.wait().await;
        }
        .fuse();
        tokio::pin!(observation);
        tokio::pin!(cancellation);
        tokio::select! {
            result = &mut observation => result,
            _ = &mut cancellation => Ok(false),
        }
    } else {
        observe_exit(inner, None).await
    }
}

async fn observe_exit(inner: Arc<RemoteProcessInner>, signal: Option<AbortSignal>) -> Result<bool> {
    match wait_completion(&inner.started).await {
        Ok(()) => {}
        Err(_) => {
            if !matches!(&*inner.termination.borrow(), TerminationStatus::NotStarted) {
                await_termination(&inner).await?;
            }
            inner.set_quiescent();
            inner.detach_abort();
            return Ok(true);
        }
    }
    if !matches!(&*inner.termination.borrow(), TerminationStatus::NotStarted) {
        await_termination(&inner).await?;
        return Ok(true);
    }
    let id = inner
        .id()
        .ok_or_else(|| Error::new("SSH process start finished without a process id"))?;
    let result = inner
        .ssh
        .request("process.wait", json!({"id": id}), signal, true)
        .await?;
    let result = result
        .as_bool()
        .ok_or_else(|| Error::protocol("invalid process wait response: expected a boolean"))?;
    if result {
        inner.set_quiescent();
        inner.detach_abort();
    }
    Ok(result)
}
