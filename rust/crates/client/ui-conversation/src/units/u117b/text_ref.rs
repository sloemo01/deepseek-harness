//! Plain-text reference scanning and editable text-reference decoration.

use std::collections::HashMap;

use dsh_prelude::serde::{Deserialize, Serialize};

use crate::units::u117a::draft::utf16_len;

use super::nodes::{ComposerDocument, ComposerNodeKind, ComposerText, TextRefNode};

/// One plain-text reference range in UTF-16 draft coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextRefRange {
    pub start: usize,
    pub end: usize,
    pub trigger: char,
}

fn utf16_positions(text: &str) -> Vec<usize> {
    let mut out = Vec::with_capacity(text.chars().count() + 1);
    let mut position = 0usize;
    for ch in text.chars() {
        out.push(position);
        position += ch.len_utf16();
    }
    out.push(position);
    out
}

fn slice_chars(text: &str, start: usize, end: usize) -> String {
    text.chars()
        .skip(start)
        .take(end.saturating_sub(start))
        .collect()
}

fn is_name_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '-'
}

fn is_trailing_punctuation(ch: char) -> bool {
    matches!(
        ch,
        '.' | ',' | ';' | ':' | '!' | '?' | '，' | '。' | '；' | '：' | '！' | '？'
    )
}

fn path_like(token: &str) -> bool {
    token.starts_with('@') && token.chars().any(|ch| ch == '/' || ch == '\\' || ch == '.')
}

/// End of the whole `@path` token at `start`, using the oracle's quoted and
/// unquoted path discipline. Inputs and outputs are UTF-16 coordinates.
fn path_end(draft: &str, start: usize, token: &str) -> Option<usize> {
    let positions = utf16_positions(draft);
    let token_positions = utf16_positions(token);
    let char_at_utf16 = |offset: usize| -> Option<char> {
        let index = positions.iter().position(|position| *position == offset)?;
        draft.chars().nth(index)
    };
    if !token.starts_with("@\"") {
        let mut chars = token.chars().count();
        while chars > 0
            && token
                .chars()
                .nth(chars - 1)
                .is_some_and(is_trailing_punctuation)
        {
            chars -= 1;
        }
        let trimmed = slice_chars(token, 0, chars);
        return path_like(&trimmed).then_some(start + token_positions[chars]);
    }
    if token.chars().count() > 3 && token.ends_with('"') {
        return Some(start + utf16_len(token));
    }
    let slash_byte_index = token.rfind('/')?;
    let slash_char_index = token[..slash_byte_index].chars().count();
    let slash_utf16_in_token = token_positions[slash_char_index];
    let mut next = start + slash_utf16_in_token + 1;
    while char_at_utf16(next).is_some_and(is_trailing_punctuation) {
        next += 1;
    }
    match char_at_utf16(next) {
        None => Some(start + slash_utf16_in_token + 1),
        Some(ch) if ch.is_whitespace() => Some(start + slash_utf16_in_token + 1),
        _ => None,
    }
}

/// Scan draft text for `/name`, `@name`, and `@path` references.
///
/// `lexicon` maps `/` and `@` to exact names. Missing catalogs match no named
/// tokens; syntax-recognizable `@path` tokens do not require catalog membership.
pub fn scan_text_refs(draft: &str, lexicon: &HashMap<char, Vec<String>>) -> Vec<TextRefRange> {
    if draft.is_empty() {
        return Vec::new();
    }
    let chars: Vec<char> = draft.chars().collect();
    let positions = utf16_positions(draft);
    let mut out = Vec::new();

    for index in 0..chars.len() {
        let trigger = chars[index];
        if trigger != '/' && trigger != '@' {
            continue;
        }
        if index != 0 && !chars[index - 1].is_whitespace() {
            continue;
        }
        let mut end = index + 1;
        while end < chars.len() && is_name_char(chars[end]) {
            end += 1;
        }
        if end == index + 1 {
            continue;
        }
        if trigger == '/' && end < chars.len() && !chars[end].is_whitespace() {
            continue;
        }
        let name: String = chars[index + 1..end].iter().collect();
        if lexicon
            .get(&trigger)
            .is_some_and(|names| names.iter().any(|candidate| candidate == &name))
        {
            out.push(TextRefRange {
                start: positions[index],
                end: positions[end],
                trigger,
            });
        }
    }

    for index in 0..chars.len() {
        if chars[index] != '@' || (index != 0 && !chars[index - 1].is_whitespace()) {
            continue;
        }
        let mut end = index + 1;
        if chars.get(end) == Some(&'"') {
            end += 1;
            while end < chars.len() && chars[end] != '"' && chars[end] != '\n' {
                end += 1;
            }
            if chars.get(end) == Some(&'"') {
                end += 1;
            }
        } else {
            if end >= chars.len() || chars[end].is_whitespace() || chars[end] == '"' {
                continue;
            }
            while end < chars.len() && !chars[end].is_whitespace() {
                end += 1;
            }
        }
        let token: String = chars[index..end].iter().collect();
        let start = positions[index];
        if let Some(end_utf16) = path_end(draft, start, &token)
            && !out
                .iter()
                .any(|range: &TextRefRange| range.start < end_utf16 && range.end > start)
        {
            out.push(TextRefRange {
                start,
                end: end_utf16,
                trigger: '@',
            });
        }
    }
    out.sort_by_key(|range| range.start);
    out
}

/// First reference range of a text, or `None`.
pub fn first_text_ref_match(
    text: &str,
    lexicon: &HashMap<char, Vec<String>>,
) -> Option<TextRefRange> {
    scan_text_refs(text, lexicon).first().copied()
}

/// Extend text references over plain following text when the combined text is
/// still one reference, then split plain text into editable `TextRef` nodes.
///
/// This is the native equivalent of Lexical's entity transform. It is total
/// over the document, which also implements `rescanTextRefs`: lexicon changes
/// merely re-evaluate the same pure transform.
pub fn decorate_text_refs(document: &mut ComposerDocument, lexicon: &HashMap<char, Vec<String>>) {
    for block_index in 0..document.blocks.len() {
        // First grow existing refs across their immediate plain successor.
        let mut child_index = 0usize;
        while child_index + 1 < document.blocks[block_index].children.len() {
            let merge = {
                let block = &document.blocks[block_index];
                let left = &block.children[child_index];
                let right = &block.children[child_index + 1];
                match (&left.kind, &right.kind) {
                    (ComposerNodeKind::TextRef(reference), ComposerNodeKind::Text(text)) => {
                        let combined = format!("{}{}", reference.text, text.text);
                        first_text_ref_match(&combined, lexicon).and_then(|range| {
                            let reference_len = utf16_len(&reference.text);
                            (range.start == 0 && range.end > reference_len).then_some(range.end)
                        })
                    }
                    _ => None,
                }
            };
            if let Some(end) = merge {
                let reference_text = document.blocks[block_index].children[child_index]
                    .kind
                    .clone();
                let plain_text = match &document.blocks[block_index].children[child_index + 1].kind
                {
                    ComposerNodeKind::Text(text) => text.text.clone(),
                    _ => String::new(),
                };
                let reference_len = match reference_text {
                    ComposerNodeKind::TextRef(reference) => utf16_len(&reference.text),
                    _ => 0,
                };
                let take_utf16 = end - reference_len;
                let mut consumed_chars = 0usize;
                let mut width = 0usize;
                for ch in plain_text.chars() {
                    if width >= take_utf16 {
                        break;
                    }
                    width += ch.len_utf16();
                    consumed_chars += 1;
                }
                let taken: String = plain_text.chars().take(consumed_chars).collect();
                let rest: String = plain_text.chars().skip(consumed_chars).collect();
                if let ComposerNodeKind::TextRef(reference) =
                    &mut document.blocks[block_index].children[child_index].kind
                {
                    reference.text.push_str(&taken);
                }
                if rest.is_empty() {
                    document.blocks[block_index]
                        .children
                        .remove(child_index + 1);
                } else if let ComposerNodeKind::Text(text) =
                    &mut document.blocks[block_index].children[child_index + 1].kind
                {
                    text.text = rest;
                }
            }
            child_index += 1;
        }

        // Then split plain text nodes at exact scan ranges. Existing entities and
        // atomic chips are opaque and never scanned through.
        let mut rebuilt = Vec::new();
        let children = std::mem::take(&mut document.blocks[block_index].children);
        for child in children {
            let ComposerNodeKind::Text(text) = &child.kind else {
                rebuilt.push(child);
                continue;
            };
            let ranges = scan_text_refs(&text.text, lexicon);
            if ranges.is_empty() {
                rebuilt.push(child);
                continue;
            }
            let positions = utf16_positions(&text.text);
            let mut cursor = 0usize;
            for range in ranges {
                if range.start > cursor {
                    let start_char = positions
                        .iter()
                        .position(|position| *position == cursor)
                        .unwrap_or(0);
                    let end_char = positions
                        .iter()
                        .position(|position| *position == range.start)
                        .unwrap_or(start_char);
                    let piece = slice_chars(&text.text, start_char, end_char);
                    if !piece.is_empty() {
                        let key = document.allocate_key();
                        rebuilt.push(super::nodes::ComposerNode {
                            key,
                            kind: ComposerNodeKind::Text(ComposerText {
                                text: piece,
                                format: text.format,
                                detail: text.detail,
                                mode: text.mode.clone(),
                                style: text.style.clone(),
                            }),
                        });
                    }
                }
                let start_char = positions
                    .iter()
                    .position(|position| *position == range.start)
                    .unwrap_or(0);
                let end_char = positions
                    .iter()
                    .position(|position| *position == range.end)
                    .unwrap_or(start_char);
                let piece = slice_chars(&text.text, start_char, end_char);
                if !piece.is_empty() {
                    let mut entity = TextRefNode::new(piece);
                    entity.format = text.format;
                    entity.detail = text.detail;
                    entity.mode = text.mode.clone();
                    entity.style = text.style.clone();
                    rebuilt.push(super::nodes::ComposerNode {
                        key: document.allocate_key(),
                        kind: ComposerNodeKind::TextRef(entity),
                    });
                }
                cursor = range.end;
            }
            if cursor < utf16_len(&text.text) {
                let start_char = positions
                    .iter()
                    .position(|position| *position == cursor)
                    .unwrap_or(0);
                let piece = slice_chars(&text.text, start_char, text.text.chars().count());
                if !piece.is_empty() {
                    rebuilt.push(super::nodes::ComposerNode {
                        key: document.allocate_key(),
                        kind: ComposerNodeKind::Text(ComposerText {
                            text: piece,
                            format: text.format,
                            detail: text.detail,
                            mode: text.mode.clone(),
                            style: text.style.clone(),
                        }),
                    });
                }
            }
        }
        document.blocks[block_index].children = rebuilt;
    }
}

/// Force a full re-scan. In the native pure document this is the same total
/// transform; host adapters may schedule it after a lexicon publication.
pub fn rescan_text_refs(document: &mut ComposerDocument, lexicon: &HashMap<char, Vec<String>>) {
    decorate_text_refs(document, lexicon);
}
