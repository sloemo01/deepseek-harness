//! Platform-neutral data contract consumed by the statistics table rows.
//!
//! These types mirror `stats-contract.ts` as it is used by `StatsTable.tsx`.
//! They live in this unit while the neighboring folding/aggregation units are
//! still owned independently; integration can replace the duplicate vocabulary
//! with crate-wide shared types without changing behavior.

use dsh_prelude::serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Outcome of one older-history request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LoadOlderResult {
    #[serde(rename = "grew")]
    Grew,
    #[serde(rename = "exhausted")]
    Exhausted,
    #[serde(rename = "retry")]
    Retry,
}

/// Raster image formats accepted by the attachment path.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImageMediaType {
    #[default]
    #[serde(rename = "image/png")]
    Png,
    #[serde(rename = "image/jpeg")]
    Jpeg,
    #[serde(rename = "image/webp")]
    WebP,
    #[serde(rename = "image/gif")]
    Gif,
}

/// Input dimensions before normalization scaling.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageDimensions {
    pub width: u32,
    pub height: u32,
}

/// Durable, serializable reference to one immutable normalized image.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageAttachmentRef {
    pub attachment_id: String,
    pub media_type: ImageMediaType,
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_dimensions: Option<ImageDimensions>,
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
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsCall {
    pub call_id: String,
    pub seq: u64,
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
    /// Measured tool duration, or None while the result is missing.
    pub ms: Option<f64>,
    /// Wall-clock start of the call, for the non-overlapping tool-span union.
    pub started_at: Option<f64>,
    /// Wall-clock end of the call, present only after its result settled.
    pub ended_at: Option<f64>,
}

/// Tool call tally shown as one pill.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StatsToolCount {
    pub name: String,
    pub count: u64,
}

/// Measured metrics of one step.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsStepMetrics {
    pub turn: u64,
    pub step: u64,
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
    #[serde(default)]
    pub tools: Vec<StatsToolCount>,
    #[serde(default)]
    pub calls: Vec<StatsCall>,
    pub tool_output: Option<f64>,
    pub retries: u64,
    pub tool_errors: u64,
    pub answer: Option<String>,
    pub answer_body: Option<String>,
    pub answer_truncated: bool,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
    pub cache_hit: Option<f64>,
    pub wall: Option<f64>,
    pub tool_pending: u64,
    pub running: bool,
    pub interrupted: bool,
    pub aborted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttft_pending: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark: Option<StepMark>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(default)]
    pub images: Vec<ImageAttachmentRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close_kind: Option<String>,
}

/// Turn-level marker kind carried by some folded step states.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StepMark {
    #[serde(rename = "prompt")]
    Prompt,
    #[serde(rename = "end")]
    End,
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

/// System-message operation surfaced by a synthetic event row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SurfaceOp {
    #[serde(rename = "append")]
    Append,
    #[serde(rename = "replace")]
    Replace,
    #[serde(rename = "clear")]
    Clear,
}

/// One synthetic event row: request admission, prompt/tool changes, or a model-free prune.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsEventMetrics {
    pub kind: StatsEventKind,
    pub turn: Option<u64>,
    pub step: Option<u64>,
    pub time: f64,
    pub reason: Option<String>,
    pub series: bool,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub tool_count: Option<u64>,
    pub surface_op: Option<SurfaceOp>,
    pub chars: Option<f64>,
    #[serde(default)]
    pub added: Vec<String>,
    #[serde(default)]
    pub removed: Vec<String>,
    pub shadowed_tokens: Option<f64>,
    pub status: Option<String>,
    pub retry: Option<u64>,
    pub delay_ms: Option<f64>,
    pub error: Option<String>,
    pub label: Option<String>,
}

impl Default for StatsEventMetrics {
    fn default() -> Self {
        Self {
            kind: StatsEventKind::RequestHeader,
            turn: None,
            step: None,
            time: 0.0,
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
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsCompactionMetrics {
    pub compaction_id: String,
    pub turn: Option<u64>,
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

/// Aggregate of one turn.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsTurnMetrics {
    pub turn: u64,
    #[serde(default)]
    pub steps: Vec<StatsStepMetrics>,
    pub start_time: Option<f64>,
    pub context: Option<f64>,
    pub ttft: Option<f64>,
    pub ttft_pending: u64,
    pub model: Option<f64>,
    pub model_pending: u64,
    pub decode: Option<f64>,
    pub tps: Option<f64>,
    pub output: Option<f64>,
    pub tool: Option<f64>,
    /// Union of the turn's step tool spans; steps never overlap.
    pub tool_wall: Option<f64>,
    pub tool_pending: u64,
    #[serde(default)]
    pub tools: Vec<StatsToolCount>,
    pub cache_hit: Option<f64>,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
    /// Prompt tokens summed across the steps that reported usage.
    pub cache_context: Option<f64>,
    pub retries: u64,
    pub tool_errors: u64,
    pub tool_output: f64,
    pub last_step_wall: Option<f64>,
    pub running: bool,
    pub interrupted: bool,
    pub aborted: bool,
    pub wall: Option<f64>,
    #[serde(default)]
    pub compactions: Vec<StatsCompactionMetrics>,
    #[serde(default)]
    pub events: Vec<StatsEventMetrics>,
    pub prompt: Option<String>,
    #[serde(default)]
    pub prompt_images: Vec<ImageAttachmentRef>,
    pub prompt_source: Option<String>,
    pub prompt_sender: Option<String>,
    pub answer: Option<String>,
}

/// Snapshot published to the view component.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsSnapshot {
    #[serde(default)]
    pub turns: Vec<StatsTurnMetrics>,
    pub step_count: u64,
}

/// How a turn or window aggregates prompt sizes: final prompt or cumulative processing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContextMode {
    #[default]
    #[serde(rename = "latest")]
    Latest,
    #[serde(rename = "cumulative")]
    Cumulative,
}

/// Totals over the turns loaded in the current window.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsTotals {
    pub turn_count: u64,
    pub step_count: u64,
    pub context: Option<f64>,
    pub output: Option<f64>,
    pub cache_hit: Option<f64>,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
    pub cache_context: Option<f64>,
    pub ttft: Option<f64>,
    pub ttft_pending: u64,
    pub model: Option<f64>,
    pub model_pending: u64,
    pub tps: Option<f64>,
    pub tool: Option<f64>,
    pub tool_pending: u64,
    pub tool_wall: Option<f64>,
    pub wall: Option<f64>,
}

/// Context of one turn under the selected basis.
pub fn turn_context(turn: &StatsTurnMetrics, mode: ContextMode) -> Option<f64> {
    if mode == ContextMode::Latest {
        return turn.context;
    }
    let mut sum = 0.0;
    let mut measured = false;
    for step in &turn.steps {
        if let Some(context) = finite(step.context) {
            sum += context;
            measured = true;
        }
    }
    measured.then_some(sum)
}

/// Numeric columns in table order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum NumericColumn {
    #[serde(rename = "context")]
    Context,
    #[serde(rename = "output")]
    Output,
    #[serde(rename = "cache")]
    Cache,
    #[serde(rename = "ttft")]
    Ttft,
    #[serde(rename = "model")]
    Model,
    #[serde(rename = "tps")]
    Tps,
    #[serde(rename = "tool")]
    Tool,
}

/// Numeric columns in table order.
pub const COLUMNS: [NumericColumn; 7] = [
    NumericColumn::Context,
    NumericColumn::Output,
    NumericColumn::Cache,
    NumericColumn::Ttft,
    NumericColumn::Model,
    NumericColumn::Tps,
    NumericColumn::Tool,
];

/// Column count of the scope, prompt, did, numeric, and time columns.
pub const TOTAL_COLUMNS: usize = COLUMNS.len() + 4;

/// Fields both row kinds expose to the numeric column helpers.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MetricsValues {
    pub context: Option<f64>,
    pub output: Option<f64>,
    pub cache_hit: Option<f64>,
    pub ttft: Option<f64>,
    pub model: Option<f64>,
    pub tps: Option<f64>,
    pub tool: Option<f64>,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
    /// Weighted prompt denominator of a turn's cache rate; step rows use `context`.
    pub cache_context: Option<f64>,
    pub ttft_pending: Option<u64>,
    pub model_pending: Option<u64>,
    pub tool_pending: Option<u64>,
}

impl From<&StatsStepMetrics> for MetricsValues {
    fn from(step: &StatsStepMetrics) -> Self {
        Self {
            context: step.context,
            output: step.output,
            cache_hit: step.cache_hit,
            ttft: step.ttft,
            model: step.model,
            tps: step.tps,
            tool: step.tool,
            cache_read: step.cache_read,
            cache_write: step.cache_write,
            cache_context: step.context,
            ttft_pending: step.ttft_pending,
            model_pending: None,
            tool_pending: Some(step.tool_pending),
        }
    }
}

impl From<&StatsTurnMetrics> for MetricsValues {
    fn from(turn: &StatsTurnMetrics) -> Self {
        Self {
            context: turn.context,
            output: turn.output,
            cache_hit: turn.cache_hit,
            ttft: turn.ttft,
            model: turn.model,
            tps: turn.tps,
            tool: turn.tool,
            cache_read: turn.cache_read,
            cache_write: turn.cache_write,
            cache_context: turn.cache_context,
            ttft_pending: Some(turn.ttft_pending),
            model_pending: Some(turn.model_pending),
            tool_pending: Some(turn.tool_pending),
        }
    }
}

impl From<&StatsTotals> for MetricsValues {
    fn from(totals: &StatsTotals) -> Self {
        Self {
            context: totals.context,
            output: totals.output,
            cache_hit: totals.cache_hit,
            ttft: totals.ttft,
            model: totals.model,
            tps: totals.tps,
            tool: totals.tool,
            cache_read: totals.cache_read,
            cache_write: totals.cache_write,
            cache_context: totals.cache_context,
            ttft_pending: Some(totals.ttft_pending),
            model_pending: Some(totals.model_pending),
            tool_pending: Some(totals.tool_pending),
        }
    }
}

/// Fields the scope markers read from a turn or step row.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScopeState {
    pub running: bool,
    pub interrupted: bool,
    pub aborted: bool,
    pub retries: u64,
    pub cache_hit: Option<f64>,
}

impl From<&StatsStepMetrics> for ScopeState {
    fn from(step: &StatsStepMetrics) -> Self {
        Self {
            running: step.running,
            interrupted: step.interrupted,
            aborted: step.aborted,
            retries: step.retries,
            cache_hit: step.cache_hit,
        }
    }
}

impl From<&StatsTurnMetrics> for ScopeState {
    fn from(turn: &StatsTurnMetrics) -> Self {
        Self {
            running: turn.running,
            interrupted: turn.interrupted,
            aborted: turn.aborted,
            retries: turn.retries,
            cache_hit: turn.cache_hit,
        }
    }
}

/// Fields the time-composition bar reads from a turn or step row.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TimeState {
    pub running: bool,
    pub start_time: Option<f64>,
    pub wall: Option<f64>,
    pub ttft: Option<f64>,
    pub model: Option<f64>,
    pub tool: Option<f64>,
    /// Non-overlapping union of the paired tool calls; the bar prefers it over `tool`.
    pub tool_wall: Option<f64>,
}

impl From<&StatsStepMetrics> for TimeState {
    fn from(step: &StatsStepMetrics) -> Self {
        Self {
            running: step.running,
            start_time: step.start_time,
            wall: step.wall,
            ttft: step.ttft,
            model: step.model,
            tool: step.tool,
            tool_wall: step.tool_wall,
        }
    }
}

impl From<&StatsTurnMetrics> for TimeState {
    fn from(turn: &StatsTurnMetrics) -> Self {
        Self {
            running: turn.running,
            start_time: turn.start_time,
            wall: turn.wall,
            ttft: turn.ttft,
            model: turn.model,
            tool: turn.tool,
            tool_wall: turn.tool_wall,
        }
    }
}

/// Text and tooltip of one numeric cell.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CellText {
    pub text: String,
    pub title: String,
}

/// One numeric cell with its column name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MetricCell {
    pub name: NumericColumn,
    pub text: String,
    pub title: String,
}

/// Open/closed default for turns the user never toggled explicitly.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ViewMode {
    #[default]
    #[serde(rename = "newest")]
    Newest,
    #[serde(rename = "all")]
    All,
    #[serde(rename = "none")]
    None,
}

/// Step-list slice mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StepListMode {
    #[serde(rename = "tail")]
    Tail,
    #[serde(rename = "all")]
    All,
}

/// Step-list presentation of one turn: newest slice or all steps, plus filters.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StepViewState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<StepListMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
    #[serde(default)]
    pub open: BTreeMap<u64, bool>,
    #[serde(default)]
    pub raw: BTreeMap<String, bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrap: Option<bool>,
}

/// Empty per-turn step state, shared so unexpanded turns allocate nothing.
pub static EMPTY_STEP_VIEW: StepViewState = StepViewState {
    mode: None,
    filter: None,
    open: BTreeMap::new(),
    raw: BTreeMap::new(),
    wrap: None,
};

/// Component-local table state: turn folds and per-turn step state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewState {
    pub mode: ViewMode,
    #[serde(default)]
    pub open_turns: BTreeMap<u64, bool>,
    #[serde(default)]
    pub step_views: BTreeMap<u64, StepViewState>,
    pub show_totals: bool,
    pub show_events: bool,
    pub show_context_delta: bool,
    pub context_mode: ContextMode,
}

impl Default for ViewState {
    fn default() -> Self {
        create_view_state()
    }
}

/// Fresh table state: follow the newest turn's open default.
pub fn create_view_state() -> ViewState {
    ViewState {
        mode: ViewMode::Newest,
        open_turns: BTreeMap::new(),
        step_views: BTreeMap::new(),
        show_totals: false,
        show_events: false,
        show_context_delta: false,
        context_mode: ContextMode::Latest,
    }
}

/// Patch to one turn's step-list controls.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StepViewPatch {
    pub mode: Option<Option<StepListMode>>,
    pub filter: Option<Option<String>>,
    pub open: Option<BTreeMap<u64, bool>>,
    pub raw: Option<BTreeMap<String, bool>>,
    pub wrap: Option<bool>,
}

impl StepViewState {
    /// Apply a TypeScript-style partial patch: present fields replace the old value.
    pub fn patched(&self, patch: &StepViewPatch) -> Self {
        let mut next = self.clone();
        if let Some(mode) = &patch.mode {
            next.mode = *mode;
        }
        if let Some(filter) = &patch.filter {
            next.filter = filter.clone();
        }
        if let Some(open) = &patch.open {
            next.open = open.clone();
        }
        if let Some(raw) = &patch.raw {
            next.raw = raw.clone();
        }
        if let Some(wrap) = patch.wrap {
            next.wrap = Some(wrap);
        }
        next
    }
}

/// Prompt image shown by the full-size lightbox.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LightboxImage {
    pub src: String,
    pub alt: String,
}

/// Load state of one preview thumbnail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImageLoad {
    Loading,
    Failed,
    Ready { src: String },
}

/// Return the finite numeric value, or None for the TypeScript non-number cases.
pub fn finite(value: Option<f64>) -> Option<f64> {
    value.filter(|number| number.is_finite())
}
