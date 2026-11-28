//! Version-pinned PDF resource lookup and rasterization facades.
//!
//! Actual PDF parsing/raster/text extraction requires a PDF.js-equivalent native
//! engine. This module implements the complete platform-neutral asset and
//! cancellation/geometry contract and declares the narrow engine seam rather
//! than probing bytes and pretending they were rendered.

use std::collections::BTreeMap;

use crate::units::u166a::html::decode_base64;

pub type PdfAssetMap = BTreeMap<PdfAssetKind, BTreeMap<String, String>>;

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum PdfAssetKind {
    CMapUrl,
    StandardFontDataUrl,
    WasmUrl,
}

impl PdfAssetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CMapUrl => "cMapUrl",
            Self::StandardFontDataUrl => "standardFontDataUrl",
            Self::WasmUrl => "wasmUrl",
        }
    }
}

/// Independent bytes for one exact PDF.js resource filename.
pub fn pdf_binary_asset(
    assets: &PdfAssetMap,
    kind: PdfAssetKind,
    filename: &str,
) -> Result<Vec<u8>, String> {
    let Some(data) = assets.get(&kind).and_then(|files| files.get(filename)) else {
        return Err(format!(
            "PDF.js asset is not bundled: {}/{}",
            kind.as_str(),
            filename
        ));
    };
    decode_base64(data)
}

/// Worker startup/transport failure is distinct from document parsing failure.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PdfWorkerFailure {
    pub kind: &'static str,
    pub diagnostic: Option<String>,
}

impl PdfWorkerFailure {
    pub fn new(diagnostic: Option<String>) -> Self {
        Self {
            kind: "worker",
            diagnostic,
        }
    }
}

impl std::fmt::Display for PdfWorkerFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PDF worker failed")
    }
}

impl std::error::Error for PdfWorkerFailure {}

/// Native engine seam equivalent to the pdfjs page/render task pair. The
/// implementation must cancel active raster/text work, await it, and clean up
/// the page even when cancellation wins.
pub trait PdfRenderEngine {
    type Error: std::error::Error + Send + Sync + 'static;

    /// Render one 1-based page and return its CSS-pixel viewport dimensions.
    fn render_page(
        &mut self,
        page_number: usize,
        pixel_ratio: f32,
        cancelled: bool,
    ) -> Result<crate::units::u166a::state::PdfRasterPlan, Self::Error>;
}

/// Validate page and cancellation before dispatching engine work; geometry and
/// raster caps remain centralized in `state::pdf_raster_plan`.
pub fn render_pdf_page_plan<E: PdfRenderEngine>(
    engine: &mut E,
    page_number: usize,
    pixel_ratio: f32,
    cancelled: bool,
) -> Result<crate::units::u166a::state::PdfRasterPlan, String> {
    if page_number == 0 {
        return Err("PDF page numbers are 1-based".into());
    }
    if cancelled {
        return Err("PDF render cancelled".into());
    }
    engine
        .render_page(page_number, pixel_ratio, cancelled)
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u166a::html::encode_text;

    #[test]
    fn bundled_assets_decode_or_report_exact_missing_key() {
        let mut files = BTreeMap::new();
        files.insert("standard/1".to_owned(), encode_text("abc"));
        let mut assets = PdfAssetMap::new();
        assets.insert(PdfAssetKind::StandardFontDataUrl, files);
        assert_eq!(
            pdf_binary_asset(&assets, PdfAssetKind::StandardFontDataUrl, "standard/1").unwrap(),
            b"abc"
        );
        assert_eq!(
            pdf_binary_asset(&assets, PdfAssetKind::CMapUrl, "x").unwrap_err(),
            "PDF.js asset is not bundled: cMapUrl/x"
        );
    }
}
