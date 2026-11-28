//! Consumer-neutral network observations and incremental Server-Sent Events parsing.

use dsh_prelude::serde::{Deserialize, Serialize};

/// One header entry; arrays retain duplicate header names.
pub type InspectorHeader = (String, String);

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InspectorEventSourceMessage {
    pub event_name: String,
    pub event_id: String,
    pub data: String,
}

/// Incremental UTF-8 parser for Server-Sent Events carried by captured responses.
///
/// The parser implements the stream portion of the WHATWG event-source format:
/// CR, LF, and CRLF line endings; comments; `event`, `data`, and `id` fields;
/// repeated data lines joined by LF; and dispatch on an empty line. Incomplete
/// trailing UTF-8 sequences remain buffered across chunks, matching TextDecoder's
/// streaming behavior without lossy replacement at chunk boundaries.
#[derive(Clone, Debug, Default)]
pub struct InspectorEventSourceParser {
    pending_utf8: Vec<u8>,
    line: String,
    event_name: String,
    event_id: String,
    data: String,
    after_carriage_return: bool,
}

impl InspectorEventSourceParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Consume one response-body chunk and return complete events terminated by empty lines.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<InspectorEventSourceMessage> {
        let text = self.decode_streaming(bytes);
        self.consume(&text)
    }

    fn decode_streaming(&mut self, bytes: &[u8]) -> String {
        self.pending_utf8.extend_from_slice(bytes);
        let mut output = String::new();
        loop {
            match std::str::from_utf8(&self.pending_utf8) {
                Ok(valid) => {
                    output.push_str(valid);
                    self.pending_utf8.clear();
                    break;
                }
                Err(error) => {
                    let valid_up_to = error.valid_up_to();
                    if valid_up_to > 0 {
                        output.push_str(
                            std::str::from_utf8(&self.pending_utf8[..valid_up_to])
                                .expect("valid_up_to is a UTF-8 boundary"),
                        );
                        self.pending_utf8.drain(..valid_up_to);
                        continue;
                    }
                    match error.error_len() {
                        Some(invalid_len) => {
                            output.push('\u{fffd}');
                            self.pending_utf8.drain(..invalid_len);
                        }
                        None => break,
                    }
                }
            }
        }
        output
    }

    fn consume(&mut self, chunk: &str) -> Vec<InspectorEventSourceMessage> {
        let mut messages = Vec::new();
        let mut start = 0usize;
        for (index, character) in chunk.char_indices() {
            if self.after_carriage_return && character == '\n' {
                self.after_carriage_return = false;
                start = index + character.len_utf8();
                continue;
            }
            self.after_carriage_return = false;
            if character != '\r' && character != '\n' {
                continue;
            }
            self.line.push_str(&chunk[start..index]);
            if let Some(message) = self.parse_line() {
                messages.push(message);
            }
            self.line.clear();
            start = index + character.len_utf8();
            self.after_carriage_return = character == '\r';
        }
        self.line.push_str(&chunk[start..]);
        messages
    }

    fn parse_line(&mut self) -> Option<InspectorEventSourceMessage> {
        if self.line.is_empty() {
            let data = std::mem::take(&mut self.data);
            let event_name = std::mem::take(&mut self.event_name);
            if data.is_empty() {
                return None;
            }
            return Some(InspectorEventSourceMessage {
                event_name: if event_name.is_empty() {
                    "message".to_owned()
                } else {
                    event_name
                },
                event_id: self.event_id.clone(),
                data: data.strip_suffix('\n').unwrap_or(&data).to_owned(),
            });
        }
        if self.line.starts_with(':') {
            return None;
        }
        let (field, raw_value) = match self.line.find(':') {
            Some(colon) => (&self.line[..colon], &self.line[colon + 1..]),
            None => (self.line.as_str(), ""),
        };
        let value = raw_value.strip_prefix(' ').unwrap_or(raw_value);
        match field {
            "event" => self.event_name = value.to_owned(),
            "data" => {
                self.data.push_str(value);
                self.data.push('\n');
            }
            "id" => {
                if !value.contains('\0') {
                    self.event_id = value.to_owned();
                }
            }
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::InspectorEventSourceParser;

    #[test]
    fn parses_multiline_crlf_events() {
        let mut parser = InspectorEventSourceParser::new();
        assert!(parser.push(b"event: delta\r\n").is_empty());
        assert!(parser.push(b"data: one\r\n").is_empty());
        let messages = parser.push(b"data: two\r\n\r\n");
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].event_name, "delta");
        assert_eq!(messages[0].data, "one\ntwo");
    }

    #[test]
    fn keeps_incomplete_utf8_across_chunks() {
        let mut parser = InspectorEventSourceParser::new();
        let bytes = "data: 猫\n\n".as_bytes();
        let split = bytes.iter().position(|byte| *byte == 0xe7).unwrap();
        assert!(parser.push(&bytes[..split + 1]).is_empty());
        let messages = parser.push(&bytes[split + 1..]);
        assert_eq!(messages[0].data, "猫");
    }
}
