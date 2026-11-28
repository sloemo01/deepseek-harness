//! Client plugin composition facts from `client/index.ts`.
//!
//! Cordis slot/registry wiring belongs to the host composition layer. This
//! module owns every behavior that can be represented without fabricating that
//! external boundary: exact injection names, slot identity/order/locale,
//! lifecycle-local preference stores, dictionary registration data, cache
//! semantics for per-binding snapshots, and the session-availability error.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use crate::units::u132a::locales::{self, TrajectoryLocale, Translator};
use crate::units::u132a::stores::{
    BoolPreferenceStore, create_trajectory_duration_store, create_trajectory_string_wrapping_store,
};

/// Required services in the exact TypeScript declaration order.
pub const INJECT: [&str; 7] = [
    "slots",
    "sessions",
    "uiSession",
    "uiConversation",
    "locale",
    "remote",
    "remote.toolResults",
];

/// Slot registration facts.
pub const SLOT_NAME: &str = "conversation.view";
pub const SLOT_ID: &str = "trajectory";
pub const SLOT_ORDER: u32 = 10;
pub const IMAGE_CHILD_SLOT: &str = "conversation.trajectory.images";

/// TypeScript build-surface facts preserved for integration audits. The Rust
/// product does not invoke tsdown; these constants document the exact oracle
/// build contract represented by this native crate.
pub const TSDOWN_ENTRY_TYPES: [&str; 1] = ["lib/types/index.js"];
pub const TSDOWN_HOST_PHASE: bool = true;
/// `css-modules.d.ts`: every CSS module default export is a string-keyed class map.
pub const CSS_MODULE_CLASSES_SHAPE: &str = "Record<string, string>";

/// Locale dictionaries registered by the plugin, keyed by the shell tags used
/// in the TypeScript dictionaries object.
pub fn dictionaries() -> [(&'static str, &'static [(&'static str, &'static str)]); 8] {
    [
        ("zh", locales::ZH),
        ("en", locales::EN),
        ("ja", locales::JA),
        ("es", locales::ES),
        ("fr", locales::FR),
        ("de", locales::DE),
        ("ru", locales::RU),
        ("pt", locales::PT),
    ]
}

/// Registration-time label thunk: callers evaluate it after every locale
/// change rather than caching translated text at registration time.
pub fn view_label(locale: TrajectoryLocale) -> String {
    Translator::new(locale).t("view.trajectory", &[])
}

/// Lifecycle-local browser-wide viewing preferences created in `apply`.
pub struct TrajectoryClientStores {
    duration: BoolPreferenceStore,
    string_wrapping: BoolPreferenceStore,
}

impl TrajectoryClientStores {
    pub fn new() -> Self {
        Self {
            duration: create_trajectory_duration_store(),
            string_wrapping: create_trajectory_string_wrapping_store(),
        }
    }

    pub fn duration(&self) -> &BoolPreferenceStore {
        &self.duration
    }

    pub fn string_wrapping(&self) -> &BoolPreferenceStore {
        &self.string_wrapping
    }

    /// Slot inject face: write the duration preference.
    pub fn set_actual_duration(&self, value: bool) {
        self.duration.set(value);
    }

    /// Slot inject face: sampled default for expanded JSON strings.
    pub fn json_string_wrapping_default(&self) -> bool {
        self.string_wrapping.get()
    }

    /// Slot inject face: write the JSON-string wrapping preference.
    pub fn set_json_string_wrapping_default(&self, value: bool) {
        self.string_wrapping.set(value);
    }
}

impl Default for TrajectoryClientStores {
    fn default() -> Self {
        Self::new()
    }
}

/// Per-binding observable snapshot source. The conversation owner supplies
/// the target; this trait is intentionally identical to the TypeScript bare
/// observable shape (`getSnapshot` + `subscribe`).
pub trait TrajectorySnapshotSource: Send + Sync {
    type Snapshot;
    fn get_snapshot(&self) -> Self::Snapshot;
    fn subscribe(&self, listener: Arc<dyn Fn() + Send + Sync>);
}

/// Factory the ui-conversation integration provides for one binding.
pub type TrajectorySnapshotSourceFactory<S> =
    Arc<dyn Fn() -> Arc<dyn TrajectorySnapshotSource<Snapshot = S>> + Send + Sync>;

/// Cache reproducing `new WeakMap<SessionBinding, ObservableSnapshot>`: one
/// source is created at first use for a binding identity and reused until the
/// integration owner drops the cache entry with the binding.
pub struct TrajectorySnapshotSources<S> {
    factories: RwLock<HashMap<String, TrajectorySnapshotSourceFactory<S>>>,
    sources: RwLock<HashMap<String, Arc<dyn TrajectorySnapshotSource<Snapshot = S>>>>,
}

impl<S> TrajectorySnapshotSources<S> {
    pub fn new() -> Self {
        Self {
            factories: RwLock::new(HashMap::new()),
            sources: RwLock::new(HashMap::new()),
        }
    }

    /// Bind the target factory for a session binding identity.
    pub fn declare_binding(
        &self,
        binding_key: impl Into<String>,
        factory: TrajectorySnapshotSourceFactory<S>,
    ) {
        let key = binding_key.into();
        self.factories
            .write()
            .expect("trajectory sources poisoned")
            .insert(key.clone(), factory);
        self.sources
            .write()
            .expect("trajectory sources poisoned")
            .remove(&key);
    }

    /// Return the cached source for a binding, creating it on first use.
    pub fn source(
        &self,
        binding_key: &str,
    ) -> Option<Arc<dyn TrajectorySnapshotSource<Snapshot = S>>> {
        if let Some(source) = self
            .sources
            .read()
            .expect("trajectory sources poisoned")
            .get(binding_key)
        {
            return Some(Arc::clone(source));
        }
        let factory = self
            .factories
            .read()
            .expect("trajectory sources poisoned")
            .get(binding_key)
            .cloned()?;
        let mut sources = self.sources.write().expect("trajectory sources poisoned");
        if let Some(source) = sources.get(binding_key) {
            return Some(Arc::clone(source));
        }
        let source = factory();
        sources.insert(binding_key.to_string(), Arc::clone(&source));
        Some(source)
    }

    /// Drop the cached source when its session binding is dropped.
    pub fn remove_binding(&self, binding_key: &str) {
        self.factories
            .write()
            .expect("trajectory sources poisoned")
            .remove(binding_key);
        self.sources
            .write()
            .expect("trajectory sources poisoned")
            .remove(binding_key);
    }
}

impl<S> Default for TrajectorySnapshotSources<S> {
    fn default() -> Self {
        Self::new()
    }
}

/// Exact session-availability failure rendered as a plugin invariant error.
pub fn unavailable_session_error(session_id: &str) -> String {
    format!("ui-trajectory: session \"{session_id}\" is unavailable")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn injection_and_slot_facts_match_the_oracle() {
        assert_eq!(INJECT[0], "slots");
        assert_eq!(INJECT[6], "remote.toolResults");
        assert_eq!(SLOT_ORDER, 10);
        assert_eq!(dictionaries().len(), 8);
        assert_eq!(view_label(TrajectoryLocale::En), "Trajectory");
    }

    #[test]
    fn stores_start_false_and_publish_writes() {
        let stores = TrajectoryClientStores::new();
        assert!(!stores.duration().get());
        stores.set_actual_duration(true);
        assert!(stores.duration().get());
        assert!(!stores.json_string_wrapping_default());
        stores.set_json_string_wrapping_default(true);
        assert!(stores.json_string_wrapping_default());
    }

    #[test]
    fn unavailable_error_matches_verbatim() {
        assert_eq!(
            unavailable_session_error("abc"),
            "ui-trajectory: session \"abc\" is unavailable"
        );
    }
}
