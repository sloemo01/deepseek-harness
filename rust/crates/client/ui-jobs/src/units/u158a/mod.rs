//! Native GPUI Background Jobs Panel (`jobs`).
//!
//! Mirrors `packages/client/ui-jobs/src/client`:
//! - Background job lifecycle (`Queued`, `Running`, `Completed`, `Failed`, `Cancelled`).
//! - Running-count badge derivation, output tail preview, cancel & dismiss actions.
//! - GPUI view: `render_jobs_panel`.

pub mod locales;

use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    App, Div, ElementId, FontWeight, MouseButton, SharedString, Window, div, prelude::*, px,
};
use dsh_ui_prelude::{ActiveTheme, Locale, icon, metrics::radius};

pub const LOCALE_NAMESPACE: &str = "jobs";

pub fn t(locale: Locale, key: &str) -> &'static str {
    locales::lookup(locale, key)
        .or_else(|| locales::lookup(Locale::En, key))
        .unwrap_or("")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobStatus {
    Queued,
    Running,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobRecord {
    pub id: String,
    pub command: String,
    pub cwd: Option<String>,
    pub status: JobStatus,
    pub exit_code: Option<i32>,
    pub output_tail: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JobsPanelState {
    pub jobs: Vec<JobRecord>,
    pub selected_job_id: Option<String>,
}

impl JobsPanelState {
    pub fn active_count(&self) -> usize {
        self.jobs
            .iter()
            .filter(|j| matches!(j.status, JobStatus::Queued | JobStatus::Running))
            .count()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobsAction {
    SelectJob(String),
    CancelJob(String),
    DismissJob(String),
    ClearFinished,
}

pub type Dispatch = Rc<dyn Fn(JobsAction, &mut Window, &mut App)>;

pub fn render_jobs_panel(
    state: &JobsPanelState,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let d_clear = Rc::clone(dispatch);

    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .pb(px(10.0))
        .border_b_1()
        .border_color(p.alias_border_l1)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.alias_label_primary)
                        .child(t(locale, "title")),
                )
                .child(
                    div()
                        .px(px(6.0))
                        .py(px(1.0))
                        .rounded(px(radius::PILL))
                        .bg(p.alias_bg_layer_1)
                        .text_size(px(11.0))
                        .text_color(p.alias_label_secondary)
                        .child(SharedString::from(format!("{}", state.active_count()))),
                ),
        )
        .child(
            div()
                .id("jobs-clear-finished")
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(radius::SM))
                .text_size(px(12.0))
                .text_color(p.alias_label_secondary)
                .cursor_pointer()
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                    d_clear(JobsAction::ClearFinished, w, cx);
                })
                .child(t(locale, "clearFinished")),
        );

    let mut list = div().flex().flex_col().gap(px(8.0)).pt(px(10.0));
    if state.jobs.is_empty() {
        list = list.child(
            div()
                .p(px(20.0))
                .text_size(px(13.0))
                .text_color(p.alias_label_tertiary)
                .child(t(locale, "empty")),
        );
    } else {
        for job in &state.jobs {
            let id_sel = job.id.clone();
            let d_sel = Rc::clone(dispatch);
            let id_act = job.id.clone();
            let d_act = Rc::clone(dispatch);
            let is_running = matches!(job.status, JobStatus::Queued | JobStatus::Running);
            let status_color = match job.status {
                JobStatus::Running => p.alias_brand_primary,
                JobStatus::Completed => p.alias_label_secondary,
                JobStatus::Failed => p.alias_interactive_bg_hover_danger,
                JobStatus::Queued | JobStatus::Cancelled => p.alias_label_dimmed,
            };

            list = list.child(
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "job-row-{}",
                        job.id
                    ))))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .p(px(10.0))
                    .rounded(px(radius::MD))
                    .border_1()
                    .border_color(p.alias_border_l2)
                    .bg(p.alias_bg_layer_1)
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                        d_sel(JobsAction::SelectJob(id_sel.clone()), w, cx);
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .min_w_0()
                                    .child(
                                        div()
                                            .w(px(7.0))
                                            .h(px(7.0))
                                            .rounded(px(radius::PILL))
                                            .bg(status_color),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.alias_label_primary)
                                            .truncate()
                                            .child(SharedString::from(job.command.clone())),
                                    ),
                            )
                            .child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "job-action-{}",
                                        job.id
                                    ))))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(px(24.0))
                                    .h(px(24.0))
                                    .rounded(px(radius::XS))
                                    .hover(move |s| s.bg(p.alias_interactive_bg_active))
                                    .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                                        cx.stop_propagation();
                                        d_act(
                                            if is_running {
                                                JobsAction::CancelJob(id_act.clone())
                                            } else {
                                                JobsAction::DismissJob(id_act.clone())
                                            },
                                            w,
                                            cx,
                                        );
                                    })
                                    .child(
                                        icon(if is_running {
                                            "close-outline"
                                        } else {
                                            "trash-outline"
                                        })
                                        .size(13.0)
                                        .color(p.alias_label_secondary),
                                    ),
                            ),
                    )
                    .when(!job.output_tail.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(11.0))
                                .text_color(p.alias_label_tertiary)
                                .truncate()
                                .child(SharedString::from(job.output_tail.clone())),
                        )
                    }),
            );
        }
    }

    div()
        .flex()
        .flex_col()
        .size_full()
        .p(px(14.0))
        .child(header)
        .child(list)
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
    fn counts_active_background_jobs() {
        let state = JobsPanelState {
            jobs: vec![
                JobRecord {
                    id: "j1".into(),
                    command: "cargo test".into(),
                    cwd: None,
                    status: JobStatus::Running,
                    exit_code: None,
                    output_tail: String::new(),
                },
                JobRecord {
                    id: "j2".into(),
                    command: "cargo fmt".into(),
                    cwd: None,
                    status: JobStatus::Completed,
                    exit_code: Some(0),
                    output_tail: String::new(),
                },
            ],
            selected_job_id: None,
        };
        assert_eq!(state.active_count(), 1);
    }
}
