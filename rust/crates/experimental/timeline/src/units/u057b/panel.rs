//! Timeline right-sidebar panel composition, tab state, details navigation, and native chrome.

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{
    self, App, ClickEvent, Entity, FocusHandle, KeyDownEvent, Render, Window, div, px,
};
use dsh_ui_prelude::theme::ActiveTheme;

use crate::units::u053b::periods::{format_duration, format_period, saved_period};
use crate::units::u053b::records::{AnnotationTarget, ReportSource, TimelineView};
use crate::units::u057b::annotations::{discussion_target_title, format_timestamp, newest_first};
use crate::units::u057b::store::{DetailPage, DetailTarget, TimelineTab, ViewState};
use crate::units::u057b::task_actions::PlaybackState;
use crate::units::u057b::task_tree::{TaskTreeEvent, TaskTreeView};
use crate::units::u057c::copy;
use crate::units::u057c::style;

/// Oracle tab keyboard behavior. Home/End jump; both arrow keys cycle forward modulo two.
pub fn tab_after_key(current: TimelineTab, key: &str) -> Option<TimelineTab> {
    match key {
        "Home" => Some(TimelineTab::Tasks),
        "End" => Some(TimelineTab::Timeline),
        "ArrowRight" | "ArrowLeft" => Some(match current {
            TimelineTab::Tasks => TimelineTab::Timeline,
            TimelineTab::Timeline => TimelineTab::Tasks,
        }),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum PanelEvent {
    ConsumeSelection,
    TaskTree(TaskTreeEvent),
    OpenTask { tree: String, task: Option<String> },
    OpenReport(String),
    Back,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PanelSettings {
    pub progress_decimals: u32,
    pub segmented_progress: bool,
    pub reports_enabled: bool,
}

impl Default for PanelSettings {
    fn default() -> Self {
        Self {
            progress_decimals: 2,
            segmented_progress: true,
            reports_enabled: true,
        }
    }
}

/// Native Timeline sidebar panel. Projection/session/store ownership remains outside; this
/// view applies the same deterministic navigation and visibility state before delegating edits.
pub struct TimelinePanelView {
    pub focus: FocusHandle,
    pub session_id: String,
    pub view: Option<TimelineView>,
    pub state: ViewState,
    pub playback: PlaybackState,
    pub running: bool,
    pub settings: PanelSettings,
    pub language: String,
    pub sidebar_expanded_visible: bool,
    pub selection_pending: bool,
    pub events: Vec<PanelEvent>,
    task_tree: Entity<TaskTreeView>,
}

impl TimelinePanelView {
    pub fn new(
        session_id: impl Into<String>,
        playback: PlaybackState,
        language: impl Into<String>,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        let session_id = session_id.into();
        let language = language.into();
        let tree_view = cx.new(|_| {
            TaskTreeView::new(
                session_id.clone(),
                TimelineView::default(),
                playback.clone(),
                language.clone(),
            )
        });
        Self {
            focus: cx.focus_handle(),
            session_id,
            view: None,
            state: ViewState::default(),
            playback,
            running: false,
            settings: PanelSettings::default(),
            language,
            sidebar_expanded_visible: false,
            selection_pending: false,
            events: vec![],
            task_tree: tree_view,
        }
    }

    /// Selecting Timeline externally resets viewing choices and consumes the selection once.
    pub fn apply_external_selection(&mut self) {
        if !self.selection_pending {
            return;
        }
        self.state.tree = None;
        self.state.tab = TimelineTab::Tasks;
        self.state.details.tasks.clear();
        self.state.details.timeline.clear();
        self.events.push(PanelEvent::ConsumeSelection);
        self.selection_pending = false;
    }

    pub fn open_detail(&mut self, target: DetailTarget, scroll_top: f64) {
        let tab = self.state.tab;
        self.state
            .pages_mut(tab)
            .push(DetailTargetPage::new(target, scroll_top).0);
    }

    pub fn back_detail(&mut self) -> Option<DetailPage> {
        let tab = self.state.tab;
        self.state.pages_mut(tab).pop()
    }

    pub fn take_events(&mut self) -> Vec<PanelEvent> {
        std::mem::take(&mut self.events)
    }

    fn sync_task_tree(&mut self, cx: &mut gpui::Context<Self>) {
        let view = self.view.clone().unwrap_or_default();
        let state = self.state.clone();
        let playback = self.playback.clone();
        let running = self.running;
        let decimals = self.settings.progress_decimals;
        let segmented = self.settings.segmented_progress;
        let language = self.language.clone();
        self.task_tree.update(cx, |tree, _cx| {
            tree.view = view;
            tree.state = state;
            tree.playback = playback;
            tree.running = running;
            tree.decimals = decimals;
            tree.segmented = segmented;
            tree.language = language;
        });
    }
}

struct DetailTargetPage(DetailPage);
impl DetailTargetPage {
    fn new(target: DetailTarget, scroll_top: f64) -> Self {
        Self(DetailPage { target, scroll_top })
    }
}

fn report_row(
    report: &crate::units::u053b::records::IntervalReport,
    language: &str,
    cx: &App,
) -> gpui::Div {
    let theme = cx.theme();
    let period = format_period(saved_period(report).unwrap_or(report.end - report.start));
    let title = report
        .summary
        .progress
        .first()
        .cloned()
        .unwrap_or_else(|| copy::translate(language, "openShort", &[]));
    div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .min_h(px(36.0))
        .px(px(8.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(theme.palette.alias_border_l1)
        .child(
            div()
                .size(px(6.0))
                .rounded_full()
                .bg(style::level_color(theme, report.level)),
        )
        .child(
            div()
                .flex_none()
                .text_size(px(10.0))
                .text_color(theme.palette.alias_label_secondary)
                .child(format_timestamp(report.end, language)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().font_weight(gpui::FontWeight::MEDIUM).child(title))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme.palette.alias_label_secondary)
                        .child(copy::translate(
                            language,
                            "levelSummary",
                            &[
                                ("level", (report.level + 1).to_string().as_str()),
                                ("period", &period),
                            ],
                        )),
                ),
        )
}

fn detail_page(page: &DetailPage, view: &TimelineView, language: &str, cx: &App) -> gpui::Div {
    let theme = cx.theme();
    let mut root = div().flex().flex_col().gap(px(12.0)).flex_1().min_h_0();
    match &page.target {
        DetailTarget::Task { tree, task } => {
            let tree = view.trees.iter().find(|item| item.id == *tree);
            let task = tree.and_then(|tree| tree.tasks.iter().find(|item| item.id == *task));
            let title = task
                .map(|task| task.title.clone())
                .unwrap_or_else(|| copy::translate(language, "detailUnavailable", &[]));
            root = root.child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(title),
            );
            if let Some(task) = task {
                root =
                    root.child(div().text_color(theme.palette.alias_label_secondary).child(
                        format!(
                            "{} · {}",
                            tree.map(|tree| tree.title.as_str()).unwrap_or(""),
                            copy::translate(language, task.status.as_str(), &[])
                        ),
                    ))
                    .when(!task.description.is_empty(), |this| {
                        this.child(div().child(task.description.clone()))
                    })
                    .when(!task.details.is_empty(), |this| {
                        this.child(div().child(task.details.clone()))
                    });
            }
        }
        DetailTarget::Report { report } => {
            let report = view.reports.iter().find(|item| item.id == *report);
            root = root.child(
                div().text_lg().font_weight(gpui::FontWeight::MEDIUM).child(
                    report
                        .and_then(|report| report.summary.progress.first())
                        .cloned()
                        .unwrap_or_else(|| copy::translate(language, "detailUnavailable", &[])),
                ),
            );
            if let Some(report) = report {
                root = root.child(div().text_color(theme.palette.alias_label_secondary).child(
                    format!(
                        "{} – {} · {}",
                        format_timestamp(report.start, language),
                        format_timestamp(report.end, language),
                        format_duration(report.end - report.start)
                    ),
                ));
                for title in &report.summary.progress {
                    root = root.child(div().child(format!("• {title}")));
                }
                if !report.summary.uncertainties.is_empty() {
                    root = root.child(
                        div()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(copy::translate(language, "uncertainties", &[])),
                    );
                    for item in &report.summary.uncertainties {
                        root = root.child(div().child(format!("• {item}")));
                    }
                }
                if !report.summary.user_actions.is_empty() {
                    root = root.child(
                        div()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(copy::translate(language, "userActions", &[])),
                    );
                    for item in &report.summary.user_actions {
                        root = root.child(div().child(format!("• {item}")));
                    }
                }
            }
        }
    }
    root
}

impl Render for TimelinePanelView {
    fn render(
        &mut self,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        let child_events = self
            .task_tree
            .update(cx, |tree, _cx| tree.take_events())
            .unwrap_or_default();
        let child_state = self.task_tree.read(cx).state.clone();
        if child_state != self.state {
            self.state = child_state;
        }
        for event in child_events {
            if let TaskTreeEvent::OpenTask { tree, task } = &event {
                self.state.tree = Some(tree.clone());
                self.state.tab = TimelineTab::Tasks;
                self.open_detail(
                    DetailTarget::Task {
                        tree: tree.clone(),
                        task: task.clone(),
                    },
                    0.0,
                );
                self.events.push(PanelEvent::OpenTask {
                    tree: tree.clone(),
                    task: Some(task.clone()),
                });
            }
            self.events.push(PanelEvent::TaskTree(event));
        }
        self.apply_external_selection();
        self.sync_task_tree(cx);
        let theme = cx.theme();
        let language = self.language.clone();
        let mut root = div()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .p(px(style::PANEL_PADDING))
            .text_size(px(style::CONTENT_FONT_SIZE))
            .text_color(theme.palette.alias_label_primary)
            .track_focus(&self.focus)
            .tab_index(0)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let oracle_key = match event.keystroke.key.as_str() {
                    "home" => "Home",
                    "end" => "End",
                    "arrowright" => "ArrowRight",
                    "arrowleft" => "ArrowLeft",
                    _ => "",
                };
                let next = tab_after_key(this.state.tab, oracle_key);
                if let Some(tab) = next {
                    this.state.tab = tab;
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pb(px(style::PANEL_HEADER_BOTTOM))
                    .child(
                        div()
                            .child(
                                div()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .child(copy::translate(&language, "title", &[])),
                            )
                            .child(
                                div()
                                    .mt(px(2.0))
                                    .text_size(px(11.0))
                                    .text_color(theme.palette.alias_label_secondary)
                                    .child(copy::translate(&language, "guide", &[])),
                            ),
                    ),
            );
        let report_count = self.view.as_ref().map_or(0, |view| {
            view.reports
                .iter()
                .filter(|report| report.source != ReportSource::NoActivity)
                .count()
        });
        let mut tabs = div()
            .flex()
            .gap(px(style::TAB_GAP))
            .mb(px(style::TAB_BOTTOM_MARGIN))
            .border_b_1()
            .border_color(theme.palette.alias_border_l1);
        for tab in [TimelineTab::Tasks, TimelineTab::Timeline] {
            let selected = self.state.tab == tab;
            let mut button = div()
                .id(gpui::SharedString::from(format!(
                    "timeline-tab-{}",
                    match tab {
                        TimelineTab::Tasks => "tasks",
                        TimelineTab::Timeline => "timeline",
                    }
                )))
                .flex()
                .items_center()
                .gap(px(6.0))
                .pt(px(style::TAB_VERTICAL_PADDING_TOP))
                .pb(px(style::TAB_VERTICAL_PADDING_BOTTOM))
                .cursor_pointer()
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(if selected {
                    theme.palette.alias_link
                } else {
                    theme.palette.alias_label_secondary
                })
                .child(copy::translate(&language, tab.key(), &[]))
                .on_click(cx.listener(move |this, _event: &ClickEvent, _window, cx| {
                    this.state.tab = tab;
                    cx.notify();
                }));
            if tab == TimelineTab::Timeline && self.view.is_some() {
                button = button.child(
                    div()
                        .px(px(5.0))
                        .py(px(3.0))
                        .rounded(px(style::COUNT_RADIUS))
                        .text_size(px(9.0))
                        .bg(theme.palette.alias_bg_layer_1)
                        .child(report_count.to_string()),
                );
            }
            tabs = tabs.child(button);
        }
        root = root.child(tabs);
        let Some(view) = self.view.clone() else {
            return root.child(div().child(copy::translate(&language, "loading", &[])));
        };
        let mut page = div().flex().flex_col().flex_1().min_h_0();
        if let Some(detail) = self.state.current_page().cloned() {
            page = page.child(
                div()
                    .id("timeline-detail-back")
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .mb(px(12.0))
                    .cursor_pointer()
                    .child(copy::translate(&language, "back", &[]))
                    .on_click(cx.listener(|this, _event: &ClickEvent, _window, cx| {
                        this.back_detail();
                        this.events.push(PanelEvent::Back);
                        cx.notify();
                    })),
            );
            page = page.child(detail_page(&detail, &view, &language, cx));
        } else if self.state.tab == TimelineTab::Tasks {
            page = page.child(self.task_tree.clone());
        } else {
            if !self.settings.reports_enabled {
                page = page.child(
                    div()
                        .p(px(10.0))
                        .mb(px(8.0))
                        .rounded(px(8.0))
                        .text_color(theme.palette.alias_label_secondary)
                        .child(copy::translate(&language, "reportsDisabled", &[])),
                );
            }
            if let Some(error) = &view.error {
                page = page.child(
                    div()
                        .p(px(10.0))
                        .mb(px(8.0))
                        .rounded(px(8.0))
                        .text_color(theme.palette.alias_state_error_primary)
                        .child(format!(
                            "{} {error}",
                            copy::translate(&language, "failed", &[])
                        )),
                );
            }
            let mut reports = div().flex().flex_col().gap(px(6.0)).flex_1().min_h_0();
            if view.reports.is_empty() {
                reports = reports.child(
                    div()
                        .text_color(theme.palette.alias_label_secondary)
                        .child(copy::translate(&language, "emptyReports", &[])),
                );
            } else {
                for report in &view.reports {
                    let id = report.id.clone();
                    reports = reports.child(
                        div()
                            .id(gpui::SharedString::from(format!(
                                "timeline-report-{}",
                                report.id
                            )))
                            .cursor_pointer()
                            .child(report_row(report, &language, cx))
                            .on_click(cx.listener(
                                move |this, _event: &ClickEvent, _window, cx| {
                                    this.open_detail(
                                        DetailTarget::Report { report: id.clone() },
                                        0.0,
                                    );
                                    this.events.push(PanelEvent::OpenReport(id.clone()));
                                    cx.notify();
                                },
                            )),
                    );
                }
            }
            page = page.child(reports);
        }
        if self.state.current_page().is_none() && !view.annotations.is_empty() {
            let count = view.annotations.len();
            let mut history = div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .mt(px(28.0))
                .pt(px(10.0))
                .border_t_2()
                .border_color(theme.palette.alias_border_l1)
                .child(
                    div()
                        .id("timeline-discussion-history")
                        .cursor_pointer()
                        .text_color(theme.palette.alias_label_secondary)
                        .child(format!(
                            "{}  {}",
                            copy::translate(&language, "discussionHistory", &[]),
                            count
                        ))
                        .on_click(cx.listener(|this, _event: &ClickEvent, _window, cx| {
                            this.state.history_open = !this.state.history_open;
                            cx.notify();
                        })),
                );
            if self.state.history_open {
                for annotation in newest_first(&view.annotations).into_iter().take(20) {
                    history = history.child(
                        div()
                            .p(px(style::ANNOTATION_PADDING))
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(theme.palette.alias_border_l1)
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .child(discussion_target_title(
                                        &view,
                                        &annotation.target,
                                        &language,
                                    )),
                            )
                            .child(div().mt(px(4.0)).child(annotation.text)),
                    );
                }
            }
            page = page.child(history);
        }
        root.child(page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oracle_arrows_both_cycle_forward() {
        assert_eq!(
            tab_after_key(TimelineTab::Tasks, "ArrowLeft"),
            Some(TimelineTab::Timeline)
        );
        assert_eq!(
            tab_after_key(TimelineTab::Timeline, "ArrowRight"),
            Some(TimelineTab::Tasks)
        );
        assert_eq!(
            tab_after_key(TimelineTab::Timeline, "Home"),
            Some(TimelineTab::Tasks)
        );
    }
}
