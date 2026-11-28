//! Viewer read channel: one request the Relay forwards unread and the owner's answer to it.
//!
//! The viewer page speaks this channel instead of the owner's HTTP API, so the Relay stays
//! ignorant of DSH endpoints and payloads. Both halves of the package use these types; the Relay
//! only moves the encoded values.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// Page global the Relay's carrier installs on a viewer page.
pub const LIVESHARE_VIEWER_GLOBAL: &str = "__DSH_LIVESHARE_VIEWER__";

/// One unary Host RPC the viewer asks the owner to perform.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewerCallRequest {
    pub path: String,
    pub body: Value,
}

/// Open one Host stream the viewer consumes through repeated polls.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewerStreamOpenRequest {
    pub id: u64,
    pub endpoint: String,
    pub payload: Value,
}

/// One poll for the next value of an open stream.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewerStreamNextRequest {
    pub id: u64,
}

/// Release one open stream when its consumer stops.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewerStreamCancelRequest {
    pub id: u64,
}

/// Read one resource of the owner's served page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewerAssetRequest {
    pub path: String,
}

/// Every request the viewer sends through the Relay to its owner.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case")]
pub enum ViewerRequest {
    Call {
        path: String,
        body: Value,
    },
    StreamOpen {
        id: u64,
        endpoint: String,
        payload: Value,
    },
    StreamNext {
        id: u64,
    },
    StreamCancel {
        id: u64,
    },
    Asset {
        path: String,
    },
}

/// Owner answer body for one asset request with status 200.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewerAssetBody {
    pub content_type: String,
    /// Resource bytes, base64-encoded so the answer stays JSON on every hop.
    pub base64: String,
}

/// One value of an open stream, or its end. This is a JSON-shaped struct rather than a Rust-only
/// enum because the carrier may legitimately combine implementation-specific fields on one frame.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ViewerStreamValue {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub values: Option<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<ViewerStreamFailure>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewerStreamFailure {
    pub code: String,
    pub message: String,
    pub details: Map<String, Value>,
}

/// Owner answer for one viewer request; the Relay writes status and body back unchanged.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewerAnswer {
    pub status: u16,
    pub body: Value,
}

impl ViewerAnswer {
    pub fn new(status: u16, body: Value) -> Self {
        Self { status, body }
    }
}

/// Refusal code for an endpoint a share reader may not call.
pub const VIEWER_READ_ONLY_CODE: &str = "liveshare/read-only";

/// Build the owner's refusal answer for one request the reader handler refuses itself.
pub fn viewer_read_only_answer(endpoint: &str) -> ViewerAnswer {
    ViewerAnswer {
        status: 403,
        body: json!({
            "ok": false,
            "error": {
                "code": VIEWER_READ_ONLY_CODE,
                "message": format!("liveshare: {endpoint} is not readable through a share"),
                "details": {},
            },
        }),
    }
}

/// Validate one decoded viewer request.
pub fn parse_viewer_request(value: &Value) -> Option<ViewerRequest> {
    let object = value.as_object()?;
    match object.get("op").and_then(Value::as_str) {
        Some("call") => {
            let path = object.get("path").and_then(Value::as_str)?;
            let body = object.get("body")?;
            (path.starts_with('/')).then(|| ViewerRequest::Call {
                path: path.to_owned(),
                body: body.clone(),
            })
        }
        Some("stream-open") => {
            let id = stream_id(object.get("id")?)?;
            let endpoint = object
                .get("endpoint")
                .and_then(Value::as_str)
                .filter(|endpoint| !endpoint.is_empty())?;
            let payload = object.get("payload")?;
            Some(ViewerRequest::StreamOpen {
                id,
                endpoint: endpoint.to_owned(),
                payload: payload.clone(),
            })
        }
        Some("stream-next") => {
            stream_id(object.get("id")?).map(|id| ViewerRequest::StreamNext { id })
        }
        Some("stream-cancel") => {
            stream_id(object.get("id")?).map(|id| ViewerRequest::StreamCancel { id })
        }
        Some("asset") => {
            object
                .get("path")
                .and_then(Value::as_str)
                .map(|path| ViewerRequest::Asset {
                    path: path.to_owned(),
                })
        }
        _ => None,
    }
}

/// Positive safe-integer stream id. JSON cannot represent `undefined`, so an absent input is
/// simply `None` here as in TypeScript.
pub fn stream_id(value: &Value) -> Option<u64> {
    let id = value.as_u64()?;
    (id > 0 && id <= 9_007_199_254_740_991).then_some(id)
}

/// Read the request object one envelope addresses.
///
/// The client writes the same request in two shapes — a unary envelope carrying `payload`, or a
/// stream payload whose `args.request` holds it. Both faces of the channel use this unwrapping so
/// they cannot drift.
pub fn viewer_request_target(envelope: &Value) -> Option<&Map<String, Value>> {
    let outer = envelope.as_object()?;
    let payload = outer
        .get("payload")
        .and_then(Value::as_object)
        .unwrap_or(outer);
    if let Some(request) = payload
        .get("args")
        .and_then(Value::as_object)
        .and_then(|args| args.get("request"))
        .and_then(Value::as_object)
    {
        return Some(request);
    }
    Some(payload)
}

/// JavaScript record test: an object that is neither null nor an array.
pub fn is_record(value: &Value) -> bool {
    value.as_object().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_exact_wire_shapes() {
        assert_eq!(
            parse_viewer_request(
                &json!({"op":"call","path":"/api/session/list","body":{"args":{}}})
            ),
            Some(ViewerRequest::Call {
                path: "/api/session/list".into(),
                body: json!({"args":{}}),
            })
        );
        assert_eq!(
            parse_viewer_request(
                &json!({"op":"stream-open","id":4,"endpoint":"session/events","payload":null})
            ),
            Some(ViewerRequest::StreamOpen {
                id: 4,
                endpoint: "session/events".into(),
                payload: Value::Null,
            })
        );
        assert!(parse_viewer_request(&json!({"op":"stream-next","id":0})).is_none());
        assert!(parse_viewer_request(&json!({"op":"stream-cancel","id":1.5})).is_none());
        assert_eq!(
            parse_viewer_request(&json!({"op":"asset","path":""})),
            Some(ViewerRequest::Asset {
                path: String::new()
            })
        );
    }

    #[test]
    fn target_unwraps_stream_args_and_falls_back_to_payload() {
        let envelope = json!({"payload":{"args":{"request":{"sessionId":"source"}}}});
        assert_eq!(
            viewer_request_target(&envelope).unwrap().get("sessionId"),
            Some(&json!("source"))
        );
        let scalar_request = json!({"payload":{"args":{"request":"session/events"}}});
        assert_eq!(
            viewer_request_target(&scalar_request).unwrap().get("args"),
            Some(&json!({"request":"session/events"}))
        );
    }

    #[test]
    fn read_only_answer_is_connection_failure_shaped() {
        let answer = viewer_read_only_answer("session/list");
        assert_eq!(answer.status, 403);
        assert_eq!(answer.body["ok"], false);
        assert_eq!(answer.body["error"]["code"], VIEWER_READ_ONLY_CODE);
        assert_eq!(
            answer.body["error"]["message"],
            "liveshare: session/list is not readable through a share"
        );
    }
}
