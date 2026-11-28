//! Installed current-format validation and pure message projections.
//!
//! Ports `current.ts` and `message-projections.ts`. The replay checks use the
//! shared v4 envelope/header implementation in `dsh-core` and locally reproduce
//! the stateful surface-transition rules that the TypeScript `SurfaceManager`
//! applies while `validateSessionLog` admits seed events.

use std::collections::{HashMap, HashSet};

use dsh_core::events::{
    EventEnvelope, SESSION_FORMAT_VERSION, SurfaceOp, validate_v4_row_admission,
};
use dsh_core::ids::{MAX_SAFE_INTEGER, SessionLogOffset, SessionSeq};
use dsh_core::session_header::{
    SessionHeader, validate_inherited_cut, validate_session_header_value,
};
use dsh_prelude::serde_json::{Value, json};
use dsh_session_session_format::SessionFormatError;

use crate::units::u030c::format::{SessionFormatArtifact, SessionFormatHeader};

fn error(message: impl Into<String>) -> SessionFormatError {
    SessionFormatError::Format(message.into())
}

fn version_text(value: Option<&Value>) -> String {
    match value {
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::String(text)) => text.clone(),
        Some(Value::Bool(flag)) => flag.to_string(),
        Some(Value::Null) | None => "undefined".into(),
        Some(other) => other.to_string(),
    }
}

fn is_record(value: &Value) -> bool {
    value.as_object().is_some()
}

fn safe_count(value: &Value) -> Option<u64> {
    value.as_u64().filter(|value| *value <= MAX_SAFE_INTEGER)
}

fn as_object<'a>(
    value: &'a Value,
    subject: &str,
) -> Result<&'a serde_json::Map<String, Value>, SessionFormatError> {
    value
        .as_object()
        .ok_or_else(|| error(format!("{subject} must be an object")))
}

/// Validate current logical metadata through the installed Session package.
pub fn validate_installed_current_session_header(
    header: &SessionFormatHeader,
) -> Result<(), SessionFormatError> {
    let version = header.get("version").and_then(Value::as_u64);
    if version != Some(u64::from(SESSION_FORMAT_VERSION)) {
        return Err(error(format!(
            "installed Session format is v{SESSION_FORMAT_VERSION}, got v{}",
            version_text(header.get("version"))
        )));
    }
    validate_installed_log(header, &[], 0)
}

/// Validate current header, event envelopes, messages, surface operations, and seed cut.
pub fn validate_installed_current_session_artifact(
    artifact: &SessionFormatArtifact,
) -> Result<(), SessionFormatError> {
    let version = artifact.header.get("version").and_then(Value::as_u64);
    if version != Some(u64::from(SESSION_FORMAT_VERSION)) {
        return Err(error(format!(
            "installed Session format is v{SESSION_FORMAT_VERSION}, got v{}",
            version_text(artifact.header.get("version"))
        )));
    }
    validate_installed_log(
        &artifact.header,
        &artifact.events,
        artifact.inherited_event_count,
    )
}

fn validate_installed_log(
    header_value: &Value,
    event_values: &[Value],
    inherited_event_count: u64,
) -> Result<(), SessionFormatError> {
    let header: SessionHeader = validate_session_header_value(header_value, None)
        .map_err(|header_error| error(header_error.to_string()))?;
    let mut events = Vec::with_capacity(event_values.len());
    let mut surface = SurfaceState::default();
    for (index, value) in event_values.iter().enumerate() {
        let event: EventEnvelope =
            dsh_prelude::serde_json::from_value(value.clone()).map_err(|_| {
                error(format!(
                    "seed event at index {index} has an invalid event envelope"
                ))
            })?;
        let expected = SessionSeq::try_from(index as u64).map_err(|_| {
            error(format!(
                "seed event at index {index} has an invalid event envelope"
            ))
        })?;
        if event.seq.get() != index as u64 {
            return Err(error(format!(
                "seed event at index {index} has seq {} (expected {index}); seed must be contiguous from 0",
                event.seq.get()
            )));
        }
        event
            .validate_at(expected)
            .map_err(|event_error| error(event_error.to_string()))?;
        validate_v4_row_admission(value).map_err(|event_error| error(event_error.to_string()))?;
        validate_event_data(value, index)?;
        replay_surface_event(&event, &mut surface, &events)?;
        events.push(event);
    }

    let supplied = SessionLogOffset::try_from(inherited_event_count)
        .map_err(|_| error("session inherited event count must be a non-negative safe integer"))?;
    validate_inherited_cut(&header, true, Some(supplied), &events, false)
        .map_err(|cut_error| error(cut_error.to_string()))?;
    Ok(())
}

fn validate_event_data(event: &Value, index: usize) -> Result<(), SessionFormatError> {
    let Some(kind) = event.get("type").and_then(Value::as_str) else {
        return Ok(());
    };
    let data = event.get("data").unwrap_or(&Value::Null);
    let subject = format!("seed {kind} at index {index}");

    if matches!(
        kind,
        "developer/message"
            | "system/message"
            | "user/message"
            | "assistant/message"
            | "tool/result"
    ) {
        validate_surface_event_data(event, &subject)?;
        assert_message_event_shape(event, &subject)?;
    }

    match kind {
        "request/header" => {
            validate_surface_event_data(event, &subject)?;
            let record = as_object(data, &format!("{subject} data"))?;
            let header = record
                .get("header")
                .and_then(Value::as_object)
                .ok_or_else(|| {
                    error(format!(
                        "seed request/header at index {index} lacks provider/model"
                    ))
                })?;
            let config = header
                .get("config")
                .and_then(Value::as_object)
                .ok_or_else(|| {
                    error(format!(
                        "seed request/header at index {index} lacks provider/model"
                    ))
                })?;
            let provider = config.get("provider").and_then(Value::as_str).unwrap_or("");
            let model = config.get("model").and_then(Value::as_str).unwrap_or("");
            if provider.is_empty() || model.is_empty() {
                return Err(error(format!(
                    "seed request/header at index {index} lacks provider/model"
                )));
            }
            if config
                .get("reasoningEffort")
                .is_some_and(|value| value.as_str().is_none_or(str::is_empty))
            {
                return Err(error(format!(
                    "seed request/header at index {index} has an invalid reasoningEffort"
                )));
            }
            validate_adapter_defaults(header.get("adapterDefaults"), config, index)?;
            let reason = record.get("reason").and_then(Value::as_str);
            if !matches!(reason, Some("initial" | "resume" | "change" | "series")) {
                return Err(error(format!(
                    "seed request/header at index {index} has an invalid reason"
                )));
            }
            if record
                .get("startsSeries")
                .is_some_and(|value| value != &Value::Bool(true))
            {
                return Err(error(format!(
                    "seed request/header at index {index} has an invalid startsSeries marker"
                )));
            }
        }
        "assistant/attempt" | "assistant/message" => {
            let record = data.as_object();
            let valid_counts = record
                .and_then(|data| data.get("turn"))
                .and_then(safe_count)
                .is_some()
                && record
                    .and_then(|data| data.get("step"))
                    .and_then(safe_count)
                    .is_some()
                && record
                    .and_then(|data| data.get("stream"))
                    .is_some_and(Value::is_array);
            if !valid_counts {
                return Err(error(format!(
                    "seed {kind} at index {index} has invalid settlement fields"
                )));
            }
        }
        _ => {}
    }
    Ok(())
}

fn validate_adapter_defaults(
    value: Option<&Value>,
    config: &serde_json::Map<String, Value>,
    index: usize,
) -> Result<(), SessionFormatError> {
    let Some(value) = value else { return Ok(()) };
    let invalid = || {
        error(format!(
            "seed request/header at index {index} has invalid adapterDefaults"
        ))
    };
    let Some(defaults) = value.as_object() else {
        return Err(invalid());
    };
    if defaults
        .keys()
        .any(|key| !matches!(key.as_str(), "reasoningEffort" | "maxTokens"))
        || defaults.values().any(|marker| marker != &Value::Bool(true))
        || (defaults.get("reasoningEffort") == Some(&Value::Bool(true))
            && !config.contains_key("reasoningEffort"))
        || (defaults.get("maxTokens") == Some(&Value::Bool(true))
            && !config.contains_key("maxTokens"))
    {
        return Err(invalid());
    }
    Ok(())
}

fn validate_surface_event_data(event: &Value, subject: &str) -> Result<(), SessionFormatError> {
    let kind = event.get("type").and_then(Value::as_str).unwrap_or("");
    let data = event.get("data").unwrap_or(&Value::Null);
    if matches!(
        kind,
        "developer/message"
            | "system/message"
            | "user/message"
            | "assistant/message"
            | "tool/result"
    ) && let Some(record) = data.as_object()
    {
        let message = if kind == "user/message" {
            Some(data)
        } else {
            record.get("message")
        };
        if let Some(message) = message.filter(|value| is_record(value)) {
            let is_developer_event = kind == "developer/message";
            let is_developer_role =
                message.get("role").and_then(Value::as_str) == Some("developer");
            if is_developer_event != is_developer_role {
                return Err(error(format!(
                    "{subject} developer/message and developer role must occur together"
                )));
            }
            if !is_developer_role
                && message
                    .get("content")
                    .and_then(Value::as_array)
                    .is_some_and(|content| {
                        content.iter().any(|block| {
                            block.get("type").and_then(Value::as_str) == Some("tool-addition")
                                || block.get("type").and_then(Value::as_str) == Some("tool-removal")
                        })
                    })
            {
                return Err(error(format!(
                    "{subject} tool-change blocks require developer role"
                )));
            }
            if is_developer_event
                && let Some(content) = message.get("content").and_then(Value::as_array)
            {
                let mut has_additions = false;
                for block in content {
                    let block_kind = block.get("type").and_then(Value::as_str);
                    if !matches!(block_kind, Some("tool-addition" | "tool-removal")) {
                        continue;
                    }
                    if block
                        .get("toolName")
                        .and_then(Value::as_str)
                        .is_none_or(str::is_empty)
                    {
                        return Err(error(format!(
                            "{subject} {} requires a nonempty toolName",
                            block_kind.unwrap_or("tool-change")
                        )));
                    }
                    if block_kind == Some("tool-addition") {
                        has_additions = true;
                        if block
                            .as_object()
                            .is_some_and(|block| block.contains_key("tool"))
                        {
                            return Err(error(format!(
                                "{subject} tool-addition must omit inline tool definitions"
                            )));
                        }
                    }
                }
                let header_seq_valid = record.get("headerSeq").and_then(safe_count).is_some();
                if if has_additions {
                    !header_seq_valid
                } else {
                    record.contains_key("headerSeq")
                } {
                    return Err(error(format!(
                        "{subject} requires headerSeq exactly when tool additions are present"
                    )));
                }
            }
        }
    }

    if kind == "request/header" {
        let record = data
            .as_object()
            .ok_or_else(|| error(format!("{subject} data must be an object")))?;
        let header = record
            .get("header")
            .and_then(Value::as_object)
            .ok_or_else(|| error(format!("{subject} header must be an object")))?;
        if header.contains_key("system") {
            return Err(error(format!(
                "{subject} must omit header.system; use system/message"
            )));
        }
        if header
            .get("tools")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
        {
            return Err(error(format!("{subject} must omit empty tools")));
        }
        if header
            .get("adapterDefaults")
            .and_then(Value::as_object)
            .is_some_and(serde_json::Map::is_empty)
        {
            return Err(error(format!("{subject} must omit empty adapterDefaults")));
        }
    } else if kind == "tool/result" {
        let record = data
            .as_object()
            .ok_or_else(|| error(format!("{subject} data must be an object")))?;
        if record.contains_key("error") {
            let valid = record
                .get("message")
                .and_then(Value::as_object)
                .is_some_and(|message| message.get("isError") == Some(&Value::Bool(true)));
            if !valid {
                return Err(error(format!(
                    "{subject} error requires message.isError === true"
                )));
            }
        }
    }
    Ok(())
}

fn expected_role(kind: &str) -> Option<&'static str> {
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
    source: &serde_json::Map<String, Value>,
    content: &Value,
    subject: &str,
) -> Result<(), SessionFormatError> {
    let invalid = || error(format!("{subject} has invalid system section attribution"));
    for marker in ["complete", "reset"] {
        if source
            .get(marker)
            .is_some_and(|value| value != &Value::Bool(true))
        {
            return Err(error(format!(
                "{subject} has invalid {marker} system prompt marker"
            )));
        }
    }
    let Some(sections_value) = source.get("sections") else {
        if source.contains_key("reset") {
            return Err(error(format!(
                "{subject} requires system section attribution"
            )));
        }
        return Ok(());
    };
    let Some(sections) = sections_value.as_array() else {
        return Err(invalid());
    };
    let Some(blocks) = content.as_array() else {
        return Err(invalid());
    };
    if blocks.iter().any(|block| {
        block.get("type").and_then(Value::as_str) != Some("text")
            || block.get("text").and_then(Value::as_str).is_none()
    }) {
        return Err(invalid());
    }
    let mut names = HashSet::new();
    let mut indices = HashSet::new();
    for section in sections {
        let Some(section) = section.as_object() else {
            return Err(invalid());
        };
        let Some(name) = section
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
        else {
            return Err(invalid());
        };
        let state = section.get("state").and_then(Value::as_str);
        if !matches!(state, Some("active" | "retired")) {
            return Err(invalid());
        }
        if state == Some("active")
            && !section
                .get("order")
                .and_then(Value::as_f64)
                .is_some_and(f64::is_finite)
        {
            return Err(invalid());
        }
        let content_index = section.get("contentIndex");
        if state == Some("retired") && content_index.is_some() {
            return Err(invalid());
        }
        let mut references = Vec::new();
        if state == Some("active") {
            let Some(content_index) = content_index else {
                return Err(invalid());
            };
            references.push(content_index);
        }
        if let Some(notice_index) = section.get("noticeIndex") {
            let Some(notices) = notice_index.as_array() else {
                return Err(invalid());
            };
            references.extend(notices.iter());
        }
        if !names.insert(name.to_owned()) {
            return Err(invalid());
        }
        for reference in references {
            let Some(index) = reference.as_u64() else {
                return Err(invalid());
            };
            if index as usize >= blocks.len() || index > MAX_SAFE_INTEGER || !indices.insert(index)
            {
                return Err(invalid());
            }
        }
    }
    Ok(())
}

fn assert_message_event_shape(event: &Value, subject: &str) -> Result<(), SessionFormatError> {
    let Some(kind) = event.get("type").and_then(Value::as_str) else {
        return Ok(());
    };
    let Some(role) = expected_role(kind) else {
        return Ok(());
    };
    let data = event.get("data").unwrap_or(&Value::Null);
    let record = data.as_object();
    let message = if kind == "user/message" {
        Some(data)
    } else {
        record.and_then(|data| data.get("message"))
    };
    let Some(message) = message.and_then(Value::as_object) else {
        return Err(error(format!("{subject} lacks an identified message")));
    };
    if message
        .get("id")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
    {
        return Err(error(format!("{subject} lacks an identified message")));
    }
    if message.get("role").and_then(Value::as_str) != Some(role) {
        return Err(error(format!(
            "{subject} message must have role \"{role}\""
        )));
    }
    let Some(source) = message.get("source").and_then(Value::as_object) else {
        return Err(error(format!("{subject} message has invalid source")));
    };
    if source
        .get("kind")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
    {
        return Err(error(format!("{subject} message has invalid source")));
    }
    if !message.get("content").is_some_and(Value::is_array) {
        return Err(error(format!("{subject} message has invalid content")));
    }
    match kind {
        "system/message" => {
            if source.get("kind").and_then(Value::as_str) != Some("system-prompt") {
                return Err(error(format!(
                    "{subject} message must have system-prompt source"
                )));
            }
            assert_system_section_metadata(
                source,
                message.get("content").unwrap_or(&Value::Null),
                subject,
            )?;
        }
        "assistant/message" => {
            let provider = source.get("provider").and_then(Value::as_str).unwrap_or("");
            let model = source.get("model").and_then(Value::as_str).unwrap_or("");
            if source.get("kind").and_then(Value::as_str) != Some("model")
                || provider.is_empty()
                || model.is_empty()
            {
                return Err(error(format!("{subject} message must have model source")));
            }
        }
        "tool/result" => {
            let call_id = source.get("callId").and_then(Value::as_str).unwrap_or("");
            if source.get("kind").and_then(Value::as_str) != Some("tool") || call_id.is_empty() {
                return Err(error(format!("{subject} message must have tool source")));
            }
            if message.get("toolCallId").and_then(Value::as_str) != Some(call_id) {
                return Err(error(format!(
                    "{subject} message has mismatched tool call ids"
                )));
            }
        }
        _ => {}
    }
    Ok(())
}

#[derive(Default)]
struct SurfaceState {
    nodes: Vec<u64>,
    projected_messages: HashMap<u64, Value>,
}

/// Readonly history immediately before a message-projection event.
pub struct SessionMessageProjectionContext<'a> {
    /// Current message-producing event sequences in model-visible order.
    pub nodes: &'a [u64],
    /// Contiguous event window; entries at or beyond the candidate seq are not committed inputs.
    pub events: &'a [EventEnvelope],
    /// Absolute sequence of the window's first event.
    pub base_seq: u64,
    /// Previously projected messages keyed by their original event sequences.
    pub messages: &'a HashMap<u64, Value>,
}

/// Pure interpretation of one plugin-owned event that changes existing message content.
pub trait SessionMessageProjection: Send + Sync {
    fn event_type(&self) -> &'static str;
    fn project(
        &self,
        event: &EventEnvelope,
        context: &SessionMessageProjectionContext<'_>,
    ) -> Result<HashMap<u64, Value>, SessionFormatError>;
}

/// Installed pure interpreter for durable `image/offload` decisions.
pub struct ImageOffloadProjection;

impl SessionMessageProjection for ImageOffloadProjection {
    fn event_type(&self) -> &'static str {
        "image/offload"
    }

    fn project(
        &self,
        event: &EventEnvelope,
        context: &SessionMessageProjectionContext<'_>,
    ) -> Result<HashMap<u64, Value>, SessionFormatError> {
        project_image_offload(event, context)
    }
}

static IMAGE_OFFLOAD_PROJECTION: ImageOffloadProjection = ImageOffloadProjection;

/// Installed interpretation definitions; recovery listeners remain owned by their plugins.
pub static CURRENT_SESSION_MESSAGE_PROJECTIONS: &[&dyn SessionMessageProjection] =
    &[&IMAGE_OFFLOAD_PROJECTION];

fn event_message(event: &EventEnvelope) -> Option<Value> {
    match event.kind.as_str() {
        "user/message" => Some(event.data.clone()),
        "system/message" | "developer/message" | "assistant/message" | "tool/result" => {
            event.data.get("message").cloned()
        }
        _ => None,
    }
}

/// Validate and atomically apply one candidate at the append boundary.
///
/// `events` is the committed prefix before `event`; this ordering mirrors
/// `SurfaceManager.validateNext` during Session seed admission.
fn replay_surface_event(
    event: &EventEnvelope,
    state: &mut SurfaceState,
    events: &[EventEnvelope],
) -> Result<(), SessionFormatError> {
    validate_developer_header(event, events)?;
    if event.kind == "image/offload" {
        let projection = CURRENT_SESSION_MESSAGE_PROJECTIONS
            .iter()
            .find(|projection| projection.event_type() == event.kind.as_str())
            .ok_or_else(|| {
                error(format!(
                    "session event \"{}\" requires a message projection; load its owning plugin or supply its projection definition",
                    event.kind
                ))
            })?;
        let context = SessionMessageProjectionContext {
            nodes: &state.nodes,
            events,
            base_seq: 0,
            messages: &state.projected_messages,
        };
        let updates = projection.project(event, &context)?;
        state.projected_messages.extend(updates);
        return Ok(());
    }
    let Some(operation) = event
        .validate_at(event.seq)
        .map_err(|event_error| error(event_error.to_string()))?
    else {
        return Ok(());
    };
    match operation {
        SurfaceOp::Append => state.nodes.push(event.seq.get()),
        SurfaceOp::Replace { start_seq, end_seq } => {
            let start_idx = state
                .nodes
                .iter()
                .position(|seq| *seq == start_seq.get())
                .ok_or_else(|| {
                    error(format!(
                        "surface replace: start seq {} not found in surface",
                        start_seq.get()
                    ))
                })?;
            let end_idx = state
                .nodes
                .iter()
                .position(|seq| *seq == end_seq.get())
                .ok_or_else(|| {
                    error(format!(
                        "surface replace: end seq {} not found in surface",
                        end_seq.get()
                    ))
                })?;
            if start_idx > end_idx {
                return Err(error(format!(
                    "surface replace: start seq {} (index {start_idx}) is after end seq {} (index {end_idx})",
                    start_seq.get(),
                    end_seq.get()
                )));
            }
            let shadowed: Vec<u64> = state.nodes[start_idx..=end_idx].to_vec();
            assert_source_event_references(event, &shadowed)?;
            assert_tool_result_rewrite(event, &shadowed, events)?;
            assert_system_head_rewrite(event, state, start_idx, &shadowed, events)?;
            state.nodes.splice(start_idx..=end_idx, [event.seq.get()]);
        }
    }
    Ok(())
}

fn validate_developer_header(
    event: &EventEnvelope,
    events: &[EventEnvelope],
) -> Result<(), SessionFormatError> {
    if event.kind != "developer/message" {
        return Ok(());
    }
    let Some(header_seq) = event.data.get("headerSeq").and_then(safe_count) else {
        return Ok(());
    };
    let header_event = usize::try_from(header_seq)
        .ok()
        .and_then(|idx| events.get(idx));
    if header_seq >= event.seq.get()
        || header_event.is_none_or(|header| header.kind != "request/header")
    {
        return Err(error(
            "developer/message headerSeq must reference an earlier request/header",
        ));
    }
    let Some(content) = event
        .data
        .get("message")
        .and_then(|message| message.get("content"))
        .and_then(Value::as_array)
    else {
        return Ok(());
    };
    for block in content {
        if block.get("type").and_then(Value::as_str) != Some("tool-addition") {
            continue;
        }
        let tool_name = block.get("toolName").and_then(Value::as_str).unwrap_or("");
        let definitions: Vec<&Value> = header_event
            .and_then(|header| header.data.get("header"))
            .and_then(|header| header.get("tools"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|tool| tool.get("name").and_then(Value::as_str) == Some(tool_name))
            .collect();
        if definitions.len() != 1 {
            return Err(error(format!(
                "developer/message tool-addition \"{tool_name}\" must name exactly one tool in headerSeq {header_seq}"
            )));
        }
        let definition = definitions[0];
        if definition
            .get("description")
            .and_then(Value::as_str)
            .is_none()
            || !definition.get("parameters").is_some_and(is_record)
        {
            return Err(error(format!(
                "developer/message tool-addition \"{tool_name}\" requires a complete tool definition in headerSeq {header_seq}"
            )));
        }
        if definition
            .as_object()
            .is_some_and(|definition| definition.contains_key("deferLoading"))
            && definition.get("deferLoading") != Some(&Value::Bool(true))
        {
            return Err(error(
                "developer/message referenced tool deferLoading must be true when present",
            ));
        }
    }
    Ok(())
}

fn assert_source_event_references(
    event: &EventEnvelope,
    shadowed: &[u64],
) -> Result<(), SessionFormatError> {
    let mut sources = HashSet::new();
    if let Some(raw) = &event.source_event_seqs {
        let Some(list) = raw.as_array() else {
            return Err(error(format!(
                "sourceEventSeqs on event at seq {} must be an array when present",
                event.seq.get()
            )));
        };
        for source in list {
            if let Some(seq) = source.as_u64() {
                sources.insert(seq);
            }
        }
    }
    let missing: Vec<String> = shadowed
        .iter()
        .filter(|seq| !sources.contains(*seq))
        .map(u64::to_string)
        .collect();
    if !missing.is_empty() {
        return Err(error(format!(
            "surface replace: sourceEventSeqs must include every shadowed surface node; missing {}",
            missing.join(", ")
        )));
    }
    Ok(())
}

fn without_message_content(data: &Value) -> Value {
    let mut data = data.clone();
    if let Some(record) = data.as_object_mut()
        && let Some(message) = record.get_mut("message").and_then(Value::as_object_mut)
    {
        message.insert("content".into(), Value::Null);
    }
    data
}

fn assert_tool_result_rewrite(
    event: &EventEnvelope,
    shadowed: &[u64],
    events: &[EventEnvelope],
) -> Result<(), SessionFormatError> {
    if event.kind != "tool/result" {
        return Ok(());
    }
    if shadowed.len() != 1 {
        return Err(error(
            "tool/result surface replacement must rewrite exactly one current node",
        ));
    }
    for original_seq in shadowed {
        let original = usize::try_from(*original_seq)
            .ok()
            .and_then(|idx| events.get(idx));
        if original.is_none_or(|original| original.kind != "tool/result") {
            return Err(error(
                "tool/result surface replacement must target a current tool/result",
            ));
        }
        if let Some(original) = original
            && without_message_content(&original.data) != without_message_content(&event.data)
        {
            return Err(error(
                "tool/result surface replacement may change only content",
            ));
        }
    }
    Ok(())
}

fn assert_system_head_rewrite(
    event: &EventEnvelope,
    state: &SurfaceState,
    start_idx: usize,
    shadowed: &[u64],
    events: &[EventEnvelope],
) -> Result<(), SessionFormatError> {
    if start_idx != 0 {
        return Ok(());
    }
    let Some(head_seq) = state.nodes.first() else {
        return Ok(());
    };
    let head = usize::try_from(*head_seq)
        .ok()
        .and_then(|idx| events.get(idx));
    if head.is_none_or(|head| head.kind != "system/message") {
        return Ok(());
    }
    if event.kind != "system/message" || shadowed.len() != 1 {
        return Err(error(
            "surface replace: node 0 holds the system prompt and may be rewritten only by a system/message over exactly that node",
        ));
    }
    Ok(())
}

/// Immutable application of selected image occurrences from one `image/offload` decision.
pub fn offload_message_images(
    message: &Value,
    indexes: &[u64],
) -> Result<Value, SessionFormatError> {
    let mut image_index = 0_u64;
    let mut selected = 0_usize;
    let mut content = message
        .get("content")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for block in &mut content {
        if block.get("type").and_then(Value::as_str) != Some("image") {
            continue;
        }
        if selected < indexes.len() && image_index == indexes[selected] {
            if block.get("offloaded") == Some(&Value::Bool(true)) {
                return Err(error(format!(
                    "image/offload: image index {image_index} is already offloaded"
                )));
            }
            if let Some(object) = block.as_object_mut() {
                object.insert("offloaded".into(), json!(true));
            }
            selected += 1;
        }
        image_index += 1;
    }
    if selected != indexes.len() {
        return Err(error(format!(
            "image/offload: image index {} does not exist",
            indexes[selected]
        )));
    }
    let mut projected = message.clone();
    if let Some(object) = projected.as_object_mut() {
        object.insert("content".into(), Value::Array(content));
    }
    Ok(projected)
}

/// Pure installed interpretation for durable `image/offload` events.
pub fn project_image_offload(
    event: &EventEnvelope,
    context: &SessionMessageProjectionContext<'_>,
) -> Result<HashMap<u64, Value>, SessionFormatError> {
    let data = event.data.as_object();
    let valid_shape = data.is_some_and(|data| {
        data.len() == 1
            && data
                .get("targets")
                .and_then(Value::as_array)
                .is_some_and(|targets| !targets.is_empty())
    });
    if !valid_shape {
        return Err(error(
            "image/offload: data must contain a nonempty targets array",
        ));
    }
    let targets = data
        .and_then(|data| data.get("targets"))
        .and_then(Value::as_array)
        .expect("validated targets");
    let nodes: HashSet<u64> = context.nodes.iter().copied().collect();
    let mut messages = HashMap::new();
    for target in targets {
        let valid_target = target.as_object().is_some_and(|target| {
            target.len() == 2
                && target.get("seq").and_then(safe_count).is_some()
                && target
                    .get("imageIndexes")
                    .and_then(Value::as_array)
                    .is_some_and(|indexes| !indexes.is_empty())
        });
        if !valid_target {
            return Err(error(
                "image/offload: each target must contain a seq and nonempty imageIndexes",
            ));
        }
        let object = target.as_object().expect("validated target");
        let seq = object
            .get("seq")
            .and_then(safe_count)
            .expect("validated seq");
        if messages.contains_key(&seq) {
            return Err(error(format!("image/offload: duplicate target seq {seq}")));
        }
        if !nodes.contains(&seq) {
            return Err(error(format!(
                "image/offload: target seq {seq} is not a current surface node"
            )));
        }
        let source = seq
            .checked_sub(context.base_seq)
            .and_then(|relative| usize::try_from(relative).ok())
            .and_then(|idx| context.events.get(idx));
        if !matches!(
            source.map(|source| source.kind.as_str()),
            Some("user/message" | "tool/result")
        ) {
            return Err(error(format!(
                "image/offload: target seq {seq} must be user/message or tool/result"
            )));
        }
        let raw_indexes = object
            .get("imageIndexes")
            .and_then(Value::as_array)
            .expect("validated indexes");
        let mut indexes = Vec::with_capacity(raw_indexes.len());
        let mut previous = None;
        for raw in raw_indexes {
            let index = raw.as_u64().filter(|index| *index <= MAX_SAFE_INTEGER);
            if index.is_none() || previous.is_some_and(|previous| index <= Some(previous)) {
                return Err(error(
                    "image/offload: imageIndexes must be strictly increasing non-negative safe integers",
                ));
            }
            let index = index.expect("validated index");
            previous = Some(index);
            indexes.push(index);
        }
        let source = source.expect("validated source");
        let message = context
            .messages
            .get(&seq)
            .cloned()
            .or_else(|| event_message(source))
            .ok_or_else(|| error(format!("image/offload: target seq {seq} lacks a message")))?;
        messages.insert(seq, offload_message_images(&message, &indexes)?);
    }
    Ok(messages)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u030c::format::SessionFormatArtifact;
    use dsh_prelude::serde_json::json;

    fn current_header() -> Value {
        json!({
            "version": 4,
            "id": "session-current",
            "createdAt": 1,
            "isSeeded": false,
            "delegationDepth": 0,
        })
    }

    #[test]
    fn validates_an_empty_unseeded_current_artifact() {
        let artifact = SessionFormatArtifact {
            header: current_header(),
            inherited_event_count: 0,
            events: vec![],
        };
        validate_installed_current_session_artifact(&artifact).unwrap();
    }

    #[test]
    fn rejects_foreign_current_version_with_installed_error() {
        let mut header = current_header();
        header["version"] = json!(3);
        assert_eq!(
            validate_installed_current_session_header(&header)
                .unwrap_err()
                .to_string(),
            "installed Session format is v4, got v3"
        );
    }

    #[test]
    fn offload_projection_marks_selected_images_without_changing_identity() {
        let message = json!({
            "id": "m1",
            "role": "user",
            "source": {"kind":"user"},
            "content": [
                {"type":"image","data":"a"},
                {"type":"text","text":"keep"},
                {"type":"image","data":"b"}
            ]
        });
        let projected = offload_message_images(&message, &[1]).unwrap();
        assert_eq!(projected["id"], json!("m1"));
        assert_eq!(projected["content"][2]["offloaded"], json!(true));
        assert!(projected["content"][0].get("offloaded").is_none());
        assert!(offload_message_images(&projected, &[1]).is_err());
    }
}
