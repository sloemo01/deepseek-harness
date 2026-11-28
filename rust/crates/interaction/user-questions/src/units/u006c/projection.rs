//! Fold of `ask_user_question` tool events into the answerable question set.
//!
//! This is a behavioral port of `projection.ts`. It intentionally consumes the
//! shared v4 [`EventEnvelope`] with JSON payloads: Session events are a durable
//! boundary, so all owner-specific fields are validated here rather than trusted
//! from TypeScript types.

use dsh_core::events::EventEnvelope;
use dsh_core::ids::{SessionLogOffset, ToolCallId};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use thiserror::Error;

use crate::units::u006c::types::{
    AskUserQuestionAnswerItem, AskUserQuestionItem, AskUserQuestionOption, PendingUserQuestion,
    SettledUserQuestion, UserQuestionProjectionView, UserQuestionState,
};

/// Tool whose calls this projection tracks.
pub const ASK_USER_QUESTION_TOOL: &str = "ask_user_question";

/// Model-facing parameter only the timed `ask_user_question` schema declares.
pub const TIMED_WAIT_PARAMETER: &str = "timeout";

/// Recovery error code meaning the process ended before the tool outcome was known.
/// The constant is owned by the Session repair unit; it is duplicated here as a
/// protocol constant to avoid making the pure fold depend on that repair implementation.
pub const TOOL_OUTCOME_UNKNOWN: &str = "TOOL_OUTCOME_UNKNOWN";

/// The pure fold state: whether the request header in effect declares the timed schema,
/// and the question view that schema's calls build.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserQuestionFold {
    /// Whether the current request header exposes the timed tool schema.
    pub timed: bool,
    /// Open/continued and settled questions.
    pub questions: UserQuestionProjectionView,
}

/// Host projection state; `questions` is the wire value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserQuestionProjectionState {
    /// Number of events inherited from a parent Session; those events are never refolded.
    pub inherited_event_count: SessionLogOffset,
    /// Whether the current header exposes the timed tool schema.
    pub timed: bool,
    /// Open/continued and settled questions.
    pub questions: UserQuestionProjectionView,
}

impl UserQuestionProjectionState {
    /// Initial projection state for a Session or fork boundary.
    pub fn init(inherited_event_count: SessionLogOffset) -> Self {
        Self {
            inherited_event_count,
            timed: false,
            questions: UserQuestionProjectionView::default(),
        }
    }
}

/// Validation failure for a checkpointed or wire projection value.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("{0}")]
pub struct ProjectionValidationError(pub String);

fn validation_error(message: impl Into<String>) -> ProjectionValidationError {
    ProjectionValidationError(message.into())
}

fn json_string(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str)
}

fn optional_string(
    object: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Option<String>, ()> {
    match object.get(key) {
        None => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(()),
    }
}

fn optional_bool(object: &serde_json::Map<String, Value>, key: &str) -> Result<Option<bool>, ()> {
    match object.get(key) {
        None => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(()),
    }
}

fn only_keys(
    object: &serde_json::Map<String, Value>,
    allowed: &[&str],
) -> Result<(), ProjectionValidationError> {
    if object.keys().all(|key| allowed.contains(&key.as_str())) {
        Ok(())
    } else {
        Err(validation_error(
            "unexpected key in user-questions projection value",
        ))
    }
}

fn parse_tool_option(value: &Value) -> Option<AskUserQuestionOption> {
    let object = value.as_object()?;
    let label = json_string(object.get("label"))?.to_owned();
    let description = optional_string(object, "description").ok()?;
    Some(AskUserQuestionOption { label, description })
}

/// Whether one logged tool schema is the timed `ask_user_question` tool's.
pub fn is_timed_ask_user_question_schema(name: &str, parameters: &Value) -> bool {
    name == ASK_USER_QUESTION_TOOL
        && parameters
            .get("properties")
            .and_then(Value::as_object)
            .is_some_and(|properties| properties.contains_key(TIMED_WAIT_PARAMETER))
}

/// Read the question batch out of logged `ask_user_question` arguments.
///
/// Model arguments use the tool vocabulary (`multi_select`) while the service
/// view uses `multiSelect`. Unknown argument keys are loose, exactly like the
/// TypeScript schema; malformed JSON or malformed required fields yield `None`.
pub fn questions_of(arguments_text: &str) -> Option<Vec<AskUserQuestionItem>> {
    let parsed: Value = serde_json::from_str(arguments_text).ok()?;
    let object = parsed.as_object()?;
    let values = object.get("questions")?.as_array()?;
    if values.is_empty() {
        return None;
    }
    let mut questions = Vec::with_capacity(values.len());
    for value in values {
        let object = value.as_object()?;
        let id = json_string(object.get("id"))?.to_owned();
        let question = json_string(object.get("question"))?.to_owned();
        let header = optional_string(object, "header").ok()?;
        let multi_select = optional_bool(object, "multi_select").ok()?;
        let options = match object.get("options") {
            None => None,
            Some(Value::Array(options)) => Some(
                options
                    .iter()
                    .map(parse_tool_option)
                    .collect::<Option<Vec<_>>>()?,
            ),
            Some(_) => return None,
        };
        questions.push(AskUserQuestionItem {
            id,
            question,
            detail: None,
            header,
            options,
            multi_select,
            intent: None,
        });
    }
    Some(questions)
}

fn first_text(content: &Value) -> Option<&str> {
    let block = content
        .as_array()?
        .iter()
        .find(|block| block.get("type").and_then(Value::as_str) == Some("text"))?;
    block.get("text").and_then(Value::as_str)
}

fn json_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::String(value) => !value.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

fn is_pending_result(content: &Value) -> bool {
    let Some(text) = first_text(content) else {
        return false;
    };
    let Ok(parsed) = serde_json::from_str::<Value>(text) else {
        return false;
    };
    parsed.get("pending").and_then(Value::as_bool) == Some(true)
}

fn parse_strict_answer(value: &Value) -> Option<AskUserQuestionAnswerItem> {
    let object = value.as_object()?;
    if !object
        .keys()
        .all(|key| matches!(key.as_str(), "id" | "selected" | "custom"))
    {
        return None;
    }
    let id = json_string(object.get("id"))?.to_owned();
    let selected = object
        .get("selected")?
        .as_array()?
        .iter()
        .map(|value| value.as_str().map(str::to_owned))
        .collect::<Option<Vec<_>>>()?;
    let custom = optional_string(object, "custom").ok()?;
    Some(AskUserQuestionAnswerItem {
        id,
        selected,
        custom,
    })
}

/// Read the answer batch out of one recorded text: a tool result or a late reply.
fn answer_batch_of(content: &Value) -> Option<Vec<AskUserQuestionAnswerItem>> {
    let text = first_text(content)?;
    let parsed: Value = serde_json::from_str(text).ok()?;
    let object = parsed.as_object()?;
    let answers = object.get("answers")?.as_array()?;
    answers.iter().map(parse_strict_answer).collect()
}

/// Close one answerable question and keep the answers it settled with.
fn settle_question(
    view: &UserQuestionProjectionView,
    call_id: &str,
    answers: Vec<AskUserQuestionAnswerItem>,
) -> Option<UserQuestionProjectionView> {
    let question = view
        .active
        .iter()
        .find(|question| question.call_id.as_str() == call_id)?;
    Some(UserQuestionProjectionView {
        active: view
            .active
            .iter()
            .filter(|item| item.call_id.as_str() != call_id)
            .cloned()
            .collect(),
        settled: {
            let mut settled = view.settled.clone();
            settled.push(SettledUserQuestion {
                call_id: question.call_id.clone(),
                answers,
            });
            settled
        },
    })
}

fn replace_active(
    view: &UserQuestionProjectionView,
    call_id: ToolCallId,
    questions: Vec<AskUserQuestionItem>,
    state: UserQuestionState,
) -> UserQuestionProjectionView {
    let mut active: Vec<_> = view
        .active
        .iter()
        .filter(|question| question.call_id != call_id)
        .cloned()
        .collect();
    active.push(PendingUserQuestion {
        call_id,
        questions,
        state,
    });
    UserQuestionProjectionView {
        active,
        settled: view.settled.clone(),
    }
}

fn continued_active(
    view: &UserQuestionProjectionView,
    call_id: &str,
) -> UserQuestionProjectionView {
    UserQuestionProjectionView {
        active: view
            .active
            .iter()
            .map(|question| {
                if question.call_id.as_str() == call_id {
                    PendingUserQuestion {
                        state: UserQuestionState::Continued,
                        ..question.clone()
                    }
                } else {
                    question.clone()
                }
            })
            .collect(),
        settled: view.settled.clone(),
    }
}

/// Apply one Session event to this Session's question fold.
///
/// Calls made under the blocking legacy schema never enter the fold. A tracked
/// question becomes `continued` only through a pending result, a pending PTC
/// dispatch, or `TOOL_OUTCOME_UNKNOWN`; failure results remove it, valid answer
/// batches settle it, and a late reply settles only once admitted as a user message.
pub fn apply_user_question_event(
    fold: &UserQuestionFold,
    event: &EventEnvelope,
) -> UserQuestionFold {
    let view = &fold.questions;
    match event.kind.as_str() {
        "request/header" => {
            let tools = event
                .data
                .get("header")
                .and_then(Value::as_object)
                .and_then(|header| header.get("tools"));
            let timed = tools.and_then(Value::as_array).is_some_and(|tools| {
                tools.iter().any(|tool| {
                    tool.as_object().is_some_and(|tool| {
                        json_string(tool.get("name")).is_some_and(|name| {
                            tool.get("parameters")
                                .and_then(Value::as_object)
                                .is_some_and(|_| {
                                    is_timed_ask_user_question_schema(
                                        name,
                                        tool.get("parameters").unwrap_or(&Value::Null),
                                    )
                                })
                        })
                    })
                })
            });
            if timed == fold.timed {
                fold.clone()
            } else {
                UserQuestionFold {
                    timed,
                    questions: fold.questions.clone(),
                }
            }
        }
        "tool/call" => {
            let data = event.data.as_object();
            let Some(data) = data else {
                return fold.clone();
            };
            if !fold.timed || json_string(data.get("name")) != Some(ASK_USER_QUESTION_TOOL) {
                return fold.clone();
            }
            let Some(arguments) = json_string(data.get("arguments")) else {
                return fold.clone();
            };
            let Some(questions) = questions_of(arguments) else {
                return fold.clone();
            };
            let Some(call_id) = json_string(data.get("callId")) else {
                return fold.clone();
            };
            UserQuestionFold {
                timed: fold.timed,
                questions: replace_active(
                    view,
                    ToolCallId::from(call_id),
                    questions,
                    UserQuestionState::Open,
                ),
            }
        }
        "tool/result" => {
            let Some(data) = event.data.as_object() else {
                return fold.clone();
            };
            let Some(message) = data.get("message").and_then(Value::as_object) else {
                return fold.clone();
            };
            let Some(call_id) = json_string(message.get("toolCallId")) else {
                return fold.clone();
            };
            if !view
                .active
                .iter()
                .any(|question| question.call_id.as_str() == call_id)
            {
                return fold.clone();
            }
            let content = message.get("content").cloned().unwrap_or(Value::Null);
            let recovery_unknown = data
                .get("error")
                .and_then(Value::as_object)
                .and_then(|error| json_string(error.get("code")))
                == Some(TOOL_OUTCOME_UNKNOWN);
            if is_pending_result(&content) || recovery_unknown {
                return UserQuestionFold {
                    timed: fold.timed,
                    questions: continued_active(view, call_id),
                };
            }
            let answers = if !data.contains_key("error")
                && message.get("isError").and_then(Value::as_bool) != Some(true)
            {
                answer_batch_of(&content)
            } else {
                None
            };
            let questions = match answers {
                None => UserQuestionProjectionView {
                    active: view
                        .active
                        .iter()
                        .filter(|question| question.call_id.as_str() != call_id)
                        .cloned()
                        .collect(),
                    settled: view.settled.clone(),
                },
                Some(answers) => {
                    settle_question(view, call_id, answers).unwrap_or_else(|| view.clone())
                }
            };
            UserQuestionFold {
                timed: fold.timed,
                questions,
            }
        }
        "tool/ptc-dispatch" => {
            let Some(data) = event.data.as_object() else {
                return fold.clone();
            };
            if json_string(data.get("name")) != Some(ASK_USER_QUESTION_TOOL)
                || data.get("isError").is_some_and(json_truthy)
            {
                return fold.clone();
            }
            let content = data.get("content").cloned().unwrap_or(Value::Null);
            if !is_pending_result(&content) {
                return fold.clone();
            }
            let Some(arguments) = data.get("arguments") else {
                return fold.clone();
            };
            let Ok(arguments_text) = serde_json::to_string(arguments) else {
                return fold.clone();
            };
            let Some(questions) = questions_of(&arguments_text) else {
                return fold.clone();
            };
            let Some(call_id) = json_string(data.get("subCallId")) else {
                return fold.clone();
            };
            UserQuestionFold {
                timed: fold.timed,
                questions: replace_active(
                    view,
                    ToolCallId::from(call_id),
                    questions,
                    UserQuestionState::Continued,
                ),
            }
        }
        "user/message" => {
            let Some(data) = event.data.as_object() else {
                return fold.clone();
            };
            let Some(source) = data.get("source").and_then(Value::as_object) else {
                return fold.clone();
            };
            if json_string(source.get("kind")) != Some("user-question-reply") {
                return fold.clone();
            }
            let Some(call_id) = json_string(source.get("callId")) else {
                return fold.clone();
            };
            let content = data.get("content").cloned().unwrap_or(Value::Null);
            let answers = answer_batch_of(&content).unwrap_or_default();
            let Some(questions) = settle_question(view, call_id, answers) else {
                return fold.clone();
            };
            UserQuestionFold {
                timed: fold.timed,
                questions,
            }
        }
        _ => fold.clone(),
    }
}

/// Fold a whole Session log into its question state.
pub fn fold_user_questions(events: &[EventEnvelope]) -> UserQuestionProjectionView {
    events
        .iter()
        .fold(UserQuestionFold::default(), |fold, event| {
            apply_user_question_event(&fold, event)
        })
        .questions
}

fn validate_answer(value: &Value) -> Result<(), ProjectionValidationError> {
    let object = value
        .as_object()
        .ok_or_else(|| validation_error("answer must be an object"))?;
    only_keys(object, &["id", "selected", "custom"])?;
    if object.get("id").and_then(Value::as_str).is_none() {
        return Err(validation_error("answer id must be a string"));
    }
    let selected = object
        .get("selected")
        .and_then(Value::as_array)
        .ok_or_else(|| validation_error("answer selected must be an array"))?;
    if !selected.iter().all(|item| item.as_str().is_some()) {
        return Err(validation_error("answer selected entries must be strings"));
    }
    if object.contains_key("custom") && object.get("custom").and_then(Value::as_str).is_none() {
        return Err(validation_error(
            "answer custom must be a string when present",
        ));
    }
    Ok(())
}

fn validate_projection_question(value: &Value) -> Result<(), ProjectionValidationError> {
    let object = value
        .as_object()
        .ok_or_else(|| validation_error("question must be an object"))?;
    only_keys(
        object,
        &[
            "id",
            "question",
            "detail",
            "header",
            "options",
            "multiSelect",
        ],
    )?;
    if object.get("id").and_then(Value::as_str).is_none()
        || object.get("question").and_then(Value::as_str).is_none()
    {
        return Err(validation_error("question id and question must be strings"));
    }
    for key in ["detail", "header"] {
        if object.contains_key(key) && object.get(key).and_then(Value::as_str).is_none() {
            return Err(validation_error(
                "optional question strings reject null and non-strings",
            ));
        }
    }
    if object.contains_key("multiSelect")
        && object.get("multiSelect").and_then(Value::as_bool).is_none()
    {
        return Err(validation_error(
            "multiSelect must be a boolean when present",
        ));
    }
    if let Some(options) = object.get("options") {
        let options = options
            .as_array()
            .ok_or_else(|| validation_error("options must be an array"))?;
        for option in options {
            let option = option
                .as_object()
                .ok_or_else(|| validation_error("option must be an object"))?;
            only_keys(option, &["label", "description"])?;
            if option.get("label").and_then(Value::as_str).is_none() {
                return Err(validation_error("option label must be a string"));
            }
            if option.contains_key("description")
                && option.get("description").and_then(Value::as_str).is_none()
            {
                return Err(validation_error(
                    "option description must be a string when present",
                ));
            }
        }
    }
    Ok(())
}

/// Validate and decode the exact strict wire view schema.
pub fn parse_projection_view(
    value: &Value,
) -> Result<UserQuestionProjectionView, ProjectionValidationError> {
    let object = value
        .as_object()
        .ok_or_else(|| validation_error("projection view must be an object"))?;
    only_keys(object, &["active", "settled"])?;
    let active = object
        .get("active")
        .and_then(Value::as_array)
        .ok_or_else(|| validation_error("active must be an array"))?;
    let mut call_ids = HashSet::new();
    for pending in active {
        let pending_object = pending
            .as_object()
            .ok_or_else(|| validation_error("active question must be an object"))?;
        only_keys(pending_object, &["callId", "questions", "state"])?;
        let call_id = pending_object
            .get("callId")
            .and_then(Value::as_str)
            .filter(|call_id| !call_id.is_empty())
            .ok_or_else(|| validation_error("active callId must be a non-empty string"))?;
        if !call_ids.insert(call_id.to_owned()) {
            return Err(validation_error("callIds must be unique"));
        }
        let questions = pending_object
            .get("questions")
            .and_then(Value::as_array)
            .filter(|questions| !questions.is_empty())
            .ok_or_else(|| validation_error("active questions must be a non-empty array"))?;
        for question in questions {
            validate_projection_question(question)?;
        }
        if !matches!(
            pending_object.get("state").and_then(Value::as_str),
            Some("open" | "continued")
        ) {
            return Err(validation_error("active state must be open or continued"));
        }
    }
    let settled = object
        .get("settled")
        .and_then(Value::as_array)
        .ok_or_else(|| validation_error("settled must be an array"))?;
    for settled_question in settled {
        let settled_object = settled_question
            .as_object()
            .ok_or_else(|| validation_error("settled question must be an object"))?;
        only_keys(settled_object, &["callId", "answers"])?;
        if settled_object
            .get("callId")
            .and_then(Value::as_str)
            .filter(|call_id| !call_id.is_empty())
            .is_none()
        {
            return Err(validation_error(
                "settled callId must be a non-empty string",
            ));
        }
        let answers = settled_object
            .get("answers")
            .and_then(Value::as_array)
            .ok_or_else(|| validation_error("settled answers must be an array"))?;
        for answer in answers {
            validate_answer(answer)?;
        }
    }
    serde_json::from_value(value.clone()).map_err(|error| validation_error(error.to_string()))
}

/// Validate and decode the exact strict checkpointed projection state schema.
pub fn parse_projection_state(
    value: &Value,
) -> Result<UserQuestionProjectionState, ProjectionValidationError> {
    let object = value
        .as_object()
        .ok_or_else(|| validation_error("projection state must be an object"))?;
    only_keys(object, &["inheritedEventCount", "timed", "questions"])?;
    if object.get("timed").and_then(Value::as_bool).is_none() {
        return Err(validation_error("timed must be a boolean"));
    }
    let questions_value = object
        .get("questions")
        .ok_or_else(|| validation_error("questions is required"))?;
    parse_projection_view(questions_value)?;
    serde_json::from_value(value.clone()).map_err(|error| validation_error(error.to_string()))
}

/// Session projection exposing open, continued, and settled timed questions to every Client.
pub struct UserQuestionProjectionDefinition;

impl UserQuestionProjectionDefinition {
    /// Stable projection key.
    pub const KEY: &'static str = "userQuestions";
    /// Durable projection state version.
    pub const STATE_VERSION: u32 = 2;

    /// Initial state at a fork boundary. Parent questions are never inherited.
    pub fn init(inherited_event_count: SessionLogOffset) -> UserQuestionProjectionState {
        UserQuestionProjectionState::init(inherited_event_count)
    }

    /// Apply an event unless it belongs to the inherited parent prefix.
    pub fn apply(
        state: &UserQuestionProjectionState,
        event: &EventEnvelope,
    ) -> UserQuestionProjectionState {
        if event.seq.get() < state.inherited_event_count.get() {
            return state.clone();
        }
        let fold = apply_user_question_event(
            &UserQuestionFold {
                timed: state.timed,
                questions: state.questions.clone(),
            },
            event,
        );
        UserQuestionProjectionState {
            inherited_event_count: state.inherited_event_count,
            timed: fold.timed,
            questions: fold.questions,
        }
    }

    /// Projection wire view.
    pub fn wire_view(state: &UserQuestionProjectionState) -> &UserQuestionProjectionView {
        &state.questions
    }
}

/// Projection definition singleton mirroring the TypeScript export.
pub const USER_QUESTION_PROJECTION_DEFINITION: UserQuestionProjectionDefinition =
    UserQuestionProjectionDefinition;

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core::ids::SessionSeq;
    use serde_json::json;

    fn event(seq: u64, kind: &str, data: Value) -> EventEnvelope {
        EventEnvelope {
            kind: kind.to_owned(),
            seq: SessionSeq::try_from(seq).unwrap(),
            time: seq as i64,
            data,
            ignorable: None,
            surface_op: None,
            source_event_seqs: None,
        }
    }

    fn timed_header() -> EventEnvelope {
        event(
            0,
            "request/header",
            json!({"header":{"config":{},"tools":[{"name":"ask_user_question","parameters":{"type":"object","properties":{"questions":{"type":"array"},"timeout":{"type":"integer"}}}}]},"reason":"initial"}),
        )
    }

    fn asked() -> EventEnvelope {
        event(
            1,
            "tool/call",
            json!({"turn":1,"step":1,"callId":"call_ask_1","name":"ask_user_question","arguments":"{\"questions\":[{\"id\":\"scope\",\"question\":\"Which scope?\",\"header\":\"Scope\",\"options\":[{\"label\":\"Tool only\",\"description\":\"Only the tool package.\"},{\"label\":\"Everything\"}],\"multi_select\":true}]}"}),
        )
    }

    #[test]
    fn opens_and_continues_timed_questions() {
        let result = event(
            2,
            "tool/result",
            json!({"turn":1,"step":1,"message":{"role":"tool","id":"m","source":{"kind":"tool","callId":"call_ask_1"},"toolCallId":"call_ask_1","content":[{"type":"text","text":"{\"pending\":true,\"callId\":\"call_ask_1\"}"}],"isError":false}}),
        );
        let view = fold_user_questions(&[timed_header(), asked(), result]);
        assert_eq!(view.active.len(), 1);
        assert_eq!(view.active[0].state, UserQuestionState::Continued);
        assert_eq!(view.active[0].questions[0].multi_select, Some(true));
    }

    #[test]
    fn strict_view_rejects_duplicate_call_ids() {
        let pending =
            json!({"callId":"call_ask_1","questions":[{"id":"x","question":"Q?"}],"state":"open"});
        let error =
            parse_projection_view(&json!({"active":[pending.clone(),pending],"settled":[]}))
                .unwrap_err();
        assert_eq!(error.0, "callIds must be unique");
    }

    fn legacy_header() -> EventEnvelope {
        event(
            0,
            "request/header",
            json!({"header":{"config":{},"tools":[{"name":"ask_user_question","parameters":{"type":"object","properties":{"questions":{"type":"array"}}}}]},"reason":"initial"}),
        )
    }

    fn resulted(text: &str, error: Option<Value>) -> EventEnvelope {
        let mut data = json!({"turn":1,"step":1,"message":{"role":"tool","id":"m","source":{"kind":"tool","callId":"call_ask_1"},"toolCallId":"call_ask_1","content":[{"type":"text","text":text}],"isError":error.is_some()}});
        if let Some(error) = error {
            data["error"] = error;
        }
        event(2, "tool/result", data)
    }

    #[test]
    fn legacy_schema_and_schemaless_headers_never_open_questions() {
        assert!(!is_timed_ask_user_question_schema(
            "ask_user_question",
            &json!({"type":"object","properties":{"questions":{"type":"array"}}}),
        ));
        assert!(is_timed_ask_user_question_schema(
            "ask_user_question",
            &json!({"type":"object","properties":{"timeout":{"type":"integer"}}}),
        ));
        assert!(!is_timed_ask_user_question_schema(
            "bash",
            &json!({"type":"object","properties":{"timeout":{"type":"integer"}}}),
        ));
        assert!(
            fold_user_questions(&[legacy_header(), asked()])
                .active
                .is_empty()
        );
        assert!(fold_user_questions(&[asked()]).active.is_empty());
    }

    #[test]
    fn answer_batches_settle_and_failures_remove_active_questions() {
        let answered = resulted(
            "{\"answers\":[{\"id\":\"scope\",\"selected\":[\"Tool only\"],\"custom\":\"also docs\"}]}",
            None,
        );
        let view = fold_user_questions(&[timed_header(), asked(), answered]);
        assert!(view.active.is_empty());
        assert_eq!(view.settled.len(), 1);
        assert_eq!(
            view.settled[0].answers[0].custom.as_deref(),
            Some("also docs")
        );

        for failure in [
            resulted(
                "cancelled",
                Some(json!({"name":"UserQuestionError","code":"ASK_CANCELLED"})),
            ),
            resulted("not json at all", None),
            resulted("{\"answers\":\"nope\"}", None),
        ] {
            let view = fold_user_questions(&[timed_header(), asked(), failure]);
            assert!(view.active.is_empty());
            assert!(view.settled.is_empty());
        }
    }

    #[test]
    fn unknown_recovery_continues_and_admitted_reply_settles() {
        let recovery = resulted(
            "The tool call was interrupted after it was recorded.",
            Some(json!({"name":"SessionFormatError","code":TOOL_OUTCOME_UNKNOWN})),
        );
        let reply = event(
            3,
            "user/message",
            json!({"id":"reply","role":"user","source":{"kind":"user-question-reply","callId":"call_ask_1","outcome":"answered"},"content":[{"type":"text","text":"{\"answers\":[{\"id\":\"scope\",\"selected\":[\"Tool only\"]}]}"}]}),
        );
        let view = fold_user_questions(&[timed_header(), asked(), recovery, reply]);
        assert!(view.active.is_empty());
        assert_eq!(view.settled[0].answers[0].selected, ["Tool only"]);
    }

    #[test]
    fn pending_ptc_dispatch_continues_without_timed_header() {
        let dispatch = event(
            2,
            "tool/ptc-dispatch",
            json!({"rootCallId":"run_1","parentCallId":"run_1","subCallId":"run_1:ptc:1","name":"ask_user_question","arguments":{"questions":[{"id":"scope","question":"Which scope?"}]},"isError":false,"content":[{"type":"text","text":"{\"pending\":true}"}]}),
        );
        let view = fold_user_questions(&[legacy_header(), dispatch]);
        assert_eq!(view.active.len(), 1);
        assert_eq!(view.active[0].state, UserQuestionState::Continued);
        assert_eq!(view.active[0].call_id.as_str(), "run_1:ptc:1");
    }

    #[test]
    fn reused_call_id_reasks_at_the_end_in_open_state() {
        let other = event(
            3,
            "tool/call",
            json!({"turn":1,"step":2,"callId":"call_ask_2","name":"ask_user_question","arguments":"{\"questions\":[{\"id\":\"name\",\"question\":\"Name?\"}]}"}),
        );
        let continued = resulted("{\"pending\":true}", None);
        let mut fold = UserQuestionFold::default();
        for event in [timed_header(), asked(), other, continued, asked()] {
            fold = apply_user_question_event(&fold, &event);
        }
        let order: Vec<_> = fold
            .questions
            .active
            .iter()
            .map(|question| (question.call_id.as_str(), question.state))
            .collect();
        assert_eq!(
            order,
            [
                ("call_ask_2", UserQuestionState::Open),
                ("call_ask_1", UserQuestionState::Open)
            ]
        );
    }

    #[test]
    fn inherited_prefix_events_are_ignored_by_projection_apply() {
        let inherited =
            UserQuestionProjectionDefinition::init(SessionLogOffset::try_from(2).unwrap());
        let after_header = UserQuestionProjectionDefinition::apply(&inherited, &timed_header());
        assert_eq!(after_header, inherited);
        let after_call = UserQuestionProjectionDefinition::apply(&inherited, &asked());
        assert_eq!(after_call, inherited);
        assert_eq!(UserQuestionProjectionDefinition::STATE_VERSION, 2);
    }

    #[test]
    fn strict_projection_validation_rejects_unknown_and_null_optional_fields() {
        let valid = json!({"callId":"call_ask_1","questions":[{"id":"x","question":"Q?","detail":"detail"}],"state":"continued"});
        assert!(parse_projection_view(&json!({"active":[valid],"settled":[]})).is_ok());
        let unknown = json!({"callId":"call_ask_1","questions":[{"id":"x","question":"Q?","intent":{"kind":"approval"}}],"state":"open"});
        assert!(parse_projection_view(&json!({"active":[unknown],"settled":[]})).is_err());
        let null_detail = json!({"callId":"call_ask_1","questions":[{"id":"x","question":"Q?","detail":null}],"state":"open"});
        assert!(parse_projection_view(&json!({"active":[null_detail],"settled":[]})).is_err());
    }
}
