//! Native GPUI todo dock panel (`TodoPanel`/`TodoDock`).

use std::time::Duration;

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{
    self, Animation, AnimationExt, AnyElement, App, Context, Hsla, SharedString, Transformation,
    Window, div, px, radians,
};
use dsh_ui_prelude::{ActiveTheme, Catalog, icon, locale::ns, metrics::radius};

use super::skeleton_model::{
    StateDotState, TodoItem, TodoItemStatus, progress_label, status_dot_state,
};

fn status_key(status: TodoItemStatus) -> &'static str {
    match status {
        TodoItemStatus::Completed => "todo.status.completed",
        TodoItemStatus::InProgress => "todo.status.inProgress",
        TodoItemStatus::Pending => "todo.status.pending",
    }
}

/// Localized status announced beside one decorative marker.
pub fn status_label(status: TodoItemStatus, catalog: &Catalog) -> String {
    catalog.t(ns::CONVERSATION, status_key(status)).to_string()
}

fn progress_copy(todos: &[TodoItem], catalog: &Catalog) -> String {
    progress_label(
        todos,
        |done| {
            catalog
                .t_with(
                    ns::CONVERSATION,
                    "todo.progress.done",
                    &[("done", &done.to_string())],
                )
                .to_string()
        },
        |active| {
            catalog
                .t_with(
                    ns::CONVERSATION,
                    "todo.progress.active",
                    &[("active", &active.to_string())],
                )
                .to_string()
        },
        |pending| {
            catalog
                .t_with(
                    ns::CONVERSATION,
                    "todo.progress.pending",
                    &[("pending", &pending.to_string())],
                )
                .to_string()
        },
    )
}

fn state_dot(state: StateDotState, id: SharedString, cx: &App) -> AnyElement {
    let palette = cx.theme().palette;
    let color: Hsla = match state {
        StateDotState::Done => palette.alias_state_success_primary.into(),
        StateDotState::Warning => palette.alias_state_warn_primary.into(),
        StateDotState::Error => palette.alias_state_error_primary.into(),
        StateDotState::Idle => palette.alias_state_idle_primary.into(),
        StateDotState::Ongoing => palette.alias_label_tertiary.into(),
    };
    if state == StateDotState::Ongoing {
        return gpui::svg()
            .path(dsh_ui_prelude::icons::icon_asset_path(
                "loading-outline",
                dsh_ui_prelude::icons::IconWeight::Regular,
            ))
            .size(px(14.0))
            .text_color(color)
            .with_animation(
                id,
                Animation::new(Duration::from_millis(1500)).repeat(),
                |image, progress| {
                    image.with_transformation(Transformation::rotate(radians(
                        progress * std::f32::consts::TAU,
                    )))
                },
            )
            .into_any_element();
    }
    div()
        .flex_none()
        .size(px(10.0))
        .child(div().absolute().inset(px(2.0)).rounded_full().bg(color))
        .into_any_element()
}

/// Resident projected todo panel. Empty projections render nothing; the first
/// presentation is collapsed exactly like the React component.
pub struct TodoPanel {
    todos: Vec<TodoItem>,
    collapsed: bool,
}

impl TodoPanel {
    pub fn new(todos: Vec<TodoItem>) -> Self {
        Self {
            todos,
            collapsed: true,
        }
    }

    pub fn update_todos(&mut self, todos: Vec<TodoItem>, cx: &mut Context<Self>) {
        if self.todos != todos {
            self.todos = todos;
            cx.notify();
        }
    }

    pub fn collapsed(&self) -> bool {
        self.collapsed
    }
}

impl Render for TodoPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let palette = cx.theme().palette;
        let catalog = cx.global::<Catalog>();
        let title = catalog.t(ns::CONVERSATION, "todo.title");
        let progress = progress_copy(&self.todos, catalog);
        let collapsed = self.collapsed;
        let mut list = div()
            .id("todo-panel-list")
            .flex()
            .flex_col()
            .gap(px(8.0))
            .max_h(px(180.0))
            .overflow_y_scroll();
        for (index, item) in self.todos.iter().enumerate() {
            let status = item.status;
            let announced = status_label(status, catalog);
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .min_w_0()
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .text_color(palette.alias_label_secondary)
                    .child(
                        div()
                            .flex_none()
                            .size(px(16.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(state_dot(
                                status_dot_state(status),
                                SharedString::from(format!("todo-dot-{index}")),
                                cx,
                            ))
                            .child(div().hidden().child(announced)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(item.content.clone()),
                    ),
            );
        }

        div()
            .mx_auto()
            .w_full()
            .max_w(px(880.0))
            .overflow_hidden()
            .rounded(px(radius::LG))
            .bg(palette.specific_menu)
            .shadow(cx.theme().elevation_panel(palette.alias_border_l1))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .py(px(6.0))
                    .px(px(12.0))
                    .child(
                        div()
                            .id("todo-panel-header")
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .w_full()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.collapsed = !this.collapsed;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex_none()
                                    .size(px(16.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(palette.alias_label_tertiary)
                                    .child(icon("checklist-outline").size(16.0)),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(13.0))
                                    .line_height(px(24.0))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(palette.alias_label_primary)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(13.0))
                                    .line_height(px(20.0))
                                    .text_color(palette.alias_label_tertiary)
                                    .child(progress),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(palette.alias_label_tertiary)
                                    .child(
                                        icon(if collapsed {
                                            "chevron-up-outline"
                                        } else {
                                            "chevron-down-outline"
                                        })
                                        .size(16.0),
                                    ),
                            ),
                    )
                    .when(!collapsed, |body| body.child(list)),
            )
    }
}

/// Render nothing for an empty projection; the adapter uses this at the dock
/// seat because GPUI entities cannot conditionally vanish from inside Render.
pub fn todo_panel_present(todos: &[TodoItem]) -> bool {
    !todos.is_empty()
}

/// Input-dock projection adapter. `None` means the capability is absent or
/// retired and renders nothing; `Some` delegates the exact panel semantics.
pub struct TodoDock {
    todos: Option<Vec<TodoItem>>,
}

impl TodoDock {
    pub fn new(todos: Option<Vec<TodoItem>>) -> Self {
        Self { todos }
    }

    pub fn todos(&self) -> &[TodoItem] {
        self.todos.as_deref().unwrap_or(&[])
    }

    pub fn present(&self) -> bool {
        todo_panel_present(self.todos())
    }
}

/// Slot registration facts of `todoDockEntry`; actual registration belongs to
/// the slots integration lane.
pub const TODO_DOCK_REGISTRATION: (&str, &str, i32, &str) = (
    "conversation-todo-dock",
    "conversation.input.dock",
    0,
    "conversation",
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_projection_is_not_present() {
        assert!(!todo_panel_present(&[]));
        assert!(todo_panel_present(&[TodoItem {
            content: "x".into(),
            status: TodoItemStatus::Pending,
        }]));
    }

    #[test]
    fn dock_absent_or_empty_projection_is_not_present() {
        assert!(!TodoDock::new(None).present());
        assert!(!TodoDock::new(Some(Vec::new())).present());
        assert!(
            TodoDock::new(Some(vec![TodoItem {
                content: "work".into(),
                status: TodoItemStatus::Pending,
            }]))
            .present()
        );
    }
}
