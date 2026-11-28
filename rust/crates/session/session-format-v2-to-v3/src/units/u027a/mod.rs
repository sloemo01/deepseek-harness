//! Streaming released-V2 → released-V3 session-format migration.
//!
//! This unit implements the load-bearing transformation from
//! `packages/session/session-format-v2-to-v3`: system prompts are promoted out
//! of request headers into protected `system/message` surface events, audited
//! sequence references are remapped into target coordinates, PTC vocabulary is
//! renamed, and canonical V3 envelope rules are enforced.

use std::collections::HashSet;
use std::error::Error;
use std::fmt::{Display, Formatter};

pub mod catalog;

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

/// Durable format error. Unsupported migrations are deliberately distinct
/// because callers must not treat them as recoverable corruption.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionFormatError {
    Format(String),
    UnsupportedMigration(String),
}

impl Display for SessionFormatError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Format(message) | Self::UnsupportedMigration(message) => f.write_str(message),
        }
    }
}
impl Error for SessionFormatError {}

type Result<T> = std::result::Result<T, SessionFormatError>;

fn format_error(message: impl Into<String>) -> SessionFormatError {
    SessionFormatError::Format(message.into())
}

fn unsupported(message: impl Into<String>) -> SessionFormatError {
    SessionFormatError::UnsupportedMigration(message.into())
}

fn object<'a>(value: &'a Value, label: &str) -> Result<&'a Map<String, Value>> {
    value
        .as_object()
        .ok_or_else(|| format_error(format!("{label} must be an object")))
}

fn count(value: Option<&Value>, label: &str) -> Result<u32> {
    let Some(number) = value.and_then(Value::as_u64) else {
        return Err(format_error(format!(
            "{label} must be a non-negative safe integer"
        )));
    };
    if number > u32::MAX as u64 {
        return Err(format_error(format!(
            "{label} must be a non-negative safe integer"
        )));
    }
    Ok(number as u32)
}

fn event_type(event: &Value) -> Result<&str> {
    object(event, "session event")?
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| format_error("session event type must be a string"))
}

fn event_seq(event: &Value) -> Result<u32> {
    count(object(event, "session event")?.get("seq"), "event seq")
}

fn event_time(event: &Value) -> Result<i64> {
    object(event, "session event")?
        .get("time")
        .and_then(Value::as_i64)
        .ok_or_else(|| format_error("event time must be a safe integer"))
}

fn event_data<'a>(event: &'a Value, label: &str) -> Result<&'a Map<String, Value>> {
    object(event, label)?
        .get("data")
        .ok_or_else(|| format_error(format!("{label} requires data")))?
        .as_object()
        .ok_or_else(|| format_error(format!("{label} data must be an object")))
}

fn with_object_field(mut value: Value, key: &str, replacement: Value) -> Value {
    if let Some(object) = value.as_object_mut() {
        object.insert(key.into(), replacement);
    }
    value
}

/// Audited surface event names; all other admitted events are log-only.
pub fn is_surface_type(event_type: &str) -> bool {
    matches!(
        event_type,
        "system/message" | "user/message" | "assistant/message" | "tool/result"
    )
}

/// Remap only audited same-artifact references, preserving IDs and embedded
/// model input. Unreferenced owner-local counters remain opaque.
pub fn remap_event(event: &Value, seq: u32, mapping: &[u32]) -> Result<Value> {
    let one = |value: Option<&Value>| -> Result<u32> {
        let source = count(value, "source event reference")?;
        if source >= event_seq(event)? {
            return Err(format_error("reference must name an earlier source event"));
        }
        mapping
            .get(source as usize)
            .copied()
            .ok_or_else(|| format_error("reference must name an earlier source event"))
    };
    let list = |value: Option<&Value>| -> Result<Value> {
        let Some(values) = value.and_then(Value::as_array) else {
            return Err(format_error("sequence references must be an array"));
        };
        Ok(Value::Array(
            values
                .iter()
                .map(|entry| one(Some(entry)).map(u64::from).map(Value::from))
                .collect::<Result<Vec<_>>>()?,
        ))
    };
    let range = |value: Option<&Value>| -> Result<Value> {
        let source = object(
            value.ok_or_else(|| format_error("sequence range must be an object"))?,
            "sequence range",
        )?;
        let mut target = source.clone();
        target.insert("start".into(), one(source.get("start"))?.into());
        target.insert("end".into(), one(source.get("end"))?.into());
        Ok(Value::Object(target))
    };

    let mut target = object(event, "session event")?.clone();
    target.insert("seq".into(), seq.into());
    let mut data = event_data(event, event_type(event)?)?.clone();
    match event_type(event)? {
        "command/done" => {
            if data.contains_key("sourceEventSeq") {
                data.insert(
                    "sourceEventSeq".into(),
                    one(data.get("sourceEventSeq"))?.into(),
                );
            }
        }
        "compaction/summary" | "compaction/prune" => {
            data.insert("shadowedRange".into(), range(data.get("shadowedRange"))?);
            data.insert("shadowedSeqs".into(), list(data.get("shadowedSeqs"))?);
        }
        "session/title" | "session/title-llm-request" => {
            data.insert("messageSeqs".into(), list(data.get("messageSeqs"))?);
        }
        _ => {}
    }
    target.insert("data".into(), Value::Object(data));
    if let Some(sources) = object(event, "session event")?.get("sourceEventSeqs") {
        target.insert("sourceEventSeqs".into(), list(Some(sources))?);
    }
    if let Some(operation) = object(event, "session event")?.get("surfaceOp") {
        if !operation.is_string() {
            target.insert("surfaceOp".into(), range(Some(operation))?);
        }
    }
    Ok(Value::Object(target))
}

fn rename_message_source(message: &Value) -> Value {
    let Some(object) = message.as_object() else {
        return message.clone();
    };
    let Some(source) = object.get("source").and_then(Value::as_object) else {
        return message.clone();
    };
    if source.get("kind").and_then(Value::as_str) != Some("plugin")
        || source.get("plugin").and_then(Value::as_str) != Some("tools-code-mode")
    {
        return message.clone();
    }
    let mut source = source.clone();
    source.insert("plugin".into(), "tools-ptc".into());
    with_object_field(message.clone(), "source", Value::Object(source))
}

/// Rename released code-mode vocabulary to PTC vocabulary without touching
/// payload content, tool arguments, message IDs, or other opaque JSON.
pub fn rename_ptc_event(event: &Value) -> Value {
    let mut target = object(event, "session event").cloned().unwrap_or_default();
    match target.get("type").and_then(Value::as_str) {
        Some("agent-preset/selected") => {
            if let Some(data) = target.get("data").and_then(Value::as_object) {
                if data.get("agentPreset").and_then(Value::as_str) == Some("code") {
                    let mut data = data.clone();
                    data.insert("agentPreset".into(), "ptc".into());
                    target.insert("data".into(), Value::Object(data));
                }
            }
        }
        Some("tool/code-dispatch-start") => {
            target.insert("type".into(), "tool/ptc-dispatch-start".into());
        }
        Some("tool/code-dispatch") => {
            target.insert("type".into(), "tool/ptc-dispatch".into());
        }
        Some("user/message") => {
            if let Some(data) = target.get("data") {
                target.insert("data".into(), rename_message_source(data));
            }
        }
        Some("agent/inbox/spliced") | Some("session/title-llm-request") => {
            let key = if target.get("type").and_then(Value::as_str) == Some("agent/inbox/spliced") {
                "inserted"
            } else {
                "messages"
            };
            if let Some(data) = target.get("data").and_then(Value::as_object) {
                if let Some(messages) = data.get(key).and_then(Value::as_array) {
                    let renamed =
                        Value::Array(messages.iter().map(rename_message_source).collect());
                    let mut data = data.clone();
                    data.insert(key.into(), renamed);
                    target.insert("data".into(), Value::Object(data));
                }
            }
        }
        _ => {}
    }
    Value::Object(target)
}

/// Validate the admission rule for predecessor PTC tags.
pub fn assert_v3_event_admission(event: &Value) -> Result<()> {
    let kind = event_type(event)?;
    if matches!(kind, "tool/code-dispatch-start" | "tool/code-dispatch")
        && object(event, "session event")?.get("ignorable") != Some(&Value::Bool(true))
    {
        return Err(unsupported(format!(
            "format v3 contains unknown event type {} at seq {}",
            serde_json::to_string(kind).expect("string"),
            event_seq(event).unwrap_or(0)
        )));
    }
    Ok(())
}

fn validate_system_data(data: &Map<String, Value>) -> Result<()> {
    for key in ["turn", "step", "message"] {
        if !data.contains_key(key) {
            return Err(format_error("system/message data misses a required member"));
        }
    }
    for coordinate in ["turn", "step"] {
        if count(data.get(coordinate), coordinate)? == 0 {
            return Err(format_error(format!("{coordinate} must be positive")));
        }
    }
    let message = object(data.get("message").expect("checked"), "system message")?;
    for key in ["id", "role", "source", "content"] {
        if !message.contains_key(key) {
            return Err(format_error("system message misses a required member"));
        }
    }
    if message
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .is_empty()
        || message.get("role").and_then(Value::as_str) != Some("system")
    {
        return Err(format_error(
            "system message requires an id and system role",
        ));
    }
    let source = object(message.get("source").expect("checked"), "system source")?;
    if source.get("kind").and_then(Value::as_str) != Some("plugin")
        || source
            .get("plugin")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .is_empty()
    {
        return Err(format_error("system message requires plugin source"));
    }
    Ok(())
}

/// Reject structural payload violations even beyond recoverable row decoding.
pub fn assert_v3_structural_row(value: &Value) -> Result<()> {
    let Some(row) = value.as_object() else {
        return Ok(());
    };
    match row.get("type").and_then(Value::as_str) {
        Some("request/header") => {
            let data = object(
                row.get("data").unwrap_or(&Value::Null),
                "request/header data",
            )?;
            let header = object(data.get("header").unwrap_or(&Value::Null), "request header")?;
            if header.contains_key("system") {
                return Err(unsupported(
                    "format v3 request/header rejects retired header.system",
                ));
            }
        }
        Some("system/message") => {
            let data = object(
                row.get("data").unwrap_or(&Value::Null),
                "system/message data",
            )?;
            validate_system_data(data)?;
        }
        _ => {}
    }
    Ok(())
}

fn assert_canonical_payload(event: &Value) -> Result<()> {
    let kind = event_type(event)?;
    let subject = format!("format v3 {kind} at seq {}", event_seq(event)?);
    let data = event_data(event, &subject)?;
    if kind == "request/header" {
        let header = object(
            data.get("header").unwrap_or(&Value::Null),
            &format!("{subject} header"),
        )?;
        let empty_tools = header
            .get("tools")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty);
        let empty_defaults = header
            .get("adapterDefaults")
            .and_then(Value::as_object)
            .is_some_and(Map::is_empty);
        if empty_tools || empty_defaults {
            return Err(format_error(format!(
                "{subject} empty optional header fields must be omitted"
            )));
        }
    }
    if kind == "tool/result" && data.contains_key("error") {
        let message = object(
            data.get("message").unwrap_or(&Value::Null),
            &format!("{subject} message"),
        )?;
        let valid = message
            .get("content")
            .and_then(Value::as_array)
            .is_some_and(|content| {
                content.len() == 1
                    && content[0].as_object().is_some_and(|block| {
                        block.get("type").and_then(Value::as_str) == Some("tool-result")
                            && block.get("isError") == Some(&Value::Bool(true))
                    })
            });
        if !valid {
            return Err(format_error(format!(
                "{subject} carries error metadata for a non-error tool result"
            )));
        }
    }
    Ok(())
}

/// Validate one canonical V3 event envelope. Unknown plugin-owned payload
/// members remain opaque, but envelope coordinates and canonical rewrites are strict.
pub fn assert_v3_event(event: &Value) -> Result<()> {
    let value = object(event, "format v3 event")?;
    let kind = event_type(event)?;
    let subject = format!("format v3 {kind} at seq {}", event_seq(event)?);
    event_time(event)?;
    if value.contains_key("ignorable") && value.get("ignorable") != Some(&Value::Bool(true)) {
        return Err(format_error(format!(
            "{subject} ignorable must be true when present"
        )));
    }
    if is_surface_type(kind) {
        let Some(operation) = value.get("surfaceOp") else {
            return Err(format_error(format!(
                "{subject} requires a surfaceOp marker"
            )));
        };
        if operation.as_str() != Some("append") {
            let replace = object(operation, &format!("{subject} surfaceOp"))?;
            if replace.len() != 3
                || replace.get("op").and_then(Value::as_str) != Some("replace")
                || !replace.contains_key("startSeq")
                || !replace.contains_key("endSeq")
            {
                return Err(format_error(format!(
                    "{subject} requires exact replace fields op/startSeq/endSeq"
                )));
            }
            for key in ["startSeq", "endSeq"] {
                if count(replace.get(key), &format!("{subject} surfaceOp {key}"))?
                    >= event_seq(event)?
                {
                    return Err(format_error(format!(
                        "{subject} replacement endpoints must reference earlier events"
                    )));
                }
            }
        }
        if kind == "assistant/message" && value.contains_key("sourceEventSeqs") {
            return Err(format_error(format!(
                "{subject} embeds its stream and cannot carry sourceEventSeqs"
            )));
        }
        if let Some(sources) = value.get("sourceEventSeqs") {
            let Some(sources) = sources.as_array().filter(|sources| !sources.is_empty()) else {
                return Err(format_error(format!(
                    "{subject} sourceEventSeqs must be a non-empty array"
                )));
            };
            let mut seen = HashSet::new();
            for source in sources {
                let seq = count(Some(source), &format!("{subject} sourceEventSeqs member"))?;
                if seq >= event_seq(event)? || !seen.insert(seq) {
                    return Err(format_error(format!(
                        "{subject} sourceEventSeqs must be unique earlier seqs"
                    )));
                }
            }
        }
    }
    assert_v3_structural_row(event)?;
    assert_canonical_payload(event)
}

/// Canonicalize transformed events without changing target coordinates:
/// replacement endpoints become `startSeq/endSeq`, and empty optional request
/// header fields are omitted.
pub fn canonicalize_transformed_event(event: &Value) -> Result<Value> {
    let mut target = object(event, "format v2 transformed event")?.clone();
    if let Some(operation) = target.get("surfaceOp").cloned() {
        if !operation.is_string() {
            let replace = object(&operation, "format v2 surfaceOp")?;
            if replace.len() != 3
                || replace.get("op").and_then(Value::as_str) != Some("replace")
                || !replace.contains_key("start")
                || !replace.contains_key("end")
            {
                return Err(format_error(
                    "format v2 replacement requires exact fields op/start/end",
                ));
            }
            target.insert(
                "surfaceOp".into(),
                json!({
                    "op": "replace",
                    "startSeq": count(replace.get("start"), "replace start")?,
                    "endSeq": count(replace.get("end"), "replace end")?,
                }),
            );
        }
    }
    if target.get("type").and_then(Value::as_str) == Some("request/header") {
        if let Some(data) = target.get("data").and_then(Value::as_object) {
            if let Some(header) = data.get("header").and_then(Value::as_object) {
                let mut canonical = header.clone();
                if canonical
                    .get("tools")
                    .and_then(Value::as_array)
                    .is_some_and(Vec::is_empty)
                {
                    canonical.remove("tools");
                }
                if canonical
                    .get("adapterDefaults")
                    .and_then(Value::as_object)
                    .is_some_and(Map::is_empty)
                {
                    canonical.remove("adapterDefaults");
                }
                if canonical != *header {
                    let mut data = data.clone();
                    data.insert("header".into(), Value::Object(canonical));
                    target.insert("data".into(), Value::Object(data));
                }
            }
        }
    }
    let target = Value::Object(target);
    assert_v3_event(&target)?;
    Ok(target)
}

/// Migrate a released V2 header to V3. The `code` preset becomes `ptc`.
pub fn migrate_header(header: &Value) -> Result<Value> {
    let object = object(header, "format v2 header")?;
    if object.get("version").and_then(Value::as_u64) != Some(2) {
        return Err(format_error("expected format v2 header"));
    }
    let mut target = object.clone();
    target.insert("version".into(), 3.into());
    if target.get("agentPreset").and_then(Value::as_str) == Some("code") {
        target.insert("agentPreset".into(), "ptc".into());
    }
    Ok(Value::Object(target))
}

/// Streaming migration stage. Events must be fed in dense source sequence order.
pub struct ReleasedV2ToV3Stage {
    source_header: Value,
    source_inherited_event_count: Option<u32>,
    mapping: Vec<u32>,
    original_ids: HashSet<String>,
    generated_ids: HashSet<String>,
    target_seq: u32,
    source_cut: Option<u32>,
    target_cut: Option<u32>,
    last_foreign_delivery_seq: Option<u32>,
    step: Option<(u32, u32)>,
    head: Option<u32>,
    prompt: String,
}

impl ReleasedV2ToV3Stage {
    pub fn new(source_header: Value, source_inherited_event_count: Option<u32>) -> Result<Self> {
        if object(&source_header, "format v2 header")?
            .get("version")
            .and_then(Value::as_u64)
            != Some(2)
        {
            return Err(format_error("expected format v2 header"));
        }
        let seeded = object(&source_header, "format v2 header")?
            .get("isSeeded")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        Ok(Self {
            source_header,
            source_inherited_event_count,
            mapping: Vec::new(),
            original_ids: HashSet::new(),
            generated_ids: HashSet::new(),
            target_seq: 0,
            source_cut: if seeded { None } else { Some(0) },
            target_cut: if seeded { None } else { Some(0) },
            last_foreign_delivery_seq: None,
            step: None,
            head: None,
            prompt: String::new(),
        })
    }

    fn observe_message_ids(&mut self, event: &Value) -> Result<()> {
        let data = event_data(event, event_type(event)?)?;
        let mut messages = Vec::new();
        match event_type(event)? {
            "user/message" => messages.push(Value::Object(data.clone())),
            "assistant/message" | "tool/result" => {
                if let Some(message) = data.get("message") {
                    messages.push(message.clone());
                }
            }
            "agent/inbox/spliced" => {
                messages.extend(
                    data.get("inserted")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default(),
                );
            }
            "session/title-llm-request" => {
                messages.extend(
                    data.get("messages")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default(),
                );
            }
            _ => {}
        }
        for message in messages {
            let Some(id) = message.get("id").and_then(Value::as_str) else {
                continue;
            };
            if self.generated_ids.contains(id) {
                return Err(unsupported(
                    "source message id collides with a generated system message id",
                ));
            }
            self.original_ids.insert(id.to_string());
        }
        Ok(())
    }

    fn emit_system(&mut self, prompt: &str, anchor: &Value) -> Result<Value> {
        let Some((turn, step)) = self.step else {
            return Err(unsupported(
                "format v2 changed request prompt outside an open step cannot retain source chronology",
            ));
        };
        let session_id = object(&self.source_header, "format v2 header")?
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let identity = json!([
            "session-format-v2-to-v3",
            session_id,
            event_seq(anchor)?,
            event_type(anchor)?,
        ]);
        let digest = Sha256::digest(
            serde_json::to_string(&identity)
                .expect("JSON array")
                .as_bytes(),
        );
        let id = format!("v2-to-v3-system-{}", hex::encode(digest));
        if self.original_ids.contains(&id) || self.generated_ids.contains(&id) {
            return Err(unsupported(
                "generated system message id collides with an existing message id",
            ));
        }
        self.generated_ids.insert(id.clone());
        let seq = self.target_seq;
        self.target_seq += 1;
        let mut event = json!({
            "type": "system/message",
            "seq": seq,
            "time": event_time(anchor)?,
            "data": {
                "turn": turn,
                "step": step,
                "message": {
                    "id": id,
                    "role": "system",
                    "source": { "kind": "plugin", "plugin": "@deepseek-ai/dsh-system-prompt" },
                    "content": if prompt.is_empty() { json!([]) } else { json!([{ "type": "text", "text": prompt }]) },
                }
            }
        });
        if self.head.is_none() {
            event["surfaceOp"] = json!("append");
        } else {
            let head = self.head.expect("checked");
            event["surfaceOp"] = json!({"op":"replace","start":head,"end":head});
            event["sourceEventSeqs"] = json!([head]);
        }
        self.head = Some(seq);
        self.prompt = prompt.to_string();
        canonicalize_transformed_event(&event)
    }

    /// Transform one dense source event. The returned vector contains the
    /// events emitted in migration order: a generated system event (when a
    /// prompt first appears or changes) followed by the transformed source event.
    pub fn transform_event(&mut self, event: &Value) -> Result<Vec<Value>> {
        let source_seq = event_seq(event)?;
        if source_seq as usize != self.mapping.len() {
            return Err(format_error("format v2 source events must be dense"));
        }
        self.observe_message_ids(event)?;
        let mut emitted = Vec::new();
        let mut source = event.clone();
        let data = event_data(event, event_type(event)?)?.clone();
        if event_type(event)? == "request/header" {
            let header =
                object(data.get("header").unwrap_or(&Value::Null), "request header")?.clone();
            let prompt = header
                .get("system")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if prompt != self.prompt {
                emitted.push(self.emit_system(&prompt, event)?);
            }
            let mut stripped_header = header;
            stripped_header.remove("system");
            let mut stripped_data = data.clone();
            stripped_data.insert("header".into(), Value::Object(stripped_header));
            source = with_object_field(source, "data", Value::Object(stripped_data));
        }
        if is_surface_type(event_type(&source)?) && self.head.is_none() {
            return Err(unsupported(
                "format v2 surface before first step cannot acquire a system head without changing chronology",
            ));
        }
        if event_type(event)? == "session/end-seed"
            && data.get("inherited") == Some(&Value::Bool(true))
        {
            if !object(&self.source_header, "format v2 header")?
                .get("isSeeded")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                return Err(format_error(
                    "format v2 unseeded Session contains an inherited end-seed marker",
                ));
            }
            self.source_cut = Some(source_seq);
            self.target_cut = Some(self.target_seq);
        }
        if event_type(event)? == "session-log-deepseek/delivery-accepted" {
            if data.get("sessionFormatVersion").and_then(Value::as_u64) == Some(3) {
                return Err(format_error(
                    "format v2 delivery marker claims target format v3",
                ));
            }
            let source_id = object(&self.source_header, "format v2 header")?
                .get("id")
                .and_then(Value::as_str);
            if data.get("sessionFormatVersion").and_then(Value::as_u64) == Some(2)
                && data.get("sessionId").and_then(Value::as_str) != source_id
            {
                self.last_foreign_delivery_seq = Some(source_seq);
            }
        }
        let target = remap_event(&source, self.target_seq, &self.mapping)?;
        self.mapping.push(self.target_seq);
        self.target_seq += 1;
        emitted.push(canonicalize_transformed_event(&rename_ptc_event(&target))?);
        if event_type(event)? == "step/start" {
            self.step = Some((
                count(data.get("turn"), "turn")?,
                count(data.get("step"), "step")?,
            ));
            if self.head.is_none() {
                emitted.push(self.emit_system("", event)?);
            }
        } else if matches!(event_type(event)?, "step/end" | "turn/end") {
            self.step = None;
        }
        Ok(emitted)
    }

    /// Finish migration and return the target inherited-event count.
    pub fn finish(&self) -> Result<u32> {
        let cut = self
            .source_cut
            .ok_or_else(|| format_error("format v2 inherited end-seed marker is required"))?;
        if self
            .source_inherited_event_count
            .is_some_and(|expected| expected != cut)
        {
            return Err(format_error(
                "format v2 inherited end-seed marker disagrees with its source cut",
            ));
        }
        if let Some(foreign) = self.last_foreign_delivery_seq {
            let has_parent =
                object(&self.source_header, "format v2 header")?.contains_key("parentSession");
            if !has_parent || foreign >= cut {
                return Err(format_error(
                    "current-generation delivery marker names the wrong Session",
                ));
            }
        }
        self.target_cut
            .ok_or_else(|| format_error("format v3 inherited event count is required"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_migration_renames_code_preset() {
        let migrated = migrate_header(&json!({"version":2,"id":"s","agentPreset":"code"})).unwrap();
        assert_eq!(migrated["version"], 3);
        assert_eq!(migrated["agentPreset"], "ptc");
    }

    #[test]
    fn canonicalization_rewrites_replacement_coordinates() {
        let event = json!({
            "type":"user/message","seq":2,"time":1,"surfaceOp":{"op":"replace","start":1,"end":1},
            "sourceEventSeqs":[1],
            "data":{"id":"m","role":"user","source":{"kind":"user"},"content":[]}
        });
        let canonical = canonicalize_transformed_event(&event).unwrap();
        assert_eq!(canonical["surfaceOp"]["startSeq"], 1);
        assert!(canonical["surfaceOp"].get("start").is_none());
    }

    #[test]
    fn request_prompt_is_promoted_after_step_start() {
        let header = json!({"version":2,"id":"s","isSeeded":false});
        let mut stage = ReleasedV2ToV3Stage::new(header, None).unwrap();
        let start = json!({"type":"step/start","seq":0,"time":0,"data":{"turn":1,"step":1}});
        let emitted = stage.transform_event(&start).unwrap();
        assert_eq!(emitted.len(), 2);
        assert_eq!(emitted[1]["type"], "system/message");
        let request = json!({"type":"request/header","seq":1,"time":1,"data":{"header":{"system":"hello","tools":[]}}});
        let emitted = stage.transform_event(&request).unwrap();
        assert_eq!(emitted[0]["type"], "system/message");
        assert_eq!(emitted[0]["data"]["message"]["content"][0]["text"], "hello");
        assert!(emitted[1]["data"]["header"].get("system").is_none());
    }
}
