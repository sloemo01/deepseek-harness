//! Canonical unary `POST /api/<endpoint>` bridge.

use std::sync::Arc;

use super::WebHostState;
use axum::body::{Body, to_bytes};
use axum::extract::State;
use axum::http::{HeaderValue, Request, Response, StatusCode, header};
use axum::response::IntoResponse;
use dsh_api_gateway::error::RemoteFailure as WireRemoteFailure;
use dsh_api_gateway::ids::RpcId;
use dsh_api_gateway::unary::{
    API_PATH, DEFAULT_MAX_REQUEST_BODY_BYTES, RpcResult, ServerResponse, ServerResponseBody,
    UnaryHttpRejection, check_unary_http, parse_body, parse_client_request,
};

fn rejection_response(rejection: UnaryHttpRejection) -> Response<Body> {
    let mut response = (
        StatusCode::from_u16(rejection.status()).unwrap(),
        rejection.body(),
    )
        .into_response();
    if rejection.closes_connection() {
        response
            .headers_mut()
            .insert(header::CONNECTION, HeaderValue::from_static("close"));
    }
    response
}

fn wire_failure(failure: dsh_api_gateway::units::u001::error::RemoteFailure) -> WireRemoteFailure {
    WireRemoteFailure {
        code: failure.code,
        message: failure.message,
        details: failure.details,
    }
}

fn json_response(text: String) -> Response<Body> {
    ([(header::CONTENT_TYPE, "application/json")], text).into_response()
}

fn multipart_response(parts: Vec<(String, bytes::Bytes)>, metadata: String) -> Response<Body> {
    let boundary = format!("----dsh-rpc-{}", uuid::Uuid::new_v4().simple());
    let mut body = Vec::new();
    for (name, bytes) in parts {
        body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\nContent-Type: application/octet-stream\r\n\r\n").as_bytes());
        body.extend_from_slice(&bytes);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"metadata\"\r\nContent-Type: application/json\r\n\r\n").as_bytes());
    body.extend_from_slice(metadata.as_bytes());
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (
        [(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )],
        body,
    )
        .into_response()
}

fn server_response(response: ServerResponse) -> Response<Body> {
    match response.encode() {
        ServerResponseBody::Json(text) => json_response(text),
        ServerResponseBody::Multipart { parts, metadata } => multipart_response(parts, metadata),
    }
}

/// Reconciled unary path: root Connection envelopes and failure shapes are
/// parsed/framed here, while method dispatch is the canonical u001
/// TypertGatewayRuntime. No parallel REST or SSE protocol is introduced.
pub async fn handle(
    State(state): State<Arc<WebHostState>>,
    request: Request<Body>,
) -> Response<Body> {
    let (parts, body) = request.into_parts();
    let target = parts
        .uri
        .path_and_query()
        .map(|value| value.as_str().to_owned())
        .unwrap_or_else(|| parts.uri.path().to_owned());
    let Some(admission) = state.admission().cloned() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(gateway) = state.gateway().cloned() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !admission.is_trusted(&parts.method, &target, &parts.headers) {
        return (StatusCode::FORBIDDEN, "forbidden").into_response();
    }
    let peer = match admission
        .authenticate_api(&parts.method, &target, &parts.headers)
        .await
    {
        Ok(peer) => peer,
        Err(response) => return response,
    };

    let content_type = parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok());
    let endpoint = match check_unary_http(
        API_PATH,
        parts.method.as_str(),
        parts.uri.path(),
        content_type,
    ) {
        Ok(endpoint) => endpoint.to_owned(),
        Err(rejection) => return rejection_response(rejection),
    };

    if let Some(length) = parts
        .headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<usize>().ok())
        && length > DEFAULT_MAX_REQUEST_BODY_BYTES
    {
        return rejection_response(UnaryHttpRejection::PayloadTooLarge);
    }
    let bytes = match to_bytes(body, DEFAULT_MAX_REQUEST_BODY_BYTES + 1).await {
        Ok(bytes) if bytes.len() <= DEFAULT_MAX_REQUEST_BODY_BYTES => bytes,
        _ => return rejection_response(UnaryHttpRejection::PayloadTooLarge),
    };
    let body_json = match parse_body(&bytes) {
        Ok(value) => value,
        Err(rejection) => return rejection_response(rejection),
    };
    let request = match parse_client_request(&body_json, &endpoint) {
        Ok(request) => request,
        Err(response) => return server_response(response),
    };

    let result = gateway
        .invoke_carrier(
            &endpoint,
            &request.payload,
            peer.gateway.clone(),
            peer.gateway.signal.clone(),
        )
        .await;
    let result = match result {
        Ok(dsh_api_gateway::units::u001::host_api::CarrierUnaryResult::Value(value)) => {
            RpcResult::Ok {
                value: Some(value),
                // u001's serde_json facade cannot carry detached byte values yet;
                // when a native byte facade supplies them, ServerResponse already
                // owns canonical multipart framing below.
                attachments: Vec::new(),
            }
        }
        Ok(dsh_api_gateway::units::u001::host_api::CarrierUnaryResult::Absent) => RpcResult::Ok {
            value: None,
            attachments: Vec::new(),
        },
        Err(failure) => RpcResult::Err(wire_failure(failure)),
    };
    server_response(ServerResponse {
        rpc_id: RpcId::new_unchecked(request.rpc_id.as_str()),
        result,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Map, json};

    #[test]
    fn failure_conversion_preserves_wire_fields() {
        let mut details = Map::new();
        details.insert("endpoint".into(), json!("a/b"));
        let failure = wire_failure(
            dsh_api_gateway::units::u001::error::RemoteFailure::with_details(
                "gateway/test",
                "message",
                details,
            ),
        );
        assert_eq!(failure.code, "gateway/test");
        assert_eq!(failure.message, "message");
        assert_eq!(failure.details["endpoint"], json!("a/b"));
    }

    #[test]
    fn oversize_rejection_closes_connection() {
        let response = rejection_response(UnaryHttpRejection::PayloadTooLarge);
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(response.headers()[header::CONNECTION], "close");
    }
}

#[cfg(test)]
mod host_tests {
    use super::*;
    use crate::webhost::admission::AdmissionController;
    use crate::webhost::{WebHostConfig, WebHostState, router};
    use async_trait::async_trait;
    use axum::body::Body;
    use axum::http::header;
    use axum::http::{Request, StatusCode};
    use dsh_api_gateway::units::u001::gateway::{
        RegisteredRemoteMethod, RemoteMethodHandler, TypertGatewayDispatcher,
    };
    use dsh_api_gateway::units::u001::host_api::TypertGatewayRuntime;
    use dsh_api_gateway::units::u001::host_events::RemoteEventBroker;
    use dsh_api_gateway::units::u001::types::{
        InvocationDescriptor, InvocationReceiver, TypertCodec,
    };
    use dsh_host_authentication_token::units::u010c::{
        AuthenticationTokenRuntime, Config as AuthConfig, CredentialProviderFacade,
        InMemoryCredentialProvider, ProcessOwner,
    };
    use serde_json::json;
    use tower::Service;
    use url::Url;

    struct Echo;

    #[async_trait]
    impl RemoteMethodHandler for Echo {
        async fn invoke(
            &self,
            _args: Vec<serde_json::Value>,
            _invocation: Arc<dsh_api_gateway::units::u001::gateway::GatewayInvocation>,
        ) -> Result<serde_json::Value, dsh_api_gateway::units::u001::error::RemoteFailure> {
            Ok(json!({"answer": 42}))
        }
    }

    fn gateway_runtime() -> Arc<TypertGatewayRuntime> {
        let mut dispatcher = TypertGatewayDispatcher::new();
        dispatcher.register(RegisteredRemoteMethod {
            descriptor: InvocationDescriptor {
                id: "test/echo".into(),
                service: "test".into(),
                namespace: "test".into(),
                method: "echo".into(),
                implementation: None,
                mode: None,
                invocation: InvocationReceiver::Direct,
                parameters: Vec::new(),
                uplink: None,
                cancellation: false,
                result: TypertCodec::SrcJson,
                scope: None,
            },
            resources: Vec::new(),
            handler: Arc::new(Echo),
        });
        Arc::new(TypertGatewayRuntime::new(
            dispatcher,
            RemoteEventBroker::new(None),
        ))
    }

    async fn fixture() -> (axum::Router, String) {
        let config = WebHostConfig::ephemeral();
        let credentials = InMemoryCredentialProvider::default();
        let runtime = AuthenticationTokenRuntime::create(
            &ProcessOwner::new(),
            &credentials as &dyn CredentialProviderFacade,
            AuthConfig::default(),
        )
        .await
        .unwrap();
        let launch = runtime.entry_url("http://127.0.0.1:3080").unwrap().url;
        let launch = Url::parse(&launch).unwrap();
        let token = launch
            .query_pairs()
            .find(|(name, _)| name == "token")
            .map(|(_, value)| value.into_owned())
            .unwrap();
        let admission = AdmissionController::from_runtime(&config, runtime);
        let state =
            WebHostState::with_admission(config, Some(gateway_runtime()), Some(admission)).unwrap();
        let mut router = router(state);
        let connect = Request::builder()
            .uri(format!("/connect?token={token}"))
            .header(header::HOST, "127.0.0.1:3080")
            .body(Body::empty())
            .unwrap();
        let connect = router.call(connect).await.unwrap();
        assert_eq!(connect.status(), StatusCode::FOUND);
        let cookie = connect
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .next()
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        (router, cookie)
    }

    fn rpc_request(path: &str, cookie: &str, body: serde_json::Value) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri(path)
            .header(header::HOST, "127.0.0.1:3080")
            .header(header::COOKIE, cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&body).unwrap()))
            .unwrap()
    }

    #[tokio::test]
    async fn unary_dispatch_echoes_rpc_id_and_canonical_success_shape() {
        let (mut router, cookie) = fixture().await;
        let response = router
            .call(rpc_request(
                "/api/test/echo",
                &cookie,
                json!({"type":"client-request","rpcId":"r-1","method":"test/echo","payload":{"args":{}}}),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
        let body = to_bytes(response.into_body(), 4096).await.unwrap();
        assert_eq!(
            std::str::from_utf8(&body).unwrap(),
            r#"{"type":"server-response","rpcId":"r-1","result":{"ok":true,"value":{"answer":42}}}"#
        );
    }

    #[tokio::test]
    async fn method_mismatch_is_envelope_failure_not_http_failure() {
        let (mut router, cookie) = fixture().await;
        let response = router
            .call(rpc_request(
                "/api/test/echo",
                &cookie,
                json!({"type":"client-request","rpcId":"r-2","method":"test/other","payload":{"args":{}}}),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 8192).await.unwrap();
        let text = std::str::from_utf8(&body).unwrap();
        assert!(text.contains(r#""rpcId":"r-2""#));
        assert!(text.contains(r#""code":"gateway/bad-request""#));
        assert!(text.contains("does not match endpoint"));
    }

    #[tokio::test]
    async fn http_level_rejections_match_the_oracle_shapes() {
        let (mut router, cookie) = fixture().await;
        let get = Request::builder()
            .uri("/api/test/echo")
            .header(header::HOST, "127.0.0.1:3080")
            .header(header::COOKIE, &cookie)
            .body(Body::empty())
            .unwrap();
        let response = router.call(get).await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(&body[..], b"not found");

        let mut wrong_type = rpc_request("/api/test/echo", &cookie, json!({}));
        wrong_type
            .headers_mut()
            .insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain"));
        let response = router.call(wrong_type).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(&body[..], b"content type must be application/json");

        let malformed = Request::builder()
            .method("POST")
            .uri("/api/test/echo")
            .header(header::HOST, "127.0.0.1:3080")
            .header(header::COOKIE, &cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{"))
            .unwrap();
        let response = router.call(malformed).await.unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(&body[..], b"body is not JSON");
    }

    #[tokio::test]
    async fn declared_oversize_body_is_413_and_connection_close() {
        let (mut router, cookie) = fixture().await;
        let request = Request::builder()
            .method("POST")
            .uri("/api/test/echo")
            .header(header::HOST, "127.0.0.1:3080")
            .header(header::COOKIE, &cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::CONTENT_LENGTH, DEFAULT_MAX_REQUEST_BODY_BYTES + 1)
            .body(Body::empty())
            .unwrap();
        let response = router.call(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(response.headers()[header::CONNECTION], "close");
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(&body[..], b"payload too large");
    }
}
