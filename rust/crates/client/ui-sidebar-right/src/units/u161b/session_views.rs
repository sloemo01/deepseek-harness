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
    pub fn mount(&self) -> impl Fn() + use<> {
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
        let held = Rc::new(RefCell::new(true));
        let release_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        let listener_slot = release_slot.clone();
        let listener_id = signal.add_listener(Rc::new(move || {
            let release = listener_slot.borrow().clone();
            if let Some(release) = release {
                release();
            }
        }));
        let release: Rc<dyn Fn()> = Rc::new({
            let held = held.clone();
            let tab_id = tab_id.clone();
            let signal = signal.clone();
            let release_slot = release_slot.clone();
            move || {
                if !*held.borrow() {
                    return;
                }
                *held.borrow_mut() = false;
                signal.remove_listener(listener_id);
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
                let _keep_cycle_until_release = &release_slot;
                on_tab_release(&session);
            }
        });
        *release_slot.borrow_mut() = Some(release.clone());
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

/// Mutable collection facts shared with view release callbacks.
struct SessionViewsShared {
    views: HashMap<String, Rc<SidebarSessionView>>,
    selected: Option<String>,
    closed: bool,
    source: SnapshotStore<Vec<SidebarSessionViewSnapshot>>,
}

fn publish_views(shared: &Rc<RefCell<SessionViewsShared>>) {
    let (source, mut views) = {
        let shared = shared.borrow();
        (
            shared.source.clone(),
            shared.views.values().cloned().collect::<Vec<_>>(),
        )
    };
    views.sort_by_key(|view| view.session_id());
    let selected = shared.borrow().selected.clone();
    source.set(
        views
            .into_iter()
            .map(|view| {
                let session_id = view.session_id();
                SidebarSessionViewSnapshot {
                    selected: Some(session_id.as_str()) == selected.as_deref(),
                    session_id,
                    reference: view.reference(),
                    retain_tab: view.retain_tab_callback(),
                }
            })
            .collect(),
    );
}

fn prune_view(shared: &Rc<RefCell<SessionViewsShared>>, view: &Rc<SidebarSessionView>) {
    let session_id = view.session_id();
    let should = {
        let shared = shared.borrow();
        Some(session_id.as_str()) != shared.selected.as_deref()
            && !view.has_retained_tabs()
            && shared
                .views
                .get(&session_id)
                .is_some_and(|held| Rc::ptr_eq(held, view))
    };
    if !should {
        return;
    }
    shared.borrow_mut().views.remove(&session_id);
    // Render targets are withdrawn before an unmounted view can release its reference.
    publish_views(shared);
    view.retire();
}

fn prune_all_views(shared: &Rc<RefCell<SessionViewsShared>>) {
    let views = shared.borrow().views.values().cloned().collect::<Vec<_>>();
    for view in views {
        prune_view(shared, &view);
    }
}

/// Selects and retires views; injected dependencies own global teardown.
pub struct SidebarSessionViews {
    shared: Rc<RefCell<SessionViewsShared>>,
    views_by_reference: Rc<RefCell<HashMap<SidebarSessionReference, Rc<SidebarSessionView>>>>,
    allocator: Rc<dyn SidebarSessionAllocator>,
}

impl SidebarSessionViews {
    pub fn new(allocator: Rc<dyn SidebarSessionAllocator>) -> Self {
        Self {
            shared: Rc::new(RefCell::new(SessionViewsShared {
                views: HashMap::new(),
                selected: None,
                closed: false,
                source: create_snapshot_store(Vec::new()),
            })),
            views_by_reference: Rc::new(RefCell::new(HashMap::new())),
            allocator,
        }
    }

    /// Read-only selected and retained targets observed by the root renderer.
    pub fn source(&self) -> SnapshotStore<Vec<SidebarSessionViewSnapshot>> {
        self.shared.borrow().source.clone()
    }

    /// Change the foreground session while preserving retained background views.
    pub fn select(&mut self, session_id: Option<&str>) {
        {
            let mut shared = self.shared.borrow_mut();
            if shared.closed || shared.selected.as_deref() == session_id {
                return;
            }
            shared.selected = session_id.map(str::to_owned);
            if let Some(session_id) = session_id {
                if !shared.views.contains_key(session_id) {
                    let reference = self.allocator.retain(session_id);
                    let views_by_reference = self.views_by_reference.clone();
                    let on_dispose: Rc<dyn Fn(&SidebarSessionReference)> =
                        Rc::new(move |reference| {
                            views_by_reference.borrow_mut().remove(reference);
                        });
                    let weak_shared = Rc::downgrade(&self.shared);
                    let on_tab_release: Rc<dyn Fn(&str)> = Rc::new(move |session| {
                        let Some(shared) = weak_shared.upgrade() else {
                            return;
                        };
                        let view = shared.borrow().views.get(session).cloned();
                        if let Some(view) = view {
                            prune_view(&shared, &view);
                        }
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
                    shared.views.insert(session_id.into(), view.clone());
                    self.views_by_reference.borrow_mut().insert(reference, view);
                }
            }
        }
        prune_all_views(&self.shared);
        publish_views(&self.shared);
    }

    /// Bind a committed root; release retired references after that root unmounts.
    pub fn mount(&self, reference: &SidebarSessionReference) -> Result<Box<dyn Fn()>, String> {
        let view = self.views_by_reference.borrow().get(reference).cloned();
        let Some(view) = view else {
            if self.shared.borrow().closed {
                return Ok(Box::new(|| {}));
            }
            return Err("Sidebar Session view reference is no longer owned".into());
        };
        let release = view.mount();
        Ok(Box::new(move || release()))
    }

    /// Plugin shutdown releases every view, including any awaiting a native unmount.
    pub fn dispose(&mut self) {
        let views: Vec<_> = {
            let mut shared = self.shared.borrow_mut();
            shared.closed = true;
            shared.views.clear();
            shared.source.set(Vec::new());
            self.views_by_reference.borrow().values().cloned().collect()
        };
        self.views_by_reference.borrow_mut().clear();
        for view in views {
            view.dispose();
        }
    }

    /// Reconsider retention after external lifecycle events.
    pub fn prune_all(&mut self) {
        prune_all_views(&self.shared);
    }
}
