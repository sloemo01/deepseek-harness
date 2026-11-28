//! Target-owned Trajectory conversation contract (`trajectory-contract.ts`).
//!
//! The conversation assembler is owned by another migration lane. These types
//! therefore form the narrow, documented boundary used by Trajectory-owned
//! definitions: pass-through location and node values remain lossless JSON,
//! while request-header and compaction facts consumed by Trajectory itself are
//! fully typed.

use std::collections::HashMap;

use dsh_prelude::serde::Deserialize;
use dsh_prelude::serde::Serialize;
use dsh_prelude::serde_json::{Value as JsonValue, json};

use crate::units::u132a::facade::{ConversationNode, RunningToolCall, SystemPromptNode};

/// Engine-owned placement of one matched event. Trajectory never interprets
/// the nested turn/step location objects; preserving the exact JSON value is
/// the lossless cross-lane representation.
pub type ConversationLocationValue = JsonValue;

/// Location used by `trajectoryNode` before the engine resolves its start.
pub fn unresolved_location() -> ConversationLocationValue {
    json!({ "kind": "unresolved" })
}

/// Complete model-visible request state in force for one generation.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct ConversationPromptSnapshot {
    /// Provider/model and sampling configuration from the effective header.
    pub config: JsonValue,
    /// Rendered system prompt text; empty records no effective prompt.
    pub system: String,
    /// Complete tool catalog sent with the request.
    pub tools: Vec<JsonValue>,
}

/// Effective prompt or introduced system node, anchored at its origin event.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct PositionedSystemPromptNode {
    pub seq: u64,
    /// Unix epoch milliseconds.
    pub time: f64,
    pub turn: u32,
    pub step: u32,
    /// Rendered prompt text; empty records removal.
    pub text: String,
    /// Whether this is an in-history update rather than the initial prompt.
    pub update: bool,
}

/// System/tool change introduced while preparing one request.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct RequestPromptChange {
    pub seq: u64,
    /// Unix epoch milliseconds.
    pub time: f64,
    pub kind: RequestPromptChangeKind,
    /// State immediately before this change; absent for the initial header.
    pub previous: Option<ConversationPromptSnapshot>,
}

/// Prompt-change discriminator, with the exact wire spellings.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum RequestPromptChangeKind {
    #[serde(rename = "initial")]
    Initial,
    #[serde(rename = "system")]
    System,
    #[serde(rename = "tools")]
    Tools,
    #[serde(rename = "system-and-tools")]
    SystemAndTools,
}

/// Canonical prompt snapshot and optional model-visible change.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct RequestPromptInspection {
    pub prompt: ConversationPromptSnapshot,
    pub change: Option<RequestPromptChange>,
}

/// Request-header facts retained by the Trajectory target.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct TrajectoryRequestHeaderState {
    pub seq: u64,
    /// Unix epoch milliseconds.
    pub time: f64,
    pub prompt: ConversationPromptSnapshot,
    pub change: Option<RequestPromptChange>,
    pub location: ConversationLocationValue,
}

/// In-flight assistant output with the loaded step/first-token timestamps.
#[derive(Clone, PartialEq, Debug)]
pub struct TrajectoryPartialAssistant {
    pub turn: u32,
    pub step: u32,
    /// Streamed content blocks in the conversation owner's wire vocabulary.
    pub blocks: Vec<JsonValue>,
    pub step_start_time: Option<f64>,
    pub first_token_time: Option<f64>,
}

/// Lifecycle fields of a compaction provider request.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum RequestStatus {
    #[serde(rename = "running")]
    Running,
    #[serde(rename = "complete")]
    Complete,
    #[serde(rename = "error")]
    Error,
}

/// One compaction request assembled from durable lifecycle events.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct CompactionRequestView {
    pub start_seq: u64,
    /// Owning turn, or `None` when manual compaction ran between turns.
    pub turn: Option<u32>,
    /// Direct compaction requests do not consume an agent-loop step.
    pub step: u32,
    /// Unix epoch milliseconds.
    pub started_at: f64,
    /// Unix epoch milliseconds, or `None` while running.
    pub completed_at: Option<f64>,
    pub status: RequestStatus,
    pub error: Option<String>,
    pub result_seq: Option<u64>,
    /// Safe compaction summary projection, as wire content blocks.
    pub summary: Option<Vec<JsonValue>>,
    /// Complete compaction output before the safe projection.
    pub raw_output: Option<Vec<JsonValue>>,
    pub provider_metadata: Option<JsonValue>,
    pub request_config: Option<JsonValue>,
    pub usage: Option<JsonValue>,
    /// Compaction replacement message sequence, when committed.
    pub replacement_seq: Option<u64>,
}

/// One independently assembled contribution to the Trajectory ledger.
#[derive(Clone, PartialEq, Debug)]
pub enum TrajectoryContribution {
    SystemPrompt {
        prompt: PositionedSystemPromptNode,
    },
    /// A conversation node in the owning assembler's wire vocabulary.
    Node {
        node: JsonValue,
    },
    Assistant {
        node: Option<JsonValue>,
        partial: Option<TrajectoryPartialAssistant>,
        request: Option<JsonValue>,
    },
    Tool {
        root: JsonValue,
    },
    RequestHeader {
        header: TrajectoryRequestHeaderState,
    },
    Compaction {
        request: CompactionRequestView,
    },
    SessionEnd {
        seq: u64,
        time: f64,
    },
    TurnEnd {
        turn: u32,
        time: f64,
        error: Option<String>,
        error_code: Option<String>,
    },
}

/// Target envelope consumed by the Trajectory snapshot builder.
#[derive(Clone, PartialEq, Debug)]
pub struct TrajectoryConversationViewNode {
    pub key: String,
    pub kind: String,
    pub id: String,
    pub target: String,
    pub anchor_seq: u64,
    pub location: ConversationLocationValue,
    pub data: TrajectoryContribution,
}

/// Stage-oriented Trajectory data assembled from registered business contexts.
pub struct TrajectorySnapshot {
    /// Complete loaded prompt text whose request header is outside the window.
    pub system_prompts: Vec<SystemPromptNode>,
    pub event_nodes: Vec<ConversationNode>,
    /// Event locations by seq, in the assembler's wire vocabulary.
    pub event_locations: HashMap<u64, ConversationLocationValue>,
    pub requests: Vec<JsonValue>,
    /// Call-time tool schemas by call id.
    pub call_schemas: HashMap<String, JsonValue>,
    pub partial: Option<TrajectoryPartialAssistant>,
    pub running_calls: Vec<RunningToolCall>,
}

/// Empty immutable snapshot used before a conversation target publishes.
pub fn empty_trajectory_snapshot() -> TrajectorySnapshot {
    TrajectorySnapshot {
        system_prompts: Vec::new(),
        event_nodes: Vec::new(),
        event_locations: HashMap::new(),
        requests: Vec::new(),
        call_schemas: HashMap::new(),
        partial: None,
        running_calls: Vec::new(),
    }
}
