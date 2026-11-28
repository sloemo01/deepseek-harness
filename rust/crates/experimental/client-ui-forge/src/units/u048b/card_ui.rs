//! GPUI render adapter of the change request card and its overview rows.
//!
//! The visual translation follows `Forge.module.css` and
//! `ChangeRequestOverview.module.css`: the card is a filled block on the
//! platform surface, its 36px head line carries the lifecycle glyph, the
//! title, the number, the checks mark, the actions menu, and the expansion
//! chevron; expanded details are fact rows of a 24px icon column, the value,
//! an optional trailing part, and a 12px chevron column.

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{self, AnyElement, App, Context, FocusHandle, SharedString, Window};
use dsh_ui_prelude::{ActiveTheme, FocusRing, div, icon, px};

use crate::units::u044::types::{
    ChangeRequestSnapshot, ChangeRequestState, ForgePanelChangeRequest,
};
use crate::units::u048a::locales;
use crate::units::u048a::status::{self, ChangeRequestTone};
use crate::units::u048a::ui::{change_request_glyph, check_glyph};

use super::card::{
    self, CardMark, DotState, card_menu_items, card_name, card_title, diff_size, finished, mark_of,
    merge_state_text, notice_of, review_outcome, status_text, threads_trailing,
};
use super::overview::{self, checks_value};

fn copy(locale: &str, key: &str) -> SharedString {
    SharedString::from(locales::copy(locale, key).unwrap_or(key).to_string())
}

fn tone_color_opt(tone: Option<&str>, cx: &App) -> Option<gpui::Hsla> {
    let p = cx.theme().palette;
    match tone {
        Some("error") | Some("closed") => Some(p.alias_state_error_primary.into()),
        Some("success") => Some(p.alias_state_success_primary.into()),
        Some("pending") => Some(p.alias_state_warn_primary.into()),
        Some("merged") => Some(p.alias_state_done_primary.into()),
        _ => None,
    }
}

/// Color of one hover-card state dot.
pub fn dot_color(state: DotState, cx: &App) -> gpui::Hsla {
    let p = cx.theme().palette;
    match state {
        DotState::Error => p.alias_state_error_primary.into(),
        DotState::Done => p.alias_state_success_primary.into(),
        DotState::Ongoing => p.alias_state_warn_primary.into(),
        DotState::Idle => p.alias_label_tertiary.into(),
    }
}

/// A speech bubble, the glyph of review threads, drawn as the TSX SVG path.
pub fn thread_glyph(size: f32, cx: &App) -> impl IntoElement {
    let color: gpui::Hsla = cx.theme().palette.alias_label_tertiary.into();
    gpui::canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let scale = bounds.size.width / px(16.0);
            let at = |x: f32, y: f32| bounds.origin + gpui::point(px(x) * scale, px(y) * scale);
            let mut path = gpui::PathBuilder::stroke(px(1.2) * scale);
            // M3 4.2 C3 3.5 3.5 3 4.2 3 h7.6 c.7 0 1.2.5 1.2 1.2 v5.4 c0 .7-.5 1.2-1.2 1.2 H7.3 L4.6 13 v-2.2 h-.4 c-.7 0-1.2-.5-1.2-1.2 z
            path.move_to(at(3.0, 4.2));
            path.curve_to(at(4.2, 3.0), at(3.0, 3.0));
            path.line_to(at(11.8, 3.0));
            path.curve_to(at(13.0, 4.2), at(13.0, 3.0));
            path.line_to(at(13.0, 9.6));
            path.curve_to(at(11.8, 10.8), at(13.0, 10.8));
            path.line_to(at(7.3, 10.8));
            path.line_to(at(4.6, 13.0));
            path.line_to(at(4.6, 10.8));
            path.line_to(at(4.2, 10.8));
            path.curve_to(at(3.0, 9.6), at(3.0, 10.8));
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .flex_none()
    .size(px(size))
}

/// An issue: a ring around a dot, drawn as the TSX SVG.
pub fn issue_glyph(size: f32, cx: &App) -> impl IntoElement {
    let color: gpui::Hsla = cx.theme().palette.alias_label_tertiary.into();
    gpui::canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let scale = bounds.size.width / px(16.0);
            let center = bounds.origin + gpui::point(px(8.0) * scale, px(8.0) * scale);
            let ring_r = px(6.0) * scale;
            let mut ring = gpui::PathBuilder::stroke(px(1.3) * scale);
            ring.move_to(center + gpui::point(ring_r, px(0.0)));
            ring.arc_to(
                gpui::point(ring_r, ring_r),
                px(0.0),
                false,
                true,
                center - gpui::point(ring_r, px(0.0)),
            );
            ring.arc_to(
                gpui::point(ring_r, ring_r),
                px(0.0),
                false,
                true,
                center + gpui::point(ring_r, px(0.0)),
            );
            ring.close();
            if let Ok(path) = ring.build() {
                window.paint_path(path, color);
            }
            let dot_r = px(1.5) * scale;
            let mut dot = gpui::PathBuilder::fill();
            dot.move_to(center + gpui::point(dot_r, px(0.0)));
            dot.arc_to(
                gpui::point(dot_r, dot_r),
                px(0.0),
                false,
                true,
                center - gpui::point(dot_r, px(0.0)),
            );
            dot.arc_to(
                gpui::point(dot_r, dot_r),
                px(0.0),
                false,
                true,
                center + gpui::point(dot_r, px(0.0)),
            );
            dot.close();
            if let Ok(path) = dot.build() {
                window.paint_path(path, color);
            }
        },
    )
    .flex_none()
    .size(px(size))
}

/// One fact row of the expanded card: the glyph in the 24px icon column, the
/// value with its tone, an optional trailing part, and the chevron of a row
/// that opens something.
pub fn row_parts(
    icon_el: AnyElement,
    value: impl IntoElement,
    tone: Option<&str>,
    trailing: Option<AnyElement>,
    opens: bool,
    cx: &App,
) -> impl IntoElement {
    let p = cx.theme().palette;
    let value_color: gpui::Hsla =
        tone_color_opt(tone, cx).unwrap_or(p.alias_label_secondary.into());
    let mut row = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .min_h(px(30.0))
        .px(px(8.0))
        .child(
            div()
                .flex_none()
                .w(px(20.0))
                .flex()
                .justify_center()
                .child(icon_el),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(13.0))
                .line_height(px(20.0))
                .text_color(value_color)
                .child(value),
        );
    if let Some(trailing) = trailing {
        row = row.child(div().flex_none().child(trailing));
    }
    if opens {
        row = row.child(
            icon("chevron-right-outline")
                .size(12.0)
                .color(p.alias_label_tertiary),
        );
    }
    row
}

/// The changed lines of the changes row: `+added` and `−deleted` in the diff colors.
pub fn diff_size_element(snapshot: &ChangeRequestSnapshot, cx: &App) -> impl IntoElement {
    let p = cx.theme().palette;
    let (added, deleted) = diff_size(snapshot);
    div()
        .flex()
        .gap(px(4.0))
        .child(
            div()
                .text_color(p.alias_code_diff_added)
                .child(SharedString::from(added)),
        )
        .child(
            div()
                .text_color(p.alias_code_diff_deleted)
                .child(SharedString::from(deleted)),
        )
}

/// The merged or closed fact of a finished change request with its time.
pub fn finished_row(
    snapshot: &ChangeRequestSnapshot,
    now: i64,
    locale: &str,
    cx: &App,
) -> impl IntoElement {
    let text = finished(snapshot, now, locale);
    let tone = match snapshot.state {
        ChangeRequestState::Merged => ChangeRequestTone::Merged,
        _ => ChangeRequestTone::Closed,
    };
    let glyph = change_request_glyph(tone, None, 16.0, cx).into_any_element();
    let tone = match snapshot.state {
        ChangeRequestState::Merged => Some("merged"),
        _ => Some("closed"),
    };
    row_parts(glyph, SharedString::from(text), tone, None, false, cx)
}

/// The checks outcome row: what needs attention, else that all passed.
pub fn checks_row(snapshot: &ChangeRequestSnapshot, locale: &str, cx: &App) -> impl IntoElement {
    let value = checks_value(snapshot, locale);
    let counts = status::check_counts(&snapshot.checks);
    let rollup = if snapshot.checks_rollup == crate::units::u044::types::ChecksRollup::None {
        crate::units::u044::types::CheckState::Neutral
    } else {
        card::rollup_state(snapshot.checks_rollup)
    };
    let tone = if !snapshot.checks_truncated && counts.failed > 0 {
        Some("error")
    } else {
        None
    };
    row_parts(
        check_glyph(rollup, 14.0, cx).into_any_element(),
        SharedString::from(value),
        tone,
        None,
        !snapshot.checks.is_empty() || snapshot.checks_truncated,
        cx,
    )
}

/// The review decision row with the first reviewers' avatar initials.
pub fn review_row(snapshot: &ChangeRequestSnapshot, locale: &str, cx: &App) -> impl IntoElement {
    let (value, tone) = review_outcome(snapshot, locale);
    let p = cx.theme().palette;
    let trailing = if snapshot.reviewers.is_empty() {
        None
    } else {
        let mut avatars = div().flex().items_center();
        for reviewer in snapshot.reviewers.iter().take(overview::AVATARS) {
            avatars = avatars.child(
                div()
                    .flex_none()
                    .size(px(18.0))
                    .rounded_full()
                    .bg(p.alias_bg_layer_2)
                    .text_size(px(10.0))
                    .text_color(p.alias_label_secondary)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(SharedString::from(overview::avatar_initial(
                        &reviewer.login,
                    ))),
            );
        }
        if snapshot.reviewers.len() > overview::AVATARS {
            avatars = avatars.child(
                div()
                    .text_size(px(11.0))
                    .text_color(p.alias_label_tertiary)
                    .child(SharedString::from(format!(
                        "+{}",
                        snapshot.reviewers.len() - overview::AVATARS
                    ))),
            );
        }
        Some(avatars.into_any_element())
    };
    let opens = !snapshot.reviewers.is_empty() || snapshot.can_request_reviews;
    row_parts(
        icon("user-outline")
            .size(16.0)
            .color(p.alias_label_tertiary)
            .into_any_element(),
        SharedString::from(value),
        tone,
        trailing,
        opens,
        cx,
    )
}

/// The merge state row: the conflict status and whether the head is behind its base.
pub fn merge_state_row(
    snapshot: &ChangeRequestSnapshot,
    locale: &str,
    cx: &App,
) -> impl IntoElement {
    let value = merge_state_text(snapshot, locale);
    let text = overview::merge_row_text(&value, snapshot, locale);
    let tone = if snapshot.mergeability == crate::units::u044::types::Mergeability::Conflicting {
        Some("error")
    } else {
        None
    };
    let trailing = if !snapshot.branch_updates.is_empty() {
        let p = cx.theme().palette;
        Some(
            div()
                .text_size(px(12.0))
                .text_color(p.alias_link)
                .child(copy(locale, "branch.update"))
                .into_any_element(),
        )
    } else {
        None
    };
    row_parts(
        change_request_glyph(ChangeRequestTone::Merged, None, 16.0, cx).into_any_element(),
        SharedString::from(text),
        tone,
        trailing,
        !snapshot.branch_updates.is_empty(),
        cx,
    )
}

/// The changed lines row with the unresolved thread count trailing.
pub fn changes_row(
    snapshot: &ChangeRequestSnapshot,
    opens: bool,
    locale: &str,
    cx: &App,
) -> impl IntoElement {
    let p = cx.theme().palette;
    let trailing = threads_trailing(snapshot, locale).map(|(_text, count)| {
        div()
            .flex()
            .items_center()
            .gap(px(2.0))
            .text_size(px(12.0))
            .text_color(p.alias_label_tertiary)
            .child(thread_glyph(14.0, cx).into_any_element())
            .child(SharedString::from(count))
            .into_any_element()
    });
    row_parts(
        icon("files-diff-outline")
            .size(16.0)
            .color(p.alias_label_tertiary)
            .into_any_element(),
        diff_size_element(snapshot, cx).into_any_element(),
        None,
        trailing,
        opens,
        cx,
    )
}

/// The issues linked to the change request as one row of labels.
pub fn issues_row(
    snapshot: &ChangeRequestSnapshot,
    locale: &str,
    cx: &App,
) -> Option<impl IntoElement> {
    if snapshot.closing_issues.is_empty() {
        return None;
    }
    let p = cx.theme().palette;
    let mut links = div()
        .flex()
        .items_center()
        .gap(px(2.0))
        .min_w_0()
        .overflow_hidden();
    for (index, issue) in snapshot.closing_issues.iter().enumerate() {
        if index > 0 {
            links = links.child(
                div()
                    .text_color(p.alias_label_tertiary)
                    .child(copy(locale, "issues.separator")),
            );
        }
        let label = overview::issue_label(issue, snapshot);
        let color: gpui::Hsla = match issue.state {
            crate::units::u044::types::ChangeRequestIssueState::Open => {
                p.alias_state_success_primary.into()
            }
            crate::units::u044::types::ChangeRequestIssueState::Closed => p.alias_link.into(),
        };
        links = links.child(div().text_color(color).child(SharedString::from(label)));
    }
    let mut value = div()
        .flex()
        .items_center()
        .gap(px(4.0))
        .min_w_0()
        .child(
            div()
                .flex_none()
                .text_color(p.alias_label_secondary)
                .child(copy(locale, "issues.label")),
        )
        .child(links);
    if snapshot.closing_issues_truncated {
        value = value.child(
            div()
                .flex_none()
                .text_color(p.alias_label_tertiary)
                .child(copy(locale, "issues.more")),
        );
    }
    Some(row_parts(
        issue_glyph(16.0, cx).into_any_element(),
        value.into_any_element(),
        None,
        None,
        false,
        cx,
    ))
}

/// One change request card with expansion state, as the Session panel draws it.
///
/// The surface actions (open link, copy, merge, remove, …) stay outside this
/// view: it publishes intent through `CardIntent` for the owning surface,
/// which owns the Session binding the TSX reads from its `actions` prop.
pub struct ChangeRequestCardView {
    pub entry: ForgePanelChangeRequest,
    pub expanded: bool,
    pub now: i64,
    pub locale: String,
    /// What the surface offers, mirroring the optional actions of the TSX.
    pub surface: card::CardMenuSurface,
    pub menu_open: bool,
    focus: FocusHandle,
}

/// Intent the card publishes to its owning surface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CardIntent {
    OpenLink(String),
    CopyLink(String),
    ViewChanges(String),
    MarkReady(String),
    Remove(String),
    Retry(String),
}

impl ChangeRequestCardView {
    pub fn new(
        entry: ForgePanelChangeRequest,
        expanded: bool,
        locale: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            entry,
            expanded,
            now: 0,
            locale: locale.into(),
            surface: card::CardMenuSurface::default(),
            menu_open: false,
            focus: cx.focus_handle(),
        }
    }

    /// The card's notice, name, title, and number, as the TSX derives them.
    pub fn model(&self) -> CardModel {
        let snapshot = self.entry.snapshot.as_ref();
        let number =
            status::number_of(&self.entry.url, self.entry.r#ref.as_ref().map(|r| r.number));
        let url = snapshot
            .map(|s| s.url.clone())
            .unwrap_or_else(|| self.entry.url.clone());
        CardModel {
            notice: notice_of(&self.entry),
            number,
            url: url.clone(),
            name: card_name(number, snapshot, &url, &self.locale),
            title: card_title(snapshot, &url),
            tone: status::tone_of(snapshot),
        }
    }
}

/// Derived presentation facts of one card.
pub struct CardModel {
    pub notice: Option<&'static str>,
    pub number: Option<u64>,
    pub url: String,
    pub name: String,
    pub title: String,
    pub tone: ChangeRequestTone,
}

impl Render for ChangeRequestCardView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let locale = self.locale.clone();
        let snapshot = self.entry.snapshot.as_ref();
        let model = self.model();
        let expanded = self.expanded;

        // The head line: glyph, title, number with the checks mark, menu, chevron.
        let checks = snapshot.and_then(|s| {
            (s.checks_rollup != crate::units::u044::types::ChecksRollup::None)
                .then_some(s.checks_rollup)
        });
        let mut trailing = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .text_size(px(12.0))
            .text_color(p.alias_label_tertiary);
        if let Some(number) = model.number {
            trailing = trailing.child(SharedString::from(card::t(
                &locale,
                "change.number",
                &[("number", &number.to_string())],
            )));
        }
        if model.notice.is_none() {
            match mark_of(snapshot) {
                CardMark::Ongoing => {
                    trailing = trailing.child(
                        div()
                            .size(px(12.0))
                            .rounded_full()
                            .border_1()
                            .border_color(p.alias_state_warn_primary),
                    );
                }
                CardMark::Check(state) => {
                    trailing = trailing.child(check_glyph(state, 12.0, cx));
                }
                CardMark::Hidden => {}
            }
        }

        let head = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .min_h(px(36.0))
            .px(px(8.0))
            .child(change_request_glyph(model.tone, checks, 16.0, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .text_color(p.alias_label_primary)
                    .child(SharedString::from(model.title.clone())),
            )
            .child(trailing)
            .child(
                // The actions menu anchor; items follow `card_menu_items`.
                icon("ellipsis-outline")
                    .size(16.0)
                    .color(p.alias_label_tertiary),
            )
            .child(
                div().flex_none().w(px(16.0)).flex().justify_center().child(
                    icon("chevron-down-outline")
                        .size(14.0)
                        .color(p.alias_label_tertiary),
                ),
            );

        let mut card = div()
            .id(SharedString::from(format!("forge-card-{}", self.entry.url)))
            .track_focus(&self.focus)
            .tab_index(0)
            .focus_ring(cx)
            .flex()
            .flex_col()
            .min_w_0()
            .rounded(px(6.0))
            .bg(p.alias_bg_module_platform)
            .child(
                div()
                    .id("forge-card-head")
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.expanded = !this.expanded;
                        cx.notify();
                    }))
                    .child(head),
            );

        // The notice replaces the status, with the surface's recovery action.
        if let Some(notice) = model.notice {
            let action = if self.entry.r#ref.is_none() {
                copy(&locale, "change.view")
            } else {
                copy(&locale, "retry")
            };
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .mx(px(4.0))
                    .mb(px(8.0))
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(6.0))
                    .bg(p.alias_card_fill)
                    .child(
                        div()
                            .text_size(px(12.0))
                            .line_height(px(18.0))
                            .text_color(p.alias_label_secondary)
                            .child(copy(&locale, notice)),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(p.alias_link)
                            .child(action),
                    ),
            );
        }

        if expanded {
            if let Some(snapshot) = snapshot {
                let mut rows = div().flex().flex_col().px(px(4.0)).pb(px(4.0));
                if snapshot.state != ChangeRequestState::Open {
                    rows = rows.child(finished_row(snapshot, self.now, &locale, cx));
                } else {
                    rows = rows.child(checks_row(snapshot, &locale, cx));
                    rows = rows.child(review_row(snapshot, &locale, cx));
                    rows = rows.child(merge_state_row(snapshot, &locale, cx));
                }
                let opens = self.surface.view_changes && self.entry.r#ref.is_some();
                rows = rows.child(changes_row(snapshot, opens, &locale, cx));
                if snapshot.state == ChangeRequestState::Open {
                    if let Some(issues) = issues_row(snapshot, &locale, cx) {
                        rows = rows.child(issues);
                    }
                }
                card = card.child(rows);

                // The primary merge action of an open, ready, non-draft change request.
                if card::merge_primary_shows(snapshot, self.surface.merge) {
                    let base = snapshot.base_branch.clone();
                    let name = model.name.clone();
                    let _title = card::t(
                        &locale,
                        "change.mergeTitle",
                        &[("name", &name), ("base", &base)],
                    );
                    card = card.child(
                        div().flex().justify_end().px(px(8.0)).pb(px(8.0)).child(
                            div()
                                .id("forge-merge")
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .h(px(28.0))
                                .px(px(12.0))
                                .rounded(px(6.0))
                                .bg(p.alias_state_business_primary)
                                .cursor_pointer()
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(p.alias_label_primary_foreground)
                                        .child(copy(&locale, "change.merge")),
                                )
                                .child(
                                    icon("triangle-right-fill")
                                        .size(10.0)
                                        .color(p.alias_label_primary_foreground),
                                ),
                        ),
                    );
                }
            }
        }
        card
    }
}

/// The hover-card facts of a card: the identity lines and the status the dot names.
pub fn hover_facts(
    entry: &ForgePanelChangeRequest,
    now: i64,
    locale: &str,
) -> (Vec<String>, Option<(DotState, String)>) {
    let snapshot = entry.snapshot.as_ref();
    let number = status::number_of(&entry.url, entry.r#ref.as_ref().map(|r| r.number));
    let lines = card::identity(number, snapshot, locale);
    let facts = match (notice_of(entry), snapshot) {
        (Some(notice), _) => Some((DotState::Error, card::t(locale, notice, &[]))),
        (None, Some(snapshot)) => Some((
            card::dot_of(status::tone_of(Some(snapshot)), snapshot),
            status_text(snapshot, now, locale),
        )),
        (None, None) => None,
    };
    (lines, facts)
}

/// Menu item labels of the card's actions menu, in order, for surfaces that
/// draw the menu outside this crate.
pub fn menu_labels(
    entry: &ForgePanelChangeRequest,
    surface: card::CardMenuSurface,
    locale: &str,
) -> Vec<String> {
    card_menu_items(entry, surface)
        .iter()
        .map(|item| card::t(locale, item.label_key(), &[]))
        .collect()
}
