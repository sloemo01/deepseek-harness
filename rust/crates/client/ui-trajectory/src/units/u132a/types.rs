//! Shared trajectory record data contracts, ported from
//! `packages/client/ui-trajectory/src/types.ts` and
//! `src/client/trajectory-record.ts` (the presentation-free half).

use dsh_prelude::serde_json::Value as JsonValue;

/// Live-only tool result inspection; never part of Session history or
/// projections.
pub struct SessionToolResultRequest {
    /// The inspected session.
    pub session_id: String,
    /// The result event seq.
    pub seq: u64,
}

/// Availability distinguishes missing results from valid JSON null.
pub enum SessionToolResultValue {
    /// No result is available for the seq.
    Unavailable,
    /// The recorded result value, possibly JSON null.
    Available(JsonValue),
}

/// Closed set of trajectory record kinds.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum TrajectoryCellKind {
    /// A system-prompt or tool-catalog change.
    System,
    /// A user message.
    User,
    /// A context injection.
    Context,
    /// A compaction section.
    Compacted,
    /// An assistant message or standalone request.
    Message,
    /// A tool call paired with its result.
    Tool,
    /// A nested subtool call.
    Subtool,
}

impl TrajectoryCellKind {
    /// The TypeScript discriminant string.
    pub fn as_str(&self) -> &'static str {
        match self {
            TrajectoryCellKind::System => "system",
            TrajectoryCellKind::User => "user",
            TrajectoryCellKind::Context => "context",
            TrajectoryCellKind::Compacted => "compacted",
            TrajectoryCellKind::Message => "message",
            TrajectoryCellKind::Tool => "tool",
            TrajectoryCellKind::Subtool => "subtool",
        }
    }
}

/// Recorded inputs needed to derive assistant TTFT and decode throughput.
#[derive(Clone, PartialEq, Debug)]
pub struct AssistantMetricDetail {
    /// Whether timing was recorded at all.
    pub timing_recorded: bool,
    /// Step start, unix epoch milliseconds.
    pub step_start_time: Option<f64>,
    /// First token, unix epoch milliseconds.
    pub first_token_time: Option<f64>,
    /// Completion, unix epoch milliseconds.
    pub completed_time: Option<f64>,
    /// Whether the provider reported usage.
    pub usage_provided: bool,
    /// Completion tokens.
    pub output_tokens: Option<f64>,
}

/// One source content block preserved in model order for the details panel.
#[derive(Clone, PartialEq, Debug)]
pub struct TrajectorySourceBlock {
    /// The block type discriminant.
    pub block_type: String,
    /// The block's text content.
    pub content: String,
    /// Image attachment metadata, serialized as JSON for the image loader.
    pub attachment: Option<JsonValue>,
    /// Ordinary file metadata; never passed to the image loader.
    pub file: Option<JsonValue>,
    /// Tool call id, for tool-call blocks.
    pub call_id: Option<String>,
    /// Recorded tool name, for tool-call blocks.
    pub tool_name: Option<String>,
}

/// Data for one trajectory record. The TypeScript original extends HTML
/// attributes; the GPUI port keeps presentation on the view layer, so this is
/// the complete model half.
#[derive(Clone, PartialEq, Debug)]
pub struct TrajectoryCellProps {
    /// 1-based record index shown as `#N`.
    pub index: u32,
    /// Projection-stable identity when no single source event owns the record
    /// lifecycle.
    pub record_id: Option<String>,
    /// The record kind.
    pub kind: TrajectoryCellKind,
    /// Non-Markdown summary or prefix; CSS ellipsis when it overflows.
    pub text: String,
    /// Raw Markdown source converted into the single-line summary at its
    /// consumer.
    pub preview_markdown: Option<String>,
    /// Whether this user record opens a new model turn.
    pub opens_turn: bool,
    /// Source session-event seq for cross-record navigation.
    pub source_seq: Option<u64>,
    /// Producer role and name from a user-role message or context injection,
    /// as raw JSON.
    pub message_source: Option<JsonValue>,
    /// A separator-only anchor for an auxiliary request with no visible
    /// record.
    pub request_only: bool,
    /// Full request/message content for the details panel.
    pub input_detail: Option<String>,
    /// Complete system-prompt/tool-catalog state introduced by a SYSTEM
    /// record, as raw JSON.
    pub prompt_detail: Option<JsonValue>,
    /// Known prompt text without a loaded request config or tool catalog.
    pub system_prompt_detail: Option<String>,
    /// System-prompt/tool-catalog state replaced by a SYSTEM update, as raw
    /// JSON.
    pub previous_prompt_detail: Option<JsonValue>,
    /// Full assistant/tool result content for the details panel.
    pub output_detail: Option<String>,
    /// Committed result event used to inspect a live-only value.
    pub result_seq: Option<u64>,
    /// Full assistant reasoning content for the details panel.
    pub thinking_detail: Option<String>,
    /// Original message blocks in source order for the details panel.
    pub source_blocks: Option<Vec<TrajectorySourceBlock>>,
    /// Original tool result blocks in source order for the details panel.
    pub output_blocks: Option<Vec<TrajectorySourceBlock>>,
    /// Call-time model-visible tool schema for the details panel.
    pub schema_detail: Option<String>,
    /// Assistant-only timing and token facts for the details panel.
    pub assistant_metrics: Option<AssistantMetricDetail>,
    /// Tool-only result summary paired with the call in the same record.
    pub result: Option<String>,
    /// Raw Markdown source converted into the tool-result summary at its
    /// consumer.
    pub result_preview_markdown: Option<String>,
    /// Tool call id used to link message source blocks to tool records.
    pub call_id: Option<String>,
    /// Recorded tool name; independent of the display summary.
    pub tool_name: Option<String>,
    /// Failed operation or interrupted assistant output.
    pub is_error: bool,
    /// Own duration in seconds, or `None` when no duration is known.
    pub time_seconds: Option<f64>,
    /// Unix epoch milliseconds when this operation actually started, when
    /// known.
    pub started_at: Option<f64>,
    /// Message-only prompt token count.
    pub input: Option<f64>,
    /// Message-only input tokens served from a provider cache.
    pub cache_read: Option<f64>,
    /// Message-only input tokens written into a provider cache.
    pub cache_write: Option<f64>,
    /// Message-only completion token count.
    pub output: Option<f64>,
    /// Message-only reasoning token count.
    pub think: Option<f64>,
    /// Whether the legacy standalone cell renders its selection treatment.
    pub selected: bool,
}

impl TrajectoryCellProps {
    /// A cell carrying only the fields every record has; the builder methods
    /// mirror the TypeScript spread-site construction.
    pub fn new(index: u32, kind: TrajectoryCellKind, text: String) -> Self {
        Self {
            index,
            record_id: None,
            kind,
            text,
            preview_markdown: None,
            opens_turn: false,
            source_seq: None,
            message_source: None,
            request_only: false,
            input_detail: None,
            prompt_detail: None,
            system_prompt_detail: None,
            previous_prompt_detail: None,
            output_detail: None,
            result_seq: None,
            thinking_detail: None,
            source_blocks: None,
            output_blocks: None,
            schema_detail: None,
            assistant_metrics: None,
            result: None,
            result_preview_markdown: None,
            call_id: None,
            tool_name: None,
            is_error: false,
            time_seconds: None,
            started_at: None,
            input: None,
            cache_read: None,
            cache_write: None,
            output: None,
            think: None,
            selected: false,
        }
    }
}

/// Resolve the identity that survives prepending older projected records:
/// stable identity from the owning event or tool call, with a fixture
/// fallback.
pub fn trajectory_record_id(cell: &TrajectoryCellProps) -> String {
    if let Some(record_id) = &cell.record_id {
        return record_id.clone();
    }
    if let Some(call_id) = &cell.call_id {
        return format!("{}\u{0}call\u{0}{call_id}", cell.kind.as_str());
    }
    if let Some(source_seq) = cell.source_seq {
        return format!("{}\u{0}seq\u{0}{source_seq}", cell.kind.as_str());
    }
    format!("{}\u{0}index\u{0}{}", cell.kind.as_str(), cell.index)
}

/// Format a duration in milliseconds with thousands separators; `—` when
/// unknown, otherwise an integer-millisecond label.
pub fn format_duration_millis(
    milliseconds: Option<f64>,
    t: &crate::units::u132a::locales::Translator,
) -> String {
    let Some(milliseconds) = milliseconds else {
        return "—".to_string();
    };
    if !milliseconds.is_finite() {
        return "—".to_string();
    }
    let integer = format!("{}", milliseconds.round() as i64);
    t.t(
        "unit.milliseconds",
        &[("value", &thousands_separated(&integer))],
    )
}

/// Digits with thousands separators, matching the TypeScript
/// `\B(?=(\d{3})+(?!\d))` insertion.
fn thousands_separated(integer: &str) -> String {
    let (sign, digits) = integer
        .strip_prefix('-')
        .map_or(("", integer), |rest| ("-", rest));
    let mut out = String::new();
    for (index, ch) in digits.chars().enumerate() {
        let remaining = digits.len() - index;
        if index > 0 && remaining % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    format!("{sign}{out}")
}

/// Format an elapsed duration given in seconds as a millisecond label.
pub fn format_elapsed_seconds(
    seconds: Option<f64>,
    t: &crate::units::u132a::locales::Translator,
) -> String {
    format_duration_millis(seconds.map(|seconds| seconds * 1_000.0), t)
}
