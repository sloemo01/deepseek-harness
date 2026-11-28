//! Composer-adjacent active-plan dock model and native GPUI presentation.

use std::rc::Rc;

use dsh_ui_prelude::gpui::{self, AnyElement, App, Window, div, px};
use dsh_ui_prelude::{
    ActiveTheme, FluentBuilder, FocusRing, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, icon,
};

use super::locales::TimelineCopy;
use super::progress::{ProgressPrecision, format_progress, render_progress};
use super::store::{DetailStacks, TimelineTab, ViewState, ViewStatePatch};
use crate::units::u053b::{TaskStatus, TimelineView, Tree, measure_all};

/// Initiate removal of an imported draft tree. Async confirmation and failure state are
/// owned by the tree-transfer lane; this narrow facade only starts the operation.
pub type RemoveTreeAction = Rc<dyn Fn(String, &mut Window, &mut App)>;
pub type ToggleTreeAction = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone, Debug, PartialEq)]
pub struct TaskDockModel {
    pub tree_id: String,
    pub tree_title: String,
    pub progress: f64,
    pub status: TaskStatus,
    pub percent: String,
    pub segmented_parts: Option<crate::units::u053b::ProgressParts>,
    pub showing_tree: bool,
    pub draft: bool,
    pub removing: bool,
    pub remove_failed: bool,
}

/// Project the dock exactly as the React component does before rendering.
pub fn task_dock_model(
    view: Option<&TimelineView>,
    state: &ViewState,
    decimals: ProgressPrecision,
    segmented: bool,
    session_is_draft: bool,
    removing: bool,
    remove_failed: bool,
) -> Option<TaskDockModel> {
    let view = view?;
    let tree = view
        .trees
        .iter()
        .find(|tree| Some(&tree.id) == view.active_tree_id.as_ref())?;
    let measures = measure_all(&tree.tasks, segmented);
    let overall = measures.get(&None);
    let progress = overall.map(|measure| measure.progress).unwrap_or(0.0);
    let showing_tree = state.tree.clone().or_else(|| view.active_tree_id.clone())
        == Some(tree.id.clone())
        && state.tab == TimelineTab::Tasks
        && state.details.tasks.is_empty();
    Some(TaskDockModel {
        tree_id: tree.id.clone(),
        tree_title: tree.title.clone(),
        progress,
        status: overall
            .map(|measure| measure.status)
            .unwrap_or(TaskStatus::Pending),
        percent: format_progress(progress, decimals),
        segmented_parts: overall.and_then(|measure| measure.parts.clone()),
        showing_tree,
        draft: session_is_draft,
        removing,
        remove_failed,
    })
}

/// Store patch applied before the host toggles the sidebar. `showing_tree` is returned
/// separately because it is the exact argument of the injected `toggleSidebar` callback.
pub fn task_dock_toggle(tree: &Tree, state: &ViewState) -> (ViewStatePatch, bool) {
    let showing_tree = state.tree.as_deref() == Some(tree.id.as_str())
        && state.tab == TimelineTab::Tasks
        && state.details.tasks.is_empty();
    (
        ViewStatePatch {
            tree: Some(Some(tree.id.clone())),
            tab: Some(TimelineTab::Tasks),
            details: Some(DetailStacks {
                tasks: vec![],
                timeline: state.details.timeline.clone(),
            }),
            ..Default::default()
        },
        showing_tree,
    )
}

/// Keep the active plan visible beside the composer using the sidebar's shared view.
pub fn render_task_dock(
    model: &TaskDockModel,
    composer_column_width: f32,
    toggle: ToggleTreeAction,
    remove_tree: RemoveTreeAction,
    copy: TimelineCopy<'_>,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let max_width = dsh_ui_prelude::metrics::composer::card_max_width(composer_column_width) - 16.0;
    let tree_id = model.tree_id.clone();
    let remove_label = if model.remove_failed {
        copy.t("draftRemoveFailed")
    } else {
        copy.t("removeDraftTree")
    };
    let mut bar = div()
        .id("timeline-dock-bar")
        .relative()
        .flex()
        .items_center()
        .gap(px(10.0))
        .w_full()
        .max_w(px(max_width.max(0.0)))
        .h(px(36.0))
        .mx_auto()
        .py(px(4.0))
        .pl(px(12.0))
        .pr(px(5.0))
        .rounded(px(dsh_ui_prelude::metrics::radius::MD))
        .bg(p.alias_bg_layer_2)
        .border(px(0.5))
        .border_color(p.alias_border_l1)
        .cursor_pointer()
        .text_size(px(13.0))
        .line_height(px(20.0))
        .text_color(p.alias_label_primary)
        .on_click(move |_, window, cx| toggle(window, cx))
        .child(
            div()
                .flex_none()
                .min_w_0()
                .max_w(px(180.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(model.tree_title.clone()),
        )
        .child(render_progress(
            model.progress,
            model.status,
            model.segmented_parts.as_ref(),
            cx,
        ))
        .child(
            div()
                .flex_none()
                .text_color(p.alias_label_secondary)
                .child(format!("{}%", model.percent)),
        )
        .child(
            div()
                .id("timeline-dock-toggle")
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(28.0))
                .rounded_full()
                .text_color(p.alias_label_secondary)
                .focus_ring(cx)
                .child(icon("right-up-outline").size(16.0)),
        );
    if model.draft {
        let tree_id = tree_id.clone();
        bar = bar.child(
            div()
                .id(dsh_ui_prelude::gpui::SharedString::from(format!(
                    "timeline-dock-remove:{remove_label}"
                )))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(28.0))
                .rounded_full()
                .text_color(if model.remove_failed {
                    p.alias_state_error_primary
                } else {
                    p.alias_label_secondary
                })
                .when(!model.removing, |element| {
                    element.cursor_pointer().on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        remove_tree(tree_id.clone(), window, cx);
                    })
                })
                .opacity(if model.removing { 0.5 } else { 1.0 })
                .focus_ring(cx)
                .child(icon("close-outline").size(16.0)),
        );
    }
    div()
        .w_full()
        .px(px(dsh_ui_prelude::metrics::composer::SIDE_CLEARANCE + 8.0))
        .child(bar)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u053b::{TaskPatch, patch_tasks};

    fn tree() -> Tree {
        Tree {
            id: "tree".into(),
            title: "Plan".into(),
            description: String::new(),
            tasks: patch_tasks(
                &[],
                &[TaskPatch {
                    id: "task".into(),
                    title: Some("Task".into()),
                    status: Some(TaskStatus::Active),
                    ..Default::default()
                }],
                1.0,
                10,
                "test",
            )
            .unwrap(),
            created_at: 1.0,
            last_task_update: None,
        }
    }

    #[test]
    fn dock_model_uses_active_tree_measure_and_sidebar_state() {
        let tree = tree();
        let view = TimelineView {
            trees: vec![tree],
            annotations: vec![],
            active_tree_id: Some("tree".into()),
            reports: vec![],
            error: None,
        };
        let state = ViewState::default();
        let model = task_dock_model(Some(&view), &state, 2, true, true, false, false).unwrap();
        assert_eq!(model.tree_title, "Plan");
        assert_eq!(model.status, TaskStatus::Active);
        assert!(model.showing_tree);
        assert!(model.draft);
    }

    #[test]
    fn toggle_patch_clears_only_task_details() {
        let tree = tree();
        let mut state = ViewState::default();
        state
            .details
            .timeline
            .push(super::super::store::DetailStackEntry {
                target: super::super::navigation::DetailTarget::report("report"),
                scroll_top: 4.0,
            });
        let (patch, showing) = task_dock_toggle(&tree, &state);
        assert!(showing);
        assert_eq!(patch.tree, Some(Some("tree".into())));
        assert_eq!(patch.details.as_ref().unwrap().timeline.len(), 1);
    }
}
