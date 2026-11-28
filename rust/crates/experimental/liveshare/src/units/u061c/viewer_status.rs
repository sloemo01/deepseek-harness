//! What the viewer page states while it cannot show the shared Session's content.
//!
//! Behavior port of `client/viewer-status.ts`. The page keeps one state derived from the
//! share's own answer and from the reads its transport could not complete, and states it
//! in the page; `ready` is the only state that adds nothing.

use std::sync::{Arc, Mutex, Weak};

/// One state the page can be in.
///
/// `Offline` covers an owner that is not connected right now — which the Relay reconnects
/// by itself — and a content read this page lost in transport, which the connection layer
/// re-opens with backoff: both are retried without the reader. `Stopped` and `Expired` are
/// the share's own end; `Reauthenticate` is the reader's sign-in rather than the share;
/// `Connecting` is a page that has not read an answer it can use yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ViewerStatus {
    Ready,
    Invalid,
    Offline,
    Stopped,
    Expired,
    Reauthenticate,
    Unavailable,
    Connecting,
}

impl ViewerStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Invalid => "invalid",
            Self::Offline => "offline",
            Self::Stopped => "stopped",
            Self::Expired => "expired",
            Self::Reauthenticate => "reauthenticate",
            Self::Unavailable => "unavailable",
            Self::Connecting => "connecting",
        }
    }
}

/// Facts the page's state is derived from; a fact no read has stated stays unstated.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ViewerStatusFacts {
    /// Whether the share's owner gateway is connected, as the share's own answer reported it.
    pub owner_online: Option<bool>,
    /// Stable reason code the share's answer carried, when it carried one.
    pub reason: Option<String>,
    /// Whether the page's last read of the share answered nothing it could use.
    pub unconfirmed: Option<bool>,
    /// Whether a read for this share was refused for want of an authenticated reader.
    pub unauthenticated: Option<bool>,
    /// Whether the page's connection to the owner is down while it reconnects by itself.
    pub feed_failed: Option<bool>,
    /// Whether the page could not reach the share at all, as opposed to reading what it said.
    pub unreachable: Option<bool>,
    /// Whether the Relay answered that this share is unknown or deleted.
    pub not_found: Option<bool>,
}

impl ViewerStatusFacts {
    /// Merge the facts one read stated over the facts already held; a read states only the
    /// facts it read and leaves the rest as they were.
    pub fn merged_with(&self, facts: &ViewerStatusFacts) -> ViewerStatusFacts {
        ViewerStatusFacts {
            owner_online: facts.owner_online.or(self.owner_online),
            reason: facts.reason.clone().or_else(|| self.reason.clone()),
            unconfirmed: facts.unconfirmed.or(self.unconfirmed),
            unauthenticated: facts.unauthenticated.or(self.unauthenticated),
            feed_failed: facts.feed_failed.or(self.feed_failed),
            unreachable: facts.unreachable.or(self.unreachable),
            not_found: facts.not_found.or(self.not_found),
        }
    }
}

/// Refusal codes that mean the share itself is over, and the state each one states.
fn share_end_state(reason: &str) -> Option<ViewerStatus> {
    match reason {
        "share-stopped" => Some(ViewerStatus::Stopped),
        "share-expired" => Some(ViewerStatus::Expired),
        _ => None,
    }
}

/// Derive the state the page states from the facts it holds.
///
/// A share the owner ended is that fact whatever else is true, and a refused sign-in is
/// the reader's own problem rather than the share's. A disconnected owner and a content
/// read that failed are both `offline`, because both mean the page cannot read the Session
/// right now and both are retried by the page or the Relay rather than by the reader.
pub fn read_viewer_status(facts: &ViewerStatusFacts) -> ViewerStatus {
    if facts.not_found == Some(true) {
        return ViewerStatus::Invalid;
    }
    if let Some(reason) = facts.reason.as_deref()
        && let Some(ended) = share_end_state(reason)
    {
        return ended;
    }
    if facts.unauthenticated == Some(true) {
        return ViewerStatus::Reauthenticate;
    }
    if facts.owner_online == Some(false) || facts.feed_failed == Some(true) {
        return ViewerStatus::Offline;
    }
    if facts.unreachable == Some(true) {
        return ViewerStatus::Unavailable;
    }
    if facts.unconfirmed == Some(true) {
        return ViewerStatus::Connecting;
    }
    ViewerStatus::Ready
}

/// A snapshot store of one value, mirroring `createSnapshotStore` from the oracle's client
/// store: the current snapshot is readable synchronously and subscribers are notified on
/// every set. Unlike the DOM-store original, delivery is synchronous and in-order.
pub struct SnapshotStore<T: Clone> {
    state: Mutex<SnapshotState<T>>,
}

struct SnapshotState<T: Clone> {
    snapshot: T,
    listeners: Vec<Weak<Mutex<dyn FnMut(&T) + Send>>>,
}

/// Handle to one subscription; dropping it does not unsubscribe — pass it to
/// [`SnapshotStore::unsubscribe`] or keep it alive for as long as the listener applies.
pub type SnapshotListener<T> = Arc<Mutex<dyn FnMut(&T) + Send>>;

impl<T: Clone> SnapshotStore<T> {
    pub fn new(initial: T) -> Self {
        Self {
            state: Mutex::new(SnapshotState {
                snapshot: initial,
                listeners: Vec::new(),
            }),
        }
    }

    /// Read the current snapshot.
    pub fn snapshot(&self) -> T {
        self.state.lock().unwrap().snapshot.clone()
    }

    /// Replace the snapshot and notify every live subscriber.
    pub fn set(&self, value: T) {
        let listeners = {
            let mut state = self.state.lock().unwrap();
            state.snapshot = value.clone();
            state
                .listeners
                .retain(|listener| listener.strong_count() > 0);
            state
                .listeners
                .iter()
                .filter_map(Weak::upgrade)
                .collect::<Vec<_>>()
        };
        for listener in listeners {
            (listener.lock().unwrap())(&value);
        }
    }

    /// Subscribe to future snapshots. The listener runs outside the store lock.
    pub fn subscribe(&self, listener: SnapshotListener<T>) {
        self.state
            .lock()
            .unwrap()
            .listeners
            .push(Arc::downgrade(&listener));
    }
}

/// The page-level viewer status surface: one facts store and the status derived from it.
///
/// The oracle keeps both as module-level snapshot stores owned by the viewer session
/// plugin's lifetime; the native port hangs them on one owner value so each viewer page
/// can hold its own, and [`reset_viewer_status`] returns a page that remounts to
/// `connecting` instead of another page's offline or ended share.
pub struct ViewerStatusSurface {
    facts: SnapshotStore<ViewerStatusFacts>,
    status: SnapshotStore<ViewerStatus>,
}

impl Default for ViewerStatusSurface {
    fn default() -> Self {
        Self::new()
    }
}

impl ViewerStatusSurface {
    pub fn new() -> Self {
        Self {
            facts: SnapshotStore::new(ViewerStatusFacts::default()),
            status: SnapshotStore::new(ViewerStatus::Connecting),
        }
    }

    /// Facts the page has read so far.
    pub fn facts(&self) -> &SnapshotStore<ViewerStatusFacts> {
        &self.facts
    }

    /// The one state the page states.
    pub fn status(&self) -> &SnapshotStore<ViewerStatus> {
        &self.status
    }

    /// Return the page's statement to the state a page that read nothing states.
    pub fn reset(&self) {
        self.facts.set(ViewerStatusFacts::default());
        self.status.set(ViewerStatus::Connecting);
    }

    /// Record what one read said about the page's state, and publish the state those
    /// facts imply. Reads land one at a time, so each note states only the facts it read
    /// and leaves the rest as they were.
    pub fn note_facts(&self, facts: ViewerStatusFacts) {
        let next = self.facts.snapshot().merged_with(&facts);
        self.facts.set(next.clone());
        self.status.set(read_viewer_status(&next));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> ViewerStatusFacts {
        ViewerStatusFacts::default()
    }

    #[test]
    fn a_page_that_read_nothing_is_connecting() {
        assert_eq!(read_viewer_status(&facts()), ViewerStatus::Ready);
        let surface = ViewerStatusSurface::new();
        assert_eq!(surface.status().snapshot(), ViewerStatus::Connecting);
    }

    #[test]
    fn ended_shares_state_their_end_whatever_else_is_true() {
        let mut held = facts();
        held.reason = Some("share-stopped".to_owned());
        held.owner_online = Some(false);
        held.unauthenticated = Some(true);
        assert_eq!(read_viewer_status(&held), ViewerStatus::Stopped);
        held.reason = Some("share-expired".to_owned());
        assert_eq!(read_viewer_status(&held), ViewerStatus::Expired);
    }

    #[test]
    fn precedence_matches_the_oracle_order() {
        let mut held = facts();
        held.not_found = Some(true);
        held.reason = Some("share-stopped".to_owned());
        assert_eq!(read_viewer_status(&held), ViewerStatus::Invalid);

        let mut held = facts();
        held.unauthenticated = Some(true);
        held.owner_online = Some(false);
        assert_eq!(read_viewer_status(&held), ViewerStatus::Reauthenticate);

        let mut held = facts();
        held.owner_online = Some(false);
        held.unreachable = Some(true);
        assert_eq!(read_viewer_status(&held), ViewerStatus::Offline);

        let mut held = facts();
        held.feed_failed = Some(true);
        assert_eq!(read_viewer_status(&held), ViewerStatus::Offline);

        let mut held = facts();
        held.unreachable = Some(true);
        held.unconfirmed = Some(true);
        assert_eq!(read_viewer_status(&held), ViewerStatus::Unavailable);

        let mut held = facts();
        held.unconfirmed = Some(true);
        assert_eq!(read_viewer_status(&held), ViewerStatus::Connecting);
    }

    #[test]
    fn notes_merge_fact_by_fact_and_publish_the_state() {
        let surface = ViewerStatusSurface::new();
        surface.note_facts(ViewerStatusFacts {
            owner_online: Some(false),
            ..facts()
        });
        assert_eq!(surface.status().snapshot(), ViewerStatus::Offline);
        // A read that states nothing about the owner leaves the offline fact as it was.
        surface.note_facts(ViewerStatusFacts {
            unconfirmed: Some(true),
            ..facts()
        });
        assert_eq!(surface.status().snapshot(), ViewerStatus::Offline);
        surface.note_facts(ViewerStatusFacts {
            owner_online: Some(true),
            ..facts()
        });
        assert_eq!(surface.status().snapshot(), ViewerStatus::Connecting);
        surface.reset();
        assert_eq!(surface.status().snapshot(), ViewerStatus::Connecting);
        assert_eq!(surface.facts().snapshot(), facts());
    }

    #[test]
    fn subscribers_observe_every_set() {
        let store = SnapshotStore::new(0u32);
        let seen = std::sync::Arc::new(Mutex::new(Vec::new()));
        let seen_in_listener = seen.clone();
        let listener: SnapshotListener<u32> =
            std::sync::Arc::new(Mutex::new(move |value: &u32| {
                seen_in_listener.lock().unwrap().push(*value);
            }));
        store.subscribe(listener.clone());
        let _keepalive = listener;
        store.set(1);
        store.set(2);
        assert_eq!(*seen.lock().unwrap(), vec![1, 2]);
    }
}
