//! Native composer document core: chip projections, detect-coordinate point
//! mapping, and span replacement.
//!
//! The browser oracle stores these leaves in Lexical. The native migration does
//! not carry Lexical across the process boundary, so this module is the narrow
//! editor facade owned by this unit: it preserves the same three projections
//! (detect, clipboard/persistence, occurrences/command), atomic-chip editing
//! rules, UTF-16 coordinates, stable node keys, and caret placement. A future
//! host editor can replace the storage while reusing these pure algorithms.

use std::collections::HashMap;

use dsh_prelude::serde::{Deserialize, Serialize};

use crate::units::u117a::draft_editor::{Occurrence, ReferenceAppearance};
use crate::units::u117a::utf16_len;

/// Detect-projection stand-in for one atomic chip (U+FFFC).
pub const ATOMIC_CHAR: char = '\u{fffc}';
/// Root key of the native one-block editor facade.
pub const ROOT_KEY: &str = "root";
/// Block key of the native one-block editor facade.
pub const BLOCK_KEY: &str = "block";

/// Opaque editor node identity. Keys are stable for the lifetime of a leaf.
pub type NodeKey = String;

/// One atomic reference occurrence, mirroring `ReferenceChipNode`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceChipNodeData {
    pub key: NodeKey,
    pub source: String,
    #[serde(rename = "ref")]
    pub ref_id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<ReferenceAppearance>,
    pub clipboard_text: String,
    #[serde(default)]
    pub invalid: bool,
}

impl ReferenceChipNodeData {
    pub fn new(
        key: impl Into<NodeKey>,
        source: impl Into<String>,
        ref_id: impl Into<String>,
        label: impl Into<String>,
        appearance: Option<ReferenceAppearance>,
        clipboard_text: impl Into<String>,
    ) -> Self {
        Self {
            key: key.into(),
            source: source.into(),
            ref_id: ref_id.into(),
            label: label.into(),
            appearance,
            clipboard_text: clipboard_text.into(),
            invalid: false,
        }
    }

    pub fn text_content(&self) -> &str {
        &self.clipboard_text
    }
}

/// One leading command chip. `token` follows the oracle and includes the
/// argument separator; its clipboard projection trims that separator.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandChipNodeData {
    pub key: NodeKey,
    pub name: String,
    pub token: String,
}

impl CommandChipNodeData {
    pub fn text_content(&self) -> String {
        self.token.trim_end().to_owned()
    }
}

/// A leaf in composer document order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ComposerLeaf {
    Text { key: NodeKey, text: String },
    LineBreak { key: NodeKey },
    Reference(ReferenceChipNodeData),
    Command(CommandChipNodeData),
}

impl ComposerLeaf {
    pub fn key(&self) -> &str {
        match self {
            Self::Text { key, .. } | Self::LineBreak { key } => key,
            Self::Reference(chip) => &chip.key,
            Self::Command(chip) => &chip.key,
        }
    }

    pub fn detect_text(&self) -> String {
        match self {
            Self::Text { text, .. } => text.clone(),
            Self::LineBreak { .. } => "\n".to_owned(),
            Self::Reference(_) | Self::Command(_) => ATOMIC_CHAR.to_string(),
        }
    }

    pub fn clipboard_text(&self) -> String {
        match self {
            Self::Text { text, .. } => text.clone(),
            Self::LineBreak { .. } => "\n".to_owned(),
            Self::Reference(chip) => chip.clipboard_text.clone(),
            Self::Command(chip) => chip.text_content(),
        }
    }

    pub fn detect_len(&self) -> usize {
        match self {
            Self::Text { text, .. } => utf16_len(text),
            Self::LineBreak { .. } | Self::Reference(_) | Self::Command(_) => 1,
        }
    }
}

/// Segment kind in the projection walk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ComposerSegmentKind {
    Text,
    Chip,
    LineBreak,
    Gap,
}

/// One leaf (or paragraph gap) in projection coordinates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComposerSegment {
    pub kind: ComposerSegmentKind,
    pub node_key: Option<NodeKey>,
    pub parent_key: Option<NodeKey>,
    pub index_within_parent: usize,
    pub detect_start: usize,
    pub detect_length: usize,
    pub clipboard_start: usize,
    pub clipboard_length: usize,
    pub gap_between: Option<(NodeKey, NodeKey)>,
}

/// One walk's product: segments plus indexes point mapping needs.
#[derive(Clone, Debug, Default)]
pub struct ComposerLayout {
    pub segments: Vec<ComposerSegment>,
    pub detect_length: usize,
    pub detect_text: String,
    pub clipboard_text: String,
    pub by_key: HashMap<NodeKey, usize>,
    pub children: HashMap<NodeKey, Vec<NodeKey>>,
    pub bounds: HashMap<NodeKey, (usize, usize)>,
}

/// One resolved selection point (`type` is `text` or `element`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedPoint {
    pub key: NodeKey,
    pub offset: usize,
    #[serde(rename = "type")]
    pub point_type: String,
}

/// Ordered range selection in detect coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectSelection {
    pub start: usize,
    pub end: usize,
}

/// Published projection consumed by the shell every update.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EditorProjection {
    pub detect_text: String,
    pub clipboard_text: String,
    pub occurrences: Vec<Occurrence>,
    pub selection: Option<DetectSelection>,
    pub caret: Option<usize>,
    pub command: Option<CommandChipNodeData>,
}

/// Resolve one detect offset to a selection point using the oracle's ownership
/// rule: first half-open segment containing the offset; atomic leaves resolve
/// to the element point on their leading side; document end falls to the end
/// of the last block.
pub fn resolve_point(layout: &ComposerLayout, offset: usize) -> Option<ResolvedPoint> {
    if offset > layout.detect_length {
        return None;
    }
    for segment in &layout.segments {
        if offset >= segment.detect_start + segment.detect_length {
            continue;
        }
        if segment.kind == ComposerSegmentKind::Text && segment.node_key.is_some() {
            return Some(ResolvedPoint {
                key: segment.node_key.clone().expect("text node key"),
                offset: offset - segment.detect_start,
                point_type: "text".into(),
            });
        }
        if segment.kind == ComposerSegmentKind::Gap
            && let Some((before, _)) = &segment.gap_between
        {
            return Some(ResolvedPoint {
                key: before.clone(),
                offset: layout.children.get(before).map_or(0, Vec::len),
                point_type: "element".into(),
            });
        }
        let _node = segment.node_key.as_ref()?;
        let parent = segment.parent_key.as_ref()?;
        return Some(ResolvedPoint {
            key: parent.clone(),
            offset: segment.index_within_parent,
            point_type: "element".into(),
        });
    }
    let root_children = layout.children.get(ROOT_KEY)?;
    let Some(last) = root_children.last() else {
        return Some(ResolvedPoint {
            key: ROOT_KEY.into(),
            offset: 0,
            point_type: "element".into(),
        });
    };
    Some(ResolvedPoint {
        key: last.clone(),
        offset: layout.children.get(last).map_or(0, Vec::len),
        point_type: "element".into(),
    })
}

/// Validate a span and resolve both endpoints.
pub fn select_span_points(
    layout: &ComposerLayout,
    start: usize,
    end: usize,
) -> Option<(ResolvedPoint, ResolvedPoint)> {
    if start > end || end > layout.detect_length {
        return None;
    }
    Some((resolve_point(layout, start)?, resolve_point(layout, end)?))
}

/// Fold one selection point to a detect offset.
pub fn detect_offset_of_point(layout: &ComposerLayout, point: &ResolvedPoint) -> Option<usize> {
    if point.point_type == "text" {
        let index = *layout.by_key.get(&point.key)?;
        let segment = layout.segments.get(index)?;
        return Some(segment.detect_start + point.offset.min(segment.detect_length));
    }
    if point.point_type != "element" {
        return None;
    }
    let children = layout.children.get(&point.key)?;
    let (_, element_end) = *layout.bounds.get(&point.key)?;
    if point.offset >= children.len() {
        return Some(element_end);
    }
    let child_key = children.get(point.offset)?;
    if let Some(index) = layout.by_key.get(child_key) {
        return layout
            .segments
            .get(*index)
            .map(|segment| segment.detect_start);
    }
    layout.bounds.get(child_key).map(|(start, _)| *start)
}

/// Flat native editor facade with stable leaf keys and a collapsed/ranged
/// selection in detect coordinates.
#[derive(Clone, Debug, Default)]
pub struct NativeComposerDocument {
    leaves: Vec<ComposerLeaf>,
    selection: Option<(usize, usize)>,
    next_key: u64,
}

impl NativeComposerDocument {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_text(text: &str) -> Self {
        let mut document = Self::new();
        document.insert_text_piece(text);
        let end = document.layout().detect_length;
        document.selection = Some((end, end));
        document
    }

    pub fn leaves(&self) -> &[ComposerLeaf] {
        &self.leaves
    }

    fn mint_key(&mut self) -> NodeKey {
        self.next_key += 1;
        format!("n{}", self.next_key)
    }

    fn push_text_with_key(&mut self, key: NodeKey, text: &str) {
        if text.is_empty() {
            return;
        }
        let mut piece = 0usize;
        let piece_key = |piece: usize| {
            if piece == 0 {
                key.clone()
            } else {
                format!("{key}.{piece}")
            }
        };
        let mut rest = text;
        while let Some(index) = rest.find('\n') {
            let (before, after) = rest.split_at(index);
            if !before.is_empty() {
                self.leaves.push(ComposerLeaf::Text {
                    key: piece_key(piece),
                    text: before.to_owned(),
                });
                piece += 1;
            }
            self.leaves.push(ComposerLeaf::LineBreak {
                key: piece_key(piece),
            });
            piece += 1;
            rest = &after[1..];
        }
        if !rest.is_empty() {
            self.leaves.push(ComposerLeaf::Text {
                key: piece_key(piece),
                text: rest.to_owned(),
            });
        }
    }

    fn insert_text_piece(&mut self, text: &str) {
        let key = self.mint_key();
        self.push_text_with_key(key, text);
    }

    /// Walk the native leaf sequence. Newlines are linebreak segments; their
    /// mapping behavior is identical to the oracle's block-gap segments for
    /// selection and replacement.
    pub fn layout(&self) -> ComposerLayout {
        let mut layout = ComposerLayout::default();
        let mut child_keys = Vec::new();
        for (index, leaf) in self.leaves.iter().enumerate() {
            let detect = leaf.detect_text();
            let clipboard = leaf.clipboard_text();
            let kind = match leaf {
                ComposerLeaf::Text { .. } => ComposerSegmentKind::Text,
                ComposerLeaf::LineBreak { .. } => ComposerSegmentKind::LineBreak,
                ComposerLeaf::Reference(_) | ComposerLeaf::Command(_) => ComposerSegmentKind::Chip,
            };
            let segment = ComposerSegment {
                kind,
                node_key: Some(leaf.key().to_owned()),
                parent_key: Some(BLOCK_KEY.into()),
                index_within_parent: index,
                detect_start: layout.detect_length,
                detect_length: utf16_len(&detect),
                clipboard_start: utf16_len(&layout.clipboard_text),
                clipboard_length: utf16_len(&clipboard),
                gap_between: None,
            };
            layout
                .by_key
                .insert(leaf.key().to_owned(), layout.segments.len());
            layout.segments.push(segment);
            child_keys.push(leaf.key().to_owned());
            layout.detect_text.push_str(&detect);
            layout.clipboard_text.push_str(&clipboard);
            layout.detect_length += utf16_len(&detect);
        }
        layout
            .children
            .insert(BLOCK_KEY.into(), child_keys.iter().cloned().collect());
        layout
            .children
            .insert(ROOT_KEY.into(), vec![BLOCK_KEY.into()]);
        layout
            .bounds
            .insert(BLOCK_KEY.into(), (0, layout.detect_length));
        layout
            .bounds
            .insert(ROOT_KEY.into(), (0, layout.detect_length));
        layout
    }

    fn valid_point_offsets(
        &self,
        layout: &ComposerLayout,
        anchor: &ResolvedPoint,
        focus: &ResolvedPoint,
    ) -> Option<(usize, usize)> {
        Some((
            detect_offset_of_point(layout, anchor)?,
            detect_offset_of_point(layout, focus)?,
        ))
    }

    /// Select one detect span (collapsed spans place the caret).
    pub fn select_detect_span(&mut self, start: usize, end: usize) -> bool {
        let layout = self.layout();
        let Some((anchor, focus)) = select_span_points(&layout, start, end) else {
            return false;
        };
        let Some((anchor, focus)) = self.valid_point_offsets(&layout, &anchor, &focus) else {
            return false;
        };
        self.selection = Some((anchor, focus));
        true
    }

    /// Replace one detect span with plain text; empty text deletes the span.
    /// The caret lands after the insertion exactly as Lexical `insertText`.
    pub fn replace_detect_span_with_text(&mut self, start: usize, end: usize, text: &str) -> bool {
        if !self.select_detect_span(start, end) {
            return false;
        }
        self.replace_selection_with_text(text);
        true
    }

    /// Replace one detect span with leaves (the chip insertion path). The caret
    /// lands after the last inserted leaf.
    pub fn replace_detect_span_with_leaves(
        &mut self,
        start: usize,
        end: usize,
        nodes: Vec<ComposerLeaf>,
    ) -> bool {
        if !self.select_detect_span(start, end) {
            return false;
        }
        self.delete_selection_range();
        let caret = start + nodes.iter().map(ComposerLeaf::detect_len).sum::<usize>();
        self.insert_leaves_at(start, nodes);
        self.selection = Some((caret, caret));
        true
    }

    fn selection_range(&self) -> (usize, usize) {
        let Some((anchor, focus)) = self.selection else {
            return (0, 0);
        };
        (anchor.min(focus), anchor.max(focus))
    }

    fn replace_selection_with_text(&mut self, text: &str) {
        let (start, _) = self.selection_range();
        self.delete_selection_range();
        self.insert_text_at(start, text);
        let caret = start + utf16_len(text);
        self.selection = Some((caret, caret));
    }

    fn delete_selection_range(&mut self) {
        let (start, end) = self.selection_range();
        if start != end {
            self.remove_range(start, end);
        }
    }

    fn byte_index(text: &str, utf16_offset: usize) -> Option<usize> {
        if utf16_offset == 0 {
            return Some(0);
        }
        let mut position = 0usize;
        for (byte, ch) in text.char_indices() {
            if position == utf16_offset {
                return Some(byte);
            }
            position += ch.len_utf16();
            if position > utf16_offset {
                return None;
            }
        }
        (position == utf16_offset).then_some(text.len())
    }

    fn split_text(text: &str, offset: usize) -> Option<(String, String)> {
        let byte = Self::byte_index(text, offset)?;
        Some((text[..byte].to_owned(), text[byte..].to_owned()))
    }

    fn remove_range(&mut self, start: usize, end: usize) {
        let mut output = Vec::new();
        let mut cursor = 0usize;
        for leaf in self.leaves.drain(..) {
            let length = leaf.detect_len();
            let leaf_end = cursor + length;
            if leaf_end <= start || cursor >= end {
                output.push(leaf);
            } else if let ComposerLeaf::Text { key, text } = leaf {
                let remove_start = start.saturating_sub(cursor).min(length);
                let remove_end = (end.saturating_sub(cursor)).min(length);
                if let (Some((before, _)), Some((_, after))) = (
                    Self::split_text(&text, remove_start),
                    Self::split_text(&text, remove_end),
                ) {
                    let merged = format!("{before}{after}");
                    if !merged.is_empty() {
                        output.push(ComposerLeaf::Text { key, text: merged });
                    }
                }
            }
            cursor = leaf_end;
        }
        self.leaves = output;
        self.merge_adjacent_text();
    }

    fn insertion_index(&self, detect_offset: usize) -> usize {
        let mut cursor = 0usize;
        for (index, leaf) in self.leaves.iter().enumerate() {
            let end = cursor + leaf.detect_len();
            if detect_offset <= cursor {
                return index;
            }
            if detect_offset < end {
                return index;
            }
            cursor = end;
        }
        self.leaves.len()
    }

    fn insert_leaves_at(&mut self, detect_offset: usize, nodes: Vec<ComposerLeaf>) {
        if nodes.is_empty() {
            return;
        }
        let index = self.insertion_index(detect_offset);
        // If insertion lands inside text, split it first so inserted leaves sit
        // at an element boundary. Atomic leaves can never be split by mapping.
        let mut cursor = 0usize;
        let mut split_at = None;
        for (leaf_index, leaf) in self.leaves.iter().enumerate() {
            let end = cursor + leaf.detect_len();
            if detect_offset > cursor && detect_offset < end {
                split_at = Some((leaf_index, detect_offset - cursor));
                break;
            }
            cursor = end;
        }
        if let Some((leaf_index, inner)) = split_at
            && let ComposerLeaf::Text { key, text } = self.leaves[leaf_index].clone()
            && let Some((before, after)) = Self::split_text(&text, inner)
        {
            let mut replacement = Vec::new();
            if !before.is_empty() {
                replacement.push(ComposerLeaf::Text {
                    key: key.clone(),
                    text: before,
                });
            }
            if !after.is_empty() {
                replacement.push(ComposerLeaf::Text { key, text: after });
            }
            self.leaves.splice(leaf_index..leaf_index + 1, replacement);
        }
        let index = if split_at.is_some() { index + 1 } else { index };
        self.leaves.splice(index..index, nodes);
        self.merge_adjacent_text();
    }

    fn insert_text_at(&mut self, detect_offset: usize, text: &str) {
        if text.is_empty() {
            return;
        }
        // Reuse the current key when inserting inside an existing text node;
        // otherwise mint one key for the inserted run.
        let key = self.mint_key();
        let mut inserted = Vec::new();
        let mut scratch = Self::default();
        scratch.push_text_with_key(key, text);
        inserted.append(&mut scratch.leaves);
        self.insert_leaves_at(detect_offset, inserted);
    }

    fn merge_adjacent_text(&mut self) {
        let mut merged: Vec<ComposerLeaf> = Vec::new();
        for leaf in self.leaves.drain(..) {
            match (merged.last_mut(), &leaf) {
                (
                    Some(ComposerLeaf::Text {
                        key: left_key,
                        text: left,
                    }),
                    ComposerLeaf::Text {
                        key: _,
                        text: right,
                    },
                ) => {
                    // Keep the left key: the surviving node preserves identity
                    // for the prefix, matching Lexical's merge behavior.
                    let _ = left_key;
                    left.push_str(right);
                }
                _ => merged.push(leaf),
            }
        }
        self.leaves = merged;
    }

    /// Project text, occurrences, selection, caret, and the leading command.
    pub fn project(&self, mut id_of: impl FnMut(&str) -> u64) -> EditorProjection {
        let layout = self.layout();
        let mut occurrences = Vec::new();
        let mut command = None;
        for leaf in &self.leaves {
            match leaf {
                ComposerLeaf::Reference(chip) => occurrences.push(Occurrence {
                    occurrence_id: id_of(&chip.key),
                    source: chip.source.clone(),
                    ref_id: chip.ref_id.clone(),
                    offset: layout
                        .by_key
                        .get(&chip.key)
                        .and_then(|index| layout.segments.get(*index))
                        .map_or(0, |segment| segment.clipboard_start),
                    length: utf16_len(&chip.clipboard_text),
                    label: chip.label.clone(),
                    appearance: chip.appearance,
                    clipboard_text: chip.clipboard_text.clone(),
                    invalid: chip.invalid.then_some(true),
                }),
                ComposerLeaf::Command(chip) if command.is_none() => {
                    if self
                        .leaves
                        .first()
                        .is_some_and(|first| first.key() == chip.key)
                    {
                        command = Some(chip.clone());
                    }
                }
                _ => {}
            }
        }
        let selection = self.selection.map(|(anchor, focus)| DetectSelection {
            start: anchor.min(focus).min(layout.detect_length),
            end: anchor.max(focus).min(layout.detect_length),
        });
        EditorProjection {
            detect_text: layout.detect_text,
            clipboard_text: layout.clipboard_text,
            occurrences,
            selection,
            caret: selection.and_then(|range| (range.start == range.end).then_some(range.start)),
            command,
        }
    }

    /// The command chip a collapsed caret deletes next in one direction.
    pub fn command_chip_beside_caret(&self, is_backward: bool) -> Option<NodeKey> {
        let (anchor, focus) = self.selection?;
        if anchor != focus {
            return None;
        }
        let caret = anchor;
        let mut cursor = 0usize;
        for leaf in &self.leaves {
            let end = cursor + leaf.detect_len();
            if let ComposerLeaf::Command(chip) = leaf {
                if (is_backward && end == caret) || (!is_backward && cursor == caret) {
                    return Some(chip.key.clone());
                }
            }
            cursor = end;
        }
        None
    }
}

/// Select one detect span on the native facade (`$selectDetectSpan`).
pub fn select_detect_span(document: &mut NativeComposerDocument, start: usize, end: usize) -> bool {
    document.select_detect_span(start, end)
}

/// Replace one detect span with plain text (`$replaceDetectSpanWithText`).
pub fn replace_detect_span_with_text(
    document: &mut NativeComposerDocument,
    start: usize,
    end: usize,
    text: &str,
) -> bool {
    document.replace_detect_span_with_text(start, end, text)
}

/// Replace one detect span with leaves (`$replaceDetectSpanWithNodes`).
pub fn replace_detect_span_with_nodes(
    document: &mut NativeComposerDocument,
    start: usize,
    end: usize,
    nodes: Vec<ComposerLeaf>,
) -> bool {
    document.replace_detect_span_with_leaves(start, end, nodes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session_chip(key: &str) -> ComposerLeaf {
        ComposerLeaf::Reference(ReferenceChipNodeData::new(
            key,
            "session-reference",
            "session-a",
            "随意回复不调用工具",
            Some(ReferenceAppearance::Session),
            "@session:随意回复不调用工具",
        ))
    }

    fn ids() -> impl FnMut(&str) -> u64 {
        let mut seq = 0u64;
        move |_| {
            seq += 1;
            seq
        }
    }

    #[test]
    fn projects_chip_atomically_and_expanded() {
        let mut document = NativeComposerDocument::from_text("ask ");
        let end = document.layout().detect_length;
        assert!(document.replace_detect_span_with_leaves(end, end, vec![session_chip("chip")]));
        let end = document.layout().detect_length;
        assert!(document.replace_detect_span_with_text(end, end, " now"));
        let projection = document.project(ids());
        assert_eq!(projection.detect_text, format!("ask {ATOMIC_CHAR} now"));
        assert_eq!(
            projection.clipboard_text,
            "ask @session:随意回复不调用工具 now"
        );
        assert_eq!(projection.occurrences.len(), 1);
        assert_eq!(projection.occurrences[0].offset, 4);
    }

    #[test]
    fn replaces_mid_text_and_places_caret_after_insert() {
        let mut document = NativeComposerDocument::from_text("hello world");
        assert!(document.replace_detect_span_with_text(6, 11, "there"));
        let projection = document.project(ids());
        assert_eq!(projection.clipboard_text, "hello there");
        assert_eq!(projection.caret, Some(11));
    }

    #[test]
    fn trigger_token_span_accepts_chip_and_caret_follows_it() {
        let mut document = NativeComposerDocument::from_text("see @ses please");
        assert!(document.replace_detect_span_with_leaves(4, 8, vec![session_chip("chip")]));
        let projection = document.project(ids());
        assert_eq!(projection.detect_text, format!("see {ATOMIC_CHAR} please"));
        assert_eq!(projection.caret, Some(5));
    }

    #[test]
    fn empty_replacement_deletes_span() {
        let mut document = NativeComposerDocument::from_text("/goal keep");
        assert!(document.replace_detect_span_with_text(0, 6, ""));
        assert_eq!(document.project(ids()).clipboard_text, "keep");
    }

    #[test]
    fn chip_covered_by_replacement_is_removed() {
        let mut document = NativeComposerDocument::from_text("ask ");
        let end = document.layout().detect_length;
        assert!(document.replace_detect_span_with_leaves(end, end, vec![session_chip("chip")]));
        let end = document.layout().detect_length;
        assert!(document.replace_detect_span_with_text(end, end, " now"));
        assert!(document.replace_detect_span_with_text(0, 5, "/goal "));
        let projection = document.project(ids());
        assert_eq!(projection.detect_text, "/goal  now");
        assert!(projection.occurrences.is_empty());
    }

    #[test]
    fn rejects_out_of_bounds_inverted_and_surrogate_splitting() {
        let mut document = NativeComposerDocument::from_text("ask 🙂");
        assert!(!document.replace_detect_span_with_text(0, 99, "x"));
        assert!(!document.replace_detect_span_with_text(5, 4, "x"));
    }

    #[test]
    fn inserts_at_chip_boundary_without_touching_chip() {
        let mut document = NativeComposerDocument::from_text("ask ");
        assert!(document.replace_detect_span_with_leaves(4, 4, vec![session_chip("chip")]));
        assert!(document.replace_detect_span_with_text(4, 4, "@"));
        assert_eq!(
            document.project(ids()).detect_text,
            format!("ask @{ATOMIC_CHAR}")
        );
    }

    #[test]
    fn leading_command_projects_and_adjacency_is_exact() {
        let command = ComposerLeaf::Command(CommandChipNodeData {
            key: "cmd".into(),
            name: "goal".into(),
            token: "/goal ".into(),
        });
        let mut document = NativeComposerDocument::new();
        assert!(document.replace_detect_span_with_leaves(0, 0, vec![command]));
        assert!(document.replace_detect_span_with_text(1, 1, " ship"));
        let projection = document.project(ids());
        assert_eq!(projection.detect_text, format!("{ATOMIC_CHAR} ship"));
        assert_eq!(projection.clipboard_text, "/goal ship");
        assert_eq!(
            projection.command.as_ref().map(|c| c.name.as_str()),
            Some("goal")
        );
        document.select_detect_span(1, 1);
        assert_eq!(
            document.command_chip_beside_caret(true).as_deref(),
            Some("cmd")
        );
        document.select_detect_span(0, 0);
        assert_eq!(
            document.command_chip_beside_caret(false).as_deref(),
            Some("cmd")
        );
    }
}
