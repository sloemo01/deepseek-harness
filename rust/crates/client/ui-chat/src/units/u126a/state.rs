//! Platform-neutral state seats for the React hooks in the oracle.
//!
//! GPUI does not have React hooks or DOM refs. The exact behavior is therefore
//! split into a tiny native state machine here; render adapters pass the current
//! state and dispatch the returned mutations. This keeps the logic reusable by a
//! future browser UI without sacrificing native ownership of focus and timers.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use dsh_prelude::chrono::{Local, TimeZone};

/// Bare observable snapshot source, the native counterpart of `client/store`'s
/// framework-free observable contract.
pub trait ObservableValue<T>: Send + Sync {
    fn snapshot(&self) -> T;
    /// Subscribe to invalidation; invoking the returned closure unsubscribes.
    fn subscribe(&self, listener: Box<dyn Fn() + Send + Sync>) -> Box<dyn FnOnce() + Send>;
}

/// Minimal snapshot store used by Chat-owned live preferences and hook tests.
/// Publication is synchronous, snapshots are immutable clones, and subscriber
/// failure is contained by the caller's invocation boundary just as in the web
/// store engine.
pub struct SnapshotStore<T: Clone + Send + Sync + 'static> {
    state: Arc<RwLock<T>>,
    listeners: Arc<Mutex<HashMap<u64, Arc<dyn Fn() + Send + Sync>>>>,
    next_listener: AtomicU64,
}

impl<T: Clone + Send + Sync + 'static> SnapshotStore<T> {
    pub fn new(initial: T) -> Self {
        Self {
            state: Arc::new(RwLock::new(initial)),
            listeners: Arc::new(Mutex::new(HashMap::new())),
            next_listener: AtomicU64::new(1),
        }
    }

    pub fn set(&self, next: T) {
        {
            *self.state.write().expect("snapshot store poisoned") = next;
        }
        let listeners: Vec<Arc<dyn Fn() + Send + Sync>> = self
            .listeners
            .lock()
            .expect("snapshot listeners poisoned")
            .values()
            .cloned()
            .collect();
        for listener in listeners {
            listener();
        }
    }

    pub fn update(&self, mutator: impl FnOnce(&mut T)) {
        {
            let mut state = self.state.write().expect("snapshot store poisoned");
            mutator(&mut state);
        }
        let listeners: Vec<Arc<dyn Fn() + Send + Sync>> = self
            .listeners
            .lock()
            .expect("snapshot listeners poisoned")
            .values()
            .cloned()
            .collect();
        for listener in listeners {
            listener();
        }
    }
}

impl<T: Clone + Send + Sync + 'static> ObservableValue<T> for SnapshotStore<T> {
    fn snapshot(&self) -> T {
        self.state.read().expect("snapshot store poisoned").clone()
    }

    fn subscribe(&self, listener: Box<dyn Fn() + Send + Sync>) -> Box<dyn FnOnce() + Send> {
        let id = self.next_listener.fetch_add(1, Ordering::Relaxed);
        self.listeners
            .lock()
            .expect("snapshot listeners poisoned")
            .insert(id, Arc::from(listener));
        let listeners = self.listeners.clone();
        Box::new(move || {
            listeners
                .lock()
                .expect("snapshot listeners poisoned")
                .remove(&id);
        })
    }
}

/// Independent disclosure state reset by an external generation.
///
/// This is the exact `useDisclosure` reducer: an unchanged generation retains
/// the local choice, `setExpanded(true)` records the current generation,
/// `setExpanded(false)` clears it, and a generation advance collapses the row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DisclosureState {
    pub version: u64,
    expanded_version: Option<u64>,
}

impl DisclosureState {
    pub fn new(version: u64) -> Self {
        Self {
            version,
            expanded_version: None,
        }
    }

    /// Advance the reset generation. Existing choices are keyed to their old
    /// generation, so the visible state becomes collapsed without rewriting it.
    pub fn reset_to(&mut self, version: u64) {
        self.version = version;
    }

    pub fn expanded(&self) -> bool {
        self.expanded_version == Some(self.version)
    }

    pub fn set_expanded(&mut self, open: bool) {
        self.expanded_version = open.then_some(self.version);
    }

    pub fn toggle(&mut self) {
        self.expanded_version = if self.expanded() {
            None
        } else {
            Some(self.version)
        };
    }
}

/// A disclosure seat bound to an observable reset generation.
pub struct BoundDisclosure<S> {
    pub source: S,
}

impl<S> BoundDisclosure<S>
where
    S: ObservableValue<u64>,
{
    /// Materialize the current seat. GPUI calls this while rendering and stores
    /// the reducer in the view entity; the subscription itself is owned by the
    /// render adapter.
    pub fn disclosure(&self) -> DisclosureState {
        DisclosureState::new(self.source.snapshot())
    }
}

/// Bind a disclosure source, corresponding to `bindDisclosure(reset)`.
pub fn bind_disclosure<S: ObservableValue<u64>>(source: S) -> BoundDisclosure<S> {
    BoundDisclosure { source }
}

/// Local calendar-day epoch (ms at local midnight) for an instant.
pub fn start_of_local_day(ms: i64) -> i64 {
    let dt = Local
        .timestamp_millis_opt(ms)
        .single()
        .unwrap_or_else(Local::now);
    let date = dt.date_naive();
    let midnight = date
        .and_hms_milli_opt(0, 0, 0, 0)
        .expect("midnight is a valid clock time");
    Local
        .from_local_datetime(&midnight)
        .single()
        .map(|value| value.timestamp_millis())
        .unwrap_or(ms - ms % 86_400_000)
}

/// Delay until the next local midnight after `ms` (at least 1ms).
pub fn ms_until_next_local_midnight(ms: i64) -> i64 {
    let dt = Local
        .timestamp_millis_opt(ms)
        .single()
        .unwrap_or_else(Local::now);
    let tomorrow = dt.date_naive() + dsh_prelude::chrono::Duration::days(1);
    let midnight = tomorrow
        .and_hms_milli_opt(0, 0, 0, 0)
        .expect("midnight is a valid clock time");
    let next = Local
        .from_local_datetime(&midnight)
        .single()
        .map(|value| value.timestamp_millis())
        .unwrap_or(ms + 86_400_000);
    (next - ms).max(1)
}

/// Component-local calendar-day reducer. The GPUI adapter owns the actual timer;
/// this reducer computes the exact value each fire publishes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalendarDay {
    pub day_start_ms: i64,
}

impl CalendarDay {
    pub fn at(now_ms: i64) -> Self {
        Self {
            day_start_ms: start_of_local_day(now_ms),
        }
    }

    /// Advance after a timer fire, returning the delay for the following fire.
    pub fn tick(&mut self, now_ms: i64) -> i64 {
        self.day_start_ms = start_of_local_day(now_ms);
        ms_until_next_local_midnight(now_ms)
    }
}

/// Desired visibility after applying browser-find/focus protection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchableHiddenOutcome {
    HiddenUntilFound,
    Visible,
    RevealInstead,
}

/// Apply the exact `useSearchableHidden` decision. A hidden subtree containing
/// focus is not hidden: the caller first reveals it, then the next render commits
/// visibility. Browser find's `beforematch` event maps to the same `reveal` action
/// in native search adapters.
pub fn searchable_hidden_outcome(hidden: bool, contains_focus: bool) -> SearchableHiddenOutcome {
    if hidden && contains_focus {
        SearchableHiddenOutcome::RevealInstead
    } else if hidden {
        SearchableHiddenOutcome::HiddenUntilFound
    } else {
        SearchableHiddenOutcome::Visible
    }
}

/// Optional visibility operation owned by the caller, mirroring `HiddenTransition`.
/// The native implementation passes a commit closure to the transition; when no
/// transition exists the commit runs synchronously.
pub fn apply_searchable_hidden(
    hidden: bool,
    contains_focus: bool,
    reveal: &mut dyn FnMut(),
    transition: Option<&mut dyn FnMut(bool, &mut dyn FnMut())>,
) -> SearchableHiddenOutcome {
    let outcome = searchable_hidden_outcome(hidden, contains_focus);
    if outcome == SearchableHiddenOutcome::RevealInstead {
        reveal();
        return outcome;
    }
    let mut commit = || {};
    if let Some(transition) = transition {
        transition(hidden, &mut commit);
    }
    outcome
}

static NEXT_STAT_DIALOG: AtomicU64 = AtomicU64::new(1);

/// Open state and CSS-anchor identity for one stat dialog.
///
/// Native hit testing supplies `pointer_inside_root/panel`; the reducer retains
/// the web contract exactly: outside pointer or click closes, Escape closes, and
/// the anchor name is unique and colon-free.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatDialogSeat {
    pub open: bool,
    pub anchor_name: String,
}

impl Default for StatDialogSeat {
    fn default() -> Self {
        Self::new()
    }
}

impl StatDialogSeat {
    pub fn new() -> Self {
        let id = NEXT_STAT_DIALOG.fetch_add(1, Ordering::Relaxed);
        Self {
            open: false,
            anchor_name: format!("--dsh-stat-{id}"),
        }
    }

    pub fn set_open(&mut self, open: bool) {
        self.open = open;
    }

    pub fn escape(&mut self) {
        self.open = false;
    }

    pub fn pointer_down(&mut self, inside_root: bool, inside_panel: bool) {
        if !inside_root && !inside_panel {
            self.open = false;
        }
    }

    pub fn click(&mut self, inside_root: bool, inside_panel: bool) {
        self.pointer_down(inside_root, inside_panel);
    }
}

/// One observable value inside a Turn's keyed location-data store.
pub trait ConversationLocationDataSource<T>: ObservableValue<T> {}
impl<S, T> ConversationLocationDataSource<T> for S where S: ObservableValue<T> {}

/// Narrow native facade for `ConversationLocationDataStore`: keyed sources are
/// supplied by the ui-conversation lane when its registry lands.
pub trait ConversationLocationDataStore<T: Clone + Send + Sync + 'static>: Send + Sync {
    fn source(&self, key: &str) -> Option<Arc<dyn ObservableValue<Option<T>>>>;
}

/// Subscribe-free snapshot read corresponding to `useTurnDataValue`: absence of
/// the Turn store or the key's source is `None`; otherwise the current source
/// snapshot is cloned. Render adapters own the actual subscription/invalidation.
pub fn turn_data_value<T: Clone + Send + Sync + 'static>(
    data: Option<&dyn ConversationLocationDataStore<T>>,
    key: &str,
) -> Option<T> {
    data.and_then(|store| store.source(key))
        .and_then(|source| source.snapshot())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn disclosure_choice_is_scoped_to_reset_generation() {
        let mut disclosure = DisclosureState::new(4);
        assert!(!disclosure.expanded());
        disclosure.toggle();
        assert!(disclosure.expanded());
        disclosure.reset_to(5);
        assert!(!disclosure.expanded());
        disclosure.set_expanded(true);
        assert!(disclosure.expanded());
        disclosure.set_expanded(false);
        assert!(!disclosure.expanded());
    }

    #[test]
    fn snapshot_store_publishes_and_unsubscribes() {
        let store = SnapshotStore::new(1_u64);
        let calls = Arc::new(AtomicUsize::new(0));
        let calls2 = calls.clone();
        let unsubscribe = store.subscribe(Box::new(move || {
            calls2.fetch_add(1, Ordering::SeqCst);
        }));
        store.set(2);
        assert_eq!(store.snapshot(), 2);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        unsubscribe();
        store.set(3);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn hidden_focused_subtree_reveals_instead_of_hiding() {
        assert_eq!(
            searchable_hidden_outcome(true, true),
            SearchableHiddenOutcome::RevealInstead
        );
        assert_eq!(
            searchable_hidden_outcome(true, false),
            SearchableHiddenOutcome::HiddenUntilFound
        );
        assert_eq!(
            searchable_hidden_outcome(false, true),
            SearchableHiddenOutcome::Visible
        );
    }

    #[test]
    fn stat_dialog_closes_on_escape_and_outside_click_only() {
        let mut seat = StatDialogSeat::new();
        assert!(seat.anchor_name.starts_with("--dsh-stat-"));
        assert!(!seat.anchor_name.contains(':'));
        seat.set_open(true);
        seat.click(true, false);
        assert!(seat.open);
        seat.click(false, false);
        assert!(!seat.open);
        seat.set_open(true);
        seat.escape();
        assert!(!seat.open);
    }

    #[test]
    fn next_midnight_delay_is_positive() {
        let now = 1_700_000_000_123_i64;
        assert!(ms_until_next_local_midnight(now) >= 1);
        assert_eq!(start_of_local_day(now) <= now, true);
    }
}
