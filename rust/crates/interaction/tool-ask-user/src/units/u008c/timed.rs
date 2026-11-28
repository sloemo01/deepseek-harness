//! The opt-in timed `ask_user_question` tool definition (the oracle's
//! `timed.ts`).
//!
//! Adds the `timeout` wait parameter to the schema. A finite wait that
//! expires returns a pending result whose `message` field instructs the model
//! how to continue while the questions stay answerable; `-1` selects the
//! indefinite form, which still keys the Client card by call id so the UI can
//! reopen a closed panel from the tool call.

use std::sync::Arc;

use dsh_prelude::serde_json::{Value, json};

use super::facade::{
    QuestionWait, TimedUserQuestionResult, ToolContextUnavailableError, ToolDefinition, ToolError,
    UserQuestions, render_json,
};
use super::questions::{
    answer_result, execution_parts, parse_questions, parse_timeout_arg, question_request,
    validate_question_ids, validate_timeout,
};
use super::schema::{
    PENDING_NOTICE, SKIPPED_ANSWER_GUIDANCE, TIMED_WAIT_PARAMETER, questions_parameter,
    timed_output_schema,
};

/// Model-facing description of the timed tool, verbatim oracle copy.
pub fn timed_description() -> String {
    format!(
        "Ask brief, direct, self-contained questions about missing information, preferences, or decisions. \
         Use user-facing terms; assume no knowledge of background work or internal names. \
         Use distinct stable question IDs. {SKIPPED_ANSWER_GUIDANCE} \
         A pending result instead means no answer batch arrived before the timeout and the user can still answer."
    )
}

/// Build the timed tool definition bound to a user-questions service and the
/// configured default foreground wait in seconds
/// (`registerTimedAskUser(ctx, timeout)` in the oracle).
///
/// The constructor-time validation mirrors the oracle: an invalid configured
/// default fails loudly at registration, before any model call can inherit it.
pub fn timed_tool_definition(
    user_questions: Arc<dyn UserQuestions>,
    default_timeout: i64,
) -> Result<ToolDefinition, ToolError> {
    let default_timeout = validate_timeout(default_timeout)?;
    let mut parameters = serde_json::Map::new();
    parameters.insert(
        "questions".to_string(),
        questions_parameter("Questions to ask the user."),
    );
    // The `userQuestions` projection reads this parameter's presence out of
    // the logged request header to tell a timed call from a legacy one.
    parameters.insert(
        TIMED_WAIT_PARAMETER.to_string(),
        json!({
            "type": "integer",
            "description": format!(
                "Wait seconds for the entire batch (default {default_timeout}); omit unless the user specifies a duration. Use -1 only when an answer is required before proceeding."
            ),
        }),
    );
    Ok(ToolDefinition {
        name: "ask_user_question",
        description: timed_description(),
        parameters: Value::Object(parameters),
        output_schema: timed_output_schema(),
        render: render_json,
        execute: Arc::new(move |args, exec| {
            let user_questions = Arc::clone(&user_questions);
            let (agent, signal) = execution_parts(exec);
            let call_id = exec.call_id.clone();
            Box::pin(async move {
                let timeout = match parse_timeout_arg(&args)? {
                    Some(timeout) => validate_timeout(timeout)?,
                    None => default_timeout,
                };
                let questions = parse_questions(&args)?;
                validate_question_ids(&questions)?;
                let mut request = question_request(&questions, agent.clone(), signal);
                if timeout != -1 {
                    let agent = agent.ok_or_else(|| {
                        ToolError::ContextUnavailable(ToolContextUnavailableError(
                            "timed questions require a live agent".to_string(),
                        ))
                    })?;
                    request.agent = Some(agent);
                    let result = user_questions
                        .ask_timed(request, call_id.clone(), timeout as u64 * 1000)
                        .await
                        .map_err(ToolError::Service)?;
                    return Ok(match result {
                        TimedUserQuestionResult::Pending { call_id } => json!({
                            "pending": true,
                            "callId": call_id.0,
                            "message": PENDING_NOTICE,
                        }),
                        TimedUserQuestionResult::Answered(answer) => {
                            answer_result(answer).to_value()
                        }
                    });
                }
                // `wait` without `timed`: this tool's indefinite form still
                // keys the Client card by call id, so the UI can reopen a
                // closed panel from the tool call. The legacy tool keeps its
                // unkeyed request.
                request.wait = Some(QuestionWait {
                    call_id,
                    timed: false,
                });
                let result = user_questions
                    .ask(request)
                    .await
                    .map_err(ToolError::Service)?;
                Ok(answer_result(result).to_value())
            })
        }),
    })
}
