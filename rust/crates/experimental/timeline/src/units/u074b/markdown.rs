//! Compact native Markdown presentation used by Timeline details and discussions.

use std::cell::Cell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    AnyElement, App, ClipboardItem, FontStyle, FontWeight, HighlightStyle, InteractiveText,
    StrikethroughStyle, StyledText, UnderlineStyle, Window, div, px,
};
use dsh_ui_prelude::markdown::{MarkdownKind, MarkdownNode, Tag, parse};
use dsh_ui_prelude::{
    ActiveTheme, FocusRing, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, icon,
};

use super::locales::TimelineCopy;

/// Callback invoked with a Markdown link destination by host integration.
pub type MarkdownLinkHandler = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// Labels required by the shared compact Markdown component.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkdownLabels {
    pub copy_label: String,
    pub copied_label: String,
    pub code_label: String,
    pub wrap_label: String,
    pub unwrap_label: String,
    pub footnotes_label: String,
}

impl MarkdownLabels {
    pub fn new(copy: TimelineCopy<'_>) -> Self {
        Self {
            copy_label: copy.t("markdownCopy").into(),
            copied_label: copy.t("markdownCopied").into(),
            code_label: copy.t("markdownCode").into(),
            wrap_label: copy.t("markdownWrap").into(),
            unwrap_label: copy.t("markdownUnwrap").into(),
            footnotes_label: copy.t("markdownFootnotes").into(),
        }
    }
}

/// Compact Markdown interaction state. GPUI entities keep one value per mounted detail
/// surface; the byte offset identifies a code block inside the settled document.
#[derive(Clone, Default)]
pub struct MarkdownControls {
    pub copied_block: Rc<Cell<Option<usize>>>,
    pub wrapped_blocks: Rc<Cell<Vec<usize>>>,
}

/// One inline link span, in byte offsets of flattened visible paragraph text.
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

/// Flatten inline content while preserving emphasis, code and links. Raw HTML is omitted.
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

fn markdown_text_id(text: &str) -> dsh_ui_prelude::gpui::ElementId {
    let mut hash = DefaultHasher::new();
    text.hash(&mut hash);
    dsh_ui_prelude::gpui::ElementId::Name(
        format!("timeline-markdown-text-{:x}", hash.finish()).into(),
    )
}

fn styled_inline(inline: InlineMarkdown, handler: Option<&MarkdownLinkHandler>) -> AnyElement {
    let id = markdown_text_id(&inline.text);
    let text = StyledText::new(inline.text).with_highlights(inline.highlights);
    if inline.links.is_empty() {
        return text.into_any_element();
    }
    let ranges: Vec<Range<usize>> = inline.links.iter().map(|link| link.range.clone()).collect();
    let destinations: Vec<String> = inline
        .links
        .iter()
        .map(|link| link.destination.clone())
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

fn markdown_list_item(
    node: &MarkdownNode,
    marker: String,
    handler: Option<&MarkdownLinkHandler>,
    labels: &MarkdownLabels,
    controls: &MarkdownControls,
    cx: &App,
) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(6.0))
        .child(
            div()
                .flex_none()
                .w(px(18.0))
                .text_size(px(13.0))
                .line_height(px(20.0))
                .text_color(cx.theme().palette.alias_label_tertiary)
                .child(marker),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(3.0))
                .children(
                    node.children
                        .iter()
                        .map(|child| markdown_block(child, handler, labels, controls, cx)),
                ),
        )
        .into_any_element()
}

/// Render one block using the compact metrics of `MarkdownText variant="compact"`.
pub fn markdown_block(
    node: &MarkdownNode,
    handler: Option<&MarkdownLinkHandler>,
    labels: &MarkdownLabels,
    controls: &MarkdownControls,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    match &node.kind {
        MarkdownKind::CodeBlock { info, text } => {
            let copied = controls.copied_block.get() == Some(node.source.start);
            let copied_state = Rc::clone(&controls.copied_block);
            let copy_text = text.clone();
            let offset = node.source.start;
            div()
                .flex()
                .flex_col()
                .rounded(px(8.0))
                .bg(p.alias_bg_layer_1)
                .border(px(0.5))
                .border_color(p.alias_border_l2)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .px(px(10.0))
                        .py(px(5.0))
                        .border_b(px(0.5))
                        .border_color(p.alias_border_l2)
                        .text_size(px(11.0))
                        .line_height(px(16.0))
                        .text_color(p.alias_label_tertiary)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(info.clone().unwrap_or_else(|| labels.code_label.clone())),
                        )
                        .child(
                            div()
                                .id(("timeline-markdown-copy", offset))
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .rounded(px(5.0))
                                .px(px(4.0))
                                .cursor_pointer()
                                .text_color(p.alias_label_secondary)
                                .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                                .focus_ring(cx)
                                .on_click(move |_, window, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy_text.clone(),
                                    ));
                                    copied_state.set(Some(offset));
                                    window.refresh();
                                })
                                .child(
                                    icon(if copied {
                                        "check-outline"
                                    } else {
                                        "copy-outline"
                                    })
                                    .size(13.0),
                                )
                                .child(if copied {
                                    labels.copied_label.clone()
                                } else {
                                    labels.copy_label.clone()
                                }),
                        ),
                )
                .child(
                    div()
                        .px(px(10.0))
                        .py(px(8.0))
                        .font_family("monospace")
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .child(text.clone()),
                )
                .into_any_element()
        }
        MarkdownKind::Container(tag) => {
            let inline = inline_markdown(&node.children, &p);
            match tag {
                Tag::Paragraph => div()
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .child(styled_inline(inline, handler))
                    .into_any_element(),
                Tag::Heading { level, .. } => {
                    let (size, line) = match level {
                        dsh_ui_prelude::markdown::HeadingLevel::H1 => (18.0, 24.0),
                        dsh_ui_prelude::markdown::HeadingLevel::H2 => (16.0, 22.0),
                        dsh_ui_prelude::markdown::HeadingLevel::H3 => (14.0, 20.0),
                        _ => (13.0, 20.0),
                    };
                    div()
                        .mt(px(3.0))
                        .mb(px(1.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(size))
                        .line_height(px(line))
                        .child(styled_inline(inline, handler))
                        .into_any_element()
                }
                Tag::List(first) => {
                    let ordered = first.is_some();
                    let start = first.unwrap_or(1);
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .children(node.children.iter().enumerate().map(|(index, child)| {
                            if matches!(child.kind, MarkdownKind::Container(Tag::Item)) {
                                let marker = if ordered {
                                    format!("{}.", start + index as u64)
                                } else {
                                    "•".to_owned()
                                };
                                markdown_list_item(child, marker, handler, labels, controls, cx)
                            } else {
                                markdown_block(child, handler, labels, controls, cx)
                            }
                        }))
                        .into_any_element()
                }
                Tag::BlockQuote(_) => div()
                    .border_l(px(2.0))
                    .border_color(p.alias_border_l2)
                    .pl(px(10.0))
                    .text_color(p.alias_label_secondary)
                    .child(
                        div().flex().flex_col().gap(px(3.0)).children(
                            node.children
                                .iter()
                                .map(|child| markdown_block(child, handler, labels, controls, cx)),
                        ),
                    )
                    .into_any_element(),
                Tag::Table(_) => div()
                    .w_full()
                    .overflow_hidden()
                    .rounded(px(8.0))
                    .border(px(0.5))
                    .border_color(p.alias_border_l2)
                    .children(
                        node.children
                            .iter()
                            .map(|child| markdown_block(child, handler, labels, controls, cx)),
                    )
                    .into_any_element(),
                Tag::TableHead | Tag::TableRow => div()
                    .flex()
                    .flex_row()
                    .border_b(px(0.5))
                    .border_color(p.alias_border_l2)
                    .children(
                        node.children
                            .iter()
                            .map(|child| markdown_block(child, handler, labels, controls, cx)),
                    )
                    .into_any_element(),
                Tag::TableCell => div()
                    .flex_1()
                    .min_w_0()
                    .px(px(7.0))
                    .py(px(5.0))
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .child(styled_inline(inline, handler))
                    .into_any_element(),
                _ => div()
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .child(styled_inline(inline, handler))
                    .into_any_element(),
            }
        }
        MarkdownKind::Text(text) => div().child(text.clone()).into_any_element(),
        MarkdownKind::InlineCode(code) => div()
            .font_family("monospace")
            .bg(p.alias_bg_layer_2)
            .child(code.clone())
            .into_any_element(),
        MarkdownKind::SoftBreak | MarkdownKind::HardBreak => div().h(px(10.0)).into_any_element(),
        MarkdownKind::Rule => div()
            .my(px(6.0))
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

/// Render saved detail text with Harness's compact Markdown semantics.
pub fn render_markdown(
    text: &str,
    labels: &MarkdownLabels,
    controls: &MarkdownControls,
    handler: Option<&MarkdownLinkHandler>,
    cx: &App,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .gap(px(6.0))
        .children(
            parse(text)
                .iter()
                .map(|node| markdown_block(node, handler, labels, controls, cx)),
        )
        .into_any_element()
}

/// Plain-text projection used by tests and non-GPUI consumers.
pub fn markdown_plain_text(text: &str) -> String {
    fn flatten(nodes: &[MarkdownNode], out: &mut String) {
        for node in nodes {
            match &node.kind {
                MarkdownKind::Text(text) | MarkdownKind::InlineCode(text) => out.push_str(text),
                MarkdownKind::CodeBlock { text, .. } => out.push_str(text),
                MarkdownKind::SoftBreak | MarkdownKind::HardBreak => out.push('\n'),
                MarkdownKind::Rule => out.push_str("───"),
                MarkdownKind::TaskMarker(checked) => {
                    out.push_str(if *checked { "☑ " } else { "☐ " })
                }
                MarkdownKind::FootnoteReference(name) => {
                    out.push('[');
                    out.push_str(name);
                    out.push(']');
                }
                MarkdownKind::Container(_) => flatten(&node.children, out),
            }
        }
    }
    let mut out = String::new();
    flatten(&parse(text), &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_html_is_not_presented() {
        assert_eq!(
            markdown_plain_text("safe <script>alert(1)</script>"),
            "safe "
        );
    }

    #[test]
    fn labels_follow_timeline_locale() {
        let labels = MarkdownLabels::new(TimelineCopy::new("zh"));
        assert_eq!(labels.copy_label, "复制");
        assert_eq!(labels.wrap_label, "自动换行");
    }
}
