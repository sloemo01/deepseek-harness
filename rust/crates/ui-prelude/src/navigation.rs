//! Native sidebar rows, workspace choices, and keyboard traversal.
//!
//! Callers project the visible rows from their session/workspace state and
//! subscribe to `NavigationEvent`. Focus is local to the list.

use std::collections::HashMap;
use std::f32::consts::TAU;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, App, Context, Div, EventEmitter, FocusHandle,
    KeyDownEvent, Render, ScrollHandle, SharedString, Stateful, Transformation, Visibility, Window,
    div, prelude::*, px, radians, relative, svg,
};

use crate::components::{scroll_area_rows, truncated};
use crate::icons::{IconWeight, icon_asset_path};
use crate::metrics::{radius, sidebar};
use crate::{ActiveTheme, Elevation, FocusRing, InputModality, icon};

const ROW_GAP: f32 = 2.0;
pub(crate) const WORKSPACE_CHOICE_HEIGHT: f32 = 34.0;
pub(crate) const VISIBLE_WORKSPACE_CHOICES: usize = 6;
const TREE_INDENT: f32 = 12.0;
const SLOT_WIDTH: f32 = 16.0;
const SLOT_HEIGHT: f32 = 20.0;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum NavigationId {
    Workspace(SharedString),
    Session(SharedString),
}

/// Action requested by a row. The caller applies it and publishes a fresh row
/// snapshot, allowing failed or pending backend operations to leave selection intact.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NavigationEvent {
    SetExpanded {
        workspace: SharedString,
        expanded: bool,
    },
    SwitchWorkspace(SharedString),
    OpenSession(SharedString),
    ArchivedSessionRequested(SharedString),
    Dismiss,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SessionActivity {
    #[default]
    Idle,
    Running,
    Waiting,
    Unread,
    Failed,
}

#[derive(Clone, Debug, Default)]
pub struct SessionRow {
    pub selected: bool,
    pub archived: bool,
    pub pinned: bool,
    pub blank: bool,
    pub activity: SessionActivity,
    /// Localized compact interaction label or relative time.
    pub trailing: Option<SharedString>,
}

#[derive(Clone, Debug)]
pub enum NavigationRow {
    WorkspaceGroup {
        id: SharedString,
        title: SharedString,
        depth: usize,
        expanded: bool,
        contains_current: bool,
    },
    WorkspaceChoice {
        id: SharedString,
        title: SharedString,
        /// Optional distinguishing path suffix for duplicate titles.
        detail: Option<SharedString>,
        /// Full folder path for the tooltip.
        path: Option<SharedString>,
        selected: bool,
    },
    Session {
        id: SharedString,
        title: SharedString,
        depth: usize,
        row: SessionRow,
    },
}

impl NavigationRow {
    fn id(&self) -> NavigationId {
        match self {
            Self::WorkspaceGroup { id, .. } | Self::WorkspaceChoice { id, .. } => {
                NavigationId::Workspace(id.clone())
            }
            Self::Session { id, .. } => NavigationId::Session(id.clone()),
        }
    }

    fn depth(&self) -> usize {
        match self {
            Self::WorkspaceGroup { depth, .. } | Self::Session { depth, .. } => *depth,
            Self::WorkspaceChoice { .. } => 0,
        }
    }

    fn selected(&self) -> bool {
        match self {
            Self::WorkspaceGroup { .. } => false,
            Self::WorkspaceChoice { selected, .. } => *selected,
            Self::Session { row, .. } => row.selected,
        }
    }

    fn activation(&self) -> NavigationEvent {
        match self {
            Self::WorkspaceGroup { id, expanded, .. } => NavigationEvent::SetExpanded {
                workspace: id.clone(),
                expanded: !expanded,
            },
            Self::WorkspaceChoice { id, .. } => NavigationEvent::SwitchWorkspace(id.clone()),
            Self::Session { id, row, .. } if row.archived => {
                NavigationEvent::ArchivedSessionRequested(id.clone())
            }
            Self::Session { id, .. } => NavigationEvent::OpenSession(id.clone()),
        }
    }

    fn tooltip(&self) -> (SharedString, Option<SharedString>) {
        match self {
            Self::WorkspaceGroup { title, .. } | Self::Session { title, .. } => {
                (title.clone(), None)
            }
            Self::WorkspaceChoice { title, path, .. } => (title.clone(), path.clone()),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NavigationMode {
    #[default]
    Tree,
    WorkspacePicker,
}

impl NavigationMode {
    fn row_height(self) -> f32 {
        match self {
            Self::Tree => 32.0,
            Self::WorkspacePicker => WORKSPACE_CHOICE_HEIGHT,
        }
    }
}

/// A sidebar tree or the scrollable choices inside a workspace picker. Row
/// identities must be unique in each list. Tree rows are laid out in preorder,
/// with only expanded groups' children included.
pub struct NavigationList {
    rows: Vec<NavigationRow>,
    mode: NavigationMode,
    handles: HashMap<NavigationId, FocusHandle>,
    scroll: ScrollHandle,
}

impl EventEmitter<NavigationEvent> for NavigationList {}

impl NavigationList {
    pub fn new(mode: NavigationMode, rows: Vec<NavigationRow>, cx: &mut Context<Self>) -> Self {
        let mut list = Self {
            rows,
            mode,
            handles: HashMap::new(),
            scroll: ScrollHandle::new(),
        };
        list.reconcile_handles(cx);
        list
    }

    /// Publish the visible order. Preserve focus by identity and return to the
    /// nearest visible ancestor when a focused descendant is folded away.
    pub fn replace_rows(
        &mut self,
        rows: Vec<NavigationRow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focused_index = self
            .rows
            .iter()
            .position(|row| self.handles[&row.id()].is_focused(window));
        let restore = focused_index.and_then(|index| replacement_focus(&self.rows, &rows, index));
        self.rows = rows;
        self.reconcile_handles(cx);
        if let Some(index) = restore {
            self.focus_row(index, window);
        }
        cx.notify();
    }

    /// Focus the selected row or the first available choice when opening a picker.
    pub fn focus_current(&self, window: &mut Window) -> bool {
        let index = self
            .rows
            .iter()
            .position(NavigationRow::selected)
            .unwrap_or(0);
        self.focus_row(index, window)
    }

    /// Reveal an already-projected row without moving keyboard focus.
    pub fn reveal(&self, id: &NavigationId, window: &mut Window) -> bool {
        let Some(index) = self.index_of(id) else {
            return false;
        };
        self.scroll.scroll_to_item(index);
        window.refresh();
        true
    }

    fn index_of(&self, id: &NavigationId) -> Option<usize> {
        self.rows.iter().position(|row| &row.id() == id)
    }

    fn reconcile_handles(&mut self, cx: &mut Context<Self>) {
        let mut previous = std::mem::take(&mut self.handles);
        for row in &self.rows {
            let id = row.id();
            let focus = previous
                .remove(&id)
                .unwrap_or_else(|| cx.focus_handle().tab_stop(true));
            self.handles.insert(id, focus);
        }
    }

    fn focus_row(&self, index: usize, window: &mut Window) -> bool {
        let Some(row) = self.rows.get(index) else {
            return false;
        };
        self.scroll.scroll_to_item(index);
        self.handles[&row.id()].focus(window);
        window.refresh();
        true
    }

    fn on_key(
        &mut self,
        id: &NavigationId,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let Some(index) = self.index_of(id) else {
            return;
        };
        match keyboard_command(&self.rows, index, self.mode, &event.keystroke.key) {
            Some(KeyboardCommand::Focus(index)) => {
                InputModality::set(cx, InputModality::Keyboard);
                self.focus_row(index, window);
            }
            Some(KeyboardCommand::Emit(action)) => {
                if !event.is_held {
                    cx.emit(action);
                }
            }
            None => return,
        }
        cx.stop_propagation();
    }
}

impl Render for NavigationList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.rows.iter().map(|row| {
            let id = row.id();
            let focus = self.handles[&id].clone();
            let (title, path) = row.tooltip();
            let element = row_element(row, self.mode, cx).track_focus(&focus);
            let element = match self.mode {
                NavigationMode::Tree => element.focus_ring_inset(cx),
                NavigationMode::WorkspacePicker => {
                    let hover = cx.theme().palette.alias_interactive_bg_hover;
                    element.focus(move |style| style.bg(hover))
                }
            };
            let click_id = id.clone();
            element
                .tooltip(move |_, cx| {
                    cx.new(|_| NavigationTooltip(title.clone(), path.clone()))
                        .into()
                })
                .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                    // GPUI also synthesizes a click on Enter/Space key-up.
                    if event.is_keyboard() {
                        return;
                    }
                    if let Some(index) = this.index_of(&click_id) {
                        cx.emit(this.rows[index].activation());
                    }
                }))
                .on_key_down(cx.listener(move |this, event, window, cx| {
                    if focus.is_focused(window) {
                        this.on_key(&id, event, window, cx);
                    }
                }))
        });
        let scroller = div()
            .id("navigation-scroll")
            .gap(px(if self.mode == NavigationMode::Tree {
                ROW_GAP
            } else {
                0.0
            }))
            .pb(px(if self.mode == NavigationMode::Tree {
                16.0
            } else {
                0.0
            }))
            .on_scroll_wheel(|_, window, _| window.refresh())
            .children(rows);
        let area = scroll_area_rows(scroller, &self.scroll, Elevation::L2, cx);
        match self.mode {
            NavigationMode::Tree => area,
            NavigationMode::WorkspacePicker => {
                area.flex_auto()
                    .h(px(self.rows.len().min(VISIBLE_WORKSPACE_CHOICES) as f32
                        * WORKSPACE_CHOICE_HEIGHT))
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum KeyboardCommand {
    Focus(usize),
    Emit(NavigationEvent),
}

fn parent_index(rows: &[NavigationRow], index: usize) -> Option<usize> {
    let depth = rows[index].depth();
    rows[..index].iter().rposition(|row| row.depth() < depth)
}

fn replacement_focus(
    previous: &[NavigationRow],
    rows: &[NavigationRow],
    index: usize,
) -> Option<usize> {
    let id = previous[index].id();
    let still_visible = rows.iter().position(|row| row.id() == id);
    if still_visible.is_some() {
        return still_visible;
    }
    let mut parent = parent_index(previous, index);
    while let Some(index) = parent {
        let id = previous[index].id();
        if let Some(visible) = rows.iter().position(|row| row.id() == id) {
            return Some(visible);
        }
        parent = parent_index(previous, index);
    }
    rows.len().checked_sub(1).map(|last| index.min(last))
}

fn keyboard_command(
    rows: &[NavigationRow],
    index: usize,
    mode: NavigationMode,
    key: &str,
) -> Option<KeyboardCommand> {
    use KeyboardCommand::{Emit, Focus};

    let row = rows.get(index)?;
    match key {
        "up" if mode == NavigationMode::WorkspacePicker => {
            Some(Focus(index.checked_sub(1).unwrap_or(rows.len() - 1)))
        }
        "down" if mode == NavigationMode::WorkspacePicker => Some(Focus((index + 1) % rows.len())),
        "up" => index.checked_sub(1).map(Focus),
        "down" if index + 1 < rows.len() => Some(Focus(index + 1)),
        "home" => Some(Focus(0)),
        "end" => Some(Focus(rows.len() - 1)),
        "enter" | "space" => Some(Emit(row.activation())),
        "escape" if mode == NavigationMode::WorkspacePicker => Some(Emit(NavigationEvent::Dismiss)),
        "left" if mode == NavigationMode::Tree => match row {
            NavigationRow::WorkspaceGroup { expanded: true, .. } => Some(Emit(row.activation())),
            _ => parent_index(rows, index).map(Focus),
        },
        "right" if mode == NavigationMode::Tree => match row {
            NavigationRow::WorkspaceGroup {
                expanded: false, ..
            } => Some(Emit(row.activation())),
            NavigationRow::WorkspaceGroup { expanded: true, .. } => rows
                .get(index + 1)
                .filter(|child| child.depth() > row.depth())
                .map(|_| Focus(index + 1)),
            _ => None,
        },
        _ => None,
    }
}

fn row_element(row: &NavigationRow, mode: NavigationMode, cx: &App) -> Stateful<Div> {
    let p = cx.theme().palette;
    let id = match row.id() {
        NavigationId::Workspace(id) => SharedString::from(format!("workspace:{id}")),
        NavigationId::Session(id) => SharedString::from(format!("session:{id}")),
    };
    let (padding_left, padding_right, text_size) = match mode {
        NavigationMode::Tree => (
            sidebar::ROW_PADDING - crate::metrics::focus::RING_WIDTH
                + TREE_INDENT * row.depth() as f32,
            9.0,
            sidebar::FONT_SIZE,
        ),
        NavigationMode::WorkspacePicker => (8.0, 8.0, 13.0),
    };
    let mut root = div()
        .id(id)
        .flex()
        .flex_none()
        .w_full()
        .h(px(mode.row_height()))
        .items_center()
        .min_w_0()
        .rounded(px(radius::MD))
        .cursor_pointer()
        .pl(px(padding_left))
        .pr(px(padding_right))
        .gap(px(sidebar::LABEL_GAP))
        .text_color(p.alias_label_primary)
        .text_size(px(text_size))
        .line_height(px(20.0))
        .hover(move |style| style.bg(p.alias_interactive_bg_hover));
    if row.selected() && mode == NavigationMode::Tree {
        root = root.bg(p.alias_interactive_bg_hover);
    }

    match row {
        NavigationRow::WorkspaceGroup {
            title,
            expanded,
            contains_current,
            ..
        } => {
            let glyph = if *expanded {
                "folder-open"
            } else {
                "folder-close"
            };
            let color = if *contains_current {
                p.alias_state_business_primary
            } else {
                p.alias_label_tertiary
            };
            let triangle = svg()
                .path(icon_asset_path("triangle-right-fill", IconWeight::Regular))
                .size(px(SLOT_WIDTH))
                .text_color(p.alias_label_tertiary)
                .with_transformation(Transformation::rotate(radians(if *expanded {
                    TAU / 4.0
                } else {
                    0.0
                })));
            let group = "workspace-row";
            root.group(group)
                .child(
                    leading_slot()
                        .relative()
                        .child(
                            div()
                                .group_hover(group, |style| style.hidden())
                                .child(icon(glyph).color(color)),
                        )
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .hidden()
                                .group_hover(group, |mut style| {
                                    style.visibility = Some(Visibility::Visible);
                                    style
                                })
                                .child(triangle),
                        ),
                )
                .child(truncated(title.clone()).flex_1())
        }
        NavigationRow::WorkspaceChoice {
            title,
            detail,
            selected,
            ..
        } => root
            .child(leading_slot().child(icon("folder-close").size(SLOT_WIDTH)))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(4.0))
                    .child(truncated(title.clone()))
                    .children(detail.clone().map(|detail| {
                        truncated(detail)
                            .max_w(relative(0.5))
                            .text_color(p.alias_label_tertiary)
                    })),
            )
            .child(leading_slot().children(selected.then(|| icon("check-outline").size(14.0)))),
        NavigationRow::Session { title, row, .. } => root
            .child(
                leading_slot().children(
                    (!row.blank && !row.archived)
                        .then(|| activity_marker(row.activity, cx))
                        .flatten(),
                ),
            )
            .child(
                truncated(title.clone())
                    .flex_1()
                    .mr(px(6.0))
                    .text_color(if row.archived {
                        p.alias_label_caption
                    } else {
                        p.alias_label_primary
                    }),
            )
            .when(!row.blank, |root| {
                root.children(row.trailing.clone().map(|label| {
                    truncated(label)
                        .max_w(relative(0.4))
                        .text_size(px(10.0))
                        .line_height(px(16.0))
                        .text_color(p.alias_label_tertiary)
                }))
                .children((row.pinned && !row.archived).then(|| {
                    leading_slot().child(icon("pin-fill").size(14.0).color(p.alias_label_caption))
                }))
            }),
    }
}

fn leading_slot() -> Div {
    div()
        .flex()
        .flex_none()
        .w(px(SLOT_WIDTH))
        .h(px(SLOT_HEIGHT))
        .items_center()
        .justify_center()
}

fn activity_marker(activity: SessionActivity, cx: &App) -> Option<AnyElement> {
    let p = cx.theme().palette;
    let color = match activity {
        SessionActivity::Idle => return None,
        SessionActivity::Running => {
            return Some(
                svg()
                    .path(icon_asset_path("loading-outline", IconWeight::Regular))
                    .size(px(10.0))
                    .text_color(p.alias_label_tertiary)
                    .with_animation(
                        "session-running",
                        Animation::new(Duration::from_millis(1500)).repeat(),
                        |glyph, progress| {
                            glyph.with_transformation(Transformation::rotate(radians(
                                progress * TAU,
                            )))
                        },
                    )
                    .into_any_element(),
            );
        }
        SessionActivity::Waiting => p.alias_state_warn_primary,
        SessionActivity::Unread => p.alias_state_success_primary,
        SessionActivity::Failed => p.alias_state_error_primary,
    };
    Some(
        div()
            .size(px(6.0))
            .rounded_full()
            .bg(color)
            .into_any_element(),
    )
}

struct NavigationTooltip(SharedString, Option<SharedString>);

impl Render for NavigationTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let p = theme.palette;
        div()
            .flex()
            .flex_col()
            .max_w(px(300.0))
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(radius::SM))
            .bg(p.alias_button_elevated_fill)
            .shadow(theme.elevation_soft(p.alias_border_l2))
            .text_size(px(12.0))
            .line_height(px(18.0))
            .text_color(p.alias_label_primary)
            .child(self.0.clone())
            .children(
                self.1
                    .clone()
                    .map(|path| div().text_color(p.alias_label_secondary).child(path)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(id: &'static str, depth: usize, expanded: bool) -> NavigationRow {
        NavigationRow::WorkspaceGroup {
            id: id.into(),
            title: id.into(),
            depth,
            expanded,
            contains_current: false,
        }
    }

    fn session(id: &'static str, depth: usize, archived: bool) -> NavigationRow {
        NavigationRow::Session {
            id: id.into(),
            title: id.into(),
            depth,
            row: SessionRow {
                archived,
                ..SessionRow::default()
            },
        }
    }

    #[test]
    fn tree_keys_use_the_visible_order_and_toggle_groups() {
        let rows = [
            group("outer", 0, true),
            group("inner", 1, false),
            session("other", 0, false),
        ];
        let key = |index, key| keyboard_command(&rows, index, NavigationMode::Tree, key);

        assert_eq!(key(0, "up"), None);
        assert_eq!(key(0, "right"), Some(KeyboardCommand::Focus(1)));
        assert_eq!(key(1, "left"), Some(KeyboardCommand::Focus(0)));
        assert_eq!(key(1, "down"), Some(KeyboardCommand::Focus(2)));
        assert_eq!(key(2, "home"), Some(KeyboardCommand::Focus(0)));
        assert_eq!(key(0, "end"), Some(KeyboardCommand::Focus(2)));
        assert_eq!(
            key(1, "right"),
            Some(KeyboardCommand::Emit(NavigationEvent::SetExpanded {
                workspace: "inner".into(),
                expanded: true,
            }))
        );
        assert_eq!(
            key(0, "left"),
            Some(KeyboardCommand::Emit(NavigationEvent::SetExpanded {
                workspace: "outer".into(),
                expanded: false,
            }))
        );
    }

    #[test]
    fn refresh_keeps_identity_or_returns_focus_to_a_visible_ancestor() {
        let old = [
            group("outer", 0, true),
            group("inner", 1, true),
            session("deep", 2, false),
        ];
        let reordered = [
            session("other", 0, false),
            old[0].clone(),
            old[1].clone(),
            old[2].clone(),
        ];
        assert_eq!(replacement_focus(&old, &reordered, 2), Some(3));
        assert_eq!(replacement_focus(&old, &reordered[..2], 2), Some(1));
        assert_eq!(replacement_focus(&old, &[], 2), None);
    }

    #[test]
    fn keyboard_activation_dispatches_archive_and_picker_intents() {
        let archived = [session("archived", 0, true)];
        assert_eq!(
            keyboard_command(&archived, 0, NavigationMode::Tree, "space"),
            Some(KeyboardCommand::Emit(
                NavigationEvent::ArchivedSessionRequested("archived".into())
            ))
        );
        let choices = ["repo", "other"].map(|id| NavigationRow::WorkspaceChoice {
            id: id.into(),
            title: id.into(),
            detail: None,
            path: None,
            selected: id == "repo",
        });
        let key =
            |index, key| keyboard_command(&choices, index, NavigationMode::WorkspacePicker, key);
        assert_eq!(
            key(0, "enter"),
            Some(KeyboardCommand::Emit(NavigationEvent::SwitchWorkspace(
                "repo".into()
            )))
        );
        assert_eq!(
            key(0, "escape"),
            Some(KeyboardCommand::Emit(NavigationEvent::Dismiss))
        );
        assert_eq!(key(0, "left"), None);
        assert_eq!(key(0, "up"), Some(KeyboardCommand::Focus(1)));
        assert_eq!(key(1, "down"), Some(KeyboardCommand::Focus(0)));
    }
}
