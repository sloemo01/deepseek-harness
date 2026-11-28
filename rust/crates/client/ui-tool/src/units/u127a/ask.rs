//! Pure ask-user-question transcript parsing and row presentation.

use std::collections::{BTreeMap, BTreeSet};

use dsh_prelude::serde_json::Value;

use crate::units::u127a::row::{ToolRowState, tool_row_model};
use crate::units::u127a::types::{
    ToolCallBlock, TranslateFn, parse_json, single_result_text, tr, trp,
};

/// One option shown for an ask-user question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AskUserQuestionOption {
    pub label: String,
    pub description: Option<String>,
}

/// One question retained by the call arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AskUserQuestionItem {
    pub id: String,
    pub question: String,
    pub header: Option<String>,
    pub detail: Option<String>,
    pub options: Option<Vec<AskUserQuestionOption>>,
    pub multi_select: Option<bool>,
}

/// One answer retained by the result or a late reply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AskUserQuestionAnswerItem {
    pub id: String,
    pub selected: Vec<String>,
    pub custom: Option<String>,
}

/// Read-only panel material pairing questions and answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserQuestionRecord {
    pub questions: Vec<AskUserQuestionItem>,
    pub answers: Vec<AskUserQuestionAnswerItem>,
}

/// One paired answered question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnsweredQuestionCardItem {
    pub id: String,
    pub question: String,
    pub answers: Vec<String>,
}

/// One unanswered question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnansweredQuestionCardItem {
    pub id: String,
    pub question: String,
}

/// Validated, localized data rendered by the ask-user transcript card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AskQuestionCardModel {
    Answered {
        questions: Vec<AnsweredQuestionCardItem>,
        skipped_label: String,
    },
    Unanswered {
        questions: Vec<UnansweredQuestionCardItem>,
        verdict: String,
    },
}

/// Everything a recorded answer batch puts on its row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnswerPresentation {
    pub summary: String,
    pub transcript: Option<AskQuestionCardModel>,
    pub record: Option<UserQuestionRecord>,
}

fn is_record(value: &Value) -> bool {
    value.is_object()
}

/// Answer records from result JSON; `None` when the result is malformed.
pub fn answer_entries(text: &str) -> Option<Vec<AskUserQuestionAnswerItem>> {
    let parsed = parse_json(text)?;
    if !is_record(&parsed) {
        return None;
    }
    let answers = parsed.get("answers")?.as_array()?;
    let mut entries = Vec::new();
    for answer in answers {
        let record = answer.as_object()?;
        let id = record.get("id")?.as_str()?.to_string();
        let selected = record
            .get("selected")?
            .as_array()?
            .iter()
            .map(|value| value.as_str().map(ToOwned::to_owned))
            .collect::<Option<Vec<_>>>()?;
        let custom = match record.get("custom") {
            None => None,
            Some(value) => Some(value.as_str()?.to_string()),
        };
        entries.push(AskUserQuestionAnswerItem {
            id,
            selected,
            custom,
        });
    }
    Some(entries)
}

/// Answers from a submitted steer that still awaits admission to a step.
pub fn queued_answer_entries(
    message: &Value,
    call_id: &str,
) -> Option<Vec<AskUserQuestionAnswerItem>> {
    let content = message.get("content")?.as_array()?.first()?;
    if content.get("type").and_then(Value::as_str) != Some("text") {
        return None;
    }
    let text = content.get("text")?.as_str()?;
    let parsed = parse_json(text)?;
    if parsed.get("kind").and_then(Value::as_str) != Some("answer_to_pending_question")
        || parsed.get("callId").and_then(Value::as_str) != Some(call_id)
    {
        return None;
    }
    answer_entries(text)
}

fn option_entries(value: &Value) -> Option<Vec<AskUserQuestionOption>> {
    let options = value.as_array()?;
    let mut out = Vec::new();
    for option in options {
        let record = option.as_object()?;
        let label = record.get("label")?.as_str()?.to_string();
        let description = record
            .get("description")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        out.push(AskUserQuestionOption { label, description });
    }
    Some(out)
}

/// Questions from call JSON; `None` when pairing with answers would be ambiguous.
pub fn question_entries(args_raw: &str) -> Option<Vec<AskUserQuestionItem>> {
    let parsed = parse_json(args_raw)?;
    let questions = parsed.get("questions")?.as_array()?;
    if questions.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    let mut ids = BTreeSet::new();
    for question in questions {
        let record = question.as_object()?;
        let id = record.get("id")?.as_str()?.to_string();
        let question_text = record.get("question")?.as_str()?.to_string();
        if !ids.insert(id.clone()) {
            return None;
        }
        let options = record.get("options").and_then(option_entries);
        out.push(AskUserQuestionItem {
            id,
            question: question_text,
            header: record
                .get("header")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned),
            detail: record
                .get("detail")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned),
            options,
            multi_select: record.get("multi_select").and_then(Value::as_bool),
        });
    }
    Some(out)
}

fn pair_answers(
    questions: &[AskUserQuestionItem],
    answers: &[AskUserQuestionAnswerItem],
) -> Option<Vec<AnsweredQuestionCardItem>> {
    if questions.len() != answers.len() {
        return None;
    }
    let mut by_id = BTreeMap::new();
    for answer in answers {
        if by_id.insert(answer.id.clone(), answer).is_some() {
            return None;
        }
    }
    let mut paired = Vec::new();
    for question in questions {
        let answer = by_id.get(&question.id)?;
        let mut visible = answer.selected.clone();
        if let Some(custom) = &answer.custom {
            if !custom.is_empty() {
                visible.push(custom.clone());
            }
        }
        paired.push(AnsweredQuestionCardItem {
            id: question.id.clone(),
            question: question.question.clone(),
            answers: visible,
        });
    }
    Some(paired)
}

/// Answer summary, transcript content, and panel material from one recorded answer batch.
pub fn answered_presentation(
    questions: Option<&[AskUserQuestionItem]>,
    answers: &[AskUserQuestionAnswerItem],
    t: &TranslateFn<'_>,
) -> AnswerPresentation {
    let answered = answers
        .iter()
        .filter(|answer| {
            !answer.selected.is_empty() || answer.custom.as_deref().unwrap_or_default() != ""
        })
        .count();
    let paired = questions.and_then(|questions| pair_answers(questions, answers));
    let summary = trp(
        t,
        "ask.answered",
        &[
            ("answered", answered.to_string()),
            ("total", answers.len().to_string()),
        ],
    );
    let transcript = paired.clone().map(|paired| AskQuestionCardModel::Answered {
        questions: paired,
        skipped_label: tr(t, "ask.skipped"),
    });
    let record = match (paired, questions) {
        (Some(_), Some(questions)) => Some(UserQuestionRecord {
            questions: questions.to_vec(),
            answers: answers.to_vec(),
        }),
        _ => None,
    };
    AnswerPresentation {
        summary,
        transcript,
        record,
    }
}

/// Best-effort answered-count summary when strict transcript pairing fails.
pub fn answered_summary(text: &str, t: &TranslateFn<'_>) -> Option<String> {
    let parsed = parse_json(text)?;
    let answers = parsed.get("answers")?.as_array()?;
    if !answers.iter().all(Value::is_object) {
        return None;
    }
    let answered = answers
        .iter()
        .filter(|answer| {
            answer
                .get("selected")
                .and_then(Value::as_array)
                .is_some_and(|selected| !selected.is_empty())
                || answer
                    .get("custom")
                    .and_then(Value::as_str)
                    .is_some_and(|custom| !custom.is_empty())
        })
        .count();
    Some(trp(
        t,
        "ask.answered",
        &[
            ("answered", answered.to_string()),
            ("total", answers.len().to_string()),
        ],
    ))
}

/// Whether a successful tool result records a still-answerable timed question.
pub fn is_pending_result(text: &str) -> bool {
    parse_json(text).is_some_and(|parsed| {
        parsed.get("pending").and_then(Value::as_bool) == Some(true)
            && parsed.get("callId").and_then(Value::as_str).is_some()
    })
}

/// Projection facts consumed by the pure ask-question row state machine.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AskQuestionInputs {
    /// Whether the durable user-question projection still accepts answers.
    pub answerable: bool,
    /// Answers settled through the projection, including an empty close batch.
    pub settled_answers: Option<Vec<AskUserQuestionAnswerItem>>,
    /// Queued reply message retained in the inbox projection.
    pub queued_reply: Option<Value>,
}

/// Locale-neutral row action selected by the state machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskRowAction {
    Reopen,
    Review,
    DisabledReview,
}

/// Pure ask-question row state after applying all recorded lifecycle branches.
#[derive(Clone, Debug, PartialEq)]
pub struct AskQuestionRowModel {
    pub summary: String,
    pub state: ToolRowState,
    pub transcript: Option<AskQuestionCardModel>,
    pub body_raw: Option<String>,
    pub output: Option<String>,
    pub action: Option<AskRowAction>,
    pub action_label: Option<String>,
}

fn unanswered_transcript(
    questions: Option<Vec<AskUserQuestionItem>>,
    verdict: String,
) -> Option<AskQuestionCardModel> {
    questions.map(|questions| AskQuestionCardModel::Unanswered {
        questions: questions
            .into_iter()
            .map(|question| UnansweredQuestionCardItem {
                id: question.id,
                question: question.question,
            })
            .collect(),
        verdict,
    })
}

/// Apply the full pending/answered/cancelled/interrupted question state machine.
///
/// Projection subscriptions and panel callbacks remain outside this pure model;
/// `inputs` carries their current facts exactly as the React component received
/// them through hooks.
pub fn ask_question_row_model(
    call_id: &str,
    tool_name: &str,
    block: &ToolCallBlock,
    inputs: &AskQuestionInputs,
    t: &TranslateFn<'_>,
) -> AskQuestionRowModel {
    let model = tool_row_model(tool_name, block, None, None, None);
    let code = block
        .result()
        .and_then(|result| result.error.as_ref())
        .map(|error| error.code.as_str());
    let args_raw = model.body_raw.clone().unwrap_or_default();
    let mut summary = model.summary.clone();
    let mut state = model.state;
    let mut transcript = None;
    let mut action = None;
    let mut action_label = tr(t, "ask.reopen");
    if code == Some("ASK_CANCELLED") {
        summary = tr(t, "ask.cancelled");
        state = ToolRowState::Ok;
        transcript =
            unanswered_transcript(question_entries(&args_raw), tr(t, "ask.cancelledDetail"));
    } else if code == Some("ASK_ABORTED") {
        summary = tr(t, "ask.interrupted");
        state = ToolRowState::Stopped;
        transcript =
            unanswered_transcript(question_entries(&args_raw), tr(t, "ask.interruptedDetail"));
    } else if model.state == ToolRowState::Running {
        summary = tr(t, "ask.waiting");
        if inputs.answerable {
            action = Some(AskRowAction::Reopen);
        }
    } else if code == Some("TOOL_OUTCOME_UNKNOWN")
        && (inputs.answerable || inputs.settled_answers.is_some())
    {
        state = ToolRowState::Ok;
        let questions = question_entries(&args_raw);
        if inputs.answerable {
            summary = tr(t, "ask.pending");
            transcript = unanswered_transcript(questions, tr(t, "ask.pendingDetail"));
            action = Some(AskRowAction::Reopen);
        } else if inputs.settled_answers.as_ref().is_some_and(Vec::is_empty) {
            summary = tr(t, "ask.closed");
            transcript = unanswered_transcript(questions, tr(t, "ask.closedDetail"));
        } else if let Some(answers) = &inputs.settled_answers {
            let presentation = answered_presentation(questions.as_deref(), answers, t);
            summary = presentation.summary;
            transcript = presentation.transcript;
            if presentation.record.is_some() {
                action = Some(AskRowAction::Review);
                action_label = tr(t, "ask.review");
            }
        }
    } else if block.is_result() && model.state == ToolRowState::Ok {
        if let Some(result) = block.result() {
            if let Some(text) = single_result_text(result) {
                let questions = question_entries(&args_raw);
                let pending = is_pending_result(text);
                if pending && inputs.answerable {
                    summary = tr(t, "ask.pending");
                    transcript = unanswered_transcript(questions, tr(t, "ask.pendingDetail"));
                    action = Some(AskRowAction::Reopen);
                } else if pending && inputs.settled_answers.as_ref().is_none_or(Vec::is_empty) {
                    summary = tr(t, "ask.closed");
                    transcript = unanswered_transcript(questions, tr(t, "ask.closedDetail"));
                } else {
                    let answers = inputs
                        .settled_answers
                        .clone()
                        .or_else(|| answer_entries(text));
                    let presentation = answers
                        .as_deref()
                        .map(|answers| answered_presentation(questions.as_deref(), answers, t));
                    summary = presentation
                        .as_ref()
                        .map(|presentation| presentation.summary.clone())
                        .or_else(|| answered_summary(text, t))
                        .unwrap_or(summary);
                    transcript = presentation
                        .as_ref()
                        .and_then(|presentation| presentation.transcript.clone());
                    if inputs.settled_answers.is_some() {
                        if presentation
                            .as_ref()
                            .and_then(|presentation| presentation.record.clone())
                            .is_some()
                        {
                            action = Some(AskRowAction::Review);
                            action_label = tr(t, "ask.review");
                        }
                    }
                }
            }
        }
    }
    if inputs.answerable && inputs.queued_reply.is_some() && action == Some(AskRowAction::Reopen) {
        if let Some(queued) = &inputs.queued_reply {
            if let Some(answers) = queued_answer_entries(queued, call_id) {
                let presentation =
                    answered_presentation(question_entries(&args_raw).as_deref(), &answers, t);
                if presentation.record.is_some() {
                    summary = presentation.summary;
                    transcript = presentation.transcript;
                    action = Some(AskRowAction::DisabledReview);
                    action_label = tr(t, "ask.review");
                }
            }
        }
    }
    let has_transcript = transcript.is_some();
    AskQuestionRowModel {
        summary,
        state,
        transcript,
        body_raw: if has_transcript { None } else { model.body_raw },
        output: if has_transcript { None } else { model.output },
        action,
        action_label: if action.is_some() {
            Some(action_label)
        } else {
            None
        },
    }
}
