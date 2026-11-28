//! JSON unary Connection transport. Oracle: `packages/client/connection/src/{rpc,rpc-host,rpc-schema}.ts`.

use crate::{HostState, Phase};
use axum::{
    Json,
    body::Bytes,
    extract::{DefaultBodyLimit, FromRequest, Request, State},
    http::{HeaderMap, Method, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use dsh_core::{PeerId, RpcId};
use dsh_prelude::{
    async_trait,
    serde_json::{Map, Value, from_slice, json},
};
use std::{collections::HashMap, sync::Arc};
use tokio::sync::watch;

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
    let Some(endpoint) = uri
        .path()
        .strip_prefix("/api/")
        .filter(|value| valid_endpoint(value))
    else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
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
    let media_type = parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .map(str::trim);
    if !media_type.is_some_and(|value| value.eq_ignore_ascii_case("application/json")) {
        return (
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "content type must be application/json",
        )
            .into_response();
    }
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
    let Ok(mut message) = from_slice::<Value>(&bytes) else {
        return (StatusCode::BAD_REQUEST, "body is not JSON").into_response();
    };
    let rpc_id = message.get("rpcId").and_then(Value::as_str);
    let issues = envelope_issues(&message);
    let id = RpcId::from(rpc_id.unwrap_or("invalid-request"));
    if !issues.is_empty() {
        return bad_request(id, "invalid client-request message".into(), issues);
    }
    let method = message["method"].as_str().expect("method checked");
    if method != endpoint {
        return bad_request(
            id,
            format!(
                "method {} does not match endpoint {}",
                json!(method),
                json!(endpoint)
            ),
            vec![],
        );
    }
    let host = state.lifecycle.subscribe();
    if host.borrow().is_ending() {
        return (StatusCode::SERVICE_UNAVAILABLE, "service unavailable").into_response();
    }
    let payload = message
        .as_object_mut()
        .and_then(|object| object.remove("payload"));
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

fn input_type(value: Option<&Value>) -> &'static str {
    match value {
        None => "undefined",
        Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "boolean",
        Some(Value::Number(_)) => "number",
        Some(Value::String(_)) => "string",
        Some(Value::Array(_)) => "array",
        Some(Value::Object(_)) => "object",
    }
}

fn envelope_issues(message: &Value) -> Vec<Value> {
    if !message.is_object() {
        let received = input_type(Some(message));
        return vec![json!({
            "code":"invalid_type", "expected":"object", "path":[],
            "message":format!("Invalid input: expected object, received {received}"),
        })];
    }
    let mut issues = Vec::new();
    if message.get("type").and_then(Value::as_str) != Some("client-request") {
        issues.push(json!({
            "code":"invalid_value", "values":["client-request"], "path":["type"],
            "message":"Invalid input: expected \"client-request\"",
        }));
    }
    for key in ["rpcId", "method"] {
        let value = message.get(key);
        if !value.is_some_and(Value::is_string) {
            let received = input_type(value);
            issues.push(json!({
                "code":"invalid_type", "expected":"string", "path":[key],
                "message":format!("Invalid input: expected string, received {received}"),
            }));
        }
    }
    issues
}

fn bad_request(id: RpcId, message: String, issues: Vec<Value>) -> Response {
    response(
        id,
        Err(RemoteFailure {
            code: "gateway/bad-request".into(),
            message,
            details: Map::from_iter([("issues".into(), Value::Array(issues))]),
        }),
    )
}

fn response(id: RpcId, result: RemoteResult) -> Response {
    let result = match result {
        Ok(Some(value)) => json!({"ok":true,"value":value}),
        Ok(None) => json!({"ok":true}),
        Err(RemoteFailure {
            code,
            message,
            details,
        }) => json!({"ok":false,"error":{"code":code,"message":message,"details":details}}),
    };
    Json(json!({ "type": "server-response", "rpcId": id, "result": result })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{Body, to_bytes};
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
