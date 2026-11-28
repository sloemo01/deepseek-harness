//! Platform-neutral composer document runtime (`input/editor/runtime.ts`).
//!
//! Lexical's browser node tree is represented by its three observable text
//! projections and the atomic-node operations the composer owns. Coordinates
//! remain UTF-16 code units exactly as in the browser editor. GPUI adapters
//! render this document natively; no DOM, JavaScript, or browser selection is
//! required for the behavioral model.

use crate::units::u117a::draft::{format_quote_text, utf16_len, utf16_slice};
use crate::units::u117a::draft_editor::{
    DraftQuote, DraftReference, EditSelection, Occurrence, QuoteSummary, ReferenceInsert,
};
use crate::units::u121a::contract_input::CommandClaim;

/// Detect-projection stand-in for one atomic chip.
pub const ATOMIC_CHAR: char = '\u{fffc}';
/// Undo merge window for contiguous typing, in milliseconds.
pub const HISTORY_MERGE_DELAY_MS: u64 = 1000;
/// Editor update tag used when submitted content is cleared.
pub const DRAFT_SUBMITTED_TAG: &str = "dsh-draft-submitted";

fn sanitize_external_text(text: &str) -> String {
    text.chars()
        .filter(|ch| !matches!(*ch, '\u{e100}'..='\u{e11d}' | '\u{fffc}'))
        .collect()
}

fn byte_index_at_utf16(text: &str, offset: usize) -> Option<usize> {
    if offset == 0 {
        return Some(0);
    }
    let mut position = 0usize;
    for (byte, ch) in text.char_indices() {
        if position == offset {
            return Some(byte);
        }
        position += ch.len_utf16();
        if position > offset {
            return None;
        }
    }
    (position == offset).then_some(text.len())
}

fn replace_utf16_range(text: &str, start: usize, end: usize, replacement: &str) -> Option<String> {
    let a = byte_index_at_utf16(text, start)?;
    let b = byte_index_at_utf16(text, end)?;
    let mut out = String::with_capacity(text.len() + replacement.len());
    out.push_str(&text[..a]);
    out.push_str(replacement);
    out.push_str(&text[b..]);
    Some(out)
}

/// Reference chip node data.
#[derive(Clone, Debug, PartialEq)]
pub struct ReferenceNodeData {
    pub key: u64,
    pub occurrence_id: u64,
    pub reference: ReferenceInsert,
    pub invalid: bool,
}

/// Command chip node data.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandNodeData {
    pub key: u64,
    pub claim: CommandClaim,
}

/// Atomic quote node data.
#[derive(Clone, Debug, PartialEq)]
pub struct QuoteNodeData {
    pub key: u64,
    pub text: String,
    pub summary: Option<QuoteSummary>,
}

/// Inline composer node. Plain text may contain hard newlines; paragraph
/// boundaries are observationally identical in every projection owned here.
#[derive(Clone, Debug, PartialEq)]
pub enum ComposerNode {
    Text(String),
    Reference(ReferenceNodeData),
    Command(CommandNodeData),
    Quote(QuoteNodeData),
}

impl ComposerNode {
    fn detect_len(&self) -> usize {
        match self {
            Self::Text(text) => utf16_len(text),
            Self::Reference(_) | Self::Command(_) | Self::Quote(_) => 1,
        }
    }

    fn clipboard_len(&self) -> usize {
        match self {
            Self::Text(text) => utf16_len(text),
            Self::Reference(node) => utf16_len(&node.reference.clipboard_text),
            Self::Command(node) => utf16_len(node.claim.token.trim_end()),
            Self::Quote(node) => utf16_len(&format_quote_text(&node.text)),
        }
    }

    fn key(&self) -> Option<u64> {
        match self {
            Self::Text(_) => None,
            Self::Reference(node) => Some(node.key),
            Self::Command(node) => Some(node.key),
            Self::Quote(node) => Some(node.key),
        }
    }
}

/// Committed editor projection consumed by the shell every update.
#[derive(Clone, Debug, PartialEq)]
pub struct EditorProjection {
    pub detect_text: String,
    pub clipboard_text: String,
    pub occurrences: Vec<Occurrence>,
    pub quotes: Vec<DraftQuote>,
    pub selection: Option<EditSelection>,
    pub caret: Option<usize>,
    pub command: Option<CommandClaim>,
}

impl Default for EditorProjection {
    fn default() -> Self {
        Self {
            detect_text: String::new(),
            clipboard_text: String::new(),
            occurrences: Vec::new(),
            quotes: Vec::new(),
            selection: None,
            caret: None,
            command: None,
        }
    }
}

/// Half-open range in detect-projection UTF-16 coordinates.
pub type DetectSpan = EditSelection;

/// One segment in the projection walk, exposed for keymap/caret logic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProjectionSegment {
    pub node_index: usize,
    pub detect_start: usize,
    pub detect_len: usize,
    pub clipboard_start: usize,
    pub clipboard_len: usize,
    pub atomic: bool,
}

/// Fold one clipboard-projection offset to its detect-projection twin. Offsets
/// inside a chip expansion snap to the chip's trailing edge.
pub fn detect_offset_of_clipboard_offset(
    segments: &[ProjectionSegment],
    clipboard_offset: usize,
) -> usize {
    for segment in segments {
        let end = segment.clipboard_start + segment.clipboard_len;
        if clipboard_offset > end {
            continue;
        }
        if clipboard_offset == end || segment.atomic {
            return segment.detect_start + segment.detect_len;
        }
        return segment.detect_start + (clipboard_offset - segment.clipboard_start);
    }
    segments
        .last()
        .map(|segment| segment.detect_start + segment.detect_len)
        .unwrap_or(0)
}

/// Model callbacks read at editor registration/update points. Native adapters
/// implement this small surface rather than Lexical's DOM listener registry.
pub trait DraftEditorRuntimeDeps: Send {
    fn on_update(&mut self) {}
    fn quote_remove_label(&self) -> String {
        String::new()
    }
    fn open_reference(&mut self, _source: Option<&str>, _reference: &ReferenceInsert) -> bool {
        false
    }
}

/// One model-owned editor. Registration/disposal remains with its model.
pub struct DraftEditorRuntime {
    nodes: Vec<ComposerNode>,
    selection: Option<EditSelection>,
    projected: EditorProjection,
    next_node_key: u64,
    next_occurrence_id: u64,
    undo_baseline: Option<EditorDocumentSnapshot>,
    history_len: usize,
    focus_requested: bool,
}

/// Immutable semantic document state used for undo baselines/restoration.
#[derive(Clone, Debug, PartialEq)]
pub struct EditorDocumentSnapshot {
    pub nodes: Vec<ComposerNode>,
    pub selection: Option<EditSelection>,
}

impl Default for DraftEditorRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl DraftEditorRuntime {
    pub fn new() -> Self {
        let mut runtime = Self {
            nodes: Vec::new(),
            selection: None,
            projected: EditorProjection::default(),
            next_node_key: 0,
            next_occurrence_id: 0,
            undo_baseline: None,
            history_len: 0,
            focus_requested: false,
        };
        runtime.refresh_projection();
        runtime
    }

    fn alloc_key(&mut self) -> u64 {
        self.next_node_key += 1;
        self.next_node_key
    }

    fn alloc_occurrence(&mut self) -> u64 {
        self.next_occurrence_id += 1;
        self.next_occurrence_id
    }

    /// The latest committed projection.
    pub fn projection(&self) -> &EditorProjection {
        &self.projected
    }

    /// The immutable inline node sequence for GPUI presentation adapters.
    pub fn nodes(&self) -> &[ComposerNode] {
        &self.nodes
    }

    /// Re-project the committed document and return the preceding projection.
    pub fn refresh_projection(&mut self) -> EditorProjection {
        let previous = self.projected.clone();
        let mut detect = String::new();
        let mut clipboard = String::new();
        let mut occurrences = Vec::new();
        let mut quotes = Vec::new();
        let mut command = None;
        for (index, node) in self.nodes.iter().enumerate() {
            let clipboard_start = utf16_len(&clipboard);
            match node {
                ComposerNode::Text(text) => {
                    detect.push_str(text);
                    clipboard.push_str(text);
                }
                ComposerNode::Reference(node) => {
                    detect.push(ATOMIC_CHAR);
                    clipboard.push_str(&node.reference.clipboard_text);
                    occurrences.push(Occurrence {
                        occurrence_id: node.occurrence_id,
                        source: node.reference.source.clone(),
                        ref_id: node.reference.ref_id.clone(),
                        offset: clipboard_start,
                        length: utf16_len(&node.reference.clipboard_text),
                        label: node.reference.label.clone(),
                        appearance: node.reference.appearance,
                        clipboard_text: node.reference.clipboard_text.clone(),
                        invalid: node.invalid.then_some(true),
                    });
                }
                ComposerNode::Command(node) => {
                    detect.push(ATOMIC_CHAR);
                    clipboard.push_str(node.claim.token.trim_end());
                    if index == 0 {
                        command = Some(node.claim.clone());
                    }
                }
                ComposerNode::Quote(node) => {
                    detect.push(ATOMIC_CHAR);
                    let text = format_quote_text(&node.text);
                    clipboard.push_str(&text);
                    quotes.push(DraftQuote {
                        offset: clipboard_start,
                        length: utf16_len(&text),
                        text: node.text.clone(),
                        summary: node.summary.clone(),
                    });
                }
            }
        }
        self.projected = EditorProjection {
            detect_text: detect,
            clipboard_text: clipboard,
            occurrences,
            quotes,
            selection: self.selection,
            caret: self.selection.and_then(|selection| {
                (selection.start == selection.end).then_some(selection.start)
            }),
            command,
        };
        previous
    }

    fn commit(&mut self) {
        self.refresh_projection();
    }

    /// Document-end caret used when no live selection exists.
    pub fn caret_span(&self) -> EditSelection {
        self.projection.selection.unwrap_or(EditSelection {
            start: utf16_len(&self.projection.detect_text),
            end: utf16_len(&self.projection.detect_text),
        })
    }

    /// Projection segments in document order.
    pub fn segments(&self) -> Vec<ProjectionSegment> {
        let mut out = Vec::with_capacity(self.nodes.len());
        let mut detect = 0usize;
        let mut clipboard = 0usize;
        for (node_index, node) in self.nodes.iter().enumerate() {
            let detect_len = node.detect_len();
            let clipboard_len = node.clipboard_len();
            out.push(ProjectionSegment {
                node_index,
                detect_start: detect,
                detect_len,
                clipboard_start: clipboard,
                clipboard_len,
                atomic: !matches!(node, ComposerNode::Text(_)),
            });
            detect += detect_len;
            clipboard += clipboard_len;
        }
        out
    }

    /// Select one detect span. Out-of-range or surrogate-splitting positions do not map.
    pub fn select_detect_span(&mut self, span: DetectSpan) -> bool {
        if span.start > span.end || span.end > utf16_len(&self.projected.detect_text) {
            return false;
        }
        self.selection = Some(span);
        self.commit();
        true
    }

    fn push_text_node(nodes: &mut Vec<ComposerNode>, text: String) {
        if text.is_empty() {
            return;
        }
        if let Some(ComposerNode::Text(previous)) = nodes.last_mut() {
            previous.push_str(&text);
        } else {
            nodes.push(ComposerNode::Text(text));
        }
    }

    /// Replace one detect span with plain text (empty text deletes it).
    pub fn replace_text(&mut self, span: DetectSpan, text: &str) -> bool {
        let len = utf16_len(text);
        let replacement = if text.is_empty() {
            Vec::new()
        } else {
            vec![ComposerNode::Text(text.to_string())]
        };
        let applied = self.replace_detect_span_with_nodes(span, replacement);
        applied
    }

    pub fn replace_detect_span_with_nodes(
        &mut self,
        span: DetectSpan,
        replacement: Vec<ComposerNode>,
    ) -> bool {
        let replacement_len = replacement
            .iter()
            .map(ComposerNode::detect_len)
            .sum::<usize>();
        if span.start > span.end || span.end > utf16_len(&self.projected.detect_text) {
            return false;
        }
        let mut out = Vec::new();
        let mut inserted = false;
        let mut position = 0usize;
        for node in self.nodes.clone() {
            let len = node.detect_len();
            let node_start = position;
            let node_end = position + len;
            position = node_end;

            if span.start == span.end {
                if !inserted && span.start == node_start {
                    out.extend(replacement.clone());
                    inserted = true;
                }
                if !inserted
                    && matches!(node, ComposerNode::Text(_))
                    && span.start > node_start
                    && span.start < node_end
                {
                    if let ComposerNode::Text(text) = &node {
                        let relative = span.start - node_start;
                        let Some(prefix) = utf16_slice(text, 0, relative) else {
                            return false;
                        };
                        let Some(suffix) = utf16_slice(text, relative, utf16_len(text)) else {
                            return false;
                        };
                        Self::push_text_node(&mut out, prefix);
                        out.extend(replacement.clone());
                        Self::push_text_node(&mut out, suffix);
                        inserted = true;
                        continue;
                    }
                }
                out.push(node);
                continue;
            }

            let overlaps = node_end > span.start && node_start < span.end;
            if !overlaps {
                if !inserted && node_start >= span.end {
                    out.extend(replacement.clone());
                    inserted = true;
                }
                out.push(node);
                continue;
            }
            match node {
                ComposerNode::Text(text) => {
                    let relative_start = span.start.saturating_sub(node_start).min(len);
                    let relative_end = if span.end >= node_end {
                        len
                    } else {
                        span.end - node_start
                    };
                    let Some(prefix) = utf16_slice(&text, 0, relative_start) else {
                        return false;
                    };
                    let Some(suffix) = utf16_slice(&text, relative_end, len) else {
                        return false;
                    };
                    Self::push_text_node(&mut out, prefix);
                    if !inserted {
                        out.extend(replacement.clone());
                        inserted = true;
                    }
                    Self::push_text_node(&mut out, suffix);
                }
                ComposerNode::Reference(_) | ComposerNode::Command(_) | ComposerNode::Quote(_) => {
                    if (span.start > node_start && span.start < node_end)
                        || (span.end > node_start && span.end < node_end)
                    {
                        return false;
                    }
                    if !inserted && span.start == node_start {
                        out.extend(replacement.clone());
                        inserted = true;
                    }
                }
            }
        }
        if !inserted {
            out.extend(replacement);
        }
        self.nodes = out;
        self.selection = Some(EditSelection {
            start: span.start + replacement_len,
            end: span.start + replacement_len,
        });
        self.commit();
        true
    }

    fn reference_node(&mut self, reference: ReferenceInsert) -> ComposerNode {
        ComposerNode::Reference(ReferenceNodeData {
            key: self.alloc_key(),
            occurrence_id: self.alloc_occurrence(),
            reference,
            invalid: false,
        })
    }

    fn command_node(&mut self, claim: CommandClaim) -> ComposerNode {
        ComposerNode::Command(CommandNodeData {
            key: self.alloc_key(),
            claim,
        })
    }

    fn quote_node(&mut self, text: String, summary: Option<QuoteSummary>) -> ComposerNode {
        ComposerNode::Quote(QuoteNodeData {
            key: self.alloc_key(),
            text,
            summary,
        })
    }

    /// Replace the whole draft; placeholder-sanitized, caret at end, merged
    /// into history unless `undoable` creates its own step.
    pub fn set_draft(&mut self, text: &str, undoable: bool) {
        let clean = sanitize_external_text(text);
        if clean == self.projection.clipboard_text
            && self.projection.occurrences.is_empty()
            && self.projection.quotes.is_empty()
        {
            return;
        }
        if undoable {
            self.keep_undo_baseline();
        }
        self.nodes.clear();
        if !clean.is_empty() {
            self.nodes.push(ComposerNode::Text(clean));
        }
        let end = utf16_len(&self.nodes_text_detect());
        self.selection = Some(EditSelection { start: end, end });
        self.commit();
    }

    fn nodes_text_detect(&self) -> String {
        let mut text = String::new();
        for node in &self.nodes {
            match node {
                ComposerNode::Text(part) => text.push_str(part),
                _ => text.push(ATOMIC_CHAR),
            }
        }
        text
    }

    /// Add plain text after the current draft as new paragraphs.
    pub fn append_draft(&mut self, text: &str) {
        let clean = sanitize_external_text(text);
        if clean.is_empty() {
            return;
        }
        if self.projection.clipboard_text.is_empty() && self.projection.occurrences.is_empty() {
            self.set_draft(&clean, false);
            return;
        }
        self.nodes.push(ComposerNode::Text(format!("\n{clean}")));
        let end = utf16_len(&self.nodes_text_detect());
        self.selection = Some(EditSelection { start: end, end });
        self.commit();
    }

    /// Insert pasted plain text over the current selection.
    pub fn paste(&mut self, text: &str) -> bool {
        let clean = sanitize_external_text(text);
        if clean.is_empty() {
            return false;
        }
        self.replace_detect_span_with_nodes(self.caret_span(), vec![ComposerNode::Text(clean)])
    }

    /// Replace a mapped span without model phase/revision guards.
    pub fn replace_text_span(&mut self, span: DetectSpan, text: &str) -> bool {
        self.replace_text(span, text)
    }

    /// Insert asynchronous text as one independent undo operation.
    pub fn insert_async_text(&mut self, span: DetectSpan, text: &str) -> bool {
        self.replace_text(span, &sanitize_external_text(text))
    }

    /// Insert a reference chip with the existing trailing-space rule.
    pub fn insert_reference(
        &mut self,
        span: DetectSpan,
        reference: ReferenceInsert,
        tail: &str,
    ) -> bool {
        let mut nodes = vec![self.reference_node(reference)];
        if tail != " " {
            nodes.push(ComposerNode::Text(" ".into()));
        }
        self.replace_detect_span_with_nodes(span, nodes)
    }

    /// Replace a span with a command chip followed by its argument separator
    /// unless that separator already follows.
    pub fn insert_command(
        &mut self,
        span: DetectSpan,
        claim: CommandClaim,
        tail: &str,
        _merge_history: bool,
    ) -> bool {
        let separator = claim.token[claim.token.trim_end().len()..].to_string();
        let mut nodes = vec![self.command_node(claim)];
        if !separator.is_empty() && !tail.starts_with(separator.chars().next().unwrap_or(' ')) {
            nodes.push(ComposerNode::Text(separator));
        }
        self.replace_detect_span_with_nodes(span, nodes)
    }

    /// Insert an ordered file-reference batch after the live selection without deleting it.
    pub fn insert_file_references(&mut self, references: &[ReferenceInsert]) -> bool {
        if references.is_empty() {
            return true;
        }
        let at = self
            .projection
            .selection
            .map(|s| s.end)
            .unwrap_or_else(|| utf16_len(&self.projection.detect_text));
        let before = utf16_slice(&self.projection.detect_text, 0, at).unwrap_or_default();
        let mut nodes = Vec::new();
        if !before.is_empty() && !before.chars().next_back().is_some_and(char::is_whitespace) {
            nodes.push(ComposerNode::Text(" ".into()));
        }
        for reference in references {
            nodes.push(self.reference_node(reference.clone()));
            nodes.push(ComposerNode::Text(" ".into()));
        }
        self.replace_detect_span_with_nodes(EditSelection { start: at, end: at }, nodes)
    }

    /// Insert one quote after the retained selection as an independent undo edit.
    pub fn insert_quote(&mut self, text: &str, summary: Option<QuoteSummary>) -> bool {
        if text.trim().is_empty() {
            return false;
        }
        let at = self
            .projection
            .selection
            .map(|s| s.end)
            .unwrap_or_else(|| utf16_len(&self.projection.detect_text));
        let nodes = vec![
            self.quote_node(text.to_string(), summary),
            ComposerNode::Text(" ".into()),
        ];
        self.replace_detect_span_with_nodes(EditSelection { start: at, end: at }, nodes)
    }

    /// Remove one quote node and leave the caret at its former position.
    pub fn remove_quote(&mut self, key: u64) -> bool {
        let Some(index) = self
            .nodes
            .iter()
            .position(|node| matches!(node, ComposerNode::Quote(q) if q.key == key))
        else {
            return false;
        };
        let detect_at = self.nodes[..index]
            .iter()
            .map(ComposerNode::detect_len)
            .sum::<usize>();
        let remove_separator = match self.nodes.get(index + 1) {
            Some(ComposerNode::Text(next)) if next.starts_with(' ') => {
                let rest = next[1..].to_string();
                Some(rest)
            }
            _ => None,
        };
        if let Some(rest) = remove_separator {
            if rest.is_empty() {
                self.nodes.remove(index + 1);
            } else if let Some(ComposerNode::Text(next)) = self.nodes.get_mut(index + 1) {
                *next = rest;
            }
        }
        self.nodes.remove(index);
        let caret = detect_at.min(utf16_len(&self.nodes_text_detect()));
        self.selection = Some(EditSelection {
            start: caret,
            end: caret,
        });
        self.focus_requested = true;
        self.commit();
        true
    }

    /// Whether focus was requested by quote removal; GPUI consumes this edge.
    pub fn take_focus_request(&mut self) -> bool {
        std::mem::take(&mut self.focus_requested)
    }

    /// Delete the quote immediately beside one collapsed caret.
    pub fn delete_adjacent_quote(&mut self, backward: bool) -> bool {
        let Some(caret) = self.projection.caret else {
            return false;
        };
        let segments = self.segments();
        let candidate = if backward {
            segments.iter().find(|segment| {
                segment.atomic && segment.detect_start + segment.detect_len == caret
            })
        } else {
            segments
                .iter()
                .find(|segment| segment.atomic && segment.detect_start == caret)
        };
        if let Some(segment) = candidate
            && let Some(key) = self.nodes[segment.node_index].key()
            && matches!(&self.nodes[segment.node_index], ComposerNode::Quote(_))
        {
            return self.remove_quote(key);
        }
        if backward {
            // Browser-backed Lexical also treats a caret at offset 1 of the
            // single-space separator after a quote as quote-adjacent.
            for segment in segments.iter().filter(|s| s.atomic) {
                if segment.detect_start + segment.detect_len + 1 != caret {
                    continue;
                }
                if let Some(ComposerNode::Quote(_)) = self.nodes.get(segment.node_index)
                    && let Some(ComposerNode::Text(text)) = self.nodes.get(segment.node_index + 1)
                    && text.starts_with(' ')
                    && let Some(key) = self.nodes[segment.node_index].key()
                {
                    return self.remove_quote(key);
                }
            }
        }
        false
    }

    /// Clear committed content using the shell's suffix decision inside one commit.
    pub fn clear_committed_draft(&mut self, prefix_length: impl FnOnce(&str) -> Option<usize>) {
        let clipboard = self.projection.clipboard_text.clone();
        if let Some(length) = prefix_length(&clipboard) {
            let end = detect_offset_of_clipboard_offset(&self.segments(), length);
            let _ = self.replace_text(EditSelection { start: 0, end }, "");
        } else {
            self.nodes.clear();
            self.selection = Some(EditSelection { start: 0, end: 0 });
            self.commit();
        }
    }

    /// Import semantic content with fresh reference/quote nodes.
    pub fn restore_draft(
        &mut self,
        draft: &str,
        occurrences: &[DraftReference],
        quotes: &[DraftQuote],
        _remove_label: &str,
    ) {
        enum RestoreSpan<'a> {
            Reference(&'a DraftReference),
            Quote(&'a DraftQuote),
        }
        impl RestoreSpan<'_> {
            fn offset(&self) -> usize {
                match self {
                    Self::Reference(value) => value.offset,
                    Self::Quote(value) => value.offset,
                }
            }
        }

        self.nodes.clear();
        let mut cursor = 0usize;
        let mut spans: Vec<RestoreSpan<'_>> = occurrences
            .iter()
            .map(RestoreSpan::Reference)
            .chain(quotes.iter().map(RestoreSpan::Quote))
            .collect();
        spans.sort_by_key(RestoreSpan::offset);
        for span in spans {
            let offset = span.offset();
            if offset < cursor {
                continue;
            }
            if let Some(text) = utf16_slice(draft, cursor, offset) {
                Self::push_text_node(&mut self.nodes, sanitize_external_text(&text));
            }
            match span {
                RestoreSpan::Reference(reference) => {
                    let insert = ReferenceInsert {
                        source: reference.source.clone(),
                        ref_id: reference.ref_id.clone(),
                        label: reference.label.clone(),
                        appearance: reference.appearance,
                        clipboard_text: reference.clipboard_text.clone(),
                    };
                    let mut node = self.reference_node(insert);
                    if let ComposerNode::Reference(data) = &mut node {
                        data.invalid = reference.invalid == Some(true);
                    }
                    self.nodes.push(node);
                    cursor = reference.offset + reference.length;
                }
                RestoreSpan::Quote(quote) => {
                    let node = self.quote_node(quote.text.clone(), quote.summary.clone());
                    self.nodes.push(node);
                    cursor = quote.offset + quote.length;
                }
            }
        }
        if let Some(text) = utf16_slice(draft, cursor, utf16_len(draft)) {
            Self::push_text_node(&mut self.nodes, sanitize_external_text(&text));
        }
        let end = utf16_len(&self.nodes_text_detect());
        self.selection = Some(EditSelection { start: end, end });
        self.commit();
    }

    /// Make the current document the undo target of the next pushed step.
    pub fn keep_undo_baseline(&mut self) {
        if self.undo_baseline.is_none() {
            self.undo_baseline = Some(EditorDocumentSnapshot {
                nodes: self.nodes.clone(),
                selection: self.selection,
            });
        }
    }

    /// Cut undo history after a committed clear or restoration.
    pub fn clear_history(&mut self) {
        self.undo_baseline = None;
        self.history_len = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u117a::draft_editor::ReferenceAppearance;

    fn reference(text: &str) -> ReferenceInsert {
        ReferenceInsert {
            source: "reference".into(),
            ref_id: text.into(),
            label: text.into(),
            appearance: Some(ReferenceAppearance::File),
            clipboard_text: text.into(),
        }
    }

    #[test]
    fn sanitizes_reference_placeholders_from_external_text() {
        assert_eq!(sanitize_external_text("a\u{fffc}\u{e100}b"), "ab");
    }

    #[test]
    fn draft_text_projects_and_replaces_in_utf16_coordinates() {
        let mut editor = DraftEditorRuntime::new();
        editor.set_draft("a🐳b", false);
        assert_eq!(utf16_len(&editor.projection().detect_text), 4);
        assert!(editor.replace_text(EditSelection { start: 1, end: 3 }, "x"));
        assert_eq!(editor.projection().clipboard_text, "axb");
    }

    #[test]
    fn reference_is_atomic_in_detect_and_expanded_in_clipboard() {
        let mut editor = DraftEditorRuntime::new();
        editor.set_draft("hello", false);
        assert!(editor.insert_reference(
            EditSelection { start: 5, end: 5 },
            reference("@/tmp/a"),
            ""
        ));
        assert_eq!(editor.projection().detect_text, "hello\u{fffc} ");
        assert_eq!(editor.projection().clipboard_text, "hello@/tmp/a ");
        assert_eq!(editor.projection().occurrences[0].offset, 5);
    }

    #[test]
    fn restore_places_reference_nodes_at_clipboard_spans() {
        let mut editor = DraftEditorRuntime::new();
        let reference = DraftReference {
            source: "reference".into(),
            ref_id: "@a".into(),
            offset: 1,
            length: 2,
            label: "a".into(),
            appearance: None,
            clipboard_text: "@a".into(),
            invalid: None,
        };
        editor.restore_draft("x@ay", &[reference], &[], "Remove");
        assert_eq!(editor.projection().clipboard_text, "x@ay");
        assert_eq!(editor.projection().detect_text, "x\u{fffc}y");
        assert_eq!(editor.projection().occurrences.len(), 1);
    }
}
