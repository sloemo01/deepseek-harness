//! Event folding and per-step metric derivation for the Statistics table.
//! Mirrors `stats-fold.ts`.

use dsh_prelude::serde_json::{self, Value};

use crate::units::u072b::contract::{
    AssistantMessage, ContentBlock, ImageAttachmentRef, StatsCall, StatsStepMetrics,
    StatsStepState, StatsToolCount, StepMark, UserMessage, assistant_stream_first_token_time,
    extract_text_content, is_token_delta,
};
use crate::units::u072b::event::SessionEvent;
use crate::units::u072b::usage::{
    cache_hit_rate, cache_read_tokens, cache_write_tokens, context_tokens, output_tokens,
};

/// Result text kept per call for the accordion panel.
const TEXT_LIMIT: usize = 16_000;
/// Total result text kept per step; calls past the budget keep only their size.
const STEP_TEXT_BUDGET: usize = 48_000;
/// Before/after text kept per edit call.
const EDIT_TEXT_LIMIT: usize = 8_000;
/// Raw arguments kept per call.
const ARGS_LIMIT: usize = 2_000;
/// Calls listed per step.
pub const CALL_LIMIT: usize = 12;
/// Answer characters kept for the one-line Did preview.
const ANSWER_LIMIT: usize = 400;
/// Answer characters kept for the expandable body.
const ANSWER_BODY_LIMIT: usize = 16_000;

/// Length in UTF-16 code units, matching JavaScript's `string.length`.
fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// Longest prefix whose UTF-16 length fits `max_units`; never splits a scalar,
/// so an astral character at the cut boundary is dropped rather than halved.
fn utf16_take(text: &str, max_units: usize) -> String {
    let mut units = 0;
    let mut out = String::new();
    for ch in text.chars() {
        units += ch.len_utf16();
        if units > max_units {
            break;
        }
        out.push(ch);
    }
    out
}

/// Clamp text to one line and a maximum length.
fn clip(text: Option<&str>, max: usize) -> Option<String> {
    let text = text?;
    let value = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if value.is_empty() {
        return None;
    }
    if utf16_len(&value) <= max {
        Some(value)
    } else {
        let mut cut = utf16_take(&value, max - 1);
        cut.push('…');
        Some(cut)
    }
}

/// Keep the last two path segments; a full path adds nothing to a table cell.
fn short_path(value: Option<&str>) -> Option<String> {
    let value = value?;
    if value.is_empty() {
        return None;
    }
    let parts: Vec<&str> = value
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .collect();
    if parts.len() <= 2 {
        Some(value.to_string())
    } else {
        Some(parts[parts.len() - 2..].join("/"))
    }
}

/// Parse tool arguments into a field map, accepting structured Code-Mode values.
fn arguments_of(raw: &Value) -> Option<serde_json::Map<String, Value>> {
    match raw {
        Value::Object(map) => Some(map.clone()),
        Value::String(text) => {
            if text.is_empty() {
                return None;
            }
            match serde_json::from_str::<Value>(text) {
                Ok(Value::Object(map)) => Some(map),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Keep the first `limit` UTF-16 units, flagging whether anything was cut.
fn bounded_text(text: &str, limit: usize) -> (Option<String>, bool) {
    if text.is_empty() {
        return (None, false);
    }
    if utf16_len(text) <= limit {
        return (Some(text.to_string()), false);
    }
    (Some(utf16_take(text, limit)), true)
}

/// Raw arguments for the inspector, bounded and stringified when structured.
fn raw_args(raw: &Value) -> Option<String> {
    match raw {
        Value::String(text) => bounded_text(text, ARGS_LIMIT).0,
        Value::Null => None,
        other => {
            bounded_text(
                &serde_json::to_string(other).unwrap_or_default(),
                ARGS_LIMIT,
            )
            .0
        }
    }
}

/// Line count; an empty string counts as zero lines.
fn count_lines(text: &str) -> i64 {
    if text.is_empty() {
        return 0;
    }
    let mut lines = 1;
    for ch in text.chars() {
        if ch == '\n' {
            lines += 1;
        }
    }
    if text.ends_with('\n') {
        lines - 1
    } else {
        lines
    }
}

/// Longest common subsequence length, one rolling row; fine below 400 lines a side.
fn lcs_length(left: &[&str], right: &[&str]) -> usize {
    let width = right.len() + 1;
    let mut previous = vec![0usize; width];
    let mut current = vec![0usize; width];
    for row in 1..=left.len() {
        for column in 1..=right.len() {
            let up = previous[column];
            let left_cell = current[column - 1];
            current[column] = if left[row - 1] == right[column - 1] {
                previous[column - 1] + 1
            } else {
                up.max(left_cell)
            };
        }
        std::mem::swap(&mut previous, &mut current);
        current.fill(0);
    }
    previous[right.len()]
}

/// Lines actually added and removed by one replacement.
fn diff_lines(before: &str, after: &str) -> (i64, i64) {
    let left: Vec<&str> = if before.is_empty() {
        vec![]
    } else {
        before.split('\n').collect()
    };
    let right: Vec<&str> = if after.is_empty() {
        vec![]
    } else {
        after.split('\n').collect()
    };
    if left.is_empty() {
        return (right.len() as i64, 0);
    }
    if right.is_empty() {
        return (0, left.len() as i64);
    }
    if left.len() > 400 || right.len() > 400 {
        return (
            (right.len() as i64 - left.len() as i64).max(0),
            (left.len() as i64 - right.len() as i64).max(0),
        );
    }
    let common = lcs_length(&left, &right) as i64;
    (right.len() as i64 - common, left.len() as i64 - common)
}

fn pick_string<'a>(args: &'a serde_json::Map<String, Value>, keys: &[&str]) -> Option<&'a str> {
    for key in keys {
        if let Some(Value::String(value)) = args.get(*key) {
            return Some(value.as_str());
        }
    }
    None
}

struct EditDelta {
    added: i64,
    removed: i64,
    before: Option<String>,
    after: Option<String>,
}

/// Line delta of an edit or write call, or null when the tool has no such measure.
fn edit_delta(name: &str, raw: &Value) -> Option<EditDelta> {
    if name != "edit" && name != "write" && name != "apply_patch" {
        return None;
    }
    let args = arguments_of(raw)?;
    if name == "write" {
        let content = pick_string(&args, &["content", "text", "file_text"])?;
        return Some(EditDelta {
            added: count_lines(content),
            removed: 0,
            before: None,
            after: bounded_text(content, EDIT_TEXT_LIMIT).0,
        });
    }
    let before_text = pick_string(&args, &["old_string", "old_str", "old"]);
    let after_text = pick_string(&args, &["new_string", "new_str", "new"]);
    if before_text.is_none() && after_text.is_none() {
        return None;
    }
    let (added, removed) = diff_lines(before_text.unwrap_or(""), after_text.unwrap_or(""));
    Some(EditDelta {
        added,
        removed,
        before: bounded_text(before_text.unwrap_or(""), EDIT_TEXT_LIMIT).0,
        after: bounded_text(after_text.unwrap_or(""), EDIT_TEXT_LIMIT).0,
    })
}

fn pick_trimmed<'a>(args: &'a serde_json::Map<String, Value>, keys: &[&str]) -> Option<&'a str> {
    for key in keys {
        if let Some(Value::String(value)) = args.get(*key) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
    }
    None
}

/// Short call description: file, pattern, command, or the first argument worth naming.
fn tool_hint(name: &str, raw: &Value) -> Option<String> {
    let args = arguments_of(raw)?;
    match name {
        "read" | "write" | "edit" => clip(
            short_path(pick_trimmed(&args, &["file_path", "path", "file"])).as_deref(),
            34,
        ),
        "grep" | "glob" => {
            let pattern = pick_trimmed(&args, &["pattern"])?;
            let include = pick_trimmed(&args, &["include"]);
            let text = match include {
                Some(include) => format!("{pattern} ({include})"),
                None => pattern.to_string(),
            };
            clip(Some(&text), 34)
        }
        "pwsh" | "shell" | "bash" => {
            let description = pick_trimmed(&args, &["description"])
                .or_else(|| pick_trimmed(&args, &["command"]))
                .unwrap_or("");
            let first_line = description.split('\n').next().unwrap_or("");
            clip(Some(first_line), 30)
        }
        "web_fetch" => {
            let url = pick_trimmed(&args, &["url"])?;
            let stripped = url
                .strip_prefix("https://")
                .or_else(|| url.strip_prefix("http://"))
                .unwrap_or(url);
            clip(Some(stripped), 34)
        }
        "web_search" => clip(pick_trimmed(&args, &["query"]), 30),
        "run_code" | "RunCode" | "runCode" => clip(pick_trimmed(&args, &["description"]), 34),
        _ => clip(
            pick_trimmed(
                &args,
                &[
                    "description",
                    "query",
                    "path",
                    "file_path",
                    "provider",
                    "method",
                    "name",
                ],
            ),
            30,
        ),
    }
}

/// Whether one tool name is the Code-Mode runner; its real tools run inside it.
pub fn is_code_mode(name: Option<&str>) -> bool {
    let Some(name) = name else { return false };
    let lowered = name.to_ascii_lowercase();
    lowered == "runcode" || lowered == "run_code"
}

struct CallArguments {
    hint: Option<String>,
    added: Option<f64>,
    removed: Option<f64>,
    before: Option<String>,
    after: Option<String>,
    args: Option<String>,
}

/// Arguments-derived StatsCall fields shared by a native call and one Code-Mode dispatch.
fn call_arguments(name: &str, raw: &Value) -> CallArguments {
    let delta = edit_delta(name, raw);
    CallArguments {
        hint: tool_hint(name, raw),
        added: delta.as_ref().map(|delta| delta.added as f64),
        removed: delta.as_ref().map(|delta| delta.removed as f64),
        before: delta.as_ref().and_then(|delta| delta.before.clone()),
        after: delta.as_ref().and_then(|delta| delta.after.clone()),
        args: raw_args(raw),
    }
}

/// Sender agent name of a teammate/agent notification, parsed from its body prefix.
pub fn trigger_sender_of(message: &UserMessage) -> Option<String> {
    let kind = message.source.kind.as_str();
    if kind != "agent-message" && kind != "team-message" {
        return None;
    }
    let text = extract_text_content(&message.content, None, false);
    if let Some(rest) = text.strip_prefix("Team message from ") {
        // `([^:]+)` requires at least one non-colon character before the colon.
        if let Some(colon) = rest.find(':') {
            if colon > 0 {
                let captured = &rest[..colon];
                return Some(captured.trim().to_string());
            }
        }
    }
    if let Some(rest) = text.strip_prefix("Agent ") {
        if let Some(name_end) = rest.find(char::is_whitespace) {
            let id = &rest[..name_end];
            if rest[name_end..].starts_with(" sent a message:") && !id.is_empty() {
                if is_opaque_session_id(id) {
                    return None;
                }
                return Some(id.to_string());
            }
        }
    }
    None
}

fn is_opaque_session_id(value: &str) -> bool {
    let parts: Vec<&str> = value.split('-').collect();
    if parts.len() != 5 {
        return false;
    }
    let lengths = [8usize, 4, 4, 4, 12];
    parts
        .iter()
        .zip(lengths)
        .all(|(part, len)| part.len() == len && part.chars().all(|ch| ch.is_ascii_hexdigit()))
}

struct Answer {
    preview: String,
    body: String,
    truncated: bool,
}

/// Trimmed answer text, its bounded full body, and whether the body was clipped.
fn answer_of(message: &AssistantMessage) -> Option<Answer> {
    let text = extract_text_content(&message.content, Some("\n"), false)
        .trim()
        .to_string();
    if text.is_empty() {
        return None;
    }
    let over_preview = utf16_len(&text) > ANSWER_LIMIT;
    let over_body = utf16_len(&text) > ANSWER_BODY_LIMIT;
    Some(Answer {
        preview: if over_preview {
            utf16_take(&text, ANSWER_LIMIT)
        } else {
            text.clone()
        },
        body: if over_body {
            utf16_take(&text, ANSWER_BODY_LIMIT)
        } else {
            text.clone()
        },
        truncated: over_body,
    })
}

/// Initial state of one step or one turn-level marker.
pub fn new_state(turn: i64, step: i64, mark: Option<StepMark>) -> StatsStepState {
    StatsStepState {
        turn,
        step,
        start_seq: None,
        start_time: None,
        end_time: None,
        ended: false,
        first_token_time: None,
        message_time: None,
        usage: None,
        interrupted: false,
        tool_pairs: 0,
        tool_ms: 0.0,
        tool_open: 0,
        tool_missing: 0,
        pending: vec![],
        tools: vec![],
        calls: vec![],
        starts: vec![],
        retries: 0,
        tool_errors: 0,
        mark,
        prompt: None,
        images: vec![],
        closed: false,
        close_kind: None,
        trigger: None,
        trigger_sender: None,
        answer: None,
        answer_body: None,
        answer_truncated: false,
    }
}

/// Result text: the text blocks of the tool message joined by newlines.
fn result_text(content: &[ContentBlock]) -> Option<String> {
    let parts: Vec<&str> = content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n"))
    }
}

struct ResultInfo {
    chars: f64,
    lines: f64,
    text: Option<String>,
    truncated: bool,
}

/// Size, line count, and bounded body of one tool result.
fn result_info(content: &[ContentBlock]) -> ResultInfo {
    let Some(text) = result_text(content) else {
        return ResultInfo {
            chars: 0.0,
            lines: 0.0,
            text: None,
            truncated: false,
        };
    };
    let mut lines = 0i64;
    for ch in text.chars() {
        if ch == '\n' {
            lines += 1;
        }
    }
    if !text.ends_with('\n') {
        lines += 1;
    }
    let (body, truncated) = bounded_text(&text, TEXT_LIMIT);
    ResultInfo {
        chars: utf16_len(&text) as f64,
        lines: lines as f64,
        text: body,
        truncated,
    }
}

/// User question: only a human-typed `user` source is the text the user wrote.
pub fn prompt_of(message: &UserMessage) -> (Option<String>, Vec<ImageAttachmentRef>) {
    let mut parts: Vec<&str> = vec![];
    let mut images: Vec<ImageAttachmentRef> = vec![];
    for block in &message.content {
        match block {
            ContentBlock::Text { text } => parts.push(text.as_str()),
            ContentBlock::Image { attachment } => images.push(attachment.clone()),
            _ => {}
        }
    }
    (clip(Some(&parts.join(" ")), 400), images)
}

/// Add one call of `name` to the tally, preserving first-call order for ties.
fn bump_tool(tools: &mut Vec<(String, f64)>, name: &str) {
    if let Some(entry) = tools.iter_mut().find(|(key, _)| key == name) {
        entry.1 += 1.0;
    } else {
        tools.push((name.to_string(), 1.0));
    }
}

fn lookup<T: Clone>(entries: &[(String, T)], key: &str) -> Option<T> {
    entries
        .iter()
        .find(|(candidate, _)| candidate == key)
        .map(|(_, value)| value.clone())
}

fn upsert<T>(entries: &mut Vec<(String, T)>, key: &str, value: T) {
    if let Some(entry) = entries.iter_mut().find(|(candidate, _)| candidate == key) {
        entry.1 = value;
    } else {
        entries.push((key.to_string(), value));
    }
}

/**
 * Fold one session event into the step state. Events other than `step/start`
 * create a state when the window starts mid-step, so context and throughput
 * still show while start-dependent metrics stay unrecorded.
 */
pub fn fold_event(state: Option<StatsStepState>, event: &SessionEvent) -> Option<StatsStepState> {
    match event {
        SessionEvent::StepStart {
            seq,
            time,
            turn,
            step,
        } => {
            let mut next = new_state(*turn, *step, None);
            next.start_seq = Some(*seq);
            next.start_time = Some(*time);
            Some(next)
        }
        SessionEvent::AssistantLiveChunk {
            time,
            turn,
            step,
            chunk,
            ..
        } => {
            let mut next = state.unwrap_or_else(|| new_state(*turn, *step, None));
            if let crate::units::u072b::contract::StreamChunk::Usage { usage } = chunk {
                next.usage = Some(usage.clone());
                return Some(next);
            }
            if next.first_token_time.is_none() && is_token_delta(chunk) {
                next.first_token_time = Some(*time);
            }
            Some(next)
        }
        SessionEvent::AssistantAttempt {
            time,
            turn,
            step,
            stream,
            ..
        }
        | SessionEvent::AssistantMessage {
            time,
            turn,
            step,
            stream,
            ..
        } => {
            let is_message = matches!(event, SessionEvent::AssistantMessage { .. });
            let mut next = state.unwrap_or_else(|| new_state(*turn, *step, None));
            if next.first_token_time.is_none() {
                if let Some(from_stream) = assistant_stream_first_token_time(stream) {
                    next.first_token_time = Some(from_stream);
                }
            }
            if !is_message {
                return Some(next);
            }
            if let SessionEvent::AssistantMessage {
                message,
                usage,
                interrupted,
                ..
            } = event
            {
                let answer = answer_of(message);
                if next.message_time.is_none() {
                    next.message_time = Some(*time);
                }
                if let Some(usage) = usage {
                    next.usage = Some(usage.clone());
                }
                next.interrupted = interrupted.unwrap_or(false);
                if let Some(answer) = answer {
                    next.answer = Some(answer.preview);
                    next.answer_body = Some(answer.body);
                    next.answer_truncated = answer.truncated;
                }
            }
            Some(next)
        }
        SessionEvent::ToolCall {
            seq,
            time,
            turn,
            step,
            call_id,
            name,
            arguments,
            ..
        } => {
            let mut next = state.unwrap_or_else(|| new_state(*turn, *step, None));
            let known = next.pending.iter().any(|(key, _)| key == call_id);
            upsert(&mut next.pending, call_id, *time);
            if lookup(&next.calls, call_id).is_none() {
                let derived = call_arguments(name, arguments);
                let call = StatsCall {
                    call_id: call_id.clone(),
                    seq: *seq,
                    name: Some(name.clone()),
                    hint: derived.hint,
                    chars: None,
                    lines: None,
                    error: false,
                    added: derived.added,
                    removed: derived.removed,
                    before: derived.before,
                    after: derived.after,
                    args: derived.args,
                    inner: false,
                    text: None,
                    truncated: false,
                    ms: None,
                    started_at: Some(*time),
                    ended_at: None,
                };
                next.calls.push((call_id.clone(), call));
            }
            if !known {
                next.tool_open += 1;
            }
            bump_tool(&mut next.tools, name);
            Some(next)
        }
        SessionEvent::LlmRetry { turn, step, .. } => {
            let retries = state.as_ref().map(|state| state.retries).unwrap_or(0);
            let mut next = state.unwrap_or_else(|| new_state(*turn, *step, None));
            next.retries = retries + 1;
            Some(next)
        }
        SessionEvent::ToolPtcDispatchStart {
            time, sub_call_id, ..
        } => {
            let mut next = state?;
            upsert(&mut next.starts, sub_call_id, *time);
            Some(next)
        }
        SessionEvent::ToolPtcDispatch {
            seq,
            time,
            sub_call_id,
            name,
            arguments,
            content,
            is_error,
            ..
        } => {
            let mut next = state?;
            let info = result_info(content);
            let started_at = lookup(&next.starts, sub_call_id);
            let derived = call_arguments(name, arguments);
            let call = StatsCall {
                call_id: sub_call_id.clone(),
                seq: *seq,
                name: Some(name.clone()),
                hint: derived.hint,
                chars: Some(info.chars),
                lines: Some(info.lines),
                error: *is_error,
                added: derived.added,
                removed: derived.removed,
                before: derived.before,
                after: derived.after,
                args: derived.args,
                inner: true,
                text: info.text,
                truncated: info.truncated,
                ms: started_at.map(|started| (*time - started).max(0.0)),
                started_at,
                ended_at: Some(*time),
            };
            upsert(&mut next.calls, sub_call_id, call);
            bump_tool(&mut next.tools, name);
            if *is_error {
                next.tool_errors += 1;
            }
            Some(next)
        }
        SessionEvent::ToolResult {
            time,
            turn,
            step,
            message,
            ..
        } => {
            let mut next = state.unwrap_or_else(|| new_state(*turn, *step, None));
            let call_id = message.source.call_id.clone().unwrap_or_default();
            let failed = message.is_error.unwrap_or(false);
            if let Some(before) = lookup(&next.calls, &call_id) {
                let info = result_info(&message.content);
                let updated = StatsCall {
                    chars: Some(info.chars),
                    lines: Some(info.lines),
                    text: info.text,
                    truncated: info.truncated,
                    error: failed || before.error,
                    ms: before
                        .started_at
                        .map(|started| (*time - started).max(0.0))
                        .or(before.ms),
                    ended_at: Some(*time),
                    ..before
                };
                upsert(&mut next.calls, &call_id, updated);
            }
            if failed {
                next.tool_errors += 1;
            }
            let dispatched = lookup(&next.pending, &call_id);
            let Some(dispatched) = dispatched else {
                next.tool_missing += 1;
                return Some(next);
            };
            next.pending.retain(|(key, _)| key != &call_id);
            next.tool_open = (next.tool_open - 1).max(0);
            next.tool_pairs += 1;
            next.tool_ms += (*time - dispatched).max(0.0);
            Some(next)
        }
        SessionEvent::StepEnd {
            time, turn, step, ..
        } => {
            let mut next = state.unwrap_or_else(|| new_state(*turn, *step, None));
            next.ended = true;
            next.end_time = Some(*time);
            Some(next)
        }
        SessionEvent::Other { .. } => state,
    }
}

/// Calls of one step in call order, bounded per call and per step.
fn call_list(calls: &[(String, StatsCall)]) -> Vec<StatsCall> {
    let mut list: Vec<StatsCall> = calls.iter().map(|(_, call)| call.clone()).collect();
    list.sort_by(|left, right| left.seq.cmp(&right.seq));
    list.truncate(CALL_LIMIT);
    let mut used = 0usize;
    list.into_iter()
        .map(|mut call| {
            let size = call.text.as_ref().map_or(0, |text| utf16_len(text));
            if size == 0 {
                return call;
            }
            if used + size <= STEP_TEXT_BUDGET {
                used += size;
                return call;
            }
            call.text = None;
            call.truncated = true;
            call
        })
        .collect()
}

/// Tool tallies by descending count; ties keep first-call order.
fn sorted_tools(tools: &[(String, f64)]) -> Vec<StatsToolCount> {
    let mut list: Vec<StatsToolCount> = tools
        .iter()
        .map(|(name, count)| StatsToolCount {
            name: name.clone(),
            count: *count,
        })
        .collect();
    list.sort_by(|left, right| {
        right
            .count
            .partial_cmp(&left.count)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    list
}

/// Wall span covered by calls that both started and settled; overlaps count once.
pub fn tool_span_union(calls: &[StatsCall]) -> Option<f64> {
    let mut intervals: Vec<(f64, f64)> = calls
        .iter()
        .filter_map(|call| match (call.started_at, call.ended_at) {
            (Some(start), Some(end)) => Some((start, end)),
            _ => None,
        })
        .collect();
    intervals.sort_by(|left, right| {
        left.0
            .partial_cmp(&right.0)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    if intervals.is_empty() {
        return None;
    }
    let mut total = 0.0;
    let (mut start, mut end) = intervals[0];
    for (next_start, next_end) in intervals.iter().skip(1) {
        if *next_start > end {
            total += end - start;
            start = *next_start;
            end = *next_end;
        } else if *next_end > end {
            end = *next_end;
        }
    }
    Some(total + end - start)
}

/// Tool result characters one step pushed into the next prompt.
fn output_chars(calls: &[StatsCall]) -> f64 {
    calls.iter().filter_map(|call| call.chars).sum()
}

/// Measured metrics of one step.
pub fn step_metrics(state: &StatsStepState) -> StatsStepMetrics {
    let start = state.start_time;
    let first = state.first_token_time;
    let message = state.message_time;
    let usage = state.usage.as_ref();
    let context = context_tokens(usage);
    let output = output_tokens(usage);
    let ttft = match (start, first) {
        (Some(start), Some(first)) => Some((first - start).max(0.0)),
        _ => None,
    };
    let model = match (start, message) {
        (Some(start), Some(message)) => Some((message - start).max(0.0)),
        _ => None,
    };
    let decode = match (first, message) {
        (Some(first), Some(message)) => Some((message - first).max(0.0)),
        _ => None,
    };
    let tps = match (decode, output) {
        (Some(decode), Some(output)) if decode > 0.0 && output > 0.0 => {
            Some(output / (decode / 1000.0))
        }
        _ => None,
    };
    let settled = message.is_some();
    let calls = call_list(&state.calls);
    let all_calls: Vec<StatsCall> = state.calls.iter().map(|(_, call)| call.clone()).collect();
    StatsStepMetrics {
        turn: state.turn,
        step: state.step,
        start_time: start,
        end_time: state.end_time,
        context,
        ttft,
        model,
        decode,
        tps,
        output,
        tool: if state.tool_pairs > 0 {
            Some(state.tool_ms)
        } else {
            None
        },
        tool_wall: tool_span_union(&all_calls),
        tools: sorted_tools(&state.tools),
        tool_output: Some(output_chars(&calls)),
        calls,
        retries: state.retries,
        tool_errors: state.tool_errors,
        answer: state.answer.clone(),
        answer_body: state.answer_body.clone(),
        answer_truncated: state.answer_truncated,
        cache_read: cache_read_tokens(usage),
        cache_write: cache_write_tokens(usage),
        cache_hit: cache_hit_rate(usage),
        wall: match (start, state.end_time) {
            (Some(start), Some(end)) => Some((end - start).max(0.0)),
            _ => None,
        },
        tool_pending: state.tool_open + state.tool_missing,
        running: !state.ended,
        interrupted: state.interrupted,
        aborted: state.ended && !settled,
        ttft_pending: None,
        mark: state.mark,
        prompt: state.prompt.clone(),
        images: if state.images.is_empty() {
            Some(vec![])
        } else {
            Some(state.images.clone())
        },
        closed: Some(state.closed),
        close_kind: state.close_kind.clone(),
    }
}

/**
 * State rebuilt from the matches a window still holds when its state is absent.
 * Event order is preserved, so `step/start` and `step/end` restore the
 * boundaries whenever they survived.
 */
pub fn fallback_state(events: &[SessionEvent]) -> Option<StatsStepState> {
    let mut state: Option<StatsStepState> = None;
    for event in events {
        state = fold_event(state, event);
    }
    state
}
