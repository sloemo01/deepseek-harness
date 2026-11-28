//! Per-tab review state and the native `changes-review` Sidebar tab body.

use std::{collections::HashMap, rc::Rc};

use crate::units::u167a::foundation::{
    ActiveTheme, Locale,
    gpui::{App, Context, Entity, Render, ScrollHandle, Window, div, prelude::*, px},
    icon,
};

use super::{
    diff::{ChangesDiffState, DiffHighlighter, FileDiffView, Retry},
    host::{PresentedHostState, PresentedOpenPhase},
    locales,
    wire::{
        ChangesReviewCoordinates, ChangesSummary, WorkspaceChangedFile, changed_file_url,
        grouped_count, parse_changes_review_address, resolve_workspace_path,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReviewTabState {
    pub index: usize,
    pub split: bool,
    pub wrap: bool,
    pub navigated: u64,
}

impl ReviewTabState {
    pub const fn initial(index: usize, revision: u64) -> Self {
        Self {
            index,
            split: true,
            wrap: false,
            navigated: revision,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReviewState {
    pub by_tab: HashMap<String, ReviewTabState>,
}

impl ReviewState {
    fn bucket_mut(&mut self, tab_id: &str) -> &mut ReviewTabState {
        self.by_tab
            .get_mut(tab_id)
            .unwrap_or_else(|| panic!("ui-deliverables: no review state for tab \"{tab_id}\""))
    }

    pub fn navigated(&mut self, tab_id: impl Into<String>, revision: u64, index: usize) {
        let tab_id = tab_id.into();
        match self.by_tab.get_mut(&tab_id) {
            None => {
                self.by_tab
                    .insert(tab_id, ReviewTabState::initial(index, revision));
            }
            Some(tab) => {
                tab.index = index;
                tab.navigated = revision;
            }
        }
    }

    pub fn selected(&mut self, tab_id: &str, index: usize) {
        self.bucket_mut(tab_id).index = index;
    }

    pub fn toggled_split(&mut self, tab_id: &str) {
        let tab = self.bucket_mut(tab_id);
        tab.split = !tab.split;
    }

    pub fn toggled_wrap(&mut self, tab_id: &str) {
        let tab = self.bucket_mut(tab_id);
        tab.wrap = !tab.wrap;
    }

    pub fn forget(&mut self, tab_id: &str) {
        self.by_tab.remove(tab_id);
    }
}

pub fn navigated_index(params: Option<&dsh_prelude::serde_json::Value>) -> Option<usize> {
    let index = params?.get("index")?.as_u64()?;
    usize::try_from(index).ok()
}

pub type OpenResource = Rc<dyn Fn(String, &mut Window, &mut App)>;
pub type OpenChanged = Rc<dyn Fn(PresentedActionInput, &mut Window, &mut App)>;
pub type LoadDiff = Rc<dyn Fn(i64, usize, &mut Window, &mut App)>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresentedActionInput {
    pub action: super::wire::PresentedAction,
    pub application: Option<String>,
}

/// File-action owner payload shared by the turn-tail and review slots.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileActionOwner {
    pub action_url: String,
    pub available: bool,
    pub pending: bool,
}

/// The review definition's registry-independent facts.
pub fn changes_review_title(locale: Locale, address: &str) -> String {
    match parse_changes_review_address(address) {
        Some(coordinates) => locales::tr(
            locale,
            "review.title",
            &[("turn", coordinates.turn.to_string())],
        ),
        None => address.to_owned(),
    }
}

pub struct ReviewTabView {
    pub coordinates: ChangesReviewCoordinates,
    pub state: ReviewTabState,
    pub summary: Option<super::host::SummaryState>,
    pub host: PresentedHostState,
    pub phase: Option<PresentedOpenPhase>,
    pub menu_open: bool,
    pub locale: Locale,
    pub session_cwd: Option<String>,
    diff: Entity<FileDiffView>,
    open_resource: OpenResource,
    open_changed: OpenChanged,
    on_select: Rc<dyn Fn(usize, &mut Window, &mut App)>,
    on_toggle_split: Rc<dyn Fn(&mut Window, &mut App)>,
    on_toggle_wrap: Rc<dyn Fn(&mut Window, &mut App)>,
    selector_scroll: ScrollHandle,
}

impl ReviewTabView {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        coordinates: ChangesReviewCoordinates,
        state: ReviewTabState,
        summary: Option<super::host::SummaryState>,
        host: PresentedHostState,
        phase: Option<PresentedOpenPhase>,
        locale: Locale,
        session_cwd: Option<String>,
        diff_state: Option<ChangesDiffState>,
        retry: Retry,
        highlighter: Option<DiffHighlighter>,
        open_resource: OpenResource,
        open_changed: OpenChanged,
        on_select: Rc<dyn Fn(usize, &mut Window, &mut App)>,
        on_toggle_split: Rc<dyn Fn(&mut Window, &mut App)>,
        on_toggle_wrap: Rc<dyn Fn(&mut Window, &mut App)>,
        cx: &mut Context<Self>,
    ) -> Self {
        let diff = cx.new(|_| {
            FileDiffView::new(
                diff_state,
                state.split,
                state.wrap,
                retry,
                locale,
                highlighter,
            )
        });
        Self {
            coordinates,
            state,
            summary,
            host,
            phase,
            menu_open: false,
            locale,
            session_cwd,
            diff,
            open_resource,
            open_changed,
            on_select,
            on_toggle_split,
            on_toggle_wrap,
            selector_scroll: ScrollHandle::new(),
        }
    }

    pub fn set_state(&mut self, state: ReviewTabState, cx: &mut Context<Self>) {
        self.state = state;
        self.diff
            .update(cx, |diff, cx| diff.set_layout(state.split, state.wrap, cx));
        cx.notify();
    }

    pub fn set_summary(
        &mut self,
        summary: Option<super::host::SummaryState>,
        cx: &mut Context<Self>,
    ) {
        self.summary = summary;
        cx.notify();
    }

    pub fn set_diff(&mut self, state: Option<ChangesDiffState>, cx: &mut Context<Self>) {
        self.diff.update(cx, |diff, cx| diff.set_state(state, cx));
    }
}

fn counts(file: &WorkspaceChangedFile, locale: Locale) -> (String, String, bool) {
    if file.binary {
        return (
            locales::message(locale, "changes.binary").into(),
            String::new(),
            true,
        );
    }
    if file.oversized {
        return (
            locales::message(locale, "changes.oversized").into(),
            String::new(),
            true,
        );
    }
    (
        locales::tr(
            locale,
            "changes.added",
            &[("count", grouped_count(file.added))],
        ),
        locales::tr(
            locale,
            "changes.deleted",
            &[("count", grouped_count(file.deleted))],
        ),
        false,
    )
}

impl Render for ReviewTabView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let p = theme.palette;
        let ty = theme.typography.clone();
        let locale = self.locale;
        let summary_state = match &self.summary {
            None | Some(super::host::SummaryState::Loading) => "loading",
            Some(super::host::SummaryState::Missing) => "missing",
            Some(super::host::SummaryState::Summary(_)) => "ready",
        };
        let files = match &self.summary {
            Some(super::host::SummaryState::Summary(summary)) => summary.files.as_slice(),
            _ => &[],
        };
        let index = if files.get(self.state.index).is_some() {
            self.state.index
        } else {
            0
        };
        let file = files.get(index);
        let mut header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.0))
            .h(px(38.0))
            .pl(px(8.0))
            .pr(px(6.0))
            .border_b(px(0.5))
            .border_color(p.alias_border_l3)
            .font_family(ty.text_family.clone());
        if let Some(file) = file {
            let mut selector = div()
                .id("review-file-selector")
                .flex()
                .items_center()
                .gap(px(4.0))
                .max_w_full()
                .h(px(28.0))
                .pl(px(8.0))
                .pr(px(6.0))
                .rounded(px(8.0))
                .text_size(px(12.0))
                .line_height(px(20.0))
                .text_color(p.alias_label_primary)
                .cursor_pointer()
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .child(div().min_w_0().truncate().child(file.display.clone()))
                .child(icon("chevron-down-outline").size(12.0))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.menu_open = !this.menu_open;
                    cx.notify();
                }));
            if self.menu_open {
                selector = selector.bg(p.alias_interactive_bg_hover);
            }
            header = header.child(
                div()
                    .relative()
                    .flex()
                    .flex_none()
                    .min_w_0()
                    .child(selector),
            );
            let (added, deleted, label) = counts(file, locale);
            header = header.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.0))
                    .mr_auto()
                    .font_family(ty.code_family.clone())
                    .text_size(px(12.0))
                    .line_height(px(20.0))
                    .text_color(if label {
                        p.alias_label_tertiary
                    } else {
                        p.alias_state_success_primary
                    })
                    .child(added)
                    .when(!label, |d| {
                        d.child(
                            div()
                                .text_color(p.alias_state_error_primary)
                                .child(deleted.clone()),
                        )
                    }),
            );
        } else {
            header = header.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.0))
                    .child(locales::tr(
                        locale,
                        "review.title",
                        &[("turn", self.coordinates.turn.to_string())],
                    )),
            );
        }

        let mut tools = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.0))
            .ml_auto();
        let split = self.state.split;
        let wrap = self.state.wrap;
        tools = tools.child(tool_button(
            "review-tool-split",
            if split {
                "compare-split-outline"
            } else {
                "compare-split-outline"
            },
            split,
            false,
            p.alias_label_secondary,
            {
                let action = self.on_toggle_split.clone();
                move |window, cx| action(window, cx)
            },
            cx,
        ));
        tools = tools.child(tool_button(
            "review-tool-wrap",
            if wrap { "nowrap-fill" } else { "wrap-fill" },
            wrap,
            false,
            p.alias_label_secondary,
            {
                let action = self.on_toggle_wrap.clone();
                move |window, cx| action(window, cx)
            },
            cx,
        ));
        if let Some(file) = file {
            let session_id = self.coordinates.session_id.clone();
            let cwd = self.session_cwd.clone();
            let turn_cwd = match &self.summary {
                Some(super::host::SummaryState::Summary(ChangesSummary { cwd, .. })) => {
                    Some(cwd.clone())
                }
                _ => None,
            };
            let path = file.path.clone();
            let open_resource = self.open_resource.clone();
            tools = tools.child(tool_button(
                "review-tool-open-file",
                "inspect-outline",
                false,
                false,
                p.alias_label_secondary,
                move |window, cx| {
                    let resolved =
                        resolve_workspace_path(turn_cwd.as_deref().or(cwd.as_deref()), &path);
                    // `fileAddressFor` belongs to the cross-lane workspace-path crate; native
                    // adapters mint the resource address in the callback from this resolved path.
                    open_resource(
                        format!("dsh-resource://file/session/{session_id}/{resolved}"),
                        window,
                        cx,
                    );
                },
                cx,
            ));
            let native = matches!(&self.host, PresentedHostState::Host(host) if host.available)
                && self.phase != Some(PresentedOpenPhase::NativeUnavailable);
            let pending = matches!(
                self.phase,
                Some(PresentedOpenPhase::Opening | PresentedOpenPhase::Revealing)
            );
            let action_url = changed_file_url(
                &self.coordinates.session_id,
                self.coordinates.seq,
                index as i64,
            );
            let open_changed = self.open_changed.clone();
            tools = tools.child(
                div()
                    .id("review-native-open")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(28.0))
                    .rounded(px(8.0))
                    .text_color(
                        if self.phase.is_some_and(|p| {
                            matches!(
                                p,
                                PresentedOpenPhase::Error
                                    | PresentedOpenPhase::RevealError
                                    | PresentedOpenPhase::NativeUnavailable
                            )
                        }) {
                            p.alias_state_error_primary
                        } else if native {
                            p.alias_label_secondary
                        } else {
                            p.alias_label_dimmed
                        },
                    )
                    .when(native && !pending, |d| {
                        d.cursor_pointer()
                            .hover(move |s| {
                                s.bg(p.alias_interactive_bg_hover)
                                    .text_color(p.alias_label_primary)
                            })
                            .on_click(move |_, window, cx| {
                                open_changed(
                                    PresentedActionInput {
                                        action: super::wire::PresentedAction::Open,
                                        application: None,
                                    },
                                    window,
                                    cx,
                                );
                            })
                    })
                    .child(icon("right-up-outline").size(15.0))
                    .into_any_element(),
            );
            let _ = action_url;
        }
        header = header.child(tools);

        let mut root = div()
            .flex()
            .flex_col()
            .h_full()
            .text_color(p.alias_label_primary)
            .child(header);
        if self.menu_open && !files.is_empty() {
            let mut menu = div()
                .absolute()
                .top(px(38.0))
                .left(px(6.0))
                .w(px(360.0))
                .max_h(px(320.0))
                .overflow_hidden()
                .rounded(px(12.0))
                .border(px(0.5))
                .border_color(p.alias_border_l2)
                .bg(p.alias_bg_layer_2)
                .shadow(cx.theme().elevation_panel(p.alias_border_l2))
                .flex()
                .flex_col();
            let mut list = div().flex().flex_col().py(px(4.0));
            for (at, entry) in files.iter().enumerate() {
                let (added, deleted, label) = counts(entry, locale);
                let selected = at == index;
                let select = self.on_select.clone();
                list = list.child(
                    div()
                        .id(("review-file", at))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .px(px(10.0))
                        .py(px(5.0))
                        .text_size(px(12.0))
                        .line_height(px(20.0))
                        .cursor_pointer()
                        .when(selected, |d| d.bg(p.alias_interactive_bg_hover))
                        .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                        .child(div().min_w_0().truncate().child(entry.display.clone()))
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .gap(px(6.0))
                                .font_family(ty.code_family.clone())
                                .text_color(if label {
                                    p.alias_label_tertiary
                                } else {
                                    p.alias_state_success_primary
                                })
                                .child(added)
                                .when(!label, |d| {
                                    d.child(
                                        div()
                                            .text_color(p.alias_state_error_primary)
                                            .child(deleted.clone()),
                                    )
                                }),
                        )
                        .on_click(move |_, window, cx| select(at, window, cx)),
                );
            }
            menu = menu.child(
                div()
                    .id("review-file-menu-scroll")
                    .overflow_y_scroll()
                    .track_scroll(&self.selector_scroll)
                    .child(list),
            );
            root = root
                .relative()
                .child(gpui_deferred(menu.into_any_element()));
        }
        match summary_state {
            "loading" => {
                root = root.child(
                    div()
                        .p(px(16.0))
                        .text_size(px(13.0))
                        .text_color(p.alias_label_secondary)
                        .child(locales::message(locale, "diff.loading")),
                );
            }
            "missing" => {
                root = root.child(
                    div()
                        .p(px(16.0))
                        .text_size(px(13.0))
                        .text_color(p.alias_label_secondary)
                        .child(locales::message(locale, "diff.missing")),
                );
            }
            _ if file.is_some() => {
                root = root.child(self.diff.clone());
            }
            _ => {}
        }
        root
    }
}

fn gpui_deferred(
    element: crate::units::u167a::foundation::gpui::AnyElement,
) -> crate::units::u167a::foundation::gpui::Deferred {
    crate::units::u167a::foundation::gpui::deferred(element)
}

fn tool_button(
    id: &'static str,
    glyph: &'static str,
    pressed: bool,
    disabled: bool,
    color: crate::units::u167a::foundation::gpui::Rgba,
    action: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> crate::units::u167a::foundation::gpui::AnyElement {
    let p = cx.theme().palette;
    let mut button = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(28.0))
        .p(px(6.0))
        .rounded(px(8.0))
        .text_color(if pressed {
            p.alias_label_primary
        } else {
            color
        })
        .child(icon(glyph).size(15.0));
    if !disabled {
        button = button
            .cursor_pointer()
            .hover(move |s| {
                s.bg(p.alias_interactive_bg_hover)
                    .text_color(p.alias_label_primary)
            })
            .on_click(move |_, window, cx| action(window, cx));
    }
    button.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_store_applies_navigation_and_forgets_tabs() {
        let mut state = ReviewState::default();
        state.navigated("a", 1, 3);
        assert_eq!(state.by_tab["a"], ReviewTabState::initial(3, 1));
        state.toggled_split("a");
        state.toggled_wrap("a");
        state.navigated("a", 2, 1);
        assert_eq!(state.by_tab["a"].index, 1);
        assert!(!state.by_tab["a"].split);
        assert!(state.by_tab["a"].wrap);
        state.selected("a", 2);
        assert_eq!(state.by_tab["a"].index, 2);
        state.forget("a");
        assert!(!state.by_tab.contains_key("a"));
    }
}
