//! Owner tunnel supervision: worker registration settlement, forwarded viewer requests,
//! expiry timers, owed Relay removals, credential state, and Relay probes.
//!
//! The process/IPC owner itself is deliberately a narrow factory facade here because the native
//! worker is owned by another migration unit. This module implements the complete host-side
//! decision order and composes with any transport that accepts owner inputs and emits already
//! decoded protocol events. `ManualTunnelWorkerFactory` is included as a deterministic integration
//! test double; production composition must inject the real native worker factory.

use std::{
    collections::{HashMap, HashSet},
    fmt,
    future::Future,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use dsh_experimental_liveshare_protocol::units::u083a::{
    AccessMode as ProtocolAccessMode, IdentityActor, LiveshareOwnerPlatform, ShareRpcActor,
    TunnelShareSpec, TunnelWorkerEvent,
};
use serde_json::{Value, json};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::units::u049a::ViewerAnswer;
use crate::units::u049d::{
    ClaimOutcome, OwnerIdentityState, OwnerIdentityStatus, OwnerShare, PendingRelayRemoval,
    RelayConnectivityView, RelayPublishView, StoredOwnerCredential, TunnelWorkerInput, base64_url,
    normalize_relay_url, owner_credential_state, parse_viewer_request, pending_removal_next_wait,
    reported_owner_credential_expiry, save_owner_credential,
};

use super::fork_enforcement::{BoxFuture, CancelSignal};

/// Longest wait one timer may take; a deadline beyond it is waited for in steps.
pub const MAX_EXPIRY_TIMER_MS: i64 = i32::MAX as i64;
/// How long one stopped share's Relay deletion waits before the first retry.
pub const PENDING_REMOVAL_RETRY_MS: u64 = 30_000;
/// Longest wait between two deletion attempts.
pub const PENDING_REMOVAL_MAX_WAIT_MS: u64 = 30 * 60_000;

/// Node/process executable and argv used to start the owner gateway worker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TunnelProcessCommand {
    pub executable: String,
    pub args: Vec<String>,
}

fn file_url_to_path(url: &reqwest::Url) -> Option<PathBuf> {
    url.to_file_path().ok()
}

fn sibling_file_url(module_url: &str, relative: &str) -> Option<PathBuf> {
    let base = reqwest::Url::parse(module_url).ok()?;
    let resolved = base.join(relative).ok()?;
    file_url_to_path(&resolved)
}

/// Resolve the gateway worker entry beside the running host module. The native executable is a
/// facade parameter in production composition; this helper preserves the TypeScript path rules:
/// source `src/host/*.ts` launches `src/owner-gateway/cli.ts`, while a built `lib/index.js`
/// launches the sibling `lib/owner-gateway/cli.js`.
pub fn gateway_worker_command_with_executable(
    module_url: &str,
    executable: impl Into<String>,
) -> TunnelProcessCommand {
    let executable = executable.into();
    if module_url.ends_with(".ts") {
        return TunnelProcessCommand {
            executable,
            args: vec![
                "--import".to_owned(),
                "tsx/esm".to_owned(),
                sibling_file_url(module_url, "../owner-gateway/cli.ts")
                    .map(|path| path.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "../owner-gateway/cli.ts".to_owned()),
            ],
        };
    }
    TunnelProcessCommand {
        executable,
        args: vec![
            sibling_file_url(module_url, "./owner-gateway/cli.js")
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_else(|| "./owner-gateway/cli.js".to_owned()),
        ],
    }
}

/// Resolve the worker command using the current native executable as the launcher. Composition
/// that still runs the compatibility TypeScript worker should call
/// [`gateway_worker_command_with_executable`] with its Node executable.
pub fn gateway_worker_command(module_url: &str) -> TunnelProcessCommand {
    let executable = std::env::current_exe()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "dsh".to_owned());
    gateway_worker_command_with_executable(module_url, executable)
}

fn tunnel_command() -> TunnelProcessCommand {
    // The source location of this Rust module is not the TypeScript module URL. Production
    // composition injects the command together with the native worker factory; the relative form
    // is only a deterministic fallback for tests.
    gateway_worker_command("file:///liveshare/lib/index.js")
}

/// Events emitted by the worker transport. The transport owns process restart and registration
/// token fencing; this host module owns registration settlement and viewer forwarding.
pub type WorkerEventSink = Arc<dyn Fn(TunnelWorkerEvent) + Send + Sync>;

/// Worker lifecycle facade consumed by tunnel supervision.
#[async_trait]
pub trait TunnelWorkerTransport: Send + Sync {
    fn start(&self);
    fn send(&self, command: TunnelWorkerInput);
    async fn stop(&self);
}

/// Factory the real worker owner implements. A new worker is created lazily on the first send.
pub trait TunnelWorkerFactory: Send + Sync {
    fn create(
        &self,
        command: TunnelProcessCommand,
        on_event: WorkerEventSink,
    ) -> Arc<dyn TunnelWorkerTransport>;
}

/// Deterministic worker double for integration tests of this host module.
pub struct ManualTunnelWorker {
    pub started: AtomicBool,
    pub stopped: AtomicBool,
    pub sent: Mutex<Vec<TunnelWorkerInput>>,
    on_event: Mutex<Option<WorkerEventSink>>,
}

impl ManualTunnelWorker {
    fn new(on_event: WorkerEventSink) -> Self {
        Self {
            started: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
            sent: Mutex::new(Vec::new()),
            on_event: Mutex::new(Some(on_event)),
        }
    }

    pub fn emit(&self, event: TunnelWorkerEvent) {
        if let Some(sink) = self.on_event.lock().ok().and_then(|sink| sink.clone()) {
            sink(event);
        }
    }

    pub fn sent_commands(&self) -> Vec<TunnelWorkerInput> {
        self.sent
            .lock()
            .map(|sent| sent.clone())
            .unwrap_or_default()
    }
}

#[async_trait]
impl TunnelWorkerTransport for ManualTunnelWorker {
    fn start(&self) {
        self.started.store(true, Ordering::SeqCst);
    }

    fn send(&self, command: TunnelWorkerInput) {
        if let Ok(mut sent) = self.sent.lock() {
            sent.push(command);
        }
    }

    async fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
    }
}

/// Factory for [`ManualTunnelWorker`], mirroring the TypeScript unit-test fake worker.
#[derive(Default)]
pub struct ManualTunnelWorkerFactory {
    pub workers: Mutex<Vec<Arc<ManualTunnelWorker>>>,
}

impl ManualTunnelWorkerFactory {
    pub fn latest(&self) -> Option<Arc<ManualTunnelWorker>> {
        self.workers
            .lock()
            .ok()
            .and_then(|workers| workers.last().cloned())
    }
}

impl TunnelWorkerFactory for ManualTunnelWorkerFactory {
    fn create(
        &self,
        _command: TunnelProcessCommand,
        on_event: WorkerEventSink,
    ) -> Arc<dyn TunnelWorkerTransport> {
        let worker = Arc::new(ManualTunnelWorker::new(on_event));
        if let Ok(mut workers) = self.workers.lock() {
            workers.push(worker.clone());
        }
        worker
    }
}

/// One HTTP exchange the host asks its Relay transport to perform.
#[derive(Clone, Debug)]
pub struct RelayHttpRequest {
    pub url: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub timeout: Option<Duration>,
    pub redirect_manual: bool,
}

/// Relay response independent of any one HTTP stack.
#[derive(Clone, Debug)]
pub struct RelayHttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

impl RelayHttpResponse {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn json(&self) -> Option<Value> {
        serde_json::from_slice(&self.body).ok()
    }
}

/// Transport failure with the JavaScript-style cause field the owner diagnosis preserves.
#[derive(Clone, Debug)]
pub struct RelayTransportError {
    pub message: String,
    pub code: Option<String>,
    pub cause: Option<Box<RelayTransportError>>,
}

impl RelayTransportError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: None,
            cause: None,
        }
    }

    pub fn coded(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: Some(code.into()),
            cause: None,
        }
    }
}

impl fmt::Display for RelayTransportError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

/// Relay HTTP abstraction. Tests inject exact responses; production uses [`ReqwestRelayTransport`].
#[async_trait]
pub trait RelayTransport: Send + Sync {
    async fn send(
        &self,
        request: RelayHttpRequest,
    ) -> Result<RelayHttpResponse, RelayTransportError>;
}

/// Production Relay transport backed by reqwest.
pub struct ReqwestRelayTransport {
    client: reqwest::Client,
}

impl Default for ReqwestRelayTransport {
    fn default() -> Self {
        Self {
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .unwrap_or_else(|_| reqwest::Client::new()),
        }
    }
}

#[async_trait]
impl RelayTransport for ReqwestRelayTransport {
    async fn send(
        &self,
        request: RelayHttpRequest,
    ) -> Result<RelayHttpResponse, RelayTransportError> {
        let method = request
            .method
            .parse::<reqwest::Method>()
            .map_err(|error| RelayTransportError::new(error.to_string()))?;
        let mut builder = self.client.request(method, &request.url);
        for (name, value) in &request.headers {
            builder = builder.header(name, value);
        }
        let send = builder.send();
        let response = match request.timeout {
            Some(timeout) => match tokio::time::timeout(timeout, send).await {
                Ok(response) => {
                    response.map_err(|error| RelayTransportError::new(error.to_string()))?
                }
                Err(_) => return Err(RelayTransportError::new("timeout")),
            },
            None => send
                .await
                .map_err(|error| RelayTransportError::new(error.to_string()))?,
        };
        let status = response.status().as_u16();
        let body = response
            .bytes()
            .await
            .map_err(|error| RelayTransportError::new(error.to_string()))?
            .to_vec();
        Ok(RelayHttpResponse { status, body })
    }
}

/// Viewer reader facade. Cancellation is a signal, not a response substitute: an answer that
/// finishes after cancellation is dropped by the supervisor exactly as in the TypeScript host.
#[async_trait]
pub trait ViewerReadService: Send + Sync {
    async fn answer(
        &self,
        share_id: &str,
        request: crate::units::u049d::ViewerRequest,
        actor: ShareRpcActor,
        cancellation: CancelSignal,
    ) -> Result<ViewerAnswer, String>;
    fn close_share(&self, share_id: &str);
}

/// Relay authority facade consumed by the host. Implementations own ACL state and effect fan-out.
pub trait RelayAuthorityHost: Send + Sync {
    fn apply_relay_access(&self, share_id: &str, event: TunnelWorkerEvent);
    fn forget_relay_access(&self, share_id: &str);
    fn invalidate_relay_access(&self, share_id: &str);
}

/// Session handle the optional host session lookup returns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionHandle {
    pub id: String,
}

pub trait SessionLookup: Send + Sync {
    fn get(&self, session_id: &str) -> Option<SessionHandle>;
}

pub trait SessionTitleLookup: Send + Sync {
    fn title(&self, session: &SessionHandle) -> Option<String>;
}

/// Optional host services used by title reconciliation. Absence leaves every recorded title.
pub trait HostServiceContext: Send + Sync {
    fn sessions(&self) -> Option<Arc<dyn SessionLookup>> {
        None
    }
    fn session_title(&self) -> Option<Arc<dyn SessionTitleLookup>> {
        None
    }
}

/// Context with no optional title services.
pub struct EmptyHostServiceContext;

impl HostServiceContext for EmptyHostServiceContext {}

pub type ViewerReadProvider = Arc<dyn Fn() -> Arc<dyn ViewerReadService> + Send + Sync>;
pub type UnitCallback = Arc<dyn Fn() + Send + Sync>;
pub type ShareCallback = Arc<dyn Fn(&str) + Send + Sync>;
pub type ShareViewerCallback = Arc<dyn Fn(&str, Option<ShareRpcActor>) + Send + Sync>;
pub type DisposedCallback = Arc<dyn Fn() -> bool + Send + Sync>;
pub type StoredCredentialCallback = Arc<dyn Fn() -> Option<StoredOwnerCredential> + Send + Sync>;
pub type SetCredentialCallback = Arc<dyn Fn(StoredOwnerCredential) + Send + Sync>;
pub type AsyncPersistCallback =
    Arc<dyn Fn() -> BoxFuture<'static, Result<(), String>> + Send + Sync>;

/// Persist-callback constructor.
pub fn async_persist_callback<F, Fut>(callback: F) -> AsyncPersistCallback
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<(), String>> + Send + 'static,
{
    Arc::new(move || Box::pin(callback()))
}

/// Owner identity fields every registration carries.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OwnerContextRow {
    pub owner_provider_id: Option<String>,
    pub owner_tenant_id: Option<String>,
}

/// Owner state, credential, callbacks, and worker channels one host's supervision reads.
#[derive(Clone)]
pub struct TunnelSupervisionDeps {
    pub ctx: Arc<dyn HostServiceContext>,
    pub relay_fetch: Option<Arc<dyn RelayTransport>>,
    pub worker_factory: Option<Arc<dyn TunnelWorkerFactory>>,
    pub worker_command: Option<TunnelProcessCommand>,
    pub owner_shares: Arc<Mutex<HashMap<String, OwnerShare>>>,
    pub pending_removals: Arc<Mutex<HashMap<String, PendingRelayRemoval>>>,
    pub instance_id: String,
    pub allowed_subject_ids: Vec<String>,
    pub owner_context: OwnerContextRow,
    pub owner_identity: Option<IdentityActor>,
    pub relay: Arc<dyn RelayAuthorityHost>,
    pub viewer_read: ViewerReadProvider,
    pub access_changed: UnitCallback,
    pub cancel_share_turn: ShareCallback,
    pub reconcile_source_access: ShareCallback,
    pub cancel_child_turns: ShareViewerCallback,
    pub disposed: DisposedCallback,
    pub owner_credential_file: PathBuf,
    pub stored_credential: StoredCredentialCallback,
    pub set_stored_credential: SetCredentialCallback,
    pub persist_owner_state: AsyncPersistCallback,
}

/// Registration settlement returned to a publishing operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShareSettlement {
    pub ok: bool,
    pub error: Option<String>,
}

/// Per-Relay facts learned by probes and claims.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RelayFacts {
    pub supports_credentials: Option<bool>,
    pub claim: Option<ClaimOutcome>,
}

/// Extra renewal or claim facts included in an owner identity status.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OwnerIdentityStatusExtra {
    pub renewed: Option<bool>,
    pub claim: Option<ClaimOutcome>,
}

struct PendingRegistration {
    settlement: Arc<Mutex<Option<oneshot::Sender<ShareSettlement>>>>,
    timer: JoinHandle<()>,
}

#[derive(Clone)]
struct ForwardedControl {
    generation: u64,
    cancellation: CancelSignal,
}

struct SupervisionInner {
    deps: TunnelSupervisionDeps,
    worker: Mutex<Option<Arc<dyn TunnelWorkerTransport>>>,
    pending: Mutex<HashMap<String, PendingRegistration>>,
    forwarded_requests: Mutex<HashMap<String, ForwardedControl>>,
    forwarded_tasks: Mutex<Vec<JoinHandle<()>>>,
    expiry_timers: Mutex<HashMap<String, tokio::task::AbortHandle>>,
    pending_removal_timer: Mutex<Option<tokio::task::AbortHandle>>,
    pending_removal_attempt: Mutex<u32>,
    relay_facts: Mutex<HashMap<String, RelayFacts>>,
    next_forwarded_generation: AtomicU64,
    dsh_version: Option<String>,
}

fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.filter(|value| !value.is_empty())
}

/// Version of this owner bundle. In a native artifact the Cargo package version is the version
/// the process can report without asking the host.
pub fn bundle_version() -> Option<String> {
    let version = env!("CARGO_PKG_VERSION");
    (!version.is_empty()).then(|| version.to_owned())
}

/// Map one runtime platform onto the wire enum. Accepted input uses Node's platform spellings
/// (`darwin`, `win32`, `linux`) because this is a wire-compatibility function.
pub fn owner_platform(platform: &str) -> Option<LiveshareOwnerPlatform> {
    match platform {
        "darwin" => Some(LiveshareOwnerPlatform::Macos),
        "win32" => Some(LiveshareOwnerPlatform::Windows),
        "linux" => Some(LiveshareOwnerPlatform::Linux),
        _ => None,
    }
}

/// Platform this native process reports, or none outside the wire enum.
pub fn current_owner_platform() -> Option<LiveshareOwnerPlatform> {
    match std::env::consts::OS {
        "macos" => Some(LiveshareOwnerPlatform::Macos),
        "windows" => Some(LiveshareOwnerPlatform::Windows),
        "linux" => Some(LiveshareOwnerPlatform::Linux),
        _ => None,
    }
}

/// Title one share should adopt after reading its Session.
pub fn refreshed_share_title(recorded: &str, current: &Value) -> Option<String> {
    current
        .as_str()
        .filter(|current| !current.is_empty() && *current != recorded)
        .map(str::to_owned)
}

/// Trimmed subject label used when a credential carries no display name.
pub fn identity_subject_label(subject_id: &str) -> String {
    let trimmed = subject_id.trim();
    let tail = trimmed.rsplit(':').next().unwrap_or(trimmed);
    if tail.is_empty() { trimmed } else { tail }.to_owned()
}

/// Render a failed Relay request as the owner-facing diagnosis.
pub fn describe_transport_failure(error: &RelayTransportError) -> String {
    let cause = error.cause.as_deref().unwrap_or(error);
    match &cause.code {
        Some(code) => format!("{}: {}", code, cause.message),
        None => cause.message.clone(),
    }
}

fn normalized_relay(relay: &str) -> String {
    normalize_relay_url(relay).unwrap_or_else(|_| relay.trim_end_matches('/').to_owned())
}

fn relay_url(path_owner: &str, suffix: &str) -> String {
    format!("{}{}", path_owner.trim_end_matches('/'), suffix)
}

fn protocol_access_mode(mode: crate::units::u049d::AccessMode) -> ProtocolAccessMode {
    match mode.stored() {
        crate::units::u049d::AccessMode::Open => ProtocolAccessMode::Open,
        crate::units::u049d::AccessMode::Selected | crate::units::u049d::AccessMode::Approval => {
            ProtocolAccessMode::Selected
        }
    }
}

fn facts_for(inner: &SupervisionInner, relay: &str) -> RelayFacts {
    let normalized = normalized_relay(relay);
    inner
        .relay_facts
        .lock()
        .ok()
        .and_then(|facts| facts.get(&normalized).cloned())
        .unwrap_or_default()
}

fn mutate_facts(inner: &SupervisionInner, relay: &str, mutate: impl FnOnce(&mut RelayFacts)) {
    let normalized = normalized_relay(relay);
    if let Ok(mut facts) = inner.relay_facts.lock() {
        mutate(facts.entry(normalized).or_default());
    }
}

fn settle(inner: &Arc<SupervisionInner>, event: TunnelWorkerEvent) {
    match &event {
        TunnelWorkerEvent::ShareAccessState { share_id, .. } => {
            inner.deps.relay.apply_relay_access(share_id, event.clone());
            return;
        }
        TunnelWorkerEvent::ShareRpcCancel { token, .. } => {
            if let Some(control) = inner
                .forwarded_requests
                .lock()
                .ok()
                .and_then(|requests| requests.get(token).cloned())
            {
                control.cancellation.cancel();
            }
            return;
        }
        TunnelWorkerEvent::ShareRpcRequest {
            token,
            id,
            share_id,
            body,
            actor,
            ..
        } => {
            let Some(request) = parse_viewer_request(body) else {
                send_inner(
                    inner,
                    TunnelWorkerInput::ShareRpcResponse {
                        token: token.clone(),
                        share_id: share_id.clone(),
                        id: *id,
                        status: 400,
                        body: Some(json!({ "error": "invalid viewer request" })),
                    },
                );
                return;
            };
            let generation = inner
                .next_forwarded_generation
                .fetch_add(1, Ordering::SeqCst);
            let control = ForwardedControl {
                generation,
                cancellation: CancelSignal::default(),
            };
            if let Ok(mut requests) = inner.forwarded_requests.lock() {
                // Replacement semantics match the JS Map: the older controller remains independently
                // cancellation-scoped, while this token now names the replacement.
                requests.insert(token.clone(), control.clone());
            }
            let reader = (inner.deps.viewer_read)();
            let cancellation = control.cancellation.clone();
            let share = share_id.clone();
            let request_actor = actor.clone();
            let token_text = token.clone();
            let id_value = *id;
            let inner_arc = inner.clone();
            let task = tokio::spawn(async move {
                let result = reader
                    .answer(&share, request, request_actor, cancellation.clone())
                    .await;
                if cancellation.is_cancelled() {
                    finish_forwarded(&inner_arc, &token_text, generation).await;
                    return;
                }
                match result {
                    Ok(answer) => {
                        send_inner(
                            &inner_arc,
                            TunnelWorkerInput::ShareRpcResponse {
                                token: token_text.clone(),
                                share_id: share.clone(),
                                id: id_value,
                                status: answer.status,
                                body: Some(answer.body),
                            },
                        );
                    }
                    Err(error) => {
                        eprintln!("[liveshare] viewer read failed share={}: {}", share, error);
                        send_inner(
                            &inner_arc,
                            TunnelWorkerInput::ShareRpcResponse {
                                token: token_text.clone(),
                                share_id: share.clone(),
                                id: id_value,
                                status: 500,
                                body: Some(json!({ "error": "viewer-read-failed" })),
                            },
                        );
                    }
                }
                finish_forwarded(&inner_arc, &token_text, generation).await;
            });
            if let Ok(mut tasks) = inner.forwarded_tasks.lock() {
                tasks.push(task);
            }
            return;
        }
        TunnelWorkerEvent::ShareConnected { share_id, .. } => {
            inner.deps.relay.forget_relay_access(share_id);
            if let Ok(mut shares) = inner.deps.owner_shares.lock() {
                if let Some(share) = shares.get_mut(share_id) {
                    share.online = true;
                }
            }
            let flush_inner = inner.clone();
            tokio::spawn(async move {
                flush_pending_removal_and_rearm(&flush_inner).await;
            });
        }
        TunnelWorkerEvent::ShareError {
            share_id, message, ..
        } => {
            inner.deps.relay.invalidate_relay_access(share_id);
            if let Ok(mut shares) = inner.deps.owner_shares.lock() {
                if let Some(share) = shares.get_mut(share_id) {
                    share.online = false;
                }
            }
            eprintln!(
                "[liveshare] share offline share={} reason={}",
                share_id, message
            );
        }
        TunnelWorkerEvent::ShareClosed { share_id, .. } => {
            inner.deps.relay.invalidate_relay_access(share_id);
            if let Ok(mut shares) = inner.deps.owner_shares.lock() {
                if let Some(share) = shares.get_mut(share_id) {
                    share.online = false;
                }
            }
            return;
        }
        TunnelWorkerEvent::Ready => return,
    }

    let (share_id, settlement) = match &event {
        TunnelWorkerEvent::ShareConnected { share_id, .. } => (
            share_id.clone(),
            ShareSettlement {
                ok: true,
                error: None,
            },
        ),
        TunnelWorkerEvent::ShareError {
            share_id, message, ..
        } => (
            share_id.clone(),
            ShareSettlement {
                ok: false,
                error: (!message.is_empty()).then(|| message.clone()),
            },
        ),
        _ => return,
    };
    let pending = inner
        .pending
        .lock()
        .ok()
        .and_then(|mut pending| pending.remove(&share_id));
    if let Some(pending) = pending {
        pending.timer.abort();
        if let Some(sender) = pending
            .settlement
            .lock()
            .ok()
            .and_then(|mut settlement| settlement.take())
        {
            let _ = sender.send(settlement);
        }
    }
}

async fn finish_forwarded(inner: &Arc<SupervisionInner>, token: &str, generation: u64) {
    if let Ok(mut requests) = inner.forwarded_requests.lock() {
        if requests
            .get(token)
            .is_some_and(|control| control.generation == generation)
        {
            requests.remove(token);
        }
    }
}

fn send_inner(inner: &Arc<SupervisionInner>, command: TunnelWorkerInput) {
    if matches!(command, TunnelWorkerInput::RemoveShare { .. }) {
        if let TunnelWorkerInput::RemoveShare { share_id } = &command {
            inner.deps.relay.invalidate_relay_access(share_id);
        }
    }
    ensure_worker(inner).send(command);
}

fn ensure_worker(inner: &Arc<SupervisionInner>) -> Arc<dyn TunnelWorkerTransport> {
    if let Some(worker) = inner.worker.lock().ok().and_then(|worker| worker.clone()) {
        return worker;
    }
    let factory = inner
        .deps
        .worker_factory
        .clone()
        .unwrap_or_else(|| panic!("liveshare: native tunnel worker factory is not integrated"));
    let event_inner = inner.clone();
    let sink: WorkerEventSink = Arc::new(move |event| settle(&event_inner, event));
    let worker = factory.create(
        inner
            .deps
            .worker_command
            .clone()
            .unwrap_or_else(tunnel_command),
        sink,
    );
    worker.start();
    if let Ok(mut held) = inner.worker.lock() {
        *held = Some(worker.clone());
    }
    worker
}

/// Worker lifecycle, registration replay, credential state, and timers for one owner host.
#[derive(Clone)]
pub struct TunnelSupervision {
    inner: Arc<SupervisionInner>,
}

fn parse_deadline(expires_at: Option<&str>) -> Option<i64> {
    DateTime::parse_from_rfc3339(expires_at?)
        .ok()
        .map(|time| time.timestamp_millis())
}

fn spawn_share_expiry_task(
    inner: Arc<SupervisionInner>,
    share_id: String,
    session_ids: Vec<String>,
    deadline: i64,
) -> JoinHandle<()> {
    tokio::spawn(share_expiry_task(inner, share_id, session_ids, deadline))
}

async fn share_expiry_task(
    inner: Arc<SupervisionInner>,
    share_id: String,
    initial_session_ids: Vec<String>,
    initial_deadline: i64,
) {
    let delay = initial_deadline
        .saturating_sub(now_ms())
        .clamp(0, MAX_EXPIRY_TIMER_MS);
    tokio::time::sleep(Duration::from_millis(delay.max(0) as u64)).await;
    if let Ok(mut timers) = inner.expiry_timers.lock() {
        timers.remove(&share_id);
    }
    let current = inner
        .deps
        .owner_shares
        .lock()
        .ok()
        .and_then(|shares| shares.get(&share_id).cloned());
    let current_deadline = current
        .as_ref()
        .and_then(|share| parse_deadline(share.expires_at.as_deref()));
    if let Some(next_deadline) = current_deadline.filter(|deadline| *deadline > now_ms()) {
        // JavaScript re-arms a deadline beyond one timeout range as a fresh timer, so the
        // replacement is independently clearable and disposable. A loop inside this task would
        // be invisible to `clearShareExpiry` after the first segment.
        let next = spawn_share_expiry_task(
            inner.clone(),
            share_id.clone(),
            initial_session_ids.clone(),
            next_deadline,
        );
        if let Ok(mut timers) = inner.expiry_timers.lock() {
            timers.insert(share_id.clone(), next.abort_handle());
        }
        return;
    }
    (inner.deps.cancel_share_turn)(&share_id);
    (inner.deps.cancel_child_turns)(&share_id, None);
    (inner.deps.viewer_read)().close_share(&share_id);
    let session_ids = current
        .as_ref()
        .map(|share| share.session_ids.clone())
        .unwrap_or_else(|| initial_session_ids.clone());
    for session_id in session_ids {
        (inner.deps.reconcile_source_access)(&session_id);
    }
    (inner.deps.access_changed)();
}

fn arm_pending_retry(inner: &Arc<SupervisionInner>) {
    if let Ok(mut timer) = inner.pending_removal_timer.lock() {
        if let Some(timer) = timer.take() {
            timer.abort();
        }
    }
    let empty = inner
        .deps
        .pending_removals
        .lock()
        .ok()
        .is_none_or(|pending| pending.is_empty());
    if empty || (inner.deps.disposed)() {
        return;
    }
    let attempt = {
        let mut attempt = inner.pending_removal_attempt.lock().unwrap();
        let current = (*attempt).max(1);
        *attempt = current.saturating_add(1);
        current
    };
    let wait = pending_removal_next_wait(attempt).min(PENDING_REMOVAL_MAX_WAIT_MS);
    let flush_inner = inner.clone();
    let task = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(wait)).await;
        if let Ok(mut timer) = flush_inner.pending_removal_timer.lock() {
            *timer = None;
        }
        flush_pending_removals(&flush_inner).await;
    });
    if let Ok(mut timer) = inner.pending_removal_timer.lock() {
        *timer = Some(task.abort_handle());
    }
}

async fn delete_relay_row_inner(
    inner: &SupervisionInner,
    relay: &str,
    share_id: &str,
    gateway_token: &str,
) -> bool {
    let transport = inner
        .deps
        .relay_fetch
        .clone()
        .unwrap_or_else(|| Arc::new(ReqwestRelayTransport::default()));
    let mut url = match reqwest::Url::parse(&relay_url(relay, "/__liveshare/share")) {
        Ok(url) => url,
        Err(_) => return false,
    };
    url.query_pairs_mut().append_pair("shareId", share_id);
    let request = RelayHttpRequest {
        url: url.to_string(),
        method: "DELETE".to_owned(),
        headers: vec![(
            "authorization".to_owned(),
            format!("Bearer {}", gateway_token),
        )],
        timeout: Some(Duration::from_millis(5_000)),
        redirect_manual: true,
    };
    match transport.send(request).await {
        Ok(response) => response.ok() || response.status == 404,
        Err(_) => false,
    }
}

async fn flush_pending_removals(inner: &SupervisionInner) {
    let entries: Vec<PendingRelayRemoval> = inner
        .deps
        .pending_removals
        .lock()
        .map(|pending| pending.values().cloned().collect())
        .unwrap_or_default();
    if entries.is_empty() {
        return;
    }
    let mut delivered = false;
    for entry in entries {
        if delete_relay_row_inner(inner, &entry.relay, &entry.share_id, &entry.gateway_token).await
        {
            if let Ok(mut pending) = inner.deps.pending_removals.lock() {
                pending.remove(&entry.share_id);
            }
            delivered = true;
        }
    }
    if delivered {
        if let Ok(mut attempt) = inner.pending_removal_attempt.lock() {
            *attempt = 1;
        }
        let _ = (inner.deps.persist_owner_state)().await;
    }
    // Timer re-arming requires an Arc; public method `flush_pending_removals` calls the helper
    // below after this shared core.
}

async fn flush_pending_removal_and_rearm(inner: &Arc<SupervisionInner>) {
    flush_pending_removals(inner).await;
    arm_pending_retry(inner);
}

fn credential_for_relay(relay: &str, credential: Option<&StoredOwnerCredential>) -> Option<String> {
    let normalized = normalized_relay(relay);
    (owner_credential_state(credential, &normalized, now_ms()) == OwnerIdentityState::Verified)
        .then(|| credential.map(|credential| credential.credential.clone()))
        .flatten()
}

fn claimable_credential_for_relay(deps: &TunnelSupervisionDeps, relay: &str) -> Option<String> {
    let normalized = normalized_relay(relay);
    let credential = (deps.stored_credential)()?;
    (credential.relay == normalized).then_some(credential.credential)
}

fn registrable_credential_for_relay(
    relay: &str,
    credential: Option<&StoredOwnerCredential>,
) -> Option<String> {
    let normalized = normalized_relay(relay);
    credential
        .filter(|credential| credential.relay == normalized)
        .map(|credential| credential.credential.clone())
}

fn adopt_reported_credential_horizon(
    deps: &TunnelSupervisionDeps,
    relay: &str,
    presented: &str,
    reported: &Value,
) {
    let Some(expires_at) = reported_owner_credential_expiry(reported) else {
        return;
    };
    let Some(current) = (deps.stored_credential)() else {
        return;
    };
    if current.relay != normalized_relay(relay) || current.credential != presented {
        return;
    }
    if current.expires_at.as_deref() == Some(expires_at.as_str()) {
        return;
    }
    let committed = StoredOwnerCredential {
        expires_at: Some(expires_at),
        ..current
    };
    if save_owner_credential(&deps.owner_credential_file, &committed).is_err() {
        return;
    }
    (deps.set_stored_credential)(committed);
}

/// Build the worker supervisor for one owner host.
pub fn create_tunnel_supervision(deps: TunnelSupervisionDeps) -> TunnelSupervision {
    let inner = Arc::new(SupervisionInner {
        deps,
        worker: Mutex::new(None),
        pending: Mutex::new(HashMap::new()),
        forwarded_requests: Mutex::new(HashMap::new()),
        forwarded_tasks: Mutex::new(Vec::new()),
        expiry_timers: Mutex::new(HashMap::new()),
        pending_removal_timer: Mutex::new(None),
        pending_removal_attempt: Mutex::new(1),
        relay_facts: Mutex::new(HashMap::new()),
        next_forwarded_generation: AtomicU64::new(1),
        dsh_version: bundle_version(),
    });
    TunnelSupervision { inner }
}

impl TunnelSupervision {
    /// Send one command to the gateway worker, starting it when it is not running.
    pub fn send(&self, command: TunnelWorkerInput) {
        send_inner(&self.inner, command);
    }

    /// Wait for one registration to settle.
    ///
    /// This is deliberately not an `async fn`: the oracle's `waitForShare` registers its waiter
    /// synchronously before the returned promise exists. Rust `async fn` would defer registration
    /// until first poll and could miss a worker event sent immediately afterwards.
    pub fn wait_for_share(
        &self,
        share_id: &str,
        timeout_ms: u64,
    ) -> impl Future<Output = ShareSettlement> + Send + 'static {
        let inner = self.inner.clone();
        let key = share_id.to_owned();
        let (sender, receiver) = oneshot::channel();
        let settlement = Arc::new(Mutex::new(Some(sender)));
        let timer_settlement = settlement.clone();
        let timer_inner = inner.clone();
        let timer_key = key.clone();
        let timer = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(timeout_ms)).await;
            // The oracle's timeout callback deletes by name without checking which waiter currently
            // owns it. Preserve that duplicate-waiter behavior rather than inventing a generation.
            if let Ok(mut pending) = timer_inner.pending.lock() {
                pending.remove(&timer_key);
            }
            if let Some(sender) = timer_settlement
                .lock()
                .ok()
                .and_then(|mut settlement| settlement.take())
            {
                let _ = sender.send(ShareSettlement {
                    ok: false,
                    error: Some("gateway-timeout".to_owned()),
                });
            }
        });
        if let Ok(mut pending) = inner.pending.lock() {
            pending.insert(key.clone(), PendingRegistration { settlement, timer });
        }
        async move {
            match receiver.await {
                Ok(settlement) => settlement,
                Err(_) => ShareSettlement {
                    ok: false,
                    error: Some("host disposed".to_owned()),
                },
            }
        }
    }

    /// Build the worker's registration for one owner share.
    pub fn share_spec(
        &self,
        share: &OwnerShare,
        credential: Option<&StoredOwnerCredential>,
    ) -> TunnelShareSpec {
        let owner_credential = registrable_credential_for_relay(&share.relay, credential);
        let mut allowed_subject_ids = Vec::new();
        let mut seen = HashSet::new();
        for subject in self
            .inner
            .deps
            .allowed_subject_ids
            .iter()
            .chain(share.allowed_subject_ids.iter())
        {
            if seen.insert(subject.clone()) {
                allowed_subject_ids.push(subject.clone());
            }
        }
        TunnelShareSpec {
            connection: Default::default(),
            share_id: share.share_id.clone(),
            session_id: share.primary_session_id().to_owned(),
            session_title: share.session_title.clone(),
            access_mode: protocol_access_mode(share.access_mode),
            relay: share.relay.clone(),
            gateway_token: share.gateway_token.clone(),
            owner_provider_id: self.inner.deps.owner_context.owner_provider_id.clone(),
            owner_tenant_id: self.inner.deps.owner_context.owner_tenant_id.clone(),
            owner_display_name: self.reader_facing_owner_name(&share.relay, credential),
            dsh_version: self.inner.dsh_version.clone(),
            platform: current_owner_platform(),
            owner_instance_id: Some(self.inner.deps.instance_id.clone()),
            allows_fork: Some(share.allows_fork),
            session_mode: Some(share.session_mode),
            owner_credential,
            allowed_subject_ids,
            expires_at: share.expires_at.clone(),
        }
    }

    fn reader_facing_owner_name(
        &self,
        relay: &str,
        credential: Option<&StoredOwnerCredential>,
    ) -> String {
        let status =
            self.owner_identity_status(relay, &OwnerIdentityStatusExtra::default(), credential);
        if let Some(display_name) = non_empty(status.display_name.as_deref()) {
            return display_name.to_owned();
        }
        if let Some(subject_id) = non_empty(status.subject_id.as_deref()) {
            return identity_subject_label(subject_id);
        }
        reqwest::Url::parse(relay)
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned))
            .unwrap_or_else(|| relay.to_owned())
    }

    /// Arm the cancellation that stops a share's running turn the moment the share expires.
    pub fn schedule_share_expiry(&self, share: &OwnerShare) {
        self.clear_share_expiry(&share.share_id);
        let Some(deadline) = parse_deadline(share.expires_at.as_deref()) else {
            return;
        };
        let task = spawn_share_expiry_task(
            self.inner.clone(),
            share.share_id.clone(),
            share.session_ids.clone(),
            deadline,
        );
        if let Ok(mut timers) = self.inner.expiry_timers.lock() {
            timers.insert(share.share_id.clone(), task.abort_handle());
        }
    }

    /// Disarm the deadline of a share that is no longer published.
    pub fn clear_share_expiry(&self, share_id: &str) {
        if let Ok(mut timers) = self.inner.expiry_timers.lock() {
            if let Some(timer) = timers.remove(share_id) {
                timer.abort();
            }
        }
    }

    /// Delete the Relay rows this host still owes.
    pub async fn flush_pending_removals(&self) {
        flush_pending_removal_and_rearm(&self.inner).await;
    }

    /// Arm the next attempt for the rows still owed, or disarm when none are left.
    pub fn arm_pending_removal_retry(&self) {
        arm_pending_retry(&self.inner);
    }

    /// Delete one share's row from the Relay that carries it.
    pub async fn delete_relay_row(&self, relay: &str, share_id: &str, gateway_token: &str) -> bool {
        delete_relay_row_inner(&self.inner, relay, share_id, gateway_token).await
    }

    /// Refresh every share's recorded title from the Session's own title fold.
    pub async fn reconcile_share_titles(&self) {
        let (Some(sessions), Some(titles)) = (
            self.inner.deps.ctx.sessions(),
            self.inner.deps.ctx.session_title(),
        ) else {
            return;
        };
        let shares: Vec<OwnerShare> = self
            .inner
            .deps
            .owner_shares
            .lock()
            .map(|shares| shares.values().cloned().collect())
            .unwrap_or_default();
        for share in shares {
            let Some(session) = sessions.get(share.primary_session_id()) else {
                continue;
            };
            let Some(title) = titles
                .title(&session)
                .filter(|title| !title.is_empty() && title != &share.session_title)
            else {
                continue;
            };
            let mut next = share.clone();
            next.session_title = title;
            next.revision += 1;
            if let Ok(mut shares) = self.inner.deps.owner_shares.lock() {
                shares.insert(next.share_id.clone(), next.clone());
            }
            self.send(TunnelWorkerInput::RemoveShare {
                share_id: next.share_id.clone(),
            });
            let credential = (self.inner.deps.stored_credential)();
            let spec = self.share_spec(&next, credential.as_ref());
            self.send(TunnelWorkerInput::AddShare { share: spec });
            let _ = (self.inner.deps.persist_owner_state)().await;
        }
    }

    /// Per-Relay facts this host has learned.
    ///
    /// Rust cannot safely expose JavaScript's mutable-object return. Callers that used to assign
    /// `factsFor(relay).supportsCredentials` or `.claim` use the explicit mutation methods below;
    /// reads remain keyed by the same normalized Relay address.
    pub fn facts_for(&self, relay: &str) -> RelayFacts {
        facts_for(&self.inner, relay)
    }

    /// Record or clear the credential-support fact for one Relay address.
    pub fn set_supports_credentials(&self, relay: &str, supported: Option<bool>) {
        mutate_facts(&self.inner, relay, |facts| {
            facts.supports_credentials = supported;
        });
    }

    /// Record or clear the latest owner-claim outcome for one Relay address.
    pub fn set_claim_outcome(&self, relay: &str, claim: Option<ClaimOutcome>) {
        mutate_facts(&self.inner, relay, |facts| {
            facts.claim = claim;
        });
    }

    /// Ask the Relay whether it binds owner identity, and what horizon it grants the credential held.
    pub async fn probe_relay_credential_support(&self, relay: &str) {
        let normalized = normalized_relay(relay);
        let presented = self.claimable_credential_for_relay(&normalized);
        let transport = self
            .inner
            .deps
            .relay_fetch
            .clone()
            .unwrap_or_else(|| Arc::new(ReqwestRelayTransport::default()));
        let headers = presented
            .as_ref()
            .map(|credential| {
                vec![(
                    "x-liveshare-owner-credential".to_owned(),
                    credential.clone(),
                )]
            })
            .unwrap_or_default();
        let response = transport
            .send(RelayHttpRequest {
                url: relay_url(&normalized, "/__liveshare/owner-credential"),
                method: "GET".to_owned(),
                headers,
                timeout: Some(Duration::from_millis(5_000)),
                redirect_manual: true,
            })
            .await;
        if (self.inner.deps.disposed)() {
            return;
        }
        let Ok(response) = response else {
            return;
        };
        if !response.ok() {
            mutate_facts(&self.inner, &normalized, |facts| {
                facts.supports_credentials = Some(false);
            });
            return;
        }
        // A malformed JSON answer is a failed probe, not evidence that the Relay is unsupported:
        // the fetch/json rejection leaves the per-Relay fact unknown exactly as in the oracle.
        let Some(body) = response.json() else {
            return;
        };
        if (self.inner.deps.disposed)() {
            return;
        }
        mutate_facts(&self.inner, &normalized, |facts| {
            facts.supports_credentials = Some(body.get("supported") == Some(&Value::Bool(true)));
        });
        if let Some(presented) = presented {
            if let Some(reported) = body.get("ownerCredentialExpiresAt") {
                adopt_reported_credential_horizon(
                    &self.inner.deps,
                    &normalized,
                    &presented,
                    reported,
                );
            }
        }
    }

    /// Bind this host's existing shares to its verified identity.
    pub async fn claim_owned_shares(&self, relay: &str, credential: Option<&str>) -> ClaimOutcome {
        let mut outcome = ClaimOutcome::default();
        let Some(credential) = credential else {
            return outcome;
        };
        if (self.inner.deps.disposed)() {
            return outcome;
        }
        let normalized = normalized_relay(relay);
        let shares: Vec<OwnerShare> = self
            .inner
            .deps
            .owner_shares
            .lock()
            .map(|shares| shares.values().cloned().collect())
            .unwrap_or_default();
        let transport = self
            .inner
            .deps
            .relay_fetch
            .clone()
            .unwrap_or_else(|| Arc::new(ReqwestRelayTransport::default()));
        for share in shares {
            if (self.inner.deps.disposed)() {
                break;
            }
            if normalized_relay(&share.relay) != normalized {
                continue;
            }
            let mut url =
                match reqwest::Url::parse(&relay_url(&share.relay, "/__liveshare/share/claim")) {
                    Ok(url) => url,
                    Err(_) => continue,
                };
            url.query_pairs_mut()
                .append_pair("shareId", &share.share_id);
            let Ok(response) = transport
                .send(RelayHttpRequest {
                    url: url.to_string(),
                    method: "POST".to_owned(),
                    headers: vec![
                        (
                            "authorization".to_owned(),
                            format!("Bearer {}", share.gateway_token),
                        ),
                        (
                            "x-liveshare-owner-credential".to_owned(),
                            credential.to_owned(),
                        ),
                    ],
                    timeout: None,
                    redirect_manual: true,
                })
                .await
            else {
                continue;
            };
            if !response.ok() {
                continue;
            }
            let Some(body) = response.json() else {
                continue;
            };
            if let Some(reported) = body.get("ownerCredentialExpiresAt") {
                adopt_reported_credential_horizon(
                    &self.inner.deps,
                    &normalized,
                    credential,
                    reported,
                );
            }
            if body.get("claimed") == Some(&Value::Bool(true)) {
                outcome.claimed += 1;
            } else {
                outcome.skipped += 1;
            }
        }
        outcome
    }

    /// Credential currently usable for one Relay address.
    pub fn credential_for_relay(
        &self,
        relay: &str,
        credential: Option<&StoredOwnerCredential>,
    ) -> Option<String> {
        credential_for_relay(relay, credential)
    }

    /// Credential stored for one Relay address, whether or not locally unexpired.
    pub fn claimable_credential_for_relay(&self, relay: &str) -> Option<String> {
        claimable_credential_for_relay(&self.inner.deps, relay)
    }

    /// Register this host's shares for one Relay address again when they are not connected.
    pub fn reregister_offline_shares(&self, relay: &str, credential: &StoredOwnerCredential) {
        let normalized = normalized_relay(relay);
        let shares: Vec<OwnerShare> = self
            .inner
            .deps
            .owner_shares
            .lock()
            .map(|shares| shares.values().cloned().collect())
            .unwrap_or_default();
        for share in shares {
            if (self.inner.deps.disposed)() || share.relay != normalized || share.online {
                continue;
            }
            let spec = self.share_spec(&share, Some(credential));
            self.send(TunnelWorkerInput::AddShare { share: spec });
        }
    }

    /// Check that one Relay answers at all.
    pub async fn probe_relay_connectivity(&self, relay: &str) -> RelayConnectivityView {
        let transport = self
            .inner
            .deps
            .relay_fetch
            .clone()
            .unwrap_or_else(|| Arc::new(ReqwestRelayTransport::default()));
        let answer = transport
            .send(RelayHttpRequest {
                url: relay.to_owned(),
                method: "GET".to_owned(),
                headers: Vec::new(),
                timeout: Some(Duration::from_millis(5_000)),
                redirect_manual: true,
            })
            .await;
        match answer {
            Ok(_) => RelayConnectivityView {
                ok: true,
                http_reachable: true,
                blocking: false,
                error: None,
            },
            Err(error) => RelayConnectivityView {
                ok: false,
                http_reachable: false,
                blocking: true,
                error: Some(format!("{}: {}", relay, describe_transport_failure(&error))),
            },
        }
    }

    async fn probe_registration(&self, mut share: TunnelShareSpec) -> ShareSettlement {
        let random = uuid::Uuid::new_v4();
        let share_id = format!("test-{}", base64_url(&random.as_bytes()[..6]));
        share.share_id = share_id.clone();
        let result = self.wait_for_share(&share_id, 12_000);
        self.send(TunnelWorkerInput::AddShare { share });
        let settled = result.await;
        self.send(TunnelWorkerInput::RemoveShare { share_id });
        settled
    }

    /// Register one throwaway share to check whether this host may publish.
    pub async fn probe_relay_publish(
        &self,
        relay: &str,
        share: TunnelShareSpec,
    ) -> RelayPublishView {
        let settled = self.probe_registration(share).await;
        if settled.ok {
            return RelayPublishView {
                ok: true,
                blocking: false,
                error: None,
            };
        }
        let refusal = settled
            .error
            .as_deref()
            .and_then(crate::units::u049d::relay_refusal_status);
        let Some(status) = refusal else {
            return RelayPublishView {
                ok: false,
                blocking: false,
                error: settled.error.map(|error| format!("{}: {}", relay, error)),
            };
        };
        let error = if status == 401 || status == 403 {
            format!(
                "{}: this address did not accept this host's owner credential (relay refused registration status={})",
                relay, status
            )
        } else {
            format!(
                "{}: the Relay refused this registration (relay refused registration status={})",
                relay, status
            )
        };
        RelayPublishView {
            ok: false,
            blocking: true,
            error: Some(error),
        }
    }

    /// Owner identity state for one Relay address, without exposing the credential itself.
    pub fn owner_identity_status(
        &self,
        relay: &str,
        extra: &OwnerIdentityStatusExtra,
        credential: Option<&StoredOwnerCredential>,
    ) -> OwnerIdentityStatus {
        let normalized = normalized_relay(relay);
        let facts = facts_for(&self.inner, &normalized);
        let state = if facts.supports_credentials == Some(false) {
            OwnerIdentityState::RelayUnsupported
        } else {
            owner_credential_state(credential, &normalized, now_ms())
        };
        let bound = credential.filter(|credential| credential.relay == normalized);
        OwnerIdentityStatus {
            state,
            relay: normalized,
            display_name: bound.and_then(|credential| credential.display_name.clone()),
            subject_id: bound.and_then(|credential| credential.subject_id.clone()),
            avatar_url: bound.and_then(|credential| credential.avatar_url.clone()),
            expires_at: bound.and_then(|credential| credential.expires_at.clone()),
            renewed: extra.renewed,
            claim: extra.claim.clone().or(facts.claim),
        }
    }

    /// Stop the worker and release every timer and pending registration this module holds.
    pub async fn dispose(&self, close_viewer: impl FnOnce()) {
        if let Ok(requests) = self.inner.forwarded_requests.lock() {
            for control in requests.values() {
                control.cancellation.cancel();
            }
        }
        if let Ok(mut timer) = self.inner.pending_removal_timer.lock() {
            if let Some(timer) = timer.take() {
                timer.abort();
            }
        }
        close_viewer();
        if let Ok(mut timers) = self.inner.expiry_timers.lock() {
            for (_, timer) in timers.drain() {
                timer.abort();
            }
        }
        let pending: Vec<PendingRegistration> = self
            .inner
            .pending
            .lock()
            .map(|mut pending| pending.drain().map(|(_, entry)| entry).collect())
            .unwrap_or_default();
        for entry in pending {
            entry.timer.abort();
            if let Some(sender) = entry
                .settlement
                .lock()
                .ok()
                .and_then(|mut settlement| settlement.take())
            {
                let _ = sender.send(ShareSettlement {
                    ok: false,
                    error: Some("host disposed".to_owned()),
                });
            }
        }
        let worker = self
            .inner
            .worker
            .lock()
            .ok()
            .and_then(|mut worker| worker.take());
        if let Some(worker) = worker {
            worker.stop().await;
        }
        let tasks: Vec<JoinHandle<()>> = self
            .inner
            .forwarded_tasks
            .lock()
            .map(|mut tasks| tasks.drain(..).collect())
            .unwrap_or_default();
        for task in tasks {
            let _ = task.await;
        }
        if let Ok(mut requests) = self.inner.forwarded_requests.lock() {
            requests.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::VecDeque;
    use std::sync::atomic::AtomicUsize;

    const RELAY: &str = "https://relay.example.test/liveshare";

    fn actor() -> ShareRpcActor {
        ShareRpcActor {
            provider_id: "p".to_owned(),
            tenant_id: "t".to_owned(),
            subject_id: "alice".to_owned(),
            display_name: None,
            credential: None,
        }
    }

    fn share(share_id: &str) -> OwnerShare {
        OwnerShare {
            share_id: share_id.to_owned(),
            session_ids: vec!["session-1".to_owned()],
            session_title: "Session".to_owned(),
            access_mode: crate::units::u049d::AccessMode::Open,
            link: format!("{RELAY}/?shareId={share_id}"),
            relay: RELAY.to_owned(),
            gateway_token: "gateway-token".to_owned(),
            allowed_subject_ids: Vec::new(),
            access: None,
            revision: 1,
            created_at: "2026-01-01T00:00:00Z".to_owned(),
            expires_at: None,
            allows_fork: false,
            session_mode: crate::units::u049d::ViewerSessionMode::View,
            viewer_plugins: None,
            viewer_plugin_access: None,
            online: false,
        }
    }

    fn spec(share_id: &str) -> TunnelShareSpec {
        TunnelShareSpec {
            connection: Default::default(),
            share_id: share_id.to_owned(),
            session_id: "session-1".to_owned(),
            session_title: "Session".to_owned(),
            access_mode: ProtocolAccessMode::Open,
            relay: RELAY.to_owned(),
            gateway_token: "gateway-token".to_owned(),
            owner_provider_id: None,
            owner_tenant_id: None,
            owner_display_name: "Owner".to_owned(),
            dsh_version: None,
            platform: None,
            owner_instance_id: None,
            allows_fork: Some(false),
            session_mode: Some(crate::units::u049d::ViewerSessionMode::View),
            owner_credential: None,
            allowed_subject_ids: Vec::new(),
            expires_at: None,
        }
    }

    struct TestViewer {
        failures: Mutex<VecDeque<String>>,
        closed: Mutex<Vec<String>>,
        started: AtomicUsize,
        pause_next: AtomicBool,
        release: tokio::sync::Notify,
    }

    impl Default for TestViewer {
        fn default() -> Self {
            Self {
                failures: Mutex::new(VecDeque::new()),
                closed: Mutex::new(Vec::new()),
                started: AtomicUsize::new(0),
                pause_next: AtomicBool::new(false),
                release: tokio::sync::Notify::new(),
            }
        }
    }

    #[async_trait]
    impl ViewerReadService for TestViewer {
        async fn answer(
            &self,
            _share_id: &str,
            _request: crate::units::u049d::ViewerRequest,
            _actor: ShareRpcActor,
            cancellation: CancelSignal,
        ) -> Result<ViewerAnswer, String> {
            self.started.fetch_add(1, Ordering::SeqCst);
            if self.pause_next.swap(false, Ordering::SeqCst) {
                self.release.notified().await;
            }
            if cancellation.is_cancelled() {
                return Err("cancelled".to_owned());
            }
            if let Some(error) = self.failures.lock().unwrap().pop_front() {
                return Err(error);
            }
            Ok(ViewerAnswer {
                status: 200,
                body: json!({ "ok": true }),
            })
        }

        fn close_share(&self, share_id: &str) {
            self.closed.lock().unwrap().push(share_id.to_owned());
        }
    }

    #[derive(Default)]
    struct TestRelayAuthority {
        applied: Mutex<Vec<String>>,
        forgotten: Mutex<Vec<String>>,
        invalidated: Mutex<Vec<String>>,
    }

    impl RelayAuthorityHost for TestRelayAuthority {
        fn apply_relay_access(&self, share_id: &str, _event: TunnelWorkerEvent) {
            self.applied.lock().unwrap().push(share_id.to_owned());
        }
        fn forget_relay_access(&self, share_id: &str) {
            self.forgotten.lock().unwrap().push(share_id.to_owned());
        }
        fn invalidate_relay_access(&self, share_id: &str) {
            self.invalidated.lock().unwrap().push(share_id.to_owned());
        }
    }

    struct FakeRelayTransport {
        responses: Mutex<VecDeque<Result<RelayHttpResponse, RelayTransportError>>>,
        requests: Mutex<Vec<RelayHttpRequest>>,
    }

    impl FakeRelayTransport {
        fn push(&self, status: u16, body: Value) {
            self.responses
                .lock()
                .unwrap()
                .push_back(Ok(RelayHttpResponse {
                    status,
                    body: serde_json::to_vec(&body).unwrap(),
                }));
        }
        fn push_empty(&self, status: u16) {
            self.responses
                .lock()
                .unwrap()
                .push_back(Ok(RelayHttpResponse {
                    status,
                    body: Vec::new(),
                }));
        }
    }

    #[async_trait]
    impl RelayTransport for FakeRelayTransport {
        async fn send(
            &self,
            request: RelayHttpRequest,
        ) -> Result<RelayHttpResponse, RelayTransportError> {
            self.requests.lock().unwrap().push(request);
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or(Ok(RelayHttpResponse {
                    status: 200,
                    body: Vec::new(),
                }))
        }
    }

    struct TestSessions {
        sessions: Mutex<HashMap<String, SessionHandle>>,
    }

    impl SessionLookup for TestSessions {
        fn get(&self, session_id: &str) -> Option<SessionHandle> {
            self.sessions.lock().unwrap().get(session_id).cloned()
        }
    }

    struct TestTitles {
        title: Mutex<Option<String>>,
    }

    impl SessionTitleLookup for TestTitles {
        fn title(&self, _session: &SessionHandle) -> Option<String> {
            self.title.lock().unwrap().clone()
        }
    }

    struct TestHostContext {
        sessions: Arc<TestSessions>,
        titles: Arc<TestTitles>,
    }

    impl HostServiceContext for TestHostContext {
        fn sessions(&self) -> Option<Arc<dyn SessionLookup>> {
            Some(self.sessions.clone())
        }
        fn session_title(&self) -> Option<Arc<dyn SessionTitleLookup>> {
            Some(self.titles.clone())
        }
    }

    struct TestHarness {
        supervision: TunnelSupervision,
        worker_factory: Arc<ManualTunnelWorkerFactory>,
        host_context: Arc<TestHostContext>,
        owner_shares: Arc<Mutex<HashMap<String, OwnerShare>>>,
        pending_removals: Arc<Mutex<HashMap<String, PendingRelayRemoval>>>,
        relay_authority: Arc<TestRelayAuthority>,
        viewer: Arc<TestViewer>,
        transport: Arc<FakeRelayTransport>,
        cancel_share_turns: Arc<Mutex<Vec<String>>>,
        cancel_child_turns: Arc<Mutex<Vec<String>>>,
        reconciled: Arc<Mutex<Vec<String>>>,
        access_changed: Arc<AtomicUsize>,
        persisted: Arc<AtomicUsize>,
        credential: Arc<Mutex<Option<StoredOwnerCredential>>>,
    }

    fn harness(
        shares: Vec<OwnerShare>,
        pending: Vec<PendingRelayRemoval>,
        credential: Option<StoredOwnerCredential>,
    ) -> TestHarness {
        let owner_shares = Arc::new(Mutex::new(
            shares
                .into_iter()
                .map(|share| (share.share_id.clone(), share))
                .collect::<HashMap<_, _>>(),
        ));
        let pending_removals = Arc::new(Mutex::new(
            pending
                .into_iter()
                .map(|entry| (entry.share_id.clone(), entry))
                .collect::<HashMap<_, _>>(),
        ));
        let relay_authority = Arc::new(TestRelayAuthority::default());
        let viewer = Arc::new(TestViewer::default());
        let transport = Arc::new(FakeRelayTransport {
            responses: Mutex::new(VecDeque::new()),
            requests: Mutex::new(Vec::new()),
        });
        let worker_factory = Arc::new(ManualTunnelWorkerFactory::default());
        let cancel_share_turns = Arc::new(Mutex::new(Vec::<String>::new()));
        let cancel_child_turns = Arc::new(Mutex::new(Vec::<String>::new()));
        let reconciled = Arc::new(Mutex::new(Vec::<String>::new()));
        let access_changed = Arc::new(AtomicUsize::new(0));
        let persisted = Arc::new(AtomicUsize::new(0));
        let credential_state = Arc::new(Mutex::new(credential));
        let disposed = Arc::new(AtomicBool::new(false));

        let relay_lookup: Arc<dyn Fn() -> Option<StoredOwnerCredential> + Send + Sync> = {
            let credential_state = credential_state.clone();
            Arc::new(move || credential_state.lock().unwrap().clone())
        };
        let relay_set: Arc<dyn Fn(StoredOwnerCredential) + Send + Sync> = {
            let credential_state = credential_state.clone();
            Arc::new(move |credential| *credential_state.lock().unwrap() = Some(credential))
        };
        let cancel_share_turns_cb = cancel_share_turns.clone();
        let cancel_child_turns_cb = cancel_child_turns.clone();
        let reconciled_cb = reconciled.clone();
        let access_changed_cb = access_changed.clone();
        let persisted_cb = persisted.clone();
        let disposed_cb = disposed.clone();
        let viewer_provider = viewer.clone();
        let credential_file = std::env::temp_dir()
            .join(format!("liveshare-u065b-{}", uuid::Uuid::new_v4()))
            .join("owner-credential.json");
        let host_context = Arc::new(TestHostContext {
            sessions: Arc::new(TestSessions {
                sessions: Mutex::new(HashMap::new()),
            }),
            titles: Arc::new(TestTitles {
                title: Mutex::new(None),
            }),
        });
        let supervision = create_tunnel_supervision(TunnelSupervisionDeps {
            ctx: host_context.clone(),
            relay_fetch: Some(transport.clone()),
            worker_factory: Some(worker_factory.clone()),
            worker_command: None,
            owner_shares: owner_shares.clone(),
            pending_removals: pending_removals.clone(),
            instance_id: "instance-1".to_owned(),
            allowed_subject_ids: vec!["deployment".to_owned()],
            owner_context: OwnerContextRow {
                owner_provider_id: Some("owner-p".to_owned()),
                owner_tenant_id: Some("owner-t".to_owned()),
            },
            owner_identity: None,
            relay: relay_authority.clone(),
            viewer_read: Arc::new(move || viewer_provider.clone()),
            access_changed: Arc::new(move || {
                access_changed_cb.fetch_add(1, Ordering::SeqCst);
            }),
            cancel_share_turn: Arc::new(move |share_id| {
                cancel_share_turns_cb
                    .lock()
                    .unwrap()
                    .push(share_id.to_owned());
            }),
            reconcile_source_access: Arc::new(move |session_id| {
                reconciled_cb.lock().unwrap().push(session_id.to_owned());
            }),
            cancel_child_turns: Arc::new(move |share_id, _viewer| {
                cancel_child_turns_cb
                    .lock()
                    .unwrap()
                    .push(share_id.to_owned());
            }),
            disposed: Arc::new(move || disposed_cb.load(Ordering::SeqCst)),
            owner_credential_file: credential_file,
            stored_credential: relay_lookup,
            set_stored_credential: relay_set,
            persist_owner_state: async_persist_callback(move || {
                let persisted_cb = persisted_cb.clone();
                async move {
                    persisted_cb.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                }
            }),
        });
        TestHarness {
            supervision,
            worker_factory,
            host_context,
            owner_shares,
            pending_removals,
            relay_authority,
            viewer,
            transport,
            cancel_share_turns,
            cancel_child_turns,
            reconciled,
            access_changed,
            persisted,
            credential: credential_state,
        }
    }

    async fn wait_until(mut condition: impl FnMut() -> bool) {
        for _ in 0..100 {
            if condition() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        panic!("condition did not settle");
    }

    #[test]
    fn refreshed_title_requires_a_new_nonempty_string() {
        assert_eq!(
            refreshed_share_title("Old", &json!("New")),
            Some("New".to_owned())
        );
        assert_eq!(refreshed_share_title("Same", &json!("Same")), None);
        assert_eq!(refreshed_share_title("Old", &json!("")), None);
        assert_eq!(refreshed_share_title("Old", &json!(42)), None);
    }

    #[test]
    fn owner_platform_maps_wire_systems_only() {
        assert_eq!(
            owner_platform("darwin"),
            Some(LiveshareOwnerPlatform::Macos)
        );
        assert_eq!(
            owner_platform("win32"),
            Some(LiveshareOwnerPlatform::Windows)
        );
        assert_eq!(owner_platform("linux"), Some(LiveshareOwnerPlatform::Linux));
        assert_eq!(owner_platform("freebsd"), None);
        assert_eq!(owner_platform("aix"), None);
    }

    #[test]
    fn worker_command_preserves_source_and_built_entry_rules() {
        let source =
            gateway_worker_command_with_executable("file:///pkg/src/host/share-host.ts", "node");
        assert_eq!(source.executable, "node");
        assert_eq!(source.args[0], "--import");
        assert_eq!(source.args[1], "tsx/esm");
        assert!(source.args[2].ends_with("/src/owner-gateway/cli.ts"));
        let built = gateway_worker_command_with_executable("file:///pkg/lib/index.js", "node");
        assert_eq!(built.args.len(), 1);
        assert!(built.args[0].ends_with("/lib/owner-gateway/cli.js"));
    }

    #[test]
    fn identity_subject_label_uses_last_colon_tail() {
        assert_eq!(identity_subject_label("provider:tenant:alice"), "alice");
        assert_eq!(identity_subject_label("alice"), "alice");
        assert_eq!(identity_subject_label("  alice  "), "alice");
    }

    #[tokio::test]
    async fn worker_starts_lazily_and_registration_settlements_match_the_oracle() {
        let h = harness(Vec::new(), Vec::new(), None);
        assert!(h.worker_factory.latest().is_none());
        let waiter = h.supervision.wait_for_share("share-1", 1_000);
        h.supervision.send(TunnelWorkerInput::AddShare {
            share: spec("share-1"),
        });
        let worker = h.worker_factory.latest().unwrap();
        assert!(worker.started.load(Ordering::SeqCst));
        assert!(matches!(
            worker.sent_commands().first(),
            Some(TunnelWorkerInput::AddShare { .. })
        ));
        worker.emit(TunnelWorkerEvent::ShareConnected {
            registration_token: "r".to_owned(),
            share_id: "share-1".to_owned(),
        });
        assert_eq!(
            waiter.await,
            ShareSettlement {
                ok: true,
                error: None
            }
        );

        let refused = h.supervision.wait_for_share("share-1", 1_000);
        worker.emit(TunnelWorkerEvent::ShareError {
            registration_token: "r".to_owned(),
            share_id: "share-1".to_owned(),
            message: "relay refused registration status=401".to_owned(),
        });
        assert_eq!(
            refused.await,
            ShareSettlement {
                ok: false,
                error: Some("relay refused registration status=401".to_owned())
            }
        );

        let unexplained = h.supervision.wait_for_share("share-1", 1_000);
        worker.emit(TunnelWorkerEvent::ShareError {
            registration_token: "r".to_owned(),
            share_id: "share-1".to_owned(),
            message: String::new(),
        });
        assert_eq!(
            unexplained.await,
            ShareSettlement {
                ok: false,
                error: None
            }
        );

        let timed_out = h.supervision.wait_for_share("share-1", 5);
        assert_eq!(
            timed_out.await,
            ShareSettlement {
                ok: false,
                error: Some("gateway-timeout".to_owned())
            }
        );
    }

    #[tokio::test]
    async fn viewer_requests_are_answered_cancelled_or_refused_like_the_oracle() {
        let h = harness(Vec::new(), Vec::new(), None);
        h.supervision.send(TunnelWorkerInput::AddShare {
            share: spec("share-1"),
        });
        let worker = h.worker_factory.latest().unwrap();
        worker.emit(TunnelWorkerEvent::ShareRpcRequest {
            registration_token: "r".to_owned(),
            token: "bad".to_owned(),
            id: 2,
            share_id: "share-1".to_owned(),
            body: json!({ "op": "nope" }),
            actor: actor(),
        });
        let sent = worker.sent_commands();
        assert!(matches!(
            sent.last(),
            Some(TunnelWorkerInput::ShareRpcResponse {
                status: 400,
                body: Some(body),
                ..
            }) if body.get("error") == Some(&json!("invalid viewer request"))
        ));

        worker.emit(TunnelWorkerEvent::ShareRpcRequest {
            registration_token: "r".to_owned(),
            token: "good".to_owned(),
            id: 3,
            share_id: "share-1".to_owned(),
            body: json!({ "op": "call", "path": "/api/session/list", "body": {} }),
            actor: actor(),
        });
        wait_until(|| worker.sent_commands().len() >= 3).await;
        assert!(matches!(
            worker.sent_commands().last(),
            Some(TunnelWorkerInput::ShareRpcResponse {
                token,
                id: 3,
                status: 200,
                ..
            }) if token == "good"
        ));

        h.viewer
            .failures
            .lock()
            .unwrap()
            .push_back("boom".to_owned());
        worker.emit(TunnelWorkerEvent::ShareRpcRequest {
            registration_token: "r".to_owned(),
            token: "failure".to_owned(),
            id: 4,
            share_id: "share-1".to_owned(),
            body: json!({ "op": "call", "path": "/api/session/list", "body": {} }),
            actor: actor(),
        });
        wait_until(|| worker.sent_commands().len() >= 4).await;
        assert!(matches!(
            worker.sent_commands().last(),
            Some(TunnelWorkerInput::ShareRpcResponse {
                token,
                id: 4,
                status: 500,
                ..
            }) if token == "failure"
        ));

        h.viewer.pause_next.store(true, Ordering::SeqCst);
        let before = h.viewer.started.load(Ordering::SeqCst);
        worker.emit(TunnelWorkerEvent::ShareRpcRequest {
            registration_token: "r".to_owned(),
            token: "cancelled".to_owned(),
            id: 5,
            share_id: "share-1".to_owned(),
            body: json!({ "op": "call", "path": "/api/session/list", "body": {} }),
            actor: actor(),
        });
        wait_until(|| h.viewer.started.load(Ordering::SeqCst) > before).await;
        let responses_before_cancel = worker.sent_commands().len();
        worker.emit(TunnelWorkerEvent::ShareRpcCancel {
            registration_token: "r".to_owned(),
            token: "cancelled".to_owned(),
            id: 5,
            share_id: "share-1".to_owned(),
        });
        h.viewer.release.notify_one();
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(worker.sent_commands().len(), responses_before_cancel);
    }

    #[tokio::test]
    async fn share_connection_events_update_state_and_relay_access() {
        let h = harness(vec![share("share-1")], Vec::new(), None);
        h.supervision.send(TunnelWorkerInput::AddShare {
            share: spec("share-1"),
        });
        let worker = h.worker_factory.latest().unwrap();
        worker.emit(TunnelWorkerEvent::ShareConnected {
            registration_token: "r".to_owned(),
            share_id: "share-1".to_owned(),
        });
        assert!(h.owner_shares.lock().unwrap()["share-1"].online);
        assert_eq!(
            h.relay_authority.forgotten.lock().unwrap().as_slice(),
            ["share-1"]
        );

        worker.emit(TunnelWorkerEvent::ShareError {
            registration_token: "r".to_owned(),
            share_id: "share-1".to_owned(),
            message: "boom".to_owned(),
        });
        assert!(!h.owner_shares.lock().unwrap()["share-1"].online);
        assert!(
            h.relay_authority
                .invalidated
                .lock()
                .unwrap()
                .contains(&"share-1".to_owned())
        );

        h.owner_shares
            .lock()
            .unwrap()
            .get_mut("share-1")
            .unwrap()
            .online = true;
        worker.emit(TunnelWorkerEvent::ShareClosed {
            registration_token: "r".to_owned(),
            share_id: "share-1".to_owned(),
        });
        assert!(!h.owner_shares.lock().unwrap()["share-1"].online);
    }

    #[test]
    fn share_spec_carries_identity_credential_subjects_and_expiry() {
        let credential = StoredOwnerCredential {
            relay: RELAY.to_owned(),
            credential: "relay-token".to_owned(),
            expires_at: None,
            display_name: Some("Credential Owner".to_owned()),
            subject_id: None,
            avatar_url: None,
        };
        let h = harness(Vec::new(), Vec::new(), Some(credential.clone()));
        let mut owned = share("share-1");
        owned.allowed_subject_ids = vec!["alice".to_owned(), "deployment".to_owned()];
        owned.expires_at = Some("2030-01-01T00:00:00Z".to_owned());
        let payload = h.supervision.share_spec(&owned, Some(&credential));
        assert_eq!(payload.share_id, "share-1");
        assert_eq!(payload.owner_display_name, "Credential Owner");
        assert_eq!(payload.owner_provider_id.as_deref(), Some("owner-p"));
        assert_eq!(payload.owner_tenant_id.as_deref(), Some("owner-t"));
        assert_eq!(payload.owner_instance_id.as_deref(), Some("instance-1"));
        assert_eq!(payload.owner_credential.as_deref(), Some("relay-token"));
        assert_eq!(payload.allowed_subject_ids, ["deployment", "alice"]);
        assert_eq!(payload.expires_at.as_deref(), Some("2030-01-01T00:00:00Z"));

        let subject = StoredOwnerCredential {
            relay: RELAY.to_owned(),
            credential: "token".to_owned(),
            expires_at: None,
            display_name: None,
            subject_id: Some("ou_123".to_owned()),
            avatar_url: None,
        };
        let subject_harness = harness(Vec::new(), Vec::new(), Some(subject.clone()));
        assert_eq!(
            subject_harness
                .supervision
                .share_spec(&owned, Some(&subject))
                .owner_display_name,
            "ou_123"
        );
        let anonymous = harness(Vec::new(), Vec::new(), None);
        assert_eq!(
            anonymous
                .supervision
                .share_spec(&owned, None)
                .owner_display_name,
            "relay.example.test"
        );
    }

    #[test]
    fn reregisters_only_offline_shares_bound_to_the_credential_relay() {
        let mut online = share("online");
        online.online = true;
        let mut other = share("other");
        other.relay = "https://other.example.test/liveshare".to_owned();
        let h = harness(vec![share("offline"), online, other], Vec::new(), None);
        let credential = StoredOwnerCredential {
            relay: RELAY.to_owned(),
            credential: "token".to_owned(),
            expires_at: None,
            display_name: None,
            subject_id: None,
            avatar_url: None,
        };
        h.supervision.reregister_offline_shares(RELAY, &credential);
        let sent = h.worker_factory.latest().unwrap().sent_commands();
        let adds = sent
            .iter()
            .filter_map(|command| match command {
                TunnelWorkerInput::AddShare { share } => Some(share.share_id.clone()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(adds, ["offline"]);
    }

    #[test]
    fn credential_usability_and_claimability_follow_relay_and_expiry_exactly() {
        let expired = StoredOwnerCredential {
            relay: RELAY.to_owned(),
            credential: "token".to_owned(),
            expires_at: Some("2000-01-01T00:00:00Z".to_owned()),
            display_name: None,
            subject_id: None,
            avatar_url: None,
        };
        let h = harness(Vec::new(), Vec::new(), Some(expired.clone()));
        assert_eq!(
            h.supervision.credential_for_relay(RELAY, Some(&expired)),
            None
        );
        let fresh = StoredOwnerCredential {
            credential: "fresh".to_owned(),
            expires_at: Some("2030-01-01T00:00:00Z".to_owned()),
            ..expired.clone()
        };
        assert_eq!(
            h.supervision.credential_for_relay(RELAY, Some(&fresh)),
            Some("fresh".to_owned())
        );
        assert_eq!(
            h.supervision.claimable_credential_for_relay(RELAY),
            Some("token".to_owned())
        );
        assert_eq!(
            h.supervision
                .claimable_credential_for_relay("https://other.example.test/liveshare"),
            None
        );
    }

    #[tokio::test]
    async fn expiry_cancels_share_child_and_streams_then_reconciles_sources() {
        let mut owned = share("share-1");
        owned.expires_at = Some(
            (Utc::now() + chrono::Duration::milliseconds(30))
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        );
        let h = harness(vec![owned.clone()], Vec::new(), None);
        h.supervision.schedule_share_expiry(&owned);
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert_eq!(h.cancel_share_turns.lock().unwrap().as_slice(), ["share-1"]);
        assert_eq!(h.cancel_child_turns.lock().unwrap().as_slice(), ["share-1"]);
        assert_eq!(h.viewer.closed.lock().unwrap().as_slice(), ["share-1"]);
        assert_eq!(h.reconciled.lock().unwrap().as_slice(), ["session-1"]);
        assert_eq!(h.access_changed.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn relay_row_deletion_treats_success_and_404_as_delivered() {
        let h = harness(Vec::new(), Vec::new(), None);
        for (status, expected) in [(200, true), (404, true), (500, false)] {
            h.transport.push_empty(status);
            assert_eq!(
                h.supervision
                    .delete_relay_row(RELAY, "share-1", "token")
                    .await,
                expected
            );
        }
        let requests = h.transport.requests.lock().unwrap();
        assert_eq!(requests.len(), 3);
        assert!(
            requests[0]
                .url
                .contains("/__liveshare/share?shareId=share-1")
        );
        assert_eq!(requests[0].method, "DELETE");
        assert!(
            requests[0]
                .headers
                .contains(&("authorization".to_owned(), "Bearer token".to_owned()))
        );
    }

    #[tokio::test]
    async fn flush_pending_removals_deletes_rows_and_persists_owner_state() {
        let pending = PendingRelayRemoval {
            relay: RELAY.to_owned(),
            share_id: "old".to_owned(),
            gateway_token: "t".to_owned(),
        };
        let h = harness(Vec::new(), vec![pending], None);
        h.transport.push_empty(200);
        h.supervision.flush_pending_removals().await;
        assert!(h.pending_removals.lock().unwrap().is_empty());
        assert_eq!(h.persisted.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn renamed_sessions_replace_the_worker_registration_and_persist() {
        let h = harness(vec![share("share-1")], Vec::new(), None);
        h.host_context.sessions.sessions.lock().unwrap().insert(
            "session-1".to_owned(),
            SessionHandle {
                id: "session-1".to_owned(),
            },
        );
        *h.host_context.titles.title.lock().unwrap() = Some("Renamed".to_owned());
        h.supervision.send(TunnelWorkerInput::AddShare {
            share: spec("share-1"),
        });
        h.supervision.reconcile_share_titles().await;
        let stored = h.owner_shares.lock().unwrap()["share-1"].clone();
        assert_eq!(stored.session_title, "Renamed");
        assert_eq!(stored.revision, 2);
        let sent = h.worker_factory.latest().unwrap().sent_commands();
        assert!(matches!(
            sent[sent.len() - 2],
            TunnelWorkerInput::RemoveShare { .. }
        ));
        assert!(matches!(
            sent[sent.len() - 1],
            TunnelWorkerInput::AddShare { .. }
        ));
        assert_eq!(h.persisted.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn credential_probe_records_support_and_adopts_the_reported_horizon() {
        let credential = StoredOwnerCredential {
            relay: RELAY.to_owned(),
            credential: "token".to_owned(),
            expires_at: None,
            display_name: None,
            subject_id: None,
            avatar_url: None,
        };
        let h = harness(Vec::new(), Vec::new(), Some(credential));
        h.transport.push(
            200,
            json!({
                "supported": true,
                "ownerCredentialExpiresAt": "2030-03-17T17:46:40.000Z"
            }),
        );
        h.supervision.probe_relay_credential_support(RELAY).await;
        assert_eq!(
            h.supervision.facts_for(RELAY).supports_credentials,
            Some(true)
        );
        assert_eq!(
            h.credential
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .expires_at
                .as_deref(),
            Some("2030-03-17T17:46:40.000Z")
        );
        let request = h.transport.requests.lock().unwrap()[0].clone();
        assert!(request.headers.contains(&(
            "x-liveshare-owner-credential".to_owned(),
            "token".to_owned()
        )));
    }

    #[tokio::test]
    async fn malformed_probe_json_leaves_support_unknown_while_http_failure_marks_unsupported() {
        let h = harness(Vec::new(), Vec::new(), None);
        h.transport.push_empty(200);
        h.supervision.probe_relay_credential_support(RELAY).await;
        assert_eq!(h.supervision.facts_for(RELAY).supports_credentials, None);

        h.transport.push_empty(500);
        h.supervision.probe_relay_credential_support(RELAY).await;
        assert_eq!(
            h.supervision.facts_for(RELAY).supports_credentials,
            Some(false)
        );

        h.transport
            .responses
            .lock()
            .unwrap()
            .push_back(Err(RelayTransportError::new("offline")));
        h.supervision.probe_relay_credential_support(RELAY).await;
        assert_eq!(
            h.supervision.facts_for(RELAY).supports_credentials,
            Some(false)
        );
    }

    #[tokio::test]
    async fn claims_only_shares_of_the_named_relay_and_counts_claimed_and_skipped() {
        let mut other = share("c");
        other.relay = "https://other.example.test/liveshare".to_owned();
        let h = harness(vec![share("a"), share("b"), other], Vec::new(), None);
        h.transport.push(200, json!({ "claimed": true }));
        h.transport.push(200, json!({ "claimed": false }));
        h.transport.push_empty(500);
        let outcome = h.supervision.claim_owned_shares(RELAY, Some("token")).await;
        assert_eq!(outcome.claimed, 1);
        assert_eq!(outcome.skipped, 1);
        let requests = h.transport.requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert!(requests.iter().all(|request| request.method == "POST"));
        assert!(requests[0].url.contains("shareId=a") || requests[0].url.contains("shareId=b"));
        assert!(requests.iter().all(|request| request.headers.contains(&(
            "x-liveshare-owner-credential".to_owned(),
            "token".to_owned()
        ))));
    }

    #[test]
    fn identity_status_prefers_relay_unsupported_and_carries_extra_claim_facts() {
        let credential = StoredOwnerCredential {
            relay: RELAY.to_owned(),
            credential: "token".to_owned(),
            expires_at: Some("2030-01-01T00:00:00Z".to_owned()),
            display_name: Some("Owner".to_owned()),
            subject_id: None,
            avatar_url: None,
        };
        let h = harness(Vec::new(), Vec::new(), Some(credential.clone()));
        h.supervision.set_supports_credentials(RELAY, Some(false));
        let unsupported = h.supervision.owner_identity_status(
            RELAY,
            &OwnerIdentityStatusExtra::default(),
            Some(&credential),
        );
        assert_eq!(unsupported.state, OwnerIdentityState::RelayUnsupported);
        h.supervision.set_supports_credentials(RELAY, Some(true));
        h.supervision.set_claim_outcome(
            RELAY,
            Some(ClaimOutcome {
                claimed: 1,
                skipped: 0,
            }),
        );
        let status = h.supervision.owner_identity_status(
            RELAY,
            &OwnerIdentityStatusExtra {
                renewed: Some(true),
                claim: None,
            },
            Some(&credential),
        );
        assert_eq!(status.state, OwnerIdentityState::Verified);
        assert_eq!(status.display_name.as_deref(), Some("Owner"));
        assert_eq!(status.renewed, Some(true));
        assert_eq!(
            status.claim,
            Some(ClaimOutcome {
                claimed: 1,
                skipped: 0
            })
        );
    }

    #[tokio::test]
    async fn connectivity_reports_any_http_answer_and_describes_nested_transport_causes() {
        let h = harness(Vec::new(), Vec::new(), None);
        h.transport.push_empty(401);
        assert_eq!(
            h.supervision.probe_relay_connectivity(RELAY).await,
            RelayConnectivityView {
                ok: true,
                http_reachable: true,
                blocking: false,
                error: None,
            }
        );
        h.transport
            .responses
            .lock()
            .unwrap()
            .push_back(Err(RelayTransportError {
                message: "offline".to_owned(),
                code: None,
                cause: Some(Box::new(RelayTransportError::coded("ENOTFOUND", "dns"))),
            }));
        assert_eq!(
            h.supervision.probe_relay_connectivity(RELAY).await,
            RelayConnectivityView {
                ok: false,
                http_reachable: false,
                blocking: true,
                error: Some(format!("{RELAY}: ENOTFOUND: dns")),
            }
        );
    }

    #[tokio::test]
    async fn publish_probe_distinguishes_success_transient_failure_and_refusals() {
        let h = harness(Vec::new(), Vec::new(), None);
        let supervision = h.supervision.clone();
        let probe =
            tokio::spawn(
                async move { supervision.probe_relay_publish(RELAY, spec("probe")).await },
            );
        wait_until(|| {
            h.worker_factory
                .latest()
                .is_some_and(|worker| !worker.sent_commands().is_empty())
        })
        .await;
        let worker = h.worker_factory.latest().unwrap();
        let probe_share = match worker.sent_commands().last().unwrap() {
            TunnelWorkerInput::AddShare { share } => share.share_id.clone(),
            _ => panic!("probe did not add a share"),
        };
        assert!(probe_share.starts_with("test-"));
        worker.emit(TunnelWorkerEvent::ShareConnected {
            registration_token: "r".to_owned(),
            share_id: probe_share.clone(),
        });
        assert_eq!(
            probe.await.unwrap(),
            RelayPublishView {
                ok: true,
                blocking: false,
                error: None,
            }
        );
        assert!(matches!(
            worker.sent_commands().last(),
            Some(TunnelWorkerInput::RemoveShare { share_id }) if *share_id == probe_share
        ));

        let supervision = h.supervision.clone();
        let transient =
            tokio::spawn(
                async move { supervision.probe_relay_publish(RELAY, spec("probe")).await },
            );
        wait_until(|| {
            matches!(
                worker.sent_commands().last(),
                Some(TunnelWorkerInput::AddShare { .. })
            )
        })
        .await;
        let failing = match worker.sent_commands().last().unwrap() {
            TunnelWorkerInput::AddShare { share } => share.share_id.clone(),
            _ => unreachable!(),
        };
        worker.emit(TunnelWorkerEvent::ShareError {
            registration_token: "r".to_owned(),
            share_id: failing,
            message: "network down".to_owned(),
        });
        assert_eq!(
            transient.await.unwrap(),
            RelayPublishView {
                ok: false,
                blocking: false,
                error: Some(format!("{RELAY}: network down")),
            }
        );

        let supervision = h.supervision.clone();
        let refused =
            tokio::spawn(
                async move { supervision.probe_relay_publish(RELAY, spec("probe")).await },
            );
        wait_until(|| {
            matches!(
                worker.sent_commands().last(),
                Some(TunnelWorkerInput::AddShare { .. })
            )
        })
        .await;
        let refused_id = match worker.sent_commands().last().unwrap() {
            TunnelWorkerInput::AddShare { share } => share.share_id.clone(),
            _ => unreachable!(),
        };
        worker.emit(TunnelWorkerEvent::ShareError {
            registration_token: "r".to_owned(),
            share_id: refused_id,
            message: "relay refused registration status=401".to_owned(),
        });
        let refusal = refused.await.unwrap();
        assert!(!refusal.ok);
        assert!(refusal.blocking);
        assert_eq!(
            refusal.error.as_deref(),
            Some(
                format!(
                    "{RELAY}: this address did not accept this host's owner credential (relay refused registration status=401)"
                )
                .as_str()
            )
        );
    }

    #[tokio::test]
    async fn dispose_settles_waiters_stops_worker_and_releases_timers() {
        let pending = PendingRelayRemoval {
            relay: RELAY.to_owned(),
            share_id: "old".to_owned(),
            gateway_token: "t".to_owned(),
        };
        let h = harness(Vec::new(), vec![pending], None);
        h.supervision.send(TunnelWorkerInput::AddShare {
            share: spec("share-1"),
        });
        let waiter = h.supervision.wait_for_share("share-1", 10_000);
        h.supervision.arm_pending_removal_retry();
        let mut closed = false;
        h.supervision.dispose(|| closed = true).await;
        assert!(closed);
        assert_eq!(
            waiter.await,
            ShareSettlement {
                ok: false,
                error: Some("host disposed".to_owned())
            }
        );
        assert!(
            h.worker_factory
                .latest()
                .unwrap()
                .stopped
                .load(Ordering::SeqCst)
        );
    }
}
