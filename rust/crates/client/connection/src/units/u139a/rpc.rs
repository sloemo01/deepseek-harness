//! Generic unary RPC contracts and validated transport envelopes.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub type RpcId = String;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConnectionRpcFailure {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub details: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ConnectionRpcResult<T = Value> {
    Ok {
        ok: bool,
        value: T,
    },
    Err {
        ok: bool,
        error: ConnectionRpcFailure,
    },
}

impl<T> ConnectionRpcResult<T> {
    pub fn success(value: T) -> Self {
        Self::Ok { ok: true, value }
    }
    pub fn failure(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Err {
            ok: false,
            error: ConnectionRpcFailure {
                code: code.into(),
                message: message.into(),
                details: BTreeMap::new(),
            },
        }
    }
    pub fn is_ok(&self) -> bool {
        matches!(self, Self::Ok { .. })
    }
}

pub fn transport_error(error: impl std::fmt::Display) -> ConnectionRpcResult<Value> {
    ConnectionRpcResult::failure("gateway/internal", error.to_string())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum RpcMessage {
    ClientRequest {
        #[serde(rename = "rpcId")]
        rpc_id: RpcId,
        method: String,
        payload: Value,
    },
    ServerResponse {
        #[serde(rename = "rpcId")]
        rpc_id: RpcId,
        result: ConnectionRpcResult<Value>,
    },
}

impl RpcMessage {
    pub fn request(rpc_id: impl Into<RpcId>, method: impl Into<String>, payload: Value) -> Self {
        Self::ClientRequest {
            rpc_id: rpc_id.into(),
            method: method.into(),
            payload,
        }
    }
    pub fn response(rpc_id: impl Into<RpcId>, result: ConnectionRpcResult<Value>) -> Self {
        Self::ServerResponse {
            rpc_id: rpc_id.into(),
            result,
        }
    }
    pub fn parse(raw: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(raw)
    }
    pub fn serialize(&self) -> String {
        serde_json::to_string(self).expect("RPC envelope serialization is infallible")
    }
}

/// One binary value separated from a successful RPC result before transport framing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionRpcAttachment {
    pub path: Vec<Value>,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ConnectionRpcHandlerResult {
    Ok {
        value: Value,
        attachments: Vec<ConnectionRpcAttachment>,
    },
    Err {
        error: ConnectionRpcFailure,
    },
}

impl ConnectionRpcHandlerResult {
    pub fn ok(value: Value) -> Self {
        Self::Ok {
            value,
            attachments: Vec::new(),
        }
    }
    pub fn err(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Err {
            error: ConnectionRpcFailure {
                code: code.into(),
                message: message.into(),
                details: BTreeMap::new(),
            },
        }
    }
}

/// Peer identity admitted to a Host. `principal` is opaque JSON supplied by the
/// authentication owner; `interactions` controls participation in forwarded human interaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    pub id: String,
    pub principal: Value,
    pub interactions: PeerInteractions,
    pub disposed: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PeerInteractions {
    #[default]
    Answer,
    None,
}

impl Peer {
    pub fn new(principal: Value, interactions: PeerInteractions) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            principal,
            interactions,
            disposed: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PeerAdmission {
    Peer(Peer),
    Rejection(u16),
}

#[async_trait::async_trait]
pub trait ConnectionRpcEndpoint: Send + Sync {
    async fn call(&self, endpoint: &str, payload: Value, peer: &Peer)
    -> ConnectionRpcHandlerResult;
}

/// In-process logical RPC registry preserving endpoint-prefix ownership and
/// `/api` interceptor ordering. Physical carriers are thin adapters over this registry.
#[derive(Default)]
pub struct RpcRouter {
    channels: std::sync::RwLock<BTreeMap<String, std::sync::Arc<dyn ConnectionRpcEndpoint>>>,
    interceptors: std::sync::RwLock<Vec<InterceptorEntry>>,
}

type InterceptorEntry = (
    std::sync::Arc<dyn Fn(&str) -> bool + Send + Sync>,
    std::sync::Arc<dyn ConnectionRpcEndpoint>,
);

impl RpcRouter {
    pub fn handle(
        self: &std::sync::Arc<Self>,
        channel: impl Into<String>,
        endpoint: std::sync::Arc<dyn ConnectionRpcEndpoint>,
    ) -> impl FnOnce() {
        let channel = channel.into();
        self.channels
            .write()
            .expect("RPC channels poisoned")
            .insert(channel.clone(), endpoint);
        let router = std::sync::Arc::downgrade(self);
        move || {
            if let Some(router) = router.upgrade() {
                router
                    .channels
                    .write()
                    .expect("RPC channels poisoned")
                    .remove(&channel);
            }
        }
    }

    pub fn intercept(
        self: &std::sync::Arc<Self>,
        matches: std::sync::Arc<dyn Fn(&str) -> bool + Send + Sync>,
        endpoint: std::sync::Arc<dyn ConnectionRpcEndpoint>,
    ) -> impl FnOnce() {
        let entry: InterceptorEntry = (matches.clone(), endpoint.clone());
        self.interceptors
            .write()
            .expect("RPC interceptors poisoned")
            .push(entry);
        let router = std::sync::Arc::downgrade(self);
        move || {
            if let Some(router) = router.upgrade() {
                router
                    .interceptors
                    .write()
                    .expect("RPC interceptors poisoned")
                    .retain(|(candidate, _)| !std::sync::Arc::ptr_eq(candidate, &matches));
            }
        }
    }

    pub async fn call(
        &self,
        channel: &str,
        endpoint: &str,
        payload: Value,
        peer: &Peer,
    ) -> ConnectionRpcResult<Value> {
        let handler = if channel == "/api" {
            self.interceptors
                .read()
                .expect("RPC interceptors poisoned")
                .iter()
                .find_map(|(matches, handler)| matches(endpoint).then_some(handler.clone()))
        } else {
            self.channels
                .read()
                .expect("RPC channels poisoned")
                .get(channel)
                .cloned()
        };
        let Some(handler) = handler else {
            return ConnectionRpcResult::failure(
                "gateway/not-found",
                format!("RPC endpoint is not registered: {endpoint}"),
            );
        };
        match handler.call(endpoint, payload, peer).await {
            ConnectionRpcHandlerResult::Ok { value, .. } => ConnectionRpcResult::success(value),
            ConnectionRpcHandlerResult::Err { error } => {
                ConnectionRpcResult::Err { ok: false, error }
            }
        }
    }
}
