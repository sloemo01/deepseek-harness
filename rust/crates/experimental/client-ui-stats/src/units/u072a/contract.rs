//! Published statistics model and narrow cross-lane conversation/session facades.
//!
//! The TypeScript package imports `ImageAttachmentRef`, conversation locations,
//! and session-event envelopes from other packages. Those crates are owned by
//! parallel migration lanes, so this module deliberately carries small wire
//! facades with the same field names and JSON representation. Integration can
//! replace the facades without changing the statistics semantics.

use indexmap::IndexMap;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

/// Original dimensions before any prompt-side resize.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ImageOriginalDimensions {
    pub width: f64,
    pub height: f64,
}

/// Durable image reference attached to a prompt.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageAttachmentRef {
    pub attachment_id: String,
    pub media_type: String,
    pub bytes: f64,
    pub width: f64,
    pub height: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_dimensions: Option<ImageOriginalDimensions>,
}

/// Turn location summary nested inside a conversation location.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationTurnRef {
    pub turn: f64,
}

/// Step location summary nested inside a conversation location.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationStepRef {
    pub step: f64,
}

/// Narrow conversation-location wire facade used by the statistics definitions.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ConversationLocation {
    Unresolved,
    Turn {
        turn: ConversationTurnRef,
    },
    Step {
        turn: ConversationTurnRef,
        step: ConversationStepRef,
    },
}

impl Default for ConversationLocation {
    fn default() -> Self {
        Self::Unresolved
    }
}

/// Generic session-event envelope. `data` remains JSON because the durable
/// session event map is owned by another migration lane; every reader in this
/// unit only accesses the exact fields of the event kinds it handles.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionEventLike {
    #[serde(rename = "type")]
    pub event_type: String,
    pub seq: f64,
    pub time: f64,
    #[serde(default)]
    pub data: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_op: Option<String>,
}

impl SessionEventLike {
    pub fn new(event_type: impl Into<String>, seq: f64, time: f64, data: Value) -> Self {
        Self {
            event_type: event_type.into(),
            seq,
            time,
            data,
            surface_op: None,
        }
    }

    pub fn event_type(&self) -> &str {
        &self.event_type
    }
}

/// Outcome of one older-history request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LoadOlderResult {
    Grew,
    Exhausted,
    Retry,
}

/// Token usage counts one assistant message reported.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsUsage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read_tokens: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_tokens: Option<f64>,
}

/// One recorded tool call of a step, including its result size and preview.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsCall {
    pub call_id: String,
    pub seq: f64,
    pub name: Option<String>,
    pub hint: Option<String>,
    pub chars: Option<f64>,
    pub lines: Option<f64>,
    pub error: bool,
    pub added: Option<f64>,
    pub removed: Option<f64>,
    pub before: Option<String>,
    pub after: Option<String>,
    pub args: Option<String>,
    /// Code-Mode dispatch recorded inside a `run_code` call.
    pub inner: bool,
    /// Result text kept for the accordion panel.
    pub text: Option<String>,
    pub truncated: bool,
    /// Measured tool duration, or null while the result is missing.
    pub ms: Option<f64>,
    /// Wall-clock start of the call, for the non-overlapping tool-span union.
    pub started_at: Option<f64>,
    /// Wall-clock end of the call, present only after its result settled.
    pub ended_at: Option<f64>,
}

impl Default for StatsCall {
    fn default() -> Self {
        Self {
            call_id: String::new(),
            seq: 0.0,
            name: None,
            hint: None,
            chars: None,
            lines: None,
            error: false,
            added: None,
            removed: None,
            before: None,
            after: None,
            args: None,
            inner: false,
            text: None,
            truncated: false,
            ms: None,
            started_at: None,
            ended_at: None,
        }
    }
}

/// Tool call tally shown as one pill.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StatsToolCount {
    pub name: String,
    pub count: f64,
}

/// Per-step state folded from the event stream.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsStepState {
    pub turn: f64,
    pub step: f64,
    pub start_seq: Option<f64>,
    pub start_time: Option<f64>,
    pub end_time: Option<f64>,
    pub ended: bool,
    pub first_token_time: Option<f64>,
    pub message_time: Option<f64>,
    pub usage: Option<StatsUsage>,
    pub interrupted: bool,
    pub tool_pairs: f64,
    pub tool_ms: f64,
    pub tool_open: f64,
    pub tool_missing: f64,
    pub pending: Option<IndexMap<String, f64>>,
    pub tools: Option<IndexMap<String, f64>>,
    pub calls: Option<IndexMap<String, StatsCall>>,
    pub starts: Option<IndexMap<String, f64>>,
    pub retries: f64,
    pub tool_errors: f64,
    /// Turn-level marker kind; step states leave this null.
    pub mark: Option<String>,
    pub prompt: Option<String>,
    /// Durable image references the prompt attached, in message order.
    pub images: Vec<ImageAttachmentRef>,
    pub closed: bool,
    pub close_kind: Option<String>,
    /// Producer source kind of the trigger prompt Context.
    pub trigger: Option<String>,
    /// Sender agent name parsed from a team/agent message, or null.
    pub trigger_sender: Option<String>,
    /// Trimmed one-message answer text, for the Did column preview.
    pub answer: Option<String>,
    /// Full answer body kept for expansion, bounded by the fold budget.
    pub answer_body: Option<String>,
    /// Whether the stored answer body lost trailing characters.
    pub answer_truncated: bool,
}

/// Measured metrics of one step.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsStepMetrics {
    pub turn: f64,
    pub step: f64,
    pub start_time: Option<f64>,
    pub end_time: Option<f64>,
    pub context: Option<f64>,
    pub ttft: Option<f64>,
    pub model: Option<f64>,
    pub decode: Option<f64>,
    pub tps: Option<f64>,
    pub output: Option<f64>,
    pub tool: Option<f64>,
    /// Union of the paired calls' wall intervals; tool calls may run in parallel.
    pub tool_wall: Option<f64>,
    pub tools: Vec<StatsToolCount>,
    pub calls: Vec<StatsCall>,
    pub tool_output: Option<f64>,
    pub retries: f64,
    pub tool_errors: f64,
    /// Trimmed one-line answer preview of the settled assistant message, or null.
    pub answer: Option<String>,
    /// Full answer body kept for expansion, or null.
    pub answer_body: Option<String>,
    /// Whether the stored answer body lost trailing characters.
    pub answer_truncated: bool,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
    pub cache_hit: Option<f64>,
    pub wall: Option<f64>,
    pub tool_pending: f64,
    pub running: bool,
    pub interrupted: bool,
    pub aborted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttft_pending: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<ImageAttachmentRef>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close_kind: Option<String>,
}

impl Default for StatsStepMetrics {
    fn default() -> Self {
        Self {
            turn: 0.0,
            step: 0.0,
            start_time: None,
            end_time: None,
            context: None,
            ttft: None,
            model: None,
            decode: None,
            tps: None,
            output: None,
            tool: None,
            tool_wall: None,
            tools: Vec::new(),
            calls: Vec::new(),
            tool_output: Some(0.0),
            retries: 0.0,
            tool_errors: 0.0,
            answer: None,
            answer_body: None,
            answer_truncated: false,
            cache_read: None,
            cache_write: None,
            cache_hit: None,
            wall: None,
            tool_pending: 0.0,
            running: false,
            interrupted: false,
            aborted: false,
            ttft_pending: None,
            mark: None,
            prompt: None,
            images: None,
            closed: None,
            close_kind: None,
        }
    }
}

/// Aggregate of one turn.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsTurnMetrics {
    pub turn: f64,
    pub steps: Vec<StatsStepMetrics>,
    pub start_time: Option<f64>,
    pub context: Option<f64>,
    pub ttft: Option<f64>,
    pub ttft_pending: f64,
    pub model: Option<f64>,
    pub model_pending: f64,
    pub decode: Option<f64>,
    pub tps: Option<f64>,
    pub output: Option<f64>,
    pub tool: Option<f64>,
    /// Union of the turn's step tool spans; steps never overlap.
    pub tool_wall: Option<f64>,
    pub tool_pending: f64,
    pub tools: Vec<StatsToolCount>,
    /// Token-weighted cache-read share across the steps that reported usage.
    pub cache_hit: Option<f64>,
    /// Cache-read tokens summed across the steps that reported usage.
    pub cache_read: Option<f64>,
    /// Cache-write tokens summed across the steps that reported usage.
    pub cache_write: Option<f64>,
    /// Prompt tokens summed across the steps that reported usage.
    pub cache_context: Option<f64>,
    pub retries: f64,
    pub tool_errors: f64,
    pub tool_output: f64,
    pub last_step_wall: Option<f64>,
    pub running: bool,
    pub interrupted: bool,
    pub aborted: bool,
    pub wall: Option<f64>,
    /// Compaction transactions recorded in this turn, in start order.
    pub compactions: Vec<StatsCompactionMetrics>,
    /// Non-step event rows recorded in this turn, in event order.
    pub events: Vec<StatsEventMetrics>,
    pub prompt: Option<String>,
    /// Durable image references the prompt attached, in message order.
    pub prompt_images: Vec<ImageAttachmentRef>,
    /// Producer source kind that opened the turn.
    pub prompt_source: Option<String>,
    /// Sender agent name of an automated trigger, or null.
    pub prompt_sender: Option<String>,
    /// Last answer preview measured in the turn.
    pub answer: Option<String>,
}

/// Non-step event kinds the Statistics table can explain.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StatsEventKind {
    #[serde(rename = "request-header")]
    RequestHeader,
    #[serde(rename = "system-prompt")]
    SystemPrompt,
    #[serde(rename = "tool-set")]
    ToolSet,
    #[serde(rename = "context-prune")]
    ContextPrune,
    #[serde(rename = "request-context")]
    RequestContext,
    #[serde(rename = "model-retry")]
    ModelRetry,
    #[serde(rename = "model-attempt")]
    ModelAttempt,
    #[serde(rename = "context-refresh")]
    ContextRefresh,
    #[serde(rename = "approval")]
    Approval,
}

/// One synthetic event row: request admission, prompt/tool changes, or a model-free prune.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsEventMetrics {
    pub kind: StatsEventKind,
    pub turn: Option<f64>,
    pub step: Option<f64>,
    pub time: f64,
    pub reason: Option<String>,
    pub series: bool,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub tool_count: Option<f64>,
    pub surface_op: Option<String>,
    pub chars: Option<f64>,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub shadowed_tokens: Option<f64>,
    pub status: Option<String>,
    pub retry: Option<f64>,
    pub delay_ms: Option<f64>,
    pub error: Option<String>,
    pub label: Option<String>,
}

impl StatsEventMetrics {
    pub fn base(kind: StatsEventKind, turn: Option<f64>, step: Option<f64>, time: f64) -> Self {
        Self {
            kind,
            turn,
            step,
            time,
            reason: None,
            series: false,
            provider: None,
            model: None,
            tool_count: None,
            surface_op: None,
            chars: None,
            added: Vec::new(),
            removed: Vec::new(),
            shadowed_tokens: None,
            status: None,
            retry: None,
            delay_ms: None,
            error: None,
            label: None,
        }
    }
}

/// One completed or running compaction transaction with its model-call facts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsCompactionMetrics {
    pub compaction_id: String,
    pub turn: Option<f64>,
    pub start_time: f64,
    pub end_time: Option<f64>,
    pub wall: Option<f64>,
    pub running: bool,
    pub context: Option<f64>,
    pub output: Option<f64>,
    pub cache_hit: Option<f64>,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub shadowed_tokens: Option<f64>,
    pub summary_chars: Option<f64>,
    pub error: Option<String>,
}

/// Per-turn compaction rows shown between the step rows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsCompactionState {
    pub compaction_id: String,
    pub turn: Option<f64>,
    pub start_seq: f64,
    pub start_time: f64,
    pub summary_seq: Option<f64>,
    pub end_seq: Option<f64>,
    pub end_time: Option<f64>,
    pub error: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub usage: Option<StatsUsage>,
    pub shadowed_tokens: Option<f64>,
    pub summary_chars: Option<f64>,
    pub checkpoint_seq: Option<f64>,
}

/// One published node: a step's metrics or a turn-level marker.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum StatsContribution {
    Step {
        metrics: StatsStepMetrics,
    },
    /// Inner tool calls one Code-Mode root call dispatched; merged into its step.
    Inner {
        turn: f64,
        step: f64,
        calls: Vec<StatsCall>,
    },
    Prompt {
        turn: f64,
        prompt: Option<String>,
        images: Vec<ImageAttachmentRef>,
        source: String,
        sender: Option<String>,
    },
    Compaction {
        metrics: StatsCompactionMetrics,
    },
    Event {
        metrics: StatsEventMetrics,
    },
    End {
        turn: f64,
        close_kind: Option<String>,
        end_time: Option<f64>,
    },
}

/// View node carried from the Definitions into the target builder.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsViewNode {
    pub key: String,
    pub kind: String,
    pub id: String,
    pub target: String,
    pub anchor_seq: f64,
    pub location: ConversationLocation,
    pub data: StatsContribution,
}

/// Snapshot published to the view component.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsSnapshot {
    pub turns: Vec<StatsTurnMetrics>,
    pub step_count: f64,
}
