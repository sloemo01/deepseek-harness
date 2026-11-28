//! Migration unit `u004c` for `packages/sdk/protocol`.
//!
//! Implements the SDK newline-delimited JSON-RPC 2.0 framing, exact response
//! classification/error propagation, request cancellation/close semantics, and
//! the named Harness SDK wire shapes as lossless serde values.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::Mutex as AsyncMutex;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value};
use dsh_prelude::uuid::Uuid;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

pub type JsonRpcId = Value;
pub type JsonRpcParams = Map<String, Value>;
pub type JsonRpcResult<T> = Result<T, JsonRpcFailure>;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{message}")]
pub struct JsonRpcFailure {
    pub message: String,
    pub code: Option<i64>,
    pub data: Option<Value>,
}

impl JsonRpcFailure {
    pub fn transport(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: None,
            data: None,
        }
    }
    pub fn response(code: Option<i64>, message: impl Into<String>, data: Option<Value>) -> Self {
        Self {
            message: message.into(),
            code,
            data,
        }
    }
}

pub type RequestHandler = Arc<
    dyn Fn(
            String,
            JsonRpcParams,
        )
            -> dsh_prelude::futures::future::BoxFuture<'static, Result<Value, JsonRpcFailure>>
        + Send
        + Sync,
>;
pub type NotificationHandler = Arc<dyn Fn(String, JsonRpcParams) + Send + Sync>;

#[derive(Debug, Clone, PartialEq)]
pub enum JsonRpcFrame {
    Request {
        id: JsonRpcId,
        method: String,
        params: JsonRpcParams,
    },
    Response {
        id: JsonRpcId,
        result: Option<Value>,
        error: Option<Value>,
    },
    Notification {
        method: String,
        params: JsonRpcParams,
    },
    Malformed,
}

fn object_params(value: Option<&Value>) -> JsonRpcParams {
    match value {
        Some(Value::Object(object)) => object.clone(),
        _ => Map::new(),
    }
}

fn valid_id(value: Option<&Value>) -> Option<JsonRpcId> {
    match value {
        Some(id @ Value::String(_)) => Some(id.clone()),
        Some(id @ Value::Number(_)) => Some(id.clone()),
        _ => None,
    }
}

/// Parse one trimmed line. Malformed JSON and non-object frames are ignored by design.
pub fn parse_json_rpc_line(line: &str) -> Option<JsonRpcFrame> {
    let value: Value = dsh_prelude::serde_json::from_str(line).ok()?;
    let Value::Object(frame) = value else {
        return None;
    };
    let id = valid_id(frame.get("id"));
    let method = frame
        .get("method")
        .and_then(Value::as_str)
        .map(str::to_owned);
    match (id, method) {
        (Some(id), Some(method)) => Some(JsonRpcFrame::Request {
            id,
            method,
            params: object_params(frame.get("params")),
        }),
        (Some(id), None) => Some(JsonRpcFrame::Response {
            id,
            result: frame.get("result").cloned(),
            error: frame.get("error").cloned(),
        }),
        (None, Some(method)) => Some(JsonRpcFrame::Notification {
            method,
            params: object_params(frame.get("params")),
        }),
        (None, None) => None,
    }
}

fn response_error(value: &Value) -> JsonRpcFailure {
    let Value::Object(error) = value else {
        return JsonRpcFailure::response(None, "JSON-RPC error", None);
    };
    JsonRpcFailure::response(
        error.get("code").and_then(Value::as_i64),
        error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("JSON-RPC error"),
        error.get("data").cloned(),
    )
}

struct Shared {
    pending: Mutex<HashMap<String, oneshot::Sender<Result<Value, JsonRpcFailure>>>>,
    failure: Mutex<Option<JsonRpcFailure>>,
}

fn id_key(id: &JsonRpcId) -> String {
    dsh_prelude::serde_json::to_string(id).expect("JSON-RPC id serializes")
}

/// Line-delimited endpoint over caller-owned async streams. Input end and input
/// errors permanently reject pending and future outbound requests; malformed
/// peer lines are ignored. Missing methods produce `-32601`; handler failures
/// produce `-32603` unless they already carry a wire code.
pub struct JsonRpcLineTransport {
    shared: Arc<Shared>,
    output: Arc<AsyncMutex<Box<dyn AsyncWrite + Send + Unpin>>>,
    close: CancellationToken,
    request_handler: Arc<Mutex<Option<RequestHandler>>>,
    notification_handler: Arc<Mutex<Option<NotificationHandler>>>,
    reader: tokio::task::JoinHandle<()>,
}

impl JsonRpcLineTransport {
    pub fn start<R, W>(input: R, output: W) -> Self
    where
        R: AsyncRead + Send + Unpin + 'static,
        W: AsyncWrite + Send + Unpin + 'static,
    {
        let shared = Arc::new(Shared {
            pending: Mutex::new(HashMap::new()),
            failure: Mutex::new(None),
        });
        let close = CancellationToken::new();
        let output = Arc::new(AsyncMutex::new(
            Box::new(output) as Box<dyn AsyncWrite + Send + Unpin>
        ));
        let request_handler: Arc<Mutex<Option<RequestHandler>>> = Arc::new(Mutex::new(None));
        let notification_handler: Arc<Mutex<Option<NotificationHandler>>> =
            Arc::new(Mutex::new(None));
        let reader = {
            let shared = shared.clone();
            let close = close.clone();
            let output = output.clone();
            let request_handler = request_handler.clone();
            let notification_handler = notification_handler.clone();
            tokio::spawn(async move {
                let mut input = input;
                let mut bytes = Vec::new();
                let mut chunk = [0u8; 8192];
                loop {
                    tokio::select! {
                        _ = close.cancelled() => break,
                        read = input.read(&mut chunk) => {
                            match read {
                                Ok(0) => {
                                    process_bytes(&mut bytes, true, &shared, &output, &request_handler, &notification_handler).await;
                                    fail_shared(&shared, JsonRpcFailure::transport("JSON-RPC input closed"));
                                    break;
                                }
                                Ok(count) => {
                                    bytes.extend_from_slice(&chunk[..count]);
                                    process_bytes(&mut bytes, false, &shared, &output, &request_handler, &notification_handler).await;
                                }
                                Err(error) => {
                                    fail_shared(&shared, JsonRpcFailure::transport(error.to_string()));
                                    break;
                                }
                            }
                        }
                    }
                }
            })
        };
        Self {
            shared,
            output,
            close,
            request_handler,
            notification_handler,
            reader,
        }
    }

    pub fn on_request(&self, handler: RequestHandler) {
        *self
            .request_handler
            .lock()
            .expect("request handler poisoned") = Some(handler);
    }

    pub fn on_notification(&self, handler: NotificationHandler) {
        *self
            .notification_handler
            .lock()
            .expect("notification handler poisoned") = Some(handler);
    }

    /// Send one request and await its response. Cancellation abandons the waiter;
    /// a late response is ignored because no state remains.
    pub async fn request(
        &self,
        method: &str,
        params: JsonRpcParams,
        cancellation: Option<CancellationToken>,
    ) -> JsonRpcResult<Value> {
        if let Some(failure) = self
            .shared
            .failure
            .lock()
            .expect("failure poisoned")
            .clone()
        {
            return Err(failure);
        }
        let id = Value::String(Uuid::new_v4().to_string());
        let key = id_key(&id);
        let (sender, receiver) = oneshot::channel();
        self.shared
            .pending
            .lock()
            .expect("pending poisoned")
            .insert(key.clone(), sender);
        let frame = dsh_prelude::serde_json::json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        let write = async {
            let mut output = self.output.lock().await;
            output.write_all(frame.to_string().as_bytes()).await?;
            output.write_all(b"\n").await?;
            output.flush().await
        };
        if let Err(error) = write.await {
            self.shared
                .pending
                .lock()
                .expect("pending poisoned")
                .remove(&key);
            let failure = JsonRpcFailure::transport(error.to_string());
            fail_shared(&self.shared, failure.clone());
            return Err(failure);
        }
        let waiting = async {
            receiver
                .await
                .unwrap_or_else(|_| Err(JsonRpcFailure::transport("JSON-RPC transport closed")))
        };
        match cancellation {
            None => waiting.await,
            Some(token) => tokio::select! {
                result = waiting => result,
                _ = token.cancelled() => {
                    self.shared.pending.lock().expect("pending poisoned").remove(&key);
                    Err(JsonRpcFailure::transport("JSON-RPC request aborted"))
                }
            },
        }
    }

    /// Send a notification; omitted params produce no `params` member.
    pub async fn notify(
        &self,
        method: &str,
        params: Option<JsonRpcParams>,
    ) -> Result<(), std::io::Error> {
        let mut frame = Map::new();
        frame.insert("jsonrpc".into(), Value::String("2.0".into()));
        frame.insert("method".into(), Value::String(method.into()));
        if let Some(params) = params {
            frame.insert("params".into(), Value::Object(params));
        }
        let mut output = self.output.lock().await;
        output
            .write_all(Value::Object(frame).to_string().as_bytes())
            .await?;
        output.write_all(b"\n").await?;
        output.flush().await
    }

    /// Reject pending/future outbound requests and stop the reader. Streams are not destroyed.
    pub async fn close(self) {
        self.close.cancel();
        fail_shared(
            &self.shared,
            JsonRpcFailure::transport("JSON-RPC transport closed"),
        );
        let _ = self.reader.await;
    }
}

fn fail_shared(shared: &Shared, failure: JsonRpcFailure) {
    {
        let mut stored = shared.failure.lock().expect("failure poisoned");
        if stored.is_none() {
            *stored = Some(failure.clone());
        }
    }
    let pending = std::mem::take(&mut *shared.pending.lock().expect("pending poisoned"));
    for (_, waiter) in pending {
        let _ = waiter.send(Err(failure.clone()));
    }
}

async fn write_frame(output: &Arc<AsyncMutex<Box<dyn AsyncWrite + Send + Unpin>>>, frame: Value) {
    let mut output = output.lock().await;
    let _ = output.write_all(frame.to_string().as_bytes()).await;
    let _ = output.write_all(b"\n").await;
    let _ = output.flush().await;
}

async fn process_bytes(
    bytes: &mut Vec<u8>,
    flush: bool,
    shared: &Arc<Shared>,
    output: &Arc<AsyncMutex<Box<dyn AsyncWrite + Send + Unpin>>>,
    request_handler: &Arc<Mutex<Option<RequestHandler>>>,
    notification_handler: &Arc<Mutex<Option<NotificationHandler>>>,
) {
    loop {
        let newline = bytes.iter().position(|byte| *byte == b'\n');
        let end = match newline {
            Some(index) => index,
            None if flush => bytes.len(),
            None => break,
        };
        if end == bytes.len() && !flush && newline.is_none() {
            break;
        }
        let raw = bytes.drain(..end).collect::<Vec<_>>();
        if newline.is_some() && bytes.first() == Some(&b'\n') {
            bytes.remove(0);
        } else if newline.is_some() {
            bytes.remove(0);
        }
        let line = String::from_utf8_lossy(&raw).trim().to_owned();
        if line.is_empty() {
            if flush { break } else { continue }
        }
        if let Some(frame) = parse_json_rpc_line(&line) {
            handle_frame(frame, shared, output, request_handler, notification_handler).await;
        }
        if flush {
            break;
        }
    }
}

async fn handle_frame(
    frame: JsonRpcFrame,
    shared: &Arc<Shared>,
    output: &Arc<AsyncMutex<Box<dyn AsyncWrite + Send + Unpin>>>,
    request_handler: &Arc<Mutex<Option<RequestHandler>>>,
    notification_handler: &Arc<Mutex<Option<NotificationHandler>>>,
) {
    match frame {
        JsonRpcFrame::Request { id, method, params } => {
            let handler = request_handler
                .lock()
                .expect("request handler poisoned")
                .clone();
            let response = match handler {
                None => {
                    dsh_prelude::serde_json::json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":format!("method not found: {method}")}})
                }
                Some(handler) => match handler(method.clone(), params).await {
                    Ok(result) => {
                        dsh_prelude::serde_json::json!({"jsonrpc":"2.0","id":id,"result":result})
                    }
                    Err(error) => {
                        dsh_prelude::serde_json::json!({"jsonrpc":"2.0","id":id,"error":{"code":error.code.unwrap_or(-32603),"message":error.message,"data":error.data}})
                    }
                },
            };
            write_frame(output, response).await;
        }
        JsonRpcFrame::Response { id, result, error } => {
            let waiter = shared
                .pending
                .lock()
                .expect("pending poisoned")
                .remove(&id_key(&id));
            if let Some(waiter) = waiter {
                let value = match error {
                    Some(error) if !error.is_null() => Err(response_error(&error)),
                    _ => Ok(result.unwrap_or(Value::Null)),
                };
                let _ = waiter.send(value);
            }
        }
        JsonRpcFrame::Notification { method, params } => {
            if let Some(handler) = notification_handler
                .lock()
                .expect("notification handler poisoned")
                .clone()
            {
                handler(method, params);
            }
        }
        JsonRpcFrame::Malformed => {}
    }
}

// ---- Named Harness SDK wire types ----

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeParams {
    pub cwd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_requests: Option<bool>,
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<SdkCapabilities>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SdkCapabilities {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_questions: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeResult {
    pub server_info: ServerInfo,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SdkUserQuestionRequest {
    pub request_id: String,
    pub session_id: String,
    pub questions: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SdkUserQuestionResult {
    Answers(Value),
    Cancelled { cancelled: bool },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SdkUserQuestionCancelled {
    pub request_id: String,
    pub session_id: String,
}

/// SDK prompt input: ordinary durable blocks plus inline encoded images. The
/// block union is merge-extensible, so the SDK boundary preserves exact JSON.
pub type SdkPromptContentBlock = Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionPromptParams {
    pub session_id: String,
    pub content_blocks: Vec<SdkPromptContentBlock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_zone: Option<String>,
}

pub type SessionQueryParams = SessionPromptParams;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionPromptResult {
    pub message_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum SessionQueryResult {
    #[serde(rename = "prompt")]
    Prompt {
        #[serde(rename = "messageId")]
        message_id: String,
    },
    #[serde(rename = "command")]
    Command { execution: Value },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionResumeParams {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWaitParams {
    pub session_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWorkingDirectoryParams {
    pub session_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWorkingDirectorySetParams {
    pub session_id: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionWorkingDirectoryResult {
    pub cwd: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SdkRunStatus {
    Ok,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEventNotification {
    pub session_id: String,
    pub event: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionStatusNotification {
    pub session_id: String,
    pub status: SessionStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionStatus {
    Idle,
    Running,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentStartedNotification {
    pub parent_session_id: String,
    pub child_session_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentFinishedNotification {
    pub provider: String,
    pub agent_id: String,
    pub parent_session_id: String,
    pub child_session_id: String,
    pub status: SdkRunStatus,
    pub stop_reason: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_assistant_message: Option<Vec<Value>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalRequestParams {
    pub session_id: String,
    pub tool_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRequestResult {
    pub outcome: ApprovalOutcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ApprovalOutcome {
    #[serde(rename = "allowed-once")]
    AllowedOnce,
    #[serde(rename = "rejected")]
    Rejected,
    #[serde(rename = "cancelled")]
    Cancelled,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_frames() {
        assert!(matches!(
            parse_json_rpc_line(r#"{"id":1,"method":"x"}"#),
            Some(JsonRpcFrame::Request { .. })
        ));
        assert!(matches!(
            parse_json_rpc_line(r#"{"id":"a","result":1}"#),
            Some(JsonRpcFrame::Response { .. })
        ));
        assert!(matches!(
            parse_json_rpc_line(r#"{"method":"n"}"#),
            Some(JsonRpcFrame::Notification { .. })
        ));
        assert!(parse_json_rpc_line("not json").is_none());
    }
}
