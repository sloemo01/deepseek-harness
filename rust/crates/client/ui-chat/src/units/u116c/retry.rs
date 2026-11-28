//! Producer-correlated model retry chain Definition.

use super::chat_nodes::{
    ChatNode, ChatNodeData, ModelRetryLifecycle, ModelRetryNode, RetryChatData,
};
use super::common::{ChatNodeOptions, chat_node};
use super::framework::{
    ConversationLocation, ConversationMatch, ConversationMatchResult, ConversationNodeContext,
    SessionEventLike,
};
use crate::units::u115a::model::ChatGroupTree;

/// Accumulated retry attempts sharing one producer-owned RetryId.
#[derive(Clone, Debug, PartialEq)]
pub struct RetryState {
    pub turn: u32,
    pub step: u32,
    pub attempts: Vec<ModelRetryNode>,
}

fn required<'a>(event: &'a SessionEventLike, key: &str) -> Option<&'a str> {
    event.data_str(key).filter(|value| !value.is_empty())
}

fn u32_field(event: &SessionEventLike, key: &str) -> Option<u32> {
    event.data_u64(key).and_then(|v| u32::try_from(v).ok())
}

fn u64_field(event: &SessionEventLike, key: &str) -> Option<u64> {
    event.data_u64(key)
}

/// Build the scheduled durable retry node from a valid `llm/retry` event.
pub fn scheduled_node(match_: &ConversationMatch) -> Option<ModelRetryNode> {
    let event = &match_.event;
    if event.event_type != "llm/retry" {
        return None;
    }
    Some(ModelRetryNode {
        seq: event.seq,
        time: event.time,
        retry_id: required(event, "retryId")?.to_owned(),
        turn: u32_field(event, "turn")?,
        step: u32_field(event, "step")?,
        provider: required(event, "provider")?.to_owned(),
        mode: required(event, "mode")?.to_owned(),
        policy_key: required(event, "policyKey")?.to_owned(),
        retry: u32_field(event, "retry")?,
        max_retries: u32_field(event, "maxRetries"),
        delay_ms: u64_field(event, "delayMs")?,
        failure: event
            .data
            .get("failure")
            .cloned()
            .unwrap_or(serde_json::Value::Null),
        retry_state: ModelRetryLifecycle::Scheduled,
    })
}

/// A scheduled attempt is cancelled once either owning boundary closes.
pub fn is_closed(location: &ConversationLocation) -> bool {
    location.closed_boundary()
}

/// Match retry lifecycle events by their producer-owned retry id.
pub fn retry_match(event: &SessionEventLike) -> Option<ConversationMatchResult> {
    match event.event_type.as_str() {
        "llm/retry" => {
            let retry_id = event.data_str("retryId")?;
            if retry_id.is_empty() {
                None
            } else if event.data_u64("retry") == Some(1) {
                Some(ConversationMatchResult::start(retry_id))
            } else {
                Some(ConversationMatchResult::update(retry_id))
            }
        }
        "llm/retry-started" => {
            let retry_id = event.data_str("retryId")?;
            (!retry_id.is_empty()).then(|| ConversationMatchResult::update(retry_id))
        }
        _ => None,
    }
}

/// Initialize the chain from its first valid retry event.
pub fn retry_start(match_: &ConversationMatch) -> Result<RetryState, String> {
    let node = scheduled_node(match_)
        .ok_or_else(|| "model-retry start requires a valid llm/retry event".to_owned())?;
    Ok(RetryState {
        turn: node.turn,
        step: node.step,
        attempts: vec![node],
    })
}

/// Append scheduled attempts and mark matching waits started.
pub fn retry_update(state: &RetryState, match_: &ConversationMatch) -> RetryState {
    if match_.event.event_type == "llm/retry" {
        let Some(node) = scheduled_node(match_) else {
            return state.clone();
        };
        let mut attempts = state.attempts.clone();
        attempts.push(node);
        return RetryState {
            attempts,
            ..state.clone()
        };
    }
    if match_.event.event_type != "llm/retry-started" {
        return state.clone();
    }
    let retry = match_.event.data_u64("retry");
    RetryState {
        attempts: state
            .attempts
            .iter()
            .cloned()
            .map(|mut attempt| {
                if Some(attempt.retry as u64) == retry {
                    attempt.retry_state = ModelRetryLifecycle::Started;
                }
                attempt
            })
            .collect(),
        ..state.clone()
    }
}

/// Materialize the retry chain, cancelling a final still-scheduled attempt once
/// its step or turn boundary is closed.
pub fn retry_build_view_node(context: &ConversationNodeContext<RetryState>) -> Option<ChatNode> {
    let state = context.state.as_ref()?;
    if state.attempts.is_empty() {
        return None;
    }
    let location = context.location();
    let mut attempts = state.attempts.clone();
    if let Some(last) = attempts.last_mut()
        && last.retry_state == ModelRetryLifecycle::Scheduled
        && is_closed(&location)
    {
        last.retry_state = ModelRetryLifecycle::Cancelled;
    }
    let current = attempts.last()?.clone();
    let anchor = attempts.first().map_or(current.seq, |first| first.seq) as f64;
    Some(chat_node(
        context,
        anchor,
        ChatNodeData::ModelRetry(RetryChatData { attempts, current }),
        ChatNodeOptions::new().group_tree(ChatGroupTree::Process),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u116c::framework::{
        ConversationLocation, ConversationRole, LocationStatus, StepLocation, TurnLocation,
    };
    use serde_json::json;

    fn event(retry: u32) -> SessionEventLike {
        SessionEventLike::new(
            "llm/retry",
            10 + retry as u64,
            20,
            json!({"retryId":"r","turn":1,"step":2,"provider":"p","mode":"normal","policyKey":"k","retry":retry,"maxRetries":3,"delayMs":5,"failure":{"message":"x"}}),
        )
    }

    #[test]
    fn schedules_and_marks_started() {
        let first = ConversationMatch::start(event(1), ConversationLocation::Unresolved);
        let state = retry_start(&first).unwrap();
        let mut started_event = SessionEventLike::new(
            "llm/retry-started",
            30,
            31,
            json!({"retryId":"r","turn":1,"step":2,"retry":1}),
        );
        started_event.seq = 30;
        let update = ConversationMatch {
            event: started_event,
            role: ConversationRole::Update,
            location: ConversationLocation::Unresolved,
        };
        let next = retry_update(&state, &update);
        assert_eq!(next.attempts[0].retry_state, ModelRetryLifecycle::Started);
    }

    #[test]
    fn closed_step_cancels_last_scheduled_attempt() {
        let first = ConversationMatch::start(event(1), ConversationLocation::Unresolved);
        let state = retry_start(&first).unwrap();
        let mut turn = TurnLocation::bare(1, LocationStatus::Open);
        turn.steps.push(StepLocation {
            turn: 1,
            step: 2,
            start: None,
            end: None,
            status: LocationStatus::Closed,
            data: Default::default(),
        });
        let step = turn.steps[0].clone();
        let mut context = ConversationNodeContext::without_state(
            "model-retry",
            "r",
            vec![first.clone()],
            Some(first),
        )
        .with_state(state);
        context.start.as_mut().unwrap().location = ConversationLocation::Step { turn, step };
        let node = retry_build_view_node(&context).unwrap();
        let ChatNodeData::ModelRetry(data) = node.data else {
            panic!("retry node")
        };
        assert_eq!(data.current.retry_state, ModelRetryLifecycle::Cancelled);
    }
}
