//! Platform-neutral Statistics table row model.
//!
//! `StatsTable.tsx` is assigned to another migration unit whose crate module is
//! still a placeholder. Until that cross-lane API exists, this facade carries
//! the exact row ordering, folding, numeric formatting, time-bar arithmetic,
//! filtering, and text composition that [`super::view`] needs. It contains no
//! GPUI types and is reusable by a future browser UI.

use std::collections::BTreeMap;

use super::aggregate::{ContextMode, StatsTotals, turn_context};
use super::contract::{
    StatsCall, StatsCompactionMetrics, StatsEventKind, StatsEventMetrics, StatsStepMetrics,
    StatsTurnMetrics,
};
use super::fold::CALL_LIMIT;
use super::format::{
    DASH, bar_share, format_chars, format_clock, format_date_time, format_date_time_ms,
    format_date_time_short, format_ms, format_percent, format_step_clock, format_tokens,
    format_tokens_delta, format_tokens_short, format_tps,
};
use super::locale::{format_number, translate};
use super::usage::is_number;

/// Steps one turn renders before the "show all" control appears.
pub const STEP_LIMIT: usize = 24;
/// Distance from the scroll top, in pixels, that requests one older history page.
pub const LOAD_OLDER_THRESHOLD: f32 = 64.0;
/// Ignore sub-second idles when showing the gap since the previous step.
pub const STEP_GAP_MIN_MS: f64 = 1_000.0;
/// How long the clipboard button reports its outcome, in milliseconds.
pub const COPY_FEEDBACK_MS: u64 = 1_200;
/// Lines one code block renders before the line-cap notice.
pub const CODE_LINE_LIMIT: usize = 400;
/// Line count above which a diff falls back to whole-side removal and addition.
pub const DIFF_LINE_LIMIT: usize = 300;
/// Hover dwell before the prompt image preview opens.
pub const IMAGE_PREVIEW_DELAY_MS: u64 = 200;
/// Numeric columns in table order.
pub const COLUMNS: [&str; 7] = ["context", "output", "cache", "ttft", "model", "tps", "tool"];
/// Column count of the scope, prompt, did, numeric, and time columns.
pub const TOTAL_COLUMNS: usize = COLUMNS.len() + 4;

/// Open/closed default for turns the user never toggled explicitly.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewMode {
    #[default]
    Newest,
    All,
    None,
}

/// Step-list presentation of one turn: newest slice or all steps, plus filters.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StepViewState {
    pub mode: Option<StepListMode>,
    pub filter: Option<String>,
    pub open: BTreeMap<i64, bool>,
    pub raw: BTreeMap<String, bool>,
    pub wrap: Option<bool>,
}

/// Step-list display mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepListMode {
    Tail,
    All,
}

/// Component-local table state: turn folds and per-turn step state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViewState {
    pub mode: ViewMode,
    pub open_turns: BTreeMap<i64, bool>,
    pub step_views: BTreeMap<i64, StepViewState>,
    pub show_totals: bool,
    pub show_events: bool,
    pub show_context_delta: bool,
    pub context_mode: ContextMode,
}

impl Default for ContextMode {
    fn default() -> Self {
        Self::Latest
    }
}

/// Empty per-turn step state, shared so unexpanded turns allocate nothing.
pub fn empty_step_view() -> StepViewState {
    StepViewState::default()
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

fn key(value: f64) -> i64 {
    value as i64
}

/// Default fold state of a turn the user never toggled.
pub fn default_turn_open(mode: ViewMode, turn_number: f64, latest_turn: Option<f64>) -> bool {
    match mode {
        ViewMode::All => true,
        ViewMode::None => false,
        ViewMode::Newest => Some(turn_number) == latest_turn,
    }
}

/// Fixed palette indexes for tools that keep one tone across sessions.
fn fixed_tool_tone(name: &str) -> Option<usize> {
    Some(match name {
        "read" => 0,
        "glob" | "grep" => 1,
        "edit" | "write" | "apply_patch" => 2,
        "pwsh" | "shell" | "bash" => 4,
        "web_fetch" | "web_search" | "subagent" | "subagent_fork" => 5,
        "ask_user_question" => 3,
        "todo_write" => 7,
        _ => return None,
    })
}

/// Index of the tool tone for one call name; unknown names hash to a stable tone.
pub fn tone_index(name: Option<&str>) -> usize {
    let Some(name) = name else { return 7 };
    if let Some(fixed) = fixed_tool_tone(name) {
        return fixed;
    }
    let mut hash = 0usize;
    for unit in name.encode_utf16() {
        hash = (hash * 31 + unit as usize) % 9973;
    }
    hash % 8
}

/// Common timing fields both row kinds expose to the time helpers.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TimeValues {
    pub running: bool,
    pub start_time: Option<f64>,
    pub wall: Option<f64>,
    pub ttft: Option<f64>,
    pub model: Option<f64>,
    pub tool: Option<f64>,
    pub tool_wall: Option<f64>,
}

impl From<&StatsStepMetrics> for TimeValues {
    fn from(value: &StatsStepMetrics) -> Self {
        Self {
            running: value.running,
            start_time: value.start_time,
            wall: value.wall,
            ttft: value.ttft,
            model: value.model,
            tool: value.tool,
            tool_wall: value.tool_wall,
        }
    }
}

impl From<&StatsTurnMetrics> for TimeValues {
    fn from(value: &StatsTurnMetrics) -> Self {
        Self {
            running: value.running,
            start_time: value.start_time,
            wall: value.wall,
            ttft: value.ttft,
            model: value.model,
            tool: value.tool,
            tool_wall: value.tool_wall,
        }
    }
}

impl From<&StatsTotals> for TimeValues {
    fn from(value: &StatsTotals) -> Self {
        Self {
            running: false,
            start_time: None,
            wall: value.wall,
            ttft: value.ttft,
            model: value.model,
            tool: value.tool,
            tool_wall: value.tool_wall,
        }
    }
}

impl From<&StatsCompactionMetrics> for TimeValues {
    fn from(value: &StatsCompactionMetrics) -> Self {
        Self {
            running: value.running,
            start_time: Some(value.start_time),
            wall: value.wall,
            ttft: None,
            model: None,
            tool: None,
            tool_wall: None,
        }
    }
}

/// Whether a row is running with no measured wall time yet.
pub fn is_time_running(value: &TimeValues) -> bool {
    value.running && !is_number(value.wall) && is_number(value.start_time)
}

/// Measured span; a running row falls back to the elapsed time at `now`.
pub fn total_span(value: &TimeValues, now: f64) -> Option<f64> {
    if is_number(value.wall) {
        return value.wall;
    }
    if is_number(value.start_time) && value.running {
        return Some((now - value.start_time.unwrap_or(0.0)).max(0.0));
    }
    None
}

/// Numeric row values shared by steps, turns, compactions, and totals.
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
    pub cache_context: Option<f64>,
    pub ttft_pending: Option<f64>,
    pub model_pending: Option<f64>,
    pub tool_pending: Option<f64>,
}

impl From<&StatsStepMetrics> for MetricsValues {
    fn from(value: &StatsStepMetrics) -> Self {
        Self {
            context: value.context,
            output: value.output,
            cache_hit: value.cache_hit,
            ttft: value.ttft,
            model: value.model,
            tps: value.tps,
            tool: value.tool,
            cache_read: value.cache_read,
            cache_write: value.cache_write,
            cache_context: value.context,
            ttft_pending: value.ttft_pending,
            model_pending: None,
            tool_pending: Some(value.tool_pending),
        }
    }
}

impl From<&StatsTurnMetrics> for MetricsValues {
    fn from(value: &StatsTurnMetrics) -> Self {
        Self {
            context: value.context,
            output: value.output,
            cache_hit: value.cache_hit,
            ttft: value.ttft,
            model: value.model,
            tps: value.tps,
            tool: value.tool,
            cache_read: value.cache_read,
            cache_write: value.cache_write,
            cache_context: value.cache_context,
            ttft_pending: Some(value.ttft_pending),
            model_pending: Some(value.model_pending),
            tool_pending: Some(value.tool_pending),
        }
    }
}

impl From<&StatsTotals> for MetricsValues {
    fn from(value: &StatsTotals) -> Self {
        Self {
            context: value.context,
            output: value.output,
            cache_hit: value.cache_hit,
            ttft: value.ttft,
            model: value.model,
            tps: value.tps,
            tool: value.tool,
            cache_read: value.cache_read,
            cache_write: value.cache_write,
            cache_context: value.cache_context,
            ttft_pending: Some(value.ttft_pending),
            model_pending: Some(value.model_pending),
            tool_pending: Some(value.tool_pending),
        }
    }
}

impl From<&StatsCompactionMetrics> for MetricsValues {
    fn from(value: &StatsCompactionMetrics) -> Self {
        Self {
            context: value.context,
            output: value.output,
            cache_hit: value.cache_hit,
            cache_read: value.cache_read,
            cache_write: value.cache_write,
            cache_context: value.context,
            ..Default::default()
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
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MetricCell {
    pub name: &'static str,
    pub text: String,
    pub title: String,
}

fn params<'a>(items: &'a [(&'a str, String)]) -> Vec<(&'a str, String)> {
    items.to_vec()
}

/// One table cell holding a formatted number plus the tooltip for its source.
fn metric_cell(
    value: Option<f64>,
    format: fn(Option<f64>) -> String,
    pending: Option<f64>,
) -> CellText {
    if !is_number(value) {
        return CellText {
            text: DASH.to_owned(),
            title: translate("unknown", &[]),
        };
    }
    let text = format(value);
    if pending.is_none_or(|pending| pending <= 0.0) {
        return CellText {
            text,
            title: String::new(),
        };
    }
    CellText {
        text: format!("≥ {text}"),
        title: translate(
            "partial",
            &params(&[("count", format_number(pending.unwrap_or(0.0)))]),
        ),
    }
}

/// All numeric cells of one row, in table order.
pub fn metrics_cells(value: &MetricsValues) -> Vec<MetricCell> {
    let reads: [(
        &'static str,
        Option<f64>,
        fn(Option<f64>) -> String,
        Option<f64>,
    ); 7] = [
        ("context", value.context, format_tokens_short, None),
        ("output", value.output, format_tokens_short, None),
        ("cache", value.cache_hit, format_percent, None),
        ("ttft", value.ttft, format_ms, value.ttft_pending),
        ("model", value.model, format_ms, value.model_pending),
        ("tps", value.tps, format_tps, None),
        ("tool", value.tool, format_ms, value.tool_pending),
    ];
    reads
        .into_iter()
        .map(|(name, raw, format, pending)| {
            let mut cell = metric_cell(raw, format, pending);
            if name == "cache" && is_number(value.cache_hit) {
                if is_number(value.cache_read) || is_number(value.cache_write) {
                    let read = value.cache_read.unwrap_or(0.0);
                    let write = value.cache_write.unwrap_or(0.0);
                    let context = if is_number(value.cache_context) {
                        value.cache_context.unwrap_or(0.0)
                    } else if is_number(value.context) {
                        value.context.unwrap_or(0.0)
                    } else {
                        read + write
                    };
                    let input = (context - read - write).max(0.0);
                    cell.title = translate(
                        "cache.detail",
                        &params(&[
                            ("read", format_tokens(Some(read))),
                            ("input", format_tokens(Some(input))),
                            ("write", format_tokens(Some(write))),
                        ]),
                    );
                } else {
                    cell.title = translate("column.cache.title", &[]);
                }
            }
            MetricCell {
                name,
                text: cell.text,
                title: cell.title,
            }
        })
        .collect()
}

/// Segment of a time-composition bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeSegment {
    pub kind: &'static str,
    pub weight: f64,
}

/// Arithmetic behind one time-composition cell.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TimeBreakdown {
    pub total: Option<f64>,
    pub running: bool,
    pub ttft: f64,
    pub decode: f64,
    pub tool: f64,
    pub rest: f64,
    pub share: f64,
    pub fill_percent: i32,
    pub text: String,
    pub title: String,
    pub segments: Vec<TimeSegment>,
}

/// Time-composition arithmetic: four weighted segments plus the measured total.
pub fn time_breakdown(value: &TimeValues, scale: f64, gap: Option<f64>, now: f64) -> TimeBreakdown {
    let total = total_span(value, now);
    if total.is_none() || total <= Some(0.0) {
        return TimeBreakdown {
            total,
            text: DASH.to_owned(),
            title: translate("unknown", &[]),
            ..Default::default()
        };
    }
    let total = total.unwrap_or(0.0);
    let running = is_time_running(value);
    let ttft = if is_number(value.ttft) {
        value.ttft.unwrap_or(0.0).min(total)
    } else {
        0.0
    };
    let model = if is_number(value.model) {
        value.model.unwrap_or(0.0).min(total)
    } else {
        ttft
    };
    let tool_span = if is_number(value.tool_wall) {
        value.tool_wall
    } else {
        value.tool
    };
    let tool = if is_number(tool_span) {
        tool_span.unwrap_or(0.0).min(total)
    } else {
        0.0
    };
    let decode = (model - ttft).max(0.0);
    let rest = (total - model - tool).max(0.0);
    let share = bar_share(total, scale);
    let mut segments = Vec::new();
    for (kind, weight) in [
        ("ttft", ttft),
        ("decode", decode),
        ("tool", tool),
        ("rest", rest),
    ] {
        if weight > 0.0 {
            segments.push(TimeSegment { kind, weight });
        }
    }
    let mut parts = vec![
        translate("bar.ttft", &params(&[("value", format_ms(Some(ttft)))])),
        translate("bar.gen", &params(&[("value", format_ms(Some(decode)))])),
        translate("bar.tool", &params(&[("value", format_ms(Some(tool)))])),
        translate("bar.rest", &params(&[("value", format_ms(Some(rest)))])),
        translate("bar.wall", &params(&[("value", format_ms(Some(total)))])),
    ];
    if is_number(value.start_time) {
        parts.insert(
            0,
            translate(
                "bar.start",
                &params(&[("clock", format_clock(value.start_time))]),
            ),
        );
    }
    if gap.is_some_and(|gap| gap > 0.0) {
        parts.push(translate("bar.gap", &params(&[("value", format_ms(gap))])));
    }
    if running {
        parts.push(translate("bar.running", &[]));
    }
    TimeBreakdown {
        total: Some(total),
        running,
        ttft,
        decode,
        tool,
        rest,
        share,
        fill_percent: (share * 100.0).round() as i32,
        text: if running {
            format!("≥ {}", format_ms(Some(total)))
        } else {
            format_ms(Some(total))
        },
        title: parts.join(" · "),
        segments,
    }
}

/// One rendered code/diff line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeLine {
    pub sign: char,
    pub text: String,
}

/// Split a text block into lines; an empty string has no lines.
pub fn split_lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        Vec::new()
    } else {
        text.split('\n').collect()
    }
}

/// Map a plain text block to code lines.
pub fn text_lines(text: &str) -> Vec<CodeLine> {
    split_lines(text)
        .into_iter()
        .map(|line| CodeLine {
            sign: ' ',
            text: line.to_owned(),
        })
        .collect()
}

/// Readable argument body: indent JSON by two spaces, or keep invalid model
/// arguments verbatim exactly as the source fallback does.
pub fn pretty_arguments(args: &str) -> String {
    match dsh_prelude::serde_json::from_str::<dsh_prelude::serde_json::Value>(args) {
        Ok(parsed) => {
            dsh_prelude::serde_json::to_string_pretty(&parsed).unwrap_or_else(|_| args.to_owned())
        }
        Err(_) => args.to_owned(),
    }
}

fn at_line<'a>(lines: &'a [&'a str], index: usize) -> &'a str {
    lines[index]
}

/// Line-level diff: removal/addition rows for differing parts, common lines in
/// place. Above DIFF_LINE_LIMIT the two sides are shown whole.
pub fn line_diff(before: Option<&str>, after: Option<&str>) -> Vec<CodeLine> {
    let left = split_lines(before.unwrap_or(""));
    let right = split_lines(after.unwrap_or(""));
    if left.len() > DIFF_LINE_LIMIT || right.len() > DIFF_LINE_LIMIT {
        return left
            .iter()
            .map(|text| CodeLine {
                sign: '−',
                text: (*text).to_owned(),
            })
            .chain(right.iter().map(|text| CodeLine {
                sign: '+',
                text: (*text).to_owned(),
            }))
            .collect();
    }
    let width = right.len() + 1;
    let mut table = std::collections::HashMap::<usize, usize>::new();
    let mut previous_row = 0usize;
    for row in 1..=left.len() {
        let mut left_cell = 0usize;
        for column in 1..=right.len() {
            let up = table.get(&(previous_row + column)).copied().unwrap_or(0);
            let diagonal = table
                .get(&(previous_row + column - 1))
                .copied()
                .unwrap_or(0);
            let value = if at_line(&left, row - 1) == at_line(&right, column - 1) {
                diagonal + 1
            } else {
                up.max(left_cell)
            };
            table.insert(row * width + column, value);
            left_cell = value;
        }
        previous_row = row * width;
    }
    let mut rows = Vec::new();
    let mut row = left.len();
    let mut column = right.len();
    while row > 0 && column > 0 {
        let left_line = at_line(&left, row - 1);
        let right_line = at_line(&right, column - 1);
        if left_line == right_line {
            rows.push(CodeLine {
                sign: ' ',
                text: left_line.to_owned(),
            });
            row -= 1;
            column -= 1;
        } else if table
            .get(&((row - 1) * width + column))
            .copied()
            .unwrap_or(0)
            >= table.get(&(row * width + column - 1)).copied().unwrap_or(0)
        {
            rows.push(CodeLine {
                sign: '−',
                text: left_line.to_owned(),
            });
            row -= 1;
        } else {
            rows.push(CodeLine {
                sign: '+',
                text: right_line.to_owned(),
            });
            column -= 1;
        }
    }
    while row > 0 {
        rows.push(CodeLine {
            sign: '−',
            text: at_line(&left, row - 1).to_owned(),
        });
        row -= 1;
    }
    while column > 0 {
        rows.push(CodeLine {
            sign: '+',
            text: at_line(&right, column - 1).to_owned(),
        });
        column -= 1;
    }
    rows.reverse();
    rows
}

/// Unwrapped `<path>`/`<content>` envelope a read result carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileContent {
    pub path: Option<String>,
    pub body: String,
}

/// Unwrap the `<path>`/`<content>` envelope a `read` result carries.
pub fn file_content_of(text: Option<&str>) -> Option<FileContent> {
    let text = text?;
    let open = text.find("<content>")?;
    let close = text.rfind("</content>")?;
    if close < open {
        return None;
    }
    let body_start = open + "<content>".len();
    if close < body_start {
        return None;
    }
    let body = text[body_start..close]
        .strip_prefix('\n')
        .unwrap_or(&text[body_start..close])
        .to_owned();
    let path = text.find("<path>").and_then(|start| {
        let end = text[start + 6..]
            .find("</path>")
            .map(|offset| start + 6 + offset)?;
        Some(text[start + 6..end].trim().to_owned())
    });
    Some(FileContent { path, body })
}

/// Logical body variant of one call accordion.
#[derive(Clone, Debug, PartialEq)]
pub enum CallBodyModel {
    RawArguments {
        lines: Vec<CodeLine>,
    },
    Diff {
        lines: Vec<CodeLine>,
    },
    File {
        path: Option<String>,
        lines: Vec<CodeLine>,
    },
    Text {
        lines: Vec<CodeLine>,
        truncated_chars: Option<f64>,
    },
    Empty,
}

/// Body of one tool call: raw arguments, a line diff, a file, or result text.
pub fn call_body_model(call: &StatsCall, raw: bool) -> CallBodyModel {
    if raw && call.args.is_some() {
        return CallBodyModel::RawArguments {
            lines: text_lines(&pretty_arguments(call.args.as_deref().unwrap_or(""))),
        };
    }
    if matches!(call.name.as_deref(), Some("edit" | "write" | "apply_patch")) {
        let rows = line_diff(call.before.as_deref(), call.after.as_deref());
        if !rows.is_empty() {
            return CallBodyModel::Diff { lines: rows };
        }
    }
    if call.name.as_deref() == Some("read") {
        if let Some(file) = file_content_of(call.text.as_deref()) {
            let lines = file
                .body
                .split('\n')
                .map(|line| {
                    let mut rest = line;
                    let whitespace: String =
                        rest.chars().take_while(|ch| ch.is_whitespace()).collect();
                    let after_space = &rest[whitespace.len()..];
                    let digits: String = after_space
                        .chars()
                        .take_while(|ch| ch.is_ascii_digit())
                        .collect();
                    if !digits.is_empty() {
                        let after = &after_space[digits.len()..];
                        if let Some(stripped) = after.strip_prefix(':') {
                            rest = stripped.strip_prefix(' ').unwrap_or(stripped);
                        }
                    }
                    CodeLine {
                        sign: ' ',
                        text: rest.to_owned(),
                    }
                })
                .collect();
            return CallBodyModel::File {
                path: file.path,
                lines,
            };
        }
    }
    match call.text.as_deref() {
        None => CallBodyModel::Empty,
        Some(text) => CallBodyModel::Text {
            lines: text_lines(text),
            truncated_chars: call.truncated.then_some(js_len_value(text)),
        },
    }
}

fn js_len_value(text: &str) -> f64 {
    text.encode_utf16().count() as f64
}

/// Cap a code block at CODE_LINE_LIMIT rows.
pub fn cap_code_lines(lines: &[CodeLine]) -> (Vec<CodeLine>, Option<(usize, usize)>) {
    if lines.len() <= CODE_LINE_LIMIT {
        (lines.to_vec(), None)
    } else {
        (
            lines[..CODE_LINE_LIMIT].to_vec(),
            Some((CODE_LINE_LIMIT, lines.len())),
        )
    }
}

/// Clipboard feedback states; the host resets to Idle after COPY_FEEDBACK_MS.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CopyStatus {
    #[default]
    Idle,
    Copied,
    Failed,
}

impl CopyStatus {
    pub fn finish(self, result: Result<(), ()>) -> Self {
        match result {
            Ok(()) => Self::Copied,
            Err(()) => Self::Failed,
        }
    }
    pub fn label(self) -> String {
        translate(
            match self {
                Self::Idle => "detail.copy",
                Self::Copied => "detail.copied",
                Self::Failed => "detail.copyFailed",
            },
            &[],
        )
    }
}

/// Metadata and copy text of one call accordion block.
#[derive(Clone, Debug, PartialEq)]
pub struct CallBlockModel {
    pub call_id: String,
    pub name: Option<String>,
    pub hint: Option<String>,
    pub meta: Vec<String>,
    pub error: bool,
    pub has_raw: bool,
    pub clipboard_value: String,
    pub body: CallBodyModel,
}

/// One tool call's accordion block: head metadata plus the selected body.
pub fn call_block_model(call: &StatsCall, raw: bool) -> CallBlockModel {
    let mut meta = Vec::new();
    if is_number(call.chars) {
        meta.push(translate(
            "detail.chars",
            &params(&[("chars", format_tokens(call.chars))]),
        ));
    }
    if is_number(call.lines) {
        meta.push(translate(
            "detail.lines",
            &params(&[("lines", format_tokens(call.lines))]),
        ));
    }
    if is_number(call.ms) {
        meta.push(format_ms(call.ms));
    }
    let fallback = [
        call.before.as_deref().unwrap_or(""),
        call.after.as_deref().unwrap_or(""),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join("\n");
    let clipboard_value = if raw && call.args.is_some() {
        pretty_arguments(call.args.as_deref().unwrap_or(""))
    } else {
        call.text.clone().unwrap_or(fallback)
    };
    CallBlockModel {
        call_id: call.call_id.clone(),
        name: call.name.clone(),
        hint: call.hint.clone(),
        meta,
        error: call.error,
        has_raw: call.args.is_some(),
        clipboard_value,
        body: call_body_model(call, raw),
    }
}

/// A tool-name plus target group shown in the step's did column.
#[derive(Clone, Debug, PartialEq)]
pub struct CallGroup {
    pub key: String,
    pub name: Option<String>,
    pub hint: Option<String>,
    pub calls: Vec<StatsCall>,
}

/// Tool output summary shown after one call group in the did column.
pub fn tool_stat(name: &str, calls: &[StatsCall]) -> Option<String> {
    if name == "read" {
        let lines: f64 = calls.iter().filter_map(|call| call.lines).sum();
        return (lines > 0.0).then(|| {
            translate(
                "did.lines",
                &params(&[("lines", format_tokens(Some(lines)))]),
            )
        });
    }
    if matches!(name, "edit" | "write" | "apply_patch") {
        let added: f64 = calls.iter().filter_map(|call| call.added).sum();
        let removed: f64 = calls.iter().filter_map(|call| call.removed).sum();
        if added == 0.0 && removed == 0.0 {
            return None;
        }
        let mut text = String::new();
        if added > 0.0 {
            text.push_str(&format!("+{}", format_tokens(Some(added))));
            if removed == 0.0 {
                text.push(' ');
                text.push_str(&translate("did.lines.unit", &[]));
            }
        }
        if added > 0.0 && removed > 0.0 {
            text.push(' ');
        }
        if removed > 0.0 {
            text.push_str(&format!("−{}", format_tokens(Some(removed))));
            if added == 0.0 {
                text.push(' ');
                text.push_str(&translate("did.lines.unit", &[]));
            }
        }
        return Some(text);
    }
    let chars: f64 = calls.iter().filter_map(|call| call.chars).sum();
    (chars > 0.0).then(|| {
        translate(
            "did.chars",
            &params(&[("chars", format_chars(Some(chars)))]),
        )
    })
}

/// Group calls by tool name and target so `×2` means one target twice.
pub fn call_groups(calls: &[StatsCall]) -> Vec<CallGroup> {
    let mut groups: Vec<CallGroup> = Vec::new();
    for call in calls {
        let key = format!(
            "{}\0{}",
            call.name.as_deref().unwrap_or(""),
            call.hint.as_deref().unwrap_or("")
        );
        if let Some(group) = groups.iter_mut().find(|group| group.key == key) {
            group.calls.push(call.clone());
        } else {
            groups.push(CallGroup {
                key,
                name: call.name.clone(),
                hint: call.hint.clone(),
                calls: vec![call.clone()],
            });
        }
    }
    groups
}

/// Gap between one step's start and the previous step's end.
pub fn step_gaps(turn: &StatsTurnMetrics) -> BTreeMap<i64, f64> {
    let mut gaps = BTreeMap::new();
    let mut previous_end = None;
    for step in &turn.steps {
        if is_number(previous_end)
            && is_number(step.start_time)
            && step.start_time.unwrap_or(0.0) > previous_end.unwrap_or(0.0)
        {
            gaps.insert(
                key(step.step),
                step.start_time.unwrap_or(0.0) - previous_end.unwrap_or(0.0),
            );
        }
        if is_number(step.end_time) {
            previous_end = step.end_time;
        }
    }
    gaps
}

/// Context change of each step against the previous measured step in its turn.
pub fn context_deltas(turn: &StatsTurnMetrics) -> BTreeMap<i64, f64> {
    let mut deltas = BTreeMap::new();
    let mut previous = None;
    for step in &turn.steps {
        if !is_number(step.context) {
            continue;
        }
        if is_number(previous) && step.context != previous {
            deltas.insert(
                key(step.step),
                step.context.unwrap_or(0.0) - previous.unwrap_or(0.0),
            );
        }
        previous = step.context;
    }
    deltas
}

/// Step slice shown for one turn: filtered pool, then the newest STEP_LIMIT.
pub fn steps_of<'a>(
    turn: &'a StatsTurnMetrics,
    state: &StepViewState,
) -> (Vec<&'a StatsStepMetrics>, Vec<&'a StatsStepMetrics>) {
    let pool: Vec<&StatsStepMetrics> = match state.filter.as_deref() {
        None => turn.steps.iter().collect(),
        Some(filter) => turn
            .steps
            .iter()
            .filter(|step| step.tools.iter().any(|item| item.name == filter))
            .collect(),
    };
    let shown = if state.mode == Some(StepListMode::All) {
        pool.clone()
    } else {
        pool.iter()
            .skip(pool.len().saturating_sub(STEP_LIMIT))
            .copied()
            .collect()
    };
    (pool, shown)
}

/// One-line answer preview appended beside the answer label.
pub fn answer_preview(answer: Option<&str>) -> Option<String> {
    let answer = answer?;
    let line = answer
        .split('\n')
        .find(|part| !part.trim().is_empty())
        .unwrap_or("")
        .trim();
    (!line.is_empty()).then(|| format!(" · {line}"))
}

fn answer_label(running: bool, aborted: bool) -> String {
    if running {
        translate("did.working", &[])
    } else if aborted {
        translate("did.aborted", &[])
    } else {
        translate("did.answer", &[])
    }
}

fn count_text(value: f64) -> String {
    format_number(value)
}

/// Plain-text composition of the step did column.
pub fn step_did_text(step: &StatsStepMetrics) -> String {
    let mut parts = Vec::new();
    if step.tool_errors > 0.0 {
        parts.push(translate(
            "tool.failed",
            &params(&[("count", count_text(step.tool_errors))]),
        ));
    }
    if step.tools.is_empty() {
        let mut text = answer_label(step.running, step.aborted);
        if let Some(preview) = answer_preview(step.answer.as_deref()) {
            text.push_str(&preview);
        }
        parts.push(text);
        return parts.join(" · ");
    }
    let groups = call_groups(&step.calls);
    let mut shown_calls = 0.0;
    for group in groups.iter().take(3) {
        shown_calls += group.calls.len() as f64;
        let mut text = group.name.clone().unwrap_or_else(|| "?".to_owned());
        if group.calls.len() > 1 {
            text.push_str(&format!(" ×{}", group.calls.len()));
        }
        if let Some(hint) = group.hint.as_ref() {
            text.push(' ');
            text.push_str(hint);
        }
        if let Some(name) = group.name.as_deref() {
            if let Some(stat) = tool_stat(name, &group.calls) {
                text.push(' ');
                text.push_str(&stat);
            }
        }
        parts.push(text);
    }
    let total_calls: f64 = step.tools.iter().map(|item| item.count).sum();
    if total_calls > shown_calls {
        parts.push(translate(
            "did.rest",
            &params(&[("count", count_text(total_calls - shown_calls))]),
        ));
    }
    parts.join(" · ")
}

/// Plain-text composition of the turn did column.
pub fn turn_did_text(turn: &StatsTurnMetrics) -> String {
    if turn.tools.is_empty() {
        let mut text = answer_label(turn.running, turn.aborted);
        if let Some(preview) = answer_preview(turn.answer.as_deref()) {
            text.push_str(&preview);
        }
        return text;
    }
    let total_calls: f64 = turn.tools.iter().map(|item| item.count).sum();
    let mut parts: Vec<String> = turn
        .tools
        .iter()
        .take(3)
        .map(|item| format!("{} ×{}", item.name, count_text(item.count)))
        .collect();
    if turn.tools.len() > 3 {
        parts.push(translate(
            "did.more",
            &params(&[("count", format_number((turn.tools.len() - 3) as f64))]),
        ));
    }
    if turn.tool_output > 0.0 {
        parts.push(translate(
            "did.output",
            &params(&[("chars", format_chars(Some(turn.tool_output)))]),
        ));
    }
    let mut text = parts.join(" · ");
    if turn.tool_errors > 0.0 {
        text = format!(
            "{} · {}",
            translate(
                "tool.failed",
                &params(&[("count", count_text(turn.tool_errors))])
            ),
            text
        );
    }
    let _ = total_calls;
    text
}

/// Scope markers: running/interrupted/unsettled, retries, and cache misses.
pub fn scope_markers(
    running: bool,
    interrupted: bool,
    aborted: bool,
    retries: f64,
    cache_hit: Option<f64>,
) -> Vec<(String, &'static str)> {
    let mut markers = Vec::new();
    if running {
        markers.push((translate("state.running", &[]), "running"));
    }
    if !running && interrupted {
        markers.push((translate("state.interrupted", &[]), "warn"));
    }
    if !running && !interrupted && aborted {
        markers.push((translate("state.aborted", &[]), "muted"));
    }
    if retries > 0.0 {
        markers.push((
            translate("did.retry", &params(&[("count", count_text(retries))])),
            "warn",
        ));
    }
    if is_number(cache_hit) && cache_hit.unwrap_or(0.0) < 0.5 {
        markers.push((translate("state.cacheMiss", &[]), "warn"));
    }
    markers
}

/// Remove transport framing so only the message body is previewed.
pub fn trigger_body_of(text: &str) -> String {
    let mut rest = text;
    if let Some(after) = rest.strip_prefix("Team message from ") {
        if let Some(colon) = after.find(':') {
            rest = after[colon + 1..].trim_start();
        }
    }
    if let Some(after) = rest.strip_prefix("Agent ") {
        let mut split = after.splitn(2, char::is_whitespace);
        let _id = split.next();
        if let Some(tail) = split.next() {
            if let Some(body) = tail.strip_prefix("sent a message:") {
                rest = body.trim_start();
            }
        }
    }
    if rest.starts_with("Background subagent ") {
        if let Some(index) = rest.find(" finished") {
            rest = rest[index + " finished".len()..].trim_start();
        }
    }
    rest.to_owned()
}

/// Localized label for one automated turn trigger.
pub fn trigger_label(source: &str) -> String {
    translate(
        match source {
            "agent-message" => "trigger.agent-message",
            "team-message" => "trigger.team-message",
            "subagent-settled" => "trigger.subagent-settled",
            "schedule" => "trigger.schedule",
            "webhook" => "trigger.webhook",
            "tool-jobs" => "trigger.tool-jobs",
            "cordis-host-runner" => "trigger.cordis-host-runner",
            "goal" => "trigger.goal",
            "runtime-context" | "time-context" => "trigger.context",
            _ => "trigger.other",
        },
        &[],
    )
}

/// Label of the concrete wake frame, falling back to the producer source kind.
pub fn trigger_label_of(text: &str, source: &str) -> String {
    if text.starts_with("Team message from ") {
        return trigger_label("team-message");
    }
    if source == "subagent-settled"
        && text.starts_with("Background subagent ")
        && text.contains(" finished")
    {
        return trigger_label("subagent-settled");
    }
    if source == "agent-message"
        && text
            .strip_prefix("Agent ")
            .and_then(|rest| rest.split_whitespace().next())
            .is_some()
        && text.contains(" sent a message:")
    {
        return trigger_label("agent-message");
    }
    trigger_label(source)
}

/// Trigger column text: wake badge, known sender, unframed body, and image count.
pub fn prompt_cell_text(turn: &StatsTurnMetrics) -> String {
    let mut parts = Vec::new();
    let prompt = turn.prompt.as_deref().unwrap_or("");
    if let Some(source) = turn
        .prompt_source
        .as_deref()
        .filter(|source| *source != "user")
    {
        let mut label = trigger_label_of(prompt, source);
        if let Some(sender) = turn.prompt_sender.as_deref() {
            label.push_str(" · ");
            label.push_str(sender);
        }
        parts.push(label);
        let body = trigger_body_of(prompt);
        if !body.is_empty() {
            parts.push(body);
        }
    } else if !prompt.is_empty() {
        parts.push(prompt.to_owned());
    }
    if !turn.prompt_images.is_empty() {
        parts.push(translate(
            "turn.images",
            &params(&[("count", format_number(turn.prompt_images.len() as f64))]),
        ));
    }
    parts.join(" · ")
}

/// Exact visual parts of the prompt column: automation pill label, unframed
/// body text, and the cell tooltip. Image count is intentionally not folded
/// into the body because the native view renders it as its own interactive pill.
pub fn prompt_cell_parts(turn: &StatsTurnMetrics) -> (String, String, String) {
    let prompt = turn.prompt.as_deref().unwrap_or("");
    if let Some(source) = turn
        .prompt_source
        .as_deref()
        .filter(|source| *source != "user")
    {
        let mut label = trigger_label_of(prompt, source);
        if let Some(sender) = turn.prompt_sender.as_deref() {
            label.push_str(" · ");
            label.push_str(sender);
        }
        let body = trigger_body_of(prompt);
        let title = if prompt.is_empty() {
            label.clone()
        } else {
            prompt.to_owned()
        };
        return (label, body, title);
    }
    let body = prompt.to_owned();
    let title = if body.is_empty() && !turn.prompt_images.is_empty() {
        translate(
            "turn.images",
            &params(&[("count", format_number(turn.prompt_images.len() as f64))]),
        )
    } else {
        body.clone()
    };
    (String::new(), body, title)
}

/// Display name of one prompt image: its recorded name, otherwise its position.
pub fn image_name(
    attachment: &super::contract::ImageAttachmentRef,
    index: usize,
    count: usize,
) -> String {
    attachment.name.clone().unwrap_or_else(|| {
        translate(
            "imagePreview.alt",
            &params(&[("index", index.to_string()), ("count", count.to_string())]),
        )
    })
}

/// Asynchronous state of one image thumbnail or pill-triggered lightbox load.
#[derive(Clone, Debug, PartialEq)]
pub enum ImageLoad {
    Loading,
    Ready { src: String },
    Failed,
}

/// Image-preview interaction state. Hover/focus opening is host-driven after
/// IMAGE_PREVIEW_DELAY_MS; this state owns load outcome, retry, and lightbox.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImagePreviewState {
    pub open: bool,
    pub status: Option<ImageLoad>,
    pub attempt: usize,
    pub lightbox: Option<LightboxImage>,
}

/// One full-size image opened from the preview.
#[derive(Clone, Debug, PartialEq)]
pub struct LightboxImage {
    pub src: String,
    pub alt: String,
}

impl ImagePreviewState {
    pub fn hover_open(&mut self) {
        self.open = true;
    }
    pub fn close_preview(&mut self) {
        self.open = false;
    }
    pub fn begin_load(&mut self) {
        self.status = Some(ImageLoad::Loading);
    }
    pub fn finish_load(&mut self, result: Result<String, ()>, alt: String) {
        match result {
            Ok(src) => {
                self.status = None;
                self.lightbox = Some(LightboxImage { src, alt });
            }
            Err(()) => self.status = Some(ImageLoad::Failed),
        }
    }
    pub fn retry(&mut self) {
        self.attempt += 1;
        self.begin_load();
    }
    pub fn close_lightbox(&mut self) {
        self.lightbox = None;
    }
}

/// Localized label of one non-step event kind.
pub fn event_label(kind: StatsEventKind) -> String {
    translate(
        match kind {
            StatsEventKind::RequestHeader => "event.request-header",
            StatsEventKind::SystemPrompt => "event.system-prompt",
            StatsEventKind::ToolSet => "event.tool-set",
            StatsEventKind::ContextPrune => "event.context-prune",
            StatsEventKind::RequestContext => "event.request-context",
            StatsEventKind::ModelRetry => "event.model-retry",
            StatsEventKind::ModelAttempt => "event.model-attempt",
            StatsEventKind::ContextRefresh => "event.context-refresh",
            StatsEventKind::Approval => "event.approval",
        },
        &[],
    )
}

fn event_reason(reason: Option<&str>) -> String {
    match reason {
        Some("initial") => translate("event.reason.initial", &[]),
        Some("resume") => translate("event.reason.resume", &[]),
        Some("change") => translate("event.reason.change", &[]),
        Some("series") => translate("event.reason.series", &[]),
        other => other.unwrap_or("").to_owned(),
    }
}

fn event_action(action: Option<&str>) -> String {
    match action {
        Some("append") => translate("event.system.append", &[]),
        Some("replace") => translate("event.system.replace", &[]),
        Some("clear") => translate("event.system.clear", &[]),
        _ => String::new(),
    }
}

fn event_source(source: Option<&str>) -> String {
    match source {
        Some("runtime-context") => translate("event.source.runtime", &[]),
        Some("time-context") => translate("event.source.time", &[]),
        other => other.unwrap_or("").to_owned(),
    }
}

fn event_approval(status: Option<&str>) -> String {
    match status {
        Some("asked") => translate("event.approval.asked", &[]),
        Some("allowed-once") => translate("event.approval.allowed", &[]),
        Some("rejected") => translate("event.approval.rejected", &[]),
        Some("cancelled") => translate("event.approval.cancelled", &[]),
        Some("unavailable") => translate("event.approval.unavailable", &[]),
        other => other.unwrap_or("").to_owned(),
    }
}

/// One-line explanation of a non-step event.
pub fn event_detail(event: &StatsEventMetrics) -> String {
    match event.kind {
        StatsEventKind::RequestHeader => {
            let detail = translate(
                "event.header.detail",
                &params(&[
                    ("reason", event_reason(event.reason.as_deref())),
                    ("tools", format_number(event.tool_count.unwrap_or(0.0))),
                ]),
            );
            if event.series {
                format!("{detail} · {}", translate("event.series", &[]))
            } else {
                detail
            }
        }
        StatsEventKind::SystemPrompt => translate(
            "event.system.detail",
            &params(&[
                ("action", event_action(event.surface_op.as_deref())),
                ("chars", format_chars(event.chars)),
            ]),
        ),
        StatsEventKind::ToolSet => {
            let mut parts = Vec::new();
            if !event.added.is_empty() {
                parts.push(translate(
                    "event.tools.added",
                    &params(&[("tools", event.added.join(", "))]),
                ));
            }
            if !event.removed.is_empty() {
                parts.push(translate(
                    "event.tools.removed",
                    &params(&[("tools", event.removed.join(", "))]),
                ));
            }
            parts.join(" · ")
        }
        StatsEventKind::ContextPrune => translate(
            "event.prune.detail",
            &params(&[("tokens", format_tokens(event.shadowed_tokens))]),
        ),
        StatsEventKind::RequestContext => translate(
            "event.context.detail",
            &params(&[
                ("provider", event.provider.clone().unwrap_or_default()),
                ("model", event.model.clone().unwrap_or_default()),
                ("mode", event.status.clone().unwrap_or_default()),
            ]),
        ),
        StatsEventKind::ModelRetry => translate(
            "event.retry.detail",
            &params(&[
                ("retry", format_number(event.retry.unwrap_or(0.0))),
                ("delay", format_ms(event.delay_ms)),
            ]),
        ),
        StatsEventKind::ModelAttempt => translate("event.attempt.detail", &[]),
        StatsEventKind::ContextRefresh => translate(
            "event.refresh.detail",
            &params(&[
                ("source", event_source(event.status.as_deref())),
                ("chars", format_chars(event.chars)),
            ]),
        ),
        StatsEventKind::Approval => translate(
            "event.approval.detail",
            &params(&[
                ("tool", event.label.clone().unwrap_or_default()),
                ("status", event_approval(event.status.as_deref())),
            ]),
        ),
    }
}

/// One actionable control in the step-list control row.
#[derive(Clone, Debug, PartialEq)]
pub struct StepControlModel {
    pub action: StepControlAction,
    pub caption: String,
    pub active: bool,
    pub title: String,
}

/// Action of one step-list control.
#[derive(Clone, Debug, PartialEq)]
pub enum StepControlAction {
    ToggleFilter(String),
    ClearFilter,
    Tail,
    All,
}

/// Kind of one platform-neutral row model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Turn,
    Totals,
    StepControls,
    Step,
    StepDetail,
    Compaction,
    Event,
}

/// Structured content of one expanded step detail row.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StepDetailModel {
    pub answer_body: Option<String>,
    pub answer_truncated: bool,
    pub answer_chars: f64,
    pub all_calls: f64,
    pub output_chars: f64,
    pub hidden_calls: f64,
    pub wrap: bool,
    pub blocks: Vec<CallBlockModel>,
}

/// Platform-neutral row: eleven logical table columns plus rendering state.
#[derive(Clone, Debug, PartialEq)]
pub struct StatsRowModel {
    pub kind: RowKind,
    pub key: String,
    pub turn: f64,
    pub step: Option<f64>,
    pub scope: String,
    pub prompt: String,
    pub prompt_label: String,
    pub prompt_title: String,
    pub did: String,
    pub did_tools: Vec<super::contract::StatsToolCount>,
    pub did_output: Option<f64>,
    pub context: String,
    pub context_delta: Option<String>,
    pub metrics: Vec<MetricCell>,
    pub time: TimeBreakdown,
    pub title: String,
    pub expanded: bool,
    pub clickable: bool,
    pub error: bool,
    pub markers: Vec<(String, &'static str)>,
    pub actions: Vec<StepControlModel>,
    pub detail: Option<StepDetailModel>,
    pub prompt_images: Vec<super::contract::ImageAttachmentRef>,
}

fn blank_time() -> TimeBreakdown {
    TimeBreakdown {
        text: DASH.to_owned(),
        title: translate("unknown", &[]),
        ..Default::default()
    }
}

fn metrics_strings(cells: &[MetricCell]) -> Vec<MetricCell> {
    cells.iter().skip(1).cloned().collect()
}

/// Compaction row facts shown between the steps it ran between.
pub fn compaction_row_model(
    turn: f64,
    compaction: &StatsCompactionMetrics,
    now: f64,
    scale: f64,
) -> StatsRowModel {
    let cells = metrics_cells(&MetricsValues::from(compaction));
    let range = format!(
        "{}{}",
        format_clock(Some(compaction.start_time)),
        if compaction.end_time.is_some() {
            format!("–{}", format_clock(compaction.end_time))
        } else {
            String::new()
        }
    );
    let mut parts = Vec::new();
    if compaction.shadowed_tokens.is_some() {
        parts.push(translate(
            "compaction.shadowed",
            &params(&[("tokens", format_tokens(compaction.shadowed_tokens))]),
        ));
    }
    if compaction.summary_chars.is_some() {
        parts.push(translate(
            "compaction.summary",
            &params(&[("chars", format_chars(compaction.summary_chars))]),
        ));
    }
    if parts.is_empty() {
        parts.push(translate("compaction.running", &[]));
    }
    let model = match (compaction.provider.as_ref(), compaction.model.as_ref()) {
        (Some(provider), Some(model)) => format!("{provider} / {model}"),
        _ => translate("compaction.running", &[]),
    };
    StatsRowModel {
        kind: RowKind::Compaction,
        key: format!(
            "compaction:{}:{}",
            compaction.compaction_id, compaction.start_time
        ),
        turn,
        step: None,
        scope: format!("{} · {}", translate("compaction.label", &[]), range),
        prompt: model,
        prompt_label: String::new(),
        prompt_title: String::new(),
        did: parts.join(" · "),
        did_tools: Vec::new(),
        did_output: None,
        context: cells
            .first()
            .map(|cell| cell.text.clone())
            .unwrap_or_default(),
        context_delta: None,
        metrics: metrics_strings(&cells),
        time: time_breakdown(
            &TimeValues::from(compaction),
            scale.max(compaction.wall.unwrap_or(0.0)),
            None,
            now,
        ),
        title: translate("compaction.title", &[]),
        expanded: false,
        clickable: false,
        error: compaction.error.is_some(),
        markers: Vec::new(),
        actions: Vec::new(),
        detail: None,
        prompt_images: Vec::new(),
    }
}

/// Event row model.
pub fn event_row_model(turn: f64, event: &StatsEventMetrics) -> StatsRowModel {
    let cells = metrics_cells(&MetricsValues::default());
    let side = match (event.provider.as_ref(), event.model.as_ref()) {
        (Some(provider), Some(model)) => format!("{provider} / {model}"),
        _ if event.kind == StatsEventKind::SystemPrompt => {
            event_action(event.surface_op.as_deref())
        }
        _ if event.kind == StatsEventKind::ToolSet => translate("event.tool-set", &[]),
        _ if event.kind == StatsEventKind::ContextRefresh => event_source(event.status.as_deref()),
        _ if event.kind == StatsEventKind::Approval => event_approval(event.status.as_deref()),
        _ => String::new(),
    };
    let mut title = translate("event.title", &[]);
    if let Some(error) = event.error.as_ref() {
        title.push('\n');
        title.push_str(error);
    }
    StatsRowModel {
        kind: RowKind::Event,
        key: format!("event:{}:{}", event.kind as u8, event.time),
        turn,
        step: event.step,
        scope: format!(
            "{} · {}",
            event_label(event.kind),
            format_clock(Some(event.time))
        ),
        prompt: side,
        prompt_label: String::new(),
        prompt_title: String::new(),
        did: event_detail(event),
        did_tools: Vec::new(),
        did_output: None,
        context: DASH.to_owned(),
        context_delta: None,
        metrics: metrics_strings(&cells),
        time: blank_time(),
        title,
        expanded: false,
        clickable: false,
        error: event.error.is_some(),
        markers: Vec::new(),
        actions: Vec::new(),
        detail: None,
        prompt_images: Vec::new(),
    }
}

/// Header row model of one turn.
pub fn turn_row_model(
    turn: &StatsTurnMetrics,
    open: bool,
    now: f64,
    turn_scale: f64,
    context_mode: ContextMode,
    context_delta: Option<f64>,
) -> StatsRowModel {
    let cells = metrics_cells(&MetricsValues::from(turn));
    let mut scope = translate("turn.label", &params(&[("turn", format_number(turn.turn))]));
    if is_number(turn.start_time) {
        scope.push_str(" · ");
        scope.push_str(&format_date_time_short(turn.start_time));
    }
    let (prompt_label, prompt_body, prompt_title) = prompt_cell_parts(turn);
    StatsRowModel {
        kind: RowKind::Turn,
        key: format!("turn:{}", turn.turn),
        turn: turn.turn,
        step: None,
        scope,
        prompt: prompt_body,
        prompt_label,
        prompt_title,
        prompt_images: turn.prompt_images.clone(),
        did: turn_did_text(turn),
        did_tools: turn.tools.clone(),
        did_output: Some(turn.tool_output),
        context: format_tokens_short(turn_context(turn, context_mode)),
        context_delta: context_delta
            .filter(|delta| *delta != 0.0)
            .map(|delta| format_tokens_delta(Some(delta))),
        metrics: metrics_strings(&cells),
        time: time_breakdown(&TimeValues::from(turn), turn_scale, None, now),
        title: translate("turn.toggle.title", &[]),
        expanded: open,
        clickable: true,
        error: turn.tool_errors > 0.0,
        markers: scope_markers(
            turn.running,
            turn.interrupted,
            turn.aborted,
            turn.retries,
            turn.cache_hit,
        ),
        actions: Vec::new(),
        detail: None,
    }
}

/// Step row model.
pub fn step_row_model(
    turn: &StatsTurnMetrics,
    step: &StatsStepMetrics,
    state: &StepViewState,
    now: f64,
    step_scale: f64,
    gap: Option<f64>,
    context_delta: Option<f64>,
) -> StatsRowModel {
    let cells = metrics_cells(&MetricsValues::from(step));
    let expanded = state.open.get(&key(step.step)).copied().unwrap_or(false);
    let has_detail = !step.calls.is_empty() || step.answer_body.is_some();
    let mut scope = translate("step.label", &params(&[("step", format_number(step.step))]));
    if !is_number(step.start_time) {
        scope.push_str(" · ");
        scope.push_str(&translate("step.partial", &[]));
    }
    if has_detail {
        scope.push_str(" · ");
        scope.push_str(&translate(
            if expanded {
                "detail.hide"
            } else {
                "detail.show"
            },
            &[],
        ));
    }
    let prompt = if is_number(step.start_time) {
        let mut text = format_step_clock(step.start_time);
        if gap.is_some_and(|gap| gap >= STEP_GAP_MIN_MS) {
            text.push(' ');
            text.push_str(&translate("bar.gap", &params(&[("value", format_ms(gap))])));
        }
        text
    } else {
        String::new()
    };
    StatsRowModel {
        kind: RowKind::Step,
        key: format!("step:{}:{}", turn.turn, step.step),
        turn: turn.turn,
        step: Some(step.step),
        scope,
        prompt,
        prompt_label: String::new(),
        prompt_title: String::new(),
        did: step_did_text(step),
        did_tools: Vec::new(),
        did_output: None,
        context: format_tokens_short(step.context),
        context_delta: context_delta
            .filter(|delta| *delta != 0.0)
            .map(|delta| format_tokens_delta(Some(delta))),
        metrics: metrics_strings(&cells),
        time: time_breakdown(&TimeValues::from(step), step_scale, gap, now),
        title: if is_number(step.start_time) {
            translate(
                "step.started.title",
                &params(&[("time", format_date_time_ms(step.start_time))]),
            )
        } else if has_detail {
            translate("detail.title", &[])
        } else {
            String::new()
        },
        expanded,
        clickable: has_detail,
        error: step.tool_errors > 0.0,
        markers: scope_markers(
            step.running,
            step.interrupted,
            step.aborted,
            step.retries,
            step.cache_hit,
        ),
        actions: Vec::new(),
        detail: None,
        prompt_images: Vec::new(),
    }
}

/// Detail row text and visibility facts for one expanded step.
pub fn step_detail_model(
    turn: &StatsTurnMetrics,
    step: &StatsStepMetrics,
    state: &StepViewState,
) -> StatsRowModel {
    let total: f64 = step.calls.iter().filter_map(|call| call.chars).sum();
    let all_calls = if !step.tools.is_empty() {
        step.tools.iter().map(|item| item.count).sum()
    } else {
        step.calls.len() as f64
    };
    let hidden = (all_calls - step.calls.len() as f64).max(0.0);
    let mut parts = Vec::new();
    if let Some(answer) = step.answer_body.as_ref() {
        parts.push(format!("{} · {}", translate("detail.answer", &[]), answer));
    }
    if !step.calls.is_empty() || hidden > 0.0 {
        parts.push(translate(
            "detail.calls",
            &params(&[("count", format_number(all_calls))]),
        ));
        if total > 0.0 {
            parts.push(translate(
                "detail.chars",
                &params(&[("chars", format_tokens(Some(total)))]),
            ));
        }
        for call in &step.calls {
            let mut line = format!(
                "{} {}",
                call.name.as_deref().unwrap_or("?"),
                call.hint.as_deref().unwrap_or("")
            );
            if let Some(ms) = call.ms {
                line.push_str(&format!(" · {}", format_ms(Some(ms))));
            }
            if let Some(text) = call.text.as_ref() {
                line.push_str(" · ");
                line.push_str(text);
            }
            parts.push(line);
        }
        if hidden > 0.0 {
            parts.push(translate(
                "detail.hidden",
                &params(&[
                    ("count", format_number(hidden)),
                    ("limit", CALL_LIMIT.to_string()),
                ]),
            ));
        }
    }
    let wrap = state.wrap.unwrap_or(false);
    let detail = StepDetailModel {
        answer_body: step.answer_body.clone(),
        answer_truncated: step.answer_truncated,
        answer_chars: step.answer_body.as_deref().map(js_len_value).unwrap_or(0.0),
        all_calls,
        output_chars: total,
        hidden_calls: hidden,
        wrap,
        blocks: step
            .calls
            .iter()
            .map(|call| {
                call_block_model(call, state.raw.get(&call.call_id).copied().unwrap_or(false))
            })
            .collect(),
    };
    StatsRowModel {
        kind: RowKind::StepDetail,
        key: format!("detail:{}:{}", turn.turn, step.step),
        turn: turn.turn,
        step: Some(step.step),
        scope: String::new(),
        prompt: String::new(),
        prompt_label: String::new(),
        prompt_title: String::new(),
        did: parts.join("\n"),
        did_tools: Vec::new(),
        did_output: None,
        context: String::new(),
        context_delta: None,
        metrics: Vec::new(),
        time: TimeBreakdown::default(),
        title: String::new(),
        expanded: true,
        clickable: false,
        error: step.tool_errors > 0.0,
        markers: Vec::new(),
        actions: Vec::new(),
        detail: Some(detail),
        prompt_images: Vec::new(),
    }
}

/// Step-list control row facts for long/filterable turns.
pub fn step_controls_model(
    turn: &StatsTurnMetrics,
    state: &StepViewState,
) -> Option<StatsRowModel> {
    let total = turn.steps.len();
    if total <= STEP_LIMIT && state.filter.is_none() {
        return None;
    }
    let (pool, shown) = steps_of(turn, state);
    let mut parts = vec![translate(
        "steps.total",
        &params(&[("total", format_number(total as f64))]),
    )];
    let mut actions = Vec::new();
    for item in &turn.tools {
        parts.push(format!("{} ×{}", item.name, format_number(item.count)));
        actions.push(StepControlModel {
            action: StepControlAction::ToggleFilter(item.name.clone()),
            caption: format!("{} ×{}", item.name, format_number(item.count)),
            active: state.filter.as_deref() == Some(item.name.as_str()),
            title: translate("steps.filter", &params(&[("tool", item.name.clone())])),
        });
    }
    if let Some(filter) = state.filter.as_ref() {
        parts.push(translate(
            "steps.matched",
            &params(&[
                ("count", format_number(pool.len() as f64)),
                ("tool", filter.clone()),
            ]),
        ));
        parts.push(translate("steps.clear", &[]));
        actions.push(StepControlModel {
            action: StepControlAction::ClearFilter,
            caption: translate("steps.clear", &[]),
            active: false,
            title: String::new(),
        });
    }
    if state.mode == Some(StepListMode::All) && pool.len() > STEP_LIMIT {
        let caption = translate("steps.tail", &params(&[("limit", STEP_LIMIT.to_string())]));
        parts.push(caption.clone());
        actions.push(StepControlModel {
            action: StepControlAction::Tail,
            caption,
            active: false,
            title: String::new(),
        });
    } else if shown.len() < pool.len() {
        let caption = translate(
            "steps.all",
            &params(&[("total", format_number(pool.len() as f64))]),
        );
        parts.push(caption.clone());
        actions.push(StepControlModel {
            action: StepControlAction::All,
            caption,
            active: false,
            title: String::new(),
        });
    }
    Some(StatsRowModel {
        kind: RowKind::StepControls,
        key: format!("more:{}", turn.turn),
        turn: turn.turn,
        step: None,
        scope: String::new(),
        prompt: String::new(),
        prompt_label: String::new(),
        prompt_title: String::new(),
        did: parts.join(" · "),
        did_tools: Vec::new(),
        did_output: None,
        context: String::new(),
        context_delta: None,
        metrics: Vec::new(),
        time: TimeBreakdown::default(),
        title: String::new(),
        expanded: false,
        clickable: false,
        error: false,
        markers: Vec::new(),
        actions,
        detail: None,
        prompt_images: Vec::new(),
    })
}

/// Rendered row models of one turn: header, controls, steps, detail rows, and
/// interleaved compaction/event rows in exact source ordering.
pub fn turn_row_models(
    turn: &StatsTurnMetrics,
    open: bool,
    state: &StepViewState,
    now: f64,
    turn_scale: f64,
    context_mode: ContextMode,
    show_events: bool,
    show_context_delta: bool,
    context_delta: Option<f64>,
) -> Vec<StatsRowModel> {
    let mut rows = vec![turn_row_model(
        turn,
        open,
        now,
        turn_scale,
        context_mode,
        context_delta,
    )];
    if !open {
        return rows;
    }
    if let Some(controls) = step_controls_model(turn, state) {
        rows.push(controls);
    }
    let gaps = step_gaps(turn);
    let deltas = if show_context_delta {
        context_deltas(turn)
    } else {
        BTreeMap::new()
    };
    let step_scale = turn.steps.iter().fold(0.0, |max, step| {
        total_span(&TimeValues::from(step), now)
            .map_or(max, |span| if span > max { span } else { max })
    });
    let (_, shown) = steps_of(turn, state);
    let compactions: Vec<&StatsCompactionMetrics> = if show_events {
        turn.compactions.iter().collect()
    } else {
        Vec::new()
    };
    let events: Vec<&StatsEventMetrics> = if show_events {
        turn.events.iter().collect()
    } else {
        Vec::new()
    };
    let mut next_compaction = 0usize;
    let mut next_event = 0usize;
    for step in shown {
        while next_compaction < compactions.len()
            && compactions[next_compaction].start_time <= step.start_time.unwrap_or(f64::INFINITY)
        {
            rows.push(compaction_row_model(
                turn.turn,
                compactions[next_compaction],
                now,
                step_scale,
            ));
            next_compaction += 1;
        }
        while next_event < events.len()
            && events[next_event].time <= step.start_time.unwrap_or(f64::INFINITY)
        {
            rows.push(event_row_model(turn.turn, events[next_event]));
            next_event += 1;
        }
        let gap = gaps.get(&key(step.step)).copied();
        rows.push(step_row_model(
            turn,
            step,
            state,
            now,
            step_scale,
            gap,
            deltas.get(&key(step.step)).copied(),
        ));
        if state.open.get(&key(step.step)).copied().unwrap_or(false) {
            rows.push(step_detail_model(turn, step, state));
        }
    }
    while next_compaction < compactions.len() {
        rows.push(compaction_row_model(
            turn.turn,
            compactions[next_compaction],
            now,
            step_scale,
        ));
        next_compaction += 1;
    }
    while next_event < events.len() {
        rows.push(event_row_model(turn.turn, events[next_event]));
        next_event += 1;
    }
    rows
}

/// Total row model.
pub fn totals_row_model(totals: &StatsTotals, full: bool, now: f64) -> StatsRowModel {
    let cells = metrics_cells(&MetricsValues::from(totals));
    StatsRowModel {
        kind: RowKind::Totals,
        key: if full {
            "totals:full".into()
        } else {
            "totals:window".into()
        },
        turn: 0.0,
        step: None,
        scope: format!(
            "{} · {}",
            translate(if full { "totals.full" } else { "totals.window" }, &[]),
            translate(
                "summary",
                &params(&[
                    ("turns", format_number(totals.turn_count)),
                    ("steps", format_number(totals.step_count)),
                ]),
            )
        ),
        prompt: String::new(),
        prompt_label: String::new(),
        prompt_title: String::new(),
        did: String::new(),
        did_tools: Vec::new(),
        did_output: None,
        context: format_tokens_short(totals.context),
        context_delta: None,
        metrics: metrics_strings(&cells),
        time: time_breakdown(
            &TimeValues::from(totals),
            totals.wall.unwrap_or(0.0),
            None,
            now,
        ),
        title: translate(
            if full {
                "totals.full.title"
            } else {
                "totals.window.title"
            },
            &[],
        ),
        expanded: false,
        clickable: false,
        error: false,
        markers: Vec::new(),
        actions: Vec::new(),
        detail: None,
        prompt_images: Vec::new(),
    }
}

/// Clock text used by the turn header tooltip.
pub fn turn_started_tooltip(turn: &StatsTurnMetrics) -> Option<String> {
    turn.start_time.map(|time| {
        translate(
            "turn.started",
            &params(&[("time", format_date_time(Some(time)))]),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u072a::contract::StatsToolCount;

    #[test]
    fn stable_tone_matches_fixed_and_hashed_palette() {
        assert_eq!(tone_index(Some("read")), 0);
        assert_eq!(tone_index(Some("write")), 2);
        assert_eq!(tone_index(None), 7);
        assert!(tone_index(Some("unknown-tool")) < 8);
    }

    #[test]
    fn time_breakdown_matches_square_root_bar_semantics() {
        let value = TimeValues {
            running: false,
            start_time: Some(0.0),
            wall: Some(100.0),
            ttft: Some(25.0),
            model: Some(75.0),
            tool: Some(25.0),
            tool_wall: Some(10.0),
        };
        let breakdown = time_breakdown(&value, 400.0, None, 0.0);
        assert_eq!(breakdown.fill_percent, 50);
        assert_eq!(breakdown.ttft, 25.0);
        assert_eq!(breakdown.decode, 50.0);
        assert_eq!(breakdown.tool, 10.0);
        assert_eq!(breakdown.rest, 15.0);
        assert_eq!(breakdown.segments.len(), 4);
    }

    #[test]
    fn steps_filter_then_tail() {
        let mut turn = StatsTurnMetrics {
            turn: 1.0,
            steps: Vec::new(),
            start_time: None,
            context: None,
            ttft: None,
            ttft_pending: 0.0,
            model: None,
            model_pending: 0.0,
            decode: None,
            tps: None,
            output: None,
            tool: None,
            tool_wall: None,
            tool_pending: 0.0,
            tools: Vec::new(),
            cache_hit: None,
            cache_read: None,
            cache_write: None,
            cache_context: None,
            retries: 0.0,
            tool_errors: 0.0,
            tool_output: 0.0,
            last_step_wall: None,
            running: false,
            interrupted: false,
            aborted: false,
            wall: None,
            compactions: Vec::new(),
            events: Vec::new(),
            prompt: None,
            prompt_images: Vec::new(),
            prompt_source: None,
            prompt_sender: None,
            answer: None,
        };
        for index in 0..30 {
            let mut step = StatsStepMetrics {
                turn: 1.0,
                step: index as f64,
                ..Default::default()
            };
            if index % 2 == 0 {
                step.tools = vec![StatsToolCount {
                    name: "read".into(),
                    count: 1.0,
                }];
            }
            turn.steps.push(step);
        }
        let state = StepViewState {
            filter: Some("read".into()),
            ..Default::default()
        };
        let (pool, shown) = steps_of(&turn, &state);
        assert_eq!(pool.len(), 15);
        assert_eq!(shown.len(), 15);
        let state = StepViewState::default();
        let (_, shown) = steps_of(&turn, &state);
        assert_eq!(shown.len(), STEP_LIMIT);
        assert_eq!(shown[0].step, 6.0);
    }
    #[test]
    fn line_diff_file_content_and_call_body_match_source_rules() {
        let rows = line_diff(Some("a\nb\nc"), Some("a\nx\nc"));
        assert_eq!(
            rows.iter()
                .map(|row| (row.sign, row.text.as_str()))
                .collect::<Vec<_>>(),
            vec![(' ', "a"), ('+', "x"), ('−', "b"), (' ', "c"),]
        );
        let file = file_content_of(Some(
            "<path>/tmp/a.rs</path>\n<content>\n  12: alpha\n13: beta\n</content>",
        ))
        .unwrap();
        assert_eq!(file.path.as_deref(), Some("/tmp/a.rs"));
        assert_eq!(file.body, "  12: alpha\n13: beta\n");
        let call = StatsCall {
            name: Some("read".into()),
            text: Some("<path>/tmp/a.rs</path>\n<content>\n  12: alpha\n</content>".into()),
            ..Default::default()
        };
        match call_body_model(&call, false) {
            CallBodyModel::File { lines, .. } => assert_eq!(lines[0].text, "alpha"),
            other => panic!("expected file body, got {other:?}"),
        }
        assert_eq!(pretty_arguments("{\"a\":1}"), "{\n  \"a\": 1\n}");
    }
}
