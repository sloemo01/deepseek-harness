//! Composer document projections: detect text, clipboard text, occurrences,
//! quotes, command claim, and selection coordinates.
//!
//! All offsets are UTF-16 code units, exactly as browser/Lexical offsets.

use std::collections::HashMap;

use dsh_prelude::serde::{Deserialize, Serialize};

use crate::units::u117a::draft::{format_quote_text, utf16_len};
use crate::units::u117a::draft_editor::{DraftQuote, Occurrence};
use crate::units::u117a::input_machine::CommandClaim;

use super::nodes::{ComposerDocument, ComposerNode, ComposerNodeKind, NodeKey};

/// The detect-projection stand-in for one atomic chip (object replacement character).
pub const ATOMIC_CHAR: char = '\u{fffc}';
pub const ATOMIC_STR: &str = "\u{fffc}";

/// One leaf or inter-block gap in projection coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct ComposerSegment {
    pub kind: ComposerSegmentKind,
    pub node: Option<ComposerNode>,
    pub detect_start: usize,
    pub detect_length: usize,
    pub clipboard_start: usize,
    pub clipboard_length: usize,
    pub gap_between: Option<GapBetween>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ComposerSegmentKind {
    Text,
    Chip,
    Linebreak,
    Gap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GapBetween {
    pub before: NodeKey,
    pub after: NodeKey,
}

/// One walk's product: segments plus the indexes point mapping needs.
#[derive(Clone, Debug)]
pub struct ComposerLayout {
    pub segments: Vec<ComposerSegment>,
    pub detect_length: usize,
    pub detect_text: String,
    pub clipboard_text: String,
    /// Leaf node key → segment index.
    pub by_key: HashMap<NodeKey, usize>,
    /// Element key → ordered child keys (root and every block element).
    pub children: HashMap<NodeKey, Vec<NodeKey>>,
    /// Element key → detect bounds of its content (gaps excluded).
    pub bounds: HashMap<NodeKey, (usize, usize)>,
}

fn push_leaf(
    layout: &mut ComposerLayout,
    kind: ComposerSegmentKind,
    node: ComposerNode,
    detect_piece: &str,
    clipboard_piece: &str,
) {
    let index = layout.segments.len();
    let segment = ComposerSegment {
        kind,
        node: Some(node.clone()),
        detect_start: utf16_len(&layout.detect_text),
        detect_length: utf16_len(detect_piece),
        clipboard_start: utf16_len(&layout.clipboard_text),
        clipboard_length: utf16_len(clipboard_piece),
        gap_between: None,
    };
    layout.segments.push(segment);
    layout.by_key.insert(node.key, index);
    layout.detect_text.push_str(detect_piece);
    layout.clipboard_text.push_str(clipboard_piece);
}

/// Walk the document once, producing every projection segment in document order.
pub fn composer_layout(document: &ComposerDocument) -> ComposerLayout {
    let mut layout = ComposerLayout {
        segments: Vec::new(),
        detect_length: 0,
        detect_text: String::new(),
        clipboard_text: String::new(),
        by_key: HashMap::new(),
        children: HashMap::new(),
        bounds: HashMap::new(),
    };
    layout.children.insert(
        document.root_key,
        document.blocks.iter().map(|block| block.key).collect(),
    );
    let root_start = 0usize;
    for (block_index, block) in document.blocks.iter().enumerate() {
        if block_index > 0 {
            let before = document.blocks[block_index - 1].key;
            layout.segments.push(ComposerSegment {
                kind: ComposerSegmentKind::Gap,
                node: None,
                detect_start: utf16_len(&layout.detect_text),
                detect_length: 1,
                clipboard_start: utf16_len(&layout.clipboard_text),
                clipboard_length: 1,
                gap_between: Some(GapBetween {
                    before,
                    after: block.key,
                }),
            });
            layout.detect_text.push('\n');
            layout.clipboard_text.push('\n');
        }
        let block_start = utf16_len(&layout.detect_text);
        layout.children.insert(
            block.key,
            block.children.iter().map(|child| child.key).collect(),
        );
        for child in &block.children {
            match &child.kind {
                ComposerNodeKind::ReferenceChip(_)
                | ComposerNodeKind::CommandChip(_)
                | ComposerNodeKind::Quote(_) => {
                    let clipboard = child.text_content();
                    push_leaf(
                        &mut layout,
                        ComposerSegmentKind::Chip,
                        child.clone(),
                        ATOMIC_STR,
                        &clipboard,
                    );
                }
                ComposerNodeKind::Text(node) => {
                    push_leaf(
                        &mut layout,
                        ComposerSegmentKind::Text,
                        child.clone(),
                        &node.text,
                        &node.text,
                    );
                }
                ComposerNodeKind::TextRef(node) => {
                    push_leaf(
                        &mut layout,
                        ComposerSegmentKind::Text,
                        child.clone(),
                        &node.text,
                        &node.text,
                    );
                }
                ComposerNodeKind::LineBreak => {
                    push_leaf(
                        &mut layout,
                        ComposerSegmentKind::Linebreak,
                        child.clone(),
                        "\n",
                        "\n",
                    );
                }
            }
        }
        layout
            .bounds
            .insert(block.key, (block_start, utf16_len(&layout.detect_text)));
    }
    layout.bounds.insert(
        document.root_key,
        (root_start, utf16_len(&layout.detect_text)),
    );
    layout.detect_length = utf16_len(&layout.detect_text);
    layout
}

/// Fold one clipboard-projection offset to its detect-projection twin.
pub fn detect_offset_of_clipboard_offset(
    layout: &ComposerLayout,
    clipboard_offset: usize,
) -> usize {
    for segment in &layout.segments {
        let end = segment.clipboard_start + segment.clipboard_length;
        if clipboard_offset > end {
            continue;
        }
        if clipboard_offset == end {
            return segment.detect_start + segment.detect_length;
        }
        if segment.kind == ComposerSegmentKind::Chip {
            return segment.detect_start + segment.detect_length;
        }
        return segment.detect_start + (clipboard_offset - segment.clipboard_start);
    }
    layout.detect_length
}

/// Selection point kind, matching Lexical's text/element point union.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PointKind {
    Text,
    Element,
}

/// One selection anchor/focus point.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComposerPoint {
    pub key: NodeKey,
    pub offset: usize,
    pub kind: PointKind,
}

/// Fold one selection point to a detect offset.
pub fn detect_offset_of_point(layout: &ComposerLayout, point: ComposerPoint) -> Option<usize> {
    if point.kind == PointKind::Text {
        let index = *layout.by_key.get(&point.key)?;
        let segment = layout.segments.get(index)?;
        return Some(segment.detect_start + point.offset.min(segment.detect_length));
    }
    let kids = layout.children.get(&point.key)?;
    let element_bounds = layout.bounds.get(&point.key)?;
    if point.offset >= kids.len() {
        return Some(element_bounds.1);
    }
    let child_key = *kids.get(point.offset)?;
    if let Some(index) = layout.by_key.get(&child_key) {
        return layout
            .segments
            .get(*index)
            .map(|segment| segment.detect_start);
    }
    layout.bounds.get(&child_key).map(|bounds| bounds.0)
}

/// Ordered range in detect coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectRange {
    pub start: usize,
    pub end: usize,
}

/// Selection state carried by the native composer host.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComposerSelection {
    pub anchor: ComposerPoint,
    pub focus: ComposerPoint,
}

/// The published projection product consumed by the shell every update.
#[derive(Clone, Debug, PartialEq)]
pub struct EditorProjection {
    pub detect_text: String,
    pub clipboard_text: String,
    pub occurrences: Vec<Occurrence>,
    pub quotes: Vec<DraftQuote>,
    pub selection: Option<DetectRange>,
    pub caret: Option<usize>,
    pub command: Option<CommandClaim>,
}

/// Project the composer document and optional range selection.
pub fn project_composer(
    document: &ComposerDocument,
    selection: Option<ComposerSelection>,
    mut id_of: impl FnMut(NodeKey) -> u64,
) -> EditorProjection {
    let layout = composer_layout(document);
    let mut occurrences = Vec::new();
    let mut quotes = Vec::new();
    for segment in &layout.segments {
        if segment.kind != ComposerSegmentKind::Chip {
            continue;
        }
        let Some(node) = &segment.node else { continue };
        match &node.kind {
            ComposerNodeKind::Quote(quote) => {
                let clipboard = format_quote_text(quote.quote_text());
                debug_assert_eq!(segment.clipboard_length, utf16_len(&clipboard));
                quotes.push(DraftQuote {
                    offset: segment.clipboard_start,
                    length: segment.clipboard_length,
                    text: quote.quote_text().to_owned(),
                    summary: quote.quote_summary().cloned(),
                });
            }
            ComposerNodeKind::ReferenceChip(chip) => {
                occurrences.push(Occurrence {
                    occurrence_id: id_of(node.key),
                    source: chip.source().to_owned(),
                    ref_id: chip.reference().to_owned(),
                    offset: segment.clipboard_start,
                    length: segment.clipboard_length,
                    label: chip.label().to_owned(),
                    appearance: chip.appearance(),
                    clipboard_text: chip.text_content().to_owned(),
                    invalid: chip.is_invalid().then_some(true),
                });
            }
            ComposerNodeKind::CommandChip(_) => {}
            _ => {}
        }
    }

    let lead = layout
        .segments
        .first()
        .and_then(|segment| segment.node.as_ref());
    let command = match lead.map(|node| &node.kind) {
        Some(ComposerNodeKind::CommandChip(chip)) => Some(chip.claim().clone()),
        _ => None,
    };
    let range = selection.and_then(|selection| {
        let anchor = detect_offset_of_point(&layout, selection.anchor)?;
        let focus = detect_offset_of_point(&layout, selection.focus)?;
        Some(DetectRange {
            start: anchor.min(focus),
            end: anchor.max(focus),
        })
    });
    EditorProjection {
        detect_text: layout.detect_text,
        clipboard_text: layout.clipboard_text,
        occurrences,
        quotes,
        selection: range,
        caret: range.and_then(|range| (range.start == range.end).then_some(range.start)),
        command,
    }
}
