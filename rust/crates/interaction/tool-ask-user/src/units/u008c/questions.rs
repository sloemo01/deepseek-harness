//! Translation between the model-facing tool schema and the user-questions
//! service request, plus the argument validation both tool modes perform.
//!
//! Field ownership does not change in translation: the tool copies the
//! model's snake_case arguments into the service's camelCase question items
//! one-to-one, omitting optional fields exactly when the model omitted them,
//! and copies service-owned answer arrays into a detached model-facing result.

use dsh_prelude::serde::Deserialize;
use dsh_prelude::serde_json::{self, Value};

use super::facade::{
    AgentHandle, AskUserQuestionAnswer, AskUserQuestionAnswerItem, AskUserQuestionItem,
    AskUserQuestionOption, AskUserQuestionRequest, CancellationToken, ToolArgsError, ToolError,
    ToolExecution,
};
use super::schema::MAX_TIMEOUT_SECONDS;

/// One question in tool-schema form (`ToolQuestion` in `timed.ts`).
#[derive(Clone, Debug, Deserialize)]
pub struct ToolQuestion {
    /// Stable id for this question; echoed in the answer.
    pub id: String,
    /// The specific question to ask the user.
    pub question: String,
    /// Optional short heading for the question.
    pub header: Option<String>,
    /// Optional choices to show the user.
    pub options: Option<Vec<ToolQuestionOption>>,
    /// Whether the user may select more than one option.
    pub multi_select: Option<bool>,
}

/// One option in tool-schema form.
#[derive(Clone, Debug, Deserialize)]
pub struct ToolQuestionOption {
    /// Short user-facing option label.
    pub label: String,
    /// One sentence explaining the tradeoff or impact.
    pub description: Option<String>,
}

/// Model-facing answer payload (`ToolAnswerResult` in the oracle).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolAnswerResult {
    /// One answer item per question.
    pub answers: Vec<ToolAnswerItem>,
}

/// One model-facing answer item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolAnswerItem {
    /// Stable question id echoed from the request.
    pub id: String,
    /// Selected option labels.
    pub selected: Vec<String>,
    /// Optional free-form answer; omitted for a skipped question.
    pub custom: Option<String>,
}

impl ToolAnswerResult {
    /// Serialize into the result value shape the output schema declares:
    /// `custom` is absent rather than null when the user gave no free-form
    /// answer, matching the oracle's conditional spread.
    pub fn to_value(&self) -> Value {
        let answers: Vec<Value> = self
            .answers
            .iter()
            .map(|answer| {
                let mut object = serde_json::Map::new();
                object.insert("id".to_string(), Value::String(answer.id.clone()));
                object.insert(
                    "selected".to_string(),
                    Value::Array(
                        answer
                            .selected
                            .iter()
                            .map(|label| Value::String(label.clone()))
                            .collect(),
                    ),
                );
                if let Some(custom) = &answer.custom {
                    object.insert("custom".to_string(), Value::String(custom.clone()));
                }
                Value::Object(object)
            })
            .collect();
        let mut result = serde_json::Map::new();
        result.insert("answers".to_string(), Value::Array(answers));
        Value::Object(result)
    }
}

/// Extract the `questions` argument array, mirroring the shape the executor
/// has already validated against the parameter schema. Structural failures
/// surface as argument errors rather than panics because tool arguments are
/// model-controlled JSON at a trust boundary.
pub fn parse_questions(args: &Value) -> Result<Vec<ToolQuestion>, ToolError> {
    let questions = args
        .get("questions")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            ToolError::Args(ToolArgsError(vec![
                "questions must be an array".to_string(),
            ]))
        })?;
    questions
        .iter()
        .map(|question| {
            serde_json::from_value::<ToolQuestion>(question.clone()).map_err(|error| {
                ToolError::Args(ToolArgsError(vec![format!(
                    "invalid question item: {error}"
                )]))
            })
        })
        .collect()
}

/// Validate a timeout value in seconds: `-1` or a positive integer up to
/// `MAX_TIMEOUT_SECONDS` (`validateTimeout` in `timed.ts`).
pub fn validate_timeout(timeout: i64) -> Result<i64, ToolError> {
    if timeout != -1 && !(1..=MAX_TIMEOUT_SECONDS).contains(&timeout) {
        return Err(ToolError::Args(ToolArgsError(vec![
            "timeout must be -1 or a positive integer up to 2147483 seconds".to_string(),
        ])));
    }
    Ok(timeout)
}

/// Read the optional `timeout` argument as an integer. The oracle's
/// `Number.isInteger` check rejects non-integer JSON numbers; integral floats
/// are accepted because JSON carries one numeric type.
pub fn parse_timeout_arg(args: &Value) -> Result<Option<i64>, ToolError> {
    let Some(value) = args.get(TIMED_TIMEOUT_KEY) else {
        return Ok(None);
    };
    let timeout = if let Some(integer) = value.as_i64() {
        integer
    } else if let Some(float) = value.as_f64()
        && float.fract() == 0.0
        && float.abs() <= i64::MAX as f64
    {
        float as i64
    } else {
        return Err(ToolError::Args(ToolArgsError(vec![
            "timeout must be -1 or a positive integer up to 2147483 seconds".to_string(),
        ])));
    };
    Ok(Some(timeout))
}

/// Schema key of the timed wait argument; kept in step with
/// [`super::schema::TIMED_WAIT_PARAMETER`] without a circular import at
/// module scope.
const TIMED_TIMEOUT_KEY: &str = "timeout";

/// Reject duplicate question ids within one call (`validateQuestionIds`).
pub fn validate_question_ids(questions: &[ToolQuestion]) -> Result<(), ToolError> {
    let mut ids = std::collections::HashSet::new();
    for question in questions {
        if !ids.insert(question.id.as_str()) {
            let serialized =
                serde_json::to_string(&question.id).unwrap_or_else(|_| question.id.clone());
            return Err(ToolError::Args(ToolArgsError(vec![format!(
                "question id {serialized} must be unique within this call"
            )])));
        }
    }
    Ok(())
}

/// Translate the model schema into the service request without changing
/// ownership (`questionRequest` in `timed.ts`).
pub fn question_request(
    questions: &[ToolQuestion],
    agent: Option<AgentHandle>,
    signal: CancellationToken,
) -> AskUserQuestionRequest {
    AskUserQuestionRequest {
        questions: questions
            .iter()
            .map(|question| AskUserQuestionItem {
                id: question.id.clone(),
                question: question.question.clone(),
                header: question.header.clone(),
                options: question.options.as_ref().map(|options| {
                    options
                        .iter()
                        .map(|option| AskUserQuestionOption {
                            label: option.label.clone(),
                            description: option.description.clone(),
                        })
                        .collect()
                }),
                multi_select: question.multi_select,
            })
            .collect(),
        agent,
        signal,
        wait: None,
    }
}

/// Copy service-owned answer arrays into the model-facing result
/// (`answerResult` in `timed.ts`). The copy detaches the payload from the
/// service's ownership exactly as the oracle's spreads do.
pub fn answer_result(result: AskUserQuestionAnswer) -> ToolAnswerResult {
    ToolAnswerResult {
        answers: result
            .answers
            .into_iter()
            .map(|answer: AskUserQuestionAnswerItem| ToolAnswerItem {
                id: answer.id,
                selected: answer.selected,
                custom: answer.custom,
            })
            .collect(),
    }
}

/// The execution fields the translation reads, mirroring the oracle's
/// `Pick<ToolExecution, 'agent' | 'signal'>`.
pub fn execution_parts(exec: &ToolExecution) -> (Option<AgentHandle>, CancellationToken) {
    (exec.agent.clone(), exec.signal.clone())
}
