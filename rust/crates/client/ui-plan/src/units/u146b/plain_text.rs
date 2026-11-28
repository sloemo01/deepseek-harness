//! Markdown-to-plain-text projection used for temporary review titles.
//!
//! This follows `extractMarkdownPlainText` in the TypeScript client over the
//! shared native Markdown parse tree: markup is removed, links keep their
//! labels, images keep their alt text, and code keeps its source text.

use dsh_ui_prelude::markdown::{MarkdownKind, MarkdownNode, Tag};

fn inline_text(node: &MarkdownNode) -> String {
    match &node.kind {
        MarkdownKind::Text(value) | MarkdownKind::InlineCode(value) => value.clone(),
        MarkdownKind::CodeBlock { text, .. } => text.clone(),
        MarkdownKind::SoftBreak | MarkdownKind::HardBreak => "\n".into(),
        MarkdownKind::Rule | MarkdownKind::TaskMarker(_) | MarkdownKind::FootnoteReference(_) => {
            String::new()
        }
        MarkdownKind::Container(_) => node.children.iter().map(inline_text).collect(),
    }
}

fn compact_inline(text: String) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn nonempty(text: String) -> Option<String> {
    (!text.is_empty()).then_some(text)
}

fn joined(nodes: &[MarkdownNode], separator: &str, keep_empty: bool) -> String {
    nodes
        .iter()
        .map(block_text)
        .filter(|text| keep_empty || !text.is_empty())
        .collect::<Vec<_>>()
        .join(separator)
}

fn block_text(node: &MarkdownNode) -> String {
    match &node.kind {
        MarkdownKind::Container(Tag::BlockQuote(_)) => joined(&node.children, "\n\n", false),
        MarkdownKind::Container(Tag::Paragraph) | MarkdownKind::Container(Tag::Heading { .. }) => {
            compact_inline(inline_text(node))
        }
        MarkdownKind::CodeBlock { text, .. } => text.trim().to_owned(),
        MarkdownKind::Container(Tag::List(_)) => joined(&node.children, "\n", false),
        MarkdownKind::Container(Tag::Item) => joined(&node.children, " ", false),
        MarkdownKind::Container(Tag::Table(_)) => joined(&node.children, "\n", false),
        MarkdownKind::Container(Tag::TableHead) | MarkdownKind::Container(Tag::TableRow) => {
            joined(&node.children, "\t", true)
        }
        MarkdownKind::Container(Tag::TableCell) => compact_inline(inline_text(node)),
        MarkdownKind::Rule => String::new(),
        _ => compact_inline(inline_text(node)),
    }
}

fn find_first_paragraph(node: &MarkdownNode) -> Option<String> {
    if matches!(node.kind, MarkdownKind::Container(Tag::Paragraph)) {
        let text = compact_inline(inline_text(node));
        if !text.is_empty() {
            return Some(text);
        }
    }
    node.children.iter().find_map(find_first_paragraph)
}

fn full_text(blocks: &[MarkdownNode]) -> String {
    let text = blocks
        .iter()
        .filter_map(|block| nonempty(block_text(block)))
        .collect::<Vec<_>>()
        .join("\n\n");
    let mut result = String::new();
    let mut blank = 0;
    for line in text.lines().map(str::trim) {
        if line.is_empty() {
            blank += 1;
            continue;
        }
        if !result.is_empty() {
            result.push_str(if blank == 0 { "\n" } else { "\n\n" });
        }
        result.push_str(line);
        blank = 0;
    }
    result
}

/// Amount of parsed Markdown content returned by the extractor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlainTextMode {
    #[default]
    All,
    FirstLine,
    FirstParagraph,
}

fn first_line(all: &str) -> String {
    all.split('\n')
        .find(|line| !line.is_empty())
        .unwrap_or("")
        .to_owned()
}

/// Parse GFM Markdown, remove presentation markup, and preserve visible text.
pub fn extract_markdown_plain_text(markdown: &str, mode: PlainTextMode) -> String {
    let blocks = dsh_ui_prelude::markdown::parse(markdown);
    let all = full_text(&blocks);
    match mode {
        PlainTextMode::All => all,
        PlainTextMode::FirstLine => first_line(&all),
        PlainTextMode::FirstParagraph => blocks
            .iter()
            .find_map(find_first_paragraph)
            .unwrap_or_else(|| first_line(&all)),
    }
}

/// The first-line projection used for temporary plan-review navigation params.
pub fn markdown_first_line(markdown: &str) -> String {
    extract_markdown_plain_text(markdown, PlainTextMode::FirstLine)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_markup_but_keeps_labels_alt_text_and_code() {
        let markdown =
            "# **Bold** [link](https://example.com) ![alt text](image.png) `x=1`\n\nbody";
        assert_eq!(
            extract_markdown_plain_text(markdown, PlainTextMode::FirstLine),
            "Bold link alt text x=1"
        );
    }

    #[test]
    fn first_line_and_first_paragraph_follow_visible_text_boundaries() {
        let markdown = "\n# Title\ncontinued\n\nfirst paragraph\n\nsecond";
        assert_eq!(
            extract_markdown_plain_text(markdown, PlainTextMode::FirstLine),
            "Title"
        );
        assert_eq!(
            extract_markdown_plain_text(markdown, PlainTextMode::FirstParagraph),
            "continued"
        );
    }

    #[test]
    fn lists_tables_and_code_blocks_keep_readable_text() {
        let markdown =
            "- one\n- two\n\n| A | B |\n| - | - |\n| x | y |\n\n```rust\nfn main() {}\n```";
        let all = extract_markdown_plain_text(markdown, PlainTextMode::All);
        assert!(all.contains("one\ntwo"), "{all}");
        assert!(all.contains("A\tB"), "{all}");
        assert!(all.contains("fn main() {}"), "{all}");
    }
}
