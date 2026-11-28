//! Native GPUI base-branch and commit picker surfaces.

use dsh_ui_prelude::composer::{ComposerInput, ComposerInputEvent, Draft};
use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{
    self, App, Context, EventEmitter, FocusHandle, Focusable, KeyDownEvent, SharedString,
    Subscription, Window, anchored, deferred, point, px,
};
use dsh_ui_prelude::{ActiveTheme, FocusRing, div, icon};

use super::menus::{
    BaseMenuModel, BasePick, CommitChoice, CommitMenuModel, base_groups, commits_label,
    in_chosen_commits,
};
use super::styles::{base_menu as base_css, commit_menu as commit_css};
use crate::units::u044::types::{
    ForgeBaseBranch, ForgeBaseBranches, ForgeCommit, ForgeCommitRange,
};
use crate::units::u048a::{format, locales};

fn copy(locale: &str, key: &str) -> SharedString {
    SharedString::from(locales::copy(locale, key).unwrap_or(key).to_string())
}

fn interpolate(template: &str, values: &[(&str, String)]) -> String {
    let mut out = template.to_string();
    for (key, value) in values {
        out = out.replace(&format!("{{{key}}}"), value);
    }
    out
}

fn text(locale: &str, key: &str, values: &[(&str, String)]) -> SharedString {
    SharedString::from(interpolate(
        locales::copy(locale, key).unwrap_or(key),
        values,
    ))
}

fn small_button(label: SharedString, primary: bool, cx: &App) -> gpui::Div {
    let p = cx.theme().palette;
    div()
        .flex()
        .items_center()
        .justify_center()
        .h(px(24.0))
        .px(px(8.0))
        .rounded(px(5.0))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .bg(if primary {
            p.alias_button_primary_fill
        } else {
            gpui::Rgba::default()
        })
        .text_color(if primary {
            p.alias_label_primary_foreground
        } else {
            p.alias_label_primary
        })
        .when(!primary, |button| {
            button
                .border(px(0.5))
                .border_color(p.alias_border_l2)
                .hover(move |style| style.bg(p.alias_interactive_bg_hover))
        })
        .child(label)
}

#[derive(Clone, Debug)]
pub enum BaseMenuEvent {
    Choose(Option<ForgeBaseBranch>),
}

impl EventEmitter<BaseMenuEvent> for BaseMenuView {}

/// Native searchable base-branch picker. The host listing is supplied by the
/// owner; disclosure, filtering, selection, keyboard focus, and exact visual
/// structure live here.
pub struct BaseMenuView {
    pub chosen: Option<ForgeBaseBranch>,
    pub label: String,
    pub missing: bool,
    pub visible: bool,
    pub branches: Option<ForgeBaseBranches>,
    pub loading: bool,
    pub failure: Option<String>,
    pub locale: String,
    pub model: BaseMenuModel,
    search: gpui::Entity<ComposerInput>,
    _search_events: Subscription,
    focus: FocusHandle,
    focused_menu: bool,
}

impl BaseMenuView {
    pub fn new(
        chosen: Option<ForgeBaseBranch>,
        label: impl Into<String>,
        missing: bool,
        visible: bool,
        locale: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        let locale = locale.into();
        let placeholder = locales::copy(&locale, "diff.base.search")
            .unwrap_or("Search branches")
            .to_string();
        let search = cx.new(|cx| ComposerInput::new(Draft::new(""), placeholder, cx));
        let events = cx.subscribe(&search, |this, input, event, cx| {
            if matches!(event, ComposerInputEvent::DraftChanged) {
                this.model.query = input.read(cx).draft().text().to_owned();
                cx.notify();
            }
        });
        Self {
            chosen,
            label: label.into(),
            missing,
            visible,
            branches: None,
            loading: false,
            failure: None,
            locale,
            model: BaseMenuModel::default(),
            search,
            _search_events: events,
            focus: cx.focus_handle(),
            focused_menu: false,
        }
    }

    pub fn set_listing(
        &mut self,
        loading: bool,
        branches: Option<ForgeBaseBranches>,
        failure: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.loading = loading;
        self.branches = branches;
        self.failure = failure;
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.model.close();
        self.focused_menu = false;
        self.search
            .update(cx, |input, cx| input.set_draft(Draft::new(""), cx));
        cx.notify();
    }

    fn pick(&mut self, base: Option<ForgeBaseBranch>, cx: &mut Context<Self>) {
        if let BasePick::Choose(base) = self.model.pick(base, self.chosen.as_ref()) {
            cx.emit(BaseMenuEvent::Choose(base));
        }
        self.close(cx);
    }

    fn option_row(
        &self,
        option: &super::menus::BaseOption,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = cx.theme().palette;
        let selected = option.base.as_ref().map(|base| base.r#ref.as_str())
            == self.chosen.as_ref().map(|base| base.r#ref.as_str());
        let base = option.base.clone();
        div()
            .id(SharedString::from(format!("base-option-{}", option.key)))
            .flex()
            .items_center()
            .gap(px(8.0))
            .w_full()
            .min_w_0()
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(5.0))
            .cursor_pointer()
            .when(selected, |row| row.bg(p.alias_interactive_bg_active))
            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
            .on_click(cx.listener(move |this, _, _, cx| this.pick(base.clone(), cx)))
            .child(
                icon("branch-outline")
                    .size(14.0)
                    .color(p.alias_label_secondary),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(p.alias_label_primary)
                    .child(SharedString::from(option.name.clone())),
            )
            .children(option.tag.as_ref().map(|tag| {
                div()
                    .flex_none()
                    .px(px(5.0))
                    .rounded(px(4.0))
                    .bg(p.alias_interactive_bg_hover)
                    .text_size(px(base_css::LABEL_SIZE))
                    .line_height(px(base_css::TAG_LINE_HEIGHT))
                    .text_color(p.alias_label_secondary)
                    .child(SharedString::from(tag.clone()))
            }))
            .children(selected.then(|| {
                icon("check-outline")
                    .size(14.0)
                    .color(p.alias_label_primary_bluish)
            }))
    }
}

impl Render for BaseMenuView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let shown = self.model.shown(self.visible);
        if shown && !self.focused_menu {
            self.focused_menu = true;
            let focus = self.search.read(cx).focus_handle(cx);
            window.focus(&focus);
        }
        let aria = text(
            &self.locale,
            "diff.base.aria",
            &[("base", self.label.clone())],
        );
        let trigger = div()
            .id("forge-base-trigger")
            .flex_none()
            .flex()
            .items_center()
            .gap(px(base_css::TRIGGER_GAP))
            .h(px(base_css::TRIGGER_HEIGHT))
            .max_w(px(base_css::TRIGGER_MAX_WIDTH))
            .pl(px(base_css::TRIGGER_PADDING_INLINE_START))
            .pr(px(base_css::TRIGGER_PADDING_INLINE_END))
            .border(px(0.5))
            .border_color(p.alias_border_l2)
            .rounded(px(5.0))
            .cursor_pointer()
            .text_color(p.alias_label_primary)
            .when(shown, |trigger| trigger.bg(p.alias_interactive_bg_hover))
            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
            .focus_ring_inset(cx)
            .on_click(cx.listener(|this, _, window, cx| {
                if this.model.shown(this.visible) {
                    this.close(cx);
                    window.focus(&this.focus);
                } else {
                    this.model.open = true;
                    cx.notify();
                }
            }))
            .children(self.missing.then(|| {
                icon("warning-triangle-outline")
                    .size(12.0)
                    .color(p.alias_state_warn_primary)
            }))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .when(self.missing, |name| {
                        name.text_color(p.alias_label_secondary)
                    })
                    .child(SharedString::from(self.label.clone())),
            )
            .child(icon("chevron-down-outline").size(12.0));

        let mut root = div()
            .id("forge-base-menu-anchor")
            .track_focus(&self.focus)
            .tab_index(0)
            .relative()
            .flex_none()
            .min_w_0()
            .child(trigger)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && this.model.open {
                    this.close(cx);
                    cx.stop_propagation();
                }
            }));
        root = root.child(div().invisible().child(aria));

        if shown {
            let groups = base_groups(self.branches.as_ref(), &self.model.query, |key| {
                locales::copy(&self.locale, key).unwrap_or(key).to_string()
            });
            let body: Vec<gpui::AnyElement> = if self.loading {
                vec![
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(8.0))
                        .py(px(12.0))
                        .text_color(p.alias_label_secondary)
                        .child(copy(&self.locale, "diff.base.loading"))
                        .into_any_element(),
                ]
            } else if self.failure.is_some() {
                vec![
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(8.0))
                        .py(px(12.0))
                        .text_color(p.alias_label_secondary)
                        .child(copy(&self.locale, "diff.base.failed"))
                        .into_any_element(),
                ]
            } else if groups.is_empty() {
                vec![
                    div()
                        .px(px(8.0))
                        .py(px(12.0))
                        .text_color(p.alias_label_secondary)
                        .child(copy(&self.locale, "diff.base.empty"))
                        .into_any_element(),
                ]
            } else {
                groups
                    .iter()
                    .map(|group| {
                        let mut section = div().flex().flex_col();
                        if group.id != "automatic" {
                            section = section.child(
                                div()
                                    .px(px(8.0))
                                    .pt(px(6.0))
                                    .pb(px(4.0))
                                    .text_size(px(base_css::LABEL_SIZE))
                                    .line_height(px(base_css::LABEL_LINE_HEIGHT))
                                    .text_color(p.alias_label_tertiary)
                                    .child(SharedString::from(group.label.clone())),
                            );
                        }
                        section
                            .children(
                                group
                                    .options
                                    .iter()
                                    .map(|option| self.option_row(option, cx).into_any_element()),
                            )
                            .into_any_element()
                    })
                    .collect()
            };
            let menu = div()
                .w(px(base_css::MENU_WIDTH))
                .max_w(px(base_css::MENU_WIDTH))
                .rounded(px(7.0))
                .border(px(0.5))
                .border_color(p.alias_border_l2)
                .bg(p.alias_bg_layer_1)
                .shadow(cx.theme().elevation_panel(p.alias_border_l2))
                .text_size(px(base_css::FONT_SIZE))
                .text_color(p.alias_label_primary)
                .child(div().px(px(6.0)).pt(px(6.0)).child(self.search.clone()))
                .child(
                    div()
                        .id("forge-base-menu-rows")
                        .max_h(px(base_css::ROWS_MAX_HEIGHT))
                        .overflow_y_scroll()
                        .px(px(4.0))
                        .pb(px(4.0))
                        .children(body),
                )
                .child(
                    div()
                        .px(px(12.0))
                        .py(px(8.0))
                        .border_t(px(0.5))
                        .border_color(p.alias_border_l3)
                        .text_size(px(base_css::LABEL_SIZE))
                        .line_height(px(base_css::NOTE_LINE_HEIGHT))
                        .text_color(p.alias_label_tertiary)
                        .child(copy(&self.locale, "diff.base.note")),
                );
            root = root.child(
                deferred(
                    anchored()
                        .position(point(px(0.0), px(base_css::TRIGGER_HEIGHT + 2.0)))
                        .snap_to_window_with_margin(px(12.0))
                        .child(menu),
                )
                .with_priority(3),
            );
        }
        root
    }
}

#[derive(Clone, Debug)]
pub enum CommitMenuEvent {
    Choose(Option<ForgeCommitRange>),
    Retry,
}

impl EventEmitter<CommitMenuEvent> for CommitMenuView {}

/// Data projection common to `ForgeCommitList` and `ForgeLocalCommits`.
#[derive(Clone, Debug, Default)]
pub struct CommitListing {
    pub commits: Vec<ForgeCommit>,
    pub truncated: bool,
    pub unsupported: bool,
    pub loading: bool,
    pub failure: Option<String>,
}

/// Native commit picker, oldest first, with Shift-range state and rejection copy.
pub struct CommitMenuView {
    pub chosen: Option<ForgeCommitRange>,
    pub visible: bool,
    pub listing: CommitListing,
    pub kept: String,
    pub version: String,
    pub locale: String,
    pub model: CommitMenuModel,
    focus: FocusHandle,
}

impl CommitMenuView {
    pub fn new(
        chosen: Option<ForgeCommitRange>,
        visible: bool,
        kept: impl Into<String>,
        version: impl Into<String>,
        locale: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        let anchor = chosen.as_ref().map(|range| range.from.clone());
        Self {
            chosen,
            visible,
            listing: CommitListing::default(),
            kept: kept.into(),
            version: version.into(),
            locale: locale.into(),
            model: CommitMenuModel {
                anchor,
                ..CommitMenuModel::default()
            },
            focus: cx.focus_handle(),
        }
    }

    fn pick(&mut self, sha: Option<&str>, cx: &mut Context<Self>) {
        match self.model.pick(
            sha,
            (!self.listing.unsupported).then_some(self.listing.commits.as_slice()),
            self.chosen.as_ref(),
        ) {
            CommitChoice::All => cx.emit(CommitMenuEvent::Choose(None)),
            CommitChoice::Range(range) => cx.emit(CommitMenuEvent::Choose(Some(range))),
            CommitChoice::Unchanged | CommitChoice::Rejected => {}
        }
        cx.notify();
    }

    fn commit_row(
        &self,
        commit: &ForgeCommit,
        index: usize,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let p = cx.theme().palette;
        let selected = in_chosen_commits(index, self.chosen.as_ref(), &self.listing.commits);
        let sha = commit.sha.clone();
        let now = chrono::Utc::now().timestamp_millis();
        let age = format::format_ago(&commit.authored_at, now, &self.locale).unwrap_or_default();
        div()
            .id(SharedString::from(format!("commit-{sha}")))
            .flex()
            .items_center()
            .gap(px(8.0))
            .w_full()
            .min_w_0()
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(5.0))
            .cursor_pointer()
            .when(selected, |row| row.bg(p.alias_interactive_bg_active))
            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
            .child(
                div()
                    .flex_none()
                    .text_color(p.alias_label_secondary)
                    .child(SharedString::from(
                        commit
                            .sha
                            .chars()
                            .take(commit_css::SHORT_SHA)
                            .collect::<String>(),
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(p.alias_label_primary)
                    .child(SharedString::from(commit.title.clone())),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(commit_css::META_SIZE))
                    .text_color(p.alias_label_tertiary)
                    .child(SharedString::from(age)),
            )
            .child(
                div()
                    .flex_none()
                    .when(!selected, |check| check.invisible())
                    .child(
                        icon("check-outline")
                            .size(14.0)
                            .color(p.alias_label_primary_bluish),
                    ),
            )
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                this.model.shift = event.modifiers().shift;
                this.pick(Some(&sha), cx);
            }))
    }
}

impl Render for CommitMenuView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.listing.unsupported {
            return div().into_any_element();
        }
        let p = cx.theme().palette;
        let shown = self.model.shown(self.visible);
        let label = commits_label(
            self.chosen.as_ref(),
            || {
                locales::copy(&self.locale, "commits.all")
                    .unwrap_or("All commits")
                    .to_string()
            },
            |from, to| {
                interpolate(
                    locales::copy(&self.locale, "commits.range").unwrap_or("{from}…{to}"),
                    &[("from", from.to_string()), ("to", to.to_string())],
                )
            },
        );
        let aria = text(&self.locale, "commits.aria", &[("commits", label.clone())]);
        let trigger = div()
            .id("forge-commits-trigger")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .h(px(commit_css::TRIGGER_HEIGHT))
            .pl(px(8.0))
            .pr(px(6.0))
            .rounded(px(5.0))
            .cursor_pointer()
            .text_color(p.alias_label_primary)
            .when(shown, |trigger| trigger.bg(p.alias_interactive_bg_hover))
            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
            .focus_ring_inset(cx)
            .on_click(cx.listener(|this, _, _, cx| {
                this.model.open = !this.model.open;
                this.model.rejected = false;
                cx.notify();
            }))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .when(self.chosen.is_some(), |name| name.font_family("monospace"))
                    .child(SharedString::from(label)),
            )
            .child(icon("chevron-down-outline").size(12.0));
        let mut root = div()
            .id("forge-commit-menu-anchor")
            .track_focus(&self.focus)
            .tab_index(0)
            .relative()
            .flex_none()
            .min_w_0()
            .child(trigger)
            .child(div().invisible().child(aria))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && this.model.open {
                    this.model.close();
                    cx.notify();
                    cx.stop_propagation();
                }
            }));
        if shown {
            let body: Vec<gpui::AnyElement> = if self.listing.loading {
                vec![
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(8.0))
                        .py(px(12.0))
                        .text_color(p.alias_label_secondary)
                        .child(copy(&self.locale, "commits.loading"))
                        .into_any_element(),
                ]
            } else if self.listing.failure.is_some() {
                vec![
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(8.0))
                        .py(px(12.0))
                        .child(
                            div()
                                .flex_1()
                                .text_color(p.alias_label_secondary)
                                .child(copy(&self.locale, "commits.failed")),
                        )
                        .child(
                            small_button(copy(&self.locale, "retry"), false, cx)
                                .id("forge-commits-retry")
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.model.attempt += 1;
                                    cx.emit(CommitMenuEvent::Retry);
                                    cx.notify();
                                })),
                        )
                        .into_any_element(),
                ]
            } else {
                let count = self.listing.commits.len();
                let mut rows = vec![
                    div()
                        .id("commit-all")
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(5.0))
                        .cursor_pointer()
                        .when(self.chosen.is_none(), |row| {
                            row.bg(p.alias_interactive_bg_active)
                        })
                        .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                        .on_click(cx.listener(|this, _, _, cx| this.pick(None, cx)))
                        .child(
                            div()
                                .flex_1()
                                .text_color(p.alias_label_primary)
                                .child(copy(&self.locale, "commits.all")),
                        )
                        .child(
                            div()
                                .text_size(px(commit_css::META_SIZE))
                                .text_color(p.alias_label_tertiary)
                                .child(text(
                                    &self.locale,
                                    "commits.count",
                                    &[("count", count.to_string())],
                                )),
                        )
                        .children((self.chosen.is_none()).then(|| {
                            icon("check-outline")
                                .size(14.0)
                                .color(p.alias_label_primary_bluish)
                        }))
                        .into_any_element(),
                ];
                if count > 0 {
                    rows.push(
                        div()
                            .px(px(8.0))
                            .pt(px(6.0))
                            .pb(px(4.0))
                            .text_size(px(commit_css::META_SIZE))
                            .line_height(px(15.0))
                            .text_color(p.alias_label_tertiary)
                            .child(copy(&self.locale, "commits.shiftHint"))
                            .into_any_element(),
                    );
                }
                rows.extend(
                    self.listing
                        .commits
                        .iter()
                        .enumerate()
                        .map(|(index, commit)| {
                            self.commit_row(commit, index, cx).into_any_element()
                        }),
                );
                if self.listing.truncated {
                    let key = if self.kept == "oldest" {
                        "commits.truncatedOldest"
                    } else {
                        "commits.truncatedNewest"
                    };
                    rows.push(
                        div()
                            .p(px(8.0))
                            .text_size(px(commit_css::META_SIZE))
                            .line_height(px(16.0))
                            .text_color(p.alias_label_tertiary)
                            .child(text(&self.locale, key, &[("count", count.to_string())]))
                            .into_any_element(),
                    );
                }
                rows
            };
            let mut menu = div()
                .w(px(commit_css::MENU_WIDTH))
                .rounded(px(7.0))
                .border(px(0.5))
                .border_color(p.alias_border_l2)
                .bg(p.alias_bg_layer_1)
                .shadow(cx.theme().elevation_panel(p.alias_border_l2))
                .text_size(px(commit_css::FONT_SIZE))
                .child(
                    div()
                        .id("forge-commit-menu-rows")
                        .max_h(px(commit_css::ROWS_MAX_HEIGHT))
                        .overflow_y_scroll()
                        .p(px(4.0))
                        .children(body),
                );
            if self.model.rejected {
                menu = menu.child(
                    div()
                        .px(px(12.0))
                        .py(px(8.0))
                        .border_t(px(0.5))
                        .border_color(p.alias_border_l3)
                        .text_size(px(commit_css::META_SIZE))
                        .line_height(px(16.0))
                        .text_color(p.alias_label_secondary)
                        .child(copy(&self.locale, "commits.notLinear")),
                );
            }
            root = root.child(
                deferred(
                    anchored()
                        .position(point(px(0.0), px(commit_css::TRIGGER_HEIGHT + 2.0)))
                        .snap_to_window_with_margin(px(12.0))
                        .child(menu),
                )
                .with_priority(3),
            );
        }
        root.into_any_element()
    }
}
