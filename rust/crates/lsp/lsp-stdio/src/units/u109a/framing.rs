use serde_json::Value;
use std::fmt;

const MAX_HEADER_BYTES: usize = 1 << 16;
const SEPARATOR: &[u8] = b"\r\n\r\n";

#[derive(Debug, PartialEq, Eq)]
pub struct FrameError {
    pub code: &'static str,
    pub message: String,
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for FrameError {}

impl FrameError {
    fn protocol(message: impl Into<String>) -> Self {
        Self {
            code: "LSP_PROTOCOL_ERROR",
            message: message.into(),
        }
    }
}

pub fn encode_message(message: &Value) -> Vec<u8> {
    let body = message.to_string();
    let mut bytes = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    bytes.extend_from_slice(body.as_bytes());
    bytes
}

enum Pending {
    Header(Vec<u8>),
    Body { length: usize, buffer: Vec<u8> },
    Failed,
}

pub struct FrameDecoder {
    pending: Pending,
    max_message_bytes: usize,
}

impl FrameDecoder {
    pub fn new(max_message_bytes: usize) -> Self {
        Self {
            pending: Pending::Header(Vec::new()),
            max_message_bytes,
        }
    }

    pub fn push(&mut self, mut chunk: &[u8]) -> Result<Vec<Value>, FrameError> {
        let mut output = Vec::new();
        let mut state = std::mem::replace(&mut self.pending, Pending::Failed);
        loop {
            match state {
                Pending::Header(ref mut header) => {
                    let mut boundary = None;
                    for (index, &byte) in chunk.iter().enumerate() {
                        header.push(byte);
                        if header.ends_with(SEPARATOR) {
                            boundary = Some(index + 1);
                            break;
                        }
                        if header.len() > MAX_HEADER_BYTES + SEPARATOR.len() - 1 {
                            return Err(FrameError::protocol(format!(
                                "LSP header exceeded {MAX_HEADER_BYTES} bytes without a terminator"
                            )));
                        }
                    }
                    let Some(boundary) = boundary else {
                        break;
                    };
                    let header_len = header.len() - SEPARATOR.len();
                    if header_len > MAX_HEADER_BYTES {
                        return Err(FrameError::protocol(format!(
                            "LSP header exceeded {MAX_HEADER_BYTES} bytes"
                        )));
                    }
                    let length = parse_content_length(&header[..header_len])?;
                    if length > self.max_message_bytes {
                        return Err(FrameError {
                            code: "LSP_MESSAGE_TOO_LARGE",
                            message: format!(
                                "LSP message length {length} exceeds the {}-byte limit",
                                self.max_message_bytes
                            ),
                        });
                    }
                    chunk = &chunk[boundary..];
                    state = Pending::Body {
                        length,
                        buffer: Vec::new(),
                    };
                }
                Pending::Body {
                    length,
                    ref mut buffer,
                } => {
                    let bytes = (length - buffer.len()).min(chunk.len());
                    buffer.extend_from_slice(&chunk[..bytes]);
                    chunk = &chunk[bytes..];
                    if buffer.len() < length {
                        break;
                    }
                    let value = serde_json::from_str(&String::from_utf8_lossy(buffer)).map_err(
                        |error| {
                            FrameError::protocol(format!(
                                "LSP message body was not valid JSON: {error}"
                            ))
                        },
                    )?;
                    output.push(value);
                    state = Pending::Header(Vec::new());
                    if chunk.is_empty() {
                        break;
                    }
                }
                Pending::Failed => {
                    return Err(FrameError::protocol(
                        "LSP decoder has already rejected the server stream",
                    ));
                }
            }
        }
        self.pending = state;
        Ok(output)
    }
}

fn parse_content_length(header: &[u8]) -> Result<usize, FrameError> {
    let text = header
        .iter()
        .map(|byte| (byte & 0x7f) as char)
        .collect::<String>();
    for line in text.split("\r\n") {
        if let Some((key, value)) = line.split_once(':')
            && key.trim().eq_ignore_ascii_case("content-length")
        {
            return value.trim().parse().map_err(|_| {
                FrameError::protocol(format!(
                    "invalid Content-Length header: {}",
                    Value::String(line.into())
                ))
            });
        }
    }
    Err(FrameError::protocol(format!(
        "LSP header block missing Content-Length: {}",
        Value::String(text)
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn decodes_split_multibyte_bodies_in_arrival_order() {
        let first = json!({"jsonrpc":"2.0","method":"hello","params":["é"]});
        let second = json!({"jsonrpc":"2.0","id":1,"result":null});
        let stream = [encode_message(&first), encode_message(&second)].concat();
        let mut decoder = FrameDecoder::new(1024);
        assert!(decoder.push(b"").unwrap().is_empty());
        let frames = stream
            .chunks(1)
            .flat_map(|chunk| decoder.push(chunk).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(frames, [first, second]);
    }

    #[test]
    fn rejects_invalid_and_oversized_frames_without_reusing_the_stream() {
        let mut decoder = FrameDecoder::new(1);
        assert_eq!(
            decoder.push(b"content-length: 2\r\n\r\n").unwrap_err().code,
            "LSP_MESSAGE_TOO_LARGE"
        );
        assert_eq!(decoder.push(b"").unwrap_err().code, "LSP_PROTOCOL_ERROR");
        for invalid in [
            b"Content-length: -1\r\n\r\n".as_slice(),
            b"X: 1\r\n\r\n",
            b"Content-Length: 1\r\n\r\nx",
        ] {
            assert_eq!(
                FrameDecoder::new(128).push(invalid).unwrap_err().code,
                "LSP_PROTOCOL_ERROR"
            );
        }
        assert_eq!(
            FrameDecoder::new(128)
                .push(&vec![b' '; MAX_HEADER_BYTES + 4])
                .unwrap_err()
                .code,
            "LSP_PROTOCOL_ERROR"
        );
    }
}
