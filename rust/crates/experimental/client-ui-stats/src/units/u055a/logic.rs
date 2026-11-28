//! Exact platform-neutral row behavior of `StatsTable.tsx`.

use super::format::{
    DASH, bar_share, format_chars, format_clock, format_ms, format_percent, format_tokens,
    format_tokens_short, format_tps,
};
use super::model::{
    COLUMNS, MetricsValues, NumericColumn, StatsCall, StatsEventKind, StatsEventMetrics,
    StatsStepMetrics, StatsTurnMetrics, StepListMode, StepViewState, TimeState, ViewMode, finite,
};
use dsh_prelude::serde_json;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// Steps one turn renders before the "show all" control appears.
pub const STEP_LIMIT: usize = 24;
/// Distance from the scroll top, in pixels, that requests one older history page.
pub const LOAD_OLDER_THRESHOLD: f64 = 64.0;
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
/// Maximum number of calls retained in one step accordion, mirrored from stats-fold.
pub const CALL_LIMIT: usize = 100;

/// Namespace-bound translator threaded through the Statistics table.
///
/// The locale dictionaries are owned by the neighboring migration unit; this
/// row renderer deliberately depends only on the typed translation function so
/// host integration can supply the active locale without duplicating copy here.
pub type StatsTranslate = Arc<dyn Fn(&str, &BTreeMap<String, String>) -> String + Send + Sync>;

/// Build translation parameters in call-site order.
pub fn translate_params<const N: usize>(pairs: [(&str, String); N]) -> BTreeMap<String, String> {
    pairs
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect()
}

/// Invoke the namespace translator.
pub fn tr(t: &StatsTranslate, key: &str, params: &BTreeMap<String, String>) -> String {
    t(key, params)
}

/// Join logical CSS-module classes into one class list, dropping absent entries.
pub fn cx(names: &[Option<&str>]) -> String {
    names
        .iter()
        .flatten()
        .copied()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Fixed palette indexes for tools that keep one tone across sessions.
pub fn fixed_tool_tone(name: &str) -> Option<usize> {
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
///
/// The hash iterates UTF-16 code units because the oracle uses JavaScript
/// `charCodeAt`; this matters for non-BMP tool names.
pub fn tone_index(name: Option<&str>) -> usize {
    let Some(name) = name else {
        return 7;
    };
    if let Some(fixed) = fixed_tool_tone(name) {
        return fixed;
    }
    let mut hash = 0usize;
    for unit in name.encode_utf16() {
        hash = (hash * 31 + usize::from(unit)) % 9973;
    }
    hash % 8
}

/// Logical CSS class carrying the tool tone for one call name.
pub fn tone_class(name: Option<&str>) -> String {
    format!("tone{}", tone_index(name))
}

/// Whether a row is running with no measured wall time yet.
pub fn is_time_running(value: &TimeState) -> bool {
    value.running && finite(value.wall).is_none() && finite(value.start_time).is_some()
}

/// Measured span; a running row falls back to the elapsed time at `now`.
pub fn total_span(value: &TimeState, now: f64) -> Option<f64> {
    if let Some(wall) = finite(value.wall) {
        return Some(wall);
    }
    if value.running {
        if let Some(start) = finite(value.start_time) {
            return Some((now - start).max(0.0));
        }
    }
    None
}

/// Default fold state of a turn the user never toggled.
pub fn default_turn_open(mode: ViewMode, turn_number: u64, latest_turn: Option<u64>) -> bool {
    match mode {
        ViewMode::All => true,
        ViewMode::None => false,
        ViewMode::Newest => Some(turn_number) == latest_turn,
    }
}

/// Split a text block into lines; an empty string has no lines.
pub fn split_lines(text: &str) -> Vec<String> {
    if text.is_empty() {
        Vec::new()
    } else {
        text.split('\n').map(str::to_owned).collect()
    }
}

/// Diff-sign union of one rendered code line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeSign {
    Context,
    Added,
    Removed,
}

impl CodeSign {
    pub fn as_char(self) -> char {
        match self {
            Self::Context => ' ',
            Self::Added => '+',
            Self::Removed => '−',
        }
    }
}

/// One rendered code line: diff sign plus the line text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeLine {
    pub sign: CodeSign,
    pub text: String,
}

/// Map a plain text block to code lines.
pub fn text_lines(text: &str) -> Vec<CodeLine> {
    split_lines(text)
        .into_iter()
        .map(|line| CodeLine {
            sign: CodeSign::Context,
            text: line,
        })
        .collect()
}

/// Readable argument body: parse and indent JSON by two spaces, or keep invalid
/// model-produced arguments verbatim.
pub fn pretty_arguments(args: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(args) {
        Ok(parsed) => serde_json::to_string_pretty(&parsed).unwrap_or_else(|_| args.to_owned()),
        Err(_) => args.to_owned(),
    }
}

/// Line-level diff: removal/addition rows for the parts that differ, common
/// lines kept in place. Above the size cap the two sides are shown whole.
pub fn line_diff(before: Option<&str>, after: Option<&str>) -> Vec<CodeLine> {
    let left = split_lines(before.unwrap_or(""));
    let right = split_lines(after.unwrap_or(""));
    if left.len() > DIFF_LINE_LIMIT || right.len() > DIFF_LINE_LIMIT {
        return left
            .into_iter()
            .map(|text| CodeLine {
                sign: CodeSign::Removed,
                text,
            })
            .chain(right.into_iter().map(|text| CodeLine {
                sign: CodeSign::Added,
                text,
            }))
            .collect();
    }

    let width = right.len() + 1;
    let mut table = vec![0usize; (left.len() + 1) * width];
    for row in 1..=left.len() {
        for column in 1..=right.len() {
            let value = if left[row - 1] == right[column - 1] {
                table[(row - 1) * width + column - 1] + 1
            } else {
                table[(row - 1) * width + column].max(table[row * width + column - 1])
            };
            table[row * width + column] = value;
        }
    }

    let mut rows = Vec::new();
    let mut row = left.len();
    let mut column = right.len();
    while row > 0 && column > 0 {
        if left[row - 1] == right[column - 1] {
            rows.push(CodeLine {
                sign: CodeSign::Context,
                text: left[row - 1].clone(),
            });
            row -= 1;
            column -= 1;
        } else if table[(row - 1) * width + column] >= table[row * width + column - 1] {
            rows.push(CodeLine {
                sign: CodeSign::Removed,
                text: left[row - 1].clone(),
            });
            row -= 1;
        } else {
            rows.push(CodeLine {
                sign: CodeSign::Added,
                text: right[column - 1].clone(),
            });
            column -= 1;
        }
    }
    while row > 0 {
        rows.push(CodeLine {
            sign: CodeSign::Removed,
            text: left[row - 1].clone(),
        });
        row -= 1;
    }
    while column > 0 {
        rows.push(CodeLine {
            sign: CodeSign::Added,
            text: right[column - 1].clone(),
        });
        column -= 1;
    }
    rows.reverse();
    rows
}

/// File body unwrapped from a `read` tool result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileContent {
    pub path: Option<String>,
    pub body: String,
}

fn extract_tag<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = text.find(&open)? + open.len();
    let end = text[start..].find(&close)? + start;
    Some(&text[start..end])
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
        .unwrap_or(&text[body_start..close]);
    let path = extract_tag(text, "path").map(str::trim).map(str::to_owned);
    Some(FileContent {
        path,
        body: body.to_owned(),
    })
}

/// Logical CSS class of one code line by its diff sign.
pub fn line_class(sign: CodeSign) -> &'static str {
    match sign {
        CodeSign::Added => "diffAdd",
        CodeSign::Removed => "diffDel",
        CodeSign::Context => "codeLine",
    }
}

/// The body text copied from a call in the selected raw/rendered mode.
pub fn call_clipboard_value(call: &StatsCall, raw: bool) -> String {
    if raw {
        if let Some(args) = &call.args {
            return pretty_arguments(args);
        }
    }
    if let Some(text) = &call.text {
        return text.clone();
    }
    [
        call.before.as_deref().unwrap_or(""),
        call.after.as_deref().unwrap_or(""),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join("\n")
}

/// Metadata fragments in a call block header.
pub fn call_meta(call: &StatsCall, t: &StatsTranslate) -> Vec<String> {
    let mut meta = Vec::new();
    if let Some(chars) = finite(call.chars) {
        meta.push(tr(
            t,
            "detail.chars",
            &translate_params([("chars", format_tokens(Some(chars)))]),
        ));
    }
    if let Some(lines) = finite(call.lines) {
        meta.push(tr(
            t,
            "detail.lines",
            &translate_params([("lines", format_tokens(Some(lines)))]),
        ));
    }
    if finite(call.ms).is_some() {
        meta.push(format_ms(call.ms));
    }
    meta
}

/// Group calls by tool name and target so `×2` means one target twice.
#[derive(Clone, Debug, PartialEq)]
pub struct CallGroup {
    pub key: String,
    pub name: Option<String>,
    pub hint: Option<String>,
    pub calls: Vec<StatsCall>,
}

/// Group calls by tool name and target in first-seen order.
pub fn call_groups(calls: &[StatsCall]) -> Vec<CallGroup> {
    let mut positions: HashMap<String, usize> = HashMap::new();
    let mut groups: Vec<CallGroup> = Vec::new();
    for call in calls {
        let key = format!(
            "{}\0{}",
            call.name.as_deref().unwrap_or(""),
            call.hint.as_deref().unwrap_or("")
        );
        if let Some(index) = positions.get(&key).copied() {
            groups[index].calls.push(call.clone());
        } else {
            positions.insert(key.clone(), groups.len());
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
pub fn step_gaps(turn: &StatsTurnMetrics) -> BTreeMap<u64, f64> {
    let mut gaps = BTreeMap::new();
    let mut previous_end: Option<f64> = None;
    for step in &turn.steps {
        if let (Some(previous), Some(start)) = (finite(previous_end), finite(step.start_time)) {
            if start > previous {
                gaps.insert(step.step, start - previous);
            }
        }
        if finite(step.end_time).is_some() {
            previous_end = step.end_time;
        }
    }
    gaps
}

/// Context change of each step against the previous measured step in its turn.
pub fn context_deltas(turn: &StatsTurnMetrics) -> BTreeMap<u64, f64> {
    let mut deltas = BTreeMap::new();
    let mut previous: Option<f64> = None;
    for step in &turn.steps {
        let Some(context) = finite(step.context) else {
            continue;
        };
        if let Some(before) = previous {
            if context != before {
                deltas.insert(step.step, context - before);
            }
        }
        previous = Some(context);
    }
    deltas
}

/// Step slice shown for one turn: filtered pool, then the newest STEP_LIMIT.
pub struct StepSlice<'a> {
    pub pool: Vec<&'a StatsStepMetrics>,
    pub shown: Vec<&'a StatsStepMetrics>,
}

/// Step slice shown for one turn: filtered pool, then the newest STEP_LIMIT.
pub fn steps_of<'a>(turn: &'a StatsTurnMetrics, state: &StepViewState) -> StepSlice<'a> {
    let pool: Vec<&StatsStepMetrics> = match &state.filter {
        None => turn.steps.iter().collect(),
        Some(filter) => turn
            .steps
            .iter()
            .filter(|step| step.tools.iter().any(|item| &item.name == filter))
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
    StepSlice { pool, shown }
}

/// One table cell holding a formatted number plus the tooltip for its source.
pub fn metric_cell(
    value: Option<f64>,
    format: fn(Option<f64>) -> String,
    t: &StatsTranslate,
    pending: Option<u64>,
) -> super::model::CellText {
    let Some(value) = finite(value) else {
        return super::model::CellText {
            text: DASH.to_owned(),
            title: tr(t, "unknown", &BTreeMap::new()),
        };
    };
    let text = format(Some(value));
    if pending.unwrap_or(0) == 0 {
        return super::model::CellText {
            text,
            title: String::new(),
        };
    }
    super::model::CellText {
        text: format!("≥ {text}"),
        title: tr(
            t,
            "partial",
            &translate_params([("count", pending.unwrap_or(0).to_string())]),
        ),
    }
}

fn column_read(name: NumericColumn, value: &MetricsValues) -> Option<f64> {
    match name {
        NumericColumn::Context => value.context,
        NumericColumn::Output => value.output,
        NumericColumn::Cache => value.cache_hit,
        NumericColumn::Ttft => value.ttft,
        NumericColumn::Model => value.model,
        NumericColumn::Tps => value.tps,
        NumericColumn::Tool => value.tool,
    }
}

fn column_format(name: NumericColumn) -> fn(Option<f64>) -> String {
    match name {
        NumericColumn::Context | NumericColumn::Output => format_tokens_short,
        NumericColumn::Cache => format_percent,
        NumericColumn::Ttft | NumericColumn::Model | NumericColumn::Tool => format_ms,
        NumericColumn::Tps => format_tps,
    }
}

fn column_partial(name: NumericColumn, value: &MetricsValues) -> Option<u64> {
    match name {
        NumericColumn::Ttft => value.ttft_pending,
        NumericColumn::Model => value.model_pending,
        NumericColumn::Tool => value.tool_pending,
        _ => None,
    }
}

fn cache_column_detail(value: &MetricsValues, t: &StatsTranslate) -> String {
    if finite(value.cache_hit).is_none() {
        return String::new();
    }
    if finite(value.cache_read).is_none() && finite(value.cache_write).is_none() {
        return tr(t, "column.cache.title", &BTreeMap::new());
    }
    let read = finite(value.cache_read).unwrap_or(0.0);
    let write = finite(value.cache_write).unwrap_or(0.0);
    let context = finite(value.cache_context)
        .or_else(|| finite(value.context))
        .unwrap_or(read + write);
    let input = (context - read - write).max(0.0);
    tr(
        t,
        "cache.detail",
        &translate_params([
            ("read", format_tokens(Some(read))),
            ("input", format_tokens(Some(input))),
            ("write", format_tokens(Some(write))),
        ]),
    )
}

/// All numeric cells of one row, in table order.
pub fn metrics_cells(value: &MetricsValues, t: &StatsTranslate) -> Vec<super::model::MetricCell> {
    COLUMNS
        .into_iter()
        .map(|name| {
            let cell = metric_cell(
                column_read(name, value),
                column_format(name),
                t,
                column_partial(name, value),
            );
            let title = if name == NumericColumn::Cache {
                let detail = cache_column_detail(value, t);
                if detail.is_empty() {
                    cell.title.clone()
                } else {
                    detail
                }
            } else {
                cell.title.clone()
            };
            super::model::MetricCell {
                name,
                text: cell.text,
                title,
            }
        })
        .collect()
}

/// Exact derived values of one time-composition cell.
#[derive(Clone, Debug, PartialEq)]
pub struct TimeBreakdown {
    pub total: Option<f64>,
    pub running: bool,
    pub ttft: f64,
    pub decode: f64,
    pub tool: f64,
    pub rest: f64,
    pub share: f64,
    pub tooltip_parts: Vec<String>,
    pub display: String,
}

/// Compute the time-composition cell: four stacked segments plus the measured total.
pub fn time_breakdown(
    value: &TimeState,
    scale: f64,
    gap: Option<f64>,
    now: f64,
    t: &StatsTranslate,
) -> TimeBreakdown {
    let Some(total) = total_span(value, now).filter(|total| *total > 0.0) else {
        return TimeBreakdown {
            total: None,
            running: false,
            ttft: 0.0,
            decode: 0.0,
            tool: 0.0,
            rest: 0.0,
            share: 0.0,
            tooltip_parts: vec![tr(t, "unknown", &BTreeMap::new())],
            display: DASH.to_owned(),
        };
    };
    let running = is_time_running(value);
    let ttft = finite(value.ttft).map_or(0.0, |ttft| ttft.min(total));
    let model = finite(value.model).map_or(ttft, |model| model.min(total));
    let tool_span = finite(value.tool_wall).or_else(|| finite(value.tool));
    let tool = tool_span.map_or(0.0, |tool| tool.min(total));
    let decode = (model - ttft).max(0.0);
    let rest = (total - model - tool).max(0.0);
    let share = bar_share(total, scale);
    let mut parts = Vec::new();
    if finite(value.start_time).is_some() {
        parts.push(tr(
            t,
            "bar.start",
            &translate_params([("clock", format_clock(value.start_time))]),
        ));
    }
    parts.extend([
        tr(
            t,
            "bar.ttft",
            &translate_params([("value", format_ms(Some(ttft)))]),
        ),
        tr(
            t,
            "bar.gen",
            &translate_params([("value", format_ms(Some(decode)))]),
        ),
        tr(
            t,
            "bar.tool",
            &translate_params([("value", format_ms(Some(tool)))]),
        ),
        tr(
            t,
            "bar.rest",
            &translate_params([("value", format_ms(Some(rest)))]),
        ),
        tr(
            t,
            "bar.wall",
            &translate_params([("value", format_ms(Some(total)))]),
        ),
    ]);
    if let Some(gap) = gap.filter(|gap| *gap > 0.0) {
        parts.push(tr(
            t,
            "bar.gap",
            &translate_params([("value", format_ms(Some(gap)))]),
        ));
    }
    if running {
        parts.push(tr(t, "bar.running", &BTreeMap::new()));
    }
    let formatted = format_ms(Some(total));
    TimeBreakdown {
        total: Some(total),
        running,
        ttft,
        decode,
        tool,
        rest,
        share,
        tooltip_parts: parts,
        display: if running {
            format!("≥ {formatted}")
        } else {
            formatted
        },
    }
}

/// One output-size summary segment after a call group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolStatSegment {
    pub class_name: &'static str,
    pub text: String,
}

/// Tool output summary shown after a call group in the did column.
pub fn tool_stat(name: &str, calls: &[StatsCall], t: &StatsTranslate) -> Vec<ToolStatSegment> {
    if name == "read" {
        let lines = calls
            .iter()
            .filter_map(|call| finite(call.lines))
            .sum::<f64>();
        if lines <= 0.0 {
            return Vec::new();
        }
        return vec![ToolStatSegment {
            class_name: "didStat",
            text: format!(
                " {}",
                tr(
                    t,
                    "did.lines",
                    &translate_params([("lines", format_tokens(Some(lines)))])
                )
            ),
        }];
    }
    if matches!(name, "edit" | "write" | "apply_patch") {
        let added = calls
            .iter()
            .filter_map(|call| finite(call.added))
            .sum::<f64>();
        let removed = calls
            .iter()
            .filter_map(|call| finite(call.removed))
            .sum::<f64>();
        if added == 0.0 && removed == 0.0 {
            return Vec::new();
        }
        let mut segments = vec![ToolStatSegment {
            class_name: "didStat",
            text: " ".to_owned(),
        }];
        if added > 0.0 {
            let suffix = if removed > 0.0 {
                String::new()
            } else {
                format!(" {}", tr(t, "did.lines.unit", &BTreeMap::new()))
            };
            segments.push(ToolStatSegment {
                class_name: "added",
                text: format!("+{}{suffix}", format_tokens(Some(added))),
            });
        }
        if added > 0.0 && removed > 0.0 {
            segments.push(ToolStatSegment {
                class_name: "didStat",
                text: " ".to_owned(),
            });
        }
        if removed > 0.0 {
            let suffix = if added > 0.0 {
                String::new()
            } else {
                format!(" {}", tr(t, "did.lines.unit", &BTreeMap::new()))
            };
            segments.push(ToolStatSegment {
                class_name: "removed",
                text: format!("−{}{suffix}", format_tokens(Some(removed))),
            });
        }
        return segments;
    }
    let chars = calls
        .iter()
        .filter_map(|call| finite(call.chars))
        .sum::<f64>();
    if chars > 0.0 {
        vec![ToolStatSegment {
            class_name: "didStat",
            text: format!(
                " {}",
                tr(
                    t,
                    "did.chars",
                    &translate_params([("chars", format_chars(Some(chars)))])
                )
            ),
        }]
    } else {
        Vec::new()
    }
}

/// First non-empty answer line appended beside the answer label.
pub fn answer_preview_line(answer: Option<&str>) -> Option<String> {
    let answer = answer?;
    let line = answer.split('\n').find(|part| !part.trim().is_empty())?;
    let trimmed = line.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn exact_word_frame(rest: &str, suffix: &str) -> bool {
    let Some(end) = rest.find(char::is_whitespace) else {
        return false;
    };
    if end == 0 {
        return false;
    }
    let after_name = &rest[end..];
    let Some(first) = after_name.chars().next() else {
        return false;
    };
    after_name[first.len_utf8()..].starts_with(suffix)
}

fn match_agent_frame(text: &str) -> bool {
    text.strip_prefix("Agent ")
        .is_some_and(|rest| exact_word_frame(rest, "sent a message:"))
}

fn match_subagent_frame(text: &str) -> bool {
    text.strip_prefix("Background subagent ")
        .is_some_and(|rest| exact_word_frame(rest, "finished"))
}

fn strip_agent_frame(text: &str) -> String {
    if !match_agent_frame(text) {
        return text.to_owned();
    }
    let marker = "sent a message:";
    let Some(index) = text.find(marker) else {
        return text.to_owned();
    };
    text[index + marker.len()..].trim_start().to_owned()
}

fn strip_subagent_frame(text: &str) -> String {
    if !match_subagent_frame(text) {
        return text.to_owned();
    }
    let Some(rest) = text.strip_prefix("Background subagent ") else {
        return text.to_owned();
    };
    let Some(end) = rest.find(char::is_whitespace) else {
        return text.to_owned();
    };
    let after_name = &rest[end..];
    let Some(first) = after_name.chars().next() else {
        return text.to_owned();
    };
    after_name[first.len_utf8()..]
        .strip_prefix("finished")
        .map_or_else(|| text.to_owned(), |body| body.trim_start().to_owned())
}

/// Localized label for one automated turn trigger.
pub fn trigger_label(source: &str, t: &StatsTranslate) -> String {
    let key = match source {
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
    };
    tr(t, key, &BTreeMap::new())
}

/// Label of the concrete wake frame, falling back to the producer source kind.
pub fn trigger_label_of(text: &str, source: &str, t: &StatsTranslate) -> String {
    if text.starts_with("Team message from ") {
        return tr(t, "trigger.team-message", &BTreeMap::new());
    }
    if source == "subagent-settled" && match_subagent_frame(text) {
        return tr(t, "trigger.subagent-settled", &BTreeMap::new());
    }
    if source == "agent-message" && match_agent_frame(text) {
        return tr(t, "trigger.agent-message", &BTreeMap::new());
    }
    trigger_label(source, t)
}

/// Remove the transport framing so only the message body is previewed.
pub fn trigger_body_of(text: &str) -> String {
    if let Some(rest) = text.strip_prefix("Team message from ") {
        if let Some(colon) = rest.find(':') {
            return rest[colon + 1..].trim_start().to_owned();
        }
        return text.to_owned();
    }
    let without_agent = strip_agent_frame(text);
    if without_agent != text {
        return without_agent;
    }
    strip_subagent_frame(text)
}

/// Localized label of one non-step event kind.
pub fn event_label(kind: StatsEventKind, t: &StatsTranslate) -> String {
    let key = match kind {
        StatsEventKind::RequestHeader => "event.request-header",
        StatsEventKind::SystemPrompt => "event.system-prompt",
        StatsEventKind::ToolSet => "event.tool-set",
        StatsEventKind::ContextPrune => "event.context-prune",
        StatsEventKind::RequestContext => "event.request-context",
        StatsEventKind::ModelRetry => "event.model-retry",
        StatsEventKind::ModelAttempt => "event.model-attempt",
        StatsEventKind::ContextRefresh => "event.context-refresh",
        StatsEventKind::Approval => "event.approval",
    };
    tr(t, key, &BTreeMap::new())
}

/// Localized request-header reason.
pub fn event_reason(reason: Option<&str>, t: &StatsTranslate) -> String {
    match reason {
        Some("initial") => tr(t, "event.reason.initial", &BTreeMap::new()),
        Some("resume") => tr(t, "event.reason.resume", &BTreeMap::new()),
        Some("change") => tr(t, "event.reason.change", &BTreeMap::new()),
        Some("series") => tr(t, "event.reason.series", &BTreeMap::new()),
        _ => reason.unwrap_or("").to_owned(),
    }
}

/// Localized system-message operation.
pub fn event_action(action: Option<super::model::SurfaceOp>, t: &StatsTranslate) -> String {
    match action {
        Some(super::model::SurfaceOp::Append) => tr(t, "event.system.append", &BTreeMap::new()),
        Some(super::model::SurfaceOp::Replace) => tr(t, "event.system.replace", &BTreeMap::new()),
        Some(super::model::SurfaceOp::Clear) => tr(t, "event.system.clear", &BTreeMap::new()),
        None => String::new(),
    }
}

/// Localized Context refresh source.
pub fn event_source(source: Option<&str>, t: &StatsTranslate) -> String {
    match source {
        Some("runtime-context") => tr(t, "event.source.runtime", &BTreeMap::new()),
        Some("time-context") => tr(t, "event.source.time", &BTreeMap::new()),
        _ => source.unwrap_or("").to_owned(),
    }
}

/// Localized approval state or outcome.
pub fn event_approval(status: Option<&str>, t: &StatsTranslate) -> String {
    match status {
        Some("asked") => tr(t, "event.approval.asked", &BTreeMap::new()),
        Some("allowed-once") => tr(t, "event.approval.allowed", &BTreeMap::new()),
        Some("rejected") => tr(t, "event.approval.rejected", &BTreeMap::new()),
        Some("cancelled") => tr(t, "event.approval.cancelled", &BTreeMap::new()),
        Some("unavailable") => tr(t, "event.approval.unavailable", &BTreeMap::new()),
        _ => status.unwrap_or("").to_owned(),
    }
}

/// One-line explanation of a non-step event.
pub fn event_detail(event: &StatsEventMetrics, t: &StatsTranslate) -> String {
    match event.kind {
        StatsEventKind::RequestHeader => {
            let detail = tr(
                t,
                "event.header.detail",
                &translate_params([
                    ("reason", event_reason(event.reason.as_deref(), t)),
                    ("tools", event.tool_count.unwrap_or(0).to_string()),
                ]),
            );
            if event.series {
                format!("{detail} · {}", tr(t, "event.series", &BTreeMap::new()))
            } else {
                detail
            }
        }
        StatsEventKind::SystemPrompt => tr(
            t,
            "event.system.detail",
            &translate_params([
                ("action", event_action(event.surface_op, t)),
                ("chars", format_chars(event.chars)),
            ]),
        ),
        StatsEventKind::ToolSet => {
            let mut parts = Vec::new();
            if !event.added.is_empty() {
                parts.push(tr(
                    t,
                    "event.tools.added",
                    &translate_params([("tools", event.added.join(", "))]),
                ));
            }
            if !event.removed.is_empty() {
                parts.push(tr(
                    t,
                    "event.tools.removed",
                    &translate_params([("tools", event.removed.join(", "))]),
                ));
            }
            parts.join(" · ")
        }
        StatsEventKind::ContextPrune => tr(
            t,
            "event.prune.detail",
            &translate_params([("tokens", format_tokens(event.shadowed_tokens))]),
        ),
        StatsEventKind::RequestContext => tr(
            t,
            "event.context.detail",
            &translate_params([
                ("provider", event.provider.clone().unwrap_or_default()),
                ("model", event.model.clone().unwrap_or_default()),
                ("mode", event.status.clone().unwrap_or_default()),
            ]),
        ),
        StatsEventKind::ModelRetry => tr(
            t,
            "event.retry.detail",
            &translate_params([
                ("retry", event.retry.unwrap_or(0).to_string()),
                ("delay", format_ms(event.delay_ms)),
            ]),
        ),
        StatsEventKind::ModelAttempt => tr(t, "event.attempt.detail", &BTreeMap::new()),
        StatsEventKind::ContextRefresh => tr(
            t,
            "event.refresh.detail",
            &translate_params([
                ("source", event_source(event.status.as_deref(), t)),
                ("chars", format_chars(event.chars)),
            ]),
        ),
        StatsEventKind::Approval => tr(
            t,
            "event.approval.detail",
            &translate_params([
                ("status", event_approval(event.status.as_deref(), t)),
                ("tool", event.label.clone().unwrap_or_default()),
            ]),
        ),
    }
}

/// Side label shown in an event row's trigger column.
pub fn event_side_label(event: &StatsEventMetrics, t: &StatsTranslate) -> String {
    if event.provider.is_some() && event.model.is_some() {
        format!(
            "{} / {}",
            event.provider.as_deref().unwrap_or(""),
            event.model.as_deref().unwrap_or("")
        )
    } else {
        match event.kind {
            StatsEventKind::SystemPrompt => event_action(event.surface_op, t),
            StatsEventKind::ToolSet => tr(t, "event.tool-set", &BTreeMap::new()),
            StatsEventKind::ContextRefresh => event_source(event.status.as_deref(), t),
            StatsEventKind::Approval => event_approval(event.status.as_deref(), t),
            _ => String::new(),
        }
    }
}

/// Display name of one prompt image: its recorded name, otherwise its position.
pub fn image_name(
    attachment: &super::model::ImageAttachmentRef,
    index: usize,
    count: usize,
    t: &StatsTranslate,
) -> String {
    attachment.name.clone().unwrap_or_else(|| {
        tr(
            t,
            "imagePreview.alt",
            &translate_params([("index", index.to_string()), ("count", count.to_string())]),
        )
    })
}

/// Clipboard feedback state machine used by copy buttons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CopyStatus {
    #[default]
    Idle,
    Copied,
    Failed,
}

impl CopyStatus {
    pub fn label(self, t: &StatsTranslate) -> String {
        let key = match self {
            Self::Idle => "detail.copy",
            Self::Copied => "detail.copied",
            Self::Failed => "detail.copyFailed",
        };
        tr(t, key, &BTreeMap::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn translator() -> StatsTranslate {
        Arc::new(|key, params| {
            let mut out = key.to_owned();
            for (name, value) in params {
                out.push_str(&format!(" {name}={value}"));
            }
            out
        })
    }

    #[test]
    fn diff_keeps_common_lines_in_position() {
        let rows = line_diff(Some("a\nb\nc"), Some("a\nx\nc"));
        assert_eq!(
            rows.iter()
                .map(|line| (line.sign.as_char(), line.text.as_str()))
                .collect::<Vec<_>>(),
            vec![(' ', "a"), ('+', "x"), ('−', "b"), (' ', "c")]
        );
    }

    #[test]
    fn empty_string_has_no_lines_and_large_diff_uses_whole_sides() {
        assert!(split_lines("").is_empty());
        let before = (0..=DIFF_LINE_LIMIT)
            .map(|index| format!("b{index}"))
            .collect::<Vec<_>>()
            .join("\n");
        let rows = line_diff(Some(&before), Some("after"));
        assert_eq!(rows.len(), DIFF_LINE_LIMIT + 2);
        assert_eq!(rows[0].sign, CodeSign::Removed);
        assert_eq!(rows.last().map(|line| line.sign), Some(CodeSign::Added));
    }

    #[test]
    fn read_envelope_unwraps_path_content_and_one_initial_newline() {
        let file =
            file_content_of(Some("<path> /a.rs </path>\n<content>\n1: one\n</content>")).unwrap();
        assert_eq!(file.path.as_deref(), Some("/a.rs"));
        assert_eq!(file.body, "1: one\n");
    }

    #[test]
    fn tone_hash_matches_javascript_utf16_behavior() {
        assert_eq!(tone_index(None), 7);
        assert_eq!(tone_index(Some("read")), 0);
        assert_eq!(tone_index(Some("shell")), 4);
        assert!(tone_index(Some("unknown-tool")) < 8);
    }

    #[test]
    fn gaps_deltas_and_step_tail_match_contract() {
        let mut turn = StatsTurnMetrics::default();
        for index in 0..30u64 {
            turn.steps.push(StatsStepMetrics {
                turn: 1,
                step: index + 1,
                start_time: Some(index as f64 * 10_000.0),
                end_time: Some(index as f64 * 10_000.0 + 1_000.0),
                context: Some((index + 1) as f64 * 10.0),
                ..Default::default()
            });
        }
        let state = StepViewState::default();
        let slice = steps_of(&turn, &state);
        assert_eq!(slice.pool.len(), 30);
        assert_eq!(slice.shown.len(), STEP_LIMIT);
        assert_eq!(slice.shown[0].step, 7);
        assert!(step_gaps(&turn).values().all(|gap| *gap == 9_000.0));
        assert!(context_deltas(&turn).values().all(|delta| *delta == 10.0));
    }

    #[test]
    fn metrics_include_partial_lower_bound_and_cache_detail() {
        let t = translator();
        let values = MetricsValues {
            context: Some(100.0),
            output: Some(10.0),
            cache_hit: Some(0.5),
            ttft: Some(10.0),
            model: Some(100.0),
            tps: Some(2.0),
            tool: Some(20.0),
            cache_read: Some(40.0),
            cache_write: Some(10.0),
            cache_context: Some(100.0),
            tool_pending: Some(2),
            ..Default::default()
        };
        let cells = metrics_cells(&values, &t);
        assert_eq!(cells[NumericColumn::Tool as usize].text, "≥ 20 ms");
        assert!(
            cells[NumericColumn::Cache as usize]
                .title
                .contains("cache.detail")
        );
    }

    #[test]
    fn trigger_frames_strip_transport_prefixes() {
        assert_eq!(trigger_body_of("Team message from nehal: hello"), "hello");
        assert_eq!(
            trigger_body_of("Agent worker sent a message: hello"),
            "hello"
        );
        assert_eq!(
            trigger_body_of("Background subagent alpha finished hello"),
            "hello"
        );
    }
}
