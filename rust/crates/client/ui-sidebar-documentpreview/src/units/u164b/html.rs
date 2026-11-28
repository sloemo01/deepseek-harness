//! Static and dependency-aware HTML preview behavior with a native GPUI fallback presentation.
//!
//! The TypeScript product mounts interactive HTML in a sandboxed browser frame. The native
//! rewrite cannot embed that browser; this unit preserves its finite dependency discovery,
//! byte limits, cancellation-visible failure categories, static sanitization outcome, copy,
//! and accessible status structure while rendering the sanitized document natively.

use dsh_ui_prelude::gpui::{
    AnyElement, Context, FontWeight, ParentElement, Render, SharedString, Styled, Window, div,
    prelude::*, px,
};
use dsh_ui_prelude::{ActiveTheme, Locale};

use crate::units::u164a::documents::{HtmlDocument, basic_html_document, decode_text};
use crate::units::u164a::locales::{DocumentCopy, HTML_NS};

pub const MAX_ASSET_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_TOTAL_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_ASSETS: usize = 64;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HtmlAsset {
    pub kind: HtmlAssetKind,
    /// Original HTML attribute, not a Host absolute path.
    pub reference: String,
    pub data: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HtmlAssetKind {
    Script,
    Stylesheet,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct HtmlBundle {
    pub data: Vec<u8>,
    pub assets: Vec<HtmlAsset>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HtmlPackFailure {
    TotalBytes,
    AssetCount,
    AssetBytes,
    Encoding,
    Cancelled,
    Read(String),
}

/// Whether this reference can be read relative to the original document, never the parent application URL.
pub fn relative_html_reference(reference: &str) -> bool {
    if reference.is_empty() || reference.contains('\0') {
        return false;
    }
    if reference.starts_with(|character| matches!(character, '/' | '\\' | '#' | '?')) {
        return false;
    }
    let prefix = reference
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        .collect::<String>();
    !(prefix.len() > 1
        && prefix
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
        && reference[prefix.len()..].starts_with(':'))
}

/// Static declarations discovered without executing or mounting document elements.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HtmlAssetReference {
    pub kind: HtmlAssetKind,
    pub reference: String,
}

/// Collect direct local `.js` classic scripts and `.css` stylesheet links. A base element
/// leaves resolution to the document and suppresses packing, matching `packHtml`.
pub fn scan_html_asset_references(source: &str) -> Vec<HtmlAssetReference> {
    if contains_tag_with_attribute(source, "base", "href") {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (tag, attribute, kind, suffix) in [
        ("script", "src", HtmlAssetKind::Script, ".js"),
        ("link", "href", HtmlAssetKind::Stylesheet, ".css"),
    ] {
        for element in start_tags(source, tag) {
            let Some(reference) = attribute_value(&element, attribute) else {
                continue;
            };
            if kind == HtmlAssetKind::Script {
                let type_value = attribute_value(&element, "type")
                    .unwrap_or_default()
                    .trim()
                    .to_lowercase();
                if !["", "text/javascript", "application/javascript"].contains(&type_value.as_str())
                {
                    continue;
                }
            } else {
                let rel = attribute_value(&element, "rel")
                    .unwrap_or_default()
                    .to_lowercase();
                if !rel.split_whitespace().any(|part| part == "stylesheet") {
                    continue;
                }
            }
            let path = reference
                .split(|character| character == '?' || character == '#')
                .next()
                .unwrap_or(reference.as_str());
            if !relative_html_reference(&reference) || !path.to_lowercase().ends_with(suffix) {
                continue;
            }
            let key = format!("{kind:?}:{reference}");
            if seen.insert(key) {
                out.push(HtmlAssetReference { kind, reference });
            }
        }
    }
    out
}

fn contains_tag_with_attribute(source: &str, tag: &str, attribute: &str) -> bool {
    start_tags(source, tag)
        .iter()
        .any(|element| attribute_value(element, attribute).is_some())
}

fn start_tags(source: &str, wanted: &str) -> Vec<String> {
    let lower = source.to_lowercase();
    let needle = format!("<{wanted}");
    let mut out = Vec::new();
    let mut cursor = 0usize;
    while let Some(pos) = lower[cursor..].find(&needle) {
        let start = cursor + pos;
        let after = start + needle.len();
        let boundary = lower.as_bytes().get(after).copied();
        if !matches!(boundary, Some(b' ' | b'\t' | b'\r' | b'\n' | b'/' | b'>')) {
            cursor = after;
            continue;
        }
        let Some(end) = lower[after..].find('>') else {
            break;
        };
        out.push(source[start..after + end + 1].to_owned());
        cursor = after + end + 1;
    }
    out
}

fn attribute_value(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_lowercase();
    let pos = lower.find(name)?;
    let before = lower[..pos].chars().last()?;
    if !(before.is_whitespace() || before == '<') {
        return None;
    }
    let rest = tag[pos + name.len()..].trim_start();
    let rest = rest.strip_prefix('=')?.trim_start();
    let quote = rest.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    rest[quote.len_utf8()..].find(quote).map(|end| {
        crate::units::u164a::documents::html_entities(
            &rest[quote.len_utf8()..quote.len_utf8() + end],
        )
    })
}

/// Apply pack limits to statically discovered assets. Reads themselves are integration-supplied;
/// this pure step owns deterministic ordering, deduplication and byte accounting.
pub fn finish_html_bundle(
    data: &[u8],
    assets: Vec<(HtmlAssetKind, String, Vec<u8>)>,
) -> Result<HtmlBundle, HtmlPackFailure> {
    let mut total = data.len();
    if total > MAX_TOTAL_BYTES {
        return Err(HtmlPackFailure::TotalBytes);
    }
    if assets.len() > MAX_ASSETS {
        return Err(HtmlPackFailure::AssetCount);
    }
    let mut bundle = HtmlBundle {
        data: data.to_vec(),
        assets: Vec::new(),
    };
    for (kind, reference, bytes) in assets {
        total += bytes.len();
        if bytes.len() > MAX_ASSET_BYTES {
            return Err(HtmlPackFailure::AssetBytes);
        }
        if total > MAX_TOTAL_BYTES {
            return Err(HtmlPackFailure::TotalBytes);
        }
        decode_text(&bytes).map_err(|_| HtmlPackFailure::Encoding)?;
        bundle.assets.push(HtmlAsset {
            kind,
            reference,
            data: bytes,
        });
    }
    decode_text(data).map_err(|_| HtmlPackFailure::Encoding)?;
    Ok(bundle)
}

/// Prepare static content with scripts, external references, forms and nested frames removed.
pub fn create_basic_html_document(data: &[u8]) -> Result<HtmlDocument, HtmlPackFailure> {
    let text = decode_text(data).map_err(|_| HtmlPackFailure::Encoding)?;
    Ok(basic_html_document(&text))
}

pub struct HtmlPreview {
    locale: Locale,
    document: Option<HtmlDocument>,
    failed: bool,
}

impl HtmlPreview {
    pub fn new(locale: Locale) -> Self {
        Self {
            locale,
            document: None,
            failed: false,
        }
    }

    pub fn set_bytes(&mut self, bytes: Option<&[u8]>) {
        self.failed = false;
        self.document = bytes.and_then(|bytes| create_basic_html_document(bytes).ok());
        self.failed = bytes.is_some() && self.document.is_none();
    }

    pub fn set_failed(&mut self) {
        self.failed = true;
        self.document = None;
    }
}

impl Render for HtmlPreview {
    fn render(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl dsh_ui_prelude::gpui::IntoElement {
        let copy = DocumentCopy::new(HTML_NS, self.locale);
        let palette = cx.theme().palette;
        if self.failed {
            return div()
                .size_full()
                .p(px(10.0))
                .text_color(palette.alias_label_secondary)
                .child(copy.t("failed"))
                .into_any_element();
        }
        let Some(document) = &self.document else {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(palette.alias_label_secondary)
                .child(copy.t("loading"))
                .into_any_element();
        };
        html_document_element(document, copy.t("frame"), cx)
    }
}

pub fn html_document_element(
    document: &HtmlDocument,
    frame_label: SharedString,
    cx: &mut Context<HtmlPreview>,
) -> AnyElement {
    let palette = cx.theme().palette;
    let mut body = div()
        .flex()
        .flex_col()
        .w_full()
        .min_h_full()
        .max_w(px(860.0))
        .mx_auto()
        .p(px(24.0))
        .gap(px(14.0))
        .bg(palette.alias_bg_base)
        .text_color(palette.alias_label_primary);
    if let Some(title) = &document.title {
        body = body.child(
            div()
                .text_size(px(24.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.clone()),
        );
    }
    if document.text.is_empty() {
        body = body.child(
            div()
                .text_color(palette.alias_label_secondary)
                .child(frame_label),
        );
    } else {
        body = body.child(div().line_height(px(24.0)).child(document.text.clone()));
    }
    if !document.links.is_empty() {
        body = body.child(div().flex().flex_col().gap(px(4.0)).children(
            document.links.iter().map(|(href, _)| {
                div()
                    .text_color(palette.alias_link)
                    .child(href.clone())
                    .into_any_element()
            }),
        ));
    }
    div()
        .id("html-preview-scroll")
        .size_full()
        .overflow_y_scroll()
        .child(body)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_only_direct_relative_scripts_and_stylesheets() {
        let refs = scan_html_asset_references(
            r#"<script src="app.js"></script><script type="module" src="m.js"></script><link rel="stylesheet" href="x.css?1"><link href="/root.css" rel="stylesheet">"#,
        );
        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0].reference, "app.js");
        assert_eq!(refs[1].reference, "x.css?1");
    }

    #[test]
    fn bundle_enforces_limits_and_utf8() {
        assert!(
            finish_html_bundle(
                b"<p>x</p>",
                vec![(HtmlAssetKind::Script, "a.js".into(), b"x".to_vec())]
            )
            .is_ok()
        );
        assert!(
            finish_html_bundle(
                b"<p>x</p>",
                vec![(HtmlAssetKind::Script, "a.js".into(), vec![0xff])]
            )
            .is_err()
        );
    }
}
