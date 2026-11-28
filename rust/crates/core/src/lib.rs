//! Core domain vocabulary for the Rust DeepSeek Harness rewrite.
//!
//! Shared identities and Session record contracts for migration units.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::{serde_json::Value, uuid::Uuid};

pub mod ids {
    use super::{Deserialize, Serialize, Uuid};

    /// Maximum exact integer supported by the JavaScript Session log format.
    pub const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

    /// A non-negative safe integer identifying an event position, from
    /// `packages/core/session/src/types.ts`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
    #[serde(try_from = "u64", into = "u64")]
    pub struct SessionSeq(u64);

    impl SessionSeq {
        pub fn get(self) -> u64 {
            self.0
        }
    }

    impl TryFrom<u64> for SessionSeq {
        type Error = &'static str;

        fn try_from(value: u64) -> Result<Self, Self::Error> {
            if value > MAX_SAFE_INTEGER {
                return Err("SessionSeq must be a non-negative safe integer");
            }
            Ok(Self(value))
        }
    }

    impl From<SessionSeq> for u64 {
        fn from(value: SessionSeq) -> Self {
            value.get()
        }
    }

    // Branding preserves raw strings (packages/util/brand/src/index.ts).
    macro_rules! branded_id {
        ($name:ident) => {
            #[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
            #[serde(transparent)]
            pub struct $name(pub String);

            impl $name {
                pub fn as_str(&self) -> &str {
                    &self.0
                }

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
    branded_id!(RpcId);
    branded_id!(WorkspaceId);
}

pub mod events;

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
