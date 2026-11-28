//! Worker-owned routing between synthetic Client contexts and source generations.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use dsh_prelude::serde_json::Value;
use dsh_prelude::tokio::{self, sync::oneshot};
use dsh_prelude::uuid::Uuid;

use crate::units::u046a::cdp::{
    ClientRuntimeCapability, ClientRuntimeCommand, ClientRuntimeError, ClientRuntimeFrame,
    ClientRuntimeOutcome, ClientRuntimeResult, INSPECTOR_PROTOCOL_VERSION,
};
use crate::units::u046a::ids::{
    ClientRemoteObjectHandle, ClientRuntimeRequestId, ClientRuntimeSessionId,
};
use crate::units::u046a::protocol::InspectorSourceDescriptor;
use crate::units::u046b::hub::InspectorSourceEvent;
use crate::units::u062b::observation::{
    ClientConsoleEventFrame, RuntimeConsoleBackendEvent, WorkerToSourceFrame,
};

/// One connected projection of a Client realm into a synthetic CDP execution context.
#[derive(Clone, Debug, PartialEq)]
pub struct ClientRuntimeTarget {
    pub context_id: i64,
    pub unique_context_id: String,
    pub source: InspectorSourceDescriptor,
    pub capability: ClientRuntimeCapability,
}

/// Runtime target admission or removal.
#[derive(Clone, Debug, PartialEq)]
pub enum ClientRuntimeTargetEvent {
    Opened { target: ClientRuntimeTarget },
    Closed { target: ClientRuntimeTarget },
}

/// Error returned deliberately by the Client Runtime executor or by router settlement.
#[derive(Clone, Debug, PartialEq)]
pub struct ClientRuntimeRemoteError {
    pub code: Option<crate::units::u046a::cdp::ClientRuntimeErrorCode>,
    pub message: String,
}

impl ClientRuntimeRemoteError {
    pub fn transport(message: impl Into<String>) -> Self {
        Self {
            code: None,
            message: message.into(),
        }
    }

    pub fn remote(error: &ClientRuntimeError) -> Self {
        Self {
            code: Some(error.code.clone()),
            message: error.message.clone(),
        }
    }
}

impl fmt::Display for ClientRuntimeRemoteError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ClientRuntimeRemoteError {}

/// Source transport surface needed by the Runtime router. The source registry integration
/// implements this by validating the active generation and writing one bounded carrier frame.
pub trait ClientRuntimeSourceTransport: Send + Sync {
    fn send(
        &self,
        source: &InspectorSourceDescriptor,
        frame: WorkerToSourceFrame,
    ) -> Result<bool, String>;
}

type ConsoleListener =
    Arc<dyn Fn(&RuntimeConsoleBackendEvent<ClientRemoteObjectHandle>) + Send + Sync>;
type TargetListener = Arc<dyn Fn(&ClientRuntimeTargetEvent) + Send + Sync>;

struct PendingRequest {
    target: ClientRuntimeTarget,
    session_id: ClientRuntimeSessionId,
    op: String,
    sender: oneshot::Sender<Result<ClientRuntimeResult, ClientRuntimeRemoteError>>,
}

#[derive(Clone)]
struct ConsoleSubscription {
    id: usize,
    target: ClientRuntimeTarget,
    session_id: ClientRuntimeSessionId,
    listener: ConsoleListener,
}

#[derive(Default)]
struct RouterState {
    targets_by_source: HashMap<String, ClientRuntimeTarget>,
    target_order: Vec<String>,
    pending: HashMap<ClientRuntimeRequestId, PendingRequest>,
    console_subscriptions: HashMap<usize, ConsoleSubscription>,
    listeners: HashMap<usize, TargetListener>,
    next_context_id: i64,
    next_subscription_id: usize,
    next_listener_id: usize,
    closed: bool,
}

/// Runtime context registry and correlated Worker-to-Client request owner.
pub struct ClientRuntimeRouter {
    transport: Arc<dyn ClientRuntimeSourceTransport>,
    timeout_ms: u64,
    state: Arc<Mutex<RouterState>>,
}

impl ClientRuntimeRouter {
    pub fn new(transport: Arc<dyn ClientRuntimeSourceTransport>, timeout_ms: u64) -> Self {
        Self {
            transport,
            timeout_ms,
            state: Arc::new(Mutex::new(RouterState {
                next_context_id: -1,
                ..RouterState::default()
            })),
        }
    }

    /// Snapshot all active Client execution contexts in admission order.
    pub fn targets(&self) -> Vec<ClientRuntimeTarget> {
        let state = self
            .state
            .lock()
            .expect("Client Runtime router state poisoned");
        state
            .target_order
            .iter()
            .filter_map(|key| state.targets_by_source.get(key).cloned())
            .collect()
    }

    /// Resolve the Client target for one active source generation.
    pub fn by_source(&self, source: &InspectorSourceDescriptor) -> Option<ClientRuntimeTarget> {
        self.state
            .lock()
            .expect("Client Runtime router state poisoned")
            .targets_by_source
            .get(source.source_id.as_str())
            .filter(|target| target.source.generation == source.generation)
            .cloned()
    }

    /// Subscribe to synthetic execution-context lifecycle.
    pub fn subscribe(&self, listener: TargetListener) -> ClientRuntimeTargetSubscriptionGuard {
        let id = {
            let mut state = self
                .state
                .lock()
                .expect("Client Runtime router state poisoned");
            let id = state.next_listener_id;
            state.next_listener_id += 1;
            state.listeners.insert(id, listener);
            id
        };
        ClientRuntimeTargetSubscriptionGuard {
            state: Arc::downgrade(&self.state),
            id,
            active: true,
        }
    }

    /// Enable Console events for one Client realm and DevTools session.
    pub fn subscribe_console(
        &self,
        target: ClientRuntimeTarget,
        session_id: ClientRuntimeSessionId,
        listener: ConsoleListener,
    ) -> Result<ClientConsoleSubscriptionGuard, ClientRuntimeRemoteError> {
        let sent = self.transport.send(
            &target.source,
            WorkerToSourceFrame::ClientConsoleControl(
                crate::units::u062b::observation::ClientConsoleControlFrame {
                    v: INSPECTOR_PROTOCOL_VERSION,
                    t: "client-console/enable".to_owned(),
                    source_id: target.source.source_id.clone(),
                    generation: target.source.generation.clone(),
                    session_id: session_id.clone(),
                },
            ),
        );
        if !matches!(sent, Ok(true)) {
            return Err(ClientRuntimeRemoteError::transport(
                "Client Console source disconnected before enable",
            ));
        }
        let id = {
            let mut state = self
                .state
                .lock()
                .expect("Client Runtime router state poisoned");
            let id = state.next_subscription_id;
            state.next_subscription_id += 1;
            state.console_subscriptions.insert(
                id,
                ConsoleSubscription {
                    id,
                    target: target.clone(),
                    session_id: session_id.clone(),
                    listener,
                },
            );
            id
        };
        Ok(ClientConsoleSubscriptionGuard {
            state: Arc::downgrade(&self.state),
            transport: self.transport.clone(),
            id,
            target,
            session_id,
            active: true,
        })
    }

    /// Execute one typed command in its currently active source generation.
    pub async fn request(
        &self,
        target: ClientRuntimeTarget,
        session_id: ClientRuntimeSessionId,
        command: ClientRuntimeCommand,
    ) -> Result<ClientRuntimeResult, ClientRuntimeRemoteError> {
        {
            let state = self
                .state
                .lock()
                .expect("Client Runtime router state poisoned");
            if state.closed
                || state
                    .targets_by_source
                    .get(target.source.source_id.as_str())
                    != Some(&target)
            {
                return Err(ClientRuntimeRemoteError::transport(
                    "Client execution context is no longer available",
                ));
            }
        }
        let request_id = ClientRuntimeRequestId::new(Uuid::new_v4().to_string())
            .map_err(ClientRuntimeRemoteError::transport)?;
        let op = runtime_command_op(&command).to_owned();
        let (sender, receiver) = oneshot::channel();
        {
            let mut state = self
                .state
                .lock()
                .expect("Client Runtime router state poisoned");
            state.pending.insert(
                request_id.clone(),
                PendingRequest {
                    target: target.clone(),
                    session_id: session_id.clone(),
                    op: op.clone(),
                    sender,
                },
            );
        }
        let timeout_state = Arc::downgrade(&self.state);
        let timeout_transport = self.transport.clone();
        let timeout_target = target.clone();
        let timeout_session = session_id.clone();
        let timeout_request = request_id.clone();
        let timeout_ms = self.timeout_ms;
        let timeout_op = op.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(timeout_ms)).await;
            let Some(state) = timeout_state.upgrade() else {
                return;
            };
            let pending = {
                let mut state = state.lock().expect("Client Runtime router state poisoned");
                state.pending.remove(&timeout_request)
            };
            if let Some(pending) = pending {
                send_runtime_cancel(
                    timeout_transport.as_ref(),
                    &timeout_target.source,
                    &timeout_session,
                    &timeout_request,
                );
                let _ = pending
                    .sender
                    .send(Err(ClientRuntimeRemoteError::transport(format!(
                        "Client Runtime {timeout_op} timed out after {timeout_ms}ms"
                    ))));
            }
        });
        let frame = ClientRuntimeFrame::Request {
            v: INSPECTOR_PROTOCOL_VERSION,
            source_id: target.source.source_id.clone(),
            generation: target.source.generation.clone(),
            session_id: session_id.clone(),
            request_id: request_id.clone(),
            command,
        };
        match self
            .transport
            .send(&target.source, WorkerToSourceFrame::ClientRuntime(frame))
        {
            Ok(true) => {}
            Ok(false) => {
                self.reject_pending(
                    &request_id,
                    ClientRuntimeRemoteError::transport(
                        "Client execution context disconnected before dispatch",
                    ),
                );
            }
            Err(error) => {
                self.reject_pending(&request_id, ClientRuntimeRemoteError::transport(error));
            }
        }
        receiver.await.unwrap_or_else(|_| {
            Err(ClientRuntimeRemoteError::transport(
                "Client Runtime router closed",
            ))
        })
    }

    /// Close one realm-local Runtime session without notifying sibling Client realms.
    pub fn close_target_session(
        &self,
        target: &ClientRuntimeTarget,
        session_id: &ClientRuntimeSessionId,
    ) {
        let mut state = self
            .state
            .lock()
            .expect("Client Runtime router state poisoned");
        let request_ids: Vec<_> = state
            .pending
            .iter()
            .filter(|(_, pending)| pending.target == *target && pending.session_id == *session_id)
            .map(|(request_id, _)| request_id.clone())
            .collect();
        drop(state);
        for request_id in request_ids {
            self.reject_pending(
                &request_id,
                ClientRuntimeRemoteError::transport("DevTools Runtime session closed"),
            );
        }
        let mut state = self
            .state
            .lock()
            .expect("Client Runtime router state poisoned");
        state.console_subscriptions.retain(|_, subscription| {
            !(subscription.target == *target && subscription.session_id == *session_id)
        });
        drop(state);
        let _ = self.transport.send(
            &target.source,
            WorkerToSourceFrame::ClientRuntime(ClientRuntimeFrame::SessionClosed {
                v: INSPECTOR_PROTOCOL_VERSION,
                source_id: target.source.source_id.clone(),
                generation: target.source.generation.clone(),
                session_id: session_id.clone(),
            }),
        );
    }

    /// Stop routing and reject every outstanding operation.
    pub fn close(&self) {
        let request_ids = {
            let mut state = self
                .state
                .lock()
                .expect("Client Runtime router state poisoned");
            if state.closed {
                return;
            }
            state.closed = true;
            state.pending.keys().cloned().collect::<Vec<_>>()
        };
        for request_id in request_ids {
            self.reject_pending(
                &request_id,
                ClientRuntimeRemoteError::transport("Client Runtime router closed"),
            );
        }
        let mut state = self
            .state
            .lock()
            .expect("Client Runtime router state poisoned");
        state.targets_by_source.clear();
        state.target_order.clear();
        state.console_subscriptions.clear();
        state.listeners.clear();
    }

    /// Consume one source registry event. This method is the integration point used by the Worker hub.
    pub fn receive_source_event(&self, event: &InspectorSourceEvent) {
        match event {
            InspectorSourceEvent::Opened { source } => self.open(source),
            InspectorSourceEvent::Closed { source, reason } => self.remove(source, reason),
            InspectorSourceEvent::ClientRuntimeResponse { source, frame } => {
                self.settle(source, frame)
            }
            InspectorSourceEvent::ClientConsoleEvent { source, frame } => {
                self.console_event_value(source, frame)
            }
            InspectorSourceEvent::ClientSourceResponse { .. } => {}
        }
    }

    fn open(&self, source: &InspectorSourceDescriptor) {
        let capability = source
            .capabilities
            .iter()
            .find_map(|capability| match capability {
                crate::units::u046a::protocol::InspectorSourceCapability::ClientRuntime {
                    origin,
                } => Some(ClientRuntimeCapability {
                    origin: origin.clone(),
                }),
                _ => None,
            });
        let Some(capability) = capability else { return };
        let (target, listeners) = {
            let mut state = self
                .state
                .lock()
                .expect("Client Runtime router state poisoned");
            if state.closed {
                return;
            }
            let context_id = state.next_context_id;
            state.next_context_id -= 1;
            let target = ClientRuntimeTarget {
                context_id,
                unique_context_id: format!("dsh-client:{}:{}", source.source_id, source.generation),
                source: source.clone(),
                capability,
            };
            let key = source.source_id.to_string();
            if !state.targets_by_source.contains_key(&key) {
                state.target_order.push(key.clone());
            }
            state.targets_by_source.insert(key, target.clone());
            (
                target,
                state.listeners.values().cloned().collect::<Vec<_>>(),
            )
        };
        emit_target_event(&listeners, &ClientRuntimeTargetEvent::Opened { target });
    }

    fn remove(&self, source: &InspectorSourceDescriptor, reason: &str) {
        let (target, listeners) = {
            let mut state = self
                .state
                .lock()
                .expect("Client Runtime router state poisoned");
            let Some(target) = state
                .targets_by_source
                .get(source.source_id.as_str())
                .cloned()
            else {
                return;
            };
            if target.source.generation != source.generation {
                return;
            }
            state.targets_by_source.remove(source.source_id.as_str());
            state
                .target_order
                .retain(|key| key != source.source_id.as_str());
            state
                .console_subscriptions
                .retain(|_, subscription| subscription.target != target);
            (
                target,
                state.listeners.values().cloned().collect::<Vec<_>>(),
            )
        };
        let request_ids: Vec<_> = {
            let state = self
                .state
                .lock()
                .expect("Client Runtime router state poisoned");
            state
                .pending
                .iter()
                .filter(|(_, pending)| pending.target == target)
                .map(|(request_id, _)| request_id.clone())
                .collect()
        };
        for request_id in request_ids {
            self.reject_pending(
                &request_id,
                ClientRuntimeRemoteError::transport(format!(
                    "Client execution context closed: {reason}"
                )),
            );
        }
        emit_target_event(&listeners, &ClientRuntimeTargetEvent::Closed { target });
    }

    fn console_event_value(&self, source: &InspectorSourceDescriptor, value: &Value) {
        let frame: ClientConsoleEventFrame = match serde_json::from_value(value.clone()) {
            Ok(frame) => frame,
            Err(_) => return,
        };
        self.console_event(source, &frame);
    }

    fn console_event(&self, source: &InspectorSourceDescriptor, frame: &ClientConsoleEventFrame) {
        let subscriptions = {
            let state = self
                .state
                .lock()
                .expect("Client Runtime router state poisoned");
            let Some(target) = state.targets_by_source.get(source.source_id.as_str()) else {
                return;
            };
            if target.source.generation != source.generation {
                return;
            }
            state
                .console_subscriptions
                .values()
                .filter(|subscription| {
                    subscription.target == *target && subscription.session_id == frame.session_id
                })
                .cloned()
                .collect::<Vec<_>>()
        };
        for subscription in subscriptions {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                (subscription.listener)(&frame.event);
            }));
        }
    }

    fn settle(&self, source: &InspectorSourceDescriptor, frame: &ClientRuntimeFrame) {
        let ClientRuntimeFrame::Response {
            source_id: _,
            generation: _,
            session_id,
            request_id,
            outcome,
            ..
        } = frame
        else {
            return;
        };
        let pending_snapshot = {
            let state = self
                .state
                .lock()
                .expect("Client Runtime router state poisoned");
            state.pending.get(request_id).map(|pending| {
                (
                    pending.target.clone(),
                    pending.session_id.clone(),
                    pending.op.clone(),
                )
            })
        };
        let Some((target, pending_session, pending_op)) = pending_snapshot else {
            send_runtime_cancel(self.transport.as_ref(), source, session_id, request_id);
            return;
        };
        if target.source.source_id != source.source_id
            || target.source.generation != source.generation
            || pending_session != *session_id
        {
            send_runtime_cancel(self.transport.as_ref(), source, session_id, request_id);
            send_runtime_cancel(
                self.transport.as_ref(),
                &target.source,
                &pending_session,
                request_id,
            );
            self.reject_pending(
                request_id,
                ClientRuntimeRemoteError::transport("Client Runtime response correlation mismatch"),
            );
            return;
        }
        match outcome {
            ClientRuntimeOutcome::Err { error, .. } => {
                self.acknowledge_client_response(source, session_id, request_id);
                self.reject_pending(request_id, ClientRuntimeRemoteError::remote(error));
            }
            ClientRuntimeOutcome::Ok { result, .. } => {
                if runtime_result_op(result) != pending_op {
                    send_runtime_cancel(self.transport.as_ref(), source, session_id, request_id);
                    self.reject_pending(
                        request_id,
                        ClientRuntimeRemoteError::transport(format!(
                            "Client Runtime response op {} does not match {pending_op}",
                            runtime_result_op(result)
                        )),
                    );
                    return;
                }
                if !self.acknowledge_client_response(source, session_id, request_id) {
                    self.reject_pending(
                        request_id,
                        ClientRuntimeRemoteError::transport(
                            "Client execution context disconnected before acknowledgement",
                        ),
                    );
                    return;
                }
                let pending = {
                    let mut state = self
                        .state
                        .lock()
                        .expect("Client Runtime router state poisoned");
                    state.pending.remove(request_id)
                };
                if let Some(pending) = pending {
                    let _ = pending.sender.send(Ok(result.clone()));
                }
            }
        }
    }

    fn acknowledge_client_response(
        &self,
        source: &InspectorSourceDescriptor,
        session_id: &ClientRuntimeSessionId,
        request_id: &ClientRuntimeRequestId,
    ) -> bool {
        matches!(
            self.transport.send(
                source,
                WorkerToSourceFrame::ClientRuntime(ClientRuntimeFrame::ResponseAcknowledged {
                    v: INSPECTOR_PROTOCOL_VERSION,
                    source_id: source.source_id.clone(),
                    generation: source.generation.clone(),
                    session_id: session_id.clone(),
                    request_id: request_id.clone(),
                }),
            ),
            Ok(true)
        )
    }

    fn reject_pending(&self, request_id: &ClientRuntimeRequestId, error: ClientRuntimeRemoteError) {
        let pending = {
            let mut state = self
                .state
                .lock()
                .expect("Client Runtime router state poisoned");
            state.pending.remove(request_id)
        };
        if let Some(pending) = pending {
            let _ = pending.sender.send(Err(error));
        }
    }
}

/// RAII disposer returned by `subscribe`.
pub struct ClientRuntimeTargetSubscriptionGuard {
    state: Weak<Mutex<RouterState>>,
    id: usize,
    active: bool,
}

impl ClientRuntimeTargetSubscriptionGuard {
    pub fn unsubscribe(mut self) {
        self.dispose();
    }

    fn dispose(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        if let Some(state) = self.state.upgrade() {
            state
                .lock()
                .expect("Client Runtime router state poisoned")
                .listeners
                .remove(&self.id);
        }
    }
}

impl Drop for ClientRuntimeTargetSubscriptionGuard {
    fn drop(&mut self) {
        self.dispose();
    }
}

/// RAII disposer returned by `subscribe_console`.
pub struct ClientConsoleSubscriptionGuard {
    state: Weak<Mutex<RouterState>>,
    transport: Arc<dyn ClientRuntimeSourceTransport>,
    id: usize,
    target: ClientRuntimeTarget,
    session_id: ClientRuntimeSessionId,
    active: bool,
}

impl ClientConsoleSubscriptionGuard {
    pub fn disable(mut self) {
        self.dispose();
    }

    fn dispose(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        if let Some(state) = self.state.upgrade() {
            state
                .lock()
                .expect("Client Runtime router state poisoned")
                .console_subscriptions
                .remove(&self.id);
        }
        let _ = self.transport.send(
            &self.target.source,
            WorkerToSourceFrame::ClientConsoleControl(
                crate::units::u062b::observation::ClientConsoleControlFrame {
                    v: INSPECTOR_PROTOCOL_VERSION,
                    t: "client-console/disable".to_owned(),
                    source_id: self.target.source.source_id.clone(),
                    generation: self.target.source.generation.clone(),
                    session_id: self.session_id.clone(),
                },
            ),
        );
    }
}

impl Drop for ClientConsoleSubscriptionGuard {
    fn drop(&mut self) {
        self.dispose();
    }
}

fn send_runtime_cancel(
    transport: &dyn ClientRuntimeSourceTransport,
    source: &InspectorSourceDescriptor,
    session_id: &ClientRuntimeSessionId,
    request_id: &ClientRuntimeRequestId,
) {
    let _ = transport.send(
        source,
        WorkerToSourceFrame::ClientRuntime(ClientRuntimeFrame::Cancel {
            v: INSPECTOR_PROTOCOL_VERSION,
            source_id: source.source_id.clone(),
            generation: source.generation.clone(),
            session_id: session_id.clone(),
            request_id: request_id.clone(),
        }),
    );
}

fn emit_target_event(listeners: &[TargetListener], event: &ClientRuntimeTargetEvent) {
    for listener in listeners {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            listener(event);
        }));
    }
}

fn runtime_command_op(command: &ClientRuntimeCommand) -> &'static str {
    match command {
        ClientRuntimeCommand::Evaluate { .. } => "evaluate",
        ClientRuntimeCommand::GetProperties { .. } => "get-properties",
        ClientRuntimeCommand::CallFunction { .. } => "call-function",
        ClientRuntimeCommand::AwaitPromise { .. } => "await-promise",
        ClientRuntimeCommand::ReleaseObject { .. } => "release-object",
        ClientRuntimeCommand::ReleaseObjectGroup { .. } => "release-object-group",
        ClientRuntimeCommand::GlobalLexicalScopeNames => "global-lexical-scope-names",
    }
}

fn runtime_result_op(result: &ClientRuntimeResult) -> &'static str {
    match result {
        ClientRuntimeResult::Evaluate { .. } => "evaluate",
        ClientRuntimeResult::GetProperties { .. } => "get-properties",
        ClientRuntimeResult::CallFunction { .. } => "call-function",
        ClientRuntimeResult::AwaitPromise { .. } => "await-promise",
        ClientRuntimeResult::ReleaseObject => "release-object",
        ClientRuntimeResult::ReleaseObjectGroup => "release-object-group",
        ClientRuntimeResult::GlobalLexicalScopeNames { .. } => "global-lexical-scope-names",
    }
}
