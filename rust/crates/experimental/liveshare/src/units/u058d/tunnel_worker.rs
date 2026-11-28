//! Oracle-exact port of `packages/experimental/liveshare/src/host/tunnel-worker.ts`.
//!
//! Owner of the single tunnel worker process used by one host process. The worker is started
//! lazily; commands issued before readiness are queued. The process is supervised, not just
//! launched: a worker that exits is replaced on the shared reconnect schedule and every share the
//! owner registered is handed to the replacement, so a crash cannot leave a share offline that the
//! owner never stopped sharing.
//!
//! Native transport note: the TypeScript worker speaks JSON over a Node IPC channel while stdout
//! and stderr are piped to the worker's private log file. The native worker speaks newline-delimited
//! JSON — commands on its stdin, events on its stdout — while stderr is still piped to the log
//! file. Every supervision, token, replay, and restart discipline decision is the oracle's; only
//! the byte carrier of the command/event channel differs, because no Node runtime is involved.
//!
//! The oracle's single-threaded event order is preserved by driving every decision through one
//! actor task: owner commands, child stdout events, exit reports, and restart timers are one FIFO
//! sequence exactly as Node's event loop sequences them.

use std::{
    collections::HashMap,
    fs,
    io::Write as _,
    process::Stdio,
    sync::Arc,
    time::{Duration, Instant},
};

use dsh_experimental_liveshare_protocol::units::u083a::{
    TunnelRegistrationToken, TunnelShareSpec, TunnelWorkerCommand, TunnelWorkerEvent,
    parse_tunnel_worker_event,
};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::units::u049d::util::{
    INITIAL_RETRY_BACKOFF, RETRY_STABLE_MS, RetryBackoff, retry_backoff_next, retry_backoff_settled,
};

/// A native executable plus argv used to start the worker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TunnelProcessCommand {
    pub executable: String,
    pub args: Vec<String>,
}

/// Runtime options for one owner-side worker.
#[derive(Clone, Debug)]
pub struct TunnelWorkerOptions {
    pub command: TunnelProcessCommand,
}

/// Owner commands acquire their registration identity in the supervisor, not in host consumers.
#[derive(Clone, Debug, PartialEq)]
pub enum TunnelWorkerInput {
    AddShare {
        share: TunnelShareSpec,
    },
    RemoveShare {
        share_id: String,
    },
    ShareRpcResponse {
        token: String,
        id: u64,
        share_id: String,
        status: u16,
        body: Option<Value>,
    },
    Shutdown,
}

/// Transport settings the worker's own TLS and proxy handling reads from the environment.
const WORKER_TRANSPORT_ENV: [&str; 10] = [
    "NODE_EXTRA_CA_CERTS",
    "NODE_OPTIONS",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "no_proxy",
];

/// Select the worker's inherited transport settings.
fn worker_transport_env() -> Vec<(String, String)> {
    let mut forwarded = Vec::new();
    for name in WORKER_TRANSPORT_ENV {
        if let Ok(value) = std::env::var(name)
            && !value.is_empty()
        {
            forwarded.push((name.to_owned(), value));
        }
    }
    forwarded
}

/// Electron reads its Node mode from the environment; forward the host's own when it carries one.
fn worker_node_mode_env() -> Option<(String, String)> {
    std::env::var("ELECTRON_RUN_AS_NODE")
        .ok()
        .map(|mode| ("ELECTRON_RUN_AS_NODE".to_owned(), mode))
}

type Listener = Arc<dyn Fn(&TunnelWorkerEvent) + Send + Sync>;

enum ActorMsg {
    Start,
    Input(TunnelWorkerInput),
    AddListener(Listener),
    ChildLine(u64, String),
    ChildExited(u64, String),
    RestartTimer(u64),
    ShutdownTimeout(u64, ShutdownStage),
    Stop,
}

#[derive(Clone, Copy)]
enum ShutdownStage {
    Terminate,
    Kill,
}

struct Registration {
    spec: TunnelShareSpec,
    registration_token: TunnelRegistrationToken,
    version: Option<u64>,
    connected: bool,
}

/// One in-flight child process the actor owns.
struct ChildState {
    generation: u64,
    stdin: tokio::process::ChildStdin,
    pid: Option<u32>,
}

struct Actor {
    options: TunnelWorkerOptions,
    listeners: Vec<Listener>,
    queue: Vec<TunnelWorkerCommand>,
    requests: HashMap<String, TunnelWorkerEvent>,
    /// Shares the current process is expected to carry.
    shares: std::collections::HashSet<String>,
    /// Current add identity and latest committed Relay intent, retained across replacements.
    registrations: HashMap<String, Registration>,
    child: Option<ChildState>,
    /// The oracle's `child !== undefined`: true from the moment a start is attempted until its
    /// exit is decided, including a spawn that itself failed.
    child_expected: bool,
    ready: bool,
    stopping: bool,
    alive_since: Option<Instant>,
    backoff: RetryBackoff,
    restart_ticket: u64,
    restart_pending: bool,
    generation: u64,
    tx: mpsc::UnboundedSender<ActorMsg>,
}

impl Actor {
    async fn emit(&mut self, event: TunnelWorkerEvent) {
        if matches!(event, TunnelWorkerEvent::Ready) {
            self.ready = true;
            let queued: Vec<TunnelWorkerCommand> = self.queue.drain(..).collect();
            for command in queued {
                self.write_command(command).await;
            }
        }
        for listener in &self.listeners {
            listener(&event);
        }
    }

    /// Write one command to the worker's stdin. Awaiting inside the actor keeps the oracle's
    /// in-order delivery: commands reach the worker in exactly the decision order they were made.
    async fn write_command(&mut self, command: TunnelWorkerCommand) {
        let Some(child) = self.child.as_mut() else {
            return;
        };
        let Ok(mut serialized) = serde_json::to_string(&command) else {
            return;
        };
        serialized.push('\n');
        // A dead child's write failure is reported by its exit event, which is already wired.
        let _ = child.stdin.write_all(serialized.as_bytes()).await;
        let _ = child.stdin.flush().await;
    }

    /// Start the worker and its private log file.
    async fn start(&mut self) {
        if self.stopping || self.child.is_some() {
            return;
        }
        self.restart_pending = false;
        let log_dir = std::env::temp_dir().join(format!("liveshare-worker-{}", Uuid::new_v4()));
        let _ = fs::create_dir_all(&log_dir);
        let log_path = log_dir.join("tunnel.log");
        let log_file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path);
        #[cfg(unix)]
        if log_file.is_ok() {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&log_path, fs::Permissions::from_mode(0o600));
        }

        let mut command = tokio::process::Command::new(&self.options.command.executable);
        command
            .args(&self.options.command.args)
            .env("LIVESHARE_TUNNEL_MODE", "gateway")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some((name, value)) = worker_node_mode_env() {
            command.env(name, value);
        }
        for (name, value) in worker_transport_env() {
            command.env(name, value);
        }
        self.child_expected = true;
        let mut spawned = match command.spawn() {
            Ok(spawned) => spawned,
            Err(error) => {
                self.on_exit(format!("tunnel worker failed to spawn: {error}"))
                    .await;
                return;
            }
        };
        self.alive_since = Some(Instant::now());
        self.generation += 1;
        let generation = self.generation;
        let pid = spawned.id();
        let (Some(stdin), Some(stdout), Some(stderr)) = (
            spawned.stdin.take(),
            spawned.stdout.take(),
            spawned.stderr.take(),
        ) else {
            self.on_exit("tunnel worker stdio unavailable".to_owned())
                .await;
            return;
        };
        self.child = Some(ChildState {
            generation,
            stdin,
            pid,
        });
        // stderr is piped to the worker's private log file.
        if let Ok(mut log_file) = log_file {
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let _ = writeln!(log_file, "{line}");
                }
            });
        }
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if tx.send(ActorMsg::ChildLine(generation, line)).is_err() {
                    return;
                }
            }
        });
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let status = spawned.wait().await;
            let message = match status {
                Ok(status) => format!(
                    "tunnel worker exited code={} signal={}",
                    status
                        .code()
                        .map_or("null".to_owned(), |code| code.to_string()),
                    signal_of(&status)
                ),
                Err(error) => error.to_string(),
            };
            let _ = tx.send(ActorMsg::ChildExited(generation, message));
        });
    }

    async fn on_exit(&mut self, message: String) {
        if !self.child_expected {
            return;
        }
        self.child_expected = false;
        self.child = None;
        self.ready = false;
        if let Some(alive_since) = self.alive_since.take()
            && alive_since.elapsed() >= Duration::from_millis(RETRY_STABLE_MS)
        {
            self.backoff = retry_backoff_settled();
        }
        for registration in self.registrations.values_mut() {
            registration.connected = false;
            registration.version = None;
        }
        self.cancel_requests(None).await;
        if self.stopping {
            return;
        }
        self.queue.clear();
        let exits: Vec<(String, TunnelRegistrationToken)> = self
            .registrations
            .iter()
            .map(|(share_id, registration)| {
                (share_id.clone(), registration.registration_token.clone())
            })
            .collect();
        for (share_id, registration_token) in exits {
            self.emit(TunnelWorkerEvent::ShareError {
                registration_token,
                share_id,
                message: message.clone(),
            })
            .await;
        }
        // A worker carrying no share has nothing to repair, so it stays down until a command.
        if !self.registrations.is_empty() {
            self.schedule_restart();
        }
    }

    /// Replace the exited process after the scheduled delay, re-registering the owner's shares.
    fn schedule_restart(&mut self) {
        if self.stopping || self.child.is_some() || self.restart_pending {
            return;
        }
        let delay_ms = self.backoff.delay_ms;
        self.backoff = retry_backoff_next(self.backoff);
        eprintln!(
            "[liveshare] restarting tunnel worker delayMs={} attempt={} shares={}",
            delay_ms,
            self.backoff.attempt,
            self.registrations.len()
        );
        self.restart_ticket += 1;
        let ticket = self.restart_ticket;
        self.restart_pending = true;
        let tx = self.tx.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            let _ = tx.send(ActorMsg::RestartTimer(ticket));
        });
    }

    /// Hand every registered share to the process about to start, replacing any stale queued
    /// `add-share`: the registration set is the owner's current intent.
    fn replay_registrations(&mut self) {
        self.queue
            .retain(|command| !matches!(command, TunnelWorkerCommand::AddShare { .. }));
        for registration in self.registrations.values() {
            self.queue.push(TunnelWorkerCommand::AddShare {
                registration_token: registration.registration_token.clone(),
                share: registration.spec.clone(),
            });
        }
    }

    async fn cancel_requests(&mut self, share_id: Option<&str>) {
        let cancelled: Vec<TunnelWorkerEvent> = self
            .requests
            .values()
            .filter(|request| {
                share_id.is_none()
                    || matches!(
                        request,
                        TunnelWorkerEvent::ShareRpcRequest { share_id: request_share, .. }
                            if Some(request_share.as_str()) == share_id
                    )
            })
            .cloned()
            .collect();
        for request in &cancelled {
            if let TunnelWorkerEvent::ShareRpcRequest {
                registration_token,
                token,
                id,
                share_id: request_share,
                ..
            } = request
            {
                self.requests.remove(token);
                self.emit(TunnelWorkerEvent::ShareRpcCancel {
                    registration_token: registration_token.clone(),
                    token: token.clone(),
                    id: *id,
                    share_id: request_share.clone(),
                })
                .await;
            }
        }
    }

    /// Queue one command for the worker, starting it when necessary.
    async fn send(&mut self, input: TunnelWorkerInput) {
        if self.stopping {
            return;
        }
        if let TunnelWorkerInput::ShareRpcResponse {
            token,
            id,
            share_id,
            status,
            body,
        } = input
        {
            let Some(request) = self.requests.get(&token).cloned() else {
                return;
            };
            let TunnelWorkerEvent::ShareRpcRequest {
                registration_token,
                id: request_id,
                share_id: request_share_id,
                ..
            } = &request
            else {
                return;
            };
            let registration_matches = self
                .registrations
                .get(request_share_id)
                .is_some_and(|registration| registration.registration_token == *registration_token);
            if *request_id != id || *request_share_id != share_id || !registration_matches {
                return;
            }
            self.requests.remove(&token);
            if self.ready && self.child.is_some() {
                self.write_command(TunnelWorkerCommand::ShareRpcResponse {
                    registration_token: registration_token.clone(),
                    token,
                    share_id,
                    id,
                    status,
                    body,
                })
                .await;
            }
            return;
        }
        let command = match input {
            TunnelWorkerInput::AddShare { share } => {
                self.cancel_requests(Some(&share.share_id)).await;
                let registration_token = Uuid::new_v4().to_string();
                self.shares.insert(share.share_id.clone());
                self.registrations.insert(
                    share.share_id.clone(),
                    Registration {
                        spec: share.clone(),
                        registration_token: registration_token.clone(),
                        version: None,
                        connected: false,
                    },
                );
                TunnelWorkerCommand::AddShare {
                    registration_token,
                    share,
                }
            }
            TunnelWorkerInput::RemoveShare { share_id } => {
                self.cancel_requests(Some(&share_id)).await;
                self.shares.remove(&share_id);
                self.registrations.remove(&share_id);
                TunnelWorkerCommand::RemoveShare { share_id }
            }
            TunnelWorkerInput::Shutdown => TunnelWorkerCommand::Shutdown,
            TunnelWorkerInput::ShareRpcResponse { .. } => unreachable!("handled above"),
        };
        if self.child.is_none() {
            self.queue.push(command);
            // A scheduled replacement flushes the queue when it arrives. With none pending a
            // worker starts now.
            if !self.restart_pending {
                self.start().await;
            }
            return;
        }
        if self.ready {
            self.write_command(command).await;
        } else {
            self.queue.push(command);
        }
    }

    async fn on_message(&mut self, value: Value) {
        if self.stopping || self.child.is_none() {
            return;
        }
        let Some(event) = parse_tunnel_worker_event(&value) else {
            // An event this host does not read is otherwise indistinguishable from no event at all.
            let named = value
                .as_object()
                .and_then(|object| object.get("type"))
                .and_then(Value::as_str);
            eprintln!(
                "[liveshare] host dropped one worker event type={}",
                named.unwrap_or("unnamed")
            );
            return;
        };
        if !matches!(event, TunnelWorkerEvent::Ready) {
            let (share_id, registration_token) = event_registration(&event);
            let matches = self
                .registrations
                .get(share_id)
                .is_some_and(|registration| registration.registration_token == *registration_token);
            if !matches {
                return;
            }
        }
        match &event {
            TunnelWorkerEvent::ShareAccessState {
                share_id,
                version,
                access_mode,
                allowed_subject_ids,
                session_mode,
                allows_fork,
                expires_at,
                ..
            } => {
                let proceed = self
                    .registrations
                    .get(share_id)
                    .is_some_and(|registration| {
                        registration.connected
                            && registration.version.is_none_or(|held| held < *version)
                    });
                if !proceed {
                    return;
                }
                if let Some(registration) = self.registrations.get_mut(share_id) {
                    registration.spec.access_mode = *access_mode;
                    registration.spec.allowed_subject_ids = allowed_subject_ids.clone();
                    registration.spec.session_mode = Some(*session_mode);
                    // A Relay that states no switch states it off; the tier does not imply a fork.
                    registration.spec.allows_fork = Some(*allows_fork == Some(true));
                    if let Some(expires_at) = expires_at {
                        registration.spec.expires_at = Some(expires_at.clone());
                    }
                    registration.version = Some(*version);
                }
            }
            TunnelWorkerEvent::ShareRpcRequest { token, .. } => {
                self.requests.insert(token.clone(), event.clone());
            }
            TunnelWorkerEvent::ShareRpcCancel {
                token,
                share_id,
                id,
                registration_token,
            } => {
                let remove = self.requests.get(token).is_some_and(|request| {
                    matches!(
                        request,
                        TunnelWorkerEvent::ShareRpcRequest {
                            share_id: request_share,
                            id: request_id,
                            registration_token: request_token,
                            ..
                        } if request_share == share_id
                            && *request_id == *id
                            && request_token == registration_token
                    )
                });
                if remove {
                    self.requests.remove(token);
                }
            }
            TunnelWorkerEvent::ShareConnected { share_id, .. } => {
                self.shares.insert(share_id.clone());
                if let Some(registration) = self.registrations.get_mut(share_id) {
                    registration.connected = true;
                    registration.version = None;
                }
            }
            TunnelWorkerEvent::ShareError { share_id, .. } => {
                if let Some(registration) = self.registrations.get_mut(share_id) {
                    registration.connected = false;
                    registration.version = None;
                }
                // Socket loss invalidates authority but not the retained intent.
                self.shares.remove(share_id);
            }
            TunnelWorkerEvent::ShareClosed { share_id, .. } => {
                if let Some(registration) = self.registrations.get_mut(share_id) {
                    registration.connected = false;
                    registration.version = None;
                }
            }
            TunnelWorkerEvent::Ready => {}
        }
        self.emit(event).await;
    }
}

fn event_registration(event: &TunnelWorkerEvent) -> (&str, &TunnelRegistrationToken) {
    match event {
        TunnelWorkerEvent::Ready => unreachable!("ready events carry no registration"),
        TunnelWorkerEvent::ShareRpcRequest {
            share_id,
            registration_token,
            ..
        }
        | TunnelWorkerEvent::ShareRpcCancel {
            share_id,
            registration_token,
            ..
        }
        | TunnelWorkerEvent::ShareAccessState {
            share_id,
            registration_token,
            ..
        }
        | TunnelWorkerEvent::ShareConnected {
            share_id,
            registration_token,
            ..
        }
        | TunnelWorkerEvent::ShareError {
            share_id,
            registration_token,
            ..
        }
        | TunnelWorkerEvent::ShareClosed {
            share_id,
            registration_token,
            ..
        } => (share_id, registration_token),
    }
}

#[cfg(unix)]
fn signal_of(status: &std::process::ExitStatus) -> String {
    use std::os::unix::process::ExitStatusExt as _;
    status
        .signal()
        .map_or("null".to_owned(), |signal| signal.to_string())
}

#[cfg(not(unix))]
fn signal_of(_status: &std::process::ExitStatus) -> String {
    "null".to_owned()
}

/**
 * Own one long-lived tunnel process and multiplex all shares over its command channel.
 *
 * Constructing must happen inside a tokio runtime; the actor task is spawned immediately and every
 * public method is a message into its FIFO decision loop.
 */
pub struct TunnelWorker {
    tx: mpsc::UnboundedSender<ActorMsg>,
}

impl TunnelWorker {
    pub fn new(options: TunnelWorkerOptions) -> Arc<Self> {
        let (tx, mut rx) = mpsc::unbounded_channel::<ActorMsg>();
        let actor_tx = tx.clone();
        let worker = Arc::new(Self { tx });
        tokio::spawn(async move {
            let mut actor = Actor {
                options,
                listeners: Vec::new(),
                queue: Vec::new(),
                requests: HashMap::new(),
                shares: std::collections::HashSet::new(),
                registrations: HashMap::new(),
                child: None,
                child_expected: false,
                ready: false,
                stopping: false,
                alive_since: None,
                backoff: INITIAL_RETRY_BACKOFF,
                restart_ticket: 0,
                restart_pending: false,
                generation: 0,
                tx: actor_tx,
            };
            while let Some(message) = rx.recv().await {
                match message {
                    ActorMsg::Start => {
                        if !actor.stopping && actor.child.is_none() {
                            actor.restart_pending = false;
                            actor.start().await;
                        }
                    }
                    ActorMsg::Input(input) => actor.send(input).await,
                    ActorMsg::AddListener(listener) => actor.listeners.push(listener),
                    ActorMsg::ChildLine(generation, line) => {
                        // Empty lines are write-acknowledgement noise from the write path.
                        if line.is_empty() {
                            continue;
                        }
                        if actor
                            .child
                            .as_ref()
                            .is_none_or(|child| child.generation != generation)
                        {
                            continue;
                        }
                        if let Ok(value) = serde_json::from_str::<Value>(&line) {
                            actor.on_message(value).await;
                        }
                    }
                    ActorMsg::ChildExited(generation, message) => {
                        if actor
                            .child
                            .as_ref()
                            .is_some_and(|child| child.generation == generation)
                        {
                            actor.on_exit(message).await;
                        }
                    }
                    ActorMsg::RestartTimer(ticket) => {
                        if ticket != actor.restart_ticket {
                            continue;
                        }
                        actor.restart_pending = false;
                        if actor.stopping || actor.child.is_some() {
                            continue;
                        }
                        actor.replay_registrations();
                        actor.start().await;
                    }
                    ActorMsg::ShutdownTimeout(generation, stage) => {
                        let Some(child) = actor.child.as_ref() else {
                            continue;
                        };
                        if child.generation != generation {
                            continue;
                        }
                        if let Some(pid) = child.pid {
                            match stage {
                                ShutdownStage::Terminate => terminate_process(pid),
                                ShutdownStage::Kill => kill_process(pid),
                            }
                        }
                    }
                    ActorMsg::Stop => {
                        actor.stopping = true;
                        actor.cancel_requests(None).await;
                        actor.registrations.clear();
                        actor.queue.clear();
                        actor.restart_ticket += 1;
                        actor.restart_pending = false;
                        if let Some(child) = actor.child.as_ref() {
                            let generation = child.generation;
                            // Send shutdown, then escalate SIGTERM after one second, SIGKILL after two.
                            let shutdown = TunnelWorkerCommand::Shutdown;
                            actor.write_command(shutdown).await;
                            let tx = actor.tx.clone();
                            tokio::spawn(async move {
                                tokio::time::sleep(Duration::from_millis(1_000)).await;
                                let _ = tx.send(ActorMsg::ShutdownTimeout(
                                    generation,
                                    ShutdownStage::Terminate,
                                ));
                            });
                            let tx = actor.tx.clone();
                            tokio::spawn(async move {
                                tokio::time::sleep(Duration::from_millis(2_000)).await;
                                let _ = tx.send(ActorMsg::ShutdownTimeout(
                                    generation,
                                    ShutdownStage::Kill,
                                ));
                            });
                        }
                        actor.ready = false;
                        actor.alive_since = None;
                        actor.shares.clear();
                        // The actor keeps draining so late messages are harmless no-ops; stopping
                        // is already latched in every decision above.
                    }
                }
            }
        });
        worker
    }

    /// Subscribe to worker lifecycle events. Listeners fire on the actor's decision thread, in the
    /// oracle's event order.
    pub fn on_event(&self, listener: Listener) {
        let _ = self.tx.send(ActorMsg::AddListener(listener));
    }

    /// Start the worker and its private log file.
    pub fn start(&self) {
        let _ = self.tx.send(ActorMsg::Start);
    }

    /// Queue one command for the worker, starting it when necessary.
    pub fn send(&self, input: TunnelWorkerInput) {
        let _ = self.tx.send(ActorMsg::Input(input));
    }

    /// Stop accepting shares, cancel a pending restart, send shutdown, then kill a hung worker.
    pub async fn stop(&self) {
        let _ = self.tx.send(ActorMsg::Stop);
    }
}

#[cfg(unix)]
fn terminate_process(pid: u32) {
    // SAFETY: kill with SIGTERM on a child this process owns; no memory is shared.
    unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
}

#[cfg(unix)]
fn kill_process(pid: u32) {
    // SAFETY: kill with SIGKILL on a child this process owns; no memory is shared.
    unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
}

#[cfg(not(unix))]
fn terminate_process(_pid: u32) {}

#[cfg(not(unix))]
fn kill_process(_pid: u32) {}
