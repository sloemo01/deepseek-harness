//! Canonical session URI and inline mention encoding.

use crate::units::u035a::config::{SessionReferenceError, SessionReferenceErrorCode};
use crate::units::u035a::types::{SessionId, SessionReferenceInput};

/// URI scheme reserved for DeepSeek Harness session snapshots.
pub const SESSION_REFERENCE_SCHEME: &str = "dsh-session:";

const BASE64URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn base64url_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
        let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
        let value = (b0 << 16) | (b1 << 8) | b2;
        out.push(BASE64URL[((value >> 18) & 63) as usize] as char);
        out.push(BASE64URL[((value >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(BASE64URL[((value >> 6) & 63) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(BASE64URL[(value & 63) as usize] as char);
        }
    }
    out
}

fn base64url_value(byte: u8) -> Option<u32> {
    match byte {
        b'A'..=b'Z' => Some(u32::from(byte - b'A')),
        b'a'..=b'z' => Some(u32::from(byte - b'a' + 26)),
        b'0'..=b'9' => Some(u32::from(byte - b'0' + 52)),
        b'-' => Some(62),
        b'_' => Some(63),
        _ => None,
    }
}

fn base64url_decode(payload: &str) -> Result<Vec<u8>, ()> {
    if payload.len() % 4 == 1 || !payload.is_ascii() {
        return Err(());
    }
    let mut out = Vec::with_capacity(payload.len() * 3 / 4);
    let bytes = payload.as_bytes();
    let mut chunks = bytes.chunks_exact(4);
    for chunk in &mut chunks {
        let value = base64url_value(chunk[0]).ok_or(())? << 18
            | base64url_value(chunk[1]).ok_or(())? << 12
            | base64url_value(chunk[2]).ok_or(())? << 6
            | base64url_value(chunk[3]).ok_or(())?;
        out.push((value >> 16) as u8);
        out.push((value >> 8) as u8);
        out.push(value as u8);
    }
    let remainder = chunks.remainder();
    if !remainder.is_empty() {
        let a = base64url_value(remainder[0]).ok_or(())?;
        let b = base64url_value(remainder[1]).ok_or(())?;
        out.push(((a << 2) | (b >> 4)) as u8);
        if remainder.len() == 3 {
            let c = base64url_value(remainder[2]).ok_or(())?;
            out.push((((b & 15) << 4) | (c >> 2)) as u8);
        }
    }
    Ok(out)
}

fn json_string(value: &str) -> String {
    dsh_prelude::serde_json::to_string(value).expect("serializing a string is infallible")
}

/// Encode any session-id string as a canonical lossless URI.
pub fn encode_session_reference_uri(session_id: &SessionId) -> String {
    let payload = base64url_encode(json_string(session_id.as_str()).as_bytes());
    format!("{SESSION_REFERENCE_SCHEME}{payload}")
}

fn invalid_uri(uri: &str, cause: Option<String>) -> SessionReferenceError {
    let message = format!("invalid session reference URI {}", json_string(uri));
    match cause {
        Some(cause) => SessionReferenceError::with_cause(
            message,
            SessionReferenceErrorCode::InvalidReference,
            cause,
        ),
        None => SessionReferenceError::new(message, SessionReferenceErrorCode::InvalidReference),
    }
}

/// Decode and canonicalize one session-reference URI.
pub fn decode_session_reference_uri(uri: &str) -> Result<SessionId, SessionReferenceError> {
    if !uri.starts_with(SESSION_REFERENCE_SCHEME) {
        return Err(invalid_uri(uri, None));
    }
    let payload = &uri[SESSION_REFERENCE_SCHEME.len()..];
    if payload.is_empty()
        || !payload
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    {
        return Err(invalid_uri(uri, None));
    }
    let decoded = (|| -> Result<SessionId, String> {
        let bytes =
            base64url_decode(payload).map_err(|_| "invalid base64url payload".to_owned())?;
        let json = String::from_utf8(bytes).map_err(|error| error.to_string())?;
        let parsed = dsh_prelude::serde_json::from_str::<String>(&json)
            .map_err(|error| error.to_string())?;
        let session_id = SessionId::new(parsed);
        if encode_session_reference_uri(&session_id) != uri {
            return Err("URI is not canonical".to_owned());
        }
        Ok(session_id)
    })();
    decoded.map_err(|cause| invalid_uri(uri, Some(cause)))
}

/// Render a host-neutral Markdown mention carrying the canonical URI.
pub fn format_session_reference_mention(reference: &SessionReferenceInput) -> String {
    let label = escape_label(
        reference
            .label
            .as_deref()
            .unwrap_or(reference.session_id.as_str()),
    );
    format!(
        "@[{}]({})",
        label,
        encode_session_reference_uri(&reference.session_id)
    )
}

/// Result of extracting canonical mentions from plain text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedSessionReferenceText {
    /// Text with opaque tokens replaced by readable `@label` spans.
    pub text: String,
    /// Structured references in first-appearance order, before service deduplication.
    pub references: Vec<SessionReferenceInput>,
}

fn escape_label(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    for char in label.chars() {
        if char == '\\' || char == ']' {
            out.push('\\');
        }
        out.push(char);
    }
    out
}

fn unescape_label(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    let mut escaped = false;
    for char in label.chars() {
        if escaped {
            out.push(char);
            escaped = false;
        } else if char == '\\' {
            escaped = true;
        } else {
            out.push(char);
        }
    }
    // A trailing backslash cannot occur in a matched label: the grammar only
    // accepts a backslash as the first half of an escaped code point.
    if escaped {
        out.push('\\');
    }
    out
}

fn line_terminator(char: char) -> bool {
    matches!(char, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// JavaScript `\s`: Unicode White_Space plus U+FEFF.
fn javascript_whitespace(char: char) -> bool {
    char.is_whitespace() || char == '\u{feff}'
}

/// Parse the markdown alternative beginning at `start` (which must index `@`).
/// Returns `(end, raw_label, uri)` when the complete regexp alternative matches.
fn markdown_match(text: &str, start: usize) -> Option<(usize, String, String)> {
    let rest = text.get(start..)?;
    if !rest.starts_with("@[") {
        return None;
    }
    let mut cursor = start + 2;
    let mut label_end = None;
    while cursor < text.len() {
        let char = text[cursor..].chars().next()?;
        if char == ']' {
            label_end = Some(cursor);
            break;
        }
        if char == '\\' {
            cursor += char.len_utf8();
            let escaped = text.get(cursor..)?.chars().next()?;
            if line_terminator(escaped) {
                return None;
            }
            cursor += escaped.len_utf8();
        } else {
            cursor += char.len_utf8();
        }
    }
    let label_end = label_end?;
    let mut uri_start = label_end + 1;
    if !text.get(uri_start..)?.starts_with('(') {
        return None;
    }
    uri_start += 1;
    let mut cursor = uri_start;
    let mut uri_end = None;
    while cursor < text.len() {
        let char = text[cursor..].chars().next()?;
        if char == ')' {
            uri_end = Some(cursor);
            break;
        }
        if javascript_whitespace(char) {
            return None;
        }
        cursor += char.len_utf8();
    }
    let uri_end = uri_end?;
    let uri = &text[uri_start..uri_end];
    if !uri.starts_with(SESSION_REFERENCE_SCHEME) {
        // The regexp's markdown alternative requires this literal prefix.
        return None;
    }
    Some((
        uri_end + 1,
        text[start + 2..label_end].to_owned(),
        uri.to_owned(),
    ))
}

fn bare_match(text: &str, start: usize) -> Option<(usize, String)> {
    let rest = text.get(start..)?;
    if !rest.starts_with(SESSION_REFERENCE_SCHEME) {
        return None;
    }
    let payload_start = start + SESSION_REFERENCE_SCHEME.len();
    let mut end = payload_start;
    while end < text.len() {
        let byte = text.as_bytes()[end];
        if byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-' {
            end += 1;
        } else {
            break;
        }
    }
    if end == payload_start {
        None
    } else {
        Some((end, text[start..end].to_owned()))
    }
}

/// Extract Markdown mentions and bare canonical URIs from one text value.
pub fn parse_session_reference_text(
    text: &str,
) -> Result<ParsedSessionReferenceText, SessionReferenceError> {
    struct Replacement {
        start: usize,
        end: usize,
        rendered: String,
        reference: SessionReferenceInput,
    }

    let mut replacements = Vec::new();
    let mut cursor = 0;
    while cursor < text.len() {
        let found = if text[cursor..].starts_with("@[") {
            markdown_match(text, cursor).map(|(end, raw_label, uri)| (end, Some(raw_label), uri))
        } else if text[cursor..].starts_with(SESSION_REFERENCE_SCHEME) {
            bare_match(text, cursor).map(|(end, uri)| (end, None, uri))
        } else {
            None
        };
        if let Some((end, raw_label, uri)) = found {
            let session_id = decode_session_reference_uri(&uri)?;
            let label = match raw_label {
                Some(raw_label) => unescape_label(&raw_label),
                None => session_id.as_str().to_owned(),
            };
            replacements.push(Replacement {
                start: cursor,
                end,
                rendered: format!("@{label}"),
                reference: SessionReferenceInput {
                    session_id,
                    label: Some(label),
                },
            });
            cursor = end;
        } else {
            let char = text[cursor..]
                .chars()
                .next()
                .expect("cursor is inside the string");
            cursor += char.len_utf8();
        }
    }

    let mut rendered = String::with_capacity(text.len());
    let mut copied = 0;
    let mut references = Vec::with_capacity(replacements.len());
    for replacement in replacements {
        rendered.push_str(&text[copied..replacement.start]);
        rendered.push_str(&replacement.rendered);
        copied = replacement.end;
        references.push(replacement.reference);
    }
    rendered.push_str(&text[copied..]);
    Ok(ParsedSessionReferenceText {
        text: rendered,
        references,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64url_round_trips() {
        for value in ["", "f", "fo", "foo", "héllo", "源]会话"] {
            let encoded = base64url_encode(value.as_bytes());
            assert_eq!(base64url_decode(&encoded).unwrap(), value.as_bytes());
        }
    }
}
