//! Unary `POST /api/<endpoint>` envelopes shared by the Host and Client Connection halves.

use dsh_prelude::bytes::Bytes;
use serde_json::{Map, Value, json};

use crate::admission::{PeerScope, assert_peer_live};
use crate::error::{RemoteError, RemoteFailure};
use crate::ids::RpcId;
use crate::json::{to_js_json, write_js_json, write_js_string};

/// Route prefix owning every `/api` request.
pub const API_PATH: &str = "/api";
/// Buffered request body cap, sized for base64 images plus envelope headroom.
pub const DEFAULT_MAX_REQUEST_BODY_BYTES: usize = 300 * 1024 * 1024;

/// Whether `channel` may be registered as an extra RPC channel (`/^\/[A-Za-z0-9._~-]+$/`, not `/api`).
pub fn is_valid_channel(channel: &str) -> bool {
    channel != API_PATH
        && channel.len() > 1
        && channel.starts_with('/')
        && channel[1..]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'~' | b'-'))
}

/// The endpoint below `channel`, when every segment is non-empty, not `.`/`..`,
/// and matches `/^[A-Za-z0-9_$.-]+$/`.
pub fn endpoint_from_path<'a>(channel: &str, pathname: &'a str) -> Option<&'a str> {
    let endpoint = pathname.strip_prefix(channel)?.strip_prefix('/')?;
    let valid = endpoint.split('/').all(|segment| {
        !segment.is_empty()
            && segment != "."
            && segment != ".."
            && segment
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$' | b'.' | b'-'))
    });
    valid.then_some(endpoint)
}

/// HTTP-level refusals sent before an envelope is decoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnaryHttpRejection {
    NotFound,
    UnsupportedMediaType,
    BodyNotJson,
    PayloadTooLarge,
    HandlerFailure(String),
}

impl UnaryHttpRejection {
    pub fn status(&self) -> u16 {
        match self {
            Self::NotFound => 404,
            Self::UnsupportedMediaType => 415,
            Self::BodyNotJson => 400,
            Self::PayloadTooLarge => 413,
            Self::HandlerFailure(_) => 500,
        }
    }

    /// Plain-text body.
    pub fn body(&self) -> String {
        match self {
            Self::NotFound => "not found".to_owned(),
            Self::UnsupportedMediaType => "content type must be application/json".to_owned(),
            Self::BodyNotJson => "body is not JSON".to_owned(),
            Self::PayloadTooLarge => "payload too large".to_owned(),
            Self::HandlerFailure(message) => format!("handler failure: {message}"),
        }
    }

    /// `413` closes the connection after responding.
    pub fn closes_connection(&self) -> bool {
        matches!(self, Self::PayloadTooLarge)
    }
}

/// Route and media-type checks for one unary request; returns its endpoint.
pub fn check_unary_http<'a>(
    channel: &str,
    method: &str,
    pathname: &'a str,
    content_type: Option<&str>,
) -> Result<&'a str, UnaryHttpRejection> {
    let endpoint = endpoint_from_path(channel, pathname).filter(|_| method == "POST");
    let endpoint = endpoint.ok_or(UnaryHttpRejection::NotFound)?;
    let essence = content_type
        .and_then(|value| value.split(';').next())
        .map(|value| value.trim().to_ascii_lowercase());
    if essence.as_deref() != Some("application/json") {
        return Err(UnaryHttpRejection::UnsupportedMediaType);
    }
    Ok(endpoint)
}

/// Decode a buffered body as JSON.
pub fn parse_body(body: &[u8]) -> Result<Value, UnaryHttpRejection> {
    serde_json::from_slice(body).map_err(|_| UnaryHttpRejection::BodyNotJson)
}

/// `{ type: 'client-request', rpcId, method, payload }`; extra keys are dropped.
#[derive(Clone, Debug, PartialEq)]
pub struct ClientRequest {
    pub rpc_id: RpcId,
    pub method: String,
    pub payload: Value,
}

impl ClientRequest {
    pub fn to_value(&self) -> Value {
        json!({ "type": "client-request", "rpcId": self.rpc_id, "method": self.method, "payload": self.payload })
    }

    pub fn to_text(&self) -> String {
        to_js_json(&self.to_value())
    }
}

/// Validate a client-request envelope; a refusal is the `gateway/bad-request`
/// response to send, echoing a string `rpcId` or `invalid-request`.
pub fn parse_client_request(body: &Value, endpoint: &str) -> Result<ClientRequest, ServerResponse> {
    let issues = envelope_issues(body);
    let raw_id = body.get("rpcId").and_then(Value::as_str);
    if !issues.is_empty() {
        let rpc_id = raw_id.map_or_else(RpcId::invalid_request, RpcId::new_unchecked);
        return Err(ServerResponse::failure(
            rpc_id,
            RemoteError::bad_request("invalid client-request message", Some(issues)).to_failure(),
        ));
    }
    let request = ClientRequest {
        rpc_id: RpcId::new_unchecked(raw_id.unwrap_or_default()),
        method: body["method"].as_str().unwrap_or_default().to_owned(),
        payload: body["payload"].clone(),
    };
    if request.method != endpoint {
        let message = format!(
            "method {} does not match endpoint {}",
            to_js_json(&Value::String(request.method.clone())),
            to_js_json(&Value::String(endpoint.to_owned()))
        );
        return Err(ServerResponse::failure(
            request.rpc_id,
            RemoteError::bad_request(message, Some(Vec::new())).to_failure(),
        ));
    }
    Ok(request)
}

/// zod v4 issues for the client-request schema, in its field order.
fn envelope_issues(body: &Value) -> Vec<Value> {
    let Some(fields) = body.as_object() else {
        return vec![json!({
            "expected": "object", "code": "invalid_type", "path": [],
            "message": format!("Invalid input: expected object, received {}", js_type(Some(body))),
        })];
    };
    let mut issues = Vec::new();
    if fields.get("type").and_then(Value::as_str) != Some("client-request") {
        issues.push(json!({
            "code": "invalid_value", "values": ["client-request"], "path": ["type"],
            "message": "Invalid input: expected \"client-request\"",
        }));
    }
    for key in ["rpcId", "method"] {
        let value = fields.get(key);
        if !value.is_some_and(Value::is_string) {
            issues.push(json!({
                "expected": "string", "code": "invalid_type", "path": [key],
                "message": format!("Invalid input: expected string, received {}", js_type(value)),
            }));
        }
    }
    if !fields.contains_key("payload") {
        issues.push(json!({
            "code": "invalid_type", "expected": "nonoptional", "path": ["payload"],
            "message": "Invalid input: expected nonoptional, received undefined",
        }));
    }
    issues
}

fn js_type(value: Option<&Value>) -> &'static str {
    match value {
        None => "undefined",
        Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "boolean",
        Some(Value::Number(_)) => "number",
        Some(Value::String(_)) => "string",
        Some(Value::Array(_)) => "array",
        Some(Value::Object(_)) => "object",
    }
}

/// One binary value separated from a successful result; its `path` holds `null` in the value.
#[derive(Clone, Debug, PartialEq)]
pub struct RpcAttachment {
    pub path: Vec<PathSegment>,
    pub bytes: Bytes,
}

/// One result-relative path segment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PathSegment {
    Key(String),
    Index(usize),
}

impl PathSegment {
    fn to_value(&self) -> Value {
        match self {
            PathSegment::Key(key) => Value::String(key.clone()),
            PathSegment::Index(index) => Value::from(*index),
        }
    }
}

/// Handler result ready for Connection framing.
#[derive(Clone, Debug, PartialEq)]
pub enum RpcResult {
    /// `value: None` is a method returning `undefined`, so the field is omitted.
    Ok {
        value: Option<Value>,
        attachments: Vec<RpcAttachment>,
    },
    Err(RemoteFailure),
}

impl RpcResult {
    pub fn ok(value: Value) -> Self {
        RpcResult::Ok {
            value: Some(value),
            attachments: Vec::new(),
        }
    }

    fn write(&self, out: &mut String) {
        match self {
            RpcResult::Ok { value, .. } => {
                out.push_str("{\"ok\":true");
                if let Some(value) = value {
                    out.push_str(",\"value\":");
                    write_js_json(value, out);
                }
                out.push('}');
            }
            RpcResult::Err(failure) => {
                out.push_str("{\"ok\":false,\"error\":");
                write_js_json(&failure.to_value(), out);
                out.push('}');
            }
        }
    }

    /// Parse a response `result` as the Client does; extra keys are ignored.
    pub fn parse(value: &Value) -> Option<Self> {
        match value.get("ok")?.as_bool()? {
            true => Some(RpcResult::Ok {
                value: value.get("value").cloned(),
                attachments: Vec::new(),
            }),
            false => Some(RpcResult::Err(RemoteFailure::parse_lenient(
                value.get("error")?,
            )?)),
        }
    }
}

/// `{ type: 'server-response', rpcId, result }`.
#[derive(Clone, Debug, PartialEq)]
pub struct ServerResponse {
    pub rpc_id: RpcId,
    pub result: RpcResult,
}

/// Encoded `200` response body.
#[derive(Clone, Debug, PartialEq)]
pub enum ServerResponseBody {
    /// `application/json`.
    Json(String),
    /// `multipart/form-data`: `bytes-<i>` parts, then the JSON `metadata` part.
    Multipart {
        parts: Vec<(String, Bytes)>,
        metadata: String,
    },
}

impl ServerResponse {
    pub fn failure(rpc_id: RpcId, failure: RemoteFailure) -> Self {
        Self {
            rpc_id,
            result: RpcResult::Err(failure),
        }
    }

    fn write_envelope(&self, out: &mut String) {
        out.push_str("{\"type\":\"server-response\",\"rpcId\":");
        write_js_string(self.rpc_id.as_str(), out);
        out.push_str(",\"result\":");
        self.result.write(out);
    }

    /// Frame the response: JSON, or multipart when a success carries attachments.
    pub fn encode(&self) -> ServerResponseBody {
        let mut out = String::new();
        self.write_envelope(&mut out);
        let attachments = match &self.result {
            RpcResult::Ok { attachments, .. } if !attachments.is_empty() => attachments,
            _ => {
                out.push('}');
                return ServerResponseBody::Json(out);
            }
        };
        let mut parts = Vec::with_capacity(attachments.len());
        let mut metadata = Vec::with_capacity(attachments.len());
        for (index, attachment) in attachments.iter().enumerate() {
            let part = format!("bytes-{index}");
            let path: Vec<Value> = attachment.path.iter().map(PathSegment::to_value).collect();
            metadata.push(json!({ "path": path, "codec": "bytes", "part": part }));
            parts.push((part, attachment.bytes.clone()));
        }
        out.push_str(",\"attachments\":");
        write_js_json(&Value::Array(metadata), &mut out);
        out.push('}');
        ServerResponseBody::Multipart {
            parts,
            metadata: out,
        }
    }

    /// Parse a JSON response or multipart `metadata` (attachment bytes are re-inserted by the caller).
    pub fn parse(value: &Value) -> Option<Self> {
        if value.get("type")?.as_str()? != "server-response" {
            return None;
        }
        Some(Self {
            rpc_id: RpcId::new_unchecked(value.get("rpcId")?.as_str()?),
            result: RpcResult::parse(value.get("result")?)?,
        })
    }
}

/// One Remote method request after a carrier decoded its envelope.
#[derive(Clone, Debug)]
pub struct RemoteCall {
    pub namespace: String,
    pub method: String,
    pub args: Map<String, Value>,
}

/// Split `<namespace>/<method>` and require a payload of exactly `{ args: {...} }`.
pub fn parse_remote_call(
    endpoint: &str,
    payload: &Value,
    peer: &PeerScope,
) -> Result<RemoteCall, RemoteError> {
    assert_peer_live(peer, endpoint)?;
    let mut segments = endpoint.split('/');
    let (Some(namespace), Some(method), None) = (segments.next(), segments.next(), segments.next())
    else {
        return Err(RemoteError::internal(format!(
            "invalid Remote endpoint {}",
            to_js_json(&Value::from(endpoint))
        )));
    };
    if namespace.is_empty() || method.is_empty() {
        return Err(RemoteError::internal(format!(
            "invalid Remote endpoint {}",
            to_js_json(&Value::from(endpoint))
        )));
    }
    let args = payload
        .as_object()
        .filter(|fields| fields.len() == 1)
        .and_then(|fields| fields.get("args"))
        .and_then(Value::as_object)
        .ok_or_else(|| {
            RemoteError::internal("Remote payload must contain exactly one plain-object args field")
        })?;
    Ok(RemoteCall {
        namespace: namespace.to_owned(),
        method: method.to_owned(),
        args: args.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::admission::Interactions;

    #[test]
    fn paths_and_channels() {
        assert_eq!(
            endpoint_from_path(API_PATH, "/api/session/get"),
            Some("session/get")
        );
        assert_eq!(
            endpoint_from_path(API_PATH, "/api/$events/result"),
            Some("$events/result")
        );
        assert_eq!(endpoint_from_path(API_PATH, "/api/a/../b"), None);
        assert_eq!(endpoint_from_path(API_PATH, "/apix/a"), None);
        assert!(is_valid_channel("/sdk"));
        assert!(!is_valid_channel("/api"));
        assert_eq!(
            check_unary_http(
                API_PATH,
                "POST",
                "/api/a/b",
                Some("Application/JSON; charset=utf-8")
            ),
            Ok("a/b")
        );
        assert_eq!(
            check_unary_http(API_PATH, "GET", "/api/a/b", None),
            Err(UnaryHttpRejection::NotFound)
        );
    }

    #[test]
    fn invalid_envelopes_match_zod_issues() {
        let response =
            parse_client_request(&json!({"type": "x", "rpcId": "r1", "method": 2}), "a/b")
                .unwrap_err();
        let ServerResponseBody::Json(text) = response.encode() else {
            panic!()
        };
        assert_eq!(
            text,
            r#"{"type":"server-response","rpcId":"r1","result":{"ok":false,"error":{"code":"gateway/bad-request","message":"invalid client-request message","details":{"issues":[{"code":"invalid_value","values":["client-request"],"path":["type"],"message":"Invalid input: expected \"client-request\""},{"expected":"string","code":"invalid_type","path":["method"],"message":"Invalid input: expected string, received number"},{"code":"invalid_type","expected":"nonoptional","path":["payload"],"message":"Invalid input: expected nonoptional, received undefined"}]}}}}"#
        );
        let response = parse_client_request(&json!([]), "a/b").unwrap_err();
        assert_eq!(response.rpc_id, RpcId::invalid_request());
        let mismatch = parse_client_request(
            &json!({"type": "client-request", "rpcId": "r", "method": "a/c", "payload": null, "extra": 1}),
            "a/b",
        )
        .unwrap_err();
        let RpcResult::Err(failure) = mismatch.result else {
            panic!()
        };
        assert_eq!(
            failure.message,
            "method \"a/c\" does not match endpoint \"a/b\""
        );
    }

    #[test]
    fn responses_frame_values_and_attachments() {
        let ok = ServerResponse {
            rpc_id: RpcId::new_unchecked("r"),
            result: RpcResult::Ok {
                value: None,
                attachments: vec![],
            },
        };
        assert_eq!(
            ok.encode(),
            ServerResponseBody::Json(
                r#"{"type":"server-response","rpcId":"r","result":{"ok":true}}"#.into()
            )
        );
        let multi = ServerResponse {
            rpc_id: RpcId::new_unchecked("r"),
            result: RpcResult::Ok {
                value: Some(json!({"image": null})),
                attachments: vec![RpcAttachment {
                    path: vec![PathSegment::Key("image".into())],
                    bytes: Bytes::from_static(b"\x89PNG"),
                }],
            },
        };
        let ServerResponseBody::Multipart { parts, metadata } = multi.encode() else {
            panic!()
        };
        assert_eq!(parts[0].0, "bytes-0");
        assert_eq!(
            metadata,
            r#"{"type":"server-response","rpcId":"r","result":{"ok":true,"value":{"image":null}},"attachments":[{"path":["image"],"codec":"bytes","part":"bytes-0"}]}"#
        );
    }

    #[test]
    fn remote_call_payloads() {
        let peer = PeerScope::owner(Interactions::Answer);
        let call = parse_remote_call("session/get", &json!({"args": {"id": "s"}}), &peer).unwrap();
        assert_eq!(
            (call.namespace.as_str(), call.method.as_str()),
            ("session", "get")
        );
        assert!(parse_remote_call("session", &json!({"args": {}}), &peer).is_err());
        assert!(parse_remote_call("a/b", &json!({"args": {}, "x": 1}), &peer).is_err());
        peer.dispose();
        assert_eq!(
            parse_remote_call("a/b", &json!({"args": {}}), &peer)
                .unwrap_err()
                .code,
            "gateway/peer-disposed"
        );
    }
}
