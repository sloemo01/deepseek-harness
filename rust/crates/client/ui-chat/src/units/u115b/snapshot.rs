//! Incremental Chat publication contracts (`client/contract/snapshot.ts`).

use std::collections::BTreeMap;
use std::sync::Arc;

use dsh_client_store::units::u139b::ObservableSnapshot;
use dsh_client_ui_conversation::units::u117a::records::{ConversationNode, PartialAssistant};

use crate::units::u115a::model::{ChatNode, ChatNodeData, TurnProcessSpec};
pub use crate::units::u115a::projection::{
    ChatLocationNodeIndex, ChatTurnProcessPresentation, ConversationTimelineSnapshot,
    TurnNavigationItem,
};

/// Compatibility running-call value. The TypeScript type narrows the block union
/// to preparing/start; native callers must preserve that invariant when filling
/// this field.
pub type RunningToolCall = crate::units::u115a::model::ToolCallBlock;

/// Per-key observable used by one mounted Chat Node Seat.
pub type ChatNodeSource = Arc<dyn ObservableSnapshot<Option<ChatNode>>>;

/// Per-key observable for the Turn-process presentation surrounding one Chat Node.
pub type ChatNodeProcessSource = Arc<dyn ObservableSnapshot<Option<ChatTurnProcessPresentation>>>;

/// Stable live per-key reader for Chat nodes.
pub trait ChatNodeStore: Send + Sync {
    /// Current Node for a stable Conversation Context key, when visible or hidden.
    fn get(&self, key: &str) -> Option<ChatNode>;
    /// Identity-stable observable source for one key.
    fn source(&self, key: &str) -> ChatNodeSource;
    /// Whether the visible Node belongs to the latest loaded exchange.
    fn bottom_source(&self, key: &str) -> Arc<dyn ObservableSnapshot<bool>>;
    /// Observe one Turn's data for a single Node kind in anchor order.
    fn turn_data_source(
        &self,
        turn: u32,
        kind: &str,
    ) -> Arc<dyn ObservableSnapshot<Vec<ChatNodeData>>>;
    /// Turn-process presentation source for one key.
    fn process_source(&self, key: &str) -> ChatNodeProcessSource;
    /// All currently materialized Nodes without imposing render order.
    fn values(&self) -> Vec<ChatNode>;
}

/// Stable live navigation projection of the loaded Turns.
pub trait ChatTurnNavigationIndex: Send + Sync {
    /// Loaded Turns that have a visible anchor, in timeline order.
    fn items(&self) -> Vec<TurnNavigationItem>;
}

/// Compatibility projection backing composer statistics and legacy top-level fields.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LegacyConversationSlice {
    pub nodes: Vec<ConversationNode>,
    pub turn_timings: BTreeMap<u32, TurnTiming>,
    pub turn_ends: BTreeMap<u32, u64>,
    pub partial: Option<LegacyPartialAssistant>,
    pub running_calls: Vec<RunningToolCall>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TurnTiming {
    pub start_time: u64,
    pub end_time: Option<u64>,
}

/// The legacy partial assistant shape is the upstream conversation value; this
/// alias keeps the public field name aligned with the TypeScript contract.
pub type LegacyPartialAssistant = PartialAssistant;

/// Incremental Chat publication with immutable order and stable live keyed readers.
pub struct ChatSnapshot {
    pub order: Vec<String>,
    pub nodes: Arc<dyn ChatNodeStore>,
    pub locations: ChatLocationNodeIndex,
    pub navigation: Arc<dyn ChatTurnNavigationIndex>,
    pub timeline: ConversationTimelineSnapshot,
    pub legacy: LegacyConversationSlice,
}

/// Observable that permanently holds one value and never notifies.
pub struct StaticSnapshot<T: Clone + Send + Sync + 'static>(pub T);

impl<T: Clone + Send + Sync + 'static> ObservableSnapshot<T> for StaticSnapshot<T> {
    fn get_snapshot(&self) -> T {
        self.0.clone()
    }

    fn subscribe(&self, _listener: Box<dyn Fn() + Send + Sync>) -> Box<dyn Fn() + Send + Sync> {
        Box::new(|| {})
    }
}

#[derive(Default)]
struct EmptyChatNodeStore;

impl ChatNodeStore for EmptyChatNodeStore {
    fn get(&self, _key: &str) -> Option<ChatNode> {
        None
    }
    fn source(&self, _key: &str) -> ChatNodeSource {
        Arc::new(StaticSnapshot(None))
    }
    fn bottom_source(&self, _key: &str) -> Arc<dyn ObservableSnapshot<bool>> {
        Arc::new(StaticSnapshot(false))
    }
    fn turn_data_source(
        &self,
        _turn: u32,
        _kind: &str,
    ) -> Arc<dyn ObservableSnapshot<Vec<ChatNodeData>>> {
        Arc::new(StaticSnapshot(Vec::new()))
    }
    fn process_source(&self, _key: &str) -> ChatNodeProcessSource {
        Arc::new(StaticSnapshot(None))
    }
    fn values(&self) -> Vec<ChatNode> {
        Vec::new()
    }
}

struct EmptyNavigation;

impl ChatTurnNavigationIndex for EmptyNavigation {
    fn items(&self) -> Vec<TurnNavigationItem> {
        Vec::new()
    }
}

/// Empty Chat target used before a view builder is registered.
pub fn empty_chat_snapshot() -> ChatSnapshot {
    ChatSnapshot {
        order: Vec::new(),
        nodes: Arc::new(EmptyChatNodeStore),
        locations: ChatLocationNodeIndex::default(),
        navigation: Arc::new(EmptyNavigation),
        timeline: ConversationTimelineSnapshot::default(),
        legacy: LegacyConversationSlice::default(),
    }
}

/// Stable specification facade re-exported for consumers of the public snapshot contract.
pub type ChatTurnProcessSpec = TurnProcessSpec;
