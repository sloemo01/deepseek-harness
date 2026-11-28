//! Typed transport for Client Console sessions and events.
//!
//! Port of `shared/bridge/messages/runtime/console-frames.ts`.
//!
//! Cross-lane facade: the realm-neutral `RuntimeConsoleBackendEvent` union itself is
//! owned by u066b (`shared/cdp/console.ts`), which is still a placeholder. The exact
//! union shape is declared here so the Console frame codec can parse against it; the
//! integrator should unify the declaration when u066b lands.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value};

use crate::units::u046a::cdp::{
    ClientRuntimeExceptionDetails, INSPECTOR_PROTOCOL_VERSION, RuntimeConsoleType,
};
use crate::units::u046a::ids::{
    ClientRuntimeSessionId, InspectorSourceGeneration, InspectorSourceId,
};
use crate::units::u046a::validation::{ProtocolResult, exact_keys};
use crate::units::u047a::value_codec::{
    parse_client_runtime_exception_details, parse_client_runtime_remote_object,
    parse_client_runtime_stack_trace,
};

/// One uncaught exception observed in an inspected realm.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClientRuntimeExceptionEvent {
    pub timestamp: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_id: Option<u64>,
    pub details: ClientRuntimeExceptionDetails,
}

/// Console-domain event emitted by a realm backend with Client-session handles.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ClientConsoleBackendEvent {
    #[serde(rename = "console-api")]
    ConsoleApi {
        event: crate::units::u046a::cdp::RuntimeConsoleEvent<
            crate::units::u046a::ids::ClientRemoteObjectHandle,
        >,
    },
    #[serde(rename = "exception")]
    Exception { event: ClientRuntimeExceptionEvent },
}

/// Source capability that permits Client Console event forwarding.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename = "client-console", deny_unknown_fields)]
pub struct ClientConsoleCapability {}

/// Worker request to start Console observation for one DevTools session.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientConsoleEnableFrame {
    pub v: u64,
    pub t: String,
    #[serde(rename = "sourceId")]
    pub source_id: InspectorSourceId,
    pub generation: InspectorSourceGeneration,
    #[serde(rename = "sessionId")]
    pub session_id: ClientRuntimeSessionId,
}

/// Worker request to stop Console observation for one DevTools session.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientConsoleDisableFrame {
    pub v: u64,
    pub t: String,
    #[serde(rename = "sourceId")]
    pub source_id: InspectorSourceId,
    pub generation: InspectorSourceGeneration,
    #[serde(rename = "sessionId")]
    pub session_id: ClientRuntimeSessionId,
}

/// Worker-to-Client Console lifecycle frame.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ClientConsoleControlFrame {
    Enable(ClientConsoleEnableFrame),
    Disable(ClientConsoleDisableFrame),
}

/// Client Console event carrying objects retained for one DevTools session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientConsoleEventFrame {
    pub v: u64,
    pub t: String,
    #[serde(rename = "sourceId")]
    pub source_id: InspectorSourceId,
    pub generation: InspectorSourceGeneration,
    #[serde(rename = "sessionId")]
    pub session_id: ClientRuntimeSessionId,
    pub event: ClientConsoleBackendEvent,
}

fn wire_id<T: IdConstructor>(object: &Map<String, Value>, key: &str) -> ProtocolResult<T> {
    let text = object
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("inspector protocol: {key} must be a string"))?;
    T::construct(text)
}

/// Internal branded-id construction seam shared by the frame parsers.
pub trait IdConstructor: Sized {
    fn construct(value: &str) -> ProtocolResult<Self>;
}

impl IdConstructor for InspectorSourceId {
    fn construct(value: &str) -> ProtocolResult<Self> {
        InspectorSourceId::new(value)
    }
}

impl IdConstructor for InspectorSourceGeneration {
    fn construct(value: &str) -> ProtocolResult<Self> {
        InspectorSourceGeneration::new(value)
    }
}

impl IdConstructor for ClientRuntimeSessionId {
    fn construct(value: &str) -> ProtocolResult<Self> {
        ClientRuntimeSessionId::new(value)
    }
}

/// Parse the marker capability for Client Console forwarding.
pub fn parse_client_console_capability(value: &Value) -> ProtocolResult<ClientConsoleCapability> {
    let record = crate::units::u046a::validation::exact_object(
        value,
        &["type"],
        "Client Console capability",
    )?;
    if record.get("type").and_then(Value::as_str) != Some("client-console") {
        return Err("inspector protocol: invalid Client Console capability".to_owned());
    }
    Ok(ClientConsoleCapability {})
}

/// Parse a Worker-to-Client Console lifecycle frame.
pub fn parse_client_console_control_frame(
    value: &Value,
) -> ProtocolResult<ClientConsoleControlFrame> {
    let object = value.as_object().ok_or_else(|| {
        "inspector protocol: Client Console control frame must be an object".to_owned()
    })?;
    exact_keys(
        object,
        &["v", "t", "sourceId", "generation", "sessionId"],
        "Client Console control frame",
    )?;
    let t = object.get("t").and_then(Value::as_str);
    if object.get("v").and_then(Value::as_u64) != Some(INSPECTOR_PROTOCOL_VERSION)
        || !matches!(t, Some("client-console/enable" | "client-console/disable"))
    {
        return Err("inspector protocol: invalid Client Console control frame".to_owned());
    }
    let source_id = wire_id::<InspectorSourceId>(object, "sourceId")?;
    let generation = wire_id::<InspectorSourceGeneration>(object, "generation")?;
    let session_id = wire_id::<ClientRuntimeSessionId>(object, "sessionId")?;
    if t == Some("client-console/enable") {
        Ok(ClientConsoleControlFrame::Enable(
            ClientConsoleEnableFrame {
                v: INSPECTOR_PROTOCOL_VERSION,
                t: "client-console/enable".to_owned(),
                source_id,
                generation,
                session_id,
            },
        ))
    } else {
        Ok(ClientConsoleControlFrame::Disable(
            ClientConsoleDisableFrame {
                v: INSPECTOR_PROTOCOL_VERSION,
                t: "client-console/disable".to_owned(),
                source_id,
                generation,
                session_id,
            },
        ))
    }
}

/// Parse one Client-to-Worker Console event.
pub fn parse_client_console_event_frame(value: &Value) -> ProtocolResult<ClientConsoleEventFrame> {
    let object = value.as_object().ok_or_else(|| {
        "inspector protocol: Client Console event frame must be an object".to_owned()
    })?;
    exact_keys(
        object,
        &["v", "t", "sourceId", "generation", "sessionId", "event"],
        "Client Console event frame",
    )?;
    if object.get("v").and_then(Value::as_u64) != Some(INSPECTOR_PROTOCOL_VERSION)
        || object.get("t").and_then(Value::as_str) != Some("client-console/event")
    {
        return Err("inspector protocol: invalid Client Console event envelope".to_owned());
    }
    let event = object
        .get("event")
        .ok_or_else(|| "inspector protocol: invalid Client Console event".to_owned())?;
    Ok(ClientConsoleEventFrame {
        v: INSPECTOR_PROTOCOL_VERSION,
        t: "client-console/event".to_owned(),
        source_id: wire_id::<InspectorSourceId>(object, "sourceId")?,
        generation: wire_id::<InspectorSourceGeneration>(object, "generation")?,
        session_id: wire_id::<ClientRuntimeSessionId>(object, "sessionId")?,
        event: parse_event(event)?,
    })
}

fn parse_event(value: &Value) -> ProtocolResult<ClientConsoleBackendEvent> {
    let object = value
        .as_object()
        .filter(|object| {
            matches!(
                object.get("type").and_then(Value::as_str),
                Some("console-api" | "exception")
            )
        })
        .ok_or_else(|| "inspector protocol: invalid Client Console event".to_owned())?;
    if object.get("type").and_then(Value::as_str) == Some("console-api") {
        exact_keys(object, &["type", "event"], "Client Console API event")?;
        let event = crate::units::u046a::validation::exact_object(
            object
                .get("event")
                .ok_or_else(|| "inspector protocol: invalid Console API event".to_owned())?,
            &["type", "arguments", "timestamp", "contextId", "stackTrace"],
            "Console API event",
        )?;
        let kind = event
            .get("type")
            .and_then(Value::as_str)
            .and_then(console_type);
        let arguments = event.get("arguments").and_then(Value::as_array);
        let timestamp = event
            .get("timestamp")
            .and_then(Value::as_f64)
            .filter(|number| number.is_finite());
        let (Some(kind), Some(arguments), Some(timestamp)) = (kind, arguments, timestamp) else {
            return Err("inspector protocol: invalid Console API event".to_owned());
        };
        return Ok(ClientConsoleBackendEvent::ConsoleApi {
            event: crate::units::u046a::cdp::RuntimeConsoleEvent {
                kind,
                arguments: arguments
                    .iter()
                    .map(parse_client_runtime_remote_object)
                    .collect::<ProtocolResult<Vec<_>>>()?,
                timestamp,
                context_id: match event.get("contextId") {
                    None => None,
                    Some(value) => Some(integer(value, "contextId")?),
                },
                stack_trace: match event.get("stackTrace") {
                    None => None,
                    Some(trace) => Some(parse_client_runtime_stack_trace(trace)?),
                },
            },
        });
    }
    exact_keys(object, &["type", "event"], "Client exception event")?;
    let event = crate::units::u046a::validation::exact_object(
        object
            .get("event")
            .ok_or_else(|| "inspector protocol: invalid Client exception timestamp".to_owned())?,
        &["timestamp", "contextId", "details"],
        "Client exception event payload",
    )?;
    let timestamp = event
        .get("timestamp")
        .and_then(Value::as_f64)
        .filter(|number| number.is_finite())
        .ok_or_else(|| "inspector protocol: invalid Client exception timestamp".to_owned())?;
    let details = event
        .get("details")
        .ok_or_else(|| "inspector protocol: invalid exception details".to_owned())?;
    Ok(ClientConsoleBackendEvent::Exception {
        event: ClientRuntimeExceptionEvent {
            timestamp,
            context_id: match event.get("contextId") {
                None => None,
                Some(value) => Some(integer(value, "contextId")?),
            },
            details: parse_client_runtime_exception_details(details)?,
        },
    })
}

fn console_type(value: &str) -> Option<RuntimeConsoleType> {
    Some(match value {
        "log" => RuntimeConsoleType::Log,
        "debug" => RuntimeConsoleType::Debug,
        "info" => RuntimeConsoleType::Info,
        "error" => RuntimeConsoleType::Error,
        "warning" => RuntimeConsoleType::Warning,
        "dir" => RuntimeConsoleType::Dir,
        "dirxml" => RuntimeConsoleType::Dirxml,
        "table" => RuntimeConsoleType::Table,
        "trace" => RuntimeConsoleType::Trace,
        "clear" => RuntimeConsoleType::Clear,
        "startGroup" => RuntimeConsoleType::StartGroup,
        "startGroupCollapsed" => RuntimeConsoleType::StartGroupCollapsed,
        "endGroup" => RuntimeConsoleType::EndGroup,
        "assert" => RuntimeConsoleType::Assert,
        "profile" => RuntimeConsoleType::Profile,
        "profileEnd" => RuntimeConsoleType::ProfileEnd,
        "count" => RuntimeConsoleType::Count,
        "timeEnd" => RuntimeConsoleType::TimeEnd,
        _ => return None,
    })
}

fn integer(value: &Value, label: &str) -> ProtocolResult<u64> {
    value
        .as_u64()
        .filter(|number| *number <= 9_007_199_254_740_991)
        .ok_or_else(|| format!("inspector protocol: {label} must be an integer"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn parses_marker_capability() {
        parse_client_console_capability(&json!({ "type": "client-console" })).unwrap();
        assert_eq!(
            parse_client_console_capability(&json!({ "type": "other" })).unwrap_err(),
            "inspector protocol: invalid Client Console capability"
        );
    }

    #[test]
    fn parses_enable_and_disable_frames() {
        let frame = parse_client_console_control_frame(&json!({
            "v": 0,
            "t": "client-console/enable",
            "sourceId": "s",
            "generation": "g",
            "sessionId": "sess"
        }))
        .unwrap();
        assert!(matches!(frame, ClientConsoleControlFrame::Enable(_)));
        let frame = parse_client_console_control_frame(&json!({
            "v": 0,
            "t": "client-console/disable",
            "sourceId": "s",
            "generation": "g",
            "sessionId": "sess"
        }))
        .unwrap();
        assert!(matches!(frame, ClientConsoleControlFrame::Disable(_)));
        assert_eq!(
            parse_client_console_control_frame(&json!({
                "v": 0,
                "t": "client-console/event",
                "sourceId": "s",
                "generation": "g",
                "sessionId": "sess"
            }))
            .unwrap_err(),
            "inspector protocol: invalid Client Console control frame"
        );
    }

    #[test]
    fn parses_console_api_event_frame() {
        let frame = parse_client_console_event_frame(&json!({
            "v": 0,
            "t": "client-console/event",
            "sourceId": "s",
            "generation": "g",
            "sessionId": "sess",
            "event": {
                "type": "console-api",
                "event": {
                    "type": "log",
                    "arguments": [{ "descriptor": { "type": "string", "value": "hi" } }],
                    "timestamp": 12.5
                }
            }
        }))
        .unwrap();
        let ClientConsoleBackendEvent::ConsoleApi { event } = frame.event else {
            panic!("expected console-api event");
        };
        assert_eq!(event.kind, RuntimeConsoleType::Log);
        assert_eq!(event.arguments.len(), 1);
        assert_eq!(event.timestamp, 12.5);
    }

    #[test]
    fn parses_exception_event_frame() {
        let frame = parse_client_console_event_frame(&json!({
            "v": 0,
            "t": "client-console/event",
            "sourceId": "s",
            "generation": "g",
            "sessionId": "sess",
            "event": {
                "type": "exception",
                "event": {
                    "timestamp": 1.0,
                    "details": { "text": "boom", "lineNumber": 0, "columnNumber": 0 }
                }
            }
        }))
        .unwrap();
        let ClientConsoleBackendEvent::Exception { event } = frame.event else {
            panic!("expected exception event");
        };
        assert_eq!(event.details.text, "boom");
    }

    #[test]
    fn rejects_invalid_console_type() {
        assert_eq!(
            parse_client_console_event_frame(&json!({
                "v": 0,
                "t": "client-console/event",
                "sourceId": "s",
                "generation": "g",
                "sessionId": "sess",
                "event": {
                    "type": "console-api",
                    "event": {
                        "type": "bogus",
                        "arguments": [],
                        "timestamp": 1.0
                    }
                }
            }))
            .unwrap_err(),
            "inspector protocol: invalid Console API event"
        );
    }
}
