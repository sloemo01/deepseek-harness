//! Core domain vocabulary for the Rust DeepSeek Harness rewrite.
//!
//! These types are intentionally small in the scaffold. Migration units should
//! evolve them toward the exact TypeScript contracts instead of cloning the
//! contracts privately inside individual crates.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::{
    chrono::{DateTime, Utc},
    serde_json::Value,
    uuid::Uuid,
};

pub mod ids {
    use super::{Deserialize, Serialize, Uuid};

    macro_rules! branded_id {
        ($name:ident) => {
            #[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
            #[serde(transparent)]
            pub struct $name(pub String);

            impl $name {
                pub fn new() -> Self {
                    Self(Uuid::new_v4().to_string())
                }
            }

            impl Default for $name {
                fn default() -> Self {
                    Self::new()
                }
            }

            impl From<String> for $name {
                fn from(value: String) -> Self {
                    Self(value)
                }
            }

            impl From<&str> for $name {
                fn from(value: &str) -> Self {
                    Self(value.to_owned())
                }
            }
        };
    }

    branded_id!(SessionId);
    branded_id!(AgentId);
    branded_id!(TurnId);
    branded_id!(StepId);
    branded_id!(ToolCallId);
    branded_id!(PeerId);
    branded_id!(WorkspaceId);
}

pub mod events {
    use super::{
        DateTime, Deserialize, Serialize, Utc, Value,
        ids::{AgentId, SessionId, StepId, ToolCallId, TurnId},
    };

    #[derive(Debug, Clone, Serialize, Deserialize)]
    pub struct EventEnvelope {
        pub session_id: SessionId,
        pub sequence: u64,
        pub timestamp: DateTime<Utc>,
        #[serde(flatten)]
        pub event: SessionEvent,
    }

    #[derive(Debug, Clone, Serialize, Deserialize)]
    #[serde(tag = "type", content = "data", rename_all = "kebab-case")]
    pub enum SessionEvent {
        TurnStart {
            turn_id: TurnId,
            agent_id: AgentId,
        },
        TurnEnd {
            turn_id: TurnId,
            agent_id: AgentId,
        },
        StepStart {
            turn_id: TurnId,
            step_id: StepId,
        },
        StepEnd {
            turn_id: TurnId,
            step_id: StepId,
        },
        SystemMessage {
            message: Message,
        },
        UserMessage {
            message: Message,
        },
        AssistantMessage {
            message: Message,
        },
        AssistantAttempt {
            message: Message,
        },
        ToolCall {
            call_id: ToolCallId,
            name: String,
            input: Value,
        },
        ToolResult {
            call_id: ToolCallId,
            output: Value,
            is_error: bool,
        },
        Extension {
            kind: String,
            payload: Value,
        },
    }

    #[derive(Debug, Clone, Serialize, Deserialize)]
    pub struct Message {
        pub role: MessageRole,
        pub content: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub name: Option<String>,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "lowercase")]
    pub enum MessageRole {
        System,
        User,
        Assistant,
        Tool,
    }
}

pub mod agent {
    use super::{Deserialize, Serialize, Value, events::Message, ids::AgentId};

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "kebab-case")]
    pub enum AgentStatus {
        Created,
        Running,
        WaitingForApproval,
        WaitingForUser,
        Suspended,
        Completed,
        Failed,
        Cancelled,
    }

    #[derive(Debug, Clone, Serialize, Deserialize)]
    pub struct AgentDescriptor {
        pub id: AgentId,
        pub status: AgentStatus,
        #[serde(default)]
        pub title: Option<String>,
    }

    #[derive(Debug, Clone, Serialize, Deserialize)]
    pub struct AgentInput {
        pub messages: Vec<Message>,
        #[serde(default)]
        pub metadata: Value,
    }
}

pub mod tools {
    use super::{Deserialize, Serialize, Value, ids::ToolCallId};

    #[derive(Debug, Clone, Serialize, Deserialize)]
    pub struct ToolSchema {
        pub name: String,
        pub description: String,
        pub input_schema: Value,
    }

    #[derive(Debug, Clone, Serialize, Deserialize)]
    pub struct ToolCall {
        pub id: ToolCallId,
        pub name: String,
        pub input: Value,
    }

    #[derive(Debug, Clone, Serialize, Deserialize)]
    pub struct ToolResult {
        pub call_id: ToolCallId,
        pub output: Value,
        pub is_error: bool,
    }
}

pub mod session {
    use super::{
        Deserialize, Serialize,
        ids::{SessionId, WorkspaceId},
    };

    #[derive(Debug, Clone, Serialize, Deserialize)]
    pub struct SessionDescriptor {
        pub id: SessionId,
        pub workspace_id: WorkspaceId,
        #[serde(default)]
        pub title: Option<String>,
    }
}

pub mod error {
    use dsh_prelude::thiserror;

    #[derive(Debug, thiserror::Error)]
    pub enum HarnessError {
        #[error("{code}: {message}")]
        Coded { code: &'static str, message: String },
        #[error(transparent)]
        Other(#[from] anyhow::Error),
    }

    impl HarnessError {
        pub fn coded(code: &'static str, message: impl Into<String>) -> Self {
            Self::Coded {
                code,
                message: message.into(),
            }
        }
    }
}

pub use ids::*;
