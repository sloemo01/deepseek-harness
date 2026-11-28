//! Document decoding and renderer-local models.
//!
//! These implementations are framework-free and own the deterministic parts of
//! text, Markdown, HTML, spreadsheet, image and PDF preview behavior. Host or
//! renderer processes supply heavyweight conversions; cancellation and cache
//! coordination stay behind narrow facades.

use std::collections::{BTreeMap, HashMap};

use crate::units::u164a::model::ExcelLimits;
use crate::units::u164a::store::TextPage;

#[derive(Clone, Debug, PartialEq)]
pub struct LoadedPage {
    pub offset: usize,
    pub text: String,
    pub lines: usize,
}

pub fn lines_of(page: &TextPage) -> Vec<&str> {
    if page.lines == 0 {
        Vec::new()
    } else {
        page.text.split('\n').collect()
    }
}

pub fn loaded_pages(pages: &std::collections::HashMap<usize, TextPage>) -> Vec<LoadedPage> {
    let mut pages: Vec<_> = pages
        .iter()
        .map(|(offset, page)| LoadedPage {
            offset: *offset,
            text: page.text.clone(),
            lines: page.lines as usize,
        })
        .collect();
    pages.sort_by_key(|page| page.offset);
    pages
}

pub fn last_line_loaded(pages: &[LoadedPage]) -> usize {
    pages
        .last()
        .map_or(0, |page| page.offset + page.lines.saturating_sub(1))
}

/// Split leading YAML frontmatter without parsing YAML. Only `---` on the
/// first line (after an optional BOM) opens it; the first closing `---` or
/// `...` line closes it. Unterminated blocks are body text.
pub fn split_frontmatter(text: &str) -> Option<(String, &str)> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let first_end = text.find('\n')?;
    let first = text[..first_end].trim_end_matches('\r');
    if first.trim_end_matches([' ', '\t']) != "---" {
        return None;
    }
    let mut cursor = first_end + 1;
    let mut line_start = cursor;
    while cursor <= text.len() {
        let end = text[line_start..]
            .find('\n')
            .map_or(text.len(), |pos| line_start + pos);
        let line = &text[line_start..end];
        let trimmed = line.trim_end_matches('\r').trim_end_matches([' ', '\t']);
        if trimmed == "---" || trimmed == "..." {
            let source = &text[first_end + 1..line_start];
            let body_start = if end == text.len() { end } else { end + 1 };
            return Some((
                source.trim_end_matches(['\r', '\n']).to_owned(),
                &text[body_start..],
            ));
        }
        if end == text.len() {
            break;
        }
        cursor = end + 1;
        line_start = cursor;
    }
    None
}

/// Human-facing scalar frontmatter fields. Nested YAML stays out of the field
/// strip, matching the product's conservative display of simple key/value metadata.
pub fn frontmatter_fields(source: &str) -> Vec<(String, String)> {
    source
        .lines()
        .filter_map(|line| {
            if line.starts_with([' ', '\t']) || line.trim_start().starts_with('#') {
                return None;
            }
            let (key, value) = line.split_once(':')?;
            let key = key.trim();
            if key.is_empty() {
                return None;
            }
            Some((
                key.to_owned(),
                value.trim().trim_matches('"').trim_matches('\'').to_owned(),
            ))
        })
        .collect()
}

/// Resolve a Markdown image reference against the document directory without
/// escaping through `..` normalization ambiguity. External/data/blob URLs are unchanged.
pub fn resolve_markdown_image(document_path: &str, reference: &str) -> String {
    if reference.contains("://")
        || reference.starts_with("data:")
        || reference.starts_with("blob:")
        || reference.starts_with('#')
        || reference.starts_with('/')
    {
        return reference.to_owned();
    }
    let base = document_path
        .rsplit_once(['/', '\\'])
        .map_or("", |(base, _)| base);
    let mut parts: Vec<&str> = base
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .collect();
    for part in reference.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    let rooted = document_path.starts_with('/') || reference.starts_with('/');
    format!("{}{}", if rooted { "/" } else { "" }, parts.join("/"))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextEncoding {
    Utf8,
    Utf16Le,
    Utf16Be,
}

pub fn detect_encoding(bytes: &[u8]) -> TextEncoding {
    if bytes.starts_with(&[0xff, 0xfe]) {
        TextEncoding::Utf16Le
    } else if bytes.starts_with(&[0xfe, 0xff]) {
        TextEncoding::Utf16Be
    } else {
        TextEncoding::Utf8
    }
}

/// Decode UTF-8 or BOM-marked UTF-16 strictly. UTF-16 output excludes the BOM.
pub fn decode_text(bytes: &[u8]) -> Result<String, DecodeFailure> {
    match detect_encoding(bytes) {
        TextEncoding::Utf8 => {
            String::from_utf8(bytes.to_vec()).map_err(|_| DecodeFailure::Encoding)
        }
        TextEncoding::Utf16Le | TextEncoding::Utf16Be => {
            let be = detect_encoding(bytes) == TextEncoding::Utf16Be;
            let body = &bytes[2.min(bytes.len())..];
            if body.len() % 2 != 0 {
                return Err(DecodeFailure::Encoding);
            }
            let units: Vec<u16> = body
                .chunks_exact(2)
                .map(|pair| {
                    if be {
                        u16::from_be_bytes([pair[0], pair[1]])
                    } else {
                        u16::from_le_bytes([pair[0], pair[1]])
                    }
                })
                .collect();
            String::from_utf16(&units).map_err(|_| DecodeFailure::Encoding)
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DecodeFailure {
    Encoding,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DelimitedFormat {
    Csv,
    Tsv,
}

/// RFC-4180-style delimited parse preserving every field as literal text. It
/// supports quoted quotes, CR/LF inside quotes, and mixed line endings without
/// type inference or implicit row dropping.
pub fn parse_delimited(
    text: &str,
    format: DelimitedFormat,
) -> Result<Vec<Vec<String>>, DelimitedFailure> {
    let delimiter = match format {
        DelimitedFormat::Csv => ',',
        DelimitedFormat::Tsv => '\t',
    };
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut chars = text.chars().peekable();
    let mut quoted = false;
    let mut at_field_start = true;
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    field.push('"');
                    chars.next();
                } else {
                    quoted = false;
                }
            } else {
                field.push(c);
            }
            continue;
        }
        if c == '"' && at_field_start {
            quoted = true;
            at_field_start = false;
        } else if c == delimiter {
            row.push(std::mem::take(&mut field));
            at_field_start = true;
        } else if c == '\n' || c == '\r' {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            row.push(std::mem::take(&mut field));
            rows.push(std::mem::take(&mut row));
            at_field_start = true;
        } else {
            field.push(c);
            at_field_start = false;
        }
    }
    if quoted {
        return Err(DelimitedFailure::Invalid);
    }
    if !field.is_empty() || !row.is_empty() || !at_field_start {
        row.push(field);
        rows.push(row);
    }
    Ok(rows)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DelimitedFailure {
    Invalid,
    TooLarge,
    Encoding,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExcelCell {
    pub row: usize,
    pub column: usize,
    pub value: String,
    pub format: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExcelSheet {
    pub id: String,
    pub name: String,
    pub order: usize,
    pub hidden: bool,
    pub rows: usize,
    pub columns: usize,
    pub cells: BTreeMap<(usize, usize), ExcelCell>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExcelPreview {
    pub sheets: Vec<ExcelSheet>,
    pub missing_results: usize,
    pub unsupported_features: Vec<String>,
}

pub fn convert_delimited(
    bytes: &[u8],
    format: DelimitedFormat,
    limits: ExcelLimits,
) -> Result<ExcelPreview, DelimitedFailure> {
    if bytes.len() > limits.max_bytes {
        return Err(DelimitedFailure::TooLarge);
    }
    let text = decode_text(bytes).map_err(|_| DelimitedFailure::Encoding)?;
    let rows = parse_delimited(&text, format)?;
    let width = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let height = rows.len().max(1);
    if width * height > limits.max_cells {
        return Err(DelimitedFailure::TooLarge);
    }
    let mut cells = BTreeMap::new();
    for (r, row) in rows.iter().enumerate() {
        for (c, value) in row.iter().enumerate() {
            cells.insert(
                (r, c),
                ExcelCell {
                    row: r,
                    column: c,
                    value: value.clone(),
                    format: Some("@".into()),
                },
            );
        }
    }
    Ok(ExcelPreview {
        sheets: vec![ExcelSheet {
            id: "1".into(),
            name: match format {
                DelimitedFormat::Csv => "CSV".into(),
                DelimitedFormat::Tsv => "TSV".into(),
            },
            order: 0,
            hidden: false,
            rows: height,
            columns: width,
            cells,
        }],
        missing_results: 0,
        unsupported_features: vec![],
    })
}

/// Spreadsheet display formatting for the scalar values Fortune Sheet exposes.
pub fn format_cell(value: &str, format: Option<&str>) -> String {
    match format {
        Some("@") | None => value.to_owned(),
        Some("0%") => value
            .parse::<f64>()
            .map(|v| format!("{}%", (v * 100.0).round()))
            .unwrap_or_else(|_| value.to_owned()),
        Some(fmt) if fmt.contains("0.00") => value
            .parse::<f64>()
            .map(|v| format!("{v:.2}"))
            .unwrap_or_else(|_| value.to_owned()),
        _ => value.to_owned(),
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HtmlDocument {
    pub title: Option<String>,
    pub text: String,
    pub links: Vec<(String, String)>,
    pub images: Vec<String>,
    pub assets: HashMap<String, Vec<u8>>,
}

pub fn html_entities(input: &str) -> String {
    input
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// Extract readable HTML presentation data without executing or embedding the document.
pub fn basic_html_document(source: &str) -> HtmlDocument {
    let mut title = None;
    let lower = source.to_lowercase();
    if let (Some(start), Some(end)) = (lower.find("<title"), lower.find("</title>")) {
        if let Some(open_end) = source[start..end].find('>') {
            title = Some(html_entities(source[start + open_end + 1..end].trim()));
        }
    }
    let mut text = String::new();
    let mut links = Vec::new();
    let mut images = Vec::new();
    let mut in_tag = false;
    let mut script_depth = 0usize;
    let mut current = String::new();
    let mut chars = source.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '<' {
            in_tag = true;
            current.clear();
            continue;
        }
        if in_tag {
            if c == '>' {
                let tag = current.trim().to_lowercase();
                if tag.starts_with("script") && !tag.starts_with("/") {
                    script_depth += 1;
                }
                if tag.starts_with("/script") {
                    script_depth = script_depth.saturating_sub(1);
                }
                if matches!(
                    tag.as_str(),
                    "p" | "div" | "br" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
                ) && !text.ends_with('\n')
                {
                    text.push('\n');
                }
                if tag.starts_with("a ") || tag.starts_with("a\t") {
                    if let Some(href) = attribute_value(&current, "href") {
                        links.push((href, String::new()));
                    }
                }
                if tag.starts_with("img ") || tag.starts_with("img\t") {
                    if let Some(src) = attribute_value(&current, "src") {
                        images.push(src);
                    }
                }
                in_tag = false;
            } else {
                current.push(c);
            }
            continue;
        }
        if script_depth == 0 {
            text.push(c);
        }
    }
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    HtmlDocument {
        title,
        text: html_entities(&collapsed),
        links,
        images,
        assets: HashMap::new(),
    }
}

fn attribute_value(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_lowercase();
    let pos = lower.find(name)?;
    let rest = &tag[pos + name.len()..];
    let rest = rest.trim_start().strip_prefix('=')?.trim_start();
    let quote = rest.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    rest[1..]
        .find(quote)
        .map(|end| html_entities(&rest[1..1 + end]))
}

/// A relative resource reference inside an HTML archive/path.
pub fn read_relative(base: &str, reference: &str) -> Option<String> {
    if reference.contains("://") || reference.starts_with("data:") {
        return Some(reference.to_owned());
    }
    if reference.starts_with("javascript:") || reference.starts_with('#') {
        return None;
    }
    Some(resolve_markdown_image(base, reference))
}

/// Shared fixed document scale limits, incremental step, and menu choices.
pub const DOCUMENT_ZOOM_MINIMUM: f32 = 0.25;
pub const DOCUMENT_ZOOM_MAXIMUM: f32 = 4.0;
pub const DOCUMENT_ZOOM_STEP: f32 = 0.25;
pub const DOCUMENT_ZOOM_PRESETS: &[f32] = &[0.25, 0.5, 1.0, 1.5, 2.0];

pub fn clamp_document_zoom(scale: f32) -> f32 {
    scale.clamp(DOCUMENT_ZOOM_MINIMUM, DOCUMENT_ZOOM_MAXIMUM)
}

/// Actual-size scale that only shrinks content wider than the viewport.
pub fn fit_width_zoom(
    viewport_width: f32,
    intrinsic_width: Option<f32>,
    horizontal_inset: f32,
) -> f32 {
    match intrinsic_width {
        Some(width) if width > 0.0 => {
            (1.0f32).min((1.0f32).max(viewport_width - horizontal_inset) / width)
        }
        _ => 1.0,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ImageSize {
    pub width: f32,
    pub height: f32,
}

/// Fit a bitmap into a viewport, preserving aspect ratio. Zero or unknown
/// dimensions fall back to actual size rather than collapsing the image.
pub fn fit_image(natural: ImageSize, viewport: ImageSize) -> ImageSize {
    if natural.width <= 0.0 || natural.height <= 0.0 {
        return natural;
    }
    let scale = (viewport.width / natural.width)
        .min(viewport.height / natural.height)
        .min(1.0);
    if scale <= 0.0 || !scale.is_finite() {
        natural
    } else {
        ImageSize {
            width: natural.width * scale,
            height: natural.height * scale,
        }
    }
}

/// Clamp pan offsets for a scaled image in one viewport.
pub fn clamp_pan(x: f32, y: f32, content: ImageSize, viewport: ImageSize) -> (f32, f32) {
    let clamp_axis = |value: f32, content: f32, viewport: f32| {
        let overflow = (content - viewport).max(0.0) / 2.0;
        value.clamp(-overflow, overflow)
    };
    (
        clamp_axis(x, content.width, viewport.width),
        clamp_axis(y, content.height, viewport.height),
    )
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PdfProbe {
    pub pages: usize,
    pub title: Option<String>,
    pub encrypted: bool,
    pub linearized: bool,
    pub text_spans: Vec<String>,
}

/// Probe a PDF without evaluating it. This supplies page count and metadata for
/// native presentation while a renderer process owns faithful rasterization.
pub fn probe_pdf(bytes: &[u8]) -> PdfProbe {
    let text = String::from_utf8_lossy(bytes);
    let pages = text
        .matches("/Type /Page")
        .count()
        .max(text.matches("/Type/Page").count());
    let title = text.find("/Title").and_then(|pos| {
        let rest = &text[pos + 6..];
        let start = rest.find('(')? + 1;
        let end = rest[start..].find(')')?;
        Some(pdf_unescape(&rest[start..start + end]))
    });
    PdfProbe {
        pages,
        title,
        encrypted: text.contains("/Encrypt"),
        linearized: text.contains("/Linearized"),
        text_spans: extract_pdf_text_spans(&text),
    }
}

fn pdf_unescape(input: &str) -> String {
    let mut out = String::new();
    let mut chars = input.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

fn extract_pdf_text_spans(source: &str) -> Vec<String> {
    let mut spans = Vec::new();
    let mut rest = source;
    while let Some(pos) = rest.find('(') {
        let after = &rest[pos + 1..];
        let Some(end) = after.find(')') else {
            break;
        };
        let candidate = &after[..end];
        let suffix = &after[end..after.len().min(end + 8)];
        if suffix.starts_with(")Tj")
            || suffix.starts_with(") Tj")
            || suffix.starts_with(")'")
            || suffix.starts_with(")\"")
        {
            let value = pdf_unescape(candidate);
            if !value.trim().is_empty() {
                spans.push(value);
            }
        }
        rest = &after[end..];
    }
    spans
}

/// Bounded successful Office conversion results. Freshness keys are supplied
/// by the integration cache; this eviction logic is exact and independently testable.
#[derive(Clone, Debug, Default)]
pub struct OfficeReadyCache {
    entries: BTreeMap<String, (usize, Vec<u8>)>,
    bytes: usize,
    order: u64,
    recency: HashMap<String, u64>,
}

impl OfficeReadyCache {
    pub fn retain(&mut self, key: String, bytes: Vec<u8>, max_entries: usize, max_bytes: usize) {
        if let Some((_, old)) = self.entries.remove(&key) {
            self.bytes -= old.len();
        }
        let size = bytes.len();
        if size > max_bytes {
            return;
        }
        while self.entries.len() >= max_entries || self.bytes + size > max_bytes {
            let Some((oldest, _)) = self
                .entries
                .iter()
                .min_by_key(|(key, _)| self.recency.get(*key).copied().unwrap_or(0))
                .map(|(k, v)| (k.clone(), v.clone()))
            else {
                break;
            };
            if let Some((_, old)) = self.entries.remove(&oldest) {
                self.bytes -= old.len();
            }
            self.recency.remove(&oldest);
        }
        self.order += 1;
        self.recency.insert(key.clone(), self.order);
        self.entries.insert(key, (size, bytes));
        self.bytes += size;
    }

    pub fn get(&mut self, key: &str) -> Option<&[u8]> {
        self.order += 1;
        self.recency.insert(key.to_owned(), self.order);
        self.entries.get(key).map(|(_, bytes)| bytes.as_slice())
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

/// Stable cache key of renderer generation, session authorization, path, and version.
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
    fn frontmatter_requires_closing_delimiter() {
        let (yaml, body) = split_frontmatter("\u{feff}---\ntitle: Test\n---\n# Hi").unwrap();
        assert_eq!(yaml, "title: Test");
        assert_eq!(body, "# Hi");
        assert!(split_frontmatter("---\nopen").is_none());
    }

    #[test]
    fn csv_preserves_literals_quotes_and_empty_rows() {
        let rows = parse_delimited("a,\"b\n\"\"x\"\"\"\n\n1,", DelimitedFormat::Csv).unwrap();
        assert_eq!(rows[0], vec!["a", "b\n\"x\""]);
        assert_eq!(rows[1], vec![""]);
        assert_eq!(rows[2], vec!["1", ""]);
    }

    #[test]
    fn office_cache_evicts_lru_by_bytes_and_entries() {
        let mut cache = OfficeReadyCache::default();
        cache.retain("a".into(), vec![1; 10], 2, 15);
        cache.retain("b".into(), vec![1; 5], 2, 15);
        cache.get("a");
        cache.retain("c".into(), vec![1; 5], 2, 15);
        assert!(cache.get("a").is_some());
        assert!(cache.get("b").is_none());
    }
}
