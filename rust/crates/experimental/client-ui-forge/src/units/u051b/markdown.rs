//! Native Markdown presentation used by review comments.
//!
//! Raw HTML is omitted by the parser in `ui-prelude`, matching `MarkdownText`
//! with `omitHtml`: unknown/raw tags never enter the native render tree.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::ops::Range;

use dsh_ui_prelude::gpui::{
    AnyElement, App, FontStyle, FontWeight, HighlightStyle, InteractiveText, StrikethroughStyle,
    StyledText, UnderlineStyle, Window, div, px,
};
use dsh_ui_prelude::markdown::{MarkdownKind, MarkdownNode, Tag, parse};
use dsh_ui_prelude::{ActiveTheme, IntoElement, ParentElement, Styled};

/// Link click handler; the host decides whether destinations open externally.
pub type MarkdownLinkHandler = std::rc::Rc<dyn Fn(String, &mut Window, &mut App)>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct InlineMarkdown {
    pub text: String,
    pub highlights: Vec<(Range<usize>, HighlightStyle)>,
    pub links: Vec<(Range<usize>, String)>,
}

fn push_inline(
    nodes: &[MarkdownNode],
    out: &mut InlineMarkdown,
    style: HighlightStyle,
    palette: &dsh_ui_prelude::theme::Palette,
) {
    for node in nodes {
        let start = out.text.len();
        match &node.kind {
            MarkdownKind::Text(text) => out.text.push_str(text),
            MarkdownKind::InlineCode(code) => {
                out.text.push_str(code);
                let end = out.text.len();
                out.highlights.push((
                    start..end,
                    HighlightStyle {
                        background_color: Some(palette.alias_bg_layer_2.into()),
                        ..style
                    },
                ));
                continue;
            }
            MarkdownKind::SoftBreak | MarkdownKind::HardBreak => out.text.push('\n'),
            MarkdownKind::Rule => out.text.push_str("───"),
            MarkdownKind::TaskMarker(checked) => {
                out.text.push_str(if *checked { "☑ " } else { "☐ " })
            }
            MarkdownKind::FootnoteReference(name) => {
                out.text.push('[');
                out.text.push_str(name);
                out.text.push(']');
            }
            MarkdownKind::CodeBlock { text, .. } => out.text.push_str(text),
            MarkdownKind::Container(tag) => {
                let mut nested = style;
                let mut destination = None;
                match tag {
                    Tag::Strong => nested.font_weight = Some(FontWeight::BOLD),
                    Tag::Emphasis => nested.font_style = Some(FontStyle::Italic),
                    Tag::Strikethrough => {
                        nested.strikethrough = Some(StrikethroughStyle {
                            thickness: px(1.0),
                            color: None,
                        })
                    }
                    Tag::Link { dest_url, .. } => {
                        nested.color = Some(palette.alias_state_business_primary.into());
                        nested.underline = Some(UnderlineStyle {
                            color: Some(palette.alias_state_business_primary.into()),
                            thickness: px(1.0),
                            wavy: false,
                        });
                        destination = Some(dest_url.to_string());
                    }
                    _ => {}
                }
                push_inline(&node.children, out, nested, palette);
                if let Some(destination) = destination {
                    let end = out.text.len();
                    if end > start {
                        out.links.push((start..end, destination));
                    }
                }
                continue;
            }
        }
        let end = out.text.len();
        if end > start && style != HighlightStyle::default() {
            out.highlights.push((start..end, style));
        }
    }
}

/// Flatten inline Markdown while preserving emphasis, code, strike, and links.
pub fn inline_markdown(
    nodes: &[MarkdownNode],
    palette: &dsh_ui_prelude::theme::Palette,
) -> InlineMarkdown {
    let mut out = InlineMarkdown::default();
    push_inline(nodes, &mut out, HighlightStyle::default(), palette);
    out.highlights
        .sort_by_key(|(range, _)| (range.start, range.end));
    out
}

fn styled_inline(inline: InlineMarkdown, handler: Option<&MarkdownLinkHandler>) -> AnyElement {
    let mut hash = DefaultHasher::new();
    inline.text.hash(&mut hash);
    let id =
        dsh_ui_prelude::gpui::ElementId::Name(format!("forge-markdown-{:x}", hash.finish()).into());
    let text = StyledText::new(inline.text.clone()).with_highlights(inline.highlights);
    if inline.links.is_empty() {
        return text.into_any_element();
    }
    let ranges: Vec<Range<usize>> = inline
        .links
        .iter()
        .map(|(range, _)| range.clone())
        .collect();
    let destinations: Vec<String> = inline
        .links
        .iter()
        .map(|(_, destination)| destination.clone())
        .collect();
    let handler = handler.cloned();
    InteractiveText::new(id, text)
        .on_click(ranges, move |index, window, cx| {
            if let (Some(handler), Some(destination)) = (&handler, destinations.get(index)) {
                handler(destination.clone(), window, cx);
            }
        })
        .into_any_element()
}

/// Parse review Markdown for native presentation.
///
/// HTML tags themselves are already ignored by the shared parser. Raw
/// script/style elements additionally carry their text as ordinary inline
/// text in pulldown-cmark's event stream, while the TypeScript renderer's
/// `omitHtml` path suppresses the complete element; strip those containers
/// before parsing so their executable payloads cannot become visible text.
pub fn presentation_nodes(source: &str) -> Vec<MarkdownNode> {
    static RAW_TEXT_ELEMENTS: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let pattern = RAW_TEXT_ELEMENTS.get_or_init(|| {
        regex::Regex::new("(?is)<(?:script|style)(?:\\s[^>]*)?>.*?</(?:script|style)\\s*>")
            .expect("raw-text HTML element pattern")
    });
    parse(&pattern.replace_all(source, ""))
}

/// Render one Markdown block at the review-comment 13px/20px body size.
pub fn markdown_block(
    node: &MarkdownNode,
    handler: Option<&MarkdownLinkHandler>,
    cx: &App,
) -> AnyElement {
    let palette = cx.theme().palette;
    match &node.kind {
        MarkdownKind::CodeBlock { info, text } => div()
            .flex()
            .flex_col()
            .rounded(px(6.0))
            .border(px(0.5))
            .border_color(palette.alias_border_l2)
            .bg(palette.alias_bg_layer_3)
            .child(
                div()
                    .px(px(10.0))
                    .py(px(5.0))
                    .border_b(px(0.5))
                    .border_color(palette.alias_border_l2)
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(palette.alias_label_tertiary)
                    .child(info.clone().unwrap_or_else(|| "text".into())),
            )
            .child(
                div()
                    .px(px(10.0))
                    .py(px(8.0))
                    .font_family(cx.theme().typography.code_family.clone())
                    .text_size(px(12.0))
                    .line_height(px(20.0))
                    .whitespace_nowrap()
                    .child(text.clone()),
            )
            .into_any_element(),
        MarkdownKind::Container(Tag::Paragraph) => div()
            .text_size(px(13.0))
            .line_height(px(20.0))
            .child(styled_inline(
                inline_markdown(&node.children, &palette),
                handler,
            ))
            .into_any_element(),
        MarkdownKind::Container(Tag::Heading { level, .. }) => {
            let size = match level {
                dsh_ui_prelude::markdown::HeadingLevel::H1 => 20.0,
                dsh_ui_prelude::markdown::HeadingLevel::H2 => 17.0,
                dsh_ui_prelude::markdown::HeadingLevel::H3 => 15.0,
                _ => 13.0,
            };
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(size))
                .line_height(px(size + 7.0))
                .child(styled_inline(
                    inline_markdown(&node.children, &palette),
                    handler,
                ))
                .into_any_element()
        }
        MarkdownKind::Container(Tag::BlockQuote(_)) => div()
            .border_l(px(2.0))
            .border_color(palette.alias_border_l2)
            .pl(px(10.0))
            .text_color(palette.alias_label_secondary)
            .flex()
            .flex_col()
            .gap(px(4.0))
            .children(
                node.children
                    .iter()
                    .map(|child| markdown_block(child, handler, cx)),
            )
            .into_any_element(),
        MarkdownKind::Container(Tag::List(first)) => div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .children(node.children.iter().enumerate().map(|(index, child)| {
                let marker = if let Some(start) = first {
                    format!("{}.", start + index as u64)
                } else {
                    "•".to_string()
                };
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_none()
                            .w(px(20.0))
                            .text_size(px(13.0))
                            .line_height(px(20.0))
                            .text_color(palette.alias_label_tertiary)
                            .child(marker),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(4.0))
                            .children(
                                child
                                    .children
                                    .iter()
                                    .map(|nested| markdown_block(nested, handler, cx)),
                            ),
                    )
                    .into_any_element()
            }))
            .into_any_element(),
        MarkdownKind::Rule => div()
            .my(px(6.0))
            .h(px(0.5))
            .bg(palette.alias_border_l2)
            .into_any_element(),
        _ => div()
            .text_size(px(13.0))
            .line_height(px(20.0))
            .child(styled_inline(
                inline_markdown(std::slice::from_ref(node), &palette),
                handler,
            ))
            .into_any_element(),
    }
}

/// Render a complete comment body in source order.
pub fn markdown_document(
    source: &str,
    handler: Option<&MarkdownLinkHandler>,
    cx: &App,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .min_w_0()
        .children(
            presentation_nodes(source)
                .iter()
                .map(|node| markdown_block(node, handler, cx)),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_ui_prelude::markdown::Tag as MdTag;

    #[test]
    fn raw_html_is_not_presented() {
        let blocks = presentation_nodes("hello <script>alert(1)</script> world");
        let flattened = inline_markdown(
            &blocks,
            &dsh_ui_prelude::theme::Theme::palette_for(
                dsh_ui_prelude::theme::Appearance::Light,
                dsh_ui_prelude::theme::Platform::MacOs,
            ),
        );
        assert!(!flattened.text.contains("alert"));
    }

    #[test]
    fn parser_keeps_gfm_containers() {
        let blocks = presentation_nodes("**bold**");
        assert!(matches!(
            blocks[0].kind,
            MarkdownKind::Container(MdTag::Paragraph)
        ));
    }
}
