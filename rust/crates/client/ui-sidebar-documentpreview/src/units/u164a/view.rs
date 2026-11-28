//! Native GPUI document-preview bodies and toolbar behavior.

use dsh_ui_prelude::gpui::{
    self, AnyElement, App, Context, Div, EventEmitter, FocusHandle, Focusable, FontWeight, Hsla,
    Image, ImageFormat, KeyDownEvent, ObjectFit, ParentElement, Render, ScrollHandle, SharedString,
    Styled, Window, div, img, prelude::*, px,
};
use dsh_ui_prelude::markdown::{MarkdownKind, MarkdownNode, parse};
use dsh_ui_prelude::{ActiveTheme, Locale};
use std::sync::Arc;

use crate::units::u164a::documents::{
    DOCUMENT_ZOOM_STEP, DelimitedFormat, ExcelPreview, HtmlDocument, PdfProbe, basic_html_document,
    clamp_document_zoom, convert_delimited, decode_text, frontmatter_fields, loaded_pages,
    probe_pdf, split_frontmatter,
};
use crate::units::u164a::failure::{EmptyFailureRecourse, empty_failure_recourse, failure_key};
use crate::units::u164a::locales::{
    CODE_NS, DocumentCopy, EXCEL_NS, HTML_NS, IMAGE_NS, MARKDOWN_NS, OFFICE_NS, PDF_NS, ROOT_NS,
};
use crate::units::u164a::model::{ExcelLimits, TabId};
use crate::units::u164a::office::OfficeView;
use crate::units::u164a::registry::{DocumentLoadMode, DocumentPreviewDefinition};
use crate::units::u164a::store::{RemoteFailure, TextTabState};
use crate::units::u164a::zoom::ZoomPreference;

#[derive(Clone, Debug, PartialEq)]
pub enum DocumentPreviewEvent {
    SelectRenderer(String),
    Reload,
    ToggleWrap,
    ToggleAutoRefresh,
    OpenExternally,
    Copy,
    ZoomIn,
    ZoomOut,
    FitWidth,
    ZoomFixed(f32),
    SelectSheet(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub enum DocumentData {
    None,
    Text,
    Markdown {
        source: String,
        path: String,
    },
    Code {
        source: String,
        language: String,
    },
    Image {
        bytes: Arc<Vec<u8>>,
        mime: String,
        name: String,
    },
    Excel(ExcelPreview),
    Html(HtmlDocument),
    Pdf {
        probe: PdfProbe,
        bytes: Arc<Vec<u8>>,
    },
    Office {
        view: Option<OfficeView>,
    },
    Unsupported,
}

impl Default for DocumentData {
    fn default() -> Self {
        Self::None
    }
}

#[derive(Clone, Debug, Default)]
pub struct DocumentPreviewSnapshot {
    pub tab_id: TabId,
    pub path: String,
    pub implementations: Vec<DocumentPreviewDefinition>,
    pub active_implementation: Option<DocumentPreviewDefinition>,
    pub tab: Option<TextTabState>,
    pub zoom: ZoomPreference,
    pub data: DocumentData,
    pub title: String,
    pub active_failure: Option<RemoteFailure>,
    pub selected_sheet: usize,
}

/// Interpret bytes into renderer-owned presentation data. Office conversion is
/// deliberately external because its renderer process is Host-owned.
pub fn derive_document_data(
    implementation: &DocumentPreviewDefinition,
    path: &str,
    content: Option<&crate::units::u164a::face::DocumentContent>,
    excel_limits: ExcelLimits,
    office_view: Option<OfficeView>,
) -> DocumentData {
    use crate::units::u164a::face::DocumentContent;
    let text = match content {
        Some(DocumentContent::Text { text, .. }) => Some(text.as_str()),
        _ => None,
    };
    let bytes = match content {
        Some(DocumentContent::Bytes { data }) => Some(data.as_ref().as_slice()),
        _ => None,
    };
    let implementation_key = implementation
        .id
        .rsplit('/')
        .next()
        .unwrap_or(implementation.id.as_str());
    match implementation_key {
        "markdown" => text
            .map(|source| DocumentData::Markdown {
                source: source.to_owned(),
                path: path.to_owned(),
            })
            .unwrap_or(DocumentData::None),
        "code" => text
            .map(|source| {
                let language = path.rsplit('.').next().unwrap_or("text").to_owned();
                DocumentData::Code {
                    source: source.to_owned(),
                    language,
                }
            })
            .unwrap_or(DocumentData::None),
        "excel" => bytes
            .map(|bytes| {
                let lower = path.to_lowercase();
                if lower.ends_with(".xls") || lower.ends_with(".xlsx") {
                    // OLE/XLSX container parsing is intentionally never approximated
                    // as delimited text; integration supplies the native workbook
                    // parser or conversion product rather than displaying garbage.
                    DocumentData::Unsupported
                } else {
                    let format = if lower.ends_with(".tsv") {
                        DelimitedFormat::Tsv
                    } else {
                        DelimitedFormat::Csv
                    };
                    convert_delimited(bytes, format, excel_limits)
                        .map(DocumentData::Excel)
                        .unwrap_or(DocumentData::Unsupported)
                }
            })
            .unwrap_or(DocumentData::None),
        "html" => bytes
            .and_then(|bytes| decode_text(bytes).ok())
            .map(|source| DocumentData::Html(basic_html_document(&source)))
            .unwrap_or(DocumentData::None),
        "image" => bytes
            .map(|bytes| DocumentData::Image {
                bytes: Arc::new(bytes.to_vec()),
                mime: if path.to_lowercase().ends_with(".svg") {
                    "image/svg+xml"
                } else if path.to_lowercase().ends_with(".jpg")
                    || path.to_lowercase().ends_with(".jpeg")
                {
                    "image/jpeg"
                } else if path.to_lowercase().ends_with(".webp") {
                    "image/webp"
                } else if path.to_lowercase().ends_with(".gif") {
                    "image/gif"
                } else if path.to_lowercase().ends_with(".bmp") {
                    "image/bmp"
                } else {
                    "image/png"
                }
                .into(),
                name: path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned(),
            })
            .unwrap_or(DocumentData::None),
        "pdf" => bytes
            .map(|bytes| DocumentData::Pdf {
                probe: probe_pdf(bytes),
                bytes: Arc::new(bytes.to_vec()),
            })
            .unwrap_or(DocumentData::None),
        "office" => DocumentData::Office { view: office_view },
        "text" => DocumentData::Text,
        _ => DocumentData::Unsupported,
    }
}

pub struct DocumentPreview {
    focus_handle: FocusHandle,
    locale: Locale,
    snapshot: DocumentPreviewSnapshot,
    scroll: ScrollHandle,
    copy_notice: bool,
}

impl EventEmitter<DocumentPreviewEvent> for DocumentPreview {}
impl Focusable for DocumentPreview {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl DocumentPreview {
    pub fn new(locale: Locale, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            locale,
            snapshot: DocumentPreviewSnapshot::default(),
            scroll: ScrollHandle::new(),
            copy_notice: false,
        }
    }

    pub fn update_snapshot(&mut self, snapshot: DocumentPreviewSnapshot, cx: &mut Context<Self>) {
        // Scroll is reader view state, so an external refresh does not reset it.
        // A new tab or file intentionally starts at the top.
        if snapshot.tab_id != self.snapshot.tab_id || snapshot.path != self.snapshot.path {
            self.scroll.set_offset(gpui_zero());
        }
        self.copy_notice = false;
        self.snapshot = snapshot;
        cx.notify();
    }

    pub fn snapshot(&self) -> &DocumentPreviewSnapshot {
        &self.snapshot
    }

    fn copy(&self, namespace: &'static str) -> DocumentCopy {
        DocumentCopy::new(namespace, self.locale)
    }

    fn emit(event: DocumentPreviewEvent, cx: &mut Context<Self>) {
        cx.emit(event);
    }

    fn toolbar_button(
        &self,
        id: &'static str,
        label: SharedString,
        active: bool,
        disabled: bool,
        cx: &mut Context<Self>,
        event: DocumentPreviewEvent,
    ) -> dsh_ui_prelude::gpui::Stateful<Div> {
        let p = &cx.theme().palette;
        let bg = if active {
            p.alias_interactive_bg_active
        } else {
            gpui::transparent_black().into()
        };
        let fg = if disabled {
            p.alias_label_dimmed
        } else if active {
            p.alias_label_primary
        } else {
            p.alias_label_secondary
        };
        div()
            .id(id)
            .h(px(28.0))
            .px(px(9.0))
            .rounded(px(6.0))
            .bg(bg)
            .text_size(px(12.0))
            .text_color(fg)
            .flex()
            .items_center()
            .when(!disabled, |s| {
                s.cursor_pointer()
                    .on_click(cx.listener(move |_this, _, _, cx| Self::emit(event.clone(), cx)))
            })
            .child(label)
    }

    fn empty_state(&self, cx: &mut Context<Self>) -> AnyElement {
        let root = self.copy(ROOT_NS);
        let Some(tab) = &self.snapshot.tab else {
            return div()
                .flex_1()
                .items_center()
                .justify_center()
                .child(root.t("unsupportedFile"))
                .into_any_element();
        };
        let failure = self
            .snapshot
            .active_failure
            .clone()
            .or_else(|| tab.failure.clone());
        if let Some(failure) = failure {
            let key = failure_key(&failure);
            let text = if key == "error.unavailable" {
                root.t_with(key, &[("message", failure.message.as_str())])
            } else if key == "error.tooLarge" {
                let limit = failure
                    .details
                    .get("limit")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0)
                    .to_string();
                root.t_with(key, &[("limit", limit.as_str())])
            } else {
                root.t(key)
            };
            let recourse = empty_failure_recourse(&failure);
            let retry = recourse == EmptyFailureRecourse::Retry;
            let open = recourse == EmptyFailureRecourse::Open;
            return div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(10.0))
                .child(
                    div()
                        .text_color(cx.theme().palette.alias_label_secondary)
                        .child(text),
                )
                .when(retry, |s| {
                    s.child(self.toolbar_button(
                        "document-retry",
                        root.t("retry"),
                        false,
                        false,
                        cx,
                        DocumentPreviewEvent::Reload,
                    ))
                })
                .when(open, |s| {
                    s.child(self.toolbar_button(
                        "document-open",
                        root.t("openWith"),
                        false,
                        false,
                        cx,
                        DocumentPreviewEvent::OpenExternally,
                    ))
                })
                .into_any_element();
        }
        if tab.loading {
            return div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(cx.theme().palette.alias_label_tertiary)
                .child(root.t("loading"))
                .into_any_element();
        }
        div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .text_color(cx.theme().palette.alias_label_tertiary)
            .child(
                root.t(if matches!(self.snapshot.data, DocumentData::Unsupported) {
                    "unsupportedFile"
                } else {
                    "loading"
                }),
            )
            .into_any_element()
    }

    fn lines_element(
        &self,
        rows: Vec<(usize, String)>,
        source_lines: bool,
        wrap: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let p = &cx.theme().palette;
        let mut body = div()
            .flex()
            .flex_col()
            .min_w_full()
            .py(px(8.0))
            .pb(px(24.0));
        for (line_number, line) in rows {
            let mut row = div()
                .flex()
                .min_w_full()
                .min_h(px(20.0))
                .font_family("monospace")
                .text_size(px(12.0))
                .line_height(px(20.0));
            if source_lines {
                row = row.child(
                    div()
                        .w(px(52.0))
                        .pr(px(12.0))
                        .text_right()
                        .text_color(p.alias_label_dimmed)
                        .child(line_number.to_string()),
                );
            }
            row = row.child(
                div()
                    .when(!wrap, |s| s.whitespace_nowrap())
                    .text_color(p.alias_label_primary)
                    .child(if line.is_empty() {
                        " ".into()
                    } else {
                        SharedString::from(line)
                    }),
            );
            body = body.child(row);
        }
        div()
            .flex_1()
            .overflow_hidden()
            .child(
                div()
                    .id("document-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(body),
            )
            .into_any_element()
    }

    fn text_body(&self, source_lines: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some(tab) = &self.snapshot.tab else {
            return self.empty_state(cx);
        };
        let pages = loaded_pages(&tab.pages);
        if pages.is_empty() {
            return self.empty_state(cx);
        }
        let wrap = tab.wrap;
        let mut rows = Vec::new();
        for page in pages {
            let lines = if page.lines == 0 {
                vec![]
            } else {
                page.text.split('\n').collect::<Vec<_>>()
            };
            for (index, line) in lines.iter().enumerate() {
                rows.push((page.offset + index, (*line).to_owned()));
            }
        }
        self.lines_element(rows, source_lines, wrap, cx)
    }

    fn markdown_text(nodes: &[MarkdownNode]) -> String {
        let mut out = String::new();
        fn walk(node: &MarkdownNode, out: &mut String) {
            match &node.kind {
                MarkdownKind::Text(text) => out.push_str(text),
                MarkdownKind::InlineCode(code) => {
                    out.push('`');
                    out.push_str(code);
                    out.push('`');
                }
                MarkdownKind::CodeBlock { text, .. } => {
                    out.push_str(text);
                    out.push('\n');
                }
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
        for node in nodes {
            walk(node, &mut out);
            out.push('\n');
        }
        out
    }

    fn markdown_body(&self, source: &str, path: &str, cx: &Context<Self>) -> AnyElement {
        let p = &cx.theme().palette;
        let mut column = div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(880.0))
            .mx_auto()
            .px(px(24.0))
            .py(px(16.0))
            .gap(px(8.0));
        if let Some((yaml, body_source)) = split_frontmatter(source) {
            let fields = frontmatter_fields(&yaml);
            if !fields.is_empty() {
                let mut fm = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .rounded(px(8.0))
                    .bg(p.alias_bg_layer_2)
                    .p(px(12.0))
                    .gap(px(4.0));
                for (key, value) in fields {
                    fm = fm.child(
                        div()
                            .flex()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .w(px(120.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(key),
                            )
                            .child(div().text_color(p.alias_label_secondary).child(value)),
                    );
                }
                column = column.child(fm);
            }
            column = column.child(markdown_nodes_element(
                parse(body_source),
                p.alias_label_primary.into(),
                p.alias_label_secondary.into(),
            ));
        } else {
            column = column.child(markdown_nodes_element(
                parse(source),
                p.alias_label_primary.into(),
                p.alias_label_secondary.into(),
            ));
        }
        let markdown_copy = self.copy(MARKDOWN_NS);
        div()
            .flex_1()
            .overflow_hidden()
            .child(
                div()
                    .id("document-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(
                        column.child(
                            div()
                                .h(px(2.0))
                                .child(markdown_copy.t_with("path", &[("path", path)]))
                                .invisible(),
                        ),
                    ),
            )
            .into_any_element()
    }

    /// Keyboard scrolling and fixed zoom shortcuts. Text/page scrolling uses the
    /// same 40px line and viewport-minus-40px page increments as the shell's
    /// document surfaces; zoom keys are primary-modifier document controls.
    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        let primary = modifiers.platform || modifiers.control;
        if primary
            && matches!(key, "+" | "=" | "-" | "0")
            && matches!(
                self.snapshot.data,
                DocumentData::Image { .. } | DocumentData::Pdf { .. }
            )
        {
            let current = match self.snapshot.zoom {
                ZoomPreference::FitWidth => 1.0,
                ZoomPreference::Fixed { scale } => scale,
            };
            match key {
                "+" | "=" => cx.emit(DocumentPreviewEvent::ZoomFixed(clamp_document_zoom(
                    current + DOCUMENT_ZOOM_STEP,
                ))),
                "-" => cx.emit(DocumentPreviewEvent::ZoomFixed(clamp_document_zoom(
                    current - DOCUMENT_ZOOM_STEP,
                ))),
                "0" => cx.emit(DocumentPreviewEvent::FitWidth),
                _ => {}
            }
            window.prevent_default();
            return;
        }
        if !matches!(key, "up" | "down" | "pageup" | "pagedown" | "home" | "end") {
            return;
        }
        let mut offset = self.scroll.offset();
        let page = (self.scroll.bounds().size.height - px(40.0)).max(px(0.0));
        let bottom = -self.scroll.max_offset().height;
        offset.y = match key {
            "up" => offset.y + px(40.0),
            "down" => offset.y - px(40.0),
            "pageup" => offset.y + page,
            "pagedown" => offset.y - page,
            "home" => px(0.0),
            "end" => bottom,
            _ => unreachable!(),
        }
        .clamp(bottom, px(0.0));
        self.scroll.set_offset(offset);
        cx.notify();
        window.prevent_default();
    }

    fn image_body(
        &self,
        bytes: &Arc<Vec<u8>>,
        mime: &str,
        name: &str,
        _cx: &Context<Self>,
    ) -> AnyElement {
        let copy = self.copy(IMAGE_NS);
        let zoom = self.snapshot.zoom;
        let scale = match zoom {
            ZoomPreference::FitWidth => 1.0,
            ZoomPreference::Fixed { scale } => scale,
        };
        let fallback = copy.t_with("failed", &[("name", name)]);
        let format = ImageFormat::from_mime_type(mime).unwrap_or(ImageFormat::Png);
        let image = Arc::new(Image::from_bytes(format, bytes.as_ref().clone()));
        let fit = matches!(zoom, ZoomPreference::FitWidth);
        let content = div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .min_w_full()
            .min_h_full()
            .p(px(16.0))
            .gap(px(8.0))
            .child(
                img(image)
                    .object_fit(if fit {
                        ObjectFit::Contain
                    } else {
                        ObjectFit::None
                    })
                    .when(fit, |s| s.max_w_full().max_h_full())
                    .with_fallback(move || div().child(fallback.clone()).into_any_element()),
            )
            .child(div().invisible().h(px(1.0)).child(format!("{scale}")));
        div()
            .flex_1()
            .overflow_hidden()
            .child(
                div()
                    .id("document-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(content),
            )
            .into_any_element()
    }

    fn excel_body(&self, preview: &ExcelPreview, cx: &mut Context<Self>) -> AnyElement {
        let copy = self.copy(EXCEL_NS);
        let p = &cx.theme().palette;
        if preview.sheets.is_empty() {
            return div()
                .flex_1()
                .items_center()
                .justify_center()
                .child(copy.t("empty"))
                .into_any_element();
        }
        let index = self.snapshot.selected_sheet.min(preview.sheets.len() - 1);
        let sheet = &preview.sheets[index];
        let max_cols = sheet.columns.min(80);
        let max_rows = sheet.rows.min(500);
        let mut table = div().flex().flex_col().min_w_full();
        for r in 0..max_rows {
            let mut row = div()
                .flex()
                .min_h(px(28.0))
                .border_b_1()
                .border_color(p.alias_border_l3);
            row = row.child(
                div()
                    .w(px(44.0))
                    .px(px(6.0))
                    .text_right()
                    .text_color(p.alias_label_dimmed)
                    .child((r + 1).to_string()),
            );
            for c in 0..max_cols {
                let value = sheet
                    .cells
                    .get(&(r, c))
                    .map(|cell| cell.value.clone())
                    .unwrap_or_default();
                row = row.child(
                    div()
                        .w(px(120.0))
                        .px(px(8.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .border_l_1()
                        .border_color(p.alias_border_l3)
                        .child(if value.is_empty() {
                            " ".into()
                        } else {
                            SharedString::from(value)
                        }),
                );
            }
            table = table.child(row);
        }
        let mut tabs = div()
            .h(px(34.0))
            .flex()
            .items_center()
            .gap(px(2.0))
            .px(px(8.0))
            .border_t_1()
            .border_color(p.alias_border_l3)
            .bg(p.alias_bg_layer_2);
        for (i, sheet) in preview.sheets.iter().enumerate() {
            tabs = tabs.child(self.toolbar_button(
                "document-sheet",
                SharedString::from(sheet.name.clone()),
                i == index,
                false,
                cx,
                DocumentPreviewEvent::SelectSheet(i),
            ));
        }
        div()
            .flex_1()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .id("document-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(table),
            )
            .child(tabs)
            .into_any_element()
    }

    fn html_body(&self, document: &HtmlDocument, cx: &Context<Self>) -> AnyElement {
        let copy = self.copy(HTML_NS);
        let p = &cx.theme().palette;
        let mut body = div()
            .flex()
            .flex_col()
            .max_w(px(820.0))
            .mx_auto()
            .p(px(24.0))
            .gap(px(14.0));
        if let Some(title) = &document.title {
            body = body.child(
                div()
                    .text_size(px(24.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title.clone()),
            );
        }
        if document.text.is_empty() {
            body = body.child(copy.t("empty"));
        } else {
            body = body.child(
                div()
                    .line_height(px(24.0))
                    .text_color(p.alias_label_primary)
                    .child(document.text.clone()),
            );
        }
        if !document.links.is_empty() {
            body = body.child(div().mt(px(8.0)).flex().flex_col().gap(px(4.0)).children(
                document.links.iter().map(|(href, _)| {
                    div()
                        .text_color(p.alias_link)
                        .child(href.clone())
                        .into_any_element()
                }),
            ));
        }
        div()
            .id("document-scroll")
            .flex_1()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(body)
            .into_any_element()
    }

    fn pdf_body(&self, probe: &PdfProbe, cx: &Context<Self>) -> AnyElement {
        let copy = self.copy(PDF_NS);
        let p = &cx.theme().palette;
        let mut body = div()
            .flex()
            .flex_col()
            .items_center()
            .p(px(24.0))
            .gap(px(8.0));
        if probe.encrypted {
            body = body.child(copy.t("password"));
        } else if probe.pages == 0 {
            body = body.child(copy.t("failed"));
        } else {
            body = body.child(
                div()
                    .text_size(px(18.0))
                    .font_weight(FontWeight::MEDIUM)
                    .child(
                        probe
                            .title
                            .clone()
                            .unwrap_or_else(|| self.snapshot.title.clone()),
                    ),
            );
            let page = probe.pages.max(1).to_string();
            body = body.child(copy.t_with("pageImage", &[("page", page.as_str())]));
            if !probe.text_spans.is_empty() {
                body = body.child(
                    div()
                        .w_full()
                        .max_w(px(700.0))
                        .rounded(px(6.0))
                        .bg(p.alias_bg_layer_2)
                        .p(px(16.0))
                        .line_height(px(22.0))
                        .child(probe.text_spans.join(" ")),
                );
            }
        }
        div()
            .id("document-scroll")
            .flex_1()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(body)
            .into_any_element()
    }

    fn office_body(&self, view: Option<&OfficeView>, cx: &Context<Self>) -> AnyElement {
        let copy = self.copy(OFFICE_NS);
        let content = match view {
            Some(OfficeView {
                failure: Some(failure),
                ..
            }) => failure.message.clone().into(),
            Some(OfficeView {
                file: Some(file), ..
            }) => {
                let probe = probe_pdf(&file.file.data);
                if probe.pages > 0 {
                    let page = probe.pages.to_string();
                    copy.t_with("pageImage", &[("page", page.as_str())])
                } else {
                    copy.t("failed")
                }
            }
            _ => copy.t("loading"),
        };
        div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .text_color(cx.theme().palette.alias_label_secondary)
            .child(content)
            .into_any_element()
    }
}

fn gpui_zero() -> dsh_ui_prelude::gpui::Point<dsh_ui_prelude::gpui::Pixels> {
    dsh_ui_prelude::gpui::point(dsh_ui_prelude::gpui::px(0.0), dsh_ui_prelude::gpui::px(0.0))
}

fn markdown_nodes_element(nodes: Vec<MarkdownNode>, primary: Hsla, secondary: Hsla) -> AnyElement {
    let mut out = div().flex().flex_col().gap(px(8.0));
    for node in nodes {
        match &node.kind {
            MarkdownKind::Container(dsh_ui_prelude::markdown::Tag::Heading { level, .. }) => {
                let size = match level {
                    dsh_ui_prelude::markdown::HeadingLevel::H1 => 28.0,
                    dsh_ui_prelude::markdown::HeadingLevel::H2 => 22.0,
                    dsh_ui_prelude::markdown::HeadingLevel::H3 => 18.0,
                    _ => 16.0,
                };
                out = out.child(
                    div()
                        .text_size(px(size))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(primary)
                        .child(DocumentPreview::markdown_text(&node.children)),
                );
            }
            MarkdownKind::CodeBlock { .. } => {
                let text = DocumentPreview::markdown_text(std::slice::from_ref(&node));
                out = out.child(
                    div()
                        .w_full()
                        .rounded(px(6.0))
                        .bg(secondary)
                        .p(px(12.0))
                        .font_family("monospace")
                        .text_size(px(12.0))
                        .child(text),
                );
            }
            MarkdownKind::Container(dsh_ui_prelude::markdown::Tag::BlockQuote(_)) => {
                out = out.child(
                    div()
                        .border_l_2()
                        .border_color(secondary)
                        .pl(px(12.0))
                        .text_color(secondary)
                        .child(DocumentPreview::markdown_text(&node.children)),
                );
            }
            MarkdownKind::Rule => {
                out = out.child(div().h(px(1.0)).bg(secondary));
            }
            _ => {
                let text = DocumentPreview::markdown_text(&node.children);
                if !text.trim().is_empty() {
                    out = out.child(div().line_height(px(24.0)).text_color(primary).child(text));
                }
            }
        }
    }
    out.into_any_element()
}

impl Render for DocumentPreview {
    fn render(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl dsh_ui_prelude::gpui::IntoElement {
        let root_copy = self.copy(ROOT_NS);
        let p = cx.theme().palette;
        let active_id = self
            .snapshot
            .active_implementation
            .as_ref()
            .map(|implementation| implementation.id.clone());
        let active_impl = self.snapshot.active_implementation.clone();
        let mut toolbar = div()
            .h(px(42.0))
            .flex()
            .items_center()
            .gap(px(4.0))
            .px(px(8.0))
            .border_b_1()
            .border_color(p.alias_border_l3)
            .bg(p.alias_bg_layer_1);
        if !self.snapshot.path.is_empty() {
            toolbar = toolbar.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(13.0))
                    .text_color(p.alias_label_secondary)
                    .child(self.snapshot.path.clone()),
            );
        }
        if self.snapshot.implementations.len() > 1 {
            for implementation in self.snapshot.implementations.clone() {
                let id = implementation.id.clone();
                let implementation_key = id.rsplit('/').next().unwrap_or(id.as_str());
                let label = match implementation_key {
                    "markdown" => self.copy(MARKDOWN_NS).t("title"),
                    "code" => self.copy(CODE_NS).t("title"),
                    "excel" => self.copy(EXCEL_NS).t("title"),
                    "image" => self.copy(IMAGE_NS).t("title"),
                    "pdf" => self.copy(PDF_NS).t("title"),
                    "office" => self.copy(OFFICE_NS).t("title"),
                    "html" => self.copy(HTML_NS).t("title"),
                    "text" => root_copy.t("viewer.text"),
                    _ => SharedString::from(implementation.title.clone()),
                };
                toolbar = toolbar.child(self.toolbar_button(
                    "document-renderer",
                    label,
                    active_id.as_deref() == Some(id.as_str()),
                    false,
                    cx,
                    DocumentPreviewEvent::SelectRenderer(id),
                ));
            }
        }
        toolbar = toolbar.child(div().flex_1());
        let tab = self.snapshot.tab.clone().unwrap_or_default();
        let wrap_capable = active_impl.as_ref().is_some_and(|implementation| {
            implementation.loading == DocumentLoadMode::TextPages && implementation.wrap
        });
        if wrap_capable {
            toolbar = toolbar.child(self.toolbar_button(
                "document-wrap",
                root_copy.t(if tab.wrap {
                    "wrap.disable"
                } else {
                    "wrap.enable"
                }),
                tab.wrap,
                false,
                cx,
                DocumentPreviewEvent::ToggleWrap,
            ));
        }
        let zoomable = matches!(
            self.snapshot.data,
            DocumentData::Image { .. } | DocumentData::Pdf { .. }
        );
        if zoomable {
            let zoom_copy = if matches!(self.snapshot.data, DocumentData::Image { .. }) {
                self.copy(IMAGE_NS)
            } else {
                self.copy(PDF_NS)
            };
            let current = match self.snapshot.zoom {
                ZoomPreference::FitWidth => 1.0,
                ZoomPreference::Fixed { scale } => scale,
            };
            let out_scale = clamp_document_zoom(current - DOCUMENT_ZOOM_STEP);
            let in_scale = clamp_document_zoom(current + DOCUMENT_ZOOM_STEP);
            toolbar = toolbar.child(self.toolbar_button(
                "document-zoom-out",
                zoom_copy.t("zoomOut"),
                false,
                current <= out_scale,
                cx,
                DocumentPreviewEvent::ZoomFixed(out_scale),
            ));
            toolbar = toolbar.child(self.toolbar_button(
                "document-zoom-fit",
                zoom_copy.t("zoomFitWidth"),
                matches!(self.snapshot.zoom, ZoomPreference::FitWidth),
                false,
                cx,
                DocumentPreviewEvent::FitWidth,
            ));
            toolbar = toolbar.child(self.toolbar_button(
                "document-zoom-in",
                zoom_copy.t("zoomIn"),
                false,
                current >= in_scale,
                cx,
                DocumentPreviewEvent::ZoomFixed(in_scale),
            ));
        }
        toolbar = toolbar.child(self.toolbar_button(
            "document-auto-refresh",
            root_copy.t("autoRefresh"),
            tab.auto_refresh,
            false,
            cx,
            DocumentPreviewEvent::ToggleAutoRefresh,
        ));
        toolbar = toolbar.child(self.toolbar_button(
            "document-reload",
            root_copy.t("reload"),
            false,
            false,
            cx,
            DocumentPreviewEvent::Reload,
        ));

        let body = match &self.snapshot.data {
            DocumentData::Text | DocumentData::None => self.text_body(
                active_impl
                    .as_ref()
                    .is_some_and(|implementation| implementation.source_lines),
                cx,
            ),
            DocumentData::Markdown { source, path } => self.markdown_body(source, path, cx),
            DocumentData::Code { source, .. } => {
                let wrap = self.snapshot.tab.as_ref().is_none_or(|tab| tab.wrap);
                self.lines_element(
                    source
                        .split('\n')
                        .enumerate()
                        .map(|(index, line)| (index + 1, line.to_owned()))
                        .collect(),
                    true,
                    wrap,
                    cx,
                )
            }
            DocumentData::Image { bytes, mime, name } => self.image_body(bytes, mime, name, cx),
            DocumentData::Excel(preview) => self.excel_body(preview, cx),
            DocumentData::Html(document) => self.html_body(document, cx),
            DocumentData::Pdf { probe, .. } => self.pdf_body(probe, cx),
            DocumentData::Office { view } => self.office_body(view.as_ref(), cx),
            DocumentData::Unsupported => self.empty_state(cx),
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.alias_bg_layer_1)
            .text_color(p.alias_label_primary)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::key_down))
            .child(toolbar)
            .when(
                self.snapshot
                    .tab
                    .as_ref()
                    .is_some_and(|tab| tab.resources_dirty),
                |root| {
                    root.child(
                        div()
                            .h(px(34.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(10.0))
                            .bg(cx.theme().palette.alias_bg_document_preview)
                            .text_size(px(12.0))
                            .child(root_copy.t("changed"))
                            .child(self.toolbar_button(
                                "document-reload-changed",
                                root_copy.t("reloadNow"),
                                false,
                                false,
                                cx,
                                DocumentPreviewEvent::Reload,
                            )),
                    )
                },
            )
            .child(body)
    }
}
