//! Host owner for forwarded application events.
//!
//! This module ports the `$events` half of `packages/api/gateway/src/index.ts`:
//! one registered event source, ready frames, broadcast admission, owner-only
//! scoped waterfall delivery, first-result settlement, delegation through
//! `next`, cancellation propagation, and pending-event introspection. Cordis
//! effect registration and object identity are represented by explicit native
//! cancellation and peer identities documented in `README.md`.

use crate::units::u001::access::{ResourceArgument, ResourceReaders, event_resources};
use crate::units::u001::error::RemoteFailure;
use crate::units::u001::gateway::{RemoteAccessDecision, RemoteAccessService};
use crate::units::u001::protocol::{
    REMOTE_EVENT_STREAM_ENDPOINT, RemoteEventHostInfo, RemoteEventRejection, RemoteEventResult,
    parse_remote_event_result,
};
use crate::units::u001::types::{
    CancelToken, Interactions, PeerScope, PendingRemoteEventInfo, Principal, PrincipalKind,
};
use dsh_prelude::serde_json::{Map, Value, json};
use futures::FutureExt;
use futures::stream::BoxStream;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context as TaskContext, Poll};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

/// One Host Cordis notification after its owner has validated JSON transport.
pub struct TypertRemoteEventFrame {
    /// Original Host event name.
    pub event: String,
    /// Positional event arguments.
    pub args: Vec<Value>,
    /// Resource readers keyed by resource kind.
    pub resources: Option<ResourceReaders>,
}

/// Result a Host event continuation accepts.
#[derive(Clone, Debug, PartialEq)]
pub enum TypertRemoteEventOutcome {
    /// Client listener claimed the waterfall with this result. `None` is the absent optional value.
    Result { value: Option<Value> },
    /// Every delivered Client delegated back to the Host chain.
    Next,
}

/// One-shot continuation owned by the application event source.
pub struct RemoteEventContinuation {
    sender: Option<oneshot::Sender<Result<TypertRemoteEventOutcome, RemoteEventRejection>>>,
}

impl fmt::Debug for RemoteEventContinuation {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output
            .debug_struct("RemoteEventContinuation")
            .finish_non_exhaustive()
    }
}

impl RemoteEventContinuation {
    /// Construct a continuation and its receiving half for an adapter.
    pub fn channel() -> (
        Self,
        oneshot::Receiver<Result<TypertRemoteEventOutcome, RemoteEventRejection>>,
    ) {
        let (sender, receiver) = oneshot::channel();
        (
            Self {
                sender: Some(sender),
            },
            receiver,
        )
    }

    /// Resume the Host waterfall with a Client result or delegation.
    pub fn resolve(&mut self, outcome: TypertRemoteEventOutcome) {
        if let Some(sender) = self.sender.take() {
            let _ = sender.send(Ok(outcome));
        }
    }

    /// Reject the Host waterfall after cancellation, transport failure, or Client rejection.
    pub fn reject(&mut self, rejection: RemoteEventRejection) {
        if let Some(sender) = self.sender.take() {
            let _ = sender.send(Err(rejection));
        }
    }

    /// Whether settlement is still possible.
    pub fn is_pending(&self) -> bool {
        self.sender.is_some()
    }
}

/// One scoped waterfall yielded by the application event source.
pub struct TypertRemoteEventInvocation {
    /// Original Host event name.
    pub event: String,
    /// JSON-safe request fields with `agent` and `signal` already projected by the native owner.
    pub request: Map<String, Value>,
    /// Agent identity read from the scoped event subject.
    pub agent_id: String,
    /// Optional Host cancellation carried by the request before projection.
    pub signal: Option<CancelToken>,
    /// Cancellation fired when the scoped Agent Context is released.
    pub context_released: CancelToken,
    /// Host continuation settled exactly once by the broker.
    pub continuation: RemoteEventContinuation,
}

impl fmt::Debug for TypertRemoteEventInvocation {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output
            .debug_struct("TypertRemoteEventInvocation")
            .field("event", &self.event)
            .field("agent_id", &self.agent_id)
            .finish_non_exhaustive()
    }
}

/// Notification or scoped waterfall accepted from the sole Remote Event source.
pub enum TypertRemoteEventDispatch {
    /// Broadcast notification.
    Frame(TypertRemoteEventFrame),
    /// Scoped waterfall invocation.
    Invocation(TypertRemoteEventInvocation),
}

impl fmt::Debug for TypertRemoteEventDispatch {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Frame(frame) => output.debug_tuple("Frame").field(&frame.event).finish(),
            Self::Invocation(invocation) => output
                .debug_tuple("Invocation")
                .field(&invocation.event)
                .finish(),
        }
    }
}

/// Application-selected event source. The factory must attach its Host listeners before returning.
pub type TypertRemoteEventSource = Arc<
    dyn Fn(CancelToken) -> BoxStream<'static, Result<TypertRemoteEventDispatch, RemoteFailure>>
        + Send
        + Sync,
>;

struct RegistrationState {
    id: String,
    lifetime: CancelToken,
    host: RemoteEventHostInfo,
}

struct ClientEntry {
    peer_id: String,
    principal: Principal,
    answers: bool,
    signal: CancelToken,
    sender: mpsc::UnboundedSender<Value>,
    deliveries: HashSet<String>,
}

struct PendingEntry {
    event: String,
    agent_id: String,
    request: Map<String, Value>,
    continuation: RemoteEventContinuation,
    deliveries: HashSet<String>,
    watcher_stop: CancelToken,
}

#[derive(Default)]
struct BrokerState {
    registration: Option<RegistrationState>,
    clients: HashMap<String, ClientEntry>,
    pending: HashMap<String, PendingEntry>,
}

/// Host dispatcher for application-selected forwarded events.
#[derive(Clone, Default)]
pub struct RemoteEventBroker {
    state: Arc<Mutex<BrokerState>>,
    remote_access: Option<Arc<dyn RemoteAccessService>>,
}

impl fmt::Debug for RemoteEventBroker {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output
            .debug_struct("RemoteEventBroker")
            .finish_non_exhaustive()
    }
}

impl RemoteEventBroker {
    /// Construct an empty broker.
    pub fn new(remote_access: Option<Arc<dyn RemoteAccessService>>) -> Self {
        Self {
            state: Arc::new(Mutex::new(BrokerState::default())),
            remote_access,
        }
    }

    /// Check for an active owner Client event stream, the only kind that can answer waterfalls.
    pub fn has_live_client(&self) -> bool {
        self.state
            .lock()
            .map(|state| {
                state
                    .clients
                    .values()
                    .any(|client| client.answers && !client.signal.is_cancelled())
            })
            .unwrap_or(false)
    }

    /// Detached metadata for all unsettled forwarded events in insertion order.
    pub fn pending_remote_events(&self) -> Vec<PendingRemoteEventInfo> {
        self.state
            .lock()
            .map(|state| {
                state
                    .pending
                    .values()
                    .map(|pending| PendingRemoteEventInfo {
                        event: pending.event.clone(),
                        agent_id: pending.agent_id.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Register the sole application-selected forwarded-event source.
    pub fn register_remote_events(
        &self,
        source: TypertRemoteEventSource,
        host: RemoteEventHostInfo,
    ) -> Result<RemoteEventSourceRegistration, RemoteFailure> {
        let id = uuid::Uuid::new_v4().to_string();
        let lifetime = CancelToken::new();
        let stream = source(lifetime.clone());
        {
            let Ok(mut state) = self.state.lock() else {
                return Err(RemoteFailure::new(
                    "gateway/internal",
                    "api gateway: Remote event state poisoned",
                ));
            };
            if state.registration.is_some() {
                return Err(RemoteFailure::new(
                    "gateway/internal",
                    "typert gateway: forwarded Remote event source is already registered",
                ));
            }
            state.registration = Some(RegistrationState {
                id: id.clone(),
                lifetime: lifetime.clone(),
                host: RemoteEventHostInfo {
                    home: host.home.clone(),
                },
            });
        }
        let broker = self.clone();
        let registration_id = id.clone();
        let task = tokio::spawn(async move {
            broker
                .consume_remote_events(registration_id, stream, lifetime)
                .await;
        });
        Ok(RemoteEventSourceRegistration {
            id,
            broker: self.clone(),
            task: Some(task),
        })
    }

    /// Open the Gateway-internal forwarded-event stream for one Peer.
    pub fn open_remote_events(
        &self,
        payload: &Value,
        peer: PeerScope,
        stream_signal: CancelToken,
    ) -> Result<RemoteEventClientStream, RemoteFailure> {
        validate_event_stream_payload(payload)?;
        if peer.signal.is_cancelled() {
            return Err(gateway_failure(
                "gateway/peer-disposed",
                "the calling Peer has been disposed",
            ));
        }
        if peer.interactions != Interactions::Answer {
            return Err(gateway_failure(
                "gateway/interactions-forbidden",
                "forwarded Remote events require interactions=answer",
            ));
        }
        let (host, registration_lifetime) = {
            let Ok(state) = self.state.lock() else {
                return Err(RemoteFailure::new(
                    "gateway/internal",
                    "api gateway: Remote event state poisoned",
                ));
            };
            let Some(registration) = &state.registration else {
                return Err(gateway_failure(
                    "gateway/service-unavailable",
                    "forwarded Remote event source is unavailable",
                ));
            };
            (registration.host.clone(), registration.lifetime.clone())
        };

        let client_lifetime = CancelToken::new();
        spawn_combined_cancel(
            client_lifetime.clone(),
            vec![stream_signal, registration_lifetime, peer.signal.clone()],
        );
        let mut client_id = uuid::Uuid::new_v4().to_string();
        let (sender, receiver) = mpsc::unbounded_channel();
        {
            let Ok(mut state) = self.state.lock() else {
                return Err(RemoteFailure::new(
                    "gateway/internal",
                    "api gateway: Remote event state poisoned",
                ));
            };
            while state.clients.contains_key(&client_id) {
                client_id = uuid::Uuid::new_v4().to_string();
            }
            let answers = peer.principal.kind == PrincipalKind::Owner;
            state.clients.insert(
                client_id.clone(),
                ClientEntry {
                    peer_id: peer.id.clone(),
                    principal: peer.principal.clone(),
                    answers,
                    signal: client_lifetime.clone(),
                    sender,
                    deliveries: HashSet::new(),
                },
            );
            if answers {
                let pending_ids = state.pending.keys().cloned().collect::<Vec<_>>();
                for pending_id in pending_ids {
                    deliver_pending_locked(&mut state, &pending_id, &client_id);
                }
            }
        }
        Ok(RemoteEventClientStream {
            broker: self.clone(),
            client_id: client_id.clone(),
            ready: Some(json!({
                "type": "ready",
                "clientId": client_id,
                "host": { "home": host.home },
            })),
            receiver,
            lifetime: client_lifetime,
        })
    }

    /// Validate and dispatch one `$events/result` payload for its Peer.
    pub fn dispatch_event_result(
        &self,
        payload: &Value,
        peer: &PeerScope,
    ) -> Result<(), RemoteFailure> {
        if peer.signal.is_cancelled() {
            return Err(gateway_failure(
                "gateway/peer-disposed",
                "the calling Peer has been disposed",
            ));
        }
        if peer.interactions != Interactions::Answer {
            return Err(gateway_failure(
                "gateway/interactions-forbidden",
                "forwarded Remote events require interactions=answer",
            ));
        }
        if peer.principal.kind != PrincipalKind::Owner {
            return Err(gateway_failure(
                "gateway/invocation-unavailable",
                "only owner Peers answer forwarded Remote events",
            ));
        }
        let object = payload.as_object().filter(|object| object.len() == 1 && object.contains_key("args"))
            .ok_or_else(|| RemoteFailure::new(
                "gateway/internal",
                "typert gateway: Remote event result requires exactly one plain-object args field",
            ))?;
        let result = parse_remote_event_result(object.get("args").expect("args key checked"))
            .map_err(|error| RemoteFailure::new("gateway/internal", error.to_string()))?;
        self.receive_remote_event_result(result, peer)
    }

    /// Dispatch an already validated event result. Unknown, superseded, or completed deliveries are idempotent no-ops.
    pub fn receive_remote_event_result(
        &self,
        result: RemoteEventResult,
        peer: &PeerScope,
    ) -> Result<(), RemoteFailure> {
        enum Action {
            None,
            Result {
                event_id: String,
                value: Option<Value>,
            },
            Rejected {
                event_id: String,
                error: RemoteEventRejection,
            },
            MaybeNext {
                event_id: String,
            },
        }
        let action = {
            let Ok(mut state) = self.state.lock() else {
                return Err(RemoteFailure::new(
                    "gateway/internal",
                    "api gateway: Remote event state poisoned",
                ));
            };
            let Some(client) = state.clients.get(&result.client_id) else {
                return Err(RemoteFailure::new(
                    "gateway/internal",
                    "typert gateway: Remote event result identifies no active event stream",
                ));
            };
            if client.peer_id != peer.id {
                return Err(gateway_failure(
                    "gateway/interactions-forbidden",
                    "Remote event result belongs to another Peer",
                ));
            }
            let deliveries_empty = {
                let Some(pending) = state.pending.get_mut(&result.event_id) else {
                    return Ok(());
                };
                if !pending.deliveries.remove(&result.client_id) {
                    return Ok(());
                }
                pending.deliveries.is_empty()
            };
            if let Some(client) = state.clients.get_mut(&result.client_id) {
                client.deliveries.remove(&result.event_id);
            }
            match result.outcome {
                crate::units::u001::protocol::RemoteEventOutcome::Result { value } => {
                    Action::Result {
                        event_id: result.event_id,
                        value,
                    }
                }
                crate::units::u001::protocol::RemoteEventOutcome::Rejected { error } => {
                    Action::Rejected {
                        event_id: result.event_id,
                        error,
                    }
                }
                crate::units::u001::protocol::RemoteEventOutcome::Next => {
                    if deliveries_empty {
                        Action::MaybeNext {
                            event_id: result.event_id,
                        }
                    } else {
                        Action::None
                    }
                }
            }
        };
        match action {
            Action::None => Ok(()),
            Action::Result { event_id, value } => {
                self.settle_remote_event(&event_id, TypertRemoteEventOutcome::Result { value });
                Ok(())
            }
            Action::Rejected { event_id, error } => {
                self.cancel_remote_event(&event_id, error);
                Ok(())
            }
            Action::MaybeNext { event_id } => {
                self.settle_remote_event(&event_id, TypertRemoteEventOutcome::Next);
                Ok(())
            }
        }
    }

    async fn consume_remote_events(
        &self,
        registration_id: String,
        mut source: BoxStream<'static, Result<TypertRemoteEventDispatch, RemoteFailure>>,
        lifetime: CancelToken,
    ) {
        use futures::StreamExt;
        let mut failure: Option<RemoteEventRejection> = None;
        loop {
            let next = tokio::select! {
                _ = lifetime.wait() => None,
                item = source.next() => item,
            };
            let Some(item) = next else { break };
            match item {
                Ok(TypertRemoteEventDispatch::Frame(frame)) => self.broadcast_remote_event(frame),
                Ok(TypertRemoteEventDispatch::Invocation(invocation)) => {
                    self.start_remote_event(invocation)
                }
                Err(error) => {
                    failure = Some(rejection("Error", error.message));
                    break;
                }
            }
        }
        if !lifetime.is_cancelled() {
            let rejection = failure.unwrap_or_else(|| {
                rejection(
                    "Error",
                    "typert gateway: forwarded Remote event source ended unexpectedly",
                )
            });
            self.finish_failed_registration(&registration_id, rejection);
        }
    }

    fn finish_failed_registration(&self, registration_id: &str, rejection: RemoteEventRejection) {
        let close = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            if state
                .registration
                .as_ref()
                .is_none_or(|registration| registration.id != registration_id)
            {
                return;
            }
            state.registration = None;
            true
        };
        if close {
            self.close_remote_events(rejection);
        }
    }

    fn broadcast_remote_event(&self, frame: TypertRemoteEventFrame) {
        if frame.event.is_empty() {
            // Invalid source data is contained: no client receives a malformed notification.
            return;
        }
        let event_name = frame.event.clone();
        let event_args = frame.args.clone();
        let wire = json!({ "type": "emit", "event": event_name, "args": event_args });
        let recipients = {
            let Ok(state) = self.state.lock() else { return };
            state
                .clients
                .iter()
                .map(|(id, client)| {
                    (
                        id.clone(),
                        client.answers,
                        client.principal.clone(),
                        client.sender.clone(),
                    )
                })
                .collect::<Vec<_>>()
        };
        let mut resolved_resources: Option<
            Option<Vec<crate::units::u001::types::RemoteAccessResource>>,
        > = None;
        for (_, answers, principal, sender) in recipients {
            if !answers {
                if resolved_resources.is_none() {
                    let reader_args = frame
                        .args
                        .iter()
                        .cloned()
                        .map(ResourceArgument::Value)
                        .collect::<Vec<_>>();
                    resolved_resources =
                        Some(event_resources(frame.resources.as_ref(), &reader_args));
                }
                let Some(Some(resources)) = resolved_resources.as_ref() else {
                    continue;
                };
                let allowed = self.remote_access.as_ref().is_some_and(|access| {
                    access.decide(
                        &principal,
                        &format!("event:{}", frame.event),
                        resources,
                        None,
                    ) == RemoteAccessDecision::Allow
                });
                if !allowed {
                    continue;
                }
            }
            let _ = sender.send(wire.clone());
        }
    }

    fn start_remote_event(&self, mut invocation: TypertRemoteEventInvocation) {
        if invocation.event.is_empty() {
            invocation.continuation.reject(rejection(
                "TypeError",
                "typert gateway: Remote event name must be a nonempty string",
            ));
            return;
        }
        if invocation.agent_id.is_empty() {
            invocation.continuation.reject(rejection(
                "TypeError",
                "typert gateway: scoped Remote events require a non-empty Agent identity",
            ));
            return;
        }
        if invocation.context_released.is_cancelled() {
            invocation
                .continuation
                .resolve(TypertRemoteEventOutcome::Next);
            return;
        }
        let id = {
            let Ok(state) = self.state.lock() else {
                invocation.continuation.reject(rejection(
                    "Error",
                    "api gateway: Remote event state poisoned",
                ));
                return;
            };
            let mut id = uuid::Uuid::new_v4().to_string();
            while state.pending.contains_key(&id) {
                id = uuid::Uuid::new_v4().to_string();
            }
            id
        };
        let watcher_stop = CancelToken::new();
        let pending = PendingEntry {
            event: invocation.event.clone(),
            agent_id: invocation.agent_id.clone(),
            request: invocation.request.clone(),
            continuation: invocation.continuation,
            deliveries: HashSet::new(),
            watcher_stop: watcher_stop.clone(),
        };
        let clients = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            state.pending.insert(id.clone(), pending);
            state
                .clients
                .iter()
                .filter(|(_, client)| client.answers)
                .map(|(client_id, _)| client_id.clone())
                .collect::<Vec<_>>()
        };
        {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            for client_id in clients {
                deliver_pending_locked(&mut state, &id, &client_id);
            }
        }
        let broker = self.clone();
        let pending_id = id.clone();
        let context_released = invocation.context_released.clone();
        let signal = invocation.signal.clone();
        tokio::spawn(async move {
            let mut waits = vec![
                cancel_wait(context_released.clone()),
                cancel_wait(watcher_stop.clone()),
            ];
            if let Some(signal) = signal {
                waits.push(cancel_wait(signal));
            }
            let _ = futures::future::select_all(waits).await;
            if watcher_stop.is_cancelled() {
                return;
            }
            broker.cancel_remote_event(
                &pending_id,
                rejection(
                    "Error",
                    if context_released.is_cancelled() {
                        "typert gateway: Remote event Agent Context was released"
                    } else {
                        "typert gateway: Remote event was cancelled"
                    },
                ),
            );
        });
    }

    fn settle_remote_event(&self, event_id: &str, outcome: TypertRemoteEventOutcome) {
        let Some(mut pending) = self.finish_remote_event(event_id) else {
            return;
        };
        pending.continuation.resolve(outcome);
    }

    /// Cancel one pending event with a rejection. Public so cancellation-owning integration can forward disposal.
    pub fn cancel_remote_event(&self, event_id: &str, rejection: RemoteEventRejection) {
        let Some(mut pending) = self.finish_remote_event(event_id) else {
            return;
        };
        pending.continuation.reject(rejection);
    }

    fn finish_remote_event(&self, event_id: &str) -> Option<PendingEntry> {
        let (pending, cancellation_senders) = {
            let Ok(mut state) = self.state.lock() else {
                return None;
            };
            let pending = state.pending.remove(event_id)?;
            let senders = pending
                .deliveries
                .iter()
                .filter_map(|client_id| {
                    if let Some(client) = state.clients.get_mut(client_id) {
                        client.deliveries.remove(event_id);
                        Some(client.sender.clone())
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>();
            (pending, senders)
        };
        pending.watcher_stop.cancel("Remote event settled");
        let cancellation = json!({ "type": "cancel", "eventId": event_id });
        for sender in cancellation_senders {
            let _ = sender.send(cancellation.clone());
        }
        Some(pending)
    }

    fn close_remote_events(&self, rejection: RemoteEventRejection) {
        let (pending, clients) = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            let pending = state
                .pending
                .drain()
                .map(|(id, pending)| (id, pending))
                .collect::<Vec<_>>();
            let clients = state
                .clients
                .drain()
                .map(|(_, client)| client)
                .collect::<Vec<_>>();
            (pending, clients)
        };
        for (id, mut pending) in pending {
            pending.watcher_stop.cancel("Remote event source closed");
            pending.continuation.reject(rejection.clone());
            let _ = id;
        }
        for client in clients {
            client.signal.cancel("Remote event source closed");
            drop(client.sender);
        }
    }

    fn remove_remote_event_client(&self, client_id: &str) {
        let client = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            let client = state.clients.remove(client_id);
            if client.is_some() {
                for pending in state.pending.values_mut() {
                    pending.deliveries.remove(client_id);
                }
            }
            client
        };
        if let Some(client) = client {
            client.signal.cancel("Remote event client removed");
        }
    }
}

fn deliver_pending_locked(state: &mut BrokerState, pending_id: &str, client_id: &str) {
    let Some(pending) = state.pending.get_mut(pending_id) else {
        return;
    };
    if !pending.deliveries.insert(client_id.to_owned()) {
        return;
    }
    let frame = json!({
        "type": "waterfall",
        "event": pending.event,
        "eventId": pending_id,
        "agentId": pending.agent_id,
        "request": Value::Object(pending.request.clone()),
    });
    let Some(client) = state.clients.get_mut(client_id) else {
        pending.deliveries.remove(client_id);
        return;
    };
    client.deliveries.insert(pending_id.to_owned());
    let _ = client.sender.send(frame);
}

fn validate_event_stream_payload(payload: &Value) -> Result<(), RemoteFailure> {
    let valid = payload.as_object().is_some_and(|object| {
        object.len() == 1
            && object
                .get("args")
                .and_then(Value::as_object)
                .is_some_and(|args| args.is_empty())
    });
    if valid {
        Ok(())
    } else {
        Err(gateway_failure(
            "gateway/arguments-invalid",
            "forwarded Remote event stream requires an empty args object",
        ))
    }
}

fn gateway_failure(code: &str, message: &str) -> RemoteFailure {
    let mut details = Map::new();
    details.insert(
        "endpoint".to_owned(),
        Value::String(REMOTE_EVENT_STREAM_ENDPOINT.to_owned()),
    );
    RemoteFailure::with_details(
        code,
        format!("typert gateway: {REMOTE_EVENT_STREAM_ENDPOINT}: {message}"),
        details,
    )
}

fn rejection(name: &str, message: impl Into<String>) -> RemoteEventRejection {
    RemoteEventRejection {
        name: name.to_owned(),
        message: message.into(),
        code: None,
        details: None,
    }
}

fn cancel_wait(token: CancelToken) -> futures::future::BoxFuture<'static, ()> {
    async move {
        token.wait().await;
    }
    .boxed()
}

fn spawn_combined_cancel(target: CancelToken, sources: Vec<CancelToken>) {
    tokio::spawn(async move {
        let mut waits = sources.into_iter().map(cancel_wait).collect::<Vec<_>>();
        waits.push(cancel_wait(target.clone()));
        let _ = futures::future::select_all(waits).await;
        if !target.is_cancelled() {
            target.cancel("Remote event client lifetime ended");
        }
    });
}

/// Client event-generation stream. The first item is always `ready`; later items
/// are queued in push order. Dropping the stream is the half-close/detach path.
pub struct RemoteEventClientStream {
    broker: RemoteEventBroker,
    client_id: String,
    ready: Option<Value>,
    receiver: mpsc::UnboundedReceiver<Value>,
    lifetime: CancelToken,
}

impl futures::Stream for RemoteEventClientStream {
    type Item = Value;

    fn poll_next(
        mut self: Pin<&mut Self>,
        context: &mut TaskContext<'_>,
    ) -> Poll<Option<Self::Item>> {
        if let Some(ready) = self.ready.take() {
            return Poll::Ready(Some(ready));
        }
        if self.lifetime.is_cancelled() {
            return Poll::Ready(None);
        }
        self.receiver.poll_recv(context)
    }
}

impl Drop for RemoteEventClientStream {
    fn drop(&mut self) {
        self.broker.remove_remote_event_client(&self.client_id);
    }
}

/// Disposer returned for one registered event source. Dropping without awaiting
/// detaches the registration synchronously; [`Self::dispose`] also waits for its consumer.
pub struct RemoteEventSourceRegistration {
    id: String,
    broker: RemoteEventBroker,
    task: Option<JoinHandle<()>>,
}

impl RemoteEventSourceRegistration {
    /// Remove this exact source, cancel active streams, reject pending events, and wait for quiescence.
    pub async fn dispose(mut self) {
        self.detach();
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }

    fn detach(&mut self) {
        let removed = {
            let Ok(mut state) = self.broker.state.lock() else {
                return;
            };
            if state
                .registration
                .as_ref()
                .is_none_or(|registration| registration.id != self.id)
            {
                false
            } else if let Some(registration) = state.registration.take() {
                registration
                    .lifetime
                    .cancel("forwarded Remote event source was removed");
                true
            } else {
                false
            }
        };
        if removed {
            let rejection = rejection(
                "Error",
                "typert gateway: forwarded Remote event source was removed",
            );
            self.broker.close_remote_events(rejection);
        }
    }
}

impl Drop for RemoteEventSourceRegistration {
    fn drop(&mut self) {
        self.detach();
    }
}
