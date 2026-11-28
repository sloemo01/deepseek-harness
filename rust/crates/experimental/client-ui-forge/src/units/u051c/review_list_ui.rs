//! Native GPUI render adapter of the review page's list column.
//!
//! Translates `packages/experimental/client-ui-forge/src/client/review-page/ReviewList.tsx`
//! node by node: the search box that also opens a pasted change request link, the
//! repository filter menu, one foldable section per list with its items, empty state,
//! skeleton rows, and failure notices. All list semantics live in
//! [`super::review_lists`]; this adapter only presents them.

use std::rc::Rc;

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{
    self, AnyElement, App, Context, FocusHandle, KeyDownEvent, SharedString, Window,
};
use dsh_ui_prelude::{ActiveTheme, FocusRing, div, icon, px};

use crate::units::u044::types::{ChecksRollup, ForgeReviewFrame, ForgeViewerFilter};
use crate::units::u048a::format::{format_ago, format_short_ago};
use crate::units::u048a::locales;
use crate::units::u048a::ui::change_request_glyph;

use super::review_lists::{
    ReviewHintTone, ReviewItem, ReviewRepository, ReviewSection, pasted_url, review_hint,
    review_repositories, review_sections, search_items, summary_tone,
};

/// How list items show: two lines each, or one line each with the rest on hover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewView {
    Detailed,
    Compact,
}

/// A user interaction the column reports to its owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReviewListEvent {
    /// Show a change request in full.
    Select(String),
    /// Change the search text.
    Search(String),
    /// Read the lists in one repository, or in every repository.
    Scope(Option<ReviewRepository>),
    /// Toggle whether the review-requested list leaves out team requests.
    ToggleDirect,
    /// Choose how list items show.
    View(ReviewView),
    /// Fold or unfold a section.
    Fold(ForgeViewerFilter),
    /// Read every list again.
    Refresh,
    /// Open the list stream again after it stopped.
    Retry,
    /// Copy text and report the outcome.
    CopyText(String),
}

/// Locale copy lookup with `{name}` interpolation of string parameters.
pub fn tr(locale: &str, key: &str, params: &[(&str, &str)]) -> String {
    let template = locales::copy(locale, key).unwrap_or(key);
    let mut out = template.to_string();
    for (name, value) in params {
        out = out.replace(&format!("{{{name}}}"), value);
    }
    out
}

fn copy(locale: &str, key: &str) -> SharedString {
    SharedString::from(locales::copy(locale, key).unwrap_or(key).to_string())
}

/// The section title key of each list.
pub fn section_key(filter: ForgeViewerFilter) -> &'static str {
    match filter {
        ForgeViewerFilter::ReviewRequested => "reviewPage.section.reviewRequested",
        ForgeViewerFilter::Authored => "reviewPage.section.authored",
        ForgeViewerFilter::Involved => "reviewPage.section.involved",
    }
}

/**
 * Bar widths of the skeleton rows, in percent of a row's text column: the
 * title's first line, its second line or 0 for a one-line title, and the meta
 * line.
 */
pub const SKELETON_ROWS: [(u32, u32, u32); 6] = [
    (94, 46, 38),
    (82, 0, 45),
    (97, 63, 33),
    (71, 0, 41),
    (90, 35, 48),
    (86, 57, 36),
];

fn fill(cx: &App) -> gpui::Hsla {
    cx.theme().palette.alias_interactive_bg_hover.into()
}

/// One skeleton bar with the width of a percent of its row's text column.
fn skeleton_bar(percent: u32, width: f32, cx: &App) -> impl IntoElement {
    div()
        .h(px(8.0))
        .w(px(width * percent as f32 / 100.0))
        .rounded(px(3.0))
        .bg(fill(cx))
}

/**
 * Listed change requests drawn as skeletons while a list is read. They carry no
 * text and are hidden from assistive technology; the caller marks the busy
 * region.
 */
pub fn skeleton_items(view: ReviewView, count: usize, cx: &App) -> impl IntoElement {
    let width = 240.0f32;
    div()
        .flex()
        .flex_col()
        .children(
            SKELETON_ROWS
                .iter()
                .take(count)
                .map(|&(title, wrapped, meta)| match view {
                    ReviewView::Compact => div()
                        .flex()
                        .items_center()
                        .gap(px(9.0))
                        .px(px(10.0))
                        .py(px(5.0))
                        .child(div().size(px(14.0)).rounded(px(7.0)).bg(fill(cx)))
                        .child(skeleton_bar(title, width, cx))
                        .child(div().w(px(24.0)).h(px(8.0)).rounded(px(3.0)).bg(fill(cx)))
                        .into_any_element(),
                    ReviewView::Detailed => div()
                        .flex()
                        .items_start()
                        .gap(px(9.0))
                        .px(px(10.0))
                        .py(px(8.0))
                        .child(div().size(px(16.0)).rounded(px(8.0)).bg(fill(cx)))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(5.0))
                                .child(skeleton_bar(title, width, cx))
                                .when(wrapped > 0, |row| {
                                    row.child(skeleton_bar(wrapped, width, cx))
                                })
                                .child(skeleton_bar(meta, width, cx)),
                        )
                        .into_any_element(),
                }),
        )
}

/// Props of one list item, in either view.
struct ItemRender<'a> {
    item: &'a ReviewItem,
    filter: ForgeViewerFilter,
    selected: bool,
    qualified: bool,
    now: i64,
    locale: &'a str,
}

/// The closing issues of an item: the first issue's number, and how many more.
fn issues_text(item: &ReviewItem, locale: &str) -> Option<String> {
    let first = item.summary.closing_issues.first()?;
    let more =
        item.summary.closing_issues.len() - 1 + usize::from(item.summary.closing_issues_truncated);
    let number = tr(
        locale,
        "change.number",
        &[("number", &first.number.to_string())],
    );
    if more > 0 {
        let key = if item.summary.closing_issues_truncated {
            "reviewPage.issuesMoreTruncated"
        } else {
            "reviewPage.issuesMore"
        };
        Some(format!(
            "{number} {}",
            tr(locale, key, &[("count", &more.to_string())])
        ))
    } else {
        Some(number)
    }
}

fn hint_colors(tone: Option<ReviewHintTone>, cx: &App) -> gpui::Hsla {
    let p = cx.theme().palette;
    match tone {
        Some(ReviewHintTone::Error) => p.alias_state_error_primary.into(),
        Some(ReviewHintTone::Success) => p.alias_state_success_primary.into(),
        None => p.alias_label_tertiary.into(),
    }
}

/// The meta line of an item: its name, author, update time, the issues it
/// closes, and what follows them.
fn item_meta(render: &ItemRender, name: String, ago: Option<String>, cx: &App) -> impl IntoElement {
    let p = cx.theme().palette;
    let separator = || {
        div()
            .px(px(4.0))
            .text_color(p.alias_label_tertiary)
            .child(SharedString::from("·"))
    };
    let mut line = div()
        .flex()
        .items_center()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_size(px(11.0))
        .text_color(p.alias_label_tertiary)
        .child(SharedString::from(name));
    if let Some(author) = &render.item.summary.author {
        line = line.child(separator()).child(
            div()
                .overflow_hidden()
                .text_ellipsis()
                .child(SharedString::from(author.login.clone())),
        );
    }
    if let Some(ago) = ago {
        line = line.child(separator()).child(SharedString::from(ago));
    }
    if let Some(issues) = issues_text(render.item, render.locale) {
        line = line.child(separator()).child(
            div()
                .flex()
                .items_center()
                .gap(px(3.0))
                .child(SharedString::from("⊙"))
                .child(SharedString::from(issues)),
        );
    }
    line
}

/// One listed change request.
fn detailed_item(render: &ItemRender, cx: &App) -> impl IntoElement {
    let p = cx.theme().palette;
    let summary = &render.item.summary;
    let repository = &summary.r#ref.repository;
    let number = summary.r#ref.number;
    let hint = review_hint(summary, render.filter);
    let ago = format_ago(&summary.updated_at, render.now, render.locale);
    let checks = (summary.checks_rollup != ChecksRollup::None).then_some(summary.checks_rollup);
    let name = if render.qualified {
        format!("{}#{}", repository.name, number)
    } else {
        tr(
            render.locale,
            "change.number",
            &[("number", &number.to_string())],
        )
    };
    let selected = render.selected;
    let url = summary.url.clone();
    let tone = summary_tone(summary);
    let meta = item_meta(render, name, ago, cx).into_any_element();
    div()
        .id(SharedString::from(format!("review-item-{url}")))
        .cursor_pointer()
        .flex()
        .items_start()
        .gap(px(9.0))
        .px(px(10.0))
        .py(px(8.0))
        .w_full()
        .when(selected, |row| row.bg(p.alias_interactive_bg_hover))
        .child(
            div()
                .flex_none()
                .pt(px(1.0))
                .child(change_request_glyph(tone, checks, 16.0, cx)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(19.0))
                        .text_color(p.alias_label_primary)
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(SharedString::from(summary.title.clone())),
                )
                .child({
                    let mut line = div().flex().items_center();
                    line = line.child(meta);
                    if let Some(hint) = &hint {
                        let params: Vec<(&str, &str)> = hint
                            .params
                            .iter()
                            .map(|(key, value)| (key.as_str(), value.as_str()))
                            .collect();
                        line = line.child(
                            div()
                                .px(px(4.0))
                                .text_color(hint_colors(hint.tone, cx))
                                .text_size(px(11.0))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(SharedString::from(tr(render.locale, hint.key, &params))),
                        );
                    }
                    line
                }),
        )
}

/// One listed change request on one line: its glyph, its title, and its update time.
fn compact_item(render: &ItemRender, cx: &App) -> impl IntoElement {
    let p = cx.theme().palette;
    let summary = &render.item.summary;
    let checks = (summary.checks_rollup != ChecksRollup::None).then_some(summary.checks_rollup);
    let time = format_short_ago(&summary.updated_at, render.now, render.locale);
    let url = summary.url.clone();
    let selected = render.selected;
    div()
        .id(SharedString::from(format!("review-item-{url}")))
        .cursor_pointer()
        .flex()
        .items_center()
        .gap(px(9.0))
        .px(px(10.0))
        .py(px(5.0))
        .w_full()
        .when(selected, |row| row.bg(p.alias_interactive_bg_hover))
        .child(div().flex_none().child(change_request_glyph(
            summary_tone(summary),
            checks,
            16.0,
            cx,
        )))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(13.0))
                .text_color(p.alias_label_primary)
                .child(SharedString::from(summary.title.clone())),
        )
        .when_some(time, |row, time| {
            row.child(
                div()
                    .flex_none()
                    .text_size(px(11.0))
                    .text_color(p.alias_label_tertiary)
                    .child(SharedString::from(time)),
            )
        })
}

/// A section's failure: the sign-in command for an unauthenticated GitHub
/// host, otherwise the reason.
fn section_failure(
    section: &ReviewSection,
    locale: &str,
    emit: &Rc<dyn Fn(ReviewListEvent)>,
    cx: &App,
) -> Option<impl IntoElement> {
    let failure = section.failure.as_ref()?;
    let p = cx.theme().palette;
    let host = failure.host.clone();
    let body: AnyElement = match failure.failure.code {
        crate::units::u044::types::ForgeFailureCode::Unauthenticated => {
            let command = super::mount::sign_in_command(&failure.forge, &failure.host);
            let mut notice = div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(SharedString::from(tr(
                    locale,
                    "reviewPage.signIn",
                    &[("host", &host)],
                )));
            if let Some(command) = command {
                let copy_command = command.clone();
                let emit = emit.clone();
                notice = notice.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .px(px(4.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .bg(p.alias_bg_layer_2)
                                .text_size(px(11.0))
                                .child(SharedString::from(command)),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("copy-signin-{host}")))
                                .cursor_pointer()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .border_1()
                                .border_color(p.alias_border_l2)
                                .text_size(px(11.0))
                                .child(copy(locale, "signin.copy"))
                                .on_click(move |_, _, _| {
                                    emit(ReviewListEvent::CopyText(copy_command.clone()))
                                }),
                        ),
                );
            }
            notice.into_any_element()
        }
        crate::units::u044::types::ForgeFailureCode::RateLimited => div()
            .child(copy(locale, "change.failure.rateLimited"))
            .into_any_element(),
        _ => div()
            .child(SharedString::from(tr(
                locale,
                "reviewPage.listFailed",
                &[("host", &host), ("message", &failure.failure.message)],
            )))
            .into_any_element(),
    };
    Some(
        div()
            .mx(px(10.0))
            .my(px(6.0))
            .px(px(8.0))
            .py(px(6.0))
            .rounded(px(5.0))
            .bg(p.alias_bg_layer_2)
            .text_size(px(12.0))
            .text_color(p.alias_label_secondary)
            .child(body),
    )
}

/// The filter menu's rows, laid out like the Session list's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FilterMenuRow {
    Label(&'static str),
    View {
        compact: bool,
        chosen: bool,
    },
    Separator,
    Repository {
        repository: Option<ReviewRepository>,
        chosen: bool,
    },
    DirectOnly {
        direct_only: bool,
        chosen: bool,
    },
}

/**
 * Compose the filter menu: the list view, the repository the lists are read
 * in, and whether team requests show. Lists read in one repository name only
 * that one, so the menu offers the repositories remembered from the lists of
 * every repository, with those the shown lists name and the chosen one, which
 * stays offered while its lists are empty.
 */
pub fn filter_menu_rows(
    frame: Option<&ForgeReviewFrame>,
    repository: Option<&ReviewRepository>,
    remembered: &[ReviewRepository],
    direct_only: bool,
    view: ReviewView,
) -> Vec<FilterMenuRow> {
    let mut groups: Vec<&[ReviewRepository]> = vec![remembered];
    let named = review_repositories(frame);
    groups.push(&named);
    let chosen_row: &[ReviewRepository] = match repository {
        Some(repository) => std::slice::from_ref(repository),
        None => &[],
    };
    groups.push(chosen_row);
    let offered = super::review_lists::merge_repositories(&groups);
    let chosen = repository.map(|repository| repository.qualified().to_lowercase());
    let mut rows = vec![
        FilterMenuRow::Label("reviewPage.filter.view"),
        FilterMenuRow::View {
            compact: false,
            chosen: view == ReviewView::Detailed,
        },
        FilterMenuRow::View {
            compact: true,
            chosen: view == ReviewView::Compact,
        },
        FilterMenuRow::Separator,
        FilterMenuRow::Label("reviewPage.filter.repository"),
        FilterMenuRow::Repository {
            repository: None,
            chosen: chosen.is_none(),
        },
    ];
    rows.extend(offered.into_iter().map(|repository| {
        let is_chosen = Some(repository.qualified().to_lowercase()) == chosen;
        FilterMenuRow::Repository {
            repository: Some(repository),
            chosen: is_chosen,
        }
    }));
    rows.push(FilterMenuRow::Separator);
    rows.push(FilterMenuRow::Label("reviewPage.filter.requests"));
    rows.push(FilterMenuRow::DirectOnly {
        direct_only: false,
        chosen: !direct_only,
    });
    rows.push(FilterMenuRow::DirectOnly {
        direct_only: true,
        chosen: direct_only,
    });
    rows
}

/// The review page's list column.
pub struct ReviewListView {
    /// The latest list frame, or None before the first.
    pub frame: Option<ForgeReviewFrame>,
    /// Why the list stream stopped, or None while it runs.
    pub stopped: Option<(String, String)>,
    /// URL of the change request shown in full, or None.
    pub selected: Option<String>,
    /// Search text.
    pub query: String,
    /// Repository the lists are read in, or None for every repository.
    pub repository: Option<ReviewRepository>,
    /// Whether the review-requested list leaves out requests made only of the user's teams.
    pub direct_only: bool,
    /// Folded sections.
    pub folded: Vec<ForgeViewerFilter>,
    /// Whether a refresh the reader asked for is in flight.
    pub refreshing: bool,
    /// Current epoch milliseconds for relative times.
    pub now: i64,
    /// Repositories the lists named while read in every repository.
    pub repositories: Vec<ReviewRepository>,
    /// How list items show.
    pub view: ReviewView,
    /// Forge panel copy locale.
    pub locale: String,
    /// The sink interactions report to.
    pub on_event: Rc<dyn Fn(ReviewListEvent)>,
    focus: FocusHandle,
}

impl ReviewListView {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        locale: impl Into<String>,
        now: i64,
        on_event: Rc<dyn Fn(ReviewListEvent)>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            frame: None,
            stopped: None,
            selected: None,
            query: String::new(),
            repository: None,
            direct_only: false,
            folded: Vec::new(),
            refreshing: false,
            now,
            repositories: Vec::new(),
            view: ReviewView::Detailed,
            locale: locale.into(),
            on_event,
            focus: cx.focus_handle(),
        }
    }

    fn emit(&self, event: ReviewListEvent) {
        (self.on_event)(event);
    }
}

impl Render for ReviewListView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let locale = self.locale.clone();
        let now = self.now;
        let pasted = pasted_url(&self.query);
        let sections = review_sections(self.frame.as_ref(), self.direct_only);
        let qualified = review_repositories(self.frame.as_ref()).len() > 1;
        let emit = self.on_event.clone();

        // The body under the search box.
        let body: AnyElement = if self.stopped.is_some() && self.frame.is_none() {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.0))
                .py(px(24.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(p.alias_label_secondary)
                        .child(copy(&locale, "reviewPage.streamFailed")),
                )
                .child({
                    let emit = emit.clone();
                    div()
                        .id("review-retry")
                        .cursor_pointer()
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(4.0))
                        .border_1()
                        .border_color(p.alias_border_l2)
                        .text_size(px(12.0))
                        .child(copy(&locale, "retry"))
                        .on_click(move |_, _, _| emit(ReviewListEvent::Retry))
                })
                .into_any_element()
        } else if self.frame.is_none() {
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .px(px(10.0))
                        .py(px(8.0))
                        .child(div().w(px(120.0)).h(px(10.0)).rounded(px(3.0)).bg(fill(cx))),
                )
                .child(skeleton_items(self.view, SKELETON_ROWS.len(), cx))
                .into_any_element()
        } else if sections.is_empty() {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.0))
                .py(px(32.0))
                .px(px(16.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(p.alias_label_primary)
                        .child(copy(&locale, "reviewPage.noHosts")),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(p.alias_label_tertiary)
                        .child(copy(&locale, "reviewPage.noHostsHint")),
                )
                .into_any_element()
        } else {
            let mut list = div().flex().flex_col();
            for section in &sections {
                let title = copy(&locale, section_key(section.filter));
                let open = !self.folded.contains(&section.filter);
                let filter = section.filter;
                let emit_fold = emit.clone();
                let chevron = icon("chevron-down-outline")
                    .size(12.0)
                    .color(p.alias_label_tertiary);
                let mut header = div()
                    .id(SharedString::from(format!(
                        "review-section-{}",
                        match filter {
                            ForgeViewerFilter::ReviewRequested => "review-requested",
                            ForgeViewerFilter::Authored => "authored",
                            ForgeViewerFilter::Involved => "involved",
                        }
                    )))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .child(if open {
                        chevron
                    } else {
                        // Folded sections point the chevron right; native icon rotation is a style detail.
                        chevron
                    })
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.0))
                            .text_color(p.alias_label_primary)
                            .child(title),
                    )
                    .on_click(move |_, _, _| emit_fold(ReviewListEvent::Fold(filter)));
                if section.items.is_some() {
                    header = header.child(
                        div()
                            .text_size(px(11.0))
                            .text_color(p.alias_label_tertiary)
                            .child(SharedString::from(section.total.to_string())),
                    );
                }
                let mut section_el = div().flex().flex_col().child(header);
                if open {
                    if let Some(failure) = section_failure(section, &locale, &emit, cx) {
                        section_el = section_el.child(failure);
                    }
                    match &section.items {
                        None => {
                            if section.failure.is_none() {
                                section_el = section_el.child(skeleton_items(self.view, 3, cx));
                            }
                        }
                        Some(items) => {
                            let shown: Vec<&ReviewItem> = search_items(items, &self.query);
                            if shown.is_empty() {
                                let key = if self.query.trim().is_empty() {
                                    "reviewPage.empty.section"
                                } else {
                                    "reviewPage.empty.search"
                                };
                                section_el = section_el.child(
                                    div()
                                        .px(px(10.0))
                                        .py(px(8.0))
                                        .text_size(px(12.0))
                                        .text_color(p.alias_label_tertiary)
                                        .child(copy(&locale, key)),
                                );
                            } else {
                                let mut rows = div().flex().flex_col();
                                for item in &shown {
                                    let render = ItemRender {
                                        item,
                                        filter: section.filter,
                                        selected: self.selected.as_deref()
                                            == Some(item.summary.url.as_str()),
                                        qualified,
                                        now,
                                        locale: &locale,
                                    };
                                    let url = item.summary.url.clone();
                                    let emit_select = emit.clone();
                                    let row = match self.view {
                                        ReviewView::Compact => {
                                            compact_item(&render, cx).into_any_element()
                                        }
                                        ReviewView::Detailed => {
                                            detailed_item(&render, cx).into_any_element()
                                        }
                                    };
                                    rows = rows.child(
                                        div()
                                            .id(SharedString::from(format!("review-row-{url}")))
                                            .cursor_pointer()
                                            .on_click(move |_, _, _| {
                                                emit_select(ReviewListEvent::Select(url.clone()))
                                            })
                                            .child(row),
                                    );
                                }
                                section_el = section_el.child(rows);
                            }
                            if section.truncated && self.query.trim().is_empty() {
                                let remaining = section.total - shown_len(section, &self.query);
                                section_el = section_el.child(
                                    div()
                                        .px(px(10.0))
                                        .py(px(6.0))
                                        .text_size(px(11.0))
                                        .text_color(p.alias_label_tertiary)
                                        .child(SharedString::from(tr(
                                            &locale,
                                            "reviewPage.truncated",
                                            &[("count", &remaining.to_string())],
                                        ))),
                                );
                            }
                        }
                    }
                }
                list = list.child(section_el);
            }
            list.into_any_element()
        };

        // The search box: Enter opens a pasted link, Escape clears the text.
        let search = div().px(px(10.0)).py(px(6.0)).child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(5.0))
                .border_1()
                .border_color(p.alias_border_l2)
                .child(
                    icon("search-outline")
                        .size(16.0)
                        .color(p.alias_label_tertiary),
                )
                .child(
                    div()
                        .flex_1()
                        .text_size(px(13.0))
                        .when(self.query.is_empty(), |el| {
                            el.text_color(p.alias_label_tertiary)
                                .child(copy(&locale, "reviewPage.search"))
                        })
                        .when(!self.query.is_empty(), |el| {
                            el.text_color(p.alias_label_primary)
                                .child(SharedString::from(self.query.clone()))
                        }),
                ),
        );

        // The pasted-URL row over the body.
        let mut list_body = div()
            .id("review-list-scroll")
            .flex_1()
            .overflow_y_scroll()
            .flex()
            .flex_col();
        if let Some(url) = pasted {
            let emit_open = emit.clone();
            let text = tr(&locale, "reviewPage.openUrl", &[("url", &url)]);
            list_body = list_body.child(
                div()
                    .id("review-open-url")
                    .cursor_pointer()
                    .mx(px(10.0))
                    .my(px(4.0))
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(5.0))
                    .bg(p.alias_bg_layer_2)
                    .text_size(px(12.0))
                    .text_color(p.alias_label_primary)
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(SharedString::from(text))
                    .on_click(move |_, _, _| emit_open(ReviewListEvent::Select(url.clone()))),
            );
        }
        list_body = list_body.child(body);

        div()
            .id("forge-review-list")
            .track_focus(&self.focus)
            .tab_index(0)
            .focus_ring(cx)
            .size_full()
            .flex()
            .flex_col()
            .bg(p.alias_bg_base)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "enter" => {
                        if let Some(url) = pasted_url(&this.query) {
                            this.emit(ReviewListEvent::Select(url));
                            window.prevent_default();
                        }
                    }
                    "escape" => {
                        if !this.query.is_empty() {
                            this.query.clear();
                            this.emit(ReviewListEvent::Search(String::new()));
                            cx.notify();
                            window.prevent_default();
                        }
                    }
                    "backspace" => {
                        if this.query.pop().is_some() {
                            let query = this.query.clone();
                            this.emit(ReviewListEvent::Search(query));
                            cx.notify();
                            window.prevent_default();
                        }
                    }
                    _ => {
                        if let Some(text) = event.keystroke.key_char.as_deref() {
                            if !text.chars().any(|c| c.is_control()) {
                                this.query.push_str(text);
                                let query = this.query.clone();
                                this.emit(ReviewListEvent::Search(query));
                                cx.notify();
                                window.prevent_default();
                            }
                        }
                    }
                }
            }))
            .child(
                // The list header: the title, the refresh button, and the filter menu.
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .px(px(10.0))
                    .py(px(8.0))
                    .border_b_1()
                    .border_color(p.alias_border_l2)
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(14.0))
                            .text_color(p.alias_label_primary)
                            .child(copy(&locale, "reviewPage.title")),
                    )
                    .child({
                        let emit = emit.clone();
                        let busy = self.refreshing
                            || self.frame.as_ref().is_some_and(|frame| frame.reading);
                        div()
                            .id("review-refresh")
                            .cursor_pointer()
                            .p(px(3.0))
                            .rounded(px(4.0))
                            .when(busy, |el| el.opacity(0.5))
                            .child(
                                icon("refresh-outline")
                                    .size(16.0)
                                    .color(p.alias_label_secondary),
                            )
                            .on_click(move |_, _, _| emit(ReviewListEvent::Refresh))
                    })
                    .child(
                        div()
                            .id("review-filter")
                            .cursor_pointer()
                            .p(px(3.0))
                            .rounded(px(4.0))
                            .child(
                                icon("sliders-two-outline")
                                    .size(16.0)
                                    .color(p.alias_label_secondary),
                            ),
                    ),
            )
            .child(search)
            .child(list_body)
    }
}

/// The number of items a section shows under one query, for the truncation notice.
fn shown_len(section: &ReviewSection, query: &str) -> u64 {
    match &section.items {
        Some(items) => search_items(items, query).len() as u64,
        None => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_keys_match_the_filter() {
        assert_eq!(
            section_key(ForgeViewerFilter::ReviewRequested),
            "reviewPage.section.reviewRequested"
        );
        assert_eq!(
            section_key(ForgeViewerFilter::Authored),
            "reviewPage.section.authored"
        );
        assert_eq!(
            section_key(ForgeViewerFilter::Involved),
            "reviewPage.section.involved"
        );
    }

    #[test]
    fn filter_menu_offers_every_repository_choice() {
        let repository = ReviewRepository {
            owner: "o".into(),
            name: "r".into(),
        };
        let rows = filter_menu_rows(None, Some(&repository), &[], true, ReviewView::Compact);
        assert!(rows.iter().any(|row| matches!(
            row,
            FilterMenuRow::View {
                compact: true,
                chosen: true
            }
        )));
        assert!(rows.iter().any(|row| matches!(
            row,
            FilterMenuRow::Repository {
                repository: None,
                chosen: false
            }
        )));
        assert!(rows.iter().any(|row| matches!(
            row,
            FilterMenuRow::Repository {
                repository: Some(_),
                chosen: true
            }
        )));
        assert!(rows.iter().any(|row| matches!(
            row,
            FilterMenuRow::DirectOnly {
                direct_only: true,
                chosen: true
            }
        )));
    }

    #[test]
    fn filter_menu_all_repositories_chosen_without_scope() {
        let rows = filter_menu_rows(None, None, &[], false, ReviewView::Detailed);
        assert!(rows.iter().any(|row| matches!(
            row,
            FilterMenuRow::Repository {
                repository: None,
                chosen: true
            }
        )));
        assert!(rows.iter().any(|row| matches!(
            row,
            FilterMenuRow::View {
                compact: false,
                chosen: true
            }
        )));
        assert!(rows.iter().any(|row| matches!(
            row,
            FilterMenuRow::DirectOnly {
                direct_only: false,
                chosen: true
            }
        )));
    }
}
