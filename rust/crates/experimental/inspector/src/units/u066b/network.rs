//! Full-capture fetch observation types and the incremental Server-Sent
//! Events parser.
//!
//! Port of `shared/network/observation.ts` and `shared/network/event-source.ts`.

use serde::{Deserialize, Serialize};

/// One header entry; arrays retain duplicate header names.
pub type InspectorHeader = (String, String);

/// A high-level global fetch call began.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchStartPayload {
    pub request_id: String,
    pub url: String,
    pub method: String,
    pub headers: Vec<InspectorHeader>,
    pub has_body: bool,
    pub wall_time_ms: f64,
}

/// One captured request-body chunk.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchBodyChunkPayload {
    pub request_id: String,
    pub data: String,
}

/// Terminal state of one captured request body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchRequestBodyEndPayload {
    pub request_id: String,
    pub captured_bytes: f64,
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_error: Option<String>,
}

/// Fetch resolved with response headers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchResponsePayload {
    pub request_id: String,
    pub url: String,
    pub status: f64,
    pub status_text: String,
    pub headers: Vec<InspectorHeader>,
    pub mime_type: String,
}

/// Fetch capture reached a terminal response-body state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchEndPayload {
    pub request_id: String,
    pub captured_bytes: f64,
    pub response_body_truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_capture_error: Option<String>,
}

/// One parsed Server-Sent Event independent of its CDP projection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectorEventSourceMessage {
    pub event_name: String,
    pub event_id: String,
    pub data: String,
}

/// Fetch rejected before returning a Response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchErrorPayload {
    pub request_id: String,
    pub message: String,
    pub canceled: bool,
}

/// Incremental streaming UTF-8 decoder matching `new TextDecoder()` with
/// `{ stream: true }`: incomplete trailing sequences are retained, and invalid
/// sequences become U+FFFD.
#[derive(Default)]
struct StreamingUtf8Decoder {
    pending: Vec<u8>,
}

impl StreamingUtf8Decoder {
    fn decode(&mut self, bytes: &[u8]) -> String {
        self.pending.extend_from_slice(bytes);
        let mut output = String::new();
        let mut rest = self.pending.as_slice();
        loop {
            match std::str::from_utf8(rest) {
                Ok(text) => {
                    output.push_str(text);
                    rest = &[];
                    break;
                }
                Err(error) => {
                    let valid = error.valid_up_to();
                    output.push_str(std::str::from_utf8(&rest[..valid]).expect("valid prefix"));
                    match error.error_len() {
                        Some(length) => {
                            output.push('\u{FFFD}');
                            rest = &rest[valid + length..];
                        }
                        None => {
                            // Incomplete trailing sequence: retain for the next chunk.
                            rest = &rest[valid..];
                            break;
                        }
                    }
                }
            }
        }
        self.pending = rest.to_vec();
        output
    }
}

/// Parse response bytes into consumer-neutral Server-Sent Event messages
/// (`InspectorEventSourceParser`).
#[derive(Default)]
pub struct InspectorEventSourceParser {
    decoder: StreamingUtf8Decoder,
    line: String,
    event_name: String,
    event_id: String,
    data: String,
    after_carriage_return: bool,
}

impl InspectorEventSourceParser {
    /// Create one incremental parser.
    pub fn new() -> Self {
        Self::default()
    }

    /// Consume one response-body chunk and return complete events terminated
    /// by an empty line in this chunk.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<InspectorEventSourceMessage> {
        let chunk = self.decoder.decode(bytes);
        self.consume(&chunk)
    }

    fn consume(&mut self, chunk: &str) -> Vec<InspectorEventSourceMessage> {
        let mut messages = Vec::new();
        let chars: Vec<char> = chunk.chars().collect();
        // The TypeScript implementation indexes UTF-16 code units. SSE fields
        // are compared ASCII-only, and slicing happens at \r / \n boundaries,
        // which are ASCII in both encodings, so char-index processing is
        // wire-equivalent for every input.
        let mut start = 0usize;
        let mut index = 0usize;
        while index < chars.len() {
            if self.after_carriage_return && chars[index] == '\n' {
                self.after_carriage_return = false;
                start = index + 1;
                index += 1;
                continue;
            }
            self.after_carriage_return = false;
            if chars[index] != '\r' && chars[index] != '\n' {
                index += 1;
                continue;
            }
            self.line
                .push_str(&chars[start..index].iter().collect::<String>());
            if let Some(message) = self.parse_line() {
                messages.push(message);
            }
            self.line.clear();
            start = index + 1;
            self.after_carriage_return = chars[index] == '\r';
            index += 1;
        }
        self.line
            .push_str(&chars[start.min(chars.len())..].iter().collect::<String>());
        messages
    }

    fn parse_line(&mut self) -> Option<InspectorEventSourceMessage> {
        if self.line.is_empty() {
            let data = std::mem::take(&mut self.data);
            let event_name = std::mem::take(&mut self.event_name);
            if data.is_empty() {
                return None;
            }
            let mut trimmed = data;
            // The oracle removes exactly one trailing newline added by the
            // final `data` field (`data.slice(0, -1)`).
            trimmed.pop();
            return Some(InspectorEventSourceMessage {
                event_name: if event_name.is_empty() {
                    "message".to_owned()
                } else {
                    event_name
                },
                event_id: self.event_id.clone(),
                data: trimmed,
            });
        }
        if self.line.starts_with(':') {
            return None;
        }
        let (field, mut value) = match self.line.find(':') {
            Some(colon) => (&self.line[..colon], self.line[colon + 1..].to_owned()),
            None => (self.line.as_str(), String::new()),
        };
        if value.starts_with(' ') {
            value.remove(0);
        }
        match field {
            "event" => {
                self.event_name = value;
                None
            }
            "data" => {
                self.data.push_str(&value);
                self.data.push('\n');
                None
            }
            "id" => {
                if !value.contains('\0') {
                    self.event_id = value;
                }
                None
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_single_line_events() {
        let mut parser = InspectorEventSourceParser::new();
        let messages = parser.push(b"data: hello\n\n");
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].event_name, "message");
        assert_eq!(messages[0].data, "hello");
        assert_eq!(messages[0].event_id, "");
    }

    #[test]
    fn multiline_data_joins_with_newlines() {
        let mut parser = InspectorEventSourceParser::new();
        let messages = parser.push(b"data: one\ndata: two\n\n");
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].data, "one\ntwo");
    }

    #[test]
    fn named_events_and_ids() {
        let mut parser = InspectorEventSourceParser::new();
        let messages = parser.push(b"event: update\nid: 42\ndata: x\n\n");
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].event_name, "update");
        assert_eq!(messages[0].event_id, "42");
        // id persists across events until replaced.
        let more = parser.push(b"data: y\n\n");
        assert_eq!(more[0].event_id, "42");
    }

    #[test]
    fn comments_and_unknown_fields_are_ignored() {
        let mut parser = InspectorEventSourceParser::new();
        assert!(parser.push(b": comment\nretry: 100\n\n").is_empty());
        let messages = parser.push(b"data: z\n\n");
        assert_eq!(messages.len(), 1);
    }

    #[test]
    fn crlf_and_cr_line_endings() {
        let mut parser = InspectorEventSourceParser::new();
        let messages = parser.push(b"data: a\r\n\r\n");
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].data, "a");
        let mut parser = InspectorEventSourceParser::new();
        let messages = parser.push(b"data: b\r\r");
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].data, "b");
    }

    #[test]
    fn crlf_split_across_chunks() {
        let mut parser = InspectorEventSourceParser::new();
        assert!(parser.push(b"data: a\r").is_empty());
        let messages = parser.push(b"\n\r\n");
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].data, "a");
    }

    #[test]
    fn incomplete_lines_wait_for_more_bytes() {
        let mut parser = InspectorEventSourceParser::new();
        assert!(parser.push(b"data: hel").is_empty());
        assert!(parser.push(b"lo\n").is_empty());
        let messages = parser.push(b"\n");
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].data, "hello");
    }

    #[test]
    fn split_multibyte_utf8_sequences() {
        let mut parser = InspectorEventSourceParser::new();
        let euro = "€".as_bytes();
        assert_eq!(euro.len(), 3);
        assert!(parser.push(b"data: ").is_empty());
        assert!(parser.push(&euro[..1]).is_empty());
        assert!(parser.push(&euro[1..]).is_empty());
        let messages = parser.push(b"\n\n");
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].data, "€");
    }

    #[test]
    fn invalid_bytes_become_replacement_characters() {
        let mut parser = InspectorEventSourceParser::new();
        let messages = parser.push(b"data: \xff\n\n");
        assert_eq!(messages[0].data, "\u{FFFD}");
    }

    #[test]
    fn nul_in_id_is_ignored() {
        let mut parser = InspectorEventSourceParser::new();
        parser.push(b"id: kept\n\n");
        let messages = parser.push(b"id: a\0b\ndata: x\n\n");
        assert_eq!(messages[0].event_id, "kept");
    }

    #[test]
    fn events_without_data_do_not_dispatch() {
        let mut parser = InspectorEventSourceParser::new();
        assert!(parser.push(b"event: nothing\n\n").is_empty());
    }
}
