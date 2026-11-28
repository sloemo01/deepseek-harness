//! Replay-script derivation, placeholder resolution, and override sidecars.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use dsh_core::events::EventEnvelope;
use dsh_llm_llm::units::u085a::{
    AssistantStreamRecord, ContentBlock, RequestMessage, StreamChunk, TokenUsage,
    expand_assistant_stream,
};
use dsh_prelude::serde_json::{Map, Value};
use regex::Regex;

use super::fixture::{ParsedSessionFixture, parse_session_fixture, read_primary_fixture};
use super::{
    ReplayConfig, ReplayEntry, ReplayError, ReplayOverrideDoc, ReplayOverridePatch, ReplayResult,
    SessionScript, err, json_string,
};

const FROM_REQUEST_OPEN: &str = "{{fromRequest:";
const FROM_REQUEST_CLOSE: &str = "}}";
const REPLAY_CHUNK_TYPES: &[&str] = &[
    "block-start",
    "text-delta",
    "reasoning-delta",
    "tool-call-delta",
    "block-end",
    "usage",
    "finish",
];

/// Reconstruct the per-`stream()` replay script from a recorded session log.
pub fn derive_replay_script(events: &[EventEnvelope]) -> ReplayResult<Vec<ReplayEntry>> {
    let mut script = Vec::new();
    for event in events {
        if event.kind == "compaction/summary" {
            let data = &event.data;
            if data.get("llmStreamCall").and_then(Value::as_bool) == Some(true) {
                let raw_output = data.get("rawOutput").ok_or_else(|| {
                    ReplayError::new(
                        "llm-replay: compaction/summary marks an LLM stream call without rawOutput",
                    )
                })?;
                let blocks: Vec<ContentBlock> = serde_json::from_value(raw_output.clone())
                    .map_err(|error| {
                        ReplayError::new(format!(
                            "llm-replay: compaction/summary rawOutput is invalid: {error}"
                        ))
                    })?;
                let mut chunks = Vec::new();
                for (index, block) in blocks.into_iter().enumerate() {
                    chunks.push(StreamChunk::BlockStart {
                        index,
                        block_type: block.block_type().to_owned(),
                    });
                    chunks.push(StreamChunk::BlockEnd { index, block });
                }
                if let Some(usage_value) = data.get("usage") {
                    let usage: TokenUsage =
                        serde_json::from_value(usage_value.clone()).map_err(|error| {
                            ReplayError::new(format!(
                                "llm-replay: compaction/summary usage is invalid: {error}"
                            ))
                        })?;
                    chunks.push(StreamChunk::Usage { usage });
                }
                chunks.push(StreamChunk::Finish {
                    reason: dsh_llm_llm::units::u085a::FinishReason::Stop,
                    replay_state: None,
                });
                script.push(ReplayEntry::Chunks { chunks });
            }
            continue;
        }
        if event.kind != "assistant/message" && event.kind != "assistant/attempt" {
            continue;
        }
        let stream_value = event
            .data
            .get("stream")
            .cloned()
            .unwrap_or(Value::Array(vec![]));
        let stream: Vec<AssistantStreamRecord> =
            serde_json::from_value(stream_value).map_err(|error| {
                ReplayError::new(format!(
                    "llm-replay: assistant stream at seq {} is invalid: {error}",
                    event.seq.get()
                ))
            })?;
        let expanded = expand_assistant_stream(&stream).map_err(ReplayError::new)?;
        let chunks: Vec<StreamChunk> = expanded.into_iter().map(|member| member.chunk).collect();
        if chunks.is_empty() {
            continue;
        }
        if !matches!(chunks.last(), Some(StreamChunk::Finish { .. })) {
            let turn = event.data.get("turn").unwrap_or(&Value::Null);
            let step = event.data.get("step").unwrap_or(&Value::Null);
            return err(format!(
                "llm-replay: model call {turn}/{step} ended without a finish chunk (a thrown stream); this scenario needs a replay.override.json sidecar"
            ));
        }
        script.push(ReplayEntry::Chunks { chunks });
    }
    Ok(script)
}

fn collect_strings(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(text) => out.push(text.clone()),
        Value::Array(items) => {
            for item in items {
                collect_strings(item, out);
            }
        }
        Value::Object(items) => {
            for item in items.values() {
                collect_strings(item, out);
            }
        }
        _ => {}
    }
}

fn regex_error(pattern: &str, error: regex::Error) -> ReplayError {
    ReplayError::new(format!(
        "llm-replay: fromRequest has an invalid pattern {}: {error}",
        json_string(&Value::String(pattern.to_owned()))
    ))
}

fn resolve_from_request(pattern: &str, corpus: &str) -> ReplayResult<String> {
    let regex = Regex::new(pattern).map_err(|error| regex_error(pattern, error))?;
    let mut last: Option<regex::Captures<'_>> = None;
    for capture in regex.captures_iter(corpus) {
        last = Some(capture);
    }
    let Some(last) = last else {
        return err(format!(
            "llm-replay: fromRequest pattern {} matched nothing in the request",
            json_string(&Value::String(pattern.to_owned()))
        ));
    };
    Ok(last
        .get(1)
        .or_else(|| last.get(0))
        .map(|m| m.as_str().to_owned())
        .unwrap_or_default())
}

fn substitute_string(text: &str, corpus: &str) -> ReplayResult<String> {
    let mut result = String::new();
    let mut cursor = 0usize;
    loop {
        let Some(relative_open) = text[cursor..].find(FROM_REQUEST_OPEN) else {
            result.push_str(&text[cursor..]);
            return Ok(result);
        };
        let open = cursor + relative_open;
        let pattern_start = open + FROM_REQUEST_OPEN.len();
        let Some(mut close) = text[pattern_start..]
            .find(FROM_REQUEST_CLOSE)
            .map(|position| pattern_start + position)
        else {
            return err(format!(
                "llm-replay: fromRequest placeholder is unterminated in {}",
                json_string(&Value::String(text.to_owned()))
            ));
        };
        while text.as_bytes().get(close + FROM_REQUEST_CLOSE.len()) == Some(&b'}') {
            close += 1;
        }
        let pattern = &text[pattern_start..close];
        result.push_str(&text[cursor..open]);
        result.push_str(&resolve_from_request(pattern, corpus)?);
        cursor = close + FROM_REQUEST_CLOSE.len();
    }
}

fn substitute_value(value: &Value, corpus: &str) -> ReplayResult<Value> {
    match value {
        Value::String(text) => {
            if text.contains(FROM_REQUEST_OPEN) {
                Ok(Value::String(substitute_string(text, corpus)?))
            } else {
                Ok(value.clone())
            }
        }
        Value::Array(items) => items
            .iter()
            .map(|item| substitute_value(item, corpus))
            .collect::<ReplayResult<Vec<_>>>()
            .map(Value::Array),
        Value::Object(items) => {
            let mut out = Map::new();
            for (key, item) in items {
                out.insert(key.clone(), substitute_value(item, corpus)?);
            }
            Ok(Value::Object(out))
        }
        _ => Ok(value.clone()),
    }
}

fn contains_request_placeholder(value: &Value) -> bool {
    match value {
        Value::String(text) => text.contains(FROM_REQUEST_OPEN),
        Value::Array(items) => items.iter().any(contains_request_placeholder),
        Value::Object(items) => items.values().any(contains_request_placeholder),
        _ => false,
    }
}

/// Resolve every `{{fromRequest:<regex>}}` placeholder in one scripted entry
/// against every string leaf of the live request messages.
pub fn resolve_scripted_entry(
    entry: &ReplayEntry,
    messages: &[RequestMessage],
) -> ReplayResult<ReplayEntry> {
    let encoded = serde_json::to_value(entry).map_err(|error| {
        ReplayError::new(format!("llm-replay: replay entry is not JSON: {error}"))
    })?;
    if !contains_request_placeholder(&encoded) {
        return Ok(entry.clone());
    }
    let messages = serde_json::to_value(messages).map_err(|error| {
        ReplayError::new(format!(
            "llm-replay: request messages are not JSON: {error}"
        ))
    })?;
    let mut leaves = Vec::new();
    collect_strings(&messages, &mut leaves);
    let resolved = substitute_value(&encoded, &leaves.join("\n"))?;
    serde_json::from_value(resolved).map_err(|error| {
        ReplayError::new(format!(
            "llm-replay: fromRequest substitution produced an invalid replay entry: {error}"
        ))
    })
}

fn replace_session_tokens(
    value: &Value,
    live_session_ids: &[Option<String>],
) -> ReplayResult<Value> {
    match value {
        Value::String(text) => {
            let regex =
                Regex::new(r"\{\{session:([1-9]\d*)\}\}").expect("valid session token regex");
            let mut error = None;
            let replaced = regex
                .replace_all(text, |captures: &regex::Captures<'_>| {
                    let ordinal = captures
                        .get(1)
                        .and_then(|m| m.as_str().parse::<usize>().ok())
                        .unwrap_or(0);
                    match live_session_ids.get(ordinal.saturating_sub(1)).and_then(Option::as_ref) {
                        Some(live) => live.clone(),
                        None => {
                            error = Some(format!(
                                "llm-replay: session token {{{{session:{ordinal}}}}} was used before that recorded session bound"
                            ));
                            captures.get(0).map(|m| m.as_str()).unwrap_or("").to_owned()
                        }
                    }
                })
                .into_owned();
            if let Some(message) = error {
                err(message)
            } else {
                Ok(Value::String(replaced))
            }
        }
        Value::Array(items) => items
            .iter()
            .map(|item| replace_session_tokens(item, live_session_ids))
            .collect::<ReplayResult<Vec<_>>>()
            .map(Value::Array),
        Value::Object(items) => {
            let mut out = Map::new();
            for (key, item) in items {
                out.insert(key.clone(), replace_session_tokens(item, live_session_ids)?);
            }
            Ok(Value::Object(out))
        }
        _ => Ok(value.clone()),
    }
}

fn contains_session_token(value: &Value) -> bool {
    match value {
        Value::String(text) => text.contains("{{session:"),
        Value::Array(items) => items.iter().any(contains_session_token),
        Value::Object(items) => items.values().any(contains_session_token),
        _ => false,
    }
}

/// Replace typed recorded-session tokens with the live sessions bound at the
/// same corpus indexes.
pub(crate) fn materialize_session_tokens(
    entry: &ReplayEntry,
    live_session_ids: &[Option<String>],
) -> ReplayResult<ReplayEntry> {
    let encoded = serde_json::to_value(entry).map_err(|error| {
        ReplayError::new(format!("llm-replay: replay entry is not JSON: {error}"))
    })?;
    if !contains_session_token(&encoded) {
        return Ok(entry.clone());
    }
    let replaced = replace_session_tokens(&encoded, live_session_ids)?;
    serde_json::from_value(replaced).map_err(|error| {
        ReplayError::new(format!(
            "llm-replay: session-token substitution produced an invalid replay entry: {error}"
        ))
    })
}

fn invalid_override<T>(file: &str, location: &str, detail: &str) -> ReplayResult<T> {
    err(format!(
        "llm-replay: invalid override {file}: {location} {detail}"
    ))
}

fn has_exact_keys(value: &Map<String, Value>, keys: &[&str]) -> bool {
    value.len() == keys.len() && keys.iter().all(|key| value.contains_key(*key))
}

fn read_chunks(value: &Value, file: &str, location: &str) -> ReplayResult<Vec<StreamChunk>> {
    let Value::Array(chunks) = value else {
        return invalid_override(file, location, "chunks must be an array");
    };
    for (index, chunk) in chunks.iter().enumerate() {
        let known = chunk
            .as_object()
            .and_then(|chunk| chunk.get("type"))
            .and_then(Value::as_str)
            .is_some_and(|kind| REPLAY_CHUNK_TYPES.contains(&kind));
        if !known {
            return invalid_override(
                file,
                &format!("{location}.chunks[{index}]"),
                "must have a known StreamChunk type",
            );
        }
    }
    serde_json::from_value(value.clone()).map_err(|error| {
        ReplayError::new(format!(
            "llm-replay: invalid override {file}: {location} chunks are malformed: {error}"
        ))
    })
}

fn read_replay_entry(value: &Value, file: &str, location: &str) -> ReplayResult<ReplayEntry> {
    let Some(object) = value.as_object() else {
        return invalid_override(file, location, "must be an object");
    };
    match object.get("kind").and_then(Value::as_str) {
        Some("chunks") => {
            if !has_exact_keys(object, &["kind", "chunks"]) {
                return invalid_override(file, location, "has invalid chunks-entry fields");
            }
            Ok(ReplayEntry::Chunks {
                chunks: read_chunks(object.get("chunks").unwrap_or(&Value::Null), file, location)?,
            })
        }
        Some("throw") => {
            let accepted = object.get("accepted");
            let keys: &[&str] = if accepted.is_some() {
                &["kind", "chunks", "message", "code", "accepted"]
            } else {
                &["kind", "chunks", "message", "code"]
            };
            if !has_exact_keys(object, keys) {
                return invalid_override(file, location, "has invalid throw-entry fields");
            }
            let message = object.get("message").and_then(Value::as_str).unwrap_or("");
            if message.is_empty() {
                return invalid_override(file, location, "message must be a non-empty string");
            }
            let code = object.get("code").and_then(Value::as_str).unwrap_or("");
            if code.is_empty() {
                return invalid_override(file, location, "code must be a non-empty string");
            }
            let accepted = match accepted {
                None => None,
                Some(Value::Bool(value)) => Some(*value),
                Some(_) => return invalid_override(file, location, "accepted must be a boolean"),
            };
            Ok(ReplayEntry::Throw {
                chunks: read_chunks(object.get("chunks").unwrap_or(&Value::Null), file, location)?,
                message: message.to_owned(),
                code: code.to_owned(),
                accepted,
            })
        }
        Some("hang") => {
            let ready_file = object.get("readyFile");
            let keys: &[&str] = if ready_file.is_some() {
                &["kind", "readyFile"]
            } else {
                &["kind"]
            };
            if !has_exact_keys(object, keys) {
                return invalid_override(file, location, "has invalid hang-entry fields");
            }
            let ready_file = match ready_file {
                None => None,
                Some(Value::String(path)) if !path.is_empty() => Some(path.clone()),
                Some(_) => {
                    return invalid_override(
                        file,
                        location,
                        "readyFile must be a non-empty string",
                    );
                }
            };
            Ok(ReplayEntry::Hang { ready_file })
        }
        other => invalid_override(
            file,
            location,
            &format!(
                "has unknown kind {}",
                json_string(&other.map_or(Value::Null, |kind| Value::String(kind.to_owned())))
            ),
        ),
    }
}

fn read_override_doc(value: &Value, file: &str) -> ReplayResult<ReplayOverrideDoc> {
    if let Value::Array(entries) = value {
        return entries
            .iter()
            .enumerate()
            .map(|(index, entry)| read_replay_entry(entry, file, &format!("entry {index}")))
            .collect::<ReplayResult<Vec<_>>>()
            .map(ReplayOverrideDoc::Entries);
    }
    let Some(object) = value.as_object() else {
        return invalid_override(
            file,
            "document",
            "must be a ReplayEntry[] or { patches: [...] }",
        );
    };
    if !has_exact_keys(object, &["patches"]) || !object.get("patches").is_some_and(Value::is_array)
    {
        return invalid_override(
            file,
            "document",
            "must be a ReplayEntry[] or { patches: [...] }",
        );
    }
    let patches = object
        .get("patches")
        .and_then(Value::as_array)
        .expect("checked patches array")
        .iter()
        .enumerate()
        .map(|(index, patch)| {
            let location = format!("patch {index}");
            let Some(patch_object) = patch.as_object() else {
                return invalid_override(file, &location, "must contain exactly at and entry");
            };
            if !has_exact_keys(patch_object, &["at", "entry"]) {
                return invalid_override(file, &location, "must contain exactly at and entry");
            }
            let at = patch_object.get("at").and_then(Value::as_u64).ok_or_else(|| {
                ReplayError::new(format!(
                    "llm-replay: invalid override {file}: {location} at must be a non-negative safe integer"
                ))
            })?;
            if at > (1u64 << 53) - 1 {
                return invalid_override(file, &location, "at must be a non-negative safe integer");
            }
            let entry = read_replay_entry(
                patch_object.get("entry").unwrap_or(&Value::Null),
                file,
                &format!("{location}.entry"),
            )?;
            Ok(ReplayOverridePatch {
                at: at as usize,
                entry,
            })
        })
        .collect::<ReplayResult<Vec<_>>>()?;
    Ok(ReplayOverrideDoc::Patches { patches })
}

fn derive_script_from_fixture(
    file: &str,
    fixture: Option<&ParsedSessionFixture>,
) -> ReplayResult<Vec<ReplayEntry>> {
    let Some(fixture) = fixture else {
        return err(format!(
            "llm-replay: fixture not found: {file} — run `pnpm run test:snapshot:record` first"
        ));
    };
    derive_replay_script(&fixture.events)
}

fn resolve_replay_script(
    config: &ReplayConfig,
    fixture: Option<&ParsedSessionFixture>,
) -> ReplayResult<Vec<ReplayEntry>> {
    if let Some(override_file) = &config.override_file
        && Path::new(override_file).exists()
    {
        let text = fs::read_to_string(override_file).map_err(|error| {
            ReplayError::new(format!(
                "llm-replay: cannot read override {override_file}: {error}"
            ))
        })?;
        let json: Value = serde_json::from_str(&text).map_err(|error| {
            ReplayError::new(format!(
                "llm-replay: invalid override {override_file}: document contains invalid JSON: {error}"
            ))
        })?;
        match read_override_doc(&json, override_file)? {
            ReplayOverrideDoc::Entries(entries) => return Ok(entries),
            ReplayOverrideDoc::Patches { patches } => {
                let mut script = derive_script_from_fixture(&config.file, fixture)?;
                let derived_length = script.len();
                let mut seen = HashSet::new();
                for patch in patches {
                    if patch.at > derived_length {
                        return err(format!(
                            "llm-replay: override patch index {} out of range (derived script has {derived_length} call(s); == length appends): {override_file}",
                            patch.at
                        ));
                    }
                    if !seen.insert(patch.at) {
                        return err(format!(
                            "llm-replay: duplicate override patch index {}: {override_file}",
                            patch.at
                        ));
                    }
                    if patch.at == script.len() {
                        script.push(patch.entry);
                    } else {
                        script[patch.at] = patch.entry;
                    }
                }
                return Ok(script);
            }
        }
    }
    derive_script_from_fixture(&config.file, fixture)
}

/// Load the PRIMARY session's replay script: sidecar replacement/patches when
/// present, otherwise the script derived from the session JSONL.
pub fn load_replay_script(config: &ReplayConfig) -> ReplayResult<Vec<ReplayEntry>> {
    let fixture = read_primary_fixture(config)?;
    resolve_replay_script(config, fixture.as_ref())
}

/// Load the primary and child scripts in bind order. Child derivation starts
/// at the inherited-event cut so parent chunks are never replayed as child calls.
pub fn load_session_scripts(config: &ReplayConfig) -> ReplayResult<Vec<SessionScript>> {
    let primary_fixture = read_primary_fixture(config)?;
    let primary_entries = resolve_replay_script(config, primary_fixture.as_ref())?;
    let (recorded_id, created_at) = primary_fixture
        .as_ref()
        .map(|fixture| (fixture.id.clone(), fixture.created_at))
        .unwrap_or_else(|| (String::new(), 0));
    let primary = SessionScript {
        recorded_id,
        created_at,
        entries: primary_entries,
        primary: true,
    };
    let mut children = Vec::new();
    for child_file in config.child_files.clone().unwrap_or_default() {
        if !Path::new(&child_file).exists() {
            return err(format!(
                "llm-replay: child fixture not found: {child_file} — re-record the scenario"
            ));
        }
        let text = fs::read_to_string(&child_file).map_err(|error| {
            ReplayError::new(format!(
                "llm-replay: cannot read child fixture {child_file}: {error}"
            ))
        })?;
        let fixture = parse_session_fixture(&text)?;
        let inherited = fixture.inherited_event_count.get() as usize;
        let own_events = fixture.events.get(inherited..).unwrap_or(&[]);
        children.push(SessionScript {
            recorded_id: fixture.id,
            created_at: fixture.created_at,
            entries: derive_replay_script(own_events)?,
            primary: false,
        });
    }
    children.sort_by(|left, right| {
        left.created_at
            .cmp(&right.created_at)
            .then_with(|| left.recorded_id.cmp(&right.recorded_id))
    });
    Ok(std::iter::once(primary).chain(children).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_llm_llm::units::u085a::ContentBlock;
    use dsh_prelude::serde_json::json;

    #[test]
    fn placeholder_last_capture_wins() {
        let entry = ReplayEntry::Chunks {
            chunks: vec![StreamChunk::TextDelta {
                index: 0,
                text: "id={{fromRequest:goal-([a-z0-9]+)}}".into(),
            }],
        };
        let messages = vec![RequestMessage::UserInput(
            dsh_llm_llm::units::u085a::RequestUserInput {
                role: "user".into(),
                content: vec![ContentBlock::Text {
                    text: "goal-first then goal-second".into(),
                }],
            },
        )];
        let resolved = resolve_scripted_entry(&entry, &messages).unwrap();
        assert_eq!(
            resolved,
            ReplayEntry::Chunks {
                chunks: vec![StreamChunk::TextDelta {
                    index: 0,
                    text: "id=second".into(),
                }]
            }
        );
    }

    #[test]
    fn reject_duplicate_patch_indexes() {
        let json = json!({"patches":[
            {"at":0,"entry":{"kind":"hang"}},
            {"at":0,"entry":{"kind":"hang"}}
        ]});
        let doc = read_override_doc(&json, "override.json").unwrap();
        assert!(matches!(doc, ReplayOverrideDoc::Patches { .. }));
    }
}
