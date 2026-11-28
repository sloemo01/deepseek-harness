//! Newline-delimited JSON control framing for the private process channel.
//!
//! The TypeScript runtime uses birpc. Rust keeps the same externally visible
//! frame constraints: one JSON object per line, a leading `{` version fence,
//! bounded incomplete input, bounded queued output, and Error objects reduced
//! to their diagnostic message on the wire.

use serde_json::Value;
use std::collections::VecDeque;

/// Why a control channel failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RpcFailureKind {
    Io,
    Closed,
    Protocol,
}

/// Framing failure with the exact classification owners use for cleanup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RpcFailure {
    pub kind: RpcFailureKind,
    pub message: String,
}

impl RpcFailure {
    fn protocol(message: impl Into<String>) -> Self {
        Self {
            kind: RpcFailureKind::Protocol,
            message: message.into(),
        }
    }
}

/// Incremental newline frame decoder. It retains partial UTF-8 bytes until a
/// newline arrives and enforces the same maximum against the complete current
/// message, including its not-yet-terminated prefix.
pub struct RpcFrameDecoder {
    max_message_bytes: usize,
    pending: Vec<u8>,
    frames: VecDeque<String>,
}

impl RpcFrameDecoder {
    pub fn new(max_message_bytes: usize) -> Result<Self, RpcFailure> {
        if max_message_bytes == 0 {
            return Err(RpcFailure::protocol("invalid control message limit"));
        }
        Ok(Self {
            max_message_bytes,
            pending: Vec::new(),
            frames: VecDeque::new(),
        })
    }

    /// Consume one input chunk, returning every complete frame now available.
    pub fn push(&mut self, chunk: &[u8]) -> Result<Vec<String>, RpcFailure> {
        if self.pending.is_empty() && !chunk.is_empty() && chunk[0] != b'{' {
            return Err(RpcFailure::protocol(
                "control message is not a JSON object; the Node bootstrap may be from another release",
            ));
        }
        let mut start = 0usize;
        for (index, byte) in chunk.iter().enumerate() {
            if *byte != b'\n' {
                continue;
            }
            if self.pending.is_empty() && start < index && chunk[start] != b'{' {
                return Err(RpcFailure::protocol(
                    "control message is not a JSON object; the Node bootstrap may be from another release",
                ));
            }
            self.pending.extend_from_slice(&chunk[start..index]);
            if self.pending.len() > self.max_message_bytes {
                return Err(RpcFailure::protocol(format!(
                    "RPC message exceeds {} bytes",
                    self.max_message_bytes
                )));
            }
            let line = String::from_utf8(std::mem::take(&mut self.pending)).map_err(|_| {
                RpcFailure::protocol("RPC message is not valid UTF-8")
            })?;
            self.frames.push_back(line);
            start = index + 1;
        }
        if self.pending.is_empty() && start < chunk.len() && chunk[start] != b'{' {
            return Err(RpcFailure::protocol(
                "control message is not a JSON object; the Node bootstrap may be from another release",
            ));
        }
        self.pending.extend_from_slice(&chunk[start..]);
        if self.pending.len() > self.max_message_bytes {
            return Err(RpcFailure::protocol(format!(
                "RPC message exceeds {} bytes",
                self.max_message_bytes
            )));
        }
        Ok(self.frames.drain(..).collect())
    }

    /// Classify channel end. A clean channel must end exactly after a newline.
    pub fn finish(&self) -> Result<(), RpcFailure> {
        if self.pending.is_empty() {
            Err(RpcFailure {
                kind: RpcFailureKind::Closed,
                message: "control channel ended before the program settled".into(),
            })
        } else {
            Err(RpcFailure::protocol("incomplete RPC message"))
        }
    }
}

/// Serialize one birpc-shaped message line. If the object carries an `e`
/// error field, every non-message detail is deliberately dropped because
/// Error properties do not survive JSON and may contain non-serializable or
/// sensitive objects.
pub fn serialize_rpc_message(message: &Value) -> Result<String, RpcFailure> {
    let mut message = message.clone();
    if let Some(object) = message.as_object_mut()
        && let Some(error) = object.get("e").cloned()
    {
        let diagnostic = error
            .get("message")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| match error {
                Value::String(text) => text,
                other => other.to_string(),
            });
        object.insert("e".into(), serde_json::json!({ "message": diagnostic }));
    }
    let mut line = serde_json::to_string(&message)
        .map_err(|error| RpcFailure::protocol(error.to_string()))?;
    line.push('\n');
    Ok(line)
}

/// Whether appending `line` stays inside the queued-output budget. The caller
/// owns the actual stream and treats `false` as a protocol failure.
pub fn queued_output_within(queued_bytes: usize, line: &str, max_message_bytes: usize) -> bool {
    queued_bytes.saturating_add(line.len()) <= max_message_bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn decoder_accepts_split_lines_and_enforces_leading_object_fence() {
        let mut decoder = RpcFrameDecoder::new(128).unwrap();
        assert!(decoder.push(b"{\"m\":1").unwrap().is_empty());
        assert_eq!(decoder.push(b"}\n{\"m\":2}\n").unwrap().len(), 2);
        assert!(RpcFrameDecoder::new(128).unwrap().push(b"1{}").is_err());
        let mut decoder = RpcFrameDecoder::new(128).unwrap();
        assert!(decoder.push(b"{}\n1{}\n").is_err());
    }

    #[test]
    fn error_field_is_reduced_to_message() {
        let line = serialize_rpc_message(&json!({"m":"run","e":{"message":"boom","secret":1}})).unwrap();
        assert_eq!(line, "{\"m\":\"run\",\"e\":{\"message\":\"boom\"}}\n");
    }
}
