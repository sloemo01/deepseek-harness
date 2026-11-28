//! Session-fixture parsing, projection completion, migration, and comparison encoding.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use dsh_core::events::{EventEnvelope, validate_event_sequence};
use dsh_core::ids::{MAX_SAFE_INTEGER, SessionLogOffset, SessionSeq};
use dsh_core::seq_ranges::{decode_seq_ranges, encode_seq_ranges};
use dsh_llm_llm::units::u085a::AssistantStreamAccumulator;
use dsh_prelude::serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::{ReplayConfig, ReplayError, ReplayResult, err, json_string};

const PACKED_CHUNK_ROW_TYPES: &[&str] = &["text-chunks", "reasoning-chunks", "tool-call-chunks"];

/// Parsed fixture facts and migrated current events.
#[derive(Clone, Debug)]
pub struct ParsedSessionFixture {
    pub id: String,
    pub created_at: u64,
    pub inherited_event_count: SessionLogOffset,
    pub events: Vec<EventEnvelope>,
    pub header: Value,
    pub source_header: Map<String, Value>,
}

/// Header facts exposed by [`parse_session_header`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionHeaderFacts {
    pub id: String,
    pub created_at: u64,
    pub inherited_event_count: SessionLogOffset,
}

fn line_error<T>(line: usize, detail: impl Into<String>) -> ReplayResult<T> {
    err(format!("session snapshot line {line}: {}", detail.into()))
}

fn ts_lines(text: &str) -> Vec<&str> {
    text.split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect()
}

fn is_count(value: &Value) -> Option<u64> {
    value.as_u64().filter(|value| *value <= MAX_SAFE_INTEGER)
}

fn count(value: &Value, label: &str) -> ReplayResult<u64> {
    is_count(value)
        .ok_or_else(|| ReplayError::new(format!("{label} must be a non-negative safe integer")))
}

fn object<'a>(value: &'a Value, label: &str) -> ReplayResult<&'a Map<String, Value>> {
    value
        .as_object()
        .ok_or_else(|| ReplayError::new(format!("{label} must be an object")))
}

fn object_mut<'a>(value: &'a mut Value, label: &str) -> ReplayResult<&'a mut Map<String, Value>> {
    value
        .as_object_mut()
        .ok_or_else(|| ReplayError::new(format!("{label} must be an object")))
}

fn exact_keys(
    record: &Map<String, Value>,
    required: &[&str],
    optional: &[&str],
    label: &str,
) -> ReplayResult<()> {
    for key in required {
        if !record.contains_key(*key) {
            return err(format!("{label} lacks required member \"{key}\""));
        }
    }
    for key in record.keys() {
        if !required.contains(&key.as_str()) && !optional.contains(&key.as_str()) {
            return err(format!("{label} has unexpected member \"{key}\""));
        }
    }
    Ok(())
}

/// Materialize fixture-only header omissions and cwd tokens before physical validation.
fn normalize_projected_header(header: &Map<String, Value>) -> Map<String, Value> {
    let mut normalized = header.clone();
    if normalized.get("version").and_then(Value::as_u64) == Some(0)
        && !normalized.contains_key("delegationDepth")
    {
        normalized.insert("delegationDepth".into(), json!(0));
    }
    if let Some(cwd) = normalized
        .get("cwd")
        .and_then(Value::as_str)
        .map(str::to_owned)
        && (cwd == "{{cwd}}" || cwd.starts_with("{{cwd}}/"))
    {
        normalized.insert(
            "cwd".into(),
            json!(cwd.replacen("{{cwd}}", "/dsh-snapshot-cwd", 1)),
        );
    }
    normalized
}

/// Omit exact request-tool sidecar tokens and materialize projected tool names for validation.
fn normalize_projected_row(source: &Value) -> Value {
    let Some(record) = source.as_object() else {
        return source.clone();
    };
    if record.get("type").and_then(Value::as_str) != Some("request/header") {
        return source.clone();
    }
    let Some(data) = record.get("data").and_then(Value::as_object) else {
        return source.clone();
    };
    let Some(header) = data.get("header").and_then(Value::as_object) else {
        return source.clone();
    };
    let Some(tools) = header.get("tools") else {
        return source.clone();
    };
    let mut normalized_header = header.clone();
    if tools.as_str() == Some("{{tools}}") {
        normalized_header.remove("tools");
    } else if let Some(names) = tools.as_array()
        && !names.is_empty()
        && names
            .iter()
            .all(|name| name.as_str().is_some_and(|name| !name.is_empty()))
    {
        normalized_header.insert(
            "tools".into(),
            Value::Array(
                names
                    .iter()
                    .map(|name| {
                        json!({
                            "name": name.as_str().expect("checked tool-name string"),
                            "description": "",
                            "parameters": {},
                        })
                    })
                    .collect(),
            ),
        );
    } else {
        return source.clone();
    }
    let mut normalized_data = data.clone();
    normalized_data.insert("header".into(), Value::Object(normalized_header));
    let mut normalized = record.clone();
    normalized.insert("data".into(), Value::Object(normalized_data));
    Value::Object(normalized)
}

fn packed_payload_len(row: &Map<String, Value>) -> usize {
    if !PACKED_CHUNK_ROW_TYPES.contains(&row.get("type").and_then(Value::as_str).unwrap_or("")) {
        return 1;
    }
    let Some(data) = row.get("data").and_then(Value::as_object) else {
        return 1;
    };
    let key = if row.get("type").and_then(Value::as_str) == Some("tool-call-chunks") {
        "args"
    } else {
        "texts"
    };
    data.get(key)
        .and_then(Value::as_array)
        .filter(|payload| !payload.is_empty())
        .map_or(1, Vec::len)
}

fn validate_header(
    record: &Map<String, Value>,
    version: u64,
    line: usize,
) -> ReplayResult<(Map<String, Value>, u64)> {
    let detail = |error: ReplayError| -> ReplayError {
        ReplayError::new(format!("session snapshot line {line}: {}", error.message()))
    };
    let (required, optional): (&[&str], &[&str]) = if version <= 1 {
        (
            &["type", "version", "id", "createdAt", "delegationDepth"],
            &[
                "cwd",
                "parentSession",
                "seedLength",
                "origin",
                "agentPreset",
            ],
        )
    } else {
        (
            &[
                "type",
                "version",
                "id",
                "createdAt",
                "isSeeded",
                "delegationDepth",
            ],
            &["cwd", "parentSession", "origin", "agentPreset"],
        )
    };
    exact_keys(
        record,
        required,
        optional,
        &format!("released v{version} physical header"),
    )
    .map_err(detail)?;
    if record.get("type").and_then(Value::as_str) != Some("session")
        || record.get("version").and_then(Value::as_u64) != Some(version)
    {
        return line_error(
            line,
            format!("expected released v{version} physical Session header"),
        );
    }
    let id = record.get("id").and_then(Value::as_str).ok_or_else(|| {
        detail(ReplayError::new(format!(
            "released v{version} header id must be a string"
        )))
    })?;
    let created_at = count(
        record.get("createdAt").unwrap_or(&Value::Null),
        &format!("released v{version} header createdAt"),
    )
    .map_err(detail)?;
    let delegation_depth = count(
        record.get("delegationDepth").unwrap_or(&Value::Null),
        &format!("released v{version} header delegationDepth"),
    )
    .map_err(detail)?;
    let mut is_seeded = false;
    let mut inherited = 0;
    if version <= 1 {
        if let Some(seed_length) = record.get("seedLength") {
            inherited = count(
                seed_length,
                &format!("released v{version} header seedLength"),
            )
            .map_err(detail)?;
            is_seeded = true;
        }
    } else {
        is_seeded = record
            .get("isSeeded")
            .and_then(Value::as_bool)
            .ok_or_else(|| {
                detail(ReplayError::new(format!(
                    "released v{version} header isSeeded must be boolean"
                )))
            })?;
    }
    for key in ["cwd", "parentSession", "agentPreset"] {
        if record.get(key).is_some_and(|value| !value.is_string()) {
            return line_error(
                line,
                format!("released v{version} header {key} must be a string"),
            );
        }
    }
    if record
        .get("cwd")
        .and_then(Value::as_str)
        .is_some_and(|cwd| !Path::new(cwd).is_absolute())
    {
        return line_error(
            line,
            format!("released v{version} header cwd must be absolute"),
        );
    }
    if record
        .get("origin")
        .is_some_and(|value| value.as_str() != Some("subagent"))
    {
        return line_error(
            line,
            format!("released v{version} header origin must be \"subagent\""),
        );
    }
    let mut logical = Map::new();
    logical.insert("version".into(), json!(version));
    logical.insert("id".into(), json!(id));
    logical.insert("createdAt".into(), json!(created_at));
    for key in ["cwd", "parentSession", "agentPreset", "origin"] {
        if let Some(value) = record.get(key) {
            logical.insert(key.into(), value.clone());
        }
    }
    logical.insert("isSeeded".into(), json!(is_seeded));
    logical.insert("delegationDepth".into(), json!(delegation_depth));
    Ok((logical, inherited))
}

fn decode_sources(record: &mut Map<String, Value>, line: usize) -> ReplayResult<()> {
    let Some(encoded) = record.get("sourceEventSeqs").cloned() else {
        return Ok(());
    };
    let seq = count(
        record.get("seq").unwrap_or(&Value::Null),
        "released Session row seq",
    )
    .map_err(|error| ReplayError::new(format!("session snapshot line {line}: {error}")))?;
    let decoded = decode_seq_ranges(&encoded, seq as usize)
        .map_err(|error| ReplayError::new(format!("session snapshot line {line}: {error}")))?;
    record.insert(
        "sourceEventSeqs".into(),
        Value::Array(decoded.into_iter().map(|seq| json!(seq.get())).collect()),
    );
    Ok(())
}

fn decode_packed_row(record: &Map<String, Value>, line: usize) -> ReplayResult<Vec<Value>> {
    let row_type = record.get("type").and_then(Value::as_str).unwrap_or("");
    exact_keys(
        record,
        &["type", "seq0", "time0", "data"],
        &[],
        &format!("released {row_type} row"),
    )
    .map_err(|error| ReplayError::new(format!("session snapshot line {line}: {error}")))?;
    let seq0 = count(
        record.get("seq0").unwrap_or(&Value::Null),
        "packed row seq0",
    )
    .map_err(|error| ReplayError::new(format!("session snapshot line {line}: {error}")))?;
    let time0 = record.get("time0").and_then(Value::as_i64).ok_or_else(|| {
        ReplayError::new(format!(
            "session snapshot line {line}: packed row time0 must be a safe integer"
        ))
    })?;
    let data = object(
        record.get("data").unwrap_or(&Value::Null),
        "packed row data",
    )
    .map_err(|error| ReplayError::new(format!("session snapshot line {line}: {error}")))?;
    let is_tool = row_type == "tool-call-chunks";
    let payload_key = if is_tool { "args" } else { "texts" };
    let payload = data.get(payload_key).and_then(Value::as_array).filter(|payload| {
        !payload.is_empty() && payload.iter().all(Value::is_string)
    }).ok_or_else(|| ReplayError::new(format!(
        "session snapshot line {line}: released {row_type} row payload must be a non-empty string array"
    )))?;
    let dt = data.get("dt").and_then(Value::as_array).filter(|dt| dt.len() + 1 == payload.len())
        .ok_or_else(|| ReplayError::new(format!(
            "session snapshot line {line}: released {row_type} row dt length must match its payload"
        )))?;
    let turn = count(data.get("turn").unwrap_or(&Value::Null), "packed row turn")
        .map_err(|error| ReplayError::new(format!("session snapshot line {line}: {error}")))?;
    let step = count(data.get("step").unwrap_or(&Value::Null), "packed row step")
        .map_err(|error| ReplayError::new(format!("session snapshot line {line}: {error}")))?;
    let index = count(
        data.get("index").unwrap_or(&Value::Null),
        "packed row index",
    )
    .map_err(|error| ReplayError::new(format!("session snapshot line {line}: {error}")))?;
    let mut out = Vec::with_capacity(payload.len());
    let mut time = time0;
    for (member_index, member) in payload.iter().enumerate() {
        if member_index > 0 {
            time += dt[member_index - 1].as_i64().ok_or_else(|| {
                ReplayError::new(format!(
                    "session snapshot line {line}: packed row dt member must be a safe integer"
                ))
            })?;
        }
        let text = member.as_str().expect("checked packed payload string");
        let chunk = match row_type {
            "text-chunks" => json!({"type":"text-delta","index":index,"text":text}),
            "reasoning-chunks" => json!({"type":"reasoning-delta","index":index,"text":text}),
            _ => {
                let id = data.get("id").and_then(Value::as_str).filter(|id| !id.is_empty()).ok_or_else(|| ReplayError::new(format!(
                    "session snapshot line {line}: released {row_type} row id and optional name must be strings"
                )))?;
                let mut chunk =
                    json!({"type":"tool-call-delta","index":index,"id":id,"argumentsDelta":text});
                if let Some(name) = data.get("name").and_then(Value::as_str) {
                    chunk
                        .as_object_mut()
                        .expect("chunk object")
                        .insert("name".into(), json!(name));
                }
                chunk
            }
        };
        out.push(json!({
            "type":"assistant/chunk",
            "seq":seq0 + member_index as u64,
            "time":time,
            "data":{"turn":turn,"step":step,"chunk":chunk},
        }));
    }
    Ok(out)
}

fn event_kind(event: &Value) -> &str {
    event.get("type").and_then(Value::as_str).unwrap_or("")
}

fn set_event_seq(event: &mut Value, seq: u64) {
    if let Some(object) = event.as_object_mut() {
        object.insert("seq".into(), json!(seq));
    }
}

fn remap_list(value: &Value, mapping: &HashMap<u64, u64>) -> Value {
    let Some(list) = value.as_array() else {
        return value.clone();
    };
    Value::Array(
        list.iter()
            .map(|item| {
                item.as_u64()
                    .and_then(|seq| mapping.get(&seq))
                    .map_or_else(|| item.clone(), |mapped| json!(mapped))
            })
            .collect(),
    )
}

fn remap_references(
    source: &Value,
    target_seq: u64,
    mapping: &HashMap<u64, u64>,
    v3_keys: bool,
) -> Value {
    let Some(record) = source.as_object() else {
        return source.clone();
    };
    let mut out = record.clone();
    out.insert("seq".into(), json!(target_seq));
    if let Some(sources) = record.get("sourceEventSeqs") {
        out.insert("sourceEventSeqs".into(), remap_list(sources, mapping));
    }
    if let Some(operation) = record.get("surfaceOp").cloned()
        && operation != Value::String("append".into())
        && let Some(replace) = operation.as_object()
    {
        let start_key = if replace.contains_key("start") {
            "start"
        } else {
            "startSeq"
        };
        let end_key = if replace.contains_key("end") {
            "end"
        } else {
            "endSeq"
        };
        let start = replace
            .get(start_key)
            .and_then(Value::as_u64)
            .and_then(|seq| mapping.get(&seq).copied().or(Some(seq)));
        let end = replace
            .get(end_key)
            .and_then(Value::as_u64)
            .and_then(|seq| mapping.get(&seq).copied().or(Some(seq)));
        if let (Some(start), Some(end)) = (start, end) {
            let replacement = if v3_keys {
                json!({"op":"replace","startSeq":start,"endSeq":end})
            } else {
                json!({"op":"replace","start":start,"end":end})
            };
            out.insert("surfaceOp".into(), replacement);
        }
    }
    Value::Object(out)
}

fn legacy_message_id(session_id: &str, seq: u64) -> String {
    format!("legacy-message:{session_id}:{seq}")
}

fn normalize_v0_event(
    event: Value,
    session_id: &str,
    message_ids: &mut HashMap<u64, String>,
) -> ReplayResult<Value> {
    let mut event = event;
    let seq = event.get("seq").and_then(Value::as_u64).unwrap_or(0);
    let kind = event_kind(&event).to_owned();
    match kind.as_str() {
        "compact/start" => set_kind(&mut event, "compaction/start"),
        "compact/summary" => set_kind(&mut event, "compaction/summary"),
        "compact/end" => set_kind(&mut event, "compaction/end"),
        "compact/prune" => set_kind(&mut event, "compaction/prune"),
        _ => {}
    }
    let kind = event_kind(&event).to_owned();
    if kind == "request/header-delta" || kind == "mode/set" {
        return Err(ReplayError::unsupported_migration(format!(
            "session {} contains unsupported legacy {kind} event at seq {seq}",
            json!(session_id)
        )));
    }
    let data_value = event.get("data").cloned().unwrap_or_else(|| json!({}));
    let mut data = object(&data_value, &format!("{kind} {seq} data"))?.clone();
    match kind.as_str() {
        "turn/start" => {
            if data.contains_key("trigger") {
                let turn = count(data.get("turn").unwrap_or(&Value::Null), "turn/start turn")?;
                data.clear();
                data.insert("turn".into(), json!(turn));
            }
        }
        "request/header" => {
            if data.get("reason").and_then(Value::as_str) == Some("fallback") {
                return Err(ReplayError::unsupported_migration(format!(
                    "session {} contains unsupported request/header reason \"fallback\" at seq {seq}",
                    json!(session_id)
                )));
            }
            if let Some(header) = data.get_mut("header").and_then(Value::as_object_mut) {
                header.remove("messagePrefix");
            }
        }
        "steering/message" => {
            let message = if let Some(wrapped) = data.get("message") {
                wrapped.clone()
            } else {
                data.remove("turn");
                data.insert("id".into(), json!(legacy_message_id(session_id, seq)));
                data.insert("role".into(), json!("user"));
                Value::Object(data.clone())
            };
            set_kind(&mut event, "user/message");
            data = object(&message, "steering message")?.clone();
        }
        "user/message" => {
            if !data.contains_key("id")
                && !data.contains_key("role")
                && data.contains_key("content")
                && data.contains_key("source")
            {
                data.insert("id".into(), json!(legacy_message_id(session_id, seq)));
                data.insert("role".into(), json!("user"));
            }
        }
        "assistant/message" => {
            if !data.contains_key("message")
                && data.contains_key("content")
                && data.contains_key("provenance")
            {
                let content = data.remove("content").unwrap_or(Value::Null);
                let provenance = data.remove("provenance").unwrap_or(Value::Null);
                let mut source = object(&provenance, "assistant legacy source")?.clone();
                source.insert("kind".into(), json!("model"));
                data.insert(
                    "message".into(),
                    json!({
                        "id": legacy_message_id(session_id, seq),
                        "role": "assistant",
                        "content": content,
                        "source": Value::Object(source),
                    }),
                );
            }
        }
        "tool/result" => {
            if !data.contains_key("message")
                && data.contains_key("callId")
                && data.contains_key("content")
                && data.contains_key("isError")
            {
                let call_id = data.remove("callId").unwrap_or(Value::Null);
                let content = data.remove("content").unwrap_or(Value::Null);
                let is_error = data.remove("isError").unwrap_or(Value::Null);
                let id = legacy_message_id(session_id, seq);
                data.insert("message".into(), json!({
                    "id": id,
                    "role":"user",
                    "content":[{"type":"tool-result","toolCallId":call_id,"content":content,"isError":is_error}],
                    "source":{"kind":"tool","callId":call_id},
                }));
            }
        }
        _ => {}
    }
    if let Some(object) = event.as_object_mut() {
        object.insert("data".into(), Value::Object(data));
    }
    if kind == "user/message" {
        if let Some(id) = event
            .get("data")
            .and_then(Value::as_object)
            .and_then(|data| data.get("id"))
            .and_then(Value::as_str)
        {
            message_ids.insert(seq, id.to_owned());
        }
    } else if let Some(id) = event
        .get("data")
        .and_then(Value::as_object)
        .and_then(|data| data.get("message"))
        .and_then(Value::as_object)
        .and_then(|message| message.get("id"))
        .and_then(Value::as_str)
    {
        message_ids.insert(seq, id.to_owned());
    }
    Ok(event)
}

fn set_kind(event: &mut Value, kind: &str) {
    if let Some(object) = event.as_object_mut() {
        object.insert("type".into(), json!(kind));
    }
}

struct Attempt {
    turn: u64,
    step: u64,
    accumulator: AssistantStreamAccumulator,
    chunk_count: usize,
    spans: Vec<(u64, u64)>,
    after_last_chunk: Vec<Value>,
    last_seq: u64,
    last_time: i64,
    terminal: bool,
}

fn stream_snapshot(attempt: &mut Attempt) -> ReplayResult<Value> {
    serde_json::to_value(attempt.accumulator.snapshot())
        .map_err(|error| ReplayError::new(format!("Assistant stream migration failed: {error}")))
}

fn record_chunk_span(attempt: &mut Attempt, first_seq: u64, event_count: u64, last_time: i64) {
    if let Some((span_first, span_count)) = attempt.spans.last_mut()
        && *span_first + *span_count == first_seq
    {
        *span_count += event_count;
    } else {
        attempt.spans.push((first_seq, event_count));
    }
    attempt.chunk_count += event_count as usize;
    attempt.last_seq = first_seq + event_count - 1;
    attempt.last_time = last_time;
}

fn matches_chunk_sources(attempt: &Attempt, sources: &[Value]) -> bool {
    if sources.len() != attempt.chunk_count {
        return false;
    }
    let mut index = 0usize;
    for (first, count) in &attempt.spans {
        for offset in 0..*count {
            if sources.get(index).and_then(Value::as_u64) != Some(first + offset) {
                return false;
            }
            index += 1;
        }
    }
    true
}

#[derive(Default)]
struct LegacyTurnState {
    open_turn: Option<u64>,
    open_step: Option<u64>,
    previous_type: Option<String>,
    previous_next_turn_splice: bool,
}

fn observe_legacy_turn(state: &mut LegacyTurnState, event: &Value) {
    let data = event.get("data").and_then(Value::as_object);
    match event_kind(event) {
        "turn/start" => {
            state.open_turn = data
                .and_then(|data| data.get("turn"))
                .and_then(Value::as_u64);
            state.open_step = None;
        }
        "turn/end" => {
            state.open_turn = None;
            state.open_step = None;
        }
        "step/start" => {
            state.open_step = data
                .and_then(|data| data.get("step"))
                .and_then(Value::as_u64);
        }
        "step/end" => state.open_step = None,
        _ => {}
    }
    state.previous_type = Some(event_kind(event).to_owned());
    state.previous_next_turn_splice = event_kind(event) == "agent/inbox/spliced"
        && data.is_some_and(|data| {
            data.get("target").and_then(Value::as_str) == Some("next-turn")
                && data
                    .get("inserted")
                    .and_then(Value::as_array)
                    .is_some_and(|inserted| !inserted.is_empty())
        });
}

fn legacy_interrupted_turn(state: &LegacyTurnState, event: &Value) -> Option<Value> {
    if event_kind(event) != "turn/start"
        || state.open_step.is_some()
        || !state.previous_next_turn_splice
    {
        return None;
    }
    let open = state.open_turn?;
    let next = event
        .get("data")
        .and_then(Value::as_object)?
        .get("turn")?
        .as_u64()?;
    if next != open + 1 || state.previous_type.as_deref() != Some("agent/inbox/spliced") {
        return None;
    }
    Some(
        json!({"type":"turn/end","seq":event.get("seq").cloned().unwrap_or(Value::Null),"time":event.get("time").cloned().unwrap_or(Value::Null),"data":{"turn":open,"reason":{"kind":"interrupted"}}}),
    )
}

fn split_legacy_goal_change(event: &Value) -> Option<(Value, Value)> {
    if event_kind(event) != "user/message" {
        return None;
    }
    let data = event.get("data")?.as_object()?;
    let source = data.get("source")?.as_object()?;
    if source.get("kind").and_then(Value::as_str) != Some("goal") {
        return None;
    }
    let change_data = source.get("change")?.clone();
    let change = json!({"type":"goal/change","seq":event.get("seq").cloned().unwrap_or(Value::Null),"time":event.get("time").cloned().unwrap_or(Value::Null),"data":change_data});
    let mut message = event.clone();
    let object = message.as_object_mut()?.get_mut("data")?.as_object_mut()?;
    object.insert("source".into(), json!({"kind":"plugin","plugin":"goal"}));
    Some((change, message))
}

fn migrate_v1_to_v2(
    events: &[Value],
    seeded: bool,
    source_cut: u64,
) -> ReplayResult<(Vec<Value>, u64)> {
    #[derive(Default)]
    struct State {
        out: Vec<Value>,
        mapping: HashMap<u64, u64>,
        target_seq: u64,
        target_cut: Option<u64>,
    }
    let mut state = State::default();
    if !seeded {
        state.target_cut = Some(0);
    }
    let mut pending: Option<Attempt> = None;
    let mut legacy_turns = LegacyTurnState::default();

    fn ensure_cut(
        state: &mut State,
        seeded: bool,
        source_cut: u64,
        origin: u64,
        time: i64,
        kind: &str,
    ) {
        if !seeded || state.target_cut.is_some() || origin < source_cut {
            return;
        }
        state.target_cut = Some(state.target_seq);
        if origin == source_cut && kind == "session/end-seed" {
            return;
        }
        let seq = state.target_seq;
        state.out.push(
            json!({"type":"session/end-seed","seq":seq,"time":time,"data":{"inherited":true}}),
        );
        state.target_seq += 1;
    }
    fn emit_source(state: &mut State, event: &Value, seeded: bool, source_cut: u64) {
        let origin = event.get("seq").and_then(Value::as_u64).unwrap_or(0);
        let time = event.get("time").and_then(Value::as_i64).unwrap_or(0);
        ensure_cut(state, seeded, source_cut, origin, time, event_kind(event));
        let target = state.target_seq;
        state.mapping.insert(origin, target);
        state
            .out
            .push(remap_references(event, target, &state.mapping, false));
        state.target_seq += 1;
    }
    fn emit_generated(
        state: &mut State,
        origin: u64,
        mut event: Value,
        seeded: bool,
        source_cut: u64,
    ) {
        let time = event.get("time").and_then(Value::as_i64).unwrap_or(0);
        ensure_cut(state, seeded, source_cut, origin, time, event_kind(&event));
        set_event_seq(&mut event, state.target_seq);
        state.out.push(event);
        state.target_seq += 1;
    }
    fn finish_attempt(
        state: &mut State,
        pending: &mut Option<Attempt>,
        seeded: bool,
        source_cut: u64,
    ) -> ReplayResult<()> {
        let Some(mut attempt) = pending.take() else {
            return Ok(());
        };
        let stream = stream_snapshot(&mut attempt)?;
        let event = json!({"type":"assistant/attempt","seq":0,"time":attempt.last_time,"data":{
            "turn":attempt.turn,"step":attempt.step,"stream":stream,
        }});
        emit_generated(state, attempt.last_seq, event, seeded, source_cut);
        for buffered in std::mem::take(&mut attempt.after_last_chunk) {
            emit_source(state, &buffered, seeded, source_cut);
        }
        Ok(())
    }

    for event in events {
        let kind = event_kind(event).to_owned();
        let interrupted = legacy_interrupted_turn(&legacy_turns, event);
        if kind == "turn/start" && legacy_turns.open_turn.is_some() && interrupted.is_none() {
            let turn = event
                .get("data")
                .and_then(Value::as_object)
                .and_then(|data| data.get("turn"))
                .cloned()
                .unwrap_or(Value::Null);
            return Err(ReplayError::unsupported_migration(format!(
                "turn/start {} does not close the prior turn",
                json_string(&turn)
            )));
        }
        observe_legacy_turn(&mut legacy_turns, event);
        if let Some(interrupted) = interrupted {
            finish_attempt(&mut state, &mut pending, seeded, source_cut)?;
            let origin = event.get("seq").and_then(Value::as_u64).unwrap_or(0);
            emit_generated(&mut state, origin, interrupted, seeded, source_cut);
        }
        if let Some((change, message)) = split_legacy_goal_change(event) {
            let origin = event.get("seq").and_then(Value::as_u64).unwrap_or(0);
            emit_generated(&mut state, origin, change, seeded, source_cut);
            emit_source(&mut state, &message, seeded, source_cut);
            continue;
        }
        if kind == "assistant/chunk" {
            let data = object(
                event.get("data").unwrap_or(&Value::Null),
                "assistant/chunk data",
            )?;
            let turn = count(
                data.get("turn").unwrap_or(&Value::Null),
                "assistant/chunk turn",
            )?;
            let step = count(
                data.get("step").unwrap_or(&Value::Null),
                "assistant/chunk step",
            )?;
            if pending.as_ref().is_some_and(|attempt| {
                attempt.terminal || attempt.turn != turn || attempt.step != step
            }) {
                finish_attempt(&mut state, &mut pending, seeded, source_cut)?;
            } else if pending
                .as_mut()
                .is_some_and(|attempt| !attempt.after_last_chunk.is_empty())
            {
                let buffered = std::mem::take(
                    &mut pending
                        .as_mut()
                        .expect("checked pending attempt")
                        .after_last_chunk,
                );
                for event in buffered {
                    emit_source(&mut state, &event, seeded, source_cut);
                }
            }
            let seq = event.get("seq").and_then(Value::as_u64).unwrap_or(0);
            let time = event.get("time").and_then(Value::as_i64).unwrap_or(0);
            let chunk: dsh_llm_llm::units::u085a::StreamChunk = serde_json::from_value(
                data.get("chunk").cloned().unwrap_or(Value::Null),
            )
            .map_err(|error| {
                ReplayError::new(format!("assistant/chunk {seq} chunk is invalid: {error}"))
            })?;
            let terminal = matches!(chunk, dsh_llm_llm::units::u085a::StreamChunk::Finish { .. });
            let attempt = pending.get_or_insert_with(|| Attempt {
                turn,
                step,
                accumulator: AssistantStreamAccumulator::new(),
                chunk_count: 0,
                spans: Vec::new(),
                after_last_chunk: Vec::new(),
                last_seq: seq,
                last_time: time,
                terminal: false,
            });
            attempt
                .accumulator
                .push(dsh_llm_llm::units::u085a::TimedStreamChunk { time, chunk });
            record_chunk_span(attempt, seq, 1, time);
            attempt.terminal |= terminal;
            continue;
        }
        if kind == "assistant/message" {
            let data = object(
                event.get("data").unwrap_or(&Value::Null),
                "assistant/message data",
            )?;
            let turn = count(
                data.get("turn").unwrap_or(&Value::Null),
                "assistant/message turn",
            )?;
            let step = count(
                data.get("step").unwrap_or(&Value::Null),
                "assistant/message step",
            )?;
            let seq = event.get("seq").and_then(Value::as_u64).unwrap_or(0);
            let mut converted = event.clone();
            let sources = event.get("sourceEventSeqs").and_then(Value::as_array);
            let pending_matches = pending
                .as_ref()
                .is_some_and(|attempt| attempt.turn == turn && attempt.step == step);
            if pending.is_some() && !pending_matches {
                finish_attempt(&mut state, &mut pending, seeded, source_cut)?;
            }
            let attach_stream = if sources.is_none() {
                if pending.is_some() {
                    return Err(ReplayError::unsupported_migration(format!(
                        "assistant/message {seq} does not cite its complete v1 chunk attempt"
                    )));
                }
                false
            } else if sources.is_some_and(Vec::is_empty) {
                finish_attempt(&mut state, &mut pending, seeded, source_cut)?;
                false
            } else {
                let matches = pending.as_ref().is_some_and(|attempt| {
                    attempt.turn == turn
                        && attempt.step == step
                        && matches_chunk_sources(attempt, sources.expect("checked source array"))
                });
                if !matches {
                    return Err(ReplayError::unsupported_migration(format!(
                        "assistant/message {seq} chunk references are not one complete ordered attempt"
                    )));
                }
                true
            };
            if attach_stream && let Some(mut attempt) = pending.take() {
                let buffered = std::mem::take(&mut attempt.after_last_chunk);
                for buffered_event in buffered {
                    emit_source(&mut state, &buffered_event, seeded, source_cut);
                }
                let stream = stream_snapshot(&mut attempt)?;
                let object = object_mut(&mut converted, "assistant/message event")?;
                object.remove("sourceEventSeqs");
                let data_object = object
                    .get_mut("data")
                    .and_then(Value::as_object_mut)
                    .expect("assistant data object");
                data_object.insert("stream".into(), stream);
            } else {
                let object = object_mut(&mut converted, "assistant/message event")?;
                object.remove("sourceEventSeqs");
                let data_object = object
                    .get_mut("data")
                    .and_then(Value::as_object_mut)
                    .expect("assistant data object");
                data_object.entry("stream").or_insert_with(|| json!([]));
            }
            emit_source(&mut state, &converted, seeded, source_cut);
            continue;
        }
        if matches!(
            kind.as_str(),
            "turn/end" | "step/end" | "llm/retry" | "llm/retry-started"
        ) {
            finish_attempt(&mut state, &mut pending, seeded, source_cut)?;
        }
        if let Some(attempt) = pending.as_mut() {
            attempt.after_last_chunk.push(event.clone());
        } else {
            emit_source(&mut state, event, seeded, source_cut);
        }
    }
    finish_attempt(&mut state, &mut pending, seeded, source_cut)?;
    if seeded && state.target_cut.is_none() {
        let time = events
            .last()
            .and_then(|event| event.get("time"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        state.target_cut = Some(state.target_seq);
        state.out.push(json!({"type":"session/end-seed","seq":state.target_seq,"time":time,"data":{"inherited":true}}));
    }
    Ok((state.out, state.target_cut.unwrap_or(0)))
}

fn sha256_hex(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn system_event(
    seq: u64,
    time: i64,
    turn: u64,
    step: u64,
    id: String,
    prompt: &str,
    head: Option<u64>,
) -> Value {
    let content = if prompt.is_empty() {
        json!([])
    } else {
        json!([{"type":"text","text":prompt}])
    };
    let mut event = json!({"type":"system/message","seq":seq,"time":time,"data":{
        "turn":turn,"step":step,
        "message":{"id":id,"role":"system","source":{"kind":"plugin","plugin":"@deepseek-ai/dsh-system-prompt"},"content":content},
    }});
    let object = event.as_object_mut().expect("system event object");
    match head {
        None => {
            object.insert("surfaceOp".into(), json!("append"));
        }
        Some(head) => {
            object.insert(
                "surfaceOp".into(),
                json!({"op":"replace","startSeq":head,"endSeq":head}),
            );
            object.insert("sourceEventSeqs".into(), json!([head]));
        }
    }
    event
}

fn migrate_v2_to_v3(
    events: &[Value],
    session_id: &str,
    seeded: bool,
    _source_cut: u64,
) -> ReplayResult<(Vec<Value>, u64)> {
    let mut out = Vec::new();
    let mut mapping = HashMap::new();
    let mut target_seq = 0u64;
    let mut target_cut = if seeded { None } else { Some(0) };
    let mut step: Option<(u64, u64)> = None;
    let mut head: Option<u64> = None;
    let mut prompt = String::new();
    for source in events {
        let seq = source.get("seq").and_then(Value::as_u64).unwrap_or(0);
        let time = source.get("time").and_then(Value::as_i64).unwrap_or(0);
        let kind = event_kind(source).to_owned();
        let mut event = source.clone();
        if kind == "request/header" {
            let data = event.get("data").cloned().unwrap_or_else(|| json!({}));
            let mut data_object = object(&data, "request/header data")?.clone();
            let header_value = data_object
                .get("header")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let mut header = object(&header_value, "request header")?.clone();
            let next_prompt = header
                .remove("system")
                .and_then(|value| value.as_str().map(str::to_owned))
                .unwrap_or_default();
            if next_prompt != prompt {
                let Some((turn, current_step)) = step else {
                    return Err(ReplayError::unsupported_migration(
                        "format v2 changed request prompt outside an open step cannot retain source chronology",
                    ));
                };
                let identity =
                    json!(["session-format-v2-to-v3", session_id, seq, "request/header"])
                        .to_string();
                let id = format!("v2-to-v3-system-{}", sha256_hex(&identity));
                out.push(system_event(
                    target_seq,
                    time,
                    turn,
                    current_step,
                    id,
                    &next_prompt,
                    head,
                ));
                head = Some(target_seq);
                target_seq += 1;
                prompt = next_prompt;
            }
            // The v2->v3 catalog omits empty optional tool/adapter-default projections.
            if header
                .get("tools")
                .and_then(Value::as_array)
                .is_some_and(Vec::is_empty)
            {
                header.remove("tools");
            }
            if header
                .get("adapterDefaults")
                .and_then(Value::as_object)
                .is_some_and(Map::is_empty)
            {
                header.remove("adapterDefaults");
            }
            data_object.insert("header".into(), Value::Object(header));
            if let Some(object) = event.as_object_mut() {
                object.insert("data".into(), Value::Object(data_object));
            }
        }
        if kind == "session/end-seed"
            && event
                .get("data")
                .and_then(|data| data.get("inherited"))
                .and_then(Value::as_bool)
                == Some(true)
        {
            target_cut = Some(target_seq);
        }
        if matches!(
            kind.as_str(),
            "system/message"
                | "developer/message"
                | "user/message"
                | "assistant/message"
                | "tool/result"
        ) && head.is_none()
        {
            return Err(ReplayError::unsupported_migration(
                "format v2 surface before first step cannot acquire a system head without changing chronology",
            ));
        }
        if kind == "tool/code-dispatch-start" {
            set_kind(&mut event, "tool/ptc-dispatch-start");
        }
        if kind == "tool/code-dispatch" {
            set_kind(&mut event, "tool/ptc-dispatch");
        }
        let target = remap_references(&event, target_seq, &mapping, true);
        out.push(target);
        mapping.insert(seq, target_seq);
        target_seq += 1;
        if kind == "step/start" {
            let data = object(event.get("data").unwrap_or(&Value::Null), "step/start data")?;
            let turn = count(data.get("turn").unwrap_or(&Value::Null), "step turn")?;
            let current_step = count(data.get("step").unwrap_or(&Value::Null), "step step")?;
            step = Some((turn, current_step));
            if head.is_none() {
                let identity =
                    json!(["session-format-v2-to-v3", session_id, seq, "step/start"]).to_string();
                let id = format!("v2-to-v3-system-{}", sha256_hex(&identity));
                out.push(system_event(
                    target_seq,
                    time,
                    turn,
                    current_step,
                    id,
                    "",
                    None,
                ));
                head = Some(target_seq);
                target_seq += 1;
            }
        } else if kind == "step/end" || kind == "turn/end" {
            step = None;
        }
    }
    Ok((out, target_cut.unwrap_or(0)))
}

fn rewrite_source(source: &Value, role: Option<&str>) -> ReplayResult<Value> {
    let Some(object) = source.as_object() else {
        return Ok(source.clone());
    };
    if object.get("kind").and_then(Value::as_str) != Some("plugin") {
        return Ok(source.clone());
    }
    let plugin = object
        .get("plugin")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            ReplayError::new("plugin source is not canonical: plugin requires a string")
        })?;
    let kind = if plugin == "@deepseek-ai/dsh-system-prompt" && role == Some("system") {
        "system-prompt".to_owned()
    } else {
        match plugin {
            "compact" => "compact-checkpoint".to_owned(),
            "tools-code-mode" | "tools-ptc" => "ptc-mode".to_owned(),
            "dsh-compaction-basic" => "compact-basic".to_owned(),
            "@deepseek-ai/dsh-system-prompt" => "runtime-context".to_owned(),
            other => format!("plugin:{other}"),
        }
    };
    let mut rewritten = Map::new();
    rewritten.insert("kind".into(), json!(kind));
    for (key, value) in object {
        if key != "kind" && key != "plugin" {
            rewritten.insert(key.clone(), value.clone());
        }
    }
    Ok(Value::Object(rewritten))
}

fn rewrite_message_sources(value: &mut Value) -> ReplayResult<()> {
    match value {
        Value::Object(object) => {
            if object.contains_key("source") && object.contains_key("role") {
                let role = object
                    .get("role")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                if let Some(source) = object.get("source").cloned() {
                    object.insert("source".into(), rewrite_source(&source, role.as_deref())?);
                }
            }
            for child in object.values_mut() {
                rewrite_message_sources(child)?;
            }
        }
        Value::Array(items) => {
            for child in items {
                rewrite_message_sources(child)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn lift_tool_result(event: &mut Value) -> ReplayResult<()> {
    if event_kind(event) != "tool/result" {
        return Ok(());
    }
    let seq = event.get("seq").and_then(Value::as_u64).unwrap_or(0);
    let data = event.get("data").cloned().unwrap_or_else(|| json!({}));
    let mut data_object = object(&data, "tool/result data")?.clone();
    let message_value = data_object.get("message").cloned().unwrap_or(Value::Null);
    let message = object(&message_value, "tool/result message")?;
    if message.get("role").and_then(Value::as_str) != Some("user") {
        data_object.insert("message".into(), message_value);
        if let Some(object) = event.as_object_mut() {
            object.insert("data".into(), Value::Object(data_object));
        }
        return Ok(());
    }
    let source = message.get("source").cloned().unwrap_or(Value::Null);
    let call_id = source.get("callId").and_then(Value::as_str).unwrap_or("");
    let content = message.get("content").and_then(Value::as_array);
    let wrapper = content
        .and_then(|content| content.first())
        .and_then(Value::as_object)
        .cloned();
    let Some(wrapper) = wrapper else {
        return err(format!(
            "format v3 tool/result at seq {seq} requires exactly one tool-result wrapper matching its tool source"
        ));
    };
    if wrapper.get("type").and_then(Value::as_str) != Some("tool-result")
        || wrapper.get("toolCallId").and_then(Value::as_str) != Some(call_id)
    {
        return err(format!(
            "format v3 tool/result at seq {seq} requires exactly one tool-result wrapper matching its tool source"
        ));
    }
    let id = message.get("id").cloned().unwrap_or(Value::Null);
    let mut lifted = json!({
        "role":"tool",
        "source":source,
        "toolCallId":call_id,
        "content":wrapper.get("content").cloned().unwrap_or_else(|| json!([])),
        "id":id,
    });
    if let Some(is_error) = wrapper.get("isError") {
        lifted
            .as_object_mut()
            .expect("lifted object")
            .insert("isError".into(), is_error.clone());
    }
    data_object.insert("message".into(), lifted);
    if let Some(object) = event.as_object_mut() {
        object.insert("data".into(), Value::Object(data_object));
    }
    Ok(())
}

fn migrate_v3_content(value: &Value, subject: &str) -> ReplayResult<Value> {
    let Some(blocks) = value.as_array() else {
        return err(format!("{subject} content must be an array"));
    };
    let mut mapped = Vec::with_capacity(blocks.len());
    for (index, block) in blocks.iter().enumerate() {
        let Some(object) = block.as_object() else {
            return err(format!(
                "{subject}[{index}] requires content blocks with string type tags"
            ));
        };
        let Some(kind) = object.get("type").and_then(Value::as_str) else {
            return err(format!(
                "{subject}[{index}] requires content blocks with string type tags"
            ));
        };
        if matches!(
            kind,
            "text" | "reasoning" | "image" | "file" | "tool-call" | "tool-result"
        ) {
            mapped.push(block.clone());
        } else {
            let mut converted = object.clone();
            converted.insert("type".into(), json!(format!("plugin:{kind}")));
            mapped.push(Value::Object(converted));
        }
    }
    Ok(Value::Array(mapped))
}

fn migrate_message_content(value: &mut Value, subject: &str) -> ReplayResult<()> {
    match value {
        Value::Object(object) => {
            if object.contains_key("role") && object.contains_key("content") {
                let content = object.get("content").cloned().unwrap_or(Value::Null);
                object.insert("content".into(), migrate_v3_content(&content, subject)?);
            }
            for child in object.values_mut() {
                migrate_message_content(child, subject)?;
            }
        }
        Value::Array(items) => {
            for child in items {
                migrate_message_content(child, subject)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn migrate_v3_chunk(value: &Value, subject: &str) -> ReplayResult<Value> {
    let Some(object) = value.as_object() else {
        return Ok(value.clone());
    };
    match object.get("type").and_then(Value::as_str) {
        Some("block-end") => {
            let mut converted = object.clone();
            if let Some(block) = object.get("block") {
                let migrated =
                    migrate_v3_content(&json!([block.clone()]), &format!("{subject}.block"))?;
                converted.insert(
                    "block".into(),
                    migrated
                        .as_array()
                        .and_then(|blocks| blocks.first())
                        .cloned()
                        .unwrap_or(Value::Null),
                );
            }
            Ok(Value::Object(converted))
        }
        Some("block-start") => {
            let original = object
                .get("blockType")
                .and_then(Value::as_str)
                .ok_or_else(|| ReplayError::new(format!("{subject} blockType must be a string")))?;
            if matches!(
                original,
                "text" | "reasoning" | "image" | "file" | "tool-call" | "tool-result"
            ) {
                return Ok(value.clone());
            }
            let mut converted = object.clone();
            converted.insert("blockType".into(), json!(format!("plugin:{original}")));
            Ok(Value::Object(converted))
        }
        _ => Ok(value.clone()),
    }
}

fn migrate_v3_event_content(event: &mut Value) -> ReplayResult<()> {
    let kind = event_kind(event).to_owned();
    let seq = event.get("seq").and_then(Value::as_u64).unwrap_or(0);
    let subject = format!("format v3 {kind} at seq {seq}");
    migrate_message_content(event, &subject)?;
    let Some(object) = event.as_object_mut() else {
        return Ok(());
    };
    let Some(data) = object.get_mut("data").and_then(Value::as_object_mut) else {
        return Ok(());
    };
    if kind == "compaction/summary" {
        for key in ["summary", "rawOutput"] {
            if let Some(content) = data.get(key).cloned() {
                data.insert(
                    key.into(),
                    migrate_v3_content(&content, &format!("{subject}.{key}"))?,
                );
            }
        }
    } else if kind == "tool/ptc-dispatch"
        && let Some(content) = data.get("content").cloned()
    {
        data.insert(
            "content".into(),
            migrate_v3_content(&content, &format!("{subject}.content"))?,
        );
    }
    if kind == "request/header"
        && let Some(tools) = data
            .get("header")
            .and_then(Value::as_object)
            .and_then(|header| header.get("tools"))
            .and_then(Value::as_array)
    {
        for (index, tool) in tools.iter().enumerate() {
            if tool
                .as_object()
                .is_some_and(|tool| tool.contains_key("deferLoading"))
            {
                return Err(ReplayError::unsupported_migration(format!(
                    "{subject}.header.tools[{index}] contains deferLoading, which is only defined in V4"
                )));
            }
        }
    }
    if matches!(kind.as_str(), "assistant/message" | "assistant/attempt")
        && let Some(stream) = data.get("stream").and_then(Value::as_array).cloned()
    {
        let mut converted = Vec::with_capacity(stream.len());
        for (index, entry) in stream.iter().enumerate() {
            if entry.get("type").and_then(Value::as_str) == Some("chunk")
                && let Some(chunk) = entry.get("chunk")
            {
                let mut migrated_entry = entry.as_object().cloned().unwrap_or_default();
                migrated_entry.insert(
                    "chunk".into(),
                    migrate_v3_chunk(chunk, &format!("{subject}.stream[{index}]"))?,
                );
                converted.push(Value::Object(migrated_entry));
            } else {
                converted.push(entry.clone());
            }
        }
        data.insert("stream".into(), Value::Array(converted));
    }
    Ok(())
}

fn migrate_v3_to_v4(events: &[Value]) -> ReplayResult<Vec<Value>> {
    let mut out = Vec::new();
    for source in events {
        let mut event = source.clone();
        rewrite_message_sources(&mut event)?;
        lift_tool_result(&mut event)?;
        migrate_v3_event_content(&mut event)?;
        out.push(event);
    }
    Ok(out)
}

fn event_from_value(
    value: Value,
    line_lookup: &HashMap<u64, usize>,
    header_line: usize,
) -> ReplayResult<EventEnvelope> {
    let seq = value.get("seq").and_then(Value::as_u64).unwrap_or(0);
    let line = line_lookup.get(&seq).copied().unwrap_or(header_line);
    let event: EventEnvelope = serde_json::from_value(value)
        .map_err(|error| ReplayError::new(format!("session snapshot line {line}: {error}")))?;
    Ok(event)
}

fn validate_message_shape(event: &EventEnvelope) -> ReplayResult<()> {
    let expected_role = match event.kind.as_str() {
        "system/message" => "system",
        "developer/message" => "developer",
        "user/message" => "user",
        "assistant/message" => "assistant",
        "tool/result" => "tool",
        _ => return Ok(()),
    };
    let data = event.data.as_object();
    let message = if event.kind == "user/message" {
        data.map(|data| Value::Object(data.clone()))
            .unwrap_or(Value::Null)
    } else {
        data.and_then(|data| data.get("message"))
            .cloned()
            .unwrap_or(Value::Null)
    };
    let Some(message) = message.as_object() else {
        return err(format!(
            "session event {} at seq {} lacks an identified message",
            event.kind,
            event.seq.get()
        ));
    };
    if message
        .get("id")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
    {
        return err(format!(
            "session event {} at seq {} lacks an identified message",
            event.kind,
            event.seq.get()
        ));
    }
    if message.get("role").and_then(Value::as_str) != Some(expected_role) {
        return err(format!(
            "session event {} at seq {} message must have role \"{expected_role}\"",
            event.kind,
            event.seq.get()
        ));
    }
    let Some(source) = message
        .get("source")
        .and_then(Value::as_object)
        .filter(|source| {
            source
                .get("kind")
                .and_then(Value::as_str)
                .is_some_and(|kind| !kind.is_empty())
        })
    else {
        return err(format!(
            "session event {} at seq {} message has invalid source",
            event.kind,
            event.seq.get()
        ));
    };
    if !message.get("content").is_some_and(Value::is_array) {
        return err(format!(
            "session event {} at seq {} message has invalid content",
            event.kind,
            event.seq.get()
        ));
    }
    match event.kind.as_str() {
        "system/message" if source.get("kind").and_then(Value::as_str) != Some("system-prompt") => {
            return err(format!(
                "session event {} at seq {} message must have system-prompt source",
                event.kind,
                event.seq.get()
            ));
        }
        "assistant/message" => {
            let valid = source.get("kind").and_then(Value::as_str) == Some("model")
                && source
                    .get("provider")
                    .and_then(Value::as_str)
                    .is_some_and(|value| !value.is_empty())
                && source
                    .get("model")
                    .and_then(Value::as_str)
                    .is_some_and(|value| !value.is_empty());
            if !valid {
                return err(format!(
                    "session event {} at seq {} message must have model source",
                    event.kind,
                    event.seq.get()
                ));
            }
        }
        "tool/result" => {
            let call_id = source.get("callId").and_then(Value::as_str).unwrap_or("");
            if source.get("kind").and_then(Value::as_str) != Some("tool") || call_id.is_empty() {
                return err(format!(
                    "session event {} at seq {} message must have tool source",
                    event.kind,
                    event.seq.get()
                ));
            }
            if message.get("toolCallId").and_then(Value::as_str) != Some(call_id) {
                return err(format!(
                    "session event {} at seq {} message has mismatched tool call ids",
                    event.kind,
                    event.seq.get()
                ));
            }
        }
        _ => {}
    }
    Ok(())
}

fn validate_current(
    events: &[EventEnvelope],
    line_lookup: &HashMap<u64, usize>,
    header_line: usize,
) -> ReplayResult<()> {
    for event in events {
        let line = line_lookup
            .get(&event.seq.get())
            .copied()
            .unwrap_or(header_line);
        if event.kind == "request/header" {
            let header = event.data.get("header").and_then(Value::as_object);
            if let Some(header) = header {
                if header.contains_key("system") {
                    return line_error(
                        line,
                        format!(
                            "session event {} uses retired syntax: request/header rejects retired header.system",
                            event.seq.get()
                        ),
                    );
                }
                let empty_tools = header
                    .get("tools")
                    .and_then(Value::as_array)
                    .is_some_and(Vec::is_empty);
                let empty_defaults = header
                    .get("adapterDefaults")
                    .and_then(Value::as_object)
                    .is_some_and(Map::is_empty);
                if empty_tools || empty_defaults {
                    return line_error(
                        line,
                        format!(
                            "format v2 request/header at seq {} empty optional header fields must be omitted",
                            event.seq.get()
                        ),
                    );
                }
            }
        }
        validate_message_shape(event).map_err(|error| {
            ReplayError::new(format!("session snapshot line {line}: {}", error.message()))
        })?;
        event
            .validate_at(SessionSeq::try_from(event.seq.get()).map_err(ReplayError::new)?)
            .map_err(|error| ReplayError::new(format!("session snapshot line {line}: {error}")))?;
    }
    validate_event_sequence(events, SessionSeq::try_from(0).map_err(ReplayError::new)?)
        .map_err(|error| ReplayError::new(error.to_string()))?;
    Ok(())
}

/// Parse, complete, decode, and migrate one projected snapshot artifact without writing its source.
pub(crate) fn parse_session_fixture(text: &str) -> ReplayResult<ParsedSessionFixture> {
    let lines = ts_lines(text);
    let mut source_header: Option<Map<String, Value>> = None;
    let mut header_line = 0usize;
    let mut raw_rows = Vec::<(usize, Map<String, Value>)>::new();
    for (index, line) in lines.iter().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let line_number = index + 1;
        let value: Value = serde_json::from_str(line).map_err(|_| {
            ReplayError::new(format!(
                "session snapshot line {line_number} contains invalid JSON"
            ))
        })?;
        let Value::Object(record) = value else {
            return err(format!(
                "session snapshot line {line_number} must be a JSON object"
            ));
        };
        if source_header.is_none() {
            source_header = Some(record);
            header_line = line_number;
        } else {
            raw_rows.push((line_number, record));
        }
    }
    let Some(source_header) = source_header else {
        return err("session snapshot must start with a session header");
    };
    let normalized_header = normalize_projected_header(&source_header);
    let version = normalized_header.get("version").and_then(Value::as_u64).ok_or_else(|| {
        ReplayError::new(format!("session snapshot line {header_line}: Session format version must be a non-negative safe integer"))
    })?;
    if version > 4 {
        return Err(ReplayError::unsupported_migration(format!(
            "session snapshot line {header_line}: stored Session uses newer format v{version}; this build writes v4"
        )));
    }
    let (mut header, mut inherited) = validate_header(&normalized_header, version, header_line)?;

    // Complete projected envelopes and decode physical rows. Packed rows expand into their logical chunk events.
    let mut source_events = Vec::new();
    let mut line_lookup = HashMap::new();
    let mut body_kind: Option<bool> = None; // true = complete, false = projected
    let mut next_seq = 0u64;
    for (line, original) in raw_rows {
        let normalized_value = normalize_projected_row(&Value::Object(original));
        let mut record = object(&normalized_value, "session row")?.clone();
        let packed = PACKED_CHUNK_ROW_TYPES
            .contains(&record.get("type").and_then(Value::as_str).unwrap_or(""));
        let seq_key = if packed { "seq0" } else { "seq" };
        let time_key = if packed { "time0" } else { "time" };
        let has_seq = record.contains_key(seq_key);
        let has_time = record.contains_key(time_key);
        if has_seq != has_time {
            return err(format!(
                "session snapshot line {line} must contain both {seq_key} and {time_key}, or neither"
            ));
        }
        let complete = has_seq;
        if let Some(previous) = body_kind
            && previous != complete
        {
            return err(format!(
                "session snapshot line {line} cannot mix projected and complete body rows"
            ));
        }
        body_kind = Some(complete);
        let cardinality = packed_payload_len(&record) as u64;
        if !complete {
            record.insert(seq_key.into(), json!(next_seq));
            record.insert(time_key.into(), json!(0));
        }
        let decoded = if packed && version <= 1 {
            decode_packed_row(&record, line)?
        } else if packed {
            return line_error(
                line,
                format!("format v{version} does not support packed assistant chunk rows"),
            );
        } else {
            let row_type = record.get("type").and_then(Value::as_str).unwrap_or("");
            let surface = matches!(
                row_type,
                "system/message"
                    | "developer/message"
                    | "user/message"
                    | "assistant/message"
                    | "tool/result"
            );
            let optional: &[&str] = if surface {
                &["ignorable", "sourceEventSeqs", "surfaceOp"]
            } else {
                &["ignorable"]
            };
            exact_keys(
                &record,
                &["type", "seq", "time", "data"],
                optional,
                &format!("released {row_type} row"),
            )
            .map_err(|error| {
                ReplayError::new(format!("session snapshot line {line}: {}", error.message()))
            })?;
            if !record.get("data").is_some_and(Value::is_object) {
                return line_error(
                    line,
                    format!("released {row_type} row data must be a JSON object"),
                );
            }
            decode_sources(&mut record, line)?;
            vec![Value::Object(record)]
        };
        for event in decoded {
            let seq = event.get("seq").and_then(Value::as_u64).unwrap_or(u64::MAX);
            if seq != next_seq {
                return line_error(
                    line,
                    format!("released Session row has seq gap (expected {next_seq}, got {seq})"),
                );
            }
            line_lookup.insert(seq, line);
            source_events.push(event);
            next_seq += 1;
        }
        if cardinality == 0 {
            next_seq += 1;
        }
    }

    if version >= 2 {
        let is_seeded = header
            .get("isSeeded")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let marker = source_events.iter().find(|event| {
            event_kind(event) == "session/end-seed"
                && event
                    .get("data")
                    .and_then(|data| data.get("inherited"))
                    .and_then(Value::as_bool)
                    == Some(true)
        });
        inherited = match (is_seeded, marker) {
            (true, Some(marker)) => marker.get("seq").and_then(Value::as_u64).unwrap_or(0),
            (true, None) => {
                return line_error(
                    header_line,
                    format!(
                        "released v{version} seeded Session lacks an inherited end-seed marker"
                    ),
                );
            }
            (false, Some(_)) => {
                return line_error(
                    header_line,
                    format!(
                        "released v{version} unseeded Session contains an inherited end-seed marker"
                    ),
                );
            }
            (false, None) => 0,
        };
    }

    let session_id = header
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let (events, inherited) = match version {
        0 | 1 => {
            let mut message_ids = HashMap::new();
            let mut normalized = Vec::new();
            for event in source_events {
                if version == 0 {
                    normalized.push(normalize_v0_event(event, &session_id, &mut message_ids)?);
                } else {
                    normalized.push(event);
                }
            }
            let (v2, cut2) = migrate_v1_to_v2(
                &normalized,
                header
                    .get("isSeeded")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                inherited,
            )?;
            let (v3, cut3) = migrate_v2_to_v3(
                &v2,
                &session_id,
                header
                    .get("isSeeded")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                cut2,
            )?;
            let v4 = migrate_v3_to_v4(&v3)?;
            (v4, cut3)
        }
        2 => {
            let (v3, cut3) = migrate_v2_to_v3(
                &source_events,
                &session_id,
                header
                    .get("isSeeded")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                inherited,
            )?;
            let v4 = migrate_v3_to_v4(&v3)?;
            (v4, cut3)
        }
        3 => (migrate_v3_to_v4(&source_events)?, inherited),
        _ => (source_events, inherited),
    };
    header.insert("version".into(), json!(4));

    let mut events_typed = Vec::with_capacity(events.len());
    for event in events {
        events_typed.push(event_from_value(event, &line_lookup, header_line)?);
    }
    validate_current(&events_typed, &line_lookup, header_line)?;
    Ok(ParsedSessionFixture {
        id: session_id,
        created_at: header.get("createdAt").and_then(Value::as_u64).unwrap_or(0),
        inherited_event_count: SessionLogOffset::try_from(inherited).map_err(ReplayError::new)?,
        events: events_typed,
        header: Value::Object(header),
        source_header,
    })
}

/// Parse a projected session `.jsonl` buffer into current events.
pub fn parse_session_log(text: &str) -> ReplayResult<Vec<EventEnvelope>> {
    Ok(parse_session_fixture(text)?.events)
}

/// Read replay identity, ordering, and fork-seed facts from the JSONL header.
pub fn parse_session_header(text: &str) -> ReplayResult<SessionHeaderFacts> {
    let parsed = parse_session_fixture(text)?;
    Ok(SessionHeaderFacts {
        id: parsed.id,
        created_at: parsed.created_at,
        inherited_event_count: parsed.inherited_event_count,
    })
}

fn restore_projected_request_header(target: &mut Value, source: &Map<String, Value>) {
    let Some(source_tools) = source
        .get("data")
        .and_then(Value::as_object)
        .and_then(|data| data.get("header"))
        .and_then(Value::as_object)
        .and_then(|header| header.get("tools"))
    else {
        return;
    };
    if source_tools.as_str() != Some("{{tools}}") {
        return;
    }
    if let Some(header) = target
        .get_mut("data")
        .and_then(Value::as_object_mut)
        .and_then(|data| data.get_mut("header"))
        .and_then(Value::as_object_mut)
    {
        header.insert("tools".into(), source_tools.clone());
    }
}

fn encode_event(event: &EventEnvelope) -> ReplayResult<Value> {
    let mut value =
        serde_json::to_value(event).map_err(|error| ReplayError::new(error.to_string()))?;
    if let Some(sources) = event.source_event_seqs.as_ref() {
        let flat: Vec<SessionSeq> = sources.as_array().map_or_else(Vec::new, |items| {
            items
                .iter()
                .filter_map(Value::as_u64)
                .filter_map(|seq| SessionSeq::try_from(seq).ok())
                .collect()
        });
        let encoded: Vec<Value> = encode_seq_ranges(&flat)
            .into_iter()
            .map(|entry| serde_json::to_value(entry).unwrap_or(Value::Null))
            .collect();
        if let Some(object) = value.as_object_mut() {
            object.insert("sourceEventSeqs".into(), Value::Array(encoded));
        }
    }
    Ok(value)
}

fn encode_current_header(header: &Value) -> ReplayResult<Value> {
    let object = object(header, "current Session header")?;
    let mut out = Map::new();
    out.insert("type".into(), json!("session"));
    out.insert("version".into(), json!(4));
    for key in [
        "id",
        "createdAt",
        "cwd",
        "parentSession",
        "isSeeded",
        "origin",
        "delegationDepth",
        "agentPreset",
    ] {
        if let Some(value) = object.get(key) {
            out.insert(key.into(), value.clone());
        }
    }
    Ok(Value::Object(out))
}

/// Convert one persisted or projected snapshot fixture to the current physical format in memory.
pub fn prepare_session_snapshot_fixture_for_comparison(text: &str) -> ReplayResult<String> {
    let parsed = parse_session_fixture(text)?;
    let mut header = encode_current_header(&parsed.header)?;
    if let Some(source_cwd) = parsed.source_header.get("cwd").and_then(Value::as_str)
        && (source_cwd == "{{cwd}}" || source_cwd.starts_with("{{cwd}}/"))
        && let Some(object) = header.as_object_mut()
    {
        object.insert("cwd".into(), json!(source_cwd));
    }
    let source_requests: Vec<Map<String, Value>> = ts_lines(text)
        .into_iter()
        .filter(|line| !line.trim().is_empty())
        .skip(1)
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|row| row.get("type").and_then(Value::as_str) == Some("request/header"))
        .filter_map(|row| row.as_object().cloned())
        .collect();
    let mut request_index = 0usize;
    let mut rows =
        vec![serde_json::to_string(&header).map_err(|error| ReplayError::new(error.to_string()))?];
    for event in &parsed.events {
        let mut encoded = encode_event(event)?;
        if event.kind == "request/header"
            && let Some(source) = source_requests.get(request_index)
        {
            restore_projected_request_header(&mut encoded, source);
            request_index += 1;
        }
        rows.push(
            serde_json::to_string(&encoded).map_err(|error| ReplayError::new(error.to_string()))?,
        );
    }
    let output = rows.join("\n");
    Ok(if text.ends_with('\n') {
        format!("{output}\n")
    } else {
        output
    })
}

/// Read a primary JSONL unless a whole-script sidecar intentionally occupies the same path.
pub(crate) fn read_primary_fixture(
    config: &ReplayConfig,
) -> ReplayResult<Option<ParsedSessionFixture>> {
    if !Path::new(&config.file).exists() || Some(&config.file) == config.override_file.as_ref() {
        return Ok(None);
    }
    let text = fs::read_to_string(&config.file).map_err(|error| {
        ReplayError::new(format!(
            "llm-replay: cannot read fixture {}: {error}",
            config.file
        ))
    })?;
    parse_session_fixture(&text).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn packed_v0() -> String {
        [
            json!({"type":"session","version":0,"id":"s1","createdAt":0}),
            json!({"type":"turn/start","seq":0,"time":0,"data":{"turn":1}}),
            json!({"type":"step/start","seq":1,"time":0,"data":{"turn":1,"step":1}}),
            json!({"type":"text-chunks","seq0":2,"time0":0,"data":{"turn":1,"step":1,"index":0,"dt":[0,0],"texts":["a","b","c"]}}),
        ].iter().map(|row| row.to_string()).collect::<Vec<_>>().join("\n") + "\n"
    }

    #[test]
    fn packed_v0_rows_expand_and_migrate_to_attempt() {
        let events = parse_session_log(&packed_v0()).unwrap();
        assert_eq!(events.len(), 4);
        assert_eq!(events[2].kind, "system/message");
        assert_eq!(events[3].kind, "assistant/attempt");
        assert_eq!(events[3].seq.get(), 3);
        let stream = events[3].data.get("stream").unwrap().as_array().unwrap();
        assert_eq!(stream[0]["type"], json!("text-chunks"));
        assert_eq!(stream[0]["texts"], json!(["a", "b", "c"]));
    }

    #[test]
    fn partial_and_mixed_projection_errors_carry_source_line() {
        let header =
            json!({"type":"session","version":0,"id":"s1","createdAt":0,"delegationDepth":0})
                .to_string();
        let partial = json!({"type":"turn/start","seq":0,"data":{"turn":1}}).to_string();
        let error = parse_session_log(&format!("{header}\n{partial}\n")).unwrap_err();
        assert!(
            error
                .message()
                .contains("session snapshot line 2 must contain both seq and time, or neither")
        );

        let projected = json!({"type":"turn/start","data":{"turn":1}}).to_string();
        let complete =
            json!({"type":"permission/preset","seq":1,"time":0,"data":{"preset":"auto"}})
                .to_string();
        let error = parse_session_log(&format!("{header}\n{projected}\n{complete}\n")).unwrap_err();
        assert!(
            error
                .message()
                .contains("session snapshot line 3 cannot mix projected and complete body rows")
        );
    }

    #[test]
    fn tokenized_tools_are_omitted_for_parse_and_restored_for_comparison() {
        let source = [
            json!({"type":"session","version":0,"id":"tokens","createdAt":7,"delegationDepth":0}),
            json!({"type":"turn/start","data":{"turn":1}}),
            json!({"type":"step/start","data":{"turn":1,"step":1}}),
            json!({"type":"request/header","data":{"header":{"config":{"provider":"mock","model":"mock"},"system":"{{system}}","tools":"{{tools}}"},"reason":"initial"}}),
        ].iter().map(|row| row.to_string()).collect::<Vec<_>>().join("\n");
        let events = parse_session_log(&source).unwrap();
        assert_eq!(events.len(), 5);
        assert_eq!(events[4].kind, "request/header");
        assert!(events[4].data["header"].get("tools").is_none());
        assert!(events[4].data["header"].get("system").is_none());
        let comparison = prepare_session_snapshot_fixture_for_comparison(&source).unwrap();
        let last: Value = serde_json::from_str(comparison.lines().last().unwrap()).unwrap();
        assert_eq!(last["data"]["header"]["tools"], json!("{{tools}}"));
        assert_eq!(parse_session_log(&comparison).unwrap(), events);
    }
}
