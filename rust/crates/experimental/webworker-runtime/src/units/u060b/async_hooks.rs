//! `node:async_hooks` AsyncLocalStorage semantics for the worker runtime.
//!
//! The oracle implements an explicit-switch model because a browser has no
//! async-resource tracking. Rust has no universal async-context carrier either,
//! so this port keeps the same slot order and identity-checked unwinding in a
//! thread-local owner. Synchronous `run` is exact; `run_async` is the native
//! counterpart of the oracle's promise-bound boundary lifetime. The
//! snapshot/restore faces are type-erased precisely so the module loader can
//! carry causality across suspension points without knowing store types.

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_INSTANCE_ID: AtomicUsize = AtomicUsize::new(1);
static NEXT_SLOT_ID: AtomicUsize = AtomicUsize::new(1);

fn next_slot() -> usize {
    NEXT_SLOT_ID.fetch_add(1, Ordering::Relaxed)
}

trait ErasedStorage {
    fn captured_store(&self) -> Option<Box<dyn Any>>;
    fn has_explicit_context(&self) -> bool;
    fn clone_boxed_store(&self, value: &Option<Box<dyn Any>>) -> Option<Box<dyn Any>>;
    fn replace_overlay(&self, value: Option<Box<dyn Any>>) -> Box<dyn Any>;
    fn restore_overlay(&self, previous: Box<dyn Any>);
    fn replace_resumed(&self, value: Option<Box<dyn Any>>) -> Box<dyn Any>;
    fn restore_resumed(&self, previous: Box<dyn Any>);
}

struct Entry<T> {
    id: usize,
    store: Option<T>,
}

struct Overlay<T> {
    id: usize,
    store: Option<T>,
}

struct StorageState<T> {
    id: usize,
    entries: RefCell<Vec<Entry<T>>>,
    overlay: RefCell<Option<Overlay<T>>>,
    ambients: RefCell<Vec<Overlay<T>>>,
    resumed: RefCell<Option<Overlay<T>>>,
}

impl<T: Clone + 'static> StorageState<T> {
    fn effective_store(&self) -> Option<T> {
        if let Some(slot) = self.overlay.borrow().as_ref() {
            return slot.store.clone();
        }
        if let Some(slot) = self.resumed.borrow().as_ref() {
            return slot.store.clone();
        }
        if let Some(slot) = self.ambients.borrow().last() {
            return slot.store.clone();
        }
        self.entries
            .borrow()
            .last()
            .and_then(|slot| slot.store.clone())
    }
}

fn downcast_store<T: Clone + 'static>(value: Option<Box<dyn Any>>) -> Option<T> {
    value.map(|boxed| {
        *boxed
            .downcast::<T>()
            .expect("async local storage snapshot type mismatch")
    })
}

impl<T: Clone + 'static> ErasedStorage for StorageState<T> {
    fn captured_store(&self) -> Option<Box<dyn Any>> {
        self.effective_store()
            .map(|value| Box::new(value) as Box<dyn Any>)
    }

    fn has_explicit_context(&self) -> bool {
        self.overlay.borrow().is_some()
            || self.resumed.borrow().is_some()
            || !self.ambients.borrow().is_empty()
            || !self.entries.borrow().is_empty()
    }

    fn clone_boxed_store(&self, value: &Option<Box<dyn Any>>) -> Option<Box<dyn Any>> {
        value.as_ref().map(|boxed| {
            let typed = boxed
                .downcast_ref::<T>()
                .expect("async local storage snapshot type mismatch");
            Box::new(typed.clone()) as Box<dyn Any>
        })
    }

    fn replace_overlay(&self, value: Option<Box<dyn Any>>) -> Box<dyn Any> {
        let typed = downcast_store::<T>(value);
        let slot = Overlay {
            id: next_slot(),
            store: typed,
        };
        let id = slot.id;
        let previous = self.overlay.borrow_mut().replace(slot);
        Box::new((id, previous)) as Box<dyn Any>
    }

    fn restore_overlay(&self, previous: Box<dyn Any>) {
        let (_, previous) = *previous
            .downcast::<(usize, Option<Overlay<T>>)>()
            .expect("async local storage overlay restore type mismatch");
        *self.overlay.borrow_mut() = previous;
    }

    fn replace_resumed(&self, value: Option<Box<dyn Any>>) -> Box<dyn Any> {
        let typed = downcast_store::<T>(value);
        let slot = Overlay {
            id: next_slot(),
            store: typed,
        };
        let id = slot.id;
        let previous = self.resumed.borrow_mut().replace(slot);
        Box::new((id, previous)) as Box<dyn Any>
    }

    fn restore_resumed(&self, previous: Box<dyn Any>) {
        let (installed_id, previous) = *previous
            .downcast::<(usize, Option<Overlay<T>>)>()
            .expect("async local storage resumed restore type mismatch");
        let mut current = self.resumed.borrow_mut();
        if current.as_ref().is_some_and(|slot| slot.id == installed_id) {
            *current = previous;
        }
    }
}

thread_local! {
    static INSTANCES: RefCell<HashMap<usize, Weak<dyn ErasedStorage>>> = RefCell::new(HashMap::new());
}

fn live_instances() -> Vec<Rc<dyn ErasedStorage>> {
    INSTANCES.with(|instances| {
        let mut instances = instances.borrow_mut();
        let mut live = vec![];
        instances.retain(|_, weak| {
            if let Some(instance) = weak.upgrade() {
                live.push(instance);
                true
            } else {
                false
            }
        });
        live
    })
}

/// One instance's captured store. The box is type-checked by the instance it
/// belongs to when the snapshot is installed.
pub struct CapturedStore {
    instance: Rc<dyn ErasedStorage>,
    store: Option<Box<dyn Any>>,
}

impl Clone for CapturedStore {
    fn clone(&self) -> Self {
        Self {
            instance: self.instance.clone(),
            store: self.instance.clone_boxed_store(&self.store),
        }
    }
}

/// Opaque context copy produced by [`capture_async_context`].
pub type AsyncContextSnapshot = Vec<CapturedStore>;
/// Opaque ambient copy produced by [`snapshot_all`]; covers every live instance.
pub type AmbientSnapshot = Vec<CapturedStore>;

/// Node's AsyncLocalStorage face, restricted to the members the host tree uses.
pub struct AsyncLocalStorage<T: Clone + 'static> {
    state: Rc<StorageState<T>>,
}

impl<T: Clone + 'static> AsyncLocalStorage<T> {
    pub fn new() -> Self {
        let state = Rc::new(StorageState {
            id: NEXT_INSTANCE_ID.fetch_add(1, Ordering::Relaxed),
            entries: RefCell::new(vec![]),
            overlay: RefCell::new(None),
            ambients: RefCell::new(vec![]),
            resumed: RefCell::new(None),
        });
        let erased: Rc<dyn ErasedStorage> = state.clone();
        INSTANCES.with(|instances| {
            instances
                .borrow_mut()
                .insert(state.id, Rc::downgrade(&erased));
        });
        Self { state }
    }

    /// Run a synchronous callback with the store visible for its extent.
    /// Nested boundaries shadow outer ambient/resumed state and all removals
    /// happen by slot identity, exactly as the oracle requires.
    pub fn run<R>(&self, store: Option<T>, callback: impl FnOnce() -> R) -> R {
        let entry_id = next_slot();
        let ambient_id = next_slot();
        self.state.entries.borrow_mut().push(Entry {
            id: entry_id,
            store: store.clone(),
        });
        self.state.ambients.borrow_mut().push(Overlay {
            id: ambient_id,
            store,
        });
        let restore_overlay = self.state.overlay.borrow_mut().take();
        let restore_resumed = self.state.resumed.borrow_mut().take();
        let remove = |state: &Rc<StorageState<T>>| {
            state
                .ambients
                .borrow_mut()
                .retain(|slot| slot.id != ambient_id);
            if state.resumed.borrow().is_none() {
                *state.resumed.borrow_mut() = restore_resumed;
            }
            state
                .entries
                .borrow_mut()
                .retain(|slot| slot.id != entry_id);
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(callback));
        *self.state.overlay.borrow_mut() = restore_overlay;
        remove(&self.state);
        match result {
            Ok(value) => value,
            Err(payload) => std::panic::resume_unwind(payload),
        }
    }

    /// Async counterpart of the oracle's promise-boundary lifetime. The store
    /// remains installed until the future settles, including across `.await`.
    pub async fn run_async<R, Fut>(&self, store: Option<T>, callback: impl FnOnce() -> Fut) -> R
    where
        Fut: std::future::Future<Output = R>,
    {
        let entry_id = next_slot();
        let ambient_id = next_slot();
        self.state.entries.borrow_mut().push(Entry {
            id: entry_id,
            store: store.clone(),
        });
        self.state.ambients.borrow_mut().push(Overlay {
            id: ambient_id,
            store,
        });
        let restore_overlay = self.state.overlay.borrow_mut().take();
        let restore_resumed = self.state.resumed.borrow_mut().take();
        let result = callback().await;
        *self.state.overlay.borrow_mut() = restore_overlay;
        self.state
            .ambients
            .borrow_mut()
            .retain(|slot| slot.id != ambient_id);
        if self.state.resumed.borrow().is_none() {
            *self.state.resumed.borrow_mut() = restore_resumed;
        }
        self.state
            .entries
            .borrow_mut()
            .retain(|slot| slot.id != entry_id);
        result
    }

    /// Current store in the oracle's slot order: hook overlay, resumed ambient,
    /// boundary ambient, then folding stack.
    pub fn get_store(&self) -> Option<T> {
        self.state.effective_store()
    }

    pub fn exit<R>(&self, callback: impl FnOnce() -> R) -> R {
        self.run(None, callback)
    }

    /// Enter a boundary lasting until [`disable`](Self::disable).
    pub fn enter_with(&self, store: T) {
        self.state.entries.borrow_mut().push(Entry {
            id: next_slot(),
            store: Some(store),
        });
    }

    /// Drop every slot; teardown calls this unconditionally.
    pub fn disable(&self) {
        self.state.entries.borrow_mut().clear();
        *self.state.overlay.borrow_mut() = None;
        self.state.ambients.borrow_mut().clear();
        *self.state.resumed.borrow_mut() = None;
    }
}

impl<T: Clone + 'static> Default for AsyncLocalStorage<T> {
    fn default() -> Self {
        Self::new()
    }
}

fn capture_instance(
    instance: &Rc<dyn ErasedStorage>,
    include_inert: bool,
) -> Option<CapturedStore> {
    let store = instance.captured_store();
    if !include_inert && store.is_none() && !instance.has_explicit_context() {
        return None;
    }
    Some(CapturedStore {
        instance: instance.clone(),
        store,
    })
}

/// Copy every live instance's current store, or `None` when no instance has a
/// store or explicit context.
pub fn capture_async_context() -> Option<AsyncContextSnapshot> {
    let captured: Vec<_> = live_instances()
        .iter()
        .filter_map(|instance| capture_instance(instance, false))
        .collect();
    if captured.is_empty() {
        None
    } else {
        Some(captured)
    }
}

/// Run `callback` with a captured context restored into the overlay slots.
pub fn run_with_async_context<R>(
    snapshot: Option<&AsyncContextSnapshot>,
    callback: impl FnOnce() -> R,
) -> R {
    let Some(snapshot) = snapshot else {
        return callback();
    };
    let previous: Vec<_> = snapshot
        .iter()
        .map(|captured| {
            (
                captured.instance.clone(),
                captured
                    .instance
                    .replace_overlay(captured.instance.clone_boxed_store(&captured.store)),
            )
        })
        .collect();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(callback));
    for (instance, token) in previous {
        instance.restore_overlay(token);
    }
    match result {
        Ok(value) => value,
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

/// Capture the current context now and restore it around every invocation of
/// the returned closure.
pub fn bind_async_context<Args, R>(callback: impl Fn(Args) -> R) -> impl Fn(Args) -> R {
    let snapshot = capture_async_context();
    move |args| run_with_async_context(snapshot.as_ref(), || callback(args))
}

/// Run a callback at the context root: every live instance reads `None`.
pub fn run_at_async_context_root<R>(callback: impl FnOnce() -> R) -> R {
    let root: Vec<CapturedStore> = live_instances()
        .into_iter()
        .map(|instance| CapturedStore {
            instance,
            store: None,
        })
        .collect();
    run_with_async_context(Some(&root), callback)
}

/// Copy every live instance's effective store, including inert explicit reads,
/// for the await-lowering pause point.
pub fn snapshot_all() -> AmbientSnapshot {
    live_instances()
        .iter()
        .filter_map(|instance| capture_instance(instance, true))
        .collect()
}

/// Install an ambient snapshot. The returned disposer restores prior resumed
/// state only when this installation is still current, by slot identity.
pub fn restore_all(snapshot: &AmbientSnapshot) -> impl FnOnce() {
    let installed: Vec<_> = snapshot
        .iter()
        .map(|captured| {
            (
                captured.instance.clone(),
                captured
                    .instance
                    .replace_resumed(captured.instance.clone_boxed_store(&captured.store)),
            )
        })
        .collect();
    move || {
        for (instance, token) in installed {
            instance.restore_resumed(token);
        }
    }
}

/// Snapshot face consumed by the module loader's await rewriting.
pub struct AlsCausality;

impl AlsCausality {
    pub fn snapshot() -> AmbientSnapshot {
        snapshot_all()
    }

    /// The rewrite has no place to retain a disposer, so this deliberately
    /// publishes the resumed context and drops the restoration token.
    pub fn restore(snapshot: &AmbientSnapshot) {
        let _disposer = restore_all(snapshot);
    }
}

/// Duck-typed thenable probe matching the oracle for projected JavaScript
/// values. Native closures are not representable in `serde_json::Value`, so the
/// host bridge marks function-like objects by carrying a callable `then` member.
pub fn is_thenable(value: &serde_json::Value) -> bool {
    value
        .as_object()
        .is_some_and(|object| object.contains_key("then"))
}

/// Async ids are not tracked; a stable id keeps callers that log it working.
pub fn execution_async_id() -> u64 {
    1
}

/// Trigger ids are not tracked either.
pub fn trigger_async_id() -> u64 {
    0
}

/// Exact failure text of the oracle's unavailable hook face.
pub fn create_hook_error() -> String {
    "web-preview: node:async_hooks.createHook is not available in the worker host".into()
}

pub fn create_hook() -> Result<(), String> {
    Err(create_hook_error())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_boundaries_shadow_and_clear() {
        let als = AsyncLocalStorage::new();
        assert_eq!(als.get_store(), None::<String>);
        let returned = als.run(Some("inner".to_owned()), || {
            assert_eq!(als.get_store().as_deref(), Some("inner"));
            42
        });
        assert_eq!(returned, 42);
        assert_eq!(als.get_store(), None::<String>);

        als.run(Some("outer".to_owned()), || {
            assert_eq!(als.get_store().as_deref(), Some("outer"));
            als.run(Some("inner".to_owned()), || {
                assert_eq!(als.get_store().as_deref(), Some("inner"));
            });
            assert_eq!(als.get_store().as_deref(), Some("outer"));
        });
    }

    #[test]
    fn captured_context_republishes() {
        let als = AsyncLocalStorage::<String>::new();
        let mut snapshot = None;
        als.run(Some("captured".into()), || {
            snapshot = capture_async_context();
        });
        assert_eq!(als.get_store(), None);
        run_with_async_context(snapshot.as_ref(), || {
            assert_eq!(als.get_store().as_deref(), Some("captured"));
        });
        assert_eq!(als.get_store(), None);
    }

    #[test]
    fn ambient_snapshot_restores_every_live_instance() {
        let first = AsyncLocalStorage::<String>::new();
        let second = AsyncLocalStorage::<u32>::new();
        let mut paused = None;
        first.run(Some("a".into()), || {
            second.run(Some(7), || {
                paused = Some(AlsCausality::snapshot());
            });
        });
        assert_eq!(first.get_store(), None);
        assert_eq!(second.get_store(), None);
        AlsCausality::restore(paused.as_ref().expect("snapshot"));
        assert_eq!(first.get_store().as_deref(), Some("a"));
        assert_eq!(second.get_store(), Some(7));
        first.run(Some("b".into()), || {
            assert_eq!(first.get_store().as_deref(), Some("b"));
        });
    }

    #[test]
    fn root_dispatch_does_not_inherit() {
        let als = AsyncLocalStorage::<String>::new();
        als.run(Some("caller".into()), || {
            run_at_async_context_root(|| {
                assert_eq!(als.get_store(), None);
            });
            assert_eq!(als.get_store().as_deref(), Some("caller"));
        });
    }
}
