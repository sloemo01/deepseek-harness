//! Client-safe recursive catalog rows and browser continuation vocabulary.

use dsh_attachment_attachment::units::u009a::types::PromptContentPart;
use dsh_core::ids::SessionId;
use dsh_llm_llm::units::u085a::types::MessageId;
use dsh_prelude::serde::{Deserialize, Serialize};

/// Client-minted identity of one browser prompt.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", transparent)]
pub struct SubagentPromptRequestId(pub String);

impl SubagentPromptRequestId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }
}

/// Shared child fields for recursive catalog listing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SubagentCatalogRow {
    pub id: SessionId,
    pub activity: SubagentActivity,
    pub mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum SubagentActivity {
    Running,
    Inactive,
}

/// One recursive catalog row, either a child or a branch diagnostic.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "kind", rename_all = "camelCase")]
pub enum SubagentListEntry {
    #[serde(rename = "child")]
    Child {
        id: SessionId,
        activity: SubagentActivity,
        mode: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        has_children: bool,
    },
    #[serde(rename = "diagnostic")]
    Diagnostic {
        id: SessionId,
        reason: SubagentDiagnosticReason,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum SubagentDiagnosticReason {
    Corrupt,
    Unsupported,
    Unavailable,
}

/// Durable parent/child browsing address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SubagentAddress {
    pub parent_session_id: SessionId,
    pub child_session_id: SessionId,
    pub mode: SubagentAddressMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum SubagentAddressMode {
    OneShot,
    Continuable,
    Unknown,
}

/// One Agent inbox destination for a continuation message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum SubagentDelivery {
    Queue,
    Steer,
}

/// One human message addressed to a continuable subagent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SubagentPromptRequest {
    pub request_id: SubagentPromptRequestId,
    pub child_session_id: SessionId,
    pub delivery: SubagentDelivery,
    pub content: Vec<PromptContentPart>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_time_zone: Option<String>,
}

/// Inbox identity returned once continuation accepts one human message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SubagentPromptReceipt {
    pub message_id: MessageId,
}

/// Uniform acknowledgement that one interrupt request was admitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct SubagentInterruptReceipt {
    pub accepted: bool,
}
