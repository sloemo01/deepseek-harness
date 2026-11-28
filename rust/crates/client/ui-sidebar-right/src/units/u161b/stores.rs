//! Store shell over the docking kit: one surface per session.
//!
//! Every action mints the ids its intent needs, consults the kit planners,
//! applies the product settle rule, and records the whole intent as one history
//! entry. A focus or gesture that changes nothing records nothing.

use std::collections::HashMap;
use std::rc::Rc;

use dsh_client_ui_dockkit::units::u128a::{
    self as dock, DockMode, DockZone, FloatRect, History, IdMinter, LayoutOp, LayoutResult,
    LayoutState, OpenContentInput, PaneHost, PaneId, PlannedTab, SplitAxis, SplitDirection,
    SplitId, TabId, TabRecord,
};

use super::contract::{GUIDE_KIND, SidebarRightDestination, SidebarRightSeed, page_address};

/// One session's docking surface: the layout, its sequence, and the id counter.
#[derive(Clone, Debug, PartialEq)]
pub struct SurfaceState {
    pub layout: LayoutState,
    pub history: History,
    /// How many ids this surface has minted; carried so replay stays reproducible.
    pub minted: u64,
}

/// Every session's surface, keyed by session id.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SidebarRightState {
    pub by_session: HashMap<String, SurfaceState>,
}

/// What the navigation controller asks the store to open, the address already claimed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpenContentIntent {
    pub kind: String,
    pub content_id: String,
    pub title: String,
    /// Land a new tab in this pane.
    pub pane_id: Option<PaneId>,
    /// Split the target pane and put new content alone in the new pane.
    pub prefer_new_pane: Option<bool>,
    /// Land new content in this tab's place and close it in the same entry; a reveal keeps it.
    pub replace_tab: Option<TabId>,
    /// Resource tabs reveal an existing identity by default; `false` permits duplicates.
    pub reveal_if_opened: Option<bool>,
    /// Settle in this host instead, ignoring every placement field above.
    pub destination: Option<SidebarRightDestination>,
}

/// Decide whether an explicit close may remove a tab.
pub fn can_close_tab(surface: &SurfaceState, tab_id: &TabId) -> bool {
    let Some(tab) = surface.layout.tabs.get(tab_id) else {
        return false;
    };
    !(tab.kind == GUIDE_KIND && sole_docked_tab(&surface.layout, tab_id).unwrap_or(false))
}

/// Build the currently selected default tab.
fn seed_record(id: TabId, seed: &Rc<dyn Fn() -> SidebarRightSeed>) -> TabRecord {
    let initial = seed();
    TabRecord {
        id,
        kind: initial.kind.clone(),
        title: initial.title,
        content_id: page_address(&initial.kind),
    }
}

/// First tab showing `(kind, content_id)` in one host.
pub fn find_host_content_tab(
    state: &LayoutState,
    destination: SidebarRightDestination,
    content_id: &str,
    kind: &str,
) -> LayoutResult<Option<TabId>> {
    let panes: Vec<PaneId> = if destination == SidebarRightDestination::Sidebar {
        dock::dock_pane_ids(state)
    } else {
        state.floats.clone()
    };
    for pane_id in panes {
        if let Some(found) = dock::find_pane_content_tab(state, &pane_id, content_id, Some(kind))? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

/// Plan an open into an explicit host.
fn plan_open_in(
    state: &LayoutState,
    mint: &mut IdMinter,
    intent: &OpenContentIntent,
    destination: SidebarRightDestination,
) -> LayoutResult<PlannedTab> {
    let other = if destination == SidebarRightDestination::Sidebar {
        SidebarRightDestination::Float
    } else {
        SidebarRightDestination::Sidebar
    };
    let here = find_host_content_tab(state, destination, &intent.content_id, &intent.kind)?;
    let there = if here.is_none() {
        find_host_content_tab(state, other, &intent.content_id, &intent.kind)?
    } else {
        None
    };
    if destination == SidebarRightDestination::Sidebar {
        let mut ops = dock::plan_set_expanded(state, true);
        if let Some(here) = here {
            ops.push(LayoutOp::FocusTab {
                tab_id: here.clone(),
            });
            return Ok(PlannedTab { ops, tab_id: here });
        }
        let pane_id = dock::active_dock_pane_id(state)?;
        if let Some(there) = there {
            let source = dock::find_tab_pane(state, &there)?.id.clone();
            ops.extend(dock::plan_unfloat_pane(state, &source, Some(&pane_id))?);
            return Ok(PlannedTab { ops, tab_id: there });
        }
        let opened = dock::plan_open_content(
            state,
            mint,
            &OpenContentInput {
                kind: intent.kind.clone(),
                content_id: intent.content_id.clone(),
                title: intent.title.clone(),
                pane_id: Some(pane_id),
                index: None,
                reveal_if_opened: Some(false),
            },
        )?;
        ops.extend(opened.ops);
        return Ok(PlannedTab {
            ops,
            tab_id: opened.tab_id,
        });
    }
    if let Some(here) = here {
        return Ok(PlannedTab {
            ops: vec![LayoutOp::FocusTab {
                tab_id: here.clone(),
            }],
            tab_id: here,
        });
    }
    if let Some(there) = there {
        let (ops, _) = dock::plan_float_tab(state, mint, &there, None);
        return Ok(PlannedTab { ops, tab_id: there });
    }
    // A new floating tab passes through the default docked pane inside this one
    // entry, seated just after that pane's active tab.
    let pane_id = dock::active_dock_pane_id(state)?;
    let pane = dock::get_pane_node(state, &pane_id)?;
    let index = pane
        .active_tab_id
        .as_ref()
        .and_then(|active| {
            pane.tabs
                .iter()
                .position(|id| id == active)
                .map(|index| index + 1)
        })
        .unwrap_or(0);
    let opened = dock::plan_open_content(
        state,
        mint,
        &OpenContentInput {
            kind: intent.kind.clone(),
            content_id: intent.content_id.clone(),
            title: intent.title.clone(),
            pane_id: Some(pane_id),
            index: Some(index),
            reveal_if_opened: Some(false),
        },
    )?;
    let mut ops = opened.ops;
    let (float, _) = dock::plan_float_tab(state, mint, &opened.tab_id, None);
    ops.extend(float);
    Ok(PlannedTab {
        ops,
        tab_id: opened.tab_id,
    })
}

/// The surface a session starts with: collapsed, one pane, no tabs.
pub fn create_surface() -> SurfaceState {
    let mut mint = IdMinter::new(0);
    let layout = dock::create_initial_state(&mut mint, None, DockMode::Push);
    SurfaceState {
        minted: max_layout_id(&layout).unwrap_or(0),
        layout,
        history: History::default(),
    }
}

/// The tab showing `kind`'s page in a pane, if any.
fn pane_page(state: &LayoutState, pane_id: &PaneId, kind: &str) -> LayoutResult<Option<TabId>> {
    dock::find_pane_content_tab(state, pane_id, &page_address(kind), Some(kind))
}

/// The kind whose page a tab shows, or `None` for a resource tab.
fn page_kind(state: &LayoutState, tab_id: &TabId) -> Option<String> {
    let tab = state.tabs.get(tab_id)?;
    (tab.content_id == page_address(&tab.kind)).then(|| tab.kind.clone())
}

/// Whether a tab stands alone on the docked surface.
pub fn sole_docked_tab(state: &LayoutState, tab_id: &TabId) -> LayoutResult<bool> {
    let pane = dock::find_tab_pane(state, tab_id)?;
    Ok(
        pane.host == PaneHost::Dock
            && pane.tabs.len() == 1
            && dock::dock_pane_ids(state).len() == 1,
    )
}

/// Focus a tab only when it changes the active tab or pane.
fn plan_focus_tab(state: &LayoutState, tab_id: &TabId) -> LayoutResult<Vec<LayoutOp>> {
    let pane = dock::find_tab_pane(state, tab_id)?;
    Ok(
        if pane.active_tab_id.as_ref() == Some(tab_id) && state.active_pane_id == pane.id {
            Vec::new()
        } else {
            vec![LayoutOp::FocusTab {
                tab_id: tab_id.clone(),
            }]
        },
    )
}

/// Focus a pane only when it changes the active pane.
fn plan_focus_pane(state: &LayoutState, pane_id: &PaneId) -> Vec<LayoutOp> {
    if state.active_pane_id == *pane_id {
        Vec::new()
    } else {
        vec![LayoutOp::FocusPane {
            pane_id: pane_id.clone(),
        }]
    }
}

/// Plan a tab's arrival in a docked pane, merging duplicate pages there.
fn arriving(
    state: &LayoutState,
    tab_id: &TabId,
    to_pane_id: &PaneId,
    otherwise: impl FnOnce() -> LayoutResult<Vec<LayoutOp>>,
) -> LayoutResult<Vec<LayoutOp>> {
    let Some(kind) = page_kind(state, tab_id) else {
        return otherwise();
    };
    let existing = pane_page(state, to_pane_id, &kind)?;
    if existing.is_none() || existing.as_ref() == Some(tab_id) {
        return otherwise();
    }
    Ok(vec![
        LayoutOp::CloseTab {
            tab_id: tab_id.clone(),
        },
        LayoutOp::FocusTab {
            tab_id: existing.expect("checked above"),
        },
    ])
}

fn numeric_id(raw: &str) -> Option<u64> {
    let digits = raw.trim_start_matches(|c: char| c.is_ascii_alphabetic());
    (!digits.is_empty()).then(|| digits.parse().ok()).flatten()
}

fn max_layout_id(layout: &LayoutState) -> Option<u64> {
    layout
        .nodes
        .keys()
        .map(|id| numeric_id(id.as_str()))
        .chain(layout.tabs.keys().map(|id| numeric_id(&id.0)))
        .flatten()
        .max()
}

fn max_op_id(ops: &[LayoutOp]) -> Option<u64> {
    let mut out = None::<u64>;
    let mut see = |raw: &str| {
        if let Some(value) = numeric_id(raw) {
            out = Some(out.map_or(value, |current: u64| current.max(value)));
        }
    };
    for op in ops {
        match op {
            LayoutOp::Split {
                pane_id,
                new_pane_id,
                new_split_id,
                ..
            } => {
                see(&pane_id.0);
                see(&new_pane_id.0);
                see(&new_split_id.0);
            }
            LayoutOp::Merge { pane_id } => see(&pane_id.0),
            LayoutOp::OpenTab { pane_id, tab, .. } | LayoutOp::InsertTab { pane_id, tab, .. } => {
                see(&pane_id.0);
                see(&tab.id.0);
            }
            LayoutOp::CloseTab { tab_id }
            | LayoutOp::ReorderTab { tab_id, .. }
            | LayoutOp::FocusTab { tab_id } => see(&tab_id.0),
            LayoutOp::MoveTab {
                tab_id, to_pane_id, ..
            } => {
                see(&tab_id.0);
                see(&to_pane_id.0);
            }
            LayoutOp::FocusPane { pane_id } => see(&pane_id.0),
            LayoutOp::Resize { split_id, .. } => see(&split_id.0),
            LayoutOp::Float {
                tab_id,
                new_pane_id,
                ..
            } => {
                see(&tab_id.0);
                see(&new_pane_id.0);
            }
            LayoutOp::Unfloat {
                pane_id,
                to_pane_id,
                ..
            } => {
                see(&pane_id.0);
                see(&to_pane_id.0);
            }
            LayoutOp::MoveFloat { pane_id, .. } | LayoutOp::ResizeFloat { pane_id, .. } => {
                see(&pane_id.0)
            }
            LayoutOp::SetExpanded { .. } | LayoutOp::SetMode { .. } => {}
            LayoutOp::InsertPane { pane, tabs, .. } => {
                see(&pane.id.0);
                for tab in tabs {
                    see(&tab.id.0);
                }
            }
            LayoutOp::RestoreFocus {
                active_pane_id,
                floats,
                pane_active_tabs,
            } => {
                see(&active_pane_id.0);
                for pane in floats {
                    see(&pane.0);
                }
                for pane in pane_active_tabs.keys() {
                    see(&pane.0);
                }
            }
        }
    }
    out
}

type PlanFn<'a> = dyn FnOnce(
        &LayoutState,
        &mut IdMinter,
        &Rc<dyn Fn() -> SidebarRightSeed>,
    ) -> LayoutResult<Vec<LayoutOp>>
    + 'a;

/// Run one planner against a surface, settle what it left behind, and record
/// the whole intent as one history entry.
fn advance(
    surface: &SurfaceState,
    plan: Box<PlanFn<'_>>,
    seed: &Rc<dyn Fn() -> SidebarRightSeed>,
) -> LayoutResult<SurfaceState> {
    let mut mint = IdMinter::new(surface.minted);
    let planned = plan(&surface.layout, &mut mint, seed)?;
    if planned.is_empty() {
        return Ok(surface.clone());
    }
    let after = dock::replay(&surface.layout, &planned)?;
    let make_tab = |id: TabId| seed_record(id, seed);
    let settled = dock::plan_settle(
        &after,
        &mut mint,
        after
            .expanded
            .then_some(&make_tab as &dyn Fn(TabId) -> TabRecord),
    )?;
    let mut ops = planned;
    ops.extend(settled);
    let stepped = dock::record(&surface.history, &surface.layout, &ops)?;
    let minted = surface
        .minted
        .max(max_op_id(&ops).unwrap_or(surface.minted));
    Ok(SurfaceState {
        layout: stepped.state,
        history: stepped.history,
        minted,
    })
}

/// Step a surface through the history in one direction.
fn stepped(
    surface: &SurfaceState,
    step: impl FnOnce(&History, &LayoutState) -> LayoutResult<Option<dock::HistoryStep>>,
) -> LayoutResult<SurfaceState> {
    Ok(match step(&surface.history, &surface.layout)? {
        Some(moved) => SurfaceState {
            layout: moved.state,
            history: moved.history,
            minted: surface.minted,
        },
        None => surface.clone(),
    })
}

/// Sidebar store with per-session surfaces. The object is mutable and
/// single-threaded like the browser store it replaces.
pub struct SidebarRightStore {
    state: SidebarRightState,
    seed: Rc<dyn Fn() -> SidebarRightSeed>,
    listeners: Vec<Rc<dyn Fn()>>,
    persistence_disposers: Vec<Box<dyn Fn()>>,
    persistence: Option<(String, Rc<dyn super::persistence::KeyValueStorage>)>,
}

impl SidebarRightStore {
    pub fn new(seed: Rc<dyn Fn() -> SidebarRightSeed>) -> Self {
        Self {
            state: SidebarRightState::default(),
            seed,
            listeners: Vec::new(),
            persistence_disposers: Vec::new(),
            persistence: None,
        }
    }

    pub fn snapshot(&self) -> &SidebarRightState {
        &self.state
    }

    pub fn surface(&self, session_id: &str) -> Option<&SurfaceState> {
        self.state.by_session.get(session_id)
    }

    /// Replace the complete state. Persistence adapters use this at adoption time.
    pub fn set_state(&mut self, state: SidebarRightState) {
        if self.state != state {
            self.state = state;
            self.publish();
        }
    }

    pub fn subscribe(&mut self, listener: Rc<dyn Fn()>) -> impl Fn() {
        self.listeners.push(listener.clone());
        let listeners = &mut self.listeners as *mut Vec<Rc<dyn Fn()>>;
        let removed = std::cell::Cell::new(false);
        move || {
            if removed.get() {
                return;
            }
            removed.set(true);
            // The store outlives subscriptions in the native composition. This
            // raw access is confined to the same single-threaded object layer;
            // integration replaces it with the framework store handle.
            unsafe {
                (*listeners).retain(|candidate| !Rc::ptr_eq(candidate, &listener));
            }
        }
    }

    /// Keep a teardown hook for adapter-installed subscriptions.
    pub fn retain_disposer(&mut self, disposer: Box<dyn Fn()>) {
        self.persistence_disposers.push(disposer);
    }

    /// Attach scoped persistence. Writes happen after a successful commit, not
    /// during planner or history construction.
    pub fn attach_persistence(
        &mut self,
        session_id: &str,
        storage: Rc<dyn super::persistence::KeyValueStorage>,
    ) {
        self.persistence = Some((session_id.into(), storage));
    }

    fn publish(&self) {
        if let Some((session_id, storage)) = &self.persistence {
            if let Some(surface) = self.surface(session_id) {
                super::persistence::write_sidebar_layout(storage.as_ref(), session_id, surface);
            }
        }
        for listener in &self.listeners {
            listener();
        }
    }

    fn seat(
        &mut self,
        session_id: &str,
        next: impl FnOnce(&SurfaceState) -> LayoutResult<SurfaceState>,
    ) -> LayoutResult<()> {
        let existing = self.state.by_session.get(session_id).cloned();
        let current = existing.clone().unwrap_or_else(create_surface);
        let updated = next(&current)?;
        if existing.as_ref() != Some(&updated) {
            self.state.by_session.insert(session_id.to_owned(), updated);
            self.publish();
        }
        Ok(())
    }

    /// Materialize a session's surface without changing it.
    pub fn open(&mut self, session_id: &str) -> LayoutResult<()> {
        self.seat(session_id, |surface| Ok(surface.clone()))
    }

    pub fn set_expanded(&mut self, session_id: &str, expanded: bool) -> LayoutResult<()> {
        let seed = self.seed.clone();
        self.seat(session_id, |surface| {
            advance(
                surface,
                Box::new(move |state, _, _| Ok(dock::plan_set_expanded(state, expanded))),
                &seed,
            )
        })
    }

    pub fn toggle_expanded(&mut self, session_id: &str) -> LayoutResult<()> {
        let seed = self.seed.clone();
        self.seat(session_id, |surface| {
            advance(
                surface,
                Box::new(move |state, _, _| Ok(dock::plan_set_expanded(state, !state.expanded))),
                &seed,
            )
        })
    }

    pub fn set_mode(&mut self, session_id: &str, mode: DockMode) -> LayoutResult<()> {
        let seed = self.seed.clone();
        self.seat(session_id, |surface| {
            advance(
                surface,
                Box::new(move |state, _, _| Ok(dock::plan_set_mode(state, mode))),
                &seed,
            )
        })
    }

    /// Split one docked pane. `settled` receives the created pane synchronously
    /// and only when something split.
    pub fn split_pane(
        &mut self,
        session_id: &str,
        pane_id: Option<PaneId>,
        mut settled: impl FnMut(&PaneId),
    ) -> LayoutResult<()> {
        let before = self.surface(session_id).cloned();
        let seed = self.seed.clone();
        self.seat(session_id, |surface| {
            advance(
                surface,
                Box::new(move |state, mint, seed| {
                    let target = match &pane_id {
                        Some(id) => id.clone(),
                        None => dock::active_dock_pane_id(state)?,
                    };
                    if dock::dock_pane_ids(state).len() >= 2
                        || dock::get_pane_node(state, &target)?.tabs.is_empty()
                    {
                        return Ok(Vec::new());
                    }
                    dock::plan_split_pane(
                        state,
                        mint,
                        Some(&target),
                        Some(&|id| seed_record(id, seed)),
                    )
                }),
                &seed,
            )
        })?;
        if let (Some(before), Some(after)) = (before, self.surface(session_id)) {
            if &before != after {
                let old: Vec<_> = dock::dock_pane_ids(&before.layout);
                for id in dock::dock_pane_ids(&after.layout) {
                    if !old.contains(&id) {
                        settled(&id);
                    }
                }
            }
        } else if let Some(after) = self.surface(session_id) {
            // A newly materialized empty surface cannot split, so no settlement
            // is expected here; this branch is intentionally empty.
            let _ = after;
        }
        Ok(())
    }

    /// Open claimed content. `settled` synchronously receives the tab the
    /// planner landed on, including a revealed existing tab.
    pub fn open_content(
        &mut self,
        session_id: &str,
        intent: OpenContentIntent,
        mut settled: impl FnMut(&TabId),
    ) -> LayoutResult<()> {
        let seed = self.seed.clone();
        self.seat(session_id, |surface| {
            let intent = intent.clone();
            advance(
                surface,
                Box::new(move |state, mint, _| {
                    if let Some(destination) = intent.destination {
                        let planned = plan_open_in(state, mint, &intent, destination)?;
                        settled(&planned.tab_id);
                        return Ok(planned.ops);
                    }
                    let replace = intent
                        .replace_tab
                        .as_ref()
                        .filter(|tab_id| state.tabs.contains_key(*tab_id))
                        .cloned();
                    let replaced = match &replace {
                        Some(tab_id) => Some(dock::find_tab_pane(state, tab_id)?.clone()),
                        None => None,
                    };
                    let lent = replaced.as_ref().filter(|pane| pane.host == PaneHost::Dock);
                    let pane_id = lent
                        .map(|pane| pane.id.clone())
                        .or_else(|| intent.pane_id.clone());
                    let index = match (lent, replace.as_ref()) {
                        (Some(pane), Some(tab_id)) => pane.tabs.iter().position(|id| id == tab_id),
                        _ => None,
                    };
                    let page = intent.content_id == page_address(&intent.kind);
                    let lookup_pane = match &replaced {
                        Some(pane) => pane.id.clone(),
                        None => match &pane_id {
                            Some(id) => id.clone(),
                            None => dock::active_dock_pane_id(state)?,
                        },
                    };
                    let held = if page {
                        pane_page(state, &lookup_pane, &intent.kind)?
                    } else {
                        None
                    };
                    let revealed = if page {
                        held
                    } else if intent.reveal_if_opened == Some(false) {
                        None
                    } else {
                        dock::find_content_tab(state, &intent.content_id, Some(&intent.kind))?
                    };
                    let had_reveal = revealed.is_some();

                    if let (Some(replace), None, Some(replaced)) =
                        (replace.as_ref(), revealed.as_ref(), replaced.as_ref())
                    {
                        if replaced.host == PaneHost::Float {
                            let tab = TabRecord {
                                id: mint.tab(),
                                kind: intent.kind.clone(),
                                content_id: intent.content_id.clone(),
                                title: intent.title.clone(),
                            };
                            settled(&tab.id);
                            let mut pane = replaced.clone();
                            pane.tabs = vec![tab.id.clone()];
                            pane.active_tab_id = Some(tab.id.clone());
                            let index = state
                                .floats
                                .iter()
                                .position(|id| *id == replaced.id)
                                .unwrap_or(0);
                            return Ok(vec![
                                LayoutOp::CloseTab {
                                    tab_id: replace.clone(),
                                },
                                LayoutOp::InsertPane {
                                    pane,
                                    tabs: vec![tab.clone()],
                                    attach: dock::PaneAttachment::Float { index },
                                },
                                LayoutOp::FocusTab { tab_id: tab.id },
                            ]);
                        }
                    }

                    let reveal_float = revealed
                        .as_ref()
                        .map(|tab_id| {
                            dock::find_tab_pane(state, tab_id)
                                .map(|pane| pane.host == PaneHost::Float)
                        })
                        .transpose()?
                        .unwrap_or(false);
                    let mut ops = if reveal_float {
                        Vec::new()
                    } else {
                        dock::plan_set_expanded(state, true)
                    };
                    let opened_in_new_pane =
                        std::rc::Rc::new(std::cell::RefCell::new(None::<TabId>));
                    let make_split_tab = {
                        let opened_in_new_pane = opened_in_new_pane.clone();
                        let intent = intent.clone();
                        move |id: TabId| {
                            *opened_in_new_pane.borrow_mut() = Some(id.clone());
                            TabRecord {
                                id,
                                kind: intent.kind.clone(),
                                content_id: intent.content_id.clone(),
                                title: intent.title.clone(),
                            }
                        }
                    };
                    let split = if intent.prefer_new_pane == Some(true)
                        && replace.is_none()
                        && revealed.is_none()
                    {
                        dock::plan_split_pane(state, mint, pane_id.as_ref(), Some(&make_split_tab))?
                    } else {
                        Vec::new()
                    };
                    let opened_in_new_pane = opened_in_new_pane.borrow().clone();
                    let planned = if let Some(revealed) = revealed {
                        PlannedTab {
                            ops: vec![LayoutOp::FocusTab {
                                tab_id: revealed.clone(),
                            }],
                            tab_id: revealed,
                        }
                    } else if let Some(opened) = opened_in_new_pane {
                        PlannedTab {
                            ops: split,
                            tab_id: opened,
                        }
                    } else {
                        dock::plan_open_content(
                            state,
                            mint,
                            &OpenContentInput {
                                kind: intent.kind.clone(),
                                content_id: intent.content_id.clone(),
                                title: intent.title.clone(),
                                pane_id: pane_id.clone(),
                                index,
                                reveal_if_opened: if page {
                                    Some(false)
                                } else {
                                    intent.reveal_if_opened
                                },
                            },
                        )?
                    };
                    ops.extend(planned.ops.clone());
                    // A reveal keeps the replaced tab; only new content takes its place.
                    if let Some(replace) = replace {
                        if !had_reveal {
                            ops.push(LayoutOp::CloseTab { tab_id: replace });
                        }
                    }
                    settled(&planned.tab_id);
                    Ok(ops)
                }),
                &seed,
            )
        })
    }

    /// A page is never copied; other tabs duplicate beside the original.
    pub fn duplicate_tab(&mut self, session_id: &str, tab_id: TabId) -> LayoutResult<()> {
        let seed = self.seed.clone();
        self.seat(session_id, |surface| {
            advance(
                surface,
                Box::new(move |state, mint, _| {
                    if page_kind(state, &tab_id).is_some() {
                        return Ok(Vec::new());
                    }
                    Ok(dock::plan_duplicate_tab(state, mint, &tab_id)?.ops)
                }),
                &seed,
            )
        })
    }

    /// Close a tab. Closing the sole non-guide docked tab collapses the column;
    /// the guide standing alone cannot be closed.
    pub fn close_tab(&mut self, session_id: &str, tab_id: TabId) -> LayoutResult<()> {
        let seed = self.seed.clone();
        self.seat(session_id, |surface| {
            advance(
                surface,
                Box::new(move |state, _, _| {
                    if !can_close_tab(surface, &tab_id) {
                        return Ok(Vec::new());
                    }
                    if !sole_docked_tab(state, &tab_id)? {
                        return Ok(vec![LayoutOp::CloseTab {
                            tab_id: tab_id.clone(),
                        }]);
                    }
                    let mut ops = vec![LayoutOp::CloseTab {
                        tab_id: tab_id.clone(),
                    }];
                    ops.extend(dock::plan_set_mode(state, DockMode::Push));
                    ops.extend(dock::plan_set_expanded(state, false));
                    Ok(ops)
                }),
                &seed,
            )
        })
    }

    pub fn focus_tab(&mut self, session_id: &str, tab_id: TabId) -> LayoutResult<()> {
        let seed = self.seed.clone();
        self.seat(session_id, |surface| {
            advance(
                surface,
                Box::new(move |state, _, _| plan_focus_tab(state, &tab_id)),
                &seed,
            )
        })
    }

    pub fn focus_pane(&mut self, session_id: &str, pane_id: PaneId) -> LayoutResult<()> {
        let seed = self.seed.clone();
        self.seat(session_id, |surface| {
            advance(
                surface,
                Box::new(move |state, _, _| Ok(plan_focus_pane(state, &pane_id))),
                &seed,
            )
        })
    }

    pub fn place_tab(
        &mut self,
        session_id: &str,
        tab_id: TabId,
        to_pane_id: PaneId,
        index: usize,
    ) -> LayoutResult<()> {
        let seed = self.seed.clone();
        self.seat(session_id, |surface| {
            advance(
                surface,
                Box::new(move |state, _, _| {
                    arriving(state, &tab_id, &to_pane_id, || {
                        dock::plan_place_tab(state, &tab_id, &to_pane_id, index)
                    })
                }),
                &seed,
            )
        })
    }

    /// Drop a tab on a horizontal dock zone. Vertical drops and drops beyond the
    /// two-pane product budget plan nothing.
    pub fn drop_tab(
        &mut self,
        session_id: &str,
        tab_id: TabId,
        pane_id: PaneId,
        zone: DockZone,
    ) -> LayoutResult<()> {
        let seed = self.seed.clone();
        self.seat(session_id, |surface| {
            advance(
                surface,
                Box::new(move |state, mint, seed| {
                    if matches!(zone, DockZone::Top | DockZone::Bottom) {
                        return Ok(Vec::new());
                    }
                    if zone != DockZone::Center && dock::dock_pane_ids(state).len() >= 2 {
                        return Ok(Vec::new());
                    }
                    let make_tab = |id: TabId| seed_record(id, seed);
                    let mut plan = || {
                        dock::plan_drop_tab(state, mint, &tab_id, &pane_id, zone, Some(&make_tab))
                    };
                    if zone == DockZone::Center {
                        arriving(state, &tab_id, &pane_id, plan)
                    } else {
                        plan()
                    }
                }),
                &seed,
            )
        })
    }

    pub fn float_tab(
        &mut self,
        session_id: &str,
        tab_id: TabId,
        rect: Option<FloatRect>,
    ) -> LayoutResult<()> {
        let seed = self.seed.clone();
        self.seat(session_id, |surface| {
            advance(
                surface,
                Box::new(move |state, mint, _| {
                    Ok(dock::plan_float_tab(state, mint, &tab_id, rect).0)
                }),
                &seed,
            )
        })
    }

    /// Dock a floating pane back into the active docked pane and expand the column.
    pub fn unfloat_pane(&mut self, session_id: &str, pane_id: PaneId) -> LayoutResult<()> {
        let seed = self.seed.clone();
        self.seat(session_id, |surface| {
            advance(
                surface,
                Box::new(move |state, _, _| {
                    let floated = dock::get_pane_node(state, &pane_id)?.tabs.first().cloned();
                    let destination = dock::active_dock_pane_id(state)?;
                    let plan = || dock::plan_unfloat_pane(state, &pane_id, None);
                    let mut ops = dock::plan_set_expanded(state, true);
                    if let Some(floated) = floated {
                        ops.extend(arriving(state, &floated, &destination, plan)?);
                    } else {
                        ops.extend(plan()?);
                    }
                    Ok(ops)
                }),
                &seed,
            )
        })
    }

    pub fn move_float(
        &mut self,
        session_id: &str,
        pane_id: PaneId,
        x: f64,
        y: f64,
    ) -> LayoutResult<()> {
        let seed = self.seed.clone();
        self.seat(session_id, |surface| {
            advance(
                surface,
                Box::new(move |_, _, _| {
                    Ok(vec![LayoutOp::MoveFloat {
                        pane_id: pane_id.clone(),
                        x,
                        y,
                    }])
                }),
                &seed,
            )
        })
    }

    pub fn resize_float(
        &mut self,
        session_id: &str,
        pane_id: PaneId,
        rect: FloatRect,
    ) -> LayoutResult<()> {
        let seed = self.seed.clone();
        self.seat(session_id, |surface| {
            advance(
                surface,
                Box::new(move |_, _, _| {
                    Ok(vec![LayoutOp::ResizeFloat {
                        pane_id: pane_id.clone(),
                        rect,
                    }])
                }),
                &seed,
            )
        })
    }

    pub fn resize_split(
        &mut self,
        session_id: &str,
        split_id: SplitId,
        sizes: &[f64],
    ) -> LayoutResult<()> {
        let sizes = sizes.to_vec();
        let seed = self.seed.clone();
        self.seat(session_id, |surface| {
            advance(
                surface,
                Box::new(move |_, _, _| Ok(dock::plan_resize_split(&split_id, &sizes, Some(0.2)))),
                &seed,
            )
        })
    }

    pub fn undo(&mut self, session_id: &str) -> LayoutResult<()> {
        self.seat(session_id, |surface| stepped(surface, dock::step_back))
    }

    pub fn redo(&mut self, session_id: &str) -> LayoutResult<()> {
        self.seat(session_id, |surface| stepped(surface, dock::step_forward))
    }
}

/// Create the Sidebar store. The seed thunk is read whenever a pane needs a
/// default page, so language and registry changes are picked up without rebuilding.
pub fn create_sidebar_right_store(seed: Rc<dyn Fn() -> SidebarRightSeed>) -> SidebarRightStore {
    SidebarRightStore::new(seed)
}

#[allow(dead_code)]
fn split_constants() -> (SplitAxis, SplitDirection) {
    (SplitAxis::Row, SplitDirection::After)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> SidebarRightStore {
        create_sidebar_right_store(Rc::new(|| SidebarRightSeed {
            kind: GUIDE_KIND.into(),
            title: "Start".into(),
        }))
    }

    fn only_tab(surface: &SurfaceState) -> TabId {
        surface.layout.tabs.values().next().unwrap().id.clone()
    }

    #[test]
    fn expansion_seeds_default_page_as_one_entry() {
        let mut store = store();
        store.open("s-test").unwrap();
        let surface = store.surface("s-test").unwrap();
        assert!(!surface.layout.expanded);
        assert!(surface.layout.tabs.is_empty());
        store.set_expanded("s-test", true).unwrap();
        let surface = store.surface("s-test").unwrap();
        assert!(surface.layout.expanded);
        assert_eq!(surface.layout.tabs.len(), 1);
        assert_eq!(surface.history.entries.len(), 1);
        let before = surface.clone();
        store.set_expanded("s-test", true).unwrap();
        assert_eq!(store.surface("s-test").unwrap(), &before);
    }

    #[test]
    fn last_non_guide_close_collapses_empty_and_reexpansion_reseeds() {
        let mut store = store();
        store.open("s-test").unwrap();
        let mut opened = None;
        store
            .open_content(
                "s-test",
                OpenContentIntent {
                    kind: "text".into(),
                    content_id: "file:a".into(),
                    title: "a".into(),
                    ..OpenContentIntent::default()
                },
                |id| opened = Some(id.clone()),
            )
            .unwrap();
        let text = opened.unwrap();
        store.close_tab("s-test", text).unwrap();
        let surface = store.surface("s-test").unwrap();
        assert!(!surface.layout.expanded);
        assert!(surface.layout.tabs.is_empty());
        store.set_expanded("s-test", true).unwrap();
        assert_eq!(store.surface("s-test").unwrap().layout.tabs.len(), 1);
    }

    #[test]
    fn guide_standing_alone_cannot_close() {
        let mut store = store();
        store.open("s-test").unwrap();
        store.set_expanded("s-test", true).unwrap();
        let guide = only_tab(store.surface("s-test").unwrap());
        let entries = store.surface("s-test").unwrap().history.entries.len();
        store.close_tab("s-test", guide.clone()).unwrap();
        assert!(
            store
                .surface("s-test")
                .unwrap()
                .layout
                .tabs
                .contains_key(&guide)
        );
        assert_eq!(
            store.surface("s-test").unwrap().history.entries.len(),
            entries
        );
    }
}
