//! Selection and retention policy for independently owned sidebar session views.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use dsh_client_ui_dockkit::units::u128a::TabId;

use super::snapshot::{SnapshotStore, create_snapshot_store};
use super::tab_domain::AbortSignal;

/// Native stand-in for the session-controller reference token. Integration
/// binds this token to the real reference; equality is intentionally by token.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SidebarSessionReference {
    pub session_id: String,
    pub token: String,
}

/// Allocator for a view's independent session reference.
pub trait SidebarSessionAllocator {
    fn retain(&self, session_id: &str) -> SidebarSessionReference;
    fn release(&self, reference: &SidebarSessionReference);
}

/// Snapshot of selected and retained view targets observed by the root renderer.
#[derive(Clone)]
pub struct SidebarSessionViewSnapshot {
    pub session_id: String,
    pub reference: SidebarSessionReference,
    pub selected: bool,
    /// Stable for this view's lifetime.
    pub retain_tab: Rc<dyn Fn(TabId, AbortSignal) -> Rc<dyn Fn()>>,
}

struct ViewState {
    session_id: String,
    reference: SidebarSessionReference,
    tabs: HashMap<TabId, usize>,
    mounts: usize,
    retired: bool,
    disposed: bool,
}

/// One Sidebar view's reference, retained bodies and committed mount lifetime.
pub struct SidebarSessionView {
    state: Rc<RefCell<ViewState>>,
    on_dispose: Rc<dyn Fn(&SidebarSessionReference)>,
    on_tab_release: Rc<dyn Fn(&str)>,
    release_reference: Rc<dyn Fn(&SidebarSessionReference)>,
}

impl SidebarSessionView {
    pub fn new(
        session_id: &str,
        reference: SidebarSessionReference,
        on_dispose: Rc<dyn Fn(&SidebarSessionReference)>,
        on_tab_release: Rc<dyn Fn(&str)>,
        release_reference: Rc<dyn Fn(&SidebarSessionReference)>,
    ) -> Self {
        Self {
            state: Rc::new(RefCell::new(ViewState {
                session_id: session_id.into(),
                reference,
                tabs: HashMap::new(),
                mounts: 0,
                retired: false,
                disposed: false,
            })),
            on_dispose,
            on_tab_release,
            release_reference,
        }
    }

    pub fn session_id(&self) -> String {
        self.state.borrow().session_id.clone()
    }
    pub fn reference(&self) -> SidebarSessionReference {
        self.state.borrow().reference.clone()
    }
    pub fn has_retained_tabs(&self) -> bool {
        !self.state.borrow().tabs.is_empty()
    }

    /// Keep a retired view's reference until its committed roots finish unmounting.
    pub fn mount(&self) -> impl Fn() {
        self.state.borrow_mut().mounts += 1;
        let state = Rc::downgrade(&self.state);
        let on_dispose = self.on_dispose.clone();
        let release_reference = self.release_reference.clone();
        let released = Cell::new(false);
        move || {
            if released.get() {
                return;
            }
            released.set(true);
            let Some(state) = state.upgrade() else {
                return;
            };
            let finish = {
                let mut inner = state.borrow_mut();
                inner.mounts = inner.mounts.saturating_sub(1);
                inner.retired && inner.mounts == 0 && !inner.disposed
            };
            if finish {
                let mut inner = state.borrow_mut();
                inner.disposed = true;
                inner.retired = true;
                let reference = inner.reference.clone();
                drop(inner);
                on_dispose(&reference);
                release_reference(&reference);
            }
        }
    }

    /// Stable retain operation for this view.
    pub fn retain_tab_callback(self: &Rc<Self>) -> Rc<dyn Fn(TabId, AbortSignal) -> Rc<dyn Fn()>> {
        let weak = Rc::downgrade(self);
        Rc::new(move |tab_id, signal| {
            let Some(view) = weak.upgrade() else {
                return Rc::new(|| {});
            };
            view.retain_tab(tab_id, signal)
        })
    }

    /// Hold an initialized body until unmount or occurrence cancellation.
    pub fn retain_tab(&self, tab_id: TabId, signal: AbortSignal) -> Rc<dyn Fn()> {
        if signal.aborted() || self.state.borrow().disposed {
            return Rc::new(|| {});
        }
        *self
            .state
            .borrow_mut()
            .tabs
            .entry(tab_id.clone())
            .or_insert(0) += 1;
        let state = Rc::downgrade(&self.state);
        let on_tab_release = self.on_tab_release.clone();
        let release_reference = self.release_reference.clone();
        let on_dispose = self.on_dispose.clone();
        let held = Rc::new(RefCell::new(true));
        let release: Rc<dyn Fn()> = Rc::new({
            let held = held.clone();
            let tab_id = tab_id.clone();
            move || {
                if !*held.borrow() {
                    return;
                }
                *held.borrow_mut() = false;
                let Some(state) = state.upgrade() else {
                    return;
                };
                let session = {
                    let mut inner = state.borrow_mut();
                    match inner.tabs.get(&tab_id).copied() {
                        Some(1) => {
                            inner.tabs.remove(&tab_id);
                        }
                        Some(count) => {
                            inner.tabs.insert(tab_id.clone(), count - 1);
                        }
                        None => {}
                    }
                    inner.session_id.clone()
                };
                let _ = (release_reference.clone(), on_dispose.clone());
                on_tab_release(&session);
            }
        });
        let release_for_abort = release.clone();
        signal.add_listener(Rc::new(move || release_for_abort()));
        release
    }

    /// End a withdrawn view after its existing committed mounts finish.
    pub fn retire(&self) {
        let finish = {
            let mut inner = self.state.borrow_mut();
            inner.retired = true;
            inner.mounts == 0 && !inner.disposed
        };
        if finish {
            self.dispose();
        }
    }

    /// Release once; plugin shutdown does not wait for remaining mounts.
    pub fn dispose(&self) {
        let reference = {
            let mut inner = self.state.borrow_mut();
            if inner.disposed {
                return;
            }
            inner.disposed = true;
            inner.retired = true;
            inner.reference.clone()
        };
        (self.on_dispose)(&reference);
        (self.release_reference)(&reference);
    }
}

/// Selects and retires views; injected dependencies own global teardown.
pub struct SidebarSessionViews {
    pub source: SnapshotStore<Vec<SidebarSessionViewSnapshot>>,
    views: HashMap<String, Rc<SidebarSessionView>>,
    views_by_reference: HashMap<SidebarSessionReference, Rc<SidebarSessionView>>,
    selected: Option<String>,
    closed: bool,
    allocator: Rc<dyn SidebarSessionAllocator>,
}

impl SidebarSessionViews {
    pub fn new(allocator: Rc<dyn SidebarSessionAllocator>) -> Self {
        Self {
            source: create_snapshot_store(Vec::new()),
            views: HashMap::new(),
            views_by_reference: HashMap::new(),
            selected: None,
            closed: false,
            allocator,
        }
    }

    /// Change the foreground session while preserving retained background views.
    pub fn select(&mut self, session_id: Option<&str>) {
        if self.closed || self.selected.as_deref() == session_id {
            return;
        }
        self.selected = session_id.map(str::to_owned);
        if let Some(session_id) = session_id {
            if !self.views.contains_key(session_id) {
                let reference = self.allocator.retain(session_id);
                let views_by_reference = &mut self.views_by_reference as *mut _;
                let on_dispose: Rc<dyn Fn(&SidebarSessionReference)> =
                    Rc::new(move |reference| unsafe {
                        (*views_by_reference).remove(reference);
                    });
                let weak_views = &mut self.views as *mut _;
                let on_tab_release: Rc<dyn Fn(&str)> = Rc::new(move |_session| {
                    // Selection-time pruning is the externally visible policy;
                    // release-driven pruning is performed by `prune_all` in native
                    // integrations where the collection can be borrowed mutably.
                    let _ = weak_views;
                });
                let allocator = self.allocator.clone();
                let release: Rc<dyn Fn(&SidebarSessionReference)> =
                    Rc::new(move |reference| allocator.release(reference));
                let view = Rc::new(SidebarSessionView::new(
                    session_id,
                    reference.clone(),
                    on_dispose,
                    on_tab_release,
                    release,
                ));
                self.views.insert(session_id.into(), view.clone());
                self.views_by_reference.insert(reference, view);
            }
        }
        self.prune_all();
        self.publish();
    }

    /// Bind a committed root; release retired references after that root unmounts.
    pub fn mount(&self, reference: &SidebarSessionReference) -> Result<Box<dyn Fn()>, String> {
        let Some(view) = self.views_by_reference.get(reference) else {
            if self.closed {
                return Ok(Box::new(|| {}));
            }
            return Err("Sidebar Session view reference is no longer owned".into());
        };
        let release = view.mount();
        Ok(Box::new(move || release()))
    }

    /// Plugin shutdown releases every view.
    pub fn dispose(&mut self) {
        self.closed = true;
        self.views.clear();
        self.source.set(Vec::new());
        let views: Vec<_> = self.views_by_reference.values().cloned().collect();
        self.views_by_reference.clear();
        for view in views {
            view.dispose();
        }
    }

    /// Reconsider retention after tab releases or selection changes.
    pub fn prune_all(&mut self) {
        let selected = self.selected.clone();
        let retire: Vec<_> = self
            .views
            .values()
            .filter(|view| {
                Some(view.session_id().as_str()) != selected.as_deref() && !view.has_retained_tabs()
            })
            .cloned()
            .collect();
        for view in retire {
            self.views.remove(&view.session_id());
            self.publish();
            view.retire();
        }
    }

    fn publish(&self) {
        let mut views: Vec<_> = self.views.values().collect();
        views.sort_by_key(|view| view.session_id());
        self.source.set(
            views
                .into_iter()
                .map(|view| {
                    let session_id = view.session_id();
                    SidebarSessionViewSnapshot {
                        selected: Some(session_id.as_str()) == self.selected.as_deref(),
                        session_id,
                        reference: view.reference(),
                        retain_tab: view.retain_tab_callback(),
                    }
                })
                .collect(),
        );
    }
}
