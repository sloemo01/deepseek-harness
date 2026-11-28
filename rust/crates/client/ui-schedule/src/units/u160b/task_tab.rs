//! The right-Sidebar task tab's baseline logic, title projection, and body shell.

use std::rc::Rc;

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{AnyElement, App, div, px};
use dsh_ui_prelude::metrics::radius;
use dsh_ui_prelude::{ActiveTheme, icon};

use crate::units::u148a::catalog_source::{CatalogSnapshot, CatalogStatus};
use crate::units::u148a::model::{ScheduleCatalogEntry, ScheduleRecord};
use crate::units::u148a::schedule_format::format_schedule_frequency;
use crate::units::u148a::text::Translate;
use crate::units::u160c::task_tab_target::{
    TaskTabBindings, TaskTabTargetResolution, resolve_task_tab_target,
};

use super::views::{CatalogFeedbackStatus, UiCallback, render_catalog_feedback};

/// Retention state shared with the detail: deleting a task keeps its record on
/// screen until the post-removal catalog read settles.
#[derive(Debug, Clone, Default)]
pub struct TaskDetailRetention {
    retained: Option<ScheduleCatalogEntry>,
}

impl TaskDetailRetention {
    /// A task-id navigation change clears retained state, tab choice, and confirmation.
    pub fn reset_for_task(&mut self) {
        self.retained = None;
    }

    /// Retain the record an applied deletion started from.
    pub fn retain(&mut self, record: ScheduleCatalogEntry) {
        self.retained = Some(record);
    }

    /// Select the visible record: authoritative catalog row first, then the
    /// retained row only while it belongs to the requested task.
    pub fn select<'a>(
        &'a self,
        catalog: &'a CatalogSnapshot<ScheduleCatalogEntry>,
        task_id: Option<&str>,
    ) -> (
        Option<&'a ScheduleCatalogEntry>,
        Option<&'a ScheduleCatalogEntry>,
    ) {
        let record = task_id.and_then(|id| catalog.records.iter().find(|item| item.id() == id));
        let retained = task_id.and_then(|id| {
            self.retained
                .as_ref()
                .filter(|retained| retained.id() == id)
        });
        (record, record.or(retained))
    }
}

/// Read ordinal baseline captured for the navigation currently mounted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskTabBaseline {
    /// Sidebar navigation revision; restored tabs carry none.
    pub revision: Option<u64>,
    /// Catalog read request ordinal at capture.
    pub request: u64,
}

impl TaskTabBaseline {
    pub fn capture(revision: Option<u64>, catalog: &CatalogSnapshot<ScheduleCatalogEntry>) -> Self {
        Self {
            revision,
            request: catalog.read_request,
        }
    }

    /// Render-time React reducer behavior: navigation revision moves the
    /// baseline immediately, rather than after a commit effect.
    pub fn reconcile(
        &mut self,
        revision: Option<u64>,
        catalog: &CatalogSnapshot<ScheduleCatalogEntry>,
    ) {
        if self.revision != revision {
            *self = Self::capture(revision, catalog);
        }
    }

    /// Whether a successful read requested after this baseline is current.
    pub fn answered(&self, catalog: &CatalogSnapshot<ScheduleCatalogEntry>) -> bool {
        catalog.settled && catalog.read_settled > self.request
    }

    /// Whether the tab should issue its own refresh. `false` when a task is on
    /// screen or the baseline is already answered.
    pub fn needs_read(
        &self,
        catalog: &CatalogSnapshot<ScheduleCatalogEntry>,
        task_present: bool,
    ) -> bool {
        !task_present && !self.answered(catalog)
    }
}

/// Resolve the tab target with provider-owned recovery bindings.
pub fn resolve_schedule_task_tab(
    session_id: &str,
    page_id: &str,
    page_kind: &str,
    content_id: &str,
    navigation_revision: Option<u64>,
    navigation: Option<crate::units::u160c::task_tab_target::TaskTabTarget>,
    bindings: &TaskTabBindings,
) -> TaskTabTargetResolution {
    let params = navigation.and_then(|target| serde_json::to_value(target).ok());
    let tab = crate::units::u160c::task_tab_target::TaskTabSource {
        id: page_id.into(),
        kind: page_kind.into(),
        content_id: content_id.into(),
        navigation: crate::units::u160c::task_tab_target::TaskTabNavigation {
            params,
            revision: navigation_revision.unwrap_or(0),
        },
    };
    resolve_task_tab_target(session_id, &tab, bindings)
}

/// Binding rows this tab must write immediately after navigation is resolved.
pub fn should_write_navigation(resolution: &TaskTabTargetResolution) -> bool {
    resolution.navigation.is_some()
}

/// Whether a recovered binding is stale enough to forget.
pub fn should_forget_recovered(
    resolution: &TaskTabTargetResolution,
    answered: bool,
    catalog_record_present: bool,
) -> bool {
    resolution.recovered.is_some() && !resolution.navigated && answered && !catalog_record_present
}

/// Title shown by the tab chip: stored task title when the catalog carries it,
/// otherwise the generic detail label.
pub fn schedule_task_tab_title(
    target_id: Option<&str>,
    records: &[ScheduleCatalogEntry],
    t: &dyn Translate,
) -> String {
    target_id
        .and_then(|id| records.iter().find(|record| record.id() == id))
        .map(|record| record.title().to_owned())
        .unwrap_or_else(|| t.t0("detail.label"))
}

/// Render the clock glyph and the chip's projected text.
pub fn render_schedule_task_tab_title(
    target_id: Option<&str>,
    records: &[ScheduleCatalogEntry],
    t: &dyn Translate,
    cx: &App,
) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .min_w_0()
        .text_color(cx.theme().palette.alias_label_primary)
        .child(icon("clock-outline").size(16.0))
        .child(
            div()
                .overflow_hidden()
                .whitespace_nowrap()
                .child(schedule_task_tab_title(target_id, records, t)),
        )
        .into_any_element()
}

fn record_prompt(record: &ScheduleRecord) -> &str {
    match record {
        ScheduleRecord::After(record) => &record.prompt,
        ScheduleRecord::At(record) => &record.prompt,
        ScheduleRecord::Every(record) => &record.prompt,
        ScheduleRecord::Daily(record) => &record.prompt,
        ScheduleRecord::Weekly(record) => &record.prompt,
        ScheduleRecord::Cron(record) => &record.prompt,
        ScheduleRecord::RRule(record) => &record.prompt,
    }
}

fn render_task_detail_summary(
    task: &ScheduleCatalogEntry,
    authoritative: bool,
    on_close_deleted: Option<UiCallback>,
    t: &dyn Translate,
    cx: &mut App,
) -> AnyElement {
    let p = cx.theme().palette;
    let mut view = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .p(px(16.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(
                    div()
                        .flex_none()
                        .size(px(40.0))
                        .rounded(px(10.0))
                        .border(px(0.5))
                        .border_color(p.alias_border_l1)
                        .bg(p.alias_card_tile_fill)
                        .text_color(p.alias_label_secondary)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon("clock-outline").size(18.0)),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .font_weight(dsh_ui_prelude::gpui::FontWeight::MEDIUM)
                                .text_size(px(15.0))
                                .line_height(px(22.0))
                                .child(task.title().to_owned()),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .line_height(px(18.0))
                                .text_color(p.alias_label_tertiary)
                                .child(format_schedule_frequency(&task.record, t, None)),
                        ),
                ),
        )
        .child(
            div()
                .rounded(px(radius::LG))
                .border(px(0.5))
                .border_color(p.alias_border_l1)
                .bg(p.alias_bg_layer_1)
                .p(px(12.0))
                .text_size(px(13.0))
                .line_height(px(20.0))
                .text_color(p.alias_label_secondary)
                .child(record_prompt(&task.record).to_owned()),
        );
    if !authoritative {
        view = view.child(
            div()
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(p.alias_label_tertiary)
                .child(t.t0("detail.unsavedNotice")),
        );
    }
    if let Some(on_close_deleted) = on_close_deleted {
        view = view.child(
            div()
                .id("schedule-task-close-deleted")
                .on_click(move |_, window, cx| on_close_deleted(window, cx))
                .size(px(0.0)),
        );
    }
    view.into_any_element()
}

/// Render the complete body shell. `task` is the retained detail task; a
/// missing task follows the tab-specific baseline answer exactly.
#[allow(clippy::too_many_arguments)]
pub fn render_schedule_task_tab_body(
    catalog: &CatalogSnapshot<ScheduleCatalogEntry>,
    baseline: TaskTabBaseline,
    task: Option<&ScheduleCatalogEntry>,
    authoritative: bool,
    on_retry: UiCallback,
    on_close_deleted: Option<UiCallback>,
    t: &dyn Translate,
    cx: &mut App,
) -> AnyElement {
    let body = div()
        .id("schedule-task-tab-body")
        .w_full()
        .h_full()
        .overflow_y_scroll();
    if let Some(task) = task {
        return body
            .child(render_task_detail_summary(
                task,
                authoritative,
                on_close_deleted,
                t,
                cx,
            ))
            .into_any_element();
    }
    let answered = baseline.answered(catalog);
    if answered {
        let p = cx.theme().palette;
        return body
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .py(px(48.0))
            .px(px(20.0))
            .text_center()
            .text_color(p.alias_label_tertiary)
            .text_size(px(14.0))
            .child(
                div()
                    .mb(px(12.0))
                    .text_color(p.alias_label_caption)
                    .child(icon("clock-outline").size(24.0)),
            )
            .child(
                div()
                    .font_weight(dsh_ui_prelude::gpui::FontWeight::MEDIUM)
                    .child(t.t0("detail.missing")),
            )
            .into_any_element();
    }
    let pending = catalog.status == CatalogStatus::Ready && !answered;
    let status = if pending {
        CatalogFeedbackStatus::Loading
    } else {
        catalog.status.into()
    };
    body.child(render_catalog_feedback(status, false, on_retry, t, cx))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u148a::catalog_source::CatalogStatus;

    fn snapshot(request: u64, settled: u64, ok: bool) -> CatalogSnapshot<ScheduleCatalogEntry> {
        CatalogSnapshot {
            records: Vec::new(),
            status: if ok {
                CatalogStatus::Ready
            } else {
                CatalogStatus::Error
            },
            deleting: Vec::new(),
            settled: ok,
            read_request: request,
            read_settled: settled,
        }
    }

    #[test]
    fn navigation_revision_recaptures_baseline() {
        let catalog = snapshot(4, 4, true);
        let mut baseline = TaskTabBaseline::capture(None, &catalog);
        baseline.reconcile(Some(2), &snapshot(7, 4, true));
        assert_eq!(baseline.revision, Some(2));
        assert_eq!(baseline.request, 7);
    }

    #[test]
    fn only_reads_requested_after_baseline_answer_it() {
        let baseline = TaskTabBaseline {
            revision: None,
            request: 4,
        };
        assert!(!baseline.answered(&snapshot(5, 4, true)));
        assert!(baseline.answered(&snapshot(5, 5, true)));
    }

    #[test]
    fn forgetting_requires_recovered_no_navigation_answered_and_absent() {
        let resolution = TaskTabTargetResolution {
            navigated: false,
            navigation: None,
            recovered: Some(crate::units::u160c::task_tab_target::TaskTabTarget {
                session_id: "s".into(),
                id: "t".into(),
            }),
            params: None,
        };
        assert!(should_forget_recovered(&resolution, true, false));
        assert!(!should_forget_recovered(&resolution, false, false));
        assert!(!should_forget_recovered(&resolution, true, true));
    }
}
