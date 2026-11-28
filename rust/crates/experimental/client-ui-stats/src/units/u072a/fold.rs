//! Event folding and per-step metric derivation for the Statistics table.
//!
//! This is a direct port of `stats-fold.ts`. Event payloads are read through
//! the wire JSON facade owned in [`super::contract`]; only the fields of the
//! handled event kinds participate, exactly as the TypeScript static types
//! describe.

use dsh_prelude::serde_json::{Map, Value, json};
use indexmap::IndexMap;

use super::contract::{
    ImageAttachmentRef, ImageOriginalDimensions, SessionEventLike, StatsCall, StatsStepMetrics,
    StatsStepState, StatsToolCount, StatsUsage,
};
use super::text::{js_len, js_len_f64, js_slice};
use super::usage::{
    cache_hit_rate, cache_read_tokens, cache_write_tokens, context_tokens, is_number, output_tokens,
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

fn value_f64(value: Option<&Value>) -> Option<f64> {
    value
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
}

fn event_f64(event: &SessionEventLike, key: &str) -> Option<f64> {
    value_f64(event.data.get(key))
}

fn event_string<'a>(event: &'a SessionEventLike, key: &str) -> Option<&'a str> {
    event.data.get(key).and_then(Value::as_str)
}

fn whitespace_collapsed(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Clamp text to one line and a maximum length.
fn clip(text: Option<&str>, max: usize) -> Option<String> {
    let text = text?;
    let value = whitespace_collapsed(text.trim());
    if value.is_empty() {
        return None;
    }
    if js_len(&value) <= max {
        Some(value)
    } else {
        let mut clipped = js_slice(&value, max.saturating_sub(1));
        clipped.push('…');
        Some(clipped)
    }
}

/// Keep the last two path segments; a full path adds nothing to a table cell.
fn short_path(value: Option<String>) -> Option<String> {
    let value = value?;
    if value.is_empty() {
        return None;
    }
    let parts: Vec<&str> = value
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .collect();
    if parts.len() <= 2 {
        Some(value)
    } else {
        Some(parts[parts.len() - 2..].join("/"))
    }
}

/// Parse tool arguments into a field map, accepting structured Code-Mode values.
fn arguments_of(raw: Option<&Value>) -> Option<Map<String, Value>> {
    match raw? {
        Value::Object(object) => Some(object.clone()),
        Value::String(raw) if !raw.is_empty() => {
            match dsh_prelude::serde_json::from_str::<Value>(raw) {
                Ok(Value::Object(object)) => Some(object),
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
    if js_len(text) <= limit {
        return (Some(text.to_owned()), false);
    }
    (Some(js_slice(text, limit)), true)
}

/// Raw arguments for the inspector, bounded and stringified when structured.
fn raw_args(raw: Option<&Value>) -> Option<String> {
    match raw? {
        Value::String(raw) => bounded_text(raw, ARGS_LIMIT).0,
        Value::Null => None,
        value => dsh_prelude::serde_json::to_string(value)
            .ok()
            .and_then(|text| bounded_text(&text, ARGS_LIMIT).0),
    }
}

/// Line count; an empty string counts as zero lines.
fn count_lines(text: &str) -> f64 {
    if text.is_empty() {
        return 0.0;
    }
    let mut lines = 1.0;
    for ch in text.chars() {
        if ch == '\n' {
            lines += 1.0;
        }
    }
    if text.ends_with('\n') {
        lines - 1.0
    } else {
        lines
    }
}

fn own_value<'a, T>(record: Option<&'a IndexMap<String, T>>, key: &str) -> Option<&'a T> {
    record.and_then(|record| record.get(key))
}

/// Longest common subsequence length, one rolling row; fine below 400 lines a side.
fn lcs_length(left: &[&str], right: &[&str]) -> usize {
    let width = right.len() + 1;
    let mut previous = vec![0usize; width];
    let mut current = vec![0usize; width];
    for row in 1..=left.len() {
        for column in 1..=right.len() {
            current[column] = if left[row - 1] == right[column - 1] {
                previous[column - 1] + 1
            } else {
                previous[column].max(current[column - 1])
            };
        }
        std::mem::swap(&mut previous, &mut current);
        current.fill(0);
    }
    previous[right.len()]
}

/// Lines actually added and removed by one replacement.
fn diff_lines(before: &str, after: &str) -> (f64, f64) {
    let left: Vec<&str> = if before.is_empty() {
        Vec::new()
    } else {
        before.split('\n').collect()
    };
    let right: Vec<&str> = if after.is_empty() {
        Vec::new()
    } else {
        after.split('\n').collect()
    };
    if left.is_empty() {
        return (right.len() as f64, 0.0);
    }
    if right.is_empty() {
        return (0.0, left.len() as f64);
    }
    if left.len() > 400 || right.len() > 400 {
        return (
            (right.len() as isize - left.len() as isize).max(0) as f64,
            (left.len() as isize - right.len() as isize).max(0) as f64,
        );
    }
    let common = lcs_length(&left, &right) as f64;
    (right.len() as f64 - common, left.len() as f64 - common)
}

fn pick_string(args: &Map<String, Value>, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|key| args.get(*key).and_then(Value::as_str).map(str::to_owned))
}

/// Line delta of an edit or write call, or null when the tool has no such measure.
fn edit_delta(
    name: &str,
    raw: Option<&Value>,
) -> Option<(f64, f64, Option<String>, Option<String>)> {
    if name != "edit" && name != "write" && name != "apply_patch" {
        return None;
    }
    let args = arguments_of(raw)?;
    if name == "write" {
        let content = pick_string(&args, &["content", "text", "file_text"])?;
        return Some((
            count_lines(&content),
            0.0,
            None,
            bounded_text(&content, EDIT_TEXT_LIMIT).0,
        ));
    }
    let before_text = pick_string(&args, &["old_string", "old_str", "old"]);
    let after_text = pick_string(&args, &["new_string", "new_str", "new"]);
    if before_text.is_none() && after_text.is_none() {
        return None;
    }
    let (added, removed) = diff_lines(
        before_text.as_deref().unwrap_or(""),
        after_text.as_deref().unwrap_or(""),
    );
    Some((
        added,
        removed,
        bounded_text(before_text.as_deref().unwrap_or(""), EDIT_TEXT_LIMIT).0,
        bounded_text(after_text.as_deref().unwrap_or(""), EDIT_TEXT_LIMIT).0,
    ))
}

/// Short call description: file, pattern, command, or the first argument worth naming.
fn tool_hint(name: &str, raw: Option<&Value>) -> Option<String> {
    let args = arguments_of(raw)?;
    let pick = |keys: &[&str]| {
        keys.iter().find_map(|key| {
            args.get(*key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        })
    };
    match name {
        "read" | "write" | "edit" => clip(
            short_path(pick(&["file_path", "path", "file"])).as_deref(),
            34,
        ),
        "grep" | "glob" => {
            let pattern = pick(&["pattern"])?;
            let include = pick(&["include"]);
            let text = match include {
                Some(include) => format!("{pattern} ({include})"),
                None => pattern,
            };
            clip(Some(&text), 34)
        }
        "pwsh" | "shell" | "bash" => {
            let description = pick(&["description"])
                .or_else(|| pick(&["command"]))
                .unwrap_or_default();
            clip(description.split('\n').next(), 30)
        }
        "web_fetch" => {
            let url = pick(&["url"])?;
            let stripped = url
                .strip_prefix("https://")
                .or_else(|| url.strip_prefix("http://"))
                .unwrap_or(&url);
            clip(Some(stripped), 34)
        }
        "web_search" => clip(pick(&["query"]).as_deref(), 30),
        "run_code" | "RunCode" | "runCode" => clip(pick(&["description"]).as_deref(), 34),
        _ => clip(
            pick(&[
                "description",
                "query",
                "path",
                "file_path",
                "provider",
                "method",
                "name",
            ])
            .as_deref(),
            30,
        ),
    }
}

/// Whether one tool name is the Code-Mode runner.
pub fn is_code_mode(name: Option<&str>) -> bool {
    let Some(name) = name else { return false };
    let lower = name.to_ascii_lowercase();
    lower == "run_code" || lower == "runcode"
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
fn call_arguments(name: &str, raw: Option<&Value>) -> CallArguments {
    let delta = edit_delta(name, raw);
    CallArguments {
        hint: tool_hint(name, raw),
        added: delta.as_ref().map(|delta| delta.0),
        removed: delta.as_ref().map(|delta| delta.1),
        before: delta.as_ref().and_then(|delta| delta.2.clone()),
        after: delta.as_ref().and_then(|delta| delta.3.clone()),
        args: raw_args(raw),
    }
}

fn chunk_type(chunk: &Value) -> &str {
    chunk.get("type").and_then(Value::as_str).unwrap_or("")
}

/// Whether one stream chunk counts as the first model token.
fn is_token_delta(chunk: &Value) -> bool {
    match chunk_type(chunk) {
        "text-delta" | "reasoning-delta" => chunk
            .get("text")
            .and_then(Value::as_str)
            .is_some_and(|text| !text.is_empty()),
        "tool-call-delta" => {
            chunk
                .get("argumentsDelta")
                .and_then(Value::as_str)
                .is_some_and(|text| !text.is_empty())
                || chunk.get("name").and_then(Value::as_str).is_some()
        }
        _ => false,
    }
}

fn first_run_member_time(
    run: &Value,
    fragments: &[Value],
    predicate: impl Fn(&str) -> bool,
) -> Option<f64> {
    let mut time = value_f64(run.get("time0"))?;
    let dt: Vec<f64> = run
        .get("dt")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| value_f64(Some(item)))
                .collect()
        })
        .unwrap_or_default();
    for (index, fragment) in fragments.iter().enumerate() {
        if index > 0 {
            time += dt.get(index - 1).copied().unwrap_or(0.0);
        }
        if fragment.as_str().is_some_and(&predicate) {
            return Some(time);
        }
    }
    None
}

/// Time of the first token in one packed run.
fn run_first_token_time(run: &Value) -> Option<f64> {
    match run.get("type").and_then(Value::as_str)? {
        "tool-call-chunks" => {
            if run.get("name").and_then(Value::as_str).is_some() {
                return value_f64(run.get("time0"));
            }
            let empty = Vec::new();
            let fragments = run.get("args").and_then(Value::as_array).unwrap_or(&empty);
            first_run_member_time(run, fragments, |fragment| !fragment.is_empty())
        }
        "text-chunks" | "reasoning-chunks" => {
            let empty = Vec::new();
            let fragments = run.get("texts").and_then(Value::as_array).unwrap_or(&empty);
            first_run_member_time(run, fragments, |fragment| !fragment.is_empty())
        }
        _ => None,
    }
}

/// First model-token time of one compact assistant stream.
pub fn assistant_stream_first_token_time(stream: &[Value]) -> Option<f64> {
    for record in stream {
        let time = if record.get("type").and_then(Value::as_str) == Some("chunk") {
            record
                .get("chunk")
                .filter(|chunk| is_token_delta(chunk))
                .and_then(|_| value_f64(record.get("time")))
        } else {
            run_first_token_time(record)
        };
        if time.is_some() {
            return time;
        }
    }
    None
}

fn extract_text_content(content: &[Value], separator: &str) -> String {
    content
        .iter()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|block| block.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join(separator)
}

fn valid_uuid_like(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (index, byte) in bytes.iter().enumerate() {
        if matches!(index, 8 | 13 | 18 | 23) {
            if *byte != b'-' {
                return false;
            }
        } else if !byte.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

/// Sender agent name of a teammate/agent notification, parsed from its body prefix.
pub fn trigger_sender_of(message: &Value) -> Option<String> {
    let kind = message
        .get("source")
        .and_then(|source| source.get("kind"))
        .and_then(Value::as_str)?;
    if kind != "agent-message" && kind != "team-message" {
        return None;
    }
    let empty = Vec::new();
    let content = message
        .get("content")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    let text = extract_text_content(content, "");
    if let Some(rest) = text.strip_prefix("Team message from ") {
        if let Some(colon) = rest.find(':') {
            let name = rest[..colon].trim();
            if !name.is_empty() {
                return Some(name.to_owned());
            }
        }
    }
    if let Some(rest) = text.strip_prefix("Agent ") {
        let mut split = rest.splitn(2, char::is_whitespace);
        let id = split.next().unwrap_or("");
        let remainder = split.next().unwrap_or("");
        if remainder.starts_with("sent a message:") && !valid_uuid_like(id) && !id.is_empty() {
            return Some(id.to_owned());
        }
    }
    None
}

/// Trimmed answer text, its bounded full body, and whether the body was clipped.
fn answer_of(message: &Value) -> Option<(String, String, bool)> {
    let empty = Vec::new();
    let content = message
        .get("content")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    let text = extract_text_content(content, "\n").trim().to_owned();
    if text.is_empty() {
        return None;
    }
    let preview = if js_len(&text) > ANSWER_LIMIT {
        js_slice(&text, ANSWER_LIMIT)
    } else {
        text.clone()
    };
    let truncated = js_len(&text) > ANSWER_BODY_LIMIT;
    let body = if truncated {
        js_slice(&text, ANSWER_BODY_LIMIT)
    } else {
        text
    };
    Some((preview, body, truncated))
}

/// Initial state of one step or one turn-level marker.
pub fn new_state(turn: f64, step: f64, mark: Option<String>) -> StatsStepState {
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
        tool_pairs: 0.0,
        tool_ms: 0.0,
        tool_open: 0.0,
        tool_missing: 0.0,
        pending: None,
        tools: None,
        calls: None,
        starts: None,
        retries: 0.0,
        tool_errors: 0.0,
        mark,
        prompt: None,
        images: Vec::new(),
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
fn result_text(content: &[Value]) -> Option<String> {
    let parts: Vec<&str> = content
        .iter()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|block| block.get("text").and_then(Value::as_str))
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
fn result_info(content: &[Value]) -> ResultInfo {
    let Some(text) = result_text(content) else {
        return ResultInfo {
            chars: 0.0,
            lines: 0.0,
            text: None,
            truncated: false,
        };
    };
    let newlines = text.chars().filter(|ch| *ch == '\n').count() as f64;
    let lines = if text.ends_with('\n') {
        newlines
    } else {
        newlines + 1.0
    };
    let (body, truncated) = bounded_text(&text, TEXT_LIMIT);
    ResultInfo {
        chars: js_len_f64(&text),
        lines,
        text: body,
        truncated,
    }
}

fn parse_image(value: &Value) -> Option<ImageAttachmentRef> {
    Some(ImageAttachmentRef {
        attachment_id: value
            .get("attachmentId")
            .and_then(Value::as_str)?
            .to_owned(),
        media_type: value.get("mediaType").and_then(Value::as_str)?.to_owned(),
        bytes: value_f64(value.get("bytes"))?,
        width: value_f64(value.get("width"))?,
        height: value_f64(value.get("height"))?,
        name: value.get("name").and_then(Value::as_str).map(str::to_owned),
        original_dimensions: value.get("originalDimensions").and_then(|dimensions| {
            Some(ImageOriginalDimensions {
                width: value_f64(dimensions.get("width"))?,
                height: value_f64(dimensions.get("height"))?,
            })
        }),
    })
}

/// User question: only a human-typed `user` source is the text the user wrote.
pub fn prompt_of(message: &Value) -> (Option<String>, Vec<ImageAttachmentRef>) {
    let empty = Vec::new();
    let content = message
        .get("content")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    let mut parts = Vec::new();
    let mut images = Vec::new();
    for block in content {
        match block.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(text) = block.get("text").and_then(Value::as_str) {
                    parts.push(text);
                }
            }
            Some("image") => {
                if let Some(image) = block.get("attachment").and_then(parse_image) {
                    images.push(image);
                }
            }
            _ => {}
        }
    }
    (clip(Some(&parts.join(" ")), 400), images)
}

/// Add one call of `name` to the tally, preserving first-call order for ties.
fn bump_tool(tools: Option<&IndexMap<String, f64>>, name: &str) -> IndexMap<String, f64> {
    let mut next = tools.cloned().unwrap_or_default();
    *next.entry(name.to_owned()).or_insert(0.0) += 1.0;
    next
}

fn usage_of(value: Option<&Value>) -> Option<StatsUsage> {
    let value = value?;
    if value.is_null() {
        return None;
    }
    dsh_prelude::serde_json::from_value(value.clone()).ok()
}

fn content_of<'a>(value: Option<&'a Value>) -> &'a [Value] {
    static EMPTY: &[Value] = &[];
    value
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(EMPTY)
}

fn fallback_turn_step(event: &SessionEventLike) -> (f64, f64) {
    (
        event_f64(event, "turn").unwrap_or(0.0),
        event_f64(event, "step").unwrap_or(0.0),
    )
}

/// Fold one session event into the step state.
pub fn fold_event(
    state: Option<StatsStepState>,
    event: &SessionEventLike,
) -> Option<StatsStepState> {
    match event.event_type() {
        "step/start" => {
            let (turn, step) = fallback_turn_step(event);
            Some(StatsStepState {
                start_seq: Some(event.seq),
                start_time: Some(event.time),
                ..new_state(turn, step, None)
            })
        }
        "assistant/live-chunk" => {
            let (turn, step) = fallback_turn_step(event);
            let next = state.unwrap_or_else(|| new_state(turn, step, None));
            let Some(chunk) = event.data.get("chunk") else {
                return Some(next);
            };
            if chunk_type(chunk) == "usage" {
                return Some(StatsStepState {
                    usage: usage_of(chunk.get("usage")).or(next.usage),
                    ..next
                });
            }
            if next.first_token_time.is_none() && is_token_delta(chunk) {
                return Some(StatsStepState {
                    first_token_time: Some(event.time),
                    ..next
                });
            }
            Some(next)
        }
        "assistant/attempt" | "assistant/message" => {
            let (turn, step) = fallback_turn_step(event);
            let mut next = state.unwrap_or_else(|| new_state(turn, step, None));
            if next.first_token_time.is_none() {
                let stream = content_of(event.data.get("stream"));
                if let Some(from_stream) = assistant_stream_first_token_time(stream) {
                    next.first_token_time = Some(from_stream);
                }
            }
            if event.event_type() == "assistant/attempt" {
                return Some(next);
            }
            let answer = event.data.get("message").and_then(answer_of);
            if let Some((preview, body, truncated)) = answer {
                next.answer = Some(preview);
                next.answer_body = Some(body);
                next.answer_truncated = truncated;
            }
            if next.message_time.is_none() {
                next.message_time = Some(event.time);
            }
            if let Some(usage) = usage_of(event.data.get("usage")) {
                next.usage = Some(usage);
            }
            next.interrupted = event
                .data
                .get("interrupted")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            Some(next)
        }
        "tool/call" => {
            let (turn, step) = fallback_turn_step(event);
            let next = state.unwrap_or_else(|| new_state(turn, step, None));
            let call_id = event_string(event, "callId").unwrap_or("").to_owned();
            let mut pending = next.pending.clone().unwrap_or_default();
            let known = pending.contains_key(&call_id);
            pending.insert(call_id.clone(), event.time);
            let name = event_string(event, "name").unwrap_or("").to_owned();
            let mut calls = next.calls.clone().unwrap_or_default();
            if !calls.contains_key(&call_id) {
                let arguments = call_arguments(&name, event.data.get("arguments"));
                calls.insert(
                    call_id.clone(),
                    StatsCall {
                        call_id: call_id.clone(),
                        seq: event.seq,
                        name: Some(name.clone()),
                        hint: arguments.hint,
                        chars: None,
                        lines: None,
                        error: false,
                        added: arguments.added,
                        removed: arguments.removed,
                        before: arguments.before,
                        after: arguments.after,
                        args: arguments.args,
                        inner: false,
                        text: None,
                        truncated: false,
                        ms: None,
                        started_at: Some(event.time),
                        ended_at: None,
                    },
                );
            }
            Some(StatsStepState {
                pending: Some(pending),
                tool_open: if known {
                    next.tool_open
                } else {
                    next.tool_open + 1.0
                },
                tools: Some(bump_tool(next.tools.as_ref(), &name)),
                calls: Some(calls),
                ..next
            })
        }
        "llm/retry" => {
            let (turn, step) = fallback_turn_step(event);
            let next = state.unwrap_or_else(|| new_state(turn, step, None));
            Some(StatsStepState {
                retries: next.retries + 1.0,
                ..next
            })
        }
        "tool/ptc-dispatch-start" => {
            let next = state?;
            let sub_call_id = event_string(event, "subCallId").unwrap_or("").to_owned();
            let mut starts = next.starts.clone().unwrap_or_default();
            starts.insert(sub_call_id, event.time);
            Some(StatsStepState {
                starts: Some(starts),
                ..next
            })
        }
        "tool/ptc-dispatch" => {
            let next = state?;
            let name = event_string(event, "name").unwrap_or("").to_owned();
            let info = result_info(content_of(event.data.get("content")));
            let call_key = event_string(event, "subCallId").unwrap_or("").to_owned();
            let started_at = own_value(next.starts.as_ref(), &call_key).copied();
            let arguments = call_arguments(&name, event.data.get("arguments"));
            let is_error = event
                .data
                .get("isError")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let mut calls = next.calls.clone().unwrap_or_default();
            calls.insert(
                call_key.clone(),
                StatsCall {
                    call_id: call_key,
                    seq: event.seq,
                    name: Some(name.clone()),
                    hint: arguments.hint,
                    chars: Some(info.chars),
                    lines: Some(info.lines),
                    error: is_error,
                    added: arguments.added,
                    removed: arguments.removed,
                    before: arguments.before,
                    after: arguments.after,
                    args: arguments.args,
                    inner: true,
                    text: info.text,
                    truncated: info.truncated,
                    ms: started_at.map(|started| (event.time - started).max(0.0)),
                    started_at,
                    ended_at: Some(event.time),
                },
            );
            Some(StatsStepState {
                calls: Some(calls),
                tools: Some(bump_tool(next.tools.as_ref(), &name)),
                tool_errors: if is_error {
                    next.tool_errors + 1.0
                } else {
                    next.tool_errors
                },
                ..next
            })
        }
        "tool/result" => {
            let (turn, step) = fallback_turn_step(event);
            let next = state.unwrap_or_else(|| new_state(turn, step, None));
            let message = event
                .data
                .get("message")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let call_id = message
                .get("source")
                .and_then(|source| source.get("callId"))
                .and_then(Value::as_str)
                .or_else(|| message.get("toolCallId").and_then(Value::as_str))
                .unwrap_or("")
                .to_owned();
            let failed = message
                .get("isError")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let before = own_value(next.calls.as_ref(), &call_id).cloned();
            let mut calls = next.calls.clone().unwrap_or_default();
            if let Some(mut call) = before {
                let info = result_info(content_of(message.get("content")));
                call.chars = Some(info.chars);
                call.lines = Some(info.lines);
                call.text = info.text;
                call.truncated = info.truncated;
                call.error = failed || call.error;
                call.ms = call
                    .started_at
                    .map(|started| (event.time - started).max(0.0))
                    .or(call.ms);
                call.ended_at = Some(event.time);
                calls.insert(call_id.clone(), call);
            }
            let with_errors = if failed {
                next.tool_errors + 1.0
            } else {
                next.tool_errors
            };
            let dispatched = own_value(next.pending.as_ref(), &call_id).copied();
            if dispatched.is_none() {
                return Some(StatsStepState {
                    calls: Some(calls),
                    tool_errors: with_errors,
                    tool_missing: next.tool_missing + 1.0,
                    ..next
                });
            }
            let mut pending = IndexMap::new();
            for (key, value) in next.pending.clone().unwrap_or_default() {
                if key != call_id {
                    pending.insert(key, value);
                }
            }
            let dispatched = dispatched?;
            Some(StatsStepState {
                calls: Some(calls),
                pending: Some(pending),
                tool_open: (next.tool_open - 1.0).max(0.0),
                tool_pairs: next.tool_pairs + 1.0,
                tool_ms: next.tool_ms + (event.time - dispatched).max(0.0),
                tool_errors: with_errors,
                ..next
            })
        }
        "step/end" => {
            let (turn, step) = fallback_turn_step(event);
            let next = state.unwrap_or_else(|| new_state(turn, step, None));
            Some(StatsStepState {
                ended: true,
                end_time: Some(event.time),
                ..next
            })
        }
        _ => state,
    }
}

/// Calls of one step in call order, bounded per call and per step.
fn call_list(calls: Option<&IndexMap<String, StatsCall>>) -> Vec<StatsCall> {
    let Some(calls) = calls else {
        return Vec::new();
    };
    let mut list: Vec<StatsCall> = calls.values().cloned().collect();
    list.sort_by(|left, right| left.seq.total_cmp(&right.seq));
    list.truncate(CALL_LIMIT);
    let mut used = 0usize;
    list.into_iter()
        .map(|mut call| {
            let size = call.text.as_deref().map(js_len).unwrap_or(0);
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
fn sorted_tools(tools: Option<&IndexMap<String, f64>>) -> Vec<StatsToolCount> {
    let Some(tools) = tools else {
        return Vec::new();
    };
    let mut list: Vec<StatsToolCount> = tools
        .iter()
        .map(|(name, count)| StatsToolCount {
            name: name.clone(),
            count: *count,
        })
        .collect();
    list.sort_by(|left, right| right.count.total_cmp(&left.count));
    list
}

/// Wall span covered by calls that both started and settled; overlaps count once.
pub fn tool_span_union(calls: &[StatsCall]) -> Option<f64> {
    let mut intervals: Vec<(f64, f64)> = calls
        .iter()
        .filter_map(|call| match (call.started_at, call.ended_at) {
            (Some(start), Some(end)) if start.is_finite() && end.is_finite() => Some((start, end)),
            _ => None,
        })
        .collect();
    if intervals.is_empty() {
        return None;
    }
    intervals.sort_by(|left, right| left.0.total_cmp(&right.0));
    let mut total = 0.0;
    let (mut start, mut end) = intervals[0];
    for (next_start, next_end) in intervals.into_iter().skip(1) {
        if next_start > end {
            total += end - start;
            start = next_start;
            end = next_end;
        } else if next_end > end {
            end = next_end;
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
    let settled = is_number(message);
    let calls = call_list(state.calls.as_ref());
    let all_calls: Vec<StatsCall> = state
        .calls
        .as_ref()
        .map(|calls| calls.values().cloned().collect())
        .unwrap_or_default();
    StatsStepMetrics {
        turn: state.turn,
        step: state.step,
        start_time: start.filter(|value| value.is_finite()),
        end_time: state.end_time.filter(|value| value.is_finite()),
        context,
        ttft,
        model,
        decode,
        tps,
        output,
        tool: if state.tool_pairs > 0.0 {
            Some(state.tool_ms)
        } else {
            None
        },
        tool_wall: tool_span_union(&all_calls),
        tools: sorted_tools(state.tools.as_ref()),
        calls,
        tool_output: Some(output_chars(&call_list(state.calls.as_ref()))),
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
        mark: state.mark.clone(),
        prompt: state.prompt.clone(),
        images: Some(state.images.clone()),
        closed: Some(state.closed),
        close_kind: state.close_kind.clone(),
    }
}

/// State rebuilt from the matches a window still holds when its state is absent.
pub fn fallback_state(events: &[SessionEventLike]) -> Option<StatsStepState> {
    let mut state = None;
    for event in events {
        state = fold_event(state, event);
    }
    state
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn event(kind: &str, data: Value, seq: f64, time: f64) -> SessionEventLike {
        SessionEventLike::new(kind, seq, time, data)
    }

    #[test]
    fn folds_usage_tools_and_step_metrics() {
        let events = vec![
            event("step/start", json!({"turn":1,"step":1}), 1.0, 100.0),
            event(
                "assistant/live-chunk",
                json!({"turn":1,"step":1,"chunk":{"type":"text-delta","index":0,"text":"x"}}),
                2.0,
                140.0,
            ),
            event(
                "tool/call",
                json!({"turn":1,"step":1,"callId":"a","name":"read","arguments":"{\"file_path\":\"/tmp/a/b.txt\"}"}),
                3.0,
                150.0,
            ),
            event(
                "tool/result",
                json!({"turn":1,"step":1,"message":{"source":{"callId":"a"},"content":[{"type":"text","text":"one\ntwo"}],"isError":false}}),
                4.0,
                210.0,
            ),
            event(
                "assistant/message",
                json!({"turn":1,"step":1,"message":{"content":[{"type":"text","text":"done"}]},"usage":{"inputTokens":10,"outputTokens":5,"cacheReadTokens":2,"cacheWriteTokens":1},"stream":[]}),
                5.0,
                260.0,
            ),
            event("step/end", json!({"turn":1,"step":1}), 6.0, 300.0),
        ];
        let state = fallback_state(&events).expect("folded state");
        assert_eq!(state.tool_pairs, 1.0);
        assert_eq!(state.tool_ms, 60.0);
        let metrics = step_metrics(&state);
        assert_eq!(metrics.ttft, Some(40.0));
        assert_eq!(metrics.model, Some(160.0));
        assert_eq!(metrics.decode, Some(120.0));
        assert_eq!(metrics.output, Some(5.0));
        assert_eq!(metrics.context, Some(13.0));
        assert_eq!(metrics.tool, Some(60.0));
        assert_eq!(metrics.wall, Some(200.0));
        assert_eq!(metrics.calls[0].hint.as_deref(), Some("a/b.txt"));
        assert_eq!(metrics.calls[0].ms, Some(60.0));
    }

    #[test]
    fn overlapping_tool_spans_count_once() {
        let calls = vec![
            StatsCall {
                call_id: "a".into(),
                started_at: Some(0.0),
                ended_at: Some(100.0),
                ..Default::default()
            },
            StatsCall {
                call_id: "b".into(),
                started_at: Some(50.0),
                ended_at: Some(150.0),
                ..Default::default()
            },
            StatsCall {
                call_id: "c".into(),
                started_at: Some(200.0),
                ended_at: Some(250.0),
                ..Default::default()
            },
        ];
        assert_eq!(tool_span_union(&calls), Some(200.0));
    }

    #[test]
    fn trigger_sender_parses_named_agent_and_hides_uuid() {
        let named = json!({"source":{"kind":"agent-message"},"content":[{"type":"text","text":"Agent reviewer sent a message: hi"}]});
        assert_eq!(trigger_sender_of(&named).as_deref(), Some("reviewer"));
        let uuid = json!({"source":{"kind":"agent-message"},"content":[{"type":"text","text":"Agent 123e4567-e89b-12d3-a456-426614174000 sent a message: hi"}]});
        assert_eq!(trigger_sender_of(&uuid), None);
    }
}
