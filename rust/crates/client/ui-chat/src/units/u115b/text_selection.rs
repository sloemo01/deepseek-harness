//! Native visible-text projection and selection validation
//! (`client/chat/text-selection.ts`).
//!
//! The browser implementation walks DOM text nodes. GPUI has no DOM, so the
//! render adapter produces this immutable text tree with the same tag, hidden,
//! exclusion, and white-space facts. All offsets are UTF-16 code-unit offsets,
//! matching the web contract and existing session/platform text APIs.

use dsh_prelude::serde::{Deserialize, Serialize};

const PROJECTED_BLOCK_TAGS: &[&str] = &[
    "ADDRESS",
    "ARTICLE",
    "ASIDE",
    "BLOCKQUOTE",
    "DD",
    "DIV",
    "DL",
    "DT",
    "FIGCAPTION",
    "FIGURE",
    "FOOTER",
    "H1",
    "H2",
    "H3",
    "H4",
    "H5",
    "H6",
    "HEADER",
    "LI",
    "MAIN",
    "NAV",
    "OL",
    "P",
    "PRE",
    "SECTION",
    "TABLE",
    "TBODY",
    "TFOOT",
    "THEAD",
    "TR",
    "UL",
];
const PROJECTED_CELL_TAGS: &[&str] = &["TD", "TH"];

/// Text styling/environment needed for exact whitespace projection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectableText {
    pub data: String,
    /// CSS white-space value inherited by the text's parent.
    pub white_space: String,
}

/// Element facts used by visible-text projection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectableElement {
    /// Upper-case tag name, matching the DOM oracle (`DIV`, `BR`, `TD`, ...).
    pub tag: String,
    #[serde(default)]
    pub class: String,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub inert: bool,
    #[serde(default)]
    pub aria_hidden: bool,
    /// Native equivalent of `data-text-interaction-exclude`.
    #[serde(default)]
    pub interaction_exclude: bool,
    #[serde(default)]
    pub children: Vec<ProjectableNode>,
}

/// Immutable text-tree node supplied by the native render adapter.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProjectableNode {
    Text(ProjectableText),
    Element(ProjectableElement),
}

impl ProjectableNode {
    pub fn text(data: impl Into<String>, white_space: impl Into<String>) -> Self {
        Self::Text(ProjectableText {
            data: data.into(),
            white_space: white_space.into(),
        })
    }

    pub fn element(tag: impl Into<String>, children: Vec<ProjectableNode>) -> Self {
        Self::Element(ProjectableElement {
            tag: tag.into(),
            class: String::new(),
            hidden: false,
            inert: false,
            aria_hidden: false,
            interaction_exclude: false,
            children,
        })
    }

    fn as_element(&self) -> Option<&ProjectableElement> {
        match self {
            Self::Element(element) => Some(element),
            Self::Text(_) => None,
        }
    }
}

/// Root tree for one enabled text-interaction source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectableTextTree {
    pub root: ProjectableNode,
}

fn has_class(element: &ProjectableElement, class: &str) -> bool {
    element.class.split_whitespace().any(|value| value == class)
}

fn excluded(element: &ProjectableElement, parent_tag: Option<&str>) -> bool {
    if has_class(element, "katex-mathml")
        || element.interaction_exclude
        || element.hidden
        || has_class(element, "sr-only")
    {
        return true;
    }
    if element.aria_hidden && !has_class(element, "katex-html") {
        return true;
    }
    element.tag == "BUTTON" && parent_tag != Some("CODE")
}

fn projected_boundary(node: &ProjectableNode) -> char {
    let Some(element) = node.as_element() else {
        return '\0';
    };
    if PROJECTED_CELL_TAGS.contains(&element.tag.as_str()) {
        return '\t';
    }
    if PROJECTED_BLOCK_TAGS.contains(&element.tag.as_str()) {
        return '\n';
    }
    '\0'
}

fn projected_separator(previous: &ProjectableNode, current: &ProjectableNode) -> char {
    let left = projected_boundary(previous);
    let right = projected_boundary(current);
    if left == '\n' || right == '\n' {
        return '\n';
    }
    if left == '\t' || right == '\t' {
        return '\t';
    }
    '\0'
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn structural_whitespace_units(units: &[u16]) -> bool {
    units
        .iter()
        .copied()
        .all(|unit| matches!(unit, 0x09 | 0x0a | 0x0c | 0x0d | 0x20))
}

/// Projected visible text plus UTF-16 source-to-projected offsets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectedText {
    pub text: String,
    pub offsets: Vec<usize>,
}

fn projected_text(
    node: &ProjectableText,
    previous_sibling: Option<&ProjectableNode>,
    next_sibling: Option<&ProjectableNode>,
) -> ProjectedText {
    let source_units: Vec<u16> = node.data.encode_utf16().collect();
    let white_space = node.white_space.as_str();
    let preserves_breaks = matches!(
        white_space,
        "pre" | "pre-wrap" | "pre-line" | "break-spaces"
    );
    let mut offsets = vec![0_usize; source_units.len() + 1];
    let structural_whitespace = !preserves_breaks
        && structural_whitespace_units(&source_units)
        && [previous_sibling, next_sibling]
            .into_iter()
            .flatten()
            .any(|sibling| projected_boundary(sibling) != '\0');
    if structural_whitespace {
        return ProjectedText {
            text: String::new(),
            offsets,
        };
    }

    let mut out = Vec::<u16>::new();
    let mut cursor = 0_usize;
    if !preserves_breaks
        && previous_sibling
            .and_then(ProjectableNode::as_element)
            .is_some_and(|element| element.tag == "BR")
        && source_units.first() == Some(&0x0a)
    {
        cursor = 1;
    }

    while cursor < source_units.len() {
        if !preserves_breaks {
            let mut end = cursor;
            while matches!(source_units.get(end), Some(&0x20 | &0x09)) {
                end += 1;
            }
            let break_start = end;
            while matches!(source_units.get(end), Some(&0x0a | &0x0d)) {
                end += 1;
            }
            if end > break_start {
                while matches!(source_units.get(end), Some(&0x20 | &0x09)) {
                    end += 1;
                }
                for index in cursor..end {
                    offsets[index] = out.len();
                }
                out.push(0x20);
                offsets[end] = out.len();
                cursor = end;
                continue;
            }
        }

        // Walk complete Unicode scalar values while recording every UTF-16
        // boundary. A surrogate pair contributes two offset steps exactly as
        // two JavaScript charAt iterations do.
        let unit = source_units[cursor];
        let width = if (0xd800..0xdc00).contains(&unit)
            && source_units
                .get(cursor + 1)
                .is_some_and(|next| (0xdc00..0xe000).contains(next))
        {
            2
        } else {
            1
        };
        for _ in 0..width {
            offsets[cursor] = out.len();
            out.push(source_units[cursor]);
            cursor += 1;
            offsets[cursor] = out.len();
        }
    }
    ProjectedText {
        text: String::from_utf16_lossy(&out),
        offsets,
    }
}

/// Identity of one node in the adapter-owned text tree.
pub type TextNodePath = Vec<usize>;

/// One source text node span in projected coordinates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectedTextSpan {
    pub node: TextNodePath,
    pub start: usize,
    pub offsets: Vec<usize>,
}

/// Visible projection of a fragment, including element-child boundary offsets.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectedFragment {
    pub text: String,
    pub spans: Vec<ProjectedTextSpan>,
    pub boundaries: Vec<(TextNodePath, Vec<usize>)>,
}

fn projected_fragment_at(
    node: &ProjectableNode,
    path: TextNodePath,
    parent_tag: Option<&str>,
    previous_sibling: Option<&ProjectableNode>,
    next_sibling: Option<&ProjectableNode>,
) -> ProjectedFragment {
    match node {
        ProjectableNode::Text(text) => {
            let projected = projected_text(text, previous_sibling, next_sibling);
            ProjectedFragment {
                text: projected.text,
                spans: if projected.offsets.len() <= 1 {
                    Vec::new()
                } else {
                    vec![ProjectedTextSpan {
                        node: path,
                        start: 0,
                        offsets: projected.offsets,
                    }]
                },
                boundaries: Vec::new(),
            }
        }
        ProjectableNode::Element(element) => {
            if excluded(element, parent_tag) {
                return ProjectedFragment::default();
            }
            if element.tag == "BR" {
                return ProjectedFragment {
                    text: "\n".to_owned(),
                    spans: Vec::new(),
                    boundaries: Vec::new(),
                };
            }
            let mut text = String::new();
            let mut previous: Option<&ProjectableNode> = None;
            let mut spans = Vec::new();
            let mut boundaries = Vec::new();
            let mut offsets = vec![0_usize; element.children.len() + 1];
            for (index, child) in element.children.iter().enumerate() {
                let mut child_path = path.clone();
                child_path.push(index);
                let fragment = projected_fragment_at(
                    child,
                    child_path,
                    Some(element.tag.as_str()),
                    index.checked_sub(1).and_then(|i| element.children.get(i)),
                    element.children.get(index + 1),
                );
                if !fragment.text.is_empty()
                    && let Some(previous_node) = previous
                {
                    let separator = projected_separator(previous_node, child);
                    let needs_separator = if separator == '\n' {
                        !text.ends_with('\n') && !fragment.text.starts_with('\n')
                    } else {
                        separator == '\t'
                            && !matches!(text.chars().last(), Some('\t' | '\n'))
                            && !matches!(fragment.text.chars().next(), Some('\t' | '\n'))
                    };
                    if needs_separator {
                        text.push(separator);
                    }
                }
                offsets[index] = utf16_len(&text);
                let base = utf16_len(&text);
                text.push_str(&fragment.text);
                for span in fragment.spans {
                    spans.push(ProjectedTextSpan {
                        node: span.node,
                        start: base + span.start,
                        offsets: span.offsets,
                    });
                }
                for (owner, child_offsets) in fragment.boundaries {
                    boundaries.push((
                        owner,
                        child_offsets
                            .into_iter()
                            .map(|offset| base + offset)
                            .collect(),
                    ));
                }
                if !fragment.text.is_empty() {
                    previous = Some(child);
                }
                offsets[index + 1] = utf16_len(&text);
            }
            boundaries.push((path, offsets));
            ProjectedFragment {
                text,
                spans,
                boundaries,
            }
        }
    }
}

/// Project one enabled source subtree.
pub fn project_text_fragment(tree: &ProjectableTextTree) -> ProjectedFragment {
    projected_fragment_at(&tree.root, Vec::new(), None, None, None)
}

/// UTF-16 position inside one text or element node.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextPoint {
    pub node: TextNodePath,
    pub offset: usize,
}

/// One noncollapsed native range contained by an enabled text source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextSelection {
    /// Path of the enabled source root inside the adapter tree. For a projection
    /// rooted at that source this is normally empty.
    pub source: TextNodePath,
    pub start: TextPoint,
    pub end: TextPoint,
}

fn path_starts_with(path: &[usize], prefix: &[usize]) -> bool {
    path.len() >= prefix.len() && path[..prefix.len()] == *prefix
}

fn find_node<'a>(node: &'a ProjectableNode, path: &[usize]) -> Option<&'a ProjectableNode> {
    let mut current = node;
    for index in path {
        let ProjectableNode::Element(element) = current else {
            return None;
        };
        current = element.children.get(*index)?;
    }
    Some(current)
}

fn inside_excluded(node: &ProjectableNode, path: &[usize], parent_tag: Option<&str>) -> bool {
    if let ProjectableNode::Element(element) = node
        && excluded(element, parent_tag)
    {
        return true;
    }
    if path.is_empty() {
        return false;
    }
    let ProjectableNode::Element(element) = node else {
        return false;
    };
    let Some(child) = element.children.get(path[0]) else {
        return false;
    };
    inside_excluded(child, &path[1..], Some(element.tag.as_str()))
}

/// Validate a single noncollapsed selection inside one enabled source.
pub fn read_text_selection(
    tree: &ProjectableTextTree,
    selection: TextSelection,
) -> Option<TextSelection> {
    if selection.start == selection.end {
        return None;
    }
    if !path_starts_with(&selection.start.node, &selection.source)
        || !path_starts_with(&selection.end.node, &selection.source)
    {
        return None;
    }
    find_node(&tree.root, &selection.source)?;
    if inside_excluded(&tree.root, &selection.start.node, None)
        || inside_excluded(&tree.root, &selection.end.node, None)
    {
        return None;
    }
    Some(selection)
}

fn projected_offset(
    projection: &ProjectedFragment,
    container: &TextNodePath,
    offset: usize,
) -> Option<usize> {
    if let Some(span) = projection
        .spans
        .iter()
        .find(|candidate| candidate.node == *container)
    {
        return span
            .offsets
            .get(offset)
            .map(|projected| span.start + projected);
    }
    projection
        .boundaries
        .iter()
        .find(|(owner, _)| owner == container)?
        .1
        .get(offset)
        .copied()
}

fn slice_utf16(text: &str, start: usize, end: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    if start > end || end > units.len() {
        return String::new();
    }
    String::from_utf16_lossy(&units[start..end])
}

/// Project selected text with visible block boundaries and without renderer chrome.
pub fn selected_text(tree: &ProjectableTextTree, selection: &TextSelection) -> Option<String> {
    let projection = project_text_fragment(tree);
    let start = projected_offset(&projection, &selection.start.node, selection.start.offset)?;
    let end = projected_offset(&projection, &selection.end.node, selection.end.offset)?;
    let text = slice_utf16(&projection.text, start, end).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn div(children: Vec<ProjectableNode>) -> ProjectableNode {
        ProjectableNode::element("DIV", children)
    }

    #[test]
    fn collapses_soft_breaks_and_inserts_block_boundaries() {
        let tree = ProjectableTextTree {
            root: div(vec![
                ProjectableNode::element("P", vec![ProjectableNode::text("one \n two", "normal")]),
                ProjectableNode::element("P", vec![ProjectableNode::text("three", "normal")]),
            ]),
        };
        let projection = project_text_fragment(&tree);
        assert_eq!(projection.text, "one two\nthree");
    }

    #[test]
    fn excludes_renderer_chrome_and_trims_selection() {
        let mut button = ProjectableElement {
            tag: "BUTTON".into(),
            class: String::new(),
            hidden: false,
            inert: false,
            aria_hidden: false,
            interaction_exclude: false,
            children: vec![ProjectableNode::text("chrome", "normal")],
        };
        button.children.push(ProjectableNode::text("!", "normal"));
        let tree = ProjectableTextTree {
            root: div(vec![
                ProjectableNode::text(" hello ", "normal"),
                ProjectableNode::Element(button),
            ]),
        };
        let selection = TextSelection {
            source: vec![],
            start: TextPoint {
                node: vec![0],
                offset: 0,
            },
            end: TextPoint {
                node: vec![0],
                offset: 7,
            },
        };
        assert_eq!(selected_text(&tree, &selection).as_deref(), Some("hello"));
    }

    #[test]
    fn br_projects_newline() {
        let tree = ProjectableTextTree {
            root: div(vec![
                ProjectableNode::text("one", "normal"),
                ProjectableNode::element("BR", vec![]),
                ProjectableNode::text("two", "normal"),
            ]),
        };
        assert_eq!(project_text_fragment(&tree).text, "one\ntwo");
    }
}
