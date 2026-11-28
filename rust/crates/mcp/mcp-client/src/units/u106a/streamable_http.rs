//! Streamable HTTP MCP transport.
//!
//! Implements the request/response core of the MCP Streamable HTTP protocol:
//! JSON-RPC POSTs with the required dual Accept header, server-assigned session
//! propagation, protocol-version headers after initialization, JSON responses,
//! and SSE-framed responses. Server listening streams and OAuth browser flow
//! are owned by the connection supervisor rather than this transport primitive.

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::RwLock;

#[derive(Debug, Clone, PartialEq)]
pub enum StreamableHttpFailure {
    Transport(String),
    HttpStatus { status: u16, body: String },
    MissingResponse,
    Protocol(String),
    Timeout { timeout_ms: u64 },
}

impl std::fmt::Display for StreamableHttpFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Transport(message) => write!(f, "{message}"),
            Self::HttpStatus { status, body } => {
                write!(f, "MCP HTTP endpoint returned status {status}: {body}")
            }
            Self::MissingResponse => write!(f, "MCP response had no result or error"),
            Self::Protocol(message) => write!(f, "{message}"),
            Self::Timeout { timeout_ms } => write!(f, "MCP request timed out after {timeout_ms} ms"),
        }
    }
}

impl std::error::Error for StreamableHttpFailure {}

pub struct StreamableHttpTransport {
    client: reqwest::Client,
    endpoint: String,
    headers: BTreeMap<String, String>,
    next_id: AtomicU64,
    session_id: RwLock<Option<String>>,
    protocol_version: RwLock<Option<String>>,
}

impl StreamableHttpTransport {
    pub fn new(endpoint: impl Into<String>, headers: BTreeMap<String, String>) -> Self {
        Self {
            client: reqwest::Client::new(),
            endpoint: endpoint.into(),
            headers,
            next_id: AtomicU64::new(1),
            session_id: RwLock::new(None),
            protocol_version: RwLock::new(None),
        }
    }

    pub async fn session_id(&self) -> Option<String> {
        self.session_id.read().await.clone()
    }

    /// Mark the negotiated protocol version. The header is sent only after
    /// initialization, exactly as required by the Streamable HTTP contract.
    pub async fn set_protocol_version(&self, version: impl Into<String>) {
        *self.protocol_version.write().await = Some(version.into());
    }

    /// Send one JSON-RPC request and await the correlated result. HTTP
    /// responses are accepted either as one JSON document or as an SSE stream
    /// whose event data carries JSON-RPC messages.
    pub async fn request_with_timeout(
        &self,
        method: &str,
        params: Option<Value>,
        timeout: Duration,
    ) -> Result<Value, StreamableHttpFailure> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let message = match params {
            Some(params) => json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}),
            None => json!({"jsonrpc":"2.0","id":id,"method":method}),
        };
        let operation = self.post_message(message.clone(), id);
        match tokio::time::timeout(timeout, operation).await {
            Ok(result) => result,
            Err(_) => Err(StreamableHttpFailure::Timeout {
                timeout_ms: timeout.as_millis() as u64,
            }),
        }
    }

    pub async fn request(
        &self,
        method: &str,
        params: Option<Value>,
    ) -> Result<Value, StreamableHttpFailure> {
        self.request_with_timeout(method, params, Duration::from_secs(60))
            .await
    }

    async fn post_message(
        &self,
        message: Value,
        expected_id: u64,
    ) -> Result<Value, StreamableHttpFailure> {
        let mut request = self
            .client
            .post(&self.endpoint)
            .header("accept", "application/json, text/event-stream")
            .header("content-type", "application/json")
            .json(&message);
        for (name, value) in &self.headers {
            request = request.header(name, value);
        }
        if let Some(session) = self.session_id.read().await.clone() {
            request = request.header("mcp-session-id", session);
        }
        if let Some(version) = self.protocol_version.read().await.clone() {
            request = request.header("mcp-protocol-version", version);
        }
        let response = request
            .send()
            .await
            .map_err(|error| StreamableHttpFailure::Transport(error.to_string()))?;
        if let Some(session) = response
            .headers()
            .get("mcp-session-id")
            .and_then(|value| value.to_str().ok())
        {
            *self.session_id.write().await = Some(session.to_owned());
        }
        let status = response.status();
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        let body = response
            .bytes()
            .await
            .map_err(|error| StreamableHttpFailure::Transport(error.to_string()))?;
        if !status.is_success() {
            return Err(StreamableHttpFailure::HttpStatus {
                status: status.as_u16(),
                body: String::from_utf8_lossy(&body).into_owned(),
            });
        }
        let body_text = String::from_utf8(body.to_vec())
            .map_err(|_| StreamableHttpFailure::Protocol("MCP HTTP response was not UTF-8".into()))?;
        let rpc_response = if content_type.starts_with("application/json") {
            serde_json::from_str::<Value>(&body_text).map_err(|error| {
                StreamableHttpFailure::Protocol(format!("invalid MCP JSON response: {error}"))
            })?
        } else if content_type.starts_with("text/event-stream") {
            let Some(value) = response_from_sse(&body_text, expected_id) else {
                return Err(StreamableHttpFailure::Protocol(
                    "MCP SSE response ended before the correlated JSON-RPC response".into(),
                ));
            };
            value
        } else if status.as_u16() == 202 && body_text.trim().is_empty() {
            return Err(StreamableHttpFailure::Protocol(
                "MCP endpoint accepted a request without returning its response".into(),
            ));
        } else {
            return Err(StreamableHttpFailure::Protocol(format!(
                "unsupported MCP response content type {content_type:?}"
            )));
        };
        if rpc_response.get("id").and_then(Value::as_u64) != Some(expected_id) {
            return Err(StreamableHttpFailure::Protocol(
                "MCP response id did not match the request".into(),
            ));
        }
        if let Some(error) = rpc_response.get("error") {
            return Err(StreamableHttpFailure::Protocol(format!(
                "MCP server error {}: {}",
                error.get("code").and_then(Value::as_i64).unwrap_or(0),
                error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown error")
            )));
        }
        rpc_response
            .get("result")
            .cloned()
            .ok_or(StreamableHttpFailure::MissingResponse)
    }

    /// Best-effort session termination. Servers are permitted not to support
    /// DELETE, so failures are intentionally ignored by callers.
    pub async fn close(self) {
        if let Some(session) = self.session_id.read().await.clone() {
            let mut request = self.client.delete(&self.endpoint);
            for (name, value) in &self.headers {
                request = request.header(name, value);
            }
            let _ = request.header("mcp-session-id", session).send().await;
        }
    }
}

/// Extract one correlated JSON-RPC response from an SSE byte stream. Event
/// fields are accumulated per event; multiple `data:` lines join with `\n` as
/// required by the SSE format.
pub fn response_from_sse(stream: &str, expected_id: u64) -> Option<Value> {
    for event in stream.replace("\r\n", "\n").split("\n\n") {
        let data = event
            .lines()
            .filter_map(|line| line.strip_prefix("data:").map(str::trim_start))
            .collect::<Vec<_>>()
            .join("\n");
        if data.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(&data) else {
            continue;
        };
        if value.get("id").and_then(Value::as_u64) == Some(expected_id) {
            return Some(value);
        }
    }
    None
}

/// High-level MCP methods over a Streamable HTTP endpoint.
pub struct StreamableHttpMcpConnection {
    transport: StreamableHttpTransport,
    tool_timeout: Duration,
}

impl StreamableHttpMcpConnection {
    pub fn new(transport: StreamableHttpTransport, tool_timeout: Duration) -> Self {
        Self {
            transport,
            tool_timeout,
        }
    }

    pub async fn initialize(
        &self,
        client_name: &str,
        client_version: &str,
        protocol_version: &str,
    ) -> Result<Value, StreamableHttpFailure> {
        let result = self
            .transport
            .request(
                "initialize",
                Some(json!({
                    "protocolVersion": protocol_version,
                    "capabilities": {},
                    "clientInfo": {"name": client_name, "version": client_version},
                })),
            )
            .await?;
        self.transport
            .set_protocol_version(protocol_version.to_owned())
            .await;
        Ok(result)
    }

    pub async fn list_tools(
        &self,
        cursor: Option<&str>,
    ) -> Result<Value, StreamableHttpFailure> {
        self.transport
            .request(
                "tools/list",
                cursor.map(|cursor| json!({"cursor": cursor})),
            )
            .await
    }

    pub async fn call_tool(
        &self,
        raw_name: &str,
        arguments: Value,
        timeout: Option<Duration>,
    ) -> Result<Value, StreamableHttpFailure> {
        self.transport
            .request_with_timeout(
                "tools/call",
                Some(json!({"name": raw_name, "arguments": arguments})),
                timeout.unwrap_or(self.tool_timeout),
            )
            .await
    }

    pub async fn close(self) {
        self.transport.close().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sse_response_skips_notifications_and_joins_data_lines() {
        let stream = concat!(
            "event: message\n",
            "data: {\"jsonrpc\":\"2.0\",\"method\":\"notice\"}\n\n",
            "event: message\n",
            "data: {\"jsonrpc\":\"2.0\",\"id\":7,\n",
            "data: \"result\":{\"ok\":true}}\n\n"
        );
        // JSON cannot be split arbitrarily across data lines and remain two
        // parseable documents in the MCP binding; verify correlated extraction
        // with one line plus a preceding notification.
        assert_eq!(response_from_sse(stream, 7).unwrap()["result"]["ok"], true);
        let valid = concat!(
            "data: {\"jsonrpc\":\"2.0\",\"method\":\"notice\"}\n\n",
            "data: {\"jsonrpc\":\"2.0\",\"id\":7,\"result\":{\"ok\":true}}\n\n"
        );
        assert_eq!(response_from_sse(valid, 7).unwrap()["result"]["ok"], true);
    }
}
