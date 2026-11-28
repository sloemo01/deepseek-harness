//! Observable contiguous Session event windows used by Client domain assemblers.

use crate::units::u002::wire::{LlmAttemptId, SessionWireEvent};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Client-only live chunk presentation; `seq` is fractional so transient rows
/// sort densely between durable Session sequence numbers.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct AssistantLiveChunkEvent {
    #[serde(rename = "type")]
    pub event_type: String,
    pub seq: f64,
    pub time: i64,
    pub data: AssistantLiveChunkData,
}

/// Payload of one live assistant chunk row.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct AssistantLiveChunkData {
    pub attempt_id: LlmAttemptId,
    pub turn: i64,
    pub step: i64,
    pub chunk: Value,
}

impl AssistantLiveChunkEvent {
    pub fn new(
        seq: f64,
        time: i64,
        attempt_id: LlmAttemptId,
        turn: i64,
        step: i64,
        chunk: Value,
    ) -> Self {
        Self {
            event_type: "assistant/live-chunk".to_owned(),
            seq,
            time,
            data: AssistantLiveChunkData {
                attempt_id,
                turn,
                step,
                chunk,
            },
        }
    }
}

/// Current durable Session event or one client-only live chunk presentation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", untagged)]
pub enum SessionEventLike {
    Durable(SessionWireEvent),
    Transient(AssistantLiveChunkEvent),
}

impl SessionEventLike {
    pub fn seq(&self) -> f64 {
        match self {
            Self::Durable(event) => event.seq as f64,
            Self::Transient(event) => event.seq,
        }
    }
}

/// Client history entry retaining its coarse transport discriminator.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", tag = "type", rename_all = "camelCase")]
pub enum SessionEventLikeEntry {
    Event { event: SessionWireEvent },
    Transient { event: AssistantLiveChunkEvent },
}

impl SessionEventLikeEntry {
    pub fn event(&self) -> SessionEventLike {
        match self {
            Self::Event { event } => SessionEventLike::Durable(event.clone()),
            Self::Transient { event } => SessionEventLike::Transient(event.clone()),
        }
    }

    pub fn seq(&self) -> f64 {
        match self {
            Self::Event { event } => event.seq as f64,
            Self::Transient { event } => event.seq,
        }
    }

    pub fn durable(&self) -> Option<&SessionWireEvent> {
        match self {
            Self::Event { event } => Some(event),
            Self::Transient { .. } => None,
        }
    }

    pub fn is_transient_attempt(&self, attempt_id: &str) -> bool {
        matches!(self, Self::Transient { event } if event.data.attempt_id == attempt_id)
    }
}

/// Scalar live entry accepted by append-only Client paths.
pub type SessionLiveEventEntry = SessionEventLikeEntry;
/// Durable Assistant settlement entry.
pub type SessionAssistantSettlementEntry = SessionEventLikeEntry;
/// Client-only Assistant frame admitted outside durable cursor algebra.
pub type SessionTransientEventEntry = SessionEventLikeEntry;

/// Exact delta that produced the latest event-window revision.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(
    crate = "::dsh_prelude::serde",
    tag = "kind",
    rename_all = "kebab-case"
)]
pub enum SessionEventChange {
    Replace {
        entries: Vec<SessionEventLikeEntry>,
    },
    Prepend {
        entries: Vec<SessionEventLikeEntry>,
    },
    Append {
        entries: Vec<SessionEventLikeEntry>,
    },
    SettleAssistant {
        #[serde(rename = "attemptId")]
        attempt_id: LlmAttemptId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        entry: Option<Box<SessionAssistantSettlementEntry>>,
    },
}

/// Current contiguous event window and its latest synchronous delta.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionEventWindow {
    pub entries: Vec<SessionEventLikeEntry>,
    pub has_more: bool,
    pub revision: u64,
    pub change: SessionEventChange,
}

type Listener = Arc<dyn Fn() + Send + Sync + 'static>;

/// Session-owned event feed; every accepted mutation publishes synchronously.
///
/// The TypeScript implementation uses a persistent concat tree to defer
/// materialization. Rust keeps the same externally visible ordering and cached
/// revision semantics while storing a contiguous vector; consumers cannot
/// observe the allocation strategy, only ordering, revision, and change data.
pub struct MutableSessionEventSource {
    entries: Vec<SessionEventLikeEntry>,
    snapshot: SessionEventWindow,
    listeners: Arc<Mutex<HashMap<usize, Listener>>>,
    next_listener: AtomicUsize,
}

impl Default for MutableSessionEventSource {
    fn default() -> Self {
        Self::new()
    }
}

impl MutableSessionEventSource {
    /// Create an empty source at revision zero with a replace change.
    pub fn new() -> Self {
        let entries = Vec::new();
        Self {
            snapshot: SessionEventWindow {
                entries: entries.clone(),
                has_more: false,
                revision: 0,
                change: SessionEventChange::Replace { entries },
            },
            entries: Vec::new(),
            listeners: Arc::new(Mutex::new(HashMap::new())),
            next_listener: AtomicUsize::new(1),
        }
    }

    /// Read the cached event-window snapshot.
    pub fn snapshot(&self) -> SessionEventWindow {
        self.snapshot.clone()
    }

    /// Subscribe to synchronous window publication.
    pub fn subscribe(&self, listener: impl Fn() + Send + Sync + 'static) -> impl FnOnce() {
        let id = self.next_listener.fetch_add(1, Ordering::Relaxed);
        self.listeners
            .lock()
            .expect("event source listener poison")
            .insert(id, Arc::new(listener));
        let listeners = Arc::clone(&self.listeners);
        move || {
            listeners
                .lock()
                .expect("event source listener poison")
                .remove(&id);
        }
    }

    /// Replace the complete contiguous window.
    pub fn replace(&mut self, entries: Vec<SessionEventLikeEntry>, has_more: bool) {
        self.entries = entries.clone();
        self.publish(has_more, SessionEventChange::Replace { entries });
    }

    /// Prepend one older contiguous page.
    pub fn prepend(&mut self, entries: Vec<SessionEventLikeEntry>, has_more: bool) {
        let mut combined = entries.clone();
        combined.extend(self.entries.iter().cloned());
        self.entries = combined;
        self.publish(has_more, SessionEventChange::Prepend { entries });
    }

    /// Append one contiguous live entry.
    pub fn append(&mut self, entry: SessionEventLikeEntry) {
        let entries = vec![entry.clone()];
        self.entries.push(entry);
        let has_more = self.snapshot.has_more;
        self.publish(has_more, SessionEventChange::Append { entries });
    }

    /// Replace one attempt's transient rows with its committed durable settlement.
    pub fn settle_assistant(
        &mut self,
        attempt_id: &str,
        entry: Option<SessionAssistantSettlementEntry>,
    ) {
        let mut entries: Vec<_> = self
            .entries
            .iter()
            .filter(|candidate| !candidate.is_transient_attempt(attempt_id))
            .cloned()
            .collect();
        if let Some(settlement) = entry.clone() {
            if let Some(settlement_event) = settlement.durable() {
                let index = entries
                    .iter()
                    .position(|candidate| candidate.seq() > settlement_event.seq as f64);
                match index {
                    Some(index) => entries.insert(index, settlement),
                    None => entries.push(settlement),
                }
            }
        }
        self.entries = entries;
        let has_more = self.snapshot.has_more;
        self.publish(
            has_more,
            SessionEventChange::SettleAssistant {
                attempt_id: attempt_id.to_owned(),
                entry: entry.map(Box::new),
            },
        );
    }

    fn publish(&mut self, has_more: bool, change: SessionEventChange) {
        self.snapshot = SessionEventWindow {
            entries: self.entries.clone(),
            has_more,
            revision: self.snapshot.revision + 1,
            change,
        };
        let listeners: Vec<Listener> = self
            .listeners
            .lock()
            .expect("event source listener poison")
            .values()
            .cloned()
            .collect();
        for listener in listeners {
            listener();
        }
    }
}
