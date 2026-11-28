//! Native GPUI render adapters for migration unit `u166b`.
//!
//! The full tab body, toolbar, zoomable image/PDF presentation and file-type
//! rendering are integrated through the deep `u164a` native implementation
//! re-exported below. This unit adds the oracle's small compositional surfaces
//! as explicit GPUI components, keeping all measurements from the CSS oracle:
//! a 38px header with 16px left inset, centered 24px loading chrome, and the
//! Markdown/frontmatter document rhythm.

use dsh_ui_prelude::gpui::{
    AnyElement, Context, ParentElement, Render, SharedString, Window, div, prelude::*, px,
};
use dsh_ui_prelude::{ActiveTheme, Locale};

pub use crate::units::u164a::locales::{DocumentCopy, ROOT_NS};
pub use crate::units::u164a::view::{
    DocumentData, DocumentPreview, DocumentPreviewEvent, DocumentPreviewSnapshot,
    derive_document_data,
};

/// Shared indeterminate document loading feedback. GPUI does not use DOM ARIA
/// attributes; the label remains the semantic status text and the compact mode
/// carries it in the element tree for accessibility adapters.
pub struct LoadingIndicator {
    label: SharedString,
    inline: bool,
}

impl LoadingIndicator {
    pub fn new(label: impl Into<SharedString>, inline: bool) -> Self {
        Self {
            label: label.into(),
            inline,
        }
    }
}

impl Render for LoadingIndicator {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let color = cx.theme().palette.alias_label_secondary;
        let accent = cx.theme().palette.alias_interactive_bg_hover_accent;
        let dot_size = if self.inline { px(14.0) } else { px(28.0) };
        let dot = div()
            .w(dot_size)
            .h(dot_size)
            .rounded_full()
            .border_2()
            .border_color(accent)
            .child(div().size_full().rounded_full().bg(color));
        if self.inline {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(dot)
                .child(div().invisible().size_0().child(self.label.clone()))
        } else {
            div()
                .size_full()
                .min_h_0()
                .p(px(24.0))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(12.0))
                .text_center()
                .text_color(color)
                .child(dot)
                .child(self.label.clone())
        }
    }
}

/// The text preview chip title: a 16px file-type sheet before the basename.
/// The icon lane supplies the vector artwork; `kind` is the exact classification
/// key so integrators do not couple this component to one icon registry.
pub struct TextTitle {
    pub title: SharedString,
    pub file_kind: SharedString,
}

impl Render for TextTitle {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &cx.theme().palette;
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .w(px(16.0))
                    .h(px(16.0))
                    .rounded(px(3.0))
                    .bg(p.alias_bg_layer_2)
                    .border_1()
                    .border_color(p.alias_border_l2)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(9.0))
                    .text_color(p.alias_label_secondary)
                    .child(self.file_kind.clone()),
            )
            .child(self.title.clone())
    }
}

/// Fixed document frame positions. The native owner supplies already composed
/// banner, tools, handoff, navigator and body elements; this adapter owns only
/// the oracle layout, keeping those child identities stable across state swaps.
pub struct PreviewFrame {
    pub path: SharedString,
    pub banner: Option<AnyElement>,
    pub tools: Option<AnyElement>,
    pub handoff: Option<AnyElement>,
    pub navigator_toggle: Option<AnyElement>,
    pub children: Option<AnyElement>,
    pub navigator: Option<AnyElement>,
}

impl Default for PreviewFrame {
    fn default() -> Self {
        Self {
            path: SharedString::from(""),
            banner: None,
            tools: None,
            handoff: None,
            navigator_toggle: None,
            children: None,
            navigator: None,
        }
    }
}

impl Render for PreviewFrame {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &cx.theme().palette;
        let mut header = div()
            .flex_none()
            .h(px(38.0))
            .pl(px(16.0))
            .pr(px(6.0))
            .border_b_1()
            .border_color(p.alias_border_l3)
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .mr(px(12.0))
                    .text_color(p.alias_label_secondary)
                    .whitespace_nowrap()
                    .child(self.path.clone()),
            );
        if let Some(handoff) = self.handoff.take() {
            header = header.child(div().flex_none().ml(px(6.0)).mr(px(6.0)).child(handoff));
        }
        if let Some(tools) = self.tools.take() {
            header = header.child(div().flex_none().child(tools));
        }
        if let Some(toggle) = self.navigator_toggle.take() {
            header = header.child(div().flex_none().child(toggle));
        }

        let mut frame = div()
            .flex_1()
            .h_full()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .child(header);
        if let Some(banner) = self.banner.take() {
            frame = frame.child(div().flex_none().child(banner));
        }
        let mut content = div().relative().flex_1().min_h_0().min_w_0().flex();
        if let Some(children) = self.children.take() {
            content = content.child(div().flex_1().min_w_0().child(children));
        }
        if let Some(navigator) = self.navigator.take() {
            content = content.child(div().flex_none().child(navigator));
        }
        frame.child(content)
    }
}

/// Transient compaction-summary Markdown preview. Rendering goes through the
/// same native Markdown adapter as document Markdown; expiry is a localized
/// status line rather than a fabricated empty document.
pub struct SummaryPreview {
    pub markdown: Option<SharedString>,
    pub expired_label: SharedString,
}

impl Render for SummaryPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &cx.theme().palette;
        let content: AnyElement = if let Some(markdown) = self.markdown.take() {
            let nodes = dsh_ui_prelude::markdown::parse(&markdown);
            div()
                .px(px(12.0))
                .py(px(10.0))
                .text_color(p.alias_label_primary)
                .child(summary_markdown_text(&nodes))
                .into_any_element()
        } else {
            div()
                .flex()
                .items_center()
                .justify_center()
                .h_full()
                .text_color(p.alias_label_secondary)
                .child(self.expired_label.clone())
                .into_any_element()
        };
        div()
            .id("summary-preview-scroll")
            .size_full()
            .overflow_y_scroll()
            .font_family("monospace")
            .text_size(px(13.0))
            .child(content)
    }
}

/// Exact frontmatter field-grid adapter used by native Markdown rendering.
pub fn frontmatter_fields_element(
    fields: &[crate::units::u166a::markdown::FrontmatterField],
    cx: &mut Context<PreviewFrame>,
) -> AnyElement {
    let p = &cx.theme().palette;
    let mut grid = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .p(px(10.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(p.alias_border_l2)
        .bg(p.alias_bg_layer_1);
    for field in fields {
        grid = grid.child(
            div()
                .flex()
                .gap(px(16.0))
                .child(
                    div()
                        .min_w(px(96.0))
                        .font_family("monospace")
                        .text_color(p.alias_label_secondary)
                        .child(field.key.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .when(field.block, |s| s.font_family("monospace"))
                        .child(field.value.clone()),
                ),
        );
    }
    grid.into_any_element()
}

/// Flatten the native Markdown node stream when a compact read-only summary is
/// sufficient. Interactive documents use the full `DocumentPreview` renderer.
fn summary_markdown_text(nodes: &[dsh_ui_prelude::markdown::MarkdownNode]) -> String {
    fn walk(node: &dsh_ui_prelude::markdown::MarkdownNode, out: &mut String) {
        use dsh_ui_prelude::markdown::MarkdownKind;
        match &node.kind {
            MarkdownKind::Text(text) => out.push_str(text),
            MarkdownKind::InlineCode(code) => out.push_str(code),
            MarkdownKind::CodeBlock { text, .. } => out.push_str(text),
            MarkdownKind::SoftBreak | MarkdownKind::HardBreak => out.push('\n'),
            MarkdownKind::Rule => out.push_str("\n────────\n"),
            MarkdownKind::TaskMarker(checked) => {
                out.push_str(if *checked { "☑ " } else { "☐ " })
            }
            MarkdownKind::FootnoteReference(name) => {
                out.push('[');
                out.push_str(name);
                out.push(']');
            }
            MarkdownKind::Container(_) => {
                for child in &node.children {
                    walk(child, out);
                }
            }
        }
    }
    let mut out = String::new();
    for node in nodes {
        walk(node, &mut out);
        out.push('\n');
    }
    out
}

/// Locale-facing loading constructor used by lazy document bodies.
pub fn loading_indicator(label: impl Into<SharedString>, inline: bool) -> LoadingIndicator {
    LoadingIndicator::new(label, inline)
}

/// Host Loader entry is intentionally empty; client activation is owned by the
/// application composition lane and uses the components above.
pub fn apply() {}

#[allow(dead_code)]
fn _locale_is_part_of_adapters(locale: Locale) -> Locale {
    locale
}
