//! Expandable task hierarchy, tree navigation, overview statistics, and transfer chrome.

use std::collections::HashSet;

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{self, App, ClickEvent, Render, Window, div, px};
use dsh_ui_prelude::icons::icon;
use dsh_ui_prelude::theme::ActiveTheme;

use crate::units::u053b::periods::format_duration;
use crate::units::u053b::policy::MINUTE_MS;
use crate::units::u053b::records::{Priority, Task, TaskStatus, TimelineView, Tree};
use crate::units::u053b::tasks::{Measure, measure_all, priorities_of};
use crate::units::u057b::actions::{TaskAction, TaskReference, TaskRequest, TaskTreeReference};
use crate::units::u057b::progress::{format_progress, progress_bar};
use crate::units::u057b::store::{TimelineTab, ViewState};
use crate::units::u057b::task_actions::{PlaybackState, task_control_presentation};
use crate::units::u057c::copy;
use crate::units::u057c::style;

/// Whole minutes in the units of formatDuration; less than one minute reads `<1m`.
pub fn format_minutes(minutes: u64, language: &str) -> String {
    if minutes < 1 {
        "<1m".into()
    } else if minutes < 60 {
        format!("{minutes}m")
    } else {
        let _ = language;
        format_duration(minutes as f64 * MINUTE_MS)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TaskTreeDerived {
    pub selected: Option<usize>,
    pub missing: bool,
    pub single: bool,
    pub previous: Option<usize>,
    pub next: Option<usize>,
    pub parents: HashSet<String>,
    pub leaves: Vec<String>,
    pub done_leaves: usize,
    pub elapsed_ms: f64,
    pub remaining_ms: Option<f64>,
    pub working: bool,
}

pub fn selected_tree<'a>(view: &'a TimelineView, state: &ViewState) -> Option<&'a Tree> {
    view.trees
        .iter()
        .find(|item| Some(&item.id) == state.tree.as_ref().or(view.active_tree_id.as_ref()))
}

pub fn derive_task_tree(
    view: &TimelineView,
    state: &ViewState,
    now: f64,
    running: bool,
    segmented: bool,
) -> TaskTreeDerived {
    let tree = selected_tree(view, state);
    let missing = state.tree.is_some() && tree.is_none();
    let tree_index = tree.and_then(|tree| view.trees.iter().position(|item| item.id == tree.id));
    let single = view.trees.len() == 1 && tree.is_some();
    let mut parents = HashSet::new();
    if let Some(tree) = tree {
        for task in tree
            .tasks
            .iter()
            .filter(|task| task.status != TaskStatus::Retired)
        {
            if let Some(parent) = &task.parent {
                parents.insert(parent.clone());
            }
        }
    }
    let leaves = tree
        .map(|tree| {
            tree.tasks
                .iter()
                .filter(|task| task.status != TaskStatus::Retired && !parents.contains(&task.id))
                .map(|task| task.id.clone())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let measures = measure_all(
        tree.map(|tree| tree.tasks.as_slice()).unwrap_or(&[]),
        segmented,
    );
    let overall = measures.get(&None);
    let working = overall.is_some_and(|measure| measure.status == TaskStatus::Active) && running;
    let observed_at = if !working {
        tree.map(|tree| {
            tree.tasks
                .iter()
                .map(|task| task.updated_at)
                .fold(tree.created_at, f64::max)
        })
        .unwrap_or(now)
    } else {
        now
    };
    let elapsed = tree
        .map(|tree| (observed_at - tree.created_at).max(0.0))
        .unwrap_or(0.0);
    let remaining = overall.and_then(|overall| {
        (overall.progress > 0.0).then_some(elapsed * (1.0 - overall.progress) / overall.progress)
    });
    TaskTreeDerived {
        selected: tree_index,
        missing,
        single,
        previous: tree_index.and_then(|index| index.checked_sub(1)),
        next: tree_index.and_then(|index| (index + 1 < view.trees.len()).then_some(index + 1)),
        parents,
        done_leaves: tree
            .map(|tree| {
                tree.tasks
                    .iter()
                    .filter(|task| {
                        task.status == TaskStatus::Done
                            && leaves.iter().any(|leaf| leaf == &task.id)
                    })
                    .count()
            })
            .unwrap_or(0),
        leaves,
        elapsed_ms: elapsed,
        remaining_ms: remaining,
        working,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TaskRowModel {
    pub task_id: String,
    pub parent: Option<String>,
    pub depth: usize,
    pub title: String,
    pub note: String,
    pub status: TaskStatus,
    pub priority: Option<Priority>,
    pub progress: f64,
    pub measure: Measure,
    pub nested: bool,
    pub expanded: bool,
}

/// Flatten visible hierarchy in source order while preserving collapsed branches.
pub fn task_rows(tree: &Tree, state: &ViewState, segmented: bool) -> Vec<TaskRowModel> {
    let measures = measure_all(&tree.tasks, segmented);
    let priorities = priorities_of(&tree.tasks);
    let parents: HashSet<String> = tree
        .tasks
        .iter()
        .filter(|task| task.status != TaskStatus::Retired)
        .filter_map(|task| task.parent.clone())
        .collect();
    let collapsed = state.collapsed.get(&tree.id);
    let mut rows = Vec::new();
    fn visit(
        tree: &Tree,
        parent: Option<&str>,
        depth: usize,
        parents: &HashSet<String>,
        collapsed: Option<&Vec<String>>,
        measures: &std::collections::HashMap<Option<String>, Measure>,
        priorities: &std::collections::HashMap<String, Option<Priority>>,
        rows: &mut Vec<TaskRowModel>,
    ) {
        for item in tree
            .tasks
            .iter()
            .filter(|item| item.parent.as_deref() == parent && item.status != TaskStatus::Retired)
        {
            let Some(measure) = measures.get(&Some(item.id.clone())) else {
                continue;
            };
            let nested = parents.contains(&item.id);
            let expanded = !collapsed.is_some_and(|ids| ids.contains(&item.id));
            rows.push(TaskRowModel {
                task_id: item.id.clone(),
                parent: item.parent.clone(),
                depth,
                title: item.title.clone(),
                note: item.note.clone(),
                status: measure.status,
                priority: priorities.get(&item.id).copied().flatten(),
                progress: measure.progress,
                measure: measure.clone(),
                nested,
                expanded,
            });
            if nested && expanded {
                visit(
                    tree,
                    Some(&item.id),
                    depth + 1,
                    parents,
                    collapsed,
                    measures,
                    priorities,
                    rows,
                );
            }
        }
    }
    visit(
        tree,
        None,
        0,
        &parents,
        collapsed,
        &measures,
        &priorities,
        &mut rows,
    );
    rows
}

#[derive(Debug, Clone, PartialEq)]
pub enum TaskTreeEvent {
    SelectTree(String),
    Toggle { tree: String, task: String },
    OpenTask { tree: String, task: String },
    Request(TaskRequest),
    ExpandAll(String),
    CollapseAll(String),
    Import,
    Export(String),
    Remove(String),
    OpenActiveTree,
}

/// Native task tree page. Menu/modal host integration consumes the public event queue.
pub struct TaskTreeView {
    pub session_id: String,
    pub view: TimelineView,
    pub state: ViewState,
    pub now: f64,
    pub decimals: u32,
    pub segmented: bool,
    pub playback: PlaybackState,
    pub running: bool,
    pub language: String,
    pub menu_open: bool,
    pub picker_open: bool,
    pub transfer_open: Option<crate::units::u057b::tree_transfer::TreeTransferMode>,
    pub message: Option<String>,
    pub events: Vec<TaskTreeEvent>,
}

impl TaskTreeView {
    pub fn new(
        session_id: impl Into<String>,
        view: TimelineView,
        playback: PlaybackState,
        language: impl Into<String>,
    ) -> Self {
        Self {
            session_id: session_id.into(),
            view,
            state: ViewState::default(),
            now: 0.0,
            decimals: 2,
            segmented: true,
            playback,
            running: false,
            language: language.into(),
            menu_open: false,
            picker_open: false,
            transfer_open: None,
            message: None,
            events: vec![],
        }
    }

    pub fn tree(&self) -> Option<&Tree> {
        selected_tree(&self.view, &self.state)
    }

    pub fn derived(&self) -> TaskTreeDerived {
        derive_task_tree(
            &self.view,
            &self.state,
            self.now,
            self.running,
            self.segmented,
        )
    }

    pub fn rows(&self) -> Vec<TaskRowModel> {
        self.tree()
            .map(|tree| task_rows(tree, &self.state, self.segmented))
            .unwrap_or_default()
    }

    pub fn remaining_text(&self) -> String {
        match self.derived().remaining_ms {
            None => copy::translate(&self.language, "unknown", &[]),
            Some(ms) => format!(
                "≈{}",
                format_minutes((ms / MINUTE_MS).round().max(1.0) as u64, &self.language)
            ),
        }
    }

    /// Apply the local viewing part of an event. Export/import/remove effects are still
    /// consumed by the host action seam; hierarchy disclosure and selection are owned here.
    pub fn apply_event(&mut self, event: &TaskTreeEvent) {
        match event {
            TaskTreeEvent::SelectTree(tree) => {
                self.state.tree = Some(tree.clone());
                self.menu_open = false;
            }
            TaskTreeEvent::Toggle { tree, task } => self.state.toggle(tree, task),
            TaskTreeEvent::OpenTask { .. } => {}
            TaskTreeEvent::ExpandAll(tree_id) => {
                if let Some(tree) = self.view.trees.iter().find(|tree| tree.id == *tree_id) {
                    self.state.expand_all(tree);
                }
                self.menu_open = false;
            }
            TaskTreeEvent::CollapseAll(tree_id) => {
                if let Some(tree) = self.view.trees.iter().find(|tree| tree.id == *tree_id) {
                    let parents: HashSet<String> = tree
                        .tasks
                        .iter()
                        .filter(|task| task.status != TaskStatus::Retired)
                        .filter_map(|task| task.parent.clone())
                        .collect();
                    self.state.collapse_all(
                        tree,
                        tree.tasks
                            .iter()
                            .filter(|task| parents.contains(&task.id))
                            .map(|task| task.id.clone()),
                    );
                }
                self.menu_open = false;
            }
            TaskTreeEvent::Import => {
                self.transfer_open =
                    Some(crate::units::u057b::tree_transfer::TreeTransferMode::Import);
                self.menu_open = false;
            }
            TaskTreeEvent::Remove(_) => {
                self.transfer_open =
                    Some(crate::units::u057b::tree_transfer::TreeTransferMode::Remove);
                self.menu_open = false;
            }
            TaskTreeEvent::OpenActiveTree => {
                self.state.tree = None;
            }
            TaskTreeEvent::Request(_) | TaskTreeEvent::Export(_) => {}
        }
    }

    fn emit(&mut self, event: TaskTreeEvent) {
        self.apply_event(&event);
        self.events.push(event);
    }

    pub fn imported(&mut self, tree: String, warning: bool) {
        self.state.tree = Some(tree);
        self.state.tab = TimelineTab::Tasks;
        self.state.details.tasks.clear();
        self.message = warning.then(|| copy::translate(&self.language, "treeNotifyUnknown", &[]));
    }

    pub fn removed(&mut self, warning: bool) {
        self.message = warning.then(|| copy::translate(&self.language, "treeNotifyUnknown", &[]));
    }

    pub fn take_events(&mut self) -> Vec<TaskTreeEvent> {
        std::mem::take(&mut self.events)
    }
}

fn status_tone(theme: &dsh_ui_prelude::theme::Theme, status: TaskStatus) -> gpui::Rgba {
    style::status_color(theme, status.as_str())
}

fn task_row(
    row: &TaskRowModel,
    tree_id: &str,
    decimals: u32,
    language: &str,
    cx: &mut gpui::Context<TaskTreeView>,
) -> gpui::Div {
    let theme = cx.theme();
    let status = row.status;
    let tree = tree_id.to_owned();
    let task = row.task_id.clone();
    let row_nested = row.nested;
    let row_task_id = row.task_id.clone();
    let mut content = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .min_h(px(style::TASK_ROW_MIN_HEIGHT))
        .rounded(px(8.0))
        .p(px(4.0))
        .ml(px(row.depth as f32 * 23.0))
        .child(
            div()
                .id(gpui::SharedString::from(format!(
                    "timeline-task-disclosure-{}",
                    row.task_id
                )))
                .flex()
                .items_center()
                .justify_center()
                .w(px(20.0))
                .h(px(28.0))
                .text_color(if row.nested {
                    theme.palette.alias_label_secondary
                } else {
                    status_tone(theme, status)
                })
                .cursor_pointer()
                .child(if row.nested {
                    icon(if row.expanded {
                        "chevron-down-outline"
                    } else {
                        "chevron-right-outline"
                    })
                    .size(14.0)
                } else if status == TaskStatus::Done {
                    icon("check-outline").size(14.0)
                } else {
                    icon("tree-corner").size(8.0)
                })
                .on_click(cx.listener(move |this, _event: &ClickEvent, _window, cx| {
                    if row_nested {
                        this.state.toggle(&tree, &row_task_id);
                        this.emit(TaskTreeEvent::Toggle {
                            tree: tree.clone(),
                            task: row_task_id.clone(),
                        });
                    }
                    cx.notify();
                })),
        );
    let title_tree = tree_id.to_owned();
    let title_task = row.task_id.clone();
    content = content.child(
        div()
            .id(gpui::SharedString::from(format!(
                "timeline-task-title-{}",
                row.task_id
            )))
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .py(px(4.0))
            .cursor_pointer()
            .child(
                div()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(row.title.clone()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .mt(px(4.0))
                    .text_size(px(10.0))
                    .text_color(theme.palette.alias_label_secondary)
                    .child(
                        div()
                            .px(px(6.0))
                            .rounded(px(4.0))
                            .text_color(status_tone(theme, status))
                            .bg(style::color_mix_8(match status {
                                TaskStatus::Done => theme.palette.alias_state_success_primary,
                                TaskStatus::Active => theme.palette.alias_state_business_primary,
                                TaskStatus::Blocked => theme.palette.alias_state_warn_primary,
                                _ => theme.palette.alias_label_secondary,
                            }))
                            .child(copy::translate(language, status.as_str(), &[])),
                    )
                    .when_some(row.priority, |this, priority| {
                        this.child(
                            div()
                                .px(px(5.0))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .text_color(style::priority_color(theme, Some(priority.as_str())))
                                .child(priority.as_str()),
                        )
                    })
                    .child(row.note.clone()),
            )
            .on_click(cx.listener(move |this, _event: &ClickEvent, _window, cx| {
                this.emit(TaskTreeEvent::OpenTask {
                    tree: title_tree.clone(),
                    task: title_task.clone(),
                });
                cx.notify();
            })),
    );
    content = content.child(div().w(px(style::TASK_PROGRESS_WIDTH)).flex_none().child(
        progress_bar(row.progress, status, row.measure.parts.as_ref(), true, cx),
    ));
    content.child(
        div()
            .w(px(64.0))
            .text_right()
            .text_size(px(10.0))
            .text_color(theme.palette.alias_label_secondary)
            .child(format!("{}%", format_progress(row.progress, decimals))),
    )
}

impl Render for TaskTreeView {
    fn render(
        &mut self,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        let theme = cx.theme();
        let language = self.language.clone();
        let derived = self.derived();
        let tree = self.tree().cloned();
        let mut root = div()
            .flex()
            .flex_col()
            .text_size(px(style::CONTENT_FONT_SIZE))
            .text_color(theme.palette.alias_label_primary);

        let mut nav = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .min_h(px(44.0))
            .mb(px(16.0));
        if !self.view.trees.is_empty() && !derived.missing {
            if !derived.single {
                let previous = derived
                    .previous
                    .and_then(|index| self.view.trees.get(index))
                    .map(|tree| tree.id.clone());
                nav = nav.child(
                    div()
                        .id("timeline-previous-tree")
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(style::ICON_BUTTON))
                        .rounded(px(8.0))
                        .cursor_pointer()
                        .when(previous.is_none(), |this| this.opacity(0.5))
                        .child(icon("chevron-left-outline").size(18.0))
                        .on_click(cx.listener(move |this, _event: &ClickEvent, _window, cx| {
                            if let Some(id) = &previous {
                                this.state.tree = Some(id.clone());
                                this.emit(TaskTreeEvent::SelectTree(id.clone()));
                            }
                            cx.notify();
                        })),
                );
            }
            let selected_title = tree
                .as_ref()
                .map(|tree| tree.title.clone())
                .unwrap_or_default();
            let mut label = div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .items_center()
                .child(
                    div()
                        .id("timeline-tree-picker")
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(8.0))
                        .cursor_pointer()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(selected_title)
                        .on_click(cx.listener(|this, _event: &ClickEvent, _window, cx| {
                            this.picker_open = !this.picker_open;
                            cx.notify();
                        })),
                );
            if !derived.single {
                label = label.child(
                    div()
                        .text_size(px(10.0))
                        .text_color(theme.palette.alias_label_secondary)
                        .child(format!(
                            "{} / {}",
                            derived.selected.map_or(0, |i| i + 1),
                            self.view.trees.len()
                        )),
                );
            }
            nav = nav.child(label);
            if !derived.single {
                let next = derived
                    .next
                    .and_then(|index| self.view.trees.get(index))
                    .map(|tree| tree.id.clone());
                nav = nav.child(
                    div()
                        .id("timeline-next-tree")
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(style::ICON_BUTTON))
                        .rounded(px(8.0))
                        .cursor_pointer()
                        .when(next.is_none(), |this| this.opacity(0.5))
                        .child(icon("chevron-right-outline").size(18.0))
                        .on_click(cx.listener(move |this, _event: &ClickEvent, _window, cx| {
                            if let Some(id) = &next {
                                this.state.tree = Some(id.clone());
                                this.emit(TaskTreeEvent::SelectTree(id.clone()));
                            }
                            cx.notify();
                        })),
                );
            }
        }
        nav = nav.child(
            div()
                .id("timeline-tree-actions")
                .flex()
                .items_center()
                .justify_center()
                .size(px(style::ICON_BUTTON))
                .rounded(px(8.0))
                .cursor_pointer()
                .child(icon("ellipsis-outline").size(18.0))
                .on_click(cx.listener(|this, _event: &ClickEvent, _window, cx| {
                    this.menu_open = !this.menu_open;
                    cx.notify();
                })),
        );
        root = root.child(nav);
        if self.picker_open {
            let mut picker = div().flex().flex_col().gap(px(2.0)).mb(px(8.0));
            for item in &self.view.trees {
                let id = item.id.clone();
                picker = picker.child(
                    div()
                        .id(gpui::SharedString::from(format!(
                            "timeline-tree-option-{}",
                            item.id
                        )))
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .child(item.title.clone())
                        .on_click(cx.listener(move |this, _event: &ClickEvent, _window, cx| {
                            this.state.tree = Some(id.clone());
                            this.picker_open = false;
                            this.emit(TaskTreeEvent::SelectTree(id.clone()));
                            cx.notify();
                        })),
                );
            }
            root = root.child(picker);
        }
        if self.menu_open {
            let selected_id = tree.as_ref().map(|tree| tree.id.clone());
            let mut menu = div().flex().flex_col().gap(px(2.0)).mb(px(8.0));
            if tree.as_ref().is_some_and(|tree| {
                tree.tasks.iter().any(|task| {
                    task.status != TaskStatus::Retired
                        && task.parent.as_ref().is_some_and(|parent| {
                            tree.tasks.iter().any(|candidate| candidate.id == *parent)
                        })
                })
            }) {
                for (id, key) in [("expand", "expandAll"), ("collapse", "collapseAll")] {
                    let selected = selected_id.clone().unwrap_or_default();
                    menu = menu.child(
                        div()
                            .id(gpui::SharedString::from(format!("timeline-tree-menu-{id}")))
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .child(copy::translate(&language, key, &[]))
                            .on_click(cx.listener(
                                move |this, _event: &ClickEvent, _window, cx| {
                                    this.menu_open = false;
                                    this.events.push(if id == "expand" {
                                        TaskTreeEvent::ExpandAll(selected.clone())
                                    } else {
                                        TaskTreeEvent::CollapseAll(selected.clone())
                                    });
                                    cx.notify();
                                },
                            )),
                    );
                }
            }
            for (id, key) in [
                ("import", "importTree"),
                ("export", "exportTree"),
                ("remove", "deleteTree"),
            ] {
                if tree.is_none() && id != "import" {
                    continue;
                }
                let selected = selected_id.clone().unwrap_or_default();
                menu = menu.child(
                    div()
                        .id(gpui::SharedString::from(format!("timeline-tree-menu-{id}")))
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .text_color(if id == "remove" {
                            theme.palette.alias_state_error_primary
                        } else {
                            theme.palette.alias_label_primary
                        })
                        .when(self.running && id != "export", |this| this.opacity(0.5))
                        .child(copy::translate(&language, key, &[]))
                        .on_click(cx.listener(move |this, _event: &ClickEvent, _window, cx| {
                            this.menu_open = false;
                            match id {
                                "import" if !this.running => this.emit(TaskTreeEvent::Import),
                                "export" => this.emit(TaskTreeEvent::Export(selected.clone())),
                                "remove" if !this.running => {
                                    this.emit(TaskTreeEvent::Remove(selected.clone()))
                                }
                                _ => {}
                            }
                            cx.notify();
                        })),
                );
            }
            root = root.child(menu);
        }
        if let Some(message) = &self.message {
            root = root.child(
                div()
                    .p(px(10.0))
                    .mb(px(8.0))
                    .rounded(px(8.0))
                    .text_color(theme.palette.alias_state_error_primary)
                    .child(message.clone()),
            );
        }
        let Some(tree) = tree else {
            let mut empty = div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.0))
                .px(px(style::EMPTY_PADDING_X))
                .py(px(style::EMPTY_PADDING_Y))
                .border_1()
                .border_color(theme.palette.alias_border_l1)
                .rounded(px(8.0))
                .text_color(theme.palette.alias_label_secondary);
            if derived.missing {
                empty = empty.child(copy::translate(&language, "treeUnavailable", &[]));
                if self.view.active_tree_id.is_some() {
                    empty = empty.child(
                        div()
                            .id("timeline-open-active")
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(theme.palette.alias_border_l1)
                            .cursor_pointer()
                            .child(copy::translate(&language, "openActiveTree", &[]))
                            .on_click(cx.listener(|this, _event: &ClickEvent, _window, cx| {
                                this.state.tree = None;
                                this.emit(TaskTreeEvent::OpenActiveTree);
                                cx.notify();
                            })),
                    );
                }
            } else {
                empty = empty
                    .child(copy::translate(&language, "emptyTasks", &[]))
                    .child(div().text_size(px(11.0)).child(copy::translate(
                        &language,
                        "planHint",
                        &[],
                    )))
                    .child(
                        div()
                            .id("timeline-empty-import")
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(theme.palette.alias_border_l1)
                            .cursor_pointer()
                            .when(self.running, |this| this.opacity(0.5))
                            .child(copy::translate(&language, "importTree", &[]))
                            .on_click(cx.listener(|this, _event: &ClickEvent, _window, cx| {
                                if !this.running {
                                    this.emit(TaskTreeEvent::Import);
                                }
                                cx.notify();
                            })),
                    );
            }
            return root.child(empty);
        };

        let measures = measure_all(&tree.tasks, self.segmented);
        let overall = measures.get(&None);
        let overall_status = overall
            .map(|measure| measure.status)
            .unwrap_or(TaskStatus::Pending);
        let progress = overall.map(|measure| measure.progress).unwrap_or(0.0);
        let status_color = status_tone(theme, overall_status);
        let remaining_text = self.remaining_text();
        let presentation = task_control_presentation(&tree, None, overall_status, &self.playback);
        let playback_label = presentation.label(&language);
        let action = presentation.action;
        let tree_ref = tree.clone();
        let playback_button = div()
            .id("timeline-plan-playback")
            .flex()
            .items_center()
            .gap(px(4.0))
            .h(px(style::PLAYBACK_HEIGHT))
            .px(px(8.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(
                if action == crate::units::u053b::records::ControlAction::Pause {
                    theme.palette.alias_state_warn_primary
                } else {
                    theme.palette.alias_state_success_primary
                },
            )
            .cursor_pointer()
            .child(
                icon(
                    if action == crate::units::u053b::records::ControlAction::Pause {
                        "pause-outline"
                    } else {
                        "play-outline"
                    },
                )
                .size(18.0),
            )
            .child(playback_label)
            .on_click(cx.listener(move |this, _event: &ClickEvent, _window, cx| {
                this.emit(TaskTreeEvent::Request(TaskRequest {
                    action: if action == crate::units::u053b::records::ControlAction::Pause {
                        TaskAction::Pause
                    } else {
                        TaskAction::Resume
                    },
                    tree: TaskTreeReference {
                        id: tree_ref.id.clone(),
                        title: tree_ref.title.clone(),
                    },
                    task: None::<TaskReference>,
                }));
                cx.notify();
            }));
        root = root.child(
            div()
                .p(px(14.0))
                .mb(px(12.0))
                .rounded(px(style::OVERVIEW_RADIUS))
                .border_1()
                .border_color(theme.palette.alias_border_l1)
                .bg(theme.palette.alias_bg_base)
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .items_start()
                        .mb(px(16.0))
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(copy::translate(&language, "progress", &[])),
                        )
                        .child(
                            div()
                                .px(px(6.0))
                                .rounded(px(4.0))
                                .text_color(status_color)
                                .bg(style::color_mix_8(match overall_status {
                                    TaskStatus::Done => theme.palette.alias_state_success_primary,
                                    TaskStatus::Active => {
                                        theme.palette.alias_state_business_primary
                                    }
                                    TaskStatus::Blocked => theme.palette.alias_state_warn_primary,
                                    _ => theme.palette.alias_label_secondary,
                                }))
                                .child(copy::translate(&language, overall_status.as_str(), &[])),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(14.0))
                        .when(presentation.available, |this| this.child(playback_button))
                        .child(div().flex_1().child(progress_bar(
                            progress,
                            overall_status,
                            overall.and_then(|measure| measure.parts.as_ref()),
                            false,
                            cx,
                        )))
                        .child(
                            div()
                                .text_size(px(28.0))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(format!("{}%", format_progress(progress, self.decimals))),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(12.0))
                        .mt(px(12.0))
                        .text_size(px(10.0))
                        .text_color(theme.palette.alias_label_secondary)
                        .child(format!(
                            "{}/{} {}",
                            derived.done_leaves,
                            derived.leaves.len(),
                            copy::translate(&language, "leafTasks", &[])
                        ))
                        .child(format!(
                            "{}: {}{}",
                            copy::translate(&language, "elapsed", &[]),
                            format_minutes(
                                (derived.elapsed_ms / MINUTE_MS).floor() as u64,
                                &language
                            ),
                            if derived.working {
                                format!(
                                    " · {}: {}",
                                    copy::translate(&language, "remaining", &[]),
                                    remaining_text
                                )
                            } else {
                                String::new()
                            }
                        )),
                ),
        );
        let mut rows = div().flex().flex_col().pb(px(4.0));
        for row in self.rows() {
            rows = rows.child(task_row(&row, &tree.id, self.decimals, &language, cx));
        }
        root.child(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u053b::records::TaskMode;

    fn task(id: &str, parent: Option<&str>, status: TaskStatus) -> Task {
        Task {
            id: id.into(),
            parent: parent.map(str::to_owned),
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
    fn collapsed_parent_hides_descendants() {
        let tree = Tree {
            id: "tree".into(),
            title: "tree".into(),
            description: String::new(),
            tasks: vec![
                task("a", None, TaskStatus::Active),
                task("b", Some("a"), TaskStatus::Pending),
            ],
            created_at: 0.0,
            last_task_update: None,
        };
        let mut state = ViewState::default();
        assert_eq!(task_rows(&tree, &state, false).len(), 2);
        state.toggle("tree", "a");
        let rows = task_rows(&tree, &state, false);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].task_id, "a");
        assert!(!rows[0].expanded);
    }

    #[test]
    fn minutes_match_oracle_thresholds() {
        assert_eq!(format_minutes(0, "en"), "<1m");
        assert_eq!(format_minutes(59, "en"), "59m");
        assert_eq!(format_minutes(61, "en"), "1h 1m");
    }
}
