//! Small XML tokenizer for OOXML parts.
//!
//! XLSX preview parsing needs namespace-local names, attributes, text, CDATA,
//! comments and processing instructions. It deliberately does not execute or
//! normalize the document into a DOM; malformed input is a parser error.

use std::collections::HashMap;
use std::fmt::{Display, Formatter};

#[derive(Clone, Debug, PartialEq)]
pub enum XmlEvent {
    Start {
        name: String,
        attributes: HashMap<String, String>,
        self_closing: bool,
    },
    End {
        name: String,
    },
    Text(String),
    CData(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct XmlError {
    pub message: String,
    pub offset: usize,
}

impl Display for XmlError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} at byte {}", self.message, self.offset)
    }
}

impl std::error::Error for XmlError {}

fn error(message: impl Into<String>, offset: usize) -> XmlError {
    XmlError {
        message: message.into(),
        offset,
    }
}

pub fn local_name(name: &str) -> &str {
    name.rsplit_once(':')
        .map(|(_, local)| local)
        .unwrap_or(name)
}

/// Parse one XML document into a flat event stream. Entity processing is the
/// non-external OOXML subset: predefined and numeric entities only.
pub fn parse_xml(source: &str) -> Result<Vec<XmlEvent>, XmlError> {
    let bytes = source.as_bytes();
    let mut events = Vec::new();
    let mut cursor = 0usize;
    let mut text_start = 0usize;
    while cursor < bytes.len() {
        if bytes[cursor] != b'<' {
            cursor += 1;
            continue;
        }
        if text_start < cursor {
            events.push(XmlEvent::Text(decode_entities(&source[text_start..cursor])));
        }
        if source[cursor..].starts_with("<!--") {
            let end = source[cursor + 4..]
                .find("-->")
                .map(|pos| cursor + 4 + pos)
                .ok_or_else(|| error("unterminated XML comment", cursor))?;
            cursor = end + 3;
            text_start = cursor;
            continue;
        }
        if source[cursor..].starts_with("<![CDATA[") {
            let end = source[cursor + 9..]
                .find("]]>")
                .map(|pos| cursor + 9 + pos)
                .ok_or_else(|| error("unterminated XML CDATA", cursor))?;
            events.push(XmlEvent::CData(source[cursor + 9..end].to_owned()));
            cursor = end + 3;
            text_start = cursor;
            continue;
        }
        if source[cursor..].starts_with("<?") {
            let end = source[cursor + 2..]
                .find("?>")
                .map(|pos| cursor + 2 + pos)
                .ok_or_else(|| error("unterminated XML processing instruction", cursor))?;
            cursor = end + 2;
            text_start = cursor;
            continue;
        }
        if source[cursor..].starts_with("<!") {
            let end = find_tag_end(source, cursor + 2)
                .ok_or_else(|| error("unterminated XML declaration", cursor))?;
            cursor = end + 1;
            text_start = cursor;
            continue;
        }
        if source[cursor..].starts_with("</") {
            let end = find_tag_end(source, cursor + 2)
                .ok_or_else(|| error("unterminated XML end tag", cursor))?;
            let name = source[cursor + 2..end].trim().to_owned();
            if name.is_empty() {
                return Err(error("empty XML end tag", cursor));
            }
            events.push(XmlEvent::End {
                name: local_name(&name).to_owned(),
            });
            cursor = end + 1;
            text_start = cursor;
            continue;
        }
        let end = find_tag_end(source, cursor + 1)
            .ok_or_else(|| error("unterminated XML start tag", cursor))?;
        let mut inside = source[cursor + 1..end].trim();
        let mut self_closing = false;
        if inside.ends_with('/') {
            self_closing = true;
            inside = inside[..inside.len() - 1].trim_end();
        }
        let (name, attributes) = parse_start_tag(inside, cursor)?;
        events.push(XmlEvent::Start {
            name: local_name(&name).to_owned(),
            attributes,
            self_closing,
        });
        cursor = end + 1;
        text_start = cursor;
    }
    if text_start < source.len() {
        events.push(XmlEvent::Text(decode_entities(&source[text_start..])));
    }
    Ok(events)
}

fn find_tag_end(source: &str, mut cursor: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut quote = None;
    while cursor < bytes.len() {
        let byte = bytes[cursor];
        if let Some(active) = quote {
            if byte == active {
                quote = None;
            }
        } else if byte == b'\'' || byte == b'"' {
            quote = Some(byte);
        } else if byte == b'>' {
            return Some(cursor);
        }
        cursor += 1;
    }
    None
}

fn parse_start_tag(
    input: &str,
    offset: usize,
) -> Result<(String, HashMap<String, String>), XmlError> {
    let mut chars = input.char_indices().peekable();
    let mut name_end = input.len();
    for (index, character) in input.char_indices() {
        if character.is_whitespace() {
            name_end = index;
            break;
        }
    }
    let name = input[..name_end].to_owned();
    if name.is_empty() {
        return Err(error("empty XML start tag", offset));
    }
    let mut attributes = HashMap::new();
    let mut rest = &input[name_end..];
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        let key_end = rest
            .find(|character: char| character.is_whitespace() || character == '=')
            .unwrap_or(rest.len());
        let key = &rest[..key_end];
        if key.is_empty() {
            return Err(error("malformed XML attribute", offset));
        }
        rest = rest[key_end..].trim_start();
        if !rest.starts_with('=') {
            return Err(error("XML attribute lacks a value", offset));
        }
        rest = rest[1..].trim_start();
        let Some(quote) = rest.chars().next() else {
            return Err(error("XML attribute lacks a quoted value", offset));
        };
        if quote != '"' && quote != '\'' {
            return Err(error("XML attribute lacks a quoted value", offset));
        }
        rest = &rest[quote.len_utf8()..];
        let Some(end) = rest.find(quote) else {
            return Err(error("unterminated XML attribute", offset));
        };
        let value = decode_entities(&rest[..end]);
        attributes.insert(key.to_owned(), value.clone());
        let local = local_name(key);
        attributes.entry(local.to_owned()).or_insert(value);
        rest = &rest[end + quote.len_utf8()..];
    }
    chars.next();
    Ok((name, attributes))
}

pub fn decode_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 1..];
        let Some(end) = after.find(';') else {
            out.push('&');
            rest = after;
            continue;
        };
        let entity = &after[..end];
        match entity {
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "amp" => out.push('&'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                if let Some(character) = u32::from_str_radix(&entity[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
                {
                    out.push(character);
                } else {
                    out.push('&');
                    out.push_str(entity);
                    out.push(';');
                }
            }
            _ if entity.starts_with('#') => {
                if let Some(character) = entity[1..].parse::<u32>().ok().and_then(char::from_u32) {
                    out.push(character);
                } else {
                    out.push('&');
                    out.push_str(entity);
                    out.push(';');
                }
            }
            _ => {
                out.push('&');
                out.push_str(entity);
                out.push(';');
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Decode the mandatory XML encodings without rewriting archived bytes.
pub fn decode_xml(bytes: &[u8]) -> Result<String, XmlError> {
    let utf16le = (bytes.first() == Some(&0xff) && bytes.get(1) == Some(&0xfe))
        || (bytes.first() == Some(&0x3c) && bytes.get(1) == Some(&0));
    let utf16be = (bytes.first() == Some(&0xfe) && bytes.get(1) == Some(&0xff))
        || (bytes.first() == Some(&0) && bytes.get(1) == Some(&0x3c));
    if utf16le || utf16be {
        let body = if bytes.first() == Some(&0xff) || bytes.first() == Some(&0xfe) {
            &bytes[2.min(bytes.len())..]
        } else {
            bytes
        };
        if body.len() % 2 != 0 {
            return Err(error("truncated UTF-16 XML", bytes.len() - 1));
        }
        let units: Vec<u16> = body
            .chunks_exact(2)
            .map(|pair| {
                if utf16be {
                    u16::from_be_bytes([pair[0], pair[1]])
                } else {
                    u16::from_le_bytes([pair[0], pair[1]])
                }
            })
            .collect();
        String::from_utf16(&units).map_err(|_| error("invalid UTF-16 XML", 0))
    } else {
        String::from_utf8(bytes.to_vec()).map_err(|_| error("invalid UTF-8 XML", 0))
    }
}

/// Resolve internal relationship targets without accepting traversal above the package root.
pub fn resolve_part(owner: &str, target: &str) -> Result<String, XmlError> {
    let mut parts: Vec<&str> = if target.starts_with('/') {
        Vec::new()
    } else {
        owner
            .split('/')
            .take_while(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .into_iter()
            .take(owner.split('/').count().saturating_sub(1))
            .collect()
    };
    if !target.starts_with('/') {
        parts = owner.split('/').collect::<Vec<_>>();
        parts.pop();
    }
    for segment in target.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            if parts.is_empty() {
                return Err(error("XLSX relationship escapes package", 0));
            }
            parts.pop();
        } else {
            parts.push(segment);
        }
    }
    Ok(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_namespaces_attributes_text_and_cdata() {
        let events = parse_xml(
            r#"<?xml version="1.0"?><x:a b="1&amp;2"><x:c><![CDATA[x<y]]>tail</x:c></x:a>"#,
        )
        .unwrap();
        assert!(matches!(&events[0], XmlEvent::Start { name, .. } if name == "a"));
        assert!(
            events
                .iter()
                .any(|event| matches!(event, XmlEvent::CData(text) if text == "x<y"))
        );
        assert!(
            events
                .iter()
                .any(|event| matches!(event, XmlEvent::Text(text) if text == "tail"))
        );
    }

    #[test]
    fn relationship_targets_cannot_escape_the_package() {
        assert_eq!(
            resolve_part("xl/workbook.xml", "worksheets/sheet1.xml").unwrap(),
            "xl/worksheets/sheet1.xml"
        );
        assert!(resolve_part("xl/workbook.xml", "../../sheet.xml").is_err());
    }
}
