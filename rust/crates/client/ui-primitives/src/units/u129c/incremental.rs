//! Incremental block-level markdown parsing for append-only streams.
//!
//! The algorithm is a native port of `markdown/incremental.ts`: freeze all but
//! the trailing two parser blocks and treat an unclosed top-level fence as a
//! second frontier whose completed lines are not re-parsed on every chunk.

use dsh_prelude::serde_json;

/// Trailing blocks kept unstable as the parse-frontier safety margin.
pub const UNSTABLE_TAIL_BLOCKS: usize = 2;

/// One mdast-compatible source point. Offsets are Rust UTF-8 byte offsets in
/// the native implementation; line/column semantics are unchanged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MarkdownPoint {
    pub line: usize,
    pub column: usize,
    pub offset: usize,
}

/// Start/end source position of a markdown node.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MarkdownPosition {
    pub start: MarkdownPoint,
    pub end: MarkdownPoint,
}

/// Minimal mdast-compatible node shape used by the incremental algorithm.
/// Grammars may carry additional data in `data`; this unit only requires the
/// type, position, children, and for code nodes the exact `value`.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkdownNode {
    pub node_type: String,
    pub position: Option<MarkdownPosition>,
    pub value: Option<String>,
    pub lang: Option<String>,
    pub meta: Option<String>,
    pub children: Vec<MarkdownNode>,
    pub data: serde_json::Value,
}

impl MarkdownNode {
    pub fn new(node_type: impl Into<String>) -> Self {
        Self {
            node_type: node_type.into(),
            position: None,
            value: None,
            lang: None,
            meta: None,
            children: Vec::new(),
            data: serde_json::Value::Null,
        }
    }

    pub fn code(value: impl Into<String>, position: MarkdownPosition) -> Self {
        let mut node = Self::new("code");
        node.value = Some(value.into());
        node.position = Some(position);
        node
    }

    pub fn is_code(&self) -> bool {
        self.node_type == "code"
    }

    pub fn code_value(&self) -> Option<&str> {
        self.is_code().then_some(self.value.as_deref()).flatten()
    }
}

/// mdast root supplied by the caller's grammar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MarkdownRoot {
    pub children: Vec<MarkdownNode>,
}

/// A top-level mdast block plus a render key stable across chunks.
#[derive(Clone, Debug, PartialEq)]
pub struct PositionedBlock {
    pub node: MarkdownNode,
    pub key: isize,
}

/// One parser update result.
#[derive(Clone, Debug, PartialEq)]
pub struct IncrementalBlocks {
    pub frozen: Vec<PositionedBlock>,
    pub tail: Vec<PositionedBlock>,
    pub generation: u64,
}

/// A block's render key: its absolute source start offset, or a negative
/// tail-local fallback when a position-less grammar is used.
pub fn block_key(node: &MarkdownNode, base: usize, index: usize) -> isize {
    node.position
        .map(|position| (base + position.start.offset) as isize)
        .unwrap_or_else(|| -(index as isize) - 1)
}

#[derive(Clone, Debug)]
struct OpenFenceState {
    marker: char,
    marker_length: usize,
    synthetic_prefix: String,
    code_index: usize,
    frozen: Vec<PositionedBlock>,
    tail: Vec<PositionedBlock>,
    pending_start: usize,
    value_prefix: String,
    end: MarkdownPoint,
    ended_with_carriage_return: bool,
}

/// Return the first line terminator at or after `start`, including a CRLF pair.
pub fn line_terminator_end(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut index = start;
    while index < bytes.len() {
        match bytes[index] {
            b'\n' => return Some(index + 1),
            b'\r' => {
                return Some(if bytes.get(index + 1) == Some(&b'\n') {
                    index + 2
                } else {
                    index + 1
                });
            }
            _ => index += 1,
        }
    }
    None
}

/// Source prefix before the last completed line.
pub fn committable_line_prefix_length(text: &str) -> usize {
    let bytes = text.as_bytes();
    let mut previous_end = 0usize;
    let mut end = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'\n' {
            previous_end = end;
            end = index + 1;
            index += 1;
            continue;
        }
        if byte != b'\r' || index + 1 >= bytes.len() {
            index += 1;
            continue;
        }
        if bytes[index + 1] == b'\n' {
            index += 1;
        }
        previous_end = end;
        end = index + 1;
        index += 1;
    }
    previous_end
}

/// Exact source terminator ending a non-empty committable prefix.
pub fn trailing_line_terminator(text: &str) -> &'static str {
    if text.ends_with("\r\n") {
        "\r\n"
    } else if text.ends_with('\r') {
        "\r"
    } else {
        "\n"
    }
}

/// Whether `text` contains a CommonMark closing fence on one logical line.
pub fn contains_closing_fence(text: &str, marker: char, marker_length: usize) -> bool {
    let bytes = text.as_bytes();
    let marker_byte = marker as u8;
    let mut start = 0usize;
    while start <= bytes.len() {
        let mut end = start;
        while end < bytes.len() && bytes[end] != b'\n' && bytes[end] != b'\r' {
            end += 1;
        }
        let line = &text[start..end];
        let line_bytes = line.as_bytes();
        let mut indent = 0usize;
        while indent < 3 && line_bytes.get(indent) == Some(&b' ') {
            indent += 1;
        }
        let mut run = indent;
        while line_bytes.get(run) == Some(&marker_byte) {
            run += 1;
        }
        if run - indent >= marker_length
            && line[run..].chars().all(|char| char == ' ' || char == '\t')
        {
            return true;
        }
        if end == bytes.len() {
            return false;
        }
        start = if bytes[end] == b'\r' && bytes.get(end + 1) == Some(&b'\n') {
            end + 2
        } else {
            end + 1
        };
    }
    false
}

/// Advance a point across one append while treating a split CRLF as one line ending.
pub fn advance_point(
    point: MarkdownPoint,
    appended: &str,
    preceded_by_carriage_return: bool,
) -> MarkdownPoint {
    let mut line = point.line;
    let mut column = point.column;
    let mut after_carriage_return = preceded_by_carriage_return;
    for char in appended.chars() {
        if char == '\n' {
            if !after_carriage_return {
                line += 1;
            }
            column = 1;
            after_carriage_return = false;
            continue;
        }
        if char == '\r' {
            line += 1;
            column = 1;
            after_carriage_return = true;
            continue;
        }
        column += 1;
        after_carriage_return = false;
    }
    MarkdownPoint {
        line,
        column,
        offset: point.offset + appended.len(),
    }
}

/// Append-only incremental parser over a caller-supplied grammar. One instance
/// accumulates one streaming document; non-append input resets it.
pub struct IncrementalMarkdownParser {
    parse: Box<dyn Fn(&str) -> MarkdownRoot>,
    prev_text: String,
    tail_start: usize,
    frozen: Vec<PositionedBlock>,
    generation: u64,
    cached: Option<IncrementalBlocks>,
    open_fence: Option<OpenFenceState>,
}

impl IncrementalMarkdownParser {
    pub fn new(parse: impl Fn(&str) -> MarkdownRoot + 'static) -> Self {
        Self {
            parse: Box::new(parse),
            prev_text: String::new(),
            tail_start: 0,
            frozen: Vec::new(),
            generation: 0,
            cached: None,
            open_fence: None,
        }
    }

    fn fence_value(&self, synthetic_prefix: &str, text: &str) -> Option<String> {
        let root = (self.parse)(&format!("{synthetic_prefix}{text}"));
        if root.children.len() != 1 {
            return None;
        }
        root.children[0].code_value().map(str::to_string)
    }

    fn open_fence_state(
        &self,
        text: &str,
        base: usize,
        tail: &[PositionedBlock],
        frozen: &[PositionedBlock],
    ) -> Option<OpenFenceState> {
        let code_index = tail.len().checked_sub(1)?;
        let block = tail.get(code_index)?;
        if !block.node.is_code() {
            return None;
        }
        let node = &block.node;
        let position = node.position?;
        let start_offset = position.start.offset;
        if base + position.end.offset != text.len() {
            return None;
        }
        let source = &text[base..];
        let previous_lf = source[..start_offset].rfind('\n');
        let previous_cr = source[..start_offset].rfind('\r');
        let line_start = previous_lf.max(previous_cr).map_or(0, |index| index + 1);
        let terminator_end = line_terminator_end(source, start_offset)?;
        if terminator_end == source.len() && source.ends_with('\r') {
            return None;
        }
        let opening_line = source[line_start..terminator_end]
            .trim_end_matches(|character| character == '\r' || character == '\n');
        let opening_bytes = opening_line.as_bytes();
        let mut indent_len = 0usize;
        while indent_len < 3 && opening_bytes.get(indent_len) == Some(&b' ') {
            indent_len += 1;
        }
        let marker = match opening_bytes.get(indent_len) {
            Some(b'`') => '`',
            Some(b'~') => '~',
            _ => return None,
        };
        let mut marker_end = indent_len;
        while opening_bytes.get(marker_end) == Some(&(marker as u8)) {
            marker_end += 1;
        }
        let marker_length = marker_end - indent_len;
        if marker_length < 3 || line_start + indent_len != start_offset {
            return None;
        }
        let content_start = base + terminator_end;
        let content = &text[content_start..];
        if contains_closing_fence(content, marker, marker_length) {
            return None;
        }
        let indent = &opening_line[..indent_len];
        let run = &opening_line[indent_len..marker_end];
        let synthetic_prefix = format!("{indent}{run}\n");
        let stable_length = committable_line_prefix_length(content);
        let stable_value = if stable_length == 0 {
            String::new()
        } else {
            self.fence_value(&synthetic_prefix, &content[..stable_length])?
        };
        let pending_start = content_start + stable_length;
        let stable_source = &content[..stable_length];
        let value_prefix = if stable_length == 0 {
            String::new()
        } else {
            format!("{stable_value}{}", trailing_line_terminator(stable_source))
        };
        let pending_value = self.fence_value(&synthetic_prefix, &text[pending_start..])?;
        if format!("{value_prefix}{pending_value}") != node.value.as_deref().unwrap_or("") {
            return None;
        }
        Some(OpenFenceState {
            marker,
            marker_length,
            synthetic_prefix,
            code_index,
            frozen: frozen.to_vec(),
            tail: tail.to_vec(),
            pending_start,
            value_prefix,
            end: position.end,
            ended_with_carriage_return: text.ends_with('\r'),
        })
    }

    fn update_open_fence(
        &mut self,
        state: &OpenFenceState,
        text: &str,
        previous_text: &str,
    ) -> Option<IncrementalBlocks> {
        let pending = &text[state.pending_start..];
        if contains_closing_fence(pending, state.marker, state.marker_length) {
            return None;
        }
        let pending_value = self.fence_value(&state.synthetic_prefix, pending)?;
        let stable_length = committable_line_prefix_length(pending);
        let stable_value = if stable_length == 0 {
            String::new()
        } else {
            self.fence_value(&state.synthetic_prefix, &pending[..stable_length])?
        };
        let block = state.tail.get(state.code_index)?;
        let previous_node = &block.node;
        let previous_position = previous_node.position?;
        let end = advance_point(
            state.end,
            &text[previous_text.len()..],
            state.ended_with_carriage_return,
        );
        let mut node = previous_node.clone();
        node.value = Some(format!("{}{}", state.value_prefix, pending_value));
        node.position = Some(MarkdownPosition {
            start: previous_position.start,
            end,
        });
        let tail = state
            .tail
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                if index == state.code_index {
                    PositionedBlock {
                        node: node.clone(),
                        key: entry.key,
                    }
                } else {
                    entry.clone()
                }
            })
            .collect::<Vec<_>>();
        let cached = IncrementalBlocks {
            frozen: state.frozen.clone(),
            tail: tail.clone(),
            generation: self.generation,
        };
        self.open_fence = Some(OpenFenceState {
            tail,
            pending_start: state.pending_start + stable_length,
            value_prefix: if stable_length == 0 {
                state.value_prefix.clone()
            } else {
                format!(
                    "{}{}{}",
                    state.value_prefix,
                    stable_value,
                    trailing_line_terminator(&pending[..stable_length])
                )
            },
            end,
            ended_with_carriage_return: text.ends_with('\r'),
            ..state.clone()
        });
        Some(cached)
    }

    /// Fold the current accumulated text and return the frozen/tail split.
    /// Idempotent for identical input.
    pub fn update(&mut self, text: &str) -> IncrementalBlocks {
        if self.cached.is_some() && text == self.prev_text {
            return self.cached.clone().expect("cached checked");
        }
        if !text.starts_with(&self.prev_text) {
            self.prev_text.clear();
            self.tail_start = 0;
            self.frozen.clear();
            self.open_fence = None;
            self.generation += 1;
        }
        let previous_text = self.prev_text.clone();
        if !previous_text.is_empty() && self.open_fence.is_some() {
            let state = self.open_fence.clone().expect("open fence checked");
            if let Some(incremental) = self.update_open_fence(&state, text, &previous_text) {
                self.prev_text = text.to_string();
                self.cached = Some(incremental.clone());
                return incremental;
            }
            self.open_fence = None;
        }
        self.prev_text = text.to_string();
        let base = self.tail_start;
        let blocks = (self.parse)(&text[base..]).children;
        let mut first_unstable = blocks.len().saturating_sub(UNSTABLE_TAIL_BLOCKS);
        if first_unstable > 0 {
            let cut_end = blocks
                .get(first_unstable - 1)
                .and_then(|node| node.position)
                .map(|position| position.end.offset);
            match cut_end {
                None => first_unstable = 0,
                Some(cut_end) => {
                    for node in blocks[..first_unstable].iter() {
                        let key = block_key(node, base, self.frozen.len());
                        self.frozen.push(PositionedBlock {
                            node: node.clone(),
                            key,
                        });
                    }
                    self.tail_start = base + cut_end;
                }
            }
        }
        let tail = blocks[first_unstable..]
            .iter()
            .enumerate()
            .map(|(index, node)| PositionedBlock {
                node: node.clone(),
                key: block_key(node, base, index),
            })
            .collect::<Vec<_>>();
        self.cached = Some(IncrementalBlocks {
            frozen: self.frozen.clone(),
            tail: tail.clone(),
            generation: self.generation,
        });
        self.open_fence = self.open_fence_state(
            text,
            base,
            &tail,
            &self.cached.as_ref().expect("cached").frozen,
        );
        self.cached.clone().expect("cached")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(line: usize, column: usize, offset: usize) -> MarkdownPoint {
        MarkdownPoint {
            line,
            column,
            offset,
        }
    }

    fn simple_parse(text: &str) -> MarkdownRoot {
        // Test grammar: recognizes one fence starting at the beginning and
        // otherwise one paragraph per blank-line-separated block.
        if let Some(rest) = text.strip_prefix("```") {
            let first_end = line_terminator_end(text, 0).unwrap_or(text.len());
            let mut value = text[first_end..].to_string();
            let mut end_offset = text.len();
            if let Some(close) = value.find("\n```") {
                value.truncate(close + 1);
                end_offset = first_end + close + 4;
            }
            let _ = rest;
            let node = MarkdownNode::code(
                value,
                MarkdownPosition {
                    start: point(1, 1, 0),
                    end: point(1, 1, end_offset),
                },
            );
            return MarkdownRoot {
                children: vec![node],
            };
        }
        let mut children = Vec::new();
        let mut start = 0usize;
        for part in text.split_inclusive("\n\n") {
            let end = start + part.len();
            let mut node = MarkdownNode::new("paragraph");
            node.position = Some(MarkdownPosition {
                start: point(1, 1, start),
                end: point(1, 1, end),
            });
            node.value = Some(part.trim().to_string());
            children.push(node);
            start = end;
        }
        if start < text.len() {
            let mut node = MarkdownNode::new("paragraph");
            node.position = Some(MarkdownPosition {
                start: point(1, 1, start),
                end: point(1, 1, text.len()),
            });
            node.value = Some(text[start..].trim().to_string());
            children.push(node);
        }
        MarkdownRoot { children }
    }

    #[test]
    fn line_scanning_matches_source_edge_cases() {
        assert_eq!(line_terminator_end("ab\ncd", 0), Some(3));
        assert_eq!(line_terminator_end("ab\r\ncd", 0), Some(4));
        assert_eq!(committable_line_prefix_length("a\n"), 0);
        assert_eq!(committable_line_prefix_length("a\nb\n"), 2);
        assert_eq!(committable_line_prefix_length("a\r\nb\r\n"), 3);
        assert!(contains_closing_fence("x\n  ```   \n", '`', 3));
        assert!(!contains_closing_fence("x\n  ``` y\n", '`', 3));
    }

    #[test]
    fn freeze_keys_are_stable_prefixes() {
        let mut parser = IncrementalMarkdownParser::new(simple_parse);
        let mut text = String::new();
        let mut previous = Vec::new();
        for index in 0..8 {
            text.push_str(&format!("paragraph {index}\n\n"));
            let result = parser.update(&text);
            let keys = result
                .frozen
                .iter()
                .map(|block| block.key)
                .collect::<Vec<_>>();
            assert!(keys.len() >= previous.len());
            assert_eq!(&keys[..previous.len()], previous.as_slice());
            previous = keys;
        }
        assert!(!previous.is_empty());
    }

    #[test]
    fn divergence_resets_generation_and_cache_is_idempotent() {
        let mut parser = IncrementalMarkdownParser::new(simple_parse);
        parser.update("one\n\ntwo\n\nthree\n\nfour");
        let first = parser.update("one\n\ntwo\n\nthree\n\nfour");
        let reset = parser.update("other");
        assert_eq!(first.generation, 0);
        assert_eq!(reset.generation, 1);
    }
}
