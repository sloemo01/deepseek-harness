//! SSE framing with exact event validation and heartbeat activity pulses.

use futures::Stream;
use serde_json::Value;

use dsh_llm_llm::units::u085a::LlmError;

use super::replay::object_or_malformed;
use super::transport::provider_error;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SseFrame {
    pub event: Option<String>,
    pub data: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SseItem {
    Comment,
    Frame(SseFrame),
}

/// Incremental SSE frame decoder. It never flushes an unterminated terminal
/// event; EOF completion is the translator's concern.
#[derive(Default)]
pub struct SseFrameDecoder {
    pending_bytes: Vec<u8>,
    line: String,
    data: Vec<String>,
    event: Option<String>,
    at_start: bool,
    discard_lf: bool,
}

impl SseFrameDecoder {
    pub fn new() -> Self {
        Self {
            at_start: true,
            ..Self::default()
        }
    }

    fn process_line(&mut self) -> Option<SseItem> {
        let line = std::mem::take(&mut self.line);
        if line.is_empty() {
            if !self.data.is_empty() {
                let frame = SseFrame {
                    event: self.event.take(),
                    data: std::mem::take(&mut self.data).join("\n"),
                };
                return Some(SseItem::Frame(frame));
            }
            self.event = None;
            return None;
        }
        if line.starts_with(':') {
            return Some(SseItem::Comment);
        }
        let (field, value) = match line.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (line.as_str(), ""),
        };
        match field {
            "data" => self.data.push(value.into()),
            "event" => self.event = Some(value.into()),
            _ => {}
        }
        None
    }

    fn consume_text(&mut self, text: &str) -> Vec<SseItem> {
        let mut out = Vec::new();
        for c in text.chars() {
            if self.at_start {
                self.at_start = false;
                if c == '\u{feff}' {
                    continue;
                }
            }
            if self.discard_lf {
                self.discard_lf = false;
                if c == '\n' {
                    continue;
                }
            }
            match c {
                '\r' => {
                    if let Some(item) = self.process_line() {
                        out.push(item);
                    }
                    self.discard_lf = true;
                }
                '\n' => {
                    if let Some(item) = self.process_line() {
                        out.push(item);
                    }
                }
                _ => self.line.push(c),
            }
        }
        out
    }

    /// Push bytes that may split a UTF-8 scalar at any position.
    pub fn push_bytes(&mut self, bytes: &[u8]) -> Vec<SseItem> {
        self.pending_bytes.extend_from_slice(bytes);
        let mut decoded = String::new();
        loop {
            match std::str::from_utf8(&self.pending_bytes) {
                Ok(text) => {
                    decoded.push_str(text);
                    self.pending_bytes.clear();
                    break;
                }
                Err(error) => {
                    let valid = error.valid_up_to();
                    if valid > 0 {
                        decoded.push_str(
                            std::str::from_utf8(&self.pending_bytes[..valid])
                                .expect("valid prefix reported by UTF-8 parser"),
                        );
                        self.pending_bytes.drain(..valid);
                        continue;
                    }
                    match error.error_len() {
                        Some(length) => {
                            decoded.push('\u{fffd}');
                            self.pending_bytes.drain(..length);
                        }
                        None => break,
                    }
                }
            }
        }
        self.consume_text(&decoded)
    }
}

fn malformed_sse(detail: &str) -> LlmError {
    LlmError::new(
        format!("DeepSeek Messages SSE {detail}"),
        "MALFORMED_RESPONSE",
    )
}

/// Decode complete SSE frames without treating an unterminated tail as an event.
pub fn parse_sse<S, B, F>(body: S, activity: F) -> impl Stream<Item = Result<Value, LlmError>>
where
    S: Stream<Item = Result<B, reqwest::Error>>,
    B: AsRef<[u8]>,
    F: Fn() + Send + Sync + 'static,
{
    async_stream::stream! {
        use futures::StreamExt;
        let mut body = std::pin::pin!(body);
        let mut decoder = SseFrameDecoder::new();
        while let Some(bytes) = body.next().await {
            let bytes = match bytes {
                Ok(bytes) => bytes,
                Err(error) => {
                    yield Err(LlmError::new(format!("DeepSeek SSE transport failed: {error}"), "TRANSPORT"));
                    return;
                }
            };
            for item in decoder.push_bytes(bytes.as_ref()) {
                match item {
                    SseItem::Comment => activity(),
                    SseItem::Frame(frame) => {
                        activity();
                        let raw: Value = match serde_json::from_str(&frame.data) {
                            Ok(raw) => raw,
                            Err(_) => {
                                yield Err(malformed_sse("contains invalid JSON"));
                                return;
                            }
                        };
                        let event = match object_or_malformed(&raw) {
                            Ok(event) => event,
                            Err(error) => {
                                yield Err(error);
                                return;
                            }
                        };
                        let kind = event.get("type").and_then(Value::as_str);
                        if kind.is_none() || frame.event.as_ref().is_some_and(|name| Some(name.as_str()) != kind) {
                            yield Err(malformed_sse("event type mismatch"));
                            return;
                        }
                        if kind == Some("error") {
                            yield Err(provider_error(&raw, None, None));
                            return;
                        }
                        yield Ok(Value::Object(event));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_crlf_comments_multiline_and_split_utf8() {
        let mut decoder = SseFrameDecoder::new();
        let text = "\u{feff}: heartbeat\r\nevent: message\ndata: {\"type\":\"ping\",\"x\":\"世";
        let mut items = decoder.push_bytes(text.as_bytes());
        items.extend(decoder.push_bytes("界\"}\r\n\r\n".as_bytes()));
        assert_eq!(items[0], SseItem::Comment);
        assert_eq!(
            items[1],
            SseItem::Frame(SseFrame {
                event: Some("message".into()),
                data: "{\"type\":\"ping\",\"x\":\"世界\"}".into()
            })
        );
    }

    #[test]
    fn does_not_flush_unterminated_event() {
        let mut decoder = SseFrameDecoder::new();
        assert!(decoder.push_bytes(b"data: {\"type\":\"ping\"}").is_empty());
    }
}
