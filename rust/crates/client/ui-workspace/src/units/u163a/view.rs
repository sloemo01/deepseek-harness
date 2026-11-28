//! GPUI workspace browser and workspace-picker surfaces.
//!
//! The visual row, focus, keyboard, tooltip and scroll behavior is supplied by
//! the shared native navigation row implementation. This module owns the
//! feature composition: snapshot-to-row projection, search composition, header
//! actions, empty/loading states, picker filtering, add-directory affordance,
//! and localized copy.

use dsh_ui_prelude::composer::{ComposerInput, ComposerInputEvent, Draft};
use dsh_ui_prelude::navigation::{
    NavigationEvent, NavigationList, NavigationMode, NavigationRow, SessionActivity, SessionRow,
};
use dsh_ui_prelude::panel::{PanelState, workspace_picker};
use dsh_ui_prelude::{
    ActiveTheme, Catalog, FocusRing, Locale, div,
    gpui::{
        self, AnyElement, App, Context, Div, Entity, EventEmitter, FocusHandle, Focusable,
        IntoElement, Render, SharedString, Subscription, Window, prelude::*, px,
    },
    icon,
};

use crate::units::u163a::locales::{WorkspaceCopy, workspace_copy};
use crate::units::u163a::model::{SessionId, WorkspaceId, WorkspaceView};
use crate::units::u163a::path_suffix::distinguishing_path_suffixes;
use crate::units::u163a::text_search::{SearchKeys, TextSearchIndex};
use crate::units::u163a::tree::{
    GroupNode, SearchResultNode, SearchResultSet, SessionNode, owning_parent_folder,
};

#[derive(Clone, Debug, PartialEq)]
pub enum WorkspaceBrowserEvent {
    OpenSession(SessionId),
    ArchivedSessionRequested(SessionId),
    SetGroupExpanded { key: String, expanded: bool },
    NewSession,
    AddWorkspace,
    SearchChanged(String),
    ClearSearch,
}

impl EventEmitter<WorkspaceBrowserEvent> for WorkspaceBrowser {}

/// Search state owned by the browser surface; Host content-search results are
/// projected by the caller into `SearchResultSet`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorkspaceBrowserSnapshot {
    pub groups: Vec<GroupNode>,
    pub flat: Vec<SessionNode>,
    pub search: SearchResultSet,
    pub searching: bool,
    pub group_by: crate::units::u163a::stores::SessionGroupBy,
    pub selected_session: Option<SessionId>,
    pub empty: bool,
}

fn activity(node: &SessionNode) -> SessionActivity {
    if node.pending_interaction.is_some() {
        SessionActivity::Waiting
    } else if node.failed {
        SessionActivity::Failed
    } else if node.completed {
        SessionActivity::Unread
    } else if node.running || node.running_subagent_count > 0 {
        SessionActivity::Running
    } else {
        SessionActivity::Idle
    }
}

fn session_row(
    node: &SessionNode,
    depth: usize,
    selected: bool,
    trailing: Option<SharedString>,
) -> NavigationRow {
    NavigationRow::Session {
        id: node.id.clone().into(),
        title: node.title.clone().into(),
        depth,
        row: SessionRow {
            selected,
            archived: node.archived,
            pinned: node.pinned,
            blank: node.blank,
            activity: activity(node),
            trailing,
        },
    }
}

fn preorder_workspace_rows(groups: &[GroupNode], selected: Option<&str>) -> Vec<NavigationRow> {
    let paths: Vec<(String, String)> = groups
        .iter()
        .filter_map(|group| group.cwd.clone().map(|path| (group.key.clone(), path)))
        .collect();
    let depth_of = |key: &str| -> usize {
        let Some((_, path)) = paths.iter().find(|(candidate, _)| candidate == key) else {
            return 0;
        };
        let parents: Vec<String> = paths
            .iter()
            .filter(|(candidate, _)| candidate != key)
            .map(|(_, path)| path.clone())
            .collect();
        let mut depth = 0;
        let mut owner = owning_parent_folder(path, &parents);
        while let Some(parent) = owner {
            depth += 1;
            owner = owning_parent_folder(&parent, &parents);
        }
        depth
    };
    let mut rows = Vec::new();
    for group in groups {
        let depth = if group.workspace_id.is_none() {
            0
        } else {
            depth_of(&group.key)
        };
        rows.push(NavigationRow::WorkspaceGroup {
            id: group.key.clone().into(),
            title: group.label.clone().into(),
            depth,
            expanded: group.expanded,
            contains_current: group.contains_current,
        });
        if group.expanded {
            rows.extend(group.sessions.iter().map(|session| {
                session_row(
                    session,
                    depth + 1,
                    selected == Some(session.id.as_str()),
                    None,
                )
            }));
        }
    }
    rows
}

fn flat_rows(sessions: &[SessionNode], selected: Option<&str>) -> Vec<NavigationRow> {
    sessions
        .iter()
        .map(|session| session_row(session, 0, selected == Some(session.id.as_str()), None))
        .collect()
}

fn search_rows(results: &[SearchResultNode], selected: Option<&str>) -> Vec<NavigationRow> {
    results
        .iter()
        .map(|result| {
            let node = SessionNode {
                id: result.id.clone(),
                title: result.title.clone(),
                blank: false,
                pending_interaction: result.pending_interaction,
                running: result.running,
                running_subagent_count: result.running_subagent_count,
                completed: result.completed,
                failed: result.failed,
                pinned: false,
                archived: result.archived,
                updated_at: 0,
                cwd: None,
            };
            session_row(
                &node,
                0,
                selected == Some(result.id.as_str()),
                Some(result.workspace.clone().into()),
            )
        })
        .collect()
}

/// Native sidebar browser. Data snapshots are immutable inputs; every mutation
/// is emitted as an intent for the workspace navigation service.
pub struct WorkspaceBrowser {
    copy: WorkspaceCopy,
    list: Entity<NavigationList>,
    search_input: Entity<ComposerInput>,
    snapshot: WorkspaceBrowserSnapshot,
    rail: bool,
    query: String,
    add_focus: FocusHandle,
    new_focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl WorkspaceBrowser {
    pub fn new(
        snapshot: WorkspaceBrowserSnapshot,
        rail: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let rows = browser_rows(&snapshot, "");
        let list = cx.new(|cx| NavigationList::new(NavigationMode::Tree, rows, cx));
        let search_input = cx.new(|cx| {
            let mut input = ComposerInput::new(Draft::new(""), "", cx);
            input.set_can_submit(|_| false);
            input.set_enter_arbitration(|_| true);
            input
        });
        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe(&list, |_view, _, event, cx| {
            match event {
                NavigationEvent::OpenSession(id) => {
                    cx.emit(WorkspaceBrowserEvent::OpenSession(id.to_string()))
                }
                NavigationEvent::ArchivedSessionRequested(id) => cx.emit(
                    WorkspaceBrowserEvent::ArchivedSessionRequested(id.to_string()),
                ),
                NavigationEvent::SetExpanded {
                    workspace,
                    expanded,
                } => cx.emit(WorkspaceBrowserEvent::SetGroupExpanded {
                    key: workspace.to_string(),
                    expanded: *expanded,
                }),
                NavigationEvent::SwitchWorkspace(_) | NavigationEvent::Dismiss => {}
            }
            cx.notify();
        }));
        subscriptions.push(cx.subscribe(&search_input, |view, input, event, cx| {
            if *event == ComposerInputEvent::DraftChanged {
                let query = input.read(cx).draft().text().replace('\n', "");
                if query != view.query {
                    view.query = query.clone();
                    cx.emit(WorkspaceBrowserEvent::SearchChanged(query));
                    cx.notify();
                }
            }
        }));
        let locale = cx
            .try_global::<Catalog>()
            .map_or(Locale::En, |catalog| catalog.locale());
        let mut this = Self {
            copy: workspace_copy(locale),
            list,
            search_input,
            snapshot,
            rail,
            query: String::new(),
            add_focus: cx.focus_handle().tab_stop(true),
            new_focus: cx.focus_handle().tab_stop(true),
            _subscriptions: subscriptions,
        };
        this.refresh_rows(window, cx);
        this
    }

    pub fn snapshot(&self) -> &WorkspaceBrowserSnapshot {
        &self.snapshot
    }
    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn set_rail(&mut self, rail: bool, cx: &mut Context<Self>) {
        if self.rail != rail {
            self.rail = rail;
            cx.notify();
        }
    }

    /// Publish fresh controller/derived snapshots while preserving row focus by identity.
    pub fn replace_snapshot(
        &mut self,
        snapshot: WorkspaceBrowserSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.snapshot = snapshot;
        self.refresh_rows(window, cx);
    }

    pub fn focus_search(&self, window: &mut Window, cx: &App) {
        self.search_input.read(cx).focus_handle(cx).focus(window);
    }

    fn rows(&self) -> Vec<NavigationRow> {
        browser_rows(&self.snapshot, &self.query)
    }

    fn refresh_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.rows();
        self.list
            .update(cx, |list, cx| list.replace_rows(rows, window, cx));
    }

    fn handle_add(&mut self, cx: &mut Context<Self>) {
        cx.emit(WorkspaceBrowserEvent::AddWorkspace);
    }

    fn handle_new(&mut self, cx: &mut Context<Self>) {
        cx.emit(WorkspaceBrowserEvent::NewSession);
    }

    fn header_button(
        id: &'static str,
        glyph: &'static str,
        label: SharedString,
        focus: &FocusHandle,
        rail: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let size = if rail { 36.0 } else { 28.0 };
        let hover = cx.theme().palette.alias_interactive_bg_hover;
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(size))
            .rounded(px(if rail { 12.0 } else { 8.0 }))
            .cursor_pointer()
            .text_color(cx.theme().palette.alias_label_secondary)
            .hover(move |s| s.bg(hover))
            .track_focus(focus)
            .focus_ring(cx)
            .tooltip(move |_, cx| cx.new(|_| Tooltip(label.clone())).into())
            .child(icon(glyph).size(if rail { 20.0 } else { 16.0 }))
    }

    fn render_search(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = cx.theme().palette;
        let input = self.search_input.clone();
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(if self.rail { 36.0 } else { 32.0 }))
            .mb(px(if self.rail { 12.0 } else { 0.0 }))
            .gap(px(6.0))
            .px(px(if self.rail { 0.0 } else { 8.0 }))
            .rounded(px(if self.rail { 12.0 } else { 8.0 }))
            .border(px(0.5))
            .border_color(if self.rail {
                gpui::Hsla::from(gpui::transparent_black())
            } else {
                gpui::Hsla::from(p.alias_border_l3)
            })
            .bg(if self.rail {
                gpui::Hsla::from(gpui::transparent_black())
            } else {
                gpui::Hsla::from(p.alias_bg_layer_1)
            })
            .when(self.rail, |frame| frame.w(px(36.0)))
            .when(!self.rail, |frame| frame.w_full())
            .child(
                icon("search-outline")
                    .size(16.0)
                    .color(p.alias_label_tertiary),
            )
            .when(!self.rail, |frame| {
                frame.child(div().flex_1().min_w_0().child(input))
            })
            .into_any_element()
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        let copy = self.copy;
        let action = if self.query.is_empty() {
            Some(
                div()
                    .id("empty-add-workspace")
                    .cursor_pointer()
                    .text_color(cx.theme().palette.alias_link)
                    .on_click(cx.listener(|this, _, _, cx| this.handle_add(cx)))
                    .child(copy.t("workspace.add"))
                    .into_any_element(),
            )
        } else {
            None
        };
        let key = if !self.query.is_empty() {
            "empty.noMatches"
        } else if self.snapshot.group_by == crate::units::u163a::stores::SessionGroupBy::Workspace {
            "empty.none"
        } else {
            "empty.none"
        };
        PanelState::Empty {
            glyph: "folder-open-outline",
            message: copy.t(key),
        }
        .render(action, cx)
        .into_any_element()
    }
}

fn browser_rows(snapshot: &WorkspaceBrowserSnapshot, query: &str) -> Vec<NavigationRow> {
    let selected = snapshot.selected_session.as_deref();
    if !query.trim().is_empty() {
        search_rows(&snapshot.search.items, selected)
    } else if snapshot.group_by == crate::units::u163a::stores::SessionGroupBy::Flat {
        flat_rows(&snapshot.flat, selected)
    } else {
        preorder_workspace_rows(&snapshot.groups, selected)
    }
}

struct Tooltip(SharedString);
impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(6.0))
            .bg(p.alias_button_elevated_fill)
            .text_size(px(12.0))
            .line_height(px(18.0))
            .text_color(p.alias_label_primary)
            .child(self.0.clone())
    }
}

impl Render for WorkspaceBrowser {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let copy = self.copy;
        let rail = self.rail;
        let section = copy.t(if rail { "" } else { "section.workspaces" });
        let add = Self::header_button(
            "workspace-add",
            "plus-outline",
            copy.t("workspace.add"),
            &self.add_focus.clone(),
            rail,
            cx,
        )
        .on_click(cx.listener(|this, _, _, cx| this.handle_add(cx)));
        let new = Self::header_button(
            "session-new",
            "edit-outline",
            copy.t("actions.newSession"),
            &self.new_focus.clone(),
            rail,
            cx,
        )
        .on_click(cx.listener(|this, _, _, cx| this.handle_new(cx)));
        let body: AnyElement = if self.snapshot.searching && !self.query.is_empty() {
            PanelState::Loading {
                message: Some(copy.t("search.pending")),
                rows: 2,
            }
            .render(None, cx)
            .into_any_element()
        } else if self.snapshot.empty
            || (!self.query.is_empty() && self.snapshot.search.items.is_empty())
        {
            self.render_empty(cx)
        } else {
            self.list.clone().into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .text_color(p.alias_label_primary)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .h(px(if rail { 48.0 } else { 36.0 }))
                    .mb(px(if rail { 12.0 } else { 0.0 }))
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(12.0))
                            .line_height(px(18.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(p.alias_label_tertiary)
                            .when(!rail, |label| label.child(section)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .children([new, add]),
                    ),
            )
            .child(self.render_search(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .child(body),
            )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum WorkspacePickerEvent {
    Pick(WorkspaceId),
    AddWorkspace,
    Dismiss,
}

impl EventEmitter<WorkspacePickerEvent> for WorkspacePicker {}

/// Existing Workspace choice projected for the picker.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceChoice {
    pub id: WorkspaceId,
    pub title: String,
    pub path: String,
    pub selected: bool,
}

impl WorkspaceChoice {
    pub fn from_view(view: &WorkspaceView, selected: Option<&str>) -> Self {
        Self {
            id: view.workspace_id.clone(),
            title: view.title.clone(),
            path: view.path.clone(),
            selected: selected == Some(view.workspace_id.as_str()),
        }
    }
}

/// Native workspace picker popover content: fuzzy filtered rows, exact six-row
/// height, pinned add action footer, Escape/arrow/Enter behavior from NavigationList.
pub struct WorkspacePicker {
    copy: WorkspaceCopy,
    choices: Vec<WorkspaceChoice>,
    list: Entity<NavigationList>,
    search_input: Entity<ComposerInput>,
    query: String,
    add_available: bool,
    add_busy: bool,
    add_only: bool,
    add_focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl WorkspacePicker {
    pub fn new(
        choices: Vec<WorkspaceChoice>,
        selected: Option<&str>,
        add_available: bool,
        add_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut choices = choices;
        for choice in &mut choices {
            choice.selected = selected == Some(choice.id.as_str());
        }
        let rows = picker_rows(&choices, "");
        let list = cx.new(|cx| NavigationList::new(NavigationMode::WorkspacePicker, rows, cx));
        let search_input = cx.new(|cx| {
            let mut input = ComposerInput::new(Draft::new(""), "", cx);
            input.set_can_submit(|_| false);
            input.set_enter_arbitration(|_| true);
            input
        });
        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe(&list, |_, _, event, cx| {
            match event {
                NavigationEvent::SwitchWorkspace(id) => {
                    cx.emit(WorkspacePickerEvent::Pick(id.to_string()))
                }
                NavigationEvent::Dismiss => cx.emit(WorkspacePickerEvent::Dismiss),
                _ => {}
            }
            cx.notify();
        }));
        subscriptions.push(cx.subscribe(&search_input, |view, input, event, cx| {
            if *event == ComposerInputEvent::DraftChanged {
                view.query = input.read(cx).draft().text().replace('\n', "");
                view.refresh_rows(cx);
            }
        }));
        let locale = cx
            .try_global::<Catalog>()
            .map_or(Locale::En, |catalog| catalog.locale());
        let this = Self {
            copy: workspace_copy(locale),
            choices,
            list,
            search_input,
            query: String::new(),
            add_available,
            add_busy: false,
            add_only,
            add_focus: cx.focus_handle().tab_stop(true),
            _subscriptions: subscriptions,
        };
        this.list.read(cx).focus_current(window);
        this
    }

    pub fn set_add_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.add_busy = busy;
        cx.notify();
    }

    pub fn replace_choices(&mut self, choices: Vec<WorkspaceChoice>, cx: &mut Context<Self>) {
        self.choices = choices;
        self.refresh_rows(cx);
    }

    fn refresh_rows(&mut self, cx: &mut Context<Self>) {
        // The real Window is required for focus-preserving row replacement; the
        // next render performs it. Notify now so that render is scheduled.
        cx.notify();
    }

    fn filtered_indices(&self) -> Vec<usize> {
        filtered_choice_indices(&self.choices, &self.query)
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.add_available {
            return None;
        }
        let p = cx.theme().palette;
        let copy = self.copy;
        let busy = self.add_busy;
        Some(
            div()
                .id("workspace-picker-add")
                .flex()
                .items_center()
                .h(px(36.0))
                .mx(px(-4.0))
                .px(px(12.0))
                .gap(px(8.0))
                .cursor_pointer()
                .text_color(if busy {
                    p.alias_label_dimmed
                } else {
                    p.alias_label_primary
                })
                .hover(move |s| {
                    if busy {
                        s
                    } else {
                        s.bg(p.alias_interactive_bg_hover)
                    }
                })
                .track_focus(&self.add_focus)
                .focus_ring(cx)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(WorkspacePickerEvent::AddWorkspace)))
                .child(
                    icon("plus-outline")
                        .size(16.0)
                        .color(p.alias_label_secondary),
                )
                .child(copy.t("menu.addWorkspace"))
                .into_any_element(),
        )
    }
}

fn picker_rows(choices: &[WorkspaceChoice], query: &str) -> Vec<NavigationRow> {
    let suffix_rows: Vec<(String, String, String)> = choices
        .iter()
        .map(|choice| (choice.id.clone(), choice.title.clone(), choice.path.clone()))
        .collect();
    let suffixes = distinguishing_path_suffixes(&suffix_rows);
    filtered_choice_indices(choices, query)
        .into_iter()
        .map(|index| {
            let choice = &choices[index];
            NavigationRow::WorkspaceChoice {
                id: choice.id.clone().into(),
                title: choice.title.clone().into(),
                detail: suffixes.get(&choice.id).cloned().map(Into::into),
                path: Some(choice.path.clone().into()),
                selected: choice.selected,
            }
        })
        .collect()
}

fn filtered_choice_indices(choices: &[WorkspaceChoice], query: &str) -> Vec<usize> {
    if query.trim().is_empty() {
        return (0..choices.len()).collect();
    }
    let indexed: Vec<(usize, WorkspaceChoice)> = choices.iter().cloned().enumerate().collect();
    let index = TextSearchIndex::new(indexed, |(_, choice)| SearchKeys {
        fuzzy: vec![choice.title.clone()],
        substring: vec![choice.path.clone(), choice.id.clone()],
    });
    index
        .search(query)
        .into_iter()
        .map(|(index, _)| index)
        .collect()
}

impl Render for WorkspacePicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Query edits can originate from the input entity before this parent is
        // repainted; perform focus-preserving publication here where Window exists.
        let rows = picker_rows(&self.choices, &self.query);
        self.list
            .update(cx, |list, cx| list.replace_rows(rows, window, cx));
        let p = cx.theme().palette;
        let copy = self.copy;
        let input = self.search_input.clone();
        let show_search = !self.add_only && self.choices.len() > 1;
        let header = show_search.then(|| {
            div()
                .flex()
                .items_center()
                .h(px(32.0))
                .mx(px(4.0))
                .mb(px(4.0))
                .px(px(8.0))
                .gap(px(6.0))
                .rounded(px(8.0))
                .border(px(0.5))
                .border_color(p.alias_border_l3)
                .child(
                    icon("search-outline")
                        .size(16.0)
                        .color(p.alias_label_tertiary),
                )
                .child(div().flex_1().min_w_0().child(input))
                .into_any_element()
        });
        let choices: AnyElement = if self.filtered_indices().is_empty() {
            div()
                .h(px(72.0))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.0))
                .text_color(p.alias_label_tertiary)
                .child(copy.t("picker.noResults"))
                .into_any_element()
        } else if self.add_only {
            div().into_any_element()
        } else {
            self.list.clone().into_any_element()
        };
        workspace_picker(header, choices, self.render_footer(cx), cx)
    }
}

/// Pure presentation data for the workspace adoption error dialog.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceFolderError {
    pub message: String,
    pub retrying: bool,
}

/// Render the folder error dialog content in the same 360px modal family.
pub fn workspace_folder_error(
    error: &WorkspaceFolderError,
    copy: WorkspaceCopy,
    cx: &gpui::App,
) -> impl IntoElement {
    let p = cx.theme().palette;
    div()
        .flex()
        .flex_col()
        .w(px(360.0))
        .rounded(px(16.0))
        .bg(p.alias_bg_layer_2)
        .shadow(cx.theme().elevation_prominent(p.alias_border_l1))
        .p(px(20.0))
        .gap(px(12.0))
        .child(
            div()
                .text_size(px(16.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(copy.t("folderError.title")),
        )
        .child(
            div()
                .text_size(px(13.0))
                .line_height(px(20.0))
                .text_color(p.alias_label_secondary)
                .child(error.message.clone()),
        )
        .child(
            div()
                .id("folder-error-retry")
                .flex()
                .items_center()
                .justify_center()
                .h(px(32.0))
                .rounded(px(8.0))
                .bg(p.alias_brand_primary)
                .text_color(p.alias_label_primary_foreground)
                .cursor_pointer()
                .child(copy.t("folderError.retry")),
        )
}
