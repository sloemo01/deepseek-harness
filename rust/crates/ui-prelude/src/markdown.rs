//! CommonMark/GFM presentation data with source-offset identity during streaming.

use std::ops::Range;

pub use pulldown_cmark::{Alignment, CodeBlockKind, HeadingLevel, Tag};
use pulldown_cmark::{Event, Options, Parser};

#[derive(Clone, Debug, PartialEq)]
pub enum MarkdownKind {
    Container(Tag<'static>),
    CodeBlock { info: Option<String>, text: String },
    Text(String),
    InlineCode(String),
    SoftBreak,
    HardBreak,
    Rule,
    TaskMarker(bool),
    FootnoteReference(String),
}

/// A block or inline node. Code blocks keep their source text separate from inline styling.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkdownNode {
    pub source: Range<usize>,
    pub kind: MarkdownKind,
    pub children: Vec<Self>,
}

/// Parse a settled document. Raw HTML is not presented or executed.
pub fn parse(source: &str) -> Vec<MarkdownNode> {
    parse_at(source, 0)
}

fn parse_at(source: &str, base: usize) -> Vec<MarkdownNode> {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_GFM;
    let mut blocks = Vec::new();
    let mut stack: Vec<MarkdownNode> = Vec::new();
    for (event, span) in Parser::new_ext(source, options).into_offset_iter() {
        let source = base + span.start..base + span.end;
        let node = |kind| MarkdownNode {
            source: source.clone(),
            kind,
            children: Vec::new(),
        };
        let item = match event {
            Event::Start(Tag::HtmlBlock)
            | Event::End(pulldown_cmark::TagEnd::HtmlBlock)
            | Event::Html(_)
            | Event::InlineHtml(_) => continue,
            Event::Start(tag) => {
                let kind = match tag {
                    Tag::CodeBlock(fence) => MarkdownKind::CodeBlock {
                        info: match fence {
                            CodeBlockKind::Indented => None,
                            CodeBlockKind::Fenced(info) => Some(info.into_string()),
                        },
                        text: String::new(),
                    },
                    other => MarkdownKind::Container(other.into_static()),
                };
                stack.push(node(kind));
                continue;
            }
            Event::End(_) => stack.pop().expect("balanced CommonMark events"),
            Event::Text(text) => {
                if let Some(MarkdownNode {
                    kind: MarkdownKind::CodeBlock { text: body, .. },
                    ..
                }) = stack.last_mut()
                {
                    body.push_str(&text);
                    continue;
                }
                node(MarkdownKind::Text(text.into_string()))
            }
            Event::Code(text) => node(MarkdownKind::InlineCode(text.into_string())),
            Event::SoftBreak => node(MarkdownKind::SoftBreak),
            Event::HardBreak => node(MarkdownKind::HardBreak),
            Event::Rule => node(MarkdownKind::Rule),
            Event::TaskListMarker(checked) => node(MarkdownKind::TaskMarker(checked)),
            Event::FootnoteReference(name) => {
                node(MarkdownKind::FootnoteReference(name.into_string()))
            }
            Event::InlineMath(_) | Event::DisplayMath(_) => continue,
        };
        if let Some(parent) = stack.last_mut() {
            parent.children.push(item);
        } else {
            blocks.push(item);
        }
    }
    blocks
}

/// Streaming blocks retain their absolute source offset when they move from tail to prefix.
/// Use `(generation(), node.source.start)` as the render identity for a top-level block.
#[derive(Default)]
pub struct StreamingMarkdown {
    source: String,
    generation: u64,
    cut: usize,
    frozen: Vec<MarkdownNode>,
    tail: Vec<MarkdownNode>,
    document_links: bool,
    settled: bool,
}

impl StreamingMarkdown {
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn blocks(&self) -> impl Iterator<Item = &MarkdownNode> {
        self.frozen.iter().chain(&self.tail)
    }

    /// Replace a cumulative snapshot. A non-append snapshot invalidates prior render identities.
    pub fn update(&mut self, source: &str) {
        if let Some(chunk) = source.strip_prefix(&self.source) {
            self.append(chunk);
        } else {
            *self = Self {
                generation: self.generation + 1,
                ..Self::default()
            };
            self.append(source);
        }
    }

    pub fn append(&mut self, chunk: &str) {
        if chunk.is_empty() {
            return;
        }
        self.source.push_str(chunk);
        if !self.document_links && chunk.contains('[') {
            self.document_links = true;
            self.cut = 0;
            self.frozen.clear();
        }
        self.settled = false;
        self.tail = parse_at(&self.source[self.cut..], self.cut);

        // References and footnotes resolve across blocks; use the full grammar when they may occur.
        if self.document_links || self.tail.len() <= 2 {
            return;
        }
        let count = self.tail.len() - 2;
        let end = self.tail[count - 1].source.end;
        let next = self.tail[count].source.start;
        let cut = self.source[..next].rfind('\n').map_or(0, |i| i + 1);
        if cut >= end {
            self.cut = cut;
            self.frozen.extend(self.tail.drain(..count));
        }
    }

    /// Reparse the whole document once at completion.
    pub fn settle(&mut self) {
        if !self.settled {
            self.frozen.clear();
            self.cut = 0;
            self.tail = parse(&self.source);
            self.settled = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presents_gfm_blocks_and_inlines_without_raw_html() {
        let blocks = parse(
            "# Head\n\n**strong** ~~strike~~ `code` <b>text</b>\n\n| A | B |\n| :- | -: |\n| x | y |\n\n<script>omitted</script>",
        );
        assert!(matches!(
            blocks[0].kind,
            MarkdownKind::Container(Tag::Heading {
                level: HeadingLevel::H1,
                ..
            })
        ));
        let paragraph = &blocks[1].children;
        assert!(
            paragraph
                .iter()
                .any(|node| node.kind == MarkdownKind::Container(Tag::Strong))
        );
        assert!(
            paragraph
                .iter()
                .any(|node| node.kind == MarkdownKind::Container(Tag::Strikethrough))
        );
        assert!(
            paragraph
                .iter()
                .any(|node| node.kind == MarkdownKind::InlineCode("code".into()))
        );
        assert!(
            paragraph
                .iter()
                .any(|node| node.kind == MarkdownKind::Text("text".into()))
        );
        assert_eq!(
            blocks[2].kind,
            MarkdownKind::Container(Tag::Table(vec![Alignment::Left, Alignment::Right]))
        );
        assert_eq!(blocks.len(), 3);
    }

    #[test]
    fn streamed_fence_and_ambiguous_tail_match_full_parse_on_every_chunk() {
        let mut state = StreamingMarkdown::default();
        let mut source = String::new();
        for chunk in [
            "Intro\n\n",
            "First\n\n",
            "Next\n---\n\n",
            "```",
            "`rust\n",
            "println!(\"你\");\n",
            "```\n",
            "continued\n",
            "````",
            "\n\nAfter",
        ] {
            source.push_str(chunk);
            state.append(chunk);
            assert_eq!(
                state.blocks().cloned().collect::<Vec<_>>(),
                parse(&source),
                "{source}"
            );
        }
        assert!(!state.frozen.is_empty());
        assert_eq!(state.generation(), 0);
        state.settle();
        assert_eq!(state.blocks().cloned().collect::<Vec<_>>(), parse(&source));
    }

    #[test]
    fn late_reference_definitions_and_replaced_streams_refresh_prior_blocks() {
        let mut state = StreamingMarkdown::default();
        let source = "[earlier][link]\n\nSome\n\nMore\n\n";
        state.update(source);
        state.update(&format!("{source}[link]: https://example.com"));
        assert!(matches!(
            state.blocks().next().unwrap().children[0].kind,
            MarkdownKind::Container(Tag::Link { .. })
        ));
        assert_eq!(state.generation(), 0);
        state.update("new transcript");
        assert_eq!(state.generation(), 1);
        assert_eq!(
            state.blocks().cloned().collect::<Vec<_>>(),
            parse("new transcript")
        );
    }
}
