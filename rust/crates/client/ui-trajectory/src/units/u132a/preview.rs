//! Markdown-to-plain-text projection for compact summaries, ported from
//! `packages/client/ui-primitives/src/markdown/plain-text.ts` plus the
//! trajectory boundary rules in `trajectory-preview.ts`. Parsing shares the
//! renderer's GFM grammar, so the projection strips exactly the markup the
//! renderer would draw; raw HTML stays literal, links keep their labels,
//! images keep alt text, and code keeps its source text.

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

/// Amount of parsed Markdown content returned by the extractor.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum MarkdownPlainTextMode {
    /// The complete document.
    #[default]
    All,
    /// The first visible line.
    FirstLine,
    /// The first semantic paragraph.
    FirstParagraph,
}

/// The mdast-shape node the extraction rules switch on.
struct Node {
    node_type: &'static str,
    value: Option<String>,
    alt: Option<String>,
    children: Vec<Node>,
}

impl Node {
    fn new(node_type: &'static str) -> Self {
        Self {
            node_type,
            value: None,
            alt: None,
            children: Vec::new(),
        }
    }
}

/// Parse GFM into the mdast-shaped tree the TypeScript rules consume.
fn parse_gfm(markdown: &str) -> Node {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_GFM;
    let mut root = Node::new("root");
    let mut stack: Vec<Node> = Vec::new();
    let mut html_buffer: Option<String> = None;

    let push_node = |stack: &mut Vec<Node>, root: &mut Node, node: Node| match stack.last_mut() {
        Some(parent) => parent.children.push(node),
        None => root.children.push(node),
    };

    for event in Parser::new_ext(markdown, options) {
        match event {
            Event::Start(tag) => {
                let node_type = match &tag {
                    Tag::Paragraph => Some("paragraph"),
                    Tag::Heading { .. } => Some("heading"),
                    Tag::BlockQuote(_) => Some("blockquote"),
                    Tag::CodeBlock(_) => Some("code"),
                    Tag::List(_) => Some("list"),
                    Tag::Item => Some("listItem"),
                    Tag::Table(_) => Some("table"),
                    Tag::TableHead => Some("tableRow"),
                    Tag::TableRow => Some("tableRow"),
                    Tag::TableCell => Some("tableCell"),
                    Tag::HtmlBlock => {
                        html_buffer = Some(String::new());
                        None
                    }
                    Tag::Image { .. } => Some("image"),
                    // Emphasis, links, strikethrough and friends are inline
                    // containers: their children carry the visible text.
                    _ => Some("container"),
                };
                if let Some(node_type) = node_type {
                    stack.push(Node::new(node_type));
                }
            }
            Event::End(end) => {
                match end {
                    TagEnd::HtmlBlock => {
                        if let Some(buffered) = html_buffer.take() {
                            let mut node = Node::new("html");
                            node.value = Some(buffered);
                            push_node(&mut stack, &mut root, node);
                        }
                    }
                    TagEnd::Image => {
                        if let Some(mut node) = stack.pop() {
                            // pulldown-cmark delivers alt text as child text
                            // events; move them onto `alt` as mdast does.
                            let alt = collect_text(&node);
                            if !alt.is_empty() {
                                node.alt = Some(alt);
                                node.children.clear();
                            }
                            push_node(&mut stack, &mut root, node);
                        }
                    }
                    _ => {
                        if let Some(node) = stack.pop() {
                            push_node(&mut stack, &mut root, node);
                        }
                    }
                }
            }
            Event::Text(text) => {
                if let Some(buffered) = html_buffer.as_mut() {
                    buffered.push_str(&text);
                } else if stack.last().is_some_and(|node| node.node_type == "code") {
                    // mdast carries code-block source on the block's own value.
                    let code = stack.last_mut().map(|node| {
                        node.value.get_or_insert_with(String::new).push_str(&text);
                    });
                    let _ = code;
                } else {
                    let mut node = Node::new("text");
                    node.value = Some(text.into_string());
                    push_node(&mut stack, &mut root, node);
                }
            }
            Event::Code(code) => {
                let mut node = Node::new("inlineCode");
                node.value = Some(code.into_string());
                push_node(&mut stack, &mut root, node);
            }
            Event::Html(html) | Event::InlineHtml(html) => {
                if let Some(buffered) = html_buffer.as_mut() {
                    buffered.push_str(&html);
                } else {
                    let mut node = Node::new("html");
                    node.value = Some(html.into_string());
                    push_node(&mut stack, &mut root, node);
                }
            }
            Event::HardBreak => {
                push_node(&mut stack, &mut root, Node::new("break"));
            }
            Event::SoftBreak => {
                let mut node = Node::new("text");
                node.value = Some("\n".to_string());
                push_node(&mut stack, &mut root, node);
            }
            Event::Rule => {
                push_node(&mut stack, &mut root, Node::new("thematicBreak"));
            }
            _ => {}
        }
    }
    while let Some(node) = stack.pop() {
        push_node(&mut stack, &mut root, node);
    }
    root
}

fn collect_text(node: &Node) -> String {
    let mut out = String::new();
    if let Some(value) = &node.value {
        out.push_str(value);
    }
    for child in &node.children {
        out.push_str(&collect_text(child));
    }
    out
}

fn inline_text(node: &Node) -> String {
    match node.node_type {
        "text" | "inlineCode" | "code" => node.value.clone().unwrap_or_default(),
        "image" | "imageReference" => node.alt.clone().unwrap_or_default(),
        "break" => "\n".to_string(),
        "html" => node.value.clone().unwrap_or_default(),
        _ => node
            .children
            .iter()
            .map(inline_text)
            .collect::<Vec<_>>()
            .join(""),
    }
}

fn compact_inline(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn block_text(node: &Node) -> String {
    match node.node_type {
        "root" | "blockquote" => node
            .children
            .iter()
            .map(block_text)
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n"),
        "paragraph" | "heading" => compact_inline(&inline_text(node)),
        "code" => node.value.clone().unwrap_or_default().trim().to_string(),
        "list" | "table" => node
            .children
            .iter()
            .map(block_text)
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        "listItem" => node
            .children
            .iter()
            .map(block_text)
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
        "tableRow" => node
            .children
            .iter()
            .map(block_text)
            .collect::<Vec<_>>()
            .join("\t"),
        "tableCell" => compact_inline(&inline_text(node)),
        "html" => node.value.clone().unwrap_or_default(),
        "thematicBreak" | "definition" => String::new(),
        _ => compact_inline(&inline_text(node)),
    }
}

fn find_first_paragraph(node: &Node) -> Option<String> {
    if node.node_type == "paragraph" {
        let text = compact_inline(&inline_text(node));
        if !text.is_empty() {
            return Some(text);
        }
    }
    for child in &node.children {
        if let Some(text) = find_first_paragraph(child) {
            return Some(text);
        }
    }
    None
}

fn full_text(root: &Node) -> String {
    let joined: Vec<String> = block_text(root)
        .split('\n')
        .map(|line| line.trim().to_string())
        .collect();
    let mut text = joined.join("\n");
    // Collapse 3+ consecutive newlines into one blank line.
    while text.contains("\n\n\n") {
        text = text.replace("\n\n\n", "\n\n");
    }
    text.trim().to_string()
}

/// Parse GFM Markdown, remove its presentation markup, and preserve raw HTML
/// literally.
pub fn extract_markdown_plain_text(markdown: &str, mode: MarkdownPlainTextMode) -> String {
    let root = parse_gfm(markdown);
    let all = full_text(&root);
    match mode {
        MarkdownPlainTextMode::All => all,
        MarkdownPlainTextMode::FirstLine => all
            .split('\n')
            .find(|line| !line.is_empty())
            .unwrap_or("")
            .to_string(),
        MarkdownPlainTextMode::FirstParagraph => find_first_paragraph(&root).unwrap_or_else(|| {
            all.split('\n')
                .find(|line| !line.is_empty())
                .unwrap_or("")
                .to_string()
        }),
    }
}

const PREVIEW_SOURCE_CHARACTERS: usize = 2_048;
const PREVIEW_OUTPUT_CHARACTERS: usize = 512;

/// Build a bounded one-line preview without parsing the complete Markdown
/// document: a compact preview capped independently from the retained source.
pub fn trajectory_preview_text(text: &str) -> String {
    let source: String = text.chars().take(PREVIEW_SOURCE_CHARACTERS).collect();
    let compact = compact_inline(&extract_markdown_plain_text(
        &source,
        MarkdownPlainTextMode::All,
    ));
    let preview: String = compact.chars().take(PREVIEW_OUTPUT_CHARACTERS).collect();
    let preview = preview.trim_end().to_string();
    if source.len() < text.len() || preview.len() < compact.len() {
        format!("{preview}…")
    } else {
        preview
    }
}
