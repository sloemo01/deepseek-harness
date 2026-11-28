//! Exact decoders and versioned envelopes for Client source catalog operations.

use dsh_prelude::serde::{Deserialize, Serialize, Serializer};
use dsh_prelude::serde_json::{Map, Value};

use crate::units::u046a::cdp::INSPECTOR_PROTOCOL_VERSION;
use crate::units::u046a::ids::{
    ClientSourceRequestId, ClientSourceSessionId, InspectorSourceGeneration, InspectorSourceId,
    RuntimeScriptKey,
};
use crate::units::u046a::validation::{ProtocolResult, exact_keys, exact_object};

/// Content stored for one Client script.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub enum ClientSourceContentKind {
    #[serde(rename = "source")]
    Source,
    #[serde(rename = "source-map")]
    SourceMap,
}

impl ClientSourceContentKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::SourceMap => "source-map",
        }
    }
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

/// Read-only operation accepted by the Client source catalog.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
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

impl ClientSourceCommand {
    pub fn op(&self) -> &'static str {
        match self {
            Self::ListScripts => "list-scripts",
            Self::GetContentChunk { .. } => "get-content-chunk",
        }
    }
}

/// Successful result of one Client source operation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ClientSourceResult {
    ListScripts {
        scripts: Vec<ClientScriptDescriptor>,
    },
    GetContentChunkUnavailable {
        script_key: RuntimeScriptKey,
        content: ClientSourceContentKind,
    },
    GetContentChunk {
        script_key: RuntimeScriptKey,
        content: ClientSourceContentKind,
        offset: u64,
        next_offset: u64,
        data: String,
        eof: bool,
    },
}

impl ClientSourceResult {
    pub fn op(&self) -> &'static str {
        match self {
            Self::ListScripts { .. } => "list-scripts",
            Self::GetContentChunkUnavailable { .. } | Self::GetContentChunk { .. } => {
                "get-content-chunk"
            }
        }
    }
}

impl Serialize for ClientSourceResult {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut object = Map::new();
        object.insert("op".to_owned(), Value::String(self.op().to_owned()));
        match self {
            Self::ListScripts { scripts } => {
                object.insert(
                    "scripts".to_owned(),
                    serde_json::to_value(scripts)
                        .map_err(dsh_prelude::serde::ser::Error::custom)?,
                );
            }
            Self::GetContentChunkUnavailable {
                script_key,
                content,
            } => {
                object.insert(
                    "scriptKey".to_owned(),
                    serde_json::to_value(script_key)
                        .map_err(dsh_prelude::serde::ser::Error::custom)?,
                );
                object.insert(
                    "content".to_owned(),
                    serde_json::to_value(content)
                        .map_err(dsh_prelude::serde::ser::Error::custom)?,
                );
                object.insert("available".to_owned(), Value::Bool(false));
            }
            Self::GetContentChunk {
                script_key,
                content,
                offset,
                next_offset,
                data,
                eof,
            } => {
                object.insert(
                    "scriptKey".to_owned(),
                    serde_json::to_value(script_key)
                        .map_err(dsh_prelude::serde::ser::Error::custom)?,
                );
                object.insert(
                    "content".to_owned(),
                    serde_json::to_value(content)
                        .map_err(dsh_prelude::serde::ser::Error::custom)?,
                );
                object.insert("available".to_owned(), Value::Bool(true));
                object.insert("offset".to_owned(), Value::from(*offset));
                object.insert("nextOffset".to_owned(), Value::from(*next_offset));
                object.insert("data".to_owned(), Value::String(data.clone()));
                object.insert("eof".to_owned(), Value::Bool(*eof));
            }
        }
        object.serialize(serializer)
    }
}

/// Deliberate failure returned by the Client source catalog.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ClientSourceErrorCode {
    InvalidRequest,
    ScriptNotFound,
    LoadFailed,
    ResultTooLarge,
    InternalError,
}

impl ClientSourceErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidRequest => "invalid-request",
            Self::ScriptNotFound => "script-not-found",
            Self::LoadFailed => "load-failed",
            Self::ResultTooLarge => "result-too-large",
            Self::InternalError => "internal-error",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientSourceError {
    pub code: ClientSourceErrorCode,
    pub message: String,
}

/// Parse one Worker-to-Client source command.
pub fn parse_client_source_command(value: &Value) -> ProtocolResult<ClientSourceCommand> {
    let Some(object) = value.as_object() else {
        return Err("inspector protocol: Client source command must have an op".to_owned());
    };
    let Some(op) = object.get("op").and_then(Value::as_str) else {
        return Err("inspector protocol: Client source command must have an op".to_owned());
    };
    if op == "list-scripts" {
        exact_keys(object, &["op"], "Client source list command")?;
        return Ok(ClientSourceCommand::ListScripts);
    }
    if op != "get-content-chunk" {
        return Err(format!(
            "inspector protocol: unknown Client source command {}",
            Value::String(op.to_owned())
        ));
    }
    exact_keys(
        object,
        &["op", "scriptKey", "content", "offset", "maxBytes"],
        "Client source chunk command",
    )?;
    Ok(ClientSourceCommand::GetContentChunk {
        script_key: wire_id(object.get("scriptKey"), "scriptKey")?,
        content: content_kind(object.get("content"))?,
        offset: natural(object.get("offset"), "offset", true)?,
        max_bytes: natural(object.get("maxBytes"), "maxBytes", false)?,
    })
}

/// Parse one successful Client source result.
pub fn parse_client_source_result(value: &Value) -> ProtocolResult<ClientSourceResult> {
    let Some(object) = value.as_object() else {
        return Err("inspector protocol: Client source result must have an op".to_owned());
    };
    let Some(op) = object.get("op").and_then(Value::as_str) else {
        return Err("inspector protocol: Client source result must have an op".to_owned());
    };
    if op == "list-scripts" {
        exact_keys(object, &["op", "scripts"], "Client source list result")?;
        let scripts = object
            .get("scripts")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                "inspector protocol: Client source scripts must be an array".to_owned()
            })?;
        let mut parsed = Vec::with_capacity(scripts.len());
        for script in scripts {
            parsed.push(parse_script(script)?);
        }
        return Ok(ClientSourceResult::ListScripts { scripts: parsed });
    }
    if op != "get-content-chunk" {
        return Err(format!(
            "inspector protocol: unknown Client source result {}",
            Value::String(op.to_owned())
        ));
    }
    if object.get("available") == Some(&Value::Bool(false)) {
        exact_keys(
            object,
            &["op", "scriptKey", "content", "available"],
            "unavailable Client source chunk",
        )?;
        return Ok(ClientSourceResult::GetContentChunkUnavailable {
            script_key: wire_id(object.get("scriptKey"), "scriptKey")?,
            content: content_kind(object.get("content"))?,
        });
    }
    exact_keys(
        object,
        &[
            "op",
            "scriptKey",
            "content",
            "available",
            "offset",
            "nextOffset",
            "data",
            "eof",
        ],
        "Client source chunk result",
    )?;
    let available = object.get("available").and_then(Value::as_bool) == Some(true);
    let data = object.get("data").and_then(Value::as_str);
    let eof = object.get("eof").and_then(Value::as_bool);
    if !available || data.is_none() || eof.is_none() {
        return Err("inspector protocol: invalid Client source chunk result".to_owned());
    }
    let data = data.unwrap_or_default();
    let offset = natural(object.get("offset"), "offset", true)?;
    let next_offset = natural(object.get("nextOffset"), "nextOffset", true)?;
    if next_offset < offset || !is_base64(data) {
        return Err("inspector protocol: invalid Client source chunk data".to_owned());
    }
    Ok(ClientSourceResult::GetContentChunk {
        script_key: wire_id(object.get("scriptKey"), "scriptKey")?,
        content: content_kind(object.get("content"))?,
        offset,
        next_offset,
        data: data.to_owned(),
        eof: eof.unwrap_or(false),
    })
}

fn parse_script(value: &Value) -> ProtocolResult<ClientScriptDescriptor> {
    let record = exact_object(
        value,
        &[
            "scriptKey",
            "url",
            "hash",
            "buildId",
            "sourceMapUrl",
            "startLine",
            "startColumn",
            "endLine",
            "endColumn",
            "isModule",
            "length",
        ],
        "Client script descriptor",
    )?;
    let url = record.get("url").and_then(Value::as_str);
    let hash = record.get("hash").and_then(Value::as_str);
    if url.is_none_or(|url| url.encode_utf16().count() > 8_192) || hash.is_none() {
        return Err("inspector protocol: invalid Client script identity".to_owned());
    }
    Ok(ClientScriptDescriptor {
        script_key: wire_id(record.get("scriptKey"), "scriptKey")?,
        url: url.unwrap_or_default().to_owned(),
        hash: hash.unwrap_or_default().to_owned(),
        build_id: optional_string(record, "buildId")?,
        source_map_url: optional_string(record, "sourceMapUrl")?,
        start_line: natural(record.get("startLine"), "startLine", true)?,
        start_column: natural(record.get("startColumn"), "startColumn", true)?,
        end_line: natural(record.get("endLine"), "endLine", true)?,
        end_column: natural(record.get("endColumn"), "endColumn", true)?,
        is_module: optional_boolean(record, "isModule")?,
        length: match record.get("length") {
            None => None,
            value => Some(natural(value, "length", true)?),
        },
    })
}

fn optional_string(record: &Map<String, Value>, key: &str) -> ProtocolResult<Option<String>> {
    match record.get(key) {
        None => Ok(None),
        Some(value) => value
            .as_str()
            .map(str::to_owned)
            .map(Some)
            .ok_or_else(|| format!("inspector protocol: {key} must be a string")),
    }
}

fn optional_boolean(record: &Map<String, Value>, key: &str) -> ProtocolResult<Option<bool>> {
    match record.get(key) {
        None => Ok(None),
        Some(value) => value
            .as_bool()
            .map(Some)
            .ok_or_else(|| format!("inspector protocol: {key} must be a boolean")),
    }
}

fn content_kind(value: Option<&Value>) -> ProtocolResult<ClientSourceContentKind> {
    match value.and_then(Value::as_str) {
        Some("source") => Ok(ClientSourceContentKind::Source),
        Some("source-map") => Ok(ClientSourceContentKind::SourceMap),
        _ => Err("inspector protocol: invalid Client source content kind".to_owned()),
    }
}

fn natural(value: Option<&Value>, label: &str, zero: bool) -> ProtocolResult<u64> {
    let number = value
        .and_then(Value::as_u64)
        .filter(|number| *number <= 9_007_199_254_740_991);
    let Some(number) = number else {
        return Err(format!(
            "inspector protocol: {label} must be {} integer",
            if zero { "a non-negative" } else { "a positive" }
        ));
    };
    if number < u64::from(!zero) {
        return Err(format!(
            "inspector protocol: {label} must be {} integer",
            if zero { "a non-negative" } else { "a positive" }
        ));
    }
    Ok(number)
}

fn wire_id<T>(value: Option<&Value>, label: &str) -> ProtocolResult<T>
where
    T: WireIdConstructor,
{
    let text = value
        .and_then(Value::as_str)
        .ok_or_else(|| format!("inspector protocol: {label} must be a string"))?;
    T::construct(text, label)
}

/// Narrow constructor abstraction used to preserve the opaque-id validation role.
pub trait WireIdConstructor: Sized {
    fn construct(value: &str, label: &str) -> ProtocolResult<Self>;
}

macro_rules! wire_constructor {
    ($type:ty) => {
        impl WireIdConstructor for $type {
            fn construct(value: &str, label: &str) -> ProtocolResult<Self> {
                Self::new(value).map_err(|error| {
                    if error.starts_with("inspector protocol:") {
                        error
                    } else {
                        format!("inspector protocol: {label} {error}")
                    }
                })
            }
        }
    };
}

wire_constructor!(RuntimeScriptKey);
wire_constructor!(InspectorSourceId);
wire_constructor!(InspectorSourceGeneration);
wire_constructor!(ClientSourceSessionId);
wire_constructor!(ClientSourceRequestId);

/// TypeScript's exact base64 wire grammar, including padding placement.
pub fn is_base64(value: &str) -> bool {
    if value.len() % 4 != 0 {
        return false;
    }
    let bytes = value.as_bytes();
    for (index, byte) in bytes.iter().enumerate() {
        let alphabet = byte.is_ascii_alphanumeric() || *byte == b'+' || *byte == b'/';
        if alphabet {
            continue;
        }
        if *byte != b'=' {
            return false;
        }
        let remaining = bytes.len() - index;
        if remaining > 2 || bytes[index..].iter().any(|padding| *padding != b'=') {
            return false;
        }
        let group_start = index % 4;
        return match remaining {
            1 => group_start == 3,
            2 => group_start == 2,
            _ => false,
        };
    }
    true
}

/// Source capability that permits read-only Client script discovery.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ClientSourcesCapability {
    #[serde(rename = "type")]
    pub kind: String,
}

/// Worker request for one operation in a Client source catalog.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClientSourceRequestFrame {
    pub v: u64,
    pub t: String,
    #[serde(rename = "sourceId")]
    pub source_id: InspectorSourceId,
    pub generation: InspectorSourceGeneration,
    #[serde(rename = "sessionId")]
    pub session_id: ClientSourceSessionId,
    #[serde(rename = "requestId")]
    pub request_id: ClientSourceRequestId,
    pub command: ClientSourceCommand,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ClientSourceOutcome {
    Ok { result: ClientSourceResult },
    Err { error: ClientSourceError },
}

impl Serialize for ClientSourceOutcome {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut object = Map::new();
        match self {
            Self::Ok { result } => {
                object.insert("ok".to_owned(), Value::Bool(true));
                object.insert(
                    "result".to_owned(),
                    serde_json::to_value(result).map_err(dsh_prelude::serde::ser::Error::custom)?,
                );
            }
            Self::Err { error } => {
                object.insert("ok".to_owned(), Value::Bool(false));
                object.insert(
                    "error".to_owned(),
                    serde_json::to_value(error).map_err(dsh_prelude::serde::ser::Error::custom)?,
                );
            }
        }
        object.serialize(serializer)
    }
}

/// Client response to one source catalog operation.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClientSourceResponseFrame {
    pub v: u64,
    pub t: String,
    #[serde(rename = "sourceId")]
    pub source_id: InspectorSourceId,
    pub generation: InspectorSourceGeneration,
    #[serde(rename = "sessionId")]
    pub session_id: ClientSourceSessionId,
    #[serde(rename = "requestId")]
    pub request_id: ClientSourceRequestId,
    pub outcome: ClientSourceOutcome,
}

/// One-way cleanup for in-flight operations owned by a closed DevTools session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClientSourceSessionClosedFrame {
    pub v: u64,
    pub t: String,
    #[serde(rename = "sourceId")]
    pub source_id: InspectorSourceId,
    pub generation: InspectorSourceGeneration,
    #[serde(rename = "sessionId")]
    pub session_id: ClientSourceSessionId,
}

/// Parse the marker capability for a Client source catalog.
pub fn parse_client_sources_capability(value: &Value) -> ProtocolResult<ClientSourcesCapability> {
    let record = exact_object(value, &["type"], "Client Sources capability")?;
    if record.get("type").and_then(Value::as_str) != Some("client-sources") {
        return Err("inspector protocol: invalid Client Sources capability".to_owned());
    }
    Ok(ClientSourcesCapability {
        kind: "client-sources".to_owned(),
    })
}

/// Parse one Worker-to-Client source request.
pub fn parse_client_source_request_frame(
    value: &Map<String, Value>,
) -> ProtocolResult<ClientSourceRequestFrame> {
    exact_keys(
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
    if value.get("v").and_then(Value::as_u64) != Some(INSPECTOR_PROTOCOL_VERSION)
        || value.get("t").and_then(Value::as_str) != Some("client-sources/request")
    {
        return Err("inspector protocol: invalid Client source request envelope".to_owned());
    }
    Ok(ClientSourceRequestFrame {
        v: INSPECTOR_PROTOCOL_VERSION,
        t: "client-sources/request".to_owned(),
        source_id: wire_id(value.get("sourceId"), "sourceId")?,
        generation: wire_id(value.get("generation"), "generation")?,
        session_id: wire_id(value.get("sessionId"), "sessionId")?,
        request_id: wire_id(value.get("requestId"), "requestId")?,
        command: parse_client_source_command(value.get("command").unwrap_or(&Value::Null))?,
    })
}

/// Parse one Client-to-Worker source response.
pub fn parse_client_source_response_frame(
    value: &Map<String, Value>,
) -> ProtocolResult<ClientSourceResponseFrame> {
    exact_keys(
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
    if value.get("v").and_then(Value::as_u64) != Some(INSPECTOR_PROTOCOL_VERSION)
        || value.get("t").and_then(Value::as_str) != Some("client-sources/response")
    {
        return Err("inspector protocol: invalid Client source response envelope".to_owned());
    }
    Ok(ClientSourceResponseFrame {
        v: INSPECTOR_PROTOCOL_VERSION,
        t: "client-sources/response".to_owned(),
        source_id: wire_id(value.get("sourceId"), "sourceId")?,
        generation: wire_id(value.get("generation"), "generation")?,
        session_id: wire_id(value.get("sessionId"), "sessionId")?,
        request_id: wire_id(value.get("requestId"), "requestId")?,
        outcome: parse_outcome(value.get("outcome").unwrap_or(&Value::Null))?,
    })
}

/// Parse one Client source-session cleanup notification.
pub fn parse_client_source_session_closed_frame(
    value: &Map<String, Value>,
) -> ProtocolResult<ClientSourceSessionClosedFrame> {
    exact_keys(
        value,
        &["v", "t", "sourceId", "generation", "sessionId"],
        "Client source session close",
    )?;
    if value.get("v").and_then(Value::as_u64) != Some(INSPECTOR_PROTOCOL_VERSION)
        || value.get("t").and_then(Value::as_str) != Some("client-sources/session-closed")
    {
        return Err("inspector protocol: invalid Client source session close envelope".to_owned());
    }
    Ok(ClientSourceSessionClosedFrame {
        v: INSPECTOR_PROTOCOL_VERSION,
        t: "client-sources/session-closed".to_owned(),
        source_id: wire_id(value.get("sourceId"), "sourceId")?,
        generation: wire_id(value.get("generation"), "generation")?,
        session_id: wire_id(value.get("sessionId"), "sessionId")?,
    })
}

fn parse_outcome(value: &Value) -> ProtocolResult<ClientSourceOutcome> {
    let Some(object) = value.as_object() else {
        return Err("inspector protocol: invalid Client source outcome".to_owned());
    };
    let Some(ok) = object.get("ok").and_then(Value::as_bool) else {
        return Err("inspector protocol: invalid Client source outcome".to_owned());
    };
    if ok {
        exact_keys(
            object,
            &["ok", "result"],
            "successful Client source outcome",
        )?;
        return Ok(ClientSourceOutcome::Ok {
            result: parse_client_source_result(object.get("result").unwrap_or(&Value::Null))?,
        });
    }
    exact_keys(object, &["ok", "error"], "failed Client source outcome")?;
    let error = exact_object(
        object.get("error").unwrap_or(&Value::Null),
        &["code", "message"],
        "Client source error",
    )?;
    let code = match error.get("code").and_then(Value::as_str) {
        Some("invalid-request") => ClientSourceErrorCode::InvalidRequest,
        Some("script-not-found") => ClientSourceErrorCode::ScriptNotFound,
        Some("load-failed") => ClientSourceErrorCode::LoadFailed,
        Some("result-too-large") => ClientSourceErrorCode::ResultTooLarge,
        Some("internal-error") => ClientSourceErrorCode::InternalError,
        _ => return Err("inspector protocol: invalid Client source error".to_owned()),
    };
    let Some(message) = error.get("message").and_then(Value::as_str) else {
        return Err("inspector protocol: invalid Client source error".to_owned());
    };
    Ok(ClientSourceOutcome::Err {
        error: ClientSourceError {
            code,
            message: message.to_owned(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn parses_script_catalog_and_chunk_results() {
        let result = parse_client_source_result(&json!({
            "op": "list-scripts",
            "scripts": [{
                "scriptKey": "bundle", "url": "https://x.test/a.js", "hash": "abc",
                "startLine": 0, "startColumn": 0, "endLine": 2, "endColumn": 0,
                "isModule": false, "length": 42
            }]
        }))
        .expect("valid catalog");
        assert!(matches!(result, ClientSourceResult::ListScripts { .. }));

        let chunk = parse_client_source_result(&json!({
            "op": "get-content-chunk", "scriptKey": "bundle", "content": "source",
            "available": true, "offset": 0, "nextOffset": 3, "data": "YWJj", "eof": true
        }))
        .expect("valid chunk");
        assert!(matches!(
            chunk,
            ClientSourceResult::GetContentChunk {
                next_offset: 3,
                eof: true,
                ..
            }
        ));
    }

    #[test]
    fn rejects_invalid_base64_and_unknown_fields() {
        assert!(is_base64(""));
        assert!(is_base64("YWJj"));
        assert!(is_base64("YWI="));
        assert!(is_base64("YQ=="));
        assert!(!is_base64("Y==="));
        assert!(!is_base64("YQ="));
        assert!(!is_base64("YQ==AA=="));

        let error = parse_client_source_result(&json!({
            "op": "get-content-chunk", "scriptKey": "bundle", "content": "source",
            "available": true, "offset": 0, "nextOffset": 1, "data": "!!!!", "eof": true
        }))
        .expect_err("bad base64");
        assert!(error.contains("invalid Client source chunk data"));
    }

    #[test]
    fn parses_versioned_response_error() {
        let value = json!({
            "v": 0, "t": "client-sources/response", "sourceId": "source", "generation": "gen",
            "sessionId": "session", "requestId": "request",
            "outcome": {"ok": false, "error": {"code": "script-not-found", "message": "missing"}}
        });
        let frame = parse_client_source_response_frame(value.as_object().expect("object"))
            .expect("valid frame");
        assert!(matches!(
            frame.outcome,
            ClientSourceOutcome::Err {
                error: ClientSourceError {
                    code: ClientSourceErrorCode::ScriptNotFound,
                    ..
                }
            }
        ));
    }
}
