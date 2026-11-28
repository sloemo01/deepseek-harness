//! Session header, seed-event, and inherited-cut validation.
//!
//! Ported from `packages/core/session/src/validation.ts`. Inputs at this
//! persistence/construction boundary are raw JSON values so envelope-key,
//! numeric-shape, role/source, system-section, and inherited-cut failures keep
//! the exact TypeScript ordering and text. Embedding/replaying Assistant streams
//! is intentionally outside this validator, as in the source.

use std::time::{SystemTime, UNIX_EPOCH};

use dsh_core::events::EventEnvelope;
use dsh_core::ids::{MAX_SAFE_INTEGER, SessionId, SessionLogOffset, SessionSeq};
use dsh_prelude::serde_json::{Map, Value, json};

use crate::units::u023b::surface::{
    SharedMessageProjection, SharedSessionLog, SurfaceManager, shared_message_projections,
    shared_session_log, validate_session_event_data,
};
use crate::units::u023b::types::{
    SESSION_FORMAT_VERSION, SessionHeader, SessionHeaderMeta, SessionSeedEventState,
};

/// Construction mode: borrowed events are copied like `Session.create`; event
/// states adopt them like `Session.fromRestore`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionSeedMode {
    Snapshot,
    Detached,
    SharedFrozen,
}

impl SessionSeedMode {
    pub fn is_snapshot(self) -> bool {
        self == Self::Snapshot
    }
}

impl From<SessionSeedEventState> for SessionSeedMode {
    fn from(value: SessionSeedEventState) -> Self {
        match value {
            SessionSeedEventState::Detached => Self::Detached,
            SessionSeedEventState::SharedFrozen => Self::SharedFrozen,
        }
    }
}

fn js_string(value: Option<&Value>) -> String {
    match value {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::Bool(v)) => v.to_string(),
        Some(Value::Number(v)) => {
            if let Some(number) = v.as_f64()
                && number == 0.0
            {
                "0".into()
            } else if let Some(number) = v.as_f64()
                && number.fract() == 0.0
                && number.abs() < 1e21
            {
                format!("{number:.0}")
            } else {
                v.to_string()
            }
        }
        Some(Value::String(v)) => v.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| match item {
                Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {
                    js_string(Some(item))
                }
                Value::Array(_) | Value::Object(_) => String::new(),
            })
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Object(_)) => "[object Object]".into(),
    }
}

fn safe_integer(value: &Value) -> Option<f64> {
    let number = value.as_f64()?;
    (number.is_finite() && number.fract() == 0.0 && number.abs() <= MAX_SAFE_INTEGER as f64)
        .then_some(number)
}

fn json_u64(value: &Value) -> Option<u64> {
    if let Some(integer) = value.as_u64() {
        return Some(integer);
    }
    let number = value.as_f64()?;
    (number.is_finite() && number.fract() == 0.0 && number >= 0.0 && number <= u64::MAX as f64)
        .then_some(number as u64)
}

fn non_negative_safe_integer(value: &Value) -> bool {
    safe_integer(value).is_some_and(|number| number >= 0.0)
}

fn non_negative_safe_integer_without_negative_zero(value: &Value) -> bool {
    safe_integer(value)
        .is_some_and(|number| number >= 0.0 && !(number == 0.0 && number.is_sign_negative()))
}

fn object(value: &Value) -> Option<&Map<String, Value>> {
    value.as_object()
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(MAX_SAFE_INTEGER as u128) as u64
}

/// Validate and freeze one detached creation header in place.
fn validate_session_header(id: &SessionId, input: &Value) -> Result<SessionHeader, String> {
    let Some(record) = object(input) else {
        return Err("session header is not a plain JSON record".into());
    };
    if record.contains_key("seedLength") {
        return Err("session header has invalid field \"seedLength\"".into());
    }
    let version = record.get("version");
    if version.and_then(json_u64) != Some(u64::from(SESSION_FORMAT_VERSION)) {
        return Err(format!(
            "session header version must be {SESSION_FORMAT_VERSION}, got {}",
            js_string(version)
        ));
    }
    if record.get("id").and_then(Value::as_str) != Some(id.as_str()) {
        return Err(format!(
            "session header id \"{}\" does not match session id \"{}\"",
            js_string(record.get("id")),
            id.as_str()
        ));
    }
    if !record
        .get("createdAt")
        .is_some_and(non_negative_safe_integer)
    {
        return Err("session header createdAt must be a non-negative safe integer".into());
    }
    if let Some(cwd) = record.get("cwd") {
        let Some(cwd) = cwd.as_str() else {
            return Err("session header cwd must be a string".into());
        };
        if !std::path::Path::new(cwd).is_absolute() {
            return Err(format!(
                "session header cwd must be an absolute path, got \"{cwd}\""
            ));
        }
    }
    if let Some(parent) = record.get("parentSession")
        && !parent.is_string()
    {
        return Err("session header parentSession must be a string".into());
    }
    if !record.get("isSeeded").is_some_and(Value::is_boolean) {
        return Err("session header isSeeded must be a boolean".into());
    }
    if let Some(origin) = record.get("origin")
        && origin.as_str() != Some("subagent")
    {
        return Err("session header origin must be \"subagent\"".into());
    }
    if let Some(depth) = record.get("delegationDepth")
        && !non_negative_safe_integer(depth)
    {
        return Err("session header delegationDepth must be a non-negative safe integer".into());
    }
    if let Some(preset) = record.get("agentPreset")
        && !preset.is_string()
    {
        return Err("session header agentPreset must be a string".into());
    }

    let mut extra = Map::new();
    for (key, value) in record {
        if !matches!(
            key.as_str(),
            "version"
                | "id"
                | "createdAt"
                | "cwd"
                | "parentSession"
                | "isSeeded"
                | "origin"
                | "delegationDepth"
                | "agentPreset"
        ) {
            extra.insert(key.clone(), value.clone());
        }
    }
    Ok(SessionHeader {
        version: SESSION_FORMAT_VERSION,
        id: id.clone(),
        created_at: record.get("createdAt").and_then(json_u64).unwrap_or(0),
        cwd: record.get("cwd").and_then(Value::as_str).map(str::to_owned),
        parent_session: record
            .get("parentSession")
            .and_then(Value::as_str)
            .map(SessionId::from),
        is_seeded: record
            .get("isSeeded")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        origin: record
            .get("origin")
            .and_then(Value::as_str)
            .map(str::to_owned),
        delegation_depth: record.get("delegationDepth").and_then(json_u64),
        agent_preset: record
            .get("agentPreset")
            .and_then(Value::as_str)
            .map(str::to_owned),
        extra,
    })
}

/// Validate one exclusively owned persistence header.
pub fn validate_restored_session_header(
    id: &SessionId,
    input: &Value,
) -> Result<SessionHeader, String> {
    validate_session_header(id, input)
}

/// Serialize a typed header back to its exact JSON storage object.
pub fn session_header_to_value(header: &SessionHeader) -> Value {
    let mut object = header.extra.clone();
    object.insert("version".into(), json!(header.version));
    object.insert("id".into(), json!(header.id.as_str()));
    object.insert("createdAt".into(), json!(header.created_at));
    if let Some(cwd) = &header.cwd {
        object.insert("cwd".into(), json!(cwd));
    }
    if let Some(parent) = &header.parent_session {
        object.insert("parentSession".into(), json!(parent.as_str()));
    }
    object.insert("isSeeded".into(), json!(header.is_seeded));
    if let Some(origin) = &header.origin {
        object.insert("origin".into(), json!(origin));
    }
    if let Some(depth) = header.delegation_depth {
        object.insert("delegationDepth".into(), json!(depth));
    }
    if let Some(preset) = &header.agent_preset {
        object.insert("agentPreset".into(), json!(preset));
    }
    Value::Object(object)
}

/// Detach, validate, and freeze the creation metadata published by a session.
pub fn snapshot_session_header(
    id: &SessionId,
    source: Option<&Value>,
) -> Result<SessionHeader, String> {
    let input = match source {
        Some(source) => source.clone(),
        None => json!({
            "version": SESSION_FORMAT_VERSION,
            "id": id.as_str(),
            "createdAt": now_millis(),
            "isSeeded": false,
        }),
    };
    validate_session_header(id, &input)
}

fn has_provider_model(value: &Value) -> bool {
    value.as_object().is_some_and(|pair| {
        pair.get("provider")
            .and_then(Value::as_str)
            .is_some_and(|v| !v.is_empty())
            && pair
                .get("model")
                .and_then(Value::as_str)
                .is_some_and(|v| !v.is_empty())
    })
}

fn assert_adapter_defaults(
    value: Option<&Value>,
    config: &Map<String, Value>,
    index: usize,
) -> Result<(), String> {
    let Some(value) = value else { return Ok(()) };
    let Some(defaults) = value.as_object() else {
        return Err(format!(
            "seed request/header at index {index} has invalid adapterDefaults"
        ));
    };
    let invalid_key = defaults
        .keys()
        .any(|key| key != "reasoningEffort" && key != "maxTokens");
    let invalid_marker = defaults.values().any(|marker| marker != &Value::Bool(true));
    let missing_reasoning = defaults.get("reasoningEffort") == Some(&Value::Bool(true))
        && !config.contains_key("reasoningEffort");
    let missing_tokens =
        defaults.get("maxTokens") == Some(&Value::Bool(true)) && !config.contains_key("maxTokens");
    if invalid_key || invalid_marker || missing_reasoning || missing_tokens {
        return Err(format!(
            "seed request/header at index {index} has invalid adapterDefaults"
        ));
    }
    Ok(())
}

fn is_message_event_type(kind: &str) -> bool {
    matches!(
        kind,
        "developer/message"
            | "system/message"
            | "user/message"
            | "assistant/message"
            | "tool/result"
    )
}

fn expected_message_role(kind: &str) -> Option<&'static str> {
    match kind {
        "system/message" => Some("system"),
        "developer/message" => Some("developer"),
        "user/message" => Some("user"),
        "assistant/message" => Some("assistant"),
        "tool/result" => Some("tool"),
        _ => None,
    }
}

fn assert_system_section_metadata(
    source_record: &Map<String, Value>,
    content: Option<&Value>,
    subject: &str,
) -> Result<(), String> {
    for marker in ["complete", "reset"] {
        if let Some(value) = source_record.get(marker)
            && value != &Value::Bool(true)
        {
            return Err(format!(
                "{subject} has invalid {marker} system prompt marker"
            ));
        }
    }
    let Some(sections) = source_record.get("sections") else {
        if source_record.contains_key("reset") {
            return Err(format!("{subject} requires system section attribution"));
        }
        return Ok(());
    };
    let Some(sections) = sections.as_array() else {
        return Err(format!("{subject} has invalid system section attribution"));
    };
    let Some(content) = content.and_then(Value::as_array) else {
        return Err(format!("{subject} has invalid system section attribution"));
    };
    if content.iter().any(|block| {
        block.get("type").and_then(Value::as_str) != Some("text")
            || !block.get("text").is_some_and(Value::is_string)
    }) {
        return Err(format!("{subject} has invalid system section attribution"));
    }
    let mut names = std::collections::HashSet::new();
    let mut indices = std::collections::HashSet::new();
    for section in sections {
        let Some(section) = section.as_object() else {
            return Err(format!("{subject} has invalid system section attribution"));
        };
        let Some(name) = section.get("name").and_then(Value::as_str) else {
            return Err(format!("{subject} has invalid system section attribution"));
        };
        if name.is_empty() {
            return Err(format!("{subject} has invalid system section attribution"));
        }
        let state = section.get("state").and_then(Value::as_str);
        if state != Some("active") && state != Some("retired") {
            return Err(format!("{subject} has invalid system section attribution"));
        }
        if state == Some("active")
            && !section
                .get("order")
                .is_some_and(|order| order.as_f64().is_some_and(f64::is_finite))
        {
            return Err(format!("{subject} has invalid system section attribution"));
        }
        let content_index = section.get("contentIndex");
        if state == Some("retired") && content_index.is_some() {
            return Err(format!("{subject} has invalid system section attribution"));
        }
        let mut references = Vec::new();
        if state == Some("active") {
            references.push(content_index.cloned().unwrap_or(Value::Null));
        }
        if let Some(notice_index) = section.get("noticeIndex") {
            let Some(notices) = notice_index.as_array() else {
                return Err(format!("{subject} has invalid system section attribution"));
            };
            references.extend(notices.iter().cloned());
        }
        if !names.insert(name.to_owned()) {
            return Err(format!("{subject} has invalid system section attribution"));
        }
        for index in references {
            let valid = safe_integer(&index)
                .is_some_and(|number| number >= 0.0 && (number as usize) < content.len());
            if !valid {
                return Err(format!("{subject} has invalid system section attribution"));
            }
            let index = index
                .as_u64()
                .unwrap_or(index.as_f64().unwrap_or(0.0) as u64);
            if !indices.insert(index) {
                return Err(format!("{subject} has invalid system section attribution"));
            }
        }
    }
    Ok(())
}

/// Validate only the event-specific invariants needed to safely replay a message.
pub fn assert_message_event_shape(event: &Map<String, Value>, subject: &str) -> Result<(), String> {
    let Some(kind) = event.get("type").and_then(Value::as_str) else {
        return Ok(());
    };
    if !is_message_event_type(kind) {
        return Ok(());
    }
    let data = event.get("data").and_then(Value::as_object);
    let message = if kind == "user/message" {
        data
    } else {
        data.and_then(|record| record.get("message"))
            .and_then(Value::as_object)
    };
    let Some(message) = message else {
        return Err(format!("{subject} lacks an identified message"));
    };
    if !message
        .get("id")
        .and_then(Value::as_str)
        .is_some_and(|id| !id.is_empty())
    {
        return Err(format!("{subject} lacks an identified message"));
    }
    let expected_role = expected_message_role(kind).expect("message event type");
    if message.get("role").and_then(Value::as_str) != Some(expected_role) {
        return Err(format!(
            "{subject} message must have role \"{expected_role}\""
        ));
    }
    let Some(source) = message.get("source").and_then(Value::as_object) else {
        return Err(format!("{subject} message has invalid source"));
    };
    if !source
        .get("kind")
        .and_then(Value::as_str)
        .is_some_and(|kind| !kind.is_empty())
    {
        return Err(format!("{subject} message has invalid source"));
    }
    if !message.get("content").is_some_and(Value::is_array) {
        return Err(format!("{subject} message has invalid content"));
    }
    if kind == "system/message" {
        if source.get("kind").and_then(Value::as_str) != Some("system-prompt") {
            return Err(format!("{subject} message must have system-prompt source"));
        }
        return assert_system_section_metadata(source, message.get("content"), subject);
    }
    if kind == "assistant/message" {
        if source.get("kind").and_then(Value::as_str) != Some("model")
            || !has_provider_model(&Value::Object(source.clone()))
        {
            return Err(format!("{subject} message must have model source"));
        }
        return Ok(());
    }
    if kind != "tool/result" {
        return Ok(());
    }
    if source.get("kind").and_then(Value::as_str) != Some("tool")
        || !source
            .get("callId")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty())
    {
        return Err(format!("{subject} message must have tool source"));
    }
    if message.get("toolCallId") != source.get("callId") {
        return Err(format!("{subject} message has mismatched tool call ids"));
    }
    Ok(())
}

fn assert_assistant_settlement_shape(
    data: Option<&Map<String, Value>>,
    kind: &str,
    index: usize,
) -> Result<(), String> {
    let valid = data.is_some_and(|data| {
        data.get("turn")
            .is_some_and(non_negative_safe_integer_without_negative_zero)
            && data
                .get("step")
                .is_some_and(non_negative_safe_integer_without_negative_zero)
            && data.get("stream").is_some_and(Value::is_array)
    });
    if !valid {
        return Err(format!(
            "seed {kind} at index {index} has invalid settlement fields"
        ));
    }
    Ok(())
}

/// Reject obsolete request headers and malformed messages at the seed/load boundary.
fn assert_current_llm_shape(event: &Map<String, Value>, index: usize) -> Result<(), String> {
    let kind = event.get("type").and_then(Value::as_str).unwrap_or("");
    let record = event.get("data").and_then(Value::as_object);
    if kind == "request/header" {
        let header = record
            .and_then(|record| record.get("header"))
            .and_then(Value::as_object);
        let config = header
            .and_then(|header| header.get("config"))
            .cloned()
            .unwrap_or(Value::Null);
        if !has_provider_model(&config) {
            return Err(format!(
                "seed request/header at index {index} lacks provider/model"
            ));
        }
        let config_record = config.as_object().expect("provider/model implies object");
        if let Some(effort) = config_record.get("reasoningEffort")
            && !effort.as_str().is_some_and(|value| !value.is_empty())
        {
            return Err(format!(
                "seed request/header at index {index} has an invalid reasoningEffort"
            ));
        }
        assert_adapter_defaults(
            header.and_then(|header| header.get("adapterDefaults")),
            config_record,
            index,
        )?;
        let reason = record
            .and_then(|record| record.get("reason"))
            .and_then(Value::as_str);
        if !matches!(reason, Some("initial" | "resume" | "change" | "series")) {
            return Err(format!(
                "seed request/header at index {index} has an invalid reason"
            ));
        }
        if let Some(starts_series) = record.and_then(|record| record.get("startsSeries"))
            && starts_series != &Value::Bool(true)
        {
            return Err(format!(
                "seed request/header at index {index} has an invalid startsSeries marker"
            ));
        }
    }
    if kind == "assistant/attempt" {
        return assert_assistant_settlement_shape(record, kind, index);
    }
    if !is_message_event_type(kind) {
        return Ok(());
    }
    assert_message_event_shape(event, &format!("seed {kind} at index {index}"))?;
    if kind == "assistant/message" {
        assert_assistant_settlement_shape(record, kind, index)?;
    }
    Ok(())
}

/// Validate the fixed event envelope after one-pass JSON materialization.
fn assert_session_event_envelope(value: &Value, index: usize) -> Result<(), String> {
    let Some(event) = value.as_object() else {
        return Err(format!(
            "seed event at index {index} has an invalid event envelope"
        ));
    };
    for key in event.keys() {
        if !matches!(
            key.as_str(),
            "type" | "seq" | "time" | "data" | "surfaceOp" | "sourceEventSeqs" | "ignorable"
        ) {
            return Err(format!(
                "seed event at index {index} has an invalid event envelope"
            ));
        }
    }
    let kind = event.get("type").and_then(Value::as_str);
    let seq = event.get("seq");
    let time = event.get("time");
    let valid_fixed = kind.is_some()
        && seq.is_some_and(non_negative_safe_integer)
        && seq
            .and_then(Value::as_f64)
            .is_none_or(|seq| !(seq == 0.0 && seq.is_sign_negative()))
        && time.is_some_and(|time| safe_integer(time).is_some())
        && event.contains_key("data")
        && event
            .get("ignorable")
            .is_none_or(|ignorable| ignorable == &Value::Bool(true));
    if !valid_fixed {
        return Err(format!(
            "seed event at index {index} has an invalid event envelope"
        ));
    }
    let kind = kind.expect("validated");
    validate_session_event_data(
        kind,
        event.get("data").unwrap_or(&Value::Null),
        &format!("seed {kind} at index {index}"),
    )?;
    if matches!(
        kind,
        "request/header"
            | "developer/message"
            | "system/message"
            | "user/message"
            | "assistant/attempt"
            | "assistant/message"
            | "tool/result"
    ) {
        assert_current_llm_shape(event, index)?;
    }
    Ok(())
}

fn materialize_event(value: &Value) -> Result<EventEnvelope, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "event is not an object".to_owned())?;
    let seq = object
        .get("seq")
        .and_then(json_u64)
        .and_then(|seq| SessionSeq::try_from(seq).ok())
        .ok_or_else(|| "event seq is invalid".to_owned())?;
    let time = object
        .get("time")
        .and_then(Value::as_f64)
        .ok_or_else(|| "event time is invalid".to_owned())? as i64;
    Ok(EventEnvelope {
        kind: object
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| "event type is invalid".to_owned())?
            .to_owned(),
        seq,
        time,
        data: object.get("data").cloned().unwrap_or(Value::Null),
        ignorable: object.get("ignorable").and_then(Value::as_bool),
        surface_op: object.get("surfaceOp").cloned(),
        source_event_seqs: object.get("sourceEventSeqs").cloned(),
    })
}

/// Validate one seed event's lossless JSON form, envelope, and position.
pub fn validate_seed_event(
    source: &Value,
    index: usize,
    mode: SessionSeedMode,
) -> Result<EventEnvelope, String> {
    // `Value` is already the lossless JSON domain in Rust. Snapshot mode is a
    // deep copy; adopted modes reuse the same immutable value representation.
    let snapshot = source.clone();
    assert_session_event_envelope(&snapshot, index)?;
    let event = materialize_event(&snapshot)
        .map_err(|_| format!("seed event at index {index} has an invalid event envelope"))?;
    if event.seq.get() != index as u64 {
        return Err(format!(
            "seed event at index {index} has seq {} (expected {index}); seed must be contiguous from 0",
            event.seq.get()
        ));
    }
    let _ = mode;
    Ok(event)
}

/// Admit one validated seed event through the surface transition.
pub fn replay_surface_event(
    event: &EventEnvelope,
    index: usize,
    surface: &mut SurfaceManager,
) -> Result<(), String> {
    surface
        .validate_next(event)
        .map_err(|error| format!("invalid seed event at index {index}: {error}"))
}

/// Validate seed events in order and push each accepted event into `log`.
pub fn accept_seed_events(
    seed: &[Value],
    mode: SessionSeedMode,
    log: &SharedSessionLog,
    surface: &mut SurfaceManager,
) -> Result<(), String> {
    for (index, source) in seed.iter().enumerate() {
        let snapshot = validate_seed_event(source, index, mode)?;
        replay_surface_event(&snapshot, index, surface)?;
        log.write()
            .map_err(|_| "session log lock poisoned".to_owned())?
            .push(snapshot);
    }
    Ok(())
}

/// Whether one event is the tagged inherited marker.
pub fn is_inherited_seed_marker(event: Option<&EventEnvelope>) -> bool {
    event.is_some_and(|event| {
        event.kind == "session/end-seed"
            && event.data.get("inherited").and_then(Value::as_bool) == Some(true)
    })
}

/// Validate the inherited cut of a constructed log against its validated header.
pub fn validate_inherited_cut(
    header: &SessionHeader,
    has_seed: bool,
    supplied: Option<SessionLogOffset>,
    log: &[EventEnvelope],
    mode: SessionSeedMode,
) -> Result<SessionLogOffset, String> {
    if header.is_seeded && !has_seed {
        return Err("seeded session requires an explicit constructor seed".into());
    }
    if header.is_seeded && supplied.is_none() {
        return Err("seeded session requires an inherited event count".into());
    }
    let inherited_event_count = supplied.unwrap_or_default();
    if !header.is_seeded && inherited_event_count.get() != 0 {
        return Err("unseeded session inherited event count must be 0".into());
    }
    if inherited_event_count.get() as usize > log.len() {
        return Err("session inherited event count exceeds its event log".into());
    }
    let marked_seed = is_inherited_seed_marker(log.get(inherited_event_count.get() as usize));
    if mode.is_snapshot()
        && header.is_seeded
        && inherited_event_count.get() as usize != log.len()
        && !marked_seed
    {
        return Err(
            "seeded session constructor seed must equal its inherited prefix or mark its inherited cut".into(),
        );
    }
    if marked_seed
        && log
            .iter()
            .skip(inherited_event_count.get() as usize + 1)
            .any(|event| is_inherited_seed_marker(Some(event)))
    {
        return Err(
            "session inherited event count must identify the final inherited marker".into(),
        );
    }
    Ok(inherited_event_count)
}

/// Whether a fresh fork child must append its tagged inherited marker.
pub fn needs_inherited_seed_marker(
    header: &SessionHeader,
    events: &[EventEnvelope],
    inherited_event_count: SessionLogOffset,
) -> bool {
    header.is_seeded && !is_inherited_seed_marker(events.get(inherited_event_count.get() as usize))
}

/// A validated session log: header and inherited cut.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckSessionLogResult {
    pub header: SessionHeader,
    pub inherited_event_count: SessionLogOffset,
}

/// Validate a header, seed, and inherited cut in Session construction order.
pub fn check_session_log(
    id: &SessionId,
    header: Option<&Value>,
    seed: Option<&[Value]>,
    inherited_event_count: Option<SessionLogOffset>,
    mode: SessionSeedMode,
    events: &SharedSessionLog,
    surface: &mut SurfaceManager,
) -> Result<CheckSessionLogResult, String> {
    let restored_header = if mode.is_snapshot() {
        None
    } else {
        let input = header.ok_or_else(|| "session header is not a plain JSON record".to_owned())?;
        Some(validate_restored_session_header(id, input)?)
    };
    if let Some(seed) = seed {
        accept_seed_events(seed, mode, events, surface)?;
    }
    let checked_header = match restored_header {
        Some(header) => header,
        None => snapshot_session_header(id, header)?,
    };
    let log = events
        .read()
        .map_err(|_| "session log lock poisoned".to_owned())?
        .clone();
    let inherited_event_count = validate_inherited_cut(
        &checked_header,
        seed.is_some(),
        inherited_event_count,
        &log,
        mode,
    )?;
    Ok(CheckSessionLogResult {
        header: checked_header,
        inherited_event_count,
    })
}

/// Validate a header and event log with every construction check, in order.
pub fn validate_session_log(
    header: &Value,
    events: Option<&[Value]>,
    inherited_event_count: Option<SessionLogOffset>,
    event_state: Option<SessionSeedEventState>,
    projections: Vec<SharedMessageProjection>,
) -> Result<(), String> {
    let id = header
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("undefined");
    let id = SessionId::from(id);
    let mode = event_state.map_or(SessionSeedMode::Snapshot, SessionSeedMode::from);
    let log = shared_session_log();
    let mut surface = SurfaceManager::new(
        log.clone(),
        SessionLogOffset::ZERO,
        shared_message_projections(projections),
    );
    check_session_log(
        &id,
        Some(header),
        events,
        inherited_event_count,
        mode,
        &log,
        &mut surface,
    )?;
    Ok(())
}

/// Build the header of a new Session at an explicit clock value.
pub fn build_session_header_at(
    id: &SessionId,
    meta: Option<&SessionHeaderMeta>,
    now: u64,
) -> SessionHeader {
    let mut header = SessionHeader::new(
        id.clone(),
        meta.and_then(|meta| meta.created_at).unwrap_or(now),
        meta.and_then(|meta| meta.is_seeded).unwrap_or(false),
    );
    if let Some(meta) = meta {
        header.cwd = meta.cwd.clone();
        header.parent_session = meta.parent_session.clone();
        header.origin = meta.origin.clone();
        header.delegation_depth = meta.delegation_depth;
        header.agent_preset = meta.agent_preset.clone();
    }
    header
}

/// Build the header of a new Session using the current Unix clock in milliseconds.
pub fn build_session_header(id: &SessionId, meta: Option<&SessionHeaderMeta>) -> SessionHeader {
    build_session_header_at(id, meta, now_millis())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn header_json(id: &str, seeded: bool) -> Value {
        json!({"version":4,"id":id,"createdAt":1,"isSeeded":seeded})
    }

    #[test]
    fn header_validation_rejects_seed_length_and_relative_cwd_with_exact_text() {
        let id = SessionId::from("s");
        let err = validate_restored_session_header(
            &id,
            &json!({"version":4,"id":"s","createdAt":1,"isSeeded":false,"seedLength":1}),
        )
        .unwrap_err();
        assert_eq!(err, "session header has invalid field \"seedLength\"");
        let err = validate_restored_session_header(
            &id,
            &json!({"version":4,"id":"s","createdAt":1,"isSeeded":false,"cwd":"relative"}),
        )
        .unwrap_err();
        assert_eq!(
            err,
            "session header cwd must be an absolute path, got \"relative\""
        );
    }

    #[test]
    fn inherited_cut_requires_marker_rules() {
        let header =
            validate_restored_session_header(&SessionId::from("s"), &header_json("s", true))
                .unwrap();
        let err = validate_inherited_cut(
            &header,
            false,
            Some(SessionLogOffset::ZERO),
            &[],
            SessionSeedMode::Snapshot,
        )
        .unwrap_err();
        assert_eq!(err, "seeded session requires an explicit constructor seed");
        assert!(needs_inherited_seed_marker(
            &header,
            &[],
            SessionLogOffset::ZERO
        ));
    }

    #[test]
    fn envelope_rejects_foreign_keys_before_shape_validation() {
        let err = validate_seed_event(
            &json!({"type":"turn/start","seq":0,"time":0,"data":{"turn":1},"foreign":true}),
            0,
            SessionSeedMode::Snapshot,
        )
        .unwrap_err();
        assert_eq!(err, "seed event at index 0 has an invalid event envelope");
    }

    #[test]
    fn valid_seed_event_is_contiguous_and_materialized() {
        let event = validate_seed_event(
            &json!({"type":"turn/start","seq":0,"time":0,"data":{"turn":1}}),
            0,
            SessionSeedMode::Snapshot,
        )
        .unwrap();
        assert_eq!(event.kind, "turn/start");
        assert_eq!(event.seq.get(), 0);
    }

    #[test]
    fn validation_orders_events_before_snapshot_header_but_after_restored_header() {
        let id = SessionId::from("ordered");
        let mut header = session_header_to_value(&build_session_header_at(&id, None, 1));
        header["createdAt"] = json!(-1);
        let events = [json!({"type":"turn/start","seq":2,"time":0,"data":{"turn":1}})];
        let snapshot_err = validate_session_log(
            &header,
            Some(&events),
            Some(SessionLogOffset::ZERO),
            None,
            Vec::new(),
        )
        .unwrap_err();
        assert!(snapshot_err.contains("seed event at index 0 has seq 2"));
        let restored_err = validate_session_log(
            &header,
            Some(&events),
            Some(SessionLogOffset::ZERO),
            Some(SessionSeedEventState::Detached),
            Vec::new(),
        )
        .unwrap_err();
        assert_eq!(
            restored_err,
            "session header createdAt must be a non-negative safe integer"
        );
    }

    struct RejectingProjection;

    impl crate::units::u023b::surface::SessionMessageProjection for RejectingProjection {
        fn event_type(&self) -> &str {
            "test/session-log-project"
        }

        fn project(
            &self,
            _event: &EventEnvelope,
            _context: &crate::units::u023b::surface::SessionMessageProjectionContext,
        ) -> Result<crate::units::u023b::surface::ProjectedMessages, String> {
            Err("rejected decision".into())
        }
    }

    #[test]
    fn projection_failures_are_wrapped_at_the_seed_event_boundary() {
        use std::sync::Arc;

        let id = SessionId::from("projection-log");
        let header = session_header_to_value(&build_session_header_at(&id, None, 1));
        let events = [
            json!({"type":"user/message","seq":0,"time":0,"surfaceOp":"append","data":{"id":"u","role":"user","source":{"kind":"user"},"content":[]}}),
            json!({"type":"test/session-log-project","seq":1,"time":0,"data":{"seq":0}}),
        ];
        validate_session_log(
            &header,
            Some(&events),
            Some(SessionLogOffset::ZERO),
            None,
            Vec::new(),
        )
        .unwrap();
        let projection: SharedMessageProjection = Arc::new(RejectingProjection);
        let err = validate_session_log(
            &header,
            Some(&events),
            Some(SessionLogOffset::ZERO),
            None,
            vec![projection],
        )
        .unwrap_err();
        assert_eq!(err, "invalid seed event at index 1: rejected decision");
    }
}
