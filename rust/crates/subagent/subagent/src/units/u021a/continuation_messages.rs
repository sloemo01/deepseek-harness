//! Model-visible messages owned by continuable-subagent orchestration.

use dsh_core::ids::SessionId;
use dsh_llm_llm::units::u085a::message::bound_context_summary;
use dsh_llm_llm::units::u085a::types::{ContentBlock, MessageId};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::uuid::Uuid;

use crate::units::u021a::types::{SubagentResult, SubagentStopReason};

/// Durable attribution for one model-authored message between Agents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct AgentMessageSource {
    pub kind: String,
    pub form: String,
    pub sender_session_id: SessionId,
}

impl AgentMessageSource {
    pub fn relay(sender_session_id: SessionId) -> Self {
        Self {
            kind: "agent-message".to_owned(),
            form: "relay".to_owned(),
            sender_session_id,
        }
    }
}

/// Durable attribution for the runtime's own account of a continuable child settling.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SubagentSettledMessageSource {
    pub kind: String,
    pub form: String,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_reason: Option<SubagentStopReason>,
    pub sender_session_id: SessionId,
}

/// Exact user-message shape returned by `createUserMessage`, parameterized by
/// the subagent-owned source record because these message-source kinds are merge extensions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct DurableUserMessage<S> {
    pub id: MessageId,
    pub role: String,
    pub content: Vec<ContentBlock>,
    pub source: S,
}

fn user_message<S>(content: Vec<ContentBlock>, source: S) -> DurableUserMessage<S> {
    DurableUserMessage {
        id: Uuid::new_v4().to_string(),
        role: "user".to_owned(),
        content,
        source,
    }
}

/// Build the model-visible and durable representation of one Agent message.
pub fn create_agent_message(
    sender_session_id: SessionId,
    sender_name: &str,
    content: Vec<ContentBlock>,
) -> DurableUserMessage<AgentMessageSource> {
    let mut blocks = Vec::with_capacity(content.len() + 1);
    blocks.push(ContentBlock::Text {
        text: format!("Agent {sender_name} sent a message: "),
    });
    blocks.extend(content);
    user_message(blocks, AgentMessageSource::relay(sender_session_id))
}

/// Append automatic result-delivery guidance to a parent-delivered child's initial task.
pub fn with_result_delivery_guidance(prompt: Vec<ContentBlock>) -> Vec<ContentBlock> {
    let mut output = prompt;
    output.push(ContentBlock::Text {
        text: "Your final answer is delivered automatically if your parent is still online. Include the result and relevant evidence in that answer; the parent does not receive your full transcript, tool output, or reasoning. If your last action is a message to your parent, the completion notice omits your final answer; include the result and relevant evidence in that message.".to_owned(),
    });
    output
}

/// One line telling a parent that a background child is finished and why.
pub fn settlement_summary(
    child_name: &str,
    stop_reason: &SubagentStopReason,
    continuable: bool,
) -> String {
    let subject = format!("Background subagent {child_name}");
    match stop_reason {
        SubagentStopReason::Completed => {
            if continuable {
                format!("{subject} finished and will do no further work unless you send it more.")
            } else {
                format!("{subject} finished. It cannot receive follow-up messages.")
            }
        }
        SubagentStopReason::Aborted => format!("{subject} was stopped before it finished."),
        SubagentStopReason::MaxTokens => format!("{subject} ran out of room before it finished."),
        SubagentStopReason::Refusal => format!("{subject} declined the task."),
        SubagentStopReason::Error => format!("{subject} failed before it finished."),
        SubagentStopReason::Other(reason) => {
            format!("{subject} ended abnormally ({reason}) before it finished.")
        }
    }
}

/// Build the runtime-owned settlement notice from the child's nonempty closing text.
pub fn create_settlement_message(
    child_id: SessionId,
    child_name: &str,
    terminal: &SubagentResult,
    continuable: bool,
    omit_closing_text: bool,
) -> DurableUserMessage<SubagentSettledMessageSource> {
    let summary = settlement_summary(child_name, &terminal.stop_reason, continuable);
    let closing_text: Vec<ContentBlock> = terminal
        .output
        .iter()
        .filter(|block| matches!(block, ContentBlock::Text { text } if !text.is_empty()))
        .cloned()
        .collect();
    let mut content = vec![ContentBlock::Text {
        text: summary.clone(),
    }];
    if omit_closing_text {
        content.push(ContentBlock::Text {
            text: "It sent you a message just before finishing, so its closing message is omitted."
                .to_owned(),
        });
    } else if closing_text.is_empty() {
        content.push(ContentBlock::Text {
            text: "It left no closing message.".to_owned(),
        });
    } else {
        content.push(ContentBlock::Text {
            text: "Its closing message:".to_owned(),
        });
        content.extend(closing_text);
    }
    if let Some(structured) = &terminal.structured {
        let rendered =
            dsh_prelude::serde_json::to_string(structured).unwrap_or_else(|_| "null".to_owned());
        content.push(ContentBlock::Text {
            text: format!("Structured result: {rendered}"),
        });
    }
    if let Some(diagnostic) = &terminal.diagnostic {
        content.push(ContentBlock::Text {
            text: diagnostic.clone(),
        });
    }
    user_message(
        content,
        SubagentSettledMessageSource {
            kind: "subagent-settled".to_owned(),
            form: "notice".to_owned(),
            summary: bound_context_summary(&summary),
            stop_reason: Some(terminal.stop_reason.clone()),
            sender_session_id: child_id,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settlement_text_matches_reason() {
        assert_eq!(
            settlement_summary("agent-1", &SubagentStopReason::Completed, true),
            "Background subagent agent-1 finished and will do no further work unless you send it more."
        );
        assert_eq!(
            settlement_summary("agent-1", &SubagentStopReason::MaxTokens, false),
            "Background subagent agent-1 ran out of room before it finished."
        );
    }
}
