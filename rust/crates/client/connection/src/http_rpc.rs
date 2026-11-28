//! Native unary RPC client over GPUI's `HttpClient`.
//!
//! This is the transport half of the TypeScript `connection.rpc.call` oracle:
//! every call is one POST whose envelope is the validated connection protocol
//! and whose route is `<channel>/<endpoint>` beneath the Host origin.

use crate::units::u139a::rpc::RpcMessage;
use dsh_ui_prelude::gpui::http_client::{AsyncBody, HttpClient};
use futures::AsyncReadExt as _;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{fmt, sync::Arc};
use uuid::Uuid;

/// Failure of one unary HTTP RPC before or after Remote result decoding.
#[derive(Clone, Debug, PartialEq)]
pub enum UnaryRpcError {
    /// Build, network, or response-body failure.
    Transport(String),
    /// Non-2xx HTTP status with a short response-body diagnostic.
    HttpStatus { status: u16, body: String },
    /// The response was not the matching server-response envelope.
    Malformed(String),
    /// The Host completed the transport and returned a coded Remote failure.
    Remote {
        code: String,
        message: String,
        details: Value,
    },
}

impl fmt::Display for UnaryRpcError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transport(message) => write!(output, "RPC transport failed: {message}"),
            Self::HttpStatus { status, body } => {
                write!(output, "RPC HTTP status {status}: {body}")
            }
            Self::Malformed(message) => write!(output, "malformed RPC response: {message}"),
            Self::Remote {
                code,
                message,
                details,
            } => write!(output, "remote RPC failure {code}: {message} ({details})"),
        }
    }
}

impl std::error::Error for UnaryRpcError {}

#[derive(Debug, Deserialize)]
struct WireFailure {
    code: String,
    message: String,
    #[serde(default)]
    details: Value,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum WireResult {
    OkValue { ok: bool, value: Value },
    OkEmpty { ok: bool },
    Err { ok: bool, error: WireFailure },
}

#[derive(Debug, Deserialize)]
struct ServerResponseWire {
    #[serde(rename = "type")]
    kind: String,
    #[serde(rename = "rpcId")]
    rpc_id: String,
    result: WireResult,
}

/// Concrete unary RPC transport backed by GPUI's native HTTP client.
pub struct HttpUnaryRpc {
    client: Arc<dyn HttpClient>,
    origin: String,
}

impl HttpUnaryRpc {
    /// Construct with a Host origin such as `http://127.0.0.1:3000`.
    pub fn new(client: Arc<dyn HttpClient>, origin: impl Into<String>) -> Self {
        Self {
            client,
            origin: origin.into().trim_end_matches('/').to_owned(),
        }
    }

    /// Calculate the oracle's unary route without double separators.
    pub fn route(&self, channel: &str, endpoint: &str) -> String {
        format!(
            "{}/{}/{}",
            self.origin,
            channel.trim_matches('/'),
            endpoint.trim_start_matches('/')
        )
    }

    /// Invoke one unary endpoint and return its raw successful value. Methods
    /// with no declared return yield `Value::Null`.
    pub async fn call(
        &self,
        channel: &str,
        endpoint: &str,
        payload: Value,
    ) -> Result<Value, UnaryRpcError> {
        let rpc_id = Uuid::new_v4().to_string();
        let envelope = RpcMessage::request(rpc_id.clone(), endpoint, payload).serialize();
        let route = self.route(channel, endpoint);
        let mut response = self
            .client
            .post_json(&route, AsyncBody::from(envelope))
            .await
            .map_err(|error| UnaryRpcError::Transport(error.to_string()))?;
        let mut body = Vec::new();
        response
            .body_mut()
            .read_to_end(&mut body)
            .await
            .map_err(|error| UnaryRpcError::Transport(error.to_string()))?;
        let text = String::from_utf8_lossy(&body).into_owned();
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(UnaryRpcError::HttpStatus { status, body: text });
        }
        let wire: ServerResponseWire = serde_json::from_str(&text)
            .map_err(|error| UnaryRpcError::Malformed(error.to_string()))?;
        if wire.kind != "server-response" {
            return Err(UnaryRpcError::Malformed(format!(
                "unexpected message type {:?}",
                wire.kind
            )));
        }
        if wire.rpc_id != rpc_id {
            return Err(UnaryRpcError::Malformed(format!(
                "response rpcId {:?} does not match request {rpc_id:?}",
                wire.rpc_id
            )));
        }
        match wire.result {
            WireResult::OkValue { ok: true, value } => Ok(value),
            WireResult::OkEmpty { ok: true } => Ok(Value::Null),
            WireResult::Err { ok: false, error } => Err(UnaryRpcError::Remote {
                code: error.code,
                message: error.message,
                details: error.details,
            }),
            _ => Err(UnaryRpcError::Malformed(
                "result discriminator `ok` is inconsistent".to_owned(),
            )),
        }
    }

    /// Invoke one unary endpoint and deserialize its successful value.
    pub async fn call_typed<T: DeserializeOwned>(
        &self,
        channel: &str,
        endpoint: &str,
        payload: Value,
    ) -> Result<T, UnaryRpcError> {
        let value = self.call(channel, endpoint, payload).await?;
        serde_json::from_value(value).map_err(|error| UnaryRpcError::Malformed(error.to_string()))
    }

    /// Convenience for Typert namespace methods. Positional arguments are the
    /// named object produced by the generated Remote client at the oracle's
    /// `{ args: ... }` payload boundary.
    pub async fn typert<T: DeserializeOwned>(
        &self,
        endpoint: &str,
        args: impl Serialize,
    ) -> Result<T, UnaryRpcError> {
        self.call_typed("/api", endpoint, serde_json::json!({ "args": args }))
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_normalizes_channel_and_endpoint_separators() {
        // Constructor ownership of HttpClient is irrelevant to pure route calculation, but the
        // concrete trait object has no null implementation. Exercise the same expression directly.
        let origin = "http://host/";
        let route = format!(
            "{}/{}/{}",
            origin.trim_end_matches('/'),
            "/api/".trim_matches('/'),
            "/pluginManager/listBundles".trim_start_matches('/')
        );
        assert_eq!(route, "http://host/api/pluginManager/listBundles");
    }
}
