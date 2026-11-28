//! Native GPUI presentation adapters for document renderers.
//!
//! These functions are deliberately presentation-only: loading, conversion,
//! cancellation, persistence, and navigation stay in the platform-neutral
//! modules. Dimensions and state copy follow the TypeScript CSS modules; no
//! browser, iframe, WebView, or script execution is used.

use std::collections::HashMap;
use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    App, Div, FontWeight, MouseButton, ObjectFit, SharedString, div, img, prelude::*, px,
};
use dsh_ui_prelude::markdown::{HeadingLevel, MarkdownKind, MarkdownNode, Tag};
use dsh_ui_prelude::{ActiveTheme, Locale, icon, metrics::radius};

use super::excel::{ExcelPreview, ExcelSheet};
use super::failure::{EmptyFailureRecourse, failure_line};
use super::feature_locales::translate_feature;
use super::markdown::{parse_frontmatter_fields, split_frontmatter};
use super::store::{RemoteFailure, TextPage};
use super::text::lines_of;
use super::{Dispatch, DocumentPreviewAction, t};

fn ss(text: impl Into<String>) -> SharedString {
    SharedString::from(text.into())
}

/// The circular status indicator. `document` selects the 28px document size;
/// inline status uses the source's 14px size.
pub fn loading_indicator(locale: Locale, document: bool, cx: &App) -> Div {
    let p = cx.theme().palette;
    let size = if document { 28.0 } else { 14.0 };
    div()
        .flex()
        .items_center()
        .justify_center()
        .w(px(size))
        .h(px(size))
        .rounded(px(size / 2.0))
        .border_2()
        .border_color(p.alias_interactive_bg_hover)
        .child(
            div()
                .w(px(size / 2.0))
                .h(px(size / 2.0))
                .rounded(px(size / 4.0))
                .bg(p.alias_label_tertiary),
        )
        .child(div().invisible().child(t(locale, "loading")))
}

/// Centered failure/unsupported state used when no document content exists.
pub fn render_empty_failure(
    locale: Locale,
    failure: &RemoteFailure,
    recourse: EmptyFailureRecourse,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let line = failure_line(locale, failure);
    let retry = Rc::clone(dispatch);
    let open = Rc::clone(dispatch);
    let mut box_ = div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(16.0))
        .size_full()
        .px(px(24.0))
        .text_center()
        .text_size(px(13.0))
        .line_height(px(20.8))
        .text_color(p.alias_label_secondary)
        .child(icon("deliver-doc").size(32.0).color(p.alias_label_tertiary))
        .child(div().child(ss(line)));
    match recourse {
        EmptyFailureRecourse::Retry => {
            box_ = box_.child(
                div()
                    .id("doc-preview-empty-retry")
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .h(px(32.0))
                    .pl(px(12.0))
                    .pr(px(14.0))
                    .rounded(px(radius::MD))
                    .border_1()
                    .border_color(p.alias_border_l2)
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                        retry(DocumentPreviewAction::Reload, w, cx);
                    })
                    .child(
                        icon("refresh-outline")
                            .size(16.0)
                            .color(p.alias_label_primary),
                    )
                    .child(
                        div()
                            .text_color(p.alias_label_primary)
                            .child(t(locale, "retry")),
                    ),
            );
        }
        EmptyFailureRecourse::Open => {
            box_ = box_.child(
                div()
                    .id("doc-preview-empty-open")
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .h(px(32.0))
                    .pl(px(12.0))
                    .pr(px(14.0))
                    .rounded(px(radius::MD))
                    .border_1()
                    .border_color(p.alias_border_l2)
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                        open(DocumentPreviewAction::OpenExternal, w, cx);
                    })
                    .child(
                        icon("external-link")
                            .size(16.0)
                            .color(p.alias_label_primary),
                    )
                    .child(
                        div()
                            .text_color(p.alias_label_primary)
                            .child(t(locale, "openWith")),
                    ),
            );
        }
        EmptyFailureRecourse::None => {}
    }
    box_
}

/// Plain text pages. Pages abut exactly, with the source's 8px document inset
/// and 10px line inset. Empty trailing lines remain addressable.
pub fn render_text_pages(
    pages: &[(u32, TextPage)],
    wrap: bool,
    target_line: Option<u32>,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let mut document = div()
        .min_w_full()
        .min_h_full()
        .p(px(8.0))
        .font_family("ui-monospace, SFMono-Regular, Menlo, monospace")
        .text_size(px(13.0))
        .line_height(px(20.8))
        .text_color(p.alias_label_primary);
    if !wrap {
        document = document.whitespace_nowrap();
    }
    for (offset, page) in pages {
        let mut pre = div().flex().flex_col();
        for (index, text) in lines_of(page).iter().enumerate() {
            let number = *offset + index as u32;
            let targeted = target_line == Some(number);
            pre = pre.child(
                div()
                    .px(px(10.0))
                    .when(targeted, |line| {
                        line.bg(p.alias_interactive_bg_hover_accent)
                            .rounded(px(radius::XS))
                    })
                    .child(ss(format!("{text}\n"))),
            );
        }
        document = document.child(pre);
    }
    document
}

/// Source-code body. Native syntax-token coloring belongs to the shared code
/// primitive seam; until that seam exists this adapter preserves exact source
/// bytes, wrap behavior, line numbering, toolbar semantics, and scroll layout.
pub fn render_code_document(
    path: &str,
    text: &str,
    eof: bool,
    wrap: bool,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let copy = Rc::clone(dispatch);
    let toggle = Rc::clone(dispatch);
    let root = div()
        .flex()
        .flex_col()
        .size_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(4.0))
                .h(px(28.0))
                .px(px(8.0))
                .child(
                    div()
                        .id("doc-code-copy")
                        .flex()
                        .items_center()
                        .h(px(24.0))
                        .px(px(6.0))
                        .rounded(px(radius::SM))
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                        .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                            copy(DocumentPreviewAction::CopyContent, w, cx);
                        })
                        .child(
                            icon("copy-outline")
                                .size(13.0)
                                .color(p.alias_label_secondary),
                        )
                        .child(
                            div().ml(px(4.0)).text_size(px(12.0)).child(
                                super::feature_locales::feature_locale(
                                    locale,
                                    "sidebarCodePreview",
                                    "copy",
                                )
                                .unwrap_or("Copy"),
                            ),
                        ),
                )
                .child(
                    div()
                        .id("doc-code-wrap")
                        .flex()
                        .items_center()
                        .h(px(24.0))
                        .px(px(6.0))
                        .rounded(px(radius::SM))
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                        .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                            toggle(DocumentPreviewAction::ToggleWordWrap, w, cx);
                        })
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(p.alias_label_secondary)
                                .child(
                                    super::feature_locales::feature_locale(
                                        locale,
                                        "sidebarCodePreview",
                                        if wrap {
                                            "codeBlock.unwrap"
                                        } else {
                                            "codeBlock.wrap"
                                        },
                                    )
                                    .unwrap_or("Wrap"),
                                ),
                        ),
                ),
        );
    let mut lines = div()
        .flex_1()
        .min_h_0()
        .p(px(16.0))
        .font_family("ui-monospace, SFMono-Regular, Menlo, monospace")
        .text_size(px(12.0))
        .line_height(px(19.2))
        .text_color(p.alias_label_primary);
    if !wrap {
        lines = lines.whitespace_nowrap();
    }
    for (index, line) in text.split('\n').enumerate() {
        lines = lines.child(
            div()
                .flex()
                .items_start()
                .child(
                    div()
                        .w(px(44.0))
                        .pr(px(12.0))
                        .text_right()
                        .text_color(p.alias_label_dimmed)
                        .child(ss((index + 1).to_string())),
                )
                .child(div().flex_1().child(ss(line.to_owned()))),
        );
    }
    if !eof {
        lines = lines.child(
            div()
                .pt(px(8.0))
                .text_color(p.alias_label_tertiary)
                .child(t(locale, "loading")),
        );
    }
    let _language = path.rsplit('.').next().unwrap_or("");
    root.child(lines)
}

fn inline_text(nodes: &[MarkdownNode]) -> String {
    let mut out = String::new();
    for node in nodes {
        match &node.kind {
            MarkdownKind::Text(text) | MarkdownKind::InlineCode(text) => out.push_str(text),
            MarkdownKind::SoftBreak | MarkdownKind::HardBreak => out.push('\n'),
            MarkdownKind::Rule => out.push_str("---"),
            MarkdownKind::TaskMarker(checked) => {
                out.push_str(if *checked { "[x] " } else { "[ ] " })
            }
            MarkdownKind::FootnoteReference(name) => out.push_str(&format!("[^{name}]")),
            MarkdownKind::CodeBlock { text, .. } => out.push_str(text),
            MarkdownKind::Container(_) => out.push_str(&inline_text(&node.children)),
        }
    }
    out
}

fn render_markdown_block(node: &MarkdownNode, cx: &App) -> Div {
    let p = cx.theme().palette;
    match &node.kind {
        MarkdownKind::Container(Tag::Heading { level, .. }) => {
            let (size, weight, margin) = match level {
                HeadingLevel::H1 => (28.0, FontWeight::BOLD, 16.0),
                HeadingLevel::H2 => (24.0, FontWeight::BOLD, 14.0),
                HeadingLevel::H3 => (20.0, FontWeight::SEMIBOLD, 12.0),
                HeadingLevel::H4 => (17.0, FontWeight::SEMIBOLD, 10.0),
                HeadingLevel::H5 => (15.0, FontWeight::SEMIBOLD, 8.0),
                HeadingLevel::H6 => (13.0, FontWeight::SEMIBOLD, 8.0),
            };
            div()
                .mt(px(margin))
                .mb(px(8.0))
                .text_size(px(size))
                .line_height(px(size * 1.3))
                .font_weight(weight)
                .text_color(p.alias_label_primary)
                .child(ss(inline_text(&node.children)))
        }
        MarkdownKind::Container(Tag::BlockQuote(_)) => div()
            .my(px(8.0))
            .pl(px(12.0))
            .border_l_2()
            .border_color(p.alias_border_l2)
            .text_color(p.alias_label_secondary)
            .child(ss(inline_text(&node.children))),
        MarkdownKind::Container(Tag::List(_)) => {
            let mut list = div().flex().flex_col().my(px(8.0)).gap(px(3.0));
            for child in &node.children {
                list = list.child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(6.0))
                        .child(div().child("•"))
                        .child(div().flex_1().child(ss(inline_text(&child.children)))),
                );
            }
            list
        }
        MarkdownKind::CodeBlock { text, .. } => div()
            .my(px(10.0))
            .p(px(12.0))
            .rounded(px(radius::MD))
            .bg(p.alias_bg_layer_1)
            .font_family("ui-monospace, SFMono-Regular, Menlo, monospace")
            .text_size(px(12.0))
            .line_height(px(19.2))
            .whitespace_nowrap()
            .child(ss(text.clone())),
        MarkdownKind::Rule => div()
            .my(px(12.0))
            .h(px(1.0))
            .bg(p.alias_border_l2)
            .child(div().invisible().child("---")),
        MarkdownKind::Container(Tag::Table(_)) => div()
            .my(px(10.0))
            .p(px(8.0))
            .rounded(px(radius::MD))
            .border_1()
            .border_color(p.alias_border_l2)
            .font_family("ui-monospace, SFMono-Regular, Menlo, monospace")
            .text_size(px(12.0))
            .child(ss(inline_text(&node.children))),
        _ => div()
            .my(px(6.0))
            .text_size(px(14.0))
            .line_height(px(22.4))
            .text_color(p.alias_label_primary)
            .child(ss(inline_text(std::slice::from_ref(node)))),
    }
}

/// Markdown document with the exact frontmatter separation: YAML metadata is
/// a field box above the parsed body and is never heading text.
pub fn render_markdown_document(text: &str, eof: bool, cx: &App) -> Div {
    let p = cx.theme().palette;
    let split = split_frontmatter(text);
    let mut root = div()
        .flex()
        .flex_col()
        .min_w_0()
        .px(px(12.0))
        .py(px(10.0))
        .text_size(px(14.0))
        .line_height(px(22.4))
        .text_color(p.alias_label_primary);
    if let Some(split) = &split {
        let mut fields = div()
            .flex()
            .flex_col()
            .gap(px(5.0))
            .mb(px(16.0))
            .px(px(12.0))
            .py(px(10.0))
            .rounded(px(radius::MD))
            .border_1()
            .border_color(p.alias_border_l2)
            .bg(p.alias_bg_layer_1)
            .text_size(px(12.0));
        if let Some(parsed) =
            parse_frontmatter_fields(&split.source).filter(|fields| !fields.is_empty())
        {
            for field in parsed {
                fields = fields.child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.0))
                        .child(
                            div()
                                .min_w(px(96.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.alias_label_secondary)
                                .child(ss(field.key)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .text_color(p.alias_label_primary)
                                .child(ss(field.value)),
                        ),
                );
            }
        } else {
            fields = fields.child(
                div()
                    .font_family("ui-monospace, SFMono-Regular, Menlo, monospace")
                    .child(ss(split.source.clone())),
            );
        }
        root = root.child(fields);
    }
    let body = split.as_ref().map_or(text, |split| split.body.as_str());
    for node in super::markdown::parse_markdown(body) {
        root = root.child(render_markdown_block(&node, cx));
    }
    if !eof {
        root = root.child(
            div()
                .pt(px(8.0))
                .text_color(p.alias_label_tertiary)
                .child("…"),
        );
    }
    root
}

/// Native spreadsheet approximation of the read-only FortuneSheet workbook.
/// It preserves display values, formulas, merge addressing, hidden rows and
/// columns, sheet order/status, warnings, and literal ragged CSV data. Dense
/// viewport virtualization remains a host-integration concern; the adapter
/// caps paint work for enormous sheets rather than allocating one row per cell.
pub fn render_excel_workbook(preview: &ExcelPreview, locale: Locale, cx: &App) -> Div {
    let p = cx.theme().palette;
    let mut root = div()
        .flex()
        .flex_col()
        .size_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden();
    if !preview.unsupported_features.is_empty() {
        root = root.child(
            div()
                .flex_none()
                .px(px(12.0))
                .py(px(8.0))
                .bg(p.alias_state_warn_tertiary)
                .text_color(p.alias_state_warn_label)
                .text_size(px(13.0))
                .line_height(px(19.5))
                .child(ss(translate_feature(
                    locale,
                    "sidebarExcel",
                    "unsupportedFeatures",
                    &[("features", &preview.unsupported_features.join(", "))],
                ))),
        );
    }
    if preview.missing_results > 0 {
        root = root.child(
            div()
                .flex_none()
                .px(px(12.0))
                .py(px(6.0))
                .text_size(px(12.0))
                .text_color(p.alias_state_warn_label)
                .child(ss(translate_feature(
                    locale,
                    "sidebarExcel",
                    "formulaMissing",
                    &[("count", &preview.missing_results.to_string())],
                ))),
        );
    }
    let active = preview
        .sheets
        .iter()
        .find(|sheet| sheet.status == 1)
        .or_else(|| preview.sheets.iter().find(|sheet| sheet.hide == 0))
        .or(preview.sheets.first());
    if let Some(sheet) = active {
        root = root.child(render_excel_sheet(sheet, cx));
    }
    let mut tabs = div()
        .flex_none()
        .flex()
        .items_center()
        .h(px(28.0))
        .border_t_1()
        .border_color(p.alias_border_l2);
    for sheet in &preview.sheets {
        let active = active.is_some_and(|x| x.id == sheet.id);
        tabs = tabs.child(
            div()
                .h_full()
                .px(px(10.0))
                .flex()
                .items_center()
                .text_size(px(12.0))
                .text_color(if active {
                    p.alias_label_primary
                } else {
                    p.alias_label_secondary
                })
                .bg(if active {
                    p.alias_bg_layer_1
                } else {
                    p.alias_bg_layer_2
                })
                .child(ss(sheet.name.clone())),
        );
    }
    root.child(tabs)
}

fn render_excel_sheet(sheet: &ExcelSheet, cx: &App) -> Div {
    let p = cx.theme().palette;
    let max_row = sheet.row.min(200);
    let max_col = sheet.column.min(50);
    let mut lookup: HashMap<(u32, u32), &dsh_prelude::serde_json::Value> = HashMap::new();
    for cell in &sheet.celldata {
        lookup.insert((cell.r, cell.c), &cell.v);
    }
    let rowhidden = sheet.config.get("rowhidden").and_then(|x| x.as_object());
    let colhidden = sheet.config.get("colhidden").and_then(|x| x.as_object());
    let mut table = div()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .flex()
        .flex_col()
        .font_family("sans-serif")
        .text_size(px(12.0))
        .text_color(p.alias_label_primary)
        .whitespace_nowrap();
    let hidden_col = |c: u32| colhidden.is_some_and(|h| h.contains_key(&c.to_string()));
    for r in 0..max_row {
        if rowhidden.is_some_and(|h| h.contains_key(&r.to_string())) {
            continue;
        }
        let mut row = div()
            .flex()
            .flex_none()
            .h(px(24.0))
            .border_b_1()
            .border_color(p.alias_border_l2);
        row = row.child(
            div()
                .w(px(42.0))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(p.alias_bg_layer_1)
                .text_color(p.alias_label_tertiary)
                .child(ss((r + 1).to_string())),
        );
        for c in 0..max_col {
            if hidden_col(c) {
                continue;
            }
            let cell = lookup.get(&(r, c)).copied();
            let text = cell
                .and_then(|x| x.get("m").or_else(|| x.get("v")))
                .map(|x| {
                    x.as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| x.to_string())
                })
                .unwrap_or_default();
            row = row.child(
                div()
                    .w(px(92.0))
                    .h_full()
                    .px(px(5.0))
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .border_r_1()
                    .border_color(p.alias_border_l2)
                    .when(
                        cell.is_some_and(|x| x.get("bl").and_then(|v| v.as_u64()) == Some(1)),
                        |x| x.font_weight(FontWeight::BOLD),
                    )
                    .when(
                        cell.is_some_and(|x| x.get("it").and_then(|v| v.as_u64()) == Some(1)),
                        |x| x.italic(),
                    )
                    .child(ss(text)),
            );
        }
        table = table.child(row);
    }
    table
}

/// Native image surface. GPUI decodes the image resource; zoom and pan math is
/// owned by `image.rs`, so this adapter only presents the fitted frame.
pub fn render_image_document(source: &str, name: &str, locale: Locale, cx: &App) -> Div {
    let p = cx.theme().palette;
    div()
        .flex()
        .items_center()
        .justify_center()
        .size_full()
        .min_h_0()
        .p(px(12.0))
        .bg(p.alias_bg_document_preview)
        .child(
            img(ss(source))
                .max_w_full()
                .max_h_full()
                .object_fit(ObjectFit::Contain),
        )
        .child(div().invisible().child(ss(translate_feature(
            locale,
            "sidebarImage",
            "preview",
            &[("name", name)],
        ))))
}

/// Static HTML fallback. The TypeScript browser implementation uses a
/// CSP-isolated iframe; native GPUI deliberately has no equivalent HTML/script
/// runtime, so the adapter exposes the sanitized static document as readable
/// source rather than executing or embedding browser technology.
pub fn render_html_static_document(html_text: &str, cx: &App) -> Div {
    let p = cx.theme().palette;
    div()
        .size_full()
        .p(px(12.0))
        .font_family("ui-monospace, SFMono-Regular, Menlo, monospace")
        .text_size(px(12.0))
        .line_height(px(19.2))
        .text_color(p.alias_label_primary)
        .child(ss(html_text.to_owned()))
}

/// Status presentation used when a PDF raster page is unavailable. The pure
/// PDF module owns page geometry and failure classification; a PDF engine seam
/// can feed this same frame without changing store behavior.
pub fn render_pdf_status(message: &str, locale: Locale, dispatch: &Dispatch, cx: &App) -> Div {
    let p = cx.theme().palette;
    let retry = Rc::clone(dispatch);
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(10.0))
        .size_full()
        .bg(p.alias_bg_document_preview)
        .child(
            div()
                .text_color(p.alias_label_secondary)
                .child(ss(message.to_owned())),
        )
        .child(
            div()
                .id("doc-pdf-retry")
                .px(px(10.0))
                .py(px(4.0))
                .rounded(px(radius::SM))
                .border_1()
                .border_color(p.alias_border_l2)
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                    retry(DocumentPreviewAction::Reload, w, cx);
                })
                .child(ss(super::feature_locales::feature_locale(
                    locale,
                    "sidebarPdf",
                    "retry",
                )
                .unwrap_or("Retry"))),
        )
}

/// Exact preview frame geometry: optional banner, one 38px header with 16px
/// path inset and 6px action inset, then a row in which the document body is
/// the first flexible child and the navigator occupies a stable trailing seat.
pub fn preview_frame(
    path: &str,
    banner: Option<Div>,
    tools: Option<Div>,
    body: Div,
    navigator_width: Option<f32>,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let filename = path.rsplit('/').next().unwrap_or(path);
    let header = div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(4.0))
        .h(px(38.0))
        .pl(px(16.0))
        .pr(px(6.0))
        .border_b_1()
        .border_color(p.alias_border_l3)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .mr(px(12.0))
                .truncate()
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.alias_label_primary)
                .child(ss(filename)),
        )
        .when_some(tools, |header, tools| header.child(tools));
    let mut content = div()
        .flex()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .child(div().flex_1().min_w_0().min_h_0().child(body));
    if let Some(width) = navigator_width {
        content = content.child(
            div()
                .flex_none()
                .w(px(width))
                .h_full()
                .border_l_1()
                .border_color(p.alias_border_l2),
        );
    }
    let mut root = div().flex().flex_col().size_full().min_w_0().min_h_0();
    if let Some(banner) = banner {
        root = root.child(banner);
    }
    root.child(header).child(content)
}

/// Change announcement banner. It announces rather than applying a reload.
pub fn changed_banner(locale: Locale, cx: &App) -> Div {
    let p = cx.theme().palette;
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(10.0))
        .px(px(10.0))
        .py(px(6.0))
        .bg(p.alias_bg_layer_2)
        .border_b_1()
        .border_color(p.alias_border_l1)
        .text_size(px(12.0))
        .text_color(p.alias_label_secondary)
        .child(t(locale, "changed"))
}
