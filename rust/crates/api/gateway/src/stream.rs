//! `/api/remote.mux` logical-stream frames and carrier invariants.

use serde_json::{Map, Value};
use std::collections::VecDeque;
use std::sync::Mutex;
use tokio::sync::Notify;

use crate::error::{GatewayErrorCode, RemoteError, RemoteFailure};
use crate::ids::StreamId;
use crate::json::{
    exact_keys, is_remote_json_value, to_js_json, utf16_len, write_js_json, write_js_string,
};

/// Exact WebSocket route carrying every Typert Remote stream.
pub const REMOTE_STREAM_MUX_PATH: &str = "/api/remote.mux";
/// Missed Pongs after which a socket is terminated.
pub const MAX_MISSED_HEARTBEATS: u32 = 2;
/// Downlink text of at least this many UTF-16 units is deflated when compression is on.
pub const COMPRESSION_THRESHOLD_UTF16: usize = 1024;

/// WebSocket close codes and reasons the Host uses.
pub mod close {
    pub const BINARY_FRAME: (u16, &str) = (1003, "text messages required");
    pub const INVALID_REQUEST: (u16, &str) = (1008, "invalid Remote stream request");
    pub const FAILURE_UNDELIVERABLE: (u16, &str) =
        (1011, "Remote stream failure could not be delivered");
    pub const PEER_LEFT: (u16, &str) = (1001, "peer left");
}

/// Browser-to-Host frame: open, one uplink item, uplink half-close, or cancel.
#[derive(Clone, Debug, PartialEq)]
pub enum RemoteStreamClientMessage {
    Open {
        stream_id: StreamId,
        endpoint: String,
        payload: Value,
    },
    /// `value: None` is an `item` frame without `value` (a top-level `undefined`).
    Item {
        stream_id: StreamId,
        value: Option<Value>,
    },
    End {
        stream_id: StreamId,
    },
    Cancel {
        stream_id: StreamId,
    },
}

/// Host-to-browser frame.
#[derive(Clone, Debug, PartialEq)]
pub enum RemoteStreamServerMessage {
    Item {
        stream_id: StreamId,
        value: Option<Value>,
    },
    Error {
        stream_id: StreamId,
        error: RemoteFailure,
    },
    End {
        stream_id: StreamId,
    },
}

/// Why a frame was refused; the Host closes with [`close::INVALID_REQUEST`].
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FrameError {
    #[error("api gateway: Remote stream message is not JSON")]
    NotJson,
    #[error("api gateway: Remote stream message must be an object")]
    NotObject,
    #[error("api gateway: invalid Remote stream client message")]
    InvalidClient,
    #[error("api gateway: invalid Remote stream server message")]
    InvalidServer,
}

fn decode(text: &str) -> Result<Map<String, Value>, FrameError> {
    match serde_json::from_str::<Value>(text).map_err(|_| FrameError::NotJson)? {
        Value::Object(fields) => Ok(fields),
        _ => Err(FrameError::NotObject),
    }
}

fn stream_id(fields: &Map<String, Value>) -> Option<StreamId> {
    fields.get("streamId")?.as_str().and_then(StreamId::parse)
}

impl RemoteStreamClientMessage {
    /// Parse one text frame with exact-key validation.
    pub fn parse(text: &str) -> Result<Self, FrameError> {
        let fields = decode(text)?;
        let invalid = FrameError::InvalidClient;
        let id = stream_id(&fields).ok_or(invalid.clone())?;
        match fields.get("type").and_then(Value::as_str) {
            Some("cancel") if exact_keys(&fields, &["type", "streamId"]) => {
                Ok(Self::Cancel { stream_id: id })
            }
            Some("end") if exact_keys(&fields, &["type", "streamId"]) => {
                Ok(Self::End { stream_id: id })
            }
            Some("item") if exact_keys(&fields, &["type", "streamId"]) => Ok(Self::Item {
                stream_id: id,
                value: None,
            }),
            Some("item") if exact_keys(&fields, &["type", "streamId", "value"]) => {
                let value = fields["value"].clone();
                is_remote_json_value(&value)
                    .then_some(Self::Item {
                        stream_id: id,
                        value: Some(value),
                    })
                    .ok_or(invalid)
            }
            Some("open") if exact_keys(&fields, &["type", "streamId", "endpoint", "payload"]) => {
                match fields["endpoint"].as_str() {
                    Some(endpoint) if !endpoint.is_empty() => Ok(Self::Open {
                        stream_id: id,
                        endpoint: endpoint.to_owned(),
                        payload: fields["payload"].clone(),
                    }),
                    _ => Err(invalid),
                }
            }
            _ => Err(invalid),
        }
    }

    pub fn stream_id(&self) -> &StreamId {
        match self {
            Self::Open { stream_id, .. }
            | Self::Item { stream_id, .. }
            | Self::End { stream_id }
            | Self::Cancel { stream_id } => stream_id,
        }
    }

    /// Text in the TypeScript client's field order.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        match self {
            Self::Open {
                stream_id,
                endpoint,
                payload,
            } => {
                head(&mut out, "open", stream_id);
                out.push_str(",\"endpoint\":");
                write_js_string(endpoint, &mut out);
                out.push_str(",\"payload\":");
                write_js_json(payload, &mut out);
            }
            Self::Item { stream_id, value } => item(&mut out, stream_id, value.as_ref()),
            Self::End { stream_id } => head(&mut out, "end", stream_id),
            Self::Cancel { stream_id } => head(&mut out, "cancel", stream_id),
        }
        out.push('}');
        out
    }
}

impl RemoteStreamServerMessage {
    /// Parse one Host frame (native client side) with exact-key validation.
    pub fn parse(text: &str) -> Result<Self, FrameError> {
        let fields = decode(text)?;
        let invalid = FrameError::InvalidServer;
        let id = stream_id(&fields).ok_or(invalid.clone())?;
        match fields.get("type").and_then(Value::as_str) {
            Some("item") if exact_keys(&fields, &["type", "streamId"]) => Ok(Self::Item {
                stream_id: id,
                value: None,
            }),
            Some("item") if exact_keys(&fields, &["type", "streamId", "value"]) => Ok(Self::Item {
                stream_id: id,
                value: Some(fields["value"].clone()),
            }),
            Some("end") if exact_keys(&fields, &["type", "streamId"]) => {
                Ok(Self::End { stream_id: id })
            }
            Some("error") if exact_keys(&fields, &["type", "streamId", "error"]) => {
                let error = RemoteFailure::parse_strict(&fields["error"]).ok_or(invalid)?;
                Ok(Self::Error {
                    stream_id: id,
                    error,
                })
            }
            _ => Err(invalid),
        }
    }

    /// Text in the TypeScript server's field order.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        match self {
            Self::Item { stream_id, value } => item(&mut out, stream_id, value.as_ref()),
            Self::Error { stream_id, error } => {
                head(&mut out, "error", stream_id);
                out.push_str(",\"error\":");
                write_js_json(&error.to_value(), &mut out);
            }
            Self::End { stream_id } => head(&mut out, "end", stream_id),
        }
        out.push('}');
        out
    }
}

fn head(out: &mut String, kind: &str, stream_id: &StreamId) {
    out.push_str("{\"type\":");
    write_js_string(kind, out);
    out.push_str(",\"streamId\":");
    write_js_string(stream_id.as_str(), out);
}

fn item(out: &mut String, stream_id: &StreamId, value: Option<&Value>) {
    head(out, "item", stream_id);
    if let Some(value) = value {
        out.push_str(",\"value\":");
        write_js_json(value, out);
    }
}

/// Whether a downlink frame is deflated.
pub fn should_compress(compression: bool, text: &str) -> bool {
    compression && utf16_len(text) >= COMPRESSION_THRESHOLD_UTF16
}

/// Carrier frame capacity of one logical stream, exposed to the invoked method.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemoteUplinkWindow {
    /// Maximum complete encoded frame bytes waiting for the Host consumer.
    pub max_bytes: u64,
    /// UTF-8 envelope bytes added to a compact JSON item with a present value.
    pub frame_overhead_bytes: u64,
}

impl RemoteUplinkWindow {
    pub fn for_stream(max_bytes: u64, stream_id: &StreamId) -> Self {
        let frame = RemoteStreamClientMessage::Item {
            stream_id: stream_id.clone(),
            value: Some(Value::Null),
        };
        Self {
            max_bytes,
            frame_overhead_bytes: (frame.to_text().len() - "null".len()) as u64,
        }
    }
}

#[derive(Debug, Default)]
struct InboxState {
    queue: VecDeque<(Option<Value>, u64)>,
    bytes: u64,
    ended: bool,
    closed: bool,
    failure: Option<RemoteError>,
}

/// Bounded single-consumer uplink queue of one logical stream. Overflow and an
/// item after `end` fail it with the Remote failure the connection uses to
/// fail the stream; frames after failure or close are dropped.
#[derive(Debug)]
pub struct UplinkInbox {
    max_bytes: u64,
    endpoint: String,
    state: Mutex<InboxState>,
    wake: Notify,
}

impl UplinkInbox {
    pub fn new(max_bytes: u64, endpoint: impl Into<String>) -> Self {
        Self {
            max_bytes,
            endpoint: endpoint.into(),
            state: Mutex::default(),
            wake: Notify::new(),
        }
    }

    /// Queue one item measured by its complete UTF-8 frame bytes; returns the violation that must fail the stream.
    pub fn push(&self, value: Option<Value>, frame_bytes: u64) -> Option<RemoteError> {
        let mut state = self.state.lock().expect("inbox lock");
        if state.failure.is_some() || state.closed {
            return None;
        }
        let violation = if state.ended {
            RemoteError::carrier(
                GatewayErrorCode::Protocol,
                &self.endpoint,
                "api gateway: Remote stream uplink item after end",
            )
        } else if state.bytes + frame_bytes > self.max_bytes {
            RemoteError::carrier(
                GatewayErrorCode::UplinkOverflow,
                &self.endpoint,
                format!(
                    "api gateway: Remote stream uplink exceeded {} buffered bytes",
                    self.max_bytes
                ),
            )
        } else {
            state.queue.push_back((value, frame_bytes));
            state.bytes += frame_bytes;
            drop(state);
            self.wake.notify_one();
            return None;
        };
        state.failure = Some(violation.clone());
        state.queue.clear();
        state.bytes = 0;
        drop(state);
        self.wake.notify_one();
        Some(violation)
    }

    /// Client half-close; idempotent.
    pub fn end(&self) {
        self.state.lock().expect("inbox lock").ended = true;
        self.wake.notify_one();
    }

    /// Fail the consumer's next read; idempotent, drops buffered items.
    pub fn fail(&self, error: RemoteError) {
        let mut state = self.state.lock().expect("inbox lock");
        if state.failure.is_none() {
            state.failure = Some(error);
            state.queue.clear();
            state.bytes = 0;
        }
        drop(state);
        self.wake.notify_one();
    }

    /// Consumer finished: later frames are dropped.
    pub fn close(&self) {
        let mut state = self.state.lock().expect("inbox lock");
        state.closed = true;
        state.queue.clear();
        state.bytes = 0;
    }

    /// Next item: `Ok(Some(item))`, `Ok(None)` after half-close, or the stream failure.
    pub async fn next(&self) -> Result<Option<Option<Value>>, RemoteError> {
        loop {
            let notified = self.wake.notified();
            {
                let mut state = self.state.lock().expect("inbox lock");
                if let Some(failure) = &state.failure {
                    return Err(failure.clone());
                }
                if let Some((value, bytes)) = state.queue.pop_front() {
                    state.bytes -= bytes;
                    return Ok(Some(value));
                }
                if state.ended || state.closed {
                    return Ok(None);
                }
            }
            notified.await;
        }
    }

    /// Buffered frame bytes.
    pub fn buffered_bytes(&self) -> u64 {
        self.state.lock().expect("inbox lock").bytes
    }
}

/// Debug text for a frame value, as logs print it.
pub fn describe(value: &Value) -> String {
    to_js_json(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn client_frames_require_exact_keys() {
        let open = RemoteStreamClientMessage::parse(
            r#"{"type":"open","streamId":"s1","endpoint":"$events","payload":{"args":{}}}"#,
        )
        .unwrap();
        assert_eq!(
            open.to_text(),
            r#"{"type":"open","streamId":"s1","endpoint":"$events","payload":{"args":{}}}"#
        );
        assert_eq!(
            RemoteStreamClientMessage::parse(r#"{"type":"item","streamId":"s1"}"#).unwrap(),
            RemoteStreamClientMessage::Item {
                stream_id: StreamId::new_unchecked("s1"),
                value: None
            }
        );
        for bad in [
            r#"{"type":"end","streamId":"s1","x":1}"#,
            r#"{"type":"end","streamId":""}"#,
            r#"{"type":"open","streamId":"s","endpoint":"","payload":1}"#,
            r#"{"type":"item","streamId":"s","value":-0.0}"#,
            r#"{"type":"bogus","streamId":"s"}"#,
        ] {
            assert_eq!(
                RemoteStreamClientMessage::parse(bad),
                Err(FrameError::InvalidClient),
                "{bad}"
            );
        }
        assert_eq!(
            RemoteStreamClientMessage::parse("[]"),
            Err(FrameError::NotObject)
        );
        assert_eq!(
            RemoteStreamClientMessage::parse("{"),
            Err(FrameError::NotJson)
        );
    }

    #[test]
    fn server_frames_round_trip() {
        let error = RemoteStreamServerMessage::Error {
            stream_id: StreamId::new_unchecked("s"),
            error: RemoteError::cancelled("a/b").to_failure(),
        };
        let text = error.to_text();
        assert_eq!(
            text,
            r#"{"type":"error","streamId":"s","error":{"code":"gateway/cancelled","message":"Remote invocation \"a/b\" was aborted","details":{}}}"#
        );
        assert_eq!(RemoteStreamServerMessage::parse(&text).unwrap(), error);
        let item = RemoteStreamServerMessage::Item {
            stream_id: StreamId::new_unchecked("s"),
            value: Some(json!({"n": 1.0})),
        };
        assert_eq!(
            item.to_text(),
            r#"{"type":"item","streamId":"s","value":{"n":1}}"#
        );
    }

    #[test]
    fn window_overhead_matches_typescript() {
        let window = RemoteUplinkWindow::for_stream(262_144, &StreamId::new_unchecked("7"));
        assert_eq!(
            window.frame_overhead_bytes,
            r#"{"type":"item","streamId":"7","value":}"#.len() as u64
        );
    }

    #[tokio::test]
    async fn inbox_bounds_and_violations() {
        let inbox = UplinkInbox::new(10, "a/b");
        assert!(inbox.push(Some(json!(1)), 6).is_none());
        let overflow = inbox.push(Some(json!(2)), 6).unwrap();
        assert_eq!(overflow.code, "gateway/uplink-overflow");
        assert_eq!(
            overflow.message,
            "api gateway: Remote stream uplink exceeded 10 buffered bytes"
        );
        assert_eq!(
            inbox.next().await.unwrap_err().code,
            "gateway/uplink-overflow"
        );

        let inbox = UplinkInbox::new(10, "a/b");
        inbox.push(None, 3);
        inbox.end();
        assert_eq!(
            inbox.push(Some(json!(1)), 1).unwrap().code,
            "gateway/protocol"
        );

        let inbox = UplinkInbox::new(10, "a/b");
        inbox.push(Some(json!("x")), 3);
        inbox.end();
        assert_eq!(inbox.next().await.unwrap(), Some(Some(json!("x"))));
        assert_eq!(inbox.next().await.unwrap(), None);
    }
}
