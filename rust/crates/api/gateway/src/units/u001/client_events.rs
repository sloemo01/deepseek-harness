//! Client owner for forwarded Remote Event subscriptions and deliveries.
//!
//! Cordis' dynamic event bus is replaced by a native registry with the same two
//! externally visible semantics: broadcasts run independent listeners without
//! trimming payloads, and scoped waterfalls form a chain whose listeners either
//! claim a JSON result or delegate through `next`. The connection owner supplies
//! generation scheduling, unary RPC, and the authenticated stream opener.

use crate::units::u001::error::RemoteFailure;
use crate::units::u001::protocol::{
    REMOTE_EVENT_RESULT_ENDPOINT, REMOTE_EVENT_STREAM_ENDPOINT, RemoteEventFrame,
    RemoteEventRejection, RemoteEventResult, parse_remote_event_frame, parse_remote_event_ready,
    remote_event_result_to_value,
};
use crate::units::u001::types::CancelToken;
use dsh_prelude::serde_json::{Map, Value, json};
use futures::future::BoxFuture;
use futures::stream::BoxStream;
use futures::{FutureExt, StreamExt};
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};
use tokio::task::JoinHandle;

/// Shared failure type used inside the Client waterfall chain.
pub type ClientEventResult<T> = Result<T, RemoteEventRejection>;

/// Outcome of one listener or chain delegation step.
pub enum ClientWaterfallOutcome {
    /// Listener claimed the waterfall. `None` is the absent optional result value.
    Result(Option<Value>),
    /// Delegate to the next listener and eventually to the Host chain.
    Next,
    /// Listener failed; stable fields are returned to the Host.
    Rejected(RemoteEventRejection),
}

/// Continuation invoking the remainder of a waterfall listener chain.
pub type ClientWaterfallNext =
    Arc<dyn Fn() -> BoxFuture<'static, ClientWaterfallOutcome> + Send + Sync>;

/// One scoped waterfall listener.
pub type ClientWaterfallListener = Arc<
    dyn Fn(
            Map<String, Value>,
            CancelToken,
            ClientWaterfallNext,
        ) -> BoxFuture<'static, ClientWaterfallOutcome>
        + Send
        + Sync,
>;

/// One broadcast listener. Failures are contained and reported by the pump owner.
pub type ClientEmitListener = Arc<dyn Fn(Vec<Value>) -> Result<(), String> + Send + Sync>;

/// Native listener registry. Registrations are effects: the returned disposer
/// removes exactly the installed listener.
#[derive(Default)]
pub struct ClientEventRegistry {
    emit: Mutex<HashMap<String, Vec<usize>>>,
    emit_listeners: Mutex<HashMap<usize, ClientEmitListener>>,
    waterfall: Mutex<HashMap<String, Vec<usize>>>,
    waterfall_listeners: Mutex<HashMap<usize, ClientWaterfallListener>>,
    next_id: Mutex<usize>,
}

impl fmt::Debug for ClientEventRegistry {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output
            .debug_struct("ClientEventRegistry")
            .finish_non_exhaustive()
    }
}

impl ClientEventRegistry {
    /// Subscribe to a broadcast notification.
    pub fn on_emit(
        self: &Arc<Self>,
        event: &str,
        listener: ClientEmitListener,
    ) -> impl Fn() + Send + Sync + 'static {
        let id = self.allocate_id();
        if let Ok(mut listeners) = self.emit_listeners.lock() {
            listeners.insert(id, listener);
        }
        if let Ok(mut table) = self.emit.lock() {
            table.entry(event.to_owned()).or_default().push(id);
        }
        let event = event.to_owned();
        let registry = Arc::clone(self);
        move || {
            registry.remove_emit(&event, id);
        }
    }

    /// Subscribe to a scoped waterfall.
    pub fn on_waterfall(
        self: &Arc<Self>,
        event: &str,
        listener: ClientWaterfallListener,
    ) -> impl Fn() + Send + Sync + 'static {
        let id = self.allocate_id();
        if let Ok(mut listeners) = self.waterfall_listeners.lock() {
            listeners.insert(id, listener);
        }
        if let Ok(mut table) = self.waterfall.lock() {
            table.entry(event.to_owned()).or_default().push(id);
        }
        let event = event.to_owned();
        let registry = Arc::clone(self);
        move || {
            registry.remove_waterfall(&event, id);
        }
    }

    fn allocate_id(&self) -> usize {
        let Ok(mut next) = self.next_id.lock() else {
            return 0;
        };
        *next += 1;
        *next
    }

    fn remove_emit(&self, event: &str, id: usize) {
        if let Ok(mut table) = self.emit.lock() {
            if let Some(list) = table.get_mut(event) {
                list.retain(|candidate| *candidate != id);
            }
        }
        if let Ok(mut listeners) = self.emit_listeners.lock() {
            listeners.remove(&id);
        }
    }

    fn remove_waterfall(&self, event: &str, id: usize) {
        if let Ok(mut table) = self.waterfall.lock() {
            if let Some(list) = table.get_mut(event) {
                list.retain(|candidate| *candidate != id);
            }
        }
        if let Ok(mut listeners) = self.waterfall_listeners.lock() {
            listeners.remove(&id);
        }
    }

    fn emit_listeners(&self, event: &str) -> Vec<ClientEmitListener> {
        let ids = self
            .emit
            .lock()
            .ok()
            .and_then(|table| table.get(event).cloned())
            .unwrap_or_default();
        let listeners = self.emit_listeners.lock().ok();
        ids.into_iter()
            .filter_map(|id| {
                listeners
                    .as_ref()
                    .and_then(|listeners| listeners.get(&id).cloned())
            })
            .collect()
    }

    fn waterfall_listeners(&self, event: &str) -> Vec<ClientWaterfallListener> {
        let ids = self
            .waterfall
            .lock()
            .ok()
            .and_then(|table| table.get(event).cloned())
            .unwrap_or_default();
        let listeners = self.waterfall_listeners.lock().ok();
        ids.into_iter()
            .filter_map(|id| {
                listeners
                    .as_ref()
                    .and_then(|listeners| listeners.get(&id).cloned())
            })
            .collect()
    }

    /// Run every broadcast listener. The first failure is returned after all listeners ran.
    pub fn emit(&self, event: &str, args: Vec<Value>) -> Result<(), String> {
        let mut first_failure = None;
        for listener in self.emit_listeners(event) {
            if let Err(error) = listener(args.clone()) {
                first_failure.get_or_insert(error);
            }
        }
        match first_failure {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    /// Dispatch one scoped waterfall through listener order.
    pub fn waterfall(
        &self,
        event: &str,
        request: Map<String, Value>,
        signal: CancelToken,
    ) -> BoxFuture<'static, ClientWaterfallOutcome> {
        dispatch_waterfall(self.waterfall_listeners(event), 0, request, signal)
    }
}

fn dispatch_waterfall(
    listeners: Vec<ClientWaterfallListener>,
    index: usize,
    request: Map<String, Value>,
    signal: CancelToken,
) -> BoxFuture<'static, ClientWaterfallOutcome> {
    async move {
        let Some(listener) = listeners.get(index).cloned() else {
            return ClientWaterfallOutcome::Next;
        };
        let next_listeners = listeners.clone();
        let next_request = request.clone();
        let next_signal = signal.clone();
        let next: ClientWaterfallNext = Arc::new(move || {
            dispatch_waterfall(
                next_listeners.clone(),
                index + 1,
                next_request.clone(),
                next_signal.clone(),
            )
        });
        listener(request, signal, next).await
    }
    .boxed()
}

/// Optional owner/native representation of a resolved Agent context.
pub trait ClientAgentContext: Send + Sync {
    /// Whether the context is still live.
    fn live(&self) -> bool;
}

/// Client Context adapter facade owned by Typert integration.
pub trait ClientAgentResolver: Send + Sync {
    /// Resolve one direct Agent identity. `None` delegates the waterfall.
    fn resolve(&self, agent_id: &str) -> Result<Option<Arc<dyn ClientAgentContext>>, String>;
}

/// Unary RPC facade supplied by Connection.
#[dsh_prelude::async_trait]
pub trait ClientUnaryRpc: Send + Sync {
    /// Invoke one unary endpoint with an already encoded payload.
    async fn call(
        &self,
        channel: &str,
        endpoint: &str,
        payload: Value,
        signal: CancelToken,
    ) -> Result<Result<Value, RemoteFailure>, RemoteFailure>;
}

/// Stream opener selected by the Client Remote service.
pub type RemoteEventStreamOpener = Arc<
    dyn Fn(String, Value, CancelToken) -> BoxStream<'static, Result<Value, RemoteFailure>>
        + Send
        + Sync,
>;

/// Host facts callback used by Connection generation readiness.
pub type RemoteEventReadyCallback =
    Arc<dyn Fn(crate::units::u001::protocol::RemoteEventHostInfo) + Send + Sync>;

/// Own generation pumping, waterfall dispatch, cancellation, and HTTP replies.
pub struct ClientRemoteEvents {
    registry: Arc<ClientEventRegistry>,
    resolver: Arc<dyn ClientAgentResolver>,
    rpc: Arc<dyn ClientUnaryRpc>,
    open_stream: RemoteEventStreamOpener,
    shutdown: CancelToken,
    active: Mutex<Option<JoinHandle<()>>>,
}

impl ClientRemoteEvents {
    /// Construct the event owner. Generation execution is explicit through
    /// [`Self::run_generation`], matching Connection's source-registration seam.
    pub fn new(
        registry: Arc<ClientEventRegistry>,
        resolver: Arc<dyn ClientAgentResolver>,
        rpc: Arc<dyn ClientUnaryRpc>,
        open_stream: RemoteEventStreamOpener,
    ) -> Self {
        Self {
            registry,
            resolver,
            rpc,
            open_stream,
            shutdown: CancelToken::new(),
            active: Mutex::new(None),
        }
    }

    /// Registry used for typed subscriptions.
    pub fn registry(&self) -> &Arc<ClientEventRegistry> {
        &self.registry
    }

    /// Run one Connection generation until its signal or an unrecoverable result-delivery failure.
    pub async fn run_generation(
        &self,
        signal: CancelToken,
        ready: RemoteEventReadyCallback,
    ) -> Result<(), RemoteFailure> {
        let generation = CancelToken::new();
        spawn_combine(
            generation.clone(),
            vec![signal.clone(), self.shutdown.clone()],
        );
        let mut client_id: Option<String> = None;
        let active = Arc::new(Mutex::new(HashMap::<String, CancelToken>::new()));
        let mut tasks = Vec::<JoinHandle<()>>::new();
        let mut stream_error: Option<RemoteFailure> = None;
        let failed = CancelToken::new();
        let source = (self.open_stream)(
            REMOTE_EVENT_STREAM_ENDPOINT.to_owned(),
            json!({ "args": {} }),
            generation.clone(),
        );
        tokio::pin!(source);
        loop {
            let item = tokio::select! {
                _ = generation.wait() => None,
                item = source.next() => item,
            };
            let Some(item) = item else { break };
            match item {
                Err(error) => {
                    stream_error = Some(error);
                    break;
                }
                Ok(value) => {
                    if client_id.is_none() {
                        let (id, host) = parse_remote_event_ready(&value).map_err(|error| {
                            RemoteFailure::new("gateway/internal", error.to_string())
                        })?;
                        client_id = Some(id);
                        ready(host);
                        continue;
                    }
                    let frame = parse_remote_event_frame(&value).map_err(|error| {
                        RemoteFailure::new("gateway/internal", error.to_string())
                    })?;
                    match frame {
                        RemoteEventFrame::Cancel { event_id } => {
                            if let Some(cancel) = active
                                .lock()
                                .ok()
                                .and_then(|active| active.get(&event_id).cloned())
                            {
                                cancel.cancel("client api: Remote event was cancelled by the Host");
                            }
                        }
                        RemoteEventFrame::Emit { event, args } => {
                            if let Err(error) = self.registry.emit(&event, args) {
                                dsh_prelude::tracing::error!(
                                    "client api: Remote event {:?} listener threw: {}",
                                    event,
                                    error
                                );
                            }
                        }
                        RemoteEventFrame::Waterfall {
                            event,
                            event_id,
                            agent_id,
                            request,
                        } => {
                            let cancel = CancelToken::new();
                            if let Ok(mut map) = active.lock() {
                                map.insert(event_id.clone(), cancel.clone());
                            }
                            let Some(client_id) = client_id.clone() else {
                                continue;
                            };
                            let owner = self.clone_refs();
                            let active_map = Arc::clone(&active);
                            let failed_task = failed.clone();
                            let generation_task = generation.clone();
                            let task = tokio::spawn(async move {
                                let outcome = owner
                                    .answer(
                                        event,
                                        event_id.clone(),
                                        agent_id,
                                        request,
                                        client_id,
                                        cancel.clone(),
                                    )
                                    .await;
                                if let Ok(mut map) = active_map.lock() {
                                    map.remove(&event_id);
                                }
                                if let Err(error) = outcome {
                                    if !cancel.is_cancelled() && !generation_task.is_cancelled() {
                                        failed_task.cancel(error.message);
                                    }
                                }
                            });
                            tasks.push(task);
                        }
                    }
                }
            }
        }
        let controllers = active
            .lock()
            .map(|active| active.values().cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        for controller in controllers {
            controller.cancel("client api: Remote event generation ended");
        }
        for task in tasks {
            let _ = task.await;
        }
        if failed.is_cancelled() {
            return Err(RemoteFailure::new(
                "gateway/internal",
                failed.reason().unwrap_or_else(|| {
                    "client api: Remote event result delivery failed".to_owned()
                }),
            ));
        }
        if signal.is_cancelled() || self.shutdown.is_cancelled() {
            return Ok(());
        }
        if let Some(error) = stream_error {
            return Err(error);
        }
        Err(RemoteFailure::new(
            "gateway/internal",
            "client api: forwarded Remote event stream ended unexpectedly",
        ))
    }

    /// Track the current generation task so disposal waits for listener work to quiesce.
    pub fn track_generation(&self, task: JoinHandle<()>) {
        if let Ok(mut active) = self.active.lock() {
            *active = Some(task);
        }
    }

    /// Withdraw future generation work and wait for the tracked generation.
    pub async fn dispose(&self) {
        self.shutdown.cancel("client api: Remote events disposed");
        let task = self.active.lock().ok().and_then(|mut active| active.take());
        if let Some(task) = task {
            let _ = task.await;
        }
    }

    fn clone_refs(&self) -> SelfRefs {
        SelfRefs {
            registry: Arc::clone(&self.registry),
            resolver: Arc::clone(&self.resolver),
            rpc: Arc::clone(&self.rpc),
        }
    }
}

struct SelfRefs {
    registry: Arc<ClientEventRegistry>,
    resolver: Arc<dyn ClientAgentResolver>,
    rpc: Arc<dyn ClientUnaryRpc>,
}

impl SelfRefs {
    async fn answer(
        &self,
        event: String,
        event_id: String,
        agent_id: String,
        request: Map<String, Value>,
        client_id: String,
        signal: CancelToken,
    ) -> Result<(), RemoteFailure> {
        let target = self
            .resolver
            .resolve(&agent_id)
            .map_err(|error| RemoteFailure::new("gateway/internal", error))?;
        let mut outcome = ClientWaterfallOutcome::Next;
        if let Some(target) = target {
            if target.live() {
                outcome = self
                    .registry
                    .waterfall(&event, request, signal.clone())
                    .await;
            }
        }
        if signal.is_cancelled() {
            return Ok(());
        }
        let outcome = match outcome {
            ClientWaterfallOutcome::Next => crate::units::u001::protocol::RemoteEventOutcome::Next,
            ClientWaterfallOutcome::Result(value) => {
                crate::units::u001::protocol::RemoteEventOutcome::Result { value }
            }
            ClientWaterfallOutcome::Rejected(error) => {
                crate::units::u001::protocol::RemoteEventOutcome::Rejected { error }
            }
        };
        let result = RemoteEventResult {
            client_id,
            event_id,
            outcome,
        };
        let payload = json!({ "args": remote_event_result_to_value(&result) });
        let _ = self
            .rpc
            .call("/api", REMOTE_EVENT_RESULT_ENDPOINT, payload, signal)
            .await??;
        Ok(())
    }
}

fn spawn_combine(target: CancelToken, sources: Vec<CancelToken>) {
    tokio::spawn(async move {
        let mut waits = sources
            .into_iter()
            .map(|source| {
                async move {
                    source.wait().await;
                }
                .boxed()
            })
            .collect::<Vec<_>>();
        waits.push({
            let target_wait = target.clone();
            async move {
                target_wait.wait().await;
            }
            .boxed()
        });
        let _ = futures::future::select_all(waits).await;
        if !target.is_cancelled() {
            target.cancel("Remote event generation ended");
        }
    });
}
