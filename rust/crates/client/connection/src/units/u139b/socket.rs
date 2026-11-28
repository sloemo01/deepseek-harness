//! Physical socket selection and native WebSocket carrier behavior.

use std::collections::HashMap;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, AtomicUsize, Ordering},
};

use futures::{SinkExt, StreamExt};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

/// Socket events consumed by Gateway carriers. `Message` carries one complete
/// text frame, matching the browser MessageEvent data used by the TypeScript contract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectionWebSocketEvent {
    Open,
    Error(String),
    Close { code: Option<u16>, reason: String },
    Message(String),
}

pub type ConnectionWebSocketListener = Arc<dyn Fn(ConnectionWebSocketEvent) + Send + Sync>;

/// Text WebSocket operations shared by browser-shaped and native carriers.
/// Listener registration returns an identity because Rust closures have no
/// stable equality semantics analogous to JavaScript function identity.
pub trait ConnectionWebSocket: Send + Sync {
    /// Standard WebSocket state, from CONNECTING (0) through CLOSED (3).
    fn ready_state(&self) -> usize;
    fn send(&self, data: &str);
    fn close(&self, code: Option<u16>, reason: Option<&str>);
    fn add_event_listener(&self, listener: ConnectionWebSocketListener) -> u64;
    fn remove_event_listener(&self, id: u64);
}

pub type ConnectionWebSocketFactory =
    Arc<dyn Fn(String) -> Arc<dyn ConnectionWebSocket> + Send + Sync>;

/// Resolve a logical channel against the explicit Host or document-equivalent base.
/// Native Rust has no ambient `document`; callers must supply `base_url` when
/// using the generic helper outside a shell that provides one in its factory.
pub fn open_connection_web_socket(
    path: &str,
    factory: Option<ConnectionWebSocketFactory>,
    base_url: Option<&str>,
) -> Result<Arc<dyn ConnectionWebSocket>, String> {
    let base = base_url.ok_or_else(|| {
        "connection: WebSocket carrier requires streamBaseUrl outside a document".to_owned()
    })?;
    let url = resolve_web_socket_url(path, base)?;
    let factory = factory.unwrap_or_else(|| Arc::new(|url| native_web_socket(&url)));
    Ok(factory(url))
}

/// Exact URL resolution and protocol selection used by the browser helper.
pub fn resolve_web_socket_url(path: &str, base_url: &str) -> Result<String, String> {
    let relative = path.strip_prefix('/').unwrap_or(path);
    let base = reqwest::Url::parse(base_url).map_err(|error| error.to_string())?;
    let mut url = base.join(relative).map_err(|error| error.to_string())?;
    let scheme = if url.scheme() == "https:" || url.scheme() == "https" {
        "wss"
    } else {
        "ws"
    };
    url.set_scheme(scheme)
        .map_err(|_| "connection: invalid WebSocket base URL".to_owned())?;
    Ok(url.to_string())
}

struct NativeWebSocket {
    ready_state: AtomicUsize,
    outgoing: mpsc::UnboundedSender<Message>,
    listeners: Mutex<HashMap<u64, ConnectionWebSocketListener>>,
    next_listener: AtomicU64,
}

impl NativeWebSocket {
    fn emit(&self, event: ConnectionWebSocketEvent) {
        match event {
            ConnectionWebSocketEvent::Open => self.ready_state.store(1, Ordering::SeqCst),
            ConnectionWebSocketEvent::Close { .. } => self.ready_state.store(3, Ordering::SeqCst),
            _ => {}
        }
        let listeners: Vec<_> = self
            .listeners
            .lock()
            .expect("socket listeners poisoned")
            .values()
            .cloned()
            .collect();
        for listener in listeners {
            let event = event.clone();
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| listener(event))).is_err() {
                tracing::error!("[connection] WebSocket listener threw");
            }
        }
    }
}

impl ConnectionWebSocket for NativeWebSocket {
    fn ready_state(&self) -> usize {
        self.ready_state.load(Ordering::SeqCst)
    }

    fn send(&self, data: &str) {
        let _ = self.outgoing.send(Message::Text(data.to_owned().into()));
    }

    fn close(&self, code: Option<u16>, reason: Option<&str>) {
        if self.ready_state.load(Ordering::SeqCst) >= 2 {
            return;
        }
        self.ready_state.store(2, Ordering::SeqCst);
        let frame = tokio_tungstenite::tungstenite::protocol::CloseFrame {
            code: code
                .map(tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode::from)
                .unwrap_or(
                    tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode::Normal,
                ),
            reason: reason.unwrap_or_default().into(),
        };
        let _ = self.outgoing.send(Message::Close(Some(frame)));
    }

    fn add_event_listener(&self, listener: ConnectionWebSocketListener) -> u64 {
        let id = self.next_listener.fetch_add(1, Ordering::SeqCst) + 1;
        self.listeners
            .lock()
            .expect("socket listeners poisoned")
            .insert(id, listener);
        id
    }

    fn remove_event_listener(&self, id: u64) {
        self.listeners
            .lock()
            .expect("socket listeners poisoned")
            .remove(&id);
    }
}

/// Create a native asynchronous socket object before its connection completes,
/// mirroring the browser constructor's non-blocking behavior.
pub fn native_web_socket(url: &str) -> Arc<dyn ConnectionWebSocket> {
    let (outgoing, mut outgoing_rx) = mpsc::unbounded_channel::<Message>();
    let socket = Arc::new(NativeWebSocket {
        ready_state: AtomicUsize::new(0),
        outgoing,
        listeners: Mutex::new(HashMap::new()),
        next_listener: AtomicU64::new(0),
    });
    let task_socket = Arc::clone(&socket);
    let url = url.to_owned();
    tokio::spawn(async move {
        match tokio_tungstenite::connect_async(&url).await {
            Ok((stream, _)) => {
                task_socket.emit(ConnectionWebSocketEvent::Open);
                let (mut write, mut read) = stream.split();
                loop {
                    tokio::select! {
                        incoming = read.next() => {
                            match incoming {
                                Some(Ok(Message::Text(text))) => task_socket.emit(ConnectionWebSocketEvent::Message(text.to_string())),
                                Some(Ok(Message::Close(frame))) => {
                                    let (code, reason) = frame.map(|frame| (Some(u16::from(frame.code)), frame.reason.to_string())).unwrap_or((None, String::new()));
                                    task_socket.emit(ConnectionWebSocketEvent::Close { code, reason });
                                    return;
                                }
                                Some(Ok(_)) => {}
                                Some(Err(error)) => {
                                    task_socket.emit(ConnectionWebSocketEvent::Error(error.to_string()));
                                    task_socket.emit(ConnectionWebSocketEvent::Close { code: None, reason: String::new() });
                                    return;
                                }
                                None => {
                                    task_socket.emit(ConnectionWebSocketEvent::Close { code: None, reason: String::new() });
                                    return;
                                }
                            }
                        }
                        outgoing = outgoing_rx.recv() => {
                            let Some(message) = outgoing else { return; };
                            let is_close = matches!(message, Message::Close(_));
                            if write.send(message).await.is_err() {
                                task_socket.emit(ConnectionWebSocketEvent::Error("WebSocket send failed".to_owned()));
                                task_socket.emit(ConnectionWebSocketEvent::Close { code: None, reason: String::new() });
                                return;
                            }
                            if is_close {
                                task_socket.emit(ConnectionWebSocketEvent::Close { code: None, reason: String::new() });
                                return;
                            }
                        }
                    }
                }
            }
            Err(error) => {
                task_socket.emit(ConnectionWebSocketEvent::Error(error.to_string()));
                task_socket.emit(ConnectionWebSocketEvent::Close {
                    code: None,
                    reason: String::new(),
                });
            }
        }
    });
    socket
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_channels_beneath_host_mount_and_selects_secure_scheme() {
        assert_eq!(
            resolve_web_socket_url("/api/remote.mux", "http://host.example/tools/dsh/").unwrap(),
            "ws://host.example/tools/dsh/api/remote.mux"
        );
        assert_eq!(
            resolve_web_socket_url("/api/remote.mux", "https://host.example/tools/dsh/").unwrap(),
            "wss://host.example/tools/dsh/api/remote.mux"
        );
    }

    #[test]
    fn requires_explicit_base_outside_document() {
        let error = match open_connection_web_socket("/api/remote.mux", None, None) {
            Ok(_) => panic!("missing base unexpectedly opened a socket"),
            Err(error) => error,
        };
        assert_eq!(
            error,
            "connection: WebSocket carrier requires streamBaseUrl outside a document"
        );
    }
}
