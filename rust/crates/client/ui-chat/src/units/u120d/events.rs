//! Target-neutral conversation event vocabulary shared by the Chat node state machines.
//!
//! These are narrow native facades over the Session, LLM, and ui-conversation
//! contracts read by the TypeScript definitions. Durable fields keep their wire
//! names and numeric domain (`number`, including fractional synthetic anchors).

use std::collections::BTreeMap;

use dsh_prelude::serde::{Deserialize, Deserializer, Serialize, Serializer};
use dsh_prelude::serde_json::{Map, Value, json};

/// Relative positions in one durable event's seq neighborhood.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChatSyntheticSeqOffsets {
    pub interrupted_assistant: f64,
    pub interrupted_followup: f64,
    pub process_control: f64,
    pub max_tokens_notice: f64,
    pub finalized_followup: f64,
}

pub const CHAT_SYNTHETIC_SEQ_OFFSETS: ChatSyntheticSeqOffsets = ChatSyntheticSeqOffsets {
    interrupted_assistant: -0.9,
    interrupted_followup: -0.8,
    process_control: -0.1,
    max_tokens_notice: 0.05,
    finalized_followup: 0.1,
};

/// Convert a wire id with TypeScript `String(value)` semantics for the JSON values
/// that can cross this boundary.
pub fn json_id(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => "null".to_owned(),
        other => other.to_string(),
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
        S: Serializer,
    {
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
        D: Deserializer<'de>,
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

fn wire_text(block: &Value, keys: &[&str]) -> String {
    keys.iter()
        .find_map(|key| block.get(*key).and_then(Value::as_str))
        .unwrap_or_default()
        .to_owned()
}

/// Classify one finalized Assistant content block exactly as
/// `conversation-nodes/event-projection.ts` does.
pub fn to_assistant_block(block: &Value) -> AssistantBlock {
    match block.get("type").and_then(Value::as_str) {
        Some("text") => AssistantBlock::Text {
            text: wire_text(block, &["text"]),
        },
        Some("reasoning") => AssistantBlock::Reasoning {
            text: wire_text(block, &["text"]),
        },
        Some("image") => AssistantBlock::Image {
            attachment: block.get("attachment").cloned().unwrap_or(Value::Null),
        },
        Some("tool-call") => AssistantBlock::ToolCall {
            call_id: block.get("id").map(json_id).unwrap_or_default(),
            name: wire_text(block, &["name"]),
            args_raw: block
                .get("arguments")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        },
        _ => AssistantBlock::Other {
            block: block.clone(),
        },
    }
}

/// Classify finalized Assistant content in source order.
pub fn to_assistant_blocks(content: &[Value]) -> Vec<AssistantBlock> {
    content.iter().map(to_assistant_block).collect()
}

/// Create the initial block for one streamed Assistant block kind.
pub fn empty_assistant_block(block_type: &str) -> AssistantBlock {
    match block_type {
        "text" => AssistantBlock::Text {
            text: String::new(),
        },
        "reasoning" => AssistantBlock::Reasoning {
            text: String::new(),
        },
        "tool-call" => AssistantBlock::ToolCall {
            call_id: String::new(),
            name: String::new(),
            args_raw: String::new(),
        },
        _ => AssistantBlock::Other { block: Value::Null },
    }
}

/// Narrow facade over `dsh-llm` stream chunks. Unknown future chunks remain
/// whole so merge-extensible input is never reinterpreted.
#[derive(Clone, Debug, PartialEq)]
pub enum StreamChunk {
    BlockStart {
        index: usize,
        block_type: String,
    },
    TextDelta {
        index: usize,
        text: String,
    },
    ReasoningDelta {
        index: usize,
        text: String,
    },
    ToolCallDelta {
        index: usize,
        id: Value,
        name: Option<String>,
        arguments_delta: String,
    },
    BlockEnd {
        index: usize,
        block: Value,
    },
    Usage {
        usage: Value,
    },
    Finish {
        raw: Value,
    },
    Other {
        raw: Value,
    },
}

impl StreamChunk {
    pub fn from_wire(value: Value) -> Self {
        let chunk_type = value
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let index = value
            .get("index")
            .and_then(Value::as_u64)
            .unwrap_or_default() as usize;
        match chunk_type {
            "block-start" => Self::BlockStart {
                index,
                block_type: value
                    .get("blockType")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            },
            "text-delta" => Self::TextDelta {
                index,
                text: value
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            },
            "reasoning-delta" => Self::ReasoningDelta {
                index,
                text: value
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            },
            "tool-call-delta" => Self::ToolCallDelta {
                index,
                id: value.get("id").cloned().unwrap_or(Value::Null),
                name: value.get("name").and_then(Value::as_str).map(str::to_owned),
                arguments_delta: value
                    .get("argumentsDelta")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            },
            "block-end" => Self::BlockEnd {
                index,
                block: value.get("block").cloned().unwrap_or(Value::Null),
            },
            "usage" => Self::Usage {
                usage: value.get("usage").cloned().unwrap_or(Value::Null),
            },
            "finish" => Self::Finish { raw: value },
            _ => Self::Other { raw: value },
        }
    }

    pub fn to_wire(&self) -> Value {
        match self {
            Self::BlockStart { index, block_type } => json!({
                "type": "block-start",
                "index": index,
                "blockType": block_type,
            }),
            Self::TextDelta { index, text } => json!({
                "type": "text-delta",
                "index": index,
                "text": text,
            }),
            Self::ReasoningDelta { index, text } => json!({
                "type": "reasoning-delta",
                "index": index,
                "text": text,
            }),
            Self::ToolCallDelta {
                index,
                id,
                name,
                arguments_delta,
            } => {
                let mut object = Map::new();
                object.insert("type".into(), Value::String("tool-call-delta".into()));
                object.insert("index".into(), json!(index));
                object.insert("id".into(), id.clone());
                if let Some(name) = name {
                    object.insert("name".into(), Value::String(name.clone()));
                }
                object.insert(
                    "argumentsDelta".into(),
                    Value::String(arguments_delta.clone()),
                );
                Value::Object(object)
            }
            Self::BlockEnd { index, block } => json!({
                "type": "block-end",
                "index": index,
                "block": block,
            }),
            Self::Usage { usage } => json!({ "type": "usage", "usage": usage }),
            Self::Finish { raw } | Self::Other { raw } => raw.clone(),
        }
    }

    pub fn type_name(&self) -> &str {
        match self {
            Self::BlockStart { .. } => "block-start",
            Self::TextDelta { .. } => "text-delta",
            Self::ReasoningDelta { .. } => "reasoning-delta",
            Self::ToolCallDelta { .. } => "tool-call-delta",
            Self::BlockEnd { .. } => "block-end",
            Self::Usage { .. } => "usage",
            Self::Finish { .. } => "finish",
            Self::Other { raw } => raw.get("type").and_then(Value::as_str).unwrap_or_default(),
        }
    }
}

impl Serialize for StreamChunk {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        self.to_wire().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for StreamChunk {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Ok(Self::from_wire(Value::deserialize(deserializer)?))
    }
}

/// Whether a stream chunk carries visible model output for Chat timing.
pub fn is_token_delta(chunk: &StreamChunk) -> bool {
    match chunk {
        StreamChunk::TextDelta { text, .. } | StreamChunk::ReasoningDelta { text, .. } => {
            !text.is_empty()
        }
        StreamChunk::ToolCallDelta {
            arguments_delta,
            name,
            ..
        } => !arguments_delta.is_empty() || name.is_some(),
        _ => false,
    }
}

/// Durable or transient event shape consumed by the node definitions.
#[derive(Clone, Debug, PartialEq)]
pub struct ConversationEvent {
    pub event_type: String,
    pub seq: f64,
    pub time: f64,
    pub data: Value,
    pub surface_op: Option<String>,
}

impl ConversationEvent {
    pub fn new(event_type: impl Into<String>, seq: f64, time: f64, data: Value) -> Self {
        Self {
            event_type: event_type.into(),
            seq,
            time,
            data,
            surface_op: None,
        }
    }

    pub fn append_surface(event_type: impl Into<String>, seq: f64, time: f64, data: Value) -> Self {
        let mut event = Self::new(event_type, seq, time, data);
        event.surface_op = Some("append".into());
        event
    }

    pub fn turn(&self) -> Option<u32> {
        self.data
            .get("turn")
            .and_then(Value::as_u64)
            .map(|value| value as u32)
    }

    pub fn step(&self) -> Option<u32> {
        self.data
            .get("step")
            .and_then(Value::as_u64)
            .map(|value| value as u32)
    }

    pub fn stream_chunk(&self) -> Option<StreamChunk> {
        if self.event_type != "assistant/live-chunk" {
            return None;
        }
        self.data.get("chunk").cloned().map(StreamChunk::from_wire)
    }

    pub fn is_append_surface_event(&self) -> bool {
        matches!(
            self.event_type.as_str(),
            "system/message"
                | "developer/message"
                | "user/message"
                | "assistant/message"
                | "tool/result"
        ) && self.surface_op.as_deref() == Some("append")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocationStatus {
    Open,
    Closed,
    Unknown,
}

impl LocationStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Closed => "closed",
            Self::Unknown => "unknown",
        }
    }
}

/// Typed location values contributed by these Chat definitions. Other owners
/// keep opaque JSON values through the same map.
#[derive(Clone, Debug)]
pub enum LocationValue {
    AssistantStep(crate::units::u120d::assistant::AssistantChatData),
    TurnProcess(crate::units::u120d::turn_process::TurnProcessChatData),
    Other(Value),
}

/// Stable keyed reader for independently owned Location business values.
#[derive(Clone, Debug, Default)]
pub struct ConversationLocationDataStore {
    values: BTreeMap<String, LocationValue>,
}

impl ConversationLocationDataStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, key: impl Into<String>, value: LocationValue) {
        self.values.insert(key.into(), value);
    }

    pub fn get(&self, key: &str) -> Option<&LocationValue> {
        self.values.get(key)
    }
}

/// Immutable resolved boundary for one Agent step.
#[derive(Clone, Debug)]
pub struct StepLocation {
    pub turn: u32,
    pub step: u32,
    pub start: Option<ConversationEvent>,
    pub end: Option<ConversationEvent>,
    pub status: LocationStatus,
    pub data: ConversationLocationDataStore,
}

/// Immutable resolved boundary for one Agent turn.
#[derive(Clone, Debug)]
pub struct TurnLocation {
    pub turn: u32,
    pub start: Option<ConversationEvent>,
    pub end: Option<ConversationEvent>,
    pub status: LocationStatus,
    pub steps: Vec<StepLocation>,
    pub data: ConversationLocationDataStore,
}

/// Engine-owned placement of one matched event in the Session hierarchy.
#[derive(Clone, Debug)]
pub enum ConversationLocation {
    Session,
    Turn {
        turn: Box<TurnLocation>,
    },
    Step {
        turn: Box<TurnLocation>,
        step: Box<StepLocation>,
    },
    Unresolved,
}

impl ConversationLocation {
    pub fn turn_location(&self) -> Option<&TurnLocation> {
        match self {
            Self::Turn { turn } | Self::Step { turn, .. } => Some(turn),
            _ => None,
        }
    }

    pub fn step_location(&self) -> Option<&StepLocation> {
        match self {
            Self::Step { step, .. } => Some(step),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConversationMatchRole {
    Start,
    Update,
}

/// Definition-local identity; start permits initialization when no earlier start is present.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConversationMatchResult {
    pub id: String,
    pub role: ConversationMatchRole,
    pub exclusive: bool,
}

impl ConversationMatchResult {
    pub fn start(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            role: ConversationMatchRole::Start,
            exclusive: false,
        }
    }

    pub fn update(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            role: ConversationMatchRole::Update,
            exclusive: false,
        }
    }
}

/// One event accepted by a Definition, with lifecycle role and resolved Location.
#[derive(Clone, Debug)]
pub struct ConversationMatch {
    pub event: ConversationEvent,
    pub role: ConversationMatchRole,
    pub location: ConversationLocation,
}

/// Group-tree positions from the outermost inward.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatGroupTree {
    Exchange,
    Input,
    Turn,
    Process,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatVisibility {
    Visible,
    Hidden,
}

/// Final Chat render unit produced by a business Definition.
#[derive(Clone, Debug)]
pub struct ChatNode {
    pub key: String,
    pub kind: String,
    pub id: String,
    pub target: String,
    pub anchor_seq: f64,
    pub location: ConversationLocation,
    pub visibility: ChatVisibility,
    pub group_tree: Option<ChatGroupTree>,
    pub data: ChatNodeData,
}

/// Merge-extensible renderer payload for nodes owned by this unit.
#[derive(Clone, Debug)]
pub enum ChatNodeData {
    AssistantStep(crate::units::u120d::assistant::AssistantChatData),
    ToolCall(crate::units::u120d::tool::ToolChatData),
    TurnProcess(crate::units::u120d::turn_process::TurnProcessChatData),
    Other(Value),
}

impl ChatNodeData {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::AssistantStep(_) => "assistant-step",
            Self::ToolCall(_) => "tool-call",
            Self::TurnProcess(_) => "turn-process",
            Self::Other(_) => "unknown",
        }
    }
}

/// Immutable public view of an assembled business Context.
#[derive(Clone, Debug)]
pub struct ConversationNodeContext<State> {
    pub key: String,
    pub kind: String,
    pub id: String,
    pub matches: Vec<ConversationMatch>,
    pub start: Option<ConversationMatch>,
    pub state: Option<State>,
    pub current: BTreeMap<String, Option<ChatNode>>,
}

impl<State> ConversationNodeContext<State> {
    pub fn new(kind: impl Into<String>, id: impl Into<String>) -> Self {
        let kind = kind.into();
        let id = id.into();
        Self {
            key: format!("{kind}:{id}"),
            kind,
            id,
            matches: Vec::new(),
            start: None,
            state: None,
            current: BTreeMap::new(),
        }
    }
}

/// One Definition-owned value attached to an Engine-owned Turn or Step.
#[derive(Clone, Debug)]
pub struct ConversationLocationData {
    pub kind: &'static str,
    pub turn: u32,
    pub step: Option<u32>,
    pub key: &'static str,
    pub value: LocationValue,
}

/// Resolve one Context's best currently loaded event Location.
pub fn context_location<State>(context: &ConversationNodeContext<State>) -> ConversationLocation {
    context
        .start
        .as_ref()
        .map(|start| start.location.clone())
        .or_else(|| context.matches.first().map(|first| first.location.clone()))
        .unwrap_or(ConversationLocation::Unresolved)
}

/// Build one final Chat target Node with the engine-owned stable key.
pub fn chat_node<State>(
    context: &ConversationNodeContext<State>,
    kind: &str,
    anchor_seq: f64,
    data: ChatNodeData,
    location: Option<ConversationLocation>,
    visibility: Option<ChatVisibility>,
    group_tree: Option<ChatGroupTree>,
) -> ChatNode {
    ChatNode {
        key: context.key.clone(),
        kind: kind.to_owned(),
        id: context.id.clone(),
        target: "chat".into(),
        anchor_seq,
        location: location.unwrap_or_else(|| context_location(context)),
        visibility: visibility.unwrap_or(ChatVisibility::Visible),
        group_tree,
        data,
    }
}

/// Requested cadence; `animation-frame` materializes after three browser animation frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConversationPublication {
    None,
    AnimationFrame,
    Immediate,
}

/// Static event subscription registered with the owning ui-conversation service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConversationNodeRegistration {
    pub kind: &'static str,
    pub target: Option<&'static str>,
    pub event_types: &'static [&'static str],
}

/// Narrow registry seam supplied by the native ui-conversation integration layer.
pub trait ConversationNodeRegistry {
    fn register(&mut self, registration: ConversationNodeRegistration);
}
