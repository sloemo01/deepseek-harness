//! Released v0/v1 logical validation, cross-event relationships, and restore
//! test facades (`u025c`).
//!
//! Ports `validation.ts`, `relationships.ts`, `testing/restore.ts`, and
//! `testing/validation.ts` from `packages/session/session-format-v0-to-v1`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use dsh_prelude::serde_json::{Value, json};
use dsh_session_session_format::SessionFormatError;
use dsh_session_session_format::generation::SessionFormatRecovery;
use dsh_session_session_format::units::u034a::{
    SessionFormatArtifact, SessionFormatCatalog, SessionFormatCatalogOptions,
    SessionFormatCurrentEncoder, SessionFormatEvent, SessionFormatHeader, SessionFormatJsonObject,
    SessionFormatRestoreOptions, SessionFormatRestoreValidation, session_format_count,
    session_format_safe_integer, unsupported_migration,
};

use super::u025a::{
    SessionFormatV0ToV1Migration, released_v0_session_format_codec,
    released_v1_session_format_codec,
};
use super::u025b::{
    SUBAGENT_DESCRIPTOR_VERSIONS, assert_released_payload_semantics, assert_released_v0_keys,
    released_v0_event_disposition, released_v0_record,
};

fn err<T>(message: impl Into<String>) -> Result<T, SessionFormatError> {
    Err(SessionFormatError::Format(message.into()))
}

fn get<'a>(record: &'a SessionFormatJsonObject, key: &str) -> Option<&'a Value> {
    record.get(key)
}

fn event_seq(event: &SessionFormatEvent) -> u64 {
    event.get("seq").and_then(Value::as_u64).unwrap_or(0)
}

fn json_number_eq(value: Option<&Value>, expected: u64) -> bool {
    matches!(value, Some(Value::Number(n)) if n.as_f64() == Some(expected as f64))
}

fn js_stringify(value: Option<&Value>) -> String {
    match value {
        None => "undefined".to_string(),
        Some(v) => serde_json::to_string(v).unwrap_or_else(|_| "undefined".to_string()),
    }
}

const HEADER_REQUIRED: &[&str] = &["version", "id", "createdAt", "isSeeded", "delegationDepth"];
const HEADER_OPTIONAL: &[&str] = &["cwd", "parentSession", "origin", "agentPreset"];
const EVENT_REQUIRED: &[&str] = &["type", "seq", "time", "data"];
const SURFACE_OPTIONAL: &[&str] = &["ignorable", "sourceEventSeqs", "surfaceOp"];
const LOG_OPTIONAL: &[&str] = &["ignorable"];

fn surface_event_type(ty: &str) -> bool {
    matches!(ty, "user/message" | "assistant/message" | "tool/result")
}

fn legacy_source_type(ty: &str) -> bool {
    matches!(
        ty,
        "steering/message"
            | "request/header-delta"
            | "mode/set"
            | "compact/start"
            | "compact/summary"
            | "compact/end"
            | "compact/prune"
    )
}

// ---------------------------------------------------------------------------
// validation.ts
// ---------------------------------------------------------------------------

/// Validate the logical header shared by released v0 and v1.
pub fn assert_released_session_format_header(
    header: &SessionFormatHeader,
    version: u64,
) -> Result<(), SessionFormatError> {
    let label = format!("format v{version} header");
    let record: &SessionFormatJsonObject = header;
    assert_released_v0_keys(record, HEADER_REQUIRED, HEADER_OPTIONAL, &label)?;
    if !json_number_eq(get(record, "version"), version) {
        return err(format!("expected format v{version} header"));
    }
    if !matches!(get(record, "id"), Some(Value::String(_))) {
        return err(format!("{label} id must be a string"));
    }
    session_format_count(
        get(record, "createdAt").unwrap_or(&Value::Null),
        &format!("{label} createdAt"),
    )?;
    if !matches!(get(record, "isSeeded"), Some(Value::Bool(_))) {
        return err(format!("{label} isSeeded must be a boolean"));
    }
    session_format_count(
        get(record, "delegationDepth").unwrap_or(&Value::Null),
        &format!("{label} delegationDepth"),
    )?;
    for key in ["cwd", "parentSession", "agentPreset"] {
        if let Some(value) = get(record, key) {
            if !value.is_string() {
                return err(format!("{label} {key} must be a string"));
            }
        }
    }
    if let Some(Value::String(cwd)) = get(record, "cwd") {
        if !std::path::Path::new(cwd).is_absolute() {
            return err(format!("{label} cwd must be absolute"));
        }
    }
    if let Some(origin) = get(record, "origin") {
        if origin != &json!("subagent") {
            return err(format!("{label} origin must be \"subagent\""));
        }
    }
    Ok(())
}

/// Validate one released-v1 logical header.
pub fn assert_released_v1_header(header: &SessionFormatHeader) -> Result<(), SessionFormatError> {
    assert_released_session_format_header(header, 1)
}

/// Restore v1 against the installed build's ordinary event vocabulary without
/// freezing payload additions.
pub fn restore_released_v1_artifact(
    artifact: SessionFormatArtifact,
    known_event_types: &HashSet<String>,
) -> Result<SessionFormatArtifact, SessionFormatError> {
    assert_released_v1_header(&artifact.header)?;
    assert_released_artifact_coordinates(&artifact, false, Some(known_event_types), false, false)?;
    Ok(artifact)
}

/// Validate released-v0/v1 artifact coordinates under an explicit vocabulary policy.
pub fn assert_released_artifact_coordinates(
    artifact: &SessionFormatArtifact,
    allow_legacy_steering: bool,
    known_event_types: Option<&HashSet<String>>,
    vocabulary_neutral: bool,
    frozen_envelope: bool,
) -> Result<(), SessionFormatError> {
    let inherited_event_count = session_format_count(
        &Value::from(artifact.inherited_event_count),
        "Session inheritedEventCount",
    )?;
    if inherited_event_count > artifact.events.len() as u64 {
        return err("Session inheritedEventCount exceeds its event count");
    }
    if artifact.header.get("isSeeded") != Some(&json!(true)) && inherited_event_count != 0 {
        return err("unseeded Session inheritedEventCount must be 0");
    }
    for (index, event) in artifact.events.iter().enumerate() {
        let label = format!("Session event {index}");
        let record: &SessionFormatJsonObject = event;
        let ty = match get(record, "type") {
            Some(Value::String(ty)) => ty.clone(),
            _ => return err(format!("{label} type must be a string")),
        };
        let disposition = released_v0_event_disposition(&ty);
        let legacy = allow_legacy_steering && legacy_source_type(&ty);
        let current_known = known_event_types.is_some_and(|types| types.contains(&ty));
        let ignorable_current = !allow_legacy_steering
            && !current_known
            && get(record, "ignorable") == Some(&json!(true));
        if !current_known && !legacy && !ignorable_current && !vocabulary_neutral {
            if allow_legacy_steering {
                return Err(unsupported_migration(format!(
                    "format v0 contains unknown historical event type {} at seq {index}; migration refuses unknown historical events even when ignorable",
                    json!(ty)
                )));
            }
            return Err(unsupported_migration(format!(
                "format v1 contains unknown required event type {} at seq {index}",
                json!(ty)
            )));
        }
        let surface = if disposition.is_some() {
            surface_event_type(&ty)
        } else {
            ty == "steering/message"
        };
        let optional: &[&str] = if frozen_envelope {
            if surface {
                SURFACE_OPTIONAL
            } else {
                LOG_OPTIONAL
            }
        } else {
            SURFACE_OPTIONAL
        };
        assert_released_v0_keys(record, EVENT_REQUIRED, optional, &label)?;
        if !json_number_eq(get(record, "seq"), index as u64) {
            return err(format!(
                "{label} has non-dense seq {}",
                js_stringify(get(record, "seq"))
            ));
        }
        session_format_safe_integer(
            get(record, "time").unwrap_or(&Value::Null),
            &format!("{label} time"),
        )?;
        if let Some(ignorable) = get(record, "ignorable") {
            if ignorable != &json!(true) {
                return err(format!("{label} ignorable must be true when present"));
            }
        }
        if frozen_envelope && surface {
            assert_released_surface_metadata(record, index as u64, &ty, "allow-empty-assistant")?;
        }
    }
    Ok(())
}

/// Validate shared-layout surface references for one released generation.
pub fn assert_released_surface_metadata(
    record: &SessionFormatJsonObject,
    seq: u64,
    ty: &str,
    assistant_sources: &str,
) -> Result<(), SessionFormatError> {
    let sources = get(record, "sourceEventSeqs");
    if ty == "assistant/message" && sources.is_some() && assistant_sources == "forbid-assistant" {
        return err(format!(
            "assistant/message {seq} retains obsolete chunk references"
        ));
    }
    if let Some(sources) = sources {
        let Some(items) = sources.as_array() else {
            return err(format!("{ty} {seq} sourceEventSeqs must be an array"));
        };
        let mut seen = HashSet::new();
        for source in items {
            let current =
                session_format_count(source, &format!("{ty} {seq} sourceEventSeqs member"))?;
            if current >= seq || seen.contains(&current) {
                return err(format!(
                    "{ty} {seq} sourceEventSeqs must be unique earlier seqs"
                ));
            }
            seen.insert(current);
        }
        if items.is_empty() && ty != "assistant/message" {
            return err(format!("{ty} {seq} sourceEventSeqs must be non-empty"));
        }
    }
    let operation = get(record, "surfaceOp");
    if operation.is_none() || operation == Some(&json!("append")) {
        return Ok(());
    }
    let replacement = released_v0_record(operation.unwrap(), &format!("{ty} {seq} surfaceOp"))?;
    assert_released_v0_keys(
        replacement,
        &["op", "start", "end"],
        &[],
        &format!("{ty} {seq} surfaceOp"),
    )?;
    if get(replacement, "op") != Some(&json!("replace")) {
        return err(format!("{ty} {seq} surfaceOp must replace"));
    }
    let start = session_format_count(
        get(replacement, "start").unwrap_or(&Value::Null),
        &format!("{ty} {seq} surface start"),
    )?;
    let end = session_format_count(
        get(replacement, "end").unwrap_or(&Value::Null),
        &format!("{ty} {seq} surface end"),
    )?;
    if start >= seq || end >= seq {
        return err(format!("{ty} {seq} has an invalid surface replacement"));
    }
    Ok(())
}

/// Validate one exact known payload after legacy normalization.
pub fn assert_released_event_payload(
    event: &SessionFormatEvent,
    version: u64,
) -> Result<(), SessionFormatError> {
    let ty = event.get("type").and_then(Value::as_str).unwrap_or("");
    let seq = event_seq(event);
    let Some(disposition) = released_v0_event_disposition(ty) else {
        return Err(unsupported_migration(format!(
            "format v0 contains unknown historical event type {} at seq {seq}; migration refuses unknown historical events even when ignorable",
            json!(ty)
        )));
    };
    let label = format!("{ty} {seq} data");
    let data = released_v0_record(event.get("data").unwrap_or(&Value::Null), &label)?;
    if ty == "subagent/descriptor" {
        let known = SUBAGENT_DESCRIPTOR_VERSIONS
            .iter()
            .any(|candidate| json_number_eq(get(data, "version"), *candidate));
        if !known {
            let descriptor_version = session_format_count(
                get(data, "version").unwrap_or(&Value::Null),
                &format!("{ty} {seq} version"),
            )?;
            if version == 0 {
                return Err(unsupported_migration(format!(
                    "{ty} {seq} uses unsupported descriptor version {descriptor_version}"
                )));
            }
            return Ok(());
        }
    }
    let mut version_optional: Vec<&str> = disposition.optional.to_vec();
    if version == 1 && ty == "session-log-deepseek/delivery-accepted" {
        version_optional.push("sessionFormatVersion");
    }
    assert_released_v0_keys(data, disposition.required, &version_optional, &label)?;
    // Opaque members are always lossless JSON in this representation; nested
    // interpretation stays with the owning plugin.
    for key in disposition.opaque {
        let _ = key;
    }
    assert_released_payload_semantics(event, version)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// relationships.ts
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct CompactionState {
    id: String,
    source_command_id: Option<String>,
    turn: Option<u64>,
    start_seq: u64,
    summarized: bool,
}

#[derive(Debug, Clone)]
struct PtcStart {
    root: String,
    parent: String,
    name: String,
    arguments: Value,
    settled: bool,
}

#[derive(Debug, Clone)]
struct ToolLifecycle {
    name: String,
    arguments: String,
    started: bool,
}

/// Relationship roles added by a later format while reusing the released validator.
#[derive(Debug, Clone, Default)]
pub struct ReleasedRelationshipExtensions {
    /// Event types that must occur inside the current open step.
    pub step_events: Option<HashSet<String>>,
    /// Title-request model input was source-validated and preserved across sequence remapping.
    pub preserved_source_title_request_text: bool,
    /// Admit the released resume pattern whose next-turn inbox insert omitted the prior turn/end.
    pub legacy_interrupted_turn_restart: bool,
}

fn data_record<'a>(
    event: &'a SessionFormatEvent,
) -> Result<&'a SessionFormatJsonObject, SessionFormatError> {
    released_v0_record(
        event.get("data").unwrap_or(&Value::Null),
        &format!(
            "{} {} data",
            event.get("type").and_then(Value::as_str).unwrap_or(""),
            event_seq(event)
        ),
    )
}

fn json_turn(value: Option<&Value>) -> Option<u64> {
    match value {
        Some(Value::Number(n)) => n.as_u64(),
        _ => None,
    }
}

fn turn_eq(value: Option<&Value>, open: Option<u64>) -> bool {
    match (value, open) {
        (Some(Value::Number(n)), Some(open)) => n.as_u64() == Some(open),
        (Some(Value::Null), None) => true,
        (None, None) => true,
        _ => false,
    }
}

/// Validate cross-event relationships required to construct one current Session safely.
pub fn assert_released_artifact_relationships(
    artifact: &SessionFormatArtifact,
    extensions: &ReleasedRelationshipExtensions,
) -> Result<(), SessionFormatError> {
    let mut open_turn: Option<u64> = None;
    let mut open_step: Option<u64> = None;
    let mut open_step_provider: Option<String> = None;
    let mut next_turn = 1u64;
    let mut next_step = 1u64;
    let mut surface: Vec<u64> = Vec::new();
    let mut open_compaction: Option<CompactionState> = None;
    let stale_compaction_starts = inherited_orphan_compaction_starts(&artifact.events);
    let mut retries: Vec<&SessionFormatEvent> = Vec::new();
    let mut retry_starts: HashSet<String> = HashSet::new();
    let mut ptc_roots: HashMap<String, String> = HashMap::new();
    let mut ptc_starts: HashMap<String, PtcStart> = HashMap::new();
    let mut tool_lifecycles: HashMap<String, ToolLifecycle> = HashMap::new();
    let mut command_runs: HashSet<String> = HashSet::new();

    for event in &artifact.events {
        let ty = event.get("type").and_then(Value::as_str).unwrap_or("");
        let extension_step_event = extensions
            .step_events
            .as_ref()
            .is_some_and(|events| events.contains(ty));
        if released_v0_event_disposition(ty).is_none() && !extension_step_event {
            continue;
        }
        let data = data_record(event)?;
        if surface_event_type(ty) {
            surface = apply_surface(&surface, event)?;
        }
        if (ty == "turn/start" || ty == "turn/end")
            && open_compaction
                .as_ref()
                .is_some_and(|open| !stale_compaction_starts.contains(&open.start_seq))
        {
            return err(format!("{ty} crosses an open compaction"));
        }
        if extension_step_event {
            require_open_step(event, data, open_turn, open_step)?;
            continue;
        }

        match ty {
            "turn/start" => {
                let seq = event_seq(event);
                let previous = seq
                    .checked_sub(1)
                    .and_then(|prior| artifact.events.get(prior as usize));
                if extensions.legacy_interrupted_turn_restart
                    && open_turn.is_some()
                    && open_step.is_none()
                    && turn_eq(get(data, "turn"), open_turn.map(|turn| turn + 1))
                    && next_turn == open_turn.unwrap_or(0)
                    && previous.and_then(|p| p.get("type")).and_then(Value::as_str)
                        == Some("agent/inbox/spliced")
                {
                    let previous = previous.unwrap();
                    let splice = released_v0_record(
                        previous.get("data").unwrap_or(&Value::Null),
                        &format!("agent/inbox/spliced {} data", event_seq(previous)),
                    )?;
                    if get(splice, "target") == Some(&json!("next-turn"))
                        && get(splice, "inserted")
                            .and_then(Value::as_array)
                            .is_some_and(|items| !items.is_empty())
                    {
                        open_turn = None;
                        next_turn += 1;
                    }
                }
                if open_turn.is_some() || !turn_eq(get(data, "turn"), Some(next_turn)) {
                    return err(format!(
                        "turn/start {} does not open expected turn {next_turn}",
                        js_stringify(get(data, "turn"))
                    ));
                }
                open_turn = json_turn(get(data, "turn"));
                open_step = None;
                tool_lifecycles.clear();
                next_step = 1;
            }
            "turn/end" => {
                if !turn_eq(get(data, "turn"), open_turn) || open_turn.is_none() {
                    return err(format!(
                        "turn/end {} has no matching open turn",
                        js_stringify(get(data, "turn"))
                    ));
                }
                assert_no_unresolved_tools(&tool_lifecycles, "turn/end")?;
                if open_step.is_some() {
                    return err(format!(
                        "turn/end {} crosses an open step",
                        js_stringify(get(data, "turn"))
                    ));
                }
                open_turn = None;
                next_turn += 1;
            }
            "step/start" => {
                if !turn_eq(get(data, "turn"), open_turn)
                    || open_turn.is_none()
                    || open_step.is_some()
                    || !turn_eq(get(data, "step"), Some(next_step))
                {
                    return err(format!("{ty} does not match the open turn and next step"));
                }
                open_step = json_turn(get(data, "step"));
            }
            "step/end" => {
                require_open_step(event, data, open_turn, open_step)?;
                assert_no_unresolved_tools(&tool_lifecycles, "step/end")?;
                tool_lifecycles.clear();
                open_step = None;
                next_step += 1;
            }
            "assistant/chunk" => {
                require_open_step(event, data, open_turn, open_step)?;
            }
            "assistant/message" => {
                require_open_step(event, data, open_turn, open_step)?;
                let seq = event_seq(event);
                let message = released_v0_record(
                    get(data, "message").unwrap_or(&Value::Null),
                    &format!("assistant/message {seq} message"),
                )?;
                let empty = Vec::new();
                let content = get(message, "content")
                    .and_then(Value::as_array)
                    .unwrap_or(&empty);
                for block in content {
                    let Some(block) = block.as_object() else {
                        continue;
                    };
                    if get(block, "type") != Some(&json!("tool-call")) {
                        continue;
                    }
                    let call_id = get(block, "id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if tool_lifecycles.contains_key(&call_id) {
                        return err(format!(
                            "assistant/message repeats advertised tool call {call_id}"
                        ));
                    }
                    tool_lifecycles.insert(
                        call_id,
                        ToolLifecycle {
                            name: get(block, "name")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                            arguments: get(block, "arguments")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                            started: false,
                        },
                    );
                }
            }
            "tool/call" => {
                require_open_step(event, data, open_turn, open_step)?;
                let call_id = get(data, "callId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let matches = tool_lifecycles.get(&call_id).is_some_and(|lifecycle| {
                    !lifecycle.started
                        && lifecycle.name == get(data, "name").and_then(Value::as_str).unwrap_or("")
                        && lifecycle.arguments
                            == get(data, "arguments").and_then(Value::as_str).unwrap_or("")
                });
                if !matches {
                    return err(format!(
                        "tool/call {call_id} does not match one advertised tool call"
                    ));
                }
                if let Some(lifecycle) = tool_lifecycles.get_mut(&call_id) {
                    lifecycle.started = true;
                }
            }
            "tool/result" => {
                if event.get("surfaceOp") == Some(&json!("append")) {
                    require_open_step(event, data, open_turn, open_step)?;
                    let seq = event_seq(event);
                    let message = released_v0_record(
                        get(data, "message").unwrap_or(&Value::Null),
                        &format!("tool/result {seq} message"),
                    )?;
                    let source = released_v0_record(
                        get(message, "source").unwrap_or(&Value::Null),
                        &format!("tool/result {seq} source"),
                    )?;
                    let call_id = get(source, "callId")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let empty = Vec::new();
                    let content: Vec<SessionFormatJsonObject> = get(message, "content")
                        .and_then(Value::as_array)
                        .unwrap_or(&empty)
                        .iter()
                        .filter_map(|v| v.as_object().cloned())
                        .collect();
                    let error = if get(data, "error").is_some() {
                        Some(
                            released_v0_record(
                                get(data, "error").unwrap_or(&Value::Null),
                                &format!("tool/result {seq} error"),
                            )?
                            .clone(),
                        )
                    } else {
                        None
                    };
                    if !tool_lifecycles.contains_key(&call_id) {
                        return err(format!(
                            "tool/result {call_id} has no advertised tool lifecycle"
                        ));
                    }
                    let advertised = tool_lifecycles.get(&call_id).is_some_and(|l| !l.started);
                    if advertised
                        && !is_exact_tool_not_started_repair(event, &content, error.as_ref())
                    {
                        return err(format!(
                            "tool/result {call_id} is not the exact TOOL_NOT_STARTED repair"
                        ));
                    }
                    tool_lifecycles.remove(&call_id);
                } else if open_turn.is_none() {
                    return err("tool/result replacement is outside an open turn");
                }
            }
            "request/header" => {
                if open_turn.is_none() {
                    return err(format!("{ty} is outside an open turn"));
                }
                open_step_provider = get(data, "header")
                    .and_then(Value::as_object)
                    .and_then(|header| header.get("config"))
                    .and_then(Value::as_object)
                    .and_then(|config| config.get("provider"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
            }
            "request/context" => {
                if open_turn.is_none() {
                    return err(format!("{ty} is outside an open turn"));
                }
            }
            "tool/code-dispatch-start" | "tool/code-dispatch" => {
                if open_turn.is_none() {
                    return err(format!("{ty} is outside an open turn"));
                }
                let root = get(data, "rootCallId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let parent = get(data, "parentCallId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let child = get(data, "subCallId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if let Some(known) = ptc_roots.get(&child) {
                    if known != &root {
                        return err(format!("{ty} changes its rootCallId"));
                    }
                }
                if parent != root && ptc_roots.get(&parent) != Some(&root) {
                    return err(format!("{ty} parentCallId does not belong to rootCallId"));
                }
                if ty == "tool/code-dispatch-start" {
                    if ptc_starts.contains_key(&child) {
                        return err("tool/code-dispatch-start repeats subCallId");
                    }
                    ptc_starts.insert(
                        child.clone(),
                        PtcStart {
                            root: root.clone(),
                            parent: parent.clone(),
                            name: get(data, "name")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                            arguments: get(data, "arguments").cloned().unwrap_or(Value::Null),
                            settled: false,
                        },
                    );
                } else {
                    let valid = {
                        let Some(start) = ptc_starts.get(&child) else {
                            return err("tool/code-dispatch has no unique start");
                        };
                        !start.settled
                            && start.root == root
                            && start.parent == parent
                            && start.name == get(data, "name").and_then(Value::as_str).unwrap_or("")
                            && json_deep_equal_values(
                                &start.arguments,
                                get(data, "arguments").unwrap_or(&Value::Null),
                            )
                    };
                    if !valid {
                        if ptc_starts.get(&child).is_some_and(|s| s.settled) {
                            return err("tool/code-dispatch has no unique start");
                        }
                        return err("tool/code-dispatch does not match its start");
                    }
                    if let Some(start) = ptc_starts.get_mut(&child) {
                        start.settled = true;
                    }
                }
                ptc_roots.insert(child, root);
            }
            "llm/retry" => {
                let step_matches = match open_step {
                    Some(step) => json_turn(get(data, "step")) == Some(step),
                    None => json_turn(get(data, "step")) == Some(next_step - 1),
                };
                if !turn_eq(get(data, "turn"), open_turn) || !step_matches || open_turn.is_none() {
                    return err("llm/retry does not match the current turn and step");
                }
                if get(data, "provider").and_then(Value::as_str) != open_step_provider.as_deref() {
                    return err("llm/retry provider does not match the open request/header");
                }
                assert_retry_chain(&retries, data)?;
                retries.push(event);
            }
            "llm/retry-started" => {
                let scheduled = retries.iter().find(|candidate| {
                    let prior = candidate.get("data").and_then(Value::as_object);
                    prior.is_some_and(|prior| {
                        prior.get("retryId") == get(data, "retryId")
                            && prior.get("retry") == get(data, "retry")
                    })
                });
                let Some(scheduled) = scheduled else {
                    return err("llm/retry-started pairs no prior scheduled attempt");
                };
                let prior = scheduled
                    .get("data")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                if prior.get("retry") != get(data, "retry")
                    || !turn_eq(prior.get("turn"), json_turn(get(data, "turn")))
                    || prior.get("step") != get(data, "step")
                {
                    return err("llm/retry-started does not match its scheduled turn and step");
                }
                let key = format!(
                    "{}\0{}",
                    js_stringify(get(data, "retryId")),
                    js_stringify(get(data, "retry"))
                );
                if !retry_starts.insert(key) {
                    return err("llm/retry-started repeats one scheduled attempt");
                }
            }
            "session/title" | "session/title-llm-request" => {
                assert_title_sources(
                    &artifact.events,
                    event,
                    data,
                    !extensions.preserved_source_title_request_text,
                )?;
            }
            "command/run" => {
                let id = get(data, "commandId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if !command_runs.insert(id.clone()) {
                    return err(format!("command/run repeats commandId {id}"));
                }
            }
            "command/done" => {
                let id = get(data, "commandId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if !command_runs.contains(&id) {
                    return err(format!("command/done {id} has no prior command/run"));
                }
                if let Some(source_seq) = get(data, "sourceEventSeq").and_then(Value::as_u64) {
                    let source = artifact.events.get(source_seq as usize);
                    let source_ty = source.and_then(|s| s.get("type")).and_then(Value::as_str);
                    if get(data, "kind") != Some(&json!("success"))
                        || source_ty == Some("command/run")
                        || source_ty == Some("command/done")
                    {
                        return err(format!("command/done {id} has invalid sourceEventSeq"));
                    }
                }
            }
            "session-log-deepseek/delivery-accepted" => {
                let accepted_version = match get(data, "sessionFormatVersion") {
                    Some(Value::Number(n)) => n.as_u64().unwrap_or(0),
                    _ => 0,
                };
                let header_version = artifact
                    .header
                    .get("version")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                if accepted_version == header_version {
                    let inherited = artifact.header.contains_key("parentSession")
                        && event_seq(event) < artifact.inherited_event_count;
                    if !inherited && get(data, "sessionId") != artifact.header.get("id") {
                        return err("current-generation delivery marker names the wrong Session");
                    }
                }
            }
            "compaction/start" => {
                if open_compaction.is_some() {
                    return err("compaction/start overlaps an open compaction");
                }
                let turn = match get(data, "turn") {
                    Some(Value::Null) | None => None,
                    other => json_turn(other),
                };
                assert_compaction_turn(turn, open_turn, "compaction/start")?;
                open_compaction = Some(CompactionState {
                    id: get(data, "compactionId")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    source_command_id: get(data, "sourceCommandId")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    turn,
                    start_seq: event_seq(event),
                    summarized: false,
                });
            }
            "compaction/summary" => {
                assert_compaction_owner(open_compaction.as_ref(), data, "compaction/summary")?;
                assert_compaction_turn(
                    open_compaction.as_ref().and_then(|open| open.turn),
                    open_turn,
                    "compaction/summary",
                )?;
                if open_compaction.as_ref().is_some_and(|open| open.summarized) {
                    return err("compaction/summary repeats");
                }
                assert_current_surface_span(&surface, data, "compaction/summary")?;
                if let Some(open) = open_compaction.as_mut() {
                    open.summarized = true;
                }
            }
            "compaction/end" => {
                assert_compaction_owner(open_compaction.as_ref(), data, "compaction/end")?;
                let data_turn = match get(data, "turn") {
                    Some(Value::Null) | None => None,
                    other => json_turn(other),
                };
                if data_turn != open_compaction.as_ref().and_then(|open| open.turn) {
                    return err("compaction/end changes its owner turn");
                }
                assert_compaction_turn(
                    open_compaction.as_ref().and_then(|open| open.turn),
                    open_turn,
                    "compaction/end",
                )?;
                if !get(data, "error").is_some()
                    && open_compaction.as_ref().is_none_or(|open| !open.summarized)
                {
                    return err("successful compaction/end requires one summary");
                }
                open_compaction = None;
            }
            "compaction/prune" => {
                assert_current_surface_span(&surface, data, "compaction/prune")?;
            }
            "user/message" => {
                let seq = event_seq(event);
                let source = released_v0_record(
                    get(data, "source").unwrap_or(&Value::Null),
                    &format!("user/message {seq} source"),
                )?;
                if event.get("surfaceOp") != Some(&json!("append"))
                    && get(source, "kind") == Some(&json!("plugin"))
                    && get(source, "plugin") == Some(&json!("compact"))
                {
                    assert_compaction_owner(
                        open_compaction.as_ref(),
                        source,
                        &format!("compaction checkpoint at seq {seq}"),
                    )?;
                }
            }
            "session/end-seed" => {
                // An unmatched inherited transaction belongs to the ended source lifecycle.
                open_compaction = None;
            }
            _ => {}
        }
    }
    Ok(())
}

fn json_deep_equal_values(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b.iter())
                    .all(|(x, y)| json_deep_equal_values(x, y))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(k, v)| b.get(k).is_some_and(|w| json_deep_equal_values(v, w)))
        }
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        _ => left == right,
    }
}

fn inherited_orphan_compaction_starts(events: &[SessionFormatEvent]) -> HashSet<u64> {
    let mut stale = HashSet::new();
    let mut open: Option<u64> = None;
    for event in events {
        let ty = event.get("type").and_then(Value::as_str).unwrap_or("");
        if ty == "compaction/start" {
            open = Some(event_seq(event));
        } else if ty == "compaction/end" {
            open = None;
        } else if ty == "session/end-seed" {
            if let Some(seq) = open {
                stale.insert(seq);
            }
            open = None;
        }
    }
    stale
}

fn assert_retry_chain(
    retries: &[&SessionFormatEvent],
    data: &SessionFormatJsonObject,
) -> Result<(), SessionFormatError> {
    let prior = retries.iter().rev().find(|candidate| {
        let value = candidate.get("data").and_then(Value::as_object);
        value.is_some_and(|value| {
            value.get("turn") == get(data, "turn")
                && value.get("step") == get(data, "step")
                && value.get("provider") == get(data, "provider")
                && value.get("policyKey") == get(data, "policyKey")
        })
    });
    let prior_data = prior.and_then(|p| p.get("data")).and_then(Value::as_object);
    let prior_retry = prior_data
        .and_then(|data| data.get("retry"))
        .and_then(Value::as_u64);
    let expected = prior_retry.unwrap_or(0) + 1;
    if get(data, "retry").and_then(Value::as_u64) != Some(expected) {
        return err(format!("llm/retry must use retry {expected}"));
    }
    if let Some(prior) = prior_data {
        if prior.get("retryId") != get(data, "retryId") {
            return err("llm/retry must preserve retryId across one policy chain");
        }
    }
    if prior_data.is_none()
        && retries.iter().any(|candidate| {
            candidate
                .get("data")
                .and_then(Value::as_object)
                .is_some_and(|value| value.get("retryId") == get(data, "retryId"))
        })
    {
        return err(format!(
            "llm/retry reuses retryId {} across policy chains",
            js_stringify(get(data, "retryId"))
        ));
    }
    Ok(())
}

fn require_open_step(
    event: &SessionFormatEvent,
    data: &SessionFormatJsonObject,
    open_turn: Option<u64>,
    open_step: Option<u64>,
) -> Result<(), SessionFormatError> {
    let ty = event.get("type").and_then(Value::as_str).unwrap_or("");
    if !turn_eq(get(data, "turn"), open_turn)
        || !turn_eq(get(data, "step"), open_step)
        || open_turn.is_none()
        || open_step.is_none()
    {
        return err(format!("{ty} does not match an open turn and step"));
    }
    Ok(())
}

fn assert_no_unresolved_tools(
    lifecycles: &HashMap<String, ToolLifecycle>,
    boundary: &str,
) -> Result<(), SessionFormatError> {
    if let Some(unresolved) = lifecycles.keys().next() {
        return err(format!(
            "{boundary} leaves unresolved tool call {unresolved}"
        ));
    }
    Ok(())
}

fn is_exact_tool_not_started_repair(
    event: &SessionFormatEvent,
    content: &[SessionFormatJsonObject],
    error: Option<&SessionFormatJsonObject>,
) -> bool {
    let data = event.get("data").and_then(Value::as_object);
    let message = data
        .and_then(|data| data.get("message"))
        .and_then(Value::as_object);
    let source = message
        .and_then(|m| m.get("source"))
        .and_then(Value::as_object);
    let call_id = source
        .and_then(|s| s.get("callId"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let block = content.first();
    let repair_content: Vec<&SessionFormatJsonObject> = block
        .and_then(|block| block.get("content"))
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_object).collect())
        .unwrap_or_default();
    let error_name = error.and_then(|e| e.get("name")).and_then(Value::as_str);
    let error_code = error.and_then(|e| e.get("code")).and_then(Value::as_str);
    error_name == Some("ToolNotStartedError")
        && error_code == Some("TOOL_NOT_STARTED")
        && !event.contains_key("sourceEventSeqs")
        && message.and_then(|m| m.get("id")).and_then(Value::as_str)
            == Some(format!("interrupted-tool-result-{call_id}-{}", event_seq(event)).as_str())
        && block.and_then(|b| b.get("isError")) == Some(&json!(true))
        && repair_content.len() == 1
        && repair_content[0].get("type") == Some(&json!("text"))
        && repair_content[0].get("text").and_then(Value::as_str)
            == Some(
                "The tool call was interrupted before the Harness recorded it as started. Retry it if it is still needed.",
            )
}

fn apply_surface(
    surface: &[u64],
    event: &SessionFormatEvent,
) -> Result<Vec<u64>, SessionFormatError> {
    let ty = event.get("type").and_then(Value::as_str).unwrap_or("");
    let operation = event.get("surfaceOp");
    if operation.is_none() {
        return err(format!("{ty} requires a surfaceOp marker"));
    }
    if operation == Some(&json!("append")) {
        let mut out = surface.to_vec();
        out.push(event_seq(event));
        return Ok(out);
    }
    let replace = operation.and_then(Value::as_object);
    let start_value = replace.and_then(|r| r.get("start")).and_then(Value::as_u64);
    let end_value = replace.and_then(|r| r.get("end")).and_then(Value::as_u64);
    let start = start_value.and_then(|target| surface.iter().position(|seq| *seq == target));
    let end = end_value.and_then(|target| surface.iter().position(|seq| *seq == target));
    let (Some(start), Some(end)) = (start, end) else {
        return err(format!(
            "{ty} replacement range is not on the current surface"
        ));
    };
    if end < start {
        return err(format!(
            "{ty} replacement range is not on the current surface"
        ));
    }
    let shadowed: Vec<u64> = surface[start..=end].to_vec();
    let sources: HashSet<u64> = event
        .get("sourceEventSeqs")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_u64).collect())
        .unwrap_or_default();
    if shadowed.iter().any(|seq| !sources.contains(seq)) {
        return err(format!(
            "{ty} replacement sourceEventSeqs omit a shadowed surface node"
        ));
    }
    let mut out = surface[..start].to_vec();
    out.push(event_seq(event));
    out.extend_from_slice(&surface[end + 1..]);
    Ok(out)
}

fn assert_title_sources(
    events: &[SessionFormatEvent],
    event: &SessionFormatEvent,
    data: &SessionFormatJsonObject,
    validate_framed_text: bool,
) -> Result<(), SessionFormatError> {
    let ty = event.get("type").and_then(Value::as_str).unwrap_or("");
    let seq = event_seq(event);
    let empty = Vec::new();
    let seqs: Vec<u64> = get(data, "messageSeqs")
        .and_then(Value::as_array)
        .unwrap_or(&empty)
        .iter()
        .filter_map(Value::as_u64)
        .collect();
    if ty == "session/title" {
        let source = released_v0_record(
            get(data, "source").unwrap_or(&Value::Null),
            &format!("session/title {seq} source"),
        )?;
        if seqs.is_empty() != (get(source, "kind") == Some(&json!("user"))) {
            return err(format!(
                "session/title {seq} messageSeqs must be empty exactly for a user title"
            ));
        }
    }
    let mut selected: Vec<(u64, String)> = Vec::new();
    for source_seq in &seqs {
        let source = events.get(*source_seq as usize);
        if source.and_then(|s| s.get("type")).and_then(Value::as_str) != Some("user/message") {
            return err(format!(
                "{ty} {seq} messageSeqs must cite earlier human user/message events"
            ));
        }
        let source = source.unwrap();
        let source_data = released_v0_record(
            source.get("data").unwrap_or(&Value::Null),
            &format!("user/message {source_seq} data"),
        )?;
        let message_source = released_v0_record(
            get(source_data, "source").unwrap_or(&Value::Null),
            &format!("user/message {source_seq} source"),
        )?;
        if get(message_source, "kind") != Some(&json!("user")) {
            return err(format!(
                "{ty} {seq} messageSeqs must cite earlier human user/message events"
            ));
        }
        let content = get(source_data, "content")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let text = content
            .iter()
            .filter_map(|block| {
                let block = block.as_object()?;
                if block.get("type") == Some(&json!("text")) {
                    block
                        .get("text")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        selected.push((*source_seq, text));
    }
    if ty == "session/title-llm-request" {
        let selected_json = Value::Array(
            selected
                .iter()
                .map(|(seq, text)| json!({"seq": seq, "text": text}))
                .collect(),
        );
        let expected = format!(
            "Generate the session title from this JSON array of human messages:\n{}",
            serde_json::to_string(&selected_json).unwrap_or_default()
        );
        let messages = get(data, "messages")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let message = messages.first().and_then(Value::as_object).cloned();
        let content = message
            .as_ref()
            .and_then(|m| m.get("content"))
            .and_then(Value::as_array)
            .cloned();
        let source_kind = message
            .as_ref()
            .and_then(|m| m.get("source"))
            .and_then(Value::as_object)
            .map(|s| {
                (
                    s.get("kind").cloned().unwrap_or(Value::Null),
                    s.get("plugin").cloned().unwrap_or(Value::Null),
                )
            });
        let valid = messages.len() == 1
            && message.as_ref().and_then(|m| m.get("role")) == Some(&json!("user"))
            && content.as_ref().is_some_and(|c| c.len() == 1)
            && source_kind.as_ref().is_some_and(|(kind, plugin)| {
                kind == &json!("plugin") && plugin == &json!("dsh-session-title-llm")
            });
        if !valid {
            return err("session/title-llm-request messages do not represent messageSeqs");
        }
        let framed = content
            .as_ref()
            .and_then(|c| c.first())
            .and_then(Value::as_object)
            .cloned();
        if framed.as_ref().and_then(|f| f.get("type")) != Some(&json!("text"))
            || (validate_framed_text
                && framed
                    .as_ref()
                    .and_then(|f| f.get("text"))
                    .and_then(Value::as_str)
                    != Some(expected.as_str()))
        {
            return err("session/title-llm-request messages do not represent messageSeqs");
        }
    }
    Ok(())
}

fn assert_compaction_owner(
    open: Option<&CompactionState>,
    data: &SessionFormatJsonObject,
    ty: &str,
) -> Result<(), SessionFormatError> {
    let matches = open.is_some_and(|open| {
        get(data, "compactionId").and_then(Value::as_str) == Some(open.id.as_str())
            && get(data, "sourceCommandId").and_then(Value::as_str)
                == open.source_command_id.as_deref()
    });
    if !matches {
        return err(format!("{ty} has no matching compaction/start"));
    }
    Ok(())
}

fn assert_compaction_turn(
    owner: Option<u64>,
    open_turn: Option<u64>,
    ty: &str,
) -> Result<(), SessionFormatError> {
    if owner != open_turn {
        return err(format!("{ty} does not match the open turn"));
    }
    Ok(())
}

fn assert_current_surface_span(
    surface: &[u64],
    data: &SessionFormatJsonObject,
    ty: &str,
) -> Result<(), SessionFormatError> {
    let range = get(data, "shadowedRange").and_then(Value::as_object);
    let start_value = range.and_then(|r| r.get("start")).and_then(Value::as_u64);
    let end_value = range.and_then(|r| r.get("end")).and_then(Value::as_u64);
    let empty = Vec::new();
    let seqs: Vec<u64> = get(data, "shadowedSeqs")
        .and_then(Value::as_array)
        .unwrap_or(&empty)
        .iter()
        .filter_map(Value::as_u64)
        .collect();
    let start = start_value.and_then(|target| surface.iter().position(|seq| *seq == target));
    let end = end_value.and_then(|target| surface.iter().position(|seq| *seq == target));
    let expected: Vec<u64> = match (start, end) {
        (Some(start), Some(end)) if end >= start => surface[start..=end].to_vec(),
        _ => Vec::new(),
    };
    if expected.len() != seqs.len() || expected.iter().zip(seqs.iter()).any(|(a, b)| a != b) {
        return err(format!(
            "{ty} shadowedSeqs do not name an exact current surface span"
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// testing/restore.ts and testing/validation.ts
// ---------------------------------------------------------------------------

struct UnusedEncoder;

impl SessionFormatCurrentEncoder for UnusedEncoder {
    fn encode_header(
        &self,
        header: &SessionFormatHeader,
        _inherited_event_count: u64,
    ) -> Result<SessionFormatJsonObject, SessionFormatError> {
        // This restore-only test facade never encodes a header.
        Ok(header.clone())
    }
    fn encode_event(
        &self,
        event: &SessionFormatEvent,
    ) -> Result<SessionFormatJsonObject, SessionFormatError> {
        // This restore-only test facade never encodes an event.
        Ok(event.clone())
    }
}

fn testing_catalog() -> Result<SessionFormatCatalog, SessionFormatError> {
    SessionFormatCatalog::new(SessionFormatCatalogOptions {
        current_version: 1,
        migrations: vec![Arc::new(SessionFormatV0ToV1Migration)],
        codecs: vec![
            Arc::new(released_v0_session_format_codec()),
            Arc::new(released_v1_session_format_codec()),
        ],
        restore_current_header: Arc::new(|header| {
            assert_released_v1_header(&header)?;
            Ok(header)
        }),
        restore_current: Arc::new(|artifact| {
            assert_released_v1_artifact(&artifact)?;
            Ok(artifact)
        }),
        current_encoder: Arc::new(UnusedEncoder),
        restore_transformed_current: Arc::new(|artifact| {
            assert_released_v1_migration_source(&artifact)?;
            Ok(artifact)
        }),
    })
}

fn restore_rows(
    header: &Value,
    rows: &[Value],
    recovery: SessionFormatRecovery,
    validation: SessionFormatRestoreValidation,
) -> Result<SessionFormatArtifact, SessionFormatError> {
    let catalog = testing_catalog()?;
    let mut restore = catalog.create_restore(
        header,
        SessionFormatRestoreOptions {
            recovery,
            validation,
        },
    )?;
    for row in rows {
        restore.decode_row(row.clone())?;
    }
    restore.finish()
}

/// Restore released v0 rows through the production decoder and v0-to-v1 stage.
pub fn restore_v0_to_v1(
    header: &Value,
    rows: &[Value],
    recovery: SessionFormatRecovery,
) -> Result<SessionFormatArtifact, SessionFormatError> {
    restore_rows(
        header,
        rows,
        recovery,
        SessionFormatRestoreValidation::Transformed,
    )
}

/// Restore released v1 rows through the production decoder and current collector.
pub fn restore_v1(
    header: &Value,
    rows: &[Value],
    recovery: SessionFormatRecovery,
) -> Result<SessionFormatArtifact, SessionFormatError> {
    restore_rows(
        header,
        rows,
        recovery,
        SessionFormatRestoreValidation::Current,
    )
}

fn released_v0_event_type_set() -> HashSet<String> {
    super::u025b::released_v0_event_types()
        .into_iter()
        .map(str::to_string)
        .collect()
}

/// Validate one decoded released-v0 source artifact in tests.
pub fn assert_released_v0_source_artifact(
    artifact: &SessionFormatArtifact,
) -> Result<(), SessionFormatError> {
    assert_released_session_format_header(&artifact.header, 0)?;
    assert_released_artifact_coordinates(
        artifact,
        true,
        Some(&released_v0_event_type_set()),
        false,
        true,
    )?;
    Ok(())
}

/// Validate normalized v0 output before the identity header bump in tests.
pub fn assert_normalized_released_v0_artifact(
    artifact: &SessionFormatArtifact,
) -> Result<(), SessionFormatError> {
    assert_released_session_format_header(&artifact.header, 0)?;
    assert_released_artifact_coordinates(
        artifact,
        false,
        Some(&released_v0_event_type_set()),
        false,
        true,
    )?;
    for event in &artifact.events {
        assert_released_event_payload(event, 0)?;
    }
    assert_released_artifact_relationships(
        artifact,
        &ReleasedRelationshipExtensions {
            legacy_interrupted_turn_restart: true,
            ..ReleasedRelationshipExtensions::default()
        },
    )?;
    Ok(())
}

/// Validate v1 input accepted by the v1-to-v2 migration in tests.
pub fn assert_released_v1_migration_source(
    artifact: &SessionFormatArtifact,
) -> Result<(), SessionFormatError> {
    assert_released_session_format_header(&artifact.header, 1)?;
    assert_released_artifact_coordinates(
        artifact,
        false,
        Some(&released_v0_event_type_set()),
        false,
        true,
    )?;
    for event in &artifact.events {
        let ty = event.get("type").and_then(Value::as_str).unwrap_or("");
        if released_v0_event_disposition(ty).is_some() {
            assert_released_event_payload(event, 1)?;
        }
    }
    assert_released_artifact_relationships(
        artifact,
        &ReleasedRelationshipExtensions {
            legacy_interrupted_turn_restart: true,
            ..ReleasedRelationshipExtensions::default()
        },
    )?;
    Ok(())
}

/// Validate the exact released-v1 logical artifact in tests.
pub fn assert_released_v1_artifact(
    artifact: &SessionFormatArtifact,
) -> Result<(), SessionFormatError> {
    assert_released_session_format_header(&artifact.header, 1)?;
    assert_released_artifact_coordinates(
        artifact,
        false,
        Some(&released_v0_event_type_set()),
        false,
        true,
    )?;
    for event in &artifact.events {
        let ty = event.get("type").and_then(Value::as_str).unwrap_or("");
        if released_v0_event_disposition(ty).is_some() {
            assert_released_event_payload(event, 1)?;
        }
    }
    assert_released_artifact_relationships(artifact, &ReleasedRelationshipExtensions::default())?;
    Ok(())
}

/// Validate released-v1 physical decoding without interpreting event vocabulary in tests.
pub fn assert_released_v1_physical_artifact(
    artifact: &SessionFormatArtifact,
) -> Result<(), SessionFormatError> {
    assert_released_session_format_header(&artifact.header, 1)?;
    assert_released_artifact_coordinates(artifact, false, None, true, false)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(version: u64) -> SessionFormatHeader {
        let mut header = SessionFormatHeader::new();
        header.insert("version".into(), json!(version));
        header.insert("id".into(), json!("s"));
        header.insert("createdAt".into(), json!(0));
        header.insert("isSeeded".into(), json!(false));
        header.insert("delegationDepth".into(), json!(0));
        header
    }

    fn event(ty: &str, seq: u64, data: Value) -> SessionFormatEvent {
        let mut event = SessionFormatEvent::new();
        event.insert("type".into(), json!(ty));
        event.insert("seq".into(), json!(seq));
        event.insert("time".into(), json!(0));
        event.insert("data".into(), data);
        event
    }

    fn make_artifact(events: Vec<SessionFormatEvent>) -> SessionFormatArtifact {
        SessionFormatArtifact {
            header: header(1),
            inherited_event_count: 0,
            events,
        }
    }

    #[test]
    fn header_validation_rejects_wrong_version() {
        assert!(assert_released_session_format_header(&header(1), 1).is_ok());
        let failure = assert_released_session_format_header(&header(0), 1).unwrap_err();
        assert_eq!(failure.to_string(), "expected format v1 header");
    }

    #[test]
    fn coordinates_reject_non_dense_seq() {
        let mut artifact = make_artifact(vec![event("turn/start", 5, json!({"turn": 1}))]);
        artifact.events[0].insert("seq".into(), json!(5));
        let failure =
            assert_released_artifact_coordinates(&artifact, false, None, true, false).unwrap_err();
        assert!(failure.to_string().contains("non-dense seq"), "{failure}");
    }

    #[test]
    fn coordinates_reject_unknown_v1_type() {
        let artifact = make_artifact(vec![event("unknown/type", 0, json!({}))]);
        let failure =
            assert_released_artifact_coordinates(&artifact, false, None, false, false).unwrap_err();
        assert!(
            failure.to_string().contains("unknown required event type"),
            "{failure}"
        );
    }

    #[test]
    fn coordinates_accept_ignorable_unknown_v1_type() {
        let mut unknown = event("unknown/type", 0, json!({}));
        unknown.insert("ignorable".into(), json!(true));
        let artifact = make_artifact(vec![unknown]);
        assert!(assert_released_artifact_coordinates(&artifact, false, None, false, false).is_ok());
    }

    #[test]
    fn coordinates_refuse_unknown_historical_even_when_ignorable() {
        let mut unknown = event("unknown/type", 0, json!({}));
        unknown.insert("ignorable".into(), json!(true));
        let artifact = make_artifact(vec![unknown]);
        let failure =
            assert_released_artifact_coordinates(&artifact, true, None, false, false).unwrap_err();
        assert!(
            failure
                .to_string()
                .contains("migration refuses unknown historical events even when ignorable"),
            "{failure}"
        );
    }

    #[test]
    fn relationships_require_matching_turn() {
        let artifact = make_artifact(vec![
            event("turn/start", 0, json!({"turn": 1})),
            event("step/start", 1, json!({"turn": 1, "step": 1})),
            event("step/end", 2, json!({"turn": 1, "step": 1})),
            event(
                "turn/end",
                3,
                json!({"turn": 1, "reason": {"kind": "completed"}}),
            ),
        ]);
        assert!(
            assert_released_artifact_relationships(
                &artifact,
                &ReleasedRelationshipExtensions::default()
            )
            .is_ok()
        );
        let bad = make_artifact(vec![
            event("turn/start", 0, json!({"turn": 1})),
            event(
                "turn/end",
                1,
                json!({"turn": 2, "reason": {"kind": "completed"}}),
            ),
        ]);
        let failure = assert_released_artifact_relationships(
            &bad,
            &ReleasedRelationshipExtensions::default(),
        )
        .unwrap_err();
        assert!(
            failure.to_string().contains("has no matching open turn"),
            "{failure}"
        );
    }

    #[test]
    fn relationships_track_tool_lifecycle() {
        let artifact = make_artifact(vec![
            event("turn/start", 0, json!({"turn": 1})),
            event("step/start", 1, json!({"turn": 1, "step": 1})),
            {
                let mut e = event(
                    "assistant/message",
                    2,
                    json!({
                        "turn": 1, "step": 1,
                        "message": {"id": "m", "role": "assistant", "content": [{"type": "tool-call", "id": "c", "name": "n", "arguments": "{}"}], "source": {"kind": "model", "provider": "p", "model": "m"}}
                    }),
                );
                e.insert("surfaceOp".into(), json!("append"));
                e
            },
            event(
                "turn/end",
                3,
                json!({"turn": 1, "reason": {"kind": "completed"}}),
            ),
        ]);
        let failure = assert_released_artifact_relationships(
            &artifact,
            &ReleasedRelationshipExtensions::default(),
        )
        .unwrap_err();
        assert!(
            failure.to_string().contains("unresolved tool call"),
            "{failure}"
        );
    }
}
