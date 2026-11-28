//! Versioned source lifecycle, observation, Runtime, Console, and source frames.
//!
//! This is the Rust wire-contract implementation of `shared/bridge/messages/observation.ts`.
//! Parsers validate exact object keys before constructing typed frames; serializers preserve the
//! camelCase wire names used by the TypeScript implementation.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value};

use crate::units::u046a::cdp::{
    ClientRuntimeFrame, ClientRuntimeRemoteObject, INSPECTOR_PROTOCOL_VERSION, RuntimeConsoleEvent,
    RuntimeExceptionDetails, RuntimeScript,
};
use crate::units::u046a::ids::{
    ClientRemoteObjectHandle, ClientRuntimeSessionId, ClientSourceRequestId, ClientSourceSessionId,
    InspectorSourceGeneration, InspectorSourceId, RuntimeScriptKey,
};
use crate::units::u046a::protocol::{
    InspectorRecordInput, InspectorSourceCapability, InspectorSourceDescriptor, SourceAppendFrame,
    SourceCloseFrame, SourceOpenFrame, SourceRejectionCode, SourceReplaceFrame,
};
use crate::units::u046a::validation::{ProtocolResult, exact_keys, natural_value};

pub use crate::units::u046a::cdp::INSPECTOR_PROTOCOL_VERSION as PROTOCOL_VERSION;
pub use crate::units::u046a::protocol::{
    InspectorRecordInput as RecordInput, InspectorSourceCapability as SourceCapability,
    InspectorSourceDescriptor as SourceDescriptor,
};

/// Realm producing observations.
pub type InspectorSourceKind = crate::units::u046a::protocol::InspectorSourceKind;

/// Console-domain event emitted by a Client realm backend.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "event")]
pub enum RuntimeConsoleBackendEvent<H = ClientRemoteObjectHandle> {
    #[serde(rename = "console-api")]
    ConsoleApi(RuntimeConsoleEvent<H>),
    #[serde(rename = "exception")]
    Exception(RuntimeExceptionEvent<H>),
}

/// One uncaught exception observed in a Client realm.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuntimeExceptionEvent<H = ClientRemoteObjectHandle> {
    pub timestamp: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_id: Option<u64>,
    pub details: RuntimeExceptionDetails<H>,
}

/// Worker request to start or stop Console observation for one DevTools session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClientConsoleControlFrame {
    pub v: u64,
    pub t: String,
    pub source_id: InspectorSourceId,
    pub generation: InspectorSourceGeneration,
    pub session_id: ClientRuntimeSessionId,
}

/// Client Console event carrying objects retained for one DevTools session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClientConsoleEventFrame {
    pub v: u64,
    pub t: String,
    pub source_id: InspectorSourceId,
    pub generation: InspectorSourceGeneration,
    pub session_id: ClientRuntimeSessionId,
    pub event: RuntimeConsoleBackendEvent<ClientRemoteObjectHandle>,
}

/// Script metadata that excludes the Worker-owned execution-context id.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClientScriptDescriptor {
    pub script_key: RuntimeScriptKey,
    pub url: String,
    pub hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_map_url: Option<String>,
    pub start_line: u64,
    pub start_column: u64,
    pub end_line: u64,
    pub end_column: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_module: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<u64>,
}

impl ClientScriptDescriptor {
    /// Remove the Worker-owned execution-context projection from a realm script record.
    pub fn from_script(script: &RuntimeScript) -> Self {
        Self {
            script_key: script.script_key.clone(),
            url: script.url.clone(),
            hash: script.hash.clone(),
            build_id: script.build_id.clone(),
            source_map_url: script.source_map_url.clone(),
            start_line: script.start_line,
            start_column: script.start_column,
            end_line: script.end_line,
            end_column: script.end_column,
            is_module: script.is_module,
            length: script.length,
        }
    }
}

/// Content stored for one Client script.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ClientSourceContentKind {
    Source,
    SourceMap,
}

/// Read-only operation accepted by the Client source catalog.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case")]
pub enum ClientSourceCommand {
    ListScripts,
    #[serde(rename = "get-content-chunk")]
    GetContentChunk {
        #[serde(rename = "scriptKey")]
        script_key: RuntimeScriptKey,
        content: ClientSourceContentKind,
        offset: u64,
        #[serde(rename = "maxBytes")]
        max_bytes: u64,
    },
}

/// Successful result of one Client source operation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case")]
pub enum ClientSourceResult {
    ListScripts {
        scripts: Vec<ClientScriptDescriptor>,
    },
    #[serde(rename = "get-content-chunk")]
    GetContentChunk {
        #[serde(rename = "scriptKey")]
        script_key: RuntimeScriptKey,
        content: ClientSourceContentKind,
        available: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        offset: Option<u64>,
        #[serde(
            rename = "nextOffset",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        next_offset: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        data: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        eof: Option<bool>,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ClientSourceErrorCode {
    InvalidRequest,
    ScriptNotFound,
    LoadFailed,
    ResultTooLarge,
    InternalError,
}

/// Deliberate failure returned by the Client source catalog.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientSourceError {
    pub code: ClientSourceErrorCode,
    pub message: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ClientSourceOutcome {
    Ok {
        ok: bool,
        result: ClientSourceResult,
    },
    Err {
        ok: bool,
        error: ClientSourceError,
    },
}

/// Worker request for one operation in a Client source catalog.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClientSourceRequestFrame {
    pub v: u64,
    pub t: String,
    pub source_id: InspectorSourceId,
    pub generation: InspectorSourceGeneration,
    pub session_id: ClientSourceSessionId,
    pub request_id: ClientSourceRequestId,
    pub command: ClientSourceCommand,
}

/// Client response to one source catalog operation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClientSourceResponseFrame {
    pub v: u64,
    pub t: String,
    pub source_id: InspectorSourceId,
    pub generation: InspectorSourceGeneration,
    pub session_id: ClientSourceSessionId,
    pub request_id: ClientSourceRequestId,
    pub outcome: ClientSourceOutcome,
}

/// One-way cleanup for in-flight operations owned by a closed DevTools session.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClientSourceSessionClosedFrame {
    pub v: u64,
    pub t: String,
    pub source_id: InspectorSourceId,
    pub generation: InspectorSourceGeneration,
    pub session_id: ClientSourceSessionId,
}

/// Every source-to-Worker frame.
#[derive(Clone, Debug, PartialEq)]
pub enum SourceToWorkerFrame {
    Open(SourceOpenFrame),
    Replace(SourceReplaceFrame),
    Append(SourceAppendFrame),
    Close(SourceCloseFrame),
    ClientConsoleEvent(ClientConsoleEventFrame),
    ClientRuntimeResponse(ClientRuntimeFrame),
    ClientSourceResponse(ClientSourceResponseFrame),
}

/// Worker acceptance of one source generation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceAcceptedFrame {
    pub v: u64,
    pub t: String,
    pub source_id: InspectorSourceId,
    pub generation: InspectorSourceGeneration,
}

/// Worker acknowledgement that releases one Host batch credit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceAppendAcknowledgedFrame {
    pub v: u64,
    pub t: String,
    pub source_id: InspectorSourceId,
    pub generation: InspectorSourceGeneration,
    pub next_sequence: u64,
}

/// Worker request for a complete source-state replacement.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceResnapshotFrame {
    pub v: u64,
    pub t: String,
    pub source_id: InspectorSourceId,
    pub generation: InspectorSourceGeneration,
    pub expected_sequence: u64,
    pub reason: String,
}

/// Rejection of one malformed or incompatible source connection.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceRejectedFrame {
    pub v: u64,
    pub t: String,
    pub code: SourceRejectionCode,
    pub message: String,
}

/// Every Worker-to-source control frame.
#[derive(Clone, Debug, PartialEq)]
pub enum WorkerToSourceFrame {
    SourceAccepted(SourceAcceptedFrame),
    SourceAppendAcknowledged(SourceAppendAcknowledgedFrame),
    SourceResnapshot(SourceResnapshotFrame),
    SourceRejected(SourceRejectedFrame),
    ClientConsoleControl(ClientConsoleControlFrame),
    ClientRuntime(ClientRuntimeFrame),
    ClientSourceRequest(ClientSourceRequestFrame),
    ClientSourceSessionClosed(ClientSourceSessionClosedFrame),
}

impl WorkerToSourceFrame {
    /// Serialize using the exact compact JSON representation shared by both carriers.
    pub fn to_json(&self) -> Value {
        match self {
            Self::SourceAccepted(frame) => serde_json::to_value(frame),
            Self::SourceAppendAcknowledged(frame) => serde_json::to_value(frame),
            Self::SourceResnapshot(frame) => serde_json::to_value(frame),
            Self::SourceRejected(frame) => serde_json::to_value(frame),
            Self::ClientConsoleControl(frame) => serde_json::to_value(frame),
            Self::ClientRuntime(frame) => serde_json::to_value(frame),
            Self::ClientSourceRequest(frame) => serde_json::to_value(frame),
            Self::ClientSourceSessionClosed(frame) => serde_json::to_value(frame),
        }
        .expect("validated Inspector frames always serialize")
    }
}

/// Parse and rebuild one Worker control frame received by a source.
pub fn parse_worker_source_frame(value: &Value) -> ProtocolResult<WorkerToSourceFrame> {
    let object = value
        .as_object()
        .ok_or_else(|| "inspector protocol: invalid Worker source frame".to_owned())?;
    if object.get("v").and_then(Value::as_u64) != Some(INSPECTOR_PROTOCOL_VERSION)
        || object.get("t").and_then(Value::as_str).is_none()
    {
        return Err("inspector protocol: invalid Worker source frame".to_owned());
    }
    let frame_type = object.get("t").and_then(Value::as_str).unwrap_or_default();
    match frame_type {
        "source/rejected" => {
            exact_keys(
                object,
                &["v", "t", "code", "message"],
                "source/rejected frame",
            )?;
            let code = match object.get("code").and_then(Value::as_str) {
                Some("invalid-frame") => SourceRejectionCode::InvalidFrame,
                Some("version-mismatch") => SourceRejectionCode::VersionMismatch,
                Some("unauthorized") => SourceRejectionCode::Unauthorized,
                _ => return Err("inspector protocol: invalid source/rejected frame".to_owned()),
            };
            let message = object
                .get("message")
                .and_then(Value::as_str)
                .ok_or_else(|| "inspector protocol: invalid source/rejected frame".to_owned())?;
            Ok(WorkerToSourceFrame::SourceRejected(SourceRejectedFrame {
                v: INSPECTOR_PROTOCOL_VERSION,
                t: frame_type.to_owned(),
                code,
                message: message.to_owned(),
            }))
        }
        "client-runtime/request"
        | "client-runtime/cancel"
        | "client-runtime/response-acknowledged"
        | "client-runtime/session-closed" => {
            let frame: ClientRuntimeFrame =
                serde_json::from_value(value.clone()).map_err(|error| {
                    format!("inspector protocol: invalid Client Runtime control frame: {error}")
                })?;
            Ok(WorkerToSourceFrame::ClientRuntime(frame))
        }
        "client-sources/request" => {
            parse_client_source_request_frame(value).map(WorkerToSourceFrame::ClientSourceRequest)
        }
        "client-sources/session-closed" => parse_client_source_session_closed_frame(value)
            .map(WorkerToSourceFrame::ClientSourceSessionClosed),
        "client-console/enable" | "client-console/disable" => {
            parse_client_console_control_frame(value).map(WorkerToSourceFrame::ClientConsoleControl)
        }
        "source/accepted" => {
            exact_keys(
                object,
                &["v", "t", "sourceId", "generation"],
                "source/accepted frame",
            )?;
            Ok(WorkerToSourceFrame::SourceAccepted(SourceAcceptedFrame {
                v: INSPECTOR_PROTOCOL_VERSION,
                t: frame_type.to_owned(),
                source_id: parse_source_id(object)?,
                generation: parse_generation(object)?,
            }))
        }
        "source/append-acknowledged" => {
            exact_keys(
                object,
                &["v", "t", "sourceId", "generation", "nextSequence"],
                "source append acknowledgement",
            )?;
            Ok(WorkerToSourceFrame::SourceAppendAcknowledged(
                SourceAppendAcknowledgedFrame {
                    v: INSPECTOR_PROTOCOL_VERSION,
                    t: frame_type.to_owned(),
                    source_id: parse_source_id(object)?,
                    generation: parse_generation(object)?,
                    next_sequence: natural_value(object.get("nextSequence"), "nextSequence")?,
                },
            ))
        }
        "source/resnapshot" => {
            exact_keys(
                object,
                &[
                    "v",
                    "t",
                    "sourceId",
                    "generation",
                    "expectedSequence",
                    "reason",
                ],
                "source/resnapshot frame",
            )?;
            let reason = object
                .get("reason")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    format!(
                        "inspector protocol: unknown Worker source frame {}",
                        Value::String(frame_type.to_owned())
                    )
                })?;
            Ok(WorkerToSourceFrame::SourceResnapshot(
                SourceResnapshotFrame {
                    v: INSPECTOR_PROTOCOL_VERSION,
                    t: frame_type.to_owned(),
                    source_id: parse_source_id(object)?,
                    generation: parse_generation(object)?,
                    expected_sequence: natural_value(
                        object.get("expectedSequence"),
                        "expectedSequence",
                    )?,
                    reason: reason.to_owned(),
                },
            ))
        }
        other => Err(format!(
            "inspector protocol: unknown Worker source frame {}",
            Value::String(other.to_owned())
        )),
    }
}

/// Parse and rebuild one source frame received at a process or network boundary.
pub fn parse_source_frame(
    value: &Value,
    max_records: usize,
) -> ProtocolResult<SourceToWorkerFrame> {
    let object = value.as_object().ok_or_else(|| {
        "inspector protocol: source frame must be a lossless JSON object".to_owned()
    })?;
    if object.get("v").and_then(Value::as_u64) != Some(INSPECTOR_PROTOCOL_VERSION) {
        return Err(format!(
            "inspector protocol: unsupported version {}",
            object.get("v").unwrap_or(&Value::Null)
        ));
    }
    match object.get("t").and_then(Value::as_str) {
        Some("source/open") => parse_open(value).map(SourceToWorkerFrame::Open),
        Some("source/replace") => {
            parse_records_frame(value, max_records, true).map(|frame| match frame {
                RecordsFrame::Replace(frame) => SourceToWorkerFrame::Replace(frame),
                RecordsFrame::Append(_) => unreachable!(),
            })
        }
        Some("source/append") => {
            parse_records_frame(value, max_records, false).map(|frame| match frame {
                RecordsFrame::Append(frame) => SourceToWorkerFrame::Append(frame),
                RecordsFrame::Replace(_) => unreachable!(),
            })
        }
        Some("source/close") => {
            exact_keys(
                object,
                &["v", "t", "sourceId", "generation"],
                "source/close frame",
            )?;
            Ok(SourceToWorkerFrame::Close(SourceCloseFrame {
                v: INSPECTOR_PROTOCOL_VERSION,
                t: "source/close".to_owned(),
                source_id: parse_source_id(object)?,
                generation: parse_generation(object)?,
            }))
        }
        Some("client-runtime/response") => {
            serde_json::from_value::<ClientRuntimeFrame>(value.clone())
                .map(SourceToWorkerFrame::ClientRuntimeResponse)
                .map_err(|error| {
                    format!("inspector protocol: invalid Client Runtime response: {error}")
                })
        }
        Some("client-console/event") => {
            parse_client_console_event_frame(value).map(SourceToWorkerFrame::ClientConsoleEvent)
        }
        Some("client-sources/response") => {
            parse_client_source_response_frame(value).map(SourceToWorkerFrame::ClientSourceResponse)
        }
        Some(other) => Err(format!(
            "inspector protocol: unknown source frame {}",
            Value::String(other.to_owned())
        )),
        None => Err("inspector protocol: invalid source frame".to_owned()),
    }
}

fn parse_open(value: &Value) -> ProtocolResult<SourceOpenFrame> {
    // Reuse the foundation parser for the exact source-open contract, then construct the same
    // typed value locally so this unit owns the complete public frame vocabulary.
    let parsed = crate::units::u046a::protocol::parse_source_frame(value, usize::MAX)?;
    let crate::units::u046a::protocol::SourceToWorkerFrame::Open(frame) = parsed else {
        return Err("inspector protocol: invalid source/open frame".to_owned());
    };
    Ok(frame)
}

enum RecordsFrame {
    Replace(SourceReplaceFrame),
    Append(SourceAppendFrame),
}

fn parse_records_frame(
    value: &Value,
    max_records: usize,
    replace: bool,
) -> ProtocolResult<RecordsFrame> {
    let parsed = crate::units::u046a::protocol::parse_source_frame(value, max_records)?;
    match (replace, parsed) {
        (true, crate::units::u046a::protocol::SourceToWorkerFrame::Replace(frame)) => {
            Ok(RecordsFrame::Replace(frame))
        }
        (false, crate::units::u046a::protocol::SourceToWorkerFrame::Append(frame)) => {
            Ok(RecordsFrame::Append(frame))
        }
        _ => Err("inspector protocol: invalid source records frame".to_owned()),
    }
}

/// Parse a Worker-to-Client Console lifecycle frame.
pub fn parse_client_console_control_frame(
    value: &Value,
) -> ProtocolResult<ClientConsoleControlFrame> {
    let object = exact_object(
        value,
        &["v", "t", "sourceId", "generation", "sessionId"],
        "Client Console control frame",
    )?;
    let frame_type = object.get("t").and_then(Value::as_str).unwrap_or_default();
    if object.get("v").and_then(Value::as_u64) != Some(INSPECTOR_PROTOCOL_VERSION)
        || (frame_type != "client-console/enable" && frame_type != "client-console/disable")
    {
        return Err("inspector protocol: invalid Client Console control frame".to_owned());
    }
    Ok(ClientConsoleControlFrame {
        v: INSPECTOR_PROTOCOL_VERSION,
        t: frame_type.to_owned(),
        source_id: parse_source_id(object)?,
        generation: parse_generation(object)?,
        session_id: parse_session_id(object)?,
    })
}

/// Parse one Client-to-Worker Console event.
pub fn parse_client_console_event_frame(value: &Value) -> ProtocolResult<ClientConsoleEventFrame> {
    let object = exact_object(
        value,
        &["v", "t", "sourceId", "generation", "sessionId", "event"],
        "Client Console event frame",
    )?;
    if object.get("v").and_then(Value::as_u64) != Some(INSPECTOR_PROTOCOL_VERSION)
        || object.get("t").and_then(Value::as_str) != Some("client-console/event")
    {
        return Err("inspector protocol: invalid Client Console event envelope".to_owned());
    }
    let event_value = object
        .get("event")
        .ok_or_else(|| "inspector protocol: invalid Client Console event".to_owned())?;
    let event: RuntimeConsoleBackendEvent<ClientRemoteObjectHandle> =
        serde_json::from_value(event_value.clone()).map_err(|error| {
            format!("inspector protocol: invalid Client Console event: {error}")
        })?;
    Ok(ClientConsoleEventFrame {
        v: INSPECTOR_PROTOCOL_VERSION,
        t: "client-console/event".to_owned(),
        source_id: parse_source_id(object)?,
        generation: parse_generation(object)?,
        session_id: parse_session_id(object)?,
        event,
    })
}

/// Parse one Worker-to-Client source request.
pub fn parse_client_source_request_frame(
    value: &Value,
) -> ProtocolResult<ClientSourceRequestFrame> {
    let object = exact_object(
        value,
        &[
            "v",
            "t",
            "sourceId",
            "generation",
            "sessionId",
            "requestId",
            "command",
        ],
        "Client source request",
    )?;
    if object.get("v").and_then(Value::as_u64) != Some(INSPECTOR_PROTOCOL_VERSION)
        || object.get("t").and_then(Value::as_str) != Some("client-sources/request")
    {
        return Err("inspector protocol: invalid Client source request envelope".to_owned());
    }
    Ok(ClientSourceRequestFrame {
        v: INSPECTOR_PROTOCOL_VERSION,
        t: "client-sources/request".to_owned(),
        source_id: parse_source_id(object)?,
        generation: parse_generation(object)?,
        session_id: parse_source_session_id(object)?,
        request_id: parse_source_request_id(object)?,
        command: serde_json::from_value(object.get("command").cloned().unwrap_or(Value::Null))
            .map_err(|error| {
                format!("inspector protocol: invalid Client source command: {error}")
            })?,
    })
}

/// Parse one Client-to-Worker source response.
pub fn parse_client_source_response_frame(
    value: &Value,
) -> ProtocolResult<ClientSourceResponseFrame> {
    let object = exact_object(
        value,
        &[
            "v",
            "t",
            "sourceId",
            "generation",
            "sessionId",
            "requestId",
            "outcome",
        ],
        "Client source response",
    )?;
    if object.get("v").and_then(Value::as_u64) != Some(INSPECTOR_PROTOCOL_VERSION)
        || object.get("t").and_then(Value::as_str) != Some("client-sources/response")
    {
        return Err("inspector protocol: invalid Client source response envelope".to_owned());
    }
    let outcome: ClientSourceOutcome = serde_json::from_value(
        object.get("outcome").cloned().unwrap_or(Value::Null),
    )
    .map_err(|error| format!("inspector protocol: invalid Client source outcome: {error}"))?;
    Ok(ClientSourceResponseFrame {
        v: INSPECTOR_PROTOCOL_VERSION,
        t: "client-sources/response".to_owned(),
        source_id: parse_source_id(object)?,
        generation: parse_generation(object)?,
        session_id: parse_source_session_id(object)?,
        request_id: parse_source_request_id(object)?,
        outcome,
    })
}

/// Parse one Client source-session cleanup notification.
pub fn parse_client_source_session_closed_frame(
    value: &Value,
) -> ProtocolResult<ClientSourceSessionClosedFrame> {
    let object = exact_object(
        value,
        &["v", "t", "sourceId", "generation", "sessionId"],
        "Client source session close",
    )?;
    if object.get("v").and_then(Value::as_u64) != Some(INSPECTOR_PROTOCOL_VERSION)
        || object.get("t").and_then(Value::as_str) != Some("client-sources/session-closed")
    {
        return Err("inspector protocol: invalid Client source session close envelope".to_owned());
    }
    Ok(ClientSourceSessionClosedFrame {
        v: INSPECTOR_PROTOCOL_VERSION,
        t: "client-sources/session-closed".to_owned(),
        source_id: parse_source_id(object)?,
        generation: parse_generation(object)?,
        session_id: parse_source_session_id(object)?,
    })
}

fn exact_object<'a>(
    value: &'a Value,
    keys: &[&str],
    label: &str,
) -> ProtocolResult<&'a Map<String, Value>> {
    let object = value
        .as_object()
        .ok_or_else(|| format!("inspector protocol: {label} must be an object"))?;
    exact_keys(object, keys, label)?;
    Ok(object)
}

fn parse_source_id(object: &Map<String, Value>) -> ProtocolResult<InspectorSourceId> {
    let text = object
        .get("sourceId")
        .and_then(Value::as_str)
        .ok_or_else(|| "inspector protocol: sourceId must be a string".to_owned())?;
    InspectorSourceId::new(text)
}

fn parse_generation(object: &Map<String, Value>) -> ProtocolResult<InspectorSourceGeneration> {
    let text = object
        .get("generation")
        .and_then(Value::as_str)
        .ok_or_else(|| "inspector protocol: generation must be a string".to_owned())?;
    InspectorSourceGeneration::new(text)
}

fn parse_session_id(object: &Map<String, Value>) -> ProtocolResult<ClientRuntimeSessionId> {
    let text = object
        .get("sessionId")
        .and_then(Value::as_str)
        .ok_or_else(|| "inspector protocol: sessionId must be a string".to_owned())?;
    ClientRuntimeSessionId::new(text)
}

fn parse_source_session_id(object: &Map<String, Value>) -> ProtocolResult<ClientSourceSessionId> {
    let text = object
        .get("sessionId")
        .and_then(Value::as_str)
        .ok_or_else(|| "inspector protocol: sessionId must be a string".to_owned())?;
    ClientSourceSessionId::new(text)
}

fn parse_source_request_id(object: &Map<String, Value>) -> ProtocolResult<ClientSourceRequestId> {
    let text = object
        .get("requestId")
        .and_then(Value::as_str)
        .ok_or_else(|| "inspector protocol: requestId must be a string".to_owned())?;
    ClientSourceRequestId::new(text)
}

/// Validate a record shape independently when embedding producers construct batches.
pub fn validate_record_input(record: &InspectorRecordInput) -> ProtocolResult<()> {
    if !record.monotonic_ms.is_finite() || record.topic.is_empty() || record.topic.len() > 128 {
        return Err("inspector protocol: invalid observation record".to_owned());
    }
    Ok(())
}

/// Constructors mirror the literal TypeScript frames and prevent accidental tag/version drift.
pub fn source_open_frame(
    source: InspectorSourceDescriptor,
    topics: Vec<String>,
) -> SourceOpenFrame {
    SourceOpenFrame {
        v: INSPECTOR_PROTOCOL_VERSION,
        t: "source/open".to_owned(),
        source,
        topics,
    }
}

pub fn source_close_frame(
    source_id: InspectorSourceId,
    generation: InspectorSourceGeneration,
) -> SourceCloseFrame {
    SourceCloseFrame {
        v: INSPECTOR_PROTOCOL_VERSION,
        t: "source/close".to_owned(),
        source_id,
        generation,
    }
}

pub fn runtime_capability(origin: String) -> InspectorSourceCapability {
    InspectorSourceCapability::ClientRuntime { origin }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_append_acknowledgement_exactly() {
        let frame = parse_worker_source_frame(&json!({
            "v": 0,
            "t": "source/append-acknowledged",
            "sourceId": "source",
            "generation": "generation",
            "nextSequence": 12
        }))
        .unwrap();
        match frame {
            WorkerToSourceFrame::SourceAppendAcknowledged(frame) => {
                assert_eq!(frame.next_sequence, 12)
            }
            _ => panic!("unexpected frame"),
        }
    }

    #[test]
    fn rejects_unknown_worker_frame_key() {
        assert!(
            parse_worker_source_frame(&json!({
                "v": 0,
                "t": "source/accepted",
                "sourceId": "source",
                "generation": "generation",
                "extra": true
            }))
            .is_err()
        );
    }
}
