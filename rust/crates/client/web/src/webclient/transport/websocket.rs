//! Browser WebSocket carrier for canonical `/api/remote.mux` logical streams.

use super::wire::{UnaryFailure, WireError};

/// Retryable physical-carrier loss code used by domain reconnect supervisors.
pub const REMOTE_STREAM_CARRIER_CODE: &str = "gateway/carrier-lost";

/// Browser mux failure. Host Remote failures stay distinct from local carrier
/// loss so recovery never retries a logical failure as a socket replacement.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum MuxError {
    #[error(transparent)]
    Wire(#[from] WireError),
    #[error("api gateway: Remote stream WebSocket carrier lost: {0}")]
    CarrierLost(String),
    #[error("api gateway: Remote stream client disposed")]
    Disposed,
    #[error("api gateway: Remote stream client not started")]
    NotStarted,
    #[error("api gateway: Remote stream protocol violation: {0}")]
    Protocol(String),
    #[error("Remote failure {code}: {message}")]
    Remote {
        code: String,
        message: String,
        details: serde_json::Value,
    },
}

impl MuxError {
    pub fn carrier_lost(message: impl Into<String>) -> Self {
        Self::CarrierLost(message.into())
    }

    pub fn is_carrier_loss(&self) -> bool {
        matches!(self, Self::CarrierLost(_))
    }

    pub fn carrier_code(&self) -> Option<&'static str> {
        self.is_carrier_loss().then_some(REMOTE_STREAM_CARRIER_CODE)
    }
}

impl From<UnaryFailure> for MuxError {
    fn from(error: UnaryFailure) -> Self {
        Self::Remote {
            code: error.code,
            message: error.message,
            details: error.details,
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod browser {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;

    use futures::StreamExt;
    use futures::channel::{mpsc, oneshot};
    use serde_json::Value;
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;
    use web_sys::{CloseEvent, Event, MessageEvent, WebSocket};

    use super::MuxError;
    use crate::webclient::transport::wire::{
        REMOTE_STREAM_MUX_PATH, RemoteStreamClientFrame, RemoteStreamServerFrame,
        parse_remote_stream_server_frame,
    };

    struct LogicalEntry {
        sender: mpsc::UnboundedSender<Result<RemoteStreamServerFrame, MuxError>>,
        uplink_ended: bool,
        terminated: bool,
    }

    struct SocketRegistration {
        id: u64,
        socket: WebSocket,
        alive: bool,
        _callbacks: Vec<Box<dyn std::any::Any>>,
    }

    #[derive(Default)]
    struct MuxState {
        running: bool,
        disposed: bool,
        connecting: bool,
        established_once: bool,
        wait_for_reconnect: bool,
        next_socket_id: u64,
        registration: Option<SocketRegistration>,
        failure: Option<MuxError>,
        streams: HashMap<String, LogicalEntry>,
        waiters: Vec<oneshot::Sender<Result<(), MuxError>>>,
    }

    /// Shared physical browser WebSocket carrying independent logical Remote streams.
    #[derive(Clone)]
    pub struct BrowserWebSocketMux {
        state: Rc<RefCell<MuxState>>,
        url: Rc<String>,
        wait_for_reconnect: bool,
    }

    impl BrowserWebSocketMux {
        /// Construct a mux for an explicit authenticated WebSocket URL.
        pub fn new(url: impl Into<String>, wait_for_reconnect: bool) -> Self {
            Self {
                state: Rc::new(RefCell::new(MuxState {
                    wait_for_reconnect,
                    ..MuxState::default()
                })),
                url: Rc::new(url.into()),
                wait_for_reconnect,
            }
        }

        /// Construct a mux on the current document origin for the canonical path.
        pub fn current_origin(wait_for_reconnect: bool) -> Result<Self, MuxError> {
            let window = web_sys::window()
                .ok_or_else(|| MuxError::carrier_lost("browser window is unavailable"))?;
            let location = window.location();
            let protocol = location.protocol().map_err(|error| {
                MuxError::carrier_lost(format!("location protocol failed: {error:?}"))
            })?;
            let host = location.host().map_err(|error| {
                MuxError::carrier_lost(format!("location host failed: {error:?}"))
            })?;
            let scheme = if protocol == "https:" { "wss:" } else { "ws:" };
            Ok(Self::new(
                format!("{scheme}//{host}{REMOTE_STREAM_MUX_PATH}"),
                wait_for_reconnect,
            ))
        }

        /// Ensure a physical connection attempt exists.
        pub fn start(&self) {
            {
                let mut state = self.state.borrow_mut();
                if state.disposed {
                    return;
                }
                state.running = true;
                if state.connecting
                    || state.registration.as_ref().is_some_and(|registration| {
                        registration.alive && registration.socket.ready_state() == WebSocket::OPEN
                    })
                {
                    return;
                }
            }
            self.connect();
        }

        /// Replace the current physical socket and fail streams from its old generation.
        pub fn reconnect(&self) {
            let old = {
                let mut state = self.state.borrow_mut();
                if !state.running || state.disposed {
                    return;
                }
                state.failure = None;
                state.connecting = false;
                state.registration.take()
            };
            if let Some(old) = old {
                if old.alive {
                    self.fail_all(&MuxError::carrier_lost("reconnect requested"));
                    let _ = old
                        .socket
                        .close_with_code_and_reason(4000, "reconnect requested");
                }
            }
            self.connect();
        }

        /// Permanently dispose the mux, failing active streams exactly once.
        pub fn close(&self) {
            let old = {
                let mut state = self.state.borrow_mut();
                if state.disposed {
                    return;
                }
                state.disposed = true;
                state.running = false;
                state.connecting = false;
                for waiter in state.waiters.drain(..) {
                    let _ = waiter.send(Err(MuxError::Disposed));
                }
                state.registration.take()
            };
            self.fail_all(&MuxError::Disposed);
            if let Some(old) = old {
                if old.socket.ready_state() < WebSocket::CLOSING {
                    let _ = old.socket.close_with_code_and_reason(1000, "disposed");
                }
            }
        }

        /// Open one logical stream after the physical socket is ready.
        pub async fn open(
            &self,
            endpoint: impl Into<String>,
            payload: Value,
        ) -> Result<LogicalRemoteStream, MuxError> {
            let endpoint = endpoint.into();
            if endpoint.is_empty() {
                return Err(MuxError::Protocol(
                    "stream endpoint must not be empty".into(),
                ));
            }
            self.start();
            self.wait_until_open().await?;
            let stream_id = uuid::Uuid::new_v4().to_string();
            let (sender, receiver) = mpsc::unbounded();
            {
                let mut state = self.state.borrow_mut();
                state.streams.insert(
                    stream_id.clone(),
                    LogicalEntry {
                        sender,
                        uplink_ended: false,
                        terminated: false,
                    },
                );
            }
            self.send_frame(&RemoteStreamClientFrame::Open {
                stream_id: stream_id.clone(),
                endpoint,
                payload,
            })?;
            Ok(LogicalRemoteStream {
                stream_id,
                receiver,
                state: Rc::clone(&self.state),
                completed: false,
            })
        }

        /// Wait until the current physical socket generation is open.
        pub async fn wait_until_open(&self) -> Result<(), MuxError> {
            enum Ready {
                Open,
                Failure(MuxError),
                Wait(oneshot::Receiver<Result<(), MuxError>>),
            }
            let ready = {
                let mut state = self.state.borrow_mut();
                if state.disposed {
                    Ready::Failure(MuxError::Disposed)
                } else if !state.running {
                    Ready::Failure(MuxError::NotStarted)
                } else if state.registration.as_ref().is_some_and(|registration| {
                    registration.alive && registration.socket.ready_state() == WebSocket::OPEN
                }) {
                    Ready::Open
                } else if let Some(failure) = &state.failure {
                    Ready::Failure(failure.clone())
                } else {
                    let (sender, receiver) = oneshot::channel();
                    state.waiters.push(sender);
                    Ready::Wait(receiver)
                }
            };
            match ready {
                Ready::Open => Ok(()),
                Ready::Failure(error) => Err(error),
                Ready::Wait(receiver) => receiver
                    .await
                    .map_err(|_| MuxError::carrier_lost("socket waiter was dropped"))?,
            }
        }

        fn connect(&self) {
            let id = {
                let mut state = self.state.borrow_mut();
                if !state.running || state.disposed || state.connecting {
                    return;
                }
                state.next_socket_id += 1;
                state.next_socket_id
            };
            let socket = match WebSocket::new(&self.url) {
                Ok(socket) => socket,
                Err(error) => {
                    let mut state = self.state.borrow_mut();
                    let failure =
                        MuxError::carrier_lost(format!("WebSocket failed to open: {error:?}"));
                    if !self.wait_for_reconnect || !state.established_once {
                        state.failure = Some(failure.clone());
                    }
                    for waiter in state.waiters.drain(..) {
                        let _ = waiter.send(Err(failure.clone()));
                    }
                    return;
                }
            };
            let weak = Rc::downgrade(&self.state);
            let mut callbacks: Vec<Box<dyn std::any::Any>> = Vec::new();

            let open_state = weak.clone();
            let open = Closure::<dyn FnMut(Event)>::new(move |_event| {
                if let Some(state) = open_state.upgrade() {
                    Self::handle_open(state, id);
                }
            });
            socket.set_onopen(Some(open.as_ref().unchecked_ref()));
            callbacks.push(Box::new(open));

            let message_state = weak.clone();
            let message = Closure::<dyn FnMut(MessageEvent)>::new(move |event| {
                if let Some(state) = message_state.upgrade() {
                    Self::handle_message(state, id, event);
                }
            });
            socket.set_onmessage(Some(message.as_ref().unchecked_ref()));
            callbacks.push(Box::new(message));

            let error_state = weak.clone();
            let error = Closure::<dyn FnMut(Event)>::new(move |_event| {
                if let Some(state) = error_state.upgrade() {
                    Self::handle_carrier_loss(state, id, "WebSocket failed".to_owned());
                }
            });
            socket.set_onerror(Some(error.as_ref().unchecked_ref()));
            callbacks.push(Box::new(error));

            let close_state = weak.clone();
            let close = Closure::<dyn FnMut(CloseEvent)>::new(move |_event| {
                if let Some(state) = close_state.upgrade() {
                    Self::handle_carrier_loss(state, id, "WebSocket closed".to_owned());
                }
            });
            socket.set_onclose(Some(close.as_ref().unchecked_ref()));
            callbacks.push(Box::new(close));

            let mut state = self.state.borrow_mut();
            if !state.running || state.disposed {
                let _ = socket.close_with_code_and_reason(1000, "disposed");
                return;
            }
            state.connecting = true;
            state.registration = Some(SocketRegistration {
                id,
                socket,
                alive: false,
                _callbacks: callbacks,
            });
        }

        fn current_registration(state: &Rc<RefCell<MuxState>>, id: u64) -> bool {
            state
                .borrow()
                .registration
                .as_ref()
                .is_some_and(|registration| registration.id == id)
        }

        fn handle_open(state: Rc<RefCell<MuxState>>, id: u64) {
            if !Self::current_registration(&state, id) {
                return;
            }
            let mut waiters = Vec::new();
            {
                let mut state = state.borrow_mut();
                if let Some(registration) = &mut state.registration {
                    registration.alive = true;
                }
                state.connecting = false;
                state.established_once = true;
                state.failure = None;
                waiters.append(&mut state.waiters);
            }
            for waiter in waiters {
                let _ = waiter.send(Ok(()));
            }
        }

        fn handle_message(state: Rc<RefCell<MuxState>>, id: u64, event: MessageEvent) {
            if !Self::current_registration(&state, id) {
                return;
            }
            let data = event.data();
            let Some(text) = data.as_string() else {
                Self::invalid_frame(state, id, "binary frames are not valid on remote.mux");
                return;
            };
            let frame = match parse_remote_stream_server_frame(&text) {
                Ok(frame) => frame,
                Err(_) => {
                    Self::invalid_frame(state, id, "invalid Remote stream frame");
                    return;
                }
            };
            let stream_id = match &frame {
                RemoteStreamServerFrame::Item { stream_id, .. }
                | RemoteStreamServerFrame::Error { stream_id, .. }
                | RemoteStreamServerFrame::End { stream_id } => stream_id.clone(),
            };
            let terminal = !matches!(frame, RemoteStreamServerFrame::Item { .. });
            let sender = {
                let mut state = state.borrow_mut();
                if terminal {
                    state.streams.remove(&stream_id).map(|entry| entry.sender)
                } else {
                    state
                        .streams
                        .get(&stream_id)
                        .map(|entry| entry.sender.clone())
                }
            };
            if let Some(sender) = sender {
                let _ = sender.unbounded_send(Ok(frame));
            }
        }

        fn invalid_frame(state: Rc<RefCell<MuxState>>, id: u64, message: &str) {
            let socket = {
                let state_ref = state.borrow();
                state_ref
                    .registration
                    .as_ref()
                    .filter(|registration| registration.id == id)
                    .map(|registration| registration.socket.clone())
            };
            Self::fail_all_state(&state, &MuxError::carrier_lost(message));
            Self::mark_lost(state, id);
            if let Some(socket) = socket {
                let _ = socket.close_with_code_and_reason(4002, "invalid Remote stream frame");
            }
        }

        fn handle_carrier_loss(state: Rc<RefCell<MuxState>>, id: u64, message: String) {
            if !Self::current_registration(&state, id) {
                return;
            }
            let active_attempt = {
                let state = state.borrow();
                state.connecting
                    || state
                        .registration
                        .as_ref()
                        .is_some_and(|registration| registration.alive)
            };
            if !active_attempt {
                return;
            }
            Self::mark_lost(state.clone(), id);
            let failure = MuxError::carrier_lost(message);
            Self::fail_all_state(&state, &failure);
            let mut state = state.borrow_mut();
            if !state.established_once || !state.wait_for_reconnect {
                state.failure = Some(failure.clone());
                for waiter in state.waiters.drain(..) {
                    let _ = waiter.send(Err(failure.clone()));
                }
            }
        }

        fn mark_lost(state: Rc<RefCell<MuxState>>, id: u64) {
            let mut state = state.borrow_mut();
            if let Some(registration) = &mut state.registration {
                if registration.id == id {
                    registration.alive = false;
                }
            }
            state.connecting = false;
        }

        fn fail_all(&self, error: &MuxError) {
            Self::fail_all_state(&self.state, error);
        }

        fn fail_all_state(state: &Rc<RefCell<MuxState>>, error: &MuxError) {
            let senders = {
                let mut state = state.borrow_mut();
                state
                    .streams
                    .drain()
                    .map(|(_, entry)| entry.sender)
                    .collect::<Vec<_>>()
            };
            for sender in senders {
                let _ = sender.unbounded_send(Err(error.clone()));
            }
        }

        fn send_frame(&self, frame: &RemoteStreamClientFrame) -> Result<(), MuxError> {
            let socket = {
                let state = self.state.borrow();
                state
                    .registration
                    .as_ref()
                    .filter(|registration| {
                        registration.alive && registration.socket.ready_state() == WebSocket::OPEN
                    })
                    .map(|registration| registration.socket.clone())
            };
            let socket = socket.ok_or_else(|| MuxError::carrier_lost("WebSocket is not open"))?;
            socket.send_with_str(&frame.to_text()).map_err(|error| {
                MuxError::carrier_lost(format!("WebSocket write failed: {error:?}"))
            })
        }
    }

    /// One logical Remote stream. `next` yields `Some(item)` until Host end;
    /// inner `None` is a defined protocol item whose value is JavaScript undefined.
    pub struct LogicalRemoteStream {
        stream_id: String,
        receiver: mpsc::UnboundedReceiver<Result<RemoteStreamServerFrame, MuxError>>,
        state: Rc<RefCell<MuxState>>,
        completed: bool,
    }

    impl LogicalRemoteStream {
        pub fn stream_id(&self) -> &str {
            &self.stream_id
        }

        /// Receive one downlink item. A Host error and carrier loss are terminal;
        /// after either is reported once later polls return end-of-stream.
        pub async fn next(&mut self) -> Result<Option<Option<Value>>, MuxError> {
            if self.completed {
                return Ok(None);
            }
            let Some(frame) = self.receiver.next().await else {
                self.completed = true;
                return Ok(None);
            };
            match frame {
                Ok(RemoteStreamServerFrame::Item { value, .. }) => Ok(Some(value)),
                Ok(RemoteStreamServerFrame::End { .. }) => {
                    self.completed = true;
                    Ok(None)
                }
                Ok(RemoteStreamServerFrame::Error { error, .. }) => {
                    self.completed = true;
                    Err(error.into())
                }
                Err(error) => {
                    self.completed = true;
                    Err(error)
                }
            }
        }

        /// Queue one uplink item on the same ordered socket as the open frame.
        pub fn push_uplink(&self, value: Option<Value>) -> Result<(), MuxError> {
            self.send_uplink_frame(value, false)
        }

        /// Half-close the uplink after every previously queued item.
        pub fn end_uplink(&mut self) -> Result<(), MuxError> {
            self.send_uplink_frame(None, true)
        }

        fn send_uplink_frame(&self, value: Option<Value>, end: bool) -> Result<(), MuxError> {
            let socket = {
                let mut state = self.state.borrow_mut();
                let entry = state.streams.get_mut(&self.stream_id).ok_or_else(|| {
                    MuxError::Protocol(format!("{} stream has terminated", self.stream_id))
                })?;
                if entry.terminated {
                    return Err(MuxError::Protocol(format!(
                        "{} stream has terminated",
                        self.stream_id
                    )));
                }
                if entry.uplink_ended {
                    return Err(MuxError::Protocol(format!(
                        "{} uplink was ended",
                        self.stream_id
                    )));
                }
                if end {
                    entry.uplink_ended = true;
                }
                state
                    .registration
                    .as_ref()
                    .filter(|registration| {
                        registration.alive && registration.socket.ready_state() == WebSocket::OPEN
                    })
                    .map(|registration| registration.socket.clone())
            };
            let socket = socket.ok_or_else(|| MuxError::carrier_lost("WebSocket is not open"))?;
            let frame = if end {
                RemoteStreamClientFrame::End {
                    stream_id: self.stream_id.clone(),
                }
            } else {
                RemoteStreamClientFrame::Item {
                    stream_id: self.stream_id.clone(),
                    value,
                }
            };
            socket.send_with_str(&frame.to_text()).map_err(|error| {
                MuxError::carrier_lost(format!("WebSocket write failed: {error:?}"))
            })
        }

        /// Cancel this logical stream without affecting sibling streams.
        pub fn cancel(&mut self) {
            if self.completed {
                return;
            }
            self.completed = true;
            let socket = {
                let mut state = self.state.borrow_mut();
                state.streams.remove(&self.stream_id);
                state
                    .registration
                    .as_ref()
                    .filter(|registration| {
                        registration.alive && registration.socket.ready_state() == WebSocket::OPEN
                    })
                    .map(|registration| registration.socket.clone())
            };
            if let Some(socket) = socket {
                let frame = RemoteStreamClientFrame::Cancel {
                    stream_id: self.stream_id.clone(),
                };
                let _ = socket.send_with_str(&frame.to_text());
            }
        }
    }

    impl Drop for LogicalRemoteStream {
        fn drop(&mut self) {
            self.cancel();
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub use browser::{BrowserWebSocketMux, LogicalRemoteStream};
