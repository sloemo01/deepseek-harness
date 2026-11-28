//! Native GPUI Right-Sidebar Document & File Preview (`sidebarDocumentPreview`).
//!
//! Mirrors `packages/client/ui-sidebar-documentpreview/src/client`:
//! - Preview kind detection (Markdown, Code, PlainText, Image, Pdf, Html, Binary).
//! - View modes (Rendered vs Raw Source, Word Wrap toggle, Line Numbers toggle).
//! - Loading, Error, TooLarge, and Binary fallback states.
//! - GPUI view: `render_document_preview`.

pub mod archive;
pub mod document;
pub mod documents;
pub mod excel;
pub mod face;
pub mod failure;
pub mod feature_locales;
pub mod html;
pub mod image;
pub mod locales;
pub mod markdown;
pub mod model;
pub mod office;
pub mod orchestration;
pub mod pdf;
pub mod registry;
pub mod renderers;
pub mod resource_group;

pub mod retention;
pub mod store;
pub mod text;
pub mod view;
pub mod views;
pub mod xlsx;
pub mod zoom;

use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    App, Div, MouseButton, ScrollHandle, SharedString, Window, div, prelude::*, px,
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

    let body = match &state.content {
        DocumentContent::Loading => views::loading_indicator(locale, true, cx),
        DocumentContent::Error(err) => div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .size_full()
            .gap(px(8.0))
            .child(views::loading_indicator(locale, false, cx))
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(p.alias_interactive_bg_hover_danger)
                    .child(SharedString::from(err.clone())),
            ),
        DocumentContent::Binary { size_bytes, mime } => div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .size_full()
            .gap(px(8.0))
            .child(icon("deliver-doc").size(32.0).color(p.alias_label_tertiary))
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(p.alias_label_secondary)
                    .child(SharedString::from(format!("{mime} ({size_bytes} B)"))),
            ),
        DocumentContent::TooLarge {
            size_bytes,
            limit_bytes,
        } => div()
            .flex()
            .items_center()
            .justify_center()
            .size_full()
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(p.alias_label_secondary)
                    .child(SharedString::from(format!(
                        "{size_bytes} B > {limit_bytes} B"
                    ))),
            ),
        DocumentContent::Text(text) => match state.kind {
            DocumentKind::Markdown if !state.show_source => {
                views::render_markdown_document(text, true, cx)
            }
            DocumentKind::Code if !state.show_source => views::render_code_document(
                &state.path,
                text,
                true,
                state.word_wrap,
                locale,
                dispatch,
                cx,
            ),
            DocumentKind::Html if !state.show_source => {
                views::render_html_static_document(text, cx)
            }
            DocumentKind::Image => views::render_image_document(&state.path, filename, locale, cx),
            DocumentKind::Pdf => views::render_pdf_status(
                "PDF rendering requires the document engine",
                locale,
                dispatch,
                cx,
            ),
            _ => div().size_full().child(views::render_text_pages(
                &[(
                    1,
                    crate::units::u164a::store::TextPage {
                        text: text.clone(),
                        lines: text.split('\n').count() as u32,
                    },
                )],
                state.word_wrap,
                None,
                cx,
            )),
        },
    };

    let banner = if state.dirty {
        Some(views::changed_banner(locale, cx))
    } else {
        None
    };
    views::preview_frame(&state.path, banner, Some(actions), body, None, cx)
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
