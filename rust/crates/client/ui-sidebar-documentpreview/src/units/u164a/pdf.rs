//! PDF viewing state, page geometry, failure classification, and bundled asset validation.

use std::collections::BTreeMap;

use dsh_prelude::serde::{Deserialize, Serialize};

use crate::units::u164a::zoom::ZoomPreference;

/// One tab's last visible page and optional zoom preference.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct PdfView {
    pub page: u32,
    pub zoom: Option<ZoomPreference>,
}

/// Page state isolated by owning tab record.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct PdfState {
    pub by_tab: BTreeMap<String, PdfView>,
}

impl PdfState {
    pub fn page(&mut self, tab: &str, page: u32) {
        self.by_tab
            .entry(tab.into())
            .and_modify(|view| view.page = page)
            .or_insert(PdfView { page, zoom: None });
    }

    pub fn zoom(&mut self, tab: &str, zoom: ZoomPreference) {
        self.by_tab
            .entry(tab.into())
            .and_modify(|view| view.zoom = Some(zoom))
            .or_insert(PdfView {
                page: 1,
                zoom: Some(zoom),
            });
    }

    pub fn forget(&mut self, tab: &str) {
        self.by_tab.remove(tab);
    }

    pub fn view(&self, tab: &str) -> PdfView {
        self.by_tab.get(tab).copied().unwrap_or(PdfView {
            page: 1,
            zoom: None,
        })
    }
}

/// Page geometry expressed in CSS pixels.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct PdfPageSize {
    pub width: f32,
    pub height: f32,
}

/// Raster backing size and transform for one page render. PDF.js allocates at
/// most 16,777,216 pixels while CSS dimensions stay unclamped.
pub fn pdf_raster_geometry(css_width: f32, css_height: f32, pixel_ratio: f32) -> (u32, u32, f32) {
    let ratio = pixel_ratio.min((16_777_216.0 / (css_width * css_height)).sqrt());
    (
        (css_width * ratio).floor().max(1.0) as u32,
        (css_height * ratio).floor().max(1.0) as u32,
        ratio,
    )
}

/// Structured PDF worker failures are distinguished from document parsing errors.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct PdfWorkerFailure {
    pub kind: String,
    pub message: String,
}

impl PdfWorkerFailure {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            kind: "worker".into(),
            message: message.into(),
        }
    }
}

/// Renderer-visible failure copy key, mirroring `failureText` in `pdf.tsx`.
pub fn pdf_failure_key(error_name: &str, error_message: &str) -> &'static str {
    if error_name == "PasswordException" || error_message.contains("password") {
        "password"
    } else if error_name == "PdfWorkerFailure" {
        "workerFailed"
    } else {
        "failed"
    }
}

/// Resource kinds used by PDF.js's BinaryDataFactory requests.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(crate = "dsh_prelude::serde")]
pub enum PdfAssetKind {
    #[serde(rename = "cMapUrl")]
    CMapUrl,
    #[serde(rename = "standardFontDataUrl")]
    StandardFontDataUrl,
    #[serde(rename = "wasmUrl")]
    WasmUrl,
}

fn base64_decode(data: &str) -> Result<Vec<u8>, String> {
    fn value(byte: u8) -> Result<u32, String> {
        match byte {
            b'A'..=b'Z' => Ok(u32::from(byte - b'A')),
            b'a'..=b'z' => Ok(u32::from(byte - b'a') + 26),
            b'0'..=b'9' => Ok(u32::from(byte - b'0') + 52),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err(format!("invalid base64 byte {byte}")),
        }
    }
    let mut output = Vec::new();
    let mut accumulator = 0u32;
    let mut bits = 0u32;
    for byte in data.bytes().filter(|byte| !byte.is_ascii_whitespace()) {
        if byte == b'=' {
            break;
        }
        accumulator = (accumulator << 6) | value(byte)?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            output.push((accumulator >> bits) as u8);
        }
    }
    Ok(output)
}

/// Resolve one exact bundled asset filename or fail loud with the same message shape.
pub fn pdf_asset_bytes(
    assets: &BTreeMap<PdfAssetKind, BTreeMap<String, String>>,
    kind: PdfAssetKind,
    filename: &str,
) -> Result<Vec<u8>, String> {
    let kind_name = match kind {
        PdfAssetKind::CMapUrl => "cMapUrl",
        PdfAssetKind::StandardFontDataUrl => "standardFontDataUrl",
        PdfAssetKind::WasmUrl => "wasmUrl",
    };
    let data = assets
        .get(&kind)
        .and_then(|files| files.get(filename))
        .ok_or_else(|| format!("PDF.js asset is not bundled: {kind_name}/{filename}"))?;
    base64_decode(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u164a::zoom::ZoomPreference;

    #[test]
    fn page_and_zoom_are_tab_scoped_and_forgotten() {
        let mut state = PdfState::default();
        state.page("a", 4);
        state.zoom("a", ZoomPreference::Fixed { scale: 2.0 });
        assert_eq!(state.view("a").page, 4);
        assert_eq!(state.view("b").page, 1);
        state.forget("a");
        assert_eq!(state.view("a").page, 1);
    }

    #[test]
    fn raster_allocation_is_capped_without_changing_css_size() {
        assert_eq!(pdf_raster_geometry(100.0, 100.0, 2.0), (200, 200, 2.0));
        let (w, h, ratio) = pdf_raster_geometry(10_000.0, 10_000.0, 4.0);
        assert!((w as f32 * h as f32) <= 16_777_216.0);
        assert!(ratio < 4.0);
    }

    #[test]
    fn asset_lookup_names_missing_resources() {
        let assets = BTreeMap::new();
        assert_eq!(
            pdf_asset_bytes(&assets, PdfAssetKind::WasmUrl, "x.wasm").unwrap_err(),
            "PDF.js asset is not bundled: wasmUrl/x.wasm"
        );
    }
}
