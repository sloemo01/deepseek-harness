//! Released Session format v1→v2 migration and v2 physical codec (`u042c`).
//!
//! The migration embeds released-v1 top-level `assistant/chunk` rows into v2
//! `assistant/attempt` and `assistant/message.stream` values while preserving
//! every unrelated event byte-for-byte as lossless JSON. It also remaps every
//! Session-sequence reference after generated attempt and inherited-cut marker
//! rows change the dense target sequence.

use dsh_prelude::serde_json::{Value, json};
use dsh_session_session_format::SessionFormatError;
use dsh_session_session_format::generation::SessionFormatRecovery;
use dsh_session_session_format::units::u034a::{
    ReleasedAssistantChunkRunView, SessionFormatArtifact, SessionFormatArtifactDecoder,
    SessionFormatCodec, SessionFormatCurrentEncoder, SessionFormatEvent, SessionFormatEventRun,
    SessionFormatHeader, SessionFormatJsonObject, SessionFormatMigration,
    SessionFormatMigrationContext, SessionFormatMigrationStage, SessionFormatMigrationStageInput,
    session_format_count, session_format_safe_integer, unsupported_migration,
};
use std::collections::HashMap;

fn format_error(message: impl Into<String>) -> SessionFormatError {
    SessionFormatError::Format(message.into())
}

fn refusal(message: impl Into<String>) -> SessionFormatError {
    unsupported_migration(message.into())
}

fn object<'a>(
    value: &'a Value,
    label: &str,
) -> Result<&'a SessionFormatJsonObject, SessionFormatError> {
    value
        .as_object()
        .ok_or_else(|| format_error(format!("{label} must be an object")))
}

fn event_type(event: &SessionFormatEvent) -> &str {
    event.get("type").and_then(Value::as_str).unwrap_or("")
}

fn event_seq(event: &SessionFormatEvent) -> u64 {
    event.get("seq").and_then(Value::as_u64).unwrap_or(0)
}

fn event_time(event: &SessionFormatEvent) -> i64 {
    number_i64(event.get("time").unwrap_or(&Value::Null)).unwrap_or(0)
}

fn event_data(event: &SessionFormatEvent) -> SessionFormatJsonObject {
    event
        .get("data")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

fn number_i64(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_u64().and_then(|v| i64::try_from(v).ok()))
}

fn count_value(value: Option<&Value>, label: &str) -> Result<u64, SessionFormatError> {
    session_format_count(value.unwrap_or(&Value::Null), label)
}

fn safe_integer_value(value: Option<&Value>, label: &str) -> Result<i64, SessionFormatError> {
    session_format_safe_integer(value.unwrap_or(&Value::Null), label)
}

fn string_value<'a>(value: &'a Value, label: &str) -> Result<&'a str, SessionFormatError> {
    value
        .as_str()
        .ok_or_else(|| format_error(format!("{label} must be a string")))
}

fn exact_keys(
    record: &SessionFormatJsonObject,
    required: &[&str],
    optional: &[&str],
    label: &str,
) -> Result<(), SessionFormatError> {
    for key in required {
        if !record.contains_key(*key) {
            return Err(format_error(format!("{label} lacks required field {key}")));
        }
    }
    for key in record.keys() {
        if !required.contains(&key.as_str()) && !optional.contains(&key.as_str()) {
            return Err(format_error(format!("{label} has unexpected field {key}")));
        }
    }
    Ok(())
}

/// Exact top-level payload disposition frozen for released v0/v1 events.
/// The nested payload validators in this unit use these inventories before
/// interpreting migration-owned fields.
pub fn released_v1_payload_disposition(
    event_type: &str,
) -> Option<(&'static [&'static str], &'static [&'static str])> {
    match event_type {
        "agent-preset/selected" => Some((&["agentPreset"], &[])),
        "agent/inbox/spliced" => Some((
            &["target", "start", "inserted"],
            &["removedCount", "outcome"],
        )),
        "approval/asked" => Some((&["id", "toolName"], &["callId", "reason"])),
        "approval/decided" => Some((&["id", "outcome"], &[])),
        "approval/policy" => Some((&["policy"], &["source"])),
        "assistant/chunk" => Some((&["turn", "step", "chunk"], &[])),
        "assistant/message" => Some((&["turn", "step", "message"], &["usage", "interrupted"])),
        "command/done" => Some((&["commandId", "kind"], &["text", "sourceEventSeq"])),
        "command/run" => Some((&["commandId", "name", "source"], &["args"])),
        "compaction/end" => Some((&["compactionId", "turn"], &["sourceCommandId", "error"])),
        "compaction/prune" => Some((
            &["shadowedRange", "shadowedSeqs", "shadowedTokenCount"],
            &[],
        )),
        "compaction/start" => Some((&["compactionId", "turn"], &["sourceCommandId"])),
        "compaction/summary" => Some((
            &[
                "compactionId",
                "summary",
                "shadowedRange",
                "shadowedSeqs",
                "shadowedTokenCount",
                "provider",
                "model",
            ],
            &[
                "sourceCommandId",
                "maxTokens",
                "usage",
                "rawOutput",
                "llmStreamCall",
            ],
        )),
        "feedback/record" => Some((&["text"], &[])),
        "goal/change" => Some((
            &["kind", "version", "operation"],
            &[
                "goal",
                "roundsStarted",
                "createdAt",
                "updatedAt",
                "cleared",
                "clearedAt",
            ],
        )),
        "hook/invoked" => Some((&["turn", "point", "dialect", "handlerId"], &["matcher"])),
        "hook/result" => Some((
            &["turn", "point", "handlerId", "decision", "durationMs"],
            &["exitCode", "stderrSummary"],
        )),
        "llm/retry" => Some((
            &[
                "retryId",
                "turn",
                "step",
                "provider",
                "mode",
                "policyKey",
                "retry",
                "delayMs",
                "failure",
            ],
            &["maxRetries"],
        )),
        "llm/retry-started" => Some((&["retryId", "turn", "step", "retry"], &[])),
        "model/selection" => Some((&["provider", "model"], &["reasoningEffort"])),
        "permission/preset" => Some((&["preset"], &[])),
        "plan/mode" => Some((&["active"], &[])),
        "request/context" => Some((&["provider", "model"], &["contextWindow"])),
        "request/header" => Some((&["header", "reason"], &["startsSeries"])),
        "sandbox/mode" => Some((&["mode"], &["source"])),
        "schedule/change" => Some((&["version", "operation"], &["schedule", "id", "acceptedAt"])),
        "session-log-deepseek/delivery-accepted" => Some((&["sessionId", "throughSeq"], &[])),
        "session/end-seed" => Some((&[], &[])),
        "session/title" => Some((&["title", "messageSeqs", "source"], &[])),
        "session/title-llm-request" => Some((
            &[
                "titleProvider",
                "messageSeqs",
                "route",
                "system",
                "messages",
                "maxTokens",
            ],
            &[],
        )),
        "step/end" => Some((&["turn", "step"], &[])),
        "step/start" => Some((&["turn", "step"], &[])),
        "subagent/descriptor" => Some((
            &["version", "provider"],
            &[
                "mode",
                "label",
                "agentProvider",
                "agentModel",
                "agentReasoningEffort",
                "persona",
                "toolFilter",
            ],
        )),
        "subagent/model-selection-policy" => Some((&["allowedModels"], &[])),
        "team/member" => Some((&["version", "teamId", "member"], &[])),
        "team/message/delivered" => Some((&["version", "teamId", "messageId", "targetId"], &[])),
        "team/message/queued" => Some((&["version", "teamId", "message"], &[])),
        "team/task" => Some((&["version", "teamId", "task"], &[])),
        "todo/write" => Some((&["todos"], &[])),
        "tool-workflow/agent-end" => Some((&["runId", "seq", "outcome"], &[])),
        "tool-workflow/agent-start" => Some((&["runId", "seq", "label", "childId"], &["phase"])),
        "tool-workflow/run-end" => Some((&["runId", "stopReason"], &[])),
        "tool-workflow/run-start" => Some((&["runId", "name"], &[])),
        "tool/call" => Some((&["turn", "step", "callId", "name", "arguments"], &[])),
        "tool/code-dispatch" => Some((
            &[
                "rootCallId",
                "parentCallId",
                "subCallId",
                "name",
                "arguments",
                "isError",
                "content",
            ],
            &[],
        )),
        "tool/code-dispatch-start" => Some((
            &[
                "rootCallId",
                "parentCallId",
                "subCallId",
                "name",
                "arguments",
            ],
            &[],
        )),
        "tool/result" => Some((&["turn", "step", "message"], &["error", "meta"])),
        "turn/end" => Some((&["turn", "reason"], &[])),
        "turn/start" => Some((&["turn"], &[])),
        "user/message" => Some((&["role", "id", "content", "source"], &[])),
        "web/deepseek-search-llm-request" => Some((&["endpoint", "apiVersion", "body"], &[])),
        _ => None,
    }
}

/// Validate the migration-owned source envelope and exact released-v1 payload inventory.
/// Nested values that are opaque to the adjacent transformation remain lossless JSON.
pub fn assert_released_v1_event_payload(
    event: &SessionFormatEvent,
) -> Result<(), SessionFormatError> {
    let kind = event_type(event);
    let label = format!("{kind} {}", event_seq(event));
    let Some((required, optional)) = released_v1_payload_disposition(kind) else {
        return Err(refusal(format!(
            "format v1 contains unknown event type {} at seq {}",
            json!(kind),
            event_seq(event)
        )));
    };
    let data_value = event.get("data").unwrap_or(&Value::Null);
    let data = object(data_value, &format!("{label} data"))?;
    exact_keys(data, required, optional, &format!("{label} data"))?;

    // Validate every coordinate/reference the migration itself interprets.
    match kind {
        "assistant/chunk" | "assistant/message" | "step/start" | "step/end" | "tool/call"
        | "tool/result" => {
            count_value(data.get("turn"), &format!("{label} turn"))?;
            count_value(data.get("step"), &format!("{label} step"))?;
        }
        "turn/start" | "turn/end" => {
            count_value(data.get("turn"), &format!("{label} turn"))?;
        }
        "command/done" => {
            if let Some(source) = data.get("sourceEventSeq") {
                let source = count_value(Some(source), &format!("{label} sourceEventSeq"))?;
                if source >= event_seq(event) {
                    return Err(format_error(format!(
                        "{label} sourceEventSeq must name an earlier event"
                    )));
                }
            }
        }
        "compaction/prune" | "compaction/summary" => {
            validate_shadowed(data, event_seq(event), &label)?;
        }
        "session/title" | "session/title-llm-request" => {
            validate_seq_array(
                data.get("messageSeqs"),
                event_seq(event),
                &format!("{label} messageSeqs"),
            )?;
        }
        "session-log-deepseek/delivery-accepted" => {
            string_value(
                data.get("sessionId").unwrap_or(&Value::Null),
                &format!("{label} sessionId"),
            )?;
            let through = count_value(data.get("throughSeq"), &format!("{label} throughSeq"))?;
            if through >= event_seq(event) {
                return Err(format_error(format!(
                    "{label} throughSeq must name an earlier event"
                )));
            }
        }
        _ => {}
    }
    Ok(())
}

fn validate_shadowed(
    data: &SessionFormatJsonObject,
    seq: u64,
    label: &str,
) -> Result<(), SessionFormatError> {
    let range = object(
        data.get("shadowedRange").unwrap_or(&Value::Null),
        &format!("{label} shadowedRange"),
    )?;
    let start = count_value(range.get("start"), &format!("{label} shadowedRange start"))?;
    let end = count_value(range.get("end"), &format!("{label} shadowedRange end"))?;
    if start > end || end >= seq {
        return Err(format_error(format!(
            "{label} shadowedRange must precede its event"
        )));
    }
    validate_seq_array(
        data.get("shadowedSeqs"),
        seq,
        &format!("{label} shadowedSeqs"),
    )?;
    count_value(
        data.get("shadowedTokenCount"),
        &format!("{label} shadowedTokenCount"),
    )?;
    Ok(())
}

fn validate_seq_array(
    value: Option<&Value>,
    before: u64,
    label: &str,
) -> Result<(), SessionFormatError> {
    let Some(array) = value.and_then(Value::as_array) else {
        return Err(format_error(format!("{label} must be an array")));
    };
    let mut previous = None;
    for member in array {
        let seq = count_value(Some(member), label)?;
        if seq >= before || previous.is_some_and(|last| seq <= last) {
            return Err(format_error(format!(
                "{label} must contain unique increasing earlier seqs"
            )));
        }
        previous = Some(seq);
    }
    Ok(())
}

/// Validate the exact logical header written by released v2.
pub fn assert_released_v2_header(header: &SessionFormatHeader) -> Result<(), SessionFormatError> {
    exact_keys(
        header,
        &["version", "id", "createdAt", "isSeeded", "delegationDepth"],
        &["cwd", "parentSession", "origin", "agentPreset"],
        "format v2 header",
    )?;
    if header.get("version") != Some(&json!(2)) {
        return Err(format_error("expected format v2 header"));
    }
    if !header.get("id").is_some_and(Value::is_string) {
        return Err(format_error("format v2 header id must be a string"));
    }
    count_value(header.get("createdAt"), "format v2 header createdAt")?;
    count_value(
        header.get("delegationDepth"),
        "format v2 header delegationDepth",
    )?;
    if !header.get("isSeeded").is_some_and(Value::is_boolean) {
        return Err(format_error("format v2 header isSeeded must be boolean"));
    }
    if let Some(cwd) = header.get("cwd") {
        let cwd = string_value(cwd, "format v2 header cwd")?;
        if !std::path::Path::new(cwd).is_absolute() {
            return Err(format_error("format v2 header cwd must be absolute"));
        }
    }
    for key in ["parentSession", "agentPreset"] {
        if let Some(value) = header.get(key) {
            string_value(value, &format!("format v2 header {key}"))?;
        }
    }
    if let Some(origin) = header.get("origin") {
        if origin != &json!("subagent") {
            return Err(format_error("format v2 header origin must be \"subagent\""));
        }
    }
    Ok(())
}

/// Validate the exact logical header written by released v1. This is the narrow
/// cross-edge source facade required by this migration; the v0-to-v1 crate owns
/// complete released-v0/v1 artifact validation.
pub fn assert_released_v1_header(header: &SessionFormatHeader) -> Result<(), SessionFormatError> {
    exact_keys(
        header,
        &["version", "id", "createdAt", "isSeeded", "delegationDepth"],
        &["cwd", "parentSession", "origin", "agentPreset"],
        "format v1 header",
    )?;
    if header.get("version") != Some(&json!(1)) {
        return Err(format_error("expected format v1 header"));
    }
    if !header.get("id").is_some_and(Value::is_string)
        || !header.get("isSeeded").is_some_and(Value::is_boolean)
    {
        return Err(format_error(
            "format v1 header id/isSeeded have invalid types",
        ));
    }
    count_value(header.get("createdAt"), "format v1 header createdAt")?;
    count_value(
        header.get("delegationDepth"),
        "format v1 header delegationDepth",
    )?;
    if let Some(cwd) = header.get("cwd") {
        let cwd = string_value(cwd, "format v1 header cwd")?;
        if !std::path::Path::new(cwd).is_absolute() {
            return Err(format_error("format v1 header cwd must be absolute"));
        }
    }
    Ok(())
}

/// Frozen physical JSON codec for released v2.
pub struct ReleasedV2SessionFormatCodec;

impl ReleasedV2SessionFormatCodec {
    fn encode_header_impl(
        header: &SessionFormatHeader,
        inherited_event_count: u64,
    ) -> Result<SessionFormatJsonObject, SessionFormatError> {
        assert_released_v2_header(header)?;
        session_format_count(
            &Value::from(inherited_event_count),
            "format v2 inherited event count",
        )?;
        if header.get("isSeeded") != Some(&json!(true)) && inherited_event_count != 0 {
            return Err(format_error(
                "unseeded format v2 Session has inherited events",
            ));
        }
        let mut physical = SessionFormatJsonObject::new();
        physical.insert("type".into(), json!("session"));
        physical.insert("version".into(), json!(2));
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
            if let Some(value) = header.get(key) {
                physical.insert(key.into(), value.clone());
            }
        }
        Ok(physical)
    }

    fn encode_event_impl(
        event: &SessionFormatEvent,
    ) -> Result<SessionFormatJsonObject, SessionFormatError> {
        let mut encoded = event.clone();
        if let Some(sources) = event.get("sourceEventSeqs") {
            encoded.insert("sourceEventSeqs".into(), encode_seq_ranges(sources)?);
        }
        Ok(encoded)
    }
}

impl SessionFormatCodec for ReleasedV2SessionFormatCodec {
    fn version(&self) -> u64 {
        2
    }

    fn decode_header(&self, value: &Value) -> Result<SessionFormatHeader, SessionFormatError> {
        decode_physical_header(value)
    }

    fn create_decoder(
        &self,
        header_value: &Value,
        recovery: SessionFormatRecovery,
    ) -> Result<Box<dyn SessionFormatArtifactDecoder>, SessionFormatError> {
        Ok(Box::new(ReleasedV2Decoder {
            header: decode_physical_header(header_value)?,
            recovery,
            row_index: 0,
            event_count: 0,
            inherited_event_count: None,
            issue: None,
        }))
    }
}

impl SessionFormatCurrentEncoder for ReleasedV2SessionFormatCodec {
    fn encode_header(
        &self,
        header: &SessionFormatHeader,
        inherited_event_count: u64,
    ) -> Result<SessionFormatJsonObject, SessionFormatError> {
        Self::encode_header_impl(header, inherited_event_count)
    }

    fn encode_event(
        &self,
        event: &SessionFormatEvent,
    ) -> Result<SessionFormatJsonObject, SessionFormatError> {
        Self::encode_event_impl(event)
    }
}

fn decode_physical_header(value: &Value) -> Result<SessionFormatHeader, SessionFormatError> {
    let record = object(value, "released v2 physical header")?;
    exact_keys(
        record,
        &[
            "type",
            "version",
            "id",
            "createdAt",
            "isSeeded",
            "delegationDepth",
        ],
        &["cwd", "parentSession", "origin", "agentPreset"],
        "released v2 physical header",
    )?;
    if record.get("type") != Some(&json!("session")) || record.get("version") != Some(&json!(2)) {
        return Err(format_error("expected released v2 physical Session header"));
    }
    let mut header = SessionFormatHeader::new();
    header.insert("version".into(), json!(2));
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
        if let Some(value) = record.get(key) {
            header.insert(key.into(), value.clone());
        }
    }
    assert_released_v2_header(&header)?;
    Ok(header)
}

struct ReleasedV2Decoder {
    header: SessionFormatHeader,
    recovery: SessionFormatRecovery,
    row_index: u64,
    event_count: u64,
    inherited_event_count: Option<u64>,
    issue: Option<SessionFormatError>,
}

impl SessionFormatArtifactDecoder for ReleasedV2Decoder {
    fn header(&self) -> &SessionFormatHeader {
        &self.header
    }

    fn header_inherited_event_count(&self) -> Option<u64> {
        None
    }

    fn decode_row(
        &mut self,
        row_value: Value,
        context: &mut dyn SessionFormatMigrationContext,
    ) -> Result<(), SessionFormatError> {
        let current_row = self.row_index;
        self.row_index += 1;
        let event = match decode_v2_event(&row_value, current_row) {
            Ok(event) => event,
            Err(error) => {
                if self.recovery == SessionFormatRecovery::Strict {
                    return Err(error);
                }
                if self.issue.is_none() {
                    self.issue = Some(error);
                }
                return Ok(());
            }
        };
        if let Some(issue) = &self.issue {
            if event_type(&event) == "turn/end" {
                return Err(clone_error(issue));
            }
            return Ok(());
        }
        let seq = count_value(
            event.get("seq"),
            &format!("released v2 row {current_row} seq"),
        )?;
        if seq != self.event_count {
            let gap = format_error(format!(
                "released v2 row {current_row} has seq gap (expected {}, got {seq})",
                self.event_count
            ));
            if self.recovery == SessionFormatRecovery::Strict {
                return Err(gap);
            }
            if event_type(&event) == "turn/end" {
                return Err(gap);
            }
            self.issue = Some(gap);
            return Ok(());
        }
        self.event_count += 1;
        if event_type(&event) == "session/end-seed" {
            if let Some(data) = event.get("data").and_then(Value::as_object) {
                if data.get("inherited") == Some(&json!(true)) {
                    self.inherited_event_count = Some(seq);
                }
            }
        }
        context.emit_event(event);
        Ok(())
    }

    fn finish(
        &mut self,
        _context: &mut dyn SessionFormatMigrationContext,
    ) -> Result<u64, SessionFormatError> {
        let seeded = self.header.get("isSeeded") == Some(&json!(true));
        if seeded && self.inherited_event_count.is_none() {
            return Err(format_error(
                "released v2 seeded Session lacks an inherited end-seed marker",
            ));
        }
        if !seeded && self.inherited_event_count.is_some() {
            return Err(format_error(
                "released v2 unseeded Session contains an inherited end-seed marker",
            ));
        }
        Ok(self.inherited_event_count.unwrap_or(0))
    }
}

fn clone_error(error: &SessionFormatError) -> SessionFormatError {
    // SessionFormatError is intentionally cloneable in this codebase.
    error.clone()
}

fn decode_v2_event(
    value: &Value,
    row_index: u64,
) -> Result<SessionFormatEvent, SessionFormatError> {
    let record = object(value, &format!("released v2 row {row_index}"))?;
    exact_keys(
        record,
        &["type", "seq", "time", "data"],
        &["ignorable", "sourceEventSeqs", "surfaceOp"],
        &format!("released v2 row {row_index}"),
    )?;
    if !record.get("type").is_some_and(Value::is_string) {
        return Err(format_error(format!(
            "released v2 row {row_index} type must be a string"
        )));
    }
    safe_integer_value(
        record.get("time"),
        &format!("released v2 row {row_index} time"),
    )?;
    if let Some(ignorable) = record.get("ignorable") {
        if ignorable != &json!(true) {
            return Err(format_error(format!(
                "released v2 row {row_index} ignorable must be true when present"
            )));
        }
    }
    let mut event = record.clone();
    if let Some(sources) = record.get("sourceEventSeqs") {
        let seq = count_value(
            record.get("seq"),
            &format!("released v2 row {row_index} seq"),
        )?;
        event.insert("sourceEventSeqs".into(), decode_seq_ranges(sources, seq)?);
    }
    Ok(event)
}

pub fn decode_seq_ranges(value: &Value, max_entries: u64) -> Result<Value, SessionFormatError> {
    let Some(entries) = value.as_array() else {
        return Err(format_error("sourceEventSeqs must be an array"));
    };
    let mut output = Vec::<u64>::new();
    let mut has_range = false;
    for entry in entries {
        if let Some(range) = entry.as_array() {
            if range.len() != 2 {
                return Err(format_error(
                    "sourceEventSeqs range must be a [start, end] pair",
                ));
            }
            let start = count_value(range.first(), "sourceEventSeqs range start")?;
            let end = count_value(range.get(1), "sourceEventSeqs range end")?;
            if start > end
                || end >= max_entries
                || end - start + 1 > max_entries.saturating_sub(output.len() as u64)
            {
                return Err(format_error("sourceEventSeqs range exceeds its event seq"));
            }
            output.extend(start..=end);
            has_range = true;
        } else {
            output.push(count_value(Some(entry), "sourceEventSeqs member")?);
        }
    }
    let mut seen = std::collections::HashSet::new();
    for source in &output {
        if *source >= max_entries || !seen.insert(*source) {
            return Err(format_error(
                "sourceEventSeqs ranges must contain unique earlier seqs",
            ));
        }
    }
    if has_range && output.windows(2).any(|pair| pair[1] <= pair[0]) {
        return Err(format_error(
            "sourceEventSeqs ranges must be strictly increasing",
        ));
    }
    Ok(Value::Array(output.into_iter().map(|v| json!(v)).collect()))
}

fn encode_seq_ranges(value: &Value) -> Result<Value, SessionFormatError> {
    let Some(values) = value.as_array() else {
        return Err(format_error("sourceEventSeqs must be an array"));
    };
    let mut numbers = Vec::with_capacity(values.len());
    for value in values {
        numbers.push(count_value(Some(value), "sourceEventSeqs member")?);
    }
    if numbers.windows(2).any(|pair| pair[1] <= pair[0]) {
        return Ok(Value::Array(
            numbers.into_iter().map(|v| json!(v)).collect(),
        ));
    }
    let mut output = Vec::new();
    let mut index = 0usize;
    while index < numbers.len() {
        let start = numbers[index];
        let mut end = start;
        while index + 1 < numbers.len() && numbers[index + 1] == end + 1 {
            index += 1;
            end += 1;
        }
        if end - start >= 2 {
            output.push(json!([start, end]));
        } else {
            output.push(json!(start));
            if end - start == 1 {
                output.push(json!(end));
            }
        }
        index += 1;
    }
    Ok(Value::Array(output))
}

// ---------------------------------------------------------------------------
// Assistant stream accumulation
// ---------------------------------------------------------------------------

#[derive(Debug)]
enum MutableStreamRecord {
    Text {
        kind: &'static str,
        time0: i64,
        index: u64,
        dt: Vec<i64>,
        texts: Vec<String>,
        last_time: i64,
    },
    Tool {
        time0: i64,
        index: u64,
        dt: Vec<i64>,
        id: String,
        name: Option<String>,
        args: Vec<String>,
        last_time: i64,
    },
    Raw {
        time: i64,
        chunk: Value,
    },
}

impl MutableStreamRecord {
    fn snapshot(&self) -> Value {
        match self {
            Self::Text {
                kind,
                time0,
                index,
                dt,
                texts,
                ..
            } => json!({
                "type": kind,
                "time0": time0,
                "index": index,
                "dt": dt,
                "texts": texts,
            }),
            Self::Tool {
                time0,
                index,
                dt,
                id,
                name,
                args,
                ..
            } => {
                let mut record = json!({
                    "type": "tool-call-chunks",
                    "time0": time0,
                    "index": index,
                    "dt": dt,
                    "id": id,
                    "args": args,
                });
                if let Some(name) = name {
                    record
                        .as_object_mut()
                        .unwrap()
                        .insert("name".into(), json!(name));
                }
                record
            }
            Self::Raw { time, chunk } => json!({"type":"chunk","time":time,"chunk":chunk}),
        }
    }
}

/// Incrementally compacts one attempt without retaining a second raw-chunk list.
#[derive(Debug, Default)]
pub struct AssistantStreamAccumulator {
    records: Vec<MutableStreamRecord>,
}

impl AssistantStreamAccumulator {
    pub fn push(&mut self, time: i64, chunk: &Value) -> Result<(), SessionFormatError> {
        session_format_safe_integer(&json!(time), "Assistant stream time")?;
        let chunk_object = object(chunk, "Assistant stream chunk")?;
        let kind = chunk_object
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| format_error("Assistant stream chunk type must be a string"))?;
        match kind {
            "text-delta" | "reasoning-delta" => {
                let index = count_value(chunk_object.get("index"), &format!("{kind} index"))?;
                let text = string_value(
                    chunk_object.get("text").unwrap_or(&Value::Null),
                    &format!("{kind} text"),
                )?;
                let packed_kind = if kind == "text-delta" {
                    "text-chunks"
                } else {
                    "reasoning-chunks"
                };
                let mut appended = false;
                if let Some(MutableStreamRecord::Text {
                    kind: previous_kind,
                    index: previous_index,
                    dt,
                    texts,
                    last_time,
                    ..
                }) = self.records.last_mut()
                {
                    if *previous_kind == packed_kind && *previous_index == index {
                        if let Some(gap) = safe_gap(*last_time, time) {
                            dt.push(gap);
                            texts.push(text.to_owned());
                            *last_time = time;
                            appended = true;
                        }
                    }
                }
                if !appended {
                    self.records.push(MutableStreamRecord::Text {
                        kind: packed_kind,
                        time0: time,
                        index,
                        dt: Vec::new(),
                        texts: vec![text.to_owned()],
                        last_time: time,
                    });
                }
            }
            "tool-call-delta" => {
                let index = count_value(chunk_object.get("index"), "tool-call-delta index")?;
                let id = string_value(
                    chunk_object.get("id").unwrap_or(&Value::Null),
                    "tool-call-delta id",
                )?;
                let name = match chunk_object.get("name") {
                    Some(value) => Some(string_value(value, "tool-call-delta name")?.to_owned()),
                    None => None,
                };
                let arguments_delta = string_value(
                    chunk_object.get("argumentsDelta").unwrap_or(&Value::Null),
                    "tool-call-delta argumentsDelta",
                )?;
                if id.is_empty() || name.as_deref() == Some("") {
                    self.records.push(MutableStreamRecord::Raw {
                        time,
                        chunk: chunk.clone(),
                    });
                    return Ok(());
                }
                let mut appended = false;
                if let Some(MutableStreamRecord::Tool {
                    index: previous_index,
                    dt,
                    id: previous_id,
                    name: previous_name,
                    args,
                    last_time,
                    ..
                }) = self.records.last_mut()
                {
                    if *previous_index == index
                        && previous_id == id
                        && *previous_name == name
                        && safe_gap(*last_time, time).is_some()
                    {
                        dt.push(safe_gap(*last_time, time).unwrap());
                        args.push(arguments_delta.to_owned());
                        *last_time = time;
                        appended = true;
                    }
                }
                if !appended {
                    self.records.push(MutableStreamRecord::Tool {
                        time0: time,
                        index,
                        dt: Vec::new(),
                        id: id.to_owned(),
                        name,
                        args: vec![arguments_delta.to_owned()],
                        last_time: time,
                    });
                }
            }
            "block-start" | "block-end" | "usage" | "finish" => {
                self.records.push(MutableStreamRecord::Raw {
                    time,
                    chunk: chunk.clone(),
                });
            }
            _ => {
                return Err(format_error(format!(
                    "Assistant stream chunk type {kind} is unknown"
                )));
            }
        }
        Ok(())
    }

    pub fn snapshot(&self) -> Vec<Value> {
        self.records
            .iter()
            .map(MutableStreamRecord::snapshot)
            .collect()
    }
}

fn safe_gap(previous: i64, next: i64) -> Option<i64> {
    let gap = next.checked_sub(previous)?;
    if previous.checked_add(gap) == Some(next) {
        Some(gap)
    } else {
        None
    }
}

fn record_last_time(record: &Value) -> i64 {
    let Some(object) = record.as_object() else {
        return 0;
    };
    if object.get("type") == Some(&json!("chunk")) {
        return number_i64(object.get("time").unwrap_or(&Value::Null)).unwrap_or(0);
    }
    let mut time = number_i64(object.get("time0").unwrap_or(&Value::Null)).unwrap_or(0);
    if let Some(gaps) = object.get("dt").and_then(Value::as_array) {
        for gap in gaps {
            time += number_i64(gap).unwrap_or(0);
        }
    }
    time
}

fn mutable_stream_record(record: &Value) -> Value {
    record.clone()
}

fn append_stream_record(group: &mut AttemptGroup, source: Value, last_time: i64, owned: bool) {
    let source_type = source.get("type").and_then(Value::as_str).unwrap_or("");
    if source_type == "chunk" || group.stream.last().is_none() {
        group.stream.push(StreamEntry {
            record: source,
            last_time,
        });
        return;
    }
    let source_index = source.get("index").and_then(Value::as_u64);
    let source_time0 = number_i64(source.get("time0").unwrap_or(&Value::Null)).unwrap_or(0);
    let should_append = {
        let previous = group.stream.last().unwrap();
        let previous_type = previous
            .record
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("");
        if previous_type != source_type {
            false
        } else {
            let previous_index = previous.record.get("index").and_then(Value::as_u64);
            let gap = source_time0.checked_sub(previous.last_time);
            if previous_index != source_index || gap.is_none() {
                false
            } else if source_type == "tool-call-chunks" {
                previous.record.get("id") == source.get("id")
                    && previous.record.get("name") == source.get("name")
            } else {
                source_type == "text-chunks" || source_type == "reasoning-chunks"
            }
        }
    };
    if !should_append {
        group.stream.push(StreamEntry {
            record: if owned {
                source
            } else {
                mutable_stream_record(&source)
            },
            last_time,
        });
        return;
    }

    let gap = {
        let previous = group.stream.last().unwrap();
        source_time0 - previous.last_time
    };
    let previous = group.stream.last_mut().unwrap();
    let previous_record = previous.record.as_object_mut().unwrap();
    let source_object = source.as_object().unwrap();
    let dt = previous_record
        .entry("dt")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .unwrap();
    dt.push(json!(gap));
    if let Some(values) = source_object.get("dt").and_then(Value::as_array) {
        dt.extend(values.iter().cloned());
    }
    let member_key = if source_type == "tool-call-chunks" {
        "args"
    } else {
        "texts"
    };
    let target = previous_record
        .entry(member_key)
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .unwrap();
    if let Some(values) = source_object.get(member_key).and_then(Value::as_array) {
        target.extend(values.iter().cloned());
    }
    previous.last_time = last_time;
}

fn flush_accumulator(group: &mut AttemptGroup) {
    let Some(accumulator) = group.accumulator.take() else {
        return;
    };
    for record in accumulator.snapshot() {
        let last = record_last_time(&record);
        append_stream_record(group, record, last, false);
    }
}

fn stream_of(group: &mut AttemptGroup) -> Value {
    flush_accumulator(group);
    Value::Array(
        group
            .stream
            .iter()
            .map(|entry| entry.record.clone())
            .collect(),
    )
}

// ---------------------------------------------------------------------------
// v1 -> v2 migration
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct Span {
    first_seq: u64,
    event_count: u64,
}

#[derive(Debug)]
struct StreamEntry {
    record: Value,
    last_time: i64,
}

#[derive(Debug)]
struct AttemptGroup {
    turn: u64,
    step: u64,
    spans: Vec<Span>,
    stream: Vec<StreamEntry>,
    accumulator: Option<AssistantStreamAccumulator>,
    chunk_count: u64,
    last_chunk_seq: Option<u64>,
    last_chunk_time: Option<i64>,
    terminal: bool,
}

fn attempt_group(turn: u64, step: u64) -> AttemptGroup {
    AttemptGroup {
        turn,
        step,
        spans: Vec::new(),
        stream: Vec::new(),
        accumulator: None,
        chunk_count: 0,
        last_chunk_seq: None,
        last_chunk_time: None,
        terminal: false,
    }
}

fn record_chunk_span(group: &mut AttemptGroup, first_seq: u64, event_count: u64, last_time: i64) {
    if let Some(previous) = group.spans.last_mut() {
        if previous.first_seq + previous.event_count == first_seq {
            previous.event_count += event_count;
        } else {
            group.spans.push(Span {
                first_seq,
                event_count,
            });
        }
    } else {
        group.spans.push(Span {
            first_seq,
            event_count,
        });
    }
    group.chunk_count += event_count;
    group.last_chunk_seq = Some(first_seq + event_count - 1);
    group.last_chunk_time = Some(last_time);
}

fn matches_chunk_sources(group: &AttemptGroup, sources: &[Value]) -> bool {
    if sources.len() as u64 != group.chunk_count {
        return false;
    }
    let mut index = 0usize;
    for span in &group.spans {
        for offset in 0..span.event_count {
            let expected = span.first_seq + offset;
            if sources.get(index).and_then(Value::as_u64) != Some(expected) {
                return false;
            }
            index += 1;
        }
    }
    true
}

#[derive(Debug)]
struct StreamingAttempt {
    group: AttemptGroup,
    after_last_chunk: Vec<SessionFormatEvent>,
}

#[derive(Debug, Default)]
struct LegacyTurnState {
    open_turn: Option<u64>,
    open_step: Option<u64>,
    previous: Option<SessionFormatEvent>,
}

fn legacy_turn_state() -> LegacyTurnState {
    LegacyTurnState::default()
}

#[derive(Debug)]
struct ReleasedV1ToV2State {
    source_header: SessionFormatHeader,
    source_cut: u64,
    mapping: HashMap<u64, u64>,
    legacy_turns: LegacyTurnState,
    pending: Option<StreamingAttempt>,
    target_seq: u64,
    target_cut: Option<u64>,
    last_time: i64,
}

/// Adjacent migration that embeds released-v1 top-level Assistant chunks.
pub struct SessionFormatV1ToV2Migration;

impl SessionFormatMigration for SessionFormatV1ToV2Migration {
    fn name(&self) -> &str {
        "@deepseek-ai/dsh-session-format-v1-to-v2"
    }

    fn from_version(&self) -> u64 {
        1
    }

    fn to_version(&self) -> u64 {
        2
    }

    fn migrate_header(
        &self,
        header: &SessionFormatHeader,
    ) -> Result<SessionFormatHeader, SessionFormatError> {
        assert_released_v1_header(header)?;
        let mut target = header.clone();
        target.insert("version".into(), json!(2));
        Ok(target)
    }

    fn create_stage(
        &self,
        input: SessionFormatMigrationStageInput,
    ) -> Result<Box<dyn SessionFormatMigrationStage>, SessionFormatError> {
        assert_released_v1_header(&input.source_header)?;
        let source_cut = input.source_inherited_event_count.ok_or_else(|| {
            format_error("format v1 inherited event count must be a non-negative safe integer")
        })?;
        let target_cut = if input.source_header.get("isSeeded") == Some(&json!(true)) {
            None
        } else {
            Some(0)
        };
        let state = ReleasedV1ToV2State {
            last_time: input
                .source_header
                .get("createdAt")
                .and_then(Value::as_i64)
                .unwrap_or(0),
            source_header: input.source_header,
            source_cut,
            mapping: HashMap::new(),
            legacy_turns: legacy_turn_state(),
            pending: None,
            target_seq: 0,
            target_cut,
        };
        Ok(Box::new(ReleasedV1ToV2Stage {
            state,
            validate_decoded_payloads: input.source_kind
                == dsh_session_session_format::units::u034a::SessionFormatMigrationSourceKind::Decoded,
        }))
    }

    fn validate_target_header(
        &self,
        header: &SessionFormatHeader,
    ) -> Result<(), SessionFormatError> {
        assert_released_v2_header(header)
    }
}

struct ReleasedV1ToV2Stage {
    state: ReleasedV1ToV2State,
    validate_decoded_payloads: bool,
}

impl SessionFormatMigrationStage for ReleasedV1ToV2Stage {
    fn header_inherited_event_count(&self) -> Option<u64> {
        self.state.target_cut
    }

    fn transform_event(
        &mut self,
        event: SessionFormatEvent,
        context: &mut dyn SessionFormatMigrationContext,
    ) -> Result<(), SessionFormatError> {
        if self.validate_decoded_payloads && event_type(&event) != "assistant/chunk" {
            assert_released_v1_event_payload(&event)?;
        }
        transform_released_event(&mut self.state, event, context)
    }

    fn transform_run(
        &mut self,
        run: Box<dyn SessionFormatEventRun>,
        context: &mut dyn SessionFormatMigrationContext,
    ) -> Result<(), SessionFormatError> {
        if let Some(view) = run.released_assistant_chunk_run() {
            transform_released_run(&mut self.state, view, context)
        } else {
            for event in run.expand() {
                self.transform_event(event, context)?;
            }
            Ok(())
        }
    }

    fn finish(
        &mut self,
        context: &mut dyn SessionFormatMigrationContext,
    ) -> Result<u64, SessionFormatError> {
        finish_migration(&mut self.state, context)
    }
}

fn make_event(kind: &str, seq: u64, time: i64, data: Value) -> SessionFormatEvent {
    let mut event = SessionFormatEvent::new();
    event.insert("type".into(), json!(kind));
    event.insert("seq".into(), json!(seq));
    event.insert("time".into(), json!(time));
    event.insert("data".into(), data);
    event
}

fn transform_released_event(
    state: &mut ReleasedV1ToV2State,
    event: SessionFormatEvent,
    context: &mut dyn SessionFormatMigrationContext,
) -> Result<(), SessionFormatError> {
    if event_type(&event) == "assistant/chunk" {
        assert_chunk_envelope(&event)?;
    }
    if released_v1_payload_disposition(event_type(&event)).is_none() {
        return Err(refusal(format!(
            "format v1 contains unknown event type {} at seq {}",
            json!(event_type(&event)),
            event_seq(&event)
        )));
    }
    let interrupted = legacy_interrupted_turn(&state.legacy_turns, &event)?;
    if event_type(&event) == "turn/start"
        && state.legacy_turns.open_turn.is_some()
        && interrupted.is_none()
    {
        let data = event_data(&event);
        return Err(refusal(format!(
            "turn/start {} does not close the prior turn",
            json!(data.get("turn"))
        )));
    }
    assert_source_delivery_marker(state, &event)?;
    observe_legacy_turn(&mut state.legacy_turns, &event);
    state.last_time = event_time(&event);
    if let Some(interrupted) = interrupted {
        finish_attempt(state, context)?;
        emit_generated(state, event_seq(&event), interrupted, context)?;
    }
    if let Some((change, message)) = split_legacy_goal_change(&event) {
        emit_generated(state, event_seq(&event), change, context)?;
        emit_source(state, message, context)?;
        return Ok(());
    }
    match event_type(&event) {
        "assistant/chunk" => transform_chunk(state, event, context),
        "assistant/message" => transform_message(state, event, context),
        kind if closes_attempt(kind) => {
            finish_attempt(state, context)?;
            emit_source(state, event, context)
        }
        _ => {
            if let Some(pending) = &mut state.pending {
                pending.after_last_chunk.push(event);
                Ok(())
            } else {
                emit_source(state, event, context)
            }
        }
    }
}

fn assert_chunk_envelope(event: &SessionFormatEvent) -> Result<(), SessionFormatError> {
    exact_keys(
        event,
        &["type", "seq", "time", "data"],
        &["ignorable", "sourceEventSeqs", "surfaceOp"],
        &format!("assistant/chunk {}", event_seq(event)),
    )?;
    if let Some(ignorable) = event.get("ignorable") {
        if ignorable != &json!(true) {
            return Err(refusal(format!(
                "assistant/chunk {} ignorable must be true when present",
                event_seq(event)
            )));
        }
    }
    Ok(())
}

fn assert_source_delivery_marker(
    state: &ReleasedV1ToV2State,
    event: &SessionFormatEvent,
) -> Result<(), SessionFormatError> {
    if event_type(&event) != "session-log-deepseek/delivery-accepted" {
        return Ok(());
    }
    let data = event_data(event);
    let inherited =
        state.source_header.contains_key("parentSession") && event_seq(event) < state.source_cut;
    if data.get("sessionFormatVersion") == Some(&json!(1))
        && !inherited
        && data.get("sessionId") != state.source_header.get("id")
    {
        return Err(refusal(
            "current-generation delivery marker names the wrong Session",
        ));
    }
    Ok(())
}

fn transform_released_run(
    state: &mut ReleasedV1ToV2State,
    run: ReleasedAssistantChunkRunView,
    context: &mut dyn SessionFormatMigrationContext,
) -> Result<(), SessionFormatError> {
    state.legacy_turns.previous = None;
    state.last_time = run.last_time;
    let should_finish = state.pending.as_ref().is_some_and(|pending| {
        pending.group.terminal || pending.group.turn != run.turn || pending.group.step != run.step
    });
    if should_finish {
        finish_attempt(state, context)?;
    } else if state.pending.is_some() {
        flush_buffered(state, context)?;
    }
    if state.pending.is_none() {
        state.pending = Some(StreamingAttempt {
            group: attempt_group(run.turn, run.step),
            after_last_chunk: Vec::new(),
        });
    }
    assert_attempt_range(state, run.first_seq, run.last_seq)?;
    let pending = state.pending.as_mut().unwrap();
    flush_accumulator(&mut pending.group);
    append_stream_record(
        &mut pending.group,
        Value::Object(run.stream),
        run.last_time,
        true,
    );
    record_chunk_span(
        &mut pending.group,
        run.first_seq,
        run.last_seq + 1 - run.first_seq,
        run.last_time,
    );
    Ok(())
}

fn finish_migration(
    state: &mut ReleasedV1ToV2State,
    context: &mut dyn SessionFormatMigrationContext,
) -> Result<u64, SessionFormatError> {
    finish_attempt(state, context)?;
    if state.source_header.get("isSeeded") == Some(&json!(true)) && state.target_cut.is_none() {
        state.target_cut = Some(state.target_seq);
        let marker = make_event(
            "session/end-seed",
            state.target_seq,
            state.last_time,
            json!({"inherited": true}),
        );
        context.emit_event(marker);
        state.target_seq += 1;
    }
    Ok(state.target_cut.unwrap_or(0))
}

fn transform_chunk(
    state: &mut ReleasedV1ToV2State,
    event: SessionFormatEvent,
    context: &mut dyn SessionFormatMigrationContext,
) -> Result<(), SessionFormatError> {
    let data = event_data(&event);
    let label = format!("assistant/chunk {}", event_seq(&event));
    let turn = count_value(data.get("turn"), &format!("{label} turn"))?;
    let step = count_value(data.get("step"), &format!("{label} step"))?;
    let chunk = data.get("chunk").cloned().unwrap_or(Value::Null);
    let should_finish = state.pending.as_ref().is_some_and(|pending| {
        pending.group.terminal || pending.group.turn != turn || pending.group.step != step
    });
    if should_finish {
        finish_attempt(state, context)?;
    } else if state.pending.is_some() {
        flush_buffered(state, context)?;
    }
    if state.pending.is_none() {
        state.pending = Some(StreamingAttempt {
            group: attempt_group(turn, step),
            after_last_chunk: Vec::new(),
        });
    }
    let seq = event_seq(&event);
    let time = event_time(&event);
    {
        let source_cut = state.source_cut;
        let pending = state.pending.as_mut().unwrap();
        assert_attempt_cut_for_cut(source_cut, &pending.group, seq)?;
        pending
            .group
            .accumulator
            .get_or_insert_with(Default::default)
            .push(time, &chunk)?;
        record_chunk_span(&mut pending.group, seq, 1, time);
        if chunk.get("type") == Some(&json!("finish")) {
            pending.group.terminal = true;
        }
    }
    Ok(())
}

fn transform_message(
    state: &mut ReleasedV1ToV2State,
    event: SessionFormatEvent,
    context: &mut dyn SessionFormatMigrationContext,
) -> Result<(), SessionFormatError> {
    let data = event_data(&event);
    let label = format!("assistant/message {}", event_seq(&event));
    let turn = count_value(data.get("turn"), &format!("{label} turn"))?;
    let step = count_value(data.get("step"), &format!("{label} step"))?;
    let sources = event
        .get("sourceEventSeqs")
        .and_then(Value::as_array)
        .cloned();
    let pending_matches = state
        .pending
        .as_ref()
        .is_some_and(|pending| pending.group.turn == turn && pending.group.step == step);
    if state.pending.is_some() && !pending_matches {
        finish_attempt(state, context)?;
        let group = attempt_group(turn, step);
        emit_source(state, message_event(event, group), context)?;
        return Ok(());
    }
    let Some(sources) = sources else {
        if state.pending.is_some() {
            return Err(refusal(format!(
                "assistant/message {} does not cite its complete v1 chunk attempt",
                event_seq(&event)
            )));
        }
        let group = attempt_group(turn, step);
        emit_source(state, message_event(event, group), context)?;
        return Ok(());
    };
    if sources.is_empty() {
        finish_attempt(state, context)?;
        let group = attempt_group(turn, step);
        emit_source(state, message_event(event, group), context)?;
        return Ok(());
    }
    let matches = state
        .pending
        .as_ref()
        .is_some_and(|pending| matches_chunk_sources(&pending.group, &sources));
    if !matches {
        return Err(refusal(format!(
            "assistant/message {} chunk references are not one complete ordered attempt",
            event_seq(&event)
        )));
    }
    let seq = event_seq(&event);
    {
        let source_cut = state.source_cut;
        let pending = state.pending.as_mut().unwrap();
        assert_attempt_cut_for_cut(source_cut, &pending.group, seq)?;
        pending.group.terminal = true;
    }
    flush_buffered(state, context)?;
    let pending = state.pending.take().unwrap();
    emit_source(state, message_event(event, pending.group), context)?;
    Ok(())
}

fn finish_attempt(
    state: &mut ReleasedV1ToV2State,
    context: &mut dyn SessionFormatMigrationContext,
) -> Result<(), SessionFormatError> {
    if state.pending.is_none() {
        return Ok(());
    }
    let mut pending = state.pending.take().unwrap();
    let origin = pending
        .group
        .last_chunk_seq
        .ok_or_else(|| refusal("assistant attempt lacks chunks"))?;
    let event = attempt_event(&mut pending.group);
    emit_generated(state, origin, event, context)?;
    for buffered in pending.after_last_chunk {
        emit_source(state, buffered, context)?;
    }
    Ok(())
}

fn flush_buffered(
    state: &mut ReleasedV1ToV2State,
    context: &mut dyn SessionFormatMigrationContext,
) -> Result<(), SessionFormatError> {
    if let Some(pending) = &mut state.pending {
        let buffered = std::mem::take(&mut pending.after_last_chunk);
        for event in buffered {
            emit_source(state, event, context)?;
        }
    }
    Ok(())
}

fn emit_source(
    state: &mut ReleasedV1ToV2State,
    event: SessionFormatEvent,
    context: &mut dyn SessionFormatMigrationContext,
) -> Result<(), SessionFormatError> {
    let mut source = event;
    if state.source_header.get("isSeeded") == Some(&json!(true))
        && event_seq(&source) == state.source_cut
        && event_type(&source) == "session/end-seed"
    {
        source.insert("data".into(), json!({"inherited": true}));
    }
    ensure_target_cut(
        state,
        event_seq(&source),
        event_time(&source),
        event_type(&source),
        context,
    );
    state.mapping.insert(event_seq(&source), state.target_seq);
    let remapped = remap_references(&source, state.target_seq, &state.mapping)?;
    context.emit_event(remapped);
    state.target_seq += 1;
    Ok(())
}

fn emit_generated(
    state: &mut ReleasedV1ToV2State,
    origin: u64,
    event: SessionFormatEvent,
    context: &mut dyn SessionFormatMigrationContext,
) -> Result<(), SessionFormatError> {
    ensure_target_cut(
        state,
        origin,
        event_time(&event),
        event_type(&event),
        context,
    );
    let remapped = remap_references(&event, state.target_seq, &state.mapping)?;
    context.emit_event(remapped);
    state.target_seq += 1;
    Ok(())
}

fn ensure_target_cut(
    state: &mut ReleasedV1ToV2State,
    origin: u64,
    time: i64,
    kind: &str,
    context: &mut dyn SessionFormatMigrationContext,
) {
    if state.source_header.get("isSeeded") != Some(&json!(true))
        || state.target_cut.is_some()
        || origin < state.source_cut
    {
        return;
    }
    state.target_cut = Some(state.target_seq);
    if origin == state.source_cut && kind == "session/end-seed" {
        return;
    }
    let marker = make_event(
        "session/end-seed",
        state.target_seq,
        time,
        json!({"inherited": true}),
    );
    context.emit_event(marker);
    state.target_seq += 1;
}

fn assert_attempt_cut_for_cut(
    source_cut: u64,
    group: &AttemptGroup,
    member: u64,
) -> Result<(), SessionFormatError> {
    let first = group.spans.first().map(|s| s.first_seq).unwrap_or(member);
    if (first < source_cut) != (member < source_cut) {
        return Err(refusal(format!(
            "inherited Session cut {source_cut} splits one Assistant attempt"
        )));
    }
    Ok(())
}

fn assert_attempt_range(
    state: &ReleasedV1ToV2State,
    first: u64,
    last: u64,
) -> Result<(), SessionFormatError> {
    if (first < state.source_cut) != (last < state.source_cut) {
        return Err(refusal(format!(
            "inherited Session cut {} splits one Assistant attempt",
            state.source_cut
        )));
    }
    Ok(())
}

fn legacy_interrupted_turn(
    state: &LegacyTurnState,
    event: &SessionFormatEvent,
) -> Result<Option<SessionFormatEvent>, SessionFormatError> {
    if event_type(event) != "turn/start" || state.open_turn.is_none() || state.open_step.is_some() {
        return Ok(None);
    }
    let data = event_data(event);
    let turn = count_value(data.get("turn"), "turn/start turn")?;
    if Some(turn) != state.open_turn.map(|open| open + 1) {
        return Ok(None);
    }
    let Some(previous) = &state.previous else {
        return Ok(None);
    };
    if event_type(previous) != "agent/inbox/spliced" {
        return Ok(None);
    }
    let splice = event_data(previous);
    if splice.get("target") != Some(&json!("next-turn"))
        || !splice
            .get("inserted")
            .and_then(Value::as_array)
            .is_some_and(|v| !v.is_empty())
    {
        return Ok(None);
    }
    Ok(Some(make_event(
        "turn/end",
        event_seq(event),
        event_time(event),
        json!({"turn": state.open_turn.unwrap(), "reason": {"kind":"interrupted"}}),
    )))
}

fn observe_legacy_turn(state: &mut LegacyTurnState, event: &SessionFormatEvent) {
    let data = event_data(event);
    match event_type(event) {
        "turn/start" => {
            state.open_turn = data.get("turn").and_then(Value::as_u64);
            state.open_step = None;
        }
        "turn/end" => {
            state.open_turn = None;
            state.open_step = None;
        }
        "step/start" => state.open_step = data.get("step").and_then(Value::as_u64),
        "step/end" => state.open_step = None,
        _ => {}
    }
    state.previous = Some(event.clone());
}

fn split_legacy_goal_change(
    event: &SessionFormatEvent,
) -> Option<(SessionFormatEvent, SessionFormatEvent)> {
    if event_type(event) != "user/message" {
        return None;
    }
    let mut data = event_data(event);
    let source = data.get("source")?.as_object()?;
    if source.get("kind") != Some(&json!("goal")) || !source.contains_key("change") {
        return None;
    }
    let change = make_event(
        "goal/change",
        event_seq(event),
        event_time(event),
        source.get("change").cloned().unwrap_or(Value::Null),
    );
    data.insert("source".into(), json!({"kind":"plugin","plugin":"goal"}));
    let mut message = event.clone();
    message.insert("data".into(), Value::Object(data));
    Some((change, message))
}

fn closes_attempt(kind: &str) -> bool {
    matches!(
        kind,
        "turn/end" | "step/end" | "llm/retry" | "llm/retry-started"
    )
}

fn message_event(mut source: SessionFormatEvent, mut group: AttemptGroup) -> SessionFormatEvent {
    source.remove("sourceEventSeqs");
    let mut data = event_data(&source);
    data.insert("stream".into(), stream_of(&mut group));
    source.insert("data".into(), Value::Object(data));
    source
}

fn attempt_event(group: &mut AttemptGroup) -> SessionFormatEvent {
    make_event(
        "assistant/attempt",
        group.last_chunk_seq.unwrap_or(0),
        group.last_chunk_time.unwrap_or(0),
        json!({"turn": group.turn, "step": group.step, "stream": stream_of(group)}),
    )
}

fn remap_references(
    source: &SessionFormatEvent,
    target_seq: u64,
    mapping: &HashMap<u64, u64>,
) -> Result<SessionFormatEvent, SessionFormatError> {
    let mut event = source.clone();
    event.remove("sourceEventSeqs");
    event.remove("surfaceOp");
    event.insert("seq".into(), json!(target_seq));
    event.insert("data".into(), remap_payload_references(source, mapping)?);
    if let Some(sources) = source.get("sourceEventSeqs") {
        event.insert(
            "sourceEventSeqs".into(),
            map_list(
                sources,
                mapping,
                &format!("{} {} sources", event_type(source), event_seq(source)),
            )?,
        );
    }
    if let Some(operation) = source.get("surfaceOp") {
        if operation == &json!("append") {
            event.insert("surfaceOp".into(), operation.clone());
        } else {
            let replacement = object(operation, "surfaceOp")?;
            let start = count_value(replacement.get("start"), "surfaceOp start")?;
            let end = count_value(replacement.get("end"), "surfaceOp end")?;
            event.insert(
                "surfaceOp".into(),
                json!({
                    "op": "replace",
                    "start": map_one(start, mapping, &format!("{} {} surface start", event_type(source), event_seq(source)))?,
                    "end": map_one(end, mapping, &format!("{} {} surface end", event_type(source), event_seq(source)))?,
                }),
            );
        }
    }
    Ok(event)
}

fn remap_payload_references(
    event: &SessionFormatEvent,
    mapping: &HashMap<u64, u64>,
) -> Result<Value, SessionFormatError> {
    let mut data = event_data(event);
    match event_type(event) {
        "command/done" => {
            if let Some(value) = data.get("sourceEventSeq") {
                let source = count_value(Some(value), "command/done sourceEventSeq")?;
                data.insert(
                    "sourceEventSeq".into(),
                    json!(map_one(
                        source,
                        mapping,
                        &format!("command/done {} sourceEventSeq", event_seq(event))
                    )?),
                );
            }
        }
        "compaction/prune" | "compaction/summary" => {
            if let Some(range_value) = data.get("shadowedRange").cloned() {
                let mut range = range_value.as_object().cloned().unwrap_or_default();
                for key in ["start", "end"] {
                    if let Some(value) = range.get(key) {
                        let coordinate = count_value(Some(value), "shadowedRange coordinate")?;
                        range.insert(
                            key.into(),
                            json!(map_one(
                                coordinate,
                                mapping,
                                &format!(
                                    "{} {} shadowedRange {key}",
                                    event_type(event),
                                    event_seq(event)
                                )
                            )?),
                        );
                    }
                }
                data.insert("shadowedRange".into(), Value::Object(range));
            }
            if let Some(values) = data.get("shadowedSeqs").cloned() {
                data.insert(
                    "shadowedSeqs".into(),
                    map_list(
                        &values,
                        mapping,
                        &format!("{} {} shadowedSeqs", event_type(event), event_seq(event)),
                    )?,
                );
            }
        }
        "session/title" | "session/title-llm-request" => {
            if let Some(values) = data.get("messageSeqs").cloned() {
                data.insert(
                    "messageSeqs".into(),
                    map_list(
                        &values,
                        mapping,
                        &format!("{} {} messageSeqs", event_type(event), event_seq(event)),
                    )?,
                );
            }
        }
        _ => {}
    }
    Ok(Value::Object(data))
}

fn map_list(
    value: &Value,
    mapping: &HashMap<u64, u64>,
    label: &str,
) -> Result<Value, SessionFormatError> {
    let Some(values) = value.as_array() else {
        return Err(refusal(format!("{label} must be an array")));
    };
    let mut mapped = Vec::with_capacity(values.len());
    for value in values {
        let coordinate = count_value(Some(value), label)?;
        mapped.push(json!(map_one(coordinate, mapping, label)?));
    }
    Ok(Value::Array(mapped))
}

fn map_one(
    value: u64,
    mapping: &HashMap<u64, u64>,
    label: &str,
) -> Result<u64, SessionFormatError> {
    mapping
        .get(&value)
        .copied()
        .ok_or_else(|| refusal(format!("{label} targets consumed assistant/chunk {value}")))
}

/// Validate one physical released-v2 artifact without interpreting installed
/// current event vocabulary. Relationship validation is owned by the v0-to-v1
/// format facade; this routine retains exact v2 envelope/header/cut invariants.
pub fn assert_released_v2_physical_artifact(
    artifact: &SessionFormatArtifact,
) -> Result<(), SessionFormatError> {
    assert_released_v2_header(&artifact.header)?;
    if artifact.inherited_event_count > artifact.events.len() as u64 {
        return Err(format_error(
            "format v2 inherited event count exceeds its events",
        ));
    }
    if artifact.header.get("isSeeded") != Some(&json!(true)) && artifact.inherited_event_count != 0
    {
        return Err(format_error(
            "unseeded format v2 Session has inherited events",
        ));
    }
    let mut last_inherited_marker = None;
    for (index, event) in artifact.events.iter().enumerate() {
        let label = format!("format v2 event {index}");
        exact_keys(
            event,
            &["type", "seq", "time", "data"],
            &["ignorable", "sourceEventSeqs", "surfaceOp"],
            &label,
        )?;
        if !event.get("type").is_some_and(Value::is_string) {
            return Err(format_error(format!("{label} type must be a string")));
        }
        if event.get("seq") != Some(&json!(index)) {
            return Err(format_error(format!("{label} is not dense")));
        }
        safe_integer_value(event.get("time"), &format!("{label} time"))?;
        if event.get("data").is_none() {
            return Err(format_error(format!("{label} lacks required field data")));
        }
        if let Some(ignorable) = event.get("ignorable") {
            if ignorable != &json!(true) {
                return Err(format_error(format!(
                    "{label} ignorable must be true when present"
                )));
            }
        }
        if event_type(event) == "session/end-seed" {
            if event_data(event).get("inherited") == Some(&json!(true)) {
                last_inherited_marker = Some(index as u64);
            }
        }
    }
    if artifact.header.get("isSeeded") == Some(&json!(true))
        && last_inherited_marker != Some(artifact.inherited_event_count)
    {
        return Err(format_error(
            "format v2 seeded header disagrees with its last inherited end-seed marker",
        ));
    }
    if artifact.header.get("isSeeded") != Some(&json!(true)) && last_inherited_marker.is_some() {
        return Err(format_error(
            "format v2 unseeded Session contains an inherited end-seed marker",
        ));
    }
    Ok(())
}

/// Restore and validate one decoded released-v2 artifact.
pub fn restore_released_v2_artifact(
    artifact: SessionFormatArtifact,
    known_event_types: &std::collections::HashSet<String>,
) -> Result<SessionFormatArtifact, SessionFormatError> {
    assert_released_v2_physical_artifact(&artifact)?;
    for (index, event) in artifact.events.iter().enumerate() {
        let kind = event_type(event);
        let known_released = released_v2_event_disposition(kind).is_some();
        let installed = known_event_types.contains(kind);
        let ignorable_unknown = !known_released && event.get("ignorable") == Some(&json!(true));
        if !known_released && !installed && !ignorable_unknown {
            return Err(unsupported_migration(format!(
                "format v2 contains unknown event type {} at seq {index}",
                json!(kind)
            )));
        }
    }
    Ok(artifact)
}

/// Exact top-level event and payload-member inventory frozen for released v2.
pub fn released_v2_event_disposition(
    event_type: &str,
) -> Option<(&'static [&'static str], &'static [&'static str])> {
    match event_type {
        "assistant/attempt" => Some((&["turn", "step", "stream"], &[])),
        "assistant/message" => Some((
            &["turn", "step", "message", "stream"],
            &["usage", "interrupted"],
        )),
        "session-log-deepseek/delivery-accepted" => {
            Some((&["sessionId", "throughSeq"], &["sessionFormatVersion"]))
        }
        "session/end-seed" => Some((&[], &["inherited"])),
        "assistant/chunk" => None,
        other => released_v1_payload_disposition(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header_v1(seeded: bool) -> SessionFormatHeader {
        let mut h = SessionFormatHeader::new();
        h.insert("version".into(), json!(1));
        h.insert("id".into(), json!("s"));
        h.insert("createdAt".into(), json!(100));
        h.insert("isSeeded".into(), json!(seeded));
        h.insert("delegationDepth".into(), json!(0));
        h
    }

    #[test]
    fn seq_ranges_round_trip_compact_form() {
        let expanded = decode_seq_ranges(&json!([0, [2, 4], 6]), 10).unwrap();
        assert_eq!(expanded, json!([0, 2, 3, 4, 6]));
        assert_eq!(encode_seq_ranges(&expanded).unwrap(), json!([0, [2, 4], 6]));
    }

    #[test]
    fn accumulator_packs_adjacent_deltas_and_raw_finish() {
        let mut acc = AssistantStreamAccumulator::default();
        acc.push(10, &json!({"type":"text-delta","index":0,"text":"he"}))
            .unwrap();
        acc.push(12, &json!({"type":"text-delta","index":0,"text":"llo"}))
            .unwrap();
        acc.push(20, &json!({"type":"finish","reason":"stop"}))
            .unwrap();
        assert_eq!(
            acc.snapshot(),
            vec![
                json!({"type":"text-chunks","time0":10,"index":0,"dt":[2],"texts":["he","llo"]}),
                json!({"type":"chunk","time":20,"chunk":{"type":"finish","reason":"stop"}}),
            ]
        );
    }

    #[test]
    fn migration_embeds_chunks_in_attempt_and_message() {
        let migration = SessionFormatV1ToV2Migration;
        let header = migration.migrate_header(&header_v1(false)).unwrap();
        assert_eq!(header.get("version"), Some(&json!(2)));
        let mut stage = migration
            .create_stage(SessionFormatMigrationStageInput {
                source_header: header_v1(false),
                target_header: header,
                source_inherited_event_count: Some(0),
                source_kind: dsh_session_session_format::units::u034a::SessionFormatMigrationSourceKind::Decoded,
            })
            .unwrap();
        let mut out =
            dsh_session_session_format::units::u034a::SessionFormatEventCollector::default();
        stage
            .transform_event(
                make_event(
                    "assistant/chunk",
                    0,
                    10,
                    json!({"turn":0,"step":0,"chunk":{"type":"text-delta","index":0,"text":"hi"}}),
                ),
                &mut out,
            )
            .unwrap();
        let mut message = make_event(
            "assistant/message",
            1,
            11,
            json!({"turn":0,"step":0,"message":{"role":"assistant","content":[]}}),
        );
        message.insert("sourceEventSeqs".into(), json!([0]));
        stage.transform_event(message, &mut out).unwrap();
        assert_eq!(stage.finish(&mut out).unwrap(), 0);
        assert_eq!(out.values.len(), 1);
        assert_eq!(event_type(&out.values[0]), "assistant/message");
        assert!(out.values[0].get("data").unwrap().get("stream").is_some());
    }
}
