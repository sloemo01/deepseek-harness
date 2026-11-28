//! Released v0→v1 identity migration and frozen shared-layout v0/v1 codecs (`u025a`).
//!
//! Preserves compact released assistant rows across the identity edge while
//! normalizing pre-v1 event vocabulary: compaction naming/ids, retry ids,
//! retired request headers, steering messages, turn lifecycle reasons, and
//! flat legacy message representations.

use dsh_prelude::serde_json::{Value, json};
use dsh_session_session_format::SessionFormatError;
use dsh_session_session_format::generation::SessionFormatRecovery;
use dsh_session_session_format::units::u034a::{
    ReleasedAssistantChunkRunView, SessionFormatArtifactDecoder, SessionFormatCodec,
    SessionFormatEvent, SessionFormatEventRun, SessionFormatHeader, SessionFormatJsonObject,
    SessionFormatMigration, SessionFormatMigrationContext, SessionFormatMigrationStage,
    SessionFormatMigrationStageInput, session_format_count, session_format_safe_integer,
    unsupported_migration,
};
use dsh_session_session_format_v1_to_v2::units::u042c::{
    assert_released_v1_event_payload, assert_released_v1_header, decode_seq_ranges,
};
use std::collections::HashMap;
use std::fmt;

fn count_opt(value: Option<&Value>, label: &str) -> Result<u64, SessionFormatError> {
    session_format_count(value.unwrap_or(&Value::Null), label)
}
fn integer_opt(value: Option<&Value>, label: &str) -> Result<i64, SessionFormatError> {
    session_format_safe_integer(value.unwrap_or(&Value::Null), label)
}
fn err(message: impl Into<String>) -> SessionFormatError {
    SessionFormatError::Format(message.into())
}
fn object<'a>(
    value: &'a Value,
    label: &str,
) -> Result<&'a SessionFormatJsonObject, SessionFormatError> {
    value
        .as_object()
        .ok_or_else(|| err(format!("{label} must be an object")))
}
fn object_mut<'a>(
    value: &'a mut Value,
    label: &str,
) -> Result<&'a mut SessionFormatJsonObject, SessionFormatError> {
    value
        .as_object_mut()
        .ok_or_else(|| err(format!("{label} must be an object")))
}
fn kind(event: &SessionFormatEvent) -> &str {
    event.get("type").and_then(Value::as_str).unwrap_or("")
}
fn seq(event: &SessionFormatEvent) -> u64 {
    event.get("seq").and_then(Value::as_u64).unwrap_or(0)
}
fn clone_data(event: &SessionFormatEvent) -> SessionFormatJsonObject {
    event
        .get("data")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}
fn replace_data(event: &SessionFormatEvent, data: SessionFormatJsonObject) -> SessionFormatEvent {
    let mut out = event.clone();
    out.insert("data".into(), Value::Object(data));
    out
}
fn malformed(session_id: &str, ty: &str, seq: u64) -> SessionFormatError {
    err(format!(
        "session {} contains malformed pre-react-loop {} at seq {}",
        json!(session_id),
        ty,
        seq
    ))
}
fn exact_keys(
    value: &SessionFormatJsonObject,
    required: &[&str],
    optional: &[&str],
    label: &str,
) -> Result<(), SessionFormatError> {
    for key in required {
        if !value.contains_key(*key) {
            return Err(err(format!("{label} missing required key {key}")));
        }
    }
    for key in value.keys() {
        if !required.contains(&key.as_str()) && !optional.contains(&key.as_str()) {
            return Err(err(format!("{label} contains unexpected key {key}")));
        }
    }
    Ok(())
}

/// Normalize one released v0 event into its released v1 representation.
pub fn normalize_released_v0_event(
    event: &SessionFormatEvent,
    session_id: &str,
    state: &mut LegacyNormalizationState,
) -> Result<SessionFormatEvent, SessionFormatError> {
    let mut current = event.clone();
    match kind(&current) {
        "compact/start" => {
            current.insert("type".into(), json!("compaction/start"));
        }
        "compact/summary" => {
            current.insert("type".into(), json!("compaction/summary"));
        }
        "compact/end" => {
            current.insert("type".into(), json!("compaction/end"));
        }
        "compact/prune" => {
            current.insert("type".into(), json!("compaction/prune"));
        }
        _ => {}
    }
    if matches!(kind(&current), "request/header-delta" | "mode/set") {
        return Err(unsupported_migration(format!(
            "session {} contains unsupported legacy {} event at seq {}",
            json!(session_id),
            kind(&current),
            seq(&current)
        )));
    }
    if kind(&current) == "request/header" {
        let data = clone_data(&current);
        if data.get("reason") == Some(&json!("fallback")) {
            return Err(unsupported_migration(format!(
                "session {} contains unsupported request/header reason \"fallback\" at seq {}",
                json!(session_id),
                seq(&current)
            )));
        }
    }
    current = normalize_turn_start(current, session_id)?;
    current = normalize_turn_end(current, session_id)?;
    current = normalize_request_header(current, session_id)?;
    current = normalize_steering(current, session_id)?;
    current = normalize_retry(current, session_id, &mut state.retry_ids)?;
    current = normalize_compaction(current, session_id, state)?;
    current = normalize_message(current, session_id, &state.message_ids)?;
    if kind(&current) != "assistant/chunk" {
        assert_released_v1_event_payload(&current)?;
    }
    if let Some(id) = event_message_id(&current) {
        state.message_ids.insert(seq(&current), id);
    }
    Ok(current)
}

/// Mutable cross-event normalization state.
#[derive(Debug, Default)]
pub struct LegacyNormalizationState {
    pub message_ids: HashMap<u64, String>,
    pub retry_ids: HashMap<String, String>,
    pub compaction_id: Option<String>,
}

fn normalize_request_header(
    mut event: SessionFormatEvent,
    session_id: &str,
) -> Result<SessionFormatEvent, SessionFormatError> {
    if kind(&event) != "request/header" {
        return Ok(event);
    }
    let mut data = clone_data(&event);
    let mut header = data.get("header").cloned().unwrap_or(Value::Null);
    let header_object = object_mut(&mut header, "request/header header")?;
    if header_object.contains_key("messagePrefix") {
        if !header_object
            .get("messagePrefix")
            .is_some_and(Value::is_array)
        {
            return Err(err(format!(
                "session {} contains malformed request/header messagePrefix at seq {}",
                json!(session_id),
                seq(&event)
            )));
        }
        header_object.remove("messagePrefix");
        data.insert("header".into(), header);
        return Ok(replace_data(&event, data));
    }
    event = replace_data(&event, data);
    Ok(event)
}

fn normalize_steering(
    event: SessionFormatEvent,
    session_id: &str,
) -> Result<SessionFormatEvent, SessionFormatError> {
    if kind(&event) != "steering/message" {
        return Ok(event);
    }
    let data = clone_data(&event);
    let label = format!("steering/message {} data", seq(&event));
    if let Some(wrapped) = data.get("message") {
        exact_keys(&data, &["turn", "message"], &[], &label)?;
        count_opt(data.get("turn"), &format!("{label} turn"))?;
        let mut out = event.clone();
        out.insert("type".into(), json!("user/message"));
        out.insert("data".into(), wrapped.clone());
        return Ok(out);
    }
    exact_keys(&data, &["turn", "content", "source"], &[], &label)?;
    count_opt(data.get("turn"), &format!("{label} turn"))?;
    let mut message = data.clone();
    message.remove("turn");
    message.insert(
        "id".into(),
        json!(legacy_message_id(session_id, seq(&event))),
    );
    message.insert("role".into(), json!("user"));
    let mut out = event.clone();
    out.insert("type".into(), json!("user/message"));
    out.insert("data".into(), Value::Object(message));
    Ok(out)
}

fn normalize_turn_start(
    event: SessionFormatEvent,
    session_id: &str,
) -> Result<SessionFormatEvent, SessionFormatError> {
    if kind(&event) != "turn/start" {
        return Ok(event);
    }
    let data = clone_data(&event);
    if !data.contains_key("trigger") {
        return Ok(event);
    }
    let label = format!("turn/start {} data", seq(&event));
    exact_keys(&data, &["turn", "trigger"], &[], &label)?;
    let turn = count_opt(data.get("turn"), &format!("{label} turn"))?;
    let trigger = object(
        data.get("trigger").unwrap_or(&Value::Null),
        &format!("{label} trigger"),
    )?;
    if turn < 1
        || trigger
            .get("kind")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty)
    {
        return Err(malformed(session_id, "turn/start", seq(&event)));
    }
    Ok(replace_data(
        &event,
        [("turn".into(), json!(turn))].into_iter().collect(),
    ))
}

fn normalize_turn_end(
    event: SessionFormatEvent,
    session_id: &str,
) -> Result<SessionFormatEvent, SessionFormatError> {
    if kind(&event) != "turn/end" {
        return Ok(event);
    }
    let mut data = clone_data(&event);
    let label = format!("turn/end {} data", seq(&event));
    exact_keys(&data, &["turn", "reason"], &[], &label)?;
    let turn = count_opt(data.get("turn"), &format!("{label} turn"))?;
    if turn < 1 {
        return Err(malformed(session_id, "turn/end", seq(&event)));
    }
    let reason_value = data.get("reason").cloned().unwrap_or(Value::Null);
    let reason = object(&reason_value, &format!("{label} reason"))?;
    let reason_kind = reason.get("kind").and_then(Value::as_str).unwrap_or("");
    if reason_kind.is_empty() {
        return Err(malformed(session_id, "turn/end", seq(&event)));
    }
    let normalized = match reason_kind {
        "completed" | "blocked" | "max-tokens" | "interrupted" => {
            exact_keys(reason, &["kind"], &[], &format!("{label} reason"))?;
            return Ok(event);
        }
        "aborted" if !reason.contains_key("reason") => {
            exact_keys(reason, &["kind"], &[], &format!("{label} reason"))?;
            json!({"kind":"aborted","reason":{"kind":"legacy"}})
        }
        "disposed" => {
            exact_keys(reason, &["kind"], &[], &format!("{label} reason"))?;
            json!({"kind":"aborted","reason":{"kind":"disposed"}})
        }
        "error" if !reason.contains_key("error") => {
            normalize_error_reason(reason, seq(&event), session_id)?
        }
        _ => return Ok(event),
    };
    data.insert("reason".into(), normalized);
    Ok(replace_data(&event, data))
}

fn normalize_error_reason(
    reason: &SessionFormatJsonObject,
    event_seq: u64,
    session_id: &str,
) -> Result<Value, SessionFormatError> {
    count_opt(
        reason.get("step"),
        &format!("turn/end {event_seq} error step"),
    )?;
    if let Some(failure) = reason.get("failure") {
        exact_keys(
            reason,
            &["kind", "step", "failure"],
            &[],
            "turn/end error reason",
        )?;
        let record = object(failure, "turn/end failure")?;
        exact_keys(
            record,
            &["message", "code"],
            &["status", "providerRetryAfterMs", "requestId"],
            "turn/end failure",
        )?;
        if !record.get("message").is_some_and(Value::is_string)
            || !record.get("code").is_some_and(Value::is_string)
        {
            return Err(malformed(session_id, "turn/end", event_seq));
        }
        return Ok(json!({"kind":"error","error":failure.clone()}));
    }
    exact_keys(
        reason,
        &["kind", "step", "message"],
        &["code"],
        "turn/end error reason",
    )?;
    let message = reason
        .get("message")
        .and_then(Value::as_str)
        .ok_or_else(|| malformed(session_id, "turn/end", event_seq))?;
    if let Some(code) = reason.get("code") {
        if !code.is_string() {
            return Err(malformed(session_id, "turn/end", event_seq));
        }
    }
    let code = reason
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or("UNKNOWN");
    Ok(json!({"kind":"error","error":{"message":message,"code":code}}))
}

fn normalize_retry(
    event: SessionFormatEvent,
    session_id: &str,
    retry_ids: &mut HashMap<String, String>,
) -> Result<SessionFormatEvent, SessionFormatError> {
    if kind(&event) != "llm/retry" {
        return Ok(event);
    }
    let mut data = clone_data(&event);
    let chain = ["turn", "step", "provider", "policyKey"]
        .iter()
        .map(|key| {
            dsh_prelude::serde_json::to_string(data.get(*key).unwrap_or(&Value::Null))
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join("\0");
    if let Some(existing) = data
        .get("retryId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
    {
        retry_ids.insert(chain, existing.to_owned());
        return Ok(event);
    }
    if data.contains_key("retryId") {
        return Ok(event);
    }
    let id = retry_ids
        .get(&chain)
        .cloned()
        .unwrap_or_else(|| format!("legacy-retry:{session_id}:{}", seq(&event)));
    retry_ids.insert(chain, id.clone());
    data.insert("retryId".into(), json!(id));
    Ok(replace_data(&event, data))
}

fn normalize_compaction(
    event: SessionFormatEvent,
    session_id: &str,
    state: &mut LegacyNormalizationState,
) -> Result<SessionFormatEvent, SessionFormatError> {
    if kind(&event) == "session/end-seed" {
        state.compaction_id = None;
        return Ok(event);
    }
    if kind(&event) == "compaction/start" {
        let mut data = clone_data(&event);
        if let Some(existing) = data
            .get("compactionId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        {
            state.compaction_id = Some(existing.to_owned());
            return Ok(event);
        }
        if data.contains_key("compactionId") {
            return Ok(event);
        }
        let id = format!("legacy-compaction:{session_id}:{}", seq(&event));
        state.compaction_id = Some(id.clone());
        data.insert("compactionId".into(), json!(id));
        return Ok(replace_data(&event, data));
    }
    let Some(compaction_id) = state.compaction_id.clone() else {
        return Ok(event);
    };
    if matches!(kind(&event), "compaction/summary" | "compaction/end") {
        let mut data = clone_data(&event);
        if !data.contains_key("compactionId") {
            data.insert("compactionId".into(), json!(compaction_id));
        }
        if kind(&event) == "compaction/end" {
            state.compaction_id = None;
        }
        return Ok(replace_data(&event, data));
    }
    if kind(&event) != "user/message" {
        return Ok(event);
    }
    let mut data = clone_data(&event);
    let mut source = data.get("source").cloned().unwrap_or(Value::Null);
    let Ok(source_object) = object_mut(&mut source, "user/message source") else {
        return Ok(event);
    };
    if source_object.get("kind") == Some(&json!("plugin"))
        && source_object.get("plugin") == Some(&json!("compact"))
        && !source_object.contains_key("compactionId")
    {
        source_object.insert("compactionId".into(), json!(compaction_id));
        data.insert("source".into(), source);
        return Ok(replace_data(&event, data));
    }
    Ok(event)
}

fn normalize_message(
    event: SessionFormatEvent,
    session_id: &str,
    message_ids: &HashMap<u64, String>,
) -> Result<SessionFormatEvent, SessionFormatError> {
    let data = clone_data(&event);
    match kind(&event) {
        "user/message"
            if !data.contains_key("id")
                && !data.contains_key("role")
                && !data.contains_key("message")
                && data.contains_key("content")
                && data.contains_key("source") =>
        {
            let mut data = data;
            data.insert(
                "id".into(),
                json!(legacy_message_id(session_id, seq(&event))),
            );
            data.insert("role".into(), json!("user"));
            Ok(replace_data(&event, data))
        }
        "assistant/message"
            if !data.contains_key("message")
                && data.contains_key("content")
                && data.contains_key("provenance") =>
        {
            let mut event_data = data;
            let content = event_data.remove("content").unwrap_or(Value::Null);
            let source_value = event_data.remove("provenance").unwrap_or(Value::Null);
            let source = object(&source_value, "assistant/message legacy source")?.clone();
            let mut source = source;
            source.insert("kind".into(), json!("model"));
            event_data.insert(
                "message".into(),
                json!({
                    "id": legacy_message_id(session_id, seq(&event)),
                    "role":"assistant",
                    "content":content,
                    "source":source,
                }),
            );
            Ok(replace_data(&event, event_data))
        }
        "tool/result"
            if !data.contains_key("message")
                && data.contains_key("callId")
                && data.contains_key("content")
                && data.contains_key("isError") =>
        {
            let mut event_data = data;
            let call_id = event_data.remove("callId").unwrap_or(Value::Null);
            let content = event_data.remove("content").unwrap_or(Value::Null);
            let is_error = event_data.remove("isError").unwrap_or(Value::Null);
            let Some(call_id_str) = call_id.as_str() else {
                return Ok(event);
            };
            if !is_error.is_boolean() {
                return Ok(event);
            }
            let inherited = event
                .get("surfaceOp")
                .and_then(Value::as_object)
                .filter(|op| op.get("op") == Some(&json!("replace")))
                .and_then(|op| op.get("start"))
                .and_then(Value::as_u64);
            let message_id = match inherited {
                Some(start) => message_ids.get(&start).cloned().ok_or_else(|| {
                    err(format!(
                        "tool/result {} replacement cites a message without identity",
                        seq(&event)
                    ))
                })?,
                None => legacy_message_id(session_id, seq(&event)),
            };
            event_data.insert("message".into(), json!({
                "id":message_id,
                "role":"user",
                "content":[{"type":"tool-result","toolCallId":call_id_str,"content":content,"isError":is_error}],
                "source":{"kind":"tool","callId":call_id_str},
            }));
            Ok(replace_data(&event, event_data))
        }
        _ => Ok(event),
    }
}

fn event_message_id(event: &SessionFormatEvent) -> Option<String> {
    let data = clone_data(event);
    let message = if kind(event) == "user/message" {
        Some(&Value::Object(data.clone()))
    } else {
        data.get("message")
    };
    message
        .and_then(Value::as_object)
        .and_then(|m| m.get("id"))
        .and_then(Value::as_str)
        .map(str::to_owned)
}
fn legacy_message_id(session_id: &str, seq: u64) -> String {
    format!("legacy-message:{session_id}:{seq}")
}

fn assert_header_version(
    header: &SessionFormatHeader,
    version: u64,
) -> Result<(), SessionFormatError> {
    if header.get("version") != Some(&json!(version)) {
        return Err(err(format!("expected format v{version} header")));
    }
    Ok(())
}

/// Released v0→v1 identity migration declaration.
pub struct SessionFormatV0ToV1Migration;

impl SessionFormatMigration for SessionFormatV0ToV1Migration {
    fn name(&self) -> &str {
        "@deepseek-ai/dsh-session-format-v0-to-v1"
    }
    fn from_version(&self) -> u64 {
        0
    }
    fn to_version(&self) -> u64 {
        1
    }
    fn migrate_header(
        &self,
        header: &SessionFormatHeader,
    ) -> Result<SessionFormatHeader, SessionFormatError> {
        assert_header_version(header, 0)?;
        let mut out = header.clone();
        out.insert("version".into(), json!(1));
        Ok(out)
    }
    fn create_stage(
        &self,
        input: SessionFormatMigrationStageInput,
    ) -> Result<Box<dyn SessionFormatMigrationStage>, SessionFormatError> {
        assert_header_version(&input.source_header, 0)?;
        Ok(Box::new(ReleasedV0ToV1Stage {
            inherited: input.source_inherited_event_count.unwrap_or(0),
            input,
            state: LegacyNormalizationState::default(),
        }))
    }
    fn validate_target_header(
        &self,
        header: &SessionFormatHeader,
    ) -> Result<(), SessionFormatError> {
        assert_released_v1_header(header)
    }
}

struct ReleasedV0ToV1Stage {
    inherited: u64,
    input: SessionFormatMigrationStageInput,
    state: LegacyNormalizationState,
}

impl SessionFormatMigrationStage for ReleasedV0ToV1Stage {
    fn header_inherited_event_count(&self) -> Option<u64> {
        Some(self.inherited)
    }
    fn transform_event(
        &mut self,
        event: SessionFormatEvent,
        context: &mut dyn SessionFormatMigrationContext,
    ) -> Result<(), SessionFormatError> {
        if kind(&event) == "session-log-deepseek/delivery-accepted" {
            let data = clone_data(&event);
            let accepted = data
                .get("sessionFormatVersion")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let inherited = self.input.source_header.contains_key("parentSession")
                && seq(&event) < self.inherited;
            if accepted == 0
                && !inherited
                && data.get("sessionId") != self.input.source_header.get("id")
            {
                return Err(err(
                    "current-generation delivery marker names the wrong Session",
                ));
            }
        }
        let session_id = self
            .input
            .source_header
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let normalized = normalize_released_v0_event(&event, &session_id, &mut self.state)?;
        context.emit_event(normalized);
        Ok(())
    }
    fn transform_run(
        &mut self,
        run: Box<dyn SessionFormatEventRun>,
        context: &mut dyn SessionFormatMigrationContext,
    ) -> Result<(), SessionFormatError> {
        if run.run_type() == "released-assistant-chunks" {
            context.emit_run(run);
            return Ok(());
        }
        for event in run.expand() {
            self.transform_event(event, context)?;
        }
        Ok(())
    }
    fn finish(
        &mut self,
        _context: &mut dyn SessionFormatMigrationContext,
    ) -> Result<u64, SessionFormatError> {
        Ok(self.inherited)
    }
}

/// Packed released assistant rows preserved across v0→v1.
pub struct ReleasedAssistantChunkRun {
    first_seq: u64,
    event_count: u64,
    turn: u64,
    step: u64,
    last_seq: u64,
    last_time: i64,
    stream: SessionFormatJsonObject,
}
impl fmt::Debug for ReleasedAssistantChunkRun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReleasedAssistantChunkRun")
            .field("first_seq", &self.first_seq)
            .field("event_count", &self.event_count)
            .finish()
    }
}
impl SessionFormatEventRun for ReleasedAssistantChunkRun {
    fn run_type(&self) -> &str {
        "released-assistant-chunks"
    }
    fn first_seq(&self) -> u64 {
        self.first_seq
    }
    fn event_count(&self) -> u64 {
        self.event_count
    }
    fn released_assistant_chunk_run(&self) -> Option<ReleasedAssistantChunkRunView> {
        Some(ReleasedAssistantChunkRunView {
            turn: self.turn,
            step: self.step,
            first_seq: self.first_seq,
            last_seq: self.last_seq,
            last_time: self.last_time,
            stream: self.stream.clone(),
        })
    }
    fn expand(&self) -> Vec<SessionFormatEvent> {
        let members = self
            .stream
            .get(
                if self.stream.get("type") == Some(&json!("tool-call-chunks")) {
                    "args"
                } else {
                    "texts"
                },
            )
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let gaps = self
            .stream
            .get("dt")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut time = self
            .stream
            .get("time0")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let mut out = Vec::new();
        for (index, member) in members.iter().enumerate() {
            if index > 0 {
                time += gaps.get(index - 1).and_then(Value::as_i64).unwrap_or(0);
            }
            let chunk = match self
                .stream
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("")
            {
                "text-chunks" => {
                    json!({"type":"text-delta","index":self.stream.get("index").cloned().unwrap_or(Value::Null),"text":member})
                }
                "reasoning-chunks" => {
                    json!({"type":"reasoning-delta","index":self.stream.get("index").cloned().unwrap_or(Value::Null),"text":member})
                }
                _ => {
                    json!({"type":"tool-call-delta","index":self.stream.get("index").cloned().unwrap_or(Value::Null),"id":self.stream.get("id").cloned().unwrap_or(Value::Null),"name":self.stream.get("name").cloned().unwrap_or(Value::Null),"argumentsDelta":member})
                }
            };
            out.insert(
                index,
                [
                    ("type".into(), json!("assistant/chunk")),
                    ("seq".into(), json!(self.first_seq + index as u64)),
                    ("time".into(), json!(time)),
                    (
                        "data".into(),
                        json!({"turn":self.turn,"step":self.step,"chunk":chunk}),
                    ),
                ]
                .into_iter()
                .collect(),
            );
        }
        out
    }
}

fn decode_packed_run(
    row: &SessionFormatJsonObject,
    row_index: usize,
) -> Result<ReleasedAssistantChunkRun, SessionFormatError> {
    let ty = row.get("type").and_then(Value::as_str).unwrap_or("");
    let label = format!("released {ty} row {row_index}");
    exact_keys(row, &["type", "seq0", "time0", "data"], &[], &label)?;
    let seq0 = count_opt(row.get("seq0"), &format!("{label} seq0"))?;
    let time0 = integer_opt(row.get("time0"), &format!("{label} time0"))?;
    let data = object(
        row.get("data").unwrap_or(&Value::Null),
        &format!("{label} data"),
    )?;
    let is_tool = ty == "tool-call-chunks";
    exact_keys(
        data,
        if is_tool {
            &["turn", "step", "index", "id", "dt", "args"]
        } else {
            &["turn", "step", "index", "dt", "texts"]
        },
        if is_tool { &["name"] } else { &[] },
        &format!("{label} data"),
    )?;
    let payload_key = if is_tool { "args" } else { "texts" };
    let payload = data
        .get(payload_key)
        .and_then(Value::as_array)
        .filter(|items| !items.is_empty() && items.iter().all(Value::is_string))
        .cloned()
        .ok_or_else(|| err(format!("{label} payload must be a non-empty string array")))?;
    let gaps = data
        .get("dt")
        .and_then(Value::as_array)
        .filter(|items| items.len() + 1 == payload.len())
        .cloned()
        .ok_or_else(|| err(format!("{label} dt length must match its payload")))?;
    let mut last_time = time0;
    for gap in &gaps {
        last_time += integer_opt(Some(gap), &format!("{label} dt member"))?;
    }
    let turn = count_opt(data.get("turn"), &format!("{label} turn"))?;
    let step = count_opt(data.get("step"), &format!("{label} step"))?;
    let chunk_index = count_opt(data.get("index"), &format!("{label} index"))?;
    if is_tool
        && data
            .get("id")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty)
    {
        return Err(err(format!("{label} id must be a nonempty string")));
    }
    let mut stream = SessionFormatJsonObject::new();
    stream.insert("type".into(), json!(ty));
    stream.insert("time0".into(), json!(time0));
    stream.insert("index".into(), json!(chunk_index));
    stream.insert("dt".into(), Value::Array(gaps));
    stream.insert(payload_key.into(), Value::Array(payload.clone()));
    if is_tool {
        stream.insert("id".into(), data.get("id").cloned().unwrap());
        if let Some(name) = data.get("name") {
            stream.insert("name".into(), name.clone());
        }
    }
    let count = payload.len() as u64;
    Ok(ReleasedAssistantChunkRun {
        first_seq: seq0,
        event_count: count,
        turn,
        step,
        last_seq: seq0 + count - 1,
        last_time,
        stream,
    })
}

struct LegacyDecoder {
    header: SessionFormatHeader,
    inherited: u64,
    recoverable: bool,
    row_index: usize,
    event_count: u64,
    issue: Option<SessionFormatError>,
}
impl SessionFormatArtifactDecoder for LegacyDecoder {
    fn header(&self) -> &SessionFormatHeader {
        &self.header
    }
    fn header_inherited_event_count(&self) -> Option<u64> {
        Some(self.inherited)
    }
    fn decode_row(
        &mut self,
        row_value: Value,
        context: &mut dyn SessionFormatMigrationContext,
    ) -> Result<(), SessionFormatError> {
        let row_index = self.row_index;
        self.row_index += 1;
        let decoded = (|| {
            let row = object(&row_value, &format!("released Session row {row_index}"))?.clone();
            if matches!(
                row.get("type").and_then(Value::as_str),
                Some("text-chunks" | "reasoning-chunks" | "tool-call-chunks")
            ) {
                return Ok((true, Value::Object(row)));
            }
            let mut event = row;
            if event.contains_key("sourceEventSeqs") {
                let event_seq = count_opt(event.get("seq"), "released Session row seq")?;
                let decoded_ranges = decode_seq_ranges(
                    event.get("sourceEventSeqs").unwrap_or(&Value::Null),
                    event_seq,
                )?;
                event.insert("sourceEventSeqs".into(), decoded_ranges);
            }
            Ok((false, Value::Object(event)))
        })();
        let (packed, value) = match decoded {
            Ok(v) => v,
            Err(error) => {
                if !self.recoverable {
                    return Err(error);
                };
                if self.issue.is_none() {
                    self.issue = Some(error)
                };
                return Ok(());
            }
        };
        if self.issue.is_some() {
            if !packed && value.get("type") == Some(&json!("turn/end")) {
                return Err(self.issue.take().unwrap());
            }
            return Ok(());
        }
        let first = if packed {
            count_opt(value.get("seq0"), "packed seq0")?
        } else {
            count_opt(value.get("seq"), "event seq")?
        };
        if first != self.event_count {
            let gap = err(format!(
                "released Session row {row_index} has seq gap (expected {}, got {first})",
                self.event_count
            ));
            if !self.recoverable {
                return Err(gap);
            };
            self.issue = Some(gap);
            if !packed && value.get("type") == Some(&json!("turn/end")) {
                return Err(self.issue.take().unwrap());
            }
            return Ok(());
        }
        if packed {
            let run = decode_packed_run(value.as_object().unwrap(), row_index)?;
            self.event_count += run.event_count;
            context.emit_run(Box::new(run));
        } else {
            self.event_count += 1;
            context.emit_event(value.as_object().unwrap().clone());
        }
        Ok(())
    }
    fn finish(
        &mut self,
        _context: &mut dyn SessionFormatMigrationContext,
    ) -> Result<u64, SessionFormatError> {
        if self.inherited > self.event_count {
            return Err(err("Session inheritedEventCount exceeds its event count"));
        }
        Ok(self.inherited)
    }
}

fn decode_physical_header(
    value: &Value,
    version: u64,
) -> Result<(SessionFormatHeader, u64), SessionFormatError> {
    let record = object(value, &format!("released v{version} physical header"))?;
    exact_keys(
        record,
        &["type", "version", "id", "createdAt", "delegationDepth"],
        &[
            "cwd",
            "parentSession",
            "seedLength",
            "origin",
            "agentPreset",
        ],
        "released physical header",
    )?;
    if record.get("type") != Some(&json!("session"))
        || record.get("version") != Some(&json!(version))
    {
        return Err(err(format!(
            "expected released v{version} physical Session header"
        )));
    }
    let id = record
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| err("released header id must be a string"))?;
    let created = count_opt(record.get("createdAt"), "released header createdAt")?;
    let depth = count_opt(
        record.get("delegationDepth"),
        "released header delegationDepth",
    )?;
    let inherited = record
        .get("seedLength")
        .map(|v| count_opt(Some(v), "released header seedLength"))
        .transpose()?
        .unwrap_or(0);
    let mut header = SessionFormatHeader::new();
    header.insert("version".into(), json!(version));
    header.insert("id".into(), json!(id));
    header.insert("createdAt".into(), json!(created));
    header.insert("isSeeded".into(), json!(record.contains_key("seedLength")));
    header.insert("delegationDepth".into(), json!(depth));
    for key in ["cwd", "parentSession", "agentPreset"] {
        if let Some(v) = record.get(key) {
            header.insert(key.into(), v.clone());
        }
    }
    if let Some(origin) = record.get("origin") {
        if origin != &json!("subagent") {
            return Err(err("released header origin must be \"subagent\""));
        };
        header.insert("origin".into(), origin.clone());
    }
    Ok((header, inherited))
}

/// Frozen released v0/v1 codec for the shared physical layout.
pub struct ReleasedV0V1SessionFormatCodec(pub u64);
impl SessionFormatCodec for ReleasedV0V1SessionFormatCodec {
    fn version(&self) -> u64 {
        self.0
    }
    fn decode_header(&self, value: &Value) -> Result<SessionFormatHeader, SessionFormatError> {
        Ok(decode_physical_header(value, self.0)?.0)
    }
    fn create_decoder(
        &self,
        header_value: &Value,
        recovery: SessionFormatRecovery,
    ) -> Result<Box<dyn SessionFormatArtifactDecoder>, SessionFormatError> {
        let (header, inherited) = decode_physical_header(header_value, self.0)?;
        Ok(Box::new(LegacyDecoder {
            header,
            inherited,
            recoverable: recovery == SessionFormatRecovery::Recoverable,
            row_index: 0,
            event_count: 0,
            issue: None,
        }))
    }
}

/// Released v0 codec.
pub fn released_v0_session_format_codec() -> ReleasedV0V1SessionFormatCodec {
    ReleasedV0V1SessionFormatCodec(0)
}
/// Released v1 codec.
pub fn released_v1_session_format_codec() -> ReleasedV0V1SessionFormatCodec {
    ReleasedV0V1SessionFormatCodec(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_session_session_format::units::u034a::SessionFormatEventCollector;
    #[test]
    fn normalizes_legacy_steering_and_compaction_names() {
        let mut state = LegacyNormalizationState::default();
        let event = [
            ("type".into(), json!("steering/message")),
            ("seq".into(), json!(0)),
            ("time".into(), json!(0)),
            (
                "data".into(),
                json!({"turn":1,"content":[],"source":{"kind":"plugin","plugin":"goal"}}),
            ),
        ]
        .into_iter()
        .collect();
        let out = normalize_released_v0_event(&event, "s", &mut state).unwrap();
        assert_eq!(out.get("type"), Some(&json!("user/message")));
        assert_eq!(
            out.get("data")
                .and_then(Value::as_object)
                .unwrap()
                .get("id"),
            Some(&json!("legacy-message:s:0"))
        );
    }
    #[test]
    fn decodes_packed_run_as_run() {
        let codec = released_v0_session_format_codec();
        let header =
            json!({"type":"session","version":0,"id":"s","createdAt":0,"delegationDepth":0});
        let mut decoder = codec
            .create_decoder(&header, SessionFormatRecovery::Strict)
            .unwrap();
        let mut out = SessionFormatEventCollector::default();
        decoder.decode_row(json!({"type":"text-chunks","seq0":0,"time0":1,"data":{"turn":1,"step":0,"index":0,"dt":[2],"texts":["a","b"]}}),&mut out).unwrap();
        assert_eq!(out.values.len(), 2);
        assert_eq!(decoder.finish(&mut out).unwrap(), 0);
    }
}
