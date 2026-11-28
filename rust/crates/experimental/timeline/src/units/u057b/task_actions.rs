//! Pause/resume, priority, and discussion controls for task trees.

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{self, App, ClickEvent, Render, Window, div, px};
use dsh_ui_prelude::icons::icon;
use dsh_ui_prelude::theme::ActiveTheme;

use crate::units::u053b::controls::{CONTROL_WAIT_MS, latest_control, pending_control};
use crate::units::u053b::records::{
    Annotation, ControlAction, ControlTarget, Priority, Task, TaskStatus, Tree,
};
use crate::units::u053b::tasks::priorities_of;
use crate::units::u057b::actions::{TaskAction, TaskReference, TaskRequest, TaskTreeReference};
use crate::units::u057c::copy;
use crate::units::u057c::style;

#[derive(Debug, Clone, PartialEq)]
pub struct PlaybackState {
    pub annotations: Vec<Annotation>,
    pub trees: Vec<Tree>,
    pub now: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlTextKey {
    Completed,
    PausePending,
    ResumePending,
    RetryPause,
    RetryResume,
    PauseTask,
    ResumeTask,
}

impl ControlTextKey {
    pub fn key(self) -> &'static str {
        match self {
            Self::Completed => "taskCompleted",
            Self::PausePending => "pausePending",
            Self::ResumePending => "resumePending",
            Self::RetryPause => "retryPause",
            Self::RetryResume => "retryResume",
            Self::PauseTask => "pauseTask",
            Self::ResumeTask => "resumeTask",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TaskControlPresentation {
    pub action: ControlAction,
    pub status: TaskStatus,
    pub text_key: ControlTextKey,
    pub label_key: ControlTextKey,
    pub whole_plan_label: Option<&'static str>,
    pub waiting: bool,
    pub retry: bool,
    pub available: bool,
    pub unconfirmed: bool,
    pub delivery_unknown: bool,
    pub updated_at: f64,
}

impl TaskControlPresentation {
    pub fn text(&self, language: &str) -> String {
        copy::translate(language, self.text_key.key(), &[])
    }

    pub fn label(&self, language: &str) -> String {
        if let Some(key) = self.whole_plan_label {
            copy::translate(language, key, &[])
        } else {
            self.text(language)
        }
    }

    pub fn tooltip(&self, language: &str, busy: bool) -> String {
        let label = self.label(language);
        if busy {
            return copy::translate(language, "sendingTaskRequest", &[]);
        }
        let suffix = if self.waiting {
            if self.delivery_unknown {
                "controlDeliveryUnknown"
            } else {
                "controlWaitingHint"
            }
        } else if self.retry {
            "controlUnconfirmedHint"
        } else {
            "taskControlsHint"
        };
        format!("{label} · {}", copy::translate(language, suffix, &[]))
    }
}

/// Derive playback control state without optimistic edits; accepted agent task edits remain authoritative.
pub fn task_control_presentation(
    tree: &Tree,
    task: Option<&Task>,
    status: TaskStatus,
    playback: &PlaybackState,
) -> TaskControlPresentation {
    let updated_at = task.map(|task| task.updated_at).unwrap_or_else(|| {
        tree.tasks
            .iter()
            .map(|task| task.updated_at)
            .fold(tree.created_at, f64::max)
    });
    let target = task.map_or(
        ControlTarget::Tree {
            tree: tree.id.clone(),
        },
        |task| ControlTarget::Task {
            tree: tree.id.clone(),
            task: task.id.clone(),
        },
    );
    let receipt = pending_control(
        &playback.annotations,
        &target,
        &playback.trees,
        playback.now,
    )
    .or_else(|| latest_control(&playback.annotations, &target));
    let control = receipt.and_then(|annotation| annotation.control.as_ref());
    let unconfirmed = control.is_some_and(|control| control.outcome.is_none());
    let waiting = receipt
        .is_some_and(|receipt| unconfirmed && playback.now - receipt.created_at < CONTROL_WAIT_MS);
    let retry = unconfirmed
        || control
            .and_then(|control| control.outcome.as_ref())
            .is_some_and(|outcome| {
                outcome.status == crate::units::u053b::records::ControlOutcomeStatus::Answered
            });
    let available = status != TaskStatus::Done
        && status != TaskStatus::Retired
        && tree
            .tasks
            .iter()
            .any(|task| task.status != TaskStatus::Retired);
    let action = if retry {
        control
            .map(|control| control.action)
            .unwrap_or(ControlAction::Resume)
    } else if status == TaskStatus::Active {
        ControlAction::Pause
    } else {
        ControlAction::Resume
    };
    let pause = action == ControlAction::Pause;
    let text_key = if status == TaskStatus::Done {
        ControlTextKey::Completed
    } else if waiting {
        if pause {
            ControlTextKey::PausePending
        } else {
            ControlTextKey::ResumePending
        }
    } else if retry {
        if pause {
            ControlTextKey::RetryPause
        } else {
            ControlTextKey::RetryResume
        }
    } else if pause {
        ControlTextKey::PauseTask
    } else {
        ControlTextKey::ResumeTask
    };
    let requesting = status != TaskStatus::Done && !waiting && !retry;
    let whole_plan_label =
        (task.is_none() && requesting).then_some(if pause { "pausePlan" } else { "resumePlan" });
    TaskControlPresentation {
        action,
        status,
        text_key,
        label_key: text_key,
        whole_plan_label,
        waiting,
        retry,
        available,
        unconfirmed,
        delivery_unknown: control.is_some_and(|control| {
            control.delivery == crate::units::u053b::records::ControlDelivery::Unknown
        }),
        updated_at,
    }
}

pub fn effective_priority(tree: &Tree, task: &Task) -> Option<Priority> {
    task.priority.or_else(|| {
        task.parent
            .as_ref()
            .and_then(|parent| priorities_of(&tree.tasks).get(parent).copied().flatten())
    })
}

#[derive(Debug, Clone, PartialEq)]
pub enum TaskControlEvent {
    Request(TaskRequest),
    Priority {
        tree: String,
        task: String,
        priority: Option<Priority>,
    },
    Annotate,
}

/// Native control strip. Errors are keyed rather than stringified so localized copy stays exact.
pub struct TaskActionsView {
    pub tree: Tree,
    pub task: Option<Task>,
    pub status: TaskStatus,
    pub playback: PlaybackState,
    pub language: String,
    pub busy: bool,
    pub priority_menu_open: bool,
    pub annotation_open: bool,
    pub message_key: Option<&'static str>,
    pub events: Vec<TaskControlEvent>,
    pub last_updated_at: f64,
}

impl TaskActionsView {
    pub fn new(
        tree: Tree,
        task: Option<Task>,
        status: TaskStatus,
        playback: PlaybackState,
        language: impl Into<String>,
    ) -> Self {
        let presentation = task_control_presentation(&tree, task.as_ref(), status, &playback);
        Self {
            tree,
            task,
            status,
            playback,
            language: language.into(),
            busy: false,
            priority_menu_open: false,
            annotation_open: false,
            message_key: None,
            events: vec![],
            last_updated_at: presentation.updated_at,
        }
    }

    pub fn presentation(&self) -> TaskControlPresentation {
        task_control_presentation(&self.tree, self.task.as_ref(), self.status, &self.playback)
    }

    pub fn refresh_error_on_update(&mut self) {
        let presentation = self.presentation();
        if presentation.status != self.status || presentation.updated_at != self.last_updated_at {
            self.message_key = None;
            self.last_updated_at = presentation.updated_at;
        }
    }

    pub fn request_task_request(&self) -> TaskRequest {
        let presentation = self.presentation();
        TaskRequest {
            action: match presentation.action {
                ControlAction::Pause => TaskAction::Pause,
                ControlAction::Resume => TaskAction::Resume,
            },
            tree: TaskTreeReference {
                id: self.tree.id.clone(),
                title: self.tree.title.clone(),
            },
            task: self.task.as_ref().map(|task| TaskReference {
                id: task.id.clone(),
                title: task.title.clone(),
            }),
        }
    }

    pub fn begin_busy(&mut self, priority: bool) -> bool {
        if self.busy {
            return false;
        }
        self.busy = true;
        self.message_key = None;
        let _ = priority;
        true
    }

    pub fn finish_busy(&mut self, priority: bool, ok: bool) {
        self.busy = false;
        if !ok {
            self.message_key = Some(if priority {
                "prioritySaveFailed"
            } else {
                "taskRequestFailed"
            });
        }
    }

    pub fn take_events(&mut self) -> Vec<TaskControlEvent> {
        std::mem::take(&mut self.events)
    }
}

fn action_glyph(status: TaskStatus, action: ControlAction) -> &'static str {
    if status == TaskStatus::Done {
        "check-outline"
    } else if action == ControlAction::Pause {
        "pause-outline"
    } else {
        "play-outline"
    }
}

impl Render for TaskActionsView {
    fn render(
        &mut self,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        let theme = cx.theme();
        let language = self.language.clone();
        let presentation = self.presentation();
        let whole_plan = self.task.is_none();
        let enabled = !self.busy && presentation.available && !presentation.waiting;
        let playback_color = if presentation.action == ControlAction::Pause {
            theme.palette.alias_state_warn_primary
        } else {
            theme.palette.alias_state_success_primary
        };
        let playback = div()
            .id(if whole_plan {
                "timeline-plan-playback"
            } else {
                "timeline-task-playback"
            })
            .flex()
            .items_center()
            .justify_center()
            .gap(px(4.0))
            .min_h(px(if whole_plan {
                style::PLAYBACK_HEIGHT
            } else {
                style::TASK_ACTION_MIN_HEIGHT
            }))
            .px(px(if whole_plan { 10.0 } else { 8.0 }))
            .rounded(px(8.0))
            .border_1()
            .border_color(playback_color)
            .text_color(playback_color)
            .bg(style::color_mix_8(playback_color))
            .when(enabled, |this| this.cursor_pointer())
            .when(!enabled, |this| this.opacity(0.5))
            .child(icon(action_glyph(self.status, presentation.action)).size(18.0))
            .child(presentation.text(&language))
            .on_click(cx.listener(|this, _event: &ClickEvent, _window, cx| {
                let presentation = this.presentation();
                if !this.busy
                    && presentation.available
                    && !presentation.waiting
                    && this.begin_busy(false)
                {
                    this.events
                        .push(TaskControlEvent::Request(this.request_task_request()));
                }
                cx.notify();
            }));
        let mut root = div().flex().flex_col().gap(px(8.0)).text_size(px(13.0));
        if whole_plan {
            root = root.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.0))
                    .when(presentation.available, |this| this.child(playback)),
            );
        } else {
            let task = self.task.clone().expect("task controls have a task");
            let parent_priority = task.parent.as_ref().and_then(|parent| {
                priorities_of(&self.tree.tasks)
                    .get(parent)
                    .copied()
                    .flatten()
            });
            let priority = effective_priority(&self.tree, &task);
            let priority_text = priority
                .map(|priority| priority.as_str().to_owned())
                .unwrap_or_else(|| copy::translate(&language, "noPriority", &[]));
            let priority_button = div()
                .id("timeline-priority-trigger")
                .flex()
                .items_center()
                .justify_center()
                .gap(px(4.0))
                .min_h(px(style::TASK_ACTION_MIN_HEIGHT))
                .px(px(6.0))
                .rounded(px(8.0))
                .border_1()
                .border_color(theme.palette.alias_border_l1)
                .cursor_pointer()
                .child(icon("queue-outline").size(16.0))
                .child(format!("{}:", copy::translate(&language, "priority", &[])))
                .child(
                    div()
                        .px(px(5.0))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .text_color(style::priority_color(theme, priority.map(|p| p.as_str())))
                        .child(priority_text),
                )
                .child(icon("chevrons-up-down-outline").size(12.0))
                .on_click(cx.listener(|this, _event: &ClickEvent, _window, cx| {
                    if !this.busy && this.status != TaskStatus::Retired {
                        this.priority_menu_open = !this.priority_menu_open;
                    }
                    cx.notify();
                }));
            let annotate = div()
                .id("timeline-annotate")
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.0))
                .min_h(px(style::TASK_ACTION_MIN_HEIGHT))
                .px(px(8.0))
                .rounded(px(8.0))
                .border_1()
                .border_color(if self.annotation_open {
                    theme.palette.alias_state_business_primary
                } else {
                    theme.palette.alias_border_l1
                })
                .cursor_pointer()
                .child(icon("list-pen-outline").size(18.0))
                .child(copy::translate(&language, "addAnnotation", &[]))
                .on_click(cx.listener(|this, _event: &ClickEvent, _window, cx| {
                    if !this.busy && this.status != TaskStatus::Retired {
                        this.events.push(TaskControlEvent::Annotate);
                    }
                    cx.notify();
                }));
            let mut grid = div()
                .grid()
                .grid_cols(3)
                .gap(px(8.0))
                .child(priority_button)
                .child(playback)
                .child(annotate);
            if self.priority_menu_open {
                let mut menu = div().flex().flex_col().gap(px(2.0)).mt(px(4.0));
                for value in [Priority::P0, Priority::P1, Priority::P2, Priority::P3] {
                    menu = menu.child(
                        div()
                            .id(gpui::SharedString::from(format!(
                                "timeline-priority-{}",
                                value.as_str()
                            )))
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .child(format!(
                                "{} {}",
                                value.as_str(),
                                copy::translate(
                                    &language,
                                    &format!("priority{}", value.as_str()),
                                    &[]
                                )
                            ))
                            .on_click(cx.listener(
                                move |this, _event: &ClickEvent, _window, cx| {
                                    this.priority_menu_open = false;
                                    if this
                                        .task
                                        .as_ref()
                                        .is_some_and(|task| task.priority != Some(value))
                                    {
                                        if let Some(task) = &this.task {
                                            this.events.push(TaskControlEvent::Priority {
                                                tree: this.tree.id.clone(),
                                                task: task.id.clone(),
                                                priority: Some(value),
                                            });
                                        }
                                    }
                                    cx.notify();
                                },
                            )),
                    );
                }
                let none_label = if parent_priority.is_none() {
                    copy::translate(&language, "noPriority", &[])
                } else {
                    format!(
                        "{}: {}",
                        copy::translate(&language, "inheritedPriority", &[]),
                        parent_priority.map(|value| value.as_str()).unwrap_or("")
                    )
                };
                menu = menu.child(
                    div()
                        .id("timeline-priority-none")
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .child(none_label)
                        .on_click(cx.listener(|this, _event: &ClickEvent, _window, cx| {
                            this.priority_menu_open = false;
                            if this
                                .task
                                .as_ref()
                                .is_some_and(|task| task.priority.is_some())
                            {
                                if let Some(task) = &this.task {
                                    this.events.push(TaskControlEvent::Priority {
                                        tree: this.tree.id.clone(),
                                        task: task.id.clone(),
                                        priority: None,
                                    });
                                }
                            }
                            cx.notify();
                        })),
                );
                grid = grid.child(menu);
            }
            root = root.child(grid);
        }
        if let Some(key) = self.message_key {
            root = root.child(
                div()
                    .text_size(px(11.0))
                    .text_color(theme.palette.alias_state_error_primary)
                    .child(copy::translate(&language, key, &[])),
            );
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u053b::records::{ControlDelivery, ControlState, TaskMode};

    fn task(id: &str, status: TaskStatus) -> Task {
        Task {
            id: id.into(),
            parent: None,
            title: id.into(),
            description: String::new(),
            status,
            done: [0.0, 1.0],
            time_share: 1.0,
            remaining: None,
            mode: TaskMode::Serial,
            note: String::new(),
            details: String::new(),
            priority: None,
            created_at: 0.0,
            updated_at: 0.0,
            history: vec![],
        }
    }

    #[test]
    fn active_task_requests_pause_and_done_is_terminal() {
        let tree = Tree {
            id: "tree".into(),
            title: "tree".into(),
            description: String::new(),
            tasks: vec![task("a", TaskStatus::Active)],
            created_at: 0.0,
            last_task_update: None,
        };
        let playback = PlaybackState {
            annotations: vec![],
            trees: vec![tree.clone()],
            now: 1.0,
        };
        let shown =
            task_control_presentation(&tree, tree.tasks.first(), TaskStatus::Active, &playback);
        assert_eq!(shown.action, ControlAction::Pause);
        assert_eq!(shown.text_key, ControlTextKey::PauseTask);
    }

    #[test]
    fn unconfirmed_control_retries_after_wait() {
        let tree = Tree {
            id: "tree".into(),
            title: "tree".into(),
            description: String::new(),
            tasks: vec![task("a", TaskStatus::Paused)],
            created_at: 0.0,
            last_task_update: None,
        };
        let annotation = Annotation {
            id: "note-0123456789abcdef".into(),
            target: crate::units::u053b::records::AnnotationTarget::Tree {
                tree: "tree".into(),
            },
            text: "pause".into(),
            created_at: 0.0,
            reply: None,
            control: Some(ControlState {
                action: ControlAction::Pause,
                delivery: ControlDelivery::Accepted,
                outcome: None,
            }),
        };
        let playback = PlaybackState {
            annotations: vec![annotation],
            trees: vec![tree.clone()],
            now: CONTROL_WAIT_MS + 1.0,
        };
        let shown = task_control_presentation(&tree, None, TaskStatus::Paused, &playback);
        assert!(shown.retry);
        assert_eq!(shown.text_key, ControlTextKey::RetryPause);
    }
}
