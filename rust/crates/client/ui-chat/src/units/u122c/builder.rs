//! Incremental keyed Chat builder registered under the `chat` target.
//!
//! Exact port of `ChatSnapshotBuilder` and `chatViewDefinition` from
//! `chat-snapshot-builder.ts`, minus the cordis registration glue (the
//! conversation-view registry is owned by another lane; see the integration
//! notes in `mod.rs`).

use std::collections::BTreeSet;

use super::legacy::{LegacyConversationSlice, LegacySliceBuilder};
use super::model::{ChatConversationViewNode, ChatTimelineSnapshot, location_identity};
use super::navigation::MutableTurnNavigationIndex;
use super::ordering::ordered_visible_chat_nodes;
use super::projectors::{ReferenceLabelProjector, SkillNameProjector};
use super::store::{
    ChatNodeStore, GroupNodePosition, MutableChatLocationIndex, NodeLookup, StoreLookup,
};
use crate::units::u122c::model::data_f64;

/// Immutable Chat publication with stable live keyed readers (`ChatSnapshot`).
///
/// The store and indexes are shared by reference-counted snapshot: readers
/// observe the same live objects as in the TypeScript contract, where the
/// published snapshot exposes the store's own methods.
pub struct ChatSnapshot {
    pub order: Vec<String>,
    pub timeline: ChatTimelineSnapshot,
    pub legacy: LegacyConversationSlice,
    // Live keyed readers are accessed through the builder's store/indexes;
    // `ChatSnapshot` in the oracle aliases the mutable store objects. In this
    // port consumers hold the builder's shared handle instead (see mod.rs).
}

/// Inputs to one whole-window replacement.
pub struct ChatReplaceInput {
    pub nodes: Vec<ChatConversationViewNode>,
    pub timeline: ChatTimelineSnapshot,
}

/// Inputs to one incremental update.
pub struct ChatApplyInput {
    pub upserts: Vec<ChatConversationViewNode>,
    pub timeline: ChatTimelineSnapshot,
    pub changed_turns: Vec<u32>,
}

/// One node's before/after pair for group input (`NodeChange`).
#[derive(Clone, Debug)]
pub struct ChatNodeChange {
    pub previous: Option<ChatConversationViewNode>,
    pub current: ChatConversationViewNode,
}

/// Incremental keyed Chat builder (`ChatSnapshotBuilder`).
///
/// The publication cadence and registration glue of the oracle are owned by
/// the conversation engine lane; this builder owns the exact node folding,
/// ordering, indexing, projection, and publication semantics.
pub struct ChatSnapshotBuilder {
    store: ChatNodeStore,
    locations: MutableChatLocationIndex,
    navigation: MutableTurnNavigationIndex,
    legacy: LegacySliceBuilder,
    reference_labels: ReferenceLabelProjector,
    skill_names: SkillNameProjector,
    order: Vec<String>,
    /// Last published timeline: a Turn boundary can land without a new node.
    timeline: Option<ChatTimelineSnapshot>,
    // Cached group-input facts, refreshed by every replace/apply exactly as
    // `latestGroupInput` in the oracle.
    last_input_was_replace: bool,
    last_changes: Vec<ChatNodeChange>,
    last_changed_turns: Vec<u32>,
    changed_turn_orders: Vec<u32>,
}

impl Default for ChatSnapshotBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl ChatSnapshotBuilder {
    pub fn new() -> Self {
        Self {
            store: ChatNodeStore::new(),
            locations: MutableChatLocationIndex::new(),
            navigation: MutableTurnNavigationIndex::new(),
            legacy: LegacySliceBuilder::new(),
            reference_labels: ReferenceLabelProjector::new(),
            skill_names: SkillNameProjector::new(),
            order: Vec::new(),
            timeline: None,
            last_input_was_replace: true,
            last_changes: Vec::new(),
            last_changed_turns: Vec::new(),
            changed_turn_orders: Vec::new(),
        }
    }

    /// Live keyed node store (`snapshot.nodes`).
    pub fn store(&self) -> &ChatNodeStore {
        &self.store
    }

    /// Mutable store access for observable source creation and publication.
    pub fn store_mut(&mut self) -> &mut ChatNodeStore {
        &mut self.store
    }

    /// Live location index (`snapshot.locations`).
    pub fn locations(&self) -> &MutableChatLocationIndex {
        &self.locations
    }

    /// Live navigation projection (`snapshot.navigation`).
    pub fn navigation(&self) -> &MutableTurnNavigationIndex {
        &self.navigation
    }

    /// Current visible order (`snapshot.order`).
    pub fn order(&self) -> &[String] {
        &self.order
    }

    /// Whole-window replacement (`replace`).
    pub fn replace(&mut self, input: ChatReplaceInput) -> LegacyConversationSlice {
        let nodes = self
            .skill_names
            .replace(&self.reference_labels.replace(&input.nodes));
        self.store.replace(&nodes);
        self.order = ordered_visible_chat_nodes(&nodes)
            .iter()
            .map(|node| node.key.clone())
            .collect();
        {
            let lookup = self.store.lookup();
            self.changed_turn_orders = self.locations.rebuild(&self.order, &lookup);
        }
        self.store.replace_processes(&self.order, &self.locations);
        self.store
            .settle_bottom(&input.timeline.turn_order, &self.locations);
        let lookup = self.store.lookup();
        self.navigation
            .rebuild(&input.timeline, &self.locations, &lookup);
        self.timeline = Some(input.timeline.clone());
        self.last_input_was_replace = true;
        self.last_changes = Vec::new();
        self.last_changed_turns = Vec::new();
        self.legacy.replace(&nodes, &input.timeline)
    }

    /// Incremental update (`apply`).
    pub fn apply(&mut self, input: ChatApplyInput) -> LegacyConversationSlice {
        let upserts = self.skill_names.apply(
            &self
                .reference_labels
                .apply(&input.upserts, &self.store.lookup()),
            &self.store.lookup(),
        );
        let mut process_turns: BTreeSet<u32> = BTreeSet::new();
        let mut structural = false;
        let mut content_only: Vec<ChatConversationViewNode> = Vec::new();
        let mut changes: Vec<ChatNodeChange> = Vec::new();
        for node in &upserts {
            let previous = self.store.get(&node.key).cloned();
            if previous.as_ref() != Some(node) {
                changes.push(ChatNodeChange {
                    previous: previous.clone(),
                    current: node.clone(),
                });
            }
            let node_structural = previous.is_none()
                || previous.as_ref().is_some_and(|previous| {
                    previous.kind != node.kind
                        || previous.anchor_seq != node.anchor_seq
                        || previous.visibility != node.visibility
                        || previous.group_tree != node.group_tree
                        || location_identity(&previous.location)
                            != location_identity(&node.location)
                });
            structural |= node_structural;
            if !node_structural {
                content_only.push(node.clone());
            }
            if process_presentation_input_changed(previous.as_ref(), node, node_structural) {
                let previous_turn = previous
                    .as_ref()
                    .and_then(|node| node.location.coordinates().0);
                let next_turn = node.location.coordinates().0;
                if let Some(turn) = previous_turn {
                    process_turns.insert(turn);
                }
                if let Some(turn) = next_turn {
                    process_turns.insert(turn);
                }
            }
        }
        self.store.upsert(&upserts);
        let mut changed_turn_orders: Vec<u32> = Vec::new();
        if structural {
            let values = self.store.values().to_vec();
            let next: Vec<String> = ordered_visible_chat_nodes(&values)
                .iter()
                .map(|node| node.key.clone())
                .collect();
            if self.order != next {
                self.order = next;
            }
            let lookup = self.store.lookup();
            changed_turn_orders = self.locations.rebuild(&self.order, &lookup);
            drop(lookup);
        }
        self.locations.touch(&content_only);
        self.store.update_processes(&process_turns, &self.locations);
        self.store
            .settle_bottom(&input.timeline.turn_order, &self.locations);
        let lookup = self.store.lookup();
        if structural || self.timeline.as_ref() != Some(&input.timeline) {
            self.navigation
                .rebuild(&input.timeline, &self.locations, &lookup);
        } else {
            self.navigation
                .touch(&turns_of(&content_only), &self.locations, &lookup);
        }
        self.timeline = Some(input.timeline.clone());
        self.last_input_was_replace = false;
        self.last_changes = changes;
        self.last_changed_turns = input.changed_turns.clone();
        self.changed_turn_orders = changed_turn_orders;
        self.legacy.apply(&upserts, &input.timeline)
    }

    /// Publish pending store notifications (`publish`).
    pub fn publish(&mut self) {
        self.store.publish();
    }

    // -- Group-input accessors mirroring `latestGroupInput` ---------------

    /// Whether the last fold was a whole-window replacement.
    pub fn last_input_was_replace(&self) -> bool {
        self.last_input_was_replace
    }

    /// Node changes of the last apply (empty after a replace).
    pub fn last_changes(&self) -> &[ChatNodeChange] {
        &self.last_changes
    }

    /// Timeline-owned turns that changed in the last apply.
    pub fn last_changed_turns(&self) -> &[u32] {
        &self.last_changed_turns
    }

    /// Turns whose visible-order membership changed in the last structural fold.
    pub fn changed_turn_orders(&self) -> &[u32] {
        &self.changed_turn_orders
    }

    /// `readNode` for the group input.
    pub fn read_group_node(&self, key: &str) -> Option<&ChatConversationViewNode> {
        self.store.get(key)
    }

    /// `readTurn` for the group input.
    pub fn read_group_turn(&self, turn: u32) -> &[String] {
        self.locations.get_turn(turn)
    }

    /// `readPosition` for the group input.
    pub fn read_group_position(&self, key: &str) -> Option<&GroupNodePosition> {
        self.locations.get_position(key)
    }

    /// `isActive` of the chat view definition: any non-command node in order.
    pub fn is_active(&self) -> bool {
        self.order.iter().any(|key| {
            self.store
                .get(key)
                .is_some_and(|node| node.kind != "command")
        })
    }
}

/// `processPresentationInputChanged`: whether a node change can move the
/// cross-Node process presentation of its Turn.
fn process_presentation_input_changed(
    previous: Option<&ChatConversationViewNode>,
    next: &ChatConversationViewNode,
    structural: bool,
) -> bool {
    if structural || previous.is_none() {
        return true;
    }
    let previous = previous.expect("checked");
    if previous.location.turn_status() != next.location.turn_status() {
        return true;
    }
    if previous.kind == "turn-process" && next.kind == "turn-process" {
        return previous.data != next.data;
    }
    previous.kind == "assistant-step"
        && next.kind == "assistant-step"
        && data_f64(&previous.data, "step") != data_f64(&next.data, "step")
}

/// Turns owning the given nodes, for the content-only navigation update.
fn turns_of(nodes: &[ChatConversationViewNode]) -> BTreeSet<u32> {
    let mut turns = BTreeSet::new();
    for node in nodes {
        if let Some(turn) = node.location.coordinates().0 {
            turns.insert(turn);
        }
    }
    turns
}

// Silence unused-import warnings for facade items consumed by integration.
#[allow(unused_imports)]
use super::store::ChatNodeSource as _ChatNodeSource;

// The lookup adapter type is part of the integration surface.
#[allow(dead_code)]
fn _lookup_trait_object<'a>(lookup: StoreLookup<'a>) -> Box<dyn NodeLookup + 'a> {
    Box::new(lookup)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u122c::model::{
        ChatBoundaryEvent, ChatLocation, ChatLocationStatus, ChatTimelineTurn, ChatTurnLocation,
        ChatVisibility,
    };
    use dsh_prelude::serde_json::json;

    fn turn_loc(turn: u32) -> ChatLocation {
        ChatLocation::Turn(ChatTurnLocation {
            turn,
            start: Some(ChatBoundaryEvent {
                seq: 1.0,
                time: 100.0,
            }),
            end: None,
            status: ChatLocationStatus::Open,
        })
    }

    fn node(
        key: &str,
        kind: &str,
        anchor: f64,
        turn: u32,
        data: dsh_prelude::serde_json::Value,
    ) -> ChatConversationViewNode {
        ChatConversationViewNode {
            key: key.into(),
            kind: kind.into(),
            id: key.into(),
            anchor_seq: anchor,
            location: turn_loc(turn),
            visibility: ChatVisibility::Visible,
            group_tree: None,
            data,
        }
    }

    fn timeline(turns: &[u32]) -> ChatTimelineSnapshot {
        let mut map = std::collections::BTreeMap::new();
        for turn in turns {
            map.insert(
                *turn,
                ChatTimelineTurn {
                    start: Some(ChatBoundaryEvent {
                        seq: 1.0,
                        time: 100.0,
                    }),
                    end: None,
                    status: ChatLocationStatus::Open,
                },
            );
        }
        ChatTimelineSnapshot {
            turn_order: turns.to_vec(),
            turns: map,
        }
    }

    #[test]
    fn replace_orders_and_projects_navigation() {
        let mut builder = ChatSnapshotBuilder::new();
        let nodes = vec![
            node(
                "u1",
                "user",
                1.0,
                1,
                json!({"seq": 1, "content": [{"type": "text", "text": "hello"}]}),
            ),
            node(
                "a1",
                "assistant-step",
                2.0,
                1,
                json!({"status": "settled", "turn": 1, "step": 1, "blocks": [{"kind": "text", "text": "world"}]}),
            ),
        ];
        builder.replace(ChatReplaceInput {
            nodes,
            timeline: timeline(&[1]),
        });
        assert_eq!(builder.order(), &["u1".to_string(), "a1".to_string()]);
        let items = builder.navigation().items();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].prompt, "hello");
        assert_eq!(items[0].response, "world");
        assert_eq!(items[0].anchor_key, "u1");
        assert!(builder.is_active());
    }

    #[test]
    fn apply_content_only_preserves_order() {
        let mut builder = ChatSnapshotBuilder::new();
        let nodes = vec![
            node("u1", "user", 1.0, 1, json!({"seq": 1, "content": []})),
            node(
                "a1",
                "assistant-step",
                2.0,
                1,
                json!({"status": "running", "turn": 1, "step": 1, "blocks": []}),
            ),
        ];
        builder.replace(ChatReplaceInput {
            nodes,
            timeline: timeline(&[1]),
        });
        // Streaming content update: same key/kind/anchor/location -> content-only.
        let update = node(
            "a1",
            "assistant-step",
            2.0,
            1,
            json!({"status": "running", "turn": 1, "step": 1, "blocks": [{"kind": "text", "text": "partial"}]}),
        );
        builder.apply(ChatApplyInput {
            upserts: vec![update],
            timeline: timeline(&[1]),
            changed_turns: vec![],
        });
        assert_eq!(builder.order(), &["u1".to_string(), "a1".to_string()]);
        assert_eq!(
            builder.store().get("a1").expect("node").data["blocks"][0]["text"],
            json!("partial")
        );
    }

    #[test]
    fn hidden_command_nodes_keep_inactive() {
        let mut builder = ChatSnapshotBuilder::new();
        let nodes = vec![node("c1", "command", 1.0, 1, json!({"name": "review"}))];
        builder.replace(ChatReplaceInput {
            nodes,
            timeline: timeline(&[1]),
        });
        assert!(!builder.is_active());
    }

    #[test]
    fn legacy_slice_collects_finalized_and_partial() {
        let mut builder = ChatSnapshotBuilder::new();
        let nodes = vec![
            node("u1", "user", 1.0, 1, json!({"seq": 1, "content": []})),
            node(
                "a1",
                "assistant-step",
                2.0,
                1,
                json!({"status": "running", "turn": 1, "step": 1, "blocks": []}),
            ),
        ];
        let slice = builder.replace(ChatReplaceInput {
            nodes,
            timeline: timeline(&[1]),
        });
        assert_eq!(slice.nodes.len(), 1);
        assert!(slice.partial.is_some());
        assert!(slice.running_calls.is_empty());
        assert_eq!(
            slice.turn_timings.get(&1).map(|t| t.start_time),
            Some(100.0)
        );
    }

    #[test]
    fn per_key_sources_publish_on_change() {
        let mut builder = ChatSnapshotBuilder::new();
        let nodes = vec![node("u1", "user", 1.0, 1, json!({"seq": 1, "content": []}))];
        builder.replace(ChatReplaceInput {
            nodes,
            timeline: timeline(&[1]),
        });
        let source = builder.store_mut().source("u1");
        let count = std::rc::Rc::new(std::cell::Cell::new(0));
        let counter = count.clone();
        let _unsub = source.subscribe(move || counter.set(counter.get() + 1));
        builder.store_mut().publish();
        assert_eq!(
            count.get(),
            0,
            "no change since replace publication is consumed by builder publish"
        );
        let update = node(
            "u1",
            "user",
            1.0,
            1,
            json!({"seq": 1, "content": [], "extra": true}),
        );
        builder.apply(ChatApplyInput {
            upserts: vec![update],
            timeline: timeline(&[1]),
            changed_turns: vec![],
        });
        builder.publish();
        assert_eq!(count.get(), 1);
    }
}
