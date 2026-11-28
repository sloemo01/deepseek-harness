//! Observable snapshots and the shared popup viewing-state store.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use super::types::{ContextMenuTarget, MenuActionView, MenuPoint};

/// Full-opacity toast hold before the one-second fade starts.
pub const TOAST_HOLD_MS: u64 = 3000;
/// Toast fade duration.
pub const TOAST_FADE_MS: u64 = 1000;
/// Shared menu transition timings (`MENU_TRANSITION_MS`).
pub const MENU_TRANSITION_ENTER_MS: u64 = 40;
pub const MENU_TRANSITION_DISMISS_MS: u64 = 80;
pub const MENU_TRANSITION_REPLACE_MS: u64 = 10;
pub const MENU_TRANSITION_PREPARE_MS: u64 = 20;

/// Subscription returned by an observable source. Dropping it unsubscribes.
pub struct Subscription(Option<Box<dyn FnOnce()>>);

impl Subscription {
    pub fn new(dispose: impl FnOnce() + 'static) -> Self {
        Self(Some(Box::new(dispose)))
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some(dispose) = self.0.take() {
            dispose();
        }
    }
}

/// Narrow observable surface needed by observed menu inputs.
pub trait Observable {
    fn subscribe(&self, listener: Rc<dyn Fn()>) -> Subscription;
}

struct Inner<T> {
    state: RefCell<Rc<T>>,
    listeners: RefCell<Vec<(u64, Rc<dyn Fn()>)>>,
    next_listener: Cell<u64>,
}

/// Observable single-value store with synchronous publication and stable
/// snapshot identities, matching `createSnapshotStore` used by the source.
pub struct SnapshotStore<T> {
    inner: Rc<Inner<T>>,
}

impl<T> Clone for SnapshotStore<T> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl<T: 'static> SnapshotStore<T> {
    pub fn new(initial: T) -> Self {
        Self {
            inner: Rc::new(Inner {
                state: RefCell::new(Rc::new(initial)),
                listeners: RefCell::new(Vec::new()),
                next_listener: Cell::new(0),
            }),
        }
    }

    pub fn snapshot(&self) -> Rc<T> {
        self.inner.state.borrow().clone()
    }

    pub fn set(&self, next: T) {
        *self.inner.state.borrow_mut() = Rc::new(next);
        let listeners: Vec<_> = self
            .inner
            .listeners
            .borrow()
            .iter()
            .map(|(_, listener)| listener.clone())
            .collect();
        for listener in listeners {
            listener();
        }
    }

    pub fn subscribe(&self, listener: Rc<dyn Fn()>) -> Subscription {
        let id = self.inner.next_listener.get();
        self.inner.next_listener.set(id + 1);
        self.inner.listeners.borrow_mut().push((id, listener));
        let inner: Weak<Inner<T>> = Rc::downgrade(&self.inner);
        Subscription::new(move || {
            if let Some(inner) = inner.upgrade() {
                inner
                    .listeners
                    .borrow_mut()
                    .retain(|(other, _)| *other != id);
            }
        })
    }
}

impl<T: 'static> Observable for SnapshotStore<T> {
    fn subscribe(&self, listener: Rc<dyn Fn()>) -> Subscription {
        SnapshotStore::subscribe(self, listener)
    }
}

/// Inline notice action. `on_click` is already ownership-wrapped by the menu controller.
#[derive(Clone)]
pub struct NoticeAction {
    pub label: String,
    pub on_click: Rc<dyn Fn()>,
}

impl std::fmt::Debug for NoticeAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NoticeAction")
            .field("label", &self.label)
            .finish_non_exhaustive()
    }
}

/// Persistent feedback retained after menu dismissal.
#[derive(Clone, Debug)]
pub struct Notice {
    pub id: u64,
    pub text: String,
    pub success: bool,
    pub action: Option<NoticeAction>,
}

/// State projected by `createMenuStore`.
#[derive(Clone, Debug)]
pub struct MenuState {
    pub occurrence: u64,
    pub closing: bool,
    pub replacing: bool,
    pub target: Option<ContextMenuTarget>,
    pub point: MenuPoint,
    pub items: Vec<MenuActionView>,
    pub notice: Option<Notice>,
}

impl Default for MenuState {
    fn default() -> Self {
        Self {
            occurrence: 0,
            closing: false,
            replacing: false,
            target: None,
            point: MenuPoint::default(),
            items: Vec::new(),
            notice: None,
        }
    }
}

/// Root popup store. Writes are the complete mutation API, as in `defineStore`.
#[derive(Clone)]
pub struct MenuStore {
    source: SnapshotStore<MenuState>,
}

impl MenuStore {
    pub fn new() -> Self {
        Self {
            source: SnapshotStore::new(MenuState::default()),
        }
    }

    pub fn source(&self) -> SnapshotStore<MenuState> {
        self.source.clone()
    }

    pub fn snapshot(&self) -> Rc<MenuState> {
        self.source.snapshot()
    }

    pub fn open(&self, target: ContextMenuTarget, point: MenuPoint) {
        let current = self.snapshot();
        let mut next = (*current).clone();
        next.occurrence += 1;
        next.closing = false;
        next.replacing = false;
        next.target = Some(target);
        next.point = point;
        next.items = Vec::new();
        self.source.set(next);
    }

    pub fn items(&self, items: Vec<MenuActionView>) {
        let current = self.snapshot();
        let mut next = (*current).clone();
        next.items = items;
        self.source.set(next);
    }

    pub fn exit(&self, replacing: bool) {
        let current = self.snapshot();
        let mut next = (*current).clone();
        next.closing = true;
        next.replacing = replacing;
        self.source.set(next);
    }

    pub fn close(&self) {
        let current = self.snapshot();
        let mut next = (*current).clone();
        next.target = None;
        next.items = Vec::new();
        self.source.set(next);
    }

    pub fn notify(&self, notice: Option<Notice>) {
        let current = self.snapshot();
        let mut next = (*current).clone();
        next.notice = notice;
        self.source.set(next);
    }
}

impl Default for MenuStore {
    fn default() -> Self {
        Self::new()
    }
}

/// Create the root popup store (`createMenuStore`).
pub fn create_menu_store() -> MenuStore {
    MenuStore::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn snapshot_identity_is_stable_until_set_and_drop_unsubscribes() {
        let store = SnapshotStore::new(vec![1]);
        let first = store.snapshot();
        assert!(Rc::ptr_eq(&first, &store.snapshot()));
        let calls = Rc::new(Cell::new(0));
        let listener = calls.clone();
        let subscription = store.subscribe(Rc::new(move || listener.set(listener.get() + 1)));
        store.set(vec![2]);
        assert_eq!(calls.get(), 1);
        drop(subscription);
        store.set(vec![3]);
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn menu_store_mutations_match_the_source_actions() {
        let store = create_menu_store();
        let target = ContextMenuTarget::new("session", json!({"sessionId":"s"}));
        store.open(target.clone(), MenuPoint { x: 2.0, y: 3.0 });
        assert_eq!(store.snapshot().occurrence, 1);
        assert_eq!(store.snapshot().target.as_ref(), Some(&target));
        store.items(vec![MenuActionView {
            id: "a".into(),
            label: "A".into(),
            ..Default::default()
        }]);
        store.exit(true);
        assert!(store.snapshot().closing);
        assert!(store.snapshot().replacing);
        store.close();
        assert_eq!(store.snapshot().target, None);
        assert!(store.snapshot().items.is_empty());
        assert!(store.snapshot().closing);
    }
}
