//! Chat conversation data contracts.
//!
//! The TypeScript client imports these records from `ui-conversation` and then
//! narrows them into Chat renderer payloads. During the native migration the
//! upstream conversation crate is still independently owned, so this module is
//! the narrow documented facade used by this unit: durable data stays JSON at
//! the edges, while Chat semantics are strongly typed here.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub type NodeKey = String;
pub type MessageId = String;
pub type CommandId = String;
pub type CallId = String;

/// One model/host content block as carried by user, context, and tool records.
#[derive(Clone, Debug, PartialEq)]
pub enum ContentBlock {
    Text { text: String },
    Image { attachment: Value },
    File { attachment: Value },
    Other(Value),
}

impl Serialize for ContentBlock {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde_json::json;
        match self {
            Self::Text { text } => json!({ "type": "text", "text": text }),
            Self::Image { attachment } => json!({ "type": "image", "attachment": attachment }),
            Self::File { attachment } => json!({ "type": "file", "attachment": attachment }),
            Self::Other(value) => value.clone(),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ContentBlock {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        Ok(match value.get("type").and_then(Value::as_str) {
            Some("text") => Self::Text {
                text: value
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            },
            Some("image") => Self::Image {
                attachment: value.get("attachment").cloned().unwrap_or(Value::Null),
            },
            Some("file") => Self::File {
                attachment: value.get("attachment").cloned().unwrap_or(Value::Null),
            },
            _ => Self::Other(value),
        })
    }
}

impl ContentBlock {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text { text } => Some(text),
            _ => None,
        }
    }
}

/// Assistant content blocks sorted by what a UI target presents.
#[derive(Clone, Debug, PartialEq)]
pub enum AssistantBlock {
    Text {
        text: String,
    },
    Reasoning {
        text: String,
    },
    Image {
        attachment: Value,
    },
    ToolCall {
        call_id: String,
        name: String,
        args_raw: String,
    },
    Other {
        block: Value,
    },
}

impl Serialize for AssistantBlock {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde_json::json;
        match self {
            Self::Text { text } => json!({ "kind": "text", "text": text }),
            Self::Reasoning { text } => json!({ "kind": "reasoning", "text": text }),
            Self::Image { attachment } => json!({ "kind": "image", "attachment": attachment }),
            Self::ToolCall {
                call_id,
                name,
                args_raw,
            } => json!({
                "kind": "tool-call",
                "callId": call_id,
                "name": name,
                "argsRaw": args_raw,
            }),
            Self::Other { block } => json!({ "kind": "other", "block": block }),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for AssistantBlock {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        Ok(match value.get("kind").and_then(Value::as_str) {
            Some("text") => Self::Text {
                text: value
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            },
            Some("reasoning") => Self::Reasoning {
                text: value
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            },
            Some("image") => Self::Image {
                attachment: value.get("attachment").cloned().unwrap_or(Value::Null),
            },
            Some("tool-call") => Self::ToolCall {
                call_id: value
                    .get("callId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                name: value
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                args_raw: value
                    .get("argsRaw")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            },
            Some("other") => Self::Other {
                block: value.get("block").cloned().unwrap_or(Value::Null),
            },
            _ => Self::Other { block: value },
        })
    }
}

impl AssistantBlock {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }

    pub fn reasoning(text: impl Into<String>) -> Self {
        Self::Reasoning { text: text.into() }
    }
}

/// Test whether Assistant blocks contain a user-facing reply rather than only
/// reasoning or Tool-call protocol material.
pub fn has_assistant_reply_content(blocks: &[AssistantBlock]) -> bool {
    blocks.iter().any(|block| match block {
        AssistantBlock::Reasoning { .. } | AssistantBlock::ToolCall { .. } => false,
        AssistantBlock::Text { text } => !text.trim().is_empty(),
        _ => true,
    })
}

/// Request configuration recorded for one provider call.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AssistantRequestConfig {
    pub provider: String,
    pub model: String,
    pub purpose: Option<String>,
    pub thinking: Option<String>,
    pub reasoning_effort: Option<String>,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u64>,
    pub stop: Vec<String>,
}

/// Stable provider/model identity reported for one completed request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistantProviderMetadataView {
    pub provider: String,
    pub model: String,
}

/// Recorded boundaries used to derive assistant latency and throughput.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantTiming {
    pub step_start_time: Option<u64>,
    pub first_token_time: Option<u64>,
    pub completed_time: u64,
}

/// A finalized user message.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserMessageNode {
    pub message_id: Option<MessageId>,
    pub seq: u64,
    pub time: u64,
    pub content: Vec<ContentBlock>,
    pub source: Value,
    #[serde(default)]
    pub reference_labels: Option<Vec<String>>,
    #[serde(default)]
    pub skill_names: Option<Vec<String>>,
}

/// A finalized assistant message or an interruption-frozen streaming prefix.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantMessageNode {
    pub seq: u64,
    pub message_id: Option<MessageId>,
    pub time: u64,
    pub turn: u32,
    pub step: u32,
    pub blocks: Vec<AssistantBlock>,
    pub usage: Option<Value>,
    pub provider_metadata: Option<AssistantProviderMetadataView>,
    pub request_config: Option<AssistantRequestConfig>,
    pub timing: Option<AssistantTiming>,
    pub interrupted: bool,
}

/// A human message admitted from the next-step inbox while a turn was running.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SteeringMessageNode {
    pub message_id: MessageId,
    pub seq: u64,
    pub time: u64,
    pub content: Vec<ContentBlock>,
    pub source: Value,
    #[serde(default)]
    pub reference_labels: Option<Vec<String>>,
    #[serde(default)]
    pub skill_names: Option<Vec<String>>,
}

/// Producer role and display form projected from a context source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextProducerView {
    pub role: String,
    pub producer: String,
}

/// A context/system injection surfaced in the flow.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ContextMessageNode {
    pub seq: u64,
    pub time: u64,
    pub content: Vec<ContentBlock>,
    pub source: Value,
    pub producer: ContextProducerView,
    pub form: Option<String>,
}

/// Durable notice that a closed failed step is waiting for a model-request retry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelRetryNode {
    pub seq: u64,
    pub time: u64,
    pub turn: u32,
    pub step: u32,
    pub retry: u32,
    pub max_retries: u32,
    pub mode: String,
    pub delay_ms: u64,
    pub failure: ModelRetryFailure,
    pub retry_state: RetryState,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelRetryFailure {
    pub message: String,
    pub code: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RetryState {
    Scheduled,
    Started,
    Cancelled,
}

/// Durable terminal notice for a turn that ended with an error or interruption.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TurnErrorNode {
    pub seq: u64,
    pub time: u64,
    pub turn: u32,
    pub step: u32,
    pub message: String,
    pub code: Option<String>,
}

/// Durable notice for a turn ended by the per-request output-token cap.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TurnMaxTokensNode {
    pub seq: u64,
    pub time: u64,
    pub turn: u32,
    pub step: u32,
}

/// Argument facade shared by preparing, started, and settled calls.
///
/// `raw` is the cumulative argument text. When it is not yet closed JSON the
/// string-field prefix reader still exposes the longest complete prefix that
/// has arrived, matching the web client's lazy `PartialArguments` reads.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolArgs {
    #[serde(default)]
    pub raw: String,
    #[serde(default)]
    pub sealed: bool,
    #[serde(default)]
    pub value: Option<Value>,
}

impl ToolArgs {
    pub fn sealed(raw: impl Into<String>) -> Self {
        let raw = raw.into();
        let value = serde_json::from_str(&raw).ok();
        Self {
            raw,
            sealed: true,
            value,
        }
    }

    pub fn preparing(raw: impl Into<String>) -> Self {
        Self {
            raw: raw.into(),
            sealed: false,
            value: None,
        }
    }

    pub fn closed(&self) -> bool {
        self.sealed
    }

    fn object(&self) -> Option<&serde_json::Map<String, Value>> {
        self.value.as_ref().and_then(Value::as_object)
    }

    pub fn has(&self, key: &str) -> bool {
        self.object().is_some_and(|o| o.contains_key(key))
            || self.string_field_prefix(key, usize::MAX).is_some()
    }

    pub fn value(&self) -> Option<&Value> {
        self.value.as_ref()
    }

    pub fn field(&self, key: &str) -> Option<&Value> {
        self.object().and_then(|o| o.get(key))
    }

    pub fn complete(&self, key: &str) -> bool {
        self.field(key).is_some()
    }

    /// Read a bounded text prefix of a string field. Incomplete JSON is scanned
    /// conservatively; escape handling is applied only to complete sequences.
    pub fn text_prefix(&self, key: &str, limit: usize) -> Option<String> {
        if let Some(value) = self.field(key) {
            return value.as_str().map(|s| s.chars().take(limit).collect());
        }
        self.string_field_prefix(key, limit)
    }

    pub fn string_exceeds(&self, key: &str, limit: usize) -> bool {
        if let Some(text) = self.field(key).and_then(Value::as_str) {
            return text.chars().count() > limit;
        }
        self.string_field_prefix(key, limit + 1)
            .is_some_and(|prefix| prefix.chars().count() > limit)
    }

    fn string_field_prefix(&self, key: &str, limit: usize) -> Option<String> {
        let needle = format!("\"{key}\"");
        let start = self.raw.find(&needle)? + needle.len();
        let rest = self.raw.get(start..)?.trim_start();
        let rest = rest.strip_prefix(':')?.trim_start();
        let rest = rest.strip_prefix('"')?;
        let mut out = String::new();
        let mut chars = rest.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '"' {
                break;
            }
            if ch == '\\' {
                let Some(escaped) = chars.next() else { break };
                let decoded = match escaped {
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    'b' => '\u{8}',
                    'f' => '\u{c}',
                    '"' => '"',
                    '\\' => '\\',
                    '/' => '/',
                    'u' => {
                        let mut code = String::new();
                        for _ in 0..4 {
                            match chars.next() {
                                Some(hex) if hex.is_ascii_hexdigit() => code.push(hex),
                                _ => return Some(out),
                            }
                        }
                        let Ok(value) = u32::from_str_radix(&code, 16) else {
                            return Some(out);
                        };
                        char::from_u32(value).unwrap_or('\u{fffd}')
                    }
                    other => other,
                };
                out.push(decoded);
            } else {
                out.push(ch);
            }
            if out.chars().count() >= limit {
                break;
            }
        }
        if out.is_empty() && !rest.starts_with('"') {
            Some(String::new())
        } else {
            Some(out)
        }
    }
}

/// Identity and placement shared by tool preparation and dispatch.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallHead {
    pub call_id: CallId,
    pub parent_call_id: Option<CallId>,
    pub name: String,
    pub turn: u32,
    pub step: u32,
    pub time: u64,
    pub sub_calls: Vec<ToolCallBlock>,
    pub args: ToolArgs,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparingToolCall {
    #[serde(flatten)]
    pub head: ToolCallHead,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartedToolCall {
    #[serde(flatten)]
    pub head: ToolCallHead,
    pub args_raw: String,
}

/// A tool result paired (when in-window) with its call head.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolResultNode {
    pub seq: u64,
    pub time: u64,
    pub call_id: CallId,
    pub parent_call_id: Option<CallId>,
    pub name: String,
    pub args: ToolArgs,
    pub call: Option<ToolCallSummary>,
    pub call_time: Option<u64>,
    pub content: Vec<ContentBlock>,
    pub is_error: bool,
    pub error: Option<ToolError>,
    pub meta: Option<Value>,
    pub sub_calls: Vec<ToolCallBlock>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallSummary {
    pub name: String,
    pub args_raw: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolError {
    pub name: String,
    pub code: String,
    pub reason: Option<String>,
}

/// One preparing, dispatched, or settled call, recursively owning child calls.
/// The result variant is intentionally unboxed: it is the transcript-shaped
/// lifecycle value, and enum size is not externally visible or recursion-unbounded.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq)]
pub enum ToolCallBlock {
    Preparing(PreparingToolCall),
    Start(StartedToolCall),
    Result(ToolResultNode),
}

fn merge_object(value: Value, key: &str, tag: &str) -> Value {
    let mut object = value.as_object().cloned().unwrap_or_default();
    object.insert(key.to_owned(), Value::String(tag.to_owned()));
    Value::Object(object)
}

impl Serialize for ToolCallBlock {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let value = match self {
            Self::Preparing(call) => merge_object(
                serde_json::to_value(call).map_err(serde::ser::Error::custom)?,
                "phase",
                "preparing",
            ),
            Self::Start(call) => merge_object(
                serde_json::to_value(call).map_err(serde::ser::Error::custom)?,
                "phase",
                "start",
            ),
            Self::Result(result) => merge_object(
                serde_json::to_value(result).map_err(serde::ser::Error::custom)?,
                "kind",
                "tool-result",
            ),
        };
        value.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ToolCallBlock {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        if value.get("kind").and_then(Value::as_str) == Some("tool-result") {
            return serde_json::from_value(value)
                .map(Self::Result)
                .map_err(serde::de::Error::custom);
        }
        match value.get("phase").and_then(Value::as_str) {
            Some("preparing") => serde_json::from_value(value)
                .map(Self::Preparing)
                .map_err(serde::de::Error::custom),
            Some("start") => serde_json::from_value(value)
                .map(Self::Start)
                .map_err(serde::de::Error::custom),
            _ => Err(serde::de::Error::custom(
                "tool call block requires phase preparing/start or kind tool-result",
            )),
        }
    }
}

impl ToolCallBlock {
    pub fn name(&self) -> &str {
        match self {
            Self::Preparing(call) => &call.head.name,
            Self::Start(call) => &call.head.name,
            Self::Result(result) => &result.name,
        }
    }

    pub fn args(&self) -> &ToolArgs {
        match self {
            Self::Preparing(call) => &call.head.args,
            Self::Start(call) => &call.head.args,
            Self::Result(result) => &result.args,
        }
    }

    pub fn sub_calls(&self) -> &[ToolCallBlock] {
        match self {
            Self::Preparing(call) => &call.head.sub_calls,
            Self::Start(call) => &call.head.sub_calls,
            Self::Result(result) => &result.sub_calls,
        }
    }

    pub fn is_preparing(&self) -> bool {
        matches!(self, Self::Preparing(_))
    }
}

/// Test whether a Tool root has settled.
pub fn is_settled_tool(block: &ToolCallBlock) -> bool {
    matches!(block, ToolCallBlock::Result(_))
}

/// Test whether a Tool root is still running.
pub fn is_running_tool(block: &ToolCallBlock) -> bool {
    !is_settled_tool(block)
}

/// One slash-command lifecycle folded from command/run and command/done.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandNode {
    pub seq: u64,
    pub time: u64,
    pub command_id: CommandId,
    pub name: Option<String>,
    pub args: Option<String>,
    pub outcome: Option<CommandOutcome>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandOutcome {
    pub kind: CommandOutcomeKind,
    pub text: Option<String>,
    pub source_event_seq: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CommandOutcomeKind {
    Success,
    Error,
}

/// One landed compaction, marked at the checkpoint's own log position.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionSummaryNode {
    pub seq: u64,
    pub time: u64,
    pub summary_event_seq: Option<u64>,
    pub shadowed_item_count: Option<u64>,
    pub shadowed_token_count: Option<u64>,
}

/// Fallback for unclaimed append-surface events.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnknownSurfaceNode {
    pub seq: u64,
    pub time: u64,
    #[serde(rename = "type")]
    pub event_type: String,
    pub data: Value,
}

/// In-progress assistant output.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartialAssistant {
    pub turn: u32,
    pub step: u32,
    pub blocks: Vec<AssistantBlock>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TurnStatus {
    Open,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TurnEndReason {
    Completed,
    Aborted,
    Interrupted,
    Error,
    MaxTokens,
}

/// Turn facts needed by Chat presentation decisions.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnContext {
    pub turn: u32,
    pub status: TurnStatus,
    pub start_seq: Option<u64>,
    /// Unix epoch milliseconds carried by the `turn/start` event, when loaded.
    #[serde(default)]
    pub start_time_ms: Option<u64>,
    /// Unix epoch milliseconds carried by the `turn/end` event, when loaded.
    #[serde(default)]
    pub end_time_ms: Option<u64>,
    pub end_reason: Option<TurnEndReason>,
}

/// Location of a conversation node in the target-neutral timeline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ConversationLocation {
    Turn { turn: TurnContext },
    Step { turn: TurnContext, step: u32 },
    Detached,
}

impl ConversationLocation {
    pub fn coordinates(&self) -> (Option<u32>, Option<u32>) {
        match self {
            Self::Turn { turn } => (Some(turn.turn), None),
            Self::Step { turn, step } => (Some(turn.turn), Some(*step)),
            Self::Detached => (None, None),
        }
    }

    pub fn turn_context(&self) -> Option<&TurnContext> {
        match self {
            Self::Turn { turn } | Self::Step { turn, .. } => Some(turn),
            Self::Detached => None,
        }
    }
}

/// Group-tree positions from the outermost inward.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChatGroupTree {
    Exchange,
    Input,
    Turn,
    Process,
}

impl ChatGroupTree {
    const fn depth(self) -> u8 {
        match self {
            Self::Exchange => 0,
            Self::Input => 1,
            Self::Turn => 2,
            Self::Process => 3,
        }
    }
}

/// Whether a node stands at a group-tree position or outside it.
pub fn is_at_or_outside(group_tree: Option<ChatGroupTree>, position: ChatGroupTree) -> bool {
    group_tree.is_some_and(|tree| tree.depth() <= position.depth())
}

/// Final Assistant row payload shared by streaming and settled states.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantChatData {
    pub status: AssistantStatus,
    pub turn: u32,
    pub step: u32,
    pub blocks: Vec<AssistantBlock>,
    pub time: u64,
    pub usage: Option<Value>,
    pub final_node: Option<AssistantMessageNode>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AssistantStatus {
    Running,
    Settled,
    Interrupted,
}

/// Root Tool row payload; the root lifecycle owns all recursive subcalls.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolChatData {
    pub root: ToolCallBlock,
}

/// One manual command and its correlated compaction transaction.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ManualCompactionChatData {
    pub command: CommandNode,
    pub compaction: Option<CompactionSummaryNode>,
}

/// One durable retry chain rendered as a single row.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RetryChatData {
    pub attempts: Vec<ModelRetryNode>,
    pub current: ModelRetryNode,
}

/// One provider/model route that contributed a billed request attempt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnTokenUsageRoute {
    pub provider: String,
    pub model: String,
}

/// Exact provider-reported token accounting for every attempt in one completed Turn.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnTokenUsage {
    pub uncached_input_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub routes: Option<Vec<TurnTokenUsageRoute>>,
}

impl TurnTokenUsage {
    pub fn prompt_tokens(&self) -> u64 {
        self.uncached_input_tokens + self.cache_read_tokens.unwrap_or(0)
    }
}

/// Turn-local footer row that owns actions and optional feature contributions.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnTailChatData {
    pub turn: u32,
    pub seq: u64,
    pub time: u64,
    pub closing: Option<AssistantChatData>,
    pub branch_unavailable: bool,
    pub token_usage: Option<TurnTokenUsage>,
}

/// Turn-level process disclosure projected before the finalized answer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnProcessChatData {
    pub turn: u32,
    pub control_anchor_seq: u64,
    pub process_start_seq: u64,
    pub answer_anchor_seq: Option<u64>,
    pub answer_step: Option<u32>,
    pub inline_reasoning: bool,
    pub message_count: u32,
    pub tool_call_count: u32,
    pub subagent_count: u32,
    /// Terminal/open lifecycle mirrored from the owning Turn location when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_status: Option<TurnStatus>,
    /// Terminal end reason mirrored from the owning Turn location when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_reason: Option<TurnEndReason>,
    /// Real turn/start time in Unix epoch ms; absent when paging has not loaded it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_time_ms: Option<i64>,
    /// Real turn/end time in Unix epoch ms; absent while the Turn is open or unloaded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_time_ms: Option<i64>,
}

/// Merge-extensible renderer payload. Variants cover the shipped Chat business modules.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "kebab-case")]
pub enum ChatNodeData {
    User(UserMessageNode),
    Steering(SteeringMessageNode),
    AssistantStep(AssistantChatData),
    ToolCall(ToolChatData),
    Command(CommandNode),
    ManualCompaction(ManualCompactionChatData),
    Compaction(CompactionSummaryNode),
    Context(ContextMessageNode),
    ModelRetry(RetryChatData),
    TurnError(TurnErrorNode),
    TurnMaxTokens(TurnMaxTokensNode),
    TurnTail(TurnTailChatData),
    TurnProcess(TurnProcessChatData),
    SystemPrompt(ContextMessageNode),
    TurnTrigger(Value),
    InheritedHistory(Value),
    Unknown(UnknownSurfaceNode),
}

impl ChatNodeData {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::User(_) => "user",
            Self::Steering(_) => "steering",
            Self::AssistantStep(_) => "assistant-step",
            Self::ToolCall(_) => "tool-call",
            Self::Command(_) => "command",
            Self::ManualCompaction(_) => "manual-compaction",
            Self::Compaction(_) => "compaction",
            Self::Context(_) => "context",
            Self::ModelRetry(_) => "model-retry",
            Self::TurnError(_) => "turn-error",
            Self::TurnMaxTokens(_) => "turn-max-tokens",
            Self::TurnTail(_) => "turn-tail",
            Self::TurnProcess(_) => "turn-process",
            Self::SystemPrompt(_) => "system-prompt",
            Self::TurnTrigger(_) => "turn-trigger",
            Self::InheritedHistory(_) => "inherited-history",
            Self::Unknown(_) => "unknown",
        }
    }
}

/// Final Chat render unit produced by a Chat business Definition.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatNode {
    pub key: NodeKey,
    pub anchor_seq: u64,
    pub location: ConversationLocation,
    pub visibility: ChatVisibility,
    pub group_tree: Option<ChatGroupTree>,
    #[serde(flatten)]
    pub data: ChatNodeData,
}

impl ChatNode {
    pub fn kind(&self) -> &'static str {
        self.data.kind()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChatVisibility {
    Visible,
    Hidden,
}

/// Exclude system prompts, permission commands, and normal Team toggle receipts.
pub fn is_visible_chat_node(node: &ChatNode) -> bool {
    if let ChatNodeData::Command(command) = &node.data {
        if command.name.as_deref() == Some("permission") {
            return false;
        }
        if command.name.as_deref() == Some("team")
            && command.outcome.as_ref().map(|o| o.kind) != Some(CommandOutcomeKind::Error)
        {
            let selection = command.args.as_deref().unwrap_or("").trim();
            if selection == "on" || selection == "off" {
                return false;
            }
        }
    }
    node.visibility == ChatVisibility::Visible && node.kind() != "system-prompt"
}

/// Current process range and finalized answer boundary derived from one Turn.
pub type TurnProcessSpec = TurnProcessChatData;

pub fn same_turn_process_spec(left: &TurnProcessSpec, right: &TurnProcessSpec) -> bool {
    left == right
}

/// Recognize the shipped subagent delegation name and configured variants.
pub fn is_subagent_delegation_tool(name: &str) -> bool {
    name == "subagent" || name.starts_with("subagent_")
}

/// Keep live, stopped, and failed Turns open.
pub fn turn_process_always_open(node: Option<&ChatNode>) -> bool {
    let Some(turn) = node.and_then(|n| n.location.turn_context()) else {
        return false;
    };
    turn.status == TurnStatus::Open
        || matches!(
            turn.end_reason,
            Some(TurnEndReason::Aborted | TurnEndReason::Interrupted | TurnEndReason::Error)
        )
}

/// Process-group category ranked by distinct calls; `context` names an all-Context group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProcessActivity {
    Read,
    ReadImage,
    Search,
    Write,
    Edit,
    Commands,
    Code,
    WebSearch,
    WebFetch,
    Subagents,
    Plan,
    Questions,
    Tools,
    Context,
}

impl ProcessActivity {
    pub fn key(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::ReadImage => "readImage",
            Self::Search => "search",
            Self::Write => "write",
            Self::Edit => "edit",
            Self::Commands => "commands",
            Self::Code => "code",
            Self::WebSearch => "webSearch",
            Self::WebFetch => "webFetch",
            Self::Subagents => "subagents",
            Self::Plan => "plan",
            Self::Questions => "questions",
            Self::Tools => "tools",
            Self::Context => "context",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessActivityCount {
    pub kind: ProcessActivity,
    pub count: u32,
}

/// Category ranking and current live task detail.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[derive(Default)]
pub struct ProcessActivitySummary {
    pub counts: Vec<ProcessActivityCount>,
    pub running: Option<ProcessActivity>,
    pub running_detail: String,
    pub preparing: bool,
}

/// Presentation facts for one group between independent replies or input.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProcessGroupData {
    pub turn: u32,
    pub closed: bool,
    pub summary: ProcessActivitySummary,
}

/// Assistant timing readings used by session statistics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StepReading {
    pub ttft_ms: Option<u64>,
    pub decode_ms: Option<u64>,
    pub output_tokens: Option<u64>,
}

fn usage_output_tokens(usage: Option<&Value>) -> Option<u64> {
    usage?.get("outputTokens").and_then(Value::as_u64)
}

/// Read one assistant node's TTFT, decode wall time, and output tokens.
pub fn assistant_step_reading(node: &AssistantMessageNode) -> StepReading {
    let timing = node.timing;
    StepReading {
        ttft_ms: timing.and_then(|t| match (t.step_start_time, t.first_token_time) {
            (Some(start), Some(first)) => Some(first.saturating_sub(start)),
            _ => None,
        }),
        decode_ms: timing.and_then(|t| {
            t.first_token_time
                .map(|first| t.completed_time.saturating_sub(first))
        }),
        output_tokens: usage_output_tokens(node.usage.as_ref()),
    }
}

/// Aggregate exact assistant usage values. Unknown/missing optional buckets stay absent,
/// mirroring the token-meter rule that aggregate optional data exists only when every
/// billed attempt reports it.
pub fn aggregate_turn_token_usage(usages: &[Option<&Value>]) -> Option<TurnTokenUsage> {
    if usages.is_empty() || usages.iter().any(Option::is_none) {
        return None;
    }
    let values: Vec<&Value> = usages.iter().copied().flatten().collect();
    let number = |v: &Value, names: &[&str]| -> Option<u64> {
        names
            .iter()
            .find_map(|name| v.get(*name))
            .and_then(Value::as_u64)
    };
    let mut result = TurnTokenUsage::default();
    let mut cache_read = true;
    let mut cache_write = true;
    let mut reasoning = true;
    let mut routes = Vec::new();
    let mut all_routes = true;
    for usage in values {
        let input = number(usage, &["inputTokens", "uncachedInputTokens"]).unwrap_or(0);
        let cache_r = number(usage, &["cacheReadTokens"]);
        let cache_w = number(usage, &["cacheWriteTokens"]);
        let output = number(usage, &["outputTokens"]).unwrap_or(0);
        let reason = number(usage, &["reasoningTokens"]);
        result.uncached_input_tokens += input;
        result.output_tokens += output;
        result.cache_read_tokens =
            cache_read.then_some(result.cache_read_tokens.unwrap_or(0) + cache_r.unwrap_or(0));
        result.cache_write_tokens =
            cache_write.then_some(result.cache_write_tokens.unwrap_or(0) + cache_w.unwrap_or(0));
        result.reasoning_tokens =
            reasoning.then_some(result.reasoning_tokens.unwrap_or(0) + reason.unwrap_or(0));
        cache_read &= cache_r.is_some();
        cache_write &= cache_w.is_some();
        reasoning &= reason.is_some();
        if let (Some(provider), Some(model)) = (
            usage.get("provider").and_then(Value::as_str),
            usage.get("model").and_then(Value::as_str),
        ) {
            routes.push(TurnTokenUsageRoute {
                provider: provider.to_owned(),
                model: model.to_owned(),
            });
        } else {
            all_routes = false;
        }
        result.total_tokens +=
            number(usage, &["totalTokens"]).unwrap_or(input + cache_r.unwrap_or(0) + output);
    }
    if !cache_read {
        result.cache_read_tokens = None;
    }
    if !cache_write {
        result.cache_write_tokens = None;
    }
    if !reasoning {
        result.reasoning_tokens = None;
    }
    result.routes = all_routes.then_some(routes);
    Some(result)
}

/// Keyed node collection used by projection tests and host adapters.
pub type ChatNodeMap = BTreeMap<NodeKey, ChatNode>;

#[cfg(test)]
mod serde_tests {
    use super::*;

    #[test]
    fn content_blocks_round_trip_type_tags_and_unknown_payloads() {
        let text: ContentBlock = serde_json::from_str(r#"{"type":"text","text":"hello"}"#).unwrap();
        assert_eq!(text.as_text(), Some("hello"));
        let unknown: ContentBlock =
            serde_json::from_str(r#"{"type":"future","payload":1}"#).unwrap();
        assert_eq!(
            serde_json::to_value(&unknown).unwrap(),
            serde_json::json!({"type":"future","payload":1})
        );
    }

    #[test]
    fn assistant_blocks_round_trip_kind_tags_and_unknown_payloads() {
        let call: AssistantBlock = serde_json::from_str(
            r#"{"kind":"tool-call","callId":"c1","name":"read","argsRaw":"{}"}"#,
        )
        .unwrap();
        assert!(matches!(call, AssistantBlock::ToolCall { .. }));
        let unknown: AssistantBlock =
            serde_json::from_str(r#"{"kind":"future","payload":1}"#).unwrap();
        assert_eq!(
            serde_json::to_value(&unknown).unwrap(),
            serde_json::json!({"kind":"other","block":{"kind":"future","payload":1}})
        );
    }
}

#[cfg(test)]
mod tool_serde_tests {
    use super::*;

    #[test]
    fn tool_result_uses_kind_and_running_calls_use_phase() {
        let result = ToolResultNode {
            seq: 1,
            time: 2,
            call_id: "c".into(),
            parent_call_id: None,
            name: "read".into(),
            args: ToolArgs::default(),
            call: None,
            call_time: None,
            content: vec![],
            is_error: false,
            error: None,
            meta: None,
            sub_calls: vec![],
        };
        let encoded = serde_json::to_value(ToolCallBlock::Result(result.clone())).unwrap();
        assert_eq!(
            encoded.get("kind").and_then(Value::as_str),
            Some("tool-result")
        );
        let decoded: ToolCallBlock = serde_json::from_value(encoded).unwrap();
        assert_eq!(decoded, ToolCallBlock::Result(result));
    }
}
