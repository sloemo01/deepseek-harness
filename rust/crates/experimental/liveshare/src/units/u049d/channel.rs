//! Opaque viewer read channel carried by the Relay.

use serde_json::{Value, json};

use super::util::{
    STREAM_BATCH_MAX, STREAM_BATCH_WINDOW_MS, STREAM_POLL_HOLD_MS, STREAM_POLL_SLACK_MS,
    VIEWER_READ_TIMEOUT_MS,
};

/// Every request the viewer sends through the Relay to its owner.
#[derive(Clone, Debug, PartialEq)]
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

/// One value of an open stream, or its end.
#[derive(Clone, Debug, PartialEq)]
pub enum ViewerStreamValue {
    Values(Vec<Value>),
    Value(Value),
    End,
    Pending,
    Failure {
        code: String,
        message: String,
        details: serde_json::Map<String, Value>,
    },
}

impl ViewerStreamValue {
    pub fn to_json(&self) -> Value {
        match self {
            Self::Values(values) => json!({"values": values}),
            Self::Value(value) => json!({"value": value}),
            Self::End => json!({"end": true}),
            Self::Pending => json!({"pending": true}),
            Self::Failure {
                code,
                message,
                details,
            } => json!({
                "failure": {"code": code, "message": message, "details": details}
            }),
        }
    }
}

/// Refusal code for an endpoint a share reader may not call.
pub const VIEWER_READ_ONLY_CODE: &str = "liveshare/read-only";

/// Owner answer for one viewer request; status and body are written back unchanged.
pub fn viewer_answer(status: u16, body: Value) -> crate::units::u049a::ViewerAnswer {
    crate::units::u049a::ViewerAnswer { status, body }
}

/// Build the owner's refusal answer for one request the reader handler refuses itself.
pub fn viewer_read_only_answer(endpoint: &str) -> crate::units::u049a::ViewerAnswer {
    viewer_answer(
        403,
        json!({
            "ok": false,
            "error": {
                "code": VIEWER_READ_ONLY_CODE,
                "message": format!("liveshare: {endpoint} is not readable through a share"),
                "details": {},
            }
        }),
    )
}

fn positive_stream_id(value: Option<&Value>) -> Option<u64> {
    let id = value?.as_u64()?;
    (id > 0 && id <= 9_007_199_254_740_991).then_some(id)
}

/// Validate one decoded viewer request. Malformed values never become partial requests.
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
            let id = positive_stream_id(object.get("id"))?;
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
            positive_stream_id(object.get("id")).map(|id| ViewerRequest::StreamNext { id })
        }
        Some("stream-cancel") => {
            positive_stream_id(object.get("id")).map(|id| ViewerRequest::StreamCancel { id })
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

/// Read the request object one unary or stream envelope addresses. Both client envelope
/// shapes unwrap to the innermost `args.request` or payload record.
pub fn viewer_request_target(envelope: &Value) -> Option<&serde_json::Map<String, Value>> {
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

/// Batch stream values exactly as the carrier-facing owner gateway does: one or more values
/// use `values`, preserving order. An empty batch cannot be emitted.
pub fn stream_values_json(values: Vec<Value>) -> Option<Value> {
    (!values.is_empty()).then(|| json!({"values": values}))
}

/// Whether a poll can continue waiting without exceeding the viewer's carrier timeout.
pub fn poll_wait_ms(request_started_ms: i64, now_ms: i64) -> u64 {
    let elapsed = now_ms.saturating_sub(request_started_ms).max(0) as u64;
    let remaining = VIEWER_READ_TIMEOUT_MS.saturating_sub(elapsed);
    remaining
        .min(STREAM_POLL_HOLD_MS)
        .saturating_sub(STREAM_POLL_SLACK_MS)
}

/// Batch collection state for one upstream burst.
#[derive(Clone, Debug, Default)]
pub struct StreamBatch {
    pub values: Vec<Value>,
    pub window_ms: u64,
    pub max: usize,
}

impl StreamBatch {
    pub fn new() -> Self {
        Self {
            values: Vec::new(),
            window_ms: STREAM_BATCH_WINDOW_MS,
            max: STREAM_BATCH_MAX,
        }
    }

    /// Add one value; when the batch reaches `STREAM_BATCH_MAX` it must flush immediately.
    pub fn push(&mut self, value: Value) -> bool {
        if self.values.len() >= self.max {
            return false;
        }
        self.values.push(value);
        self.values.len() >= self.max
    }

    pub fn take(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.values)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_every_wire_shape_and_rejects_partial_requests() {
        assert_eq!(
            parse_viewer_request(&json!({"op":"stream-next","id":1})),
            Some(ViewerRequest::StreamNext { id: 1 })
        );
        assert_eq!(
            parse_viewer_request(&json!({"op":"stream-cancel","id":0})),
            None
        );
        assert_eq!(
            parse_viewer_request(&json!({"op":"call","path":"relative","body":{}})),
            None
        );
        assert_eq!(
            parse_viewer_request(&json!({"op":"asset","path":""})),
            Some(ViewerRequest::Asset {
                path: String::new()
            })
        );
    }

    #[test]
    fn request_target_unwraps_stream_args() {
        let envelope = json!({"payload":{"args":{"request":{"sessionId":"s"}}}});
        let target = viewer_request_target(&envelope).unwrap();
        assert_eq!(target.get("sessionId").unwrap(), "s");
    }
}
