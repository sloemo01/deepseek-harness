//! Target-neutral Conversation engine contracts (`contract/conversation.ts`).
//!
//! TypeScript's declaration-merged business maps are represented at their
//! runtime boundary by JSON values. The engine-facing identity, matching,
//! timeline, publication, and builder semantics are exact; ownership of the
//! concrete business keys remains with the contributing definitions.

use std::collections::HashMap;
use std::sync::Arc;

use dsh_ui_prelude::serde_json::Value;

use super::snapshot::{ObservableSnapshot, SnapshotStore, Subscription};

/// A durable or transient session event as it crosses the assembler boundary.
/// Session-event decoding lives in the session object layer; conversation
/// definitions inspect the canonical envelope/data representation.
pub type SessionEventLike = Value;

/// Lifecycle role extracted from one event by one definition.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    dsh_prelude::serde::Serialize,
    dsh_prelude::serde::Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum ConversationMatchRole {
    Start,
    Update,
}

/// Definition-local identity; `start` permits initialization when no earlier
/// start is present. `exclusive` claims the event only for this definition's
/// declared target.
#[derive(
    Clone, Debug, PartialEq, Eq, dsh_prelude::serde::Serialize, dsh_prelude::serde::Deserialize,
)]
pub struct ConversationMatchResult {
    pub id: String,
    pub role: ConversationMatchRole,
    #[serde(default, skip_serializing_if = "is_false")]
    pub exclusive: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// One independently owned value attached to an engine-owned turn or step.
#[derive(Clone, Debug, PartialEq)]
pub struct ConversationLocationData {
    pub kind: ConversationLocationDataScope,
    pub turn: u64,
    pub step: Option<u64>,
    pub key: String,
    pub value: Value,
}

/// Keyed observable reader for one location data value.
#[derive(Clone)]
pub struct ConversationLocationDataSource {
    store: ConversationLocationDataStore,
    key: String,
}

impl ConversationLocationDataSource {
    pub fn get_snapshot(&self) -> Option<Value> {
        self.store.get(&self.key)
    }

    pub fn subscribe(&self, listener: impl FnMut() + Send + 'static) -> Subscription {
        self.store.inner.subscribe(listener)
    }
}

impl ObservableSnapshot<Option<Value>> for ConversationLocationDataSource {
    fn get_snapshot(&self) -> Option<Value> {
        ConversationLocationDataSource::get_snapshot(self)
    }

    fn subscribe_boxed(&self, listener: Box<dyn FnMut() + Send>) -> Subscription {
        self.store.inner.subscribe_boxed(listener)
    }
}

/// Stable keyed reader over independently owned location business values.
/// Writes are engine-only and replace values in one commit so readers never
/// observe a partially materialized turn/step data map.
#[derive(Clone)]
pub struct ConversationLocationDataStore {
    inner: SnapshotStore<Arc<HashMap<String, Value>>>,
}

impl Default for ConversationLocationDataStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ConversationLocationDataStore {
    pub fn new() -> Self {
        Self {
            inner: SnapshotStore::new(Arc::new(HashMap::new())),
        }
    }

    pub fn get(&self, key: &str) -> Option<Value> {
        self.inner.get_snapshot().get(key).cloned()
    }

    pub fn source(&self, key: impl Into<String>) -> ConversationLocationDataSource {
        ConversationLocationDataSource {
            store: self.clone(),
            key: key.into(),
        }
    }

    pub(crate) fn replace_entries(&self, entries: HashMap<String, Value>) {
        self.inner.set(Arc::new(entries));
    }

    pub(crate) fn entries(&self) -> Arc<HashMap<String, Value>> {
        self.inner.get_snapshot()
    }
}

/// Resolution state of one immutable turn/step boundary.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    dsh_prelude::serde::Serialize,
    dsh_prelude::serde::Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum LocationStatus {
    Open,
    Closed,
    Unknown,
}

/// Immutable resolved boundary for one agent step.
#[derive(Clone)]
pub struct StepLocation {
    pub turn: u64,
    pub step: u64,
    pub start: Option<SessionEventLike>,
    pub end: Option<SessionEventLike>,
    pub status: LocationStatus,
    pub data: ConversationLocationDataStore,
}

/// Immutable resolved boundary for one agent turn.
#[derive(Clone)]
pub struct TurnLocation {
    pub turn: u64,
    pub start: Option<SessionEventLike>,
    pub end: Option<SessionEventLike>,
    pub status: LocationStatus,
    pub steps: Vec<StepLocation>,
    pub data: ConversationLocationDataStore,
}

/// Engine-owned placement of one matched event in the session hierarchy.
#[derive(Clone)]
pub enum ConversationLocation {
    Session,
    Turn {
        turn: Arc<TurnLocation>,
    },
    Step {
        turn: Arc<TurnLocation>,
        step: Arc<StepLocation>,
    },
    Unresolved,
}

/// One event accepted by a definition, with lifecycle role and location.
#[derive(Clone)]
pub struct ConversationMatch {
    pub event: SessionEventLike,
    pub role: ConversationMatchRole,
    pub location: ConversationLocation,
}

/// Target-neutral identity returned by a business definition.
#[derive(Clone, Debug, PartialEq)]
pub struct ConversationViewNode {
    pub key: String,
    pub kind: String,
    pub id: String,
    pub target: String,
    pub data: Value,
}

/// Reader over latest snapshots of every registered target. Concrete target
/// snapshots remain definition-owned JSON values at this merge boundary.
pub trait ConversationViewSnapshotStore: Send + Sync {
    fn get(&self, target: &str) -> Option<Value>;
    fn grouped(&self, target: &str) -> Option<Value>;
}

/// Immutable public view of an assembled business context.
#[derive(Clone)]
pub struct ConversationNodeContext<State = Value> {
    pub key: String,
    pub kind: String,
    pub id: String,
    pub matches: Vec<ConversationMatch>,
    pub start: Option<ConversationMatch>,
    pub state: Option<State>,
    pub current: HashMap<String, Option<ConversationViewNode>>,
}

/// Read-only predecessor returned to a definition's start function.
#[derive(Clone)]
pub struct ConversationPreviousContext<State = Value> {
    pub key: String,
    pub kind: String,
    pub id: String,
    pub start_seq: u64,
    pub state: State,
    pub matches: Vec<ConversationMatch>,
}

/// Strictly-backward context lookup available while a start is evaluated.
pub trait ConversationContextReader {
    fn previous(&self, kind: &str) -> Option<ConversationPreviousContext<Value>>;
}

/// Requested publication cadence; `AnimationFrame` materializes after three
/// paint opportunities in environments that have an animation-frame scheduler.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    dsh_prelude::serde::Serialize,
    dsh_prelude::serde::Deserialize,
)]
pub enum ConversationPublication {
    #[serde(rename = "none")]
    None,
    #[serde(rename = "animation-frame")]
    AnimationFrame,
    #[default]
    #[serde(rename = "immediate")]
    Immediate,
}

/// Location-data materialization phase.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    dsh_prelude::serde::Serialize,
    dsh_prelude::serde::Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum ConversationLocationDataScope {
    Step,
    Turn,
}

/// Event-to-identity matcher. Match tables are expanded to this same function
/// shape by the event registry in the owning assembler unit.
pub type ConversationMatchHandler =
    Arc<dyn Fn(&SessionEventLike) -> Option<ConversationMatchResult> + Send + Sync>;

/// One independently registered business event-to-node state machine. Rust
/// uses a generic trait rather than TypeScript's structural interface; a
/// registry adapts implementations into the engine without changing semantics.
pub trait ConversationNodeDefinition<State = Value>: Send + Sync {
    fn kind(&self) -> &str;
    fn target(&self) -> Option<&str>;
    fn match_event(&self, event: &SessionEventLike) -> Option<ConversationMatchResult>;
    fn start(
        &self,
        context: &ConversationNodeContext<State>,
        match_: &ConversationMatch,
        reader: &dyn ConversationContextReader,
    ) -> State;
    fn update(&self, context: &ConversationNodeContext<State>, match_: &ConversationMatch) -> State
    where
        State: Clone;
    fn publication(&self, _match_: &ConversationMatch) -> ConversationPublication {
        ConversationPublication::Immediate
    }
    fn build_location_data(
        &self,
        _context: &ConversationNodeContext<State>,
        _scope: ConversationLocationDataScope,
        previous: Option<ConversationLocationData>,
    ) -> Option<ConversationLocationData> {
        previous
    }
    fn build_view_node(
        &self,
        _context: &ConversationNodeContext<State>,
    ) -> Option<ConversationViewNode> {
        None
    }
}

/// Reference-stable turn/step facts published beside view nodes.
#[derive(Clone)]
pub struct ConversationTimelineSnapshot {
    pub turn_order: Vec<u64>,
    pub turns: HashMap<u64, Arc<TurnLocation>>,
}

impl Default for ConversationTimelineSnapshot {
    fn default() -> Self {
        Self {
            turn_order: Vec::new(),
            turns: HashMap::new(),
        }
    }
}

/// Input to a target builder's low-frequency complete replacement.
pub struct ConversationReplaceInput<Node = ConversationViewNode> {
    pub nodes: Vec<Node>,
    pub timeline: ConversationTimelineSnapshot,
    pub changed_turns: Option<Vec<u64>>,
}

/// Input to a target builder's incremental upsert transaction.
pub struct ConversationApplyInput<Node = ConversationViewNode> {
    pub upserts: Vec<Node>,
    pub timeline: ConversationTimelineSnapshot,
    pub changed_turns: Option<Vec<u64>>,
}

/// Per-session incremental builder for one view target.
pub trait ConversationViewBuilder<Node = ConversationViewNode>: Send {
    type Snapshot;
    fn empty(&self) -> Self::Snapshot;
    fn replace(&mut self, input: ConversationReplaceInput<Node>) -> Self::Snapshot;
    fn apply(&mut self, input: ConversationApplyInput<Node>) -> Self::Snapshot;
    fn group_input(&self) -> Option<Value> {
        None
    }
    fn publish(&mut self) {}
}

/// Registry contribution creating an isolated builder when a session first
/// uses its target.
pub trait ConversationViewDefinition<Node = ConversationViewNode>: Send + Sync {
    type Builder: ConversationViewBuilder<Node>;
    fn target(&self) -> &str;
    fn tool_call_focus(&self, _call_id: &str) -> Option<String> {
        None
    }
    fn create(&self) -> Self::Builder;
    fn is_active(
        &self,
        _snapshot: &<Self::Builder as ConversationViewBuilder<Node>>::Snapshot,
    ) -> bool
    where
        Self::Builder: ConversationViewBuilder<Node>,
    {
        true
    }
}

/// Build a stable collision-free key for one definition-local business identity.
pub fn conversation_context_key(kind: &str, id: &str) -> String {
    format!("{}:{}{}", kind.encode_utf16().count(), kind, id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_key_prefixes_kind_length_without_separator_ambiguity() {
        assert_eq!(conversation_context_key("tool", "abc"), "4:toolabc");
        assert_eq!(conversation_context_key("日本語", "x"), "3:日本語x");
    }

    #[test]
    fn location_data_sources_track_only_store_commits() {
        let store = ConversationLocationDataStore::new();
        let source = store.source("answer");
        assert_eq!(source.get_snapshot(), None);
        store.replace_entries(HashMap::from([("answer".into(), Value::from(42))]));
        assert_eq!(source.get_snapshot(), Some(Value::from(42)));
    }
}
