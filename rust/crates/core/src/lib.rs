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

    /// A non-negative safe integer identifying a log prefix length / event count.
    #[derive(
        Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
    )]
    #[serde(try_from = "u64", into = "u64")]
    pub struct SessionLogOffset(u64);

    impl SessionLogOffset {
        pub const ZERO: Self = Self(0);

        pub fn get(self) -> u64 {
            self.0
        }
    }

    impl TryFrom<u64> for SessionLogOffset {
        type Error = &'static str;

        fn try_from(value: u64) -> Result<Self, Self::Error> {
            if value > MAX_SAFE_INTEGER {
                return Err("SessionLogOffset must be a non-negative safe integer");
            }
            Ok(Self(value))
        }
    }

    impl From<SessionLogOffset> for u64 {
        fn from(value: SessionLogOffset) -> Self {
            value.get()
        }
    }

    /// Cursor over a Session log: `-1` when empty, or a valid `SessionSeq`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
    #[serde(try_from = "i64", into = "i64")]
    pub struct SessionSeqCursor(i64);

    impl SessionSeqCursor {
        pub const EMPTY: Self = Self(-1);

        pub fn get(self) -> i64 {
            self.0
        }

        pub fn from_seq(seq: SessionSeq) -> Self {
            Self(seq.get() as i64)
        }

        pub fn as_seq(self) -> Option<SessionSeq> {
            if self.0 < 0 {
                None
            } else {
                SessionSeq::try_from(self.0 as u64).ok()
            }
        }
    }

    impl Default for SessionSeqCursor {
        fn default() -> Self {
            Self::EMPTY
        }
    }

    impl TryFrom<i64> for SessionSeqCursor {
        type Error = &'static str;

        fn try_from(value: i64) -> Result<Self, Self::Error> {
            if value < -1 || (value >= 0 && (value as u64) > MAX_SAFE_INTEGER) {
                return Err("SessionSeqCursor must be -1 or a non-negative safe integer");
            }
            Ok(Self(value))
        }
    }

    impl From<SessionSeqCursor> for i64 {
        fn from(value: SessionSeqCursor) -> Self {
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

            impl std::fmt::Display for $name {
                fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str(&self.0)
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
pub mod seq_ranges;
pub mod session_header;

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
