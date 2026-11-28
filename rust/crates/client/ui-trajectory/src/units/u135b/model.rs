//! Presentation-free trajectory table behavior, ported from the model half of
//! `packages/client/ui-trajectory/src/client/TrajectoryTable.tsx`.

use std::collections::{HashMap, HashSet};

use dsh_prelude::chrono::{DateTime, Local};
use dsh_prelude::serde_json::Value as JsonValue;

use crate::units::u132a::code_program::{code_program, is_program_tool};
use crate::units::u132a::copy_codes::COMPACTION_INTERRUPTED_ERROR;
use crate::units::u132a::locales::Translator;
use crate::units::u132a::model::TrajectoryTurnModel;
use crate::units::u132a::preview::trajectory_preview_text;
use crate::units::u132a::types::{
    AssistantMetricDetail, TrajectoryCellKind, TrajectoryCellProps, TrajectorySourceBlock,
    trajectory_record_id,
};
use crate::units::u132a::virtual_rows::CollapsedSummaryKind;

pub const BOTTOM_FOLLOW_THRESHOLD_PX: f32 = 2.0;
pub const OLDER_LOAD_THRESHOLD_PX: f32 = 48.0;
pub const HISTORY_LOAD_ROW_HEIGHT_PX: f32 = 30.0;
pub const VIRTUALIZATION_THRESHOLD: usize = 100;
pub const VIRTUAL_OVERSCAN_ROWS: usize = 12;
pub const VIRTUAL_INITIAL_VIEWPORT_HEIGHT_PX: f32 = 600.0;

pub const DETAILS_MIN_WIDTH: f32 = 320.0;
pub const DETAILS_MAX_WIDTH: f32 = 720.0;
pub const TABLE_MIN_WIDTH: f32 = 280.0;
pub const DETAILS_RESIZE_STEP: f32 = 16.0;
pub const TOOL_REQUEST_SHARE: f32 = 0.58;
pub const TOOL_REQUEST_MIN_WIDTH: f32 = 180.0;
pub const TOOL_REQUEST_MAX_WIDTH: f32 = 480.0;
pub const DEFAULT_TOOL_REQUEST_SHARE: f32 = 0.36;
pub const DEFAULT_TOOL_REQUEST_OFFSET: f32 = 56.0;

/// One flattened ledger row before streaming replacement or virtualization.
#[derive(Clone, PartialEq, Debug)]
pub struct TableRecord {
    pub turn: Option<u32>,
    pub section: usize,
    pub group: String,
    pub group_start: bool,
    pub turn_start: bool,
    pub cell: TrajectoryCellProps,
    pub turn_end: bool,
    pub collapsed_summary: Option<String>,
    pub collapsed_summary_kind: Option<CollapsedSummaryKind>,
}

impl TableRecord {
    pub fn new(
        turn: Option<u32>,
        section: usize,
        group: String,
        group_start: bool,
        turn_start: bool,
        cell: TrajectoryCellProps,
    ) -> Self {
        Self {
            turn,
            section,
            group,
            group_start,
            turn_start,
            cell,
            turn_end: false,
            collapsed_summary: None,
            collapsed_summary_kind: None,
        }
    }
}

/// Inspector tab discriminant. Strings match the TypeScript DOM ids.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum DetailTab {
    SystemPrompt,
    Tools,
    Overview,
    Rendered,
    Raw,
    Source,
    Input,
    Output,
    Schema,
    Options,
    Usage,
    Timing,
    Diff,
}

impl DetailTab {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SystemPrompt => "system-prompt",
            Self::Tools => "tools",
            Self::Overview => "overview",
            Self::Rendered => "rendered",
            Self::Raw => "raw",
            Self::Source => "source",
            Self::Input => "input",
            Self::Output => "output",
            Self::Schema => "schema",
            Self::Options => "options",
            Self::Usage => "usage",
            Self::Timing => "timing",
            Self::Diff => "diff",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RecordState {
    Complete,
    Running,
    Error,
}

impl RecordState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Running => "running",
            Self::Error => "error",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DetailTabItem {
    pub id: DetailTab,
    pub label_key: &'static str,
}

pub const SYSTEM_PROMPT_TABS: &[DetailTabItem] = &[
    DetailTabItem {
        id: DetailTab::SystemPrompt,
        label_key: "tab.systemPrompt",
    },
    DetailTabItem {
        id: DetailTab::Tools,
        label_key: "tab.tools",
    },
];
pub const SYSTEM_UPDATE_TABS: &[DetailTabItem] = &[
    DetailTabItem {
        id: DetailTab::Diff,
        label_key: "tab.diff",
    },
    DetailTabItem {
        id: DetailTab::SystemPrompt,
        label_key: "tab.systemPrompt",
    },
    DetailTabItem {
        id: DetailTab::Tools,
        label_key: "tab.tools",
    },
];
pub const REQUEST_TABS: &[DetailTabItem] = &[
    DetailTabItem {
        id: DetailTab::Overview,
        label_key: "tab.summary",
    },
    DetailTabItem {
        id: DetailTab::Options,
        label_key: "tab.options",
    },
    DetailTabItem {
        id: DetailTab::Usage,
        label_key: "tab.usage",
    },
    DetailTabItem {
        id: DetailTab::Timing,
        label_key: "tab.timing",
    },
];

#[derive(Clone, Default, PartialEq, Debug)]
pub struct ParentRecords {
    pub message: Option<Box<TableRecord>>,
    pub tool: Option<Box<TableRecord>>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ToolCallTextParts {
    pub program: bool,
    pub name: String,
    pub args: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct SelectedRequest {
    pub identity: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct DetailsResizeDrag {
    pub pointer_id: i32,
    pub start_x: f32,
    pub start_width: f32,
    pub split_width: f32,
    pub start_tool_request_offset: f32,
}

/// Disjoint provider token buckets for one request or a session prefix.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct TrajectoryUsage {
    pub input: Option<f64>,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
    pub output: Option<f64>,
    pub reasoning: Option<f64>,
}

/// Purpose-discriminated request identity paired with its session-global number.
#[derive(Clone, PartialEq, Debug)]
pub struct TrajectoryRequestNumber {
    /// Assistant when absent in TypeScript; compaction requires an anchor seq.
    pub purpose: RequestPurpose,
    pub seq: Option<u64>,
    pub turn: Option<u32>,
    pub step: u32,
    pub group: String,
    pub number: u32,
    pub status: Option<RecordState>,
    pub started_at: Option<f64>,
    pub completed_at: Option<f64>,
    pub error: Option<String>,
    pub error_code: Option<String>,
    pub retry: Option<u32>,
    pub max_retries: Option<u32>,
    pub retry_delay_ms: Option<f64>,
    pub result_seq: Option<u64>,
    pub provider: Option<String>,
    pub model: Option<String>,
    /// Cross-lane assistant request config, kept as the exact JSON wire shape.
    pub request_config: Option<JsonValue>,
    pub usage: Option<TrajectoryUsage>,
    pub cumulative_usage: Option<TrajectoryUsage>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RequestPurpose {
    Assistant,
    Compaction,
}

impl Default for RequestPurpose {
    fn default() -> Self {
        Self::Assistant
    }
}

impl TrajectoryRequestNumber {
    pub fn assistant(turn: u32, step: u32, group: String, number: u32) -> Self {
        Self {
            purpose: RequestPurpose::Assistant,
            seq: None,
            turn: Some(turn),
            step,
            group,
            number,
            status: None,
            started_at: None,
            completed_at: None,
            error: None,
            error_code: None,
            retry: None,
            max_retries: None,
            retry_delay_ms: None,
            result_seq: None,
            provider: None,
            model: None,
            request_config: None,
            usage: None,
            cumulative_usage: None,
        }
    }

    pub fn compaction(seq: u64, turn: Option<u32>, group: String, number: u32) -> Self {
        Self {
            purpose: RequestPurpose::Compaction,
            seq: Some(seq),
            turn,
            step: 0,
            ..Self::assistant(turn.unwrap_or(0), 0, group, number)
        }
    }
}

fn nonempty(value: Option<&String>) -> bool {
    value.is_some_and(|value| !value.is_empty())
}

fn js_number(value: f64) -> String {
    if value.is_finite() && value.fract() == 0.0 && value.abs() < 9.007_199_254_740_992e15 {
        return format!("{}", value as i64);
    }
    let mut text = format!("{value}");
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    text
}

/// `clampDetailsWidth`: details stay inside 320..720px and leave a 280px table.
pub fn clamp_details_width(width: f32, split_width: f32) -> f32 {
    let max_width = DETAILS_MIN_WIDTH.max(DETAILS_MAX_WIDTH.min(split_width - TABLE_MIN_WIDTH));
    width.clamp(DETAILS_MIN_WIDTH, max_width).round()
}

/// Default request/result split inside a tool row.
pub fn default_tool_request_width(split_width: f32) -> f32 {
    (split_width * DEFAULT_TOOL_REQUEST_SHARE - DEFAULT_TOOL_REQUEST_OFFSET)
        .clamp(TOOL_REQUEST_MIN_WIDTH, TOOL_REQUEST_MAX_WIDTH)
}

/// Inspector-local duration formatting: integer milliseconds below one second,
/// fixed decimal seconds otherwise.
pub fn format_duration_ms(milliseconds: f64, t: &Translator) -> String {
    if milliseconds < 1_000.0 {
        return t.t(
            "unit.milliseconds",
            &[("value", &js_number(milliseconds.round()))],
        );
    }
    let digits = if milliseconds < 10_000.0 { 2 } else { 1 };
    t.t(
        "unit.seconds",
        &[("value", &format!("{:.digits$}", milliseconds / 1_000.0))],
    )
}

/// Local timestamp formatting (`YYYY-MM-DD HH:mm:ss.SSS`) exactly as `Date` getters.
pub fn format_started_at(timestamp: Option<f64>, t: &Translator) -> String {
    let Some(timestamp) = timestamp else {
        return t.t("timing.notAvailable", &[]);
    };
    if !timestamp.is_finite() {
        return t.t("timing.notAvailable", &[]);
    }
    let Some(utc) = DateTime::from_timestamp_millis(timestamp.round() as i64) else {
        return t.t("timing.notAvailable", &[]);
    };
    utc.with_timezone(&Local)
        .format("%Y-%m-%d %H:%M:%S%.3f")
        .to_string()
}

pub fn total_time(metrics: &AssistantMetricDetail, t: &Translator) -> String {
    if !metrics.timing_recorded {
        return t.t("timing.notRecorded", &[]);
    }
    let Some(start) = metrics.step_start_time else {
        return t.t("timing.stepStartUnavailable", &[]);
    };
    let Some(completed) = metrics.completed_time else {
        return t.t("status.pending", &[]);
    };
    format_duration_ms((completed - start).max(0.0), t)
}

pub fn ttft(metrics: &AssistantMetricDetail, t: &Translator) -> String {
    if !metrics.timing_recorded {
        return t.t("timing.notRecorded", &[]);
    }
    let Some(start) = metrics.step_start_time else {
        return t.t("timing.stepStartUnavailable", &[]);
    };
    let Some(first) = metrics.first_token_time else {
        return t.t("timing.firstTokenUnavailable", &[]);
    };
    format_duration_ms((first - start).max(0.0), t)
}

pub fn generation_time(metrics: &AssistantMetricDetail, t: &Translator) -> String {
    if !metrics.timing_recorded || metrics.first_token_time.is_none() {
        return t.t("timing.firstTokenUnavailable", &[]);
    }
    let first = metrics.first_token_time.unwrap_or_default();
    let Some(completed) = metrics.completed_time else {
        return t.t("status.pending", &[]);
    };
    format_duration_ms((completed - first).max(0.0), t)
}

pub fn throughput(metrics: &AssistantMetricDetail, t: &Translator) -> String {
    if !metrics.usage_provided {
        return t.t("timing.usageUnavailable", &[]);
    }
    let Some(output_tokens) = metrics.output_tokens else {
        return t.t("timing.outputTokensUnavailable", &[]);
    };
    if !metrics.timing_recorded || metrics.first_token_time.is_none() {
        return t.t("timing.firstTokenUnavailable", &[]);
    }
    let first = metrics.first_token_time.unwrap_or_default();
    let Some(completed) = metrics.completed_time else {
        return t.t("status.pending", &[]);
    };
    let generation_seconds = (completed - first) / 1_000.0;
    if generation_seconds <= 0.0 {
        return t.t("timing.durationTooShort", &[]);
    }
    t.t(
        "unit.tokensPerSecond",
        &[(
            "value",
            &format!("{:.1}", output_tokens / generation_seconds),
        )],
    )
}

/// Expand the turn/group tree in display order while calculating the structural
/// turn-start/end and group-start flags consumed by row chrome.
pub fn flatten_records(turns: &[TrajectoryTurnModel]) -> Vec<TableRecord> {
    let mut out = Vec::new();
    for (section, turn) in turns.iter().enumerate() {
        let mut first_in_section = true;
        let start = out.len();
        for group in &turn.groups {
            for (index, cell) in group.cells.iter().enumerate() {
                let turn_start = first_in_section
                    && !cell.request_only
                    && cell.kind != TrajectoryCellKind::System
                    && (cell.kind != TrajectoryCellKind::Compacted || turn.turn.is_none());
                if turn_start {
                    first_in_section = false;
                }
                out.push(TableRecord::new(
                    turn.turn,
                    section,
                    group.title.clone(),
                    index == 0,
                    turn_start,
                    cell.clone(),
                ));
            }
        }
        if out.len() > start {
            let last = out.len() - 1;
            out[last].turn_end = true;
        }
    }
    out
}

/// Search filtering removes request-only separators and recomputes local
/// structural flags so filtered sections still have correct rails and labels.
pub fn filter_records(records: &[TableRecord], matches: &HashSet<u32>) -> Vec<TableRecord> {
    let mut filtered: Vec<TableRecord> = records
        .iter()
        .filter(|record| !record.cell.request_only && matches.contains(&record.cell.index))
        .cloned()
        .map(|mut record| {
            record.group_start = false;
            record.turn_start = false;
            record.turn_end = false;
            record
        })
        .collect();
    let mut started_sections = HashSet::new();
    for index in 0..filtered.len() {
        let previous = index
            .checked_sub(1)
            .and_then(|previous| filtered.get(previous));
        let next_section = filtered.get(index + 1).map(|next| next.section);
        let (section, group) = (filtered[index].section, filtered[index].group.clone());
        filtered[index].group_start =
            previous.is_none_or(|previous| previous.section != section || previous.group != group);
        let kind = filtered[index].cell.kind;
        let turn = filtered[index].turn;
        filtered[index].turn_start = !started_sections.contains(&section)
            && kind != TrajectoryCellKind::System
            && (kind != TrajectoryCellKind::Compacted || turn.is_none());
        if filtered[index].turn_start {
            started_sections.insert(section);
        }
        filtered[index].turn_end = next_section != Some(section);
    }
    filtered
}

pub fn request_key(turn: Option<u32>, group: &str) -> String {
    match turn {
        Some(turn) => format!("{turn}\0{group}"),
        None => format!("null\0{group}"),
    }
}

pub fn request_identity(request: &TrajectoryRequestNumber) -> String {
    match request.purpose {
        RequestPurpose::Compaction => {
            format!("compaction\0{}", request.seq.unwrap_or_default())
        }
        RequestPurpose::Assistant => {
            format!(
                "assistant\0{}\0{}",
                request.turn.unwrap_or_default(),
                request.step
            )
        }
    }
}

/// First non-input record in each known request group receives the boundary dot.
pub fn index_request_boundaries(
    records: &[TableRecord],
    request_groups: &HashSet<String>,
) -> HashMap<String, u32> {
    let mut boundaries = HashMap::new();
    for record in records {
        let key = request_key(record.turn, &record.group);
        if !request_groups.contains(&key) || boundaries.contains_key(&key) {
            continue;
        }
        if matches!(
            record.cell.kind,
            TrajectoryCellKind::User | TrajectoryCellKind::Context | TrajectoryCellKind::System
        ) {
            continue;
        }
        boundaries.insert(key, record.cell.index);
    }
    boundaries
}

pub fn section_label(turn: Option<u32>, t: &Translator) -> String {
    match turn {
        None => t.t("section.betweenTurns", &[]),
        Some(turn) => t.t("turn.label", &[("turn", &turn.to_string())]),
    }
}

pub fn index_request_numbers(
    session_numbers: Option<&[TrajectoryRequestNumber]>,
) -> HashMap<String, u32> {
    let mut numbers = HashMap::new();
    for request in session_numbers.unwrap_or(&[]) {
        numbers.insert(request_key(request.turn, &request.group), request.number);
    }
    numbers
}

/// Horizontal offsets for coincident boundary markers, reset at group starts.
pub fn index_request_boundary_runs(
    records: &[TableRecord],
    request_groups: &HashSet<String>,
) -> HashMap<u32, usize> {
    let mut indexes = HashMap::new();
    let mut run_length = 0usize;
    for record in records {
        if record.cell.request_only {
            indexes.insert(record.cell.index, run_length);
            run_length += 1;
            continue;
        }
        if run_length > 0
            && record.group_start
            && request_groups.contains(&request_key(record.turn, &record.group))
        {
            indexes.insert(record.cell.index, run_length);
        }
        run_length = 0;
    }
    indexes
}

/// Compact one folded turn as localized step/tool counts over rows after its first row.
pub fn summarize_turn(
    records: &[TableRecord],
    request_groups: &HashSet<String>,
    t: &Translator,
) -> String {
    let steps = records
        .iter()
        .map(|record| request_key(record.turn, &record.group))
        .filter(|key| request_groups.contains(key))
        .collect::<HashSet<_>>()
        .len();
    let tool_calls = records
        .iter()
        .filter(|record| {
            matches!(
                record.cell.kind,
                TrajectoryCellKind::Tool | TrajectoryCellKind::Subtool
            )
        })
        .count();
    let step_key = if steps == 1 {
        "summary.steps.one"
    } else {
        "summary.steps.other"
    };
    let tool_key = if tool_calls == 1 {
        "summary.toolCalls.one"
    } else {
        "summary.toolCalls.other"
    };
    format!(
        "{} · {}",
        t.t(step_key, &[("count", &steps.to_string())]),
        t.t(tool_key, &[("count", &tool_calls.to_string())])
    )
}

/// Fold all content records of collapsed turns after their first visible row.
pub fn collapse_turn_records(
    records: &[TableRecord],
    collapsed_turns: &HashSet<u32>,
    request_groups: &HashSet<String>,
    t: &Translator,
) -> Vec<TableRecord> {
    let mut records_by_turn: HashMap<u32, Vec<TableRecord>> = HashMap::new();
    for record in records {
        if let Some(turn) = record.turn {
            records_by_turn
                .entry(turn)
                .or_default()
                .push(record.clone());
        }
    }
    let mut out = Vec::new();
    for record in records {
        let Some(turn) = record.turn else {
            out.push(record.clone());
            continue;
        };
        if !collapsed_turns.contains(&turn) {
            out.push(record.clone());
            continue;
        }
        if record.cell.request_only || record.cell.kind == TrajectoryCellKind::System {
            out.push(record.clone());
            continue;
        }
        let turn_records = records_by_turn
            .get(&turn)
            .cloned()
            .unwrap_or_else(|| vec![record.clone()]);
        let content_records: Vec<TableRecord> = turn_records
            .iter()
            .filter(|candidate| {
                !candidate.cell.request_only && candidate.cell.kind != TrajectoryCellKind::System
            })
            .cloned()
            .collect();
        if content_records.len() <= 1 {
            out.push(record.clone());
            continue;
        }
        if content_records.first().map(|first| first.cell.index) != Some(record.cell.index) {
            continue;
        }
        let mut first = record.clone();
        first.turn_end = false;
        out.push(first);
        let mut summary = record.clone();
        summary.group_start = false;
        summary.turn_start = false;
        summary.turn_end = true;
        summary.collapsed_summary = Some(summarize_turn(&content_records[1..], request_groups, t));
        summary.collapsed_summary_kind = Some(CollapsedSummaryKind::Turn);
        out.push(summary);
    }
    out
}

/// Tool rows immediately following an assistant record.
pub fn assistant_tool_calls(records: &[TableRecord], assistant_index: u32) -> Vec<TableRecord> {
    let Some(at) = records
        .iter()
        .position(|record| record.cell.index == assistant_index)
    else {
        return Vec::new();
    };
    if records[at].cell.kind != TrajectoryCellKind::Message {
        return Vec::new();
    }
    let mut calls = Vec::new();
    for record in &records[at + 1..] {
        if !matches!(
            record.cell.kind,
            TrajectoryCellKind::Tool | TrajectoryCellKind::Subtool
        ) {
            break;
        }
        calls.push(record.clone());
    }
    calls
}

/// `N tool calls · name, other-name`, with unique names split at the display separator.
pub fn summarize_calls(records: &[TableRecord], t: &Translator) -> String {
    let mut names = Vec::<String>::new();
    for record in records {
        let text = &record.cell.text;
        let name = text
            .split_once(" · ")
            .map_or(text.as_str(), |(name, _)| name);
        if !name.is_empty() && !names.iter().any(|candidate| candidate == name) {
            names.push(name.to_string());
        }
    }
    let count = records.len();
    let key = if count == 1 {
        "summary.toolCalls.one"
    } else {
        "summary.toolCalls.other"
    };
    let summary = t.t(key, &[("count", &count.to_string())]);
    if names.is_empty() {
        summary
    } else {
        format!("{} · {}", summary, names.join(", "))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CallCollapseKind {
    Assistant,
    Tool,
}

/// Fold assistant tool calls or direct subcalls behind their collapsed parent.
pub fn collapse_call_records(
    records: &[TableRecord],
    collapsed_ids: &HashSet<String>,
    kind: CallCollapseKind,
    t: &Translator,
) -> Vec<TableRecord> {
    let parent_kind = match kind {
        CallCollapseKind::Assistant => TrajectoryCellKind::Message,
        CallCollapseKind::Tool => TrajectoryCellKind::Tool,
    };
    let mut out: Vec<TableRecord> = Vec::new();
    let mut i = 0usize;
    while i < records.len() {
        let record = records[i].clone();
        out.push(record.clone());
        if record.collapsed_summary.is_some()
            || record.cell.kind != parent_kind
            || !collapsed_ids.contains(&trajectory_record_id(&record.cell))
        {
            i += 1;
            continue;
        }
        let mut calls = Vec::new();
        let mut j = i + 1;
        while j < records.len() {
            let candidate = &records[j];
            if candidate.collapsed_summary.is_some()
                || !matches!(
                    candidate.cell.kind,
                    TrajectoryCellKind::Tool | TrajectoryCellKind::Subtool
                )
                || (kind == CallCollapseKind::Tool
                    && candidate.cell.kind != TrajectoryCellKind::Subtool)
            {
                break;
            }
            calls.push(candidate.clone());
            j += 1;
        }
        if calls.is_empty() {
            i += 1;
            continue;
        }
        let turn_end = calls.last().is_some_and(|last| last.turn_end);
        if let Some(parent) = out.last_mut() {
            parent.turn_end = false;
        }
        let mut summary = record;
        summary.group_start = false;
        summary.turn_start = false;
        summary.turn_end = turn_end;
        summary.collapsed_summary = Some(summarize_calls(&calls, t));
        summary.collapsed_summary_kind = Some(match kind {
            CallCollapseKind::Assistant => CollapsedSummaryKind::Assistant,
            CallCollapseKind::Tool => CollapsedSummaryKind::Tool,
        });
        out.push(summary);
        i += calls.len() + 1;
    }
    out
}

pub fn state_of(record: &TableRecord) -> RecordState {
    if record.cell.is_error {
        return RecordState::Error;
    }
    if record.cell.kind == TrajectoryCellKind::Compacted && record.cell.time_seconds.is_none() {
        return RecordState::Running;
    }
    if record
        .cell
        .assistant_metrics
        .as_ref()
        .is_some_and(|metrics| metrics.completed_time.is_none())
    {
        return RecordState::Running;
    }
    if matches!(
        record.cell.kind,
        TrajectoryCellKind::Tool | TrajectoryCellKind::Subtool
    ) && record.cell.output_detail.is_none()
    {
        return RecordState::Running;
    }
    RecordState::Complete
}

pub fn status_label(state: RecordState, t: &Translator) -> String {
    match state {
        RecordState::Error => t.t("status.failed", &[]),
        RecordState::Running => t.t("status.pending", &[]),
        RecordState::Complete => t.t("status.completed", &[]),
    }
}

/// Stable error-code sanitization happens before display: AUTH and the durable
/// compaction interruption code are localized, other text is preserved verbatim.
pub fn request_error_message(
    error: Option<&str>,
    error_code: Option<&str>,
    t: &Translator,
) -> Option<String> {
    if error_code == Some("AUTH") {
        return Some(t.t("details.failure.auth", &[]));
    }
    if error == Some(COMPACTION_INTERRUPTED_ERROR) {
        return Some(t.t("layout.compactionInterrupted", &[]));
    }
    error.map(str::to_string)
}

pub fn token_content_count(cell: &TrajectoryCellProps) -> Option<f64> {
    match (cell.output, cell.think) {
        (Some(output), Some(think)) => Some((output - think).max(0.0)),
        _ => None,
    }
}

pub fn input_total(usage: &TrajectoryUsage) -> Option<f64> {
    if usage.input.is_none() && usage.cache_read.is_none() && usage.cache_write.is_none() {
        return None;
    }
    Some(
        usage.input.unwrap_or(0.0)
            + usage.cache_read.unwrap_or(0.0)
            + usage.cache_write.unwrap_or(0.0),
    )
}

pub fn output_content_count(usage: &TrajectoryUsage) -> Option<f64> {
    match (usage.output, usage.reasoning) {
        (Some(output), Some(reasoning)) => Some(output - reasoning),
        _ => None,
    }
}

/// Human source label for a message source JSON object.
pub fn message_source_label(source: Option<&JsonValue>, t: &Translator) -> String {
    let Some(JsonValue::Object(properties)) = source else {
        return t.t("source.unknown", &[]);
    };
    let Some(kind) = properties.get("kind").and_then(JsonValue::as_str) else {
        return t.t("source.unknown", &[]);
    };
    if kind == "user" {
        return t.t("source.user", &[]);
    }
    if kind == "goal" {
        let round = properties.get("round").and_then(JsonValue::as_f64);
        return match round {
            Some(round) if round > 0.0 => t.t("source.goalRound", &[("round", &js_number(round))]),
            _ => t.t("source.goal", &[]),
        };
    }
    if kind.is_empty() {
        return t.t("source.unknown", &[]);
    }
    let mut chars = kind.chars();
    let first = chars
        .next()
        .unwrap_or_default()
        .to_uppercase()
        .collect::<String>();
    format!("{first}{}", chars.as_str())
}

pub fn is_markdown_record(record: &TableRecord) -> bool {
    matches!(
        record.cell.kind,
        TrajectoryCellKind::User | TrajectoryCellKind::Context | TrajectoryCellKind::Message
    )
}

/// Find the message that emitted a tool call and, for subtools, the nearest
/// prior parent tool in the same request group.
pub fn parent_records(records: &[TableRecord], record: &TableRecord) -> ParentRecords {
    if !matches!(
        record.cell.kind,
        TrajectoryCellKind::Tool | TrajectoryCellKind::Subtool
    ) {
        return ParentRecords::default();
    }
    let Some(at) = records
        .iter()
        .position(|candidate| candidate.cell.index == record.cell.index)
    else {
        return ParentRecords::default();
    };
    let mut tool = None;
    if record.cell.kind == TrajectoryCellKind::Subtool {
        for candidate in records[..at].iter().rev() {
            if candidate.turn != record.turn || candidate.group != record.group {
                break;
            }
            if candidate.cell.kind == TrajectoryCellKind::Tool {
                tool = Some(Box::new(candidate.clone()));
                break;
            }
        }
    }
    let parent_call_id = tool
        .as_ref()
        .and_then(|tool| tool.cell.call_id.clone())
        .or_else(|| record.cell.call_id.clone());
    let message = parent_call_id.and_then(|parent_call_id| {
        records
            .iter()
            .find(|candidate| {
                candidate.turn == record.turn
                    && candidate.cell.kind == TrajectoryCellKind::Message
                    && candidate.cell.source_blocks.as_ref().is_some_and(|blocks| {
                        blocks
                            .iter()
                            .any(|block| block.call_id.as_deref() == Some(parent_call_id.as_str()))
                    })
            })
            .cloned()
            .map(Box::new)
    });
    ParentRecords { message, tool }
}

pub fn markdown_source(record: &TableRecord) -> Option<&str> {
    match record.cell.kind {
        TrajectoryCellKind::User | TrajectoryCellKind::Context => {
            record.cell.input_detail.as_deref()
        }
        TrajectoryCellKind::Message | TrajectoryCellKind::Compacted => {
            record.cell.output_detail.as_deref()
        }
        _ => None,
    }
}

/// Exact tab availability for one selected record.
pub fn detail_tabs(record: &TableRecord) -> Vec<DetailTabItem> {
    if record.cell.kind == TrajectoryCellKind::System {
        if record.cell.prompt_detail.is_none() && record.cell.system_prompt_detail.is_some() {
            return SYSTEM_PROMPT_TABS
                .iter()
                .copied()
                .filter(|tab| tab.id == DetailTab::SystemPrompt)
                .collect();
        }
        return if record.cell.previous_prompt_detail.is_none() {
            SYSTEM_PROMPT_TABS.to_vec()
        } else {
            SYSTEM_UPDATE_TABS.to_vec()
        };
    }
    if record.cell.kind == TrajectoryCellKind::Compacted {
        return vec![
            DetailTabItem {
                id: DetailTab::Overview,
                label_key: "tab.summary",
            },
            DetailTabItem {
                id: DetailTab::Raw,
                label_key: "tab.rawOutput",
            },
        ];
    }
    if is_markdown_record(record) {
        let mut tabs = vec![
            DetailTabItem {
                id: DetailTab::Overview,
                label_key: "tab.summary",
            },
            DetailTabItem {
                id: DetailTab::Rendered,
                label_key: "tab.preview",
            },
            DetailTabItem {
                id: DetailTab::Raw,
                label_key: "tab.raw",
            },
        ];
        if record.cell.message_source.is_some() {
            tabs.push(DetailTabItem {
                id: DetailTab::Source,
                label_key: "tab.source",
            });
        }
        return tabs;
    }
    let mut tabs = vec![DetailTabItem {
        id: DetailTab::Overview,
        label_key: "tab.summary",
    }];
    if nonempty(record.cell.input_detail.as_ref()) {
        tabs.push(DetailTabItem {
            id: DetailTab::Input,
            label_key: if code_program(&record.cell).is_none() {
                "tab.payload"
            } else {
                "code.source"
            },
        });
    }
    if nonempty(record.cell.output_detail.as_ref()) || code_program(&record.cell).is_some() {
        tabs.push(DetailTabItem {
            id: DetailTab::Output,
            label_key: "tab.result",
        });
    }
    tabs.extend([
        DetailTabItem {
            id: DetailTab::Schema,
            label_key: "tab.schema",
        },
        DetailTabItem {
            id: DetailTab::Timing,
            label_key: "tab.timing",
        },
    ]);
    tabs
}

/// Single-line ledger content derivation, including Markdown previews and
/// recorded program descriptions.
pub fn record_display_text(cell: &TrajectoryCellProps, t: &Translator) -> String {
    if is_tool_call_only(cell, t) {
        return String::new();
    }
    if let Some(program) = code_program(cell) {
        let description = program
            .description
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        return format!(
            "{} · {description}",
            cell.tool_name.as_deref().unwrap_or_default()
        );
    }
    if let Some(preview_markdown) = &cell.preview_markdown {
        let preview = trajectory_preview_text(preview_markdown);
        if cell.text.is_empty() {
            return preview;
        }
        return if preview.is_empty() {
            cell.text.clone()
        } else {
            format!("{} · {preview}", cell.text)
        };
    }
    if !cell.text.is_empty() {
        return cell.text.clone();
    }
    let markdown = match cell.kind {
        TrajectoryCellKind::User | TrajectoryCellKind::Context => cell.input_detail.as_deref(),
        TrajectoryCellKind::Message => cell
            .output_detail
            .as_deref()
            .or(cell.thinking_detail.as_deref()),
        _ => None,
    };
    markdown.map(trajectory_preview_text).unwrap_or_default()
}

pub fn record_result_text(cell: &TrajectoryCellProps) -> Option<String> {
    match &cell.result_preview_markdown {
        None => cell.result.clone(),
        Some(markdown) => Some(trajectory_preview_text(markdown)),
    }
}

pub fn tool_call_text_parts(cell: &TrajectoryCellProps, text: &str) -> Option<ToolCallTextParts> {
    if !matches!(
        cell.kind,
        TrajectoryCellKind::Tool | TrajectoryCellKind::Subtool
    ) {
        return None;
    }
    let program = is_program_tool(cell.tool_name.as_deref());
    let Some((name, args)) = text.split_once(" · ") else {
        return Some(ToolCallTextParts {
            program,
            name: text.to_string(),
            args: None,
        });
    };
    Some(ToolCallTextParts {
        program,
        name: name.to_string(),
        args: Some(args.to_string()),
    })
}

pub fn is_tool_call_only(cell: &TrajectoryCellProps, t: &Translator) -> bool {
    cell.kind == TrajectoryCellKind::Message
        && !nonempty(cell.output_detail.as_ref())
        && !nonempty(cell.thinking_detail.as_ref())
        && cell.text == t.t("layout.toolCallOnly", &[])
}

#[derive(Clone, PartialEq, Debug)]
pub struct RecordPresentationValue {
    pub display_text: String,
    pub list_display_text: String,
    pub result_text: Option<String>,
    pub tool_call_only: bool,
    pub tool_call_text: Option<ToolCallTextParts>,
}

pub fn record_presentation(cell: &TrajectoryCellProps, t: &Translator) -> RecordPresentationValue {
    let display_text = record_display_text(cell, t);
    let result_text = record_result_text(cell);
    let tool_call_only = is_tool_call_only(cell, t);
    let tool_call_text = tool_call_text_parts(cell, &display_text);
    let list_display_text = if tool_call_only {
        t.t("record.toolCallOnly", &[])
    } else if let Some(parts) = &tool_call_text {
        match &parts.args {
            Some(args) if !args.is_empty() => format!("{} {args}", parts.name),
            _ => parts.name.clone(),
        }
    } else {
        display_text.clone()
    };
    RecordPresentationValue {
        display_text,
        list_display_text,
        result_text,
        tool_call_only,
        tool_call_text,
    }
}

/// Attachment row derived from a source block's raw durable metadata.
#[derive(Clone, PartialEq, Debug)]
pub struct RecordAttachment<'a> {
    pub block: &'a TrajectorySourceBlock,
    pub index: usize,
    pub name: String,
    pub metadata: String,
}

fn file_size_text(bytes: f64) -> String {
    if !bytes.is_finite() || bytes < 0.0 {
        return "0B".to_string();
    }
    let bytes = bytes.round() as u64;
    if bytes < 1024 {
        return format!("{bytes}B");
    }
    let (unit, denominator) = if bytes < (1 << 20) {
        ("KB", 1u64 << 10)
    } else if bytes < (1 << 30) {
        ("MB", 1u64 << 20)
    } else {
        ("GB", 1u64 << 30)
    };
    if bytes < 10 * denominator {
        let tenths = (bytes * 10 + denominator / 2) / denominator;
        format!("{}.{}{unit}", tenths / 10, tenths % 10)
    } else {
        let rounded = (bytes + denominator / 2) / denominator;
        format!("{rounded}{unit}")
    }
}

fn file_extension(path: &str) -> &str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    if let Some((_, extension)) = name.rsplit_once('.') {
        extension
    } else {
        ""
    }
}

pub fn record_attachments<'a>(
    blocks: Option<&'a [TrajectorySourceBlock]>,
    t: &Translator,
) -> Vec<RecordAttachment<'a>> {
    let mut image_index = 0u32;
    let mut out = Vec::new();
    for (index, block) in blocks.unwrap_or(&[]).iter().enumerate() {
        let reference = block.attachment.as_ref().or(block.file.as_ref());
        let Some(reference) = reference else {
            continue;
        };
        if block.attachment.is_some() {
            image_index += 1;
        }
        let name = reference
            .get("name")
            .and_then(JsonValue::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| {
                t.t(
                    "attachment.imageName",
                    &[("index", &image_index.to_string())],
                )
            });
        let media = block
            .attachment
            .as_ref()
            .and_then(|attachment| attachment.get("mediaType"))
            .and_then(JsonValue::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| file_extension(&name).to_uppercase());
        let bytes = reference
            .get("bytes")
            .and_then(JsonValue::as_f64)
            .unwrap_or(0.0);
        let mut parts = Vec::new();
        if !media.is_empty() {
            parts.push(media);
        }
        parts.push(file_size_text(bytes));
        if let Some(attachment) = &block.attachment {
            let width = attachment.get("width").and_then(JsonValue::as_f64);
            let height = attachment.get("height").and_then(JsonValue::as_f64);
            if let (Some(width), Some(height)) = (width, height) {
                parts.push(format!("{} × {}", js_number(width), js_number(height)));
            }
        }
        out.push(RecordAttachment {
            block,
            index,
            name,
            metadata: parts.join(" · "),
        });
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PromptDiffLineKind {
    Meta,
    Context,
    Added,
    Removed,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PromptDiffLine {
    pub kind: PromptDiffLineKind,
    /// Includes the unified-diff prefix (` `, `+`, `-`), exactly like jsdiff lines.
    pub text: String,
}

#[derive(Clone, PartialEq, Eq, Debug)]
struct DiffOp {
    old_index: usize,
    new_index: usize,
    kind: PromptDiffLineKind,
    line: String,
}

fn diff_ops(before: &[&str], after: &[&str]) -> Vec<DiffOp> {
    let n = before.len();
    let m = after.len();
    // LCS dynamic program; prompt texts are small enough that exactness matters
    // more than the linear-memory optimization.
    let mut table = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            table[i][j] = if before[i] == after[j] {
                table[i + 1][j + 1] + 1
            } else {
                table[i + 1][j].max(table[i][j + 1])
            };
        }
    }
    let mut ops = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    while i < n && j < m {
        if before[i] == after[j] {
            ops.push(DiffOp {
                old_index: i + 1,
                new_index: j + 1,
                kind: PromptDiffLineKind::Context,
                line: before[i].to_string(),
            });
            i += 1;
            j += 1;
        } else if table[i + 1][j] >= table[i][j + 1] {
            ops.push(DiffOp {
                old_index: i + 1,
                new_index: j + 1,
                kind: PromptDiffLineKind::Removed,
                line: before[i].to_string(),
            });
            i += 1;
        } else {
            ops.push(DiffOp {
                old_index: i + 1,
                new_index: j + 1,
                kind: PromptDiffLineKind::Added,
                line: after[j].to_string(),
            });
            j += 1;
        }
    }
    while i < n {
        ops.push(DiffOp {
            old_index: i + 1,
            new_index: j + 1,
            kind: PromptDiffLineKind::Removed,
            line: before[i].to_string(),
        });
        i += 1;
    }
    while j < m {
        ops.push(DiffOp {
            old_index: i + 1,
            new_index: j + 1,
            kind: PromptDiffLineKind::Added,
            line: after[j].to_string(),
        });
        j += 1;
    }
    ops
}

/// Unified line diff with three context lines and jsdiff-compatible hunk
/// headers/prefixes. The UI consumes only these lines; patch filenames are
/// intentionally absent because the source passes empty file names.
pub fn prompt_diff_lines(before: &str, after: &str) -> Vec<PromptDiffLine> {
    if before == after {
        return Vec::new();
    }
    let before_lines: Vec<&str> = before.lines().collect();
    let after_lines: Vec<&str> = after.lines().collect();
    let ops = diff_ops(&before_lines, &after_lines);
    let change_positions: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter_map(|(index, op)| {
            (op.kind == PromptDiffLineKind::Added || op.kind == PromptDiffLineKind::Removed)
                .then_some(index)
        })
        .collect();
    if change_positions.is_empty() {
        return Vec::new();
    }
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for position in change_positions {
        let start = position.saturating_sub(3);
        let end = (position + 4).min(ops.len());
        if let Some(last) = ranges.last_mut() {
            if start <= last.1 {
                last.1 = last.1.max(end);
                continue;
            }
        }
        ranges.push((start, end));
    }
    let mut out = Vec::new();
    for (hunk_index, (start, end)) in ranges.iter().copied().enumerate() {
        if hunk_index > 0 {
            out.push(PromptDiffLine {
                kind: PromptDiffLineKind::Meta,
                text: String::new(),
            });
        }
        let hunk = &ops[start..end];
        let old_start = hunk
            .iter()
            .find(|op| op.kind != PromptDiffLineKind::Added)
            .map_or(0, |op| op.old_index);
        let new_start = hunk
            .iter()
            .find(|op| op.kind != PromptDiffLineKind::Removed)
            .map_or(0, |op| op.new_index);
        let old_lines = hunk
            .iter()
            .filter(|op| op.kind != PromptDiffLineKind::Added)
            .count();
        let new_lines = hunk
            .iter()
            .filter(|op| op.kind != PromptDiffLineKind::Removed)
            .count();
        out.push(PromptDiffLine {
            kind: PromptDiffLineKind::Meta,
            text: format!("@@ -{old_start},{old_lines} +{new_start},{new_lines} @@"),
        });
        for op in hunk {
            let prefix = match op.kind {
                PromptDiffLineKind::Context => " ",
                PromptDiffLineKind::Added => "+",
                PromptDiffLineKind::Removed => "-",
                PromptDiffLineKind::Meta => unreachable!(),
            };
            out.push(PromptDiffLine {
                kind: op.kind,
                text: format!("{prefix}{}", op.line),
            });
        }
    }
    out
}

/// Parsed tool schema shape used by the schema tab.
#[derive(Clone, PartialEq, Debug)]
pub struct ParsedToolSchema {
    pub name: String,
    pub description: String,
    pub parameters: JsonValue,
}

pub fn parse_tool_schema(value: &str) -> Option<ParsedToolSchema> {
    let parsed: JsonValue = dsh_prelude::serde_json::from_str(value).ok()?;
    let schema = parsed.as_object()?;
    let name = schema.get("name")?.as_str()?.to_string();
    let description = schema.get("description")?.as_str()?.to_string();
    let parameters = schema.get("parameters")?.clone();
    if !parameters.is_object() {
        return None;
    }
    Some(ParsedToolSchema {
        name,
        description,
        parameters,
    })
}

/// Parse any JSON object or array; scalar JSON intentionally stays text.
pub fn parse_json_container(value: &str) -> Option<JsonValue> {
    let parsed: JsonValue = dsh_prelude::serde_json::from_str(value).ok()?;
    (parsed.is_object() || parsed.is_array()).then_some(parsed)
}

/// Prompt snapshot facade for the conversation package's persisted shape.
#[derive(Clone, PartialEq, Debug)]
pub struct ConversationPromptSnapshot {
    pub system: String,
    pub tools: Vec<PromptToolDefinition>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct PromptToolDefinition {
    pub name: String,
    pub description: String,
    pub parameters: JsonValue,
}

pub fn prompt_snapshot(value: &JsonValue) -> Option<ConversationPromptSnapshot> {
    let object = value.as_object()?;
    let system = object
        .get("system")
        .and_then(JsonValue::as_str)?
        .to_string();
    let tools = object
        .get("tools")
        .and_then(JsonValue::as_array)
        .map(|tools| {
            tools
                .iter()
                .filter_map(|tool| {
                    let object = tool.as_object()?;
                    Some(PromptToolDefinition {
                        name: object.get("name")?.as_str()?.to_string(),
                        description: object
                            .get("description")
                            .and_then(JsonValue::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        parameters: object.get("parameters").cloned().unwrap_or(JsonValue::Null),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Some(ConversationPromptSnapshot { system, tools })
}

/// Usage facts for a selected request: explicit request usage wins, then the
/// assistant row's token fields are projected into request vocabulary.
pub fn usage_from_assistant(cell: &TrajectoryCellProps) -> TrajectoryUsage {
    TrajectoryUsage {
        input: cell.input,
        cache_read: cell.cache_read,
        cache_write: cell.cache_write,
        output: cell.output,
        reasoning: cell.think,
    }
}
