//! Client owner for the multiplexed Remote-stream carrier.
//!
//! The TypeScript implementation is transport-agnostic through Connection's
//! browser-shaped WebSocket. Native Rust uses the same split: an authenticated
//! socket factory supplied by the connection owner, plus this unit's logical
//! stream mux, uplink pump, cancellation, generation loss, and reconnect policy.
//! A tokio-tungstenite adapter is included for native desktop integration.

use crate::units::u001::error::RemoteFailure;
use crate::units::u001::protocol::{
    REMOTE_STREAM_MUX_PATH, RemoteStreamClientMessage, RemoteStreamServerMessage,
    parse_remote_stream_server_message, remote_stream_client_message_to_value,
};
use crate::units::u001::remote_stream::{
    is_remote_stream_carrier_failure, remote_stream_carrier_error,
};
use crate::units::u001::types::CancelToken;
use dsh_prelude::serde_json::Value;
use futures::future::BoxFuture;
use futures::{SinkExt, StreamExt};
use std::collections::{HashMap, VecDeque};
use std::error::Error;
use std::fmt::{Display, Formatter};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context as TaskContext, Poll};
use tokio::sync::{Notify, mpsc, oneshot};
use tokio::task::JoinHandle;

/// Frame or terminal observation produced by a physical socket driver.
#[derive(Clone, Debug)]
pub enum MuxIncoming {
    /// One complete UTF-8 text frame.
    Text(String),
    /// One binary frame. Binary is a protocol violation on this carrier.
    Binary,
    /// The peer closed or the local driver observed EOF.
    Closed,
    /// Physical socket failure.
    Failed(String),
}

/// Thread-safe writing half of one physical socket. Implementations serialize
/// writes in the order calls reach the underlying driver.
pub trait MuxSocketHandle: Send + Sync {
    /// Queue one complete text frame.
    fn send_text(&self, text: String) -> Result<(), RemoteFailure>;
    /// Close the physical socket with a WebSocket code and reason when the carrier supports them.
    fn close(&self, code: u16, reason: &str);
}

/// One connected physical socket: clonable writer plus the driver's incoming stream.
pub struct MuxSocketConnection {
    /// Ordered writer/control handle.
    pub handle: Arc<dyn MuxSocketHandle>,
    /// Driver observations until socket termination.
    pub incoming: mpsc::UnboundedReceiver<MuxIncoming>,
}

/// Authenticated socket factory supplied by the connection migration unit.
pub type MuxSocketFactory = Arc<
    dyn Fn(String) -> BoxFuture<'static, Result<MuxSocketConnection, RemoteFailure>> + Send + Sync,
>;

enum SocketOutput {
    Text(String),
    Close(u16, String),
}

struct TungsteniteHandle {
    outgoing: mpsc::UnboundedSender<SocketOutput>,
}

impl MuxSocketHandle for TungsteniteHandle {
    fn send_text(&self, text: String) -> Result<(), RemoteFailure> {
        self.outgoing.send(SocketOutput::Text(text)).map_err(|_| {
            remote_stream_carrier_error("api gateway: Remote stream WebSocket is closed")
        })
    }

    fn close(&self, code: u16, reason: &str) {
        let _ = self
            .outgoing
            .send(SocketOutput::Close(code, reason.to_owned()));
    }
}

/// Connect one plain tokio-tungstenite WebSocket and adapt it to the mux socket
/// facade. Authentication, cookies, and TLS policy belong to the connection
/// owner; production integration normally supplies its own authenticated factory.
pub async fn connect_tungstenite_socket(url: &str) -> Result<MuxSocketConnection, RemoteFailure> {
    let (socket, _) = tokio_tungstenite::connect_async(url)
        .await
        .map_err(|error| {
            remote_stream_carrier_error(format!(
                "api gateway: Remote stream WebSocket failed to open: {error}"
            ))
        })?;
    Ok(adapt_tungstenite_socket(socket))
}

/// Adapt an already connected tokio-tungstenite stream.
pub fn adapt_tungstenite_socket<S>(
    socket: tokio_tungstenite::WebSocketStream<S>,
) -> MuxSocketConnection
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let (mut writer, mut reader) = socket.split();
    let (outgoing_tx, mut outgoing_rx) = mpsc::unbounded_channel::<SocketOutput>();
    let (incoming_tx, incoming_rx) = mpsc::unbounded_channel::<MuxIncoming>();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                output = outgoing_rx.recv() => {
                    let Some(output) = output else { break };
                    match output {
                        SocketOutput::Text(text) => {
                            if writer.send(tokio_tungstenite::tungstenite::Message::Text(text.into())).await.is_err() {
                                let _ = incoming_tx.send(MuxIncoming::Failed("api gateway: Remote stream WebSocket write failed".to_owned()));
                                break;
                            }
                        }
                        SocketOutput::Close(code, reason) => {
                            use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
                            let frame = tokio_tungstenite::tungstenite::protocol::CloseFrame {
                                code: CloseCode::from(code),
                                reason: reason.into(),
                            };
                            let _ = writer.send(tokio_tungstenite::tungstenite::Message::Close(Some(frame))).await;
                            break;
                        }
                    }
                }
                message = reader.next() => {
                    match message {
                        Some(Ok(tokio_tungstenite::tungstenite::Message::Text(text))) => {
                            if incoming_tx.send(MuxIncoming::Text(text.to_string())).is_err() { break; }
                        }
                        Some(Ok(tokio_tungstenite::tungstenite::Message::Binary(_))) => {
                            if incoming_tx.send(MuxIncoming::Binary).is_err() { break; }
                        }
                        Some(Ok(tokio_tungstenite::tungstenite::Message::Close(_))) | None => {
                            let _ = incoming_tx.send(MuxIncoming::Closed);
                            break;
                        }
                        Some(Ok(tokio_tungstenite::tungstenite::Message::Ping(_) | tokio_tungstenite::tungstenite::Message::Pong(_) | tokio_tungstenite::tungstenite::Message::Frame(_))) => {}
                        Some(Err(error)) => {
                            let _ = incoming_tx.send(MuxIncoming::Failed(error.to_string()));
                            break;
                        }
                    }
                }
            }
        }
    });
    MuxSocketConnection {
        handle: Arc::new(TungsteniteHandle {
            outgoing: outgoing_tx,
        }),
        incoming: incoming_rx,
    }
}

/// Client-local uplink queue failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientUplinkError(pub String);

impl Display for ClientUplinkError {
    fn fmt(&self, output: &mut Formatter<'_>) -> std::fmt::Result {
        output.write_str(&self.0)
    }
}
impl Error for ClientUplinkError {}

#[derive(Debug, Default)]
struct UplinkState {
    items: VecDeque<Option<Value>>,
    ended: bool,
    closed: bool,
    waiting: bool,
}

/// Uplink items a stream handle queues for its carrier. `end` is the Client
/// half-close; `close` marks stream termination. One consumer and one pending
/// read are enforced like the TypeScript queue.
#[derive(Clone, Debug)]
pub struct ClientUplinkQueue {
    endpoint: Arc<String>,
    state: Arc<Mutex<UplinkState>>,
    notify: Arc<Notify>,
}

impl ClientUplinkQueue {
    /// Construct a queue naming its canonical endpoint in failures.
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: Arc::new(endpoint.into()),
            state: Arc::new(Mutex::new(UplinkState::default())),
            notify: Arc::new(Notify::new()),
        }
    }

    /// Queue one item. `None` is a top-level JavaScript `undefined`, carried as
    /// an item frame without a `value` key. Fails after half-close or termination.
    pub fn push(&self, item: Option<Value>) -> Result<(), ClientUplinkError> {
        let Ok(mut state) = self.state.lock() else {
            return Err(ClientUplinkError(format!(
                "client api: {} uplink state poisoned",
                self.endpoint
            )));
        };
        if state.closed {
            return Err(ClientUplinkError(format!(
                "client api: {} stream has terminated",
                self.endpoint
            )));
        }
        if state.ended {
            return Err(ClientUplinkError(format!(
                "client api: {} uplink was ended",
                self.endpoint
            )));
        }
        state.items.push_back(item);
        drop(state);
        self.notify.notify_one();
        Ok(())
    }

    /// Client half-close. Idempotent and ignored after termination.
    pub fn end(&self) {
        if let Ok(mut state) = self.state.lock() {
            if !state.closed {
                state.ended = true;
            }
        }
        self.notify.notify_one();
    }

    /// Terminate the queue, dropping unread items. Idempotent.
    pub fn close(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.closed = true;
            state.items.clear();
        }
        self.notify.notify_one();
    }

    /// Take the next item, waiting for one. Outer `None` is the end of the
    /// uplink; inner `None` is one undefined item.
    pub async fn next(&self) -> Result<Option<Option<Value>>, ClientUplinkError> {
        struct WaitingGuard {
            state: Arc<Mutex<UplinkState>>,
        }
        impl Drop for WaitingGuard {
            fn drop(&mut self) {
                if let Ok(mut state) = self.state.lock() {
                    state.waiting = false;
                }
            }
        }

        let mut guard: Option<WaitingGuard> = None;
        loop {
            enum Step {
                Item(Option<Value>),
                End,
                Wait,
                Error(ClientUplinkError),
            }
            let step = {
                let Ok(mut state) = self.state.lock() else {
                    return Err(ClientUplinkError(format!(
                        "client api: {} uplink state poisoned",
                        self.endpoint
                    )));
                };
                if state.closed {
                    Step::End
                } else if let Some(item) = state.items.pop_front() {
                    Step::Item(item)
                } else if state.ended {
                    Step::End
                } else if state.waiting && guard.is_none() {
                    Step::Error(ClientUplinkError(format!(
                        "client api: {} uplink has one pending read",
                        self.endpoint
                    )))
                } else {
                    if guard.is_none() {
                        state.waiting = true;
                        guard = Some(WaitingGuard {
                            state: Arc::clone(&self.state),
                        });
                    }
                    Step::Wait
                }
            };
            match step {
                Step::Item(item) => return Ok(Some(item)),
                Step::End => return Ok(None),
                Step::Error(error) => return Err(error),
                Step::Wait => {
                    self.notify.notified().await;
                }
            }
        }
    }
}

#[derive(Debug, Default)]
struct InboxState {
    frames: VecDeque<RemoteStreamServerMessage>,
    failure: Option<RemoteFailure>,
}

/// Pull queue of one logical stream's downlink frames.
#[derive(Clone, Debug, Default)]
pub struct StreamInbox {
    state: Arc<Mutex<InboxState>>,
    notify: Arc<Notify>,
}

impl StreamInbox {
    fn push(&self, frame: RemoteStreamServerMessage) {
        let failed = self
            .state
            .lock()
            .map(|state| state.failure.is_some())
            .unwrap_or(true);
        if failed {
            return;
        }
        if let Ok(mut state) = self.state.lock() {
            state.frames.push_back(frame);
        }
        self.notify.notify_one();
    }

    fn fail(&self, error: RemoteFailure) {
        if let Ok(mut state) = self.state.lock() {
            if state.failure.is_none() {
                state.failure = Some(error);
                state.frames.clear();
            }
        }
        self.notify.notify_one();
    }

    fn poll_message(&self) -> Result<Option<RemoteStreamServerMessage>, RemoteFailure> {
        let Ok(mut state) = self.state.lock() else {
            return Err(remote_stream_carrier_error(
                "api gateway: Remote stream inbox state poisoned",
            ));
        };
        if let Some(frame) = state.frames.pop_front() {
            return Ok(Some(frame));
        }
        if let Some(error) = &state.failure {
            return Err(error.clone());
        }
        Ok(None)
    }
}

struct LogicalEntry {
    inbox: StreamInbox,
    stop_uplink: Mutex<Option<CancelToken>>,
}

struct SocketEntry {
    id: u64,
    handle: Arc<dyn MuxSocketHandle>,
}

struct Waiter {
    revision: u64,
    sender: oneshot::Sender<Result<Arc<dyn MuxSocketHandle>, RemoteFailure>>,
}

#[derive(Default)]
struct MuxState {
    running: bool,
    disposed: bool,
    revision: u64,
    next_connection_id: u64,
    next_waiter_id: u64,
    socket: Option<SocketEntry>,
    connecting: Option<(u64, JoinHandle<()>)>,
    connection_tasks: Vec<JoinHandle<()>>,
    failure: Option<RemoteFailure>,
    streams: HashMap<String, LogicalEntry>,
    waiters: HashMap<u64, Waiter>,
}

/// Shared physical-stream mux. Clone handles refer to one client generation owner.
#[derive(Clone)]
pub struct RemoteStreamMuxClient {
    state: Arc<Mutex<MuxState>>,
    factory: MuxSocketFactory,
    wait_for_reconnect: bool,
}

impl RemoteStreamMuxClient {
    /// Construct a mux using an authenticated socket factory. `wait_for_reconnect`
    /// is true for answering Clients and false for passive Clients.
    pub fn new(factory: MuxSocketFactory, wait_for_reconnect: bool) -> Self {
        Self {
            state: Arc::new(Mutex::new(MuxState::default())),
            factory,
            wait_for_reconnect,
        }
    }

    /// Construct a mux that connects plain WebSocket URLs. The URL factory maps
    /// the absolute mux path to its transport-specific base URL.
    pub fn websocket_urls(base_url: impl Into<String>, wait_for_reconnect: bool) -> Self {
        let base_url = base_url.into();
        Self::new(
            Arc::new(move |path| {
                let base_url = base_url.clone();
                Box::pin(async move {
                    let joined = format!(
                        "{}/{}",
                        base_url.trim_end_matches('/'),
                        path.trim_start_matches('/')
                    );
                    let url = if let Some(rest) = joined.strip_prefix("https:") {
                        format!("wss:{rest}")
                    } else if let Some(rest) = joined.strip_prefix("http:") {
                        format!("ws:{rest}")
                    } else {
                        joined
                    };
                    connect_tungstenite_socket(&url).await
                })
            }),
            wait_for_reconnect,
        )
    }

    /// Ensure a physical attempt exists.
    pub fn start(&self) {
        {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            if state.disposed {
                return;
            }
            state.running = true;
        }
        self.maintain();
    }

    /// Cancel the current socket or retry wait and immediately start a replacement.
    pub fn reconnect(&self) {
        let failure = remote_stream_carrier_error("api gateway: Remote stream reconnect requested");
        let (socket, connect_task) = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            if !state.running || state.disposed {
                return;
            }
            state.revision += 1;
            state.failure = None;
            let socket = state.socket.take();
            let connect_task = state.connecting.take();
            (socket, connect_task)
        };
        if let Some((_, task)) = connect_task {
            task.abort();
        }
        if let Some(socket) = socket {
            self.fail_all(failure);
            socket.handle.close(4000, "reconnect requested");
        }
        self.maintain();
    }

    /// Permanently stop the carrier and fail every active logical stream.
    pub async fn close(&self) {
        let (socket, connecting, tasks) = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            if state.disposed {
                return;
            }
            state.disposed = true;
            state.running = false;
            let error = remote_stream_carrier_error("api gateway: Remote stream client disposed");
            for stream in state.streams.values() {
                stream.inbox.fail(error.clone());
                if let Ok(stop) = stream.stop_uplink.lock() {
                    if let Some(stop) = stop.as_ref() {
                        stop.cancel("Remote stream client disposed");
                    }
                }
            }
            for (_, waiter) in state.waiters.drain() {
                let _ = waiter.sender.send(Err(error.clone()));
            }
            let socket = state.socket.take();
            let connecting = state.connecting.take();
            let tasks = std::mem::take(&mut state.connection_tasks);
            (socket, connecting, tasks)
        };
        if let Some((_, task)) = connecting {
            task.abort();
        }
        if let Some(socket) = socket {
            socket.handle.close(1000, "disposed");
        }
        for task in tasks {
            let _ = task.await;
        }
    }

    /// Open one logical stream lazily. The physical socket is awaited and the
    /// `open` frame is written on the first poll, matching the async-generator
    /// contract of the TypeScript implementation.
    pub fn open(
        &self,
        endpoint: impl Into<String>,
        payload: Value,
        signal: CancelToken,
        uplink: Option<ClientUplinkQueue>,
    ) -> LogicalRemoteStream {
        LogicalRemoteStream::new(self.clone(), endpoint.into(), payload, signal, uplink)
    }

    fn maintain(&self) {
        let should_connect = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            if !state.running
                || state.disposed
                || state.socket.is_some()
                || state.connecting.is_some()
            {
                false
            } else {
                state.next_connection_id += 1;
                let id = state.next_connection_id;
                state.failure = None;
                let client = self.clone();
                let factory = Arc::clone(&self.factory);
                let revision = state.revision;
                let task = tokio::spawn(async move {
                    let result = factory(REMOTE_STREAM_MUX_PATH.to_owned()).await;
                    if result.is_ok() {
                        client.attach_connection(id, revision, result.expect("checked"));
                    } else {
                        client.connection_failed(
                            id,
                            revision,
                            result.err().unwrap_or_else(|| {
                                remote_stream_carrier_error(
                                    "api gateway: Remote stream WebSocket failed to open",
                                )
                            }),
                        );
                    }
                });
                state.connecting = Some((id, task));
                true
            }
        };
        let _ = should_connect;
    }

    fn attach_connection(&self, id: u64, revision: u64, connection: MuxSocketConnection) {
        let handle = connection.handle.clone();
        let accepted = match self.state.lock() {
            Ok(mut state) => {
                if state.disposed || !state.running || state.revision != revision {
                    false
                } else {
                    if state
                        .connecting
                        .as_ref()
                        .is_some_and(|(connecting, _)| *connecting == id)
                    {
                        state.connecting = None;
                    }
                    state.socket = Some(SocketEntry {
                        id,
                        handle: handle.clone(),
                    });
                    for (_, waiter) in state.waiters.drain() {
                        let _ = waiter.sender.send(Ok(handle.clone()));
                    }
                    true
                }
            }
            Err(_) => false,
        };
        if !accepted {
            connection.handle.close(1000, "stale connection");
            return;
        }
        let client = self.clone();
        let mut incoming = connection.incoming;
        let task = tokio::spawn(async move {
            while let Some(message) = incoming.recv().await {
                match message {
                    MuxIncoming::Text(text) => client.receive(id, text),
                    MuxIncoming::Binary => {
                        let failure =
                            remote_stream_carrier_error("api gateway: invalid Remote stream frame");
                        client.fail_all(failure.clone());
                        client.lost(id, failure);
                        client.close_socket(id, 4002, "invalid Remote stream frame");
                        return;
                    }
                    MuxIncoming::Closed => {
                        client.lost(
                            id,
                            remote_stream_carrier_error(
                                "api gateway: Remote stream WebSocket closed",
                            ),
                        );
                        return;
                    }
                    MuxIncoming::Failed(error) => {
                        client.lost(
                            id,
                            remote_stream_carrier_error(format!(
                                "api gateway: Remote stream WebSocket failed: {error}"
                            )),
                        );
                        return;
                    }
                }
            }
            client.lost(
                id,
                remote_stream_carrier_error("api gateway: Remote stream WebSocket closed"),
            );
        });
        if let Ok(mut state) = self.state.lock() {
            state.connection_tasks.push(task);
        }
    }

    fn connection_failed(&self, id: u64, revision: u64, error: RemoteFailure) {
        let failure = if is_remote_stream_carrier_failure(&error) {
            error
        } else {
            remote_stream_carrier_error("api gateway: Remote stream WebSocket failed to open")
        };
        let mut retry = false;
        if let Ok(mut state) = self.state.lock() {
            if state
                .connecting
                .as_ref()
                .is_some_and(|(connecting, _)| *connecting == id)
            {
                state.connecting = None;
            }
            if state.running && !state.disposed {
                if state.revision == revision {
                    state.failure = Some(failure.clone());
                }
                let waiters = state
                    .waiters
                    .iter()
                    .filter(|(_, waiter)| waiter.revision <= revision)
                    .map(|(id, _)| *id)
                    .collect::<Vec<_>>();
                for waiter_id in waiters {
                    if let Some(waiter) = state.waiters.remove(&waiter_id) {
                        let _ = waiter.sender.send(Err(failure.clone()));
                    }
                }
                retry = self.wait_for_reconnect;
            }
        }
        if retry {
            self.maintain();
        }
    }

    async fn wait_for_socket(
        &self,
        signal: CancelToken,
    ) -> Result<Arc<dyn MuxSocketHandle>, RemoteFailure> {
        if signal.is_cancelled() {
            return Err(RemoteFailure::new(
                "gateway/cancelled",
                "Remote stream open aborted",
            ));
        }
        if let Some(handle) = self
            .state
            .lock()
            .ok()
            .and_then(|state| state.socket.as_ref().map(|socket| socket.handle.clone()))
        {
            return Ok(handle);
        }
        self.start();
        let (waiter_id, receiver) = {
            let receiver_pair = oneshot::channel();
            let Ok(mut state) = self.state.lock() else {
                return Err(remote_stream_carrier_error(
                    "api gateway: Remote stream client state poisoned",
                ));
            };
            if state.disposed {
                return Err(remote_stream_carrier_error(
                    "api gateway: Remote stream client disposed",
                ));
            }
            if !state.running {
                return Err(remote_stream_carrier_error(
                    "api gateway: Remote stream client not started",
                ));
            }
            if let Some(failure) = &state.failure {
                return Err(failure.clone());
            }
            if let Some(socket) = &state.socket {
                return Ok(socket.handle.clone());
            }
            state.next_waiter_id += 1;
            let id = state.next_waiter_id;
            let revision = state.revision;
            state.waiters.insert(
                id,
                Waiter {
                    revision,
                    sender: receiver_pair.0,
                },
            );
            (id, receiver_pair.1)
        };
        tokio::select! {
            result = receiver => {
                result.unwrap_or_else(|_| Err(remote_stream_carrier_error("api gateway: Remote stream WebSocket closed")))
            }
            _ = signal.wait() => {
                if let Ok(mut state) = self.state.lock() {
                    state.waiters.remove(&waiter_id);
                }
                Err(RemoteFailure::new("gateway/cancelled", "Remote stream open aborted"))
            }
        }
    }

    fn receive(&self, connection_id: u64, text: String) {
        if !self.current_connection(connection_id) {
            return;
        }
        match parse_remote_stream_server_message(&text) {
            Ok(frame) => {
                let stream_id = match &frame {
                    RemoteStreamServerMessage::Item { stream_id, .. }
                    | RemoteStreamServerMessage::Error { stream_id, .. }
                    | RemoteStreamServerMessage::End { stream_id } => stream_id.clone(),
                };
                let entry = self.state.lock().ok().and_then(|state| {
                    state.streams.get(&stream_id).map(|entry| {
                        (
                            entry.inbox.clone(),
                            entry.stop_uplink.lock().ok().and_then(|stop| stop.clone()),
                        )
                    })
                });
                if let Some((inbox, stop)) = entry {
                    let terminal = !matches!(frame, RemoteStreamServerMessage::Item { .. });
                    inbox.push(frame);
                    if terminal {
                        if let Some(stop) = stop {
                            stop.cancel("Remote stream terminal frame received");
                        }
                    }
                }
            }
            Err(_) => {
                let failure =
                    remote_stream_carrier_error("api gateway: invalid Remote stream frame");
                self.fail_all(failure.clone());
                self.lost(connection_id, failure);
                self.close_socket(connection_id, 4002, "invalid Remote stream frame");
            }
        }
    }

    fn current_connection(&self, connection_id: u64) -> bool {
        self.state
            .lock()
            .map(|state| {
                state
                    .socket
                    .as_ref()
                    .is_some_and(|socket| socket.id == connection_id)
            })
            .unwrap_or(false)
    }

    fn close_socket(&self, connection_id: u64, code: u16, reason: &str) {
        let handle = self.state.lock().ok().and_then(|state| {
            state
                .socket
                .as_ref()
                .filter(|socket| socket.id == connection_id)
                .map(|socket| socket.handle.clone())
        });
        if let Some(handle) = handle {
            handle.close(code, reason);
        }
    }

    fn lost(&self, connection_id: u64, error: RemoteFailure) {
        let lost = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            if state
                .socket
                .as_ref()
                .is_none_or(|socket| socket.id != connection_id)
            {
                return;
            }
            state.socket = None;
            if !self.wait_for_reconnect {
                state.failure = Some(error.clone());
            }
            for stream in state.streams.values() {
                stream.inbox.fail(error.clone());
                if let Ok(stop) = stream.stop_uplink.lock() {
                    if let Some(stop) = stop.as_ref() {
                        stop.cancel("Remote stream socket lost");
                    }
                }
            }
            if !self.wait_for_reconnect {
                for (_, waiter) in state.waiters.drain() {
                    let _ = waiter.sender.send(Err(error.clone()));
                }
            }
            state.running && !state.disposed && self.wait_for_reconnect
        };
        if lost {
            self.maintain();
        }
    }

    fn fail_all(&self, error: RemoteFailure) {
        if let Ok(state) = self.state.lock() {
            for stream in state.streams.values() {
                stream.inbox.fail(error.clone());
                if let Ok(stop) = stream.stop_uplink.lock() {
                    if let Some(stop) = stop.as_ref() {
                        stop.cancel("Remote stream failed");
                    }
                }
            }
        }
    }

    fn register_stream(&self, stream_id: String, inbox: StreamInbox) {
        if let Ok(mut state) = self.state.lock() {
            state.streams.insert(
                stream_id,
                LogicalEntry {
                    inbox,
                    stop_uplink: Mutex::new(None),
                },
            );
        }
    }

    fn set_stream_pump(&self, stream_id: &str, stop: CancelToken) {
        if let Ok(mut state) = self.state.lock() {
            if let Some(entry) = state.streams.get_mut(stream_id) {
                if let Ok(mut slot) = entry.stop_uplink.lock() {
                    *slot = Some(stop);
                }
            }
        }
    }

    fn unregister_stream(&self, stream_id: &str, connection_id: Option<u64>, terminal: bool) {
        let entry = self
            .state
            .lock()
            .ok()
            .and_then(|mut state| state.streams.remove(stream_id));
        if let Some(entry) = entry {
            if let Ok(stop) = entry.stop_uplink.lock() {
                if let Some(stop) = stop.as_ref() {
                    stop.cancel("Remote stream closed");
                }
            }
        }
        if !terminal {
            if let Some(connection_id) = connection_id {
                let handle = self.state.lock().ok().and_then(|state| {
                    state
                        .socket
                        .as_ref()
                        .filter(|socket| socket.id == connection_id)
                        .map(|socket| socket.handle.clone())
                });
                if let Some(handle) = handle {
                    let _ = send_client_frame(
                        &handle,
                        &RemoteStreamClientMessage::Cancel {
                            stream_id: stream_id.to_owned(),
                        },
                    );
                }
            }
        }
    }
}

fn send_client_frame(
    handle: &Arc<dyn MuxSocketHandle>,
    message: &RemoteStreamClientMessage,
) -> Result<(), RemoteFailure> {
    let value = remote_stream_client_message_to_value(message);
    let text = dsh_prelude::serde_json::to_string(&value).map_err(|_| {
        remote_stream_carrier_error("api gateway: Remote stream item is not JSON serializable")
    })?;
    handle.send_text(text)
}

fn pump_uplink(
    handle: Arc<dyn MuxSocketHandle>,
    stream_id: String,
    uplink: ClientUplinkQueue,
    stop: CancelToken,
    inbox: StreamInbox,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut ended = false;
        while !ended && !stop.is_cancelled() {
            let next = tokio::select! {
                _ = stop.wait() => None,
                next = uplink.next() => Some(next),
            };
            let Some(next) = next else { break };
            match next {
                Ok(Some(value)) => {
                    if let Err(error) = send_client_frame(
                        &handle,
                        &RemoteStreamClientMessage::Item {
                            stream_id: stream_id.clone(),
                            has_value: value.is_some(),
                            value,
                        },
                    ) {
                        inbox.fail(error);
                        break;
                    }
                }
                Ok(None) => {
                    ended = true;
                    let _ = send_client_frame(
                        &handle,
                        &RemoteStreamClientMessage::End {
                            stream_id: stream_id.clone(),
                        },
                    );
                }
                Err(error) => {
                    inbox.fail(remote_stream_carrier_error(error.to_string()));
                    break;
                }
            }
        }
        uplink.close();
    })
}

/// One lazily opened logical stream. Dropping it before a terminal frame sends
/// `cancel` when its physical generation is still current.
pub struct LogicalRemoteStream {
    client: RemoteStreamMuxClient,
    stream_id: String,
    endpoint: String,
    payload: Value,
    signal: CancelToken,
    uplink: Option<ClientUplinkQueue>,
    opening: Option<BoxFuture<'static, Result<Arc<dyn MuxSocketHandle>, RemoteFailure>>>,
    inbox: Option<StreamInbox>,
    inbox_wait: Option<BoxFuture<'static, ()>>,
    connection_id: Option<u64>,
    opened: bool,
    terminal: bool,
    finished: bool,
}

impl LogicalRemoteStream {
    fn new(
        client: RemoteStreamMuxClient,
        endpoint: String,
        payload: Value,
        signal: CancelToken,
        uplink: Option<ClientUplinkQueue>,
    ) -> Self {
        Self {
            client,
            stream_id: uuid::Uuid::new_v4().to_string(),
            endpoint,
            payload,
            signal,
            uplink,
            opening: None,
            inbox: None,
            inbox_wait: None,
            connection_id: None,
            opened: false,
            terminal: false,
            finished: false,
        }
    }

    fn finish(&mut self) {
        if self.opened {
            self.client
                .unregister_stream(&self.stream_id, self.connection_id, self.terminal);
            self.opened = false;
        }
        if let Some(uplink) = &self.uplink {
            uplink.close();
        }
    }

    /// Stable logical stream id for diagnostics and integration tests.
    pub fn stream_id(&self) -> &str {
        &self.stream_id
    }
}

impl futures::Stream for LogicalRemoteStream {
    type Item = Result<Option<Value>, RemoteFailure>;

    fn poll_next(
        mut self: Pin<&mut Self>,
        context: &mut TaskContext<'_>,
    ) -> Poll<Option<Self::Item>> {
        if self.finished {
            return Poll::Ready(None);
        }
        if self.signal.is_cancelled() {
            self.finish();
            self.finished = true;
            return Poll::Ready(Some(Err(RemoteFailure::new(
                "gateway/cancelled",
                "Remote stream cancelled",
            ))));
        }
        if self.inbox.is_none() {
            if self.opening.is_none() {
                let client = self.client.clone();
                let signal = self.signal.clone();
                self.opening = Some(Box::pin(
                    async move { client.wait_for_socket(signal).await },
                ));
            }
            let opening = self.opening.as_mut().expect("opening just installed");
            match opening.as_mut().poll(context) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(Err(error)) => {
                    self.finish();
                    self.finished = true;
                    return Poll::Ready(Some(Err(error)));
                }
                Poll::Ready(Ok(handle)) => {
                    let inbox = StreamInbox::default();
                    let connection_id = self.client.state.lock().ok().and_then(|state| {
                        state
                            .socket
                            .as_ref()
                            .filter(|socket| Arc::ptr_eq(&socket.handle, &handle))
                            .map(|socket| socket.id)
                    });
                    let Some(connection_id) = connection_id else {
                        self.finish();
                        self.finished = true;
                        return Poll::Ready(Some(Err(remote_stream_carrier_error(
                            "api gateway: Remote stream WebSocket closed",
                        ))));
                    };
                    self.client
                        .register_stream(self.stream_id.clone(), inbox.clone());
                    let open = send_client_frame(
                        &handle,
                        &RemoteStreamClientMessage::Open {
                            stream_id: self.stream_id.clone(),
                            endpoint: self.endpoint.clone(),
                            payload: self.payload.clone(),
                        },
                    );
                    if let Err(error) = open {
                        self.client
                            .unregister_stream(&self.stream_id, Some(connection_id), true);
                        self.finish();
                        self.finished = true;
                        return Poll::Ready(Some(Err(error)));
                    }
                    self.opened = true;
                    self.connection_id = Some(connection_id);
                    if let Some(uplink) = self.uplink.take() {
                        let stop = CancelToken::new();
                        self.client.set_stream_pump(&self.stream_id, stop.clone());
                        pump_uplink(handle, self.stream_id.clone(), uplink, stop, inbox.clone());
                    }
                    self.inbox = Some(inbox);
                    self.opening = None;
                }
            }
        }

        let Some(inbox) = self.inbox.clone() else {
            self.finish();
            self.finished = true;
            return Poll::Ready(None);
        };
        loop {
            match inbox.poll_message() {
                Err(error) => {
                    self.terminal = true;
                    self.finish();
                    self.finished = true;
                    return Poll::Ready(Some(Err(error)));
                }
                Ok(Some(RemoteStreamServerMessage::Item { value, .. })) => {
                    return Poll::Ready(Some(Ok(value)));
                }
                Ok(Some(RemoteStreamServerMessage::Error { error, .. })) => {
                    self.terminal = true;
                    self.finish();
                    self.finished = true;
                    return Poll::Ready(Some(Err(error)));
                }
                Ok(Some(RemoteStreamServerMessage::End { .. })) => {
                    self.terminal = true;
                    self.finish();
                    self.finished = true;
                    return Poll::Ready(None);
                }
                Ok(None) => {
                    if self.inbox_wait.is_none() {
                        let notify = Arc::clone(&inbox.notify);
                        self.inbox_wait = Some(Box::pin(async move {
                            notify.notified().await;
                        }));
                    }
                    let wait = self.inbox_wait.as_mut().expect("inbox wait just installed");
                    match wait.as_mut().poll(context) {
                        Poll::Pending => return Poll::Pending,
                        Poll::Ready(()) => {
                            self.inbox_wait = None;
                        }
                    }
                }
            }
        }
    }
}

impl Drop for LogicalRemoteStream {
    fn drop(&mut self) {
        self.finish();
    }
}
