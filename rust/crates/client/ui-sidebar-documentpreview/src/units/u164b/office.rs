//! Office document conversion cache, preload lifecycle, font notice, and native presentation.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, Weak};

use dsh_ui_prelude::gpui::{
    Context, EventEmitter, ParentElement, Render, SharedString, Styled, Window, div, prelude::*, px,
};
use dsh_ui_prelude::{ActiveTheme, Locale};

use crate::units::u164a::documents::{clamp_document_zoom, fit_width_zoom as fit_content_width};
use crate::units::u164a::locales::{DocumentCopy, OFFICE_NS};
use crate::units::u164c::pdf::{PdfDocument, open_pdf};
use crate::units::u164c::zoom::ZoomPreference;

pub const MAX_CACHE_ENTRIES: usize = 16;
pub const MAX_CACHE_BYTES: u64 = 128 * 1024 * 1024;
pub const MAX_READERS: usize = 8;
pub const MAX_PENDING: usize = 16;

/// Stable normalization used for conversion identity. Host paths are case-sensitive; this only
/// canonicalizes separator and redundant segments, not characters or spelling.
pub fn normalize_source_key(path: &str) -> String {
    let absolute = path.starts_with('/');
    let mut segments = Vec::new();
    let normalized = path.replace('\\', "/");
    for segment in normalized.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            other => segments.push(other),
        }
    }
    format!("{}{}", if absolute { "/" } else { "" }, segments.join("/"))
}

pub fn cache_key(path: &str, revision: u64, renderer_generation: u64) -> String {
    format!(
        "{}\u{1f}{revision}\u{1f}{renderer_generation}",
        normalize_source_key(path)
    )
}

/// Exact cache-entry identity and byte accounting. Output bytes are conversion results; host
/// object URLs do not contribute because ownership is renderer-local in native GPUI.
#[derive(Clone, Debug)]
pub struct ConversionEntry {
    pub bytes: Vec<u8>,
    pub source_modified_ms: Option<u64>,
    pub created_ms: u64,
    pub last_used_ms: u64,
    pub byte_size: u64,
}

impl ConversionEntry {
    pub fn new(bytes: Vec<u8>, source_modified_ms: Option<u64>, now_ms: u64) -> Self {
        Self {
            byte_size: bytes.len() as u64,
            bytes,
            source_modified_ms,
            created_ms: now_ms,
            last_used_ms: now_ms,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ConversionFailure {
    TooLarge,
    Missing,
    Timeout,
    Read,
    Cancelled,
    Conversion(String),
}

#[derive(Clone, Debug)]
pub struct ConversionOutcome {
    pub bytes: Vec<u8>,
    pub preview_revision: u64,
    pub source_modified_ms: Option<u64>,
}

/// LRU conversion cache preserving renderer-generation invalidation, freshness, references and byte pressure.
pub struct OfficeConversionCache {
    entries: HashMap<String, ConversionEntry>,
    references: HashMap<String, usize>,
    renderer_generation: u64,
    total_bytes: u64,
}

impl OfficeConversionCache {
    pub fn new(renderer_generation: u64) -> Self {
        Self {
            entries: HashMap::new(),
            references: HashMap::new(),
            renderer_generation,
            total_bytes: 0,
        }
    }

    pub fn renderer_generation(&self) -> u64 {
        self.renderer_generation
    }

    /// Every cached artifact is renderer-owned and invalid across a runtime restart.
    pub fn invalidate_renderer(&mut self, renderer_generation: u64) {
        self.renderer_generation = renderer_generation;
        self.entries.clear();
        self.references.clear();
        self.total_bytes = 0;
    }

    pub fn get(
        &mut self,
        key: &str,
        expected_source_modified_ms: Option<u64>,
        now_ms: u64,
    ) -> Option<ConversionEntry> {
        let entry = self.entries.get_mut(key)?;
        if entry.source_modified_ms != expected_source_modified_ms {
            let entry = self.entries.remove(key).expect("entry read above");
            self.total_bytes = self.total_bytes.saturating_sub(entry.byte_size);
            return None;
        }
        entry.last_used_ms = now_ms;
        Some(entry.clone())
    }

    pub fn insert(&mut self, key: String, entry: ConversionEntry) {
        if let Some(old) = self.entries.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(old.byte_size);
        }
        self.total_bytes += entry.byte_size;
        self.entries.insert(key.clone(), entry);
        self.evict_pressure();
    }

    pub fn add_reference(&mut self, key: &str) {
        *self.references.entry(key.to_owned()).or_insert(0) += 1;
    }

    pub fn release_reference(&mut self, key: &str) {
        if let Some(count) = self.references.get_mut(key) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.references.remove(key);
            }
        }
        self.evict_pressure();
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn total_bytes(&self) -> u64 {
        self.total_bytes
    }

    fn evict_pressure(&mut self) {
        while self.entries.len() > MAX_CACHE_ENTRIES || self.total_bytes > MAX_CACHE_BYTES {
            let victim = self
                .entries
                .iter()
                .filter(|(key, _)| self.references.get(*key).copied().unwrap_or(0) == 0)
                .min_by_key(|(_, entry)| entry.last_used_ms)
                .map(|(key, _)| key.clone());
            let Some(victim) = victim else { break };
            if let Some(entry) = self.entries.remove(&victim) {
                self.total_bytes = self.total_bytes.saturating_sub(entry.byte_size);
            }
        }
    }
}

/// Cancellation state for one conversion before output publication.
pub struct ConversionGuard {
    cancelled: Mutex<bool>,
}

impl Default for ConversionGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl ConversionGuard {
    pub fn new() -> Self {
        Self {
            cancelled: Mutex::new(false),
        }
    }
    pub fn cancel(&self) {
        *self.cancelled.lock().expect("conversion guard poisoned") = true;
    }
    pub fn cancelled(&self) -> bool {
        *self.cancelled.lock().expect("conversion guard poisoned")
    }
    pub fn publish<T>(&self, value: T) -> Result<T, ConversionFailure> {
        if self.cancelled() {
            Err(ConversionFailure::Cancelled)
        } else {
            Ok(value)
        }
    }
}

/// Deduplicates same-key readers. The supplied synchronous conversion is invoked only once per
/// in-flight key by integration code; native GPUI callers receive a shared snapshot handle.
pub struct PendingConversions {
    pending:
        Mutex<HashMap<String, Weak<Mutex<Option<Result<ConversionOutcome, ConversionFailure>>>>>>,
}

impl PendingConversions {
    pub fn new() -> Self {
        Self {
            pending: Mutex::new(HashMap::new()),
        }
    }

    pub fn reader_slots_available(&self) -> bool {
        self.pending
            .lock()
            .expect("pending conversions poisoned")
            .len()
            < MAX_READERS
    }

    pub fn take_or_join(
        &self,
        key: &str,
    ) -> Result<Arc<Mutex<Option<Result<ConversionOutcome, ConversionFailure>>>>, ConversionFailure>
    {
        let mut pending = self.pending.lock().expect("pending conversions poisoned");
        if let Some(existing) = pending.get(key).and_then(Weak::upgrade) {
            return Ok(existing);
        }
        if pending.len() >= MAX_READERS {
            return Err(ConversionFailure::TooLarge);
        }
        let shared = Arc::new(Mutex::new(None));
        pending.insert(key.to_owned(), Arc::downgrade(&shared));
        Ok(shared)
    }

    pub fn finish(&self, key: &str) {
        self.pending
            .lock()
            .expect("pending conversions poisoned")
            .remove(key);
    }
}

impl Default for PendingConversions {
    fn default() -> Self {
        Self::new()
    }
}

/// Names extracted from installed-font payloads, cached by stable key for batch readiness.
#[derive(Clone, Debug, Default)]
pub struct OfficeFontCache {
    families: HashSet<String>,
}

impl OfficeFontCache {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn load(&mut self, bytes: &[u8]) {
        for family in font_family_names(bytes) {
            self.families.insert(family);
        }
    }
    pub fn contains(&self, family: &str) -> bool {
        self.families.contains(&family.to_lowercase())
    }
}

/// Read TrueType/OpenType naming-table family entries. Malformed fonts contribute no names.
pub fn font_family_names(bytes: &[u8]) -> Vec<String> {
    if bytes.len() < 12 {
        return Vec::new();
    }
    let tables = u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
    let mut out = HashSet::new();
    for index in 0..tables {
        let record = 12 + index * 16;
        if record + 16 > bytes.len() {
            break;
        }
        if &bytes[record..record + 4] != b"name" {
            continue;
        }
        let offset =
            u32::from_be_bytes(bytes[record + 8..record + 12].try_into().unwrap()) as usize;
        let length =
            u32::from_be_bytes(bytes[record + 12..record + 16].try_into().unwrap()) as usize;
        if offset + length > bytes.len() || length < 6 {
            continue;
        }
        let table = &bytes[offset..offset + length];
        let count = u16::from_be_bytes([table[2], table[3]]) as usize;
        let storage = u16::from_be_bytes([table[4], table[5]]) as usize;
        for item in 0..count {
            let pos = 6 + item * 12;
            if pos + 12 > table.len() {
                break;
            }
            let name_id = u16::from_be_bytes([table[pos + 6], table[pos + 7]]);
            if name_id != 1 && name_id != 16 {
                continue;
            }
            let length = u16::from_be_bytes([table[pos + 8], table[pos + 9]]) as usize;
            let start = storage + u16::from_be_bytes([table[pos + 10], table[pos + 11]]) as usize;
            if start + length > table.len() {
                continue;
            }
            let raw = &table[start..start + length];
            let platform = u16::from_be_bytes([table[pos], table[pos + 1]]);
            let decoded = if platform == 0 || platform == 3 {
                raw.chunks_exact(2)
                    .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                    .collect::<Vec<_>>()
                    .pipe(|units| String::from_utf16_lossy(&units))
            } else {
                raw.iter().map(|byte| char::from(*byte)).collect()
            }
            .trim_matches('\0')
            .trim()
            .to_owned();
            if !decoded.is_empty() {
                out.insert(decoded.to_lowercase());
            }
        }
    }
    let mut out: Vec<_> = out.into_iter().collect();
    out.sort();
    out
}

trait Pipe: Sized {
    fn pipe<R>(self, f: impl FnOnce(Self) -> R) -> R {
        f(self)
    }
}
impl<T> Pipe for T {}

/// Whether a document-referenced font family lacks installed coverage.
pub fn should_show_font_notice(
    ready: &OfficeFontCache,
    names: impl IntoIterator<Item = String>,
) -> bool {
    names.into_iter().any(|name| !ready.contains(name.trim()))
}

/// Font names named by PDF BaseFont entries, with subset prefixes removed.
pub fn font_names_in_pdf(bytes: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(bytes);
    let mut names = HashSet::new();
    let mut rest = text.as_ref();
    while let Some(position) = rest.find("/BaseFont") {
        let after = rest[position + "/BaseFont".len()..].trim_start();
        if let Some(raw) = after.strip_prefix('/') {
            let end = raw
                .find(|character: char| {
                    character.is_whitespace() || matches!(character, '/' | '[' | ']' | '<' | '>')
                })
                .unwrap_or(raw.len());
            let encoded = &raw[..end];
            let without_subset = encoded
                .rsplit_once('+')
                .map(|(_, name)| name)
                .unwrap_or(encoded);
            let base = without_subset.split('-').next().unwrap_or(without_subset);
            if !base.is_empty() {
                names.insert(base.replace("+", " "));
            }
        }
        rest = &after[1.min(after.len())..];
    }
    let mut names: Vec<_> = names.into_iter().collect();
    names.sort();
    names
}

pub struct OfficePreview {
    locale: Locale,
    bytes: Option<Vec<u8>>,
    pdf_document: Option<PdfDocument>,
    font_cache: OfficeFontCache,
    missing_fonts: Vec<String>,
    preference: ZoomPreference,
    failed: bool,
    notice_dismissed: bool,
    intrinsic_width: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OfficeFontNoticeEvent;

impl EventEmitter<OfficeFontNoticeEvent> for OfficePreview {}

impl OfficePreview {
    pub fn new(locale: Locale) -> Self {
        Self {
            locale,
            bytes: None,
            pdf_document: None,
            font_cache: OfficeFontCache::new(),
            missing_fonts: Vec::new(),
            preference: ZoomPreference::FitWidth,
            failed: false,
            notice_dismissed: false,
            intrinsic_width: Some(816.0),
        }
    }

    pub fn set_conversion(&mut self, bytes: Option<Vec<u8>>, preference: ZoomPreference) {
        self.pdf_document = bytes.as_deref().and_then(|bytes| {
            let session = open_pdf(bytes);
            session.document().ok()
        });
        self.failed = bytes.is_some() && self.pdf_document.is_none();
        self.missing_fonts = self
            .pdf_document
            .as_ref()
            .map(|document| self.missing_fonts(document))
            .unwrap_or_default();
        self.bytes = bytes;
        self.preference = preference;
    }

    pub fn set_font_cache(&mut self, cache: OfficeFontCache) {
        self.font_cache = cache;
        self.missing_fonts = self
            .pdf_document
            .as_ref()
            .map(|document| self.missing_fonts(document))
            .unwrap_or_default();
    }

    fn missing_fonts(&self, document: &PdfDocument) -> Vec<String> {
        font_names_in_pdf(document.bytes.as_slice())
            .into_iter()
            .filter(|name| !self.font_cache.contains(name))
            .collect()
    }

    pub fn set_failed(&mut self) {
        self.failed = true;
        self.bytes = None;
        self.pdf_document = None;
        self.missing_fonts.clear();
    }

    pub fn dismiss_notice(&mut self, cx: &mut Context<Self>) {
        self.notice_dismissed = true;
        cx.emit(OfficeFontNoticeEvent);
        cx.notify();
    }

    pub fn effective_zoom(&self, viewport_width: f32) -> f32 {
        match self.preference {
            ZoomPreference::FitWidth => {
                fit_content_width(viewport_width, self.intrinsic_width, 24.0)
            }
            ZoomPreference::Fixed { scale } => clamp_document_zoom(scale),
        }
    }
}

impl Render for OfficePreview {
    fn render(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl dsh_ui_prelude::gpui::IntoElement {
        let copy = DocumentCopy::new(OFFICE_NS, self.locale);
        let palette = cx.theme().palette;
        if self.failed {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p(px(10.0))
                .text_color(palette.alias_label_secondary)
                .child(copy.t("failed"))
                .into_any_element();
        }
        let (Some(_bytes), Some(document)) = (&self.bytes, self.pdf_document.clone()) else {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p(px(10.0))
                .text_color(palette.alias_label_secondary)
                .child(copy.t("loading"))
                .into_any_element();
        };
        let zoom = self.effective_zoom(816.0);
        let mut pages = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .min_w_full()
            .min_h_full()
            .p(px(10.0));
        for page in 1..=document.num_pages {
            let size = document
                .page_size(page)
                .unwrap_or(crate::units::u164c::pdf::PdfPageSize {
                    width: 816.0,
                    height: 1056.0,
                });
            let text = document
                .text_items
                .iter()
                .filter(|item| item.page == page)
                .map(|item| item.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            pages = pages.child(
                div()
                    .mx_auto()
                    .w(px(size.width * zoom))
                    .min_h(px(size.height * zoom))
                    .bg(palette.alias_bg_base)
                    .border_1()
                    .border_color(palette.alias_border_l2)
                    .p(px(16.0))
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(palette.alias_label_dimmed)
                            .child(
                                document
                                    .title
                                    .clone()
                                    .unwrap_or_else(|| copy.t("title").to_string()),
                            ),
                    )
                    .child(div().line_height(px(21.0)).child(text)),
            );
        }
        let mut root = div()
            .size_full()
            .overflow_hidden()
            .bg(palette.alias_bg_document_preview)
            .text_color(palette.alias_label_document_preview)
            .child(
                div()
                    .id("office-preview-scroll")
                    .size_full()
                    .overflow_x_scroll()
                    .overflow_y_scroll()
                    .child(pages),
            );
        if !self.notice_dismissed && !self.missing_fonts.is_empty() {
            root = root.child(
                div()
                    .absolute()
                    .top(px(12.0))
                    .left(px(12.0))
                    .right(px(12.0))
                    .rounded(px(8.0))
                    .bg(palette.alias_bg_layer_2)
                    .border_1()
                    .border_color(palette.alias_border_l2)
                    .p(px(10.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(copy.t("missingFontsTitle"))
                    .child(copy.t("missingFontsDescription"))
                    .child(copy.t_with(
                        "missingFontsCount",
                        &[("count", self.missing_fonts.len().to_string().as_str())],
                    ))
                    .child(
                        div()
                            .id("dismiss-office-font-notice")
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| this.dismiss_notice(cx)))
                            .child(copy.t("closeDetails")),
                    ),
            );
        }
        root.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalized_key_keeps_case_and_content() {
        assert_eq!(normalize_source_key(r"a\./B/../c.docx"), "a/c.docx");
    }

    #[test]
    fn cache_rejects_stale_sources_and_invalidates_renderer() {
        let mut cache = OfficeConversionCache::new(1);
        cache.insert(
            "k".into(),
            ConversionEntry::new(b"new".to_vec(), Some(10), 1),
        );
        assert!(cache.get("k", Some(11), 2).is_none());
        cache.insert(
            "k".into(),
            ConversionEntry::new(b"new".to_vec(), Some(10), 2),
        );
        cache.invalidate_renderer(2);
        assert_eq!(cache.len(), 0);
    }

    #[test]
    fn cancellation_prevents_publication() {
        let guard = ConversionGuard::new();
        guard.cancel();
        assert_eq!(guard.publish(1), Err(ConversionFailure::Cancelled));
    }
}
