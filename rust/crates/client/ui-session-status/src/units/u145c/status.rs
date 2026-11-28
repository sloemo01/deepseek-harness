use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::model::SessionReadSnapshot;
use super::observable::Listeners;
use super::types::{SessionId, SessionReadState};

/// Session-catalog fields consumed by the status table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionStatusRow {
    pub id: SessionId,
    pub running: bool,
    pub retained_by_main_view: bool,
}

/// Common identity carried by every session-scoped pending interaction.
/// Domain crates may carry richer values; this identity is the cross-domain
/// face needed for status rendering and precedence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingInteractionStatus {
    pub key: String,
    pub kind: String,
    pub session_id: SessionId,
}

/// Independent UI status facts for one session identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionStatus {
    /// Latest known running state; absent until a baseline or event establishes it.
    pub running: Option<bool>,
    /// Highest-precedence domain request currently awaiting user interaction.
    pub pending_interaction: Option<PendingInteractionStatus>,
    /// Host-confirmed unread completion or explicit unread mark. A completion in
    /// the visible, focused open main view is hidden because it will be acknowledged.
    pub completion_unread: bool,
    /// Latest unread completion ended with an execution error this host observed.
    pub completion_failed: bool,
}

pub type SessionStatusSnapshot = HashMap<SessionId, SessionStatus>;

/// Client session status table. The object-layer inputs are explicit method
/// calls rather than hidden globals; a GPUI adapter subscribes to session and
/// reading sources and calls the corresponding reconciliation methods.
pub struct UiSessionStatus {
    running: HashMap<SessionId, bool>,
    pending: HashMap<SessionId, PendingInteractionStatus>,
    reading: HashMap<SessionId, SessionReadState>,
    catalog: HashMap<SessionId, SessionStatusRow>,
    catalog_ready: bool,
    viewed_session: Option<SessionId>,
    viewed_open: bool,
    view_visible: bool,
    snapshot: SessionStatusSnapshot,
    listeners: Listeners,
}

impl Default for UiSessionStatus {
    fn default() -> Self {
        Self::new()
    }
}

impl UiSessionStatus {
    pub fn new() -> Self {
        Self {
            running: HashMap::new(),
            pending: HashMap::new(),
            reading: HashMap::new(),
            catalog: HashMap::new(),
            catalog_ready: false,
            viewed_session: None,
            viewed_open: false,
            view_visible: false,
            snapshot: HashMap::new(),
            listeners: Listeners::default(),
        }
    }

    pub fn snapshot(&self) -> &SessionStatusSnapshot {
        &self.snapshot
    }

    pub fn subscribe(&self, listener: Rc<dyn Fn()>) -> Box<dyn FnOnce()> {
        self.listeners.subscribe(listener)
    }

    /// Remote `api-session/status` event. Running facts survive catalog rows so
    /// retained fallback rows can continue to expose their last known state.
    pub fn observe_running(&mut self, session_id: impl Into<SessionId>, running: bool) {
        self.running.insert(session_id.into(), running);
        self.publish();
    }

    /// Reconcile against the controller catalog. Initial rows establish running
    /// state; after the ready baseline, rows absent from the catalog discard it.
    pub fn reconcile_catalog(&mut self, rows: Vec<SessionStatusRow>, ready: bool) {
        self.catalog_ready = ready;
        self.catalog.clear();
        let mut present = HashSet::new();
        for row in rows {
            present.insert(row.id.clone());
            match self.running.get(&row.id) {
                None => {
                    self.running.insert(row.id.clone(), row.running);
                }
                Some(previous) if *previous != row.running => {
                    self.running.insert(row.id.clone(), row.running);
                }
                _ => {}
            }
            if row.retained_by_main_view {
                self.viewed_session = Some(row.id.clone());
            }
            self.catalog.insert(row.id.clone(), row);
        }
        if ready {
            self.running.retain(|id, _| present.contains(id));
        }
        if self
            .viewed_session
            .as_ref()
            .is_some_and(|id| !present.contains(id))
        {
            self.viewed_session = None;
        }
        self.publish();
    }

    /// Follow the main-view binding's open state. Only transitions publish.
    pub fn set_viewed_session(
        &mut self,
        session_id: Option<SessionId>,
        open_state: impl Into<Option<String>>,
    ) {
        self.viewed_session = session_id;
        self.viewed_open = open_state.into().as_deref() == Some("open");
        self.publish();
    }

    /// Native window visibility/focus fact replacing DOM visibilityState.
    pub fn set_view_visible(&mut self, visible: bool) {
        if self.view_visible != visible {
            self.view_visible = visible;
            self.publish();
        }
    }

    pub fn set_pending_interactions(
        &mut self,
        pending: HashMap<SessionId, PendingInteractionStatus>,
    ) {
        self.pending = pending;
        self.publish();
    }

    pub fn set_reading_snapshot(&mut self, snapshot: SessionReadSnapshot) {
        self.reading = snapshot.items;
        self.publish();
    }

    fn publish(&mut self) {
        let viewing = if self.view_visible && self.viewed_open {
            self.viewed_session.as_deref()
        } else {
            None
        };
        let mut ids = HashSet::new();
        ids.extend(self.catalog.keys().cloned());
        ids.extend(self.running.keys().cloned());
        ids.extend(self.pending.keys().cloned());
        ids.extend(self.reading.keys().cloned());
        let mut next = SessionStatusSnapshot::new();
        for id in ids {
            let record = self.reading.get(&id);
            let unread = record.is_some_and(|record| {
                record.manual_unread
                    || (Some(id.as_str()) != viewing && record.completed_turn > record.read_turn)
            });
            next.insert(
                id.clone(),
                SessionStatus {
                    running: self.running.get(&id).copied(),
                    pending_interaction: self.pending.get(&id).cloned(),
                    completion_unread: unread,
                    completion_failed: unread && record.is_some_and(|record| record.failed),
                },
            );
        }
        if next == self.snapshot {
            return;
        }
        self.snapshot = next;
        self.listeners.notify("[session-status] Session status");
    }
}
