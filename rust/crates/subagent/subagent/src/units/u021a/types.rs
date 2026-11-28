//! Shared subagent identity, descriptor, request, result, and lifecycle types.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub type SessionId = String;
pub type AgentId = String;
pub type SubagentId = String;
pub type MessageId = String;
pub type CommandId = String;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SubagentDescriptor {
    pub id: SubagentId,
    pub name: String,
    pub parent_agent: AgentId,
    pub parent_session: SessionId,
    pub child_session: SessionId,
    pub depth: u32,
    pub goal: String,
    pub preset: Option<String>,
    pub created_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChildAgentRequest {
    pub name: Option<String>,
    pub goal: String,
    pub preset: Option<String>,
    pub structured_output: Option<Value>,
    pub activation: Option<Value>,
    pub archive: bool,
    pub metadata: Value,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "kebab-case")]
pub enum SubagentLifecycle {
    Starting,
    Running,
    Paused,
    Completed,
    Failed,
    Cancelled,
    Archived,
}

impl SubagentLifecycle {
    pub fn active(self) -> bool {
        matches!(self, Self::Starting | Self::Running | Self::Paused)
    }
    pub fn terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SubagentState {
    pub descriptor: SubagentDescriptor,
    pub lifecycle: SubagentLifecycle,
    pub updated_at: i64,
    pub result: Option<Value>,
    pub error: Option<SubagentFailure>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SubagentFailure {
    pub code: String,
    pub message: String,
    pub retryable: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AssistantOutputBlock {
    pub kind: String,
    pub text: Option<String>,
    pub name: Option<String>,
    pub arguments: Option<String>,
    pub data: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StructuredOutputResult {
    pub valid: bool,
    pub value: Option<Value>,
    pub errors: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChildSummary {
    pub id: SubagentId,
    pub name: String,
    pub depth: u32,
    pub lifecycle: SubagentLifecycle,
    pub child_session: SessionId,
}
