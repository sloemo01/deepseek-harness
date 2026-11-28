//! Platform-neutral goal, message-attribution, and conversation values used by the
//! goal-round driver.

use std::fmt;

use super::content::{ContentBlock, MessageId};
use dsh_prelude::serde::{self, Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value, json};
use dsh_prelude::uuid::Uuid;

/// Identity of one goal across durable revisions.
pub type GoalId = String;
/// Identity of one live session/agent.
pub type SessionId = String;

/// Compare-and-set identity for one exact goal revision.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct GoalRef {
    pub id: GoalId,
    pub revision: u64,
}

/// Durable continuation phase. Activation is process-local and separate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum GoalPhase {
    Active,
    Paused,
    Blocked,
    Complete,
}

/// Machine-routable and human-readable explanation for a blocked goal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct GoalBlockReason {
    pub code: String,
    pub message: String,
}

/// Whether this live process may automatically continue an active goal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum GoalActivation {
    Armed,
    Disarmed,
}

/// Current goal projection consumed by the driver.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct GoalView {
    pub id: GoalId,
    pub revision: u64,
    pub objective: String,
    pub phase: GoalPhase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<GoalBlockReason>,
    pub max_goal_rounds: u32,
    pub rounds_started: u32,
    pub created_at: u64,
    pub updated_at: u64,
    pub activation: GoalActivation,
}

/// Message attribution for admitted continuation rounds.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct GoalMessageSource {
    pub goal_id: GoalId,
    pub revision: u64,
    pub round: u32,
}

/// Merge-extensible producer attribution. Unknown producer kinds are retained
/// losslessly so round-zero and foreign context remain opaque to this plugin.
#[derive(Debug, Clone, PartialEq)]
pub enum MessageSource {
    User,
    Goal(GoalMessageSource),
    Model {
        provider: String,
        model: String,
        replay_state: Option<Value>,
    },
    Tool {
        call_id: String,
    },
    SystemPrompt {
        complete: Option<bool>,
        reset: Option<bool>,
        sections: Option<Vec<Value>>,
    },
    Other(Value),
}

impl MessageSource {
    pub fn kind(&self) -> &str {
        match self {
            Self::User => "user",
            Self::Goal(_) => "goal",
            Self::Model { .. } => "model",
            Self::Tool { .. } => "tool",
            Self::SystemPrompt { .. } => "system-prompt",
            Self::Other(value) => value
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("unknown"),
        }
    }

    pub fn as_goal(&self) -> Option<&GoalMessageSource> {
        match self {
            Self::Goal(goal) => Some(goal),
            _ => None,
        }
    }

    pub fn goal_round_zero(&self) -> bool {
        matches!(self, Self::Goal(source) if source.round == 0)
    }
}

impl Serialize for MessageSource {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let value = match self {
            Self::User => json!({"kind":"user"}),
            Self::Goal(source) => json!({
                "kind":"goal",
                "goalId":source.goal_id,
                "revision":source.revision,
                "round":source.round,
            }),
            Self::Model {
                provider,
                model,
                replay_state,
            } => {
                let mut value = json!({"kind":"model","provider":provider,"model":model});
                if let Some(replay) = replay_state {
                    value["replayState"] = replay.clone();
                }
                value
            }
            Self::Tool { call_id } => json!({"kind":"tool","callId":call_id}),
            Self::SystemPrompt {
                complete,
                reset,
                sections,
            } => {
                let mut value = json!({"kind":"system-prompt"});
                if let Some(complete) = complete {
                    value["complete"] = json!(complete);
                }
                if let Some(reset) = reset {
                    value["reset"] = json!(reset);
                }
                if let Some(sections) = sections {
                    value["sections"] = json!(sections);
                }
                value
            }
            Self::Other(value) => value.clone(),
        };
        value.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for MessageSource {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let string = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
        let number = |key: &str| value.get(key).and_then(Value::as_u64);
        match value.get("kind").and_then(Value::as_str) {
            Some("user") => Ok(Self::User),
            Some("goal") => {
                let (Some(goal_id), Some(revision), Some(round)) =
                    (string("goalId"), number("revision"), number("round"))
                else {
                    return Ok(Self::Other(value));
                };
                Ok(Self::Goal(GoalMessageSource {
                    goal_id,
                    revision,
                    round: round as u32,
                }))
            }
            Some("model") => match (string("provider"), string("model")) {
                (Some(provider), Some(model)) => Ok(Self::Model {
                    provider,
                    model,
                    replay_state: value.get("replayState").cloned(),
                }),
                _ => Ok(Self::Other(value)),
            },
            Some("tool") => match string("callId") {
                Some(call_id) => Ok(Self::Tool { call_id }),
                None => Ok(Self::Other(value)),
            },
            Some("system-prompt") => Ok(Self::SystemPrompt {
                complete: value.get("complete").and_then(Value::as_bool),
                reset: value.get("reset").and_then(Value::as_bool),
                sections: value
                    .get("sections")
                    .and_then(Value::as_array)
                    .cloned()
                    .map(|v| v.into_iter().collect::<Vec<_>>()),
            }),
            _ => Ok(Self::Other(value)),
        }
    }
}

/// A user-role message as admitted to the agent inbox and durable session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct UserMessage {
    pub id: MessageId,
    pub content: Vec<ContentBlock>,
    pub source: MessageSource,
    #[serde(rename = "role")]
    pub role: UserRole,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum UserRole {
    User,
}

/// Create an identified user message. The UUID identity matches `createUserMessage`.
pub fn create_user_message(content: Vec<ContentBlock>, source: MessageSource) -> UserMessage {
    UserMessage {
        id: Uuid::new_v4().to_string(),
        content,
        source,
        role: UserRole::User,
    }
}

/// Identity reserved before a goal continuation enters the agent inbox.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct RoundIdentity {
    pub goal_id: GoalId,
    pub revision: u64,
    pub round: u32,
}

/// Whether a source identifies an automatic, positive-numbered goal round.
pub fn is_goal_round_source(source: &MessageSource) -> bool {
    matches!(source.as_goal(), Some(goal) if goal.round > 0)
}

/// Compare a source to one reserved identity.
pub fn same_round(source: &GoalMessageSource, round: &RoundIdentity) -> bool {
    source.goal_id == round.goal_id
        && source.revision == round.revision
        && source.round == round.round
}

/// Exact current ref for a view.
pub fn goal_ref(goal: &GoalView) -> GoalRef {
    GoalRef {
        id: goal.id.clone(),
        revision: goal.revision,
    }
}

/// Human-readable unexpected values for logs.
pub fn render_thrown(value: &dyn fmt::Display) -> String {
    value.to_string()
}

/// Lossless object helper used by tests and adapters when extending message sources.
pub fn unknown_source(kind: &str, fields: Map<String, Value>) -> MessageSource {
    let mut object = fields;
    object.insert("kind".to_owned(), Value::String(kind.to_owned()));
    MessageSource::Other(Value::Object(object))
}
