//! Untrusted Markdown presentation, including streaming state and URL policy.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use dsh_ui_prelude::gpui::{
    AnyElement, App, ElementId, FontStyle, FontWeight, HighlightStyle, InteractiveText,
    SharedString, StrikethroughStyle, StyledText, UnderlineStyle, Window, div, img, px,
};
use dsh_ui_prelude::markdown::{MarkdownKind, MarkdownNode, StreamingMarkdown, Tag, parse};
use dsh_ui_prelude::{ActiveTheme, FluentBuilder, IntoElement, ParentElement, Styled, StyledImage};

use super::diff::{DiffRowKind, HighlightSpan, is_diff_fence_language, parse_diff_fence};
use super::plain_text::{decode_raw_html_mode, encode_raw_html};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MarkdownCodeLabels {
    pub copy_label: String,
    pub copied_label: String,
    pub toolbar_labels: Option<crate::units::u131a::CodeToolbarLabels>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MarkdownLabels {
    pub code: MarkdownCodeLabels,
    pub footnotes: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MarkdownVariant {
    #[default]
    Body,
    Compact,
}

pub type MarkdownLinkHandler = Rc<dyn Fn(String, &mut Window, &mut App)>;
pub type MarkdownOpenHandler = Rc<dyn Fn(&mut Window, &mut App)>;
pub type MarkdownPathImages = Rc<dyn Fn(&str) -> Option<String>>;

#[derive(Clone)]
pub struct MarkdownFileMention {
    pub label: String,
    pub title: String,
    pub open: MarkdownOpenHandler,
}

pub type MarkdownFileMentions = Rc<dyn Fn(&str) -> Option<MarkdownFileMention>>;

/// Owner-provided Shiki-equivalent token projection. Outer rows are source lines;
/// `color` accepts `#rgb`/`#rrggbb`/`#rrggbbaa` and invalid colors fall back to theme text.
pub type MarkdownSyntaxHighlighter =
    Rc<dyn Fn(&str, Option<&str>) -> Option<Vec<Vec<HighlightSpan>>>>;

#[derive(Clone)]
pub struct LinkSpan {
    pub range: Range<usize>,
    pub destination: String,
    pub title: String,
    pub action: Option<MarkdownOpenHandler>,
}

#[derive(Clone, Default)]
pub struct InlineMarkdown {
    pub text: String,
    pub highlights: Vec<(Range<usize>, HighlightStyle)>,
    pub links: Vec<LinkSpan>,
}

/// Whether a filesystem prefix makes a Markdown destination unambiguously local.
pub fn is_explicit_file_path(value: &str) -> bool {
    let bytes = value.as_bytes();
    if value.starts_with('/') || value.starts_with('\\') {
        return true;
    }
    if value.starts_with("./")
        || value.starts_with(".\\")
        || value.starts_with("../")
        || value.starts_with("..\\")
    {
        return true;
    }
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'/' || bytes[2] == b'\\')
}

fn url_scheme(value: &str) -> Option<String> {
    let end = value.find(':')?;
    if end == 0
        || !value[..end]
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '.'))
    {
        return None;
    }
    if value[..end].chars().next()?.is_ascii_alphabetic() {
        Some(value[..end].to_ascii_lowercase())
    } else {
        None
    }
}

/// Normalize a URI enough for scheme and route security decisions without
/// silently accepting embedded ASCII whitespace or control characters.
pub fn normalize_uri(value: &str) -> String {
    value
        .chars()
        .filter(|ch| !matches!(ch, '\t' | '\n' | '\r'))
        .collect()
}

/// External links reject executable and embedded-document protocols. Relative
/// and fragment-only destinations are inert in the native renderer.
pub fn sanitize_url(url: &str) -> String {
    if is_explicit_file_path(url) {
        return String::new();
    }
    let Some(scheme) = url_scheme(url) else {
        return String::new();
    };
    if matches!(scheme.as_str(), "javascript" | "vbscript" | "data" | "blob") {
        String::new()
    } else {
        url.to_owned()
    }
}

pub fn remote_image_url(url: &str) -> Option<String> {
    matches!(url_scheme(url)?.as_str(), "http" | "https").then(|| url.to_owned())
}

pub const DESKTOP_MEDIA_ROUTES: [&str; 3] = [
    "dsh-app://app/api/file?",
    "dsh-app://app/api/plugin-market/detail-file?",
    "dsh-app://app/api/plugin-manager/detail-file?",
];

pub fn vocabulary_image_url(url: &str) -> Option<String> {
    if let Some(scheme) = url_scheme(url) {
        if matches!(scheme.as_str(), "http" | "https" | "blob" | "data") {
            return Some(url.to_owned());
        }
    }
    DESKTOP_MEDIA_ROUTES
        .iter()
        .any(|route| url.starts_with(route))
        .then(|| url.to_owned())
}

/// Tag a Host file-route image URL with its mount's load number.
pub fn fresh_image_url(url: &str, load: u64) -> String {
    let Some(scheme_end) = url.find("://") else {
        return url.to_owned();
    };
    let after_host = &url[scheme_end + 3..];
    let Some(slash) = after_host.find('/') else {
        return url.to_owned();
    };
    let path_end = after_host[slash..]
        .find(['?', '#'])
        .map_or(after_host.len(), |index| slash + index);
    if !after_host[slash..path_end].ends_with("/api/file") {
        return url.to_owned();
    }
    let fragment_at = url.find('#');
    let without_fragment = fragment_at.map_or(url, |index| &url[..index]);
    let fragment = fragment_at.map_or("", |index| &url[index..]);
    let separator = if without_fragment.contains('?') {
        "&"
    } else {
        "?"
    };
    format!("{without_fragment}{separator}load={load}{fragment}")
}

pub fn image_source(
    url: &str,
    path_images: Option<&MarkdownPathImages>,
    load: u64,
) -> Option<String> {
    let normalized = normalize_uri(url);
    let sanitized = sanitize_url(&normalized);
    if let Some(remote) = remote_image_url(&sanitized) {
        return Some(remote);
    }
    let rewritten = path_images.and_then(|resolve| resolve(url))?;
    let allowed = vocabulary_image_url(&rewritten)?;
    Some(fresh_image_url(&allowed, load))
}

/// One decoded local Markdown file destination and its optional first line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkdownFileLink {
    pub path: String,
    pub line: Option<u64>,
}

fn percent_decode_path(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'%' {
            decoded.push(bytes[at]);
            at += 1;
            continue;
        }
        if at + 2 >= bytes.len() {
            return None;
        }
        let hex = |byte: u8| -> Option<u8> {
            match byte {
                b'0'..=b'9' => Some(byte - b'0'),
                b'a'..=b'f' => Some(byte - b'a' + 10),
                b'A'..=b'F' => Some(byte - b'A' + 10),
                _ => None,
            }
        };
        decoded.push(hex(bytes[at + 1])? * 16 + hex(bytes[at + 2])?);
        at += 3;
    }
    String::from_utf8(decoded).ok()
}

fn decimal_suffix(destination: &str) -> Option<(&str, u64, Option<u64>)> {
    for (colon, _) in destination.match_indices(':') {
        let suffix = &destination[colon + 1..];
        if suffix.is_empty() || !suffix.as_bytes()[0].is_ascii_digit() {
            continue;
        }
        let numeric = |part: &str| {
            if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
                None
            } else {
                part.parse::<u64>().ok()
            }
        };
        if let Some(line) = numeric(suffix) {
            return Some((&destination[..colon], line, None));
        }
        if let Some((first, last)) = suffix.split_once('-')
            && let (Some(line), Some(end)) = (numeric(first), numeric(last))
        {
            return Some((&destination[..colon], line, Some(end)));
        }
        if let Some((first, column)) = suffix.split_once(':')
            && numeric(first).is_some()
            && numeric(column).is_some()
        {
            return numeric(first).map(|line| (&destination[..colon], line, None));
        }
    }
    None
}

/// Decode an explicit local file destination with `#Lx[-Ly]` or `:x[-y]`,
/// `:x:y` suffixes. Query-bearing, fragment-only, malformed-percent, control,
/// and non-file absolute URLs are rejected exactly at this boundary.
pub fn parse_file_link(value: &str) -> Option<MarkdownFileLink> {
    let hash = value.find('#');
    let destination = hash.map_or(value, |index| &value[..index]);
    if destination.contains('?') {
        return None;
    }
    let mut path = percent_decode_path(destination)?;
    if path.is_empty() || path.chars().any(|ch| ch.is_control() || ch == '\u{7f}') {
        return None;
    }
    if !is_explicit_file_path(&path) && url_scheme(&path).is_some() {
        return None;
    }
    let mut line = None;
    if hash.is_none()
        && let Some((base, first, end)) = decimal_suffix(destination)
    {
        if let Some(base) = percent_decode_path(base) {
            path = base;
        }
        let final_line = end.unwrap_or(first);
        if first >= 1 && final_line >= first {
            line = Some(first);
        }
    } else if let Some(hash) = hash {
        let fragment = &value[hash + 1..];
        if let Some(body) = fragment.strip_prefix('L') {
            let parsed = match body.split_once("-L") {
                Some((first, end)) => match (first.parse::<u64>(), end.parse::<u64>()) {
                    (Ok(first), Ok(end)) => Some((first, end)),
                    _ => None,
                },
                None => body.parse::<u64>().ok().map(|first| (first, first)),
            };
            if let Some((first, end)) = parsed
                && first >= 1
                && end >= first
            {
                line = Some(first);
            }
        }
    }
    if path.is_empty() {
        return None;
    }
    Some(MarkdownFileLink { path, line })
}

/// The complete inline-code value when it is exactly an absolute HTTP(S) URL.
pub fn inline_code_http_url(value: &str) -> Option<&str> {
    if value.trim() != value {
        return None;
    }
    matches!(url_scheme(value)?.as_str(), "http" | "https").then_some(value)
}

fn push_inline(
    nodes: &[MarkdownNode],
    out: &mut InlineMarkdown,
    style: HighlightStyle,
    palette: &dsh_ui_prelude::theme::Palette,
    file_mentions: Option<&MarkdownFileMentions>,
    in_link: bool,
) {
    for node in nodes {
        let start = out.text.len();
        match &node.kind {
            MarkdownKind::Text(text) => out.text.push_str(text),
            MarkdownKind::InlineCode(code) => {
                let value = code
                    .replace("\r\n", " ")
                    .replace('\r', " ")
                    .replace('\n', " ");
                out.text.push_str(&value);
                let end = out.text.len();
                let mut code_style = HighlightStyle {
                    background_color: Some(palette.alias_markdown_inline_code.into()),
                    ..style
                };
                let mut action = None;
                let mut destination = String::new();
                if let Some(url) = inline_code_http_url(&value) {
                    code_style.color = Some(palette.alias_link.into());
                    destination = url.to_owned();
                } else if !in_link
                    && let Some(mention) = file_mentions.and_then(|mentions| mentions(&value))
                {
                    code_style.color = Some(palette.alias_link.into());
                    code_style.underline = Some(UnderlineStyle {
                        color: Some(palette.alias_link.into()),
                        thickness: px(1.0),
                        wavy: false,
                    });
                    destination = mention.title.clone();
                    action = Some(mention.open.clone());
                }
                out.highlights.push((start..end, code_style));
                if !destination.is_empty() {
                    out.links.push(LinkSpan {
                        range: start..end,
                        destination,
                        title: String::new(),
                        action,
                    });
                }
                continue;
            }
            MarkdownKind::SoftBreak | MarkdownKind::HardBreak => out.text.push('\n'),
            MarkdownKind::Rule => out.text.push_str("───"),
            MarkdownKind::TaskMarker(checked) => {
                out.text.push_str(if *checked { "☑ " } else { "☐ " })
            }
            MarkdownKind::FootnoteReference(name) => {
                out.text.push('[');
                out.text.push_str(name);
                out.text.push(']');
            }
            MarkdownKind::CodeBlock { text, .. } => out.text.push_str(text),
            MarkdownKind::Container(tag) => {
                let mut nested = style;
                let mut link = None;
                match tag {
                    Tag::Strong => nested.font_weight = Some(FontWeight::SEMIBOLD),
                    Tag::Emphasis => nested.font_style = Some(FontStyle::Italic),
                    Tag::Strikethrough => {
                        nested.strikethrough = Some(StrikethroughStyle {
                            thickness: px(1.0),
                            color: None,
                        })
                    }
                    Tag::Link {
                        dest_url, title, ..
                    } => {
                        let destination = sanitize_url(&normalize_uri(dest_url));
                        if !destination.is_empty() {
                            nested.color = Some(palette.alias_link.into());
                            nested.underline = Some(UnderlineStyle {
                                color: Some(palette.alias_link.into()),
                                thickness: px(1.0),
                                wavy: false,
                            });
                            link = Some((destination, title.to_string()));
                        }
                    }
                    _ => {}
                }
                push_inline(
                    &node.children,
                    out,
                    nested,
                    palette,
                    file_mentions,
                    in_link || matches!(tag, Tag::Link { .. }),
                );
                if let Some((destination, title)) = link {
                    let end = out.text.len();
                    if end > start {
                        out.links.push(LinkSpan {
                            range: start..end,
                            destination,
                            title,
                            action: None,
                        });
                    }
                }
                continue;
            }
        }
        let end = out.text.len();
        if end > start && style != HighlightStyle::default() {
            out.highlights.push((start..end, style));
        }
    }
}

pub fn inline_markdown(
    nodes: &[MarkdownNode],
    palette: &dsh_ui_prelude::theme::Palette,
) -> InlineMarkdown {
    inline_markdown_with_file_mentions(nodes, palette, None)
}

pub fn inline_markdown_with_file_mentions(
    nodes: &[MarkdownNode],
    palette: &dsh_ui_prelude::theme::Palette,
    file_mentions: Option<&MarkdownFileMentions>,
) -> InlineMarkdown {
    let mut out = InlineMarkdown::default();
    push_inline(
        nodes,
        &mut out,
        HighlightStyle::default(),
        palette,
        file_mentions,
        false,
    );
    out.highlights
        .sort_by_key(|(range, _)| (range.start, range.end));
    out
}

static IMAGE_LOADS: AtomicU64 = AtomicU64::new(0);

fn next_image_load() -> u64 {
    IMAGE_LOADS.fetch_add(1, Ordering::Relaxed) + 1
}

/// Restore protected raw HTML as literal text after the shared parser has
/// consumed the sentinel-encoded document. Code always decodes back to its
/// authored bytes; prose honors `omit_html`.
fn rewrite_raw_html(
    nodes: &mut [MarkdownNode],
    blocks: &[String],
    tags: &[String],
    omit_html: bool,
) {
    for node in nodes {
        match &mut node.kind {
            MarkdownKind::Text(text) => {
                *text = decode_raw_html_mode(text.clone(), blocks, tags, !omit_html);
            }
            MarkdownKind::InlineCode(text) | MarkdownKind::CodeBlock { text, .. } => {
                *text = decode_raw_html_mode(text.clone(), blocks, tags, true);
            }
            MarkdownKind::Container(_) => {}
            _ => {}
        }
        rewrite_raw_html(&mut node.children, blocks, tags, omit_html);
    }
}

fn markdown_image(
    destination: &str,
    alt: String,
    path_images: Option<&MarkdownPathImages>,
    compact: bool,
    cx: &App,
) -> AnyElement {
    let load = next_image_load();
    let local = parse_file_link(destination).and_then(|file| {
        path_images
            .and_then(|images| images(&file.path))
            .map(|url| fresh_image_url(&url, load))
    });
    let Some(src) = local.or_else(|| image_source(destination, path_images, load)) else {
        return div()
            .text_color(cx.theme().palette.alias_label_tertiary)
            .child(alt)
            .into_any_element();
    };
    div()
        .my(px(if compact { 2.0 } else { 8.0 }))
        .child(
            img(SharedString::from(src))
                .max_w_full()
                .rounded(px(8.0))
                .object_fit(dsh_ui_prelude::gpui::ObjectFit::Contain),
        )
        .into_any_element()
}

fn sole_image(node: &MarkdownNode) -> Option<(String, String)> {
    if !node.children.is_empty()
        && node.children.len() == 1
        && let MarkdownKind::Container(Tag::Image { dest_url, .. }) = &node.children[0].kind
    {
        let alt = inline_text_plain(&node.children[0].children);
        return Some((dest_url.to_string(), alt));
    }
    None
}

fn inline_text_plain(nodes: &[MarkdownNode]) -> String {
    let mut out = String::new();
    for node in nodes {
        match &node.kind {
            MarkdownKind::Text(text) | MarkdownKind::InlineCode(text) => out.push_str(text),
            MarkdownKind::SoftBreak | MarkdownKind::HardBreak => out.push(' '),
            MarkdownKind::CodeBlock { text, .. } => out.push_str(text),
            MarkdownKind::Container(_) => out.push_str(&inline_text_plain(&node.children)),
            _ => {}
        }
    }
    out
}

fn styled_inline(
    inline: InlineMarkdown,
    id: impl Into<dsh_ui_prelude::gpui::ElementId>,
    handler: Option<&MarkdownLinkHandler>,
) -> AnyElement {
    let text = StyledText::new(SharedString::from(inline.text)).with_highlights(inline.highlights);
    if inline.links.is_empty() {
        return text.into_any_element();
    }
    let ranges: Vec<Range<usize>> = inline.links.iter().map(|link| link.range.clone()).collect();
    let destinations: Vec<String> = inline
        .links
        .iter()
        .map(|link| link.destination.clone())
        .collect();
    let actions: Vec<Option<MarkdownOpenHandler>> = inline
        .links
        .iter()
        .map(|link| link.action.clone())
        .collect();
    let handler = handler.cloned();
    InteractiveText::new(id, text)
        .on_click(ranges, move |index, window, cx| {
            if let Some(action) = actions.get(index).and_then(|action| action.as_ref()) {
                action(window, cx);
            } else if let (Some(handler), Some(destination)) = (&handler, destinations.get(index)) {
                handler(destination.clone(), window, cx);
            }
        })
        .into_any_element()
}

fn text_size_for_heading(
    level: dsh_ui_prelude::markdown::HeadingLevel,
    compact: bool,
) -> (f32, f32) {
    if compact {
        return (13.0, 20.0);
    }
    match level {
        dsh_ui_prelude::markdown::HeadingLevel::H1 => (24.0, 32.0),
        dsh_ui_prelude::markdown::HeadingLevel::H2 => (20.0, 28.0),
        dsh_ui_prelude::markdown::HeadingLevel::H3 => (17.0, 24.0),
        dsh_ui_prelude::markdown::HeadingLevel::H4 => (15.0, 22.0),
        _ => (14.0, 24.0),
    }
}

fn diff_code_block(text: &str, compact: bool, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    let diff = parse_diff_fence(text.trim_matches('\n'));
    let mut rows = div().flex().flex_col().py(px(8.0));
    for row in &diff.rows {
        let (foreground, background, marker_color) = match row.kind {
            DiffRowKind::Add => (
                p.alias_label_primary,
                Some(p.alias_file_diff_added_bg),
                Some(p.alias_file_diff_added_marker),
            ),
            DiffRowKind::Del => (
                p.alias_label_primary,
                Some(p.alias_file_diff_deleted_bg),
                Some(p.alias_file_diff_deleted_marker),
            ),
            DiffRowKind::Context => (p.alias_label_secondary, None, None),
            DiffRowKind::Hunk => (p.alias_label_secondary, None, None),
            DiffRowKind::Meta => (p.alias_label_tertiary, None, None),
        };
        let mut line = div()
            .flex()
            .flex_row()
            .w_full()
            .px(px(16.0))
            .min_h(px(if compact { 20.0 } else { 22.0 }))
            .text_color(foreground)
            .child(
                div()
                    .flex_none()
                    .w(px(18.0))
                    .when_some(marker_color, |line, color| line.text_color(color))
                    .child(row.marker.clone()),
            )
            .child(div().flex_1().min_w_0().child(if row.marker.is_empty() {
                row.raw.clone()
            } else {
                row.body.clone()
            }));
        if let Some(background) = background {
            line = line.bg(background);
        }
        rows = rows.child(line);
    }
    rows.into_any_element()
}

fn highlight_color(value: &str) -> Option<dsh_ui_prelude::gpui::Rgba> {
    let hex = value.strip_prefix('#')?;
    if !hex.is_ascii() {
        return None;
    }
    let byte = |part: &str| u32::from_str_radix(part, 16).ok();
    let (r, g, b, a) = match hex.len() {
        3 => {
            let digits: Vec<u32> = hex
                .chars()
                .map(|ch| u32::from_str_radix(&ch.to_string(), 16).ok())
                .collect::<Option<Vec<_>>>()?;
            (digits[0] * 17, digits[1] * 17, digits[2] * 17, 255)
        }
        6 | 8 => (
            byte(&hex[0..2])?,
            byte(&hex[2..4])?,
            byte(&hex[4..6])?,
            if hex.len() == 8 {
                byte(&hex[6..8])?
            } else {
                255
            },
        ),
        _ => return None,
    };
    Some(dsh_ui_prelude::gpui::rgba(
        (r << 24) | (g << 16) | (b << 8) | a,
    ))
}

fn highlighted_code_body(
    text: &str,
    language: Option<&str>,
    highlighter: &MarkdownSyntaxHighlighter,
    compact: bool,
    cx: &App,
) -> Option<AnyElement> {
    let lines = highlighter(text, language)?;
    let p = cx.theme().palette;
    let mut body = div()
        .px(px(16.0))
        .py(px(if compact { 8.0 } else { 16.0 }))
        .font_family("monospace")
        .text_size(px(if compact { 12.0 } else { 13.0 }))
        .line_height(px(if compact { 18.0 } else { 20.0 }))
        .text_color(p.alias_label_primary);
    for line in lines {
        let mut row = div()
            .flex()
            .flex_row()
            .min_h(px(if compact { 18.0 } else { 20.0 }))
            .whitespace_nowrap();
        if line.is_empty() {
            row = row.child(" ");
        }
        for span in line {
            let mut part = div().child(span.text);
            if let Some(color) = span.color.as_deref().and_then(highlight_color) {
                part = part.text_color(color);
            }
            row = row.child(part);
        }
        body = body.child(row);
    }
    Some(body.into_any_element())
}

pub fn code_block(
    info: Option<&str>,
    text: &str,
    labels: Option<&MarkdownLabels>,
    compact: bool,
    cx: &App,
) -> AnyElement {
    code_block_with_highlighter(info, text, labels, compact, None, cx)
}

pub fn code_block_with_highlighter(
    info: Option<&str>,
    text: &str,
    labels: Option<&MarkdownLabels>,
    compact: bool,
    highlighter: Option<&MarkdownSyntaxHighlighter>,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let language = info.and_then(|info| info.split_whitespace().next());
    let body = if is_diff_fence_language(language) {
        diff_code_block(text, compact, cx)
    } else if let Some(highlighter) = highlighter
        && let Some(body) = highlighted_code_body(text, language, highlighter, compact, cx)
    {
        body
    } else {
        div()
            .px(px(16.0))
            .py(px(if compact { 8.0 } else { 16.0 }))
            .font_family("monospace")
            .text_size(px(if compact { 12.0 } else { 13.0 }))
            .line_height(px(if compact { 18.0 } else { 20.0 }))
            .text_color(p.alias_label_primary)
            .whitespace_nowrap()
            .child(text.trim_end_matches('\n').to_owned())
            .into_any_element()
    };
    let title = language
        .filter(|language| !language.is_empty())
        .or(labels.and_then(|labels| labels.code.toolbar_labels.as_ref().map(|_| "")))
        .unwrap_or("text");
    div()
        .flex()
        .flex_col()
        .my(px(if compact { 4.0 } else { 16.0 }))
        .rounded(px(8.0))
        .bg(p.alias_markdown_code_block)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(14.0))
                .py(px(9.0))
                .bg(p.alias_markdown_code_block_banner)
                .rounded_t(px(8.0))
                .text_size(px(11.0))
                .line_height(px(18.0))
                .text_color(p.alias_label_primary)
                .child(div().font_family("monospace").child(title.to_owned()))
                .child(
                    div().text_color(p.alias_label_tertiary).child(
                        labels
                            .map_or("", |labels| labels.code.copy_label.as_str())
                            .to_owned(),
                    ),
                ),
        )
        .child(body)
        .into_any_element()
}

fn markdown_list_item(
    node: &MarkdownNode,
    marker: String,
    handler: Option<&MarkdownLinkHandler>,
    labels: Option<&MarkdownLabels>,
    variant: MarkdownVariant,
    file_mentions: Option<&MarkdownFileMentions>,
    path_images: Option<&MarkdownPathImages>,
    syntax_highlighter: Option<&MarkdownSyntaxHighlighter>,
    cx: &App,
) -> AnyElement {
    let compact = variant == MarkdownVariant::Compact;
    div()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(8.0))
        .child(
            div()
                .flex_none()
                .w(px(18.0))
                .text_size(px(if compact { 13.0 } else { 14.0 }))
                .line_height(px(if compact { 20.0 } else { 24.0 }))
                .text_color(cx.theme().palette.alias_label_secondary)
                .child(marker),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(if compact { 2.0 } else { 4.0 }))
                .children(node.children.iter().map(|child| {
                    markdown_block(
                        child,
                        handler,
                        labels,
                        variant,
                        file_mentions,
                        path_images,
                        syntax_highlighter,
                        cx,
                    )
                })),
        )
        .into_any_element()
}

pub fn markdown_block(
    node: &MarkdownNode,
    handler: Option<&MarkdownLinkHandler>,
    labels: Option<&MarkdownLabels>,
    variant: MarkdownVariant,
    file_mentions: Option<&MarkdownFileMentions>,
    path_images: Option<&MarkdownPathImages>,
    syntax_highlighter: Option<&MarkdownSyntaxHighlighter>,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let compact = variant == MarkdownVariant::Compact;
    match &node.kind {
        MarkdownKind::CodeBlock { info, text } => code_block_with_highlighter(
            info.as_deref(),
            text,
            labels,
            compact,
            syntax_highlighter,
            cx,
        ),
        MarkdownKind::Container(tag) => {
            let inline = inline_markdown_with_file_mentions(&node.children, &p, file_mentions);
            match tag {
                Tag::Paragraph => {
                    if let Some((destination, alt)) = sole_image(node) {
                        return markdown_image(&destination, alt, path_images, compact, cx);
                    }
                    div()
                        .my(px(if compact { 4.0 } else { 16.0 }))
                        .text_size(px(if compact { 13.0 } else { 14.0 }))
                        .line_height(px(if compact { 20.0 } else { 24.0 }))
                        .child(styled_inline(
                            inline,
                            ElementId::named_usize("markdown-paragraph", node.source.start),
                            handler,
                        ))
                        .into_any_element()
                }
                Tag::Heading { level, .. } => {
                    let (size, line) = text_size_for_heading(*level, compact);
                    div()
                        .mt(px(if compact { 8.0 } else { 32.0 }))
                        .mb(px(if compact { 4.0 } else { 16.0 }))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(size))
                        .line_height(px(line))
                        .text_color(if compact {
                            p.alias_label_tertiary
                        } else {
                            p.alias_label_primary
                        })
                        .child(styled_inline(
                            inline,
                            ElementId::named_usize("markdown-heading", node.source.start),
                            handler,
                        ))
                        .into_any_element()
                }
                Tag::List(first) => {
                    let ordered = first.is_some();
                    let start = first.unwrap_or(1);
                    div()
                        .flex()
                        .flex_col()
                        .my(px(if compact { 4.0 } else { 16.0 }))
                        .gap(px(if compact { 2.0 } else { 6.0 }))
                        .children(node.children.iter().enumerate().map(|(index, child)| {
                            if matches!(&child.kind, MarkdownKind::Container(Tag::Item)) {
                                let marker = if ordered {
                                    format!("{}.", start + index as u64)
                                } else {
                                    "•".to_owned()
                                };
                                markdown_list_item(
                                    child,
                                    marker,
                                    handler,
                                    labels,
                                    variant,
                                    file_mentions,
                                    path_images,
                                    syntax_highlighter,
                                    cx,
                                )
                            } else {
                                markdown_block(
                                    child,
                                    handler,
                                    labels,
                                    variant,
                                    file_mentions,
                                    path_images,
                                    syntax_highlighter,
                                    cx,
                                )
                            }
                        }))
                        .into_any_element()
                }
                Tag::BlockQuote(_) => {
                    div()
                        .my(px(if compact { 4.0 } else { 16.0 }))
                        .border_l(px(2.0))
                        .border_color(p.alias_label_caption)
                        .pl(px(if compact { 8.0 } else { 14.0 }))
                        .text_color(if compact {
                            p.alias_label_tertiary
                        } else {
                            p.alias_label_primary
                        })
                        .child(div().flex().flex_col().children(node.children.iter().map(
                            |child| {
                                markdown_block(
                                    child,
                                    handler,
                                    labels,
                                    variant,
                                    file_mentions,
                                    path_images,
                                    syntax_highlighter,
                                    cx,
                                )
                            },
                        )))
                        .into_any_element()
                }
                Tag::Item => div()
                    .children(node.children.iter().map(|child| {
                        markdown_block(
                            child,
                            handler,
                            labels,
                            variant,
                            file_mentions,
                            path_images,
                            syntax_highlighter,
                            cx,
                        )
                    }))
                    .into_any_element(),
                Tag::Table(_) => div()
                    .w_full()
                    .my(px(if compact { 4.0 } else { 16.0 }))
                    .overflow_hidden()
                    .children(node.children.iter().map(|child| {
                        markdown_block(
                            child,
                            handler,
                            labels,
                            variant,
                            file_mentions,
                            path_images,
                            syntax_highlighter,
                            cx,
                        )
                    }))
                    .into_any_element(),
                Tag::TableHead | Tag::TableRow => div()
                    .flex()
                    .flex_row()
                    .border_b(px(0.5))
                    .border_color(if matches!(tag, Tag::TableHead) {
                        p.alias_border_l3
                    } else {
                        p.alias_border_l2
                    })
                    .children(node.children.iter().map(|child| {
                        markdown_block(
                            child,
                            handler,
                            labels,
                            variant,
                            file_mentions,
                            path_images,
                            syntax_highlighter,
                            cx,
                        )
                    }))
                    .into_any_element(),
                Tag::TableCell => div()
                    .flex_1()
                    .min_w_0()
                    .px(px(if compact { 8.0 } else { 16.0 }))
                    .py(px(if compact { 4.0 } else { 10.0 }))
                    .text_size(px(if compact { 13.0 } else { 14.0 }))
                    .line_height(px(if compact { 20.0 } else { 24.0 }))
                    .child(styled_inline(
                        inline,
                        ElementId::named_usize("markdown-table-cell", node.source.start),
                        handler,
                    ))
                    .into_any_element(),
                Tag::FootnoteDefinition(_) => div().into_any_element(),
                _ => div()
                    .text_size(px(if compact { 13.0 } else { 14.0 }))
                    .line_height(px(if compact { 20.0 } else { 24.0 }))
                    .child(styled_inline(
                        inline,
                        ElementId::named_usize("markdown-inline", node.source.start),
                        handler,
                    ))
                    .into_any_element(),
            }
        }
        MarkdownKind::Text(text) => div().child(text.clone()).into_any_element(),
        MarkdownKind::InlineCode(code) => div()
            .font_family("monospace")
            .bg(p.alias_markdown_inline_code)
            .border(px(0.5))
            .border_color(p.alias_border_l1)
            .rounded(px(4.0))
            .px(px(5.0))
            .child(code.clone())
            .into_any_element(),
        MarkdownKind::SoftBreak | MarkdownKind::HardBreak => div().h(px(12.0)).into_any_element(),
        MarkdownKind::Rule => div()
            .my(px(if compact { 8.0 } else { 32.0 }))
            .h(px(0.5))
            .bg(p.alias_border_l2)
            .into_any_element(),
        MarkdownKind::TaskMarker(checked) => div()
            .child(if *checked { "☑" } else { "☐" })
            .into_any_element(),
        MarkdownKind::FootnoteReference(name) => {
            div().child(format!("[{name}]")).into_any_element()
        }
    }
}

fn collect_footnotes<'a>(
    nodes: &'a [MarkdownNode],
    definitions: &mut BTreeMap<String, &'a MarkdownNode>,
    order: &mut Vec<String>,
) {
    for node in nodes {
        match &node.kind {
            MarkdownKind::Container(Tag::FootnoteDefinition(identifier)) => {
                definitions.entry(identifier.to_uppercase()).or_insert(node);
            }
            MarkdownKind::FootnoteReference(identifier) => {
                let key = identifier.to_uppercase();
                if !order.contains(&key) {
                    order.push(key);
                }
            }
            _ => {}
        }
        collect_footnotes(&node.children, definitions, order);
    }
}

fn footnote_section(
    nodes: &[MarkdownNode],
    handler: Option<&MarkdownLinkHandler>,
    labels: Option<&MarkdownLabels>,
    variant: MarkdownVariant,
    file_mentions: Option<&MarkdownFileMentions>,
    path_images: Option<&MarkdownPathImages>,
    syntax_highlighter: Option<&MarkdownSyntaxHighlighter>,
    cx: &App,
) -> Option<AnyElement> {
    let mut definitions = BTreeMap::new();
    let mut order = Vec::new();
    collect_footnotes(nodes, &mut definitions, &mut order);
    if order.is_empty() {
        return None;
    }
    let p = cx.theme().palette;
    let mut section = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .mt(px(16.0))
        .pt(px(8.0))
        .border_t(px(0.5))
        .border_color(p.alias_border_l2)
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(p.alias_label_secondary)
        .child(
            div().font_weight(FontWeight::SEMIBOLD).child(
                labels
                    .map_or("Footnotes", |labels| labels.footnotes.as_str())
                    .to_owned(),
            ),
        );
    for (index, key) in order.iter().enumerate() {
        let mut row = div()
            .flex()
            .flex_row()
            .gap(px(8.0))
            .child(div().flex_none().child(format!("{}.", index + 1)));
        if let Some(definition) = definitions.get(key) {
            row = row.child(div().flex().flex_col().flex_1().children(
                definition.children.iter().map(|child| {
                    markdown_block(
                        child,
                        handler,
                        labels,
                        variant,
                        file_mentions,
                        path_images,
                        syntax_highlighter,
                        cx,
                    )
                }),
            ));
        }
        section = section.child(row);
    }
    Some(section.into_any_element())
}

pub struct MarkdownRenderOptions {
    pub labels: Option<MarkdownLabels>,
    pub file_mentions: Option<MarkdownFileMentions>,
    pub path_images: Option<MarkdownPathImages>,
    pub variant: MarkdownVariant,
    pub omit_html: bool,
    pub text_interaction_source: bool,
    pub link_handler: Option<MarkdownLinkHandler>,
    pub syntax_highlighter: Option<MarkdownSyntaxHighlighter>,
}

impl Default for MarkdownRenderOptions {
    fn default() -> Self {
        Self {
            labels: None,
            file_mentions: None,
            path_images: None,
            variant: MarkdownVariant::Body,
            omit_html: false,
            text_interaction_source: false,
            link_handler: None,
            syntax_highlighter: None,
        }
    }
}

/// Render a settled Markdown document. Raw HTML is omitted by the shared parser;
/// `omit_html` is retained in options because settled/streaming callers key the
/// render pipeline by this behavioral switch.
pub fn markdown_document(text: &str, options: &MarkdownRenderOptions, cx: &App) -> AnyElement {
    let (encoded, html_blocks, html_tags) = encode_raw_html(text);
    let mut nodes = parse(&encoded);
    rewrite_raw_html(&mut nodes, &html_blocks, &html_tags, options.omit_html);
    let mut root = div().flex().flex_col().min_w_0().text_color(
        if options.variant == MarkdownVariant::Compact {
            cx.theme().palette.alias_label_tertiary
        } else {
            cx.theme().palette.alias_label_primary
        },
    );
    for node in &nodes {
        if matches!(
            &node.kind,
            MarkdownKind::Container(Tag::FootnoteDefinition(_))
        ) {
            continue;
        }
        root = root.child(markdown_block(
            node,
            options.link_handler.as_ref(),
            options.labels.as_ref(),
            options.variant,
            options.file_mentions.as_ref(),
            options.path_images.as_ref(),
            options.syntax_highlighter.as_ref(),
            cx,
        ));
    }
    if let Some(section) = footnote_section(
        &nodes,
        options.link_handler.as_ref(),
        options.labels.as_ref(),
        options.variant,
        options.file_mentions.as_ref(),
        options.path_images.as_ref(),
        options.syntax_highlighter.as_ref(),
        cx,
    ) {
        root = root.child(section);
    }
    root.into_any_element()
}

/// Streaming render state for one growing message. The shared parser freezes
/// all but the trailing two blocks and retains source-offset identity.
pub struct StreamingMarkdownRenderer {
    parser: StreamingMarkdown,
    last_text: String,
    html_blocks: Vec<String>,
    html_tags: Vec<String>,
    pub labels: MarkdownLabels,
    pub omit_html: bool,
}

impl StreamingMarkdownRenderer {
    pub fn new(labels: MarkdownLabels, omit_html: bool) -> Self {
        Self {
            parser: StreamingMarkdown::default(),
            last_text: String::new(),
            html_blocks: Vec::new(),
            html_tags: Vec::new(),
            labels,
            omit_html,
        }
    }

    /// Update the accumulated text. Returns whether the visible text changed.
    pub fn update(&mut self, text: &str) -> bool {
        if text == self.last_text {
            return false;
        }
        let (encoded, html_blocks, html_tags) = encode_raw_html(text);
        self.parser.update(&encoded);
        self.html_blocks = html_blocks;
        self.html_tags = html_tags;
        self.last_text = text.to_owned();
        true
    }

    pub fn settle(&mut self) {
        self.parser.settle();
    }

    pub fn generation(&self) -> u64 {
        self.parser.generation()
    }

    pub fn blocks(&self) -> Vec<&MarkdownNode> {
        self.parser.blocks().collect()
    }

    pub fn render(&self, options: &MarkdownRenderOptions, cx: &App) -> AnyElement {
        let mut root = div().flex().flex_col().min_w_0();
        let mut nodes: Vec<MarkdownNode> = self.parser.blocks().cloned().collect();
        rewrite_raw_html(
            &mut nodes,
            &self.html_blocks,
            &self.html_tags,
            self.omit_html,
        );
        for node in &nodes {
            if matches!(
                &node.kind,
                MarkdownKind::Container(Tag::FootnoteDefinition(_))
            ) {
                continue;
            }
            root = root.child(markdown_block(
                node,
                options.link_handler.as_ref(),
                Some(&self.labels),
                options.variant,
                None,
                None,
                None,
                cx,
            ));
        }
        if let Some(section) = footnote_section(
            &nodes,
            options.link_handler.as_ref(),
            Some(&self.labels),
            options.variant,
            None,
            None,
            None,
            cx,
        ) {
            root = root.child(section);
        }
        root.into_any_element()
    }
}

pub fn footnote_reference_map(nodes: &[MarkdownNode]) -> HashMap<String, usize> {
    let mut definitions = BTreeMap::new();
    let mut order = Vec::new();
    collect_footnotes(nodes, &mut definitions, &mut order);
    order
        .into_iter()
        .enumerate()
        .map(|(index, key)| (key, index + 1))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_ui_prelude::theme::{Appearance, Platform, Theme, ThemePreference};

    #[test]
    fn url_policy_rejects_embedded_and_executable_schemes() {
        assert_eq!(sanitize_url("javascript:alert(1)"), "");
        assert_eq!(sanitize_url("data:text/html,x"), "");
        assert_eq!(sanitize_url("blob:https://x/y"), "");
        assert_eq!(sanitize_url("relative/path"), "");
        assert_eq!(sanitize_url("/absolute/path"), "");
        assert_eq!(
            sanitize_url("https://example.com/x"),
            "https://example.com/x"
        );
        assert!(is_explicit_file_path("./README.md"));
        assert!(is_explicit_file_path("C:\\docs\\a.md"));
    }

    #[test]
    fn rewritten_file_images_receive_a_fresh_load_query() {
        assert_eq!(
            fresh_image_url("dsh-app://app/api/file?path=%2Fa", 7),
            "dsh-app://app/api/file?path=%2Fa&load=7"
        );
        assert_eq!(
            fresh_image_url("https://example.com/image.png", 7),
            "https://example.com/image.png"
        );
        assert_eq!(
            vocabulary_image_url("dsh-app://app/api/file?path=x").as_deref(),
            Some("dsh-app://app/api/file?path=x")
        );
    }

    #[test]
    fn parses_local_file_destinations_and_suffixes() {
        assert_eq!(
            parse_file_link("./src/main.rs#L24-L30"),
            Some(MarkdownFileLink {
                path: "./src/main.rs".to_owned(),
                line: Some(24),
            })
        );
        assert_eq!(
            parse_file_link("C:\\docs\\a.md:12:5"),
            Some(MarkdownFileLink {
                path: "C:\\docs\\a.md".to_owned(),
                line: Some(12),
            })
        );
        assert_eq!(
            parse_file_link("./a%2Emd").map(|link| link.path).as_deref(),
            Some("./a.md")
        );
        assert_eq!(parse_file_link("https://example.com/a"), None);
        assert_eq!(parse_file_link("./a?x"), None);
        assert_eq!(parse_file_link("./a%ZZ"), None);
        assert_eq!(
            inline_code_http_url("https://example.com"),
            Some("https://example.com")
        );
        assert_eq!(inline_code_http_url(" https://example.com"), None);
    }

    #[test]
    fn inline_markdown_preserves_style_and_safe_link_ranges() {
        let theme = Theme::new(ThemePreference::Light, Appearance::Light, Platform::MacOs);
        let parsed = parse("plain **bold [link](https://example.com)** `code` [bad](javascript:x)");
        let inline = inline_markdown(&parsed[0].children, &theme.palette);
        assert_eq!(inline.text, "plain bold link code bad");
        assert_eq!(inline.links.len(), 1);
        assert_eq!(inline.links[0].destination, "https://example.com");
    }
}
