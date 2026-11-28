//! Platform-neutral `ask_user_question` row derivation.
//!
//! This is the exact validation, pairing, and settlement state machine of
//! `ask-question-row.tsx`. Projection subscription and panel presentation are
//! narrow host facades: render code supplies already-projected snapshots and
//! interprets [`AskRowAction`]; neither React nor GPUI enters this module.

use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use dsh_prelude::serde_json::{self, Value};

use super::super::u127a::{ToolCallBlock, single_result_text, tool_row_model};
use crate::units::u127a::ToolRowState;

/// Conversation translator facade. Keys and interpolation arguments are the
/// exact TypeScript locale keys; plural/select resolution belongs to locale.
pub type ConversationTranslate = Rc<dyn Fn(&str, &BTreeMap<String, String>) -> String>;

/// Invoke the translator without interpolation arguments.
pub fn translate(t: &ConversationTranslate, key: &str) -> String {
    t(key, &BTreeMap::new())
}

fn translate_count(t: &ConversationTranslate, key: &str, answered: usize, total: usize) -> String {
    let mut args = BTreeMap::new();
    args.insert("answered".into(), answered.to_string());
    args.insert("total".into(), total.to_string());
    t(key, &args)
}

/// One question choice exactly as serialized by the user-questions tool.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AskUserQuestionOption {
    /// Visible choice label.
    pub label: String,
    /// Optional explanatory copy.
    pub description: Option<String>,
}

/// One question in a batch.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AskUserQuestionItem {
    /// Stable question id echoed by answers.
    pub id: String,
    /// Question text.
    pub question: String,
    /// Optional compact header.
    pub header: Option<String>,
    /// Optional detail text.
    pub detail: Option<String>,
    /// Optional presented choices.
    pub options: Option<Vec<AskUserQuestionOption>>,
    /// Multi-select flag (`multi_select` on the wire).
    pub multi_select: Option<bool>,
}

/// One recorded answer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AskUserQuestionAnswerItem {
    /// Stable question id.
    pub id: String,
    /// Selected visible labels.
    pub selected: Vec<String>,
    /// Optional custom answer text.
    pub custom: Option<String>,
}

/// Read-only panel material: the exact question and answer batches.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UserQuestionRecord {
    /// Validated questions.
    pub questions: Vec<AskUserQuestionItem>,
    /// Validated answers.
    pub answers: Vec<AskUserQuestionAnswerItem>,
}

/// One paired question and its visible answer lines.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AnsweredQuestion {
    /// Stable question id.
    pub id: String,
    /// Question text.
    pub question: String,
    /// Selected labels followed by non-empty custom text.
    pub answers: Vec<String>,
}

/// Transcript card material owned by the row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AskQuestionCardModel {
    /// Questions that received no answers, plus the settlement verdict.
    Unanswered {
        /// Original questions.
        questions: Vec<AskUserQuestionItem>,
        /// Localized settlement detail.
        verdict: String,
    },
    /// Questions paired with answer lines.
    Answered {
        /// Paired transcript rows.
        questions: Vec<AnsweredQuestion>,
        /// Localized skipped marker.
        skipped_label: String,
    },
}

/// Everything a recorded answer batch puts on its row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AnswerPresentation {
    /// Collapsed-row answered count.
    pub summary: String,
    /// Strictly paired transcript card; absent when pairing is ambiguous.
    pub transcript: Option<AskQuestionCardModel>,
    /// Read-only panel material; absent whenever transcript pairing is absent.
    pub record: Option<UserQuestionRecord>,
}

fn is_record(value: &Value) -> bool {
    value.as_object().is_some()
}

fn parse_json(text: &str) -> Option<Value> {
    serde_json::from_str(text).ok()
}

/// Answer records from result JSON; `None` when the result is malformed.
pub fn answer_entries(text: &str) -> Option<Vec<AskUserQuestionAnswerItem>> {
    let parsed = parse_json(text)?;
    let answers = parsed.get("answers")?.as_array()?;
    let mut entries = Vec::new();
    for answer in answers {
        let object = answer.as_object()?;
        let id = object.get("id")?.as_str()?.to_string();
        let selected = object
            .get("selected")?
            .as_array()?
            .iter()
            .map(|item| item.as_str().map(str::to_string))
            .collect::<Option<Vec<_>>>()?;
        let custom = match object.get("custom") {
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
    let content = message.get("content")?.as_array()?;
    let content = content.first()?;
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

/// One question's choices; absent when any entry is malformed.
pub fn option_entries(value: &Value) -> Option<Vec<AskUserQuestionOption>> {
    let array = value.as_array()?;
    let mut options = Vec::new();
    for option in array {
        let object = option.as_object()?;
        let label = object.get("label")?.as_str()?.to_string();
        let description = match object.get("description") {
            None => None,
            Some(value) => value.as_str().map(str::to_string),
        };
        options.push(AskUserQuestionOption { label, description });
    }
    Some(options)
}

/// Questions from call JSON; `None` when strict answer pairing would be
/// ambiguous. Optional presentation fields are dropped individually when
/// malformed, matching the TypeScript validator.
pub fn question_entries(args_raw: &str) -> Option<Vec<AskUserQuestionItem>> {
    let parsed = parse_json(args_raw)?;
    let questions = parsed.get("questions")?.as_array()?;
    if questions.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    let mut ids = HashSet::new();
    for question in questions {
        let object = question.as_object()?;
        let id = object.get("id")?.as_str()?.to_string();
        let text = object.get("question")?.as_str()?.to_string();
        if !ids.insert(id.clone()) {
            return None;
        }
        let header = object
            .get("header")
            .and_then(Value::as_str)
            .map(str::to_string);
        let detail = object
            .get("detail")
            .and_then(Value::as_str)
            .map(str::to_string);
        let options = object.get("options").and_then(option_entries);
        let multi_select = object.get("multi_select").and_then(Value::as_bool);
        out.push(AskUserQuestionItem {
            id,
            question: text,
            header,
            detail,
            options,
            multi_select,
        });
    }
    Some(out)
}

/// Pair questions with result entries by their echoed stable ids.
pub fn pair_answers(
    questions: &[AskUserQuestionItem],
    answers: &[AskUserQuestionAnswerItem],
) -> Option<Vec<AnsweredQuestion>> {
    if questions.len() != answers.len() {
        return None;
    }
    let mut paired = Vec::new();
    let mut seen = HashSet::new();
    for answer in answers {
        if !seen.insert(answer.id.as_str()) {
            return None;
        }
    }
    for question in questions {
        let answer = answers.iter().find(|answer| answer.id == question.id)?;
        let mut lines = answer.selected.clone();
        if answer
            .custom
            .as_deref()
            .is_some_and(|custom| !custom.is_empty())
        {
            lines.push(answer.custom.clone().unwrap_or_default());
        }
        paired.push(AnsweredQuestion {
            id: question.id.clone(),
            question: question.question.clone(),
            answers: lines,
        });
    }
    Some(paired)
}

/// Answer summary, transcript content, and panel material from one recorded
/// answer batch.
pub fn answered_presentation(
    questions: Option<&[AskUserQuestionItem]>,
    answers: &[AskUserQuestionAnswerItem],
    t: &ConversationTranslate,
) -> AnswerPresentation {
    let answered = answers
        .iter()
        .filter(|answer| {
            !answer.selected.is_empty()
                || answer
                    .custom
                    .as_deref()
                    .is_some_and(|custom| !custom.is_empty())
        })
        .count();
    let paired = questions.and_then(|questions| pair_answers(questions, answers));
    AnswerPresentation {
        summary: translate_count(t, "ask.answered", answered, answers.len()),
        transcript: paired
            .clone()
            .map(|questions| AskQuestionCardModel::Answered {
                questions,
                skipped_label: translate(t, "ask.skipped"),
            }),
        record: match (paired, questions) {
            (Some(_), Some(questions)) => Some(UserQuestionRecord {
                questions: questions.to_vec(),
                answers: answers.to_vec(),
            }),
            _ => None,
        },
    }
}

/// Best-effort answered-count summary when strict transcript pairing fails.
pub fn answered_summary(text: &str, t: &ConversationTranslate) -> Option<String> {
    let parsed = parse_json(text)?;
    let answers = parsed.get("answers")?.as_array()?;
    if !answers.iter().all(is_record) {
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
    Some(translate_count(t, "ask.answered", answered, answers.len()))
}

/// Whether a successful result records a still-answerable timed question.
pub fn is_pending_result(text: &str) -> bool {
    parse_json(text).is_some_and(|parsed| {
        parsed.get("pending") == Some(&Value::Bool(true))
            && parsed.get("callId").and_then(Value::as_str).is_some()
    })
}

/// Whether one durable inbox message is this call's submitted user-question reply.
pub fn queued_reply_matches(message: &Value, call_id: &str) -> bool {
    message.get("source").is_some_and(|source| {
        source.get("kind").and_then(Value::as_str) == Some("user-question-reply")
            && source.get("callId").and_then(Value::as_str) == Some(call_id)
    })
}

/// Select the durable queued reply exactly as the row's inbox projection does:
/// `next-step` wins because it is earlier in admission order, then `next-turn`.
pub fn select_queued_reply<'a>(
    next_step: &'a [Value],
    next_turn: &'a [Value],
    call_id: &str,
) -> Option<&'a Value> {
    next_step
        .iter()
        .find(|message| queued_reply_matches(message, call_id))
        .or_else(|| {
            next_turn
                .iter()
                .find(|message| queued_reply_matches(message, call_id))
        })
}

/// Settled projection row for a timed user question.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SettledQuestionProjection {
    /// Tool call id.
    pub call_id: String,
    /// Durable answer batch; an empty batch records timeout/closure.
    pub answers: Vec<AskUserQuestionAnswerItem>,
}

/// Projected facts consumed by the row. `answerable` is the exact result of
/// `userQuestions.active.some(row => row.callId === callId)`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AskQuestionProjectionSnapshot {
    /// Whether the durable projection still accepts an answer.
    pub answerable: bool,
    /// Settled row for this call, when present.
    pub settled: Option<SettledQuestionProjection>,
    /// Queued durable inbox reply message, when present.
    pub queued_reply: Option<Value>,
}

/// Row panel action selected by the state machine.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AskRowAction {
    /// Reopen the live answer panel.
    Reopen,
    /// Open the read-only review panel.
    Review,
    /// Show this row's queued read-only transcript; the panel is intentionally absent.
    QueuedReview,
}

/// Platform-neutral ask row presentation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AskQuestionRowModel {
    /// Collapsed summary.
    pub summary: String,
    /// Effective lifecycle state after question-specific settlement mapping.
    pub state: ToolRowState,
    /// Optional transcript card.
    pub transcript: Option<AskQuestionCardModel>,
    /// Optional panel action.
    pub action: Option<AskRowAction>,
    /// Label key already resolved for the action.
    pub action_label: Option<String>,
    /// Whether generic input/output stays visible (no transcript).
    pub generic_body: bool,
}

/// Derive the pending/answered/cancelled/interrupted row exactly as the React
/// component does, with projection reads already performed by the host.
pub fn ask_question_row_model(
    call_id: &str,
    tool_name: &str,
    block: &ToolCallBlock,
    projection: &AskQuestionProjectionSnapshot,
    t: &ConversationTranslate,
) -> AskQuestionRowModel {
    let model = tool_row_model(tool_name, block, None, None, None);
    let code = match block {
        ToolCallBlock::Result(result) => result.error.as_ref().map(|error| error.code.as_str()),
        ToolCallBlock::Running(_) => None,
    };
    let args_raw = model.body_raw.as_deref().unwrap_or("");
    let mut summary = model.summary.clone();
    let mut state = model.state;
    let mut transcript = None;
    let mut action = None;
    let mut action_label = translate(t, "ask.reopen");

    if code == Some("ASK_CANCELLED") {
        summary = translate(t, "ask.cancelled");
        state = ToolRowState::Ok;
        if let Some(questions) = question_entries(args_raw) {
            transcript = Some(AskQuestionCardModel::Unanswered {
                questions,
                verdict: translate(t, "ask.cancelledDetail"),
            });
        }
    } else if code == Some("ASK_ABORTED") {
        summary = translate(t, "ask.interrupted");
        state = ToolRowState::Stopped;
        if let Some(questions) = question_entries(args_raw) {
            transcript = Some(AskQuestionCardModel::Unanswered {
                questions,
                verdict: translate(t, "ask.interruptedDetail"),
            });
        }
    } else if model.state == ToolRowState::Running {
        summary = translate(t, "ask.waiting");
        if projection.answerable {
            action = Some(AskRowAction::Reopen);
        }
    } else if code == Some("TOOL_OUTCOME_UNKNOWN")
        && (projection.answerable || projection.settled.is_some())
    {
        state = ToolRowState::Ok;
        let questions = question_entries(args_raw);
        if projection.answerable {
            summary = translate(t, "ask.pending");
            if let Some(questions) = questions.clone() {
                transcript = Some(AskQuestionCardModel::Unanswered {
                    questions,
                    verdict: translate(t, "ask.pendingDetail"),
                });
            }
            action = Some(AskRowAction::Reopen);
        } else if projection
            .settled
            .as_ref()
            .is_some_and(|settled| settled.answers.is_empty())
        {
            summary = translate(t, "ask.closed");
            if let Some(questions) = questions {
                transcript = Some(AskQuestionCardModel::Unanswered {
                    questions,
                    verdict: translate(t, "ask.closedDetail"),
                });
            }
        } else if let Some(settled) = &projection.settled {
            let presentation = answered_presentation(questions.as_deref(), &settled.answers, t);
            summary = presentation.summary;
            transcript = presentation.transcript;
            if presentation.record.is_some() {
                action = Some(AskRowAction::Review);
                action_label = translate(t, "ask.review");
            }
        }
    } else if let ToolCallBlock::Result(result) = block
        && model.state == ToolRowState::Ok
    {
        if let Some(text) = single_result_text(result) {
            let questions = question_entries(args_raw);
            let pending = is_pending_result(text);
            if pending && projection.answerable {
                summary = translate(t, "ask.pending");
                if let Some(questions) = questions.clone() {
                    transcript = Some(AskQuestionCardModel::Unanswered {
                        questions,
                        verdict: translate(t, "ask.pendingDetail"),
                    });
                }
                action = Some(AskRowAction::Reopen);
            } else if pending
                && projection
                    .settled
                    .as_ref()
                    .is_none_or(|settled| settled.answers.is_empty())
            {
                summary = translate(t, "ask.closed");
                if let Some(questions) = questions {
                    transcript = Some(AskQuestionCardModel::Unanswered {
                        questions,
                        verdict: translate(t, "ask.closedDetail"),
                    });
                }
            } else {
                let answers = projection
                    .settled
                    .as_ref()
                    .map(|settled| settled.answers.clone())
                    .or_else(|| answer_entries(text));
                let presentation = answers
                    .as_deref()
                    .map(|answers| answered_presentation(questions.as_deref(), answers, t));
                summary = presentation
                    .as_ref()
                    .map(|presentation| presentation.summary.clone())
                    .or_else(|| answered_summary(text, t))
                    .unwrap_or_else(|| model.summary.clone());
                transcript = presentation
                    .as_ref()
                    .and_then(|presentation| presentation.transcript.clone());
                let record = if projection.settled.is_none() {
                    None
                } else {
                    presentation
                        .as_ref()
                        .and_then(|presentation| presentation.record.clone())
                };
                if record.is_some() {
                    action = Some(AskRowAction::Review);
                    action_label = translate(t, "ask.review");
                }
            }
        }
    }

    if projection.answerable
        && projection.queued_reply.is_some()
        && action == Some(AskRowAction::Reopen)
        && let Some(queued) = projection.queued_reply.as_ref()
        && let Some(answers) = queued_answer_entries(queued, call_id)
    {
        let presentation =
            answered_presentation(question_entries(args_raw).as_deref(), &answers, t);
        if presentation.record.is_some() {
            summary = presentation.summary;
            transcript = presentation.transcript;
            action = Some(AskRowAction::QueuedReview);
            action_label = translate(t, "ask.review");
        }
    }

    let generic_body = transcript.is_none();
    AskQuestionRowModel {
        summary,
        state,
        transcript,
        action,
        action_label: action.map(|_| action_label),
        generic_body,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn translator() -> ConversationTranslate {
        Rc::new(|key, args| {
            if key == "ask.answered" {
                format!("{}/{} answered", args["answered"], args["total"])
            } else {
                key.to_string()
            }
        })
    }

    #[test]
    fn questions_validate_ids_and_drop_bad_optional_fields() {
        let args = r#"{"questions":[{"id":"a","question":"Pick","multi_select":true,"options":[{"label":"One"}]}]}"#;
        let questions = question_entries(args).unwrap();
        assert_eq!(questions[0].id, "a");
        assert_eq!(questions[0].multi_select, Some(true));
        assert!(
            question_entries(
                r#"{"questions":[{"id":"a","question":"x"},{"id":"a","question":"y"}]}"#
            )
            .is_none()
        );
    }

    #[test]
    fn answers_pair_strictly_by_echoed_ids() {
        let args = r#"{"questions":[{"id":"a","question":"Pick"},{"id":"b","question":"Other"}]}"#;
        let questions = question_entries(args).unwrap();
        let answers = vec![
            AskUserQuestionAnswerItem {
                id: "b".into(),
                selected: vec!["B".into()],
                custom: None,
            },
            AskUserQuestionAnswerItem {
                id: "a".into(),
                selected: vec![],
                custom: Some("mine".into()),
            },
        ];
        let paired = pair_answers(&questions, &answers).unwrap();
        assert_eq!(paired[0].answers, vec!["mine"]);
        assert_eq!(paired[1].answers, vec!["B"]);
    }

    #[test]
    fn malformed_answer_batch_falls_back_to_count_only() {
        let text =
            r#"{"answers":[{"id":"a","selected":[],"custom":"x"},{"id":"b","selected":["y"]}]}"#;
        assert_eq!(
            answered_summary(text, &translator()).as_deref(),
            Some("2/2 answered")
        );
        assert!(answer_entries(r#"{"answers":[{"id":"a","selected":[1]}]}"#).is_none());
    }

    #[test]
    fn inbox_selection_prefers_next_step_and_matches_source_identity() {
        let next_turn =
            vec![serde_json::json!({"source":{"kind":"user-question-reply","callId":"c1"}})];
        assert!(select_queued_reply(&[], &next_turn, "c1").is_some());
        assert!(select_queued_reply(&[], &next_turn, "c2").is_none());
        let next_step = vec![
            serde_json::json!({"source":{"kind":"user-question-reply","callId":"c1"},"step":true}),
        ];
        assert_eq!(
            select_queued_reply(&next_step, &next_turn, "c1").unwrap()["step"],
            Value::Bool(true)
        );
    }
}
