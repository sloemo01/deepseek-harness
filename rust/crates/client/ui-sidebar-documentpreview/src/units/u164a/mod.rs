//! Native GPUI Right-Sidebar Document & File Preview (`sidebarDocumentPreview`).
//!
//! Mirrors `packages/client/ui-sidebar-documentpreview/src/client`:
//! - Preview kind detection (Markdown, Code, PlainText, Image, Pdf, Html, Binary).
//! - View modes (Rendered vs Raw Source, Word Wrap toggle, Line Numbers toggle).
//! - Loading, Error, TooLarge, and Binary fallback states.
//! - GPUI view: `render_document_preview`.

pub mod archive;
pub mod document;
pub mod excel;
pub mod failure;
pub mod feature_locales;
pub mod html;
pub mod image;
pub mod locales;
pub mod markdown;
pub mod office;
pub mod pdf;
pub mod renderers;
pub mod resource_group;

pub mod retention;
pub mod store;
pub mod text;
pub mod xlsx;
pub mod zoom;

use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    App, Div, FontWeight, MouseButton, ScrollHandle, SharedString, Window, div, prelude::*, px,
};
use dsh_ui_prelude::{ActiveTheme, Locale, icon, metrics::radius};

pub const LOCALE_NAMESPACE: &str = "sidebarDocumentPreview";
pub const DOCUMENT_PREVIEW_KIND: &str = "document-preview";
pub const DOCUMENT_PREVIEW_ID: &str = "dsh.sidebar-right.document-preview";

pub fn t(locale: Locale, key: &str) -> &'static str {
    locales::lookup(locale, key)
        .or_else(|| locales::lookup(Locale::En, key))
        .unwrap_or("")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentKind {
    Markdown,
    Code,
    PlainText,
    Image,
    Pdf,
    Html,
    Binary,
}

impl DocumentKind {
    pub fn detect(path: &str) -> Self {
        let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        match ext.as_str() {
            "md" | "markdown" | "mdx" => Self::Markdown,
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "ico" => Self::Image,
            "pdf" => Self::Pdf,
            "html" | "htm" => Self::Html,
            "txt" | "log" | "csv" => Self::PlainText,
            "rs" | "ts" | "tsx" | "js" | "jsx" | "py" | "go" | "java" | "c" | "cpp" | "h"
            | "hpp" | "json" | "toml" | "yaml" | "yml" | "css" | "scss" | "sh" | "sql" | "xml" => {
                Self::Code
            }
            _ => Self::Binary,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentContent {
    Loading,
    Text(String),
    Binary { size_bytes: u64, mime: String },
    TooLarge { size_bytes: u64, limit_bytes: u64 },
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentPreviewState {
    pub path: String,
    pub kind: DocumentKind,
    pub content: DocumentContent,
    pub show_source: bool,
    pub word_wrap: bool,
    pub show_line_numbers: bool,
    pub dirty: bool,
}

impl DocumentPreviewState {
    pub fn new(path: impl Into<String>, content: DocumentContent) -> Self {
        let path = path.into();
        let kind = DocumentKind::detect(&path);
        Self {
            path,
            kind,
            content,
            show_source: false,
            word_wrap: true,
            show_line_numbers: true,
            dirty: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentPreviewAction {
    ToggleSourceMode,
    ToggleWordWrap,
    ToggleLineNumbers,
    CopyContent,
    Reload,
    Download,
    OpenExternal,
}

pub type Dispatch = Rc<dyn Fn(DocumentPreviewAction, &mut Window, &mut App)>;

pub fn render_document_preview(
    state: &DocumentPreviewState,
    _scroll: &ScrollHandle,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let d_copy = Rc::clone(dispatch);
    let d_reload = Rc::clone(dispatch);
    let d_source = Rc::clone(dispatch);

    let filename = state.path.rsplit('/').next().unwrap_or(&state.path);

    let mut actions = div().flex().items_center().gap(px(4.0));
    if matches!(state.kind, DocumentKind::Markdown | DocumentKind::Html) {
        actions = actions.child(
            div()
                .id("doc-preview-toggle-source")
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(radius::XS))
                .bg(if state.show_source {
                    p.alias_interactive_bg_hover
                } else {
                    p.alias_bg_layer_1
                })
                .text_size(px(11.0))
                .text_color(p.alias_label_secondary)
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                    d_source(DocumentPreviewAction::ToggleSourceMode, w, cx);
                })
                .child(if state.show_source {
                    "Preview"
                } else {
                    "Source"
                }),
        );
    }

    actions = actions
        .child(
            div()
                .id("doc-preview-copy")
                .flex()
                .items_center()
                .justify_center()
                .w(px(24.0))
                .h(px(24.0))
                .rounded(px(radius::XS))
                .cursor_pointer()
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                    d_copy(DocumentPreviewAction::CopyContent, w, cx);
                })
                .child(
                    icon("copy-outline")
                        .size(13.0)
                        .color(p.alias_label_secondary),
                ),
        )
        .child(
            div()
                .id("doc-preview-reload")
                .flex()
                .items_center()
                .justify_center()
                .w(px(24.0))
                .h(px(24.0))
                .rounded(px(radius::XS))
                .cursor_pointer()
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                    d_reload(DocumentPreviewAction::Reload, w, cx);
                })
                .child(
                    icon("refresh-outline")
                        .size(13.0)
                        .color(p.alias_label_secondary),
                ),
        );

    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .h(px(36.0))
        .px(px(12.0))
        .border_b_1()
        .border_color(p.alias_border_l1)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .min_w_0()
                .child(
                    icon("deliver-doc")
                        .size(14.0)
                        .color(p.alias_label_secondary),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.alias_label_primary)
                        .truncate()
                        .child(SharedString::from(filename.to_string())),
                ),
        )
        .child(actions);

    let mut body = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(14.0))
        .bg(p.alias_bg_document_preview)
        .text_color(p.alias_label_document_preview)
        .overflow_hidden();

    match &state.content {
        DocumentContent::Loading => {
            body = body.items_center().justify_center().child(
                div()
                    .text_size(px(13.0))
                    .text_color(p.alias_label_tertiary)
                    .child(t(locale, "loading")),
            );
        }
        DocumentContent::Error(err) => {
            body = body.items_center().justify_center().child(
                div()
                    .text_size(px(13.0))
                    .text_color(p.alias_interactive_bg_hover_danger)
                    .child(SharedString::from(err.clone())),
            );
        }
        DocumentContent::Binary { size_bytes, mime } => {
            body = body.items_center().justify_center().gap(px(6.0)).child(
                div()
                    .text_size(px(13.0))
                    .text_color(p.alias_label_secondary)
                    .child(SharedString::from(format!("{mime} ({size_bytes} B)"))),
            );
        }
        DocumentContent::TooLarge {
            size_bytes,
            limit_bytes,
        } => {
            body = body.items_center().justify_center().child(
                div()
                    .text_size(px(13.0))
                    .text_color(p.alias_label_secondary)
                    .child(SharedString::from(format!(
                        "{size_bytes} B > {limit_bytes} B"
                    ))),
            );
        }
        DocumentContent::Text(text) => {
            for (idx, line) in text.lines().take(500).enumerate() {
                let mut row = div().flex().items_start().gap(px(10.0));
                if state.show_line_numbers && matches!(state.kind, DocumentKind::Code) {
                    row = row.child(
                        div()
                            .w(px(36.0))
                            .text_size(px(11.0))
                            .text_color(p.alias_label_dimmed)
                            .child(SharedString::from(format!("{}", idx + 1))),
                    );
                }
                row = row.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(p.alias_label_primary)
                        .child(SharedString::from(line.to_string())),
                );
                body = body.child(row);
            }
        }
    }

    div()
        .flex()
        .flex_col()
        .size_full()
        .child(header)
        .child(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_eight_locales_cover_all_keys() {
        for lang in [
            Locale::En,
            Locale::Zh,
            Locale::Ja,
            Locale::Es,
            Locale::Fr,
            Locale::De,
            Locale::Ru,
            Locale::Pt,
        ] {
            for key in locales::KEYS {
                assert!(locales::lookup(lang, key).is_some(), "missing {key}");
            }
        }
    }

    #[test]
    fn detects_document_kinds_from_extension() {
        assert_eq!(DocumentKind::detect("README.md"), DocumentKind::Markdown);
        assert_eq!(DocumentKind::detect("src/main.rs"), DocumentKind::Code);
        assert_eq!(DocumentKind::detect("photo.webp"), DocumentKind::Image);
        assert_eq!(DocumentKind::detect("spec.pdf"), DocumentKind::Pdf);
        assert_eq!(DocumentKind::detect("archive.bin"), DocumentKind::Binary);
    }
}
