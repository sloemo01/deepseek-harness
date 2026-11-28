//! Presentation-free behavior of `TrajectoryTable.tsx`.
//!
//! This module is the exact Rust face of the ledger row/collapse/inspector
//! derivations. It deliberately carries no GPUI types so the logic can be
//! reused by a future browser UI; `view.rs` is the native render adapter.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use dsh_prelude::chrono::{Local, TimeZone};
use dsh_prelude::serde_json::{Map, Value as JsonValue};

use crate::units::u132a::{
    COMPACTION_INTERRUPTED_ERROR, CollapsedSummaryKind, TrajectoryCellKind, TrajectoryCellProps,
    TrajectoryTurnModel, Translator, code_program, format_elapsed_seconds, is_program_tool,
    trajectory_preview_text, trajectory_record_id,
};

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

/// One flattened ledger row before or after filtering/folding.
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
    pub fn virtualizable(&self) -> crate::units::u132a::VirtualizableTrajectoryRecord {
        crate::units::u132a::VirtualizableTrajectoryRecord {
            cell: self.cell.clone(),
            collapsed_summary_kind: self.collapsed_summary_kind,
        }
    }
}

/// Inspector tab identifiers in the TypeScript closed union.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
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
            DetailTab::SystemPrompt => "system-prompt",
            DetailTab::Tools => "tools",
            DetailTab::Overview => "overview",
            DetailTab::Rendered => "rendered",
            DetailTab::Raw => "raw",
            DetailTab::Source => "source",
            DetailTab::Input => "input",
            DetailTab::Output => "output",
            DetailTab::Schema => "schema",
            DetailTab::Options => "options",
            DetailTab::Usage => "usage",
            DetailTab::Timing => "timing",
            DetailTab::Diff => "diff",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum RecordState {
    Complete,
    Running,
    Error,
}

impl RecordState {
    pub fn as_str(self) -> &'static str {
        match self {
            RecordState::Complete => "complete",
            RecordState::Running => "running",
            RecordState::Error => "error",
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

#[derive(Clone, PartialEq, Debug, Default)]
pub struct ParentRecords {
    pub message: Option<TableRecord>,
    pub tool: Option<TableRecord>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ToolCallTextParts {
    pub program: bool,
    pub name: String,
    pub args: Option<String>,
}

/// Request lifecycle metadata paired with its session-global number. The
/// assistant/compaction distinction is explicit; assistant requests keep
/// `seq` optional for the currently streaming request exactly as the oracle.
#[derive(Clone, PartialEq, Debug)]
pub struct TrajectoryRequestNumber {
    pub purpose: RequestPurpose,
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
    /// Cross-lane assistant request configuration, represented in the same
    /// JSON vocabulary as the conversation owner's projection.
    pub request_config: Option<JsonValue>,
    pub usage: Option<TrajectoryUsage>,
    pub cumulative_usage: Option<TrajectoryUsage>,
    pub seq: Option<u64>,
    /// `None` is structurally meaningful only for compactions between turns.
    pub turn: Option<u32>,
    pub step: u32,
}

impl TrajectoryRequestNumber {
    pub fn assistant(turn: u32, step: u32, group: String, number: u32) -> Self {
        Self {
            purpose: RequestPurpose::Assistant,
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
            seq: None,
            turn: Some(turn),
            step,
        }
    }

    pub fn compaction(seq: u64, turn: Option<u32>, group: String, number: u32) -> Self {
        Self {
            purpose: RequestPurpose::Compaction,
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
            seq: Some(seq),
            turn,
            step: 0,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum RequestPurpose {
    Assistant,
    Compaction,
}

/// Disjoint provider token buckets for one request or a session prefix.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct TrajectoryUsage {
    pub input: Option<f64>,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
    pub output: Option<f64>,
    pub reasoning: Option<f64>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct RecordPresentationValue {
    pub display_text: String,
    pub list_display_text: String,
    pub result_text: Option<String>,
    pub tool_call_only: bool,
    pub tool_call_text: Option<ToolCallTextParts>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct PromptDiffLine {
    pub kind: PromptDiffLineKind,
    /// Unified-diff text including its leading ` `, `+` or `-` marker.
    pub text: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PromptDiffLineKind {
    Meta,
    Added,
    Removed,
    Context,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ParsedToolSchema {
    pub name: String,
    pub description: String,
    pub parameters: Map<String, JsonValue>,
}

/// One attachment row derived from a source or result block.
#[derive(Clone, PartialEq, Debug)]
pub struct RecordAttachment<'a> {
    pub block: &'a crate::units::u132a::TrajectorySourceBlock,
    pub index: usize,
    pub name: String,
    pub metadata: String,
}

fn number_text(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 9.0e15 {
        format!("{value:.0}")
    } else {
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
}

fn count_text(value: usize) -> String {
    value.to_string()
}

/// CSS row sizing rule for the details pane, exactly `clampDetailsWidth`.
pub fn clamp_details_width(width: f32, split_width: f32) -> f32 {
    let max_width = DETAILS_MIN_WIDTH.max(DETAILS_MAX_WIDTH.min(split_width - TABLE_MIN_WIDTH));
    width.clamp(DETAILS_MIN_WIDTH, max_width).round()
}

/// Width of the request column before the user drags the inspector splitter.
pub fn default_tool_request_width(split_width: f32) -> f32 {
    (split_width * DEFAULT_TOOL_REQUEST_SHARE - DEFAULT_TOOL_REQUEST_OFFSET)
        .clamp(TOOL_REQUEST_MIN_WIDTH, TOOL_REQUEST_MAX_WIDTH)
}

pub fn format_duration_ms(milliseconds: f64, t: Translator) -> String {
    if milliseconds < 1_000.0 {
        return t.t(
            "unit.milliseconds",
            &[("value", &number_text(milliseconds.round()))],
        );
    }
    let value = milliseconds / 1_000.0;
    let rendered = if milliseconds < 10_000.0 {
        format!("{value:.2}")
    } else {
        format!("{value:.1}")
    };
    t.t("unit.seconds", &[("value", &rendered)])
}

/// The inspector's local-time `YYYY-MM-DD HH:mm:ss.SSS` timestamp. Invalid
/// or absent timestamps are the oracle's localized unavailable label.
pub fn format_started_at(timestamp: Option<f64>, t: Translator) -> String {
    let Some(timestamp) = timestamp.filter(|value| value.is_finite()) else {
        return t.text("timing.notAvailable");
    };
    let Some(date) = Local.timestamp_millis_opt(timestamp as i64).single() else {
        return t.text("timing.notAvailable");
    };
    date.format("%Y-%m-%d %H:%M:%S%.3f").to_string()
}

pub fn total_time(metrics: &crate::units::u132a::AssistantMetricDetail, t: Translator) -> String {
    if !metrics.timing_recorded {
        return t.text("timing.notRecorded");
    }
    let Some(start) = metrics.step_start_time else {
        return t.text("timing.stepStartUnavailable");
    };
    let Some(completed) = metrics.completed_time else {
        return t.text("status.pending");
    };
    format_duration_ms((completed - start).max(0.0), t)
}

pub fn ttft(metrics: &crate::units::u132a::AssistantMetricDetail, t: Translator) -> String {
    if !metrics.timing_recorded {
        return t.text("timing.notRecorded");
    }
    let Some(start) = metrics.step_start_time else {
        return t.text("timing.stepStartUnavailable");
    };
    let Some(first) = metrics.first_token_time else {
        return t.text("timing.firstTokenUnavailable");
    };
    format_duration_ms((first - start).max(0.0), t)
}

pub fn generation_time(
    metrics: &crate::units::u132a::AssistantMetricDetail,
    t: Translator,
) -> String {
    if !metrics.timing_recorded || metrics.first_token_time.is_none() {
        return t.text("timing.firstTokenUnavailable");
    }
    let Some(first) = metrics.first_token_time else {
        unreachable!()
    };
    let Some(completed) = metrics.completed_time else {
        return t.text("status.pending");
    };
    format_duration_ms((completed - first).max(0.0), t)
}

pub fn throughput(metrics: &crate::units::u132a::AssistantMetricDetail, t: Translator) -> String {
    if !metrics.usage_provided {
        return t.text("timing.usageUnavailable");
    }
    let Some(output_tokens) = metrics.output_tokens else {
        return t.text("timing.outputTokensUnavailable");
    };
    if !metrics.timing_recorded || metrics.first_token_time.is_none() {
        return t.text("timing.firstTokenUnavailable");
    }
    let Some(first) = metrics.first_token_time else {
        unreachable!()
    };
    let Some(completed) = metrics.completed_time else {
        return t.text("status.pending");
    };
    let generation_seconds = (completed - first) / 1_000.0;
    if generation_seconds <= 0.0 {
        return t.text("timing.durationTooShort");
    }
    t.t(
        "unit.tokensPerSecond",
        &[(
            "value",
            &format!("{:.1}", output_tokens / generation_seconds),
        )],
    )
}

/// Flatten grouped turns into table records and mark each section end.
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
                out.push(TableRecord {
                    turn: turn.turn,
                    section,
                    group: group.title.clone(),
                    group_start: index == 0,
                    turn_start,
                    cell: cell.clone(),
                    turn_end: false,
                    collapsed_summary: None,
                    collapsed_summary_kind: None,
                });
            }
        }
        if out.len() > start {
            if let Some(last) = out.last_mut() {
                last.turn_end = true;
            }
        }
    }
    out
}

/// Search-filter records, then recompute group and turn decorations inside
/// the filtered projection exactly as the React implementation does.
pub fn filter_records(records: &[TableRecord], matches: &BTreeSet<u32>) -> Vec<TableRecord> {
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
    let mut started_sections = BTreeSet::new();
    for index in 0..filtered.len() {
        let previous_shape = index
            .checked_sub(1)
            .and_then(|i| filtered.get(i))
            .map(|previous| (previous.section, previous.group.clone()));
        let next_section = filtered.get(index + 1).map(|next| next.section);
        let record = &mut filtered[index];
        record.group_start = previous_shape
            .is_none_or(|(section, group)| section != record.section || group != record.group);
        record.turn_start = !started_sections.contains(&record.section)
            && record.cell.kind != TrajectoryCellKind::System
            && (record.cell.kind != TrajectoryCellKind::Compacted || record.turn.is_none());
        if record.turn_start {
            started_sections.insert(record.section);
        }
        record.turn_end = next_section.is_none_or(|section| section != record.section);
    }
    filtered
}

fn turn_key_part(turn: Option<u32>) -> String {
    turn.map_or_else(|| "null".to_string(), |turn| turn.to_string())
}

/// Composite group key. The NUL separator is part of the oracle identity.
pub fn request_key(turn: Option<u32>, group: &str) -> String {
    format!("{}\u{0}{group}", turn_key_part(turn))
}

pub fn request_identity(request: &TrajectoryRequestNumber) -> String {
    match request.purpose {
        RequestPurpose::Compaction => {
            format!("compaction\u{0}{}", request.seq.unwrap_or_default())
        }
        RequestPurpose::Assistant => format!(
            "assistant\u{0}{}\u{0}{}",
            turn_key_part(request.turn),
            request.step
        ),
    }
}

pub fn index_request_boundaries(
    records: &[TableRecord],
    request_groups: &BTreeSet<String>,
) -> BTreeMap<String, u32> {
    let mut boundaries = BTreeMap::new();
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

pub fn section_label(turn: Option<u32>, t: Translator) -> String {
    match turn {
        None => t.text("section.betweenTurns"),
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

pub fn index_request_boundary_runs(
    records: &[TableRecord],
    request_groups: &BTreeSet<String>,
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

pub fn summarize_turn(
    records: &[TableRecord],
    request_groups: &BTreeSet<String>,
    t: Translator,
) -> String {
    let steps = records
        .iter()
        .map(|record| request_key(record.turn, &record.group))
        .filter(|key| request_groups.contains(key))
        .collect::<BTreeSet<_>>()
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
    let steps_text = t.t(
        if steps == 1 {
            "summary.steps.one"
        } else {
            "summary.steps.other"
        },
        &[("count", &count_text(steps))],
    );
    let calls_text = t.t(
        if tool_calls == 1 {
            "summary.toolCalls.one"
        } else {
            "summary.toolCalls.other"
        },
        &[("count", &count_text(tool_calls))],
    );
    format!("{steps_text} · {calls_text}")
}

pub fn collapse_turn_records(
    records: &[TableRecord],
    collapsed_turns: &BTreeSet<u32>,
    request_groups: &BTreeSet<String>,
    t: Translator,
) -> Vec<TableRecord> {
    let mut records_by_turn: BTreeMap<u32, Vec<TableRecord>> = BTreeMap::new();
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
        let turn_records = records_by_turn
            .get(&turn)
            .cloned()
            .unwrap_or_else(|| vec![record.clone()]);
        if record.cell.request_only || record.cell.kind == TrajectoryCellKind::System {
            out.push(record.clone());
            continue;
        }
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
        if content_records
            .first()
            .is_none_or(|first| record.cell.index != first.cell.index)
        {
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
    for record in records.iter().skip(at + 1) {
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

pub fn summarize_calls(records: &[TableRecord], t: Translator) -> String {
    let mut names = Vec::<String>::new();
    for record in records {
        let name = record
            .cell
            .text
            .split_once(" · ")
            .map_or(record.cell.text.as_str(), |(name, _)| name);
        if !name.is_empty() && !names.iter().any(|candidate| candidate == name) {
            names.push(name.to_string());
        }
    }
    let count = records.len();
    let summary = t.t(
        if count == 1 {
            "summary.toolCalls.one"
        } else {
            "summary.toolCalls.other"
        },
        &[("count", &count_text(count))],
    );
    if names.is_empty() {
        summary
    } else {
        format!("{} · {}", summary, names.join(", "))
    }
}

/// Fold contiguous tool/subtool calls beneath one collapsed assistant or
/// nested subtool calls beneath one collapsed tool.
pub fn collapse_call_records(
    records: &[TableRecord],
    collapsed_ids: &BTreeSet<String>,
    kind: CollapsedSummaryKind,
    t: Translator,
) -> Vec<TableRecord> {
    debug_assert!(matches!(
        kind,
        CollapsedSummaryKind::Assistant | CollapsedSummaryKind::Tool
    ));
    let mut out: Vec<TableRecord> = Vec::new();
    let mut i = 0usize;
    while i < records.len() {
        let record = records[i].clone();
        out.push(record.clone());
        let owner_kind = if kind == CollapsedSummaryKind::Assistant {
            TrajectoryCellKind::Message
        } else {
            TrajectoryCellKind::Tool
        };
        if record.collapsed_summary.is_some()
            || record.cell.kind != owner_kind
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
                || (kind == CollapsedSummaryKind::Tool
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
        let last_turn_end = calls.last().is_some_and(|last| last.turn_end);
        if let Some(owner) = out.last_mut() {
            owner.turn_end = false;
        }
        let mut summary = record;
        summary.group_start = false;
        summary.turn_start = false;
        summary.turn_end = last_turn_end;
        summary.collapsed_summary = Some(summarize_calls(&calls, t));
        summary.collapsed_summary_kind = Some(kind);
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

pub fn status_label(state: RecordState, t: Translator) -> String {
    match state {
        RecordState::Error => t.text("status.failed"),
        RecordState::Running => t.text("status.pending"),
        RecordState::Complete => t.text("status.completed"),
    }
}

pub fn request_error_message(request: &TrajectoryRequestNumber, t: Translator) -> Option<String> {
    if request.error_code.as_deref() == Some("AUTH") {
        return Some(t.text("details.failure.auth"));
    }
    if request.error.as_deref() == Some(COMPACTION_INTERRUPTED_ERROR) {
        return Some(t.text("layout.compactionInterrupted"));
    }
    request.error.clone()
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

pub fn message_source_label(source: &JsonValue, t: Translator) -> String {
    let Some(properties) = source.as_object() else {
        return t.text("source.unknown");
    };
    let kind = properties.get("kind");
    if kind.and_then(JsonValue::as_str) == Some("user") {
        return t.text("source.user");
    }
    if kind.and_then(JsonValue::as_str) == Some("goal") {
        let round = properties.get("round").and_then(JsonValue::as_f64);
        return match round {
            Some(round) if round > 0.0 => {
                t.t("source.goalRound", &[("round", &number_text(round))])
            }
            _ => t.text("source.goal"),
        };
    }
    let Some(kind) = kind
        .and_then(JsonValue::as_str)
        .filter(|kind| !kind.is_empty())
    else {
        return t.text("source.unknown");
    };
    let mut chars = kind.chars();
    let Some(first) = chars.next() else {
        return t.text("source.unknown");
    };
    format!("{}{}", first.to_uppercase(), chars.as_str())
}

pub fn is_markdown_record(record: &TableRecord) -> bool {
    matches!(
        record.cell.kind,
        TrajectoryCellKind::User | TrajectoryCellKind::Context | TrajectoryCellKind::Message
    )
}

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
                tool = Some(candidate.clone());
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
    });
    ParentRecords { message, tool }
}

pub fn markdown_source(record: &TableRecord) -> Option<String> {
    match record.cell.kind {
        TrajectoryCellKind::User | TrajectoryCellKind::Context => record.cell.input_detail.clone(),
        TrajectoryCellKind::Message | TrajectoryCellKind::Compacted => {
            record.cell.output_detail.clone()
        }
        _ => None,
    }
}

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
    if record
        .cell
        .input_detail
        .as_ref()
        .is_some_and(|value| !value.is_empty())
    {
        tabs.push(DetailTabItem {
            id: DetailTab::Input,
            label_key: if code_program(&record.cell).is_none() {
                "tab.payload"
            } else {
                "code.source"
            },
        });
    }
    if record
        .cell
        .output_detail
        .as_ref()
        .is_some_and(|value| !value.is_empty())
        || code_program(&record.cell).is_some()
    {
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

pub fn is_tool_call_only(cell: &TrajectoryCellProps, t: Translator) -> bool {
    cell.kind == TrajectoryCellKind::Message
        && cell.output_detail.as_ref().is_none_or(String::is_empty)
        && cell.thinking_detail.as_ref().is_none_or(String::is_empty)
        && cell.text == t.text("layout.toolCallOnly")
}

pub fn record_display_text(cell: &TrajectoryCellProps, t: Translator) -> String {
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
            cell.tool_name.as_deref().unwrap_or("undefined")
        );
    }
    if let Some(markdown) = &cell.preview_markdown {
        let preview = trajectory_preview_text(markdown);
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
        TrajectoryCellKind::User | TrajectoryCellKind::Context => cell.input_detail.as_ref(),
        TrajectoryCellKind::Message => cell
            .output_detail
            .as_ref()
            .or(cell.thinking_detail.as_ref()),
        _ => None,
    };
    markdown.map_or_else(String::new, |markdown| trajectory_preview_text(markdown))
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
    match text.find(" · ") {
        None => Some(ToolCallTextParts {
            program,
            name: text.to_string(),
            args: None,
        }),
        Some(separator) => Some(ToolCallTextParts {
            program,
            name: text[..separator].to_string(),
            args: Some(text[separator + 3..].to_string()),
        }),
    }
}

pub fn record_presentation(cell: &TrajectoryCellProps, t: Translator) -> RecordPresentationValue {
    let display_text = record_display_text(cell, t);
    let result_text = record_result_text(cell);
    let tool_call_only = is_tool_call_only(cell, t);
    let tool_call_text = tool_call_text_parts(cell, &display_text);
    let list_display_text = if tool_call_only {
        t.text("record.toolCallOnly")
    } else if let Some(parts) = &tool_call_text {
        [Some(parts.name.as_str()), parts.args.as_deref()]
            .into_iter()
            .flatten()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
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

fn json_number(value: Option<&JsonValue>) -> f64 {
    value.and_then(JsonValue::as_f64).unwrap_or(0.0)
}

fn file_extension(path: &str) -> &str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    name.rsplit_once('.').map_or("", |(_, extension)| extension)
}

/// `fileSizeText` from ui-primitives, retained here because the owner lane's
/// JSON/tree view is intentionally not a dependency of this presentation-free model.
pub fn file_size_text(bytes: f64) -> String {
    if bytes < 1024.0 {
        return format!("{}B", number_text(bytes));
    }
    let kb = bytes / 1024.0;
    if kb < 1024.0 {
        return if kb < 10.0 {
            format!("{kb:.1}KB")
        } else {
            format!("{}KB", kb.round() as u64)
        };
    }
    let mb = kb / 1024.0;
    if mb < 1024.0 {
        return if mb < 10.0 {
            format!("{mb:.1}MB")
        } else {
            format!("{}MB", mb.round() as u64)
        };
    }
    let gb = mb / 1024.0;
    if gb < 10.0 {
        format!("{gb:.1}GB")
    } else {
        format!("{}GB", gb.round() as u64)
    }
}

pub fn record_attachments<'a>(
    blocks: Option<&'a [crate::units::u132a::TrajectorySourceBlock]>,
    t: Translator,
) -> Vec<RecordAttachment<'a>> {
    let mut image_index = 0usize;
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
        let mut metadata_parts = Vec::new();
        if let Some(attachment) = &block.attachment {
            if let Some(media_type) = attachment.get("mediaType").and_then(JsonValue::as_str) {
                metadata_parts.push(media_type.to_string());
            } else {
                metadata_parts.push(
                    file_extension(
                        reference
                            .get("name")
                            .and_then(JsonValue::as_str)
                            .unwrap_or_default(),
                    )
                    .to_uppercase(),
                );
            }
        } else {
            metadata_parts.push(
                file_extension(
                    reference
                        .get("name")
                        .and_then(JsonValue::as_str)
                        .unwrap_or_default(),
                )
                .to_uppercase(),
            );
        }
        metadata_parts.push(file_size_text(json_number(reference.get("bytes"))));
        if let Some(attachment) = &block.attachment {
            let width = json_number(attachment.get("width"));
            let height = json_number(attachment.get("height"));
            metadata_parts.push(format!("{} × {}", number_text(width), number_text(height)));
        }
        let metadata = metadata_parts
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        out.push(RecordAttachment {
            block,
            index,
            name,
            metadata,
        });
    }
    out
}

/// A compact unified-diff representation equivalent to the oracle's
/// `structuredPatch(..., { context: 3 })` consumption. Hunks are produced from
/// a line LCS and merged when their context windows overlap.
pub fn prompt_diff_lines(before: &str, after: &str) -> Vec<PromptDiffLine> {
    if before == after {
        return Vec::new();
    }
    let a: Vec<&str> = before.lines().collect();
    let b: Vec<&str> = after.lines().collect();
    let n = a.len();
    let m = b.len();
    let mut lcs = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if a[i] == b[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Op {
        Context,
        Removed,
        Added,
    }
    let mut ops = Vec::<(Op, &str, usize, usize)>::new();
    let (mut i, mut j) = (0usize, 0usize);
    while i < n && j < m {
        if a[i] == b[j] {
            ops.push((Op::Context, a[i], i + 1, j + 1));
            i += 1;
            j += 1;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            ops.push((Op::Removed, a[i], i + 1, j + 1));
            i += 1;
        } else {
            ops.push((Op::Added, b[j], i + 1, j + 1));
            j += 1;
        }
    }
    while i < n {
        ops.push((Op::Removed, a[i], i + 1, j + 1));
        i += 1;
    }
    while j < m {
        ops.push((Op::Added, b[j], i + 1, j + 1));
        j += 1;
    }

    let change_indexes: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter_map(|(index, (op, _, _, _))| (*op != Op::Context).then_some(index))
        .collect();
    if change_indexes.is_empty() {
        return Vec::new();
    }
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut start = change_indexes[0].saturating_sub(3);
    let mut end = (change_indexes[0] + 4).min(ops.len());
    for change in change_indexes.iter().skip(1) {
        let next_start = change.saturating_sub(3);
        let next_end = (change + 4).min(ops.len());
        if next_start <= end {
            end = end.max(next_end);
        } else {
            ranges.push((start, end));
            start = next_start;
            end = next_end;
        }
    }
    ranges.push((start, end));

    let mut out = Vec::new();
    for (hunk_index, (start, end)) in ranges.into_iter().enumerate() {
        if hunk_index > 0 {
            out.push(PromptDiffLine {
                kind: PromptDiffLineKind::Meta,
                text: String::new(),
            });
        }
        let old_start = ops[start].2;
        let new_start = ops[start].3;
        let old_lines = ops[start..end]
            .iter()
            .filter(|(op, _, _, _)| *op != Op::Added)
            .count();
        let new_lines = ops[start..end]
            .iter()
            .filter(|(op, _, _, _)| *op != Op::Removed)
            .count();
        out.push(PromptDiffLine {
            kind: PromptDiffLineKind::Meta,
            text: format!("@@ -{old_start},{old_lines} +{new_start},{new_lines} @@"),
        });
        for (op, line, _, _) in &ops[start..end] {
            let (kind, prefix) = match op {
                Op::Added => (PromptDiffLineKind::Added, "+"),
                Op::Removed => (PromptDiffLineKind::Removed, "-"),
                Op::Context => (PromptDiffLineKind::Context, " "),
            };
            out.push(PromptDiffLine {
                kind,
                text: format!("{prefix}{line}"),
            });
        }
    }
    out
}

pub fn parse_tool_schema(value: &str) -> Option<ParsedToolSchema> {
    let parsed = dsh_prelude::serde_json::from_str::<JsonValue>(value).ok()?;
    let schema = parsed.as_object()?;
    let name = schema.get("name")?.as_str()?.to_string();
    let description = schema.get("description")?.as_str()?.to_string();
    let parameters = schema.get("parameters")?.as_object()?.clone();
    Some(ParsedToolSchema {
        name,
        description,
        parameters,
    })
}

pub fn parse_json_container(value: &str) -> Option<JsonValue> {
    let parsed = dsh_prelude::serde_json::from_str::<JsonValue>(value).ok()?;
    (parsed.is_object() || parsed.is_array()).then_some(parsed)
}

/// Usage assembled from assistant cell token fields when the request row has
/// no richer provider payload.
pub fn usage_from_assistant(cell: &TrajectoryCellProps) -> Option<TrajectoryUsage> {
    if cell.input.is_none()
        && cell.cache_read.is_none()
        && cell.cache_write.is_none()
        && cell.output.is_none()
        && cell.think.is_none()
    {
        return None;
    }
    Some(TrajectoryUsage {
        input: cell.input,
        cache_read: cell.cache_read,
        cache_write: cell.cache_write,
        output: cell.output,
        reasoning: cell.think,
    })
}

/// The folded/search-filtered row projection exactly in the oracle's order:
/// search filtering replaces all folding; otherwise turns, assistants, then
/// nested tools are folded in that sequence.
pub fn project_records(
    all_records: &[TableRecord],
    search_match_indexes: Option<&BTreeSet<u32>>,
    collapsed_turns: &BTreeSet<u32>,
    collapsed_assistants: &BTreeSet<String>,
    collapsed_tools: &BTreeSet<String>,
    request_groups: &BTreeSet<String>,
    t: Translator,
) -> Vec<TableRecord> {
    if let Some(matches) = search_match_indexes {
        return filter_records(all_records, matches);
    }
    let turn_records = if collapsed_turns.is_empty() {
        all_records.to_vec()
    } else {
        collapse_turn_records(all_records, collapsed_turns, request_groups, t)
    };
    let assistant_records = if collapsed_assistants.is_empty() {
        turn_records
    } else {
        collapse_call_records(
            &turn_records,
            collapsed_assistants,
            CollapsedSummaryKind::Assistant,
            t,
        )
    };
    if collapsed_tools.is_empty() {
        assistant_records
    } else {
        collapse_call_records(
            &assistant_records,
            collapsed_tools,
            CollapsedSummaryKind::Tool,
            t,
        )
    }
}

/// One fact row in the inspector definition list.
pub fn overview_fact(label: String, value: String, error: bool) -> (String, String, bool) {
    (label, value, error)
}

pub fn elapsed_text(seconds: Option<f64>, t: Translator) -> String {
    format_elapsed_seconds(seconds, &t)
}
