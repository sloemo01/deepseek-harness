//! The Tab domain: what a tab record carries that the layout does not.
//!
//! One occurrence exists per open record lifetime. Sync reconciles occurrences
//! against committed layouts, pins addresses while records live, aborts vanished
//! lifetimes, and treats a record restored by undo as a new occurrence.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use dsh_client_ui_dockkit::units::u128a::{
    LayoutState, PaneHost, PaneId, TabId, TabRecord, find_tab_pane,
};
use dsh_ui_prelude::uuid::Uuid;

use super::contract::{
    SidebarRightOpenResourceOptions, SidebarRightOpenTabOptions, SidebarRightPlacement,
    SidebarRightTabActions, SidebarRightTabCommands, SidebarRightTabNavigation,
    SidebarRightTabOpenResourceOptions, SidebarRightTabPlacement,
};
use super::snapshot::{SnapshotStore, create_snapshot_store};

/// Native AbortSignal equivalent used by tab lifetimes.
pub struct AbortState {
    aborted: Cell<bool>,
    listeners: RefCell<Vec<(usize, Rc<dyn Fn()>)>>,
    next_listener: Cell<usize>,
}

/// Cloneable signal token. Listener registration and abort publication are synchronous.
#[derive(Clone)]
pub struct AbortSignal {
    state: Rc<AbortState>,
}

impl std::fmt::Debug for AbortSignal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AbortSignal")
            .field("aborted", &self.aborted())
            .finish()
    }
}

impl AbortSignal {
    pub fn aborted(&self) -> bool {
        self.state.aborted.get()
    }

    pub fn add_listener(&self, listener: Rc<dyn Fn()>) -> usize {
        let id = self.state.next_listener.get() + 1;
        self.state.next_listener.set(id);
        self.state.listeners.borrow_mut().push((id, listener));
        id
    }

    pub fn remove_listener(&self, id: usize) {
        self.state
            .listeners
            .borrow_mut()
            .retain(|(candidate, _)| *candidate != id);
    }
}

/// Owner of one signal lifetime.
pub struct AbortController {
    state: Rc<AbortState>,
}

impl AbortController {
    pub fn new() -> Self {
        Self {
            state: Rc::new(AbortState {
                aborted: Cell::new(false),
                listeners: RefCell::new(Vec::new()),
                next_listener: Cell::new(0),
            }),
        }
    }

    pub fn signal(&self) -> AbortSignal {
        AbortSignal {
            state: Rc::clone(&self.state),
        }
    }

    pub fn abort(&self) {
        if self.state.aborted.replace(true) {
            return;
        }
        let listeners = std::mem::take(&mut *self.state.listeners.borrow_mut());
        for (_, listener) in listeners {
            listener();
        }
    }
}

impl Default for AbortController {
    fn default() -> Self {
        Self::new()
    }
}

/// The navigation face a tab's actions call back into, aimed at its session.
pub trait SidebarRightNavigator {
    fn open_resource_in(
        &self,
        session_id: &str,
        address: &str,
        options: SidebarRightOpenResourceOptions,
    );
    fn open_tab_in(&self, session_id: &str, kind: &str, options: SidebarRightOpenTabOptions);
    fn close_in(&self, session_id: &str, tab_id: &TabId);
}

/// Simple closure-backed navigator for adapters and tests.
pub struct NavigatorCallbacks {
    pub open_resource: Rc<dyn Fn(&str, &str, SidebarRightOpenResourceOptions)>,
    pub open_tab: Rc<dyn Fn(&str, &str, SidebarRightOpenTabOptions)>,
    pub close: Rc<dyn Fn(&str, &TabId)>,
}

impl SidebarRightNavigator for NavigatorCallbacks {
    fn open_resource_in(
        &self,
        session_id: &str,
        address: &str,
        options: SidebarRightOpenResourceOptions,
    ) {
        (self.open_resource)(session_id, address, options)
    }

    fn open_tab_in(&self, session_id: &str, kind: &str, options: SidebarRightOpenTabOptions) {
        (self.open_tab)(session_id, kind, options)
    }

    fn close_in(&self, session_id: &str, tab_id: &TabId) {
        (self.close)(session_id, tab_id)
    }
}

/// `resources.pin`: hold an address open for as long as `signal` lives.
pub type PinResource = Rc<dyn Fn(&str, AbortSignal)>;

/// Identity of one open lifetime; a restored tab receives a new value.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SidebarRightOccurrenceId(pub String);

struct Held {
    id: SidebarRightOccurrenceId,
    session_id: String,
    tab_id: TabId,
    controller: AbortController,
    signal: AbortSignal,
    navigation: SnapshotStore<SidebarRightTabNavigation>,
    commands: RefCell<SidebarRightTabCommands>,
    command_generation: Cell<u64>,
    pane_id: RefCell<Option<PaneId>>,
    pinned: Cell<bool>,
    tab_actions: RefCell<Option<SidebarRightTabActions>>,
}

/// What one open tab record holds beyond its layout entry.
#[derive(Clone)]
pub struct TabOccurrence {
    held: Rc<Held>,
}

impl TabOccurrence {
    pub fn id(&self) -> &SidebarRightOccurrenceId {
        &self.held.id
    }
    pub fn session_id(&self) -> &str {
        &self.held.session_id
    }
    pub fn tab_id(&self) -> &TabId {
        &self.held.tab_id
    }
    pub fn signal(&self) -> AbortSignal {
        self.held.signal.clone()
    }
    pub fn navigation(&self) -> SnapshotStore<SidebarRightTabNavigation> {
        self.held.navigation.clone()
    }
    pub fn actions(&self) -> SidebarRightTabActions {
        self.held
            .tab_actions
            .borrow()
            .clone()
            .expect("tab actions installed at occurrence creation")
    }
    pub fn commands(&self) -> SidebarRightTabCommands {
        self.held.commands.borrow().clone()
    }
    /// Identity-equal occurrence comparison, replacing JS object identity.
    pub fn same(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.held, &other.held)
    }
}

/// Every session's occurrences.
pub struct TabDomain {
    navigator: Rc<dyn SidebarRightNavigator>,
    pin: PinResource,
    by_session: RefCell<HashMap<String, HashMap<TabId, Rc<Held>>>>,
}

impl TabDomain {
    pub fn new(navigator: Rc<dyn SidebarRightNavigator>, pin: PinResource) -> Self {
        Self {
            navigator,
            pin,
            by_session: RefCell::new(HashMap::new()),
        }
    }

    /// Reconcile one session's occurrences with its committed layout.
    pub fn sync(&self, session_id: &str, layout: &LayoutState) {
        let mut pins = Vec::new();
        {
            let mut by_session = self.by_session.borrow_mut();
            let held = by_session.entry(session_id.to_owned()).or_default();
            let existing: Vec<TabId> = held.keys().cloned().collect();
            for tab_id in existing {
                if layout.tabs.contains_key(&tab_id) {
                    continue;
                }
                if let Some(occurrence) = held.remove(&tab_id) {
                    occurrence.controller.abort();
                }
            }
            for tab in layout.tabs.values() {
                let occurrence = match held.get(&tab.id) {
                    Some(occurrence) => Rc::clone(occurrence),
                    None => {
                        let created = self.hold(
                            session_id,
                            tab.id.clone(),
                            SidebarRightTabNavigation {
                                address: tab.content_id.clone(),
                                params: None,
                                revision: 0,
                            },
                        );
                        held.insert(tab.id.clone(), Rc::clone(&created));
                        created
                    }
                };
                if let Ok(pane) = find_tab_pane(layout, &tab.id) {
                    *occurrence.pane_id.borrow_mut() =
                        (pane.host == PaneHost::Dock).then(|| pane.id.clone());
                }
                if !occurrence.pinned.replace(true) {
                    pins.push((
                        occurrence.navigation.get_snapshot().address,
                        occurrence.signal.clone(),
                    ));
                }
            }
        }
        for (address, signal) in pins {
            (self.pin)(&address, signal);
        }
    }

    /// Read an occurrence created by navigation or committed-store reconciliation.
    pub fn occurrence(&self, session_id: &str, tab_id: &TabId) -> Result<TabOccurrence, String> {
        self.by_session
            .borrow()
            .get(session_id)
            .and_then(|held| held.get(tab_id))
            .map(|held| TabOccurrence { held: Rc::clone(held) })
            .ok_or_else(|| {
                format!("sidebarRight: tab \"{tab_id}\" has no committed occurrence in session \"{session_id}\"")
            })
    }

    /// Record that an `open` settled on a tab.
    pub fn navigate(
        &self,
        session_id: &str,
        tab_id: &TabId,
        address: &str,
        params: super::contract::SidebarRightNavigationParams,
    ) {
        let existing = self
            .by_session
            .borrow()
            .get(session_id)
            .and_then(|held| held.get(tab_id).cloned());
        if let Some(existing) = existing {
            let revision = existing.navigation.get_snapshot().revision + 1;
            existing.navigation.set(SidebarRightTabNavigation {
                address: address.to_owned(),
                params,
                revision,
            });
            return;
        }
        let created = self.hold(
            session_id,
            tab_id.clone(),
            SidebarRightTabNavigation {
                address: address.to_owned(),
                params,
                revision: 1,
            },
        );
        self.by_session
            .borrow_mut()
            .entry(session_id.to_owned())
            .or_default()
            .insert(tab_id.clone(), created);
    }

    /// Abort every occurrence of every session; the package is unloading.
    pub fn dispose(&self) {
        let sessions = std::mem::take(&mut *self.by_session.borrow_mut());
        for held in sessions.into_values() {
            for occurrence in held.into_values() {
                occurrence.controller.abort();
            }
        }
    }

    fn hold(
        &self,
        session_id: &str,
        tab_id: TabId,
        navigation: SidebarRightTabNavigation,
    ) -> Rc<Held> {
        let controller = AbortController::new();
        let signal = controller.signal();
        let held = Rc::new(Held {
            id: SidebarRightOccurrenceId(Uuid::new_v4().to_string()),
            session_id: session_id.to_owned(),
            tab_id: tab_id.clone(),
            controller,
            signal,
            navigation: create_snapshot_store(navigation),
            commands: RefCell::new(SidebarRightTabCommands::default()),
            command_generation: Cell::new(0),
            pane_id: RefCell::new(None),
            pinned: Cell::new(false),
            tab_actions: RefCell::new(None),
        });
        let weak = Rc::downgrade(&held);
        let navigator = Rc::clone(&self.navigator);
        let session_for_place = session_id.to_owned();
        let tab_for_place = tab_id.clone();
        let place = move |placement: &SidebarRightTabPlacement| -> SidebarRightPlacement {
            let pane_id = weak
                .upgrade()
                .and_then(|held| held.pane_id.borrow().clone());
            let mut resolved = if placement.replace_tab == Some(true) {
                SidebarRightPlacement {
                    replace_tab: Some(tab_for_place.clone()),
                    ..SidebarRightPlacement::default()
                }
            } else {
                SidebarRightPlacement {
                    pane_id,
                    ..SidebarRightPlacement::default()
                }
            };
            if placement.pane_id.is_some() {
                resolved.pane_id = placement.pane_id.clone();
            }
            resolved.prefer_new_pane = placement.prefer_new_pane;
            resolved.reveal_if_opened = placement.reveal_if_opened;
            resolved
        };

        let weak_bind = Rc::downgrade(&held);
        let bind_commands: super::contract::BindCommandsCallback = Rc::new(move |commands| {
            let Some(held) = weak_bind.upgrade() else {
                return Rc::new(|| {});
            };
            if held.signal.aborted() {
                return Rc::new(|| {});
            }
            let generation = held.command_generation.get() + 1;
            held.command_generation.set(generation);
            *held.commands.borrow_mut() = commands;
            let weak_release = Rc::downgrade(&held);
            let released = Rc::new(Cell::new(false));
            let released_for_abort = Rc::clone(&released);
            let weak_abort = weak_release.clone();
            let listener_id = held.signal.add_listener(Rc::new(move || {
                if let Some(held) = weak_abort.upgrade() {
                    if !released_for_abort.replace(true)
                        && held.command_generation.get() == generation
                    {
                        *held.commands.borrow_mut() = SidebarRightTabCommands::default();
                    }
                }
            }));
            Rc::new(move || {
                if released.replace(true) {
                    return;
                }
                if let Some(held) = weak_release.upgrade() {
                    if held.command_generation.get() == generation {
                        *held.commands.borrow_mut() = SidebarRightTabCommands::default();
                    }
                    held.signal.remove_listener(listener_id);
                }
            })
        });

        let place_resource = place.clone();
        let navigator_resource = Rc::clone(&navigator);
        let session_resource = session_for_place.clone();
        let open_resource: super::contract::OpenResourceCallback =
            Rc::new(move |address, options| {
                let mut forwarded = SidebarRightOpenResourceOptions {
                    placement: SidebarRightPlacement::default(),
                    params: options.params,
                    destination: options.destination,
                };
                if options.destination.is_none() {
                    forwarded.placement = place_resource(&options.placement);
                }
                navigator_resource.open_resource_in(&session_resource, address, forwarded);
            });

        let navigator_page = Rc::clone(&navigator);
        let session_page = session_for_place.clone();
        let open_tab: super::contract::OpenPageCallback = Rc::new(move |kind, options| {
            let forwarded = SidebarRightOpenTabOptions {
                placement: place(&options.placement),
                params: options.params,
            };
            navigator_page.open_tab_in(&session_page, kind, forwarded);
        });

        let navigator_close = Rc::clone(&navigator);
        let session_close = session_for_place;
        let tab_close = tab_id;
        let close: super::contract::ActionCallback = Rc::new(move || {
            navigator_close.close_in(&session_close, &tab_close);
        });
        *held.tab_actions.borrow_mut() = Some(SidebarRightTabActions {
            bind_commands,
            open_resource,
            open_tab,
            close,
        });
        held
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_client_ui_dockkit::units::u128a::{DockController, DockControllerOptions};

    #[test]
    fn navigation_steps_revision_even_for_equal_values() {
        let calls = Rc::new(RefCell::new(Vec::new()));
        let navigator = Rc::new(NavigatorCallbacks {
            open_resource: Rc::new({
                let calls = Rc::clone(&calls);
                move |session, address, options| {
                    calls.borrow_mut().push((
                        session.into(),
                        address.into(),
                        format!("{:?}", options.params),
                    ))
                }
            }),
            open_tab: Rc::new(|_, _, _| {}),
            close: Rc::new(|_, _| {}),
        });
        let pins = Rc::new(RefCell::new(Vec::new()));
        let pin: PinResource = Rc::new({
            let pins = Rc::clone(&pins);
            move |address, _| pins.borrow_mut().push(address.to_owned())
        });
        let domain = TabDomain::new(navigator, pin);
        let mut controller = DockController::new(DockControllerOptions::default());
        let tab_id = controller
            .open_content(&dsh_client_ui_dockkit::units::u128a::OpenContentInput {
                content_id: "dsh-resource://file/session/s-one/a.txt".into(),
                title: "a".into(),
                kind: "text".into(),
                pane_id: None,
                index: None,
                reveal_if_opened: None,
            })
            .unwrap();
        let state = controller.snapshot().state.clone();
        domain.navigate(
            "s-one",
            &tab_id,
            "dsh-resource://file/session/s-one/a.txt",
            Some(dsh_ui_prelude::serde_json::json!({"line": 7})),
        );
        domain.sync("s-one", &state);
        let occurrence = domain.occurrence("s-one", &tab_id).unwrap();
        assert_eq!(occurrence.navigation().get_snapshot().revision, 1);
        domain.navigate(
            "s-one",
            &tab_id,
            "dsh-resource://file/session/s-one/a.txt",
            None,
        );
        assert_eq!(occurrence.navigation().get_snapshot().revision, 2);
        assert_eq!(
            pins.borrow().as_slice(),
            ["dsh-resource://file/session/s-one/a.txt"]
        );
    }
}
