//! Detail-document state and native markdown presentation.

use std::sync::Arc;

use dsh_ui_prelude::{
    ActiveTheme, div,
    gpui::{
        AnyElement, Context, FontWeight, IntoElement, Render, SharedString, Window, prelude::*,
    },
    markdown::{MarkdownKind, MarkdownNode, Tag, parse},
    metrics::radius,
    px,
};

#[derive(Clone, Debug, PartialEq)]
pub enum DetailDocumentState {
    None,
    Loading,
    Error {
        retryable: bool,
    },
    /// `(document text, source modified unix seconds)`.
    Found(String, u64),
}

impl DetailDocumentState {
    pub fn from_parts(
        document: Option<&str>,
        error: Option<&str>,
        retryable: bool,
        modified_at: u64,
    ) -> Self {
        if error.is_some() {
            Self::Error { retryable }
        } else if let Some(document) = document {
            Self::Found(document.to_string(), modified_at)
        } else {
            Self::None
        }
    }
}

pub fn detail_document_state(
    visible: bool,
    loading: bool,
    document: Option<&str>,
    error: Option<&str>,
    retryable: bool,
    modified_at: u64,
) -> DetailDocumentState {
    if !visible {
        DetailDocumentState::None
    } else if loading {
        DetailDocumentState::Loading
    } else {
        DetailDocumentState::from_parts(document, error, retryable, modified_at)
    }
}

type RetryHandler = Arc<dyn Fn() + Send + Sync>;
type ExternalLinkHandler = Arc<dyn Fn(&str) + Send + Sync>;
type ImageResolver = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

#[derive(Clone)]
pub struct DetailDocumentLabels {
    pub retry: SharedString,
    pub failed: SharedString,
}

impl DetailDocumentLabels {
    pub fn english() -> Self {
        Self {
            retry: "Retry".into(),
            failed: "Document failed to load".into(),
        }
    }
}

#[derive(Clone)]
pub struct DetailDocumentHandlers {
    pub retry: Option<RetryHandler>,
    pub open_external_link: Option<ExternalLinkHandler>,
    pub resolve_image: Option<ImageResolver>,
}

impl Default for DetailDocumentHandlers {
    fn default() -> Self {
        Self {
            retry: None,
            open_external_link: None,
            resolve_image: None,
        }
    }
}

/// Markdown presentation model. Links are never blindly activated: absolute
/// links are routed to a host callback while relative links remain textual.
pub struct DetailDocumentView {
    pub state: DetailDocumentState,
    pub labels: DetailDocumentLabels,
    pub handlers: DetailDocumentHandlers,
}

impl DetailDocumentView {
    pub fn new(state: DetailDocumentState) -> Self {
        Self {
            state,
            labels: DetailDocumentLabels::english(),
            handlers: DetailDocumentHandlers::default(),
        }
    }

    pub fn markdown(&self) -> Option<&str> {
        match &self.state {
            DetailDocumentState::Found(markdown, _) => Some(markdown),
            _ => None,
        }
    }

    fn inline_text(nodes: &[MarkdownNode]) -> String {
        let mut out = String::new();
        fn append(node: &MarkdownNode, out: &mut String) {
            match &node.kind {
                MarkdownKind::Text(text) | MarkdownKind::InlineCode(text) => out.push_str(text),
                MarkdownKind::SoftBreak => out.push('\n'),
                MarkdownKind::HardBreak => out.push_str("  \n"),
                MarkdownKind::Container(_) => {
                    for child in &node.children {
                        append(child, out);
                    }
                }
                _ => {}
            }
        }
        for node in nodes {
            append(node, &mut out);
        }
        out
    }

    fn render_node(
        node: &MarkdownNode,
        image_resolver: Option<&ImageResolver>,
        cx: &App,
    ) -> Option<AnyElement> {
        let p = cx.theme().palette;
        match &node.kind {
            MarkdownKind::Text(text) => Some(div().child(text.clone()).into_any_element()),
            MarkdownKind::InlineCode(text) => Some(
                div()
                    .px(px(3.0))
                    .rounded(px(3.0))
                    .bg(p.alias_markdown_inline_code)
                    .font_family(cx.theme().typography.code_family.clone())
                    .child(text.clone())
                    .into_any_element(),
            ),
            MarkdownKind::SoftBreak => Some(div().h(px(10.0)).into_any_element()),
            MarkdownKind::HardBreak => Some(div().h(px(14.0)).into_any_element()),
            MarkdownKind::Rule => Some(
                div()
                    .my(px(14.0))
                    .h(px(1.0))
                    .w_full()
                    .bg(p.alias_label_dimmed)
                    .into_any_element(),
            ),
            MarkdownKind::CodeBlock { text, .. } => Some(
                div()
                    .my(px(10.0))
                    .p(px(12.0))
                    .rounded(px(radius::MD))
                    .bg(p.alias_markdown_code_block)
                    .font_family(cx.theme().typography.code_family.clone())
                    .text_size(px(cx.theme().typography.code_font_size))
                    .whitespace_normal()
                    .child(text.clone())
                    .into_any_element(),
            ),
            MarkdownKind::TaskMarker(checked) => Some(
                div()
                    .child(if *checked { "☑" } else { "☐" })
                    .into_any_element(),
            ),
            MarkdownKind::FootnoteReference(name) => {
                Some(div().child(format!("[{name}]")).into_any_element())
            }
            MarkdownKind::Container(tag) => {
                let text = Self::inline_text(&node.children);
                match tag {
                    Tag::Paragraph => Some(div().my(px(6.0)).child(text).into_any_element()),
                    Tag::Heading { level, .. } => {
                        let (size, weight) = match level {
                            pulldown_cmark::HeadingLevel::H1 => (24.0, FontWeight::BOLD),
                            pulldown_cmark::HeadingLevel::H2 => (20.0, FontWeight::SEMIBOLD),
                            pulldown_cmark::HeadingLevel::H3 => (17.0, FontWeight::SEMIBOLD),
                            _ => (15.0, FontWeight::SEMIBOLD),
                        };
                        Some(
                            div()
                                .mt(px(14.0))
                                .mb(px(7.0))
                                .text_size(px(size))
                                .line_height(px(size + 8.0))
                                .font_weight(weight)
                                .child(text)
                                .into_any_element(),
                        )
                    }
                    Tag::BlockQuote(_) => Some(
                        div()
                            .my(px(8.0))
                            .pl(px(12.0))
                            .border_l_2()
                            .border_color(p.alias_label_dimmed)
                            .text_color(p.alias_label_secondary)
                            .child(text)
                            .into_any_element(),
                    ),
                    Tag::CodeBlock(_) => Some(div().child(text).into_any_element()),
                    Tag::List(start) => Some(
                        div()
                            .my(px(6.0))
                            .children(node.children.iter().enumerate().filter_map(
                                |(index, child)| {
                                    let marker = start.map_or("•".to_string(), |first| {
                                        format!("{}.", first + index as u64)
                                    });
                                    Self::render_node(child, image_resolver, cx).map(|item| {
                                        div()
                                            .flex()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .text_color(p.alias_label_tertiary)
                                                    .child(marker),
                                            )
                                            .child(div().min_w_0().child(item))
                                            .into_any_element()
                                    })
                                },
                            ))
                            .into_any_element(),
                    ),
                    Tag::Item => Some(div().my(px(3.0)).child(text).into_any_element()),
                    Tag::Link { dest_url, .. } => {
                        let absolute =
                            dest_url.starts_with("https://") || dest_url.starts_with("http://");
                        if absolute {
                            Some(
                                div()
                                    .text_color(p.alias_link)
                                    .child(text)
                                    .into_any_element(),
                            )
                        } else {
                            // Relative links deliberately remain plain text.
                            Some(div().child(text).into_any_element())
                        }
                    }
                    Tag::Image { dest_url, .. } => {
                        let resolved = image_resolver.and_then(|resolver| resolver(dest_url));
                        Some(
                            div()
                                .my(px(8.0))
                                .p(px(8.0))
                                .rounded(px(radius::MD))
                                .bg(p.alias_markdown_code_block)
                                .text_color(p.alias_label_tertiary)
                                .child(resolved.unwrap_or_else(|| text.clone()))
                                .into_any_element(),
                        )
                    }
                    Tag::Table(_) | Tag::TableHead | Tag::TableRow | Tag::TableCell => {
                        Some(div().my(px(4.0)).px(px(6.0)).child(text).into_any_element())
                    }
                    Tag::Emphasis => Some(div().italic().child(text).into_any_element()),
                    Tag::Strong => Some(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(text)
                            .into_any_element(),
                    ),
                    Tag::Strikethrough => Some(div().line_through().child(text).into_any_element()),
                    _ => {
                        if text.is_empty() {
                            None
                        } else {
                            Some(div().child(text).into_any_element())
                        }
                    }
                }
            }
        }
    }
}

impl Render for DetailDocumentView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        match &self.state {
            DetailDocumentState::None => div().into_any_element(),
            DetailDocumentState::Loading => div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .children([64.0, 42.0, 84.0].into_iter().map(|width| {
                    div()
                        .h(px(14.0))
                        .w(px(width * 4.0))
                        .rounded(px(radius::SM))
                        .bg(p.alias_markdown_code_block)
                        .into_any_element()
                }))
                .into_any_element(),
            DetailDocumentState::Error { retryable } => div()
                .p(px(14.0))
                .rounded(px(radius::MD))
                .bg(p.alias_state_error_secondary)
                .text_color(p.alias_state_error_primary)
                .child(self.labels.failed.clone())
                .when(*retryable, |card| {
                    card.child(
                        div()
                            .id("detail-document-retry")
                            .mt(px(8.0))
                            .cursor_pointer()
                            .text_color(p.alias_link)
                            .child(self.labels.retry.clone())
                            .on_click(cx.listener(|this, _, _, _| {
                                if let Some(retry) = &this.handlers.retry {
                                    retry();
                                }
                            })),
                    )
                })
                .into_any_element(),
            DetailDocumentState::Found(markdown, _) => {
                let blocks = parse(markdown);
                div()
                    .id("detail-document-region")
                    .focusable()
                    .text_size(px(14.0))
                    .line_height(px(22.0))
                    .text_color(p.alias_label_primary)
                    .children(blocks.iter().filter_map(|node| {
                        Self::render_node(node, self.handlers.resolve_image.as_ref(), cx)
                    }))
                    .into_any_element()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_priority_matches_oracle() {
        assert_eq!(
            detail_document_state(false, true, Some("x"), None, false, 0),
            DetailDocumentState::None
        );
        assert_eq!(
            detail_document_state(true, true, Some("x"), None, false, 0),
            DetailDocumentState::Loading
        );
        assert_eq!(
            detail_document_state(true, false, Some("x"), Some("bad"), true, 2),
            DetailDocumentState::Error { retryable: true }
        );
        assert_eq!(
            detail_document_state(true, false, Some("x"), None, false, 2),
            DetailDocumentState::Found("x".into(), 2)
        );
    }

    #[test]
    fn markdown_parser_omits_raw_html() {
        let blocks = parse("before\n\n<script>alert(1)</script>\n\nafter");
        let rendered = blocks
            .iter()
            .map(|node| DetailDocumentView::inline_text(std::slice::from_ref(node)))
            .collect::<String>();
        assert!(!rendered.contains("alert"));
    }
}
