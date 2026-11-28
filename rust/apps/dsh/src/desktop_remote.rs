//! Desktop Host Remote endpoint bridge.
//!
//! The GPUI shell speaks the canonical Connection protocol: unary envelopes at
//! `/api/<endpoint>` and logical streams at `/api/remote.mux`. This module binds
//! both carriers to the native Typert dispatcher instead of leaving the desktop
//! supervisor's `/health` transport without application endpoints.

use std::path::Path;
use std::sync::Arc;

use dsh_api_gateway::units::u001::host_api::{CarrierUnaryResult, TypertGatewayRuntime};
use dsh_api_gateway::units::u001::host_events::RemoteEventBroker;
use dsh_api_gateway::units::u001::types::{
    CancelToken, Interactions, PeerScope, Principal, PrincipalKind,
};
use dsh_host::rpc::{Invocation, RemoteEndpoint, RemoteFailure, RemoteResult, RpcRouter};
use dsh_prelude::async_trait;
use dsh_prelude::serde_json::{Value, json};

struct GatewayEndpoint {
    endpoint: &'static str,
    gateway: Arc<TypertGatewayRuntime>,
}

#[async_trait]
impl RemoteEndpoint for GatewayEndpoint {
    async fn call(&self, invocation: Invocation, payload: Option<Value>) -> RemoteResult {
        let payload = payload.ok_or_else(|| RemoteFailure {
            code: "gateway/arguments-invalid".into(),
            message: format!("typert gateway: {}: missing RPC payload", self.endpoint),
            details: Default::default(),
        })?;
        let signal = CancelToken::new();
        let peer = PeerScope::with_id(
            invocation.peer.as_str().to_owned(),
            Principal {
                kind: PrincipalKind::Owner,
                id: None,
            },
            Interactions::Answer,
            CancelToken::new(),
        );
        self.gateway
            .invoke_carrier(self.endpoint, &payload, peer, signal)
            .await
            .map(|result| match result {
                CarrierUnaryResult::Value(value) => Some(value),
                CarrierUnaryResult::Absent => None,
            })
            .map_err(|failure| RemoteFailure {
                code: failure.code,
                message: failure.message,
                details: failure.details,
            })
    }
}

struct StaticEndpoint {
    value: Value,
}

#[async_trait]
impl RemoteEndpoint for StaticEndpoint {
    async fn call(&self, _invocation: Invocation, _payload: Option<Value>) -> RemoteResult {
        Ok(Some(self.value.clone()))
    }
}

fn register(
    router: &mut RpcRouter,
    endpoint: &'static str,
    target: Arc<dyn RemoteEndpoint>,
) -> anyhow::Result<()> {
    router
        .register(endpoint, target)
        .map_err(|error| anyhow::anyhow!("desktop host Remote registration failed: {error}"))
}

/// Compose the native browser/desktop command plane and register its unary
/// Remote endpoints on the desktop Host router. The returned gateway is also
/// installed as the `/api/remote.mux` stream owner.
pub async fn install_desktop_remote(
    router: &mut RpcRouter,
    state_root: &Path,
) -> anyhow::Result<Arc<TypertGatewayRuntime>> {
    let backend = dsh_app_web::backend::BrowserBackend::open(state_root)
        .await
        .map_err(|error| anyhow::anyhow!("desktop host backend failed to open: {error}"))?;
    let dispatcher = dsh_app_web::backend::compose_dispatcher_with_backend(backend);
    let gateway = Arc::new(TypertGatewayRuntime::new(
        dispatcher,
        RemoteEventBroker::new(None),
    ));

    const ENDPOINTS: &[&str] = &[
        "workspace/initializeDefault",
        "workspace/create",
        "workspace/rename",
        "workspace/archiveSession",
        "workspace/unarchiveSession",
        "workspace/pinSession",
        "workspace/unpinSession",
        "session/list",
        "session/create",
        "session/rename",
        "session/prompt",
        "session/cancel",
        "session/projections",
    ];
    for endpoint in ENDPOINTS {
        let target: Arc<dyn RemoteEndpoint> = Arc::new(GatewayEndpoint {
            endpoint,
            gateway: gateway.clone(),
        });
        register(router, endpoint, target)?;
    }

    // A fresh native desktop Host has no writable settings backing service yet.
    // Describing that truthfully as an empty, read-only document lets the shell
    // distinguish a connected host from transport failure without pretending
    // settings mutations are durable.
    register(
        router,
        "settings/describe",
        Arc::new(StaticEndpoint {
            value: json!({
                "writable": false,
                "hasDocument": false,
                "namespaces": []
            }),
        }),
    )?;
    Ok(gateway)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{Body, to_bytes};
    use axum::http::{Method, Request, StatusCode, header};
    use dsh_core::PeerId;
    use dsh_host::HostState;
    use dsh_host::rpc::{Admission, Rejection};
    use dsh_prelude::serde_json::{from_slice, json};
    use tower::Service;

    struct Admit;

    impl Admission for Admit {
        fn admit(
            &self,
            _: &axum::http::HeaderMap,
            _: &Method,
            _: &axum::http::Uri,
        ) -> std::result::Result<PeerId, Rejection> {
            Ok(PeerId::from("desktop-owner"))
        }
    }

    async fn unary(state: Arc<HostState>, endpoint: &str, args: Value) -> Value {
        let body = json!({
            "type": "client-request",
            "rpcId": "test-rpc",
            "method": endpoint,
            "payload": { "args": args }
        });
        let response = dsh_host::router(state)
            .call(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/{endpoint}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        from_slice(&to_bytes(response.into_body(), 16 * 1024).await.unwrap()).unwrap()
    }

    #[tokio::test]
    async fn desktop_remote_serves_settings_and_session_unary_endpoints() {
        let root = tempfile::tempdir().unwrap();
        let mut router = RpcRouter::new(Arc::new(Admit));
        let gateway = install_desktop_remote(&mut router, root.path())
            .await
            .expect("desktop remote composition installs");
        let state = Arc::new(HostState::new(router.with_gateway(gateway)));

        let settings = unary(state.clone(), "settings/describe", json!([])).await;
        assert_eq!(settings["rpcId"], "test-rpc");
        assert_eq!(settings["result"]["ok"], true);
        assert_eq!(settings["result"]["value"]["writable"], false);

        let sessions = unary(
            state,
            "session/list",
            json!({ "_request": { "limit": 20 } }),
        )
        .await;
        assert_eq!(sessions["rpcId"], "test-rpc");
        assert_eq!(
            sessions["result"]["ok"], true,
            "session/list failed: {sessions}"
        );
    }

    #[tokio::test]
    async fn desktop_remote_accepts_remote_mux_websocket_upgrade() {
        let root = tempfile::tempdir().unwrap();
        let mut router = RpcRouter::new(Arc::new(Admit));
        let gateway = install_desktop_remote(&mut router, root.path())
            .await
            .expect("desktop remote composition installs");
        let state = Arc::new(HostState::new(router.with_gateway(gateway)));
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let server = tokio::spawn(dsh_host::serve_until(
            dsh_host::HostOptions::desktop(),
            state.clone(),
            async move {
                let _ = stopped.await;
            },
        ));
        let address = state.lifecycle().ready().await.expect("host listens");
        let url = format!("ws://{address}/api/remote.mux");
        let (mut socket, response) = tokio_tungstenite::connect_async(url)
            .await
            .expect("remote mux upgrade succeeds");
        assert_eq!(response.status(), 101);
        futures::SinkExt::send(
            &mut socket,
            tokio_tungstenite::tungstenite::Message::Text(
                serde_json::json!({
                    "type": "open",
                    "streamId": "workspace-follow",
                    "endpoint": "workspace/follow",
                    "payload": { "args": {} }
                })
                .to_string()
                .into(),
            ),
        )
        .await
        .expect("workspace/follow open frame writes");
        let frame = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            futures::StreamExt::next(&mut socket),
        )
        .await
        .expect("workspace/follow produces an initial frame")
        .expect("workspace/follow socket remains open")
        .expect("workspace/follow frame is valid");
        let text = frame.into_text().expect("workspace/follow frame is text");
        let frame: Value = serde_json::from_str(&text).expect("frame is JSON");
        assert_eq!(frame["type"], "item", "unexpected mux frame: {frame}");
        assert_eq!(frame["streamId"], "workspace-follow");
        drop(socket);
        let _ = stop.send(());
        server
            .await
            .expect("host server joins")
            .expect("host server stops cleanly");
    }
}
