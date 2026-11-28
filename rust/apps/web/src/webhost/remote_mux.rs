//! Axum WebSocket upgrade composition for the canonical Remote stream mux.

use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use axum::extract::State;
use axum::extract::ws::{CloseFrame, Message as AxumMessage, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, Method, Response, StatusCode, Uri};
use axum::response::IntoResponse;
use dsh_api_gateway::units::u001::stream_server::serve_remote_stream_mux_framed;
use futures::{Sink, Stream};
use tokio_tungstenite::tungstenite;
use tokio_tungstenite::tungstenite::Message as WireMessage;

use super::WebHostState;

fn incoming(message: AxumMessage) -> Option<WireMessage> {
    match message {
        AxumMessage::Text(text) => Some(WireMessage::Text(text.as_str().into())),
        AxumMessage::Binary(bytes) => Some(WireMessage::Binary(bytes)),
        AxumMessage::Ping(bytes) => Some(WireMessage::Ping(bytes)),
        AxumMessage::Pong(bytes) => Some(WireMessage::Pong(bytes)),
        AxumMessage::Close(frame) => Some(WireMessage::Close(frame.map(|frame| {
            tungstenite::protocol::CloseFrame {
                code: tungstenite::protocol::frame::coding::CloseCode::from(frame.code),
                reason: frame.reason.as_str().into(),
            }
        }))),
    }
}

fn outgoing(message: WireMessage) -> Option<AxumMessage> {
    match message {
        WireMessage::Text(text) => Some(AxumMessage::Text(text.as_str().into())),
        WireMessage::Binary(bytes) => Some(AxumMessage::Binary(bytes)),
        WireMessage::Ping(bytes) => Some(AxumMessage::Ping(bytes)),
        WireMessage::Pong(bytes) => Some(AxumMessage::Pong(bytes)),
        WireMessage::Close(frame) => Some(AxumMessage::Close(frame.map(|frame| CloseFrame {
            code: frame.code.into(),
            reason: frame.reason.as_str().into(),
        }))),
        WireMessage::Frame(_) => None,
    }
}

/// Stream+Sink adapter over Axum's upgraded socket. The canonical mux still
/// owns frame interpretation, ordering, heartbeats, close behavior, logical
/// stream cancellation, and backpressure; this type is only the carrier seam.
struct AxumMuxSocket {
    socket: WebSocket,
}

impl Unpin for AxumMuxSocket {}

impl Stream for AxumMuxSocket {
    type Item = Result<WireMessage, axum::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        loop {
            return match Pin::new(&mut self.socket).poll_next(cx) {
                Poll::Ready(Some(Ok(message))) => match incoming(message) {
                    Some(message) => Poll::Ready(Some(Ok(message))),
                    None => continue,
                },
                Poll::Ready(Some(Err(error))) => Poll::Ready(Some(Err(error))),
                Poll::Ready(None) => Poll::Ready(None),
                Poll::Pending => Poll::Pending,
            };
        }
    }
}

impl Sink<WireMessage> for AxumMuxSocket {
    type Error = axum::Error;

    fn poll_ready(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Pin::new(&mut self.socket).poll_ready(cx)
    }

    fn start_send(mut self: Pin<&mut Self>, item: WireMessage) -> Result<(), Self::Error> {
        let Some(item) = outgoing(item) else {
            return Ok(());
        };
        Pin::new(&mut self.socket).start_send(item)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Pin::new(&mut self.socket).poll_flush(cx)
    }

    fn poll_close(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Pin::new(&mut self.socket).poll_close(cx)
    }
}

/// Mount `/api/remote.mux` as a WebSocket upgrade. Admission is decided before
/// the successful upgrade response; the admitted Peer object is then moved into
/// the socket task and cannot be swapped by later cookies or headers.
pub async fn handle(
    State(state): State<Arc<WebHostState>>,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
    ws: WebSocketUpgrade,
) -> Response<axum::body::Body> {
    let target = uri
        .path_and_query()
        .map(|value| value.as_str().to_owned())
        .unwrap_or_else(|| uri.path().to_owned());
    let Some(admission) = state.admission().cloned() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(gateway) = state.gateway().cloned() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !admission.is_trusted(&method, &target, &headers) {
        return (StatusCode::FORBIDDEN, "forbidden").into_response();
    }
    let peer = match admission
        .admit_mux_upgrade(&method, &target, &headers)
        .await
    {
        Ok(peer) => peer,
        Err(response) => return response,
    };

    let options = state.config().websocket;
    // Axum 0.8 deliberately exposes no permessage-deflate configuration. The
    // webhost therefore rejects compression=true at configuration time instead
    // of silently claiming extension support. Canonical mux behavior itself is
    // independent of that extension and remains in the Gateway owner.
    let api = peer.api.clone();
    let failed_api = api.clone();
    let failed_admission = admission.clone();
    let gateway_peer = peer.gateway.clone();
    let ws = ws.on_failed_upgrade(move |_| {
        if let Some(api) = failed_api {
            tokio::spawn(async move {
                failed_admission.release_api_socket(&api).await;
            });
        }
    });
    ws.write_buffer_size(128 * 1024)
        .max_write_buffer_size(options.stream_outbox_bytes + 128 * 1024)
        .on_upgrade(move |socket| {
            let gateway = gateway.clone();
            let admission = admission.clone();
            async move {
                serve_remote_stream_mux_framed(
                    AxumMuxSocket { socket },
                    gateway,
                    gateway_peer,
                    options,
                )
                .await;
                if let Some(api) = api {
                    admission.release_api_socket(&api).await;
                }
            }
        })
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axum_binary_maps_to_wire_binary() {
        assert!(matches!(
            incoming(AxumMessage::Binary(bytes::Bytes::from_static(b"x"))),
            Some(WireMessage::Binary(_))
        ));
    }

    #[test]
    fn wire_close_maps_to_axum_close() {
        let message = outgoing(WireMessage::Close(Some(
            tungstenite::protocol::CloseFrame {
                code: tungstenite::protocol::frame::coding::CloseCode::Policy,
                reason: "invalid Remote stream request".into(),
            },
        )));
        let Some(AxumMessage::Close(Some(frame))) = message else {
            panic!("close frame")
        };
        assert_eq!(frame.code, 1008);
        assert_eq!(frame.reason.as_str(), "invalid Remote stream request");
    }
}

#[cfg(test)]
mod integration_tests {
    use crate::webhost::admission::AdmissionController;
    use crate::webhost::{WebHostConfig, WebHostState, serve_until};
    use dsh_api_gateway::units::u001::gateway::TypertGatewayDispatcher;
    use dsh_api_gateway::units::u001::host_api::TypertGatewayRuntime;
    use dsh_api_gateway::units::u001::host_events::RemoteEventBroker;
    use dsh_host_authentication_token::units::u010c::{
        AuthenticationTokenRuntime, Config as AuthConfig, CredentialProviderFacade,
        InMemoryCredentialProvider, ProcessOwner,
    };
    use futures::{SinkExt, StreamExt};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;
    use tokio_tungstenite::tungstenite;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use url::Url;

    async fn running_host() -> (
        std::net::SocketAddr,
        String,
        tokio::sync::oneshot::Sender<()>,
        tokio::task::JoinHandle<std::io::Result<()>>,
    ) {
        let config = WebHostConfig::ephemeral();
        let credentials = InMemoryCredentialProvider::default();
        let auth = AuthenticationTokenRuntime::create(
            &ProcessOwner::new(),
            &credentials as &dyn CredentialProviderFacade,
            AuthConfig::default(),
        )
        .await
        .unwrap();
        let launch = auth.entry_url("http://127.0.0.1").unwrap().url;
        let launch = Url::parse(&launch).unwrap();
        let token = launch
            .query_pairs()
            .find(|(name, _)| name == "token")
            .map(|(_, value)| value.into_owned())
            .unwrap();
        let admission = AdmissionController::from_runtime(&config, auth);
        let gateway = Arc::new(TypertGatewayRuntime::new(
            TypertGatewayDispatcher::new(),
            RemoteEventBroker::new(None),
        ));
        let state = WebHostState::with_admission(config, Some(gateway), Some(admission)).unwrap();
        let server_state = state.clone();
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(serve_until(server_state, async move {
            let _ = stopped.await;
        }));
        let address = state.lifecycle().ready().await.unwrap();
        (address, token, stop, server)
    }

    async fn connect_cookie(address: std::net::SocketAddr, token: &str) -> String {
        let mut socket = TcpStream::connect(address).await.unwrap();
        socket
            .write_all(
                format!(
                    "GET /connect?token={token} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n"
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        let mut response = Vec::new();
        socket.read_to_end(&mut response).await.unwrap();
        let response = String::from_utf8(response).unwrap();
        assert!(response.starts_with("HTTP/1.1 302"), "{response}");
        response
            .split("\r\n")
            .find_map(|line| line.strip_prefix("set-cookie: "))
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned()
    }

    fn websocket_request(
        address: std::net::SocketAddr,
        cookie: &str,
    ) -> tungstenite::handshake::client::Request {
        let mut request = format!("ws://{address}/api/remote.mux")
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert("cookie", cookie.parse().unwrap());
        request
            .headers_mut()
            .insert("origin", format!("http://{address}").parse().unwrap());
        request
    }

    #[tokio::test]
    async fn axum_upgrade_carries_canonical_binary_close() {
        let (address, token, stop, server) = running_host().await;
        let cookie = connect_cookie(address, &token).await;
        let (mut socket, _) = tokio_tungstenite::connect_async(websocket_request(address, &cookie))
            .await
            .unwrap();
        socket
            .send(tungstenite::Message::Binary(bytes::Bytes::from_static(
                b"x",
            )))
            .await
            .unwrap();
        let close = tokio::time::timeout(std::time::Duration::from_secs(1), async {
            loop {
                match socket.next().await {
                    Some(Ok(tungstenite::Message::Close(frame))) => break frame,
                    Some(Ok(_)) => {}
                    other => panic!("unexpected websocket item: {other:?}"),
                }
            }
        })
        .await
        .unwrap();
        let frame = close.expect("close frame");
        assert_eq!(
            frame.code,
            tungstenite::protocol::frame::coding::CloseCode::Unsupported
        );
        assert_eq!(frame.reason.as_str(), "text messages required");
        let _ = stop.send(());
        server.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn wrong_origin_upgrade_is_denied_before_websocket_open() {
        let (address, token, stop, server) = running_host().await;
        let cookie = connect_cookie(address, &token).await;
        let mut request = websocket_request(address, &cookie);
        request
            .headers_mut()
            .insert("origin", "http://evil.example".parse().unwrap());
        let error = tokio_tungstenite::connect_async(request).await.unwrap_err();
        let text = error.to_string();
        assert!(text.contains("403"), "{text}");
        let _ = stop.send(());
        server.await.unwrap().unwrap();
    }
}
