//! Frozen released-v0 payload dispositions, key-exactness helpers, and deep
//! payload semantics validation (`u025b`).
//!
//! Ports `dispositions.ts`, `validation-helpers.ts`, and `payload-validation.ts`
//! from `packages/session/session-format-v0-to-v1`.

use dsh_prelude::serde_json::{Value, json};
use dsh_session_session_format::SessionFormatError;
use dsh_session_session_format::units::u034a::{
    SessionFormatEvent, SessionFormatJsonObject, session_format_count, session_format_safe_integer,
};

fn err<T>(message: impl Into<String>) -> Result<T, SessionFormatError> {
    Err(SessionFormatError::Format(message.into()))
}

fn get<'a>(record: &'a SessionFormatJsonObject, key: &str) -> Option<&'a Value> {
    record.get(key)
}

fn present(value: Option<&Value>) -> bool {
    value.is_some()
}

/// Whether two lossless JSON values are numerically identical like `===` in JS.
fn json_identical(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        _ => left == right,
    }
}

fn json_deep_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| json_deep_equal(x, y))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(k, v)| b.get(k).is_some_and(|w| json_deep_equal(v, w)))
        }
        _ => json_identical(left, right),
    }
}

/// JS `String(value)` for the small literal sets this validator enumerates.
fn js_string(value: &Value) -> String {
    match value {
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number.to_string(),
        Value::String(text) => text.clone(),
        Value::Null => "null".to_string(),
        other => other.to_string(),
    }
}

// ---------------------------------------------------------------------------
// validation-helpers.ts
// ---------------------------------------------------------------------------

/// Require one plain JSON object.
pub fn released_v0_record<'a>(
    value: &'a Value,
    label: &str,
) -> Result<&'a SessionFormatJsonObject, SessionFormatError> {
    value
        .as_object()
        .ok_or_else(|| SessionFormatError::Format(format!("{label} must be a JSON object")))
}

/// Require every named member and no member outside the optional list.
pub fn assert_released_v0_keys(
    record: &SessionFormatJsonObject,
    required: &[&str],
    optional: &[&str],
    label: &str,
) -> Result<(), SessionFormatError> {
    for key in record.keys() {
        if !required.contains(&key.as_str()) && !optional.contains(&key.as_str()) {
            return err(format!("{label} has unexpected member {}", json!(key)));
        }
    }
    for key in required {
        if !record.contains_key(*key) {
            return err(format!("{label} lacks required member {}", json!(key)));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// dispositions.ts
// ---------------------------------------------------------------------------

/// Exact top-level payload disposition frozen for every released-v0 event type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReleasedV0PayloadDisposition {
    pub required: &'static [&'static str],
    pub optional: &'static [&'static str],
    /// JSON members whose nested representation is intentionally owner-opaque.
    pub opaque: &'static [&'static str],
}

/// Freeze one exact released payload-member disposition for adjacent format validators.
pub fn define_released_payload_disposition(
    required: &'static [&'static str],
    optional: &'static [&'static str],
    opaque: &'static [&'static str],
) -> ReleasedV0PayloadDisposition {
    ReleasedV0PayloadDisposition {
        required,
        optional,
        opaque,
    }
}

const fn disposition(
    required: &'static [&'static str],
    optional: &'static [&'static str],
    opaque: &'static [&'static str],
) -> ReleasedV0PayloadDisposition {
    ReleasedV0PayloadDisposition {
        required,
        optional,
        opaque,
    }
}

/// Frozen released-v0 event and payload-member inventory lookup.
pub fn released_v0_event_disposition(event_type: &str) -> Option<ReleasedV0PayloadDisposition> {
    Some(match event_type {
        "agent-preset/selected" => disposition(&["agentPreset"], &[], &[]),
        "agent/inbox/spliced" => disposition(
            &["target", "start", "inserted"],
            &["removedCount", "outcome"],
            &[],
        ),
        "approval/asked" => disposition(&["id", "toolName"], &["callId", "reason"], &[]),
        "approval/decided" => disposition(&["id", "outcome"], &[], &[]),
        "approval/policy" => disposition(&["policy"], &["source"], &[]),
        "assistant/chunk" => disposition(&["turn", "step", "chunk"], &[], &[]),
        "assistant/message" => {
            disposition(&["turn", "step", "message"], &["usage", "interrupted"], &[])
        }
        "command/done" => disposition(&["commandId", "kind"], &["text", "sourceEventSeq"], &[]),
        "command/run" => disposition(&["commandId", "name", "source"], &["args"], &[]),
        "compaction/end" => disposition(
            &["compactionId", "turn"],
            &["sourceCommandId", "error"],
            &[],
        ),
        "compaction/prune" => disposition(
            &["shadowedRange", "shadowedSeqs", "shadowedTokenCount"],
            &[],
            &[],
        ),
        "compaction/start" => disposition(&["compactionId", "turn"], &["sourceCommandId"], &[]),
        "compaction/summary" => disposition(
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
            &[],
        ),
        "feedback/record" => disposition(&["text"], &[], &[]),
        "goal/change" => disposition(
            &["kind", "version", "operation"],
            &[
                "goal",
                "roundsStarted",
                "createdAt",
                "updatedAt",
                "cleared",
                "clearedAt",
            ],
            &[],
        ),
        "hook/invoked" => disposition(
            &["turn", "point", "dialect", "handlerId"],
            &["matcher"],
            &[],
        ),
        "hook/result" => disposition(
            &["turn", "point", "handlerId", "decision", "durationMs"],
            &["exitCode", "stderrSummary"],
            &[],
        ),
        "llm/retry" => disposition(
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
            &[],
        ),
        "llm/retry-started" => disposition(&["retryId", "turn", "step", "retry"], &[], &[]),
        "model/selection" => disposition(&["provider", "model"], &["reasoningEffort"], &[]),
        "permission/preset" => disposition(&["preset"], &[], &[]),
        "plan/mode" => disposition(&["active"], &[], &[]),
        "request/context" => disposition(&["provider", "model"], &["contextWindow"], &[]),
        "request/header" => disposition(&["header", "reason"], &["startsSeries"], &[]),
        "sandbox/mode" => disposition(&["mode"], &["source"], &[]),
        "schedule/change" => disposition(
            &["version", "operation"],
            &["schedule", "id", "acceptedAt"],
            &[],
        ),
        "session-log-deepseek/delivery-accepted" => {
            disposition(&["sessionId", "throughSeq"], &[], &[])
        }
        "session/end-seed" => disposition(&[], &[], &[]),
        "session/title" => disposition(&["title", "messageSeqs", "source"], &[], &[]),
        "session/title-llm-request" => disposition(
            &[
                "titleProvider",
                "messageSeqs",
                "route",
                "system",
                "messages",
                "maxTokens",
            ],
            &[],
            &[],
        ),
        "step/end" => disposition(&["turn", "step"], &[], &[]),
        "step/start" => disposition(&["turn", "step"], &[], &[]),
        "subagent/descriptor" => disposition(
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
            &[],
        ),
        "subagent/model-selection-policy" => disposition(&["allowedModels"], &[], &[]),
        "team/member" => disposition(&["version", "teamId", "member"], &[], &[]),
        "team/message/delivered" => {
            disposition(&["version", "teamId", "messageId", "targetId"], &[], &[])
        }
        "team/message/queued" => disposition(&["version", "teamId", "message"], &[], &[]),
        "team/task" => disposition(&["version", "teamId", "task"], &[], &[]),
        "todo/write" => disposition(&["todos"], &[], &[]),
        "tool-workflow/agent-end" => disposition(&["runId", "seq", "outcome"], &[], &[]),
        "tool-workflow/agent-start" => {
            disposition(&["runId", "seq", "label", "childId"], &["phase"], &[])
        }
        "tool-workflow/run-end" => disposition(&["runId", "stopReason"], &[], &[]),
        "tool-workflow/run-start" => disposition(&["runId", "name"], &[], &[]),
        "tool/call" => disposition(&["turn", "step", "callId", "name", "arguments"], &[], &[]),
        "tool/code-dispatch" => disposition(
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
            &["arguments"],
        ),
        "tool/code-dispatch-start" => disposition(
            &[
                "rootCallId",
                "parentCallId",
                "subCallId",
                "name",
                "arguments",
            ],
            &[],
            &["arguments"],
        ),
        "tool/result" => disposition(&["turn", "step", "message"], &["error", "meta"], &["meta"]),
        "turn/end" => disposition(&["turn", "reason"], &[], &[]),
        "turn/start" => disposition(&["turn"], &[], &[]),
        "user/message" => disposition(&["role", "id", "content", "source"], &[], &[]),
        "web/deepseek-search-llm-request" => {
            disposition(&["endpoint", "apiVersion", "body"], &[], &[])
        }
        _ => return None,
    })
}

/// Stable sorted released-v0 event inventory.
pub fn released_v0_event_types() -> Vec<&'static str> {
    let mut types = vec![
        "agent-preset/selected",
        "agent/inbox/spliced",
        "approval/asked",
        "approval/decided",
        "approval/policy",
        "assistant/chunk",
        "assistant/message",
        "command/done",
        "command/run",
        "compaction/end",
        "compaction/prune",
        "compaction/start",
        "compaction/summary",
        "feedback/record",
        "goal/change",
        "hook/invoked",
        "hook/result",
        "llm/retry",
        "llm/retry-started",
        "model/selection",
        "permission/preset",
        "plan/mode",
        "request/context",
        "request/header",
        "sandbox/mode",
        "schedule/change",
        "session-log-deepseek/delivery-accepted",
        "session/end-seed",
        "session/title",
        "session/title-llm-request",
        "step/end",
        "step/start",
        "subagent/descriptor",
        "subagent/model-selection-policy",
        "team/member",
        "team/message/delivered",
        "team/message/queued",
        "team/task",
        "todo/write",
        "tool-workflow/agent-end",
        "tool-workflow/agent-start",
        "tool-workflow/run-end",
        "tool-workflow/run-start",
        "tool/call",
        "tool/code-dispatch",
        "tool/code-dispatch-start",
        "tool/result",
        "turn/end",
        "turn/start",
        "user/message",
        "web/deepseek-search-llm-request",
    ];
    types.sort_unstable();
    types
}

// ---------------------------------------------------------------------------
// payload-validation.ts
// ---------------------------------------------------------------------------

fn event_seq(event: &SessionFormatEvent) -> u64 {
    event.get("seq").and_then(Value::as_u64).unwrap_or(0)
}

fn event_type(event: &SessionFormatEvent) -> &str {
    event.get("type").and_then(Value::as_str).unwrap_or("")
}

fn exact_record<'a>(
    value: Option<&'a Value>,
    label: &str,
    required: &[&str],
    optional: &[&str],
) -> Result<&'a SessionFormatJsonObject, SessionFormatError> {
    let record = released_v0_record(value.unwrap_or(&Value::Null), label)?;
    assert_released_v0_keys(record, required, optional, label)?;
    Ok(record)
}

fn string_value(value: Option<&Value>, label: &str) -> Result<(), SessionFormatError> {
    if !matches!(value, Some(Value::String(_))) {
        return err(format!("{label} must be a string"));
    }
    Ok(())
}

fn non_empty_string(value: Option<&Value>, label: &str) -> Result<(), SessionFormatError> {
    match value {
        Some(Value::String(text)) if !text.is_empty() => Ok(()),
        _ => err(format!("{label} must be a non-empty string")),
    }
}

fn boolean_value(value: Option<&Value>, label: &str) -> Result<(), SessionFormatError> {
    if !matches!(value, Some(Value::Bool(_))) {
        return err(format!("{label} must be a boolean"));
    }
    Ok(())
}

fn safe_integer_value(value: Option<&Value>, label: &str) -> Result<i64, SessionFormatError> {
    session_format_safe_integer(value.unwrap_or(&Value::Null), label)
}

fn count_value(value: Option<&Value>, label: &str) -> Result<u64, SessionFormatError> {
    session_format_count(value.unwrap_or(&Value::Null), label)
}

fn positive_integer_value(value: Option<&Value>, label: &str) -> Result<u64, SessionFormatError> {
    let result = count_value(value, label)?;
    if result == 0 {
        return err(format!("{label} must be positive"));
    }
    Ok(result)
}

fn finite_number_value(value: Option<&Value>, label: &str) -> Result<f64, SessionFormatError> {
    let number = match value {
        Some(Value::Number(number)) => number.as_f64(),
        _ => None,
    };
    let Some(number) = number else {
        return err(format!("{label} must be a finite number"));
    };
    let negative_zero = number == 0.0
        && number.is_sign_negative()
        && !matches!(value, Some(Value::Number(n)) if n.as_i64().is_some() || n.as_u64().is_some());
    if !number.is_finite() || negative_zero {
        return err(format!("{label} must be a finite number"));
    }
    Ok(number)
}

fn literal_value(
    value: Option<&Value>,
    allowed: &[Value],
    label: &str,
) -> Result<(), SessionFormatError> {
    let matches = match value {
        Some(value) => allowed
            .iter()
            .any(|candidate| json_identical(candidate, value)),
        None => false,
    };
    if !matches {
        return err(format!(
            "{label} must be one of {}",
            allowed.iter().map(js_string).collect::<Vec<_>>().join(", ")
        ));
    }
    Ok(())
}

fn nullable_count_value(value: Option<&Value>, label: &str) -> Result<(), SessionFormatError> {
    if value == Some(&Value::Null) {
        return Ok(());
    }
    count_value(value, label)?;
    Ok(())
}

fn array_value<'a>(
    value: Option<&'a Value>,
    label: &str,
    mut validate: impl FnMut(&'a Value, String) -> Result<(), SessionFormatError>,
) -> Result<&'a Vec<Value>, SessionFormatError> {
    let Some(members) = value.and_then(Value::as_array) else {
        return err(format!("{label} must be an array"));
    };
    for (index, member) in members.iter().enumerate() {
        validate(member, format!("{label}[{index}]"))?;
    }
    Ok(members)
}

fn coordinate_pair(data: &SessionFormatJsonObject, label: &str) -> Result<(), SessionFormatError> {
    count_value(get(data, "turn"), &format!("{label} turn"))?;
    count_value(get(data, "step"), &format!("{label} step"))?;
    Ok(())
}

fn earlier_seq(
    value: Option<&Value>,
    event_seq: u64,
    label: &str,
) -> Result<u64, SessionFormatError> {
    let seq = count_value(value, label)?;
    if seq >= event_seq {
        return err(format!("{label} must identify an earlier event"));
    }
    Ok(seq)
}

fn seq_array(
    value: Option<&Value>,
    event_seq: u64,
    label: &str,
    require_non_empty: bool,
) -> Result<Vec<u64>, SessionFormatError> {
    let mut seen = std::collections::HashSet::new();
    let mut seqs = Vec::new();
    let members = array_value(value, label, |member, member_label| {
        earlier_seq(Some(member), event_seq, &member_label).map(|_| ())
    })?;
    for member in members {
        let seq = earlier_seq(Some(member), event_seq, label)?;
        if !seen.insert(seq) {
            return err(format!("{label} repeats seq {seq}"));
        }
        seqs.push(seq);
    }
    if require_non_empty && seqs.is_empty() {
        return err(format!("{label} must be non-empty"));
    }
    Ok(seqs)
}

fn llm_failure_value(value: Option<&Value>, label: &str) -> Result<(), SessionFormatError> {
    let failure = exact_record(
        value,
        label,
        &["message", "code"],
        &["status", "providerRetryAfterMs", "requestId"],
    )?;
    non_empty_string(get(failure, "message"), &format!("{label} message"))?;
    non_empty_string(get(failure, "code"), &format!("{label} code"))?;
    if present(get(failure, "status")) {
        let status = safe_integer_value(get(failure, "status"), &format!("{label} status"))?;
        if !(100..=599).contains(&status) {
            return err(format!("{label} status must be 100 through 599"));
        }
    }
    if present(get(failure, "providerRetryAfterMs"))
        && finite_number_value(
            get(failure, "providerRetryAfterMs"),
            &format!("{label} providerRetryAfterMs"),
        )? <= 0.0
    {
        return err(format!("{label} providerRetryAfterMs must be positive"));
    }
    if present(get(failure, "requestId")) {
        non_empty_string(get(failure, "requestId"), &format!("{label} requestId"))?;
    }
    Ok(())
}

fn token_usage_value(value: Option<&Value>, label: &str) -> Result<(), SessionFormatError> {
    let usage = exact_record(
        value,
        label,
        &["inputTokens", "outputTokens"],
        &[
            "totalTokens",
            "cacheReadTokens",
            "cacheWriteTokens",
            "reasoningTokens",
        ],
    )?;
    for key in usage.keys() {
        count_value(get(usage, key), &format!("{label} {key}"))?;
    }
    Ok(())
}

fn content_blocks_value(
    value: Option<&Value>,
    label: &str,
    version: u64,
) -> Result<(), SessionFormatError> {
    array_value(value, label, |member, member_label| {
        content_block_value(member, &member_label, version)
    })?;
    Ok(())
}

fn content_block_value(value: &Value, label: &str, version: u64) -> Result<(), SessionFormatError> {
    let block = released_v0_record(value, label)?;
    match get(block, "type").and_then(Value::as_str) {
        Some("text") | Some("reasoning") => {
            assert_released_v0_keys(block, &["type", "text"], &[], label)?;
            string_value(get(block, "text"), &format!("{label} text"))?;
        }
        Some("image") => {
            assert_released_v0_keys(block, &["type", "attachment"], &[], label)?;
            image_attachment_value(get(block, "attachment"), &format!("{label} attachment"))?;
        }
        Some("tool-call") => {
            assert_released_v0_keys(block, &["type", "id", "name", "arguments"], &[], label)?;
            non_empty_string(get(block, "id"), &format!("{label} id"))?;
            non_empty_string(get(block, "name"), &format!("{label} name"))?;
            string_value(get(block, "arguments"), &format!("{label} arguments"))?;
        }
        Some("tool-result") => {
            assert_released_v0_keys(
                block,
                &["type", "toolCallId", "content"],
                &["isError"],
                label,
            )?;
            non_empty_string(get(block, "toolCallId"), &format!("{label} toolCallId"))?;
            content_blocks_value(get(block, "content"), &format!("{label} content"), version)?;
            if present(get(block, "isError")) {
                boolean_value(get(block, "isError"), &format!("{label} isError"))?;
            }
        }
        _ => {
            non_empty_string(get(block, "type"), &format!("{label} type"))?;
        }
    }
    Ok(())
}

fn image_attachment_value(value: Option<&Value>, label: &str) -> Result<(), SessionFormatError> {
    let attachment = exact_record(
        value,
        label,
        &["attachmentId", "mediaType", "bytes", "width", "height"],
        &["name", "originalDimensions"],
    )?;
    non_empty_string(
        get(attachment, "attachmentId"),
        &format!("{label} attachmentId"),
    )?;
    literal_value(
        get(attachment, "mediaType"),
        &[
            json!("image/png"),
            json!("image/jpeg"),
            json!("image/webp"),
            json!("image/gif"),
        ],
        &format!("{label} mediaType"),
    )?;
    count_value(get(attachment, "bytes"), &format!("{label} bytes"))?;
    positive_integer_value(get(attachment, "width"), &format!("{label} width"))?;
    positive_integer_value(get(attachment, "height"), &format!("{label} height"))?;
    if present(get(attachment, "name")) {
        string_value(get(attachment, "name"), &format!("{label} name"))?;
    }
    if present(get(attachment, "originalDimensions")) {
        let dimensions = exact_record(
            get(attachment, "originalDimensions"),
            &format!("{label} originalDimensions"),
            &["width", "height"],
            &[],
        )?;
        positive_integer_value(get(dimensions, "width"), &format!("{label} original width"))?;
        positive_integer_value(
            get(dimensions, "height"),
            &format!("{label} original height"),
        )?;
    }
    Ok(())
}

fn message_value(
    value: Option<&Value>,
    label: &str,
    version: u64,
    expected: Option<&str>,
) -> Result<(), SessionFormatError> {
    let message = exact_record(value, label, &["id", "role", "content", "source"], &[])?;
    non_empty_string(get(message, "id"), &format!("{label} id"))?;
    let role = match expected {
        Some("assistant") => Some("assistant"),
        Some("user") | Some("tool") => Some("user"),
        _ => None,
    };
    match role {
        None => literal_value(
            get(message, "role"),
            &[json!("system"), json!("user"), json!("assistant")],
            &format!("{label} role"),
        )?,
        Some(role) => literal_value(
            get(message, "role"),
            &[json!(role)],
            &format!("{label} role"),
        )?,
    }
    content_blocks_value(
        get(message, "content"),
        &format!("{label} content"),
        version,
    )?;
    let source = released_v0_record(
        get(message, "source").unwrap_or(&Value::Null),
        &format!("{label} source"),
    )?;
    if version < 2
        && expected == Some("user")
        && get(source, "kind") == Some(&json!("goal"))
        && present(get(source, "change"))
    {
        legacy_goal_message_value(message, source, label)?;
    } else {
        message_source_value(source, &format!("{label} source"), version, expected)?;
    }
    if expected == Some("tool") {
        let block = get(message, "content")
            .and_then(Value::as_array)
            .filter(|items| items.len() == 1)
            .and_then(|items| items[0].as_object());
        let source = released_v0_record(
            get(message, "source").unwrap_or(&Value::Null),
            &format!("{label} source"),
        )?;
        let block_ok = block.is_some_and(|block| {
            get(block, "type") == Some(&json!("tool-result"))
                && get(block, "toolCallId") == get(source, "callId")
        });
        if !block_ok {
            return err(format!(
                "{label} must contain exactly one tool-result block"
            ));
        }
    }
    Ok(())
}

fn legacy_goal_message_value(
    message: &SessionFormatJsonObject,
    source: &SessionFormatJsonObject,
    label: &str,
) -> Result<(), SessionFormatError> {
    assert_released_v0_keys(
        source,
        &["kind", "goalId", "revision", "round", "change"],
        &[],
        &format!("{label} source"),
    )?;
    non_empty_string(get(source, "goalId"), &format!("{label} source goalId"))?;
    positive_integer_value(get(source, "revision"), &format!("{label} source revision"))?;
    if get(source, "round") != Some(&json!(0)) {
        return err(format!("{label} legacy goal source round must be 0"));
    }
    let change = released_v0_record(
        get(source, "change").unwrap_or(&Value::Null),
        &format!("{label} source change"),
    )?;
    goal_change_value(change, &format!("{label} source change"))?;
    let reference_value = if get(change, "operation") == Some(&json!("clear")) {
        get(change, "cleared")
    } else {
        get(change, "goal")
    };
    let reference = released_v0_record(
        reference_value.unwrap_or(&Value::Null),
        &format!("{label} source change ref"),
    )?;
    if get(source, "goalId") != get(reference, "id")
        || get(source, "revision") != get(reference, "revision")
    {
        return err(format!(
            "{label} legacy goal source does not match its change"
        ));
    }
    let payload = if get(change, "operation") == Some(&json!("clear")) {
        json!({"cleared": get(change, "cleared").cloned().unwrap_or(Value::Null), "clearedAt": get(change, "clearedAt").cloned().unwrap_or(Value::Null)})
    } else {
        json!({
            "goal": get(change, "goal").cloned().unwrap_or(Value::Null),
            "roundsStarted": get(change, "roundsStarted").cloned().unwrap_or(Value::Null),
            "createdAt": get(change, "createdAt").cloned().unwrap_or(Value::Null),
            "updatedAt": get(change, "updatedAt").cloned().unwrap_or(Value::Null),
        })
    };
    let expected = json!([{"type":"text","text":format!("<goal_state>{}</goal_state>", serde_json::to_string(&payload).unwrap_or_default())}]);
    if !json_deep_equal(get(message, "content").unwrap_or(&Value::Null), &expected) {
        return err(format!(
            "{label} legacy goal content does not match its change"
        ));
    }
    Ok(())
}

fn message_source_value(
    source: &SessionFormatJsonObject,
    label: &str,
    version: u64,
    expected: Option<&str>,
) -> Result<(), SessionFormatError> {
    if expected == Some("assistant") && get(source, "kind") != Some(&json!("model")) {
        return err(format!("{label} must be model source"));
    }
    if expected == Some("tool") && get(source, "kind") != Some(&json!("tool")) {
        return err(format!("{label} must be tool source"));
    }
    match get(source, "kind").and_then(Value::as_str) {
        Some("user") => {
            assert_released_v0_keys(source, &["kind"], &["rpcId", "clientTimeZone"], label)?;
            if present(get(source, "rpcId")) {
                non_empty_string(get(source, "rpcId"), &format!("{label} rpcId"))?;
            }
            if present(get(source, "clientTimeZone")) {
                non_empty_string(
                    get(source, "clientTimeZone"),
                    &format!("{label} clientTimeZone"),
                )?;
            }
        }
        Some("plugin") => plugin_source_value(source, label)?,
        Some("model") => {
            assert_released_v0_keys(
                source,
                &["kind", "provider", "model"],
                &["replayState"],
                label,
            )?;
            non_empty_string(get(source, "provider"), &format!("{label} provider"))?;
            non_empty_string(get(source, "model"), &format!("{label} model"))?;
        }
        Some("tool") => {
            assert_released_v0_keys(source, &["kind", "callId"], &[], label)?;
            non_empty_string(get(source, "callId"), &format!("{label} callId"))?;
        }
        Some("agent-instructions") => {
            assert_released_v0_keys(
                source,
                &["kind", "form", "changes"],
                &["baseline", "baselineIdentity"],
                label,
            )?;
            literal_value(
                get(source, "form"),
                &[json!("instructions")],
                &format!("{label} form"),
            )?;
            if present(get(source, "baseline")) {
                literal_value(
                    get(source, "baseline"),
                    &[json!(true)],
                    &format!("{label} baseline"),
                )?;
            }
            if present(get(source, "baselineIdentity")) {
                non_empty_string(
                    get(source, "baselineIdentity"),
                    &format!("{label} baselineIdentity"),
                )?;
            }
            array_value(
                get(source, "changes"),
                &format!("{label} changes"),
                |member, member_label| {
                    let change = exact_record(
                        Some(member),
                        &member_label,
                        &["action", "scope", "path"],
                        &["digest"],
                    )?;
                    literal_value(
                        get(change, "action"),
                        &[json!("set"), json!("replace"), json!("remove")],
                        &format!("{member_label} action"),
                    )?;
                    string_value(get(change, "scope"), &format!("{member_label} scope"))?;
                    string_value(get(change, "path"), &format!("{member_label} path"))?;
                    if present(get(change, "digest")) {
                        string_value(get(change, "digest"), &format!("{member_label} digest"))?;
                    }
                    Ok(())
                },
            )?;
        }
        Some("session-reference") => session_reference_source_value(source, label, version)?,
        Some("team-message") => {
            assert_released_v0_keys(
                source,
                &["kind", "teamId", "messageId", "senderId", "senderName"],
                &[],
                label,
            )?;
            for key in ["teamId", "messageId", "senderId"] {
                non_empty_string(get(source, key), &format!("{label} {key}"))?;
            }
            string_value(get(source, "senderName"), &format!("{label} senderName"))?;
        }
        Some("goal") => {
            assert_released_v0_keys(source, &["kind", "goalId", "revision", "round"], &[], label)?;
            non_empty_string(get(source, "goalId"), &format!("{label} goalId"))?;
            positive_integer_value(get(source, "revision"), &format!("{label} revision"))?;
            positive_integer_value(get(source, "round"), &format!("{label} round"))?;
        }
        Some("skill-invocation") => {
            assert_released_v0_keys(source, &["kind", "name", "form"], &[], label)?;
            non_empty_string(get(source, "name"), &format!("{label} name"))?;
            literal_value(
                get(source, "form"),
                &[json!("instructions")],
                &format!("{label} form"),
            )?;
        }
        Some("skill-catalog") => {
            assert_released_v0_keys(source, &["kind", "form", "entries"], &["update"], label)?;
            literal_value(
                get(source, "form"),
                &[json!("catalog")],
                &format!("{label} form"),
            )?;
            if present(get(source, "update")) {
                literal_value(
                    get(source, "update"),
                    &[json!(true)],
                    &format!("{label} update"),
                )?;
            }
            array_value(
                get(source, "entries"),
                &format!("{label} entries"),
                |member, member_label| {
                    let entry =
                        exact_record(Some(member), &member_label, &["name", "description"], &[])?;
                    non_empty_string(get(entry, "name"), &format!("{member_label} name"))?;
                    string_value(
                        get(entry, "description"),
                        &format!("{member_label} description"),
                    )?;
                    Ok(())
                },
            )?;
        }
        Some("coordinator") | Some("subagent-report") => {
            assert_released_v0_keys(source, &["kind", "form", "senderSessionId"], &[], label)?;
            literal_value(
                get(source, "form"),
                &[json!("relay")],
                &format!("{label} form"),
            )?;
            non_empty_string(
                get(source, "senderSessionId"),
                &format!("{label} senderSessionId"),
            )?;
        }
        Some("subagent-settled") => {
            assert_released_v0_keys(
                source,
                &["kind", "form", "summary", "senderSessionId"],
                &[],
                label,
            )?;
            literal_value(
                get(source, "form"),
                &[json!("notice")],
                &format!("{label} form"),
            )?;
            string_value(get(source, "summary"), &format!("{label} summary"))?;
            non_empty_string(
                get(source, "senderSessionId"),
                &format!("{label} senderSessionId"),
            )?;
        }
        Some("webhook") => {
            assert_released_v0_keys(
                source,
                &[
                    "kind",
                    "provider",
                    "source",
                    "deliveryId",
                    "ruleId",
                    "form",
                    "summary",
                ],
                &[],
                label,
            )?;
            for key in ["provider", "source", "deliveryId", "ruleId"] {
                non_empty_string(get(source, key), &format!("{label} {key}"))?;
            }
            literal_value(
                get(source, "form"),
                &[json!("notice")],
                &format!("{label} form"),
            )?;
            string_value(get(source, "summary"), &format!("{label} summary"))?;
        }
        _ => {
            non_empty_string(get(source, "kind"), &format!("{label} kind"))?;
        }
    }
    Ok(())
}

fn plugin_source_value(
    source: &SessionFormatJsonObject,
    label: &str,
) -> Result<(), SessionFormatError> {
    let is_compact = get(source, "plugin") == Some(&json!("compact"));
    let optional: Vec<&str> = if is_compact {
        vec![
            "form",
            "sections",
            "summary",
            "compactionId",
            "sourceCommandId",
        ]
    } else {
        vec!["form", "sections", "summary"]
    };
    assert_released_v0_keys(source, &["kind", "plugin"], &optional, label)?;
    non_empty_string(get(source, "plugin"), &format!("{label} plugin"))?;
    if is_compact {
        non_empty_string(
            get(source, "compactionId"),
            &format!("{label} compactionId"),
        )?;
        if present(get(source, "sourceCommandId")) {
            non_empty_string(
                get(source, "sourceCommandId"),
                &format!("{label} sourceCommandId"),
            )?;
        }
    }
    let Some(form) = get(source, "form") else {
        return Ok(());
    };
    literal_value(
        Some(form),
        &[
            json!("instructions"),
            json!("catalog"),
            json!("snapshot"),
            json!("notice"),
            json!("relay"),
            json!("recall"),
        ],
        &format!("{label} form"),
    )?;
    if form == &json!("snapshot") {
        array_value(
            get(source, "sections"),
            &format!("{label} sections"),
            |member, member_label| {
                let section = exact_record(Some(member), &member_label, &["name", "text"], &[])?;
                non_empty_string(get(section, "name"), &format!("{member_label} name"))?;
                string_value(get(section, "text"), &format!("{member_label} text"))?;
                Ok(())
            },
        )?;
    } else if present(get(source, "sections")) {
        return err(format!("{label} sections require snapshot form"));
    }
    if form == &json!("notice") {
        string_value(get(source, "summary"), &format!("{label} summary"))?;
    } else if present(get(source, "summary")) {
        return err(format!("{label} summary requires notice form"));
    }
    Ok(())
}

fn session_reference_source_value(
    source: &SessionFormatJsonObject,
    label: &str,
    version: u64,
) -> Result<(), SessionFormatError> {
    assert_released_v0_keys(
        source,
        &["kind", "form", "version", "references"],
        &[],
        label,
    )?;
    literal_value(
        get(source, "form"),
        &[json!("recall")],
        &format!("{label} form"),
    )?;
    literal_value(
        get(source, "version"),
        &[json!(1)],
        &format!("{label} version"),
    )?;
    let mut expected_input_index = 0u64;
    let mut session_ids = std::collections::HashSet::new();
    let mut reference_count = 0usize;
    let optional: &[&str] = if version >= 1 {
        &["capturedFormatVersion"]
    } else {
        &[]
    };
    array_value(
        get(source, "references"),
        &format!("{label} references"),
        |member, member_label| {
            let reference = exact_record(
                Some(member),
                &member_label,
                &[
                    "sessionId",
                    "label",
                    "capturedThroughSeq",
                    "compacted",
                    "originalMessages",
                    "retainedMessages",
                    "omittedMessages",
                    "omittedBytes",
                    "truncated",
                    "inputIndex",
                ],
                optional,
            )?;
            non_empty_string(
                get(reference, "sessionId"),
                &format!("{member_label} sessionId"),
            )?;
            string_value(get(reference, "label"), &format!("{member_label} label"))?;
            if get(reference, "capturedThroughSeq") != Some(&Value::Null) {
                count_value(
                    get(reference, "capturedThroughSeq"),
                    &format!("{member_label} capturedThroughSeq"),
                )?;
            }
            if present(get(reference, "capturedFormatVersion")) {
                let captured = count_value(
                    get(reference, "capturedFormatVersion"),
                    &format!("{member_label} capturedFormatVersion"),
                )?;
                if captured < 1 || captured > version {
                    return err(format!(
                        "{member_label} capturedFormatVersion must be between 1 and {version}"
                    ));
                }
            }
            boolean_value(
                get(reference, "compacted"),
                &format!("{member_label} compacted"),
            )?;
            let original = count_value(
                get(reference, "originalMessages"),
                &format!("{member_label} originalMessages"),
            )?;
            let retained = count_value(
                get(reference, "retainedMessages"),
                &format!("{member_label} retainedMessages"),
            )?;
            let omitted = count_value(
                get(reference, "omittedMessages"),
                &format!("{member_label} omittedMessages"),
            )?;
            let omitted_bytes = count_value(
                get(reference, "omittedBytes"),
                &format!("{member_label} omittedBytes"),
            )?;
            let input_index = count_value(
                get(reference, "inputIndex"),
                &format!("{member_label} inputIndex"),
            )?;
            boolean_value(
                get(reference, "truncated"),
                &format!("{member_label} truncated"),
            )?;
            let truncated = matches!(get(reference, "truncated"), Some(Value::Bool(true)));
            if retained > original || omitted != original - retained {
                return err(format!("{member_label} message counts are inconsistent"));
            }
            if truncated != (omitted > 0 || omitted_bytes > 0) {
                return err(format!(
                    "{member_label} truncated disagrees with omitted content"
                ));
            }
            if input_index != expected_input_index {
                return err(format!("{label} inputIndex must match reference position"));
            }
            expected_input_index += 1;
            let session_id = get(reference, "sessionId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if !session_ids.insert(session_id.clone()) {
                return err(format!("{label} repeats sessionId {session_id}"));
            }
            reference_count += 1;
            Ok(())
        },
    )?;
    if reference_count == 0 {
        return err(format!("{label} references must be non-empty"));
    }
    Ok(())
}

fn stream_chunk_value(value: Option<&Value>, label: &str) -> Result<(), SessionFormatError> {
    let chunk = released_v0_record(value.unwrap_or(&Value::Null), label)?;
    match get(chunk, "type").and_then(Value::as_str) {
        Some("block-start") => {
            assert_released_v0_keys(chunk, &["type", "index", "blockType"], &[], label)?;
            count_value(get(chunk, "index"), &format!("{label} index"))?;
            non_empty_string(get(chunk, "blockType"), &format!("{label} blockType"))?;
        }
        Some("text-delta") | Some("reasoning-delta") => {
            assert_released_v0_keys(chunk, &["type", "index", "text"], &[], label)?;
            count_value(get(chunk, "index"), &format!("{label} index"))?;
            string_value(get(chunk, "text"), &format!("{label} text"))?;
        }
        Some("tool-call-delta") => {
            assert_released_v0_keys(
                chunk,
                &["type", "index", "id", "argumentsDelta"],
                &["name"],
                label,
            )?;
            count_value(get(chunk, "index"), &format!("{label} index"))?;
            non_empty_string(get(chunk, "id"), &format!("{label} id"))?;
            if present(get(chunk, "name")) {
                string_value(get(chunk, "name"), &format!("{label} name"))?;
            }
            string_value(
                get(chunk, "argumentsDelta"),
                &format!("{label} argumentsDelta"),
            )?;
        }
        Some("block-end") => {
            assert_released_v0_keys(chunk, &["type", "index", "block"], &[], label)?;
            count_value(get(chunk, "index"), &format!("{label} index"))?;
            content_block_value(
                get(chunk, "block").unwrap_or(&Value::Null),
                &format!("{label} block"),
                1,
            )?;
        }
        Some("usage") => {
            assert_released_v0_keys(chunk, &["type", "usage"], &[], label)?;
            token_usage_value(get(chunk, "usage"), &format!("{label} usage"))?;
        }
        Some("finish") => {
            assert_released_v0_keys(chunk, &["type", "reason"], &["replayState"], label)?;
            finish_reason_value(get(chunk, "reason"), &format!("{label} reason"))?;
            if present(get(chunk, "replayState")) {
                replay_envelope_value(get(chunk, "replayState"), &format!("{label} replayState"))?;
            }
        }
        other => {
            return err(format!(
                "{label} has unknown stream chunk type {}",
                json!(other)
            ));
        }
    }
    Ok(())
}

fn finish_reason_value(value: Option<&Value>, label: &str) -> Result<(), SessionFormatError> {
    let reason = released_v0_record(value.unwrap_or(&Value::Null), label)?;
    let kind = get(reason, "kind").and_then(Value::as_str);
    if kind == Some("aborted") || kind == Some("error") {
        assert_released_v0_keys(reason, &["kind", "failure"], &[], label)?;
        llm_failure_value(get(reason, "failure"), &format!("{label} failure"))?;
        return Ok(());
    }
    if kind == Some("stop") || kind == Some("tool-calls") || kind == Some("max-tokens") {
        assert_released_v0_keys(reason, &["kind"], &[], label)?;
    }
    non_empty_string(get(reason, "kind"), &format!("{label} kind"))?;
    Ok(())
}

fn replay_envelope_value(value: Option<&Value>, label: &str) -> Result<(), SessionFormatError> {
    let replay = exact_record(value, label, &["response"], &["blocks"])?;
    if present(get(replay, "blocks")) && !matches!(get(replay, "blocks"), Some(Value::Array(_))) {
        return err(format!("{label} blocks must be an array"));
    }
    Ok(())
}

fn turn_end_reason_value(value: Option<&Value>, label: &str) -> Result<(), SessionFormatError> {
    let reason = released_v0_record(value.unwrap_or(&Value::Null), label)?;
    match get(reason, "kind").and_then(Value::as_str) {
        Some("completed") | Some("blocked") | Some("max-tokens") | Some("interrupted") => {
            assert_released_v0_keys(reason, &["kind"], &[], label)?;
        }
        Some("aborted") => {
            assert_released_v0_keys(reason, &["kind", "reason"], &[], label)?;
            let cause = released_v0_record(
                get(reason, "reason").unwrap_or(&Value::Null),
                &format!("{label} abort cause"),
            )?;
            if get(cause, "kind") == Some(&json!("hook")) {
                assert_released_v0_keys(
                    cause,
                    &["kind", "reason"],
                    &[],
                    &format!("{label} abort cause"),
                )?;
                string_value(get(cause, "reason"), &format!("{label} abort reason"))?;
            } else {
                assert_released_v0_keys(cause, &["kind"], &[], &format!("{label} abort cause"))?;
                literal_value(
                    get(cause, "kind"),
                    &[
                        json!("user"),
                        json!("parent"),
                        json!("disposed"),
                        json!("legacy"),
                    ],
                    &format!("{label} abort kind"),
                )?;
            }
        }
        Some("error") => {
            assert_released_v0_keys(reason, &["kind", "error"], &[], label)?;
            llm_failure_value(get(reason, "error"), &format!("{label} error"))?;
        }
        _ => {
            non_empty_string(get(reason, "kind"), &format!("{label} kind"))?;
        }
    }
    Ok(())
}

fn request_header_value(value: Option<&Value>, label: &str) -> Result<(), SessionFormatError> {
    let header = exact_record(
        value,
        label,
        &["config"],
        &["adapterDefaults", "system", "tools"],
    )?;
    let config = exact_record(
        get(header, "config"),
        &format!("{label} config"),
        &["provider", "model"],
        &["reasoningEffort", "temperature", "maxTokens", "stop"],
    )?;
    non_empty_string(get(config, "provider"), &format!("{label} provider"))?;
    non_empty_string(get(config, "model"), &format!("{label} model"))?;
    if present(get(config, "reasoningEffort")) {
        non_empty_string(
            get(config, "reasoningEffort"),
            &format!("{label} reasoningEffort"),
        )?;
    }
    if present(get(config, "temperature")) {
        finite_number_value(get(config, "temperature"), &format!("{label} temperature"))?;
    }
    if present(get(config, "maxTokens")) {
        positive_integer_value(get(config, "maxTokens"), &format!("{label} maxTokens"))?;
    }
    if present(get(config, "stop")) {
        array_value(
            get(config, "stop"),
            &format!("{label} stop"),
            |member, member_label| string_value(Some(member), &member_label),
        )?;
    }
    if present(get(header, "adapterDefaults")) {
        let defaults = exact_record(
            get(header, "adapterDefaults"),
            &format!("{label} adapterDefaults"),
            &[],
            &["reasoningEffort", "maxTokens"],
        )?;
        for (key, marker) in defaults {
            literal_value(
                Some(marker),
                &[json!(true)],
                &format!("{label} adapterDefaults {key}"),
            )?;
            if !config.contains_key(key) {
                return err(format!("{label} adapter default {key} lacks config value"));
            }
        }
    }
    if present(get(header, "system")) {
        string_value(get(header, "system"), &format!("{label} system"))?;
    }
    if present(get(header, "tools")) {
        array_value(
            get(header, "tools"),
            &format!("{label} tools"),
            |member, member_label| tool_schema_value(member, &member_label),
        )?;
    }
    Ok(())
}

fn tool_schema_value(value: &Value, label: &str) -> Result<(), SessionFormatError> {
    let schema = exact_record(
        Some(value),
        label,
        &["name", "description", "parameters"],
        &[],
    )?;
    non_empty_string(get(schema, "name"), &format!("{label} name"))?;
    string_value(get(schema, "description"), &format!("{label} description"))?;
    released_v0_record(
        get(schema, "parameters").unwrap_or(&Value::Null),
        &format!("{label} parameters"),
    )?;
    Ok(())
}

fn shadowed_value(
    data: &SessionFormatJsonObject,
    event_seq: u64,
    label: &str,
) -> Result<(), SessionFormatError> {
    let range = exact_record(
        get(data, "shadowedRange"),
        &format!("{label} shadowedRange"),
        &["start", "end"],
        &[],
    )?;
    let start = earlier_seq(
        get(range, "start"),
        event_seq,
        &format!("{label} shadowedRange start"),
    )?;
    let end = earlier_seq(
        get(range, "end"),
        event_seq,
        &format!("{label} shadowedRange end"),
    )?;
    let seqs = seq_array(
        get(data, "shadowedSeqs"),
        event_seq,
        &format!("{label} shadowedSeqs"),
        true,
    )?;
    if seqs.first() != Some(&start) || seqs.last() != Some(&end) {
        return err(format!(
            "{label} shadowedRange must match shadowedSeqs endpoints"
        ));
    }
    count_value(
        get(data, "shadowedTokenCount"),
        &format!("{label} shadowedTokenCount"),
    )?;
    Ok(())
}

fn goal_change_value(
    data: &SessionFormatJsonObject,
    label: &str,
) -> Result<(), SessionFormatError> {
    literal_value(
        get(data, "kind"),
        &[json!("goal/change")],
        &format!("{label} kind"),
    )?;
    literal_value(
        get(data, "version"),
        &[json!(1)],
        &format!("{label} version"),
    )?;
    if get(data, "operation") == Some(&json!("clear")) {
        assert_released_v0_keys(
            data,
            &["kind", "version", "operation", "cleared", "clearedAt"],
            &[],
            &format!("{label} data"),
        )?;
        goal_ref_value(get(data, "cleared"), &format!("{label} cleared"))?;
        count_value(get(data, "clearedAt"), &format!("{label} clearedAt"))?;
        return Ok(());
    }
    assert_released_v0_keys(
        data,
        &[
            "kind",
            "version",
            "operation",
            "goal",
            "roundsStarted",
            "createdAt",
            "updatedAt",
        ],
        &[],
        &format!("{label} data"),
    )?;
    literal_value(
        get(data, "operation"),
        &[
            json!("create"),
            json!("edit"),
            json!("pause"),
            json!("resume"),
            json!("complete"),
            json!("block"),
        ],
        &format!("{label} operation"),
    )?;
    goal_snapshot_value(get(data, "goal"), &format!("{label} goal"))?;
    count_value(
        get(data, "roundsStarted"),
        &format!("{label} roundsStarted"),
    )?;
    count_value(get(data, "createdAt"), &format!("{label} createdAt"))?;
    count_value(get(data, "updatedAt"), &format!("{label} updatedAt"))?;
    Ok(())
}

fn goal_ref_value(value: Option<&Value>, label: &str) -> Result<(), SessionFormatError> {
    let reference = exact_record(value, label, &["id", "revision"], &[])?;
    non_empty_string(get(reference, "id"), &format!("{label} id"))?;
    positive_integer_value(get(reference, "revision"), &format!("{label} revision"))?;
    Ok(())
}

fn goal_snapshot_value(value: Option<&Value>, label: &str) -> Result<(), SessionFormatError> {
    let goal = exact_record(
        value,
        label,
        &["id", "revision", "objective", "phase", "maxGoalRounds"],
        &["blockedReason"],
    )?;
    non_empty_string(get(goal, "id"), &format!("{label} id"))?;
    positive_integer_value(get(goal, "revision"), &format!("{label} revision"))?;
    non_empty_string(get(goal, "objective"), &format!("{label} objective"))?;
    literal_value(
        get(goal, "phase"),
        &[
            json!("active"),
            json!("paused"),
            json!("blocked"),
            json!("complete"),
        ],
        &format!("{label} phase"),
    )?;
    positive_integer_value(
        get(goal, "maxGoalRounds"),
        &format!("{label} maxGoalRounds"),
    )?;
    if get(goal, "phase") == Some(&json!("blocked")) {
        let reason = exact_record(
            get(goal, "blockedReason"),
            &format!("{label} blockedReason"),
            &["code", "message"],
            &[],
        )?;
        non_empty_string(get(reason, "code"), &format!("{label} blocked code"))?;
        non_empty_string(get(reason, "message"), &format!("{label} blocked message"))?;
    } else if present(get(goal, "blockedReason")) {
        return err(format!("{label} blockedReason requires blocked phase"));
    }
    Ok(())
}

fn schedule_change_value(
    data: &SessionFormatJsonObject,
    label: &str,
) -> Result<(), SessionFormatError> {
    literal_value(
        get(data, "version"),
        &[json!(1)],
        &format!("{label} version"),
    )?;
    if get(data, "operation") == Some(&json!("create")) {
        assert_released_v0_keys(
            data,
            &["version", "operation", "schedule"],
            &[],
            &format!("{label} data"),
        )?;
        schedule_record_value(get(data, "schedule"), &format!("{label} schedule"))?;
        return Ok(());
    }
    let optional: &[&str] = if get(data, "operation") == Some(&json!("dispatch")) {
        &["acceptedAt"]
    } else {
        &[]
    };
    assert_released_v0_keys(
        data,
        &["version", "operation", "id"],
        optional,
        &format!("{label} data"),
    )?;
    literal_value(
        get(data, "operation"),
        &[json!("delete"), json!("dispatch")],
        &format!("{label} operation"),
    )?;
    schedule_id_value(get(data, "id"), &format!("{label} id"))?;
    if present(get(data, "acceptedAt")) {
        instant_value(get(data, "acceptedAt"), &format!("{label} acceptedAt"))?;
    }
    Ok(())
}

fn schedule_record_value(value: Option<&Value>, label: &str) -> Result<(), SessionFormatError> {
    let record = released_v0_record(value.unwrap_or(&Value::Null), label)?;
    match get(record, "kind").and_then(Value::as_str) {
        Some("after") => {
            assert_released_v0_keys(
                record,
                &["id", "kind", "prompt", "afterSeconds", "scheduledAt"],
                &[],
                label,
            )?;
            positive_integer_value(
                get(record, "afterSeconds"),
                &format!("{label} afterSeconds"),
            )?;
        }
        Some("at") => {
            assert_released_v0_keys(record, &["id", "kind", "prompt", "scheduledAt"], &[], label)?;
        }
        Some("every") => {
            assert_released_v0_keys(
                record,
                &["id", "kind", "prompt", "everySeconds", "scheduledAt"],
                &[],
                label,
            )?;
            let seconds = positive_integer_value(
                get(record, "everySeconds"),
                &format!("{label} everySeconds"),
            )?;
            if seconds < 300 {
                return err(format!("{label} everySeconds must be at least 300"));
            }
        }
        _ => return err(format!("{label} has unknown schedule kind")),
    }
    schedule_id_value(get(record, "id"), &format!("{label} id"))?;
    non_empty_string(get(record, "prompt"), &format!("{label} prompt"))?;
    instant_value(get(record, "scheduledAt"), &format!("{label} scheduledAt"))?;
    Ok(())
}

fn schedule_id_value(value: Option<&Value>, label: &str) -> Result<(), SessionFormatError> {
    non_empty_string(value, label)?;
    if let Some(Value::String(text)) = value {
        if text.trim() != text {
            return err(format!("{label} must not have surrounding whitespace"));
        }
    }
    Ok(())
}

/// Canonical four-digit-year RFC 3339 UTC instant with mandatory milliseconds.
fn is_canonical_utc_instant(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 24 {
        return false;
    }
    if bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
        || bytes[19] != b'.'
        || bytes[23] != b'Z'
    {
        return false;
    }
    let digit = |index: usize| -> Option<u32> {
        let byte = bytes[index];
        if byte.is_ascii_digit() {
            Some(u32::from(byte - b'0'))
        } else {
            None
        }
    };
    let two = |a: usize, b: usize| -> Option<u32> { Some(digit(a)? * 10 + digit(b)?) };
    let year = match (|| Some(digit(0)? * 1000 + digit(1)? * 100 + digit(2)? * 10 + digit(3)?))() {
        Some(year) => year,
        None => return false,
    };
    if year == 0 {
        return false;
    }
    let (Some(month), Some(day), Some(hour), Some(minute), Some(second)) =
        (two(5, 6), two(8, 9), two(11, 12), two(14, 15), two(17, 18))
    else {
        return false;
    };
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return false;
    }
    if digit(20).is_none() || digit(21).is_none() || digit(22).is_none() {
        return false;
    }
    // Refuse nonexistent calendar dates through chrono.
    let date = dsh_prelude::chrono::NaiveDate::from_ymd_opt(year as i32, month, day);
    let time = dsh_prelude::chrono::NaiveTime::from_hms_opt(hour, minute, second);
    date.is_some() && time.is_some()
}

fn instant_value(value: Option<&Value>, label: &str) -> Result<(), SessionFormatError> {
    match value {
        Some(Value::String(text)) if is_canonical_utc_instant(text) => Ok(()),
        _ => err(format!("{label} must be a canonical UTC instant")),
    }
}

fn title_source_value(value: Option<&Value>, label: &str) -> Result<(), SessionFormatError> {
    let source = released_v0_record(value.unwrap_or(&Value::Null), label)?;
    if get(source, "kind") == Some(&json!("provider")) {
        assert_released_v0_keys(source, &["kind", "provider"], &["model"], label)?;
        non_empty_string(get(source, "provider"), &format!("{label} provider"))?;
        if present(get(source, "model")) {
            model_route_value(get(source, "model"), &format!("{label} model"))?;
        }
        return Ok(());
    }
    assert_released_v0_keys(source, &["kind"], &[], label)?;
    literal_value(
        get(source, "kind"),
        &[json!("fallback"), json!("user")],
        &format!("{label} kind"),
    )?;
    Ok(())
}

fn model_route_value(value: Option<&Value>, label: &str) -> Result<(), SessionFormatError> {
    let route = exact_record(value, label, &["provider", "model"], &[])?;
    non_empty_string(get(route, "provider"), &format!("{label} provider"))?;
    non_empty_string(get(route, "model"), &format!("{label} model"))?;
    Ok(())
}

/// `subagent/descriptor` versions that format v0 logs contain.
pub const SUBAGENT_DESCRIPTOR_VERSIONS: [u64; 3] = [1, 2, 3];

fn subagent_descriptor_value(
    data: &SessionFormatJsonObject,
    label: &str,
) -> Result<(), SessionFormatError> {
    literal_value(
        get(data, "version"),
        &SUBAGENT_DESCRIPTOR_VERSIONS
            .iter()
            .map(|v| json!(v))
            .collect::<Vec<_>>(),
        &format!("{label} version"),
    )?;
    non_empty_string(get(data, "provider"), &format!("{label} provider"))?;
    let composition = ["agentProvider", "agentModel", "persona", "toolFilter"];
    if get(data, "version") == Some(&json!(1)) {
        assert_released_v0_keys(
            data,
            &["version", "provider", "label"],
            &composition,
            &format!("{label} data"),
        )?;
    } else if get(data, "mode") == Some(&json!("one-shot")) {
        assert_released_v0_keys(
            data,
            &["mode", "version", "provider"],
            &["label"],
            &format!("{label} data"),
        )?;
        if present(get(data, "label")) {
            string_value(get(data, "label"), &format!("{label} label"))?;
        }
        return Ok(());
    } else {
        literal_value(
            get(data, "mode"),
            &[json!("continuable")],
            &format!("{label} mode"),
        )?;
        let optional: Vec<&str> = if get(data, "version") == Some(&json!(3)) {
            vec![
                "agentProvider",
                "agentModel",
                "persona",
                "toolFilter",
                "agentReasoningEffort",
            ]
        } else {
            composition.to_vec()
        };
        assert_released_v0_keys(
            data,
            &["mode", "version", "provider", "label"],
            &optional,
            &format!("{label} data"),
        )?;
    }
    // Descriptor v1 and v2 writers defaulted each route member independently and did not reject empty strings.
    let strict = get(data, "version") == Some(&json!(3));
    let string_field: fn(Option<&Value>, &str) -> Result<(), SessionFormatError> = if strict {
        non_empty_string
    } else {
        string_value
    };
    string_field(get(data, "label"), &format!("{label} label"))?;
    for key in [
        "agentProvider",
        "agentModel",
        "agentReasoningEffort",
        "persona",
    ] {
        if present(get(data, key)) {
            string_field(get(data, key), &format!("{label} {key}"))?;
        }
    }
    if strict && present(get(data, "agentProvider")) != present(get(data, "agentModel")) {
        return err(format!(
            "{label} agentProvider and agentModel must be paired"
        ));
    }
    if present(get(data, "toolFilter")) {
        let filter = exact_record(
            get(data, "toolFilter"),
            &format!("{label} toolFilter"),
            &[],
            &["allow", "deny"],
        )?;
        if !present(get(filter, "allow")) && !present(get(filter, "deny")) {
            return err(format!("{label} toolFilter requires allow or deny"));
        }
        if present(get(filter, "allow")) {
            array_value(
                get(filter, "allow"),
                &format!("{label} allow"),
                |member, member_label| string_field(Some(member), &member_label),
            )?;
        }
        if present(get(filter, "deny")) {
            array_value(
                get(filter, "deny"),
                &format!("{label} deny"),
                |member, member_label| string_field(Some(member), &member_label),
            )?;
        }
    }
    Ok(())
}

fn allowed_models_value(value: Option<&Value>, label: &str) -> Result<(), SessionFormatError> {
    let mut seen = std::collections::HashSet::new();
    let mut count = 0usize;
    array_value(value, label, |member, member_label| {
        let route = exact_record(Some(member), &member_label, &["provider", "model"], &[])?;
        non_empty_string(get(route, "provider"), &format!("{member_label} provider"))?;
        non_empty_string(get(route, "model"), &format!("{member_label} model"))?;
        let key = format!(
            "{}\0{}",
            get(route, "provider").and_then(Value::as_str).unwrap_or(""),
            get(route, "model").and_then(Value::as_str).unwrap_or("")
        );
        if !seen.insert(key.clone()) {
            return err(format!("{label} repeats route {key}"));
        }
        count += 1;
        Ok(())
    })?;
    if count == 0 {
        return err(format!("{label} must be non-empty"));
    }
    Ok(())
}

fn team_selector(data: &SessionFormatJsonObject, label: &str) -> Result<(), SessionFormatError> {
    literal_value(
        get(data, "version"),
        &[json!(1)],
        &format!("{label} version"),
    )?;
    non_empty_string(get(data, "teamId"), &format!("{label} teamId"))?;
    Ok(())
}

fn team_member_value(value: Option<&Value>, label: &str) -> Result<(), SessionFormatError> {
    let member = exact_record(
        value,
        label,
        &["id", "name", "description", "provider", "context", "phase"],
        &["error"],
    )?;
    non_empty_string(get(member, "id"), &format!("{label} id"))?;
    string_value(get(member, "name"), &format!("{label} name"))?;
    string_value(get(member, "description"), &format!("{label} description"))?;
    string_value(get(member, "provider"), &format!("{label} provider"))?;
    literal_value(
        get(member, "context"),
        &[json!("fresh"), json!("fork")],
        &format!("{label} context"),
    )?;
    literal_value(
        get(member, "phase"),
        &[json!("provisioning"), json!("active"), json!("failed")],
        &format!("{label} phase"),
    )?;
    if present(get(member, "error")) {
        string_value(get(member, "error"), &format!("{label} error"))?;
    }
    Ok(())
}

fn team_task_value(value: Option<&Value>, label: &str) -> Result<(), SessionFormatError> {
    let task = exact_record(
        value,
        label,
        &[
            "id",
            "revision",
            "subject",
            "description",
            "status",
            "blockedBy",
            "writeScopes",
        ],
        &["ownerId"],
    )?;
    non_empty_string(get(task, "id"), &format!("{label} id"))?;
    positive_integer_value(get(task, "revision"), &format!("{label} revision"))?;
    string_value(get(task, "subject"), &format!("{label} subject"))?;
    string_value(get(task, "description"), &format!("{label} description"))?;
    literal_value(
        get(task, "status"),
        &[
            json!("pending"),
            json!("in_progress"),
            json!("completed"),
            json!("deleted"),
        ],
        &format!("{label} status"),
    )?;
    if present(get(task, "ownerId")) {
        non_empty_string(get(task, "ownerId"), &format!("{label} ownerId"))?;
    }
    array_value(
        get(task, "blockedBy"),
        &format!("{label} blockedBy"),
        |member, member_label| non_empty_string(Some(member), &member_label),
    )?;
    array_value(
        get(task, "writeScopes"),
        &format!("{label} writeScopes"),
        |member, member_label| string_value(Some(member), &member_label),
    )?;
    Ok(())
}

fn team_message_value(
    value: Option<&Value>,
    label: &str,
    version: u64,
) -> Result<(), SessionFormatError> {
    let message = exact_record(
        value,
        label,
        &[
            "id",
            "senderId",
            "senderName",
            "targetId",
            "delivery",
            "content",
        ],
        &[],
    )?;
    for key in ["id", "senderId", "targetId"] {
        non_empty_string(get(message, key), &format!("{label} {key}"))?;
    }
    string_value(get(message, "senderName"), &format!("{label} senderName"))?;
    literal_value(
        get(message, "delivery"),
        &[json!("quiet"), json!("wakeup")],
        &format!("{label} delivery"),
    )?;
    content_blocks_value(
        get(message, "content"),
        &format!("{label} content"),
        version,
    )?;
    Ok(())
}

fn workflow_identity(
    data: &SessionFormatJsonObject,
    label: &str,
) -> Result<(), SessionFormatError> {
    non_empty_string(get(data, "runId"), &format!("{label} runId"))?;
    positive_integer_value(get(data, "seq"), &format!("{label} seq"))?;
    Ok(())
}

fn deep_seek_search_body_value(
    value: Option<&Value>,
    label: &str,
) -> Result<(), SessionFormatError> {
    let body = exact_record(
        value,
        label,
        &["model", "max_tokens", "messages", "tools"],
        &[],
    )?;
    non_empty_string(get(body, "model"), &format!("{label} model"))?;
    positive_integer_value(get(body, "max_tokens"), &format!("{label} max_tokens"))?;
    let mut message_count = 0usize;
    array_value(
        get(body, "messages"),
        &format!("{label} messages"),
        |member, member_label| {
            let message = exact_record(Some(member), &member_label, &["role", "content"], &[])?;
            literal_value(
                get(message, "role"),
                &[json!("user")],
                &format!("{member_label} role"),
            )?;
            let mut block_count = 0usize;
            array_value(
                get(message, "content"),
                &format!("{member_label} content"),
                |block, block_label| {
                    let text = exact_record(Some(block), &block_label, &["type", "text"], &[])?;
                    literal_value(
                        get(text, "type"),
                        &[json!("text")],
                        &format!("{block_label} type"),
                    )?;
                    string_value(get(text, "text"), &format!("{block_label} text"))?;
                    block_count += 1;
                    Ok(())
                },
            )?;
            if block_count != 1 {
                return err(format!(
                    "{member_label} content must contain one text block"
                ));
            }
            message_count += 1;
            Ok(())
        },
    )?;
    if message_count != 1 {
        return err(format!("{label} messages must contain one user message"));
    }
    let mut tool_count = 0usize;
    array_value(
        get(body, "tools"),
        &format!("{label} tools"),
        |member, member_label| {
            let tool = exact_record(
                Some(member),
                &member_label,
                &["type", "name", "max_uses"],
                &[],
            )?;
            literal_value(
                get(tool, "type"),
                &[json!("web_search_20250305")],
                &format!("{member_label} type"),
            )?;
            literal_value(
                get(tool, "name"),
                &[json!("web_search")],
                &format!("{member_label} name"),
            )?;
            positive_integer_value(get(tool, "max_uses"), &format!("{member_label} max_uses"))?;
            tool_count += 1;
            Ok(())
        },
    )?;
    if tool_count != 1 {
        return err(format!("{label} tools must contain one web search tool"));
    }
    Ok(())
}

/// Validate nested released payload semantics for one known event.
pub fn assert_released_payload_semantics(
    event: &SessionFormatEvent,
    version: u64,
) -> Result<(), SessionFormatError> {
    let kind = event_type(event);
    let seq = event_seq(event);
    let label = format!("{kind} {seq}");
    let data_label = format!("{label} data");
    let data = released_v0_record(event.get("data").unwrap_or(&Value::Null), &data_label)?;
    match kind {
        "agent-preset/selected" => {
            string_value(get(data, "agentPreset"), &format!("{label} agentPreset"))?;
        }
        "agent/inbox/spliced" => {
            literal_value(
                get(data, "target"),
                &[json!("next-turn"), json!("next-step")],
                &format!("{label} target"),
            )?;
            count_value(get(data, "start"), &format!("{label} start"))?;
            if present(get(data, "removedCount")) {
                count_value(get(data, "removedCount"), &format!("{label} removedCount"))?;
            }
            array_value(
                get(data, "inserted"),
                &format!("{label} inserted"),
                |value, _| {
                    message_value(
                        Some(value),
                        &format!("{label} inserted message"),
                        version,
                        Some("user"),
                    )
                },
            )?;
            if present(get(data, "outcome")) {
                literal_value(
                    get(data, "outcome"),
                    &[json!("canceled")],
                    &format!("{label} outcome"),
                )?;
            }
        }
        "approval/asked" => {
            non_empty_string(get(data, "id"), &format!("{label} id"))?;
            non_empty_string(get(data, "toolName"), &format!("{label} toolName"))?;
            if present(get(data, "callId")) {
                non_empty_string(get(data, "callId"), &format!("{label} callId"))?;
            }
            if present(get(data, "reason")) {
                string_value(get(data, "reason"), &format!("{label} reason"))?;
            }
        }
        "approval/decided" => {
            non_empty_string(get(data, "id"), &format!("{label} id"))?;
            literal_value(
                get(data, "outcome"),
                &[
                    json!("allowed-once"),
                    json!("rejected"),
                    json!("cancelled"),
                    json!("unavailable"),
                ],
                &format!("{label} outcome"),
            )?;
        }
        "approval/policy" => {
            literal_value(
                get(data, "policy"),
                &[json!("ask"), json!("never")],
                &format!("{label} policy"),
            )?;
            if present(get(data, "source")) {
                literal_value(
                    get(data, "source"),
                    &[json!("delegation")],
                    &format!("{label} source"),
                )?;
            }
        }
        "assistant/chunk" => {
            coordinate_pair(data, &label)?;
            stream_chunk_value(get(data, "chunk"), &format!("{label} chunk"))?;
        }
        "assistant/message" => {
            coordinate_pair(data, &label)?;
            message_value(
                get(data, "message"),
                &format!("{label} message"),
                version,
                Some("assistant"),
            )?;
            if present(get(data, "usage")) {
                token_usage_value(get(data, "usage"), &format!("{label} usage"))?;
            }
            if present(get(data, "interrupted")) {
                literal_value(
                    get(data, "interrupted"),
                    &[json!(true)],
                    &format!("{label} interrupted"),
                )?;
            }
        }
        "command/done" => {
            non_empty_string(get(data, "commandId"), &format!("{label} commandId"))?;
            literal_value(
                get(data, "kind"),
                &[json!("success"), json!("error")],
                &format!("{label} kind"),
            )?;
            if present(get(data, "text")) {
                string_value(get(data, "text"), &format!("{label} text"))?;
            }
            if present(get(data, "sourceEventSeq")) {
                earlier_seq(
                    get(data, "sourceEventSeq"),
                    seq,
                    &format!("{label} sourceEventSeq"),
                )?;
            }
        }
        "command/run" => {
            non_empty_string(get(data, "commandId"), &format!("{label} commandId"))?;
            non_empty_string(get(data, "name"), &format!("{label} name"))?;
            if present(get(data, "args")) {
                string_value(get(data, "args"), &format!("{label} args"))?;
            }
            let source = exact_record(
                get(data, "source"),
                &format!("{label} source"),
                &["kind"],
                &[],
            )?;
            literal_value(
                get(source, "kind"),
                &[json!("user")],
                &format!("{label} source kind"),
            )?;
        }
        "compaction/start" | "compaction/end" => {
            non_empty_string(get(data, "compactionId"), &format!("{label} compactionId"))?;
            if present(get(data, "sourceCommandId")) {
                non_empty_string(
                    get(data, "sourceCommandId"),
                    &format!("{label} sourceCommandId"),
                )?;
            }
            nullable_count_value(get(data, "turn"), &format!("{label} turn"))?;
            if present(get(data, "error")) {
                string_value(get(data, "error"), &format!("{label} error"))?;
            }
        }
        "compaction/prune" => {
            shadowed_value(data, seq, &label)?;
        }
        "compaction/summary" => {
            if get(data, "llmStreamCall") == Some(&json!(true)) && !present(get(data, "rawOutput"))
            {
                return err(format!("{label} llmStreamCall requires rawOutput"));
            }
            non_empty_string(get(data, "compactionId"), &format!("{label} compactionId"))?;
            if present(get(data, "sourceCommandId")) {
                non_empty_string(
                    get(data, "sourceCommandId"),
                    &format!("{label} sourceCommandId"),
                )?;
            }
            content_blocks_value(get(data, "summary"), &format!("{label} summary"), version)?;
            shadowed_value(data, seq, &label)?;
            non_empty_string(get(data, "provider"), &format!("{label} provider"))?;
            non_empty_string(get(data, "model"), &format!("{label} model"))?;
            if present(get(data, "maxTokens")) {
                count_value(get(data, "maxTokens"), &format!("{label} maxTokens"))?;
            }
            if present(get(data, "usage")) {
                token_usage_value(get(data, "usage"), &format!("{label} usage"))?;
            }
            if present(get(data, "rawOutput")) {
                content_blocks_value(
                    get(data, "rawOutput"),
                    &format!("{label} rawOutput"),
                    version,
                )?;
            }
            if present(get(data, "llmStreamCall")) {
                literal_value(
                    get(data, "llmStreamCall"),
                    &[json!(true)],
                    &format!("{label} llmStreamCall"),
                )?;
            }
        }
        "feedback/record" => {
            non_empty_string(get(data, "text"), &format!("{label} text"))?;
        }
        "goal/change" => {
            goal_change_value(data, &label)?;
        }
        "hook/invoked" => {
            count_value(get(data, "turn"), &format!("{label} turn"))?;
            non_empty_string(get(data, "point"), &format!("{label} point"))?;
            literal_value(
                get(data, "dialect"),
                &[json!("claude-code"), json!("codex")],
                &format!("{label} dialect"),
            )?;
            if present(get(data, "matcher")) {
                string_value(get(data, "matcher"), &format!("{label} matcher"))?;
            }
            non_empty_string(get(data, "handlerId"), &format!("{label} handlerId"))?;
        }
        "hook/result" => {
            count_value(get(data, "turn"), &format!("{label} turn"))?;
            non_empty_string(get(data, "point"), &format!("{label} point"))?;
            non_empty_string(get(data, "handlerId"), &format!("{label} handlerId"))?;
            non_empty_string(get(data, "decision"), &format!("{label} decision"))?;
            if present(get(data, "exitCode")) {
                safe_integer_value(get(data, "exitCode"), &format!("{label} exitCode"))?;
            }
            if present(get(data, "stderrSummary")) {
                string_value(
                    get(data, "stderrSummary"),
                    &format!("{label} stderrSummary"),
                )?;
            }
            if finite_number_value(get(data, "durationMs"), &format!("{label} durationMs"))? < 0.0 {
                return err(format!("{label} durationMs must be non-negative"));
            }
        }
        "llm/retry" => {
            non_empty_string(get(data, "retryId"), &format!("{label} retryId"))?;
            coordinate_pair(data, &label)?;
            non_empty_string(get(data, "provider"), &format!("{label} provider"))?;
            literal_value(
                get(data, "mode"),
                &[json!("normal"), json!("always")],
                &format!("{label} mode"),
            )?;
            non_empty_string(get(data, "policyKey"), &format!("{label} policyKey"))?;
            let retry = positive_integer_value(get(data, "retry"), &format!("{label} retry"))?;
            if get(data, "mode") == Some(&json!("normal")) {
                let max_retries = positive_integer_value(
                    get(data, "maxRetries"),
                    &format!("{label} maxRetries"),
                )?;
                if retry > max_retries {
                    return err(format!("{label} retry exceeds maxRetries"));
                }
            } else if present(get(data, "maxRetries")) {
                return err(format!("{label} always mode must omit maxRetries"));
            }
            let delay_ms = finite_number_value(get(data, "delayMs"), &format!("{label} delayMs"))?;
            if delay_ms < 0.0 {
                return err(format!("{label} delayMs must be non-negative"));
            }
            if delay_ms > 2_147_483_647.0 {
                return err(format!("{label} delayMs exceeds the timer range"));
            }
            llm_failure_value(get(data, "failure"), &format!("{label} failure"))?;
        }
        "llm/retry-started" => {
            non_empty_string(get(data, "retryId"), &format!("{label} retryId"))?;
            coordinate_pair(data, &label)?;
            positive_integer_value(get(data, "retry"), &format!("{label} retry"))?;
        }
        "model/selection" => {
            non_empty_string(get(data, "provider"), &format!("{label} provider"))?;
            non_empty_string(get(data, "model"), &format!("{label} model"))?;
            if present(get(data, "reasoningEffort")) {
                non_empty_string(
                    get(data, "reasoningEffort"),
                    &format!("{label} reasoningEffort"),
                )?;
            }
        }
        "permission/preset" => {
            non_empty_string(get(data, "preset"), &format!("{label} preset"))?;
        }
        "plan/mode" => {
            boolean_value(get(data, "active"), &format!("{label} active"))?;
        }
        "request/context" => {
            non_empty_string(get(data, "provider"), &format!("{label} provider"))?;
            non_empty_string(get(data, "model"), &format!("{label} model"))?;
            if present(get(data, "contextWindow")) {
                positive_integer_value(
                    get(data, "contextWindow"),
                    &format!("{label} contextWindow"),
                )?;
            }
        }
        "request/header" => {
            request_header_value(get(data, "header"), &format!("{label} header"))?;
            literal_value(
                get(data, "reason"),
                &[
                    json!("initial"),
                    json!("resume"),
                    json!("change"),
                    json!("series"),
                ],
                &format!("{label} reason"),
            )?;
            if present(get(data, "startsSeries")) {
                literal_value(
                    get(data, "startsSeries"),
                    &[json!(true)],
                    &format!("{label} startsSeries"),
                )?;
            }
        }
        "sandbox/mode" => {
            literal_value(
                get(data, "mode"),
                &[
                    json!("read-only"),
                    json!("workspace-write"),
                    json!("danger-full-access"),
                ],
                &format!("{label} mode"),
            )?;
            if present(get(data, "source")) {
                literal_value(
                    get(data, "source"),
                    &[json!("delegation")],
                    &format!("{label} source"),
                )?;
            }
        }
        "schedule/change" => {
            schedule_change_value(data, &label)?;
        }
        "session-log-deepseek/delivery-accepted" => {
            let accepted_version = if present(get(data, "sessionFormatVersion")) {
                count_value(
                    get(data, "sessionFormatVersion"),
                    &format!("{label} sessionFormatVersion"),
                )?
            } else {
                0
            };
            if accepted_version == version {
                non_empty_string(get(data, "sessionId"), &format!("{label} sessionId"))?;
                earlier_seq(get(data, "throughSeq"), seq, &format!("{label} throughSeq"))?;
            }
        }
        "session/end-seed" => {}
        "session/title" => {
            non_empty_string(get(data, "title"), &format!("{label} title"))?;
            seq_array(
                get(data, "messageSeqs"),
                seq,
                &format!("{label} messageSeqs"),
                false,
            )?;
            title_source_value(get(data, "source"), &format!("{label} source"))?;
        }
        "session/title-llm-request" => {
            non_empty_string(
                get(data, "titleProvider"),
                &format!("{label} titleProvider"),
            )?;
            seq_array(
                get(data, "messageSeqs"),
                seq,
                &format!("{label} messageSeqs"),
                true,
            )?;
            model_route_value(get(data, "route"), &format!("{label} route"))?;
            string_value(get(data, "system"), &format!("{label} system"))?;
            array_value(
                get(data, "messages"),
                &format!("{label} messages"),
                |value, _| message_value(Some(value), &format!("{label} message"), version, None),
            )?;
            positive_integer_value(get(data, "maxTokens"), &format!("{label} maxTokens"))?;
        }
        "step/end" | "step/start" => {
            coordinate_pair(data, &label)?;
        }
        "subagent/descriptor" => {
            subagent_descriptor_value(data, &label)?;
        }
        "subagent/model-selection-policy" => {
            allowed_models_value(
                get(data, "allowedModels"),
                &format!("{label} allowedModels"),
            )?;
        }
        "team/member" => {
            team_selector(data, &label)?;
            team_member_value(get(data, "member"), &format!("{label} member"))?;
        }
        "team/message/delivered" => {
            team_selector(data, &label)?;
            non_empty_string(get(data, "messageId"), &format!("{label} messageId"))?;
            non_empty_string(get(data, "targetId"), &format!("{label} targetId"))?;
        }
        "team/message/queued" => {
            team_selector(data, &label)?;
            team_message_value(get(data, "message"), &format!("{label} message"), version)?;
        }
        "team/task" => {
            team_selector(data, &label)?;
            team_task_value(get(data, "task"), &format!("{label} task"))?;
        }
        "todo/write" => {
            array_value(
                get(data, "todos"),
                &format!("{label} todos"),
                |value, item_label| {
                    let item = exact_record(Some(value), &item_label, &["content", "status"], &[])?;
                    string_value(get(item, "content"), &format!("{item_label} content"))?;
                    literal_value(
                        get(item, "status"),
                        &[json!("pending"), json!("in_progress"), json!("completed")],
                        &format!("{item_label} status"),
                    )?;
                    Ok(())
                },
            )?;
        }
        "tool-workflow/agent-end" => {
            workflow_identity(data, &label)?;
            literal_value(
                get(data, "outcome"),
                &[json!("completed"), json!("failed"), json!("cancelled")],
                &format!("{label} outcome"),
            )?;
        }
        "tool-workflow/agent-start" => {
            workflow_identity(data, &label)?;
            string_value(get(data, "label"), &format!("{label} label"))?;
            if present(get(data, "phase")) {
                string_value(get(data, "phase"), &format!("{label} phase"))?;
            }
            non_empty_string(get(data, "childId"), &format!("{label} childId"))?;
        }
        "tool-workflow/run-end" => {
            non_empty_string(get(data, "runId"), &format!("{label} runId"))?;
            literal_value(
                get(data, "stopReason"),
                &[json!("completed"), json!("cancelled"), json!("error")],
                &format!("{label} stopReason"),
            )?;
        }
        "tool-workflow/run-start" => {
            non_empty_string(get(data, "runId"), &format!("{label} runId"))?;
            non_empty_string(get(data, "name"), &format!("{label} name"))?;
        }
        "tool/call" => {
            coordinate_pair(data, &label)?;
            non_empty_string(get(data, "callId"), &format!("{label} callId"))?;
            non_empty_string(get(data, "name"), &format!("{label} name"))?;
            string_value(get(data, "arguments"), &format!("{label} arguments"))?;
        }
        "tool/code-dispatch" | "tool/code-dispatch-start" => {
            non_empty_string(get(data, "rootCallId"), &format!("{label} rootCallId"))?;
            non_empty_string(get(data, "parentCallId"), &format!("{label} parentCallId"))?;
            non_empty_string(get(data, "subCallId"), &format!("{label} subCallId"))?;
            non_empty_string(get(data, "name"), &format!("{label} name"))?;
            if kind == "tool/code-dispatch" {
                boolean_value(get(data, "isError"), &format!("{label} isError"))?;
                content_blocks_value(get(data, "content"), &format!("{label} content"), version)?;
            }
        }
        "tool/result" => {
            coordinate_pair(data, &label)?;
            message_value(
                get(data, "message"),
                &format!("{label} message"),
                version,
                Some("tool"),
            )?;
            if present(get(data, "error")) {
                let error = exact_record(
                    get(data, "error"),
                    &format!("{label} error"),
                    &["name", "code"],
                    &[],
                )?;
                non_empty_string(get(error, "name"), &format!("{label} error name"))?;
                non_empty_string(get(error, "code"), &format!("{label} error code"))?;
            }
        }
        "turn/end" => {
            count_value(get(data, "turn"), &format!("{label} turn"))?;
            turn_end_reason_value(get(data, "reason"), &format!("{label} reason"))?;
        }
        "turn/start" => {
            count_value(get(data, "turn"), &format!("{label} turn"))?;
        }
        "user/message" => {
            message_value(
                Some(&Value::Object(data.clone())),
                &label,
                version,
                Some("user"),
            )?;
        }
        "web/deepseek-search-llm-request" => {
            non_empty_string(get(data, "endpoint"), &format!("{label} endpoint"))?;
            non_empty_string(get(data, "apiVersion"), &format!("{label} apiVersion"))?;
            deep_seek_search_body_value(get(data, "body"), &format!("{label} body"))?;
        }
        other => {
            return err(format!(
                "released payload validator is missing event {}",
                json!(other)
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(ty: &str, seq: u64, data: Value) -> SessionFormatEvent {
        let mut event = SessionFormatEvent::new();
        event.insert("type".into(), json!(ty));
        event.insert("seq".into(), json!(seq));
        event.insert("time".into(), json!(0));
        event.insert("data".into(), data);
        event
    }

    #[test]
    fn dispositions_cover_inventory() {
        for ty in released_v0_event_types() {
            assert!(released_v0_event_disposition(ty).is_some(), "{ty}");
        }
        assert!(released_v0_event_disposition("unknown/type").is_none());
        let dispatch = released_v0_event_disposition("tool/code-dispatch").unwrap();
        assert_eq!(dispatch.opaque, &["arguments"]);
    }

    #[test]
    fn keys_enforce_exact_membership() {
        let mut record = SessionFormatJsonObject::new();
        record.insert("a".into(), json!(1));
        assert!(assert_released_v0_keys(&record, &["a"], &[], "x").is_ok());
        record.insert("b".into(), json!(2));
        let failure = assert_released_v0_keys(&record, &["a"], &[], "x").unwrap_err();
        assert_eq!(failure.to_string(), "x has unexpected member \"b\"");
        let missing = assert_released_v0_keys(&record, &["a", "c"], &["b"], "x").unwrap_err();
        assert_eq!(missing.to_string(), "x lacks required member \"c\"");
    }

    #[test]
    fn validates_turn_start_and_rejects_bad_turn() {
        let good = event("turn/start", 0, json!({"turn": 1}));
        assert!(assert_released_payload_semantics(&good, 1).is_ok());
        let bad = event("turn/start", 0, json!({"turn": -1}));
        assert!(assert_released_payload_semantics(&bad, 1).is_err());
    }

    #[test]
    fn validates_retry_normal_mode_bounds() {
        let retry = event(
            "llm/retry",
            3,
            json!({
                "retryId": "r", "turn": 1, "step": 0, "provider": "p", "mode": "normal",
                "policyKey": "k", "retry": 2, "maxRetries": 1, "delayMs": 0,
                "failure": {"message": "m", "code": "c"}
            }),
        );
        let failure = assert_released_payload_semantics(&retry, 1).unwrap_err();
        assert!(
            failure.to_string().contains("retry exceeds maxRetries"),
            "{failure}"
        );
    }

    #[test]
    fn validates_schedule_every_minimum() {
        let schedule = event(
            "schedule/change",
            0,
            json!({
                "version": 1, "operation": "create",
                "schedule": {"id": "s", "kind": "every", "prompt": "p", "everySeconds": 60, "scheduledAt": "2024-01-01T00:00:00.000Z"}
            }),
        );
        let failure = assert_released_payload_semantics(&schedule, 1).unwrap_err();
        assert!(
            failure
                .to_string()
                .contains("everySeconds must be at least 300"),
            "{failure}"
        );
    }

    #[test]
    fn canonical_instant_shape() {
        assert!(is_canonical_utc_instant("2024-01-01T00:00:00.000Z"));
        assert!(!is_canonical_utc_instant("2023-02-30T00:00:00.000Z"));
        assert!(!is_canonical_utc_instant("0000-01-01T00:00:00.000Z"));
        assert!(!is_canonical_utc_instant("2024-01-01T00:00:00Z"));
        assert!(!is_canonical_utc_instant("2024-01-01T00:00:00.000+00:00"));
    }

    #[test]
    fn user_message_requires_user_source_role() {
        let message = event(
            "user/message",
            0,
            json!({
                "role": "user", "id": "m1",
                "content": [{"type": "text", "text": "hi"}],
                "source": {"kind": "user"}
            }),
        );
        assert!(assert_released_payload_semantics(&message, 1).is_ok());
    }

    #[test]
    fn tool_result_requires_single_tool_result_block() {
        let result = event(
            "tool/result",
            2,
            json!({
                "turn": 1, "step": 0,
                "message": {
                    "role": "user", "id": "m",
                    "content": [{"type": "tool-result", "toolCallId": "c1", "content": []}],
                    "source": {"kind": "tool", "callId": "c1"}
                }
            }),
        );
        assert!(assert_released_payload_semantics(&result, 1).is_ok());
        let mismatched = event(
            "tool/result",
            2,
            json!({
                "turn": 1, "step": 0,
                "message": {
                    "role": "user", "id": "m",
                    "content": [{"type": "tool-result", "toolCallId": "other", "content": []}],
                    "source": {"kind": "tool", "callId": "c1"}
                }
            }),
        );
        let failure = assert_released_payload_semantics(&mismatched, 1).unwrap_err();
        assert!(
            failure
                .to_string()
                .contains("must contain exactly one tool-result block"),
            "{failure}"
        );
    }

    #[test]
    fn descriptor_pairing_strict_for_v3() {
        let descriptor = event(
            "subagent/descriptor",
            0,
            json!({"version": 3, "provider": "p", "mode": "continuable", "label": "l", "agentProvider": "ap"}),
        );
        let failure = assert_released_payload_semantics(&descriptor, 1).unwrap_err();
        assert!(
            failure
                .to_string()
                .contains("agentProvider and agentModel must be paired"),
            "{failure}"
        );
    }
}
