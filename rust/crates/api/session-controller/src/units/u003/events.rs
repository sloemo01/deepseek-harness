//! Conversation-facing contiguous event window.
//!
//! The TypeScript implementation uses a persistent concat tree for cheap
//! prepend/append publication.  Rust keeps the same externally visible delta,
//! ordering, revision, and settlement semantics with an immutable snapshot
//! vector; transport-sized windows make the clone-on-publish cost bounded and
//! substantially simpler to audit.

use super::wire::{LlmAttemptId, SessionWireEvent};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::{Arc, RwLock};

pub type Listener = Arc<dyn Fn() + Send + Sync + 'static>;

/// Client-only live chunk presentation; `seq` orders the transient row between durable Session seqs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantLiveChunkEvent {
    #[serde(rename = "type")]
    pub event_type: String,
    pub seq: f64,
    pub time: i64,
    pub data: AssistantLiveChunkData,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantLiveChunkData {
    pub attempt_id: LlmAttemptId,
    pub turn: u32,
    pub step: u32,
    pub chunk: Value,
}

impl AssistantLiveChunkEvent {
    pub fn new(
        seq: f64,
        time: i64,
        attempt_id: LlmAttemptId,
        turn: u32,
        step: u32,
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

/// Client history entry retaining its coarse transport discriminator.
#[derive(Clone, Debug, PartialEq)]
pub enum SessionEventLikeEntry {
    Event(SessionWireEvent),
    Transient(AssistantLiveChunkEvent),
}

impl SessionEventLikeEntry {
    pub fn seq(&self) -> f64 {
        match self {
            Self::Event(event) => event.seq as f64,
            Self::Transient(event) => event.seq,
        }
    }

    pub fn event_type(&self) -> &str {
        match self {
            Self::Event(event) => &event.event_type,
            Self::Transient(event) => &event.event_type,
        }
    }

    pub fn as_event(&self) -> Option<&SessionWireEvent> {
        match self {
            Self::Event(event) => Some(event),
            Self::Transient(_) => None,
        }
    }
}

/// Exact delta that produced the latest event-window revision.
#[derive(Clone, Debug, PartialEq)]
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
        attempt_id: LlmAttemptId,
        entry: Option<SessionWireEvent>,
    },
}

/// Current contiguous event window and its latest synchronous delta.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionEventWindow {
    pub entries: Vec<SessionEventLikeEntry>,
    pub has_more: bool,
    pub revision: u64,
    pub change: SessionEventChange,
}

impl Default for SessionEventWindow {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            has_more: false,
            revision: 0,
            change: SessionEventChange::Replace {
                entries: Vec::new(),
            },
        }
    }
}

#[derive(Default)]
struct EventSourceInner {
    snapshot: SessionEventWindow,
    listeners: Vec<Listener>,
}

/// Session-owned event feed; every accepted window mutation publishes synchronously.
#[derive(Clone, Default)]
pub struct MutableSessionEventSource {
    inner: Arc<RwLock<EventSourceInner>>,
}

impl MutableSessionEventSource {
    pub fn new() -> Self {
        Self::default()
    }

    /// Current cached event-window snapshot.
    pub fn snapshot(&self) -> SessionEventWindow {
        self.inner
            .read()
            .expect("event source lock poisoned")
            .snapshot
            .clone()
    }

    /// Subscribe to synchronous window publication.
    pub fn subscribe(&self, listener: Listener) -> impl Fn() + use<> {
        self.inner
            .write()
            .expect("event source lock poisoned")
            .listeners
            .push(listener.clone());
        let inner = Arc::clone(&self.inner);
        move || {
            inner
                .write()
                .expect("event source lock poisoned")
                .listeners
                .retain(|candidate| !Arc::ptr_eq(candidate, &listener));
        }
    }

    /// Replace the complete contiguous window.
    pub fn replace(&self, entries: Vec<SessionEventLikeEntry>, has_more: bool) {
        self.publish(
            has_more,
            SessionEventChange::Replace {
                entries: entries.clone(),
            },
            |snapshot| {
                snapshot.entries = entries;
            },
        );
    }

    /// Prepend one older contiguous page.
    pub fn prepend(&self, entries: Vec<SessionEventLikeEntry>, has_more: bool) {
        self.publish(
            has_more,
            SessionEventChange::Prepend {
                entries: entries.clone(),
            },
            |snapshot| {
                let mut next = entries;
                next.extend(snapshot.entries.iter().cloned());
                snapshot.entries = next;
            },
        );
    }

    /// Append one contiguous live entry.
    pub fn append(&self, entry: SessionEventLikeEntry) {
        let entries = vec![entry.clone()];
        self.publish_with_current_has_more(SessionEventChange::Append { entries }, |snapshot| {
            snapshot.entries.push(entry);
        });
    }

    /// Replace one attempt's transient rows with its committed durable settlement.
    pub fn settle_assistant(&self, attempt_id: &LlmAttemptId, entry: Option<SessionWireEvent>) {
        self.publish_with_current_has_more(
            SessionEventChange::SettleAssistant {
                attempt_id: attempt_id.clone(),
                entry: entry.clone(),
            },
            |snapshot| {
                snapshot.entries.retain(|candidate| match candidate {
                    SessionEventLikeEntry::Transient(event) => &event.data.attempt_id != attempt_id,
                    SessionEventLikeEntry::Event(_) => true,
                });
                if let Some(entry) = entry {
                    let position = snapshot
                        .entries
                        .iter()
                        .position(|candidate| candidate.seq() > entry.seq as f64);
                    match position {
                        Some(index) => snapshot
                            .entries
                            .insert(index, SessionEventLikeEntry::Event(entry)),
                        None => snapshot.entries.push(SessionEventLikeEntry::Event(entry)),
                    }
                }
            },
        );
    }

    fn publish_with_current_has_more(
        &self,
        change: SessionEventChange,
        mutate: impl FnOnce(&mut SessionEventWindow),
    ) {
        let has_more = self.snapshot().has_more;
        self.publish(has_more, change, mutate);
    }

    fn publish(
        &self,
        has_more: bool,
        change: SessionEventChange,
        mutate: impl FnOnce(&mut SessionEventWindow),
    ) {
        let listeners = {
            let mut inner = self.inner.write().expect("event source lock poisoned");
            mutate(&mut inner.snapshot);
            inner.snapshot.has_more = has_more;
            inner.snapshot.revision += 1;
            inner.snapshot.change = change;
            inner.listeners.clone()
        };
        for listener in listeners {
            listener();
        }
    }
}
