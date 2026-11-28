//! The blocking legacy `ask_user_question` tool definition (the oracle's
//! `index.ts` default mode).
//!
//! The tool pauses until a UI provider returns a human answer, then feeds
//! that answer back into the agent loop as an ordinary tool result. Unlike
//! the timed mode it carries no foreground wait and no pending outcome.

use std::sync::Arc;

use dsh_prelude::serde_json::json;

use super::facade::{ToolDefinition, ToolError, UserQuestions, render_json};
use super::questions::{answer_result, execution_parts, parse_questions, question_request};
use super::schema::{SKIPPED_ANSWER_GUIDANCE, legacy_output_schema, questions_parameter};

/// Model-facing description of the legacy tool: the fixed lead plus the
/// shared skipped-answer guidance, concatenated exactly as the oracle does.
pub fn legacy_description() -> String {
    format!(
        "Ask the user a concise question when you need confirmation, a choice, or missing information before proceeding. {SKIPPED_ANSWER_GUIDANCE}"
    )
}

/// Build the legacy tool definition bound to a user-questions service.
///
/// The service is captured by the execute closure because in the oracle the
/// closure reads `ctx.userQuestions` from the registration-time context; the
/// capability binding is fixed at registration for the life of the plugin.
pub fn legacy_tool_definition(user_questions: Arc<dyn UserQuestions>) -> ToolDefinition {
    let parameters = json!({
        "questions": questions_parameter("Questions to ask the user before continuing."),
    });
    ToolDefinition {
        name: "ask_user_question",
        description: legacy_description(),
        parameters,
        output_schema: legacy_output_schema(),
        render: render_json,
        execute: Arc::new(move |args, exec| {
            let user_questions = Arc::clone(&user_questions);
            let (agent, signal) = execution_parts(exec);
            Box::pin(async move {
                let questions = parse_questions(&args)?;
                let request = question_request(&questions, agent, signal);
                // The legacy request is unkeyed: unlike the timed tool's
                // indefinite form it carries no `wait` metadata.
                let result = user_questions
                    .ask(request)
                    .await
                    .map_err(ToolError::Service)?;
                Ok(answer_result(result).to_value())
            })
        }),
    }
}
