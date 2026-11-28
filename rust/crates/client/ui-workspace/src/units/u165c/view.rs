//! GPUI rendering of the workspace/session browsing region filling the sidebar
//! shell's `sidebar.workspaces` hole, ported from `rows/WorkspaceBrowser.tsx`
//! and `rows/WorkspaceBrowser.module.css`.
//!
//! Wide state renders the full browser: section header (title + view options +
//! add workspace), search, the grouped tree or flat list. Rail state renders
//! the two region icons as 36px controls. Adding raises the directory flow
//! with no menu in between; the flow itself and the workspace dialogs are
//! composed by the integrator (see the unit README notes in `mod.rs`).
//!
//! Pointer-driven reordering is native: press-and-move starts a row drag,
//! half-height hover zones inside compatible rows carry the insertion marker,
//! and releasing commits the last marker — the same hit semantics the web
//! version implements with HTML5 drag events.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use dsh_ui_prelude::composer::{ComposerInput, ComposerInputEvent, Draft};
use dsh_ui_prelude::metrics::{radius, sidebar};
use dsh_ui_prelude::{
    ActiveTheme, Catalog, FocusRing, Locale, div,
    gpui::{
        self, AnimationExt, AnyElement, App, Context, Div, Entity, EventEmitter, FocusHandle,
        Focusable, IntoElement, MouseButton, Render, ScrollHandle, SharedString, Subscription,
        Timer, Window, prelude::*, px, relative,
    },
    icon,
};

use crate::units::u163a::locales::{WorkspaceCopy, workspace_copy};
use crate::units::u163a::model::SessionSummary;
use crate::units::u163a::model::{
    ContentSearchPage, SessionId, SessionListState, SessionStatuses, WorkspaceId, WorkspaceView,
};
use crate::units::u163a::stores::SessionGroupBy;
use crate::units::u163a::text_search::TextSearchIndex;
use crate::units::u163a::tree::{
    ArchivedFilter, FLAT_SESSION_ORDER_KEY, GroupNode, SessionNode, SessionOrderBy,
    SessionRowState, TreeView, UNGROUPED_KEY, derive_flat, derive_groups, derive_search_results,
    session_search_index,
};
use crate::units::u163c::menus::{SessionMenuAction, SessionMenuContext, resolve_session_menu};
use crate::units::u165c::browser_state::BrowserChrome;
use crate::units::u165c::drag::{
    DragOver, DragState, DropHalf, WorkspaceDragOver, WorkspaceDragState, normalize_half,
    resolve_workspace_drop, session_drag_order,
};
use crate::units::u165c::menu::{
    ViewMenuPick, ViewMenuRow, archived_filter_menu_id, group_by_menu_id, interpret_menu_selection,
    order_by_menu_id, view_menu_icon, view_menu_label_key, view_menu_rows,
};
use crate::units::u165c::ordering::{
    OrderingInputs, active_session_orders, ancestor_chain, children_by_parent,
    current_group_needs_expansion, expanded_groups, groups_to_expand_for_reveal,
    ordered_flat_sessions, ordered_ungrouped_sessions, ordered_workspace_sessions,
    reveal_group as compute_reveal_group, under_folded_ancestor, ungrouped_member_ids,
    within_group, workspace_parents,
};
use crate::units::u165c::search::{
    RemoteSearchState, RemoteSearchStatus, complete_remote_search, fail_remote_search,
};
use crate::units::u165c::watermark::{
    EXPAND_SLIDE_MS, SEARCH_DEBOUNCE_MS, SESSION_WATERMARK_BASE, WatermarkLedger, WatermarkedRows,
    required_watermark, watermark_rows,
};

/// Everything the integrator publishes into the region. The projection mirrors
/// the owner/share/store/inject props of the TypeScript component.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BrowserSnapshot {
    /// Wide shell state; `false` is the collapsed rail.
    pub wide: bool,
    /// A panel is active in the main view, so no session is "current".
    pub panel_active: bool,
    pub list: SessionListState,
    pub statuses: SessionStatuses,
    /// Workspaces in Host group order with display titles already resolved.
    pub workspaces: Vec<WorkspaceView>,
    /// The workspace stream has a complete Host baseline.
    pub workspace_ready: bool,
    /// The workspace stream phase is `ready` (regardless of the loading
    /// state): the `workspacePhase` gate of the ordering effects.
    pub workspace_phase_ready: bool,
    pub archived_session_ids: Vec<SessionId>,
    pub pinned_session_ids: Vec<SessionId>,
    pub group_by: SessionGroupBy,
    pub order_by: SessionOrderBy,
    pub archived_filter: ArchivedFilter,
    pub group_expansion: HashMap<String, bool>,
    pub session_order_by_account: HashMap<String, Vec<SessionId>>,
    /// The directory-flow hole has a picking affordance mounted.
    pub directory_flow_available: bool,
    pub search_result_limit: usize,
    /// Shell shortcut search-request counter; bumps request search focus.
    pub search_request: u64,
    /// Host account home for POSIX hover-path abbreviation.
    pub home: Option<String>,
    /// Shortcut keys display/aria strings.
    pub search_shortcut_keys: Option<SharedString>,
    pub add_shortcut_keys: Option<SharedString>,
}

/// Intents the region raises; the integrator applies them against the
/// controllers and publishes a fresh snapshot.
#[derive(Clone, Debug, PartialEq)]
pub enum WorkspaceBrowserEvent {
    OpenSession(SessionId),
    /// An archived session was activated: explain instead of navigating.
    NotifyArchivedNotOpenable,
    SetGroupExpanded {
        key: String,
        expanded: bool,
    },
    /// Save a drag order; implies switching the account ordering to Manual.
    SetSessionOrder {
        account_key: String,
        order: Vec<String>,
    },
    InsertWorkspaceBefore {
        workspace_id: WorkspaceId,
        anchor: Option<WorkspaceId>,
    },
    StartSession(WorkspaceId),
    RequestSearch,
    RequestAddWorkspace,
    CloseAddWorkspace,
    ExpandSidebar,
    /// The debounce fired; run the Host content search for this query.
    RemoteSearchRequested(String),
    UnarchiveSession(SessionId),
    ArchiveSession(SessionId),
    PinSession(SessionId),
    UnpinSession(SessionId),
    /// Context-menu copy entry: write the Session id to the clipboard.
    CopySessionId(SessionId),
    /// Context-menu fork entry: branch the Session at its latest completed turn.
    ForkSession(SessionId),
    RenameSessionRequest {
        session_id: SessionId,
        current_title: String,
    },
    SetGroupBy(SessionGroupBy),
    SetOrderBy(SessionOrderBy),
    SetArchivedFilter(ArchivedFilter),
    /// Persist the account keys the browser currently renders.
    RetainAccountKeys(Vec<String>),
    /// Blank-pinning preservation sync of complete account orders.
    SyncSessionOrders(HashMap<String, Vec<String>>),
}

impl EventEmitter<WorkspaceBrowserEvent> for WorkspaceBrowser {}

#[derive(Clone)]
struct PendingDrag {
    account_key: String,
    session_id: SessionId,
    pinned: bool,
    origin_y: f32,
}

#[derive(Clone)]
struct PendingWorkspaceDrag {
    workspace_id: WorkspaceId,
    origin_y: f32,
}

/// The native browsing region. Data snapshots are immutable inputs; every
/// mutation leaves as an intent event.
pub struct WorkspaceBrowser {
    copy: WorkspaceCopy,
    snapshot: BrowserSnapshot,
    chrome: BrowserChrome,
    watermarks: WatermarkLedger,
    remote: RemoteSearchState,
    remote_input: String,
    search_generation: u64,
    search_input: Entity<ComposerInput>,
    scroll: ScrollHandle,
    menu_open: bool,
    session_menu: Option<String>,
    drag: Option<DragState>,
    pending_drag: Option<PendingDrag>,
    workspace_drag: Option<WorkspaceDragState>,
    pending_workspace_drag: Option<PendingWorkspaceDrag>,
    add_focus: FocusHandle,
    view_options_focus: FocusHandle,
    search_button_focus: FocusHandle,
    clear_focus: FocusHandle,
    pending_focus_search: bool,
    expand_timer_generation: u64,
    _subscriptions: Vec<Subscription>,
}

const DRAG_THRESHOLD: f32 = 4.0;
/// Inter-row vertical spacing (`margin-top: 2px` in the module CSS).
const ROW_GAP: f32 = 2.0;
/// Tree row height in the sidebar list.
const ROW_HEIGHT: f32 = 32.0;
/// Depth indent per workspace-tree level (`--dsh-workspace-indent`).
const TREE_INDENT: f32 = 12.0;

impl WorkspaceBrowser {
    pub fn new(snapshot: BrowserSnapshot, cx: &mut Context<Self>) -> Self {
        let search_input = cx.new(|cx| {
            let mut input = ComposerInput::new(Draft::new(""), "", cx);
            input.set_can_submit(|_| false);
            input.set_enter_arbitration(|_| true);
            input
        });
        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe(&search_input, |view, input, event, cx| {
            if *event == ComposerInputEvent::DraftChanged {
                let text = input.read(cx).draft().text().replace('\n', "");
                if text != view.chrome.query() {
                    view.chrome.set_query(&text);
                    cx.notify();
                }
            }
        }));
        let locale = cx
            .try_global::<Catalog>()
            .map_or(Locale::En, |catalog| catalog.locale());
        Self {
            copy: workspace_copy(locale),
            snapshot,
            chrome: BrowserChrome::default(),
            watermarks: WatermarkLedger::default(),
            remote: RemoteSearchState::idle(),
            remote_input: String::new(),
            search_generation: 0,
            search_input,
            scroll: ScrollHandle::new(),
            menu_open: false,
            session_menu: None,
            drag: None,
            pending_drag: None,
            workspace_drag: None,
            pending_workspace_drag: None,
            add_focus: cx.focus_handle().tab_stop(true),
            view_options_focus: cx.focus_handle().tab_stop(true),
            search_button_focus: cx.focus_handle().tab_stop(true),
            clear_focus: cx.focus_handle().tab_stop(true),
            pending_focus_search: false,
            expand_timer_generation: 0,
            _subscriptions: subscriptions,
        }
    }

    pub fn snapshot(&self) -> &BrowserSnapshot {
        &self.snapshot
    }
    pub fn chrome(&self) -> &BrowserChrome {
        &self.chrome
    }
    pub fn remote(&self) -> &RemoteSearchState {
        &self.remote
    }

    /// Publish fresh controller/derived snapshots.
    pub fn replace_snapshot(&mut self, snapshot: BrowserSnapshot, cx: &mut Context<Self>) {
        self.snapshot = snapshot;
        cx.notify();
    }

    /// Host content-search reply for an in-flight query.
    pub fn complete_remote_search(
        &mut self,
        query: &str,
        page: ContentSearchPage,
        cx: &mut Context<Self>,
    ) {
        complete_remote_search(&mut self.remote, query, page);
        cx.notify();
    }

    /// Host content-search failure for an in-flight query.
    pub fn fail_remote_search(&mut self, query: &str, cx: &mut Context<Self>) {
        fail_remote_search(&mut self.remote, query);
        cx.notify();
    }

    pub fn focus_search(&self, window: &mut Window, cx: &App) {
        self.search_input.read(cx).focus_handle(cx).focus(window);
    }

    // ---- projection -------------------------------------------------------

    fn row_state(&self) -> SessionRowState {
        SessionRowState {
            pinned_session_ids: self.snapshot.pinned_session_ids.clone(),
            archived_session_ids: self.snapshot.archived_session_ids.clone(),
            archived_filter: self.snapshot.archived_filter,
        }
    }

    fn current_session(&self) -> Option<SessionId> {
        if self.snapshot.panel_active {
            return None;
        }
        self.snapshot.list.main_session_id().cloned()
    }

    fn current_blank(&self) -> Option<SessionId> {
        let main = self.snapshot.list.main_session_id()?;
        self.snapshot
            .list
            .by_id
            .get(main)
            .filter(|summary| summary.blank)
            .map(|summary| summary.id.clone())
    }

    fn ordering_inputs(&self) -> OrderingInputs<'_> {
        OrderingInputs {
            list: &self.snapshot.list,
            order_by: self.snapshot.order_by,
            session_order_by_account: &self.snapshot.session_order_by_account,
            row_state: self.row_state(),
            current_blank: self.current_blank(),
        }
    }

    /// Workspaces with browser-projected session order applied.
    fn ordered_workspaces(&self) -> Vec<WorkspaceView> {
        let inputs = self.ordering_inputs();
        self.snapshot
            .workspaces
            .iter()
            .map(|workspace| {
                let mut ordered = workspace.clone();
                ordered.session_ids = ordered_workspace_sessions(workspace, &inputs);
                ordered
            })
            .collect()
    }

    fn ordered_ungrouped(&self) -> Vec<SessionId> {
        let inputs = self.ordering_inputs();
        let members = ungrouped_member_ids(&self.snapshot.list, &self.snapshot.workspaces);
        ordered_ungrouped_sessions(&members, &inputs)
    }

    fn ordered_flat(&self) -> Vec<SessionId> {
        ordered_flat_sessions(&self.ordering_inputs())
    }

    fn active_orders(&self) -> HashMap<String, Vec<SessionId>> {
        active_session_orders(
            &self.ordered_workspaces(),
            &self.ordered_ungrouped(),
            &self.ordered_flat(),
        )
    }

    /// Derive the tree projection exactly as the component body does.
    fn derive_tree(&self) -> TreeProjection {
        let workspaces = self.ordered_workspaces();
        let nest = self.snapshot.group_by == SessionGroupBy::WorkspaceTree;
        let parents = workspace_parents(&workspaces, nest);
        let expanded = expanded_groups(&workspaces, &self.snapshot.group_expansion, &parents);
        let ungrouped = self.ordered_ungrouped();
        let groups = derive_groups(
            &self.snapshot.list,
            &workspaces,
            &self.row_state(),
            &self.snapshot.statuses,
            &TreeView {
                expanded_groups: expanded,
                ungrouped_order: Some(ungrouped.clone()),
            },
        );
        let children = children_by_parent(&groups, &parents);
        let roots = children.get(&None).cloned().unwrap_or_default();
        TreeProjection {
            workspaces,
            parents,
            groups,
            children,
            roots,
            ungrouped,
        }
    }

    fn group_map(groups: &[GroupNode]) -> HashMap<&str, &GroupNode> {
        groups
            .iter()
            .map(|group| (group.key.as_str(), group))
            .collect()
    }

    // ---- watermark raising -------------------------------------------------

    /// Raise watermarks monotonically for attention-bearing rows and the
    /// reveal target. Mirroring the during-render raise, this converges in one
    /// pass because raising never lowers a mark.
    fn sync_watermarks(&mut self) {
        let tree = self.derive_tree();
        let active_groups: HashSet<&str> =
            tree.groups.iter().map(|group| group.key.as_str()).collect();
        self.watermarks
            .drop_matching(|key| !active_groups.contains(key));
        if self.snapshot.group_by == SessionGroupBy::Flat {
            return;
        }
        let current = self.current_session();
        let reveal = self.chrome.reveal_session_id().cloned();
        let reveal_group = compute_reveal_group(
            &tree.workspaces,
            reveal.as_ref(),
            self.snapshot.workspace_ready,
        );
        let folded: HashSet<&str> = tree
            .groups
            .iter()
            .filter(|group| !group.expanded)
            .map(|group| group.key.as_str())
            .collect();
        let mut required: HashMap<String, u32> = HashMap::new();
        for group in &tree.groups {
            if under_folded_ancestor(&group.key, &folded, &tree.parents) {
                continue;
            }
            let baseline = SESSION_WATERMARK_BASE.max(required_watermark(
                &group.sessions,
                current.as_ref(),
                if group.key == reveal_group.as_deref().unwrap_or("\u{1}never") {
                    reveal.as_ref()
                } else {
                    None
                },
            ));
            required.insert(group.key.clone(), baseline);
        }
        self.watermarks.raise_required(&required);
    }

    // ---- remote search debounce --------------------------------------------

    /// The debounce effect: an empty query resets immediately; a non-empty
    /// query commits Loading synchronously and schedules the Host request after
    /// [`SEARCH_DEBOUNCE_MS`].
    fn sync_remote_search(&mut self, cx: &mut Context<Self>) {
        let normalized = self.chrome.normalized_query();
        if normalized == self.remote_input {
            return;
        }
        self.remote_input = normalized.clone();
        self.search_generation = self.search_generation.wrapping_add(1);
        if normalized.is_empty() {
            self.remote = RemoteSearchState::idle();
            return;
        }
        self.remote = RemoteSearchState::loading(normalized.clone());
        let generation = self.search_generation;
        cx.spawn(async move |view, cx| {
            Timer::after(Duration::from_millis(SEARCH_DEBOUNCE_MS)).await;
            let _ = view.update(cx, |this, cx| {
                if this.search_generation == generation {
                    cx.emit(WorkspaceBrowserEvent::RemoteSearchRequested(normalized));
                }
            });
        })
        .detach();
    }

    // ---- drag commits -------------------------------------------------------

    fn commit_session_drag(&mut self, active: DragState, over: DragOver, cx: &mut Context<Self>) {
        self.drag = None;
        let tree = self.derive_tree();
        let Some(group) = tree.groups.iter().find(|g| g.key == active.account_key) else {
            cx.notify();
            return;
        };
        if over.id == active.session_id {
            cx.notify();
            return;
        }
        let account_session_ids = if active.account_key == UNGROUPED_KEY {
            tree.ungrouped.clone()
        } else {
            match tree
                .workspaces
                .iter()
                .find(|workspace| workspace.workspace_id == active.account_key)
            {
                Some(workspace) => workspace.session_ids.clone(),
                None => {
                    cx.notify();
                    return;
                }
            }
        };
        let watermark = self.watermarks.watermark_for(&group.key);
        let rendered = watermark_rows(&group.sessions, watermark).rows;
        if let Some(next_order) =
            session_drag_order(&account_session_ids, &rendered, &active, &over)
        {
            cx.emit(WorkspaceBrowserEvent::SetSessionOrder {
                account_key: active.account_key.clone(),
                order: next_order,
            });
        }
        cx.notify();
    }

    fn commit_workspace_drag(
        &mut self,
        active: WorkspaceDragState,
        over: WorkspaceDragOver,
        cx: &mut Context<Self>,
    ) {
        self.workspace_drag = None;
        let tree = self.derive_tree();
        let owner = tree.parents.get(&active.workspace_id).cloned().flatten();
        let siblings: Vec<WorkspaceId> = tree
            .workspaces
            .iter()
            .filter(|workspace| {
                tree.parents.get(&workspace.workspace_id).cloned().flatten() == owner
            })
            .map(|workspace| workspace.workspace_id.clone())
            .collect();
        if let crate::units::u165c::drag::WorkspaceDropResolution::InsertBefore { anchor } =
            resolve_workspace_drop(&siblings, &active, &over)
        {
            cx.emit(WorkspaceBrowserEvent::InsertWorkspaceBefore {
                workspace_id: active.workspace_id.clone(),
                anchor,
            });
        }
        cx.notify();
    }

    // ---- search gestures ----------------------------------------------------

    fn apply_chrome_effects(
        &mut self,
        effects: crate::units::u165c::browser_state::ChromeEffects,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if effects.close_add_workspace {
            cx.emit(WorkspaceBrowserEvent::CloseAddWorkspace);
        }
        if effects.expand_sidebar {
            cx.emit(WorkspaceBrowserEvent::ExpandSidebar);
        }
        if effects.blur_search {
            window.blur();
        }
        if effects.focus_search {
            let input = self.search_input.clone();
            let focus = input.read(cx).focus_handle(cx);
            window.defer(cx, move |window, _| focus.focus(window));
        }
    }

    fn clear_search_text(&mut self, cx: &mut Context<Self>) {
        self.search_input.update(cx, |input, cx| {
            input.set_draft(Draft::new(""), cx);
        });
    }

    fn dismiss_search(&mut self, cx: &mut Context<Self>) {
        self.chrome.dismiss_search(self.snapshot.wide);
        self.clear_search_text(cx);
        cx.notify();
    }

    fn open_search_result(&mut self, session_id: &SessionId, cx: &mut Context<Self>) {
        if self.snapshot.archived_session_ids.contains(session_id) {
            cx.emit(WorkspaceBrowserEvent::NotifyArchivedNotOpenable);
            return;
        }
        self.chrome
            .open_search_result(session_id, self.snapshot.wide);
        self.clear_search_text(cx);
        cx.emit(WorkspaceBrowserEvent::OpenSession(session_id.clone()));
        cx.notify();
    }

    fn guarded_open(&self, session_id: &SessionId, cx: &mut Context<Self>) {
        if self.snapshot.archived_session_ids.contains(session_id) {
            cx.emit(WorkspaceBrowserEvent::NotifyArchivedNotOpenable);
        } else {
            cx.emit(WorkspaceBrowserEvent::OpenSession(session_id.clone()));
        }
    }

    // ---- rendering ----------------------------------------------------------

    fn tooltip_text(text: SharedString) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView {
        move |_, cx| cx.new(|_| BrowserTooltip(text.clone())).into()
    }

    fn header_icon_button(
        id: &'static str,
        glyph: &'static str,
        glyph_size: f32,
        label: SharedString,
        focus: &FocusHandle,
        rail: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let size = if rail { 36.0 } else { 28.0 };
        let p = cx.theme().palette;
        let hover = p.alias_interactive_bg_hover;
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(size))
            .rounded(px(if rail { radius::MD } else { radius::SM }))
            .cursor_pointer()
            .text_color(if rail {
                p.alias_label_primary
            } else {
                p.alias_label_secondary
            })
            .hover(move |s| s.bg(hover))
            .track_focus(focus)
            .focus_ring_inset(cx)
            .tooltip(Self::tooltip_text(label))
            .child(icon(glyph).size(glyph_size))
    }

    fn render_section_header(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = cx.theme().palette;
        let copy = self.copy;
        let wide = self.snapshot.wide;
        let expanded = self.chrome.search_expanded();
        let rail = !wide;
        let spacing_motion = wide && self.chrome.spacing_motion();
        let mut header = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_end()
            .gap(px(if rail { 0.0 } else { 4.0 }))
            .h(px(36.0))
            .pl(px(if rail { 0.0 } else { sidebar::ROW_PADDING }))
            .mb(px(if rail { 12.0 } else { 0.0 }))
            .rounded(px(radius::MD))
            .overflow_hidden()
            .text_color(p.alias_label_tertiary);
        if wide && !expanded {
            // `.sectionHeader:not(:has(.searchExpanded))` — 1px right padding.
            header = header.pr(px(1.0));
        }
        let _ = spacing_motion;
        if wide {
            // Section label: collapses away as the search expands.
            let label_text = if self.snapshot.group_by == SessionGroupBy::Flat {
                copy.t("section.sessions")
            } else {
                copy.t("section.workspaces")
            };
            header = header.child(
                div()
                    .flex_none()
                    .max_w(if expanded { px(0.0) } else { px(f32::MAX) })
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .line_height(px(20.0))
                    .when(expanded, |label| label.mr(px(-4.0)))
                    .when(!expanded, |label| label.child(label_text)),
            );
            header = header.child(self.render_search_slot(cx));
        }
        // Trailing actions: hidden while the search is expanded (wide only).
        let hidden = wide && expanded;
        let view_options = Self::header_icon_button(
            "view-options",
            "sliders-two-outline",
            16.0,
            copy.t("viewOptions.label"),
            &self.view_options_focus.clone(),
            rail,
            cx,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.menu_open = !this.menu_open;
            cx.notify();
        }));
        let mut actions = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .overflow_hidden()
            .max_w(if hidden { px(0.0) } else { px(60.0) });
        if wide {
            actions = actions.child(view_options);
        }
        if self.snapshot.directory_flow_available {
            let add = Self::header_icon_button(
                "workspace-add",
                "project-add-outline",
                if wide { 16.0 } else { 18.0 },
                copy.t("workspace.add"),
                &self.add_focus.clone(),
                rail,
                cx,
            )
            .on_click(cx.listener(|_, _, _, cx| {
                cx.emit(WorkspaceBrowserEvent::RequestAddWorkspace);
            }));
            actions = actions.child(add);
        }
        header = header.child(actions);
        header.into_any_element()
    }

    fn render_search_slot(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = cx.theme().palette;
        let copy = self.copy;
        let expanded = self.chrome.search_expanded();
        let input = self.search_input.clone();
        // The search pill: collapsed it is a 28px icon button; expanded it grows
        // to fill the room between title and actions with a border.
        let search_button = Self::header_icon_button(
            "search-button",
            "search-outline",
            if expanded { 11.0 } else { 14.0 },
            copy.t("search"),
            &self.search_button_focus.clone(),
            false,
            cx,
        )
        .on_click(cx.listener(|_, _, _, cx| {
            cx.emit(WorkspaceBrowserEvent::RequestSearch);
        }));
        let mut pill = div()
            .id("search-pill")
            .flex()
            .flex_none()
            .items_center()
            .w_full()
            .h(px(if expanded { 32.0 } else { 28.0 }))
            .rounded(px(if expanded { radius::MD } else { radius::SM }))
            .cursor_text()
            .overflow_hidden()
            .text_color(if expanded {
                p.alias_label_tertiary
            } else {
                p.alias_label_secondary
            })
            .when(expanded, |pill| {
                pill.border(px(0.5))
                    .border_color(p.alias_border_l4)
                    .pr(px(4.0))
            })
            .on_click(cx.listener(|this, _, window, cx| {
                let effects = this.chrome.activate_search(this.snapshot.wide);
                this.apply_chrome_effects(effects, window, cx);
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                // Escape inside the input: empty the query and collapse.
                if event.keystroke.key == "escape" && !event.is_held {
                    this.dismiss_search(cx);
                    cx.stop_propagation();
                }
            }))
            .child(search_button);
        // The input is invisible (but mounted) while collapsed.
        if expanded {
            pill = pill.child(div().flex_1().min_w_0().ml(px(-2.0)).child(input));
            let clear = div()
                .id("search-clear")
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(24.0))
                .rounded(px(radius::SM))
                .cursor_pointer()
                .text_color(p.alias_label_secondary)
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .track_focus(&self.clear_focus)
                .focus_ring_inset(cx)
                .tooltip(Self::tooltip_text(copy.t("search.clear")))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.dismiss_search(cx);
                    cx.stop_propagation();
                }))
                .child(icon("close-fill").size(14.0));
            pill = pill.child(clear);
        }
        div()
            .flex_1()
            .min_w_0()
            .max_w(if expanded { px(f32::MAX) } else { px(28.0) })
            .flex()
            .items_center()
            .child(pill)
            .into_any_element()
    }

    /// The collapsed rail keeps search as its own 36px control.
    fn render_rail_search(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let copy = self.copy;
        let p = cx.theme().palette;
        let button = Self::header_icon_button(
            "rail-search",
            "search-outline",
            18.0,
            copy.t("search"),
            &self.search_button_focus.clone(),
            true,
            cx,
        )
        .on_click(cx.listener(|_, _, _, cx| {
            cx.emit(WorkspaceBrowserEvent::RequestSearch);
        }));
        let _ = p;
        div()
            .flex()
            .items_center()
            .size(px(36.0))
            .mb(px(12.0))
            .rounded(px(radius::MD))
            .child(button)
            .into_any_element()
    }

    fn render_view_options_menu(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = cx.theme().palette;
        let copy = self.copy;
        let selected: HashSet<&'static str> = [
            group_by_menu_id(self.snapshot.group_by),
            order_by_menu_id(self.snapshot.order_by),
            archived_filter_menu_id(self.snapshot.archived_filter),
        ]
        .into_iter()
        .collect();
        let mut list = div()
            .id("view-options-menu")
            .flex()
            .flex_col()
            .min_w(px(200.0))
            .py(px(4.0))
            .rounded(px(radius::MD))
            .bg(p.alias_bg_layer_2)
            .border(px(0.5))
            .border_color(p.alias_border_l3)
            .shadow(cx.theme().elevation_soft(p.alias_border_l2));
        for row in view_menu_rows() {
            match row {
                ViewMenuRow::Separator => {
                    list = list.child(
                        div()
                            .h(px(1.0))
                            .mx(px(8.0))
                            .my(px(4.0))
                            .bg(p.alias_border_l3),
                    );
                }
                ViewMenuRow::Label(_) => {
                    let key = view_menu_label_key(row).unwrap_or("");
                    list = list.child(
                        div()
                            .px(px(12.0))
                            .pt(px(6.0))
                            .pb(px(2.0))
                            .text_size(px(11.0))
                            .line_height(px(16.0))
                            .text_color(p.alias_label_caption)
                            .child(copy.t(key)),
                    );
                }
                ViewMenuRow::Item(id) => {
                    let key = view_menu_label_key(row).unwrap_or("");
                    let glyph = view_menu_icon(row);
                    let is_selected = selected.contains(id);
                    let id_owned = (*id).to_owned();
                    let hover = p.alias_interactive_bg_hover;
                    list = list.child(
                        div()
                            .id(SharedString::from(format!("menu-{id}")))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .h(px(28.0))
                            .px(px(12.0))
                            .cursor_pointer()
                            .text_size(px(13.0))
                            .line_height(px(18.0))
                            .text_color(p.alias_label_primary)
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.menu_open = false;
                                match interpret_menu_selection(&id_owned) {
                                    Some(ViewMenuPick::Group(mode)) => {
                                        cx.emit(WorkspaceBrowserEvent::SetGroupBy(mode));
                                    }
                                    Some(ViewMenuPick::Order(mode)) => {
                                        cx.emit(WorkspaceBrowserEvent::SetOrderBy(mode));
                                    }
                                    Some(ViewMenuPick::ArchivedFilter(filter)) => {
                                        cx.emit(WorkspaceBrowserEvent::SetArchivedFilter(filter));
                                    }
                                    None => {}
                                }
                                cx.notify();
                            }))
                            .child(div().flex_none().w(px(16.0)).children(glyph.map(|glyph| {
                                icon(glyph).size(14.0).color(p.alias_label_secondary)
                            })))
                            .child(div().flex_1().min_w_0().child(copy.t(key)))
                            .children(is_selected.then(|| {
                                icon("check-outline")
                                    .size(14.0)
                                    .color(p.alias_label_secondary)
                            })),
                    );
                }
            }
        }
        // Anchored at the trailing end of the header, overlaying the list
        // (the web version uses a portal because the header clips overflow).
        // The full-region backdrop closes the menu on any outside click while
        // staying below the menu card itself in paint order.
        div()
            .absolute()
            .inset_0()
            .child(
                div()
                    .id("view-options-backdrop")
                    .absolute()
                    .inset_0()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.menu_open = false;
                        cx.notify();
                    })),
            )
            .child(div().absolute().top(px(36.0)).right(px(0.0)).child(list))
            .into_any_element()
    }

    // ---- session rows -------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn render_session_row(
        &mut self,
        node: &SessionNode,
        depth: usize,
        current: Option<&SessionId>,
        reveal: Option<&SessionId>,
        group_key: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = cx.theme().palette;
        let copy = self.copy;
        let selected = current == Some(&node.id);
        let id = node.id.clone();
        let title = if node.title.is_empty() {
            if node.blank {
                copy.t("session.new")
            } else {
                copy.t("session.untitled")
            }
        } else {
            SharedString::from(node.title.clone())
        };
        let row_id = SharedString::from(format!("session:{}", node.id));
        let mut row = div()
            .id(row_id)
            .flex()
            .flex_none()
            .relative()
            .w_full()
            .h(px(ROW_HEIGHT))
            .items_center()
            .min_w_0()
            .mt(px(ROW_GAP))
            .rounded(px(radius::SM))
            .cursor_pointer()
            .pl(px(
                sidebar::ROW_PADDING - view_ring_inset() + TREE_INDENT * depth as f32
            ))
            .pr(px(9.0))
            .gap(px(sidebar::LABEL_GAP))
            .text_size(px(sidebar::FONT_SIZE))
            .line_height(px(20.0))
            .text_color(if node.archived {
                p.alias_label_caption
            } else {
                p.alias_label_primary
            })
            .hover(move |s| s.bg(p.alias_interactive_bg_hover));
        if selected {
            row = row.bg(p.alias_interactive_bg_hover);
        }
        // Leading slot: activity marker.
        let activity = activity_of(node);
        row = row.child(
            div()
                .flex()
                .flex_none()
                .w(px(16.0))
                .h(px(20.0))
                .items_center()
                .justify_center()
                .children(
                    (!node.blank && !node.archived)
                        .then(|| activity_marker(activity, cx))
                        .flatten(),
                ),
        );
        row = row.child(
            dsh_ui_prelude::components::truncated(title)
                .flex_1()
                .mr(px(6.0)),
        );
        if !node.blank {
            let action_id = node.id.clone();
            let archived = node.archived;
            row = row.child(
                div()
                    .id(SharedString::from(format!("archive:{}", node.id)))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(20.0))
                    .rounded(px(radius::XS))
                    .cursor_pointer()
                    .text_color(p.alias_label_tertiary)
                    .hover(move |s| s.text_color(p.alias_label_primary))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        if archived {
                            cx.emit(WorkspaceBrowserEvent::UnarchiveSession(action_id.clone()));
                        } else {
                            cx.emit(WorkspaceBrowserEvent::ArchiveSession(action_id.clone()));
                        }
                    }))
                    .child(
                        icon(if node.archived {
                            "unarchive-outline"
                        } else {
                            "archive-outline"
                        })
                        .size(14.0),
                    ),
            );
        }
        if !node.blank && !node.archived {
            let pin_id = node.id.clone();
            let pinned = node.pinned;
            row = row.child(
                div()
                    .id(SharedString::from(format!("pin:{}", node.id)))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(20.0))
                    .rounded(px(radius::XS))
                    .cursor_pointer()
                    .text_color(if pinned {
                        p.alias_label_primary_bluish
                    } else {
                        p.alias_label_tertiary
                    })
                    .hover(move |s| s.text_color(p.alias_label_primary))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        if pinned {
                            cx.emit(WorkspaceBrowserEvent::UnpinSession(pin_id.clone()));
                        } else {
                            cx.emit(WorkspaceBrowserEvent::PinSession(pin_id.clone()));
                        }
                    }))
                    .child(icon(if pinned { "pin-fill" } else { "pin-outline" }).size(14.0)),
            );
        }
        if !node.blank && node.pinned && !node.archived {
            row = row.child(
                div()
                    .flex()
                    .flex_none()
                    .w(px(16.0))
                    .h(px(20.0))
                    .items_center()
                    .justify_center()
                    .child(icon("pin-fill").size(14.0).color(p.alias_label_caption)),
            );
        }
        // Activation: open, with the archived guard. Double-click renames.
        row = row.on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
            if event.is_keyboard() {
                return;
            }
            let double =
                matches!(event, gpui::ClickEvent::Mouse(mouse) if mouse.down.click_count >= 2);
            if double && !id.is_empty() {
                let current_title = this
                    .snapshot
                    .list
                    .by_id
                    .get(&id)
                    .and_then(|summary: &SessionSummary| summary.title.clone())
                    .unwrap_or_default();
                cx.emit(WorkspaceBrowserEvent::RenameSessionRequest {
                    session_id: id.clone(),
                    current_title,
                });
                return;
            }
            this.guarded_open(&id, cx);
        }));
        // Reveal: scroll into view once when this row is the reveal target.
        if reveal == Some(&node.id) {
            let reveal_id = node.id.clone();
            row = row.on_mouse_move(cx.listener(move |this, _, _, _cx| {
                // Painted rows of the reveal target acknowledge once; the cheap
                // mouse-move hook doubles as the post-mount signal because a
                // revealed row is always painted under the pointer flow.
                this.chrome.acknowledge_reveal(&reveal_id);
            }));
        }
        // Context menu: secondary click opens the structured Session menu
        // for this row; entries dispatch as plain intents.
        if !node.blank {
            let menu_target = node.id.clone();
            row = row.on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| {
                    this.session_menu = Some(menu_target.clone());
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
            if self.session_menu.as_deref() == Some(node.id.as_str()) {
                row = row.child(self.render_session_menu(node, cx));
            }
        }
        // Drag start: press on the row body, moved past the threshold.
        let drag_account = group_key.to_owned();
        let drag_id = node.id.clone();
        let drag_pinned = node.pinned;
        if !node.blank {
            row = row.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, _cx| {
                    if event.click_count > 1 {
                        return;
                    }
                    this.pending_drag = Some(PendingDrag {
                        account_key: drag_account.clone(),
                        session_id: drag_id.clone(),
                        pinned: drag_pinned,
                        origin_y: f32::from(event.position.y),
                    });
                }),
            );
        }
        // Insertion marker halves while a compatible session drag is active.
        if let Some(active) = self.drag.clone() {
            let compatible = active.account_key == group_key && active.pinned == node.pinned;
            if compatible {
                let marker = active
                    .over
                    .as_ref()
                    .filter(|over| over.id == node.id)
                    .map(|over| over.half);
                row = row.children(self.drop_zones(
                    marker,
                    DropZoneTarget::Session {
                        node_id: node.id.clone(),
                        blank: node.blank,
                    },
                    cx,
                ));
            }
        }
        row.into_any_element()
    }

    /// Two half-height hover zones computing the insertion half without any
    /// bounds measurement, plus the marker line for the active half.
    fn drop_zones(
        &self,
        marker: Option<DropHalf>,
        target: DropZoneTarget,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let p = cx.theme().palette;
        let mut zones = Vec::new();
        for half in [DropHalf::Before, DropHalf::After] {
            let target_clone = target.clone();
            let mut zone = div()
                .id(SharedString::from(format!(
                    "zone-{}-{}",
                    target.id(),
                    if half == DropHalf::Before {
                        "top"
                    } else {
                        "bottom"
                    }
                )))
                .absolute()
                .left_0()
                .right_0()
                .h(relative(0.5));
            zone = if half == DropHalf::Before {
                zone.top_0()
            } else {
                zone.bottom_0()
            };
            zone = zone.on_mouse_move(cx.listener(move |this, _, _, cx| {
                this.hover_drop_zone(&target_clone, half);
                cx.notify();
            }));
            if marker == Some(half) {
                // The 12px insertion strip: chevron pair + 2px rule in the
                // business-primary color. GPUI has no multi-gradient paint, so
                // the rule carries the marker on its own.
                let bar_top = half == DropHalf::Before;
                zones.push(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .h(px(2.0))
                        .when(bar_top, |bar| bar.top(px(-1.0)))
                        .when(!bar_top, |bar| bar.bottom(px(-1.0)))
                        .bg(p.alias_state_business_primary)
                        .into_any_element(),
                );
            }
            zones.push(zone.into_any_element());
        }
        zones
    }

    fn hover_drop_zone(&mut self, target: &DropZoneTarget, half: DropHalf) {
        match target {
            DropZoneTarget::Session { node_id, blank } => {
                let half = normalize_half(*blank, half);
                if let Some(active) = &mut self.drag {
                    active.over = Some(DragOver {
                        id: node_id.clone(),
                        half,
                    });
                }
            }
            DropZoneTarget::Workspace { workspace_id } => {
                if let Some(active) = &mut self.workspace_drag {
                    active.over = Some(WorkspaceDragOver {
                        id: workspace_id.clone(),
                        half,
                    });
                }
            }
        }
    }

    // ---- groups --------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn render_group(
        &mut self,
        key: &str,
        depth: usize,
        tree: &TreeProjection,
        current: Option<&SessionId>,
        current_ancestors: &HashSet<String>,
        reveal: Option<&SessionId>,
        reveal_group: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let groups = Self::group_map(&tree.groups);
        let Some(group) = groups.get(key).copied() else {
            return div().into_any_element();
        };
        let p = cx.theme().palette;
        let copy = self.copy;
        let watermark = self.watermarks.watermark_for(&group.key);
        let baseline = SESSION_WATERMARK_BASE as f64;
        let collapsed = watermark_rows(&group.sessions, baseline);
        let visible: WatermarkedRows = watermark_rows(&group.sessions, watermark);
        let sessions_expanded = visible.sessions_expanded();
        let mut section =
            div()
                .flex()
                .flex_col()
                .relative()
                .mt(px(if depth == 0 { 4.0 } else { ROW_GAP }));
        // Workspace header row.
        section = section.child(self.render_workspace_row(
            group,
            depth,
            tree,
            current_ancestors.contains(&group.key),
            cx,
        ));
        // Workspace insertion zones across the whole section (header +
        // descendants + sessions), matching the web drop target.
        if let Some(active) = self.workspace_drag.clone() {
            let compatible = active.workspace_id != group.key
                && tree.parents.get(&active.workspace_id).cloned().flatten()
                    == tree.parents.get(&group.key).cloned().flatten();
            if compatible && group.workspace_id.is_some() {
                let workspace_id = group.workspace_id.clone().unwrap_or_default();
                let marker = active
                    .over
                    .as_ref()
                    .filter(|over| over.id == workspace_id)
                    .map(|over| over.half);
                section = section.children(self.drop_zones(
                    marker,
                    DropZoneTarget::Workspace { workspace_id },
                    cx,
                ));
            }
        }
        if group.expanded {
            // Descendant workspaces first, then own session rows.
            let child_keys = tree
                .children
                .get(&Some(group.key.clone()))
                .cloned()
                .unwrap_or_default();
            if !child_keys.is_empty() {
                let mut children_frame = div().flex().flex_col();
                for child in &child_keys {
                    children_frame = children_frame.child(self.render_group(
                        child,
                        depth + 1,
                        tree,
                        current,
                        current_ancestors,
                        reveal,
                        reveal_group,
                        cx,
                    ));
                }
                section = section.child(children_frame);
            }
            for node in &visible.rows {
                section = section.child(self.render_session_row(
                    node,
                    depth + 1,
                    current,
                    reveal.filter(|id| reveal_group == Some(group.key.as_str()) && *id == &node.id),
                    &group.key,
                    cx,
                ));
            }
            if collapsed.hidden_count > 0 {
                let label = if sessions_expanded {
                    copy.t("sessions.collapse")
                } else {
                    copy.t_with(
                        "sessions.expand",
                        &[("n", visible.hidden_count.to_string().as_str())],
                    )
                };
                let key_owned = group.key.clone();
                let indent = sidebar::ROW_PADDING
                    + 16.0
                    + sidebar::LABEL_GAP
                    + TREE_INDENT * (depth + 1) as f32;
                section = section.child(
                    div()
                        .id(SharedString::from(format!("overflow:{}", group.key)))
                        .w_full()
                        .h(px(28.0))
                        .flex()
                        .items_center()
                        .rounded(px(radius::SM))
                        .pl(px(indent))
                        .pr(px(sidebar::ROW_PADDING))
                        .cursor_pointer()
                        .text_size(px(12.0))
                        .text_color(p.alias_label_tertiary)
                        .hover(move |s| s.text_color(p.alias_label_secondary))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let tree = this.derive_tree();
                            let groups = Self::group_map(&tree.groups);
                            if let Some(group) = groups.get(key_owned.as_str()) {
                                let watermark = this.watermarks.watermark_for(&group.key);
                                let visible = watermark_rows(&group.sessions, watermark);
                                this.watermarks.overflow_click(&key_owned, &visible);
                            }
                            cx.notify();
                        }))
                        .child(label),
                );
            }
        }
        let _ = p;
        section.into_any_element()
    }

    fn render_workspace_row(
        &mut self,
        group: &GroupNode,
        depth: usize,
        tree: &TreeProjection,
        contains_current_descendant: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = cx.theme().palette;
        let key = group.key.clone();
        let toggle_key = key.clone();
        let create_key = key.clone();
        let expanded = group.expanded;
        let is_workspace = group.workspace_id.is_some();
        let title = if is_workspace {
            SharedString::from(group.label.clone())
        } else {
            self.copy.t("group.ungrouped")
        };
        let mut row = div()
            .id(SharedString::from(format!("workspace:{}", group.key)))
            .flex()
            .flex_none()
            .w_full()
            .h(px(ROW_HEIGHT))
            .items_center()
            .min_w_0()
            .rounded(px(radius::SM))
            .cursor_pointer()
            .pl(px(
                sidebar::ROW_PADDING - view_ring_inset() + TREE_INDENT * depth as f32
            ))
            .pr(px(9.0))
            .gap(px(sidebar::LABEL_GAP))
            .text_size(px(sidebar::FONT_SIZE))
            .line_height(px(20.0))
            .text_color(p.alias_label_primary)
            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                if event.is_keyboard() {
                    return;
                }
                // Collapsing drops the watermarks of the group and every
                // descendant so a later expand restarts at the base page.
                if expanded {
                    let tree = this.derive_tree();
                    let root = toggle_key.clone();
                    this.watermarks
                        .drop_matching(|key| within_group(key, &root, &tree.parents));
                }
                cx.emit(WorkspaceBrowserEvent::SetGroupExpanded {
                    key: toggle_key.clone(),
                    expanded: !expanded,
                });
            }));
        let glyph = if expanded {
            "folder-open"
        } else {
            "folder-close"
        };
        let color = if group.contains_current || contains_current_descendant {
            p.alias_state_business_primary
        } else {
            p.alias_label_tertiary
        };
        row = row.child(
            div()
                .flex()
                .flex_none()
                .w(px(16.0))
                .h(px(20.0))
                .items_center()
                .justify_center()
                .child(icon(glyph).size(16.0).color(color)),
        );
        row = row.child(dsh_ui_prelude::components::truncated(title).flex_1());
        if group.session_count > 0 {
            let count_key = if group.session_count == 1 {
                "sessions.count.one"
            } else {
                "sessions.count.other"
            };
            row = row.child(
                dsh_ui_prelude::components::truncated(self.copy.t_with(
                    count_key,
                    &[("n", group.session_count.to_string().as_str())],
                ))
                .text_size(px(10.0))
                .line_height(px(16.0))
                .text_color(p.alias_label_tertiary),
            );
        }
        // Workspace drag start.
        if let Some(workspace_id) = group.workspace_id.clone() {
            let compatible_drag = self
                .workspace_drag
                .as_ref()
                .is_some_and(|active| active.workspace_id != workspace_id);
            let _ = compatible_drag;
            row = row.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, _cx| {
                    if event.click_count > 1 {
                        return;
                    }
                    this.pending_workspace_drag = Some(PendingWorkspaceDrag {
                        workspace_id: workspace_id.clone(),
                        origin_y: f32::from(event.position.y),
                    });
                }),
            );
            // New-session affordance on the workspace row.
            let wid = group.workspace_id.clone().unwrap_or_default();
            let new_label = self.copy.t("session.new");
            row = row.child(
                div()
                    .id(SharedString::from(format!("new-in:{}", group.key)))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(20.0))
                    .rounded(px(radius::XS))
                    .cursor_pointer()
                    .text_color(p.alias_label_tertiary)
                    .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                    .tooltip(Self::tooltip_text(new_label))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(WorkspaceBrowserEvent::SetGroupExpanded {
                            key: create_key.clone(),
                            expanded: true,
                        });
                        cx.emit(WorkspaceBrowserEvent::StartSession(wid.clone()));
                        cx.stop_propagation();
                    }))
                    .child(icon("plus-outline").size(12.0)),
            );
        }
        let _ = tree;
        row.into_any_element()
    }

    /// The structured Session context menu of `session-actions/context-menus.tsx`,
    /// anchored to the row the secondary click landed on. The access map mirrors
    /// the endpoints the native shell wires: reading marks stay absent until the
    /// session-status seam lands, exactly like a refused access snapshot.
    fn render_session_menu(&self, node: &SessionNode, cx: &mut Context<Self>) -> AnyElement {
        let p = cx.theme().palette;
        let copy = self.copy;
        let access: std::collections::HashMap<String, bool> = [
            "workspace/pinSession",
            "workspace/unpinSession",
            "workspace/archiveSession",
            "workspace/unarchiveSession",
            "session/rename",
            "session/fork",
        ]
        .iter()
        .map(|endpoint| ((*endpoint).to_string(), true))
        .collect();
        let context = SessionMenuContext {
            pinned: node.pinned,
            archived: node.archived,
            access,
            unread: node.completed,
            reading_ready: false,
        };
        let items = resolve_session_menu(&context, copy);
        let mut list = div()
            .id(SharedString::from(format!("session-menu:{}", node.id)))
            .flex()
            .flex_col()
            .min_w(px(180.0))
            .py(px(4.0))
            .rounded(px(radius::MD))
            .bg(p.alias_bg_layer_2)
            .border(px(0.5))
            .border_color(p.alias_border_l3)
            .shadow(cx.theme().elevation_soft(p.alias_border_l2))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            );
        for entry in items {
            if entry.separator_before {
                list = list.child(
                    div()
                        .h(px(1.0))
                        .mx(px(8.0))
                        .my(px(4.0))
                        .bg(p.alias_border_l3),
                );
            }
            let glyph = match entry.action {
                SessionMenuAction::Pin => Some("pin-outline"),
                SessionMenuAction::Unpin => Some("pin-fill"),
                SessionMenuAction::Rename => Some("edit-outline"),
                SessionMenuAction::Fork => Some("branch-outline"),
                SessionMenuAction::CopySessionId => Some("copy-outline"),
                SessionMenuAction::Archive => Some("archive-outline"),
                SessionMenuAction::Unarchive => Some("unarchive-outline"),
                SessionMenuAction::MarkRead | SessionMenuAction::MarkUnread => None,
            };
            let session_id = node.id.clone();
            let title = node.title.clone();
            let action = entry.action;
            let disabled = entry.disabled;
            let hover = p.alias_interactive_bg_hover;
            list = list.child(
                div()
                    .id(SharedString::from(format!(
                        "session-menu-{}-{}",
                        node.id, entry.id
                    )))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .h(px(28.0))
                    .px(px(12.0))
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .text_color(if disabled {
                        p.alias_label_caption
                    } else {
                        p.alias_label_primary
                    })
                    .when(!disabled, |frame| {
                        frame
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.session_menu = None;
                                match action {
                                    SessionMenuAction::Pin => {
                                        cx.emit(WorkspaceBrowserEvent::PinSession(
                                            session_id.clone(),
                                        ));
                                    }
                                    SessionMenuAction::Unpin => {
                                        cx.emit(WorkspaceBrowserEvent::UnpinSession(
                                            session_id.clone(),
                                        ));
                                    }
                                    SessionMenuAction::Archive => {
                                        cx.emit(WorkspaceBrowserEvent::ArchiveSession(
                                            session_id.clone(),
                                        ));
                                    }
                                    SessionMenuAction::Unarchive => {
                                        cx.emit(WorkspaceBrowserEvent::UnarchiveSession(
                                            session_id.clone(),
                                        ));
                                    }
                                    SessionMenuAction::Rename => {
                                        cx.emit(WorkspaceBrowserEvent::RenameSessionRequest {
                                            session_id: session_id.clone(),
                                            current_title: title.clone(),
                                        });
                                    }
                                    SessionMenuAction::CopySessionId => {
                                        cx.emit(WorkspaceBrowserEvent::CopySessionId(
                                            session_id.clone(),
                                        ));
                                    }
                                    SessionMenuAction::Fork => {
                                        cx.emit(WorkspaceBrowserEvent::ForkSession(
                                            session_id.clone(),
                                        ));
                                    }
                                    SessionMenuAction::MarkRead | SessionMenuAction::MarkUnread => {
                                    }
                                }
                                cx.notify();
                            }))
                    })
                    .child(div().flex_none().w(px(16.0)).children(
                        glyph.map(|glyph| icon(glyph).size(14.0).color(p.alias_label_secondary)),
                    ))
                    .child(div().flex_1().min_w_0().child(entry.label.clone())),
            );
        }
        // Deferred paint lifts the card above the rows that follow it in
        // tree order; anchored keeps it inside the window while using the
        // row-end layout position as its anchor, the same composition the
        // web menu achieves with a portal at the pointer.
        gpui::deferred(
            gpui::anchored()
                .offset(gpui::point(px(0.0), px(16.0)))
                .child(list),
        )
        .into_any_element()
    }

    // ---- list bodies ----------------------------------------------------------

    fn render_empty_state(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = cx.theme().palette;
        let copy = self.copy;
        let archived_only = self.snapshot.archived_filter == ArchivedFilter::Only;
        let mut frame = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.0))
            .mt(px(80.0))
            .px(px(12.0))
            .text_color(p.alias_label_tertiary)
            .text_size(px(13.0))
            .line_height(px(20.0));
        frame = frame.child(
            div().mb(px(4.0)).text_color(p.alias_label_caption).child(
                icon(if archived_only {
                    "archive-outline"
                } else {
                    "queue-outline"
                })
                .size(24.0),
            ),
        );
        frame = frame.child(if archived_only {
            copy.t("empty.noneArchived")
        } else {
            copy.t("empty.none")
        });
        if archived_only {
            frame = frame.child(
                div()
                    .id("empty-view-others")
                    .cursor_pointer()
                    .text_color(p.alias_link)
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.emit(WorkspaceBrowserEvent::SetArchivedFilter(
                            ArchivedFilter::Default,
                        ));
                    }))
                    .child(copy.t("empty.viewOthers")),
            );
        }
        frame.into_any_element()
    }

    fn render_tree_body(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.sync_watermarks();
        let tree = self.derive_tree();
        let current = self.current_session();
        let reveal = self.chrome.reveal_session_id().cloned();
        let reveal_group = compute_reveal_group(
            &tree.workspaces,
            reveal.as_ref(),
            self.snapshot.workspace_ready,
        );
        let mut body = div().relative().flex().flex_col().flex_1().min_h_0();
        // The list-start workspace insertion strip.
        let first_root = tree.roots.first().and_then(|key| {
            Self::group_map(&tree.groups)
                .get(key.as_str())
                .and_then(|group| group.workspace_id.clone())
        });
        let at_list_start = first_root.as_ref().is_some_and(|id| {
            self.workspace_drag
                .as_ref()
                .and_then(|drag| drag.over.as_ref())
                .is_some_and(|over| over.id == *id && over.half == DropHalf::Before)
        });
        if at_list_start {
            body = body.child(
                div()
                    .absolute()
                    .top(px(-8.0))
                    .left_0()
                    .right_0()
                    .h(px(2.0))
                    .bg(cx.theme().palette.alias_state_business_primary),
            );
        }
        let mut list = div().flex().flex_col().flex_1().min_h_0().pb(px(16.0));
        if tree.groups.is_empty() {
            list = list.child(self.render_empty_state(cx));
        }
        let current_group = current
            .as_ref()
            .map(|id| crate::units::u163a::tree::owning_group_key(&tree.workspaces, id));
        let current_ancestors: HashSet<String> =
            ancestor_chain(current_group.as_deref(), &tree.parents)
                .into_iter()
                .collect();
        for root in tree.roots.clone() {
            list = list.child(self.render_group(
                &root,
                0,
                &tree,
                current.as_ref(),
                &current_ancestors,
                reveal.as_ref(),
                reveal_group.as_deref(),
                cx,
            ));
        }
        body.child(list).into_any_element()
    }

    fn render_flat_body(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let flat_ids = self.ordered_flat();
        let rows = derive_flat(
            &self.snapshot.list,
            &flat_ids,
            &self.row_state(),
            &self.snapshot.statuses,
        );
        let current = self.current_session();
        let reveal = self.chrome.reveal_session_id().cloned();
        let mut list = div().flex().flex_col().flex_1().min_h_0().pb(px(16.0));
        if rows.is_empty() {
            list = list.child(self.render_empty_state(cx));
        }
        for node in rows {
            list = list.child(self.render_session_row(
                &node,
                0,
                current.as_ref(),
                reveal.as_ref().filter(|id| **id == node.id),
                FLAT_SESSION_ORDER_KEY,
                cx,
            ));
        }
        list.into_any_element()
    }

    fn render_search_body(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = cx.theme().palette;
        let copy = self.copy;
        let query = self.chrome.normalized_query();
        let remote = self.remote.current_for(&query);
        let content = ContentSearchPage {
            items: remote.items.clone(),
            has_more: remote.has_more,
        };
        let index: TextSearchIndex<SessionSummary> = session_search_index(
            &self.snapshot.list,
            &self.snapshot.workspaces,
            &self.snapshot.archived_session_ids,
            self.snapshot.archived_filter,
        );
        let results = derive_search_results(
            &self.snapshot.list,
            &self.snapshot.workspaces,
            &query,
            &self.snapshot.archived_session_ids,
            self.snapshot.archived_filter,
            &self.snapshot.statuses,
            &content,
            self.snapshot.search_result_limit,
            &index,
        );
        let pending = remote.status == RemoteSearchStatus::Loading;
        let current = self.current_session();
        let mut list = div().flex().flex_col().flex_1().min_h_0();
        let mut tree = div().flex().flex_col();
        for result in &results.items {
            tree = tree.child(self.render_search_result_row(result, current.as_ref(), cx));
        }
        list = list.child(tree);
        if pending {
            // Two skeleton rows on an empty list, one when local matches show.
            let count = if results.items.is_empty() { 2 } else { 1 };
            let mut skeletons = div().flex().flex_col();
            for index in 0..count {
                skeletons = skeletons.child(render_skeleton_row(index, cx));
            }
            list = list.child(skeletons);
        }
        if !pending && results.items.is_empty() {
            list = list.child(
                div()
                    .px(px(12.0))
                    .py(px(16.0))
                    .text_size(px(13.0))
                    .text_color(p.alias_label_tertiary)
                    .child(copy.t("search.noMatches")),
            );
        }
        if results.has_more {
            list = list.child(
                div()
                    .px(px(12.0))
                    .py(px(10.0))
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(p.alias_label_tertiary)
                    .child(copy.t_with(
                        "search.hasMore",
                        &[("n", self.snapshot.search_result_limit.to_string().as_str())],
                    )),
            );
        }
        list.into_any_element()
    }

    fn render_search_result_row(
        &mut self,
        result: &crate::units::u163a::tree::SearchResultNode,
        current: Option<&SessionId>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = cx.theme().palette;
        let copy = self.copy;
        let selected = current == Some(&result.id);
        let id = result.id.clone();
        let title = if result.title.is_empty() {
            copy.t("session.untitled")
        } else {
            SharedString::from(result.title.clone())
        };
        let node_like = SessionNode {
            id: result.id.clone(),
            blank: false,
            pending_interaction: result.pending_interaction,
            running: result.running,
            running_subagent_count: result.running_subagent_count,
            completed: result.completed,
            failed: result.failed,
            archived: result.archived,
            ..SessionNode::default()
        };
        let activity = activity_of(&node_like);
        let mut row = div()
            .id(SharedString::from(format!("search-result:{}", result.id)))
            .flex()
            .flex_none()
            .w_full()
            .min_h(px(48.0))
            .items_center()
            .min_w_0()
            .mt(px(ROW_GAP))
            .rounded(px(radius::SM))
            .cursor_pointer()
            .px(px(sidebar::ROW_PADDING))
            .py(px(6.0))
            .gap(px(sidebar::LABEL_GAP))
            .text_size(px(sidebar::FONT_SIZE))
            .line_height(px(20.0))
            .text_color(p.alias_label_primary)
            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                if event.is_keyboard() {
                    return;
                }
                this.open_search_result(&id, cx);
            }));
        if selected {
            row = row.bg(p.alias_interactive_bg_hover);
        }
        row = row.child(
            div()
                .flex()
                .flex_none()
                .w(px(16.0))
                .h(px(20.0))
                .items_center()
                .justify_center()
                .children(
                    (!result.archived)
                        .then(|| activity_marker(activity, cx))
                        .flatten(),
                ),
        );
        let mut text = div().flex().flex_col().flex_1().min_w_0();
        text = text.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(dsh_ui_prelude::components::truncated(title).flex_1())
                .child(
                    dsh_ui_prelude::components::truncated(result.workspace.clone())
                        .max_w(relative(0.4))
                        .text_size(px(10.0))
                        .line_height(px(16.0))
                        .text_color(p.alias_label_tertiary),
                ),
        );
        if let Some(snippet) = &result.snippet {
            text = text.child(
                dsh_ui_prelude::components::truncated(snippet.clone())
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(p.alias_label_tertiary),
            );
        }
        row = row.child(text);
        // Archived results offer in-place restore.
        if result.archived {
            let restore_id = result.id.clone();
            row = row.child(
                div()
                    .id(SharedString::from(format!("unarchive:{}", result.id)))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(24.0))
                    .rounded(px(radius::SM))
                    .cursor_pointer()
                    .text_color(p.alias_label_secondary)
                    .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(WorkspaceBrowserEvent::UnarchiveSession(restore_id.clone()));
                        cx.stop_propagation();
                    }))
                    .child(icon("unarchive-outline").size(14.0)),
            );
        }
        row.into_any_element()
    }
}

#[derive(Clone)]
enum DropZoneTarget {
    Session { node_id: SessionId, blank: bool },
    Workspace { workspace_id: WorkspaceId },
}

impl DropZoneTarget {
    fn id(&self) -> String {
        match self {
            Self::Session { node_id, .. } => format!("s-{node_id}"),
            Self::Workspace { workspace_id } => format!("w-{workspace_id}"),
        }
    }
}

struct TreeProjection {
    workspaces: Vec<WorkspaceView>,
    parents: HashMap<String, Option<WorkspaceId>>,
    groups: Vec<GroupNode>,
    children: HashMap<Option<String>, Vec<String>>,
    roots: Vec<String>,
    ungrouped: Vec<SessionId>,
}

fn activity_of(node: &SessionNode) -> SessionActivityKind {
    if node.pending_interaction.is_some() {
        SessionActivityKind::Waiting
    } else if node.failed {
        SessionActivityKind::Failed
    } else if node.completed {
        SessionActivityKind::Unread
    } else if node.running || node.running_subagent_count > 0 {
        SessionActivityKind::Running
    } else {
        SessionActivityKind::Idle
    }
}

#[derive(Clone, Copy, PartialEq)]
enum SessionActivityKind {
    Idle,
    Running,
    Waiting,
    Unread,
    Failed,
}

fn activity_marker(activity: SessionActivityKind, cx: &App) -> Option<AnyElement> {
    let p = cx.theme().palette;
    let color = match activity {
        SessionActivityKind::Idle => return None,
        SessionActivityKind::Running => {
            use dsh_ui_prelude::gpui::{Animation, Transformation, radians, svg};
            use dsh_ui_prelude::icons::{IconWeight, icon_asset_path};
            use std::f32::consts::TAU;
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
        SessionActivityKind::Waiting => p.alias_state_warn_primary,
        SessionActivityKind::Unread => p.alias_state_success_primary,
        SessionActivityKind::Failed => p.alias_state_error_primary,
    };
    Some(
        div()
            .size(px(6.0))
            .rounded_full()
            .bg(color)
            .into_any_element(),
    )
}

fn render_skeleton_row(index: usize, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    let skeleton = p.alias_bg_skeleton;
    let bar = |width: f32, height: f32| {
        div()
            .w(relative(width))
            .h(px(height))
            .rounded(px(radius::XS))
            .bg(skeleton)
            .with_animation(
                SharedString::from(format!("search-skeleton-{index}")),
                gpui::Animation::new(Duration::from_millis(2000)).repeat(),
                move |bar, progress| {
                    // 0%→1, 40%→0.6, 80-100%→1: triangular opacity pulse.
                    let t = progress;
                    let opacity = if t < 0.4 {
                        1.0 - (t / 0.4) * 0.4
                    } else if t < 0.8 {
                        0.6 + ((t - 0.4) / 0.4) * 0.4
                    } else {
                        1.0
                    };
                    bar.opacity(opacity)
                },
            )
    };
    div()
        .flex()
        .items_start()
        .gap(px(sidebar::LABEL_GAP))
        .min_h(px(48.0))
        .px(px(sidebar::ROW_PADDING))
        .pt(px(6.0))
        .pb(px(7.0))
        .child(div().flex_none().size(px(16.0)).rounded_full().bg(skeleton))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(6.0))
                .child(bar(0.65, 16.0))
                .child(bar(0.9, 13.0)),
        )
        .into_any_element()
}

struct BrowserTooltip(SharedString);

impl Render for BrowserTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let p = theme.palette;
        div()
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(radius::SM))
            .bg(p.alias_button_elevated_fill)
            .shadow(theme.elevation_soft(p.alias_border_l2))
            .text_size(px(12.0))
            .line_height(px(18.0))
            .text_color(p.alias_label_primary)
            .child(self.0.clone())
    }
}

/// The focus ring clips inside animated/rounded containers (`.iconButton`
/// keeps its ring inside): the sidebar row padding compensates the ring width.
pub(crate) fn view_ring_inset() -> f32 {
    dsh_ui_prelude::metrics::focus::RING_WIDTH
}

impl Focusable for WorkspaceBrowser {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.search_input.read(cx).focus_handle(cx)
    }
}

impl Render for WorkspaceBrowser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // State commits the web component performs during render/effects.
        let effects = self.chrome.commit_search_request(
            self.snapshot.search_request,
            self.snapshot.wide,
            false,
        );
        self.apply_chrome_effects(effects, window, cx);
        self.sync_remote_search(cx);
        // Blank-pinning preservation: while the baseline is incomplete, keep
        // saved members; once ready, sync orders the blank moved in.
        if self.snapshot.list.phase == crate::units::u163a::model::SnapshotPhase::Ready
            && self.snapshot.order_by == SessionOrderBy::Manual
        {
            if let Some(blank) = self.current_blank() {
                let active = self.active_orders();
                if !self.snapshot.workspace_ready {
                    let changed = crate::units::u165c::ordering::blank_pin_preservation_changes(
                        &active,
                        &self.snapshot.session_order_by_account,
                        &blank,
                        self.snapshot.workspace_phase_ready,
                    );
                    if !changed.is_empty() {
                        cx.emit(WorkspaceBrowserEvent::SyncSessionOrders(changed));
                    }
                } else if crate::units::u165c::ordering::blank_orders_moved(
                    &active,
                    &self.snapshot.session_order_by_account,
                    &blank,
                ) {
                    cx.emit(WorkspaceBrowserEvent::SyncSessionOrders(active));
                }
            }
        }
        // Retain the rendered account keys once the workspace stream is ready.
        if self.snapshot.workspace_phase_ready {
            let mut keys = vec![UNGROUPED_KEY.to_owned(), FLAT_SESSION_ORDER_KEY.to_owned()];
            keys.extend(
                self.snapshot
                    .workspaces
                    .iter()
                    .map(|workspace| workspace.workspace_id.clone()),
            );
            cx.emit(WorkspaceBrowserEvent::RetainAccountKeys(keys));
        }
        // Auto-expand the current session's group once unless explicitly set.
        let tree = self.derive_tree();
        let current = self.current_session();
        if let Some(current) = &current {
            if self.snapshot.workspace_ready {
                let group_key =
                    crate::units::u163a::tree::owning_group_key(&tree.workspaces, current);
                if current_group_needs_expansion(
                    Some(group_key.as_str()),
                    &self.snapshot.group_expansion,
                )
                .is_some()
                {
                    cx.emit(WorkspaceBrowserEvent::SetGroupExpanded {
                        key: group_key,
                        expanded: true,
                    });
                }
            }
        }
        // Expand groups along the reveal target's chain.
        let reveal = self.chrome.reveal_session_id().cloned();
        if let Some(reveal_id) = &reveal {
            let reveal_group = compute_reveal_group(
                &tree.workspaces,
                Some(reveal_id),
                self.snapshot.workspace_ready,
            );
            for key in groups_to_expand_for_reveal(
                reveal_group.as_deref(),
                &self.snapshot.group_expansion,
                &tree.parents,
            ) {
                cx.emit(WorkspaceBrowserEvent::SetGroupExpanded {
                    key,
                    expanded: true,
                });
            }
        }
        // Rail expand-and-focus completion after the column slide.
        if self.snapshot.wide && self.chrome.search_on_expand() {
            self.expand_timer_generation = self.expand_timer_generation.wrapping_add(1);
            let generation = self.expand_timer_generation;
            cx.spawn(async move |view, cx| {
                Timer::after(Duration::from_millis(EXPAND_SLIDE_MS)).await;
                let _ = view.update(cx, |this, cx| {
                    if this.expand_timer_generation != generation {
                        return;
                    }
                    if this.snapshot.wide {
                        let effects = this.chrome.complete_search_on_expand();
                        if effects.focus_search {
                            this.pending_focus_search = true;
                        }
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        if self.pending_focus_search {
            self.pending_focus_search = false;
            let focus = self.search_input.read(cx).focus_handle(cx);
            focus.focus(window);
        }

        let wide = self.snapshot.wide;
        let searching = !self.chrome.normalized_query().is_empty();
        let p = cx.theme().palette;
        let mut root = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .text_color(p.alias_label_primary)
            // In-flight reorder gestures: pending drags promote past the
            // movement threshold; releasing commits the last marker.
            .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                let y = f32::from(event.position.y);
                if let Some(pending) = this.pending_drag.clone() {
                    if event.dragging() && (y - pending.origin_y).abs() > DRAG_THRESHOLD {
                        this.drag = Some(DragState {
                            account_key: pending.account_key.clone(),
                            session_id: pending.session_id.clone(),
                            pinned: pending.pinned,
                            over: None,
                        });
                        this.pending_drag = None;
                        cx.notify();
                    } else if !event.dragging() {
                        this.pending_drag = None;
                    }
                }
                if let Some(pending) = this.pending_workspace_drag.clone() {
                    if event.dragging() && (y - pending.origin_y).abs() > DRAG_THRESHOLD {
                        this.workspace_drag = Some(WorkspaceDragState {
                            workspace_id: pending.workspace_id.clone(),
                            over: None,
                        });
                        this.pending_workspace_drag = None;
                        cx.notify();
                    } else if !event.dragging() {
                        this.pending_workspace_drag = None;
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.pending_drag = None;
                    this.pending_workspace_drag = None;
                    let session_commit = this
                        .drag
                        .clone()
                        .and_then(|drag| drag.over.clone().map(|over| (drag, over)));
                    if let Some((drag, over)) = session_commit {
                        this.commit_session_drag(drag, over, cx);
                    } else if this.drag.is_some() {
                        this.drag = None;
                        cx.notify();
                    }
                    let workspace_commit = this
                        .workspace_drag
                        .clone()
                        .and_then(|drag| drag.over.clone().map(|over| (drag, over)));
                    if let Some((drag, over)) = workspace_commit {
                        this.commit_workspace_drag(drag, over, cx);
                    } else if this.workspace_drag.is_some() {
                        this.workspace_drag = None;
                        cx.notify();
                    }
                }),
            );
        // Any press outside the row menu dismisses it; the row secondary
        // handler stops propagation so reopening never self-dismisses.
        root = root
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.session_menu.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    if this.session_menu.take().is_some() {
                        cx.notify();
                    }
                }),
            );
        root = root.child(self.render_section_header(cx));
        if !wide {
            root = root.child(self.render_rail_search(cx));
        }
        // The list area: search results replace the list while the query is
        // non-empty; otherwise flat or grouped by the selected grouping.
        let body = if !wide {
            None
        } else if searching {
            Some(self.render_search_body(cx))
        } else if self.snapshot.group_by == SessionGroupBy::Flat {
            Some(self.render_flat_body(cx))
        } else {
            Some(self.render_tree_body(cx))
        };
        let mut list_area = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .id("workspace-list-area")
            .track_scroll(&self.scroll)
            .on_scroll_wheel(|_, window, _| window.refresh());
        if let Some(body) = body {
            list_area = list_area.child(div().flex().flex_col().flex_1().min_h_0().child(body));
        }
        root = root.child(list_area);
        if self.menu_open && wide {
            root = root.child(self.render_view_options_menu(cx));
        }
        root
    }
}
