//! The mdast-shaped Markdown tree the renderer consumes, parsed with
//! pulldown-cmark (the migration's sanctioned CommonMark/GFM engine).
//!
//! Unlike the streaming projection in `dsh-ui-prelude::markdown` — which drops
//! raw HTML events for its chat surface — this tree preserves them so the
//! renderer can apply the oracle's literal-text/`omitHtml` decision itself,
//! keeps footnote definitions for the trailing section, and retains table
//! structure. Reference-style links resolve inside the parser exactly as
//! CommonMark specifies; an unresolved reference already reverts to its
//! bracketed source text there.

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

/// Node kinds mirroring the mdast union the oracle renderer switches on.
#[derive(Clone, Debug, PartialEq)]
pub enum MdKind {
    Root,
    Text(String),
    Paragraph,
    Heading(u8),
    Blockquote,
    ThematicBreak,
    Break,
    Strong,
    Emphasis,
    Delete,
    InlineCode(String),
    /// Raw HTML source; never enters the DOM — the renderer decides between
    /// literal text and nothing.
    Html(String),
    Code {
        lang: Option<String>,
        meta: Option<String>,
        value: String,
    },
    Math {
        display: bool,
        value: String,
    },
    List {
        ordered: bool,
        start: Option<u64>,
    },
    ListItem {
        checked: Option<bool>,
    },
    Table {
        alignments: Vec<MdAlign>,
    },
    TableRow,
    TableCell,
    Link {
        url: String,
    },
    Image {
        url: String,
        alt: String,
    },
    FootnoteReference(String),
    FootnoteDefinition(String),
}

/// mdast `alignType`: column alignment of a table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MdAlign {
    Left,
    Center,
    Right,
    None,
}

/// One syntax node. Children nest as in the source.
#[derive(Clone, Debug, PartialEq)]
pub struct MdNode {
    pub kind: MdKind,
    pub children: Vec<MdNode>,
    /// Byte range in the source document (render identity while streaming).
    pub source: std::ops::Range<usize>,
}

impl MdNode {
    fn new(kind: MdKind, source: std::ops::Range<usize>) -> Self {
        Self {
            kind,
            children: Vec::new(),
            source,
        }
    }
}

fn parse_options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_GFM
        | Options::ENABLE_MATH
}

/// Parse a settled document into the renderer's tree.
pub fn parse_markdown(source: &str) -> Vec<MdNode> {
    let mut top: Vec<MdNode> = Vec::new();
    let mut stack: Vec<MdNode> = Vec::new();
    // Fenced code meta: pulldown-cmark packs lang+meta into the info string.
    let split_info = |info: &str| -> (Option<String>, Option<String>) {
        let mut parts = info.splitn(2, char::is_whitespace);
        let lang = parts.next().unwrap_or("");
        let meta = parts.next().map(str::trim).filter(|m| !m.is_empty());
        (
            (!lang.is_empty()).then(|| lang.to_string()),
            meta.map(str::to_string),
        )
    };
    for (event, span) in Parser::new_ext(source, parse_options()).into_offset_iter() {
        let range = span.start..span.end;
        let node = |kind: MdKind| MdNode::new(kind, range.clone());
        if let Event::Start(tag) = event {
            match tag {
                Tag::HtmlBlock => continue, // raw HTML content arrives as Html events
                Tag::CodeBlock(fence) => {
                    let (lang, meta) = match fence {
                        CodeBlockKind::Indented => (None, None),
                        CodeBlockKind::Fenced(info) => split_info(&info),
                    };
                    stack.push(node(MdKind::Code {
                        lang,
                        meta,
                        value: String::new(),
                    }));
                }
                Tag::Paragraph => stack.push(node(MdKind::Paragraph)),
                Tag::Heading { level, .. } => stack.push(node(MdKind::Heading(match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    HeadingLevel::H4 => 4,
                    HeadingLevel::H5 => 5,
                    HeadingLevel::H6 => 6,
                }))),
                Tag::BlockQuote(_) => stack.push(node(MdKind::Blockquote)),
                Tag::Strong => stack.push(node(MdKind::Strong)),
                Tag::Emphasis => stack.push(node(MdKind::Emphasis)),
                Tag::Strikethrough => stack.push(node(MdKind::Delete)),
                Tag::List(start) => stack.push(node(MdKind::List {
                    ordered: start.is_some(),
                    start,
                })),
                Tag::Item => stack.push(node(MdKind::ListItem { checked: None })),
                Tag::Table(alignments) => stack.push(node(MdKind::Table {
                    alignments: alignments
                        .iter()
                        .map(|a| match a {
                            pulldown_cmark::Alignment::Left => MdAlign::Left,
                            pulldown_cmark::Alignment::Center => MdAlign::Center,
                            pulldown_cmark::Alignment::Right => MdAlign::Right,
                            pulldown_cmark::Alignment::None => MdAlign::None,
                        })
                        .collect(),
                })),
                Tag::TableHead | Tag::TableRow => stack.push(node(MdKind::TableRow)),
                Tag::TableCell => stack.push(node(MdKind::TableCell)),
                Tag::Link { dest_url, .. } => stack.push(node(MdKind::Link {
                    url: dest_url.into_string(),
                })),
                Tag::Image { dest_url, .. } => stack.push(node(MdKind::Image {
                    url: dest_url.into_string(),
                    alt: String::new(),
                })),
                Tag::FootnoteDefinition(name) => {
                    stack.push(node(MdKind::FootnoteDefinition(name.into_string())))
                }
                _ => {}
            }
            continue;
        }
        if let Event::End(end) = event {
            // HtmlBlock and MathBlock never push; every other end pops its start.
            if matches!(end, TagEnd::HtmlBlock) {
                continue;
            }
            let finished = stack.pop().expect("balanced CommonMark events");
            if let Some(parent) = stack.last_mut() {
                parent.children.push(finished);
            } else {
                top.push(finished);
            }
            continue;
        }
        let item = match event {
            Event::Start(_) | Event::End(_) => unreachable!(),
            Event::Text(text) => {
                if let Some(MdNode {
                    kind: MdKind::Code { value, .. },
                    ..
                }) = stack.last_mut()
                {
                    value.push_str(&text);
                    continue;
                }
                if let Some(MdNode {
                    kind: MdKind::Image { alt, .. },
                    ..
                }) = stack.last_mut()
                {
                    alt.push_str(&text);
                    continue;
                }
                node(MdKind::Text(text.into_string()))
            }
            Event::InlineMath(text) => node(MdKind::Math {
                display: false,
                value: text.into_string(),
            }),
            Event::DisplayMath(text) => node(MdKind::Math {
                display: true,
                value: text.into_string(),
            }),
            Event::Code(text) => node(MdKind::InlineCode(text.into_string())),
            Event::Html(html) | Event::InlineHtml(html) => node(MdKind::Html(html.into_string())),
            Event::SoftBreak => node(MdKind::Text("\n".to_string())),
            Event::HardBreak => node(MdKind::Break),
            Event::Rule => node(MdKind::ThematicBreak),
            Event::TaskListMarker(checked) => {
                if let Some(MdNode {
                    kind: MdKind::ListItem { checked: mark },
                    ..
                }) = stack.last_mut()
                {
                    *mark = Some(checked);
                }
                continue;
            }
            Event::FootnoteReference(name) => node(MdKind::FootnoteReference(name.into_string())),
        };
        if let Some(parent) = stack.last_mut() {
            parent.children.push(item);
        } else {
            top.push(item);
        }
    }
    top
}

/// Collect footnote definitions keyed by their uppercase identifier in
/// document order; the first definition wins (`collectFootnotes`).
pub fn collect_footnote_definitions(nodes: &[MdNode]) -> Vec<(String, MdNode)> {
    let mut out: Vec<(String, MdNode)> = Vec::new();
    for node in nodes {
        if let MdKind::FootnoteDefinition(name) = &node.kind {
            let key = name.to_uppercase();
            if !out.iter().any(|(seen, _)| *seen == key) {
                out.push((key, node.clone()));
            }
            continue;
        }
        for (key, definition) in collect_footnote_definitions(&node.children) {
            if !out.iter().any(|(seen, _)| *seen == key) {
                out.push((key, definition));
            }
        }
    }
    out
}

/// A flow node renders nothing when it is whitespace-only or a footnote
/// definition; inline kinds pass through (`isFlowRenderable`).
pub fn is_flow_renderable(node: &MdNode) -> bool {
    if matches!(
        node.kind,
        MdKind::FootnoteDefinition(_) | MdKind::FootnoteReference(_)
    ) {
        return false;
    }
    if let MdKind::Text(text) = &node.kind {
        return !text.trim().is_empty();
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gfm_blocks_with_exact_structure() {
        let tree = parse_markdown(
            "# Head\n\n**strong** ~~strike~~ `code`\n\n- [x] done\n- [ ] todo\n\n1. one\n2. two\n",
        );
        assert!(matches!(tree[0].kind, MdKind::Heading(1)));
        let paragraph = &tree[1];
        assert!(matches!(paragraph.kind, MdKind::Paragraph));
        assert!(
            paragraph
                .children
                .iter()
                .any(|n| matches!(n.kind, MdKind::Strong))
        );
        assert!(
            paragraph
                .children
                .iter()
                .any(|n| matches!(n.kind, MdKind::Delete))
        );
        assert!(
            paragraph
                .children
                .iter()
                .any(|n| matches!(n.kind, MdKind::InlineCode(_)))
        );
        let list = tree
            .iter()
            .find(|n| matches!(n.kind, MdKind::List { ordered: false, .. }))
            .unwrap();
        let MdKind::ListItem { checked } = list.children[0].kind else {
            panic!()
        };
        assert_eq!(checked, Some(true));
        let ordered = tree
            .iter()
            .find(|n| matches!(n.kind, MdKind::List { ordered: true, .. }))
            .unwrap();
        let MdKind::List { start, ordered } = ordered.kind else {
            panic!()
        };
        assert!(ordered);
        assert_eq!(start, Some(1));
    }

    #[test]
    fn raw_html_is_preserved_as_html_nodes_not_text_or_dropped() {
        let tree = parse_markdown("a <b>bold</b> c\n");
        let html_count = tree[0]
            .children
            .iter()
            .filter(|n| matches!(n.kind, MdKind::Html(_)))
            .count();
        assert_eq!(html_count, 2);
    }

    #[test]
    fn references_resolve_and_unresolved_revert_to_bracketed_text() {
        let tree = parse_markdown("[ok][x]\n\n[x]: https://example.com\n");
        assert!(
            tree[0]
                .children
                .iter()
                .any(|n| matches!(&n.kind, MdKind::Link { url } if url == "https://example.com"))
        );
        let broken = parse_markdown("[missing][nope]\n");
        let text: String = broken[0]
            .children
            .iter()
            .filter_map(|n| match &n.kind {
                MdKind::Text(t) => Some(t.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(text, "[missing][nope]");
    }

    #[test]
    fn footnote_definitions_collect_in_order_first_wins() {
        let tree =
            parse_markdown("text[^a] more[^b]\n\n[^a]: first\n[^b]: second\n[^a]: ignored\n");
        let definitions = collect_footnote_definitions(&tree);
        assert_eq!(definitions.len(), 2);
        assert_eq!(definitions[0].0, "A");
        assert_eq!(definitions[1].0, "B");
    }

    #[test]
    fn tables_keep_alignment_and_rows() {
        let tree = parse_markdown("| A | B |\n| :- | -: |\n| x | y |\n");
        let MdKind::Table { alignments } = &tree[0].kind else {
            panic!()
        };
        assert_eq!(alignments, &[MdAlign::Left, MdAlign::Right]);
        assert_eq!(tree[0].children.len(), 2); // head row + one body row
    }

    #[test]
    fn fenced_code_splits_lang_and_meta() {
        let tree = parse_markdown("```rust ignore\nfn main() {}\n```\n");
        let MdKind::Code { lang, meta, value } = &tree[0].kind else {
            panic!()
        };
        assert_eq!(lang.as_deref(), Some("rust"));
        assert_eq!(meta.as_deref(), Some("ignore"));
        assert_eq!(value, "fn main() {}\n");
    }

    #[test]
    fn image_alt_text_accumulates() {
        let tree = parse_markdown("![alt text](https://x/i.png)\n");
        let image = tree[0]
            .children
            .iter()
            .find(|n| matches!(n.kind, MdKind::Image { .. }))
            .unwrap();
        let MdKind::Image { url, alt } = &image.kind else {
            panic!()
        };
        assert_eq!(alt, "alt text");
        assert_eq!(url, "https://x/i.png");
    }
}
