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
    let gateway_peer = peer.gateway.clone();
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
