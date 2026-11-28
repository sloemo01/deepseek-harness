//! Canonical unary and `/api/remote.mux` wire values used by browser carriers.
//!
//! These are client-side codecs for the existing protocol, not a second API.
//! Their exact-key validation and attachment replacement behavior mirror the
//! TypeScript Connection and Gateway client contracts.

use std::collections::{BTreeMap, HashMap};

use serde_json::{Map, Number, Value};

/// Canonical unary RPC channel.
pub const API_PATH: &str = "/api";
/// Canonical multiplexed Remote stream route.
pub const REMOTE_STREAM_MUX_PATH: &str = "/api/remote.mux";

/// Recursive browser result value. `Bytes` is the browser equivalent of the
/// oracle client's `Uint8Array`, carried outside JSON only by multipart framing.
#[derive(Clone, Debug, PartialEq)]
pub enum WireValue {
    Null,
    Bool(bool),
    Number(Number),
    String(String),
    Array(Vec<WireValue>),
    Object(BTreeMap<String, WireValue>),
    Bytes(Vec<u8>),
}

impl From<Value> for WireValue {
    fn from(value: Value) -> Self {
        match value {
            Value::Null => Self::Null,
            Value::Bool(value) => Self::Bool(value),
            Value::Number(value) => Self::Number(value),
            Value::String(value) => Self::String(value),
            Value::Array(values) => Self::Array(values.into_iter().map(Self::from).collect()),
            Value::Object(fields) => Self::Object(
                fields
                    .into_iter()
                    .map(|(key, value)| (key, Self::from(value)))
                    .collect(),
            ),
        }
    }
}

/// Structured failure object carried inside an otherwise successful HTTP response.
#[derive(Clone, Debug, PartialEq)]
pub struct UnaryFailure {
    pub code: String,
    pub message: String,
    pub details: Value,
}

/// Validated unary result envelope.
#[derive(Clone, Debug, PartialEq)]
pub enum UnaryResult {
    Ok { value: Option<WireValue> },
    Err { error: UnaryFailure },
}

/// Validated server response before rpcId correlation.
#[derive(Clone, Debug, PartialEq)]
pub struct UnaryServerResponse {
    pub rpc_id: String,
    pub result: UnaryResult,
}

/// Client-side wire validation failure.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum WireError {
    #[error("connection: invalid RPC target {0:?}")]
    InvalidTarget(String),
    #[error("connection: invalid server-response envelope")]
    InvalidEnvelope,
    #[error("connection: invalid server-response result")]
    InvalidResult,
    #[error("connection: invalid server-response failure")]
    InvalidFailure,
    #[error("connection: invalid binary response fields")]
    InvalidBinaryFields,
    #[error("connection: invalid binary response result")]
    InvalidBinaryResult,
    #[error("connection: invalid binary response attachment")]
    InvalidBinaryAttachment,
    #[error("connection: invalid binary response path")]
    InvalidBinaryPath,
    #[error("connection: invalid binary response placeholder")]
    InvalidBinaryPlaceholder,
    #[error("connection: invalid Remote stream frame")]
    InvalidStreamFrame,
}

/// Validate the channel and endpoint rules shared by the browser oracle.
pub fn validate_target(channel: &str, endpoint: &str) -> Result<(), WireError> {
    let valid_channel = channel.len() > 1
        && channel.starts_with('/')
        && channel[1..]
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'~' | b'-'));
    let valid_endpoint = endpoint.split('/').all(|segment| {
        !segment.is_empty()
            && segment != "."
            && segment != ".."
            && segment.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$' | b'.' | b'-')
            })
    });
    if valid_channel && valid_endpoint {
        Ok(())
    } else {
        Err(WireError::InvalidTarget(format!("{channel}/{endpoint}")))
    }
}

fn write_json_string(value: &str, out: &mut String) {
    out.push_str(&serde_json::to_string(value).expect("string serialization is infallible"));
}

/// Serialize one canonical client request in oracle field order.
pub fn client_request_text(rpc_id: &str, endpoint: &str, payload: &Value) -> String {
    let mut out = String::from("{\"type\":\"client-request\",\"rpcId\":");
    write_json_string(rpc_id, &mut out);
    out.push_str(",\"method\":");
    write_json_string(endpoint, &mut out);
    out.push_str(",\"payload\":");
    out.push_str(&serde_json::to_string(payload).expect("payload serialization is infallible"));
    out.push('}');
    out
}

/// Parse a JSON server response or multipart metadata envelope.
pub fn parse_unary_server_response(value: &Value) -> Result<UnaryServerResponse, WireError> {
    let fields = value.as_object().ok_or(WireError::InvalidEnvelope)?;
    if fields.get("type").and_then(Value::as_str) != Some("server-response") {
        return Err(WireError::InvalidEnvelope);
    }
    let rpc_id = fields
        .get("rpcId")
        .and_then(Value::as_str)
        .ok_or(WireError::InvalidEnvelope)?
        .to_owned();
    let result = fields
        .get("result")
        .and_then(Value::as_object)
        .ok_or(WireError::InvalidResult)?;
    match result.get("ok").and_then(Value::as_bool) {
        Some(true) => Ok(UnaryServerResponse {
            rpc_id,
            result: UnaryResult::Ok {
                value: result.get("value").cloned().map(WireValue::from),
            },
        }),
        Some(false) => {
            let error = result
                .get("error")
                .and_then(Value::as_object)
                .ok_or(WireError::InvalidFailure)?;
            let code = error
                .get("code")
                .and_then(Value::as_str)
                .ok_or(WireError::InvalidFailure)?;
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .ok_or(WireError::InvalidFailure)?;
            let details = error
                .get("details")
                .filter(|value| value.is_object())
                .ok_or(WireError::InvalidFailure)?;
            Ok(UnaryServerResponse {
                rpc_id,
                result: UnaryResult::Err {
                    error: UnaryFailure {
                        code: code.to_owned(),
                        message: message.to_owned(),
                        details: details.clone(),
                    },
                },
            })
        }
        _ => Err(WireError::InvalidResult),
    }
}

fn boundary(content_type: &str) -> Option<&str> {
    let mut parts = content_type.split(';');
    if parts
        .next()?
        .trim()
        .eq_ignore_ascii_case("multipart/form-data")
    {
        for parameter in parts {
            let Some((name, value)) = parameter.trim().split_once('=') else {
                continue;
            };
            if name.eq_ignore_ascii_case("boundary") {
                return Some(value.trim().trim_matches('"'));
            }
        }
    }
    None
}

fn header_name(disposition: &str) -> Option<&str> {
    for parameter in disposition.split(';') {
        let Some((name, value)) = parameter.trim().split_once('=') else {
            continue;
        };
        if name.eq_ignore_ascii_case("name") {
            return Some(value.trim().trim_matches('"'));
        }
    }
    None
}

fn parse_multipart_fields(
    body: &[u8],
    content_type: &str,
) -> Result<HashMap<String, Vec<u8>>, WireError> {
    let boundary = boundary(content_type).ok_or(WireError::InvalidBinaryFields)?;
    if boundary.is_empty() {
        return Err(WireError::InvalidBinaryFields);
    }
    let delimiter = format!("--{boundary}").into_bytes();
    if !body.starts_with(&delimiter) {
        return Err(WireError::InvalidBinaryFields);
    }
    let mut fields = HashMap::new();
    let mut position = delimiter.len();
    loop {
        if body.get(position..position + 2) == Some(b"--") {
            return if fields.is_empty() {
                Err(WireError::InvalidBinaryFields)
            } else {
                Ok(fields)
            };
        }
        if body.get(position..position + 2) != Some(b"\r\n") {
            return Err(WireError::InvalidBinaryFields);
        }
        position += 2;
        let headers_end = find_subslice(&body[position..], b"\r\n\r\n")
            .ok_or(WireError::InvalidBinaryFields)?
            + position;
        let headers = std::str::from_utf8(&body[position..headers_end])
            .map_err(|_| WireError::InvalidBinaryFields)?;
        let disposition = headers
            .split("\r\n")
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("content-disposition"))
            .map(|(_, value)| value.trim())
            .ok_or(WireError::InvalidBinaryFields)?;
        let name = header_name(disposition).ok_or(WireError::InvalidBinaryFields)?;
        let content_start = headers_end + 4;
        let marker = format!("\r\n--{boundary}").into_bytes();
        let relative =
            find_subslice(&body[content_start..], &marker).ok_or(WireError::InvalidBinaryFields)?;
        let content_end = content_start + relative;
        if fields
            .insert(name.to_owned(), body[content_start..content_end].to_vec())
            .is_some()
        {
            return Err(WireError::InvalidBinaryFields);
        }
        position = content_end + 2 + delimiter.len();
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum PathSegment {
    Key(String),
    Index(usize),
}

fn parse_path(value: &[Value]) -> Result<Vec<PathSegment>, WireError> {
    value
        .iter()
        .map(|segment| match segment {
            Value::String(key) => Ok(PathSegment::Key(key.clone())),
            Value::Number(number) => number
                .as_u64()
                .filter(|index| usize::try_from(*index).is_ok())
                .map(|index| PathSegment::Index(index as usize))
                .ok_or(WireError::InvalidBinaryPath),
            _ => Err(WireError::InvalidBinaryPath),
        })
        .collect()
}

fn replace_bytes(
    root: &mut WireValue,
    path: &[PathSegment],
    bytes: Vec<u8>,
) -> Result<(), WireError> {
    let mut current = root;
    for segment in path {
        current = match (current, segment) {
            (WireValue::Object(fields), PathSegment::Key(key)) => {
                fields.get_mut(key).ok_or(WireError::InvalidBinaryPath)?
            }
            (WireValue::Array(values), PathSegment::Index(index)) => {
                values.get_mut(*index).ok_or(WireError::InvalidBinaryPath)?
            }
            _ => return Err(WireError::InvalidBinaryPath),
        };
    }
    if *current != WireValue::Null {
        return Err(WireError::InvalidBinaryPlaceholder);
    }
    *current = WireValue::Bytes(bytes);
    Ok(())
}

/// Decode the host's multipart/form-data unary response and replace each null
/// attachment placeholder with typed bytes.
pub fn parse_multipart_response(
    body: &[u8],
    content_type: &str,
) -> Result<UnaryServerResponse, WireError> {
    let mut fields = parse_multipart_fields(body, content_type)?;
    let metadata = fields
        .remove("metadata")
        .ok_or(WireError::InvalidBinaryFields)?;
    let metadata: Value =
        serde_json::from_slice(&metadata).map_err(|_| WireError::InvalidEnvelope)?;
    let attachments = metadata
        .get("attachments")
        .and_then(Value::as_array)
        .filter(|attachments| !attachments.is_empty())
        .ok_or(WireError::InvalidBinaryResult)?
        .clone();
    let mut response = parse_unary_server_response(&metadata)?;
    let UnaryResult::Ok { value: Some(root) } = &mut response.result else {
        return Err(WireError::InvalidBinaryResult);
    };
    for attachment in attachments {
        let object = attachment
            .as_object()
            .ok_or(WireError::InvalidBinaryAttachment)?;
        if object.get("codec").and_then(Value::as_str) != Some("bytes") {
            return Err(WireError::InvalidBinaryAttachment);
        }
        let part = object
            .get("part")
            .and_then(Value::as_str)
            .ok_or(WireError::InvalidBinaryAttachment)?;
        let path = parse_path(
            object
                .get("path")
                .and_then(Value::as_array)
                .ok_or(WireError::InvalidBinaryAttachment)?,
        )?;
        let bytes = fields.remove(part).ok_or(WireError::InvalidBinaryFields)?;
        replace_bytes(root, &path, bytes)?;
    }
    if !fields.is_empty() {
        return Err(WireError::InvalidBinaryFields);
    }
    Ok(response)
}

/// Browser-to-Host logical stream frame.
#[derive(Clone, Debug, PartialEq)]
pub enum RemoteStreamClientFrame {
    Open {
        stream_id: String,
        endpoint: String,
        payload: Value,
    },
    Item {
        stream_id: String,
        value: Option<Value>,
    },
    End {
        stream_id: String,
    },
    Cancel {
        stream_id: String,
    },
}

impl RemoteStreamClientFrame {
    pub fn stream_id(&self) -> &str {
        match self {
            Self::Open { stream_id, .. }
            | Self::Item { stream_id, .. }
            | Self::End { stream_id }
            | Self::Cancel { stream_id } => stream_id,
        }
    }

    /// Serialize in the TypeScript protocol's field order.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        match self {
            Self::Open {
                stream_id,
                endpoint,
                payload,
            } => {
                stream_head(&mut out, "open", stream_id);
                out.push_str(",\"endpoint\":");
                write_json_string(endpoint, &mut out);
                out.push_str(",\"payload\":");
                out.push_str(
                    &serde_json::to_string(payload).expect("payload serialization is infallible"),
                );
            }
            Self::Item { stream_id, value } => {
                stream_head(&mut out, "item", stream_id);
                if let Some(value) = value {
                    out.push_str(",\"value\":");
                    out.push_str(
                        &serde_json::to_string(value).expect("item serialization is infallible"),
                    );
                }
            }
            Self::End { stream_id } => stream_head(&mut out, "end", stream_id),
            Self::Cancel { stream_id } => stream_head(&mut out, "cancel", stream_id),
        }
        out.push('}');
        out
    }
}

fn stream_head(out: &mut String, kind: &str, stream_id: &str) {
    out.push_str("{\"type\":");
    write_json_string(kind, out);
    out.push_str(",\"streamId\":");
    write_json_string(stream_id, out);
}

/// Host-to-browser logical stream frame.
#[derive(Clone, Debug, PartialEq)]
pub enum RemoteStreamServerFrame {
    Item {
        stream_id: String,
        value: Option<Value>,
    },
    Error {
        stream_id: String,
        error: UnaryFailure,
    },
    End {
        stream_id: String,
    },
}

fn exact_keys(fields: &Map<String, Value>, keys: &[&str]) -> bool {
    fields.len() == keys.len() && keys.iter().all(|key| fields.contains_key(*key))
}

fn parse_stream_id(fields: &Map<String, Value>) -> Result<String, WireError> {
    fields
        .get("streamId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .ok_or(WireError::InvalidStreamFrame)
}

/// Parse one exact Host frame. Binary frames are rejected by the carrier before
/// this JSON decoder is invoked.
pub fn parse_remote_stream_server_frame(text: &str) -> Result<RemoteStreamServerFrame, WireError> {
    let value: Value = serde_json::from_str(text).map_err(|_| WireError::InvalidStreamFrame)?;
    let fields = value.as_object().ok_or(WireError::InvalidStreamFrame)?;
    let stream_id = parse_stream_id(fields)?;
    match fields.get("type").and_then(Value::as_str) {
        Some("item") if exact_keys(fields, &["type", "streamId"]) => {
            Ok(RemoteStreamServerFrame::Item {
                stream_id,
                value: None,
            })
        }
        Some("item") if exact_keys(fields, &["type", "streamId", "value"]) => {
            Ok(RemoteStreamServerFrame::Item {
                stream_id,
                value: Some(fields["value"].clone()),
            })
        }
        Some("end") if exact_keys(fields, &["type", "streamId"]) => {
            Ok(RemoteStreamServerFrame::End { stream_id })
        }
        Some("error") if exact_keys(fields, &["type", "streamId", "error"]) => {
            let error = fields["error"]
                .as_object()
                .ok_or(WireError::InvalidStreamFrame)?;
            let code = error
                .get("code")
                .and_then(Value::as_str)
                .ok_or(WireError::InvalidStreamFrame)?;
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .ok_or(WireError::InvalidStreamFrame)?;
            let details = error
                .get("details")
                .filter(|value| value.is_object())
                .ok_or(WireError::InvalidStreamFrame)?;
            Ok(RemoteStreamServerFrame::Error {
                stream_id,
                error: UnaryFailure {
                    code: code.to_owned(),
                    message: message.to_owned(),
                    details: details.clone(),
                },
            })
        }
        _ => Err(WireError::InvalidStreamFrame),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unary_request_uses_canonical_shape_and_field_order() {
        assert_eq!(
            client_request_text("r", "session/get", &json!({"args": {"id": "s"}})),
            r#"{"type":"client-request","rpcId":"r","method":"session/get","payload":{"args":{"id":"s"}}}"#
        );
    }

    #[test]
    fn target_validation_rejects_traversal_and_bad_channels() {
        validate_target(API_PATH, "session/get").unwrap();
        validate_target(API_PATH, "$events/result").unwrap();
        assert!(validate_target(API_PATH, "session/../x").is_err());
        assert!(validate_target("api", "session/get").is_err());
        assert!(validate_target(API_PATH, "").is_err());
    }

    #[test]
    fn unary_response_validation_is_strict_about_result_shape() {
        let ok = parse_unary_server_response(
            &json!({"type":"server-response","rpcId":"r","result":{"ok":true,"value":{"x":1}}}),
        )
        .unwrap();
        assert_eq!(ok.rpc_id, "r");
        assert!(matches!(ok.result, UnaryResult::Ok { value: Some(_) }));
        assert_eq!(
            parse_unary_server_response(
                &json!({"type":"server-response","rpcId":"r","result":{"ok":false}})
            )
            .unwrap_err(),
            WireError::InvalidFailure
        );
    }

    #[test]
    fn stream_frames_round_trip_exact_text() {
        let open = RemoteStreamClientFrame::Open {
            stream_id: "s".into(),
            endpoint: "session/stream".into(),
            payload: json!({"args": {}}),
        };
        assert_eq!(
            open.to_text(),
            r#"{"type":"open","streamId":"s","endpoint":"session/stream","payload":{"args":{}}}"#
        );
        assert_eq!(
            parse_remote_stream_server_frame(r#"{"type":"item","streamId":"s","value":{"n":1}}"#)
                .unwrap(),
            RemoteStreamServerFrame::Item {
                stream_id: "s".into(),
                value: Some(json!({"n":1})),
            }
        );
        assert!(
            parse_remote_stream_server_frame(r#"{"type":"end","streamId":"s","extra":true}"#)
                .is_err()
        );
    }

    #[test]
    fn multipart_replaces_typed_bytes_at_validated_paths() {
        let metadata = r#"{"type":"server-response","rpcId":"r","result":{"ok":true,"value":{"files":[{"image":null}]}},"attachments":[{"path":["files",0,"image"],"codec":"bytes","part":"bytes-0"}]}"#;
        let body = format!(
            "--b\r\nContent-Disposition: form-data; name=\"bytes-0\"\r\n\r\nabc\x00def\r\n--b\r\nContent-Disposition: form-data; name=\"metadata\"\r\n\r\n{metadata}\r\n--b--\r\n"
        );
        let response =
            parse_multipart_response(body.as_bytes(), "multipart/form-data; boundary=b").unwrap();
        let UnaryResult::Ok { value: Some(root) } = response.result else {
            panic!()
        };
        let WireValue::Object(fields) = root else {
            panic!()
        };
        let Some(WireValue::Array(files)) = fields.get("files") else {
            panic!()
        };
        let Some(WireValue::Object(file)) = files.first() else {
            panic!()
        };
        assert_eq!(
            file.get("image"),
            Some(&WireValue::Bytes(b"abc\x00def".to_vec()))
        );
    }

    #[test]
    fn multipart_rejects_wrong_placeholder_and_unknown_fields() {
        let metadata = r#"{"type":"server-response","rpcId":"r","result":{"ok":true,"value":{"image":"filled"}},"attachments":[{"path":["image"],"codec":"bytes","part":"bytes-0"}]}"#;
        let body = format!(
            "--b\r\nContent-Disposition: form-data; name=\"bytes-0\"\r\n\r\nx\r\n--b\r\nContent-Disposition: form-data; name=\"metadata\"\r\n\r\n{metadata}\r\n--b--\r\n"
        );
        assert_eq!(
            parse_multipart_response(body.as_bytes(), "multipart/form-data; boundary=b"),
            Err(WireError::InvalidBinaryPlaceholder)
        );
    }
}
