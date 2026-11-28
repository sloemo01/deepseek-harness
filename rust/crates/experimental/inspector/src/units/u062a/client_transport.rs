//! Client observation and Runtime endpoint state machine over the Worker ingest carrier.
//!
//! The browser oracle uses `WebSocket` events directly. In the native migration this module owns
//! the same ordered state transitions behind a small carrier trait; an integration adapter invokes
//! `handle_open`, `handle_message`, and `handle_close` from the actual socket event pump. No web
//! runtime is embedded in the product.

use std::collections::HashMap;
use std::sync::Arc;

use dsh_prelude::async_trait;
use dsh_prelude::serde_json::{self, Value};

use crate::units::u046a::cdp::{ClientRuntimeFrame, INSPECTOR_PROTOCOL_VERSION};
use crate::units::u046a::ids::{
    ClientRuntimeRequestId, ClientRuntimeSessionId, InspectorSourceGeneration, InspectorSourceId,
};
use crate::units::u046a::json::{json_byte_length, serializable_byte_length};
use crate::units::u046a::protocol::{InspectorSourceDescriptor, SourceOpenFrame};
use crate::units::u046b::control::InspectorClientBootstrap;
use crate::units::u062a::runtime::{ClientCancellation, ClientRuntimeExecutor};
use crate::units::u062b::observation::{
    ClientSourceError, ClientSourceErrorCode, ClientSourceOutcome, ClientSourceRequestFrame,
    ClientSourceResponseFrame, WorkerToSourceFrame, parse_worker_source_frame,
};

/// Browser network adapter currently publishes no topics.
pub const NETWORK_TOPICS: &[&str] = &[];

/// Minimal outbound/inbound WebSocket carrier surface used by the Client bridge.
pub trait ClientSocketCarrier: Send {
    fn is_open(&self) -> bool;
    fn send(&self, text: &str) -> Result<(), String>;
    fn close(&self, code: u16, reason: &str);
}

/// Socket factory supplied by the platform integration.
pub trait ClientSocketFactory: Send {
    fn connect(
        &self,
        endpoint: &str,
        protocol: &str,
    ) -> Result<Arc<dyn ClientSocketCarrier>, String>;
}

/// Bounded source publisher owned by the sibling buffer unit.
pub trait ClientPublisherControl: Send {
    fn connect(&self, socket: &Arc<dyn ClientSocketCarrier>, source: &InspectorSourceDescriptor);
    fn accept(&self, socket: &Arc<dyn ClientSocketCarrier>);
    fn replace(&self, socket: &Arc<dyn ClientSocketCarrier>);
    fn disconnect(&self, socket: &Arc<dyn ClientSocketCarrier>);
    fn close(&self);
}

/// Client realm snapshot producer.
pub trait ClientRealmSourceControl: Send {
    fn source_id(&self) -> InspectorSourceId;
    fn connect(&self, include_sources: bool) -> InspectorSourceDescriptor;
    fn close(&self);
}

/// Console enable/reset surface.
pub trait ClientConsoleControl: Send {
    fn reset(&self);
    fn enable(&self, session_id: &ClientRuntimeSessionId);
    fn disable(&self, session_id: &ClientRuntimeSessionId);
    fn close(&self);
}

/// Non-CDP query RPC surface.
pub trait ClientQueryRpcControl: Send {
    fn receive(&self, value: &Value) -> bool;
    fn connect_socket(
        &self,
        source: &InspectorSourceDescriptor,
        socket: &Arc<dyn ClientSocketCarrier>,
    );
    fn disconnect(&self, reason: &str);
    fn close(&self, reason: &str);
}

/// Reconnect lifecycle timer surface.
pub trait ClientLifecycleControl: Send {
    fn cancel_reconnect(&self);
    fn connected(&self);
    fn close(&self);
    fn reconnect(&self);
}

/// Read-only Client source catalog.
#[async_trait]
pub trait ClientSourceCatalogControl: Send {
    async fn execute(
        &self,
        command: &crate::units::u062b::observation::ClientSourceCommand,
        max_bytes: u64,
    ) -> Result<crate::units::u062b::observation::ClientSourceResult, ClientSourceError>;
}

#[derive(Clone)]
struct RuntimeOperation {
    id: u64,
    cancellation: ClientCancellation,
    session_id: ClientRuntimeSessionId,
}

/// Reconnecting Client source whose bounded queue never blocks page work.
pub struct ClientInspectorSource {
    bootstrap: InspectorClientBootstrap,
    publisher: Arc<dyn ClientPublisherControl>,
    realm_source: Arc<dyn ClientRealmSourceControl>,
    console: Arc<dyn ClientConsoleControl>,
    queries: Arc<dyn ClientQueryRpcControl>,
    lifecycle: Arc<dyn ClientLifecycleControl>,
    socket_factory: Arc<dyn ClientSocketFactory>,
    source_catalog: Option<Arc<dyn ClientSourceCatalogControl>>,
    runtime: ClientRuntimeExecutor,
    socket: Option<Arc<dyn ClientSocketCarrier>>,
    generation: Option<InspectorSourceGeneration>,
    source: Option<InspectorSourceDescriptor>,
    accepted: bool,
    closed: bool,
    suspended: bool,
    runtime_requests: HashMap<ClientRuntimeRequestId, RuntimeOperation>,
    next_runtime_operation: u64,
}

impl ClientInspectorSource {
    /// Claimed page identity, unchanged across transport reconnects.
    pub fn source_id(&self) -> InspectorSourceId {
        self.realm_source.source_id()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        bootstrap: InspectorClientBootstrap,
        publisher: Arc<dyn ClientPublisherControl>,
        realm_source: Arc<dyn ClientRealmSourceControl>,
        console: Arc<dyn ClientConsoleControl>,
        queries: Arc<dyn ClientQueryRpcControl>,
        lifecycle: Arc<dyn ClientLifecycleControl>,
        socket_factory: Arc<dyn ClientSocketFactory>,
        source_catalog: Option<Arc<dyn ClientSourceCatalogControl>>,
        runtime: ClientRuntimeExecutor,
    ) -> Self {
        let mut source = Self {
            bootstrap,
            publisher,
            realm_source,
            console,
            queries,
            lifecycle,
            socket_factory,
            source_catalog,
            runtime,
            socket: None,
            generation: None,
            source: None,
            accepted: false,
            closed: false,
            suspended: false,
            runtime_requests: HashMap::new(),
            next_runtime_operation: 1,
        };
        source.connect();
        source
    }

    /// Permanently stop reconnecting and close the active source generation.
    pub fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.lifecycle.close();
        self.disconnect("Client source closed");
        self.console.close();
        self.queries.close("Inspector Client source closed");
        self.publisher.close();
        self.realm_source.close();
    }

    /// pagehide equivalent: suspend reconnection and close the current generation.
    pub fn page_hide(&mut self) {
        self.suspended = true;
        self.lifecycle.cancel_reconnect();
        self.disconnect("Client page hidden");
    }

    /// pageshow equivalent: resume exactly one reconnect.
    pub fn page_show(&mut self) {
        if !self.suspended || self.closed {
            return;
        }
        self.suspended = false;
        self.connect();
    }

    /// Establish a new source generation and carrier. The platform socket adapter must invoke
    /// the `handle_*` methods below for events belonging to the returned carrier.
    pub fn connect(&mut self) {
        if self.closed || self.suspended {
            return;
        }
        self.console.reset();
        self.cancel_runtime_requests();
        self.runtime.reset();
        self.queries
            .disconnect("Inspector Client source reconnecting");
        let source = self.realm_source.connect(self.source_catalog.is_some());
        let generation = source.generation.clone();
        let socket = match self
            .socket_factory
            .connect(&self.bootstrap.endpoint, &self.bootstrap.protocol)
        {
            Ok(socket) => socket,
            Err(_) => {
                self.lifecycle.reconnect();
                return;
            }
        };
        self.socket = Some(socket.clone());
        self.generation = Some(generation);
        self.accepted = false;
        self.source = Some(source.clone());
        self.publisher.connect(&socket, &source);
    }

    /// Socket open event: send the exact initial source handshake.
    pub fn handle_open(&self) {
        let Some(socket) = &self.socket else { return };
        let Some(generation) = &self.generation else {
            return;
        };
        if self.closed {
            return;
        }
        let mut source = self
            .source
            .clone()
            .unwrap_or_else(|| InspectorSourceDescriptor {
                source_id: self.source_id(),
                generation: generation.clone(),
                kind: crate::units::u046a::protocol::InspectorSourceKind::Client,
                label: "Client".to_owned(),
                time_origin_ms: 0.0,
                capabilities: Vec::new(),
            });
        source.generation = generation.clone();
        let mut topics = vec!["*".to_owned()];
        topics.extend(NETWORK_TOPICS.iter().map(|topic| (*topic).to_owned()));
        let frame = SourceOpenFrame {
            v: INSPECTOR_PROTOCOL_VERSION,
            t: "source/open".to_owned(),
            source,
            topics,
        };
        if let Ok(text) = serde_json::to_string(&frame) {
            let _ = socket.send(&text);
        }
    }

    /// Socket close event: reset generation-scoped state and schedule reconnect.
    pub fn handle_close(&mut self) {
        if self.closed {
            return;
        }
        if let Some(socket) = self.socket.take() {
            self.publisher.disconnect(&socket);
        }
        self.accepted = false;
        self.console.reset();
        self.cancel_runtime_requests();
        self.runtime.reset();
        self.queries
            .disconnect("Inspector Client source disconnected");
        self.lifecycle.reconnect();
    }

    /// Process one text frame. Invalid input closes only this carrier with code 1008.
    pub async fn handle_message(&mut self, text: &str) {
        let Some(socket) = self.socket.clone() else {
            return;
        };
        let Some(generation) = self.generation.clone() else {
            return;
        };
        if text.len() > self.bootstrap.max_frame_bytes as usize {
            let _ = socket.close(1008, "invalid Worker control frame");
            return;
        }
        let value: Value = match serde_json::from_str(text) {
            Ok(value) => value,
            Err(_) => {
                socket.close(1008, "invalid Worker control frame");
                return;
            }
        };
        if self.queries.receive(&value) {
            return;
        }
        let frame = match parse_worker_source_frame(&value) {
            Ok(frame) => frame,
            Err(_) => {
                socket.close(1008, "invalid Worker control frame");
                return;
            }
        };
        if !matches!(frame, WorkerToSourceFrame::SourceRejected(_)) {
            let (source_id, frame_generation) = worker_frame_source(&frame);
            if source_id != self.source_id() || frame_generation != generation {
                return;
            }
        }
        match &frame {
            WorkerToSourceFrame::SourceAccepted(_) => {
                self.accepted = true;
                self.lifecycle.connected();
                if let Some(mut source) = self.source.clone() {
                    source.generation = generation.clone();
                    self.queries.connect_socket(&source, &socket);
                }
                self.publisher.accept(&socket);
            }
            WorkerToSourceFrame::SourceAppendAcknowledged(_) => {}
            WorkerToSourceFrame::SourceResnapshot(_) => self.publisher.replace(&socket),
            WorkerToSourceFrame::SourceRejected(_) => {
                socket.close(1008, "source rejected");
            }
            WorkerToSourceFrame::ClientRuntime(
                runtime_frame @ ClientRuntimeFrame::Request {
                    session_id,
                    request_id,
                    ..
                },
            ) => {
                if let Some(response) = self.execute_runtime(runtime_frame).await {
                    if self.closed
                        || !self
                            .socket
                            .as_ref()
                            .is_some_and(|current| Arc::ptr_eq(current, &socket))
                        || self.generation.as_ref() != Some(&generation)
                        || !socket.is_open()
                    {
                        self.cancel_runtime(session_id, request_id);
                    } else if let Ok(text) = serde_json::to_string(&response) {
                        let _ = socket.send(&text);
                    }
                }
            }
            WorkerToSourceFrame::ClientRuntime(ClientRuntimeFrame::Cancel {
                session_id,
                request_id,
                ..
            }) => self.cancel_runtime(session_id, request_id),
            WorkerToSourceFrame::ClientRuntime(ClientRuntimeFrame::ResponseAcknowledged {
                session_id,
                request_id,
                ..
            }) => self.acknowledge_runtime(session_id, request_id),
            WorkerToSourceFrame::ClientRuntime(ClientRuntimeFrame::SessionClosed {
                session_id,
                ..
            }) => {
                self.cancel_runtime_session(session_id);
                self.console.disable(session_id);
                self.runtime.close_session(session_id);
            }
            WorkerToSourceFrame::ClientRuntime(_) => {}
            WorkerToSourceFrame::ClientConsoleControl(control) => {
                if control.t == "client-console/enable" {
                    self.console.enable(&control.session_id);
                } else {
                    self.console.disable(&control.session_id);
                }
            }
            WorkerToSourceFrame::ClientSourceRequest(request) => {
                self.execute_source_request(&socket, &generation, request)
                    .await;
            }
            WorkerToSourceFrame::ClientSourceSessionClosed(_) => {}
        }
    }

    async fn execute_runtime(&mut self, frame: &ClientRuntimeFrame) -> Option<ClientRuntimeFrame> {
        let ClientRuntimeFrame::Request {
            session_id,
            request_id,
            ..
        } = frame
        else {
            return None;
        };
        let operation = RuntimeOperation {
            id: self.next_runtime_operation,
            cancellation: ClientCancellation::new(),
            session_id: session_id.clone(),
        };
        self.next_runtime_operation += 1;
        let operation_id = operation.id;
        let cancellation = operation.cancellation.clone();
        self.runtime_requests.insert(request_id.clone(), operation);
        let response = self.runtime.execute(frame, Some(cancellation), true).await;
        if self
            .runtime_requests
            .get(request_id)
            .is_none_or(|current| current.id != operation_id)
        {
            return None;
        }
        Some(response)
    }

    fn acknowledge_runtime(
        &mut self,
        session_id: &ClientRuntimeSessionId,
        request_id: &ClientRuntimeRequestId,
    ) {
        let Some(operation) = self.runtime_requests.get(request_id) else {
            return;
        };
        if operation.session_id != *session_id {
            return;
        }
        self.runtime_requests.remove(request_id);
        self.runtime.acknowledge(session_id, request_id);
    }

    fn cancel_runtime(
        &mut self,
        session_id: &ClientRuntimeSessionId,
        request_id: &ClientRuntimeRequestId,
    ) {
        let Some(operation) = self.runtime_requests.get(request_id) else {
            return;
        };
        if operation.session_id != *session_id {
            return;
        }
        let cancellation = operation.cancellation.clone();
        self.runtime_requests.remove(request_id);
        cancellation.abort();
        self.runtime.cancel(session_id, request_id);
    }

    fn cancel_runtime_session(&mut self, session_id: &ClientRuntimeSessionId) {
        let requests: Vec<_> = self
            .runtime_requests
            .iter()
            .filter(|(_, operation)| operation.session_id == *session_id)
            .map(|(request_id, operation)| (request_id.clone(), operation.cancellation.clone()))
            .collect();
        for (request_id, cancellation) in requests {
            cancellation.abort();
            self.runtime.cancel(session_id, &request_id);
            self.runtime_requests.remove(&request_id);
        }
    }

    fn cancel_runtime_requests(&mut self) {
        for (request_id, operation) in self.runtime_requests.drain() {
            operation.cancellation.abort();
            self.runtime.cancel(&operation.session_id, &request_id);
        }
    }

    async fn execute_source_request(
        &mut self,
        socket: &Arc<dyn ClientSocketCarrier>,
        generation: &InspectorSourceGeneration,
        frame: &ClientSourceRequestFrame,
    ) {
        let outcome = match &self.source_catalog {
            Some(catalog) => match catalog
                .execute(&frame.command, self.bootstrap.max_client_source_bytes)
                .await
            {
                Ok(result) => ClientSourceOutcome::Ok { ok: true, result },
                Err(error) => ClientSourceOutcome::Err { ok: false, error },
            },
            None => ClientSourceOutcome::Err {
                ok: false,
                error: ClientSourceError {
                    code: ClientSourceErrorCode::InvalidRequest,
                    message: "Client source catalog is unavailable".to_owned(),
                },
            },
        };
        let mut response = ClientSourceResponseFrame {
            v: INSPECTOR_PROTOCOL_VERSION,
            t: "client-sources/response".to_owned(),
            source_id: self.source_id(),
            generation: generation.clone(),
            session_id: frame.session_id.clone(),
            request_id: frame.request_id.clone(),
            outcome,
        };
        if serializable_byte_length(&response) > self.bootstrap.max_frame_bytes as usize {
            response.outcome = ClientSourceOutcome::Err {
                ok: false,
                error: ClientSourceError {
                    code: ClientSourceErrorCode::ResultTooLarge,
                    message: "Client source result exceeds the source-frame byte limit".to_owned(),
                },
            };
        }
        if self.closed
            || !self
                .socket
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, socket))
            || self.generation.as_ref() != Some(generation)
            || !socket.is_open()
        {
            return;
        }
        if let Ok(text) = serde_json::to_string(&response) {
            let _ = socket.send(&text);
        }
    }

    fn disconnect(&mut self, reason: &str) {
        let socket = self.socket.take();
        let generation = self.generation.take();
        let accepted = self.accepted;
        self.accepted = false;
        self.console.reset();
        self.cancel_runtime_requests();
        self.runtime.reset();
        self.queries.disconnect(reason);
        if let Some(socket) = socket {
            self.publisher.disconnect(&socket);
            if socket.is_open() && generation.is_some() && accepted {
                let frame = crate::units::u046a::protocol::SourceCloseFrame {
                    v: INSPECTOR_PROTOCOL_VERSION,
                    t: "source/close".to_owned(),
                    source_id: self.source_id(),
                    generation: generation.expect("checked above"),
                };
                if let Ok(text) = serde_json::to_string(&frame) {
                    let _ = socket.send(&text);
                }
            }
            socket.close(1000, reason);
        }
    }
}

fn worker_frame_source(
    frame: &WorkerToSourceFrame,
) -> (InspectorSourceId, InspectorSourceGeneration) {
    match frame {
        WorkerToSourceFrame::SourceAccepted(frame) => {
            (frame.source_id.clone(), frame.generation.clone())
        }
        WorkerToSourceFrame::SourceAppendAcknowledged(frame) => {
            (frame.source_id.clone(), frame.generation.clone())
        }
        WorkerToSourceFrame::SourceResnapshot(frame) => {
            (frame.source_id.clone(), frame.generation.clone())
        }
        WorkerToSourceFrame::SourceRejected(_) => unreachable!(),
        WorkerToSourceFrame::ClientConsoleControl(frame) => {
            (frame.source_id.clone(), frame.generation.clone())
        }
        WorkerToSourceFrame::ClientRuntime(frame) => match frame {
            ClientRuntimeFrame::Request {
                source_id,
                generation,
                ..
            }
            | ClientRuntimeFrame::Cancel {
                source_id,
                generation,
                ..
            }
            | ClientRuntimeFrame::Response {
                source_id,
                generation,
                ..
            }
            | ClientRuntimeFrame::ResponseAcknowledged {
                source_id,
                generation,
                ..
            }
            | ClientRuntimeFrame::SessionClosed {
                source_id,
                generation,
                ..
            } => (source_id.clone(), generation.clone()),
        },
        WorkerToSourceFrame::ClientSourceRequest(frame) => {
            (frame.source_id.clone(), frame.generation.clone())
        }
        WorkerToSourceFrame::ClientSourceSessionClosed(frame) => {
            (frame.source_id.clone(), frame.generation.clone())
        }
    }
}

/// Render errors with the browser helper's exact user-facing preference for Error.message.
pub fn render_error(error: &dyn std::error::Error) -> String {
    error.to_string()
}

/// Compact JSON UTF-8 byte count used by transport admission.
pub fn frame_json_byte_length(value: &Value) -> usize {
    json_byte_length(value)
}
