//! JSON unary Connection transport. Oracle: `packages/client/connection/src/{rpc,rpc-host,rpc-schema}.ts`.

use crate::{HostState, Phase};
use axum::{
    body::Bytes,
    extract::ws::{CloseFrame, Message as AxumMessage, WebSocket, WebSocketUpgrade},
    extract::{DefaultBodyLimit, FromRequest, Request, State},
    http::{HeaderMap, Method, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use dsh_api_gateway::unary::{
    API_PATH, RpcResult as WireRpcResult, ServerResponse, ServerResponseBody, check_unary_http,
    parse_body, parse_client_request,
};
use dsh_api_gateway::units::u001::host_api::TypertGatewayRuntime;
use dsh_api_gateway::units::u001::stream_server::{
    RemoteStreamMuxServerOptions, serve_remote_stream_mux_framed,
};
use dsh_api_gateway::units::u001::types::{
    CancelToken, Interactions, PeerScope, Principal, PrincipalKind,
};
use dsh_core::{PeerId, RpcId};
use dsh_prelude::{
    async_trait,
    serde_json::{Map, Value},
};
use futures::{Sink, Stream};
use std::{
    collections::HashMap,
    pin::Pin,
    sync::Arc,
    task::{Context as TaskContext, Poll},
};
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::{self, Message as WireMessage};

pub const REMOTE_STREAM_MUX_PATH: &str = "/api/remote.mux";
// packages/client/connection/src/http-bridge.ts
const MAX_REQUEST_BODY_BYTES: usize = 300 * 1024 * 1024;

/// Admission owns transport trust and credentials. No verifier means no Peer.
pub trait Admission: Send + Sync {
    fn admit(&self, headers: &HeaderMap, method: &Method, uri: &Uri) -> Result<PeerId, Rejection>;
}

#[derive(Debug, Clone, Copy)]
pub enum Rejection {
    Unauthorized,
    Forbidden,
    Unavailable,
}

/// Lifetime of one admitted RPC. Peer identity never comes from request JSON.
pub struct Invocation {
    pub peer: PeerId,
    request: watch::Receiver<()>,
    host: watch::Receiver<Phase>,
}

impl Invocation {
    pub async fn cancelled(&self) {
        let mut request = self.request.clone();
        let mut host = self.host.clone();
        tokio::select! {
            _ = request.changed() => {},
            _ = host.wait_for(|phase| phase.is_ending()) => {},
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RemoteFailure {
    pub code: String,
    pub message: String,
    pub details: Map<String, Value>,
}

impl std::fmt::Display for RemoteFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for RemoteFailure {}

pub type RemoteResult = Result<Option<Value>, RemoteFailure>;

/// The unary transport handles framing; the service owns argument validation,
/// Peer capability policy, and the value or structured failure it returns.
#[async_trait]
pub trait RemoteEndpoint: Send + Sync {
    async fn call(&self, invocation: Invocation, payload: Option<Value>) -> RemoteResult;
}

#[derive(Default)]
pub struct RpcRouter {
    admission: Option<Arc<dyn Admission>>,
    endpoints: HashMap<String, Arc<dyn RemoteEndpoint>>,
    gateway: Option<Arc<TypertGatewayRuntime>>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum RpcRegistrationError {
    Invalid(String),
    Duplicate(String),
}

impl std::fmt::Display for RpcRegistrationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(endpoint) => write!(f, "invalid RPC endpoint {endpoint:?}"),
            Self::Duplicate(endpoint) => {
                write!(f, "RPC endpoint {endpoint:?} is already registered")
            }
        }
    }
}

impl std::error::Error for RpcRegistrationError {}

impl RpcRouter {
    pub fn admission(&self) -> Option<&Arc<dyn Admission>> {
        self.admission.as_ref()
    }

    pub fn new(admission: Arc<dyn Admission>) -> Self {
        Self {
            admission: Some(admission),
            ..Self::default()
        }
    }

    /// Attach the canonical Typert gateway owner used by `/api/remote.mux`.
    /// Unary endpoints remain explicit registrations; this attachment owns only
    /// the WebSocket stream carrier.
    pub fn with_gateway(mut self, gateway: Arc<TypertGatewayRuntime>) -> Self {
        self.gateway = Some(gateway);
        self
    }

    pub fn gateway(&self) -> Option<&Arc<TypertGatewayRuntime>> {
        self.gateway.as_ref()
    }

    pub fn register(
        &mut self,
        endpoint: impl Into<String>,
        handler: Arc<dyn RemoteEndpoint>,
    ) -> Result<(), RpcRegistrationError> {
        use std::collections::hash_map::Entry;
        let endpoint = endpoint.into();
        if !valid_endpoint(&endpoint) || endpoint == "remote.mux" {
            return Err(RpcRegistrationError::Invalid(endpoint));
        }
        match self.endpoints.entry(endpoint) {
            Entry::Occupied(entry) => Err(RpcRegistrationError::Duplicate(entry.key().clone())),
            Entry::Vacant(entry) => {
                entry.insert(handler);
                Ok(())
            }
        }
    }
}

fn valid_endpoint(endpoint: &str) -> bool {
    endpoint.split('/').all(|segment| {
        !matches!(segment, "" | "." | "..")
            && segment
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_$.-".contains(&byte))
    })
}

pub(crate) async fn handle(State(state): State<Arc<HostState>>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let uri = parts.uri.clone();
    let content_type = parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok());
    let endpoint = match check_unary_http(API_PATH, parts.method.as_str(), uri.path(), content_type)
    {
        Ok(endpoint) => endpoint,
        Err(rejection) => {
            let status = StatusCode::from_u16(rejection.status()).unwrap();
            return (status, rejection.body()).into_response();
        }
    };
    let peer = match &state.remote.admission {
        Some(admission) => admission.admit(&parts.headers, &parts.method, &parts.uri),
        None => Err(Rejection::Unauthorized),
    };
    let peer = match peer {
        Ok(peer) => peer,
        Err(Rejection::Unauthorized) => {
            return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
        }
        Err(Rejection::Forbidden) => return (StatusCode::FORBIDDEN, "forbidden").into_response(),
        Err(Rejection::Unavailable) => {
            return (StatusCode::SERVICE_UNAVAILABLE, "service unavailable").into_response();
        }
    };
    let Some(handler) = state
        .remote
        .endpoints
        .get(endpoint)
        .filter(|_| parts.method == Method::POST)
    else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    let mut request = Request::from_parts(parts, body);
    DefaultBodyLimit::max(MAX_REQUEST_BODY_BYTES).apply(&mut request);
    let bytes = match Bytes::from_request(request, &()).await {
        Ok(bytes) => bytes,
        Err(error) if error.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return (
                StatusCode::PAYLOAD_TOO_LARGE,
                [(header::CONNECTION, "close")],
            )
                .into_response();
        }
        Err(_) => return (StatusCode::BAD_REQUEST, "body is not JSON").into_response(),
    };
    let message = match parse_body(&bytes) {
        Ok(message) => message,
        Err(rejection) => {
            let status = StatusCode::from_u16(rejection.status()).unwrap();
            return (status, rejection.body()).into_response();
        }
    };
    let client_request = match parse_client_request(&message, endpoint) {
        Ok(request) => request,
        Err(response) => return wire_response(response),
    };
    let id = RpcId::from(client_request.rpc_id.as_str());
    let host = state.lifecycle.subscribe();
    if host.borrow().is_ending() {
        return (StatusCode::SERVICE_UNAVAILABLE, "service unavailable").into_response();
    }
    let payload = Some(client_request.payload);
    let (_request_lifetime, request) = watch::channel(());
    let result = handler
        .call(
            Invocation {
                peer,
                request,
                host,
            },
            payload,
        )
        .await;
    response(id, result)
}

fn incoming_ws(message: AxumMessage) -> Option<WireMessage> {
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

fn outgoing_ws(message: WireMessage) -> Option<AxumMessage> {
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

struct AxumMuxSocket {
    socket: WebSocket,
}

impl Unpin for AxumMuxSocket {}

impl Stream for AxumMuxSocket {
    type Item = Result<WireMessage, axum::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Option<Self::Item>> {
        loop {
            return match Pin::new(&mut self.socket).poll_next(cx) {
                Poll::Ready(Some(Ok(message))) => match incoming_ws(message) {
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

    fn poll_ready(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
    ) -> Poll<Result<(), Self::Error>> {
        Pin::new(&mut self.socket).poll_ready(cx)
    }

    fn start_send(mut self: Pin<&mut Self>, item: WireMessage) -> Result<(), Self::Error> {
        let Some(item) = outgoing_ws(item) else {
            return Ok(());
        };
        Pin::new(&mut self.socket).start_send(item)
    }

    fn poll_flush(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
    ) -> Poll<Result<(), Self::Error>> {
        Pin::new(&mut self.socket).poll_flush(cx)
    }

    fn poll_close(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
    ) -> Poll<Result<(), Self::Error>> {
        Pin::new(&mut self.socket).poll_close(cx)
    }
}

/// Serve the canonical Remote stream mux for the desktop shell's authenticated
/// owner Peer. The unary route owns endpoint registration; this upgrade owns
/// only long-lived streams such as `session/follow`, `session/control`, and
/// `$events` fan-out.
pub(crate) async fn handle_remote_mux(
    State(state): State<Arc<HostState>>,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
    ws: WebSocketUpgrade,
) -> Response {
    let Some(gateway) = state.remote.gateway().cloned() else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    let peer = match &state.remote.admission {
        Some(admission) => admission.admit(&headers, &method, &uri),
        None => Err(Rejection::Unauthorized),
    };
    let peer = match peer {
        Ok(peer) => peer,
        Err(Rejection::Unauthorized) => {
            return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
        }
        Err(Rejection::Forbidden) => return (StatusCode::FORBIDDEN, "forbidden").into_response(),
        Err(Rejection::Unavailable) => {
            return (StatusCode::SERVICE_UNAVAILABLE, "service unavailable").into_response();
        }
    };
    let peer = PeerScope::with_id(
        peer.as_str().to_owned(),
        Principal {
            kind: PrincipalKind::Owner,
            id: None,
        },
        Interactions::Answer,
        CancelToken::new(),
    );
    let mut options = RemoteStreamMuxServerOptions::default();
    options.compression = false;
    ws.write_buffer_size(128 * 1024)
        .max_write_buffer_size(options.stream_outbox_bytes + 128 * 1024)
        .on_upgrade(move |socket| async move {
            serve_remote_stream_mux_framed(AxumMuxSocket { socket }, gateway, peer, options).await;
        })
        .into_response()
}

fn response(id: RpcId, result: RemoteResult) -> Response {
    let result = match result {
        Ok(value) => WireRpcResult::Ok {
            value,
            attachments: Vec::new(),
        },
        Err(RemoteFailure {
            code,
            message,
            details,
        }) => WireRpcResult::Err(dsh_api_gateway::error::RemoteFailure {
            code,
            message,
            details,
        }),
    };
    wire_response(ServerResponse {
        rpc_id: dsh_api_gateway::ids::RpcId::new_unchecked(id.as_str()),
        result,
    })
}

fn wire_response(response: ServerResponse) -> Response {
    match response.encode() {
        ServerResponseBody::Json(text) => {
            ([(header::CONTENT_TYPE, "application/json")], text).into_response()
        }
        // The legacy in-process endpoint facade cannot produce detached bytes;
        // canonical browser composition owns multipart when a byte facade exists.
        ServerResponseBody::Multipart { metadata, .. } => {
            ([(header::CONTENT_TYPE, "application/json")], metadata).into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{Body, to_bytes};
    use dsh_prelude::serde_json::{from_slice, json};
    use tower::Service;

    struct Admit;
    impl Admission for Admit {
        fn admit(&self, _: &HeaderMap, _: &Method, _: &Uri) -> Result<PeerId, Rejection> {
            Ok(PeerId::from("test-peer"))
        }
    }

    struct Echo;
    #[async_trait]
    impl RemoteEndpoint for Echo {
        async fn call(&self, invocation: Invocation, payload: Option<Value>) -> RemoteResult {
            assert_eq!(invocation.peer.as_str(), "test-peer");
            Ok(payload)
        }
    }

    async fn request(state: Arc<HostState>, body: Value) -> Response {
        crate::router(state)
            .call(
                Request::builder()
                    .method("POST")
                    .uri("/api/fixture/echo")
                    .header(header::CONTENT_TYPE, "application/json; charset=utf-8")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    async fn json_body(response: Response) -> Value {
        assert_eq!(response.status(), StatusCode::OK);
        from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap()
    }

    #[tokio::test]
    async fn unary_transport_admits_peers_and_echoes_correlation() {
        let body =
            json!({"type":"client-request","rpcId":"r1","method":"fixture/echo","payload":null});
        assert_eq!(
            request(Arc::new(HostState::default()), body.clone())
                .await
                .status(),
            StatusCode::UNAUTHORIZED
        );
        let mut remote = RpcRouter::new(Arc::new(Admit));
        remote.register("fixture/echo", Arc::new(Echo)).unwrap();
        assert!(matches!(
            remote.register("fixture/echo", Arc::new(Echo)),
            Err(RpcRegistrationError::Duplicate(_))
        ));
        let state = Arc::new(HostState::new(remote));
        assert_eq!(
            json_body(request(state.clone(), body).await).await,
            json!({"type":"server-response","rpcId":"r1","result":{"ok":true,"value":null}})
        );
        let failure = json_body(
            request(
                state,
                json!({
                    "type":"client-request","rpcId":"r2","method":"other","payload":null
                }),
            )
            .await,
        )
        .await;
        assert_eq!(
            failure,
            json!({"type":"server-response","rpcId":"r2","result":{"ok":false,
                "error":{"code":"gateway/bad-request","message":"method \"other\" does not match endpoint \"fixture/echo\"","details":{"issues":[]}}
            }})
        );
    }
}
