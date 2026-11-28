//! Migration unit `u018b`: native Rust mirror of the Python SDK contract.
//!
//! The Python package remains the source compatibility surface for Python
//! callers. This Rust unit implements the same launch configuration, JSON-RPC
//! framing rules, notification/session-tree filtering, command validation, run
//! activity collection, and result projection so the native runtime and the
//! Python bridge cannot drift into separate protocols.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use dsh_prelude::serde_json::{Map, Value, json};

pub const DEFAULT_PROVIDER: &str = "deepseek-official";
pub const DEFAULT_MODEL: &str = "deepseek-v4-flash";
pub const DEFAULT_PROFILE: &str = "sdk";
pub const DEFAULT_INITIALIZE_TIMEOUT_SECONDS: f64 = 30.0;
pub const DEFAULT_SHUTDOWN_TIMEOUT_SECONDS: f64 = 1.0;
pub const JSONRPC_VERSION: &str = "2.0";
pub const MAX_SAFE_EVENT_SEQ: u64 = (1u64 << 53) - 1;

/// Runtime launch/configuration values. Startup input is intentionally not a
/// live mirror of Session state; Session commands never rewrite it.
#[derive(Clone, Debug, PartialEq)]
pub struct DeepSeekHarnessConfig {
    pub provider: String,
    pub model: String,
    pub reasoning_effort: Option<String>,
    pub max_tokens: Option<u64>,
    pub cwd: Option<PathBuf>,
    pub runtime_cwd: Option<PathBuf>,
    pub dsh_bin: Option<PathBuf>,
    pub profile: String,
    pub patches: Vec<PathBuf>,
    pub dsh_home: Option<PathBuf>,
    pub env: HashMap<String, String>,
    pub initialize_timeout_seconds: f64,
    pub request_timeout_seconds: Option<f64>,
    pub shutdown_timeout_seconds: Option<f64>,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
    pub approval_requests: bool,
}

impl Default for DeepSeekHarnessConfig {
    fn default() -> Self {
        Self {
            provider: DEFAULT_PROVIDER.into(),
            model: DEFAULT_MODEL.into(),
            reasoning_effort: None,
            max_tokens: None,
            cwd: None,
            runtime_cwd: None,
            dsh_bin: None,
            profile: DEFAULT_PROFILE.into(),
            patches: Vec::new(),
            dsh_home: None,
            env: HashMap::new(),
            initialize_timeout_seconds: DEFAULT_INITIALIZE_TIMEOUT_SECONDS,
            request_timeout_seconds: None,
            shutdown_timeout_seconds: Some(DEFAULT_SHUTDOWN_TIMEOUT_SECONDS),
            base_url: None,
            api_key: None,
            approval_requests: false,
        }
    }
}

/// Effective subprocess environment overlay. Explicit base_url/api_key win
/// over caller-supplied env keys exactly as the Python constructor does.
pub fn runtime_environment(config: &DeepSeekHarnessConfig) -> HashMap<String, String> {
    let mut env = config.env.clone();
    if let Some(value) = &config.base_url {
        env.insert("DEEPSEEK_BASE_URL".into(), value.clone());
    }
    if let Some(value) = &config.api_key {
        env.insert("DEEPSEEK_API_KEY".into(), value.clone());
    }
    env
}

/// Default launcher argv for the local runtime.
pub fn default_launch_args(
    config: &DeepSeekHarnessConfig,
    bundled: Option<Vec<String>>,
) -> Vec<String> {
    if let Some(bundled) = bundled {
        return bundled;
    }
    let executable = config
        .dsh_bin
        .clone()
        .unwrap_or_else(|| PathBuf::from("dsh"));
    let mut args = vec![
        executable.display().to_string(),
        "--profile".into(),
        config.profile.clone(),
    ];
    for patch in &config.patches {
        args.push("--patch".into());
        args.push(patch.display().to_string());
    }
    args
}

/// JSON-RPC error response.
#[derive(Clone, Debug, PartialEq)]
pub struct JsonRpcError {
    pub code: Option<i64>,
    pub message: String,
    pub data: Option<Value>,
}

impl std::fmt::Display for JsonRpcError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}
impl std::error::Error for JsonRpcError {}

/// SDK protocol violation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SdkProtocolError(pub String);
impl std::fmt::Display for SdkProtocolError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}
impl std::error::Error for SdkProtocolError {}

/// Server notification after JSON-RPC framing.
#[derive(Clone, Debug, PartialEq)]
pub struct Notification {
    pub method: String,
    pub payload: Map<String, Value>,
}

/// Server-to-client request needing a response.
#[derive(Clone, Debug, PartialEq)]
pub struct IncomingRequest {
    pub id: Value,
    pub method: String,
    pub payload: Map<String, Value>,
}

/// Decode one newline-delimited JSON-RPC object.
pub fn decode_jsonrpc_message(line: &str) -> Result<Value, SdkProtocolError> {
    let value: Value = dsh_prelude::serde_json::from_str(line)
        .map_err(|error| SdkProtocolError(format!("invalid JSON-RPC message: {error}")))?;
    if value.get("jsonrpc").and_then(Value::as_str) != Some(JSONRPC_VERSION) {
        return Err(SdkProtocolError("message requires jsonrpc \"2.0\"".into()));
    }
    Ok(value)
}

/// Construct a request frame. Notification frames omit `id` entirely rather
/// than serializing it as null.
pub fn request_frame(id: u64, method: &str, params: Option<Value>) -> Value {
    let mut object = Map::new();
    object.insert("jsonrpc".into(), JSONRPC_VERSION.into());
    object.insert("id".into(), id.into());
    object.insert("method".into(), method.into());
    if let Some(params) = params {
        object.insert("params".into(), params);
    }
    Value::Object(object)
}

pub fn notification_frame(method: &str, params: Option<Value>) -> Value {
    let mut object = Map::new();
    object.insert("jsonrpc".into(), JSONRPC_VERSION.into());
    object.insert("method".into(), method.into());
    if let Some(params) = params {
        object.insert("params".into(), params);
    }
    Value::Object(object)
}

pub fn response_frame(id: Value, result: Value) -> Value {
    json!({"jsonrpc":JSONRPC_VERSION,"id":id,"result":result})
}

pub fn error_response_frame(id: Value, code: i64, message: &str, data: Option<Value>) -> Value {
    let mut error = Map::new();
    error.insert("code".into(), code.into());
    error.insert("message".into(), message.into());
    if let Some(data) = data {
        error.insert("data".into(), data);
    }
    json!({"jsonrpc":JSONRPC_VERSION,"id":id,"error":Value::Object(error)})
}

/// Validate the strict command success/error result shape.
pub fn validate_command_result(value: &Value) -> Result<(), SdkProtocolError> {
    let Some(object) = value.as_object() else {
        return Err(SdkProtocolError("command result must be an object".into()));
    };
    match object.get("kind").and_then(Value::as_str) {
        Some("success") => {
            if object.contains_key("text") && !object.get("text").is_some_and(Value::is_string) {
                return Err(SdkProtocolError(
                    "optional command result fields must be omitted instead of null".into(),
                ));
            }
            if let Some(seq) = object.get("sourceEventSeq") {
                let valid = seq.as_u64().is_some_and(|seq| seq <= MAX_SAFE_EVENT_SEQ);
                if !valid {
                    return Err(SdkProtocolError("invalid command sourceEventSeq".into()));
                }
            }
            Ok(())
        }
        Some("error") => {
            let Some(text) = object.get("text").and_then(Value::as_str) else {
                return Err(SdkProtocolError(
                    "command error text must not be blank".into(),
                ));
            };
            if text.trim().is_empty() {
                return Err(SdkProtocolError(
                    "command error text must not be blank".into(),
                ));
            }
            Ok(())
        }
        _ => Err(SdkProtocolError(
            "command result kind must be success or error".into(),
        )),
    }
}

/// Command execution pairing command/run and command/done events.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandExecution {
    pub command_id: String,
    pub result: Value,
}

pub fn parse_command_execution(value: &Value) -> Result<CommandExecution, SdkProtocolError> {
    let command_id = value
        .get("commandId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            SdkProtocolError("session/query returned an invalid command result".into())
        })?;
    let result = value.get("result").cloned().ok_or_else(|| {
        SdkProtocolError("session/query returned an invalid command result".into())
    })?;
    validate_command_result(&result)?;
    Ok(CommandExecution {
        command_id: command_id.to_owned(),
        result,
    })
}

/// Session resume options. Unknown Python keys are rejected before transport;
/// Rust callers use this typed shape.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResumeSessionOptions {
    pub permission_mode: Option<String>,
}

/// Parameters for initialize. Null-valued optional settings are omitted.
pub fn initialize_params(config: &DeepSeekHarnessConfig, cwd: &Path) -> Value {
    let mut object = Map::new();
    object.insert("cwd".into(), cwd.display().to_string().into());
    object.insert("provider".into(), config.provider.clone().into());
    object.insert("model".into(), config.model.clone().into());
    if let Some(value) = &config.reasoning_effort {
        object.insert("reasoningEffort".into(), value.clone().into());
    }
    if let Some(value) = config.max_tokens {
        object.insert("maxTokens".into(), value.into());
    }
    object.insert("approvalRequests".into(), config.approval_requests.into());
    Value::Object(object)
}

/// Extract the last assistant text from root events.
pub fn final_response(events: &[Value]) -> String {
    for event in events.iter().rev() {
        if event.get("type").and_then(Value::as_str) != Some("assistant/message") {
            continue;
        }
        let data = event.get("data");
        let content = data
            .and_then(|data| data.get("message"))
            .and_then(|message| message.get("content"))
            .or_else(|| data.and_then(|data| data.get("content")));
        if let Some(blocks) = content.and_then(Value::as_array) {
            return blocks
                .iter()
                .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|block| block.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("");
        }
    }
    String::new()
}

/// Last turn-ending kind. A present malformed reason is a protocol error.
pub fn finish_reason(events: &[Value]) -> Result<Option<String>, SdkProtocolError> {
    for event in events.iter().rev() {
        if event.get("type").and_then(Value::as_str) != Some("turn/end") {
            continue;
        }
        let kind = event
            .get("data")
            .and_then(|data| data.get("reason"))
            .and_then(|reason| reason.get("kind"))
            .and_then(Value::as_str);
        return kind.map(|kind| Some(kind.to_owned())).ok_or_else(|| {
            SdkProtocolError("turn/end event requires a string data.reason.kind".into())
        });
    }
    Ok(None)
}

fn event_of(notification: &Notification, session_id: &str) -> Option<Value> {
    if notification.method != "session.event"
        || notification
            .payload
            .get("sessionId")
            .and_then(Value::as_str)
            != Some(session_id)
    {
        return None;
    }
    notification.payload.get("event").cloned()
}

/// Inbox receipt matching the exact prompt message id.
pub fn is_inbox_receipt(notification: &Notification, session_id: &str, message_id: &str) -> bool {
    let Some(event) = event_of(notification, session_id) else {
        return false;
    };
    if event.get("type").and_then(Value::as_str) != Some("agent/inbox/spliced") {
        return false;
    }
    event
        .get("data")
        .and_then(|data| data.get("inserted"))
        .and_then(Value::as_array)
        .is_some_and(|inserted| {
            inserted
                .iter()
                .any(|message| message.get("id").and_then(Value::as_str) == Some(message_id))
        })
}

/// Command lifecycle event matching one command id.
pub fn is_command_event(
    notification: &Notification,
    session_id: &str,
    command_id: &str,
    event_type: &str,
) -> bool {
    let Some(event) = event_of(notification, session_id) else {
        return false;
    };
    event.get("type").and_then(Value::as_str) == Some(event_type)
        && event
            .get("data")
            .and_then(|data| data.get("commandId"))
            .and_then(Value::as_str)
            == Some(command_id)
}

/// Completed run projection.
#[derive(Clone, Debug, PartialEq)]
pub struct RunResult {
    pub session_id: String,
    pub final_response: String,
    pub finish_reason: Option<String>,
    pub events: Vec<Value>,
    pub notifications: Vec<Notification>,
}

/// Collect root events and Session-tree notifications from admission onward.
#[derive(Clone, Debug, PartialEq)]
pub enum ReceiptKind {
    Prompt(String),
    Command(String),
}

#[derive(Clone, Debug)]
pub struct RunActivity {
    pub session_id: String,
    pub receipt: ReceiptKind,
    pub received: bool,
    pub command_done: bool,
    pub events: Vec<Value>,
    pub notifications: Vec<Notification>,
}

impl RunActivity {
    pub fn prompt(session_id: impl Into<String>, message_id: impl Into<String>) -> Self {
        Self {
            session_id: session_id.into(),
            receipt: ReceiptKind::Prompt(message_id.into()),
            received: false,
            command_done: false,
            events: Vec::new(),
            notifications: Vec::new(),
        }
    }

    pub fn command(session_id: impl Into<String>, command_id: impl Into<String>) -> Self {
        Self {
            session_id: session_id.into(),
            receipt: ReceiptKind::Command(command_id.into()),
            received: false,
            command_done: false,
            events: Vec::new(),
            notifications: Vec::new(),
        }
    }

    /// Record one notification if it belongs to this owned activity. Returns
    /// false for unrelated notifications and for every query completion marker.
    pub fn record(&mut self, notification: Notification) -> bool {
        if notification.method == "session.query.completed" {
            return false;
        }
        if !self.received {
            let admitted = match &self.receipt {
                ReceiptKind::Prompt(id) => is_inbox_receipt(&notification, &self.session_id, id),
                ReceiptKind::Command(id) => {
                    is_command_event(&notification, &self.session_id, id, "command/run")
                }
            };
            if !admitted {
                return false;
            }
            self.received = true;
        }
        if let ReceiptKind::Command(id) = &self.receipt {
            if is_command_event(&notification, &self.session_id, id, "command/done") {
                self.command_done = true;
            }
        }
        if let Some(event) = event_of(&notification, &self.session_id) {
            self.events.push(event);
        }
        self.notifications.push(notification);
        true
    }

    pub fn result(
        &self,
        completed: Option<&Map<String, Value>>,
    ) -> Result<RunResult, SdkProtocolError> {
        if completed.is_some() && !self.command_done {
            return Err(SdkProtocolError(
                "Command completion is missing matching lifecycle events".into(),
            ));
        }
        let (final_response, finish_reason) = if let Some(payload) = completed {
            let final_response = payload
                .get("finalResponse")
                .and_then(Value::as_str)
                .ok_or_else(|| SdkProtocolError("Invalid session.query.completed result".into()))?
                .to_owned();
            let finish_reason = payload
                .get("finishReason")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| SdkProtocolError("Invalid session.query.completed result".into()))?
                .to_owned();
            (final_response, Some(finish_reason))
        } else {
            (final_response(&self.events), finish_reason(&self.events)?)
        };
        Ok(RunResult {
            session_id: self.session_id.clone(),
            final_response,
            finish_reason,
            events: self.events.clone(),
            notifications: self.notifications.clone(),
        })
    }
}

/// Subscription filter state for Session-tree notifications. Parent links are
/// learned from session lineage events and retained only inside this client.
#[derive(Clone, Debug, Default)]
pub struct SessionTreeTracker {
    parents: HashMap<String, String>,
}

impl SessionTreeTracker {
    pub fn record_relationship(&mut self, parent: &str, child: &str) {
        self.parents.insert(child.to_owned(), parent.to_owned());
    }

    pub fn is_descendant_of(&self, session_id: &str, root: &str) -> bool {
        let mut current = session_id;
        let mut seen = HashSet::new();
        while let Some(parent) = self.parents.get(current) {
            if parent == root {
                return true;
            }
            if !seen.insert(parent.clone()) {
                return false;
            }
            current = parent;
        }
        false
    }

    pub fn belongs_to_tree(&self, notification: &Notification, root: &str) -> bool {
        let Some(session_id) = notification
            .payload
            .get("sessionId")
            .and_then(Value::as_str)
        else {
            return false;
        };
        session_id == root || self.is_descendant_of(session_id, root)
    }
}

/// Validate a user-question answer batch: one answer item per original id,
/// with no empty batch silently acting as approval.
pub fn validate_user_question_answers(
    question_ids: &[String],
    answers: &[Value],
) -> Result<(), SdkProtocolError> {
    if answers.is_empty() {
        return Err(SdkProtocolError(
            "user question answers must not be empty".into(),
        ));
    }
    let mut seen = HashSet::new();
    for answer in answers {
        let Some(id) = answer.get("id").and_then(Value::as_str) else {
            return Err(SdkProtocolError(
                "user question answer requires an id".into(),
            ));
        };
        if !question_ids.iter().any(|candidate| candidate == id) {
            return Err(SdkProtocolError(
                "user question answer names an unknown question".into(),
            ));
        }
        if !seen.insert(id.to_owned()) {
            return Err(SdkProtocolError(
                "user question answer duplicates a question".into(),
            ));
        }
        if answer.get("selected").and_then(Value::as_array).is_none() {
            return Err(SdkProtocolError(
                "user question answer requires selected labels".into(),
            ));
        }
    }
    if seen.len() != question_ids.len() {
        return Err(SdkProtocolError(
            "user question batch requires one answer per question".into(),
        ));
    }
    Ok(())
}

/// FIFO notification subscription facade independent of the transport thread.
#[derive(Clone, Debug, Default)]
pub struct NotificationQueue {
    queue: VecDeque<Notification>,
    closed: bool,
}

impl NotificationQueue {
    pub fn push(&mut self, notification: Notification) {
        if !self.closed {
            self.queue.push_back(notification);
        }
    }

    pub fn next(&mut self) -> Option<Notification> {
        self.queue.pop_front()
    }

    pub fn close(&mut self) {
        self.closed = true;
        self.queue.clear();
    }

    pub fn drain(&mut self) -> Vec<Notification> {
        self.queue.drain(..).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn final_response_uses_last_committed_message() {
        let events = vec![
            json!({"type":"assistant/message","data":{"message":{"content":[{"type":"text","text":"first"}]}}}),
            json!({"type":"assistant/message","data":{"message":{"content":[{"type":"text","text":"last"}]}}}),
        ];
        assert_eq!(final_response(&events), "last");
    }

    #[test]
    fn malformed_turn_reason_is_protocol_error() {
        assert!(finish_reason(&[json!({"type":"turn/end","data":{}})]).is_err());
    }

    #[test]
    fn command_result_rejects_null_optional_fields() {
        assert!(validate_command_result(&json!({"kind":"success","text":null})).is_err());
    }

    #[test]
    fn lineage_tracking_detects_cycles_safely() {
        let mut tracker = SessionTreeTracker::default();
        tracker.record_relationship("a", "b");
        tracker.record_relationship("b", "a");
        assert!(!tracker.is_descendant_of("a", "root"));
    }
}
