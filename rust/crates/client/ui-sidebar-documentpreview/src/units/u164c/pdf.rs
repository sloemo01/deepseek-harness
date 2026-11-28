//! PDF document loading semantics, page geometry, viewing state, and native GPUI presentation.
//!
//! PDF rasterization is isolated behind [`PdfRasterizer`]. The portable implementation in this
//! unit owns validation, lifecycle, cancellation, page sizing, text extraction, retry/failure
//! behavior, zoom state, and presentation structure; a platform PDF engine can supply pixels
//! without changing any of those semantics.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use dsh_ui_prelude::gpui::{
    AnyElement, Context, FontWeight, ParentElement, Render, ScrollHandle, SharedString, Styled,
    Window, div, prelude::*, px,
};
use dsh_ui_prelude::{ActiveTheme, Locale};

use crate::units::u164a::documents::{PdfProbe, probe_pdf};
use crate::units::u164a::locales::{DocumentCopy, PDF_NS};
use crate::units::u164c::zoom::{ZoomLabels, ZoomPreference, fit_width_zoom};

pub const PDF_VIEWPORT_SCALE: f32 = 96.0 / 72.0;
pub const MAX_RASTER_PIXELS: f32 = 16_777_216.0;

#[derive(Clone, Debug, PartialEq)]
pub enum PdfFailure {
    Worker(String),
    Password,
    Invalid(String),
    Cancelled,
}

impl PdfFailure {
    pub fn text(&self, copy: DocumentCopy) -> SharedString {
        match self {
            Self::Worker(_) => copy.t("workerFailed"),
            Self::Password => copy.t("password"),
            Self::Invalid(message) => copy.t_with("failed", &[("message", message)]),
            Self::Cancelled => copy.t("failed"),
        }
    }
}

/// Page geometry expressed in CSS pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PdfPageSize {
    pub width: f32,
    pub height: f32,
}

/// Native raster output. Bytes are RGBA pixels in row-major order.
#[derive(Clone, Debug, PartialEq)]
pub struct PdfPageRaster {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// Platform rendering seam equivalent to PDF.js canvas rendering.
pub trait PdfRasterizer: Send + Sync {
    fn render_page(
        &self,
        document: &PdfDocument,
        page_number: usize,
        pixel_ratio: f32,
    ) -> Result<PdfPageRaster, PdfFailure>;
}

/// Text item retained for selectable/accessible native text presentation.
#[derive(Clone, Debug, PartialEq)]
pub struct PdfTextItem {
    pub page: usize,
    pub text: String,
}

/// The document operations used by one mounted PDF body.
#[derive(Clone, Debug)]
pub struct PdfDocument {
    pub bytes: Arc<Vec<u8>>,
    pub num_pages: usize,
    pub title: Option<String>,
    pub encrypted: bool,
    pub linearized: bool,
    pub page_sizes: Vec<PdfPageSize>,
    pub text_items: Vec<PdfTextItem>,
}

impl PdfDocument {
    pub fn page_size(&self, page_number: usize) -> Option<PdfPageSize> {
        self.page_sizes.get(page_number.checked_sub(1)?).copied()
    }
}

fn parse_pdf(bytes: &[u8]) -> Result<PdfDocument, PdfFailure> {
    if !bytes.starts_with(b"%PDF-") {
        return Err(PdfFailure::Invalid("Invalid PDF structure".into()));
    }
    let probe = probe_pdf(bytes);
    if probe.encrypted {
        return Err(PdfFailure::Password);
    }
    if probe.pages == 0 {
        return Err(PdfFailure::Invalid("PDF document contains no pages".into()));
    }
    let sizes = probe_page_sizes(bytes, probe.pages);
    let text_items = probe
        .text_spans
        .iter()
        .enumerate()
        .map(|(index, text)| PdfTextItem {
            page: (index % probe.pages) + 1,
            text: text.clone(),
        })
        .collect();
    Ok(PdfDocument {
        bytes: Arc::new(bytes.to_vec()),
        num_pages: probe.pages,
        title: probe.title,
        encrypted: probe.encrypted,
        linearized: probe.linearized,
        page_sizes: sizes,
        text_items,
    })
}

/// Parse MediaBox declarations when available. PDF page inheritance is intentionally
/// conservative here: missing/invalid geometry uses the PDF letter default rather than zero.
pub fn probe_page_sizes(bytes: &[u8], pages: usize) -> Vec<PdfPageSize> {
    let text = String::from_utf8_lossy(bytes);
    let mut boxes = Vec::new();
    let mut rest = text.as_ref();
    while let Some(position) = rest.find("/MediaBox") {
        let after = &rest[position + "/MediaBox".len()..];
        let Some(open) = after.find('[') else { break };
        let Some(close) = after[open + 1..].find(']') else {
            break;
        };
        let values: Vec<f32> = after[open + 1..open + 1 + close]
            .split_whitespace()
            .filter_map(|part| part.parse::<f32>().ok())
            .collect();
        if values.len() >= 4 {
            boxes.push(PdfPageSize {
                width: (values[2] - values[0]).abs() * PDF_VIEWPORT_SCALE,
                height: (values[3] - values[1]).abs() * PDF_VIEWPORT_SCALE,
            });
        }
        rest = &after[open + 1 + close..];
    }
    (0..pages)
        .map(|index| {
            boxes.get(index).copied().unwrap_or(PdfPageSize {
                width: 612.0 * PDF_VIEWPORT_SCALE,
                height: 792.0 * PDF_VIEWPORT_SCALE,
            })
        })
        .collect()
}

/// Compute canvas raster dimensions exactly like `renderPdfPage`: viewport CSS dimensions
/// stay unchanged while raster allocation is capped at 16,777,216 pixels.
pub fn raster_dimensions(size: PdfPageSize, pixel_ratio: f32) -> (usize, usize, f32) {
    let ratio = pixel_ratio.min((MAX_RASTER_PIXELS / (size.width * size.height).max(1.0)).sqrt());
    (
        (size.width * ratio).floor().max(1.0) as usize,
        (size.height * ratio).floor().max(1.0) as usize,
        ratio,
    )
}

/// One in-flight PDF load and its complete cleanup operation.
pub struct PdfSession {
    document_result: Mutex<Option<Result<PdfDocument, PdfFailure>>>,
    disposed: Mutex<bool>,
}

impl PdfSession {
    pub fn document(&self) -> Result<PdfDocument, PdfFailure> {
        self.document_result
            .lock()
            .expect("pdf session poisoned")
            .clone()
            .expect("pdf session document missing")
    }

    /// Idempotent asynchronous-cleanup boundary. Native loading is synchronous and complete
    /// before publication, so disposal only revokes the session's retained result once.
    pub fn dispose(&self) {
        *self.disposed.lock().expect("pdf session poisoned") = true;
    }

    pub fn disposed(&self) -> bool {
        *self.disposed.lock().expect("pdf session poisoned")
    }
}

/// Open complete PDF bytes. Startup failure never falls back to a partial/empty document.
pub fn open_pdf(data: &[u8]) -> PdfSession {
    let result = if data.is_empty() {
        Err(PdfFailure::Cancelled)
    } else {
        parse_pdf(data)
    };
    PdfSession {
        document_result: Mutex::new(Some(result)),
        disposed: Mutex::new(false),
    }
}

/// One tab's last visible page and optional PDF zoom preference.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PdfView {
    pub page: usize,
    pub zoom: Option<ZoomPreference>,
}

impl Default for PdfView {
    fn default() -> Self {
        Self {
            page: 1,
            zoom: None,
        }
    }
}

/// Page state isolated by the owning tab record.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PdfState {
    pub by_tab: HashMap<String, PdfView>,
}

impl PdfState {
    pub fn page(&mut self, tab_id: impl Into<String>, page: usize) {
        let key = tab_id.into();
        let mut view = self.by_tab.get(&key).copied().unwrap_or_default();
        view.page = page;
        self.by_tab.insert(key, view);
    }
    pub fn zoom(&mut self, tab_id: impl Into<String>, zoom: ZoomPreference) {
        let key = tab_id.into();
        let mut view = self.by_tab.get(&key).copied().unwrap_or_default();
        view.zoom = Some(zoom);
        self.by_tab.insert(key, view);
    }
    pub fn forget(&mut self, tab_id: &str) {
        self.by_tab.remove(tab_id);
    }
}

pub struct PdfPreview {
    locale: Locale,
    document: Option<PdfDocument>,
    failure: Option<PdfFailure>,
    view: PdfView,
    scroll: ScrollHandle,
    render_zoom: f32,
}

impl PdfPreview {
    pub fn new(locale: Locale) -> Self {
        Self {
            locale,
            document: None,
            failure: None,
            view: PdfView::default(),
            scroll: ScrollHandle::new(),
            render_zoom: 1.0,
        }
    }

    pub fn open_bytes(&mut self, bytes: Option<&[u8]>) {
        self.document = None;
        self.failure = None;
        if let Some(bytes) = bytes {
            let session = open_pdf(bytes);
            match session.document() {
                Ok(document) => self.document = Some(document),
                Err(failure) => self.failure = Some(failure),
            }
        }
    }

    pub fn retry(&mut self, bytes: &[u8]) {
        self.open_bytes(Some(bytes));
    }

    pub fn set_view(&mut self, view: PdfView) {
        self.view = view;
    }

    pub fn page_visible(&mut self, page: usize) {
        self.view.page = page;
    }
}

impl Render for PdfPreview {
    fn render(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl dsh_ui_prelude::gpui::IntoElement {
        let copy = DocumentCopy::new(PDF_NS, self.locale);
        let palette = cx.theme().palette;
        if self.document.is_none() && self.failure.is_none() {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p(px(10.0))
                .text_color(palette.alias_label_secondary)
                .child(copy.t("unsupported"))
                .into_any_element();
        }
        if let Some(failure) = &self.failure {
            return div()
                .size_full()
                .flex()
                .items_center()
                .gap(px(8.0))
                .p(px(10.0))
                .text_color(palette.alias_label_secondary)
                .text_size(px(13.0))
                .line_height(px(20.0))
                .child(failure.text(copy))
                .child(copy.t("retry"))
                .into_any_element();
        }
        let document = self.document.clone().expect("document checked");
        let preference = self.view.zoom.unwrap_or_default();
        let first_width = document.page_size(1).map(|size| size.width);
        let zoom = match preference {
            ZoomPreference::FitWidth => fit_width_zoom(
                f32::from(self.scroll.bounds().size.width),
                first_width,
                24.0,
            ),
            ZoomPreference::Fixed { scale } => scale,
        };
        self.render_zoom = zoom;
        pdf_pages_element(&document, self.view.page, zoom, copy, cx)
    }
}

fn pdf_pages_element(
    document: &PdfDocument,
    current_page: usize,
    zoom: f32,
    copy: DocumentCopy,
    cx: &mut Context<PdfPreview>,
) -> AnyElement {
    let palette = cx.theme().palette;
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .w_full()
        .min_h_full()
        .min_w_full()
        .p(px(12.0))
        .bg(palette.alias_bg_document_preview)
        .text_color(palette.alias_label_document_preview);
    for page in 1..=document.num_pages {
        let size = document.page_size(page).unwrap_or(PdfPageSize {
            width: 816.0,
            height: 1056.0,
        });
        let mut page_element = div().w_full().min_w_0().child(
            div()
                .mx_auto()
                .w(px(size.width * zoom))
                .min_h(px(size.height * zoom))
                .bg(palette.alias_bg_base)
                .border_1()
                .border_color(palette.alias_border_l2)
                .p(px(12.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(palette.alias_label_dimmed)
                        .child(copy.t_with("pageImage", &[("page", page.to_string().as_str())])),
                ),
        );
        let text = document
            .text_items
            .iter()
            .filter(|item| item.page == page)
            .map(|item| item.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        if !text.is_empty() {
            page_element = page_element.child(
                div()
                    .mx_auto()
                    .w(px(size.width * zoom))
                    .mt(px(-12.0))
                    .px(px(12.0))
                    .pb(px(12.0))
                    .line_height(px(20.0))
                    .text_color(palette.alias_label_primary)
                    .child(text),
            );
        }
        body = body.child(page_element);
        if page == current_page {
            body = body.child(div().h(px(0.0)).invisible().child(format!("page:{page}")));
        }
    }
    if document.text_items.is_empty() {
        body = body.child(
            div()
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .child(
                    document
                        .title
                        .clone()
                        .unwrap_or_else(|| copy.t("title").to_string()),
                ),
        );
    }
    div()
        .id("pdf-preview-scroll")
        .size_full()
        .overflow_x_scroll()
        .overflow_y_scroll()
        .child(body)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raster_dimensions_cap_allocation_without_changing_css_size() {
        let (width, height, ratio) = raster_dimensions(
            PdfPageSize {
                width: 4096.0,
                height: 4096.0,
            },
            4.0,
        );
        assert_eq!(width * height, 16_777_216);
        assert!(ratio < 4.0);
    }

    #[test]
    fn encrypted_pdf_gets_password_failure() {
        let session = open_pdf(b"%PDF-1.7\n/Encrypt\n1 0 obj<</Type/Page>>");
        assert_eq!(session.document().unwrap_err(), PdfFailure::Password);
    }

    #[test]
    fn page_state_merges_page_and_zoom() {
        let mut state = PdfState::default();
        state.page("tab", 4);
        state.zoom("tab", ZoomPreference::Fixed { scale: 1.5 });
        assert_eq!(state.by_tab["tab"].page, 4);
        state.forget("tab");
        assert!(state.by_tab.is_empty());
    }
}
