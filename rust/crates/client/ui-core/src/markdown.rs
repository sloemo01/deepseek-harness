//! Neutral parsed markdown tree.
//!
//! The parser produces DOM-independent structure only. Raw HTML events are
//! dropped at parse time: no adapter ever receives markup that could be
//! interpolated into `innerHTML`.

use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

/// Table column alignment.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TableAlignment {
    None,
    Left,
    Center,
    Right,
}

impl From<Alignment> for TableAlignment {
    fn from(value: Alignment) -> Self {
        match value {
            Alignment::None => Self::None,
            Alignment::Left => Self::Left,
            Alignment::Center => Self::Center,
            Alignment::Right => Self::Right,
        }
    }
}

/// Block-level markdown structure.
#[derive(Clone, Debug, PartialEq)]
pub enum MarkdownBlock {
    Paragraph(Vec<MarkdownInline>),
    Heading {
        depth: u8,
        children: Vec<MarkdownInline>,
    },
    BlockQuote(Vec<MarkdownBlock>),
    CodeBlock {
        language: Option<String>,
        meta: Option<String>,
        code: String,
    },
    List {
        ordered: bool,
        start: Option<u64>,
        items: Vec<Vec<MarkdownBlock>>,
    },
    Table {
        alignments: Vec<TableAlignment>,
        header: Vec<Vec<MarkdownInline>>,
        rows: Vec<Vec<Vec<MarkdownInline>>>,
    },
    FootnoteDefinition {
        label: String,
        children: Vec<MarkdownBlock>,
    },
    ThematicBreak,
}

/// Inline markdown structure.
#[derive(Clone, Debug, PartialEq)]
pub enum MarkdownInline {
    Text(String),
    Code(String),
    Strong(Vec<MarkdownInline>),
    Emphasis(Vec<MarkdownInline>),
    Delete(Vec<MarkdownInline>),
    Superscript(Vec<MarkdownInline>),
    Subscript(Vec<MarkdownInline>),
    Link {
        href: String,
        title: Option<String>,
        children: Vec<MarkdownInline>,
    },
    Image {
        src: String,
        title: Option<String>,
        alt: String,
    },
    FootnoteReference(String),
    SoftBreak,
    HardBreak,
}

impl MarkdownInline {
    /// Plain-text projection used for image alt text and accessible labels.
    pub fn plain_text(inlines: &[Self]) -> String {
        let mut out = String::new();
        for inline in inlines {
            match inline {
                Self::Text(text) | Self::Code(text) => out.push_str(text),
                Self::Strong(children)
                | Self::Emphasis(children)
                | Self::Delete(children)
                | Self::Superscript(children)
                | Self::Subscript(children) => out.push_str(&Self::plain_text(children)),
                Self::Link { children, .. } => out.push_str(&Self::plain_text(children)),
                Self::Image { alt, .. } => out.push_str(alt),
                Self::FootnoteReference(label) => {
                    out.push('[');
                    out.push_str(label);
                    out.push(']');
                }
                Self::SoftBreak | Self::HardBreak => out.push('\n'),
            }
        }
        out
    }
}

enum Frame {
    Root {
        blocks: Vec<MarkdownBlock>,
    },
    Paragraph {
        inlines: Vec<MarkdownInline>,
    },
    Heading {
        depth: u8,
        inlines: Vec<MarkdownInline>,
    },
    BlockQuote {
        blocks: Vec<MarkdownBlock>,
    },
    CodeBlock {
        kind: CodeBlockKind<'static>,
        code: String,
    },
    HtmlBlock,
    List {
        start: Option<u64>,
        items: Vec<Vec<MarkdownBlock>>,
    },
    Item {
        blocks: Vec<MarkdownBlock>,
    },
    FootnoteDefinition {
        label: String,
        blocks: Vec<MarkdownBlock>,
    },
    Table {
        alignments: Vec<TableAlignment>,
        header: Vec<Vec<MarkdownInline>>,
        rows: Vec<Vec<Vec<MarkdownInline>>>,
    },
    TableHead {
        cells: Vec<Vec<MarkdownInline>>,
    },
    TableRow {
        cells: Vec<Vec<MarkdownInline>>,
    },
    TableCell {
        inlines: Vec<MarkdownInline>,
    },
    Emphasis {
        inlines: Vec<MarkdownInline>,
    },
    Strong {
        inlines: Vec<MarkdownInline>,
    },
    Strikethrough {
        inlines: Vec<MarkdownInline>,
    },
    Superscript {
        inlines: Vec<MarkdownInline>,
    },
    Subscript {
        inlines: Vec<MarkdownInline>,
    },
    Link {
        href: String,
        title: Option<String>,
        inlines: Vec<MarkdownInline>,
    },
    Image {
        src: String,
        title: Option<String>,
        inlines: Vec<MarkdownInline>,
    },
    Ignored,
}

enum Finished {
    Block(MarkdownBlock),
    Inline(MarkdownInline),
    Item(Vec<MarkdownBlock>),
    TableCell(Vec<MarkdownInline>),
    TableHead(Vec<Vec<MarkdownInline>>),
    TableRow(Vec<Vec<MarkdownInline>>),
    Ignored,
}

fn append_block(frame: &mut Frame, block: MarkdownBlock) {
    match frame {
        Frame::Root { blocks }
        | Frame::BlockQuote { blocks }
        | Frame::Item { blocks }
        | Frame::FootnoteDefinition { blocks, .. } => blocks.push(block),
        _ => {}
    }
}

fn append_inline(frame: &mut Frame, inline: MarkdownInline) {
    match frame {
        Frame::Paragraph { inlines }
        | Frame::Heading { inlines, .. }
        | Frame::TableCell { inlines }
        | Frame::Emphasis { inlines }
        | Frame::Strong { inlines }
        | Frame::Strikethrough { inlines }
        | Frame::Superscript { inlines }
        | Frame::Subscript { inlines }
        | Frame::Link { inlines, .. }
        | Frame::Image { inlines, .. } => inlines.push(inline),
        Frame::CodeBlock { code, .. } => {
            if let MarkdownInline::Text(text) = inline {
                code.push_str(&text);
            }
        }
        _ => {}
    }
}

fn append_finished(parent: &mut Frame, finished: Finished) {
    match finished {
        Finished::Block(block) => append_block(parent, block),
        Finished::Inline(inline) => append_inline(parent, inline),
        Finished::Item(blocks) => {
            if let Frame::List { items, .. } = parent {
                items.push(blocks);
            }
        }
        Finished::TableCell(cell) => match parent {
            Frame::TableHead { cells } | Frame::TableRow { cells } => cells.push(cell),
            _ => {}
        },
        Finished::TableHead(header) => {
            if let Frame::Table { header: target, .. } = parent {
                *target = header;
            }
        }
        Finished::TableRow(row) => {
            if let Frame::Table { rows, .. } = parent {
                rows.push(row);
            }
        }
        Finished::Ignored => {}
    }
}

fn finish_frame(frame: Frame) -> Finished {
    match frame {
        Frame::Root { .. } => Finished::Ignored,
        Frame::Paragraph { inlines } => Finished::Block(MarkdownBlock::Paragraph(inlines)),
        Frame::Heading { depth, inlines } => Finished::Block(MarkdownBlock::Heading {
            depth,
            children: inlines,
        }),
        Frame::BlockQuote { blocks } => Finished::Block(MarkdownBlock::BlockQuote(blocks)),
        Frame::CodeBlock { kind, code } => {
            let info = match kind {
                CodeBlockKind::Fenced(info) => Some(info.into_string()),
                CodeBlockKind::Indented => None,
            };
            let (language, meta) = info
                .map(|info| {
                    let mut parts = info.split_whitespace();
                    let language = parts
                        .next()
                        .filter(|part| !part.is_empty())
                        .map(str::to_owned);
                    let meta = parts.collect::<Vec<_>>().join(" ");
                    let meta = (!meta.is_empty()).then_some(meta);
                    (language, meta)
                })
                .unwrap_or((None, None));
            Finished::Block(MarkdownBlock::CodeBlock {
                language,
                meta,
                code,
            })
        }
        Frame::HtmlBlock => Finished::Ignored,
        Frame::List { start, items } => Finished::Block(MarkdownBlock::List {
            ordered: start.is_some(),
            start,
            items,
        }),
        Frame::Item { blocks } => Finished::Item(blocks),
        Frame::FootnoteDefinition { label, blocks } => {
            Finished::Block(MarkdownBlock::FootnoteDefinition {
                label,
                children: blocks,
            })
        }
        Frame::Table {
            alignments,
            header,
            rows,
        } => Finished::Block(MarkdownBlock::Table {
            alignments,
            header,
            rows,
        }),
        Frame::TableHead { cells } => Finished::TableHead(cells),
        Frame::TableRow { cells } => Finished::TableRow(cells),
        Frame::TableCell { inlines } => Finished::TableCell(inlines),
        Frame::Emphasis { inlines } => Finished::Inline(MarkdownInline::Emphasis(inlines)),
        Frame::Strong { inlines } => Finished::Inline(MarkdownInline::Strong(inlines)),
        Frame::Strikethrough { inlines } => Finished::Inline(MarkdownInline::Delete(inlines)),
        Frame::Superscript { inlines } => Finished::Inline(MarkdownInline::Superscript(inlines)),
        Frame::Subscript { inlines } => Finished::Inline(MarkdownInline::Subscript(inlines)),
        Frame::Link {
            href,
            title,
            inlines,
        } => Finished::Inline(MarkdownInline::Link {
            href,
            title,
            children: inlines,
        }),
        Frame::Image {
            src,
            title,
            inlines,
        } => Finished::Inline(MarkdownInline::Image {
            src,
            title,
            alt: MarkdownInline::plain_text(&inlines),
        }),
        Frame::Ignored => Finished::Ignored,
    }
}

fn heading_depth(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

/// Parse GitHub-flavored markdown into a neutral tree.
///
/// Raw HTML block and inline events are discarded rather than preserved as
/// text or markup. This is deliberately stricter than CommonMark rendering and
/// matches the browser product rule that parsed markdown never becomes HTML.
pub fn parse_markdown(text: &str) -> Vec<MarkdownBlock> {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_SUPERSCRIPT
        | Options::ENABLE_SUBSCRIPT;
    let parser = Parser::new_ext(text, options);
    let mut stack = vec![Frame::Root { blocks: Vec::new() }];

    for event in parser {
        match event {
            Event::Start(tag) => {
                let frame = match tag {
                    Tag::Paragraph => Frame::Paragraph {
                        inlines: Vec::new(),
                    },
                    Tag::Heading { level, .. } => Frame::Heading {
                        depth: heading_depth(level),
                        inlines: Vec::new(),
                    },
                    Tag::BlockQuote(_) => Frame::BlockQuote { blocks: Vec::new() },
                    Tag::CodeBlock(kind) => Frame::CodeBlock {
                        kind: kind.into_static(),
                        code: String::new(),
                    },
                    Tag::HtmlBlock => Frame::HtmlBlock,
                    Tag::List(start) => Frame::List {
                        start,
                        items: Vec::new(),
                    },
                    Tag::Item => Frame::Item { blocks: Vec::new() },
                    Tag::FootnoteDefinition(label) => Frame::FootnoteDefinition {
                        label: label.into_string(),
                        blocks: Vec::new(),
                    },
                    Tag::Table(alignments) => Frame::Table {
                        alignments: alignments.into_iter().map(TableAlignment::from).collect(),
                        header: Vec::new(),
                        rows: Vec::new(),
                    },
                    Tag::TableHead => Frame::TableHead { cells: Vec::new() },
                    Tag::TableRow => Frame::TableRow { cells: Vec::new() },
                    Tag::TableCell => Frame::TableCell {
                        inlines: Vec::new(),
                    },
                    Tag::Emphasis => Frame::Emphasis {
                        inlines: Vec::new(),
                    },
                    Tag::Strong => Frame::Strong {
                        inlines: Vec::new(),
                    },
                    Tag::Strikethrough => Frame::Strikethrough {
                        inlines: Vec::new(),
                    },
                    Tag::Superscript => Frame::Superscript {
                        inlines: Vec::new(),
                    },
                    Tag::Subscript => Frame::Subscript {
                        inlines: Vec::new(),
                    },
                    Tag::Link {
                        dest_url, title, ..
                    } => Frame::Link {
                        href: dest_url.into_string(),
                        title: (!title.is_empty()).then(|| title.into_string()),
                        inlines: Vec::new(),
                    },
                    Tag::Image {
                        dest_url, title, ..
                    } => Frame::Image {
                        src: dest_url.into_string(),
                        title: (!title.is_empty()).then(|| title.into_string()),
                        inlines: Vec::new(),
                    },
                    Tag::MetadataBlock(_)
                    | Tag::DefinitionList
                    | Tag::DefinitionListTitle
                    | Tag::DefinitionListDefinition => Frame::Ignored,
                };
                stack.push(frame);
            }
            Event::End(end) => {
                // Pop exactly one container. The parser emits balanced events;
                // malformed nesting is impossible at this typed boundary.
                if matches!(
                    end,
                    TagEnd::Paragraph
                        | TagEnd::Heading(_)
                        | TagEnd::BlockQuote(_)
                        | TagEnd::CodeBlock
                        | TagEnd::HtmlBlock
                        | TagEnd::List(_)
                        | TagEnd::Item
                        | TagEnd::FootnoteDefinition
                        | TagEnd::Table
                        | TagEnd::TableHead
                        | TagEnd::TableRow
                        | TagEnd::TableCell
                        | TagEnd::Emphasis
                        | TagEnd::Strong
                        | TagEnd::Strikethrough
                        | TagEnd::Superscript
                        | TagEnd::Subscript
                        | TagEnd::Link
                        | TagEnd::Image
                        | TagEnd::MetadataBlock(_)
                        | TagEnd::DefinitionList
                        | TagEnd::DefinitionListTitle
                        | TagEnd::DefinitionListDefinition
                ) {
                    if stack.len() > 1 {
                        let frame = stack.pop().expect("len checked");
                        let finished = finish_frame(frame);
                        if let Some(parent) = stack.last_mut() {
                            append_finished(parent, finished);
                        }
                    }
                }
            }
            Event::Text(text) => {
                if let Some(Frame::CodeBlock { code, .. }) = stack.last_mut() {
                    code.push_str(&text);
                } else if let Some(frame) = stack.last_mut() {
                    append_inline(frame, MarkdownInline::Text(text.into_string()));
                }
            }
            Event::Code(code) => {
                if let Some(frame) = stack.last_mut() {
                    append_inline(frame, MarkdownInline::Code(code.into_string()));
                }
            }
            Event::InlineMath(math) | Event::DisplayMath(math) => {
                if let Some(frame) = stack.last_mut() {
                    append_inline(frame, MarkdownInline::Code(math.into_string()));
                }
            }
            Event::Html(_) | Event::InlineHtml(_) => {
                // Security invariant: raw HTML is dropped, never re-emitted.
            }
            Event::FootnoteReference(label) => {
                if let Some(frame) = stack.last_mut() {
                    append_inline(
                        frame,
                        MarkdownInline::FootnoteReference(label.into_string()),
                    );
                }
            }
            Event::SoftBreak => {
                if let Some(frame) = stack.last_mut() {
                    append_inline(frame, MarkdownInline::SoftBreak);
                }
            }
            Event::HardBreak => {
                if let Some(frame) = stack.last_mut() {
                    append_inline(frame, MarkdownInline::HardBreak);
                }
            }
            Event::Rule => {
                if let Some(frame) = stack.last_mut() {
                    append_block(frame, MarkdownBlock::ThematicBreak);
                }
            }
            Event::TaskListMarker(checked) => {
                if let Some(frame) = stack.last_mut() {
                    append_inline(
                        frame,
                        MarkdownInline::Text(if checked {
                            "☑ ".to_owned()
                        } else {
                            "☐ ".to_owned()
                        }),
                    );
                }
            }
        }
    }

    match stack.pop() {
        Some(Frame::Root { blocks }) => blocks,
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_basic_blocks_and_inline_structure() {
        let blocks = parse_markdown("# Title\n\nHello **strong** and `code`.\n\n- one\n- two\n");
        assert!(matches!(
            &blocks[0],
            MarkdownBlock::Heading { depth: 1, .. }
        ));
        assert!(matches!(&blocks[1], MarkdownBlock::Paragraph(_)));
        assert!(matches!(
            &blocks[2],
            MarkdownBlock::List { ordered: false, .. }
        ));
    }

    #[test]
    fn drops_raw_html_entirely() {
        let blocks = parse_markdown("before <script>alert(1)</script> after\n\n<div>block</div>");
        let text = format!("{blocks:?}");
        assert!(!text.contains("script"));
        assert!(!text.contains("<div>"));
    }
}
