//! In-memory pin choices for the global panel launchers (`panel-pins.ts`).

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use crate::units::u168c::ObservableSnapshot;

/// Panel whose launcher always shows and never enters the customization list.
pub const FIXED_PANEL_ID: &str = "plugins";

/// An effect disposer matching the store/service subscription shape.
pub type Subscription = Box<dyn FnOnce() + Send>;

type Listener = Arc<dyn Fn() + Send + Sync>;

struct SharedPins {
    snapshot: RwLock<Arc<Vec<String>>>,
    listeners: Mutex<HashMap<usize, Listener>>,
    next_listener: AtomicUsize,
}

impl SharedPins {
    fn new() -> Self {
        Self {
            snapshot: RwLock::new(Arc::new(Vec::new())),
            listeners: Mutex::new(HashMap::new()),
            next_listener: AtomicUsize::new(1),
        }
    }

    fn notify(&self) {
        let listeners: Vec<Listener> = self
            .listeners
            .lock()
            .expect("panel pin listeners poisoned")
            .values()
            .cloned()
            .collect();
        for listener in listeners {
            listener();
        }
    }
}

/// Observable readonly list of unpinned panel ids.
///
/// The returned `Arc` is stable until the list changes, mirroring the
/// reference-stable `readonly string[]` snapshot used by React uSES bindings.
#[derive(Clone)]
pub struct PanelPinSnapshot {
    shared: Arc<SharedPins>,
}

impl PanelPinSnapshot {
    /// Read the current immutable unpinned-id list.
    pub fn get_snapshot(&self) -> Arc<Vec<String>> {
        self.shared
            .snapshot
            .read()
            .expect("panel pin snapshot poisoned")
            .clone()
    }

    /// Adapt this source to the slot contract's generic observable facade.
    pub fn observable(&self) -> ObservableSnapshot<Arc<Vec<String>>> {
        let get_source = self.clone();
        let subscribe_source = self.clone();
        ObservableSnapshot::new(
            Arc::new(move || get_source.get_snapshot()),
            Arc::new(move |listener| subscribe_source.subscribe(listener)),
        )
    }

    /// Subscribe to actual list changes; no-op writes never republish.
    pub fn subscribe(&self, listener: Listener) -> Subscription {
        let id = self.shared.next_listener.fetch_add(1, Ordering::Relaxed);
        self.shared
            .listeners
            .lock()
            .expect("panel pin listeners poisoned")
            .insert(id, listener);
        let shared = Arc::clone(&self.shared);
        Box::new(move || {
            shared
                .listeners
                .lock()
                .expect("panel pin listeners poisoned")
                .remove(&id);
        })
    }
}

/// Unpinned panel ids and their only mutation.
#[derive(Clone)]
pub struct PanelPins {
    /// Unpinned panel ids; ids of panels that are not registered stay listed.
    pub unpinned: PanelPinSnapshot,
    shared: Arc<SharedPins>,
}

impl PanelPins {
    /// Pin or unpin one panel launcher; the fixed panel and repeated choices are ignored.
    pub fn set_pinned(&self, id: &str, pinned: bool) {
        if id == FIXED_PANEL_ID {
            return;
        }
        let changed = {
            let mut current = self
                .shared
                .snapshot
                .write()
                .expect("panel pin snapshot poisoned");
            let contains = current.iter().any(|entry| entry == id);
            if pinned == !contains {
                // `pinned != current.includes(id)` in the source returns before writing.
                return;
            }
            let next = if pinned {
                current
                    .iter()
                    .filter(|entry| entry.as_str() != id)
                    .cloned()
                    .collect::<Vec<_>>()
            } else {
                let mut rows = (**current).clone();
                rows.push(id.to_owned());
                rows
            };
            *current = Arc::new(next);
            true
        };
        if changed {
            self.shared.notify();
        }
    }

    /// Convenience projection used by the native shell: fixed or not explicitly unpinned.
    pub fn is_pinned(&self, id: &str) -> bool {
        id == FIXED_PANEL_ID || !self.unpinned.get_snapshot().iter().any(|entry| entry == id)
    }
}

/// Create the process-local in-memory panel pin list.
///
/// No local-storage or settings restoration occurs; the TypeScript migration
/// intentionally ignores the legacy `dsh.slot.manual-order.sidebar.panellist.v1` key.
pub fn create_panel_pins() -> PanelPins {
    let shared = Arc::new(SharedPins::new());
    PanelPins {
        unpinned: PanelPinSnapshot {
            shared: Arc::clone(&shared),
        },
        shared,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn keeps_unpinned_ids_in_memory_in_insertion_order() {
        let pins = create_panel_pins();
        let calls = Arc::new(AtomicUsize::new(0));
        let listener_calls = Arc::clone(&calls);
        let _subscription = pins.unpinned.subscribe(Arc::new(move || {
            listener_calls.fetch_add(1, Ordering::Relaxed);
        }));
        let initial = pins.unpinned.get_snapshot();
        assert!(initial.is_empty());
        assert!(Arc::ptr_eq(&initial, &pins.unpinned.get_snapshot()));
        pins.set_pinned("notes", false);
        pins.set_pinned("tasks", false);
        assert_eq!(pins.unpinned.get_snapshot().as_slice(), ["notes", "tasks"]);
        assert_eq!(calls.load(Ordering::Relaxed), 2);
        assert!(create_panel_pins().unpinned.get_snapshot().is_empty());
        pins.set_pinned("notes", true);
        assert_eq!(pins.unpinned.get_snapshot().as_slice(), ["tasks"]);
    }

    #[test]
    fn ignores_plugins_and_repeated_choices_without_republishing() {
        let pins = create_panel_pins();
        pins.set_pinned("notes", false);
        let snapshot = pins.unpinned.get_snapshot();
        let calls = Arc::new(AtomicUsize::new(0));
        let listener_calls = Arc::clone(&calls);
        let _subscription = pins.unpinned.subscribe(Arc::new(move || {
            listener_calls.fetch_add(1, Ordering::Relaxed);
        }));
        pins.set_pinned(FIXED_PANEL_ID, false);
        pins.set_pinned("notes", false);
        pins.set_pinned("absent", true);
        assert!(Arc::ptr_eq(&snapshot, &pins.unpinned.get_snapshot()));
        assert_eq!(calls.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn keeps_ids_of_panels_that_are_not_registered() {
        let pins = create_panel_pins();
        pins.set_pinned("removed-plugin", false);
        pins.set_pinned("notes", false);
        assert_eq!(
            pins.unpinned.get_snapshot().as_slice(),
            ["removed-plugin", "notes"]
        );
    }
}
