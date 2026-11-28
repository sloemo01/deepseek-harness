//! Browser-wide trajectory viewing preferences, ported from
//! `duration-store.ts` and `string-wrapping-store.ts`. The TypeScript originals
//! persist through `client/store`; the Rust port keeps the same keys and the
//! same observable-source contract (stable snapshot until the fact moves) for
//! the native shell's preference store to bind.

use std::sync::{Arc, RwLock};

/// Persistence key for the duration preference.
pub const DURATION_STORE_KEY: &str = "dsh.trajectory.duration";
/// Persistence key for the JSON-string wrapping preference.
pub const STRING_WRAPPING_STORE_KEY: &str = "dsh.trajectory.jsonStringWrapping";

/// A minimal snapshot store: one boolean fact plus change listeners, the
/// shape `createSnapshotStore` exposes for these two preferences.
pub struct BoolPreferenceStore {
    key: &'static str,
    value: RwLock<bool>,
    listeners: RwLock<Vec<Arc<dyn Fn(bool) + Send + Sync>>>,
}

impl BoolPreferenceStore {
    fn new(key: &'static str, initial: bool) -> Self {
        Self {
            key,
            value: RwLock::new(initial),
            listeners: RwLock::new(Vec::new()),
        }
    }

    /// The persistence key the shell writes this fact under.
    pub fn key(&self) -> &'static str {
        self.key
    }

    /// Current snapshot.
    pub fn get(&self) -> bool {
        *self.value.read().expect("preference store poisoned")
    }

    /// Publish a new fact; listeners fire only when it moves.
    pub fn set(&self, next: bool) {
        let changed = {
            let mut value = self.value.write().expect("preference store poisoned");
            if *value == next {
                false
            } else {
                *value = next;
                true
            }
        };
        if changed {
            for listener in self
                .listeners
                .read()
                .expect("preference store poisoned")
                .iter()
            {
                listener(next);
            }
        }
    }

    /// Observe changes. The listener is not called for the current value.
    pub fn subscribe(&self, listener: Arc<dyn Fn(bool) + Send + Sync>) {
        self.listeners
            .write()
            .expect("preference store poisoned")
            .push(listener);
    }
}

/// Create the browser-wide trajectory duration preference source.
pub fn create_trajectory_duration_store() -> BoolPreferenceStore {
    BoolPreferenceStore::new(DURATION_STORE_KEY, false)
}

/// Create the browser-wide default for expanded JSON strings.
pub fn create_trajectory_string_wrapping_store() -> BoolPreferenceStore {
    BoolPreferenceStore::new(STRING_WRAPPING_STORE_KEY, false)
}
