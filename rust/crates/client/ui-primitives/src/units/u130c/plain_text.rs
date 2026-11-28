//! Markdown-to-plain-text projection for compact summaries and labels.

use dsh_ui_prelude::markdown::{MarkdownKind, MarkdownNode, Tag, parse};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MarkdownPlainTextMode {
    #[default]
    All,
    FirstLine,
    FirstParagraph,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MarkdownPlainTextOptions {
    pub mode: MarkdownPlainTextMode,
}

const BLOCK_OPEN: char = '\u{e100}';
const BLOCK_CLOSE: char = '\u{e101}';
const TAG_OPEN: char = '\u{e120}';
const TAG_CLOSE: char = '\u{e121}';

fn html_tag_name_start(text: &str) -> Option<usize> {
    let rest = text.strip_prefix('<')?;
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    let mut len = 0;
    for ch in rest.chars() {
        if len == 0 && !ch.is_ascii_alphabetic() {
            return None;
        }
        if !(ch.is_ascii_alphanumeric() || ch == '-' || ch == ':') {
            break;
        }
        len += ch.len_utf8();
    }
    (len > 0).then_some(len)
}

fn encode_html_tags(source: &str, replacements: &mut Vec<String>) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let looks_like_tag = html_tag_name_start(tail).is_some()
            || tail.starts_with("<!--")
            || tail.starts_with("<!")
            || tail.starts_with("<?");
        if !looks_like_tag {
            out.push('<');
            rest = &tail[1..];
            continue;
        }
        let Some(end) = tail.find('>') else {
            out.push_str(tail);
            rest = "";
            break;
        };
        let raw = &tail[..=end];
        let index = replacements.len();
        replacements.push(raw.to_owned());
        out.push(TAG_OPEN);
        out.push_str(&index.to_string());
        out.push(TAG_CLOSE);
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}

fn html_block_end(lines: &[&str], start: usize) -> Option<usize> {
    let first = lines[start].trim_start();
    let name_len = html_tag_name_start(first)?;
    let name = &first[1..1 + name_len];
    if first.starts_with("</") {
        return None;
    }
    let closing = format!("</{name}>");
    let self_closed = first.trim_end().ends_with("/>") || first.contains(&closing);
    if self_closed {
        return Some(start + 1);
    }
    for end in start + 1..lines.len() {
        if lines[end].trim().is_empty() {
            return None;
        }
        if lines[end].contains(&closing) {
            return Some(end + 1);
        }
    }
    None
}

fn protect_html_blocks(source: &str, replacements: &mut Vec<String>) -> String {
    let lines: Vec<&str> = source.split('\n').collect();
    let mut out = Vec::with_capacity(lines.len());
    let mut at = 0;
    while at < lines.len() {
        let line = lines[at];
        if line.trim_start().starts_with('<')
            && let Some(end) = html_block_end(&lines, at)
        {
            let raw = lines[at..end].join("\n");
            let index = replacements.len();
            replacements.push(raw);
            out.push(format!("{BLOCK_OPEN}{index}{BLOCK_CLOSE}"));
            at = end;
        } else {
            out.push(line.to_owned());
            at += 1;
        }
    }
    out.join("\n")
}

pub(crate) fn encode_raw_html(markdown: &str) -> (String, Vec<String>, Vec<String>) {
    let mut blocks = Vec::new();
    let protected = protect_html_blocks(markdown, &mut blocks);
    let mut tags = Vec::new();
    let encoded = encode_html_tags(&protected, &mut tags);
    (encoded, blocks, tags)
}

pub(crate) fn decode_raw_html_mode(
    mut text: String,
    blocks: &[String],
    tags: &[String],
    preserve: bool,
) -> String {
    for (index, raw) in blocks.iter().enumerate() {
        text = text.replace(
            &format!("{BLOCK_OPEN}{index}{BLOCK_CLOSE}"),
            if preserve { raw } else { "" },
        );
    }
    for (index, raw) in tags.iter().enumerate() {
        text = text.replace(
            &format!("{TAG_OPEN}{index}{TAG_CLOSE}"),
            if preserve { raw } else { "" },
        );
    }
    text
}

fn decode_raw_html(text: String, blocks: &[String], tags: &[String]) -> String {
    decode_raw_html_mode(text, blocks, tags, true)
}

fn compact_inline(text: String) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn inline_text(node: &MarkdownNode) -> String {
    match &node.kind {
        MarkdownKind::Text(text) | MarkdownKind::InlineCode(text) => text.clone(),
        MarkdownKind::CodeBlock { text, .. } => text.clone(),
        MarkdownKind::HardBreak => "\n".to_owned(),
        MarkdownKind::SoftBreak => "\n".to_owned(),
        _ => node.children.iter().map(inline_text).collect(),
    }
}

fn join_nonempty(parts: impl Iterator<Item = String>, separator: &str) -> String {
    parts
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(separator)
}

fn block_text(node: &MarkdownNode) -> String {
    match &node.kind {
        MarkdownKind::Container(Tag::BlockQuote(_)) => {
            join_nonempty(node.children.iter().map(block_text), "\n\n")
        }
        MarkdownKind::Container(Tag::Paragraph) | MarkdownKind::Container(Tag::Heading { .. }) => {
            compact_inline(inline_text(node))
        }
        MarkdownKind::CodeBlock { text, .. } => text.trim().to_owned(),
        MarkdownKind::Container(Tag::List(_)) => {
            join_nonempty(node.children.iter().map(block_text), "\n")
        }
        MarkdownKind::Container(Tag::Item) => {
            join_nonempty(node.children.iter().map(block_text), " ")
        }
        MarkdownKind::Container(Tag::Table(_)) => {
            join_nonempty(node.children.iter().map(block_text), "\n")
        }
        MarkdownKind::Container(Tag::TableRow) | MarkdownKind::Container(Tag::TableHead) => node
            .children
            .iter()
            .map(block_text)
            .collect::<Vec<_>>()
            .join("\t"),
        MarkdownKind::Container(Tag::TableCell) => compact_inline(inline_text(node)),
        MarkdownKind::Rule | MarkdownKind::Container(Tag::FootnoteDefinition(_)) => String::new(),
        _ => compact_inline(inline_text(node)),
    }
}

fn full_text(root: &[MarkdownNode]) -> String {
    let joined = join_nonempty(root.iter().map(block_text), "\n\n");
    let mut lines: Vec<String> = joined.lines().map(|line| line.trim().to_owned()).collect();
    let mut compacted = String::new();
    let mut blanks = 0;
    for line in lines.drain(..) {
        if line.is_empty() {
            blanks += 1;
        } else {
            blanks = 0;
        }
        if blanks <= 1 {
            compacted.push_str(&line);
            compacted.push('\n');
        }
    }
    compacted.trim().to_owned()
}

fn find_first_paragraph(node: &MarkdownNode) -> Option<String> {
    if matches!(&node.kind, MarkdownKind::Container(Tag::Paragraph)) {
        let text = compact_inline(inline_text(node));
        if !text.is_empty() {
            return Some(text);
        }
    }
    node.children.iter().find_map(find_first_paragraph)
}

/// Parse GFM Markdown, remove presentation markup, and preserve raw HTML literally.
pub fn extract_markdown_plain_text(markdown: &str, options: MarkdownPlainTextOptions) -> String {
    let (encoded, blocks, tags) = encode_raw_html(markdown);
    let root = parse(&encoded);
    let all = decode_raw_html(full_text(&root), &blocks, &tags);
    match options.mode {
        MarkdownPlainTextMode::All => all,
        MarkdownPlainTextMode::FirstLine => all
            .split('\n')
            .find(|line| !line.is_empty())
            .unwrap_or("")
            .to_owned(),
        MarkdownPlainTextMode::FirstParagraph => root
            .iter()
            .find_map(find_first_paragraph)
            .map(|text| {
                let decoded = decode_raw_html(text, &blocks, &tags);
                // A protected raw HTML block is paragraph-shaped in the Markdown
                // projection but line-oriented in the oracle extraction.
                if decoded.starts_with('<') && decoded.contains('\n') {
                    decoded.lines().next().unwrap_or("").to_owned()
                } else {
                    decoded
                }
            })
            .or_else(|| {
                all.split('\n')
                    .find(|line| !line.is_empty())
                    .map(str::to_owned)
            })
            .unwrap_or_default(),
    }
}

pub fn extract_markdown_plain_text_default(markdown: &str) -> String {
    extract_markdown_plain_text(markdown, MarkdownPlainTextOptions::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MARKDOWN: &str = "# Release notes\n\nFirst **paragraph** with [a link](https://example.com) and ![diagram](diagram.png).\n\n- shipped\n- `verified`\n\n```ts\nconst ready = true\n```";

    #[test]
    fn projects_complete_gfm_without_presentation_syntax() {
        assert_eq!(
            extract_markdown_plain_text_default(MARKDOWN),
            "Release notes\n\nFirst paragraph with a link and diagram.\n\nshipped\nverified\n\nconst ready = true"
        );
    }

    #[test]
    fn selects_first_line_and_first_semantic_paragraph() {
        assert_eq!(
            extract_markdown_plain_text(
                MARKDOWN,
                MarkdownPlainTextOptions {
                    mode: MarkdownPlainTextMode::FirstLine
                }
            ),
            "Release notes"
        );
        assert_eq!(
            extract_markdown_plain_text(
                MARKDOWN,
                MarkdownPlainTextOptions {
                    mode: MarkdownPlainTextMode::FirstParagraph
                }
            ),
            "First paragraph with a link and diagram."
        );
    }

    #[test]
    fn preserves_raw_html_literally() {
        let block = "<background-job-complete id=\"trajectory-ui-watch\">\nCommand: pnpm test\nExit code: 0\n</background-job-complete>";
        assert_eq!(extract_markdown_plain_text_default(block), block);
        assert_eq!(
            extract_markdown_plain_text_default("**Status:** <span data-state=\"ok\">ready</span>"),
            "Status: <span data-state=\"ok\">ready</span>"
        );
        assert_eq!(
            extract_markdown_plain_text(
                block,
                MarkdownPlainTextOptions {
                    mode: MarkdownPlainTextMode::FirstParagraph
                }
            ),
            "<background-job-complete id=\"trajectory-ui-watch\">"
        );
    }

    #[test]
    fn projects_tables_references_breaks_and_block_structure() {
        let markdown = "> first\\\n> second with ![diagram][asset] and <span>visible</span>\n\n---\n\n| Name | Value |\n| --- | --- |\n| alpha | `1` |\n\n[asset]: diagram.png";
        assert_eq!(
            extract_markdown_plain_text_default(markdown),
            "first second with diagram and <span>visible</span>\n\nName\tValue\nalpha\t1"
        );
    }
}
