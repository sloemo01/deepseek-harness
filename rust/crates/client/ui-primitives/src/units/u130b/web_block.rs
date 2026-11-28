//! Web-search and fetch result cards plus executable WebBlock CSS metrics.

use std::sync::Arc;

use dsh_ui_prelude::{
    ActiveTheme, div,
    gpui::{Context, FontWeight, IntoElement, Render, SharedString, Window, prelude::*},
    metrics::radius,
    px,
};

use crate::units::u130b::site_glyph::site_glyph;

pub mod terminal_css {
    pub const FONT_SIZE: f32 = 12.0;
    pub const LINE_HEIGHT: f32 = 18.0;
    pub const PADDING_X: f32 = 14.0;
    pub const PADDING_Y: f32 = 10.0;
    pub const HEADER_HEIGHT: f32 = 34.0;
    pub const BORDER_RADIUS: f32 = 8.0;
    pub const SCROLLBAR_GUTTER: f32 = 8.0;
}

pub mod web_css {
    pub const RESULT_GAP: f32 = 10.0;
    pub const RESULT_PADDING_Y: f32 = 8.0;
    pub const TITLE_SIZE: f32 = 13.0;
    pub const TITLE_LINE_HEIGHT: f32 = 18.0;
    pub const META_SIZE: f32 = 12.0;
    pub const META_LINE_HEIGHT: f32 = 17.0;
    pub const SITE_MARK_SIZE: f32 = 16.0;
    pub const SITE_MARK_GAP: f32 = 6.0;
    pub const FETCH_STATUS_GAP: f32 = 6.0;
}

#[derive(Clone, Debug, PartialEq)]
pub struct WebResult {
    pub title: String,
    pub url: String,
    pub snippet: Option<String>,
    pub published_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum WebBlockContent {
    Search {
        query: String,
        results: Vec<WebResult>,
    },
    Fetch {
        url: String,
        status: WebFetchStatus,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WebFetchStatus {
    Loading,
    Success,
    Error,
}

pub fn is_safe_web_url(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

pub fn result_domain(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    rest[..end]
        .rsplit('@')
        .next()?
        .split(':')
        .next()
        .map(str::to_ascii_lowercase)
}

pub fn ordinal(index: usize) -> String {
    format!("{}.", index + 1)
}

/// Meta line joins optional snippet/date without dangling separators.
pub fn result_meta(result: &WebResult) -> Option<String> {
    match (&result.snippet, &result.published_at) {
        (Some(snippet), Some(date)) => Some(format!("{snippet} · {date}")),
        (Some(snippet), None) => Some(snippet.clone()),
        (None, Some(date)) => Some(date.clone()),
        (None, None) => None,
    }
}

#[derive(Clone)]
pub struct WebBlockLabels {
    pub loading: SharedString,
    pub fetch_failed: SharedString,
    pub fetched: SharedString,
    pub no_results: SharedString,
    pub results_count: Arc<dyn Fn(usize) -> String + Send + Sync>,
}

impl WebBlockLabels {
    pub fn english() -> Self {
        Self {
            loading: "Fetching…".into(),
            fetch_failed: "Fetch failed".into(),
            fetched: "Fetched".into(),
            no_results: "No results".into(),
            results_count: Arc::new(|count| format!("{count} results")),
        }
    }
}

pub type OpenUrl = Arc<dyn Fn(&str) + Send + Sync>;

pub struct WebBlockView {
    pub content: WebBlockContent,
    pub labels: WebBlockLabels,
    pub open_url: Option<OpenUrl>,
}

impl WebBlockView {
    pub fn new(content: WebBlockContent) -> Self {
        Self {
            content,
            labels: WebBlockLabels::english(),
            open_url: None,
        }
    }

    pub fn expandable(&self) -> bool {
        // The oracle exposes no expansion control for either result lists or fetch state.
        false
    }

    fn result_row(result: &WebResult, index: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let safe = is_safe_web_url(&result.url);
        let url = result.url.clone();
        div()
            .flex()
            .gap(px(web_css::SITE_MARK_GAP))
            .py(px(web_css::RESULT_PADDING_Y))
            .child(
                div()
                    .w(px(web_css::SITE_MARK_SIZE))
                    .h(px(web_css::SITE_MARK_SIZE))
                    .mt(px(1.0))
                    .flex_none()
                    .text_color(p.alias_label_tertiary)
                    .child(site_glyph(&result.url, web_css::SITE_MARK_SIZE)),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .id(("web-result-title", index))
                            .text_size(px(web_css::TITLE_SIZE))
                            .line_height(px(web_css::TITLE_LINE_HEIGHT))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if safe {
                                p.alias_link
                            } else {
                                p.alias_label_primary
                            })
                            .when(safe, |title| {
                                title.cursor_pointer().on_click(cx.listener(
                                    move |this, _, _, _| {
                                        if let Some(open) = &this.open_url {
                                            open(&url);
                                        }
                                    },
                                ))
                            })
                            .child(format!("{} {}", ordinal(index), result.title)),
                    )
                    .child(
                        div()
                            .text_size(px(web_css::META_SIZE))
                            .line_height(px(web_css::META_LINE_HEIGHT))
                            .text_color(p.alias_label_tertiary)
                            .child(
                                result_domain(&result.url).unwrap_or_else(|| result.url.clone()),
                            ),
                    )
                    .when_some(result_meta(result), |row, meta| {
                        row.child(
                            div()
                                .mt(px(2.0))
                                .text_size(px(web_css::META_SIZE))
                                .line_height(px(web_css::META_LINE_HEIGHT))
                                .text_color(p.alias_label_secondary)
                                .child(meta),
                        )
                    }),
            )
    }
}

impl Render for WebBlockView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let mut body = div().flex().flex_col().gap(px(web_css::RESULT_GAP));
        body = match &self.content {
            WebBlockContent::Search { query, results } => {
                let mut root = body.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(p.alias_label_tertiary)
                        .child(if results.is_empty() {
                            self.labels.no_results.to_string()
                        } else {
                            (self.labels.results_count)(results.len())
                        }),
                );
                if results.is_empty() && !query.is_empty() {
                    root = root.child(
                        div()
                            .text_color(p.alias_label_secondary)
                            .child(query.clone()),
                    );
                }
                for (index, result) in results.iter().enumerate() {
                    root = root.child(Self::result_row(result, index, cx));
                }
                root
            }
            WebBlockContent::Fetch { url, status } => {
                let (status_text, color) = match status {
                    WebFetchStatus::Loading => {
                        (self.labels.loading.to_string(), p.alias_label_tertiary)
                    }
                    WebFetchStatus::Success => {
                        (self.labels.fetched.to_string(), p.alias_label_secondary)
                    }
                    WebFetchStatus::Error => (
                        self.labels.fetch_failed.to_string(),
                        p.alias_state_error_primary,
                    ),
                };
                body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(web_css::FETCH_STATUS_GAP))
                        .child(
                            div()
                                .w(px(web_css::SITE_MARK_SIZE))
                                .flex_none()
                                .child(site_glyph(url, web_css::SITE_MARK_SIZE)),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .text_color(p.alias_label_primary)
                                .child(url.clone()),
                        )
                        .child(div().text_color(color).child(status_text)),
                )
            }
        };
        div()
            .my(px(8.0))
            .p(px(10.0))
            .rounded(px(radius::MD))
            .bg(p.alias_markdown_code_block)
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safety_domain_meta_and_ordinals() {
        assert!(is_safe_web_url("https://example.com"));
        assert!(is_safe_web_url("http://example.com"));
        assert!(!is_safe_web_url("javascript:alert(1)"));
        assert_eq!(
            result_domain("https://user@example.com:443/a"),
            Some("example.com".into())
        );
        assert_eq!(ordinal(0), "1.");
        let result = WebResult {
            title: "T".into(),
            url: "https://example.com".into(),
            snippet: Some("S".into()),
            published_at: Some("2024".into()),
        };
        assert_eq!(result_meta(&result), Some("S · 2024".into()));
    }
}
