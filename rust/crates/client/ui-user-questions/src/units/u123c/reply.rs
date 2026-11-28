//! Answered-question Chat projection migrated from `client/question-reply.ts`.
//!
//! Events enter as their durable JSON representation. The parsing rules are
//! intentionally strict in the same places as the TypeScript projection: a
//! malformed answer batch stays with the generic tool presentation instead of
//! fabricating a question reply.

use std::collections::HashSet;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;
use dsh_ui_prelude::Locale;

use super::contract::QuestionAnswerItem;
use super::locales::translate;

/// One asked question as echoed in the reply payload.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionReplyQuestion {
    pub id: String,
    pub question: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header: Option<String>,
}

/// One structured answer as echoed in the reply payload.
pub type QuestionReplyAnswer = QuestionAnswerItem;

/// Presentation data of one submitted answer batch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionReplyData {
    #[serde(rename = "callId")]
    pub call_id: String,
    pub outcome: String,
    pub questions: Vec<QuestionReplyQuestion>,
    pub answers: Vec<QuestionReplyAnswer>,
    /// Model-facing text, shown when the payload is unreadable.
    pub text: String,
    pub time: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionReplyState {
    pub seq: u64,
    pub data: QuestionReplyData,
}

fn is_record(value: &Value) -> bool {
    value.is_object()
}

fn string_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn u64_field(value: &Value, key: &str) -> Option<u64> {
    value.get(key).and_then(Value::as_u64)
}

/// Structured pairs parsed from model-facing reply text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QuestionReplyPairs {
    pub questions: Vec<QuestionReplyQuestion>,
    pub answers: Vec<QuestionReplyAnswer>,
}

/// Read question and answer pairs out of reply text at the conversation boundary.
/// Invalid JSON or a non-object payload renders as raw text and produces no pairs.
pub fn reply_pairs_of(text: &str) -> QuestionReplyPairs {
    let Ok(value) = dsh_prelude::serde_json::from_str::<Value>(text) else {
        return QuestionReplyPairs::default();
    };
    if !is_record(&value) {
        return QuestionReplyPairs::default();
    }
    let Some(raw_questions) = value.get("questions").and_then(Value::as_array) else {
        return QuestionReplyPairs::default();
    };
    let mut questions = Vec::new();
    for question in raw_questions {
        if !is_record(question) {
            continue;
        }
        let (Some(id), Some(text)) = (
            string_field(question, "id"),
            string_field(question, "question"),
        ) else {
            continue;
        };
        questions.push(QuestionReplyQuestion {
            id: id.to_owned(),
            question: text.to_owned(),
            header: string_field(question, "header").map(str::to_owned),
        });
    }
    let mut answers = Vec::new();
    if let Some(raw_answers) = value.get("answers").and_then(Value::as_array) {
        for answer in raw_answers {
            if !is_record(answer) {
                continue;
            }
            let (Some(id), Some(selected)) = (
                string_field(answer, "id"),
                answer.get("selected").and_then(Value::as_array),
            ) else {
                continue;
            };
            answers.push(QuestionReplyAnswer {
                id: id.to_owned(),
                selected: selected
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect(),
                custom: string_field(answer, "custom").map(str::to_owned),
            });
        }
    }
    QuestionReplyPairs { questions, answers }
}

/// Answer values of one question in display order: selected labels followed by
/// a non-blank custom answer.
pub fn reply_answer_values(data: &QuestionReplyData, id: &str) -> Vec<String> {
    let answer = data.answers.iter().find(|answer| answer.id == id);
    let mut values = answer
        .map(|answer| answer.selected.clone())
        .unwrap_or_default();
    if let Some(custom) = answer.and_then(|answer| answer.custom.as_deref()) {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            values.push(trimmed.to_owned());
        }
    }
    values
}

/// Clipboard text of one answer batch using a caller-owned translation function.
pub fn reply_clipboard_text_with(data: &QuestionReplyData, t: impl Fn(&str) -> String) -> String {
    if data.questions.is_empty() {
        return data.text.clone();
    }
    data.questions
        .iter()
        .map(|question| {
            let values = reply_answer_values(data, &question.id);
            let heading = match &question.header {
                Some(header) if header != &question.question => {
                    format!("{header} — {}", question.question)
                }
                _ => question.question.clone(),
            };
            let answer = if values.is_empty() {
                t("reply.skipped")
            } else {
                format!("{}{}", t("reply.answerLabel"), values.join(", "))
            };
            format!("{heading}\n{answer}")
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Locale convenience wrapper used by native render adapters.
pub fn reply_clipboard_text(data: &QuestionReplyData, locale: Locale) -> String {
    reply_clipboard_text_with(data, |key| translate(locale, key).to_owned())
}

/// Validate a late-reply source at the persisted conversation boundary.
pub fn reply_source(event: &Value) -> Option<(String, String)> {
    let source = event.get("data")?.get("source")?;
    if !is_record(source) || string_field(source, "kind") != Some("user-question-reply") {
        return None;
    }
    let call_id = string_field(source, "callId")?;
    let outcome = string_field(source, "outcome")?;
    (outcome == "answered").then(|| (call_id.to_owned(), outcome.to_owned()))
}

/// Reply data retained until a matching tool result records a complete answer batch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnsweredQuestionState {
    pub questions: Option<Vec<QuestionReplyQuestion>>,
    pub reply: Option<QuestionReplyState>,
}

fn json_record(text: &str) -> Option<Value> {
    let value = dsh_prelude::serde_json::from_str::<Value>(text).ok()?;
    is_record(&value).then_some(value)
}

/// Validate tool-call questions used for answer pairing. Unlike the lenient
/// late-reply parser, unsafe batches disqualify the whole specialized node.
pub fn call_questions(value: &Value) -> Option<Vec<QuestionReplyQuestion>> {
    if !is_record(value) {
        return None;
    }
    let raw = value.get("questions")?.as_array()?;
    if raw.is_empty() {
        return None;
    }
    let mut ids = HashSet::new();
    let mut questions = Vec::new();
    for question in raw {
        if !is_record(question) {
            return None;
        }
        let id = string_field(question, "id")?;
        let text = string_field(question, "question")?;
        if ids.contains(id) {
            return None;
        }
        if question.get("intent").is_some_and(|intent| {
            is_record(intent) && string_field(intent, "kind") == Some("plan-review")
        }) {
            return None;
        }
        ids.insert(id.to_owned());
        questions.push(QuestionReplyQuestion {
            id: id.to_owned(),
            question: text.to_owned(),
            header: string_field(question, "header").map(str::to_owned),
        });
    }
    Some(questions)
}

fn content_text_of_single_block(result: &Value) -> Option<&str> {
    if result.get("isError").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let content = result.get("content")?.as_array()?;
    if content.len() != 1 || string_field(&content[0], "type") != Some("text") {
        return None;
    }
    string_field(&content[0], "text")
}

/// Derive one complete answer batch from a native tool result or PTC dispatch.
/// Pending, failed, malformed, duplicate-id, and wrong-count results remain generic.
pub fn result_reply(
    questions: &[QuestionReplyQuestion],
    event: &Value,
) -> Option<QuestionReplyState> {
    let event_type = string_field(event, "type")?;
    let data = event.get("data")?;
    let result = match event_type {
        "tool/result" => data.get("message")?,
        "tool/ptc-dispatch" => data,
        _ => return None,
    };
    let text = content_text_of_single_block(result)?;
    let value = json_record(text)?;
    if value.get("pending").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let raw_answers = value.get("answers")?.as_array()?;
    if raw_answers.len() != questions.len() {
        return None;
    }
    let mut ids: HashSet<&str> = questions
        .iter()
        .map(|question| question.id.as_str())
        .collect();
    let mut answers = Vec::new();
    for answer in raw_answers {
        if !is_record(answer) {
            return None;
        }
        let id = string_field(answer, "id")?;
        if !ids.remove(id) {
            return None;
        }
        let selected = answer.get("selected")?.as_array()?;
        if !selected.iter().all(Value::is_string) {
            return None;
        }
        if answer
            .get("custom")
            .is_some_and(|custom| !custom.is_string())
        {
            return None;
        }
        answers.push(QuestionReplyAnswer {
            id: id.to_owned(),
            selected: selected
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
            custom: string_field(answer, "custom").map(str::to_owned),
        });
    }
    let call_id = match event_type {
        "tool/result" => string_field(data.get("message")?.get("source")?, "callId")?,
        "tool/ptc-dispatch" => string_field(data, "subCallId")?,
        _ => unreachable!(),
    };
    Some(QuestionReplyState {
        seq: u64_field(event, "seq")?,
        data: QuestionReplyData {
            call_id: call_id.to_owned(),
            outcome: "answered".to_owned(),
            questions: questions.to_vec(),
            answers,
            text: text.to_owned(),
            time: u64_field(event, "time")?,
        },
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConversationMatchRole {
    Start,
    Update,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConversationMatch {
    pub id: String,
    pub role: ConversationMatchRole,
    pub exclusive: bool,
}

fn is_append_surface_event(event: &Value) -> bool {
    string_field(event, "surfaceOp") == Some("append")
}

/// Match native and PTC `ask_user_question` evidence exactly as `answeredQuestionDefinition`.
pub fn answered_question_match(event: &Value) -> Option<ConversationMatch> {
    let event_type = string_field(event, "type")?;
    let data = event.get("data")?;
    match event_type {
        "tool/call" if string_field(data, "name") == Some("ask_user_question") => {
            Some(ConversationMatch {
                id: string_field(data, "callId")?.to_owned(),
                role: ConversationMatchRole::Start,
                exclusive: false,
            })
        }
        "tool/ptc-dispatch-start" if string_field(data, "name") == Some("ask_user_question") => {
            Some(ConversationMatch {
                id: string_field(data, "subCallId")?.to_owned(),
                role: ConversationMatchRole::Start,
                exclusive: false,
            })
        }
        "tool/ptc-dispatch" if string_field(data, "name") == Some("ask_user_question") => {
            Some(ConversationMatch {
                id: string_field(data, "subCallId")?.to_owned(),
                role: ConversationMatchRole::Update,
                exclusive: false,
            })
        }
        // Native results omit the tool name; retain update-only matches for history prepends.
        "tool/result" if is_append_surface_event(event) => Some(ConversationMatch {
            id: string_field(data.get("message")?.get("source")?, "callId")?.to_owned(),
            role: ConversationMatchRole::Update,
            exclusive: false,
        }),
        _ => None,
    }
}

/// Start state of the in-time answer projection.
pub fn answered_question_start(event: &Value) -> Result<AnsweredQuestionState, &'static str> {
    let event_type = string_field(event, "type")
        .ok_or("answered-user-question requires tool/call or tool/ptc-dispatch-start")?;
    let data = event
        .get("data")
        .ok_or("answered-user-question requires tool/call or tool/ptc-dispatch-start")?;
    let arguments = match event_type {
        "tool/call" => string_field(data, "arguments").and_then(json_record),
        "tool/ptc-dispatch-start" => data.get("arguments").cloned(),
        _ => return Err("answered-user-question requires tool/call or tool/ptc-dispatch-start"),
    };
    Ok(AnsweredQuestionState {
        questions: arguments.as_ref().and_then(call_questions),
        reply: None,
    })
}

/// Update the in-time answer projection at its tool result.
pub fn answered_question_update(
    state: &AnsweredQuestionState,
    event: &Value,
) -> AnsweredQuestionState {
    let event_type = string_field(event, "type");
    if !matches!(event_type, Some("tool/result" | "tool/ptc-dispatch")) {
        return state.clone();
    }
    let Some(questions) = &state.questions else {
        return state.clone();
    };
    AnsweredQuestionState {
        questions: state.questions.clone(),
        reply: result_reply(questions, event),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConversationVisibility {
    Visible,
    Hidden,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ConversationLocation {
    Unresolved,
    Step { turn: u64, step: u64 },
}

impl Default for ConversationLocation {
    fn default() -> Self {
        Self::Unresolved
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConversationGroupTree {
    Turn,
    Exchange,
    Input,
}

/// View node shape owned by the question projections.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionReplyViewNode {
    pub key: String,
    pub id: String,
    pub kind: String,
    pub target: String,
    pub anchor_seq: u64,
    pub location: ConversationLocation,
    pub group_tree: ConversationGroupTree,
    pub visibility: ConversationVisibility,
    pub data: Option<QuestionReplyData>,
}

/// Build the in-time answer node. Before evidence arrives it preserves its key
/// but hides the generic current node; once answered it is visible at the result position.
pub fn answered_question_view_node(
    state: Option<&AnsweredQuestionState>,
    current: Option<QuestionReplyViewNode>,
    key: &str,
    id: &str,
    start_location: Option<ConversationLocation>,
) -> Option<QuestionReplyViewNode> {
    let reply = state?.reply.as_ref();
    if reply.is_none() {
        return current.map(|mut node| {
            node.visibility = ConversationVisibility::Hidden;
            node
        });
    }
    let reply = reply?;
    Some(QuestionReplyViewNode {
        key: key.to_owned(),
        id: id.to_owned(),
        kind: "question-reply".to_owned(),
        target: "chat".to_owned(),
        anchor_seq: reply.seq,
        location: start_location.unwrap_or_default(),
        group_tree: ConversationGroupTree::Turn,
        visibility: ConversationVisibility::Visible,
        data: Some(reply.data.clone()),
    })
}

/// Match a late user reply carrying the question-reply source.
pub fn question_reply_match(event: &Value) -> Option<ConversationMatch> {
    if string_field(event, "type") != Some("user/message") || !is_append_surface_event(event) {
        return None;
    }
    reply_source(event)?;
    Some(ConversationMatch {
        id: string_field(event.get("data")?, "id")?.to_owned(),
        role: ConversationMatchRole::Start,
        exclusive: true,
    })
}

/// Start the late-reply projection owned by the questions UI.
pub fn question_reply_start(event: &Value) -> Result<QuestionReplyState, &'static str> {
    if string_field(event, "type") != Some("user/message") {
        return Err("user-question-reply start requires user/message");
    }
    let (call_id, outcome) =
        reply_source(event).ok_or("user-question-reply start requires a reply source")?;
    let text = event
        .get("data")
        .and_then(|data| data.get("content"))
        .and_then(Value::as_array)
        .and_then(|content| {
            content.iter().find_map(|block| {
                (string_field(block, "type") == Some("text"))
                    .then(|| string_field(block, "text"))
                    .flatten()
            })
        })
        .unwrap_or("");
    let pairs = reply_pairs_of(text);
    Ok(QuestionReplyState {
        seq: u64_field(event, "seq").ok_or("user-question-reply start requires user/message")?,
        data: QuestionReplyData {
            call_id,
            outcome,
            questions: pairs.questions,
            answers: pairs.answers,
            text: text.to_owned(),
            time: u64_field(event, "time")
                .ok_or("user-question-reply start requires user/message")?,
        },
    })
}

/// Build a late-reply node. A reply attached to step 1 groups with its exchange;
/// other input stays in the input group.
pub fn question_reply_view_node(
    state: Option<&QuestionReplyState>,
    key: &str,
    id: &str,
    start_location: Option<ConversationLocation>,
) -> Option<QuestionReplyViewNode> {
    let state = state?;
    let location = start_location.unwrap_or_default();
    let group_tree = match location {
        ConversationLocation::Step { step: 1, .. } => ConversationGroupTree::Exchange,
        _ => ConversationGroupTree::Input,
    };
    Some(QuestionReplyViewNode {
        key: key.to_owned(),
        id: id.to_owned(),
        kind: "question-reply".to_owned(),
        target: "chat".to_owned(),
        anchor_seq: state.seq,
        location,
        group_tree,
        visibility: ConversationVisibility::Visible,
        data: Some(state.data.clone()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn answered_text() -> String {
        json!({
            "questions": [
                {"id":"scope","question":"Which scope?","header":"Scope"},
                {"id":"notes","question":"Any notes?"}
            ],
            "answers": [
                {"id":"scope","selected":["Tool only"],"custom":"note"},
                {"id":"notes","selected":[]}
            ]
        })
        .to_string()
    }

    #[test]
    fn reply_pairs_tolerate_missing_answers_and_omit_options() {
        let pairs = reply_pairs_of(&answered_text());
        assert_eq!(pairs.questions.len(), 2);
        assert_eq!(pairs.answers.len(), 2);
        let no_answers = json!({"questions":[{"id":"scope","question":"Which scope?","options":[{"label":"x"}]}]}).to_string();
        let pairs = reply_pairs_of(&no_answers);
        assert_eq!(pairs.questions[0].id, "scope");
        assert!(pairs.answers.is_empty());
    }

    #[test]
    fn unreadable_reply_has_no_structure() {
        assert_eq!(reply_pairs_of("not json"), QuestionReplyPairs::default());
        assert_eq!(
            reply_pairs_of("{\"questions\":\"nope\"}"),
            QuestionReplyPairs::default()
        );
    }

    #[test]
    fn clipboard_pairs_questions_with_answers() {
        let pairs = reply_pairs_of(&answered_text());
        let data = QuestionReplyData {
            call_id: "call-1".into(),
            outcome: "answered".into(),
            questions: pairs.questions,
            answers: pairs.answers,
            text: answered_text(),
            time: 7_000,
        };
        assert_eq!(
            reply_clipboard_text(&data, Locale::En),
            "Scope — Which scope?\nAnswer: Tool only, note\n\nAny notes?\nSkipped"
        );
    }

    #[test]
    fn tool_result_requires_exact_answer_batch() {
        let questions = vec![
            QuestionReplyQuestion {
                id: "scope".into(),
                question: "Which scope?".into(),
                header: None,
            },
            QuestionReplyQuestion {
                id: "notes".into(),
                question: "Any notes?".into(),
                header: None,
            },
        ];
        let result = json!({
            "type":"tool/result","seq":6,"time":6000,"surfaceOp":"append",
            "data":{"message":{"source":{"callId":"call-1"},"content":[{"type":"text","text":json!({"answers":[
                {"id":"notes","selected":[]},
                {"id":"scope","selected":["Tool only"],"custom":"note"}
            ]}).to_string()}]}}
        });
        let reply = result_reply(&questions, &result).unwrap();
        assert_eq!(reply.data.call_id, "call-1");
        assert_eq!(reply.data.answers[1].custom.as_deref(), Some("note"));
        let wrong = json!({
            "type":"tool/result","seq":6,"time":6000,"surfaceOp":"append",
            "data":{"message":{"source":{"callId":"call-1"},"content":[{"type":"text","text":"{\"answers\":[]}"}]}}
        });
        assert!(result_reply(&questions, &wrong).is_none());
    }
}
