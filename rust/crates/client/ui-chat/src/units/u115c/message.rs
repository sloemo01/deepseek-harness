//! User, steering, injected-context, and developer message classification
//! (`conversation-nodes/message.ts`).

use std::collections::BTreeSet;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

use crate::units::u115a::model::{
    ChatGroupTree, ContentBlock, ConversationLocation, UserMessageNode,
};
use crate::units::u115c::event_projection::{
    ContextProducerView, KnownContextForm, context_form, context_producer,
};
use crate::units::u115c::events::{ConversationMatchResult, ConversationMatchRole, SessionEvent};

/// Ordinary turn-opening user message with recall/skill decoration slots.
pub type ReferencedUserMessageNode = UserMessageNode;

/// User message admitted into an active turn.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferencedSteeringMessageNode {
    pub message_id: String,
    pub seq: u64,
    pub time: u64,
    pub content: Vec<ContentBlock>,
    pub source: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_labels: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill_names: Option<Vec<String>>,
    /// First human message of its next-step claim ordered after the process control.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_start: Option<bool>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Non-user context injected into model history.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ContextMessageNode {
    pub seq: u64,
    pub time: u64,
    pub content: Vec<ContentBlock>,
    pub source: Value,
    pub producer: ContextProducerView,
    pub form: Option<KnownContextForm>,
    /// Context input that woke or claimed the current Turn/Step.
    #[serde(default, skip_serializing_if = "is_false")]
    pub waking: bool,
}

/// Message node union classified by the input-message lifecycle.
#[derive(Clone, Debug, PartialEq)]
pub enum MessageNode {
    User(ReferencedUserMessageNode),
    Steering(ReferencedSteeringMessageNode),
    Context(ContextMessageNode),
}

impl MessageNode {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::User(_) => "user",
            Self::Steering(_) => "steering",
            Self::Context(_) => "context",
        }
    }

    pub fn seq(&self) -> u64 {
        match self {
            Self::User(node) => node.seq,
            Self::Steering(node) => node.seq,
            Self::Context(node) => node.seq,
        }
    }
}

fn content_blocks(value: Option<&Value>) -> Vec<ContentBlock> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|block| {
            dsh_prelude::serde_json::from_value::<ContentBlock>(block.clone())
                .unwrap_or_else(|_| ContentBlock::Other(block.clone()))
        })
        .collect()
}

fn json_id(value: &Value) -> String {
    value
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| value.to_string())
}

/// Whether a replacement user/message is the model-only compaction checkpoint.
pub fn is_compaction_checkpoint(event: &SessionEvent) -> bool {
    event.event_type == "user/message"
        && event.is_replacement_surface_event()
        && event
            .data
            .get("source")
            .and_then(|source| source.get("kind"))
            .and_then(Value::as_str)
            == Some("compact-checkpoint")
}

/// Context presentation shared by user-role injections and developer messages.
pub fn context_message(
    seq: u64,
    time: u64,
    content: Vec<ContentBlock>,
    source: Value,
) -> ContextMessageNode {
    ContextMessageNode {
        seq,
        time,
        content,
        producer: context_producer(&source),
        form: context_form(&source),
        source,
        waking: false,
    }
}

/// Narrow inbox facts used by message classification. The inbox lifecycle owner
/// supplies this facade; Chat does not own inbox mutation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InboxClaimState {
    pub claim_seq: u64,
    pub first_claimed_human: Option<String>,
    pub current_claimed: BTreeSet<String>,
}

/// Inputs needed to reproduce the strictly-backward inbox reader decision.
pub struct InputMessageFacts<'a> {
    pub location: &'a ConversationLocation,
    pub next_turn: Option<&'a InboxClaimState>,
    pub next_step: Option<&'a InboxClaimState>,
    /// Whether the nearest earlier process-evidence record belongs to this Turn.
    /// The conversation assembler computes this from its reader; keeping it as
    /// an input prevents this unit from owning framework internals.
    pub follows_process_evidence: bool,
}

fn turn_start_seq(location: &ConversationLocation) -> Option<u64> {
    location.turn_context()?.start_seq
}

fn step_number(location: &ConversationLocation) -> Option<u32> {
    match location {
        ConversationLocation::Step { step, .. } => Some(*step),
        _ => None,
    }
}

/// Match append-origin user messages into the input-message lifecycle.
pub fn match_input_message_event(event: &SessionEvent) -> Option<ConversationMatchResult> {
    if event.event_type != "user/message"
        || !event.is_append_surface_event()
        || is_compaction_checkpoint(event)
    {
        return None;
    }
    Some(ConversationMatchResult {
        id: event.data.get("id").map(json_id).unwrap_or_default(),
        role: ConversationMatchRole::Start,
    })
}

/// Match developer messages into the parallel developer lifecycle.
pub fn match_developer_message_event(event: &SessionEvent) -> Option<ConversationMatchResult> {
    if event.event_type != "developer/message" {
        return None;
    }
    Some(ConversationMatchResult {
        id: event
            .data
            .get("message")
            .and_then(|message| message.get("id"))
            .map(json_id)
            .unwrap_or_default(),
        role: ConversationMatchRole::Start,
    })
}

/// Classify one append-origin `user/message` exactly as the Chat definition does.
pub fn classify_user_message(
    event: &SessionEvent,
    facts: InputMessageFacts<'_>,
) -> Result<MessageNode, &'static str> {
    if event.event_type != "user/message" {
        return Err("input-message start requires user/message");
    }
    let content = content_blocks(event.data.get("content"));
    let source = event.data.get("source").cloned().unwrap_or(Value::Null);
    if source.get("kind").and_then(Value::as_str) != Some("user") {
        let id = event.data.get("id").map(json_id).unwrap_or_default();
        let idle_steer = step_number(facts.location) == Some(1)
            && turn_start_seq(facts.location).is_some_and(|turn_start| {
                facts.next_step.is_some_and(|next_step| {
                    next_step.claim_seq > turn_start
                        && facts
                            .next_turn
                            .is_none_or(|next_turn| next_turn.claim_seq < turn_start)
                        && next_step.first_claimed_human.is_none()
                        && next_step.current_claimed.contains(&id)
                })
            });
        let waking = facts
            .next_turn
            .is_some_and(|next_turn| next_turn.current_claimed.contains(&id))
            || idle_steer;
        let mut node = context_message(event.seq, event.time, content, source);
        node.waking = waking;
        return Ok(MessageNode::Context(node));
    }

    let id = event.data.get("id").map(json_id).unwrap_or_default();
    if let Some(claim) = facts.next_step
        && claim.current_claimed.contains(&id)
    {
        return Ok(MessageNode::Steering(ReferencedSteeringMessageNode {
            message_id: id.clone(),
            seq: event.seq,
            time: event.time,
            content,
            source,
            reference_labels: None,
            skill_names: None,
            batch_start: (claim.first_claimed_human.as_deref() == Some(id.as_str())
                && facts.follows_process_evidence)
                .then_some(true),
        }));
    }
    Ok(MessageNode::User(ReferencedUserMessageNode {
        message_id: event.data.get("id").map(json_id),
        seq: event.seq,
        time: event.time,
        content,
        source,
        reference_labels: None,
        skill_names: None,
    }))
}

/// Classify one durable developer message through the same context presentation.
pub fn classify_developer_message(event: &SessionEvent) -> Result<MessageNode, &'static str> {
    if event.event_type != "developer/message" {
        return Err("developer-message start requires developer/message");
    }
    let message = event.data.get("message").cloned().unwrap_or(Value::Null);
    Ok(MessageNode::Context(context_message(
        event.seq,
        event.time,
        content_blocks(message.get("content")),
        message.get("source").cloned().unwrap_or(Value::Null),
    )))
}

/// Chat view placement emitted for a message node.
#[derive(Clone, Debug, PartialEq)]
pub struct MessageViewProjection {
    pub kind: &'static str,
    pub anchor_seq: u64,
    pub group_tree: Option<ChatGroupTree>,
    pub node: MessageNode,
}

/// Build the row kind and group-tree position for a classified message.
pub fn build_message_view(
    node: MessageNode,
    location: &ConversationLocation,
    source_event: Option<&SessionEvent>,
) -> MessageViewProjection {
    let retry_empty_context = source_event.is_some_and(|event| {
        event.event_type == "user/message"
            && event
                .data
                .get("source")
                .and_then(|source| source.get("kind"))
                .and_then(Value::as_str)
                == Some("retry")
            && event
                .data
                .get("content")
                .and_then(Value::as_array)
                .is_some_and(Vec::is_empty)
    });
    if matches!(node, MessageNode::Context(_)) && retry_empty_context {
        let anchor = node.seq();
        return MessageViewProjection {
            kind: "turn-trigger",
            anchor_seq: anchor,
            group_tree: Some(ChatGroupTree::Input),
            node,
        };
    }
    let waking = matches!(&node, MessageNode::Context(context) if context.waking);
    let human = matches!(node, MessageNode::User(_) | MessageNode::Steering(_));
    let opens_exchange = human && step_number(location) == Some(1);
    let kind = if waking { "turn-trigger" } else { node.kind() };
    let group_tree = if opens_exchange {
        Some(ChatGroupTree::Exchange)
    } else if human || waking {
        Some(ChatGroupTree::Input)
    } else {
        None
    };
    MessageViewProjection {
        kind,
        anchor_seq: node.seq(),
        group_tree,
        node,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u115a::model::TurnContext;
    use dsh_prelude::serde_json::json;

    fn user_event(id: &str, kind: &str) -> SessionEvent {
        SessionEvent::new(
            "user/message",
            5,
            50,
            json!({"id":id,"content":[{"type":"text","text":"hi"}],"source":{"kind":kind}}),
        )
        .with_surface_op(json!("append"))
    }

    fn location(step: u32, start: u64) -> ConversationLocation {
        ConversationLocation::Step {
            turn: TurnContext {
                turn: 1,
                status: crate::units::u115a::model::TurnStatus::Open,
                start_seq: Some(start),
                start_time_ms: None,
                end_time_ms: None,
                end_reason: None,
            },
            step,
        }
    }

    #[test]
    fn human_message_claimed_by_next_step_is_steering() {
        let mut claimed = BTreeSet::new();
        claimed.insert("m1".to_owned());
        let claim = InboxClaimState {
            claim_seq: 4,
            first_claimed_human: Some("m1".into()),
            current_claimed: claimed,
        };
        let loc = location(2, 1);
        let node = classify_user_message(
            &user_event("m1", "user"),
            InputMessageFacts {
                location: &loc,
                next_turn: None,
                next_step: Some(&claim),
                follows_process_evidence: true,
            },
        )
        .unwrap();
        let MessageNode::Steering(steering) = node else {
            panic!("expected steering")
        };
        assert_eq!(steering.batch_start, Some(true));
    }

    #[test]
    fn notice_that_claims_idle_step_one_wakes_turn() {
        let mut claimed = BTreeSet::new();
        claimed.insert("n1".to_owned());
        let next_step = InboxClaimState {
            claim_seq: 6,
            first_claimed_human: None,
            current_claimed: claimed,
        };
        let loc = location(1, 2);
        let node = classify_user_message(
            &user_event("n1", "notice"),
            InputMessageFacts {
                location: &loc,
                next_turn: None,
                next_step: Some(&next_step),
                follows_process_evidence: false,
            },
        )
        .unwrap();
        let MessageNode::Context(context) = node else {
            panic!("expected context")
        };
        assert!(context.waking);
    }

    #[test]
    fn append_checkpoint_never_matches_input_messages() {
        let checkpoint = user_event("c", "user")
            .with_surface_op(json!({"op":"replace","startSeq":1,"endSeq":2}));
        assert!(match_input_message_event(&checkpoint).is_none());
    }
}
