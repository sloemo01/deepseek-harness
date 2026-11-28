//! Tab-local zoom, PDF, Office, image, and text-view state plus pure geometry.

use std::collections::{BTreeMap, HashMap};

use crate::units::u164a::model::{OfficeFileBytes, TabId};
pub use crate::units::u164a::store::ZoomPreference;

pub const DEFAULT_ZOOM: ZoomPreference = ZoomPreference::FitWidth;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ZoomState {
    pub by_tab: HashMap<TabId, ZoomPreference>,
}

impl ZoomState {
    pub fn zoom(&mut self, tab: &str, preference: ZoomPreference) {
        self.by_tab.insert(tab.into(), preference);
    }
    pub fn forget(&mut self, tab: &str) {
        self.by_tab.remove(tab);
    }
    pub fn get(&self, tab: &str) -> ZoomPreference {
        self.by_tab.get(tab).copied().unwrap_or(DEFAULT_ZOOM)
    }
}

/// One tab's last visible page and optional PDF zoom preference.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PdfView {
    pub page: usize,
    pub zoom: Option<PdfZoomPreference>,
}

/// PDF zoom is the same closed shape as the shared zoom preference. Integer
/// equality is intentionally not required for scales, so PdfView cannot derive Eq
/// when zoom is present; use PartialEq for state tests.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PdfZoomPreference(pub ZoomPreference);

#[derive(Clone, Debug, PartialEq)]
pub struct PdfViewState {
    pub page: usize,
    pub zoom: Option<ZoomPreference>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PdfState {
    pub by_tab: HashMap<TabId, PdfViewState>,
}

impl PdfState {
    /// Store a selected 1-based page, preserving any zoom preference.
    pub fn page(&mut self, tab: &str, page: usize) {
        let zoom = self.by_tab.get(tab).and_then(|view| view.zoom);
        self.by_tab.insert(tab.into(), PdfViewState { page, zoom });
    }

    /// Store a zoom preference, defaulting an unseen tab to page 1.
    pub fn zoom(&mut self, tab: &str, zoom: ZoomPreference) {
        let page = self.by_tab.get(tab).map_or(1, |view| view.page);
        self.by_tab.insert(
            tab.into(),
            PdfViewState {
                page,
                zoom: Some(zoom),
            },
        );
    }

    pub fn forget(&mut self, tab: &str) {
        self.by_tab.remove(tab);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct OfficeView {
    pub revision: u64,
    pub file: Option<OfficeFileBytes>,
    pub failure: Option<(String, String)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OfficeState {
    pub by_tab: HashMap<TabId, OfficeView>,
}

impl OfficeState {
    pub fn loading(&mut self, tab: &str, revision: u64) {
        self.by_tab.insert(
            tab.into(),
            OfficeView {
                revision,
                file: None,
                failure: None,
            },
        );
    }
    pub fn complete(&mut self, tab: &str, revision: u64, file: OfficeFileBytes) {
        self.by_tab.insert(
            tab.into(),
            OfficeView {
                revision,
                file: Some(file),
                failure: None,
            },
        );
    }
    pub fn failed(&mut self, tab: &str, revision: u64, code: String, message: String) {
        self.by_tab.insert(
            tab.into(),
            OfficeView {
                revision,
                file: None,
                failure: Some((code, message)),
            },
        );
    }
    pub fn forget(&mut self, tab: &str) {
        self.by_tab.remove(tab);
    }
}

/// Raster allocation plan for one PDF page. Display dimensions remain CSS
/// pixels; backing-store dimensions are separately clamped to 16,777,216 pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PdfRasterPlan {
    pub css_width: f32,
    pub css_height: f32,
    pub backing_width: usize,
    pub backing_height: usize,
    pub ratio: f32,
}

pub fn pdf_raster_plan(points_width: f32, points_height: f32, pixel_ratio: f32) -> PdfRasterPlan {
    let scale = 96.0 / 72.0;
    let css_width = points_width * scale;
    let css_height = points_height * scale;
    let ratio = pixel_ratio.min((16_777_216.0f32 / (css_width * css_height).max(1.0)).sqrt());
    PdfRasterPlan {
        css_width,
        css_height,
        backing_width: (css_width * ratio).floor().max(1.0) as usize,
        backing_height: (css_height * ratio).floor().max(1.0) as usize,
        ratio,
    }
}

/// Exact media types assigned to image Blobs by suffix.
pub fn image_media_type(path: &str) -> Option<&'static str> {
    let normalized = path.replace('\\', "/");
    let name = normalized[normalized.rfind('/').map_or(0, |index| index + 1)..].to_lowercase();
    let extension = &name[name.rfind('.').map_or(0, |index| index + 1)..];
    match extension {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "bmp" => Some("image/bmp"),
        "ico" => Some("image/x-icon"),
        "svg" => Some("image/svg+xml"),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ViewportSize {
    pub width: f32,
    pub height: f32,
}

/// Whether an image overflows its zoom scrollport and therefore owns mouse panning.
pub fn image_overflows(content: ViewportSize, viewport: ViewportSize) -> bool {
    content.width > viewport.width || content.height > viewport.height
}

/// Apply one mouse pan delta with the exact clamped scroll formulas of the browser adapter.
pub fn pan_scroll(
    scroll_left: f32,
    scroll_top: f32,
    dx: f32,
    dy: f32,
    content: ViewportSize,
    viewport: ViewportSize,
) -> (f32, f32) {
    let clamp_axis = |scroll: f32, delta: f32, content: f32, viewport: f32| {
        (scroll + delta).clamp(0.0, (content - viewport).max(0.0))
    };
    (
        clamp_axis(scroll_left, dx, content.width, viewport.width),
        clamp_axis(scroll_top, dy, content.height, viewport.height),
    )
}

/// Split a loaded text page into lines, preserving one empty line but excluding
/// zero-line pages exactly as `TextPage.lines` requires.
pub fn lines_of<'a>(text: &'a str, lines: usize) -> Vec<&'a str> {
    if lines == 0 {
        Vec::new()
    } else {
        text.split('\n').collect()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LineMark {
    pub line: usize,
    pub top: f32,
    pub height: f32,
    pub width: f32,
}

/// Geometry of the fading band placed in the scrollport rather than in the row.
pub fn line_mark(row_top: f32, row_height: f32, scroll_width: f32, line: usize) -> LineMark {
    LineMark {
        line,
        top: row_top.max(0.0),
        height: row_height.max(0.0),
        width: scroll_width.max(0.0),
    }
}

/// Bounded successful Office conversion bytes. Rust's `BTreeMap` plus recency
/// timestamps implements the oracle Map insertion-order LRU exactly.
#[derive(Clone, Debug, Default)]
pub struct OfficeReadyCache {
    entries: BTreeMap<String, Vec<u8>>,
    recency: BTreeMap<String, u64>,
    bytes: usize,
    clock: u64,
}

impl OfficeReadyCache {
    pub fn retain(&mut self, key: String, bytes: Vec<u8>, max_entries: usize, max_bytes: usize) {
        if let Some(old) = self.entries.remove(&key) {
            self.bytes = self.bytes.saturating_sub(old.len());
        }
        let size = bytes.len();
        if size > max_bytes {
            self.recency.remove(&key);
            return;
        }
        while self.entries.len() >= max_entries || self.bytes + size > max_bytes {
            let Some((oldest, _)) = self
                .recency
                .iter()
                .filter(|(key, _)| self.entries.contains_key(*key))
                .min_by_key(|(_, tick)| *tick)
                .map(|(key, tick)| (key.clone(), *tick))
            else {
                break;
            };
            if let Some(old) = self.entries.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(old.len());
            }
            self.recency.remove(&oldest);
        }
        self.clock += 1;
        self.recency.insert(key.clone(), self.clock);
        self.entries.insert(key, bytes);
        self.bytes += size;
    }

    pub fn get(&mut self, key: &str) -> Option<&[u8]> {
        if self.entries.contains_key(key) {
            self.clock += 1;
            self.recency.insert(key.to_owned(), self.clock);
        }
        self.entries.get(key).map(Vec::as_slice)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn bytes(&self) -> usize {
        self.bytes
    }
    pub fn clear(&mut self) {
        self.entries.clear();
        self.recency.clear();
        self.bytes = 0;
    }
}

/// Stable key of renderer generation, Session authority, canonical path, and version.
pub fn office_cache_key(
    generation: &str,
    session_id: &str,
    absolute_path: &str,
    version: &str,
) -> String {
    dsh_prelude::serde_json::json!([generation, session_id, absolute_path, version]).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdf_store_preserves_zoom_when_page_changes_and_defaults_page() {
        let mut state = PdfState::default();
        state.zoom("tab", ZoomPreference::Fixed { scale: 1.5 });
        assert_eq!(state.by_tab["tab"].page, 1);
        state.page("tab", 4);
        assert_eq!(
            state.by_tab["tab"].zoom,
            Some(ZoomPreference::Fixed { scale: 1.5 })
        );
        state.forget("tab");
        assert!(state.by_tab.is_empty());
    }

    #[test]
    fn raster_plan_caps_backing_store_without_changing_css_size() {
        let plan = pdf_raster_plan(720.0, 7200.0, 4.0);
        assert_eq!(plan.css_width, 960.0);
        assert_eq!(plan.css_height, 9600.0);
        assert!(plan.backing_width * plan.backing_height <= 16_777_216);
        assert!(plan.ratio < 4.0);
    }

    #[test]
    fn image_media_types_are_suffix_exact() {
        assert_eq!(image_media_type("C:\\x\\ICON.ICO"), Some("image/x-icon"));
        assert_eq!(image_media_type("/x/vector.svg"), Some("image/svg+xml"));
        assert_eq!(image_media_type("/x/vector.svgz"), None);
    }

    #[test]
    fn pan_deltas_clamp_to_overflow() {
        assert_eq!(
            pan_scroll(
                2.0,
                3.0,
                20.0,
                -10.0,
                ViewportSize {
                    width: 100.0,
                    height: 80.0
                },
                ViewportSize {
                    width: 40.0,
                    height: 40.0
                }
            ),
            (22.0, 0.0)
        );
    }

    #[test]
    fn office_cache_evicts_least_recently_used_by_entries_and_bytes() {
        let mut cache = OfficeReadyCache::default();
        cache.retain("a".into(), vec![0; 10], 2, 15);
        cache.retain("b".into(), vec![0; 5], 2, 15);
        assert!(cache.get("a").is_some());
        cache.retain("c".into(), vec![0; 5], 2, 15);
        assert!(cache.get("a").is_some());
        assert!(cache.get("b").is_none());
        assert!(cache.get("c").is_some());
    }

    #[test]
    fn office_cache_key_is_json_array() {
        assert_eq!(
            office_cache_key("g", "s", "/p", "v"),
            "[\"g\",\"s\",\"/p\",\"v\"]"
        );
    }
}
