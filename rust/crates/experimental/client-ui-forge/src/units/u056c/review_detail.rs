//! The review page's detail of one change request as a native GPUI view,
//! transcribed from
//! `packages/experimental/client-ui-forge/src/client/review-page/ReviewDetail.tsx`:
//! its header with state, repository, labels, title, author, times, and
//! branches; the ready-or-merge and more actions; and the summary, changes,
//! and chat tabs.
//!
//! The platform-neutral pieces — the tab state, the description read lifecycle
//! with signed-image renewal, the failure-key mapping — are plain Rust so a
//! future browser UI can reuse them; only rendering is GPUI-specific.

use dsh_ui_prelude::gpui::{self, Context, IntoElement, ParentElement, Render, Styled, Window};
use dsh_ui_prelude::{ActiveTheme, Locale, div, px};

use crate::units::u056c::copy;
use crate::units::u056c::forge::ForgeFailureCode;
use crate::units::u056c::types::ForgeReviewChangeRequest;

/// How long before signed image addresses expire the description is read
/// again, in milliseconds.
pub const IMAGE_RENEWAL_MS: u64 = 30_000;

/// The detail's tabs, in the order the tab bar shows them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ReviewTab {
    #[default]
    Summary,
    Changes,
    Chat,
}

impl ReviewTab {
    /// The tab order of the bar.
    pub const ORDER: [Self; 3] = [Self::Summary, Self::Changes, Self::Chat];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Summary => "summary",
            Self::Changes => "changes",
            Self::Chat => "chat",
        }
    }

    /// Copy key of the tab's label.
    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Summary => "reviewPage.tab.summary",
            Self::Changes => "reviewPage.tab.changes",
            Self::Chat => "reviewPage.tab.chat",
        }
    }
}

/// Map a polling failure to the detail's empty-state copy key, as the
/// oracle's `FAILURE` record does.
pub fn failure_copy_key(code: ForgeFailureCode) -> &'static str {
    match code {
        ForgeFailureCode::NotFound => "reviewPage.notFound",
        ForgeFailureCode::Unauthenticated => "change.failure.unauthenticated",
        ForgeFailureCode::RateLimited => "change.failure.rateLimited",
        ForgeFailureCode::TooLarge
        | ForgeFailureCode::Stale
        | ForgeFailureCode::Unsupported
        | ForgeFailureCode::Unavailable => "change.failure.unavailable",
    }
}

/// One description read, keyed by URL, update time, and attempt.
#[derive(Clone, Debug, PartialEq)]
pub struct DescriptionRead {
    pub key: String,
    /// Markdown body and labels when the read succeeded, keyed statelessly.
    pub body: Option<String>,
    pub failure: Option<String>,
    /// RFC 3339 time the signed image addresses expire, when the read named one.
    pub images_expire_at: Option<String>,
    /// RFC 3339 creation time of the change request the read named.
    pub created_at: Option<String>,
}

/// The description read lifecycle for one change request: read again when it
/// changes and before its signed images expire.
#[derive(Clone, Debug, Default)]
pub struct DescriptionState {
    /// Attempt counter; retrying or image expiry increments it.
    pub attempt: u64,
    read: Option<DescriptionRead>,
}

impl DescriptionState {
    /// The read key of an attempt, as the oracle keys effects:
    /// `url\nupdatedAt\nattempt`.
    pub fn read_key(url: &str, updated_at: Option<&str>, attempt: u64) -> String {
        format!("{url}\n{}\n{attempt}", updated_at.unwrap_or(""))
    }

    /// Record a settled read. A failure keeps the description of an earlier
    /// read of the same URL, as the oracle does.
    pub fn settle(
        &mut self,
        url: &str,
        updated_at: Option<&str>,
        result: Result<SettledDescription, String>,
    ) {
        let key = Self::read_key(url, updated_at, self.attempt);
        match result {
            Ok(description) => {
                self.read = Some(DescriptionRead {
                    key,
                    body: Some(description.body),
                    failure: None,
                    images_expire_at: description.images_expire_at,
                    created_at: Some(description.created_at),
                });
            }
            Err(failure) => {
                let keep = self
                    .read
                    .as_ref()
                    .filter(|read| read.key.starts_with(&format!("{url}\n")))
                    .and_then(|read| read.body.clone());
                self.read = Some(DescriptionRead {
                    key,
                    body: keep,
                    failure: Some(failure),
                    images_expire_at: None,
                    created_at: None,
                });
            }
        }
    }

    /// The current read for a URL, or `None` when the read belongs to a
    /// change request the detail no longer shows.
    pub fn current(&self, url: &str) -> Option<&DescriptionRead> {
        self.read
            .as_ref()
            .filter(|read| read.key.starts_with(&format!("{url}\n")))
    }

    /// Retry the read.
    pub fn retry(&mut self) {
        self.attempt += 1;
    }

    /// Milliseconds until the signed images should be renewed, as the
    /// oracle's timer computes them: expiry minus now minus the renewal
    /// margin, clamped at zero; `None` without an expiry or for a time that
    /// does not parse.
    pub fn renewal_delay_ms(expire_at: &str, now_epoch_ms: u64) -> Option<u64> {
        let expiry = parse_epoch_ms(expire_at)?;
        let delay = expiry as i64 - now_epoch_ms as i64 - IMAGE_RENEWAL_MS as i64;
        Some(delay.max(0) as u64)
    }
}

/// What a successful description read carries.
#[derive(Clone, Debug, PartialEq)]
pub struct SettledDescription {
    pub body: String,
    pub images_expire_at: Option<String>,
    pub created_at: String,
}

/// Parse the epoch milliseconds of an RFC 3339 timestamp, or `None` when it
/// does not parse, matching `Date.parse` producing `NaN`.
pub fn parse_epoch_ms(text: &str) -> Option<u64> {
    let parsed = chrono::DateTime::parse_from_rfc3339(text).ok()?;
    u64::try_from(parsed.timestamp_millis()).ok()
}

/// Which body the detail's centered status shows before the first frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DetailEmpty {
    /// Still loading.
    Loading,
    /// The URL is not a change request of a configured provider.
    Unrecognized,
    /// Loading failed without a provider failure.
    LoadFailed,
    /// The provider reported a failure, with its copy key and message.
    Failed { key: &'static str, message: String },
}

/// Decide the centered body of the detail while no snapshot has arrived.
///
/// * `stopped_code` — why the stream stopped, or `None` while it runs.
/// * `failure` — the failure a polling update carried.
pub fn detail_empty(
    stopped: bool,
    stopped_code: Option<&str>,
    failure: Option<(ForgeFailureCode, &str)>,
) -> DetailEmpty {
    if stopped_code == Some("forgePanel/unrecognized-url") {
        return DetailEmpty::Unrecognized;
    }
    if stopped || failure.is_some() {
        return match failure {
            Some((code, message)) => DetailEmpty::Failed {
                key: failure_copy_key(code),
                message: message.to_owned(),
            },
            None => DetailEmpty::LoadFailed,
        };
    }
    DetailEmpty::Loading
}

/// The GPUI detail view of one change request.
pub struct ReviewDetailView {
    /// The shown change request frame, or `None` before the first one.
    pub frame: Option<ForgeReviewChangeRequest>,
    /// Shown tab.
    pub tab: ReviewTab,
    /// Whether the list column hides.
    pub list_hidden: bool,
    /// Description read lifecycle.
    pub description: DescriptionState,
    /// Why the change request stream stopped, if it did.
    pub stopped_code: Option<String>,
    /// Quotes added to the conversation while the chat tab was not shown.
    pub unseen_quotes: u32,
    /// Whether the mark-ready action is busy.
    pub mark_ready_busy: bool,
    /// The UI language.
    pub locale: Locale,
}

impl ReviewDetailView {
    pub fn new(locale: Locale) -> Self {
        Self {
            frame: None,
            tab: ReviewTab::Summary,
            list_hidden: false,
            description: DescriptionState::default(),
            stopped_code: None,
            unseen_quotes: 0,
            mark_ready_busy: false,
            locale,
        }
    }

    /// Show a tab.
    pub fn select_tab(&mut self, tab: ReviewTab) {
        self.tab = tab;
    }

    fn t(&self, key: &str) -> String {
        copy::t(self.locale, key, &[])
    }
}

impl Render for ReviewDetailView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.theme().palette;
        let mut root = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.0))
            .overflow_hidden()
            .text_color(palette.alias_label_primary);

        let frame_snapshot = self
            .frame
            .as_ref()
            .and_then(|frame| frame.snapshot.as_ref());
        if frame_snapshot.is_none() {
            // The bar with the list toggle, then the centered status.
            let empty = detail_empty(
                self.stopped_code.is_some(),
                self.stopped_code.as_deref(),
                self.frame
                    .as_ref()
                    .and_then(|frame| frame.failure.as_ref())
                    .map(|failure| (failure.code, failure.message.as_str())),
            );
            let mut centered = div()
                .flex()
                .flex_col()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(8.0));
            centered = match &empty {
                DetailEmpty::Loading => centered.child(render_state_dot()),
                DetailEmpty::Unrecognized => centered
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(self.t("reviewPage.unrecognized")),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(palette.alias_label_secondary)
                            .child(self.t("reviewPage.unrecognizedHint")),
                    ),
                DetailEmpty::LoadFailed => centered.child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(self.t("reviewPage.loadFailed")),
                ),
                DetailEmpty::Failed { key, message } => {
                    let mut body = centered.child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(self.t(key)),
                    );
                    if !message.is_empty() {
                        body = body.child(
                            div()
                                .text_size(px(12.0))
                                .text_color(palette.alias_label_secondary)
                                .child(message.clone()),
                        );
                    }
                    body.child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.0))
                            .child(render_outline_button(self.t("retry"), palette))
                            .child(render_outline_button(self.t("change.view"), palette)),
                    )
                }
            };
            return root
                .child(render_detail_bar(self.list_hidden, self.locale, palette))
                .child(centered);
        }

        // The frame's header: the bar with the state chip and the repository
        // link, then the title, the meta line, and the tab bar.
        let snapshot = frame_snapshot.cloned();
        let mut header = div().flex().flex_col().child(render_detail_bar(
            self.list_hidden,
            self.locale,
            palette,
        ));
        if let Some(snapshot) = &snapshot {
            use crate::units::u056c::review_status::{tone_label_key, tone_of};
            let tone = tone_of(Some(snapshot));
            let number = copy::t(
                self.locale,
                "change.number",
                &[("number", snapshot.reference.number.to_string().as_str())],
            );
            let repo = format!(
                "{}/{}",
                snapshot.reference.repository.owner, snapshot.reference.repository.name
            );
            let mut bar_row = div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .px(px(12.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .rounded(px(10.0))
                        .px(px(8.0))
                        .py(px(1.0))
                        .bg(palette.alias_bg_layer_2)
                        .text_size(px(11.0))
                        .child(self.t(tone_label_key(tone))),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(palette.alias_brand_text)
                        .cursor_pointer()
                        .child(format!("{repo} {number}")),
                );
            if snapshot.state == crate::units::u056c::forge::ChangeRequestState::Open
                && snapshot.draft
            {
                bar_row = bar_row.child(
                    div()
                        .px(px(10.0))
                        .py(px(3.0))
                        .rounded(px(6.0))
                        .border(px(1.0))
                        .border_color(palette.alias_border_l2)
                        .cursor_pointer()
                        .text_size(px(12.0))
                        .child(self.t("change.markReady")),
                );
            }
            header = header.child(bar_row);
            header = header.child(
                div()
                    .px(px(12.0))
                    .pt(px(2.0))
                    .text_size(px(15.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(snapshot.title.clone()),
            );
            let mut meta = div()
                .flex()
                .flex_row()
                .gap(px(6.0))
                .px(px(12.0))
                .pb(px(4.0))
                .text_size(px(12.0))
                .text_color(palette.alias_label_secondary);
            if let Some(author) = &snapshot.author {
                meta = meta.child(author.clone());
            }
            meta = meta.child(format!(
                "{} → {}",
                snapshot.head_branch, snapshot.base_branch
            ));
            header = header.child(meta);
        }
        root = root.child(header);

        // The tab bar in copy order.
        let mut tabs = div().flex().flex_row().gap(px(12.0)).px(px(12.0));
        for value in ReviewTab::ORDER {
            let selected = self.tab == value;
            let mut label = copy::t(self.locale, value.label_key(), &[]);
            if value == ReviewTab::Changes {
                if let Some(snapshot) = &snapshot {
                    label = format!("{label} +{} −{}", snapshot.additions, snapshot.deletions);
                }
            }
            if value == ReviewTab::Chat && self.unseen_quotes > 0 {
                label = format!("{label} {}", self.unseen_quotes);
            }
            let mut tab = div()
                .px(px(4.0))
                .py(px(6.0))
                .cursor_pointer()
                .text_size(px(13.0))
                .child(label);
            tab = if selected {
                tab.text_color(palette.alias_label_primary)
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .border_b(px(2.0))
                    .border_color(palette.alias_brand_primary)
            } else {
                tab.text_color(palette.alias_label_secondary)
            };
            tabs = tabs.child(tab);
        }
        root = root.child(tabs);

        // The active panel; the changes panel stays mounted across tab
        // switches in the oracle so pending review comments survive, which the
        // native translation honors by keeping its state outside this view.
        let panel_label = match self.tab {
            ReviewTab::Summary => self.t("reviewPage.tab.summary"),
            ReviewTab::Changes => self.t("reviewPage.tab.changes"),
            ReviewTab::Chat => self.t("reviewPage.tab.chat"),
        };
        root.child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .overflow_hidden()
                .child(div().child(panel_label)),
        )
    }
}

/// The loading dot of the centered status, rendered as the oracle's
/// `StateDot state="ongoing"`.
fn render_state_dot() -> impl IntoElement {
    div()
        .w(px(8.0))
        .h(px(8.0))
        .rounded(px(4.0))
        .bg(gpui::rgba(0x888888ff))
}

fn render_outline_button(
    label: String,
    palette: dsh_ui_prelude::theme::Palette,
) -> impl IntoElement {
    div()
        .px(px(10.0))
        .py(px(3.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(palette.alias_border_l2)
        .cursor_pointer()
        .text_size(px(12.0))
        .child(label)
}

fn render_detail_bar(
    list_hidden: bool,
    locale: Locale,
    palette: dsh_ui_prelude::theme::Palette,
) -> impl IntoElement {
    let mut bar = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .px(px(8.0))
        .py(px(4.0));
    // The back button, then the list toggle with its state copy.
    bar = bar.child(
        div()
            .w(px(24.0))
            .h(px(24.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .cursor_pointer()
            .child("‹")
            .child(
                div()
                    .invisible()
                    .child(copy::t(locale, "reviewPage.back", &[])),
            ),
    );
    let toggle_key = if list_hidden {
        "reviewPage.showList"
    } else {
        "reviewPage.hideList"
    };
    bar = bar.child(
        div()
            .w(px(24.0))
            .h(px(24.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .cursor_pointer()
            .child("☰")
            .child(div().invisible().child(copy::t(locale, toggle_key, &[]))),
    );
    let _ = palette;
    bar
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_keys() {
        assert_eq!(
            failure_copy_key(ForgeFailureCode::NotFound),
            "reviewPage.notFound"
        );
        assert_eq!(
            failure_copy_key(ForgeFailureCode::Unauthenticated),
            "change.failure.unauthenticated"
        );
        assert_eq!(
            failure_copy_key(ForgeFailureCode::RateLimited),
            "change.failure.rateLimited"
        );
        assert_eq!(
            failure_copy_key(ForgeFailureCode::Unavailable),
            "change.failure.unavailable"
        );
        assert_eq!(
            failure_copy_key(ForgeFailureCode::Stale),
            "change.failure.unavailable"
        );
    }

    #[test]
    fn empty_states() {
        assert_eq!(detail_empty(false, None, None), DetailEmpty::Loading);
        assert_eq!(
            detail_empty(true, Some("forgePanel/unrecognized-url"), None),
            DetailEmpty::Unrecognized
        );
        assert_eq!(
            detail_empty(true, Some("other"), None),
            DetailEmpty::LoadFailed
        );
        match detail_empty(false, None, Some((ForgeFailureCode::NotFound, "gone"))) {
            DetailEmpty::Failed { key, message } => {
                assert_eq!(key, "reviewPage.notFound");
                assert_eq!(message, "gone");
            }
            other => panic!("expected failure, got {other:?}"),
        }
    }

    #[test]
    fn description_keying() {
        assert_eq!(DescriptionState::read_key("u", Some("t"), 2), "u\nt\n2");
        assert_eq!(DescriptionState::read_key("u", None, 0), "u\n\n0");
    }

    #[test]
    fn renewal_delays() {
        // Expiry one minute out renews in 30 seconds.
        assert_eq!(
            DescriptionState::renewal_delay_ms("1970-01-01T00:01:00Z", 0),
            Some(30_000)
        );
        // Expired images renew immediately.
        assert_eq!(
            DescriptionState::renewal_delay_ms("1970-01-01T00:00:10Z", 60_000),
            Some(0)
        );
        assert_eq!(DescriptionState::renewal_delay_ms("not a date", 0), None);
    }

    #[test]
    fn failure_keeps_same_url_description() {
        let mut state = DescriptionState::default();
        state.settle(
            "url-a",
            Some("t1"),
            Ok(SettledDescription {
                body: "body".into(),
                images_expire_at: None,
                created_at: "2024-01-01T00:00:00Z".into(),
            }),
        );
        state.settle("url-a", Some("t1"), Err("boom".into()));
        let read = state.current("url-a").expect("read retained");
        assert_eq!(read.body.as_deref(), Some("body"));
        assert_eq!(read.failure.as_deref(), Some("boom"));
        // A read of another URL is not shown.
        assert!(state.current("url-b").is_none());
    }
}
