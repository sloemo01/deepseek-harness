//! The direct Markdown→GPUI renderer (`markdown/render.tsx`).
//!
//! Exact oracle semantics ported: URL sanitizing and protocol allowlists,
//! settled-only file links, inline-code HTTP anchors and file mentions, image
//! vocabularies with per-mount load tagging and alt-text fallback, reference
//! resolution, footnote numbering with back-references, table column
//! alignment with the wide-table decision, tight task lists, raw-HTML
//! literal-or-omit, and the streaming/fence seats.
//!
//! Native adaptation (documented facades): the browser pipeline interleaves
//! `\n` text nodes invisible in the DOM — meaningless in GPUI layout and thus
//! dropped. Inline content flattens into shaped text with clickable spans
//! (the migration-wide `InteractiveText` pattern); inline images hoist to
//! block level beneath their paragraph, and link/mention glyphs are omitted
//! inside text runs. Everything else is behavior-exact.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{
    AnyElement, App, FontStyle, FontWeight, HighlightStyle, InteractiveText, StrikethroughStyle,
    StyledText, UnderlineStyle, Window, div, img, px,
};
use dsh_ui_prelude::metrics::radius;
use dsh_ui_prelude::{ActiveTheme, icon};

use crate::units::u146c::parse_file_link;

use super::tree::{MdAlign, MdKind, MdNode, collect_footnote_definitions, is_flow_renderable};
use super::uri::{
    fresh_image_url, image_source, inline_code_http_url, normalize_uri, sanitize_url,
};

/// Copy-button labels forwarded to fence code blocks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MarkdownCodeLabels {
    /// Copy-button idle label.
    pub copy_label: String,
    /// Copy-button label during the post-copy confirmation window.
    pub copied_label: String,
}

/// Localized chrome for a Markdown document.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MarkdownLabels {
    pub code: MarkdownCodeLabels,
    pub footnotes: String,
}

/// The opener a file-mention token resolves to (`MarkdownFileMentions`).
#[derive(Clone)]
pub struct FileMention {
    pub open: Rc<dyn Fn(&mut Window, &mut App)>,
    pub label: String,
    pub title: String,
}

/// Owner callbacks the renderer delegates to (`MarkdownDelegate.tsx` is owned
/// by unit u131c; this is the narrow lane-local facade).
#[derive(Clone, Default)]
pub struct MarkdownDelegate {
    /// Owner navigation for external HTTP(S) anchors; absent leaves anchors inert.
    pub open_external_link: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    /// Owner navigation for settled local file links (path, optional first line).
    pub open_file: Option<Rc<dyn Fn(String, Option<u64>, &mut Window, &mut App)>>,
    /// Local-path image vocabulary for file-linked images.
    pub file_images: Option<Rc<dyn Fn(&str) -> Option<String>>>,
    /// Inline-code file-mention vocabulary.
    pub file_mentions: Option<Rc<dyn Fn(&str) -> Option<FileMention>>>,
    /// Local-path image vocabulary for authored destinations.
    pub path_images: Option<Rc<dyn Fn(&str) -> Option<String>>>,
    /// Owner fence renderer seated by language; absent uses the built-in fence.
    pub render_code: Option<Rc<dyn Fn(&FenceRequest, &App) -> AnyElement>>,
}

/// One fence whose language is final (`MarkdownFenceSeat`'s request).
pub struct FenceRequest {
    pub lang: String,
    pub meta: Option<String>,
    pub code: String,
    pub streaming: bool,
}

/// The TeX renderer facade (`katex.tsx` is owned by unit u131c): given the
/// TeX source and whether it is display math, return rendered rich text.
/// The default native presentation renders the source verbatim in code style
/// while streaming, which is the oracle's streaming behavior in all cases.
pub type TexRenderer = Rc<dyn Fn(&str, bool, &App) -> AnyElement>;

/// One render pass's state: immutable options plus the footnote numbering
/// accumulated in document order while references render.
pub struct MarkdownRenderContext {
    /// Streaming arm: fences highlight incrementally; TeX stays literal until settled.
    pub streaming: bool,
    pub labels: MarkdownLabels,
    /// Raw HTML renders nothing instead of literal text.
    pub omit_html: bool,
    /// Inside a blockquote: tables always fill the quote's width.
    pub in_blockquote: bool,
    /// Inside an anchor's children: interactive mentions must not nest there.
    pub in_link: bool,
    pub delegate: MarkdownDelegate,
    pub tex: Option<TexRenderer>,
    /// Footnote identifiers in first-reference order.
    pub footnote_order: Vec<String>,
    /// References rendered per identifier; drives the section's back-reference count.
    pub footnote_counts: HashMap<String, usize>,
}

impl MarkdownRenderContext {
    pub fn new(streaming: bool, labels: MarkdownLabels, delegate: MarkdownDelegate) -> Self {
        Self {
            streaming,
            labels,
            omit_html: false,
            in_blockquote: false,
            in_link: false,
            delegate,
            tex: None,
            footnote_order: Vec::new(),
            footnote_counts: HashMap::new(),
        }
    }
}

/// One inline link span, in byte offsets of the flattened visible text.
/// `FileMention` carries an opener closure, so equality/debugging is manual.
#[derive(Clone)]
pub struct LinkSpan {
    pub range: Range<usize>,
    pub destination: String,
    /// Whether this is an external HTTP(S) anchor (vs a file link or mention).
    pub external: bool,
    pub file: Option<(String, Option<u64>)>,
    pub mention: Option<FileMention>,
}

/// Flattened rich inline Markdown with byte-range highlights and links.
#[derive(Clone, Default)]
pub struct InlineMarkdown {
    pub text: String,
    pub highlights: Vec<(Range<usize>, HighlightStyle)>,
    pub links: Vec<LinkSpan>,
    /// Images hoisted out of the text flow, in document order.
    pub images: Vec<InlineImage>,
}

/// One image occurrence inside inline content.
#[derive(Clone, Debug, PartialEq)]
pub struct InlineImage {
    pub destination: String,
    pub alt: String,
}

struct InlineState<'a> {
    out: InlineMarkdown,
    palette: &'a dsh_ui_prelude::theme::Palette,
}

/// True when an anchor's markdown children are all images, so the anchor is a
/// clickable picture (badge, thumbnail) — the glyph would dangle.
fn anchor_wraps_only_images(children: &[MdNode]) -> bool {
    !children.is_empty()
        && children
            .iter()
            .all(|child| matches!(child.kind, MdKind::Image { .. }))
}

/// The bracketed source text a reference reverts to when its definition is
/// missing; the parser has already reverted unresolved references to literal
/// text, so this is only a documentation constant of the oracle shape.
pub fn reference_suffix(collapsed: bool, full_label: Option<&str>) -> String {
    if collapsed {
        return "][]".to_string();
    }
    if let Some(label) = full_label {
        return format!("][{label}]");
    }
    "]".to_string()
}

fn push_text(state: &mut InlineState, text: &str, style: &HighlightStyle) {
    let start = state.out.text.len();
    state.out.text.push_str(text);
    let end = state.out.text.len();
    if end > start && *style != HighlightStyle::default() {
        state.out.highlights.push((start..end, style.clone()));
    }
}

/// Record a link span over the just-emitted range.
fn push_link(state: &mut InlineState, start: usize, span: LinkSpan) {
    let end = state.out.text.len();
    if end > start {
        state.out.links.push(LinkSpan {
            range: start..end,
            ..span
        });
    }
}

fn inline_nodes(
    nodes: &[MdNode],
    state: &mut InlineState,
    style: HighlightStyle,
    context: &mut MarkdownRenderContext,
) {
    for node in nodes {
        inline_node(node, state, style.clone(), context);
    }
}

fn inline_node(
    node: &MdNode,
    state: &mut InlineState,
    style: HighlightStyle,
    context: &mut MarkdownRenderContext,
) {
    match &node.kind {
        MdKind::Text(text) => push_text(state, text, &style),
        MdKind::Strong => {
            let mut nested = style;
            nested.font_weight = Some(FontWeight::SEMIBOLD);
            inline_nodes(&node.children, state, nested, context);
        }
        MdKind::Emphasis => {
            let mut nested = style;
            nested.font_style = Some(FontStyle::Italic);
            inline_nodes(&node.children, state, nested, context);
        }
        MdKind::Delete => {
            let mut nested = style;
            nested.strikethrough = Some(StrikethroughStyle {
                thickness: px(1.0),
                color: None,
            });
            inline_nodes(&node.children, state, nested, context);
        }
        MdKind::InlineCode(raw) => {
            // Parity with mdast-util-to-hast: line endings render as spaces.
            let value = raw.replace(['\r', '\n'], " ");
            let start = state.out.text.len();
            let mut code_style = style.clone();
            code_style.background_color = Some(state.palette.alias_bg_layer_2.into());
            push_text(state, &value, &code_style);
            // An inline-code token that is entirely an absolute HTTP(S) URL
            // gains the same safe external anchor as a link.
            if let Some(href) = inline_code_http_url(&value) {
                push_link(
                    state,
                    start,
                    LinkSpan {
                        range: start..start,
                        destination: href,
                        external: true,
                        file: None,
                        mention: None,
                    },
                );
                return;
            }
            // Owner file-mention vocabulary; inside anchors the token stays inert.
            if !context.in_link {
                if let Some(resolve) = &context.delegate.file_mentions {
                    if let Some(mention) = resolve(&value) {
                        push_link(
                            state,
                            start,
                            LinkSpan {
                                range: start..start,
                                destination: String::new(),
                                external: false,
                                file: None,
                                mention: Some(mention),
                            },
                        );
                    }
                }
            }
        }
        MdKind::Link { url } => {
            render_anchor(url, node, state, style, context);
        }
        MdKind::Image { url, alt } => {
            render_image_inline(url, alt, state, &style, context);
        }
        MdKind::Html(html) => {
            if !context.omit_html {
                push_text(state, html, &style);
            }
        }
        MdKind::Break => push_text(state, "\n", &style),
        MdKind::Math { .. } => {
            if let MdKind::Math { value, .. } = &node.kind {
                // Inline TeX stays literal while streaming; settled passes hand
                // rendering to the owner facade at block assembly time.
                push_text(state, value, &style);
            }
        }
        MdKind::FootnoteReference(name) => {
            let id = name.to_uppercase();
            if !context.footnote_order.contains(&id) {
                context.footnote_order.push(id.clone());
            }
            *context.footnote_counts.entry(id.clone()).or_insert(0) += 1;
            let number = context
                .footnote_order
                .iter()
                .position(|seen| *seen == id)
                .unwrap_or(0)
                + 1;
            let mut sup = style.clone();
            sup.color = Some(state.palette.alias_link.into());
            push_text(state, &number.to_string(), &sup);
        }
        MdKind::ThematicBreak => push_text(state, "\n", &style),
        _ => {
            // Block-level kinds never nest inside inline content in a parsed
            // tree; hand-built trees fall through the documented default.
            inline_nodes(&node.children, state, style, context);
        }
    }
}

/// Anchor over a safe absolute href, with optional owner navigation for HTTP(S).
fn render_anchor(
    url: &str,
    node: &MdNode,
    state: &mut InlineState,
    style: HighlightStyle,
    context: &mut MarkdownRenderContext,
) {
    // Local destinations use the scoped file delegate after settlement.
    let file = parse_file_link(url);
    if let Some(file) = &file {
        if context.streaming {
            // While streaming, anchors render as plain children.
            inline_nodes(&node.children, state, style, context);
            return;
        }
        let start = state.out.text.len();
        let mut link = style.clone();
        link.color = Some(state.palette.alias_link.into());
        link.font_weight = Some(FontWeight::MEDIUM);
        let was_in_link = context.in_link;
        context.in_link = true;
        inline_nodes(&node.children, state, link, context);
        context.in_link = was_in_link;
        if context.delegate.open_file.is_some() {
            push_link(
                state,
                start,
                LinkSpan {
                    range: start..start,
                    destination: String::new(),
                    external: false,
                    file: Some((file.path.clone(), file.line)),
                    mention: None,
                },
            );
        }
        return;
    }
    let safe = sanitize_url(&normalize_uri(url));
    if safe.is_empty() {
        inline_nodes(&node.children, state, style, context);
        return;
    }
    let start = state.out.text.len();
    let mut link = style;
    link.color = Some(state.palette.alias_link.into());
    link.font_weight = Some(FontWeight::MEDIUM);
    link.underline = Some(UnderlineStyle {
        color: None,
        thickness: px(1.0),
        wavy: false,
    });
    let _glyph = !anchor_wraps_only_images(&node.children);
    let was_in_link = context.in_link;
    context.in_link = true;
    inline_nodes(&node.children, state, link, context);
    context.in_link = was_in_link;
    let external = matches!(
        url::Url::parse(&safe)
            .map(|u| u.scheme().to_string())
            .as_deref(),
        Ok("http" | "https")
    );
    push_link(
        state,
        start,
        LinkSpan {
            range: start..start,
            destination: safe,
            external,
            file: None,
            mention: None,
        },
    );
}

fn render_image_inline(
    url: &str,
    alt: &str,
    state: &mut InlineState,
    style: &HighlightStyle,
    context: &mut MarkdownRenderContext,
) {
    // Resolve exactly as the block renderer does; only the fallback is inline.
    let load = image_load_key(url);
    let file = if context.streaming {
        None
    } else {
        parse_file_link(url)
    };
    let resolved = file
        .as_ref()
        .and_then(|file| context.delegate.file_images.as_ref().map(|r| r(&file.path)))
        .flatten()
        .map(|src| fresh_image_url(&src, load));
    let src = match resolved {
        Some(src) => Some(src),
        None => image_source(
            url,
            context
                .delegate
                .path_images
                .as_ref()
                .map(|r| r.as_ref() as &dyn Fn(&str) -> Option<String>),
            load,
        ),
    };
    match src {
        Some(_) => {
            state.out.images.push(InlineImage {
                destination: url.to_string(),
                alt: alt.to_string(),
            });
        }
        None => push_text(state, alt, style),
    }
}

/// The oracle's per-mount load number, approximated by a deterministic hash of
/// the destination so repeated mounts of the same bytes share a tag (the
/// browser counter exists only to defeat same-URL bitmap reuse).
pub fn image_load_key(destination: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    destination.hash(&mut hash);
    hash.finish() % 1_000_000
}

/// Flatten one block's inline content while preserving bold, italic, strike,
/// code, and link ranges.
pub fn inline_markdown(
    nodes: &[MdNode],
    palette: &dsh_ui_prelude::theme::Palette,
    context: &mut MarkdownRenderContext,
) -> InlineMarkdown {
    let mut state = InlineState {
        out: InlineMarkdown::default(),
        palette,
    };
    inline_nodes(nodes, &mut state, HighlightStyle::default(), context);
    state
        .out
        .highlights
        .sort_by_key(|(range, _)| (range.start, range.end));
    state.out
}

fn markdown_text_id(text: &str) -> dsh_ui_prelude::gpui::ElementId {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hash);
    dsh_ui_prelude::gpui::ElementId::Name(format!("markdown-text-{:x}", hash.finish()).into())
}

/// Render flattened inline content as shaped text with clickable link spans.
pub fn styled_inline(inline: InlineMarkdown, delegate: MarkdownDelegate, _cx: &App) -> AnyElement {
    let id = markdown_text_id(&inline.text);
    let text = StyledText::new(inline.text.clone()).with_highlights(inline.highlights.clone());
    if inline.links.is_empty() {
        return text.into_any_element();
    }
    let ranges: Vec<Range<usize>> = inline.links.iter().map(|link| link.range.clone()).collect();
    let links = inline.links.clone();
    InteractiveText::new(id, text)
        .on_click(ranges, move |index, window, cx| {
            let Some(link) = links.get(index) else { return };
            if let Some(mention) = &link.mention {
                (mention.open)(window, cx);
                return;
            }
            if let Some((path, line)) = &link.file {
                if let Some(open_file) = &delegate.open_file {
                    open_file(path.clone(), *line, window, cx);
                }
                return;
            }
            if link.external {
                if let Some(open) = &delegate.open_external_link {
                    open(link.destination.clone(), window, cx);
                }
            }
        })
        .into_any_element()
}

fn markdown_inline_element(
    nodes: &[MdNode],
    delegate: &MarkdownDelegate,
    context: &mut MarkdownRenderContext,
    cx: &App,
) -> (AnyElement, Vec<InlineImage>) {
    let palette = cx.theme().palette;
    let inline = inline_markdown(nodes, &palette, context);
    let images = inline.images.clone();
    (styled_inline(inline, delegate.clone(), cx), images)
}

/// Render one image block: the displayable source or its alt-text fallback.
fn markdown_image(
    destination: &str,
    alt: &str,
    context: &MarkdownRenderContext,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let load = image_load_key(destination);
    let file = if context.streaming {
        None
    } else {
        parse_file_link(destination)
    };
    let resolved = file
        .as_ref()
        .and_then(|file| {
            context
                .delegate
                .file_images
                .as_ref()
                .and_then(|r| r(&file.path))
        })
        .map(|src| fresh_image_url(&src, load));
    let src = match resolved {
        Some(src) => Some(src),
        None => image_source(
            destination,
            context
                .delegate
                .path_images
                .as_ref()
                .map(|r| r.as_ref() as &dyn Fn(&str) -> Option<String>),
            load,
        ),
    };
    match src {
        None => div()
            .text_color(p.alias_label_tertiary)
            .child(alt.to_string())
            .into_any_element(),
        Some(src) => img(src)
            .max_w_full()
            .rounded(px(radius::SM))
            .into_any_element(),
    }
}

/// Margins and font tokens of MarkdownText.module.css, derived from the
/// content font size (delta = size − 14).
struct MarkdownFont {
    size: f32,
    line_height: f32,
    weight: FontWeight,
}

fn heading_font(depth: u8, content_size: f32) -> MarkdownFont {
    let delta = content_size - 14.0;
    let (base_size, base_line, weight) = match depth {
        1 => (21.0, 30.0, FontWeight::BOLD),
        2 => (19.0, 28.0, FontWeight::BOLD),
        3 => (18.0, 26.0, FontWeight::BOLD),
        4 => (14.0, 24.0, FontWeight::BOLD),
        _ => (14.0, 24.0, FontWeight::SEMIBOLD),
    };
    MarkdownFont {
        size: base_size
            + if depth <= 3 {
                delta
            } else {
                content_size - 14.0
            },
        line_height: base_line + delta,
        weight,
    }
}

fn base_font(content_size: f32) -> MarkdownFont {
    let delta = content_size - 14.0;
    MarkdownFont {
        size: content_size,
        line_height: 24.0 + delta,
        weight: FontWeight::NORMAL,
    }
}

/// Render one fence with the built-in code block, or seat the owner's renderer.
fn render_fence(
    lang: Option<&str>,
    meta: Option<&str>,
    code: &str,
    context: &MarkdownRenderContext,
    cx: &App,
) -> AnyElement {
    let language = lang.and_then(|lang| {
        // /language-([\w-]+)/ truncation at the first non-word character.
        let end = lang
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            .count();
        (end > 0).then(|| &lang[..end])
    });
    if let (Some(language), Some(render_code)) = (language, &context.delegate.render_code) {
        let request = FenceRequest {
            lang: language.to_lowercase(),
            meta: meta.map(str::to_string),
            code: code.to_string(),
            streaming: context.streaming,
        };
        return render_code(&request, cx);
    }
    // ```math fences render as display TeX once settled; while streaming they
    // stay literal. The TeX facade defaults to literal native presentation.
    if !context.streaming && language == Some("math") {
        if let Some(tex) = &context.tex {
            return tex(code, true, cx);
        }
    }
    super::fence::fence_code_block(language, code, context.streaming, &context.labels.code, cx)
}

/// Render one block node. Mirrors `renderNode`'s block arms.
pub fn markdown_block(
    node: &MdNode,
    context: &mut MarkdownRenderContext,
    cx: &App,
) -> Option<AnyElement> {
    let p = cx.theme().palette;
    let content_size = cx.theme().typography.content_font_size;
    match &node.kind {
        MdKind::Paragraph => {
            let (text, images) =
                markdown_inline_element(&node.children, &context.delegate.clone(), context, cx);
            let font = base_font(content_size);
            let mut block = div()
                .my(px(16.0))
                .text_size(px(font.size))
                .line_height(px(font.line_height))
                .child(text);
            for image in images {
                block = block.child(markdown_image(&image.destination, &image.alt, context, cx));
            }
            Some(block.into_any_element())
        }
        MdKind::Heading(depth) => {
            let (text, _) =
                markdown_inline_element(&node.children, &context.delegate.clone(), context, cx);
            let font = heading_font(*depth, content_size);
            let margin_top = if *depth <= 3 { 32.0 } else { 16.0 };
            let margin_bottom = 16.0;
            Some(
                div()
                    .mt(px(margin_top))
                    .mb(px(margin_bottom))
                    .text_size(px(font.size))
                    .line_height(px(font.line_height))
                    .font_weight(font.weight)
                    .child(text)
                    .into_any_element(),
            )
        }
        MdKind::Blockquote => {
            let was = context.in_blockquote;
            context.in_blockquote = true;
            let children: Vec<AnyElement> = node
                .children
                .iter()
                .filter_map(|child| markdown_block(child, context, cx))
                .collect();
            context.in_blockquote = was;
            Some(
                div()
                    .flex()
                    .flex_col()
                    .border_l(px(2.0))
                    .border_color(p.alias_border_l2)
                    .pl(px(12.0))
                    .text_color(p.alias_label_secondary)
                    .children(children)
                    .into_any_element(),
            )
        }
        MdKind::ThematicBreak => Some(
            div()
                .my(px(16.0))
                .h(px(0.5))
                .w_full()
                .bg(p.alias_border_l2)
                .into_any_element(),
        ),
        MdKind::Code { lang, meta, value } => {
            if value.is_empty() {
                // Parity: the replaced pipeline kept the stock <pre> for an empty fence.
                let typography = cx.theme().typography.clone();
                return Some(
                    div()
                        .font_family(typography.code_family.clone())
                        .text_size(px(typography.code_font_size))
                        .child("")
                        .into_any_element(),
                );
            }
            Some(render_fence(
                lang.as_deref(),
                meta.as_deref(),
                value,
                context,
                cx,
            ))
        }
        MdKind::Math { display, value } => {
            if context.streaming {
                let typography = cx.theme().typography.clone();
                return Some(
                    div()
                        .font_family(typography.code_family.clone())
                        .text_size(px(typography.code_font_size))
                        .child(value.clone())
                        .into_any_element(),
                );
            }
            match &context.tex {
                Some(tex) => Some(tex(value, *display, cx)),
                None => {
                    let typography = cx.theme().typography.clone();
                    Some(
                        div()
                            .font_family(typography.code_family.clone())
                            .text_size(px(typography.code_font_size))
                            .child(value.clone())
                            .into_any_element(),
                    )
                }
            }
        }
        MdKind::List { ordered, start } => Some(render_list(node, *ordered, *start, context, cx)),
        MdKind::Table { alignments } => Some(render_table(node, alignments, context, cx)),
        MdKind::FootnoteDefinition(_) | MdKind::FootnoteReference(_) => None,
        MdKind::Html(html) => {
            if context.omit_html {
                None
            } else {
                Some(div().child(html.clone()).into_any_element())
            }
        }
        _ => {
            // Inline kinds at block level (hand-built trees) render as text.
            let (text, _) =
                markdown_inline_element(&[node.clone()], &context.delegate.clone(), context, cx);
            Some(div().child(text).into_any_element())
        }
    }
}

fn render_list(
    node: &MdNode,
    ordered: bool,
    start: Option<u64>,
    context: &mut MarkdownRenderContext,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let content_size = cx.theme().typography.content_font_size;
    let font = base_font(content_size);
    let has_tasks = node
        .children
        .iter()
        .any(|item| matches!(&item.kind, MdKind::ListItem { checked: Some(_) }));
    let mut list = div()
        .flex()
        .flex_col()
        .my(px(16.0))
        .pl(px(18.0))
        .gap(px(6.0))
        .text_size(px(font.size))
        .line_height(px(font.line_height));
    let first = start.unwrap_or(1);
    for (index, item) in node.children.iter().enumerate() {
        let MdKind::ListItem { checked } = &item.kind else {
            continue;
        };
        let marker: AnyElement = if let Some(checked) = checked {
            // Disabled checkbox marker, 16px box with the check when done.
            let mut control = div()
                .flex()
                .flex_none()
                .size(px(16.0))
                .rounded(px(radius::XS))
                .border(px(0.5))
                .border_color(if *checked {
                    p.alias_button_primary_fill
                } else {
                    p.alias_border_l4
                })
                .bg(if *checked {
                    p.alias_button_primary_fill
                } else {
                    p.alias_bg_layer_1
                });
            if *checked {
                control = control.child(
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            icon("check-outline")
                                .size(12.0)
                                .color(p.alias_label_primary_foreground),
                        ),
                );
            }
            control.into_any_element()
        } else if ordered {
            div()
                .flex_none()
                .text_color(p.alias_label_secondary)
                .child(format!("{}.", first + index as u64))
                .into_any_element()
        } else {
            div()
                .flex_none()
                .text_color(p.alias_label_secondary)
                .child("•")
                .into_any_element()
        };
        let children: Vec<AnyElement> = item
            .children
            .iter()
            .filter_map(|child| markdown_block(child, context, cx))
            .collect();
        list = list.child(
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(8.0))
                .child(div().flex_none().w(px(20.0)).child(marker))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .children(children),
                ),
        );
    }
    let _ = has_tasks; // `contains-task-list` is a CSS hook without native effect
    list.into_any_element()
}

fn render_table(
    node: &MdNode,
    alignments: &[MdAlign],
    context: &mut MarkdownRenderContext,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let columns = alignments
        .len()
        .max(node.children.first().map_or(0, |row| row.children.len()));
    // Four or more columns read as a comparison matrix: natural width with
    // horizontal clipping; narrower tables — and any table inside a
    // blockquote — fill the column and wrap instead.
    let wide = columns >= 4 && !context.in_blockquote;
    let rows = node.children.iter().enumerate().map(|(row_index, row)| {
        let head = row_index == 0;
        // Every row renders exactly one cell per column, padding or
        // truncating the row (mdast-util-to-hast parity).
        let cells: Vec<AnyElement> = (0..columns.max(1))
            .map(|index| {
                let cell = row.children.get(index);
                let alignment = alignments.get(index).copied().unwrap_or(MdAlign::None);
                let mut content = div().flex_1().min_w_0().px(px(8.0)).py(px(6.0));
                if head {
                    content = content.font_weight(FontWeight::SEMIBOLD);
                }
                if let Some(cell) = cell {
                    let (text, _) = markdown_inline_element(
                        &cell.children,
                        &context.delegate.clone(),
                        context,
                        cx,
                    );
                    content = content.child(text);
                }
                // hast's tableCellAlignToStyle inline style.
                let content: AnyElement = match alignment {
                    MdAlign::Right => content.text_right().into_any_element(),
                    MdAlign::Center => content.text_center().into_any_element(),
                    _ => content.into_any_element(),
                };
                div()
                    .flex()
                    .flex_row()
                    .border(px(0.5))
                    .border_color(p.alias_border_l2)
                    .child(content)
                    .into_any_element()
            })
            .collect();
        div().flex().flex_row().children(cells).into_any_element()
    });
    let mut table = div()
        .flex()
        .flex_col()
        .my(px(16.0))
        .border(px(0.5))
        .border_color(p.alias_border_l2)
        .rounded(px(radius::SM));
    if wide {
        table = table.overflow_x_hidden();
    } else {
        table = table.w_full();
    }
    table.children(rows).into_any_element()
}

/// Render top-level blocks; nodes that render nothing are dropped rather than
/// kept as null placeholders (`renderBlocks`).
pub fn render_blocks(
    blocks: &[MdNode],
    context: &mut MarkdownRenderContext,
    cx: &App,
) -> Vec<AnyElement> {
    blocks
        .iter()
        .filter(|node| is_flow_renderable(node))
        .filter_map(|node| markdown_block(node, context, cx))
        .collect()
}

/// Render the trailing footnote section for every footnote referenced during
/// the pass, in first-reference order, with one plain-text back-reference
/// marker per rendered reference. Returns nothing when no referenced footnote
/// has a definition.
pub fn render_footnote_section(
    document: &[MdNode],
    context: &MarkdownRenderContext,
    cx: &App,
) -> Option<AnyElement> {
    let p = cx.theme().palette;
    let definitions = collect_footnote_definitions(document);
    let mut items: Vec<AnyElement> = Vec::new();
    for id in &context.footnote_order {
        let Some((_, definition)) = definitions.iter().find(|(seen, _)| seen == id) else {
            continue;
        };
        let count = context.footnote_counts.get(id).copied().unwrap_or(0);
        let mut backrefs = String::new();
        for reference in 1..=count {
            if reference > 1 {
                backrefs.push(' ');
            }
            backrefs.push('↩');
        }
        let mut body = div().flex().flex_col().flex_1().min_w_0();
        let mut child_context = MarkdownRenderContext {
            streaming: context.streaming,
            labels: context.labels.clone(),
            omit_html: context.omit_html,
            in_blockquote: false,
            in_link: false,
            delegate: context.delegate.clone(),
            tex: context.tex.clone(),
            footnote_order: Vec::new(),
            footnote_counts: HashMap::new(),
        };
        let children = render_blocks(&definition.children, &mut child_context, cx);
        let last = children.len().saturating_sub(1);
        for (index, child) in children.into_iter().enumerate() {
            body = body.child(child);
            if index == last {
                body = body.child(div().text_color(p.alias_link).child(format!(" {backrefs}")));
            }
        }
        items.push(
            div()
                .flex()
                .flex_row()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_none()
                        .text_color(p.alias_label_tertiary)
                        .child(format!("{}.", items.len() + 1)),
                )
                .child(body)
                .into_any_element(),
        );
    }
    if items.is_empty() {
        return None;
    }
    Some(
        div()
            .flex()
            .flex_col()
            .mt(px(16.0))
            .pt(px(8.0))
            .border_t(px(0.5))
            .border_color(p.alias_border_l2)
            .text_size(px(12.0))
            .line_height(px(18.0))
            .child(
                div()
                    .text_color(p.alias_label_tertiary)
                    .child(context.labels.footnotes.clone()),
            )
            .children(items)
            .into_any_element(),
    )
}

/// Render a complete settled document: blocks plus the footnote section.
pub fn render_document(
    document: &[MdNode],
    context: &mut MarkdownRenderContext,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let content_size = cx.theme().typography.content_font_size;
    let font = base_font(content_size);
    let blocks = render_blocks(document, context, cx);
    let mut root = div()
        .flex()
        .flex_col()
        .min_w_0()
        .text_size(px(font.size))
        .line_height(px(font.line_height))
        .text_color(p.alias_label_primary)
        .children(blocks);
    if let Some(footnotes) = render_footnote_section(document, context, cx) {
        root = root.child(footnotes);
    }
    root.into_any_element()
}
