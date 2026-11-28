//! Exact wire messages for Gateway-owned Remote streams and event-result RPCs.
//!
//! The parsers intentionally reject unknown fields. They mirror the TypeScript
//! wire boundary rather than using lenient serde defaults: a frame with extra
//! keys, missing correlation ids, or a non-object payload is a protocol error.

use crate::units::u001::types::CancelToken;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value, json};
use std::error::Error;
use std::fmt::{Display, Formatter};

/// Exact WebSocket route carrying every Typert Remote stream.
pub const REMOTE_STREAM_MUX_PATH: &str = "/api/remote.mux";
/// Gateway-internal logical stream carrying application-selected events.
pub const REMOTE_EVENT_STREAM_ENDPOINT: &str = "$events";
/// Gateway-internal unary endpoint returning one Client Remote Event outcome.
pub const REMOTE_EVENT_RESULT_ENDPOINT: &str = "$events/result";

/// Empty standard Remote payload used to open the forwarded-event stream.
pub fn remote_event_stream_payload() -> Value {
    json!({ "args": {} })
}

/// Parse failure with the same stable messages as the TypeScript boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WireParseError(pub &'static str);

impl Display for WireParseError {
    fn fmt(&self, output: &mut Formatter<'_>) -> std::fmt::Result {
        output.write_str(self.0)
    }
}
impl Error for WireParseError {}

/// Stable Host facts published with every established Client event generation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteEventHostInfo {
    /// Host account home used only to abbreviate displayed filesystem paths.
    pub home: String,
}

/// Error fields retained when a Client listener rejects a Host waterfall.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemoteEventRejection {
    /// Error name.
    pub name: String,
    /// Error message.
    pub message: String,
    /// Optional machine-readable code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// Optional JSON-safe details.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}

/// Client response outcome to one scoped Remote Event delivery.
#[derive(Clone, Debug, PartialEq)]
pub enum RemoteEventOutcome {
    /// Delegate back to the Host waterfall chain.
    Next,
    /// Listener result. `None` is the absent optional wire field, not JSON null.
    Result { value: Option<Value> },
    /// Listener rejection projected to stable fields.
    Rejected { error: RemoteEventRejection },
}

/// Client response to one scoped Remote Event delivery.
#[derive(Clone, Debug, PartialEq)]
pub struct RemoteEventResult {
    /// Active event-stream generation.
    pub client_id: String,
    /// Pending event correlation id.
    pub event_id: String,
    /// Listener outcome.
    pub outcome: RemoteEventOutcome,
}

/// Parse one result sent through the Client's `$events/result` HTTP RPC.
pub fn parse_remote_event_result(value: &Value) -> Result<RemoteEventResult, WireParseError> {
    const ERROR: WireParseError = WireParseError("api gateway: invalid Remote event result");
    let object = value
        .as_object()
        .filter(|object| exact_keys(object, &["clientId", "eventId", "outcome"]))
        .ok_or(ERROR)?;
    let client_id = object
        .get("clientId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or(ERROR)?
        .to_owned();
    let event_id = object
        .get("eventId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or(ERROR)?
        .to_owned();
    let outcome_object = object
        .get("outcome")
        .and_then(Value::as_object)
        .ok_or(ERROR)?;
    let kind = outcome_object.get("kind").and_then(Value::as_str);
    let outcome = match kind {
        Some("next") if exact_keys(outcome_object, &["kind"]) => RemoteEventOutcome::Next,
        Some("result")
            if exact_keys(outcome_object, &["kind"])
                || exact_keys(outcome_object, &["kind", "value"]) =>
        {
            RemoteEventOutcome::Result {
                value: outcome_object.get("value").cloned(),
            }
        }
        Some("rejected") if exact_keys(outcome_object, &["kind", "error"]) => {
            RemoteEventOutcome::Rejected {
                error: parse_remote_event_rejection(outcome_object.get("error").ok_or(ERROR)?)?,
            }
        }
        _ => return Err(ERROR),
    };
    Ok(RemoteEventResult {
        client_id,
        event_id,
        outcome,
    })
}

/// Serialize one event result using exact wire key names.
pub fn remote_event_result_to_value(result: &RemoteEventResult) -> Value {
    let outcome = match &result.outcome {
        RemoteEventOutcome::Next => json!({ "kind": "next" }),
        RemoteEventOutcome::Result { value } => {
            let mut object = Map::new();
            object.insert("kind".to_owned(), Value::String("result".to_owned()));
            if let Some(value) = value {
                object.insert("value".to_owned(), value.clone());
            }
            Value::Object(object)
        }
        RemoteEventOutcome::Rejected { error } => json!({
            "kind": "rejected",
            "error": rejection_to_value(error),
        }),
    };
    json!({ "clientId": result.client_id, "eventId": result.event_id, "outcome": outcome })
}

/// Parse a rejection object with exactly `name`, `message`, and optional
/// `code`/`details` fields.
pub fn parse_remote_event_rejection(value: &Value) -> Result<RemoteEventRejection, WireParseError> {
    const ERROR: WireParseError = WireParseError("api gateway: invalid Remote event rejection");
    let object = value.as_object().ok_or(ERROR)?;
    if !object.contains_key("name")
        || !object.contains_key("message")
        || !object
            .keys()
            .all(|key| matches!(key.as_str(), "name" | "message" | "code" | "details"))
    {
        return Err(ERROR);
    }
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .ok_or(ERROR)?
        .to_owned();
    let message = object
        .get("message")
        .and_then(Value::as_str)
        .ok_or(ERROR)?
        .to_owned();
    let code = match object.get("code") {
        None => None,
        Some(Value::String(code)) => Some(code.clone()),
        Some(_) => return Err(ERROR),
    };
    let details = object.get("details").cloned();
    Ok(RemoteEventRejection {
        name,
        message,
        code,
        details,
    })
}

fn rejection_to_value(rejection: &RemoteEventRejection) -> Value {
    let mut object = Map::new();
    object.insert("name".to_owned(), Value::String(rejection.name.clone()));
    object.insert(
        "message".to_owned(),
        Value::String(rejection.message.clone()),
    );
    if let Some(code) = &rejection.code {
        object.insert("code".to_owned(), Value::String(code.clone()));
    }
    if let Some(details) = &rejection.details {
        object.insert("details".to_owned(), details.clone());
    }
    Value::Object(object)
}

/// JSON request fields plus the Host cancellation lifetime removed for transport.
#[derive(Clone, Debug)]
pub struct ProjectedRemoteEventRequest {
    /// JSON-safe request fields.
    pub request: Map<String, Value>,
    /// Optional Host cancellation lifetime.
    pub signal: Option<CancelToken>,
}

/// Remove direct Agent and cancellation fields from one waterfall request.
///
/// Rust integration passes `agent_is_subject` after checking object identity in
/// its owning runtime. This unit owns the wire projection and exact rejection of
/// symbol-like/non-JSON properties; it cannot itself implement JavaScript object
/// identity because no JavaScript object graph exists in the native backend.
pub fn project_remote_event_request(
    value: &Value,
    agent_is_subject: bool,
    signal: Option<CancelToken>,
) -> Result<ProjectedRemoteEventRequest, WireParseError> {
    let object = value.as_object().ok_or(WireParseError(
        "api gateway: Remote event request must carry its scoped Agent directly",
    ))?;
    if !agent_is_subject {
        return Err(WireParseError(
            "api gateway: Remote event request must carry its scoped Agent directly",
        ));
    }
    let mut request = Map::new();
    for (key, item) in object {
        if key == "agent" || key == "signal" {
            continue;
        }
        request.insert(key.clone(), item.clone());
    }
    Ok(ProjectedRemoteEventRequest { request, signal })
}

/// Project already structured error fields to stable wire-safe rejection data.
pub fn project_remote_event_rejection(
    name: Option<&str>,
    message: impl Into<String>,
    code: Option<String>,
    details: Option<Value>,
) -> RemoteEventRejection {
    RemoteEventRejection {
        name: name.unwrap_or("Error").to_owned(),
        message: message.into(),
        code,
        details,
    }
}

/// Recognize a non-empty Remote Event correlation id at a wire boundary.
pub fn is_remote_event_id(value: &Value) -> bool {
    value.as_str().is_some_and(|id| !id.is_empty())
}
/// Recognize a non-empty Remote Event Client id at a wire boundary.
pub fn is_remote_event_client_id(value: &Value) -> bool {
    value.as_str().is_some_and(|id| !id.is_empty())
}
/// Recognize a non-empty Agent identity at a wire boundary.
pub fn is_remote_event_agent_id(value: &Value) -> bool {
    value.as_str().is_some_and(|id| !id.is_empty())
}

/// One logical stream request sent from the browser. `has_value` distinguishes
/// an absent optional field (`undefined` in the original protocol) from JSON null.
#[derive(Clone, Debug, PartialEq)]
pub enum RemoteStreamClientMessage {
    /// Open one logical stream.
    Open {
        stream_id: String,
        endpoint: String,
        payload: Value,
    },
    /// One Client-to-Host item.
    Item {
        stream_id: String,
        value: Option<Value>,
        has_value: bool,
    },
    /// Client half-close.
    End { stream_id: String },
    /// Cancel one logical stream.
    Cancel { stream_id: String },
}

/// Carrier-safe failure delivered by the Host.
pub type RemoteStreamFailure = crate::units::u001::error::RemoteFailure;

/// One logical stream frame sent from the Host.
#[derive(Clone, Debug, PartialEq)]
pub enum RemoteStreamServerMessage {
    /// One Host-to-Client item.
    Item {
        stream_id: String,
        value: Option<Value>,
        has_value: bool,
    },
    /// Terminal stream failure.
    Error {
        stream_id: String,
        error: RemoteStreamFailure,
    },
    /// Successful stream end.
    End { stream_id: String },
}

/// Parse and validate one browser-to-Host text message.
pub fn parse_remote_stream_client_message(
    text: &str,
) -> Result<RemoteStreamClientMessage, WireParseError> {
    let value = parse_message_object(text)?;
    const ERROR: WireParseError =
        WireParseError("api gateway: invalid Remote stream client message");
    let kind = value.get("type").and_then(Value::as_str);
    match kind {
        Some("cancel") | Some("end") if exact_keys(&value, &["type", "streamId"]) => {
            let stream_id = valid_id(value.get("streamId")).ok_or(ERROR)?.to_owned();
            Ok(if kind == Some("cancel") {
                RemoteStreamClientMessage::Cancel { stream_id }
            } else {
                RemoteStreamClientMessage::End { stream_id }
            })
        }
        Some("item")
            if (exact_keys(&value, &["type", "streamId"])
                || exact_keys(&value, &["type", "streamId", "value"])) =>
        {
            let stream_id = valid_id(value.get("streamId")).ok_or(ERROR)?.to_owned();
            let has_value = value.contains_key("value");
            Ok(RemoteStreamClientMessage::Item {
                stream_id,
                value: value.get("value").cloned(),
                has_value,
            })
        }
        Some("open") if exact_keys(&value, &["type", "streamId", "endpoint", "payload"]) => {
            let stream_id = valid_id(value.get("streamId")).ok_or(ERROR)?.to_owned();
            let endpoint = value
                .get("endpoint")
                .and_then(Value::as_str)
                .filter(|endpoint| !endpoint.is_empty())
                .ok_or(ERROR)?
                .to_owned();
            let payload = value.get("payload").cloned().ok_or(ERROR)?;
            Ok(RemoteStreamClientMessage::Open {
                stream_id,
                endpoint,
                payload,
            })
        }
        _ => Err(ERROR),
    }
}

/// Parse and validate one Host-to-browser text message.
pub fn parse_remote_stream_server_message(
    text: &str,
) -> Result<RemoteStreamServerMessage, WireParseError> {
    let value = parse_message_object(text)?;
    const ERROR: WireParseError =
        WireParseError("api gateway: invalid Remote stream server message");
    match value.get("type").and_then(Value::as_str) {
        Some("item")
            if exact_keys(&value, &["type", "streamId"])
                || exact_keys(&value, &["type", "streamId", "value"]) =>
        {
            Ok(RemoteStreamServerMessage::Item {
                stream_id: valid_id(value.get("streamId")).ok_or(ERROR)?.to_owned(),
                value: value.get("value").cloned(),
                has_value: value.contains_key("value"),
            })
        }
        Some("end") if exact_keys(&value, &["type", "streamId"]) => {
            Ok(RemoteStreamServerMessage::End {
                stream_id: valid_id(value.get("streamId")).ok_or(ERROR)?.to_owned(),
            })
        }
        Some("error") if exact_keys(&value, &["type", "streamId", "error"]) => {
            let error_object = value.get("error").and_then(Value::as_object).ok_or(ERROR)?;
            if !exact_keys(error_object, &["code", "message", "details"]) {
                return Err(ERROR);
            }
            let code = error_object
                .get("code")
                .and_then(Value::as_str)
                .ok_or(ERROR)?
                .to_owned();
            let message = error_object
                .get("message")
                .and_then(Value::as_str)
                .ok_or(ERROR)?
                .to_owned();
            let details = error_object
                .get("details")
                .and_then(Value::as_object)
                .ok_or(ERROR)?
                .clone();
            Ok(RemoteStreamServerMessage::Error {
                stream_id: valid_id(value.get("streamId")).ok_or(ERROR)?.to_owned(),
                error: RemoteStreamFailure {
                    code,
                    message,
                    details,
                },
            })
        }
        _ => Err(ERROR),
    }
}

/// Serialize one client frame with exact field names and omission semantics.
pub fn remote_stream_client_message_to_value(message: &RemoteStreamClientMessage) -> Value {
    match message {
        RemoteStreamClientMessage::Open {
            stream_id,
            endpoint,
            payload,
        } => json!({
            "type": "open", "streamId": stream_id, "endpoint": endpoint, "payload": payload,
        }),
        RemoteStreamClientMessage::Item {
            stream_id,
            value,
            has_value,
        } => optional_value_frame("item", stream_id, value.as_ref(), *has_value),
        RemoteStreamClientMessage::End { stream_id } => {
            json!({ "type": "end", "streamId": stream_id })
        }
        RemoteStreamClientMessage::Cancel { stream_id } => {
            json!({ "type": "cancel", "streamId": stream_id })
        }
    }
}

/// Serialize one server frame with exact field names and omission semantics.
pub fn remote_stream_server_message_to_value(message: &RemoteStreamServerMessage) -> Value {
    match message {
        RemoteStreamServerMessage::Item {
            stream_id,
            value,
            has_value,
        } => optional_value_frame("item", stream_id, value.as_ref(), *has_value),
        RemoteStreamServerMessage::Error { stream_id, error } => json!({
            "type": "error",
            "streamId": stream_id,
            "error": { "code": error.code, "message": error.message, "details": error.details },
        }),
        RemoteStreamServerMessage::End { stream_id } => {
            json!({ "type": "end", "streamId": stream_id })
        }
    }
}

fn optional_value_frame(
    kind: &str,
    stream_id: &str,
    value: Option<&Value>,
    has_value: bool,
) -> Value {
    let mut object = Map::new();
    object.insert("type".to_owned(), Value::String(kind.to_owned()));
    object.insert("streamId".to_owned(), Value::String(stream_id.to_owned()));
    if has_value {
        object.insert("value".to_owned(), value.cloned().unwrap_or(Value::Null));
    }
    Value::Object(object)
}

fn parse_message_object(text: &str) -> Result<Map<String, Value>, WireParseError> {
    let decoded: Value = dsh_prelude::serde_json::from_str(text)
        .map_err(|_| WireParseError("api gateway: Remote stream message is not JSON"))?;
    decoded.as_object().cloned().ok_or(WireParseError(
        "api gateway: Remote stream message must be an object",
    ))
}

fn exact_keys(value: &Map<String, Value>, expected: &[&str]) -> bool {
    value.len() == expected.len() && expected.iter().all(|key| value.contains_key(*key))
}

fn valid_id(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str).filter(|id| !id.is_empty())
}

/// Validate one generation's Client identity and Host facts.
pub fn parse_remote_event_ready(
    value: &Value,
) -> Result<(String, RemoteEventHostInfo), WireParseError> {
    const ERROR: WireParseError =
        WireParseError("client api: forwarded Remote event stream did not begin with ready");
    let object = value
        .as_object()
        .filter(|object| exact_keys(object, &["type", "clientId", "host"]))
        .ok_or(ERROR)?;
    if object.get("type").and_then(Value::as_str) != Some("ready") {
        return Err(ERROR);
    }
    let client_id = object
        .get("clientId")
        .filter(|value| is_remote_event_client_id(value))
        .and_then(Value::as_str)
        .ok_or(ERROR)?
        .to_owned();
    let host_object = object
        .get("host")
        .and_then(Value::as_object)
        .filter(|host| exact_keys(host, &["home"]))
        .ok_or(ERROR)?;
    let home = host_object
        .get("home")
        .and_then(Value::as_str)
        .ok_or(ERROR)?
        .to_owned();
    Ok((client_id, RemoteEventHostInfo { home }))
}

/// One validated non-ready forwarded event frame.
#[derive(Clone, Debug, PartialEq)]
pub enum RemoteEventFrame {
    /// Host notification.
    Emit { event: String, args: Vec<Value> },
    /// Scoped waterfall invocation.
    Waterfall {
        event: String,
        event_id: String,
        agent_id: String,
        request: Map<String, Value>,
    },
    /// Cancellation of a delivered waterfall.
    Cancel { event_id: String },
}

/// Validate one untrusted value from the Gateway-internal forwarded-event stream.
pub fn parse_remote_event_frame(value: &Value) -> Result<RemoteEventFrame, WireParseError> {
    const ERROR: WireParseError =
        WireParseError("client api: invalid forwarded Remote event frame");
    let object = value.as_object().ok_or(ERROR)?;
    match object.get("type").and_then(Value::as_str) {
        Some("cancel") if exact_keys(object, &["type", "eventId"]) => {
            let event_id = object
                .get("eventId")
                .filter(|value| is_remote_event_id(value))
                .and_then(Value::as_str)
                .ok_or(ERROR)?
                .to_owned();
            Ok(RemoteEventFrame::Cancel { event_id })
        }
        Some("emit") if exact_keys(object, &["type", "event", "args"]) => {
            let event = object
                .get("event")
                .and_then(Value::as_str)
                .filter(|event| !event.is_empty())
                .ok_or(ERROR)?
                .to_owned();
            let args = object
                .get("args")
                .and_then(Value::as_array)
                .ok_or(ERROR)?
                .clone();
            Ok(RemoteEventFrame::Emit { event, args })
        }
        Some("waterfall")
            if exact_keys(object, &["type", "event", "eventId", "agentId", "request"]) =>
        {
            let event = object
                .get("event")
                .and_then(Value::as_str)
                .filter(|event| !event.is_empty())
                .ok_or(ERROR)?
                .to_owned();
            let event_id = object
                .get("eventId")
                .filter(|value| is_remote_event_id(value))
                .and_then(Value::as_str)
                .ok_or(ERROR)?
                .to_owned();
            let agent_id = object
                .get("agentId")
                .filter(|value| is_remote_event_agent_id(value))
                .and_then(Value::as_str)
                .ok_or(ERROR)?
                .to_owned();
            let request = object
                .get("request")
                .and_then(Value::as_object)
                .ok_or(ERROR)?;
            if request.contains_key("agent") || request.contains_key("signal") {
                return Err(ERROR);
            }
            Ok(RemoteEventFrame::Waterfall {
                event,
                event_id,
                agent_id,
                request: request.clone(),
            })
        }
        _ => Err(ERROR),
    }
}
