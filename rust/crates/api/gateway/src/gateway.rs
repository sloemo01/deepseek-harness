//! Host-facing Gateway facade: method registration, admission-checked
//! invocation, and unary dispatch. Application controllers implement
//! [`RemoteMethod`] in their own crates and register through
//! [`TypertGateway::register`]; this crate holds no business routes.

use async_trait::async_trait;
use futures::Stream;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::pin::Pin;
use std::sync::{Arc, RwLock, Weak};

use crate::access::CallResourceReader;
use crate::admission::{PeerScope, RemoteAccessPolicy, assert_peer_live, authorize_call};
use crate::config::GatewayConfig;
use crate::error::{GatewayErrorCode, RemoteError};
use crate::json::to_js_json;
use crate::signal::AbortSignal;
use crate::unary::{RpcResult, ServerResponse, parse_client_request, parse_remote_call};

pub use crate::stream::RemoteUplinkWindow;

/// Item stream of a streaming Remote method or a stream's uplink.
pub type RemoteItemStream = Pin<Box<dyn Stream<Item = Result<Option<Value>, RemoteError>> + Send>>;

/// One Remote method request after a carrier decoded its envelope.
pub struct InvokeRemoteRequest {
    pub namespace: String,
    pub method: String,
    pub args: Map<String, Value>,
    /// Peer the call speaks for; every carrier names it explicitly.
    pub peer: PeerScope,
    /// Carrier or direct-caller cancellation.
    pub signal: AbortSignal,
    /// Client-to-Host items of a logical stream.
    pub uplink: Option<RemoteItemStream>,
    /// Carrier frame capacity of the logical stream.
    pub uplink_window: Option<RemoteUplinkWindow>,
}

impl InvokeRemoteRequest {
    pub fn endpoint(&self) -> String {
        format!("{}/{}", self.namespace, self.method)
    }
}

/// What a method returned.
pub enum RemoteReply {
    /// Unary value; `None` is `undefined`.
    Value(Option<Value>),
    Stream(RemoteItemStream),
}

/// Service Definition for one registered Remote method.
#[async_trait]
pub trait RemoteMethod: Send + Sync {
    /// Readers of the resources this method's arguments touch.
    fn resources(&self) -> Vec<Arc<dyn CallResourceReader>> {
        Vec::new()
    }

    /// Validate named arguments; the default accepts every object.
    fn validate(
        &self,
        args: Map<String, Value>,
        _endpoint: &str,
    ) -> Result<Map<String, Value>, RemoteError> {
        Ok(args)
    }

    async fn invoke(&self, request: InvokeRemoteRequest) -> Result<RemoteReply, RemoteError>;
}

type MethodTable = RwLock<HashMap<String, Arc<dyn RemoteMethod>>>;

struct Inner {
    config: GatewayConfig,
    policy: Arc<dyn RemoteAccessPolicy>,
    methods: MethodTable,
}

/// The Remote Gateway Host carriers dispatch into.
#[derive(Clone)]
pub struct TypertGateway(Arc<Inner>);

/// Registration handle; dropping or disposing it removes the method.
#[must_use = "dropping the registration removes the method"]
pub struct MethodRegistration {
    gateway: Weak<Inner>,
    endpoint: String,
    method: Weak<dyn RemoteMethod>,
}

impl MethodRegistration {
    pub fn dispose(self) {}
}

impl Drop for MethodRegistration {
    fn drop(&mut self) {
        let Some(inner) = self.gateway.upgrade() else {
            return;
        };
        let mut methods = inner.methods.write().expect("method table lock");
        let current = methods.get(&self.endpoint).map(Arc::downgrade);
        if current.is_some_and(|current| Weak::ptr_eq(&current, &self.method)) {
            methods.remove(&self.endpoint);
        }
    }
}

impl TypertGateway {
    pub fn new(config: GatewayConfig, policy: Arc<dyn RemoteAccessPolicy>) -> Self {
        Self(Arc::new(Inner {
            config,
            policy,
            methods: RwLock::default(),
        }))
    }

    pub fn config(&self) -> &GatewayConfig {
        &self.0.config
    }

    /// Register `<namespace>/<method>`; a second live registration is ambiguous.
    pub fn register(
        &self,
        endpoint: &str,
        method: Arc<dyn RemoteMethod>,
    ) -> Result<MethodRegistration, RemoteError> {
        let mut methods = self.0.methods.write().expect("method table lock");
        if methods.contains_key(endpoint) {
            return Err(RemoteError::gateway(
                GatewayErrorCode::AmbiguousEndpoint,
                endpoint,
                "more than one Remote method is registered",
                None,
            ));
        }
        let weak = Arc::downgrade(&method);
        methods.insert(endpoint.to_owned(), method);
        Ok(MethodRegistration {
            gateway: Arc::downgrade(&self.0),
            endpoint: endpoint.to_owned(),
            method: weak,
        })
    }

    fn resolve(&self, endpoint: &str) -> Result<Arc<dyn RemoteMethod>, RemoteError> {
        let methods = self.0.methods.read().expect("method table lock");
        methods.get(endpoint).cloned().ok_or_else(|| {
            RemoteError::gateway(
                GatewayErrorCode::ServiceUnavailable,
                endpoint,
                "no active Service provides this Remote method",
                None,
            )
        })
    }

    /// Validate, authorize, and invoke one call. Access is decided before the method runs.
    pub async fn invoke(
        &self,
        mut request: InvokeRemoteRequest,
    ) -> Result<RemoteReply, RemoteError> {
        let endpoint = request.endpoint();
        assert_peer_live(&request.peer, &endpoint)?;
        let method = self.resolve(&endpoint)?;
        request.args = method.validate(std::mem::take(&mut request.args), &endpoint)?;
        if !request.peer.principal().is_owner() {
            let readers = method.resources();
            let readers: Vec<&dyn CallResourceReader> =
                readers.iter().map(|reader| reader.as_ref()).collect();
            let resources = crate::access::call_resources(&readers, &request.args);
            authorize_call(
                self.0.policy.as_ref(),
                &request.peer,
                &endpoint,
                resources.as_deref(),
                &request.args,
            )?;
        }
        let signal = AbortSignal::any(&[request.signal.clone(), request.peer.signal().clone()]);
        request.signal = signal.clone();
        if signal.is_aborted() {
            return Err(RemoteError::cancelled(&endpoint));
        }
        tokio::select! {
            reply = method.invoke(request) => reply,
            () = signal.aborted() => Err(RemoteError::cancelled(&endpoint)),
        }
    }
}

/// Dispatch one decoded unary body for `endpoint` and build its response.
pub async fn dispatch_unary(
    gateway: &TypertGateway,
    endpoint: &str,
    body: &Value,
    peer: &PeerScope,
    signal: &AbortSignal,
) -> ServerResponse {
    let request = match parse_client_request(body, endpoint) {
        Ok(request) => request,
        Err(response) => return response,
    };
    let result = match parse_remote_call(endpoint, &request.payload, peer) {
        Err(error) => RpcResult::Err(error.to_failure()),
        Ok(call) => {
            let invocation = InvokeRemoteRequest {
                namespace: call.namespace,
                method: call.method,
                args: call.args,
                peer: peer.clone(),
                signal: signal.clone(),
                uplink: None,
                uplink_window: None,
            };
            match gateway.invoke(invocation).await {
                Ok(RemoteReply::Value(value)) => RpcResult::Ok {
                    value,
                    attachments: Vec::new(),
                },
                Ok(RemoteReply::Stream(_)) => RpcResult::Err(
                    RemoteError::gateway(
                        GatewayErrorCode::InvocationUnavailable,
                        endpoint,
                        &format!(
                            "stream Remote method {} requires the stream carrier",
                            to_js_json(&Value::from(endpoint))
                        ),
                        None,
                    )
                    .to_failure(),
                ),
                Err(error) => RpcResult::Err(error.to_failure()),
            }
        }
    };
    ServerResponse {
        rpc_id: request.rpc_id,
        result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::ArgumentResource;
    use crate::admission::{Interactions, OwnerOnlyAccess, Principal};
    use crate::ids::PeerId;
    use crate::unary::ServerResponseBody;
    use serde_json::json;

    struct Echo;

    #[async_trait]
    impl RemoteMethod for Echo {
        fn resources(&self) -> Vec<Arc<dyn CallResourceReader>> {
            vec![Arc::new(ArgumentResource {
                kind: "session".into(),
                argument: "id".into(),
                optional: true,
            })]
        }

        async fn invoke(&self, request: InvokeRemoteRequest) -> Result<RemoteReply, RemoteError> {
            Ok(RemoteReply::Value(Some(Value::Object(request.args))))
        }
    }

    fn body(method: &str, args: Value) -> Value {
        json!({"type": "client-request", "rpcId": "r", "method": method, "payload": {"args": args}})
    }

    #[tokio::test]
    async fn unary_dispatch_round_trip() {
        let gateway = TypertGateway::new(GatewayConfig::default(), Arc::new(OwnerOnlyAccess));
        let registration = gateway.register("demo/echo", Arc::new(Echo)).unwrap();
        assert!(gateway.register("demo/echo", Arc::new(Echo)).is_err());
        let owner = PeerScope::owner(Interactions::Answer);
        let signal = AbortSignal::new();
        let response = dispatch_unary(
            &gateway,
            "demo/echo",
            &body("demo/echo", json!({"id": "s"})),
            &owner,
            &signal,
        )
        .await;
        assert_eq!(
            response.encode(),
            ServerResponseBody::Json(
                r#"{"type":"server-response","rpcId":"r","result":{"ok":true,"value":{"id":"s"}}}"#
                    .into()
            )
        );

        let guest = PeerScope::new(
            PeerId::mint(),
            Principal::Other {
                kind: "remote".into(),
                fields: Map::new(),
            },
            Interactions::None,
        );
        let denied = dispatch_unary(
            &gateway,
            "demo/echo",
            &body("demo/echo", json!({})),
            &guest,
            &signal,
        )
        .await;
        let RpcResult::Err(failure) = denied.result else {
            panic!()
        };
        assert_eq!(failure.code, "remote-access/denied");

        drop(registration);
        let missing = dispatch_unary(
            &gateway,
            "demo/echo",
            &body("demo/echo", json!({})),
            &owner,
            &signal,
        )
        .await;
        let RpcResult::Err(failure) = missing.result else {
            panic!()
        };
        assert_eq!(failure.code, "gateway/service-unavailable");
    }
}
