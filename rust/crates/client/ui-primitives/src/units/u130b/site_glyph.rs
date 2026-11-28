//! Host-suffix site glyph selection.

use std::collections::HashSet;

use dsh_ui_prelude::{
    ActiveTheme, div,
    gpui::{App, FontWeight, IntoElement, prelude::*},
    px,
};

/// Suffix table ordered arbitrarily; matching itself always chooses the longest
/// hostname suffix. Entries mirror `SiteGlyph.tsx`.
pub const SITE_MARKS: &[(&str, &str)] = &[
    ("raw.githubusercontent.com", "gh"),
    ("github.io", "gh"),
    ("github.com", "gh"),
    ("gitlab.com", "gl"),
    ("npmjs.com", "npm"),
    ("pypi.org", "py"),
    ("stackoverflow.com", "so"),
    ("developer.mozilla.org", "mdn"),
    ("wikipedia.org", "w"),
    ("news.ycombinator.com", "hn"),
    ("youtube.com", "yt"),
    ("youtu.be", "yt"),
    ("twitter.com", "x"),
    ("x.com", "x"),
    ("bilibili.com", "bili"),
    ("zhihu.com", "zh"),
    ("juejin.cn", "jj"),
    ("csdn.net", "csdn"),
    ("google.com", "g"),
    ("baidu.com", "bd"),
    ("duckduckgo.com", "ddg"),
    ("tiktok.com", "tt"),
    ("netflix.com", "nf"),
    ("spotify.com", "sp"),
    ("facebook.com", "fb"),
    ("instagram.com", "ig"),
    ("reddit.com", "rd"),
    ("telegram.org", "tg"),
    ("t.me", "tg"),
    ("weixin.qq.com", "wx"),
    ("qq.com", "qq"),
    ("whatsapp.com", "wa"),
    ("wa.me", "wa"),
    ("weibo.com", "wb"),
    ("taobao.com", "tb"),
    ("aliexpress.com", "ae"),
    ("ebay.com", "eb"),
    ("quora.com", "q"),
    ("v2ex.com", "v2"),
    ("apple.com", "ap"),
];

fn hostname(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    if rest.is_empty() || rest.starts_with('/') || rest.starts_with('?') || rest.starts_with('#') {
        return None;
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    let hostport = authority.rsplit('@').next()?;
    let host = if let Some(stripped) = hostport.strip_prefix('[') {
        let close = stripped.find(']')?;
        &stripped[..close]
    } else {
        hostport.split(':').next()?
    };
    if host.is_empty() {
        None
    } else {
        Some(host.trim_end_matches('.').to_ascii_lowercase())
    }
}

pub fn hostname_matches(host: &str, suffix: &str) -> bool {
    host == suffix || host.ends_with(&format!(".{suffix}"))
}

/// Return the oracle's site mark key, choosing the longest suffix. Non-http(s),
/// malformed, and unknown URLs return `None` and therefore use the globe.
pub fn site_glyph_key(url: &str) -> Option<&'static str> {
    let host = hostname(url)?;
    let mut best: Option<(&str, usize)> = None;
    for (suffix, mark) in SITE_MARKS {
        if hostname_matches(&host, suffix) {
            let len = suffix.len();
            if best.is_none_or(|(_, best_len)| len > best_len) {
                best = Some((*mark, len));
            }
        }
    }
    best.map(|(mark, _)| mark)
}

pub fn unique_site_mark_count() -> usize {
    SITE_MARKS
        .iter()
        .map(|(_, mark)| mark)
        .collect::<HashSet<_>>()
        .len()
}

pub fn site_glyph(url: &str, size: f32) -> impl IntoElement {
    let mark = site_glyph_key(url);
    let text = mark.unwrap_or("○");
    div()
        .w(px(size))
        .h(px(size))
        .flex_none()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .text_size(px((size * 0.38).max(7.0)))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

pub fn site_glyph_element(url: &str, size: f32, cx: &App) -> impl IntoElement {
    let color = if site_glyph_key(url).is_some() {
        cx.theme().palette.alias_label_secondary
    } else {
        cx.theme().palette.alias_label_tertiary
    };
    div().text_color(color).child(site_glyph(url, size))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn longest_suffix_and_aliases_match() {
        assert_eq!(
            site_glyph_key("https://raw.githubusercontent.com/a/b"),
            Some("gh")
        );
        assert_eq!(site_glyph_key("https://sub.github.io/x"), Some("gh"));
        assert_eq!(site_glyph_key("https://youtu.be/x"), Some("yt"));
        assert_eq!(site_glyph_key("https://t.me/channel"), Some("tg"));
        assert_eq!(site_glyph_key("mailto:x@example.com"), None);
        assert_eq!(site_glyph_key("not a url"), None);
        assert_eq!(site_glyph_key("https://example.com"), None);
    }

    #[test]
    fn oracle_has_thirty_four_unique_marks() {
        assert_eq!(unique_site_mark_count(), 34);
    }
}
