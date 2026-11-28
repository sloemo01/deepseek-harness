//! Native Markdown row rendering built on the streaming-safe parser in `ui-prelude`.

use std::ops::Range;

use dsh_ui_prelude::gpui::{
    AnyElement, App, FontStyle, FontWeight, HighlightStyle, StrikethroughStyle, StyledText,
    UnderlineStyle, div, px,
};
use dsh_ui_prelude::markdown::{MarkdownKind, MarkdownNode, Tag, parse};
use dsh_ui_prelude::{ActiveTheme, IntoElement, ParentElement, Styled};

/// One inline link span, in byte offsets of the flattened visible paragraph text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkSpan {
    pub range: Range<usize>,
    pub destination: String,
    pub title: String,
}

/// Flattened rich inline Markdown with byte-range highlights and links.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InlineMarkdown {
    pub text: String,
    pub highlights: Vec<(Range<usize>, HighlightStyle)>,
    pub links: Vec<LinkSpan>,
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
            MarkdownKind::SoftBreak => out.text.push('\n'),
            MarkdownKind::HardBreak => out.text.push('\n'),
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
                let mut link = None;
                match tag {
                    Tag::Strong => nested.font_weight = Some(FontWeight::BOLD),
                    Tag::Emphasis => nested.font_style = Some(FontStyle::Italic),
                    Tag::Strikethrough => {
                        nested.strikethrough = Some(StrikethroughStyle {
                            thickness: px(1.0),
                            color: None,
                        })
                    }
                    Tag::Link {
                        dest_url, title, ..
                    } => {
                        nested.color = Some(palette.alias_state_business_primary.into());
                        nested.underline = Some(UnderlineStyle {
                            color: Some(palette.alias_state_business_primary.into()),
                            thickness: px(1.0),
                            wavy: false,
                        });
                        link = Some((dest_url.to_string(), title.to_string()));
                    }
                    _ => {}
                }
                push_inline(&node.children, out, nested, palette);
                if let Some((destination, title)) = link {
                    let end = out.text.len();
                    if end > start {
                        out.links.push(LinkSpan {
                            range: start..end,
                            destination,
                            title,
                        });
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

/// Flatten one block's inline content while preserving bold, italic, strike,
/// code, and link ranges. Raw HTML never reaches this projection.
pub fn inline_markdown(
    nodes: &[MarkdownNode],
    palette: &dsh_ui_prelude::theme::Palette,
) -> InlineMarkdown {
    let mut out = InlineMarkdown::default();
    push_inline(nodes, &mut out, HighlightStyle::default(), palette);
    // Later nested highlights must win over broader parent ranges in GPUI's run converter.
    out.highlights
        .sort_by_key(|(range, _)| (range.start, range.end));
    out
}

fn styled_inline(inline: InlineMarkdown) -> StyledText {
    StyledText::new(inline.text).with_highlights(inline.highlights)
}

fn block_container(tag: &Tag<'_>, children: AnyElement, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    match tag {
        Tag::BlockQuote(_) => div()
            .border_l(px(2.0))
            .border_color(p.alias_border_l2)
            .pl(px(12.0))
            .text_color(p.alias_label_secondary)
            .child(children)
            .into_any_element(),
        Tag::List(first) => {
            let list = div().flex().flex_col().gap(px(4.0));
            let start = first.unwrap_or(1);
            // Item numbers are supplied by the children renderer through ordered_list_item.
            let _ = start;
            list.child(children).into_any_element()
        }
        Tag::Item => div()
            .flex()
            .flex_row()
            .gap(px(8.0))
            .child(children)
            .into_any_element(),
        _ => div().child(children).into_any_element(),
    }
}

/// Render one top-level Markdown block. Tables remain semantic rows/cells; wide
/// tables are clipped by their row container rather than forcing transcript horizontal scroll.
pub fn markdown_block(node: &MarkdownNode, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    match &node.kind {
        MarkdownKind::CodeBlock { info, text } => div()
            .flex()
            .flex_col()
            .rounded(px(8.0))
            .bg(p.alias_bg_layer_1)
            .border(px(0.5))
            .border_color(p.alias_border_l2)
            .child(
                div()
                    .px(px(12.0))
                    .py(px(6.0))
                    .border_b(px(0.5))
                    .border_color(p.alias_border_l2)
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(p.alias_label_tertiary)
                    .child(info.clone().unwrap_or_else(|| "text".into())),
            )
            .child(
                div()
                    .px(px(12.0))
                    .py(px(10.0))
                    .font_family("monospace")
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .child(text.clone()),
            )
            .into_any_element(),
        MarkdownKind::Container(tag) => {
            let inline = inline_markdown(&node.children, &p);
            match tag {
                Tag::Paragraph => div()
                    .text_size(px(14.0))
                    .line_height(px(24.0))
                    .child(styled_inline(inline))
                    .into_any_element(),
                Tag::Heading { level, .. } => {
                    let (size, line) = match level {
                        dsh_ui_prelude::markdown::HeadingLevel::H1 => (24.0, 32.0),
                        dsh_ui_prelude::markdown::HeadingLevel::H2 => (20.0, 28.0),
                        dsh_ui_prelude::markdown::HeadingLevel::H3 => (17.0, 24.0),
                        _ => (14.0, 24.0),
                    };
                    div()
                        .mt(px(4.0))
                        .mb(px(2.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(size))
                        .line_height(px(line))
                        .child(styled_inline(inline))
                        .into_any_element()
                }
                Tag::BlockQuote(_) | Tag::List(_) | Tag::Item => {
                    let content = div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .children(node.children.iter().map(|child| markdown_block(child, cx)))
                        .into_any_element();
                    block_container(tag, content, cx)
                }
                Tag::Table(_) => div()
                    .w_full()
                    .overflow_hidden()
                    .rounded(px(8.0))
                    .border(px(0.5))
                    .border_color(p.alias_border_l2)
                    .children(node.children.iter().map(|child| markdown_block(child, cx)))
                    .into_any_element(),
                Tag::TableHead | Tag::TableRow => div()
                    .flex()
                    .flex_row()
                    .border_b(px(0.5))
                    .border_color(p.alias_border_l2)
                    .children(node.children.iter().map(|child| markdown_block(child, cx)))
                    .into_any_element(),
                Tag::TableCell => div()
                    .flex_1()
                    .min_w_0()
                    .px(px(8.0))
                    .py(px(6.0))
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .child(styled_inline(inline))
                    .into_any_element(),
                _ => div()
                    .text_size(px(14.0))
                    .line_height(px(24.0))
                    .child(styled_inline(inline))
                    .into_any_element(),
            }
        }
        MarkdownKind::Text(text) => div().child(text.clone()).into_any_element(),
        MarkdownKind::InlineCode(code) => div()
            .font_family("monospace")
            .bg(p.alias_bg_layer_2)
            .child(code.clone())
            .into_any_element(),
        MarkdownKind::SoftBreak | MarkdownKind::HardBreak => div().h(px(12.0)).into_any_element(),
        MarkdownKind::Rule => div()
            .my(px(8.0))
            .h(px(0.5))
            .bg(p.alias_border_l2)
            .into_any_element(),
        MarkdownKind::TaskMarker(checked) => div()
            .child(if *checked { "☑" } else { "☐" })
            .into_any_element(),
        MarkdownKind::FootnoteReference(name) => {
            div().child(format!("[{name}]")).into_any_element()
        }
    }
}

/// Render a complete assistant Markdown document in source order.
pub fn markdown_document(source: &str, cx: &App) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .min_w_0()
        .children(parse(source).iter().map(|node| markdown_block(node, cx)))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_ui_prelude::theme::{Appearance, Platform, Theme, ThemePreference};

    #[test]
    fn inline_markdown_preserves_nested_style_and_link_ranges() {
        let theme = Theme::new(ThemePreference::Light, Appearance::Light, Platform::MacOs);
        let parsed = parse("plain **bold [link](https://example.com)** `code`");
        let inline = inline_markdown(&parsed[0].children, &theme.palette);
        assert_eq!(inline.text, "plain bold link code");
        assert_eq!(inline.links[0].destination, "https://example.com");
        assert!(
            inline
                .highlights
                .iter()
                .any(|(_, style)| style.font_weight == Some(FontWeight::BOLD))
        );
    }
}
