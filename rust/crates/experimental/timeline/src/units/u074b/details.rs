//! Task and report detail-page dispatch, metrics, and native presentation.

use std::rc::Rc;

use dsh_ui_prelude::gpui::{self, AnyElement, App, ElementId, Window, div, px};
use dsh_ui_prelude::{
    ActiveTheme, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, icon,
};

use super::detail_header::{DetailBackAction, render_detail_header};
use super::locales::TimelineCopy;
use super::markdown::{MarkdownControls, MarkdownLabels, render_markdown};
use super::navigation::DetailTarget;
use super::progress::{ProgressPrecision, format_progress, format_weight};
use super::report_details::{
    OpenReportAction, ReportDetailSlots, ToggleDetailsAction, render_report_details,
};
use super::status::{StatusTone, status_tone};
use super::task_history::{ToggleAction, render_task_history};
use crate::units::u053b::{Task, TimelineView, Tree, measure_all};

pub type OpenDetailAction = Rc<dyn Fn(DetailTarget, &mut Window, &mut App)>;

/// Cross-lane detail controls. `annotations` and editors come from the annotation lane;
/// `task_actions` comes from the task-actions lane. u074b owns their exact placement in
/// the scroll/footer layout but not those lanes' internals.
#[derive(Default)]
pub struct DetailsSlots {
    pub report: ReportDetailSlots,
    pub task_annotations: Option<AnyElement>,
    pub task_annotation_editor: Option<AnyElement>,
    pub task_actions: Option<AnyElement>,
}

/// Whether a task has any non-retired child and therefore uses derived group progress.
pub fn is_group_task(tree: &Tree, task: &Task) -> bool {
    tree.tasks.iter().any(|child| {
        child.parent.as_deref() == Some(task.id.as_str())
            && child.status != crate::units::u053b::TaskStatus::Retired
    })
}

fn tag(status: crate::units::u053b::TaskStatus, copy: TimelineCopy<'_>, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    let tone = status_tone(status);
    let color = match tone {
        StatusTone::Neutral => p.alias_label_secondary,
        StatusTone::Info => p.alias_state_business_primary,
        StatusTone::Warning => p.alias_state_warn_primary,
        StatusTone::Success => p.alias_state_success_primary,
        StatusTone::Quiet => p.alias_label_tertiary,
    };
    div()
        .flex_none()
        .px(px(6.0))
        .rounded(px(4.0))
        .text_size(px(11.0))
        .line_height(px(16.0))
        .text_color(color)
        .bg(gpui::Rgba {
            r: color.r,
            g: color.g,
            b: color.b,
            a: 0.08,
        })
        .child(copy.t(status.as_str()))
        .into_any_element()
}

fn metric(label: String, value: String, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(
            div()
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(p.alias_label_secondary)
                .child(label),
        )
        .child(div().text_color(p.alias_label_primary).child(value))
        .into_any_element()
}

/// The active Task Tree tab owns this detail page and its return history.
#[allow(clippy::too_many_arguments)]
pub fn render_task_details(
    view: &TimelineView,
    locale: &str,
    tree_id: &str,
    task_id: &str,
    decimals: ProgressPrecision,
    back: DetailBackAction,
    copy: TimelineCopy<'_>,
    markdown_labels: &MarkdownLabels,
    markdown_controls: &MarkdownControls,
    history_open: bool,
    toggle_history: ToggleAction,
    slots: DetailsSlots,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let tree = view.trees.iter().find(|tree| tree.id == tree_id);
    let task = tree.and_then(|tree| tree.tasks.iter().find(|task| task.id == task_id));
    let (Some(tree), Some(task)) = (tree, task) else {
        return div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(render_detail_header(
                copy.t("details"),
                back,
                copy,
                None,
                cx,
            ))
            .child(
                div()
                    .text_color(p.alias_label_secondary)
                    .child(copy.t("detailUnavailable")),
            )
            .into_any_element();
    };

    let measures = measure_all(&tree.tasks, true);
    let measure = measures.get(&Some(task.id.clone()));
    let status = measure.map(|measure| measure.status).unwrap_or(task.status);
    let group = is_group_task(tree, task);
    let progress = measure.map(|measure| measure.progress).unwrap_or(0.0);

    let mut scroll = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .id(ElementId::Name("timeline-detail-scroll".into()))
        .overflow_y_scroll()
        .pb(px(12.0))
        .child(
            div()
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(p.alias_label_secondary)
                .child(tree.title.clone()),
        );

    for text in [&task.description, &task.note] {
        if !text.is_empty() {
            scroll = scroll.child(render_markdown(
                text,
                markdown_labels,
                markdown_controls,
                None,
                cx,
            ));
        }
    }

    let mut metrics = div()
        .flex()
        .flex_wrap()
        .gap(px(16.0))
        .mt(px(12.0))
        .child(metric(
            copy.t("progress").to_owned(),
            format!("{}%", format_progress(progress, decimals)),
            cx,
        ));
    metrics = metrics.child(
        div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .text_size(px(11.0))
                    .line_height(px(16.0))
                    .text_color(p.alias_label_secondary)
                    .child(copy.t("durationWeight"))
                    .child(
                        div()
                            .id("timeline-weight-hint")
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(24.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .child(icon("question-outline").size(14.0)),
                    ),
            )
            .child(
                div()
                    .text_color(p.alias_label_primary)
                    .child(format_weight(task.time_share)),
            )
            .into_any_element(),
    );
    if !group {
        metrics = metrics.child(metric(
            copy.t("completedUnits").to_owned(),
            format!("{} / {}", task.done[0], task.done[1]),
            cx,
        ));
    }
    scroll = scroll.child(metrics);

    if !task.details.is_empty() {
        scroll = scroll.child(render_markdown(
            &task.details,
            markdown_labels,
            markdown_controls,
            None,
            cx,
        ));
    }
    if let Some(annotations) = slots.task_annotations {
        scroll = scroll.child(annotations);
    }
    scroll = scroll.child(render_task_history(
        task,
        decimals,
        locale,
        history_open,
        toggle_history,
        copy,
        markdown_labels,
        markdown_controls,
        cx,
    ));

    let mut footer = div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(8.0))
        .pt(px(12.0))
        .border_t(px(0.5))
        .border_color(p.alias_border_l1)
        .bg(p.alias_bg_base);
    if let Some(editor) = slots.task_annotation_editor {
        footer = footer.child(editor);
    }
    if let Some(actions) = slots.task_actions {
        footer = footer.child(actions);
    }

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(render_detail_header(
            task.title.clone(),
            back,
            copy,
            Some(tag(status, copy, cx)),
            cx,
        ))
        .child(scroll)
        .child(footer)
        .into_any_element()
}

/// Dispatch equivalent of the React `Details` component. Report/task component identity
/// is provided by the caller through GPUI view keys derived from [`DetailTarget::stable_key`].
#[allow(clippy::too_many_arguments)]
pub fn render_details(
    view: &TimelineView,
    locale: &str,
    target: &DetailTarget,
    decimals: ProgressPrecision,
    back: DetailBackAction,
    open_report: OpenReportAction,
    report_children_open: bool,
    toggle_report_children: ToggleDetailsAction,
    history_open: bool,
    toggle_history: ToggleAction,
    copy: TimelineCopy<'_>,
    markdown_labels: &MarkdownLabels,
    markdown_controls: &MarkdownControls,
    slots: DetailsSlots,
    cx: &App,
) -> AnyElement {
    match target {
        DetailTarget::Report { report } => render_report_details(
            view,
            locale,
            Some(report),
            open_report,
            back,
            report_children_open,
            toggle_report_children,
            copy,
            slots.report,
            cx,
        ),
        DetailTarget::Task { tree, task } => render_task_details(
            view,
            locale,
            tree,
            task,
            decimals,
            back,
            copy,
            markdown_labels,
            markdown_controls,
            history_open,
            toggle_history,
            slots,
            cx,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u053b::{TaskPatch, TaskStatus, patch_tasks};

    #[test]
    fn retired_children_do_not_make_a_group() {
        let tasks = patch_tasks(
            &[],
            &[
                TaskPatch {
                    id: "parent".into(),
                    title: Some("Parent".into()),
                    ..Default::default()
                },
                TaskPatch {
                    id: "child".into(),
                    parent: Some(Some("parent".into())),
                    title: Some("Child".into()),
                    status: Some(TaskStatus::Retired),
                    note: Some("Removed".into()),
                    ..Default::default()
                },
            ],
            1.0,
            10,
            "test",
        )
        .unwrap();
        let tree = Tree {
            id: "tree".into(),
            title: "Tree".into(),
            description: String::new(),
            tasks,
            created_at: 1.0,
            last_task_update: None,
        };
        let parent = tree.tasks.iter().find(|task| task.id == "parent").unwrap();
        assert!(!is_group_task(&tree, parent));
    }
}
