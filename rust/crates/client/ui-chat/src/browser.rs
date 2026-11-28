//! Browser-oriented lossless transcript assembly.
//!
//! This is the integration seam for the browser conversation lane. It reuses
//! the durable `ui-conversation` assembler for ordinary surface nodes and folds
//! the exact Chat assistant/tool event state machines beside it. Unlike the
//! first native shell adapter, fractional transient sequence positions, full
//! content blocks, attachments, request/provider metadata, tool arguments,
//! result metadata, errors, and recursive PTC subcalls are retained in the
//! published projection.

use std::collections::{BTreeMap, HashMap};

use dsh_client_ui_conversation::units::u117a::assembler::{ConversationAssembler, Event};
use dsh_client_ui_conversation::units::u117a::records::{
    AssistantBlock as SurfaceAssistantBlock, ConversationNode, ToolPhase as SurfaceToolPhase,
};
use dsh_ui_prelude::Locale;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::units::u116b::chrome::{
    TurnProcessStatusText, running_status_label, turn_process_status_text,
};

use crate::units::u120d::events::{
    AssistantBlock as ExactAssistantBlock, ChatNodeData as ExactNodeData, ChatVisibility,
    ConversationEvent, ConversationLocation, ConversationMatch, ConversationMatchRole,
    ConversationNodeContext,
};
use crate::units::u120d::{assistant, tool, turn_process};

pub(crate) const SEQ_SCALE: f64 = 1024.0;
const MAX_PREPARING_ARGUMENT_BYTES: usize = 256 * 1024;
const MAX_PREPARING_TOTAL_BYTES: usize = 1024 * 1024;
const MAX_REQUEST_CONFIGS: usize = 64;
const MAX_PROVIDER_METADATA: usize = 1024;
const MAX_DIAGNOSTICS: usize = 64;
const MAX_MATCHES_PER_CONTEXT: usize = 128;

/// Durable or transient Session event consumed by the browser transcript.
///
/// `seq` intentionally remains a float: live assistant chunks occupy positions
/// between durable integer Session sequence numbers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserEvent {
    #[serde(rename = "type")]
    pub kind: String,
    pub seq: f64,
    pub time: f64,
    #[serde(default)]
    pub data: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_op: Option<Value>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub transient: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl BrowserEvent {
    pub fn durable(kind: impl Into<String>, seq: f64, time: f64, data: Value) -> Self {
        Self {
            kind: kind.into(),
            seq,
            time,
            data,
            surface_op: None,
            transient: false,
        }
    }

    pub fn transient(kind: impl Into<String>, seq: f64, time: f64, data: Value) -> Self {
        Self {
            kind: kind.into(),
            seq,
            time,
            data,
            surface_op: None,
            transient: true,
        }
    }

    fn base_event(&self) -> Event {
        Event {
            kind: self.kind.clone(),
            // The reusable assembler stores integer seqs. Scaling preserves the
            // relative order of fractional transient rows without changing the
            // durable ordering; published browser rows use the original float.
            seq: (self.seq * SEQ_SCALE).round().max(0.0) as u64,
            time: self.time.round() as i64,
            data: self.data.clone(),
            surface_op: self.surface_op.clone(),
        }
    }

    fn exact_event(&self) -> ConversationEvent {
        let mut event =
            ConversationEvent::new(self.kind.clone(), self.seq, self.time, self.data.clone());
        if self.surface_op.as_ref().and_then(Value::as_str) == Some("append") {
            event.surface_op = Some("append".into());
        }
        event
    }

    fn is_append_surface(&self) -> bool {
        matches!(
            self.kind.as_str(),
            "system/message"
                | "developer/message"
                | "user/message"
                | "assistant/message"
                | "tool/result"
        ) && self.surface_op.as_ref().and_then(Value::as_str) == Some("append")
    }
}

/// Attachment presentation facts with the complete producer payload retained.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentRow {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub raw: Value,
}

fn string_field(value: &Value, names: &[&str]) -> Option<String> {
    names
        .iter()
        .find_map(|name| value.get(*name).and_then(Value::as_str))
        .map(str::to_owned)
}

fn attachment_row(kind: &str, raw: Value) -> AttachmentRow {
    AttachmentRow {
        kind: kind.to_owned(),
        name: string_field(&raw, &["name", "fileName", "filename", "title"]),
        path: string_field(&raw, &["path", "absolutePath", "filePath"]),
        mime_type: string_field(&raw, &["mimeType", "mediaType", "type"]),
        size: raw
            .get("size")
            .and_then(Value::as_u64)
            .or_else(|| raw.get("bytes").and_then(Value::as_u64)),
        url: string_field(&raw, &["url", "uri", "href"]),
        raw,
    }
}

/// Extract file/image attachments without discarding their host content blocks.
pub fn attachment_rows(content: &[Value]) -> Vec<AttachmentRow> {
    let mut rows = Vec::new();
    for block in content {
        let kind = block
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        match kind {
            "image" | "file" | "attachment" => {
                let raw = block
                    .get("attachment")
                    .cloned()
                    .unwrap_or_else(|| block.clone());
                rows.push(attachment_row(kind, raw));
            }
            _ => {
                if let Some(attachment) = block.get("attachment") {
                    rows.push(attachment_row(kind, attachment.clone()));
                }
            }
        }
    }
    rows
}

/// Assistant block at the browser boundary. Unknown provider blocks are kept whole.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum BrowserAssistantBlock {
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

fn exact_assistant_block(block: &ExactAssistantBlock) -> BrowserAssistantBlock {
    match block {
        ExactAssistantBlock::Text { text } => BrowserAssistantBlock::Text { text: text.clone() },
        ExactAssistantBlock::Reasoning { text } => {
            BrowserAssistantBlock::Reasoning { text: text.clone() }
        }
        ExactAssistantBlock::Image { attachment } => BrowserAssistantBlock::Image {
            attachment: attachment.clone(),
        },
        ExactAssistantBlock::ToolCall {
            call_id,
            name,
            args_raw,
        } => BrowserAssistantBlock::ToolCall {
            call_id: call_id.clone(),
            name: name.clone(),
            args_raw: args_raw.clone(),
        },
        ExactAssistantBlock::Other { block } => BrowserAssistantBlock::Other {
            block: block.clone(),
        },
    }
}

fn surface_assistant_block(block: &SurfaceAssistantBlock) -> BrowserAssistantBlock {
    match block {
        SurfaceAssistantBlock::Text(text) => BrowserAssistantBlock::Text { text: text.clone() },
        SurfaceAssistantBlock::Reasoning(text) => {
            BrowserAssistantBlock::Reasoning { text: text.clone() }
        }
        SurfaceAssistantBlock::Image(attachment) => BrowserAssistantBlock::Image {
            attachment: attachment.clone(),
        },
        SurfaceAssistantBlock::ToolCall {
            call_id,
            name,
            args_raw,
        } => BrowserAssistantBlock::ToolCall {
            call_id: call_id.clone(),
            name: name.clone(),
            args_raw: args_raw.clone(),
        },
        SurfaceAssistantBlock::Other(block) => BrowserAssistantBlock::Other {
            block: block.clone(),
        },
    }
}

/// Provider/model identity recorded on an assistant message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderMetadata {
    pub provider: String,
    pub model: String,
}

/// Assistant latency/throughput boundaries.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserAssistantTiming {
    pub step_start_time: Option<f64>,
    pub first_token_time: Option<f64>,
    pub completed_time: f64,
}

/// Assistant row payload.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserAssistantRow {
    pub key: String,
    pub anchor_seq: f64,
    pub time: f64,
    pub turn: u32,
    pub step: u32,
    pub status: String,
    pub blocks: Vec<BrowserAssistantBlock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_metadata: Option<ProviderMetadata>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_config: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timing: Option<BrowserAssistantTiming>,
    pub interrupted: bool,
}

/// Tool failure identity carried outside model content.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BrowserToolError {
    pub name: String,
    pub code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Recursive lossless tool row payload.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserToolCall {
    pub call_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_call_id: Option<String>,
    pub name: String,
    pub turn: u32,
    pub step: u32,
    pub time: f64,
    pub phase: String,
    pub args_raw: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_seq: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_time: Option<f64>,
    #[serde(default)]
    pub result_content: Vec<Value>,
    pub is_error: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<BrowserToolError>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
    #[serde(default)]
    pub sub_calls: Vec<BrowserToolCall>,
}

/// Tool row wrapper.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserToolRow {
    pub key: String,
    pub anchor_seq: f64,
    pub call: BrowserToolCall,
}

/// A non-tool/non-assistant surface or fallback node. Raw fields are retained;
/// attachments are additionally projected for renderers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserSurfaceRow {
    pub key: String,
    pub kind: String,
    pub seq: f64,
    pub time: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    #[serde(default)]
    pub content: Vec<Value>,
    #[serde(default)]
    pub attachments: Vec<AttachmentRow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

/// Closed-Turn process control facts. Times are Unix epoch milliseconds; a
/// missing start means the loaded window began after the Turn start.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserTurnProcessRow {
    pub key: String,
    pub anchor_seq: f64,
    pub turn: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_time: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_time: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_reason_kind: Option<String>,
    pub message_count: u32,
    pub tool_call_count: u32,
    pub subagent_count: u32,
    pub has_content: bool,
}

/// Session-level running clock slot. The renderer owns the current time and
/// connection pause; the model owns tail placement, holding state, and the
/// open Turn's durable start time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserRunningStatusRow {
    pub key: String,
    pub anchor_seq: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_time: Option<f64>,
    pub holding: bool,
}

/// Browser transcript row union. Every row is directly renderable before any
/// advanced tool-card registry contribution is installed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "row", rename_all = "kebab-case")]
pub enum BrowserTranscriptRow {
    Assistant(BrowserAssistantRow),
    Tool(BrowserToolRow),
    Surface(BrowserSurfaceRow),
    TurnProcess(BrowserTurnProcessRow),
    RunningStatus(BrowserRunningStatusRow),
}

impl BrowserTranscriptRow {
    pub fn anchor_seq(&self) -> f64 {
        match self {
            Self::Assistant(row) => row.anchor_seq,
            Self::Tool(row) => row.anchor_seq,
            Self::Surface(row) => row.seq,
            Self::TurnProcess(row) => row.anchor_seq,
            Self::RunningStatus(row) => row.anchor_seq,
        }
    }

    pub fn key(&self) -> &str {
        match self {
            Self::Assistant(row) => &row.key,
            Self::Tool(row) => &row.key,
            Self::Surface(row) => &row.key,
            Self::TurnProcess(row) => &row.key,
            Self::RunningStatus(row) => &row.key,
        }
    }
}

/// Complete published browser transcript.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserTranscriptSnapshot {
    pub rows: Vec<BrowserTranscriptRow>,
    pub running: bool,
    pub revision: u64,
    #[serde(default)]
    pub diagnostics: Vec<String>,
}

#[derive(Clone, Debug, Default)]
struct BrowserTurnLifecycle {
    start_seq: Option<f64>,
    start_time: Option<f64>,
    end_time: Option<f64>,
    end_reason_kind: Option<String>,
    process_state: Option<turn_process::TurnProcessState>,
}

impl BrowserTurnLifecycle {
    fn open(&self) -> bool {
        self.end_time.is_none()
            && (self.start_time.is_some()
                || self
                    .process_state
                    .as_ref()
                    .is_some_and(|state| state.control_anchor_seq.is_some()))
    }
}

struct ExactContext<State> {
    context: ConversationNodeContext<State>,
}

impl<State> ExactContext<State> {
    fn new(kind: &str, id: &str) -> Self {
        Self {
            context: ConversationNodeContext::new(kind, id),
        }
    }
}

/// Incremental browser assembler. It is window-oriented like the oracle: use
/// [`replace`](Self::replace) for a loaded contiguous window and
/// [`apply`](Self::apply) for contiguous tail events.
pub struct BrowserTranscriptAssembler {
    base: ConversationAssembler,
    request_configs: Vec<(f64, Value)>,
    provider_metadata: BTreeMap<(u32, u32), ProviderMetadata>,
    assistant_contexts: BTreeMap<String, ExactContext<assistant::AssistantState>>,
    tool_contexts: BTreeMap<String, ExactContext<tool::ToolState>>,
    preparing_args: HashMap<String, String>,
    preparing_total_bytes: usize,
    turn_lifecycles: BTreeMap<u32, BrowserTurnLifecycle>,
    max_event_seq: f64,
    last_event_time: f64,
    revision: u64,
    diagnostics: Vec<String>,
}

impl Default for BrowserTranscriptAssembler {
    fn default() -> Self {
        Self {
            base: ConversationAssembler::default(),
            request_configs: Vec::new(),
            provider_metadata: BTreeMap::new(),
            assistant_contexts: BTreeMap::new(),
            tool_contexts: BTreeMap::new(),
            preparing_args: HashMap::new(),
            preparing_total_bytes: 0,
            turn_lifecycles: BTreeMap::new(),
            max_event_seq: 0.0,
            last_event_time: 0.0,
            revision: 0,
            diagnostics: Vec::new(),
        }
    }
}

fn event_turn(data: &Value) -> Option<u32> {
    data.get("turn")
        .and_then(Value::as_u64)
        .map(|turn| turn as u32)
}

fn push_context_match(matches: &mut Vec<ConversationMatch>, conversation_match: ConversationMatch) {
    if matches.len() >= MAX_MATCHES_PER_CONTEXT {
        // Preserve the start evidence at index zero and the newest tail. Long
        // streams therefore stay bounded without changing first/last anchors.
        matches.remove(1);
    }
    matches.push(conversation_match);
}

fn locationless_match(event: ConversationEvent, role: ConversationMatchRole) -> ConversationMatch {
    ConversationMatch {
        event,
        role,
        location: ConversationLocation::Unresolved,
    }
}

impl BrowserTranscriptAssembler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace the complete contiguous loaded window.
    pub fn replace(&mut self, events: impl IntoIterator<Item = BrowserEvent>) {
        *self = Self::default();
        for event in events {
            self.apply(event);
        }
    }

    pub fn load(events: impl IntoIterator<Item = BrowserEvent>) -> Self {
        let mut assembler = Self::new();
        assembler.replace(events);
        assembler
    }

    /// Apply one durable or live event in window order.
    pub fn apply(&mut self, event: BrowserEvent) -> bool {
        let changed = self.base.apply(&event.base_event());
        self.index_metadata(&event);
        self.fold_preparing_args(&event);
        self.fold_assistant(&event);
        self.fold_tool(&event);
        self.fold_turn_lifecycle(&event);
        self.max_event_seq = self.max_event_seq.max(event.seq);
        self.last_event_time = event.time;
        self.revision += 1;
        changed || true
    }

    fn fold_turn_lifecycle(&mut self, event: &BrowserEvent) {
        if event.kind == "turn/start" {
            let Some(turn) = event_turn(&event.data) else {
                return;
            };
            let lifecycle = self.turn_lifecycles.entry(turn).or_default();
            if lifecycle.start_seq.is_none() {
                lifecycle.start_seq = Some(event.seq);
                lifecycle.start_time = Some(event.time);
            }
            return;
        }
        if event.kind == "turn/end" {
            let Some(turn) = event_turn(&event.data) else {
                return;
            };
            let lifecycle = self.turn_lifecycles.entry(turn).or_default();
            lifecycle.end_time = Some(event.time);
            lifecycle.end_reason_kind = event
                .data
                .get("reason")
                .and_then(|reason| reason.get("kind"))
                .and_then(Value::as_str)
                .map(str::to_owned);
            return;
        }
        let Some(turn) = event_turn(&event.data) else {
            return;
        };
        let lifecycle = self.turn_lifecycles.entry(turn).or_default();
        let exact = event.exact_event();
        let state = lifecycle
            .process_state
            .take()
            .unwrap_or_else(|| turn_process::initial_turn_process_state(turn));
        lifecycle.process_state = Some(turn_process::update_process_state(&state, &exact));
    }

    fn turn_process_rows(&self) -> Vec<BrowserTranscriptRow> {
        self.turn_lifecycles
            .iter()
            .filter_map(|(turn, lifecycle)| {
                lifecycle.end_time?;
                let state = lifecycle.process_state.as_ref();
                let control_anchor = state
                    .and_then(|state| state.control_anchor_seq)
                    .or(lifecycle.start_seq)?;
                Some(BrowserTranscriptRow::TurnProcess(BrowserTurnProcessRow {
                    key: format!("turn-process:{turn}"),
                    anchor_seq: control_anchor - 0.1,
                    turn: *turn,
                    start_time: lifecycle.start_time,
                    end_time: lifecycle.end_time,
                    end_reason_kind: lifecycle.end_reason_kind.clone(),
                    message_count: state.map_or(0, |state| state.message_count),
                    tool_call_count: state.map_or(0, |state| state.tool_call_count),
                    subagent_count: state.map_or(0, |state| state.subagent_count),
                    has_content: state.is_some_and(|state| state.control_anchor_seq.is_some()),
                }))
            })
            .collect()
    }

    fn latest_open_turn(&self) -> Option<(u32, &BrowserTurnLifecycle)> {
        self.turn_lifecycles
            .iter()
            .rev()
            .find(|(_, lifecycle)| lifecycle.open())
            .map(|(turn, lifecycle)| (*turn, lifecycle))
    }

    fn running_status_row(
        &self,
        rows: &[BrowserTranscriptRow],
        running: bool,
    ) -> Option<BrowserTranscriptRow> {
        let open = self.latest_open_turn();
        let holding = !running && open.is_some();
        if !running && !holding {
            return None;
        }
        let tail_anchor = rows
            .iter()
            .map(BrowserTranscriptRow::anchor_seq)
            .filter(|seq| seq.is_finite())
            .fold(self.max_event_seq, f64::max)
            + 0.5;
        Some(BrowserTranscriptRow::RunningStatus(
            BrowserRunningStatusRow {
                key: "running-status".into(),
                anchor_seq: tail_anchor,
                turn: open.map(|(turn, _)| turn),
                start_time: open.and_then(|(_, lifecycle)| lifecycle.start_time),
                holding,
            },
        ))
    }

    fn push_diagnostic(&mut self, message: String) {
        if self.diagnostics.len() >= MAX_DIAGNOSTICS {
            self.diagnostics.remove(0);
        }
        self.diagnostics.push(message);
    }

    /// Index only the metadata needed by published rows. Raw envelopes are
    /// deliberately not retained in a parallel event vector; the exact state
    /// machines own the fold state, which avoids doubling transcript memory in
    /// long-running browser Sessions.
    fn index_metadata(&mut self, event: &BrowserEvent) {
        if event.kind == "request/header"
            && let Some(config) = event
                .data
                .get("header")
                .and_then(|header| header.get("config"))
                .cloned()
        {
            self.request_configs.push((event.seq, config));
            if self.request_configs.len() > MAX_REQUEST_CONFIGS {
                self.request_configs.remove(0);
            }
        }
        if event.kind == "assistant/message"
            && let Some(metadata) = event
                .data
                .get("message")
                .and_then(|message| message.get("source"))
                .and_then(|source| {
                    Some((
                        event.data.get("turn").and_then(Value::as_u64)? as u32,
                        event.data.get("step").and_then(Value::as_u64)? as u32,
                        ProviderMetadata {
                            provider: source.get("provider").and_then(Value::as_str)?.to_owned(),
                            model: source.get("model").and_then(Value::as_str)?.to_owned(),
                        },
                    ))
                })
        {
            if self.provider_metadata.len() >= MAX_PROVIDER_METADATA
                && let Some(first) = self.provider_metadata.keys().next().copied()
            {
                self.provider_metadata.remove(&first);
            }
            self.provider_metadata
                .insert((metadata.0, metadata.1), metadata.2);
        }
    }

    fn fold_preparing_args(&mut self, event: &BrowserEvent) {
        if event.kind != "assistant/live-chunk" {
            return;
        }
        let Some(chunk) = event.data.get("chunk") else {
            return;
        };
        if chunk.get("type").and_then(Value::as_str) != Some("tool-call-delta") {
            return;
        }
        let id = chunk
            .get("id")
            .map(|value| match value {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            })
            .unwrap_or_default();
        if id.is_empty() {
            return;
        }
        let delta = chunk
            .get("argumentsDelta")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if self.preparing_total_bytes + delta.len() > MAX_PREPARING_TOTAL_BYTES {
            self.push_diagnostic(format!(
                "preparing tool argument budget exhausted after {MAX_PREPARING_TOTAL_BYTES} bytes"
            ));
            return;
        }
        let args = self.preparing_args.entry(id).or_default();
        let remaining = MAX_PREPARING_ARGUMENT_BYTES.saturating_sub(args.len());
        let mut accepted = delta.len().min(remaining);
        while !delta.is_char_boundary(accepted) {
            accepted -= 1;
        }
        args.push_str(&delta[..accepted]);
        self.preparing_total_bytes += accepted;
        if accepted < delta.len() {
            self.push_diagnostic(format!(
                "preparing tool arguments truncated at {MAX_PREPARING_ARGUMENT_BYTES} bytes"
            ));
        }
    }

    fn fold_assistant(&mut self, event: &BrowserEvent) {
        let exact = event.exact_event();
        let Some(result) = assistant::match_event(&exact) else {
            return;
        };
        let id = result.id.clone();
        let role = result.role;
        let conversation_match = locationless_match(exact, role);
        if !self.assistant_contexts.contains_key(&id) {
            if role != ConversationMatchRole::Start {
                return;
            }
            let mut context = ExactContext::new("assistant-step", &id);
            match assistant::start(&context.context, &conversation_match) {
                Ok(state) => {
                    context.context.state = Some(state);
                    context.context.start = Some(conversation_match.clone());
                    push_context_match(&mut context.context.matches, conversation_match);
                    self.assistant_contexts.insert(id, context);
                }
                Err(error) => self.diagnostics.push(error),
            }
            return;
        }
        let context = self
            .assistant_contexts
            .get_mut(&id)
            .expect("existence checked");
        let state = context.context.state.clone();
        context.context.state = Some(match state {
            Some(state) => {
                let mut update_context = context.context.clone();
                update_context.state = Some(state);
                assistant::update(&update_context, &conversation_match)
            }
            None => match assistant::start(&context.context, &conversation_match) {
                Ok(state) => state,
                Err(error) => {
                    self.push_diagnostic(error);
                    return;
                }
            },
        });
        push_context_match(&mut context.context.matches, conversation_match);
    }

    fn fold_tool(&mut self, event: &BrowserEvent) {
        let exact = event.exact_event();
        let Some(result) = tool::match_event(&exact) else {
            return;
        };
        let id = result.id.clone();
        let role = result.role;
        let conversation_match = locationless_match(exact, role);
        if !self.tool_contexts.contains_key(&id) {
            if role != ConversationMatchRole::Start {
                return;
            }
            let mut context = ExactContext::new("tool-call", &id);
            match tool::start(&context.context, &conversation_match) {
                Ok(state) => {
                    context.context.state = Some(state);
                    context.context.start = Some(conversation_match.clone());
                    push_context_match(&mut context.context.matches, conversation_match);
                    self.tool_contexts.insert(id, context);
                }
                Err(error) => self.diagnostics.push(error),
            }
            return;
        }
        let context = self.tool_contexts.get_mut(&id).expect("existence checked");
        let state = context.context.state.clone().unwrap_or_default();
        let mut update_context = context.context.clone();
        update_context.state = Some(state);
        context.context.state = Some(tool::update(&update_context, &conversation_match));
        push_context_match(&mut context.context.matches, conversation_match);
    }

    fn latest_request_config(&self, seq: f64) -> Option<Value> {
        self.request_configs
            .iter()
            .filter(|(event_seq, _)| *event_seq <= seq)
            .last()
            .map(|(_, config)| config.clone())
    }

    fn provider_metadata(&self, turn: u32, step: u32) -> Option<ProviderMetadata> {
        self.provider_metadata.get(&(turn, step)).cloned()
    }

    fn exact_assistant_rows(&self) -> Vec<BrowserTranscriptRow> {
        let mut rows = Vec::new();
        for context in self.assistant_contexts.values() {
            let Some(projection) = assistant::project_assistant(&context.context) else {
                continue;
            };
            if !projection.visible {
                continue;
            }
            let data = &projection.data;
            let status = match data.status {
                assistant::AssistantStatus::Running => "running",
                assistant::AssistantStatus::Settled => "settled",
                assistant::AssistantStatus::Interrupted => "interrupted",
            }
            .to_owned();
            let blocks = data.blocks.iter().map(exact_assistant_block).collect();
            let timing = data.final_node.as_ref().and_then(|final_node| {
                final_node.timing.map(|timing| BrowserAssistantTiming {
                    step_start_time: timing.step_start_time,
                    first_token_time: timing.first_token_time,
                    completed_time: timing.completed_time,
                })
            });
            rows.push(BrowserTranscriptRow::Assistant(BrowserAssistantRow {
                key: context.context.key.clone(),
                anchor_seq: projection.anchor_seq,
                time: data.time,
                turn: data.turn,
                step: data.step,
                status,
                blocks,
                usage: data.usage.clone(),
                provider_metadata: self.provider_metadata(data.turn, data.step),
                request_config: self.latest_request_config(projection.anchor_seq),
                timing,
                interrupted: data
                    .final_node
                    .as_ref()
                    .is_some_and(|node| node.interrupted),
            }));
        }
        rows
    }

    fn exact_tool_rows(&self) -> Vec<BrowserTranscriptRow> {
        let mut rows = Vec::new();
        for context in self.tool_contexts.values() {
            let Some(node) = tool::build_view_node(&context.context) else {
                continue;
            };
            if node.visibility != ChatVisibility::Visible {
                continue;
            }
            let ExactNodeData::ToolCall(data) = &node.data else {
                continue;
            };
            rows.push(BrowserTranscriptRow::Tool(BrowserToolRow {
                key: node.key.clone(),
                anchor_seq: node.anchor_seq,
                call: self.browser_tool_call(&data.root),
            }));
        }
        rows
    }

    fn browser_tool_call(&self, block: &tool::ToolCallBlock) -> BrowserToolCall {
        match block {
            tool::ToolCallBlock::Preparing(call) => BrowserToolCall {
                call_id: call.head.call_id.clone(),
                parent_call_id: call.head.parent_call_id.clone(),
                name: call.head.name.clone(),
                turn: call.head.turn,
                step: call.head.step,
                time: call.head.time,
                phase: "preparing".into(),
                args_raw: self
                    .preparing_args
                    .get(&call.head.call_id)
                    .cloned()
                    .unwrap_or_default(),
                result_seq: None,
                result_time: None,
                result_content: Vec::new(),
                is_error: false,
                error: None,
                meta: None,
                sub_calls: call
                    .head
                    .sub_calls
                    .iter()
                    .map(|child| self.browser_tool_call(child))
                    .collect(),
            },
            tool::ToolCallBlock::Start(call) => BrowserToolCall {
                call_id: call.head.call_id.clone(),
                parent_call_id: call.head.parent_call_id.clone(),
                name: call.head.name.clone(),
                turn: call.head.turn,
                step: call.head.step,
                time: call.head.time,
                phase: "start".into(),
                args_raw: call.args_raw.clone(),
                result_seq: None,
                result_time: None,
                result_content: Vec::new(),
                is_error: false,
                error: None,
                meta: None,
                sub_calls: call
                    .head
                    .sub_calls
                    .iter()
                    .map(|child| self.browser_tool_call(child))
                    .collect(),
            },
            tool::ToolCallBlock::Result(result) => BrowserToolCall {
                call_id: result.call_id.clone(),
                parent_call_id: result.parent_call_id.clone(),
                name: result.name.clone(),
                turn: 0,
                step: 0,
                time: result.call_time.unwrap_or(result.time),
                phase: "result".into(),
                args_raw: result
                    .call
                    .as_ref()
                    .map(|call| call.args_raw.clone())
                    .unwrap_or_default(),
                result_seq: Some(result.seq),
                result_time: Some(result.time),
                result_content: result.content.clone(),
                is_error: result.is_error,
                error: result.error.as_ref().map(|error| BrowserToolError {
                    name: error.name.clone(),
                    code: error.code.clone(),
                    reason: error.reason.clone(),
                }),
                meta: result.meta.clone(),
                sub_calls: result
                    .sub_calls
                    .iter()
                    .map(|child| self.browser_tool_call(child))
                    .collect(),
            },
        }
    }

    fn surface_rows(&self) -> Vec<BrowserTranscriptRow> {
        let mut rows = Vec::new();
        for node in self.base.nodes() {
            match node {
                ConversationNode::Assistant { .. } | ConversationNode::Tool { .. } => {
                    // Exact Chat definitions own these rows. If no exact context
                    // was started (a partial window without its step/start), the
                    // durable fallback is appended below by dedicated logic.
                }
                ConversationNode::User {
                    message_id,
                    seq,
                    time,
                    content,
                    source,
                } => rows.push(BrowserTranscriptRow::Surface(BrowserSurfaceRow {
                    key: format!("user:{seq}"),
                    kind: "user".into(),
                    seq: *seq as f64 / SEQ_SCALE,
                    time: *time as f64,
                    message_id: message_id.clone(),
                    content: content.clone(),
                    attachments: attachment_rows(content),
                    source: Some(source.clone()),
                    data: None,
                })),
                ConversationNode::Steering {
                    message_id,
                    seq,
                    time,
                    content,
                    source,
                } => rows.push(BrowserTranscriptRow::Surface(BrowserSurfaceRow {
                    key: format!("steering:{message_id}"),
                    kind: "steering".into(),
                    seq: *seq as f64 / SEQ_SCALE,
                    time: *time as f64,
                    message_id: Some(message_id.clone()),
                    content: content.clone(),
                    attachments: attachment_rows(content),
                    source: Some(source.clone()),
                    data: None,
                })),
                ConversationNode::Context {
                    seq,
                    time,
                    content,
                    source,
                    producer,
                } => rows.push(BrowserTranscriptRow::Surface(BrowserSurfaceRow {
                    key: format!("context:{seq}"),
                    kind: "context".into(),
                    seq: *seq as f64 / SEQ_SCALE,
                    time: *time as f64,
                    message_id: None,
                    content: content.clone(),
                    attachments: attachment_rows(content),
                    source: Some(source.clone()),
                    data: producer
                        .as_ref()
                        .map(|producer| serde_json::json!({"producer": producer})),
                })),
                ConversationNode::ModelRetry {
                    seq,
                    time,
                    data,
                    retry_state,
                } => rows.push(BrowserTranscriptRow::Surface(BrowserSurfaceRow {
                    key: format!("model-retry:{seq}"),
                    kind: "model-retry".into(),
                    seq: *seq as f64 / SEQ_SCALE,
                    time: *time as f64,
                    message_id: None,
                    content: Vec::new(),
                    attachments: Vec::new(),
                    source: None,
                    data: Some(serde_json::json!({
                        "retry": data,
                        "retryState": format!("{:?}", retry_state).to_lowercase(),
                    })),
                })),
                ConversationNode::TurnError {
                    seq,
                    time,
                    turn,
                    step,
                    message,
                    code,
                } => rows.push(BrowserTranscriptRow::Surface(BrowserSurfaceRow {
                    key: format!("turn-error:{seq}"),
                    kind: "turn-error".into(),
                    seq: *seq as f64 / SEQ_SCALE,
                    time: *time as f64,
                    message_id: None,
                    content: Vec::new(),
                    attachments: Vec::new(),
                    source: None,
                    data: Some(serde_json::json!({
                        "turn": turn,
                        "step": step,
                        "message": message,
                        "code": code,
                    })),
                })),
                ConversationNode::TurnMaxTokens {
                    seq,
                    time,
                    turn,
                    step,
                } => rows.push(BrowserTranscriptRow::Surface(BrowserSurfaceRow {
                    key: format!("turn-max-tokens:{seq}"),
                    kind: "turn-max-tokens".into(),
                    seq: *seq as f64 / SEQ_SCALE,
                    time: *time as f64,
                    message_id: None,
                    content: Vec::new(),
                    attachments: Vec::new(),
                    source: None,
                    data: Some(serde_json::json!({"turn": turn, "step": step})),
                })),
                ConversationNode::Command {
                    seq,
                    time,
                    command_id,
                    name,
                    args,
                    outcome,
                } => rows.push(BrowserTranscriptRow::Surface(BrowserSurfaceRow {
                    key: format!("command:{command_id}"),
                    kind: "command".into(),
                    seq: *seq as f64 / SEQ_SCALE,
                    time: *time as f64,
                    message_id: Some(command_id.clone()),
                    content: Vec::new(),
                    attachments: Vec::new(),
                    source: None,
                    data: Some(serde_json::json!({
                        "name": name,
                        "args": args,
                        "outcome": outcome.as_ref().map(|outcome| serde_json::json!({
                            "success": outcome.success,
                            "text": outcome.text,
                            "sourceEventSeq": outcome.source_event_seq,
                        })),
                    })),
                })),
                ConversationNode::Compaction {
                    seq,
                    time,
                    summary_event_seq,
                    shadowed_item_count,
                    shadowed_token_count,
                } => rows.push(BrowserTranscriptRow::Surface(BrowserSurfaceRow {
                    key: format!("compaction:{seq}"),
                    kind: "compaction".into(),
                    seq: *seq as f64 / SEQ_SCALE,
                    time: *time as f64,
                    message_id: None,
                    content: Vec::new(),
                    attachments: Vec::new(),
                    source: None,
                    data: Some(serde_json::json!({
                        "summaryEventSeq": summary_event_seq,
                        "shadowedItemCount": shadowed_item_count,
                        "shadowedTokenCount": shadowed_token_count,
                    })),
                })),
                ConversationNode::Unknown {
                    seq,
                    time,
                    kind,
                    data,
                } => rows.push(BrowserTranscriptRow::Surface(BrowserSurfaceRow {
                    key: format!("unknown:{kind}:{seq}"),
                    kind: kind.clone(),
                    seq: *seq as f64 / SEQ_SCALE,
                    time: *time as f64,
                    message_id: None,
                    content: Vec::new(),
                    attachments: Vec::new(),
                    source: None,
                    data: Some(data.clone()),
                })),
            }
        }

        // Partial-window fallbacks: the exact oracle definitions require their
        // lifecycle start events, while the reusable assembler can still retain
        // the durable surface row. Keep these rather than dropping history.
        let exact_assistant_keys: Vec<String> = self.assistant_contexts.keys().cloned().collect();
        let exact_tool_keys: Vec<String> = self.tool_contexts.keys().cloned().collect();
        for node in self.base.nodes() {
            match node {
                ConversationNode::Assistant {
                    seq,
                    message_id,
                    time,
                    turn,
                    step,
                    blocks,
                    usage,
                    timing,
                    interrupted,
                    ..
                } if !exact_assistant_keys
                    .iter()
                    .any(|key| key == &format!("{turn}:{step}")) =>
                {
                    rows.push(BrowserTranscriptRow::Assistant(BrowserAssistantRow {
                        key: format!(
                            "assistant:{}",
                            message_id.clone().unwrap_or_else(|| seq.to_string())
                        ),
                        anchor_seq: *seq as f64 / SEQ_SCALE,
                        time: *time as f64,
                        turn: *turn as u32,
                        step: *step as u32,
                        status: if *interrupted {
                            "interrupted"
                        } else {
                            "settled"
                        }
                        .into(),
                        blocks: blocks.iter().map(surface_assistant_block).collect(),
                        usage: usage.clone(),
                        provider_metadata: self.provider_metadata(*turn as u32, *step as u32),
                        request_config: self.latest_request_config(*seq as f64 / SEQ_SCALE),
                        timing: timing.map(|timing| BrowserAssistantTiming {
                            step_start_time: timing.step_start_time.map(|time| time as f64),
                            first_token_time: timing.first_token_time.map(|time| time as f64),
                            completed_time: timing.completed_time as f64,
                        }),
                        interrupted: *interrupted,
                    }));
                }
                ConversationNode::Tool { seq, block }
                    if !exact_tool_keys.iter().any(|key| key == &block.call_id) =>
                {
                    rows.push(BrowserTranscriptRow::Tool(BrowserToolRow {
                        key: format!("tool:{}", block.call_id),
                        anchor_seq: *seq as f64 / SEQ_SCALE,
                        call: surface_tool_call(block),
                    }));
                }
                _ => {}
            }
        }
        rows
    }

    /// Event-derived open-Turn bit for hosts without a Session-owned override.
    pub fn event_running(&self) -> bool {
        self.base.snapshot().running
    }

    /// Materialize the complete lossless browser transcript using the
    /// event-derived running bit.
    pub fn snapshot(&self) -> BrowserTranscriptSnapshot {
        self.snapshot_with_running(self.base.snapshot().running)
    }

    /// Materialize with the Session-owned running bit. This override preserves
    /// the oracle's holding row: the running bit can clear before the durable
    /// Turn close arrives, while an open loaded Turn keeps the slot hidden.
    pub fn snapshot_with_running(&self, running: bool) -> BrowserTranscriptSnapshot {
        let mut rows = self.surface_rows();
        rows.extend(self.exact_assistant_rows());
        rows.extend(self.exact_tool_rows());
        rows.extend(self.turn_process_rows());

        let exact_running_assistant = rows.iter().any(
            |row| matches!(row, BrowserTranscriptRow::Assistant(row) if row.status == "running"),
        );
        if !exact_running_assistant && let Some(streaming) = self.base.snapshot().streaming {
            rows.push(BrowserTranscriptRow::Assistant(BrowserAssistantRow {
                key: format!("assistant-streaming:{}:{}", streaming.turn, streaming.step),
                anchor_seq: self.max_event_seq + 0.4,
                time: self.last_event_time,
                turn: streaming.turn as u32,
                step: streaming.step as u32,
                status: "running".into(),
                blocks: streaming
                    .blocks
                    .iter()
                    .map(surface_assistant_block)
                    .collect(),
                usage: None,
                provider_metadata: None,
                request_config: self.latest_request_config(f64::INFINITY),
                timing: None,
                interrupted: false,
            }));
        }
        if let Some(row) = self.running_status_row(&rows, running) {
            rows.push(row);
        }
        rows.sort_by(|left, right| {
            left.anchor_seq()
                .partial_cmp(&right.anchor_seq())
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| left.key().cmp(right.key()))
        });
        BrowserTranscriptSnapshot {
            rows,
            running,
            revision: self.revision,
            diagnostics: self.diagnostics.clone(),
        }
    }
}

/// Localized closed-Turn process text, preserving numeric duration fragments
/// for renderers that support the oracle's code-font digit treatment.
pub fn browser_turn_process_text(
    row: &BrowserTurnProcessRow,
    locale: Locale,
) -> Option<TurnProcessStatusText> {
    turn_process_status_text(
        row.end_reason_kind.as_deref(),
        row.start_time.map(|time| time.round() as i64),
        row.end_time.map(|time| time.round() as i64),
        locale,
    )
}

/// Localized closed-Turn process text, or `None` while the Turn is open.
pub fn browser_turn_process_label(row: &BrowserTurnProcessRow, locale: Locale) -> Option<String> {
    browser_turn_process_text(row, locale).map(|status| status.text)
}

/// Localized running-clock text at a renderer-owned instant. Pausing is exact:
/// hosts pass the frozen instant while disconnected and wall time after recovery.
pub fn browser_running_status_label(
    row: &BrowserRunningStatusRow,
    now_ms: i64,
    locale: Locale,
) -> String {
    running_status_label(
        row.start_time.map(|time| time.round() as i64),
        now_ms,
        locale,
    )
}

fn surface_tool_call(
    block: &dsh_client_ui_conversation::units::u117a::records::ToolCallBlock,
) -> BrowserToolCall {
    let (phase, result) = match &block.phase {
        SurfaceToolPhase::Preparing => ("preparing", None),
        SurfaceToolPhase::Started => ("start", None),
        SurfaceToolPhase::Settled(result) => ("result", Some(result)),
    };
    BrowserToolCall {
        call_id: block.call_id.clone(),
        parent_call_id: block.parent_call_id.clone(),
        name: block.name.clone(),
        turn: block.turn as u32,
        step: block.step as u32,
        time: block.time as f64,
        phase: phase.into(),
        args_raw: block.args_raw.clone(),
        result_seq: result.map(|result| result.seq as f64 / SEQ_SCALE),
        result_time: result.map(|result| result.time as f64),
        result_content: result.map_or_else(Vec::new, |result| result.content.clone()),
        is_error: result.is_some_and(|result| result.is_error),
        error: result
            .and_then(|result| result.error.as_ref())
            .map(|error| BrowserToolError {
                name: error.name.clone(),
                code: error.code.clone(),
                reason: error.reason.clone(),
            }),
        meta: result.and_then(|result| result.meta.clone()),
        sub_calls: block.sub_calls.iter().map(surface_tool_call).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn append(kind: &str, seq: f64, data: Value) -> BrowserEvent {
        let mut event = BrowserEvent::durable(kind, seq, seq * 10.0, data);
        event.surface_op = Some(Value::String("append".into()));
        event
    }

    #[test]
    fn automatic_compaction_checkpoint_projects_one_marker_without_user_echo() {
        let mut assembler = BrowserTranscriptAssembler::new();
        assembler.apply(BrowserEvent::durable(
            "compaction/summary",
            4.0,
            40.0,
            json!({"compactionId":"cmp","shadowedSeqs":[1,2,3],"shadowedTokenCount":42}),
        ));
        let mut checkpoint = BrowserEvent::durable(
            "user/message",
            6.0,
            60.0,
            json!({"id":"checkpoint","content":[{"type":"text","text":"summary"}],"source":{"kind":"compact-checkpoint","compactionId":"cmp"}}),
        );
        checkpoint.surface_op = Some(json!({"op":"replace","startSeq":1,"endSeq":3}));
        assembler.apply(checkpoint);
        let snapshot = assembler.snapshot();
        assert_eq!(snapshot.rows.len(), 1);
        let BrowserTranscriptRow::Surface(row) = &snapshot.rows[0] else {
            panic!("expected one surface compaction row");
        };
        assert_eq!(row.kind, "compaction");
        assert_eq!(row.seq, 6.0);
        assert_eq!(row.data.as_ref().unwrap()["shadowedItemCount"], 3);
        assert_eq!(row.data.as_ref().unwrap()["shadowedTokenCount"], 42);
    }

    #[test]
    fn streaming_tool_preserves_arguments_meta_and_nested_dispatch() {
        let mut assembler = BrowserTranscriptAssembler::new();
        assembler.apply(BrowserEvent::transient(
            "assistant/live-chunk",
            1.5,
            15.0,
            json!({"turn":1,"step":1,"chunk":{"type":"tool-call-delta","index":0,"id":"root","name":"ptc","argumentsDelta":"{\"x\":"}}),
        ));
        assembler.apply(append(
            "tool/call",
            2.0,
            json!({"turn":1,"step":1,"callId":"root","name":"ptc","arguments":"{\"x\":1}"}),
        ));
        assembler.apply(append(
            "tool/ptc-dispatch-start",
            3.0,
            json!({"rootCallId":"root","parentCallId":"root","subCallId":"child","name":"read","arguments":{"path":"a"}}),
        ));
        assembler.apply(append(
            "tool/ptc-dispatch",
            4.0,
            json!({"rootCallId":"root","parentCallId":"root","subCallId":"child","name":"read","arguments":{"path":"a"},"content":[],"meta":{"card":"read"}}),
        ));
        assembler.apply(append(
            "tool/result",
            5.0,
            json!({"turn":1,"step":1,"meta":{"presentation":"full"},"message":{"source":{"callId":"root"},"content":[{"type":"text","text":"ok"}],"isError":false}}),
        ));
        let snapshot = assembler.snapshot();
        let tool_row = snapshot
            .rows
            .iter()
            .find_map(|row| match row {
                BrowserTranscriptRow::Tool(row) => Some(row),
                _ => None,
            })
            .expect("tool row");
        assert_eq!(tool_row.call.phase, "result");
        assert_eq!(tool_row.call.args_raw, "{\"x\":1}");
        assert_eq!(tool_row.call.meta, Some(json!({"presentation":"full"})));
        assert_eq!(tool_row.call.sub_calls.len(), 1);
        assert_eq!(
            tool_row.call.sub_calls[0].meta,
            Some(json!({"card":"read"}))
        );
    }

    #[test]
    fn assistant_rows_retain_fractional_stream_order_provider_and_request_metadata() {
        let mut assembler = BrowserTranscriptAssembler::new();
        assembler.apply(BrowserEvent::durable(
            "request/header",
            1.0,
            10.0,
            json!({"reason":"initial","header":{"config":{"provider":"deepseek","model":"chat"}}}),
        ));
        assembler.apply(BrowserEvent::durable(
            "step/start",
            2.0,
            20.0,
            json!({"turn":1,"step":1}),
        ));
        assembler.apply(BrowserEvent::transient(
            "assistant/live-chunk",
            2.5,
            25.0,
            json!({"turn":1,"step":1,"chunk":{"type":"text-delta","index":0,"text":"hello"}}),
        ));
        assembler.apply(append(
            "assistant/message",
            3.0,
            json!({"turn":1,"step":1,"usage":{"totalTokens":3},"message":{"id":"m","source":{"provider":"deepseek","model":"chat"},"content":[{"type":"text","text":"hello"}]}}),
        ));
        let snapshot = assembler.snapshot();
        let row = snapshot
            .rows
            .iter()
            .find_map(|row| match row {
                BrowserTranscriptRow::Assistant(row) => Some(row),
                _ => None,
            })
            .expect("assistant row");
        assert_eq!(row.status, "settled");
        assert_eq!(row.provider_metadata.as_ref().unwrap().model, "chat");
        assert_eq!(row.request_config.as_ref().unwrap()["provider"], "deepseek");
    }

    #[test]
    fn attachment_rows_preserve_raw_payloads() {
        let content = vec![
            json!({"type":"image","attachment":{"name":"a.png","mimeType":"image/png","size":3,"custom":{"x":1}}}),
        ];
        let rows = attachment_rows(&content);
        assert_eq!(rows[0].name.as_deref(), Some("a.png"));
        assert_eq!(rows[0].raw["custom"]["x"], 1);
    }

    #[test]
    fn transcript_memory_indexes_and_streaming_arguments_are_bounded() {
        let mut assembler = BrowserTranscriptAssembler::new();
        for seq in 0..80 {
            assembler.apply(BrowserEvent::durable(
                "request/header",
                seq as f64,
                seq as f64,
                json!({"header":{"config":{"n":seq}}}),
            ));
        }
        assert_eq!(assembler.request_configs.len(), MAX_REQUEST_CONFIGS);
        let delta = "x".repeat(MAX_PREPARING_ARGUMENT_BYTES + 128);
        assembler.apply(BrowserEvent::transient(
            "assistant/live-chunk",
            100.5,
            1005.0,
            json!({"turn":1,"step":1,"chunk":{"type":"tool-call-delta","index":0,"id":"root","name":"tool","argumentsDelta":delta}}),
        ));
        assert_eq!(
            assembler.preparing_args.get("root").map(String::len),
            Some(MAX_PREPARING_ARGUMENT_BYTES)
        );
        assert!(
            assembler
                .diagnostics
                .iter()
                .any(|row| row.contains("truncated"))
        );
    }

    #[test]
    fn closed_turn_process_rows_carry_exact_duration_status_and_placement() {
        let mut assembler = BrowserTranscriptAssembler::new();
        assembler.apply(BrowserEvent::durable(
            "turn/start",
            1.0,
            1_000.0,
            json!({"turn":1}),
        ));
        assembler.apply(append(
            "user/message",
            2.0,
            json!({"id":"u","turn":1,"content":[{"type":"text","text":"hi"}],"source":{"kind":"user"}}),
        ));
        assembler.apply(append(
            "assistant/message",
            3.0,
            json!({"turn":1,"step":1,"message":{"id":"a","content":[{"type":"text","text":"done"}]}}),
        ));
        assembler.apply(BrowserEvent::durable(
            "turn/end",
            4.0,
            49_000.0,
            json!({"turn":1,"reason":{"kind":"completed"}}),
        ));

        let snapshot = assembler.snapshot();
        let process = snapshot
            .rows
            .iter()
            .find_map(|row| match row {
                BrowserTranscriptRow::TurnProcess(row) => Some(row),
                _ => None,
            })
            .expect("turn process row");
        assert_eq!(process.anchor_seq, 2.9);
        assert_eq!(process.start_time, Some(1_000.0));
        assert_eq!(process.end_time, Some(49_000.0));
        assert_eq!(
            browser_turn_process_label(process, Locale::En).as_deref(),
            Some("Completed in 48s")
        );
        assert_eq!(
            browser_turn_process_label(process, Locale::Zh).as_deref(),
            Some("已完成，用时 48秒")
        );
        let keys: Vec<&str> = snapshot
            .rows
            .iter()
            .map(BrowserTranscriptRow::key)
            .collect();
        let user_pos = keys
            .iter()
            .position(|key| key.starts_with("user:"))
            .unwrap();
        let process_pos = keys
            .iter()
            .position(|key| *key == "turn-process:1")
            .unwrap();
        let assistant_pos = keys
            .iter()
            .position(|key| key.starts_with("assistant:"))
            .unwrap();
        assert!(user_pos < process_pos && process_pos < assistant_pos);
    }

    #[test]
    fn partial_window_end_without_start_uses_worked_and_no_duration() {
        let mut assembler = BrowserTranscriptAssembler::new();
        assembler.apply(append(
            "tool/call",
            10.0,
            json!({"turn":2,"step":1,"callId":"c","name":"read","arguments":"{}"}),
        ));
        assembler.apply(BrowserEvent::durable(
            "turn/end",
            11.0,
            20_000.0,
            json!({"turn":2,"reason":{"kind":"completed"}}),
        ));
        let snapshot = assembler.snapshot();
        let process = snapshot
            .rows
            .iter()
            .find_map(|row| match row {
                BrowserTranscriptRow::TurnProcess(row) => Some(row),
                _ => None,
            })
            .expect("turn process row");
        assert_eq!(process.start_time, None);
        assert_eq!(process.anchor_seq, 9.9);
        assert_eq!(
            browser_turn_process_label(process, Locale::En).as_deref(),
            Some("Completed")
        );
    }

    #[test]
    fn running_status_is_tail_live_or_holding_and_uses_open_turn_start() {
        let mut assembler = BrowserTranscriptAssembler::new();
        assembler.apply(BrowserEvent::durable(
            "turn/start",
            1.0,
            1_000.0,
            json!({"turn":1}),
        ));
        assembler.apply(append(
            "user/message",
            2.0,
            json!({"id":"u","turn":1,"content":[{"type":"text","text":"hi"}],"source":{"kind":"user"}}),
        ));
        let running = assembler.snapshot_with_running(true);
        let status = running.rows.last().expect("running tail");
        let BrowserTranscriptRow::RunningStatus(status) = status else {
            panic!("tail must be running status");
        };
        assert_eq!(status.start_time, Some(1_000.0));
        assert!(!status.holding);
        assert_eq!(
            browser_running_status_label(status, 2_000, Locale::En),
            "Deep diving for 1s ···"
        );
        assert_eq!(
            browser_running_status_label(status, 3_000, Locale::En),
            "Deep diving for 2s ···"
        );

        let holding = assembler.snapshot_with_running(false);
        let Some(BrowserTranscriptRow::RunningStatus(status)) = holding.rows.last() else {
            panic!("open turn keeps hidden holding slot");
        };
        assert!(status.holding);

        let empty = BrowserTranscriptAssembler::new().snapshot_with_running(true);
        let Some(BrowserTranscriptRow::RunningStatus(status)) = empty.rows.last() else {
            panic!("running session before turn/start keeps a bare clock slot");
        };
        assert_eq!(status.start_time, None);
        assert_eq!(
            browser_running_status_label(status, 10_000, Locale::En),
            "Deep diving"
        );
    }
}
