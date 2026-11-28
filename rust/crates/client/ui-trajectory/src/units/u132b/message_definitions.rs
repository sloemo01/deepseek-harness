//! Trajectory inbox classification and input-message records.
//!
//! Behavior-faithful port of `trajectory-message-definitions.ts`.

use std::collections::HashSet;

use dsh_prelude::serde_json::Value as JsonValue;

use crate::units::u132a::event_projection::{context_form, context_producer};

use super::contract::{
    ContextMessageNode, ConversationMatch, ConversationMatchResult, ConversationMatchRole,
    ConversationNode, ConversationNodeContext, ConversationPublication, SessionEvent,
    SteeringMessageNode, TrajectoryContribution, TrajectoryEventDefinitionFace, UserMessageNode,
    js_number_key, json_number, json_str, trajectory_node,
};

/// One inbox identity consumed by a splice.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct InboxIdentity {
    /// Message id.
    pub id: String,
}

/// One durable `agent/inbox/spliced` payload.
#[derive(Clone, PartialEq, Debug)]
pub struct InboxSplice {
    /// Splice start.
    pub start: f64,
    /// Removed count; absent means zero.
    pub removed_count: Option<f64>,
    /// Inserted identities.
    pub inserted: Vec<InboxIdentity>,
    /// Rejection outcome.
    pub outcome: Option<String>,
}

impl InboxSplice {
    /// Parse the event payload.
    pub fn from_json(value: &JsonValue) -> Self {
        Self {
            start: json_number(value, "start").unwrap_or(0.0),
            removed_count: json_number(value, "removedCount"),
            inserted: value
                .get("inserted")
                .and_then(JsonValue::as_array)
                .map(|inserted| {
                    inserted
                        .iter()
                        .map(|identity| InboxIdentity {
                            id: json_str(identity, "id").unwrap_or("").to_string(),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            outcome: json_str(value, "outcome").map(str::to_string),
        }
    }
}

/// Persistent pending-inbox state, materialized only when a claim is accepted.
#[derive(Clone, PartialEq, Debug)]
pub enum PendingState {
    /// Materialized snapshot.
    Snapshot {
        /// Pending ids.
        ids: Vec<String>,
    },
    /// One lazy splice over its predecessor.
    Splice {
        /// Prior state.
        previous: Box<PendingState>,
        /// Splice start.
        start: f64,
        /// Removal count.
        removed_count: f64,
        /// Inserted ids.
        inserted: Vec<String>,
    },
}

impl PendingState {
    fn empty() -> Self {
        Self::Snapshot { ids: Vec::new() }
    }
}

/// Inbox state shared with message classification.
#[derive(Clone, PartialEq, Debug)]
pub struct InboxState {
    /// Lazy pending splice chain.
    pub pending: PendingState,
    /// Message ids in the current accepted claim.
    pub current_claimed: HashSet<String>,
}

impl Default for InboxState {
    fn default() -> Self {
        Self {
            pending: PendingState::empty(),
            current_claimed: HashSet::new(),
        }
    }
}

fn splice_start(start: f64, len: usize) -> usize {
    let len = len as f64;
    let start = start.trunc();
    if start < 0.0 {
        (len + start).max(0.0) as usize
    } else {
        start.min(len) as usize
    }
}

fn splice_vec(
    values: &mut Vec<String>,
    start: f64,
    removed_count: f64,
    inserted: &[String],
) -> Vec<String> {
    let at = splice_start(start, values.len());
    let count = removed_count
        .trunc()
        .max(0.0)
        .min((values.len() - at) as f64) as usize;
    let removed: Vec<String> = values.drain(at..at + count).collect();
    for (offset, value) in inserted.iter().enumerate() {
        values.insert(at + offset, value.clone());
    }
    removed
}

/// Materialize a lazy splice chain in original application order.
pub fn materialize_pending(state: &PendingState) -> Vec<String> {
    let mut splices = Vec::new();
    let mut current = state;
    while let PendingState::Splice {
        previous,
        start,
        removed_count,
        inserted,
    } = current
    {
        splices.push((*start, *removed_count, inserted.clone()));
        current = previous;
    }
    let mut pending = match current {
        PendingState::Snapshot { ids } => ids.clone(),
        PendingState::Splice { .. } => unreachable!("splice chain walk ended at splice"),
    };
    for (start, removed_count, inserted) in splices.into_iter().rev() {
        splice_vec(&mut pending, start, removed_count, &inserted);
    }
    pending
}

/// Remove newly inserted ids that were already claimed, preserving the input set otherwise.
pub fn without_inserted(claimed: &HashSet<String>, inserted: &[String]) -> HashSet<String> {
    let mut next: Option<HashSet<String>> = None;
    for id in inserted {
        if !claimed.contains(id) {
            continue;
        }
        let target = next.get_or_insert_with(|| claimed.clone());
        target.remove(id);
    }
    next.unwrap_or_else(|| claimed.clone())
}

/// Apply one next-step splice under the agent loop's durable event ordering.
pub fn apply_splice(previous: Option<&InboxState>, splice: &InboxSplice) -> InboxState {
    let prior_pending = previous
        .map(|state| state.pending.clone())
        .unwrap_or_else(PendingState::empty);
    let inserted: Vec<String> = splice
        .inserted
        .iter()
        .map(|identity| identity.id.clone())
        .collect();
    let removed_count = splice.removed_count.unwrap_or(0.0);
    if removed_count > 0.0 && splice.outcome.as_deref() != Some("canceled") {
        let mut pending = materialize_pending(&prior_pending);
        let removed = splice_vec(&mut pending, splice.start, removed_count, &inserted);
        return InboxState {
            pending: PendingState::Snapshot { ids: pending },
            current_claimed: removed.into_iter().collect(),
        };
    }
    let empty = HashSet::new();
    let current_claimed = without_inserted(
        previous
            .map(|state| &state.current_claimed)
            .unwrap_or(&empty),
        &inserted,
    );
    InboxState {
        pending: PendingState::Splice {
            previous: Box::new(prior_pending),
            start: splice.start,
            removed_count,
            inserted,
        },
        current_claimed,
    }
}

/// Invalid definition start use. The text intentionally matches the TypeScript throw.
#[derive(Clone, PartialEq, Eq, Debug, thiserror::Error)]
pub enum MessageDefinitionStartError {
    /// Inbox definition received another start event.
    #[error("trajectory-inbox-next-step start requires agent/inbox/spliced")]
    InboxRequiresSpliced,
    /// Message definition received another start event.
    #[error("trajectory-input-message start requires user/message")]
    MessageRequiresUserMessage,
}

/// State-only next-step inbox definition.
pub struct TrajectoryInboxDefinition;

impl TrajectoryInboxDefinition {
    /// Definition kind.
    pub const KIND: &'static str = "trajectory-inbox-next-step";

    /// Match durable next-step inbox splices.
    pub fn match_event_impl(event: &SessionEvent) -> Option<ConversationMatchResult> {
        if event.event_type == "agent/inbox/spliced"
            && json_str(&event.data, "target") == Some("next-step")
        {
            return Some(ConversationMatchResult {
                id: js_number_key(event.seq),
                role: ConversationMatchRole::Start,
                exclusive: false,
            });
        }
        None
    }

    /// Initialize the state, reading the nearest prior inbox state through the assembler seam.
    pub fn start(
        &self,
        _context: &ConversationNodeContext<InboxState>,
        match_: &ConversationMatch,
        previous: Option<&InboxState>,
    ) -> Result<InboxState, MessageDefinitionStartError> {
        if match_.event.event_type != "agent/inbox/spliced" {
            return Err(MessageDefinitionStartError::InboxRequiresSpliced);
        }
        Ok(apply_splice(
            previous,
            &InboxSplice::from_json(&match_.event.data),
        ))
    }

    /// Inbox state is immutable after its start event.
    pub fn update(
        &self,
        context: &ConversationNodeContext<InboxState>,
        _match: &ConversationMatch,
    ) -> InboxState {
        context
            .state
            .clone()
            .expect("trajectory inbox update requires state")
    }
}

impl TrajectoryEventDefinitionFace for TrajectoryInboxDefinition {
    fn kind(&self) -> &'static str {
        Self::KIND
    }

    fn target(&self) -> Option<&'static str> {
        None
    }

    fn match_event(&self, event: &SessionEvent) -> Option<ConversationMatchResult> {
        Self::match_event_impl(event)
    }

    fn publication(&self, _match: &ConversationMatch) -> ConversationPublication {
        ConversationPublication::None
    }
}

fn producer_view(source: &JsonValue) -> super::contract::ContextProducerView {
    let projected = context_producer(source);
    super::contract::ContextProducerView {
        role: projected.role,
        label: projected.label,
    }
}

/// Message node produced by the trajectory input definition.
#[derive(Clone, Debug)]
pub enum MessageNode {
    /// Ordinary user message.
    User(UserMessageNode),
    /// Admitted steering message.
    Steering(SteeringMessageNode),
    /// Context injection.
    Context(ContextMessageNode),
}

impl MessageNode {
    /// Event sequence.
    pub fn seq(&self) -> f64 {
        match self {
            MessageNode::User(node) => node.seq,
            MessageNode::Steering(node) => node.seq,
            MessageNode::Context(node) => node.seq,
        }
    }

    /// Convert to the shared conversation node union.
    pub fn into_conversation_node(self) -> ConversationNode {
        match self {
            MessageNode::User(node) => ConversationNode::User(node),
            MessageNode::Steering(node) => ConversationNode::Steering(node),
            MessageNode::Context(node) => ConversationNode::Context(node),
        }
    }
}

/// Trajectory input-message definition.
pub struct TrajectoryMessageDefinition;

impl TrajectoryMessageDefinition {
    /// Definition kind.
    pub const KIND: &'static str = "trajectory-input-message";

    /// Match user and developer messages.
    pub fn match_event_impl(event: &SessionEvent) -> Option<ConversationMatchResult> {
        if matches!(
            event.event_type.as_str(),
            "user/message" | "developer/message"
        ) {
            return Some(ConversationMatchResult {
                id: js_number_key(event.seq),
                role: ConversationMatchRole::Start,
                exclusive: false,
            });
        }
        None
    }

    /// Initialize a user, steering, or context node.
    pub fn start(
        &self,
        _context: &ConversationNodeContext<MessageNode>,
        match_: &ConversationMatch,
        previous_inbox: Option<&InboxState>,
    ) -> Result<MessageNode, MessageDefinitionStartError> {
        let event = &match_.event;
        if event.event_type == "developer/message" {
            let message = event.data.get("message").unwrap_or(&JsonValue::Null);
            let content = message
                .get("content")
                .and_then(JsonValue::as_array)
                .cloned()
                .unwrap_or_default();
            let source = message.get("source").cloned().unwrap_or(JsonValue::Null);
            return Ok(MessageNode::Context(ContextMessageNode {
                seq: event.seq,
                time: event.time,
                content,
                producer: producer_view(&source),
                form: context_form(&source),
                source,
            }));
        }
        if event.event_type != "user/message" {
            return Err(MessageDefinitionStartError::MessageRequiresUserMessage);
        }
        let content = event
            .data
            .get("content")
            .and_then(JsonValue::as_array)
            .cloned()
            .unwrap_or_default();
        let source = event.data.get("source").cloned().unwrap_or(JsonValue::Null);
        if json_str(&source, "kind") != Some("user") {
            return Ok(MessageNode::Context(ContextMessageNode {
                seq: event.seq,
                time: event.time,
                content,
                producer: producer_view(&source),
                form: context_form(&source),
                source,
            }));
        }
        let id = event
            .data
            .get("id")
            .map(super::contract::js_string)
            .unwrap_or_default();
        let claimed = previous_inbox.is_some_and(|state| state.current_claimed.contains(&id));
        if claimed {
            Ok(MessageNode::Steering(SteeringMessageNode {
                message_id: id,
                seq: event.seq,
                time: event.time,
                content,
                source,
            }))
        } else {
            Ok(MessageNode::User(UserMessageNode {
                message_id: None,
                seq: event.seq,
                time: event.time,
                content,
                source,
            }))
        }
    }

    /// Message nodes are immutable after start.
    pub fn update(
        &self,
        context: &ConversationNodeContext<MessageNode>,
        _match: &ConversationMatch,
    ) -> MessageNode {
        context
            .state
            .clone()
            .expect("trajectory input message update requires state")
    }

    /// Materialize the message contribution.
    pub fn build_view_node(
        &self,
        context: &ConversationNodeContext<MessageNode>,
    ) -> Option<super::contract::TrajectoryConversationViewNode> {
        let state = context.state.as_ref()?;
        Some(trajectory_node(
            context,
            state.seq(),
            TrajectoryContribution::Node {
                node: state.clone().into_conversation_node(),
            },
        ))
    }
}

impl TrajectoryEventDefinitionFace for TrajectoryMessageDefinition {
    fn kind(&self) -> &'static str {
        Self::KIND
    }

    fn target(&self) -> Option<&'static str> {
        Some("trajectory")
    }

    fn match_event(&self, event: &SessionEvent) -> Option<ConversationMatchResult> {
        Self::match_event_impl(event)
    }
}

/// Register trajectory-owned inbox classification and message records.
pub fn register_trajectory_message_definitions(
    registrar: &mut dyn super::contract::TrajectoryDefinitionRegistrar,
) {
    registrar.register_event_definition(Box::new(TrajectoryInboxDefinition));
    registrar.register_event_definition(Box::new(TrajectoryMessageDefinition));
}
