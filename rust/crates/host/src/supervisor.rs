//! Shell-side supervision of one Host child and its restarts.
//!
//! Oracles: `DesktopHostProcess` in `apps/desktop/src/host-process.ts` and
//! `DesktopBackendController` in `apps/desktop/src/backend-controller.ts`.

use crate::{
    authentication::DesktopSecret,
    control::{
        self, DragResource, FrameError, HostEvent, PlatformSession, RequestId, ShellMessage,
        UpdateTaskAction,
    },
    flow::{ByteBoundedSender, byte_bounded_channel},
    lifecycle::Generation,
};
use dsh_prelude::async_trait;
use serde_json::Value;
use std::{
    collections::HashMap,
    ffi::OsString,
    fmt,
    path::PathBuf,
    process::{ExitStatus, Stdio},
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, BufReader},
    sync::{mpsc, oneshot, watch},
};
use uuid::Uuid;

/// Quit inspection deadline; a slower Host counts as unknown work.
pub const QUIT_INSPECTION_DEADLINE: Duration = Duration::from_secs(2);
pub const UPDATE_TASKS_DEADLINE: Duration = Duration::from_secs(10);
pub const FILE_DRAG_DEADLINE: Duration = Duration::from_secs(12);
pub const GRACEFUL_EXIT_DEADLINE: Duration = Duration::from_secs(10);
pub const TERMINATE_DEADLINE: Duration = Duration::from_secs(5);
pub const KILL_DEADLINE: Duration = Duration::from_secs(5);
const MAX_HOST_DIAGNOSTIC_BYTES: usize = 64 * 1024;
/// Complete shell-to-Host control bytes awaiting socket writes. Drag addresses
/// are small in normal use; the budget exists for fault and flood cases.
const MAX_HOST_CONTROL_OUTBOUND_BYTES: usize = 2 * 1024 * 1024;
const CONTROL_RECOVERY_DEADLINE: Duration = Duration::from_secs(1);

/// Executable and arguments for one Host child. The credential is never part of it.
#[derive(Debug, Clone)]
pub struct HostLaunch {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub env: Vec<(OsString, OsString)>,
    pub cwd: Option<PathBuf>,
}

/// Readiness plus the parent-owned credential, used only by the shell.
#[derive(Clone)]
pub struct HostReady {
    pub url: String,
    pub injections: Option<Vec<Value>>,
    /// `Cookie` header for the owned Host; synthesized locally.
    pub authentication_cookie: String,
}

impl fmt::Debug for HostReady {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostReady")
            .field("url", &self.url)
            .field("injections", &self.injections.as_ref().map(Vec::len))
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostFailure {
    /// The Host reported this failure before exiting.
    Fatal {
        message: String,
        diagnostic: Option<String>,
    },
    Exited {
        code: Option<i32>,
        stderr: String,
    },
    Protocol(String),
    Spawn(String),
    Unavailable(&'static str),
    Deadline(&'static str),
    Request(String),
}

impl fmt::Display for HostFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fatal { message, .. } => f.write_str(message),
            Self::Exited { code, stderr } => {
                let suffix = if stderr.trim().is_empty() {
                    String::new()
                } else {
                    format!(": {}", stderr.trim())
                };
                match code {
                    Some(code) if *code != 0 => {
                        write!(f, "dsh desktop host exited with {code}{suffix}")
                    }
                    _ => write!(f, "dsh desktop host stopped{suffix}"),
                }
            }
            Self::Protocol(message) | Self::Spawn(message) | Self::Request(message) => {
                f.write_str(message)
            }
            Self::Unavailable(operation) => write!(f, "{operation}: Host is unavailable"),
            Self::Deadline(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for HostFailure {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopError {
    /// The child exited, but task teardown did not finish successfully; refuse installer handoff.
    Unclean(String),
    /// The child could not be confirmed to have exited.
    Unconfirmed,
}

impl fmt::Display for StopError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unclean(message) => f.write_str(message),
            Self::Unconfirmed => f.write_str("dsh desktop host did not exit after SIGKILL"),
        }
    }
}

impl std::error::Error for StopError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuitInspection {
    pub active_tasks: bool,
    pub scheduled_tasks: bool,
}

pub type FailureSink = Arc<dyn Fn(Generation, HostFailure) + Send + Sync>;

#[derive(Default)]
struct ProcessState {
    run_id: Option<Uuid>,
    delivered: bool,
    stopping: bool,
    failure_reported: bool,
    shutdown_completed: bool,
    next_request: i64,
    pending: HashMap<RequestId, oneshot::Sender<Result<HostEvent, HostFailure>>>,
    stderr: Vec<u8>,
}

struct Shared {
    generation: Generation,
    secret: DesktopSecret,
    state: Mutex<ProcessState>,
    ready: watch::Sender<Option<Result<HostReady, HostFailure>>>,
    platform_session: watch::Sender<Option<PlatformSession>>,
    outbound: ByteBoundedSender<Vec<u8>>,
    signals: mpsc::UnboundedSender<KillSignal>,
    on_failure: Option<FailureSink>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KillSignal {
    Terminate,
    Kill,
}

/// One owned Host child speaking the control protocol on an inherited socket.
pub struct HostProcess {
    shared: Arc<Shared>,
    exit: watch::Receiver<Option<ExitStatus>>,
}

impl HostProcess {
    /// Spawn the child. The control socket is installed at
    /// [`control::transport::CHILD_CONTROL_FD`]; stdout is inherited and stderr
    /// is retained (bounded) for exit diagnostics.
    #[cfg(unix)]
    pub fn spawn(
        launch: &HostLaunch,
        generation: Generation,
        on_failure: Option<FailureSink>,
    ) -> Result<Self, HostFailure> {
        let secret = DesktopSecret::generate()
            .map_err(|error| HostFailure::Spawn(format!("desktop credential: {error}")))?;
        let (parent, child_end) = control::transport::pair()
            .map_err(|error| HostFailure::Spawn(format!("control channel: {error}")))?;
        let mut command = tokio::process::Command::new(&launch.program);
        command
            .args(&launch.args)
            .envs(launch.env.iter().map(|(key, value)| (key, value)))
            .stdin(Stdio::null())
            .stdout(Stdio::inherit())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        command.process_group(0);
        if let Some(cwd) = &launch.cwd {
            command.current_dir(cwd);
        }
        control::transport::inherit(&mut command, &child_end);
        let mut child = command
            .spawn()
            .map_err(|error| HostFailure::Spawn(format!("dsh desktop host: {error}")))?;
        drop(child_end);
        parent
            .set_nonblocking(true)
            .map_err(|error| HostFailure::Spawn(error.to_string()))?;
        let parent = tokio::net::UnixStream::from_std(parent)
            .map_err(|error| HostFailure::Spawn(error.to_string()))?;
        let (read, mut write) = parent.into_split();
        let (outbound, mut frames) = byte_bounded_channel(MAX_HOST_CONTROL_OUTBOUND_BYTES);
        let (signals, mut kills) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared {
            generation,
            secret,
            state: Mutex::new(ProcessState {
                next_request: 1,
                ..ProcessState::default()
            }),
            ready: watch::channel(None).0,
            platform_session: watch::channel(None).0,
            outbound,
            signals,
            on_failure,
        });
        tokio::spawn(async move {
            while let Some((frame, bytes)) = frames.recv().await {
                let result = control::write_frame(&mut write, &frame).await;
                frames.settle(bytes);
                if result.is_err() {
                    break;
                }
            }
            frames.close();
        });
        let (exit_tx, exit) = watch::channel(None);
        let stderr = child.stderr.take();
        let reader = tokio::spawn(read_events(Arc::downgrade(&shared), BufReader::new(read)));
        let collector = stderr.map(|stderr| tokio::spawn(collect_stderr(shared.clone(), stderr)));
        let owner = shared.clone();
        tokio::spawn(async move {
            let status = loop {
                tokio::select! {
                    status = child.wait() => break status.ok(),
                    Some(signal) = kills.recv() => send_signal(&mut child, signal),
                }
            };
            let _ = reader.await;
            if let Some(collector) = collector {
                let _ = collector.await;
            }
            let stderr = {
                let state = owner.state.lock().unwrap();
                String::from_utf8_lossy(&state.stderr).into_owned()
            };
            owner.fail(HostFailure::Exited {
                code: status.and_then(|status| status.code()),
                stderr,
            });
            exit_tx.send_replace(Some(status.unwrap_or_else(unknown_status)));
        });
        Ok(Self { shared, exit })
    }

    pub fn generation(&self) -> Generation {
        self.shared.generation
    }

    /// Owned receiver for ready facts, letting callers await without borrowing this process.
    pub fn ready_receiver(&self) -> watch::Receiver<Option<Result<HostReady, HostFailure>>> {
        self.shared.ready.subscribe()
    }

    /// Await ready facts after the authentication handoff.
    pub async fn ready(&self) -> Result<HostReady, HostFailure> {
        let mut ready = self.ready_receiver();
        let settled = ready
            .wait_for(Option::is_some)
            .await
            .map_err(|_| HostFailure::Unavailable("desktop host"))?;
        settled.clone().expect("settled")
    }

    pub fn platform_session(&self) -> watch::Receiver<Option<PlatformSession>> {
        self.shared.platform_session.subscribe()
    }

    /// Ask what quitting now would interrupt; failures mean "ask before quitting".
    pub async fn inspect_quit(&self) -> Result<QuitInspection, HostFailure> {
        match self
            .control(
                |request_id| ShellMessage::QuitInspection { request_id },
                QUIT_INSPECTION_DEADLINE,
                "desktop quit: inspection timed out",
                "desktop quit",
            )
            .await?
        {
            HostEvent::QuitInspection {
                active_tasks,
                scheduled_tasks,
                ..
            } => Ok(QuitInspection {
                active_tasks,
                scheduled_tasks,
            }),
            _ => Err(HostFailure::Protocol(
                "desktop quit: Host answered with a different control response".into(),
            )),
        }
    }

    /// Inspect, lock, or unlock request admission for update handoff.
    pub async fn update_tasks(&self, action: UpdateTaskAction) -> Result<bool, HostFailure> {
        match self
            .control(
                |request_id| ShellMessage::UpdateTasks { request_id, action },
                UPDATE_TASKS_DEADLINE,
                "desktop update: task inspection timed out",
                "desktop update",
            )
            .await?
        {
            HostEvent::UpdateTasks { active, .. } => Ok(active),
            _ => Err(HostFailure::Protocol(
                "desktop update: Host answered with a different control response".into(),
            )),
        }
    }

    pub async fn resolve_drag_resource(
        &self,
        address: String,
    ) -> Result<Option<DragResource>, HostFailure> {
        match self
            .control(
                |request_id| ShellMessage::FileDragResource {
                    request_id,
                    address,
                },
                FILE_DRAG_DEADLINE,
                "File drag authorization timed out",
                "file drag",
            )
            .await?
        {
            HostEvent::FileDragResource { resource, .. } => Ok(resource),
            _ => Err(HostFailure::Protocol(
                "Host returned a different control response".into(),
            )),
        }
    }

    async fn control(
        &self,
        request: impl FnOnce(RequestId) -> ShellMessage,
        deadline: Duration,
        deadline_message: &'static str,
        operation: &'static str,
    ) -> Result<HostEvent, HostFailure> {
        let (request_id, response) = {
            let mut state = self.shared.state.lock().unwrap();
            if state.failure_reported || state.stopping || self.exit.borrow().is_some() {
                return Err(HostFailure::Unavailable(operation));
            }
            let request_id =
                RequestId::new(state.next_request).ok_or(HostFailure::Unavailable(operation))?;
            state.next_request += 1;
            let (respond, response) = oneshot::channel();
            state.pending.insert(request_id, respond);
            (request_id, response)
        };
        let message = request(request_id);
        let cancellable = matches!(message, ShellMessage::FileDragResource { .. });
        let frame = message.encode();
        let frame_bytes = frame.len();
        let exchange = async {
            self.shared
                .outbound
                .send(frame, frame_bytes)
                .await
                .map_err(|error| HostFailure::Request(format!("{operation}: {error}")))?;
            response
                .await
                .map_err(|_| HostFailure::Unavailable(operation))?
        };
        match tokio::time::timeout(deadline, exchange).await {
            Ok(result) => {
                if result.is_err() {
                    self.shared
                        .state
                        .lock()
                        .unwrap()
                        .pending
                        .remove(&request_id);
                }
                result
            }
            Err(_) => {
                self.shared
                    .state
                    .lock()
                    .unwrap()
                    .pending
                    .remove(&request_id);
                if cancellable {
                    let frame = ShellMessage::FileDragCancel { request_id }.encode();
                    let bytes = frame.len();
                    let _ = tokio::time::timeout(
                        CONTROL_RECOVERY_DEADLINE,
                        self.shared.outbound.send(frame, bytes),
                    )
                    .await;
                }
                Err(HostFailure::Deadline(deadline_message))
            }
        }
    }

    /// Request teardown and await exit, escalating to SIGTERM and SIGKILL.
    pub async fn stop(&self, require_graceful: bool) -> Result<(), StopError> {
        self.shared.state.lock().unwrap().stopping = true;
        self.shared.platform_session.send_replace(None);
        let frame = ShellMessage::Shutdown.encode();
        let bytes = frame.len();
        let _ = tokio::time::timeout(
            CONTROL_RECOVERY_DEADLINE,
            self.shared.outbound.send(frame, bytes),
        )
        .await;
        let graceful = self.exited_within(GRACEFUL_EXIT_DEADLINE).await;
        if !graceful {
            let _ = self.shared.signals.send(KillSignal::Terminate);
        }
        if !self.exited_within(TERMINATE_DEADLINE).await {
            let _ = self.shared.signals.send(KillSignal::Kill);
            if !self.exited_within(KILL_DEADLINE).await {
                return Err(StopError::Unconfirmed);
            }
        }
        let status = (*self.exit.borrow()).expect("exited");
        let acknowledged = self.shared.state.lock().unwrap().shutdown_completed;
        if require_graceful && (!graceful || status.code() != Some(0) || !acknowledged) {
            return Err(StopError::Unclean(format!(
                "desktop update: Host did not complete graceful task teardown (exit {:?}, shutdown acknowledged {acknowledged}, graceful deadline exceeded {})",
                status.code(),
                !graceful
            )));
        }
        Ok(())
    }

    async fn exited_within(&self, deadline: Duration) -> bool {
        let mut exit = self.exit.clone();
        tokio::time::timeout(deadline, exit.wait_for(Option::is_some))
            .await
            .is_ok_and(|result| result.is_ok())
    }
}

impl Shared {
    fn fail(&self, error: HostFailure) {
        self.platform_session.send_replace(None);
        self.ready.send_if_modified(|ready| {
            if ready.is_some() {
                return false;
            }
            *ready = Some(Err(error.clone()));
            true
        });
        let report = {
            let mut state = self.state.lock().unwrap();
            for (_, request) in state.pending.drain() {
                let _ = request.send(Err(error.clone()));
            }
            let report = !state.failure_reported && !state.stopping;
            state.failure_reported = true;
            report
        };
        if report && let Some(on_failure) = &self.on_failure {
            on_failure(self.generation, error);
        }
    }

    fn protocol_failure(&self, message: &str) {
        self.fail(HostFailure::Protocol(message.into()));
        let _ = self.signals.send(KillSignal::Terminate);
    }

    async fn handle(&self, event: HostEvent) {
        match event {
            HostEvent::PluginOperation { record } => {
                let run_id = self.state.lock().unwrap().run_id;
                let matches = record
                    .get("runId")
                    .and_then(Value::as_str)
                    .and_then(|id| id.parse::<Uuid>().ok())
                    .is_some_and(|id| Some(id) == run_id);
                if matches {
                    tracing::debug!(%record, "desktop plugin operation");
                }
            }
            HostEvent::Starting { run_id } => {
                let should_deliver = {
                    let mut state = self.state.lock().unwrap();
                    if state.run_id.is_none() && !state.failure_reported && !state.stopping {
                        state.run_id = Some(run_id);
                        true
                    } else {
                        false
                    }
                };
                if should_deliver {
                    let frame = ShellMessage::DesktopAuth(self.secret.clone()).encode();
                    let bytes = frame.len();
                    let delivered = self.outbound.send(frame, bytes).await.is_ok();
                    self.state.lock().unwrap().delivered = delivered;
                    if !delivered {
                        self.protocol_failure("dsh desktop host authentication handoff failed");
                    }
                }
            }
            HostEvent::Ready { url, injections } => {
                let state = self.state.lock().unwrap();
                if !state.delivered {
                    drop(state);
                    self.protocol_failure(
                        "dsh desktop host became ready before the authentication handoff",
                    );
                    return;
                }
                if state.failure_reported || state.stopping {
                    return;
                }
                drop(state);
                let cookie = self.secret.cookie();
                self.ready.send_if_modified(|ready| {
                    if ready.is_some() {
                        return false;
                    }
                    *ready = Some(Ok(HostReady {
                        url,
                        injections,
                        authentication_cookie: cookie,
                    }));
                    true
                });
            }
            HostEvent::PlatformSession { session } => {
                self.platform_session.send_replace(session);
            }
            HostEvent::ShutdownComplete => {
                let mut state = self.state.lock().unwrap();
                if state.stopping {
                    state.shutdown_completed = true;
                } else {
                    drop(state);
                    self.fail(HostFailure::Protocol(
                        "dsh desktop host acknowledged an unrequested shutdown".into(),
                    ));
                }
            }
            HostEvent::Fatal {
                message,
                diagnostic,
            } => self.fail(HostFailure::Fatal {
                message,
                diagnostic,
            }),
            event @ (HostEvent::FileDragResource { .. }
            | HostEvent::UpdateTasks { .. }
            | HostEvent::QuitInspection { .. }) => {
                let request_id = event.request_id().expect("correlated");
                let error = match &event {
                    HostEvent::FileDragResource { error, .. }
                    | HostEvent::UpdateTasks { error, .. }
                    | HostEvent::QuitInspection { error, .. } => error.clone(),
                    _ => None,
                };
                let request = self.state.lock().unwrap().pending.remove(&request_id);
                if let Some(request) = request {
                    let _ = request.send(match error {
                        Some(error) => Err(HostFailure::Request(error)),
                        None => Ok(event),
                    });
                }
            }
        }
    }
}

async fn read_events(shared: Weak<Shared>, mut reader: BufReader<tokio::net::unix::OwnedReadHalf>) {
    let mut frame = Vec::new();
    loop {
        let read = control::read_frame(&mut reader, &mut frame).await;
        let Some(shared) = shared.upgrade() else {
            return;
        };
        match read {
            Ok(Some(())) => match HostEvent::decode(&frame) {
                Ok(event) => shared.handle(event).await,
                Err(error) => {
                    shared.protocol_failure(&error.to_string());
                    return;
                }
            },
            Ok(None) => return,
            Err(FrameError::TooLarge) => {
                shared.protocol_failure("dsh desktop host sent an oversized IPC event");
                return;
            }
            Err(FrameError::Io(_)) => return,
        }
    }
}

async fn collect_stderr(shared: Arc<Shared>, mut stderr: tokio::process::ChildStderr) {
    let mut chunk = [0u8; 8192];
    while let Ok(read) = stderr.read(&mut chunk).await {
        if read == 0 {
            break;
        }
        let mut state = shared.state.lock().unwrap();
        state.stderr.extend_from_slice(&chunk[..read]);
        let excess = state.stderr.len().saturating_sub(MAX_HOST_DIAGNOSTIC_BYTES);
        state.stderr.drain(..excess);
    }
}

#[cfg(unix)]
fn send_signal(child: &mut tokio::process::Child, signal: KillSignal) {
    if let Some(pid) = child.id() {
        let pid = pid as libc::pid_t;
        if pid > 0 {
            let number = match signal {
                KillSignal::Terminate => libc::SIGTERM,
                KillSignal::Kill => libc::SIGKILL,
            };
            // The Host starts in its own process group. Signalling the negative
            // group id includes terminal/MCP/plugin grandchildren that did not
            // escape into a new group; the direct child is reaped by `wait`.
            // SAFETY: kill(2) only signals processes owned by this user; the
            // exact child is still protected by the supervisor's exit watch.
            unsafe { libc::kill(-pid, number) };
        }
    }
    if signal == KillSignal::Kill {
        let _ = child.start_kill();
    }
}

#[cfg(unix)]
fn unknown_status() -> ExitStatus {
    use std::os::unix::process::ExitStatusExt;
    ExitStatus::from_raw(1 << 8)
}

/// Backend availability presented by the shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendState {
    Starting,
    Ready,
    Error { message: String },
}

/// One startable and stoppable backend child.
#[async_trait]
pub trait BackendHost: Send + Sync + 'static {
    async fn start(&self) -> Result<(), HostFailure>;
    async fn stop(&self) -> Result<(), StopError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendError {
    Closed,
    Cancelled,
    Failed(String),
}

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Closed => f.write_str("desktop backend is closed"),
            Self::Cancelled => f.write_str("desktop backend start was cancelled"),
            Self::Failed(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for BackendError {}

struct Attempt<H> {
    generation: Generation,
    cancelled: watch::Sender<bool>,
    host: Option<Arc<H>>,
    failure: Option<HostFailure>,
}

struct ControllerState<H> {
    current: BackendState,
    last: Option<Generation>,
    attempt: Option<Attempt<H>>,
    closed: bool,
}

type CreateHost<H> = Box<dyn Fn(Generation, FailureSink) -> H + Send + Sync>;
type Publish = Box<dyn Fn(&BackendState) + Send + Sync>;

/// Serializes retries; failures and events from stale generations are ignored,
/// and no child outlives `close`.
pub struct BackendController<H: BackendHost> {
    state: Mutex<ControllerState<H>>,
    starting: tokio::sync::Mutex<()>,
    create_host: CreateHost<H>,
    publish: Publish,
    this: Weak<Self>,
}

impl<H: BackendHost> BackendController<H> {
    pub fn new(
        create_host: impl Fn(Generation, FailureSink) -> H + Send + Sync + 'static,
        publish: impl Fn(&BackendState) + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new_cyclic(|this| Self {
            state: Mutex::new(ControllerState {
                current: BackendState::Starting,
                last: None,
                attempt: None,
                closed: false,
            }),
            starting: tokio::sync::Mutex::new(()),
            create_host: Box::new(create_host),
            publish: Box::new(publish),
            this: this.clone(),
        })
    }

    pub fn state(&self) -> BackendState {
        self.state.lock().unwrap().current.clone()
    }

    /// The child available to requests; absent during startup and teardown.
    pub fn host(&self) -> Option<(Generation, Arc<H>)> {
        let state = self.state.lock().unwrap();
        let attempt = state.attempt.as_ref()?;
        (!state.closed && !*attempt.cancelled.borrow() && state.current == BackendState::Ready)
            .then(|| attempt.host.clone().map(|host| (attempt.generation, host)))
            .flatten()
    }

    /// Prepare and start one child under a fresh generation. Concurrent callers
    /// are serialized; a caller arriving after success observes `Ready`.
    pub async fn start(
        &self,
        prepare: impl Future<Output = Result<(), HostFailure>>,
    ) -> Result<Generation, BackendError> {
        let _serial = self.starting.lock().await;
        let (generation, mut cancelled, previous) = {
            let mut state = self.state.lock().unwrap();
            if state.closed {
                return Err(BackendError::Closed);
            }
            if let (BackendState::Ready, Some(attempt)) = (&state.current, &state.attempt) {
                return Ok(attempt.generation);
            }
            let generation = state.last.map_or(Generation::FIRST, Generation::next);
            state.last = Some(generation);
            let (cancel, cancelled) = watch::channel(false);
            let previous = state.attempt.replace(Attempt {
                generation,
                cancelled: cancel,
                host: None,
                failure: None,
            });
            (
                generation,
                cancelled,
                previous.and_then(|previous| previous.host),
            )
        };
        if let Some(host) = previous {
            let _ = host.stop().await;
        }
        self.update(BackendState::Starting);
        let cancel = async move {
            let _ = cancelled.wait_for(|cancelled| *cancelled).await;
        };
        tokio::pin!(cancel);
        let outcome: Result<(), Option<HostFailure>> = async {
            tokio::select! {
                result = prepare => result.map_err(Some)?,
                () = &mut cancel => return Err(None),
            }
            let this = self.this.clone();
            let sink: FailureSink = Arc::new(move |generation, error| {
                if let Some(this) = this.upgrade() {
                    this.failed(generation, error);
                }
            });
            let host = Arc::new((self.create_host)(generation, sink));
            if !self.with_attempt(generation, |attempt| attempt.host = Some(host.clone())) {
                return Err(None);
            }
            tokio::select! {
                result = host.start() => result.map_err(Some),
                () = &mut cancel => Err(None),
            }
        }
        .await;
        let failure = match outcome {
            Ok(()) => {
                let mut state = self.state.lock().unwrap();
                let live = state.attempt.as_mut().filter(|attempt| {
                    attempt.generation == generation && !*attempt.cancelled.borrow()
                });
                match live.map(|attempt| attempt.failure.take()) {
                    Some(None) => {
                        drop(state);
                        self.update(BackendState::Ready);
                        return Ok(generation);
                    }
                    Some(Some(failure)) => Some(failure),
                    None => None,
                }
            }
            Err(failure) => failure,
        };
        let host = {
            let mut state = self.state.lock().unwrap();
            state
                .attempt
                .as_mut()
                .filter(|attempt| attempt.generation == generation)
                .and_then(|attempt| {
                    attempt.cancelled.send_replace(true);
                    attempt.host.clone()
                })
        };
        let cleanup = match host {
            Some(host) => host.stop().await.err(),
            None => None,
        };
        let Some(failure) = failure else {
            return Err(BackendError::Cancelled);
        };
        let message = match cleanup {
            Some(cleanup) => {
                format!("desktop backend startup and cleanup failed: {failure}; {cleanup}")
            }
            None => failure.to_string(),
        };
        self.update(BackendState::Error {
            message: message.clone(),
        });
        Err(BackendError::Failed(message))
    }

    /// Cancel pending startup and stop the child before allowing another start.
    pub async fn stop(&self) -> Result<(), StopError> {
        let attempt = {
            let mut state = self.state.lock().unwrap();
            let attempt = state.attempt.take();
            if let Some(attempt) = &attempt {
                attempt.cancelled.send_replace(true);
            }
            attempt
        };
        self.update(BackendState::Starting);
        let _serial = self.starting.lock().await;
        match attempt.and_then(|attempt| attempt.host) {
            Some(host) => host.stop().await,
            None => Ok(()),
        }
    }

    /// Permanently prevent startup and suppress further notifications.
    pub async fn close(&self) -> Result<(), StopError> {
        self.state.lock().unwrap().closed = true;
        self.stop().await
    }

    fn with_attempt(&self, generation: Generation, f: impl FnOnce(&mut Attempt<H>)) -> bool {
        let mut state = self.state.lock().unwrap();
        match state.attempt.as_mut() {
            Some(attempt) if attempt.generation == generation && !*attempt.cancelled.borrow() => {
                f(attempt);
                true
            }
            _ => false,
        }
    }

    fn failed(&self, generation: Generation, error: HostFailure) {
        let host =
            {
                let mut state = self.state.lock().unwrap();
                let ready = state.current == BackendState::Ready;
                let Some(attempt) = state.attempt.as_mut().filter(|attempt| {
                    attempt.generation == generation && !*attempt.cancelled.borrow()
                }) else {
                    tracing::debug!(%generation, %error, "ignoring stale backend failure");
                    return;
                };
                if !ready {
                    attempt.failure = Some(error);
                    return;
                }
                attempt.cancelled.send_replace(true);
                attempt.host.clone()
            };
        self.update(BackendState::Error {
            message: error.to_string(),
        });
        if let Some(host) = host {
            tokio::spawn(async move {
                if let Err(cleanup) = host.stop().await {
                    tracing::error!(%cleanup, "desktop backend failed and could not stop");
                }
            });
        }
    }

    fn update(&self, next: BackendState) {
        let mut state = self.state.lock().unwrap();
        if state.closed && next != BackendState::Starting {
            return;
        }
        if state.closed {
            return;
        }
        state.current = next.clone();
        drop(state);
        (self.publish)(&next);
    }
}

/// Lazily spawned [`HostProcess`] adapted to [`BackendHost`].
pub struct ProcessBackend {
    launch: HostLaunch,
    generation: Generation,
    on_failure: FailureSink,
    process: tokio::sync::OnceCell<HostProcess>,
}

impl ProcessBackend {
    pub fn new(launch: HostLaunch, generation: Generation, on_failure: FailureSink) -> Self {
        Self {
            launch,
            generation,
            on_failure,
            process: tokio::sync::OnceCell::new(),
        }
    }

    pub fn process(&self) -> Option<&HostProcess> {
        self.process.get()
    }
}

#[async_trait]
impl BackendHost for ProcessBackend {
    async fn start(&self) -> Result<(), HostFailure> {
        #[cfg(unix)]
        let process = self
            .process
            .get_or_try_init(|| async {
                HostProcess::spawn(&self.launch, self.generation, Some(self.on_failure.clone()))
            })
            .await?;
        #[cfg(not(unix))]
        let process: &HostProcess = return Err(HostFailure::Spawn(
            "the desktop control channel is not implemented on this platform".into(),
        ));
        process.ready().await.map(drop)
    }

    async fn stop(&self) -> Result<(), StopError> {
        match self.process.get() {
            Some(process) => process.stop(false).await,
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Fake {
        generation: Generation,
        sink: FailureSink,
        fail_start: bool,
        stops: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl BackendHost for Fake {
        async fn start(&self) -> Result<(), HostFailure> {
            if self.fail_start {
                return Err(HostFailure::Protocol("boom".into()));
            }
            Ok(())
        }
        async fn stop(&self) -> Result<(), StopError> {
            self.stops.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    type Harness = (
        Arc<BackendController<Fake>>,
        Arc<Mutex<Vec<BackendState>>>,
        Arc<AtomicUsize>,
        Arc<Mutex<Vec<(Generation, FailureSink)>>>,
    );

    fn controller(fail_first: bool) -> Harness {
        let published = Arc::new(Mutex::new(Vec::new()));
        let stops = Arc::new(AtomicUsize::new(0));
        let sinks = Arc::new(Mutex::new(Vec::new()));
        let (log, counter, captured) = (published.clone(), stops.clone(), sinks.clone());
        let controller = BackendController::new(
            move |generation, sink: FailureSink| {
                captured.lock().unwrap().push((generation, sink.clone()));
                Fake {
                    generation,
                    sink,
                    fail_start: fail_first && generation == Generation::FIRST,
                    stops: counter.clone(),
                }
            },
            move |state: &BackendState| log.lock().unwrap().push(state.clone()),
        );
        (controller, published, stops, sinks)
    }

    #[tokio::test]
    async fn failed_start_reports_error_and_retry_uses_a_new_generation() {
        let (controller, published, stops, _) = controller(true);
        let first = controller.start(async { Ok(()) }).await;
        assert_eq!(first, Err(BackendError::Failed("boom".into())));
        assert_eq!(stops.load(Ordering::SeqCst), 1);
        let second = controller.start(async { Ok(()) }).await.unwrap();
        assert_eq!(second, Generation::FIRST.next());
        assert_eq!(controller.state(), BackendState::Ready);
        assert_eq!(controller.host().unwrap().1.generation, second);
        assert_eq!(
            *published.lock().unwrap(),
            vec![
                BackendState::Starting,
                BackendState::Error {
                    message: "boom".into()
                },
                BackendState::Starting,
                BackendState::Ready,
            ]
        );
    }

    #[tokio::test]
    async fn stale_generation_failures_are_ignored_after_restart() {
        let (controller, _, stops, sinks) = controller(false);
        let first = controller.start(async { Ok(()) }).await.unwrap();
        controller.stop().await.unwrap();
        let second = controller.start(async { Ok(()) }).await.unwrap();
        let stale = sinks.lock().unwrap()[0].1.clone();
        stale(first, HostFailure::Protocol("late".into()));
        assert_eq!(controller.state(), BackendState::Ready);
        let live = controller.host().unwrap().1.sink.clone();
        live(second, HostFailure::Protocol("crashed".into()));
        assert_eq!(
            controller.state(),
            BackendState::Error {
                message: "crashed".into()
            }
        );
        assert!(controller.host().is_none());
        tokio::task::yield_now().await;
        assert_eq!(stops.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn closed_controllers_refuse_start_and_stay_silent() {
        let (controller, published, _, _) = controller(false);
        controller.start(async { Ok(()) }).await.unwrap();
        controller.close().await.unwrap();
        let count = published.lock().unwrap().len();
        assert_eq!(
            controller.start(async { Ok(()) }).await,
            Err(BackendError::Closed)
        );
        assert_eq!(published.lock().unwrap().len(), count);
    }

    #[tokio::test]
    async fn stop_cancels_a_pending_preparation() {
        let (controller, _, _, _) = controller(false);
        let (release, prepared) = oneshot::channel::<()>();
        let pending = {
            let controller = controller.clone();
            tokio::spawn(async move {
                controller
                    .start(async move {
                        let _ = prepared.await;
                        Ok(())
                    })
                    .await
            })
        };
        tokio::task::yield_now().await;
        let stopping = {
            let controller = controller.clone();
            tokio::spawn(async move { controller.stop().await })
        };
        tokio::task::yield_now().await;
        assert_eq!(pending.await.unwrap(), Err(BackendError::Cancelled));
        stopping.await.unwrap().unwrap();
        drop(release);
        assert!(controller.host().is_none());
    }
}
