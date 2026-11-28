//! Remote namespaces the Session cluster calls.
//!
//! These are narrow behavioral seams, not reimplementation of Typert dispatch.
//! The generated Remote owner adapts its physical client to these traits.

use crate::units::u003::remote::CancelToken;
use crate::units::u003::wire::{
    MessageId, PromptContentPart, PromptMode, RemoteResult, SessionId, SessionRequestId,
};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;

/// Base64-encoded browser image input accompanying a command invocation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EncodedImageAttachment {
    pub media_type: String,
    pub data: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// One browser-submitted command attachment: encoded image input or a staged file receipt.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum CommandSubmitAttachment {
    Image {
        #[serde(rename = "mediaType")]
        media_type: String,
        data: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    File {
        #[serde(rename = "receiptId")]
        receipt_id: String,
    },
}

/// One human message addressed to a continuable subagent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentPromptRequest {
    pub request_id: SessionRequestId,
    pub child_session_id: SessionId,
    pub delivery: PromptMode,
    #[serde(default)]
    pub content: Vec<PromptContentPart>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_time_zone: Option<String>,
}

/// Inbox identity returned once the continuation accepts one human message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentPromptReceipt {
    pub message_id: MessageId,
}

/// Uniform acknowledgement that one interrupt request was admitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentInterruptReceipt {
    pub accepted: bool,
}

/// Generated client stream constructor owned by the API Gateway migration.
pub trait ClientRemoteStream: Send + Sync {}

/// Narrow Commands namespace consumed by a Client Session.
#[async_trait]
pub trait SessionCommandsRemote: Send + Sync {
    async fn execute(
        &self,
        agent_id: SessionId,
        line: String,
        attachments: Vec<CommandSubmitAttachment>,
        signal: Option<CancelToken>,
    ) -> RemoteResult<Option<Value>>;
}

/// Narrow subagent namespace consumed by a Client Session and its manager.
#[async_trait]
pub trait SessionSubagentsRemote: Send + Sync {
    async fn prompt(
        &self,
        request: SubagentPromptRequest,
        signal: Option<CancelToken>,
    ) -> RemoteResult<SubagentPromptReceipt>;

    async fn interrupt_by_user(
        &self,
        child_session_id: SessionId,
    ) -> RemoteResult<SubagentInterruptReceipt>;
}

/// Complete remote dependency bundle consumed by the Client Session object layer.
#[derive(Clone)]
pub struct SessionRemotes {
    pub stream: Arc<dyn ClientRemoteStream>,
    pub commands: Arc<dyn SessionCommandsRemote>,
    pub session: Arc<dyn crate::units::u003::remote::SessionNamespace>,
    pub subagents: Arc<dyn SessionSubagentsRemote>,
}
