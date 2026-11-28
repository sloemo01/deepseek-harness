//! Native GPUI Workflow Run Timeline & Controls (`workflowRun`).
//!
//! Mirrors `packages/client/ui-workflow-run/src/client`:
//! - Workflow run steps (`Pending`, `Running`, `Completed`, `Failed`, `Skipped`, `Cancelled`).
//! - Progress calculation and GPUI timeline renderer (`render_workflow_run_card`).

pub mod locales;

use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    App, Div, ElementId, FontWeight, MouseButton, SharedString, Window, div, prelude::*, px,
};
use dsh_ui_prelude::{ActiveTheme, Locale, icon, metrics::radius};

pub const LOCALE_NAMESPACE: &str = "workflowRun";

pub fn t(locale: Locale, key: &str) -> &'static str {
    locales::lookup(locale, key)
        .or_else(|| locales::lookup(Locale::En, key))
        .unwrap_or("")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkflowStepStatus {
    Pending,
    Running,
    Completed,
    Failed,
    Skipped,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowStepRecord {
    pub id: String,
    pub label: String,
    pub status: WorkflowStepStatus,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowRunState {
    pub run_id: String,
    pub workflow_name: String,
    pub status: WorkflowStepStatus,
    pub steps: Vec<WorkflowStepRecord>,
}

impl WorkflowRunState {
    pub fn completed_steps(&self) -> usize {
        self.steps
            .iter()
            .filter(|s| s.status == WorkflowStepStatus::Completed)
            .count()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkflowRunAction {
    SelectStep(String),
    CancelRun(String),
    Rerun(String),
}

pub type Dispatch = Rc<dyn Fn(WorkflowRunAction, &mut Window, &mut App)>;

pub fn render_workflow_run_card(
    state: &WorkflowRunState,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let run_id_cancel = state.run_id.clone();
    let d_cancel = Rc::clone(dispatch);
    let progress = format!("{}/{}", state.completed_steps(), state.steps.len());

    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .px(px(12.0))
        .py(px(10.0))
        .border_b_1()
        .border_color(p.alias_border_l1)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    icon("layers-outline")
                        .size(15.0)
                        .color(p.alias_brand_primary),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.alias_label_primary)
                        .child(SharedString::from(state.workflow_name.clone())),
                )
                .child(
                    div()
                        .px(px(6.0))
                        .py(px(1.0))
                        .rounded(px(radius::PILL))
                        .bg(p.alias_bg_layer_2)
                        .text_size(px(11.0))
                        .text_color(p.alias_label_secondary)
                        .child(SharedString::from(progress)),
                ),
        )
        .when(state.status == WorkflowStepStatus::Running, |el| {
            el.child(
                div()
                    .id("workflow-run-cancel")
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(radius::XS))
                    .bg(p.alias_bg_layer_2)
                    .text_size(px(11.0))
                    .text_color(p.alias_label_secondary)
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.alias_interactive_bg_hover_danger))
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                        d_cancel(WorkflowRunAction::CancelRun(run_id_cancel.clone()), w, cx);
                    })
                    .child(t(locale, "cancel")),
            )
        });

    let mut steps_el = div().flex().flex_col().gap(px(4.0)).p(px(10.0));
    for step in &state.steps {
        let sid = step.id.clone();
        let d_step = Rc::clone(dispatch);
        let (glyph, color) = match step.status {
            WorkflowStepStatus::Completed => ("check-circle-fill", p.alias_brand_primary),
            WorkflowStepStatus::Running => ("clock-outline", p.alias_brand_primary),
            WorkflowStepStatus::Failed => {
                ("close-circle-fill", p.alias_interactive_bg_hover_danger)
            }
            WorkflowStepStatus::Pending
            | WorkflowStepStatus::Skipped
            | WorkflowStepStatus::Cancelled => ("checklist-outline", p.alias_label_dimmed),
        };
        steps_el = steps_el.child(
            div()
                .id(ElementId::Name(SharedString::from(format!(
                    "workflow-step-{}",
                    step.id
                ))))
                .flex()
                .items_center()
                .justify_between()
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(radius::SM))
                .cursor_pointer()
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                    d_step(WorkflowRunAction::SelectStep(sid.clone()), w, cx);
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .min_w_0()
                        .child(icon(glyph).size(14.0).color(color))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(p.alias_label_primary)
                                .truncate()
                                .child(SharedString::from(step.label.clone())),
                        ),
                )
                .when_some(step.detail.clone(), |el, det| {
                    el.child(
                        div()
                            .text_size(px(11.0))
                            .text_color(p.alias_label_tertiary)
                            .truncate()
                            .child(SharedString::from(det)),
                    )
                }),
        );
    }

    div()
        .flex()
        .flex_col()
        .rounded(px(radius::MD))
        .border_1()
        .border_color(p.alias_border_l2)
        .bg(p.alias_bg_layer_1)
        .overflow_hidden()
        .child(header)
        .child(steps_el)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_eight_locales_cover_all_keys() {
        for lang in [
            Locale::En,
            Locale::Zh,
            Locale::Ja,
            Locale::Es,
            Locale::Fr,
            Locale::De,
            Locale::Ru,
            Locale::Pt,
        ] {
            for key in locales::KEYS {
                assert!(locales::lookup(lang, key).is_some(), "missing {key}");
            }
        }
    }

    #[test]
    fn computes_completed_workflow_steps() {
        let run = WorkflowRunState {
            run_id: "r1".into(),
            workflow_name: "Deploy".into(),
            status: WorkflowStepStatus::Running,
            steps: vec![
                WorkflowStepRecord {
                    id: "s1".into(),
                    label: "Build".into(),
                    status: WorkflowStepStatus::Completed,
                    detail: None,
                },
                WorkflowStepRecord {
                    id: "s2".into(),
                    label: "Test".into(),
                    status: WorkflowStepStatus::Running,
                    detail: None,
                },
            ],
        };
        assert_eq!(run.completed_steps(), 1);
    }
}
