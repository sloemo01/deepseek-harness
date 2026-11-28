//! Read-only task revision history state and native presentation.

use std::rc::Rc;

use dsh_ui_prelude::gpui::{AnyElement, App, Window, div, px};
use dsh_ui_prelude::{
    ActiveTheme, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
};

use super::datetime::local_datetime;
use super::locales::TimelineCopy;
use super::markdown::{MarkdownControls, MarkdownLabels, render_markdown};
use super::progress::{ProgressPrecision, format_progress, format_weight};
use super::status::{StatusTone, status_tone};
use crate::units::u053b::{Task, TaskRevision, TaskStatus};

pub type ToggleAction = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// Revision rows are displayed newest first, but keep their original one-based identity.
#[derive(Clone, Debug, PartialEq)]
pub struct TaskHistoryRow<'a> {
    pub revision: &'a TaskRevision,
    pub identity: usize,
}

pub fn task_history_rows(task: &Task) -> Vec<TaskHistoryRow<'_>> {
    task.history
        .iter()
        .rev()
        .enumerate()
        .map(|(index, revision)| TaskHistoryRow {
            revision,
            identity: task.history.len() - index,
        })
        .collect()
}

/// Progress transition text exactly matching the details oracle: the arrow disappears
/// when display precision makes both rounded values identical.
pub fn revision_progress_text(revision: &TaskRevision, decimals: ProgressPrecision) -> String {
    let current = format_progress(revision.progress, decimals);
    let prefix = match revision.previous_progress {
        None => String::new(),
        Some(previous) => {
            let previous = format_progress(previous, decimals);
            if previous == current {
                String::new()
            } else {
                format!("{previous}% → ")
            }
        }
    };
    format!("{prefix}{current}%")
}

fn tone_color(tone: StatusTone, cx: &App) -> gpui::Rgba {
    let p = cx.theme().palette;
    match tone {
        StatusTone::Neutral => p.alias_label_secondary,
        StatusTone::Info => p.alias_state_business_primary,
        StatusTone::Warning => p.alias_state_warn_primary,
        StatusTone::Success => p.alias_state_success_primary,
        StatusTone::Quiet => p.alias_label_tertiary,
    }
}

fn status_tag(status: TaskStatus, copy: TimelineCopy<'_>, cx: &App) -> AnyElement {
    let color = tone_color(status_tone(status), cx);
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

use dsh_ui_prelude::gpui;

/// Render one folded revision history. Content stays unmounted while `open` is false,
/// matching the oracle's `<details>` behavior.
#[allow(clippy::too_many_arguments)]
pub fn render_task_history(
    task: &Task,
    decimals: ProgressPrecision,
    locale: &str,
    open: bool,
    on_toggle: ToggleAction,
    copy: TimelineCopy<'_>,
    labels: &MarkdownLabels,
    markdown_controls: &MarkdownControls,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let count = task.history.len();
    let mut root = div()
        .flex()
        .flex_col()
        .mt(px(20.0))
        .pt(px(10.0))
        .border_t(px(1.0))
        .border_color(p.alias_border_l1)
        .child(
            div()
                .id("timeline-task-history-toggle")
                .flex()
                .items_center()
                .gap(px(6.0))
                .min_h(px(30.0))
                .px(px(6.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .text_color(p.alias_label_secondary)
                .hover(move |style| {
                    style
                        .bg(p.alias_interactive_bg_hover)
                        .text_color(p.alias_label_primary)
                })
                .on_click(move |_, window, cx| on_toggle(!open, window, cx))
                .child(copy.t("taskHistory"))
                .child(
                    div()
                        .px(px(5.0))
                        .py(px(3.0))
                        .rounded(px(5.0))
                        .bg(p.alias_bg_layer_1)
                        .text_size(px(10.0))
                        .line_height(px(10.0))
                        .child(count.to_string()),
                ),
        );
    if open {
        if count == 0 {
            root = root.child(
                div()
                    .mt(px(12.0))
                    .text_color(p.alias_label_secondary)
                    .child(copy.t("emptyTaskHistory")),
            );
        } else {
            root = root.child(div().flex().flex_col().gap(px(12.0)).mt(px(12.0)).children(
                task_history_rows(task).into_iter().map(|row| {
                    let revision = row.revision;
                    let mut item = div()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .p(px(12.0))
                        .border(px(1.0))
                        .border_color(p.alias_border_l1)
                        .rounded(px(8.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .text_size(px(11.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .text_color(p.alias_label_secondary)
                                        .child(local_datetime(revision.at, locale)),
                                )
                                .child(status_tag(revision.status, copy, cx)),
                        );
                    if revision.title != task.title {
                        item = item.child(div().child(revision.title.clone()));
                    }
                    item = item.child(
                        div()
                            .flex()
                            .gap(px(16.0))
                            .text_size(px(12.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_color(p.alias_label_secondary)
                                            .child(copy.t("progress")),
                                    )
                                    .child(revision_progress_text(revision, decimals)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_color(p.alias_label_secondary)
                                            .child(copy.t("durationWeight")),
                                    )
                                    .child(format_weight(revision.weight)),
                            ),
                    );
                    for text in [&revision.description, &revision.note, &revision.details] {
                        if !text.is_empty() {
                            item = item.child(render_markdown(
                                text,
                                labels,
                                markdown_controls,
                                None,
                                cx,
                            ));
                        }
                    }
                    item.into_any_element()
                }),
            ));
        }
    }
    root.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u053b::TaskStatus;

    fn revision(previous: Option<f64>, progress: f64) -> TaskRevision {
        TaskRevision {
            parent: None,
            title: "Task".into(),
            description: String::new(),
            status: TaskStatus::Active,
            progress,
            previous_progress: previous,
            done: [0.0, 1.0],
            weight: 1.0,
            note: String::new(),
            details: String::new(),
            priority: None,
            at: 1.0,
        }
    }

    #[test]
    fn hides_arrow_when_precision_rounds_values_together() {
        assert_eq!(
            revision_progress_text(&revision(Some(0.331), 0.333), 2),
            "33.33%"
        );
        assert_eq!(
            revision_progress_text(&revision(Some(0.25), 0.5), 2),
            "25.00% → 50.00%"
        );
        assert_eq!(revision_progress_text(&revision(None, 0.5), 2), "50.00%");
    }
}
