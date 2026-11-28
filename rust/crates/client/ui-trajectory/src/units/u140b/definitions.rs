//! Trajectory-owned conversation node definitions.
//!
//! This is the native state-machine half of
//! `trajectory-compaction-definition.ts`,
//! `trajectory-request-header-definition.ts`, and
//! `trajectory-definition-common.ts`. The assembler registry itself is owned
//! by the ui-conversation lane; these functions and traits keep the exact
//! match/start/update/build semantics behind a narrow boundary it can call.

use std::collections::HashMap;

use dsh_prelude::serde_json::Value as JsonValue;

use super::contract::{
    CompactionRequestView, ConversationLocationValue, ConversationPromptSnapshot,
    PositionedSystemPromptNode, RequestPromptChange, RequestPromptChangeKind,
    RequestPromptInspection, RequestStatus, TrajectoryContribution, TrajectoryConversationViewNode,
    TrajectoryRequestHeaderState, unresolved_location,
};

/// Surface operation carried by a durable surface event.
#[derive(Clone, PartialEq, Debug)]
pub enum SurfaceOp {
    Append,
    Replace {
        start_seq: u64,
        end_seq: u64,
    },
    /// A forward-compatible operation preserved as JSON.
    Other(JsonValue),
}

impl SurfaceOp {
    pub fn is_append(&self) -> bool {
        self == &SurfaceOp::Append
    }
}

/// Durable or transient event admitted by a conversation definition. Fields
/// not interpreted by Trajectory remain in `data` without loss.
#[derive(Clone, PartialEq, Debug)]
pub struct TrajectoryEvent {
    pub event_type: String,
    pub seq: u64,
    /// Unix epoch milliseconds.
    pub time: f64,
    pub data: JsonValue,
    pub surface_op: Option<SurfaceOp>,
}

impl TrajectoryEvent {
    pub fn new(event_type: impl Into<String>, seq: u64, time: f64, data: JsonValue) -> Self {
        Self {
            event_type: event_type.into(),
            seq,
            time,
            data,
            surface_op: None,
        }
    }
}

/// Lifecycle role assigned by a definition match.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ConversationMatchRole {
    Start,
    Update,
}

/// One event accepted by a definition, with its engine-resolved location.
#[derive(Clone, PartialEq, Debug)]
pub struct ConversationMatch {
    pub event: TrajectoryEvent,
    pub role: ConversationMatchRole,
    pub location: ConversationLocationValue,
}

/// Identity and start context supplied by the conversation assembler.
pub struct ConversationNodeContext<'a> {
    pub key: String,
    pub kind: String,
    pub id: String,
    pub start: Option<&'a ConversationMatch>,
}

/// Wrap a contribution exactly as `trajectoryNode` does in TypeScript.
pub fn trajectory_node(
    context: &ConversationNodeContext<'_>,
    anchor_seq: u64,
    data: TrajectoryContribution,
) -> TrajectoryConversationViewNode {
    TrajectoryConversationViewNode {
        key: context.key.clone(),
        kind: context.kind.clone(),
        id: context.id.clone(),
        target: "trajectory".to_string(),
        anchor_seq,
        location: context
            .start
            .map(|start| start.location.clone())
            .unwrap_or_else(unresolved_location),
        data,
    }
}

fn string_field<'a>(value: &'a JsonValue, key: &str) -> Option<&'a str> {
    value.get(key).and_then(JsonValue::as_str)
}

fn numeric_field(value: &JsonValue, key: &str) -> Option<u64> {
    value.get(key).and_then(JsonValue::as_u64)
}

fn json_array(value: Option<&JsonValue>) -> Option<Vec<JsonValue>> {
    value.and_then(JsonValue::as_array).cloned()
}

/// Compaction id carried by a `compact-checkpoint` user message.
pub fn checkpoint_id(event: &TrajectoryEvent) -> Option<String> {
    if event.event_type != "user/message" {
        return None;
    }
    let source = event.data.get("source")?;
    if source.get("kind").and_then(JsonValue::as_str) != Some("compact-checkpoint") {
        return None;
    }
    source
        .get("compactionId")
        .and_then(JsonValue::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
}

/// Compaction id carried by one lifecycle event.
pub fn event_compaction_id(event: &TrajectoryEvent) -> Option<String> {
    if !matches!(
        event.event_type.as_str(),
        "compaction/start" | "compaction/summary" | "compaction/end"
    ) {
        return None;
    }
    string_field(&event.data, "compactionId")
        .filter(|id| !id.is_empty())
        .map(str::to_string)
}

/// Match result for the Trajectory compaction definition.
pub fn trajectory_compaction_match(
    event: &TrajectoryEvent,
) -> Option<(String, ConversationMatchRole)> {
    if let Some(id) = event_compaction_id(event) {
        return Some((
            id,
            if event.event_type == "compaction/start" {
                ConversationMatchRole::Start
            } else {
                ConversationMatchRole::Update
            },
        ));
    }
    checkpoint_id(event).map(|id| (id, ConversationMatchRole::Update))
}

/// State of one assembled compaction request.
#[derive(Clone, PartialEq, Debug)]
pub struct CompactionState {
    pub start: ConversationMatch,
    pub summary: Option<ConversationMatch>,
    pub end: Option<ConversationMatch>,
    pub checkpoint: Option<ConversationMatch>,
}

/// Initialize compaction state; wrong start events are loud misconfiguration.
pub fn trajectory_compaction_start(match_: ConversationMatch) -> Result<CompactionState, String> {
    if match_.event.event_type != "compaction/start" {
        return Err("trajectory-compaction start requires compaction/start".to_string());
    }
    Ok(CompactionState {
        start: match_,
        summary: None,
        end: None,
        checkpoint: None,
    })
}

/// Apply one matched compaction lifecycle/checkpoint event.
pub fn trajectory_compaction_update(
    state: &CompactionState,
    match_: ConversationMatch,
) -> CompactionState {
    match match_.event.event_type.as_str() {
        "compaction/summary" => CompactionState {
            summary: Some(match_),
            ..state.clone()
        },
        "compaction/end" => CompactionState {
            end: Some(match_),
            ..state.clone()
        },
        _ if checkpoint_id(&match_.event).is_some() => CompactionState {
            checkpoint: Some(match_),
            ..state.clone()
        },
        _ => state.clone(),
    }
}

/// Assemble the compaction request view exactly in lifecycle-event order.
pub fn compaction_request_from_state(state: &CompactionState) -> Option<CompactionRequestView> {
    let start = &state.start.event;
    if start.event_type != "compaction/start" {
        return None;
    }
    let summary = state.summary.as_ref().map(|match_| &match_.event);
    let end = state.end.as_ref().map(|match_| &match_.event);
    let checkpoint = state.checkpoint.as_ref().map(|match_| &match_.event);
    let end_is_end = end.is_some_and(|event| event.event_type == "compaction/end");
    let error = end
        .filter(|event| event.event_type == "compaction/end")
        .and_then(|event| event.data.get("error"))
        .filter(|value| !value.is_null())
        .map(|value| {
            value
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| value.to_string())
        });
    let summary_is_summary = summary.is_some_and(|event| event.event_type == "compaction/summary");
    let summary_data = if summary_is_summary {
        summary.map(|event| &event.data)
    } else {
        None
    };
    let provider = summary_data.and_then(|data| string_field(data, "provider"));
    let model = summary_data.and_then(|data| string_field(data, "model"));
    let provider_metadata = summary_data.map(|data| {
        dsh_prelude::serde_json::json!({
            "provider": data.get("provider").cloned().unwrap_or(JsonValue::Null),
            "model": data.get("model").cloned().unwrap_or(JsonValue::Null),
        })
    });
    let request_config = summary_data.map(|data| {
        let mut config = dsh_prelude::serde_json::Map::new();
        config.insert(
            "provider".to_string(),
            data.get("provider").cloned().unwrap_or(JsonValue::Null),
        );
        config.insert(
            "model".to_string(),
            data.get("model").cloned().unwrap_or(JsonValue::Null),
        );
        config.insert(
            "purpose".to_string(),
            JsonValue::String("compaction".to_string()),
        );
        if let Some(max_tokens) = data.get("maxTokens") {
            config.insert("maxTokens".to_string(), max_tokens.clone());
        }
        JsonValue::Object(config)
    });
    let _ = (provider, model);
    Some(CompactionRequestView {
        start_seq: start.seq,
        turn: numeric_field(&start.data, "turn").map(|turn| turn as u32),
        step: 0,
        started_at: start.time,
        completed_at: if end_is_end {
            end.map(|event| event.time)
        } else {
            None
        },
        status: if !end_is_end {
            RequestStatus::Running
        } else if error.is_some() {
            RequestStatus::Error
        } else {
            RequestStatus::Complete
        },
        error,
        result_seq: if summary_is_summary {
            summary.map(|event| event.seq)
        } else {
            None
        },
        summary: summary_data.and_then(|data| json_array(data.get("summary"))),
        raw_output: summary_data.and_then(|data| json_array(data.get("rawOutput"))),
        provider_metadata,
        request_config,
        usage: summary_data.and_then(|data| data.get("usage").cloned()),
        replacement_seq: checkpoint
            .filter(|event| event.event_type == "user/message")
            .map(|event| event.seq),
    })
}

/// Build the compaction contribution node.
pub fn trajectory_compaction_build_view_node(
    context: &ConversationNodeContext<'_>,
    state: Option<&CompactionState>,
) -> Option<TrajectoryConversationViewNode> {
    let request = state.and_then(compaction_request_from_state)?;
    Some(trajectory_node(
        context,
        request.start_seq,
        TrajectoryContribution::Compaction { request },
    ))
}

/// State of the session-end boundary definition.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct SessionEndState {
    pub seq: u64,
    pub time: f64,
}

pub fn trajectory_session_end_match(event: &TrajectoryEvent) -> Option<String> {
    (event.event_type == "session/end-seed").then(|| event.seq.to_string())
}

pub fn trajectory_session_end_start(match_: &ConversationMatch) -> SessionEndState {
    SessionEndState {
        seq: match_.event.seq,
        time: match_.event.time,
    }
}

pub fn trajectory_session_end_build_view_node(
    context: &ConversationNodeContext<'_>,
    state: Option<SessionEndState>,
) -> Option<TrajectoryConversationViewNode> {
    let state = state?;
    Some(trajectory_node(
        context,
        state.seq,
        TrajectoryContribution::SessionEnd {
            seq: state.seq,
            time: state.time,
        },
    ))
}

/// One positioned system node in the ui-conversation surface interpretation.
#[derive(Clone, PartialEq, Debug)]
pub struct PositionedSystem {
    pub position: u64,
    pub node: PositionedSystemPromptNode,
}

/// Immutable system-only interpretation of the loaded Session surface.
#[derive(Clone, PartialEq, Debug)]
pub struct SystemPromptState {
    pub first_seq: u64,
    pub uncertain: bool,
    pub nodes: Vec<PositionedSystem>,
    /// Replacement event seq -> inherited surface position.
    pub replacements: HashMap<u64, u64>,
    pub effective: Option<PositionedSystemPromptNode>,
    pub introduced: Option<PositionedSystemPromptNode>,
}

/// System surface plus the latest request facts changed by append/compaction.
#[derive(Clone, PartialEq, Debug)]
pub struct TrajectorySystemMessageState {
    pub surface: SystemPromptState,
    pub header: Option<TrajectoryRequestHeaderState>,
}

/// Previous-state read seam supplied by the assembler.
pub trait TrajectoryDefinitionReader {
    fn previous_system_message(&self) -> Option<&TrajectorySystemMessageState>;
    fn previous_request_header(&self) -> Option<&TrajectoryRequestHeaderState>;
}

/// Pure surface interpretation supplied by ui-conversation.
pub type SystemPromptInspector<'a> =
    dyn Fn(Option<&SystemPromptState>, &TrajectoryEvent) -> SystemPromptState + Send + Sync + 'a;

/// Pure request-header interpretation supplied by ui-conversation.
pub type RequestPromptInspector<'a> = dyn Fn(
        Option<&ConversationPromptSnapshot>,
        &TrajectoryEvent,
        Option<&PositionedSystemPromptNode>,
    ) -> RequestPromptInspection
    + Send
    + Sync
    + 'a;

/// Whether a system message or non-append surface replacement starts the
/// Trajectory system-message context.
pub fn trajectory_system_message_match(event: &TrajectoryEvent) -> Option<String> {
    (event.event_type == "system/message"
        || event.surface_op.as_ref().is_some_and(|op| !op.is_append()))
    .then(|| event.seq.to_string())
}

fn clone_prompt_with_system(
    prompt: &ConversationPromptSnapshot,
    system: String,
) -> ConversationPromptSnapshot {
    ConversationPromptSnapshot {
        config: prompt.config.clone(),
        system,
        tools: prompt.tools.clone(),
    }
}

/// Start the system-message state machine, including historical prompt-header
/// reconstruction at in-history updates and uncertain window boundaries.
pub fn trajectory_system_message_start(
    inspect: &SystemPromptInspector<'_>,
    match_: &ConversationMatch,
    reader: &dyn TrajectoryDefinitionReader,
) -> Result<TrajectorySystemMessageState, String> {
    if match_.event.event_type == "assistant/live-chunk" {
        return Err("system-message requires a durable event".to_string());
    }
    let prior = reader.previous_system_message();
    let state = inspect(prior.map(|state| &state.surface), &match_.event);
    if state.uncertain {
        let Some(header) = reader.previous_request_header() else {
            return Ok(TrajectorySystemMessageState {
                surface: state,
                header: None,
            });
        };
        return Ok(TrajectorySystemMessageState {
            surface: state,
            header: Some(TrajectoryRequestHeaderState {
                seq: match_.event.seq,
                time: match_.event.time,
                location: match_.location.clone(),
                prompt: clone_prompt_with_system(&header.prompt, String::new()),
                change: None,
            }),
        });
    }

    let node = state.effective.clone();
    let same_text = node.is_some()
        && prior
            .and_then(|state| state.surface.effective.as_ref())
            .is_some_and(|previous| node.as_ref().is_some_and(|node| node.text == previous.text));
    let initial_introduced = state
        .introduced
        .as_ref()
        .is_some_and(|introduced| !introduced.update);
    if node.is_none() || same_text || initial_introduced {
        return Ok(TrajectorySystemMessageState {
            surface: state,
            header: prior.and_then(|state| state.header.clone()),
        });
    }

    let header = reader.previous_request_header();
    let system_header = prior.and_then(|state| state.header.as_ref());
    let use_system = system_header
        .is_some_and(|system_header| header.is_none_or(|header| system_header.seq > header.seq));
    let previous = if use_system { system_header } else { header };
    let Some(previous) = previous else {
        return Ok(TrajectorySystemMessageState {
            surface: state,
            header: None,
        });
    };
    let Some(node) = node.clone() else {
        return Ok(TrajectorySystemMessageState {
            surface: state,
            header: None,
        });
    };
    Ok(TrajectorySystemMessageState {
        surface: state,
        header: Some(TrajectoryRequestHeaderState {
            seq: node.seq,
            time: node.time,
            prompt: clone_prompt_with_system(&previous.prompt, node.text.clone()),
            change: Some(RequestPromptChange {
                seq: node.seq,
                time: node.time,
                kind: RequestPromptChangeKind::System,
                previous: Some(previous.prompt.clone()),
            }),
            location: match_.location.clone(),
        }),
    })
}

/// System-message state never changes on unrelated replacement updates.
pub fn trajectory_system_message_update(
    state: Option<&TrajectorySystemMessageState>,
) -> Option<TrajectorySystemMessageState> {
    state.cloned()
}

/// Build either the reconstructed request header or the append-position system
/// prompt contribution.
pub fn trajectory_system_message_build_view_node(
    context: &ConversationNodeContext<'_>,
    state: Option<&TrajectorySystemMessageState>,
) -> Option<TrajectoryConversationViewNode> {
    let state = state?;
    if let Some(header) = &state.header {
        if context
            .start
            .is_some_and(|start| start.event.seq == header.seq)
        {
            return Some(trajectory_node(
                context,
                header.seq,
                TrajectoryContribution::RequestHeader {
                    header: header.clone(),
                },
            ));
        }
    }
    let prompt = state.surface.introduced.as_ref()?;
    if prompt.text.is_empty()
        || context.start.is_none_or(|start| {
            start.event.event_type != "system/message"
                || start.event.surface_op.as_ref() != Some(&SurfaceOp::Append)
        })
    {
        return None;
    }
    Some(trajectory_node(
        context,
        prompt.seq,
        TrajectoryContribution::SystemPrompt {
            prompt: prompt.clone(),
        },
    ))
}

/// Match a durable request header.
pub fn trajectory_request_header_match(event: &TrajectoryEvent) -> Option<String> {
    (event.event_type == "request/header").then(|| event.seq.to_string())
}

/// Start the request-header fact state machine.
pub fn trajectory_request_header_start(
    inspect: &RequestPromptInspector<'_>,
    match_: &ConversationMatch,
    reader: &dyn TrajectoryDefinitionReader,
) -> Result<TrajectoryRequestHeaderState, String> {
    if match_.event.event_type != "request/header" {
        return Err("trajectory-request-header start requires request/header".to_string());
    }
    let header = reader.previous_request_header();
    let state = reader.previous_system_message();
    let system_header = state.and_then(|state| state.header.as_ref());
    let use_system = system_header
        .is_some_and(|system_header| header.is_none_or(|header| system_header.seq > header.seq));
    let previous = if use_system {
        system_header.map(|header| &header.prompt)
    } else {
        header.map(|header| &header.prompt)
    };
    let system = state.and_then(|state| state.surface.effective.as_ref());
    let inspection = inspect(previous, &match_.event, system);
    let inherited_change = if use_system {
        system_header.and_then(|header| header.change.clone())
    } else {
        None
    };
    Ok(TrajectoryRequestHeaderState {
        seq: match_.event.seq,
        time: match_.event.time,
        prompt: inspection.prompt,
        location: match_.location.clone(),
        change: inspection.change.or(inherited_change),
    })
}

/// Request-header state never changes after its start event.
pub fn trajectory_request_header_update(
    state: Option<&TrajectoryRequestHeaderState>,
) -> Option<TrajectoryRequestHeaderState> {
    state.cloned()
}

/// Build the request-header contribution.
pub fn trajectory_request_header_build_view_node(
    context: &ConversationNodeContext<'_>,
    state: Option<&TrajectoryRequestHeaderState>,
) -> Option<TrajectoryConversationViewNode> {
    let header = state?;
    Some(trajectory_node(
        context,
        header.seq,
        TrajectoryContribution::RequestHeader {
            header: header.clone(),
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn event(kind: &str, seq: u64, data: JsonValue) -> TrajectoryEvent {
        TrajectoryEvent::new(kind, seq, seq as f64, data)
    }

    fn matched(event: TrajectoryEvent) -> ConversationMatch {
        ConversationMatch {
            event,
            role: ConversationMatchRole::Start,
            location: json!({ "kind": "unresolved" }),
        }
    }

    #[test]
    fn compaction_ids_follow_the_exact_event_rules() {
        assert_eq!(
            event_compaction_id(&event("compaction/start", 1, json!({"compactionId":"c"}))),
            Some("c".into())
        );
        assert_eq!(
            event_compaction_id(&event("user/message", 1, json!({}))),
            None
        );
        let checkpoint = event(
            "user/message",
            9,
            json!({"source":{"kind":"compact-checkpoint","compactionId":"c"}}),
        );
        assert_eq!(checkpoint_id(&checkpoint), Some("c".into()));
    }

    #[test]
    fn compaction_state_projects_running_and_completed_requests() {
        let start = matched(event(
            "compaction/start",
            1,
            json!({"compactionId":"c","turn":2}),
        ));
        let mut state = trajectory_compaction_start(start).unwrap();
        let running = compaction_request_from_state(&state).unwrap();
        assert_eq!(running.status, RequestStatus::Running);
        assert_eq!(running.turn, Some(2));
        state = trajectory_compaction_update(
            &state,
            matched(event(
                "compaction/summary",
                2,
                json!({"compactionId":"c","summary":[{"type":"text","text":"s"}],"provider":"p","model":"m"}),
            )),
        );
        state = trajectory_compaction_update(
            &state,
            matched(event("compaction/end", 3, json!({"compactionId":"c"}))),
        );
        let complete = compaction_request_from_state(&state).unwrap();
        assert_eq!(complete.status, RequestStatus::Complete);
        assert_eq!(complete.completed_at, Some(3.0));
        assert_eq!(complete.result_seq, Some(2));
    }
}
