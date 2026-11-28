//! Verbatim model-visible schema and copy shared by the legacy and timed tool
//! definitions.
//!
//! Every string and schema shape here is wire-visible: the model reads the
//! description and parameter schema, and the `userQuestions` projection reads
//! parameter presence out of logged request headers. They are pinned verbatim
//! from the TypeScript oracle and must not drift.

use dsh_prelude::serde_json::{Value, json};

/// Model-facing meaning of a skipped answer item, shared by the blocking and
/// timed descriptions (`skippedAnswerGuidance` in the oracle).
pub const SKIPPED_ANSWER_GUIDANCE: &str = "An answer item with empty selected and no custom means the user skipped that question: continue without it, do not ask it again, and do not treat the skip as permission.";

/// Instruction the pending result carries in its `message` field. It is a
/// field of the result value rather than prose beside it because the recorded
/// result text is read back as one JSON object: the `userQuestions` projection
/// decides from it that the call stays answerable, and the Client question row
/// decides from it that the recorded result is the timeout, not an answer
/// batch.
pub const PENDING_NOTICE: &str = "No answer batch arrived before the timeout. This is pending, not a skipped answer. Continue useful independent work. The user can still answer; their reply will be a user message identified as answer_to_pending_question with this callId and the original questions. Do not treat this as permission.";

/// Parameter the timed tool adds to the schema
/// (`TIMED_WAIT_PARAMETER = 'timeout'` in `@deepseek-ai/dsh-user-questions`).
/// The `userQuestions` projection reads this parameter's presence out of the
/// logged request header to tell a timed call from a legacy one.
pub const TIMED_WAIT_PARAMETER: &str = "timeout";

/// Maximum accepted timeout in seconds, matching the oracle's
/// `z.number().step(1).min(1).max(2_147_483)` config and argument validation.
pub const MAX_TIMEOUT_SECONDS: i64 = 2_147_483;

/// The shared `questions` array item properties, identical between the legacy
/// and timed schemas. The oracle shares these fields deliberately (the jscpd
/// suppression in `timed.ts` documents the intent).
fn question_item_properties() -> Value {
    json!({
        "id": { "type": "string", "required": true, "description": "Stable id for this question; echoed in the answer." },
        "question": { "type": "string", "required": true, "description": "The specific question to ask the user." },
        "header": {
            "type": "string",
            "description": "Optional short heading for the question, such as \"Confirm\" or \"Choose Mode\".",
        },
        "options": {
            "type": "array",
            "description": "Optional choices to show the user. If you recommend one, put it first and append \"(Recommended)\" to that label.",
            "items": {
                "type": "object",
                "additionalProperties": true,
                "properties": {
                    "label": { "type": "string", "required": true, "description": "Short user-facing option label." },
                    "description": { "type": "string", "description": "One sentence explaining the tradeoff or impact." },
                },
            },
        },
        "multi_select": {
            "type": "boolean",
            "description": "Whether the user may select more than one option. Defaults to false.",
        },
    })
}

/// Build the `questions` parameter entry shared by both tool modes; only the
/// array description differs (`'before continuing'` in the legacy schema).
pub fn questions_parameter(array_description: &str) -> Value {
    json!({
        "type": "array",
        "required": true,
        "description": array_description,
        "items": {
            "type": "object",
            "additionalProperties": true,
            "properties": question_item_properties(),
        },
    })
}

/// Answer item schema shared by the legacy output and the timed output's
/// answered branch. `with_descriptions` selects the timed variant, which
/// carries per-property descriptions the legacy output omits.
fn answer_item_schema(with_descriptions: bool) -> Value {
    if with_descriptions {
        json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "id": { "type": "string", "required": true, "description": "Stable question id echoed from the request." },
                "selected": {
                    "type": "array",
                    "required": true,
                    "items": { "type": "string" },
                    "description": "Selected option labels. Empty with no custom means the user explicitly skipped this question.",
                },
                "custom": { "type": "string", "description": "Optional free-form answer; omitted for a skipped question." },
            },
        })
    } else {
        json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "id": { "type": "string", "required": true },
                "selected": { "type": "array", "required": true, "items": { "type": "string" } },
                "custom": { "type": "string" },
            },
        })
    }
}

/// Legacy output schema: `{ answers: [...] }`.
pub fn legacy_output_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "answers": {
                "type": "array",
                "required": true,
                "items": answer_item_schema(false),
            },
        },
    })
}

/// Timed output schema: `oneOf` the pending shape and the answered shape.
pub fn timed_output_schema() -> Value {
    json!({
        "oneOf": [
            {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "pending": {
                        "type": "boolean",
                        "enum": [true],
                        "required": true,
                        "description": "True when the foreground wait expired before the user submitted an answer batch. The questions remain answerable; this is not a skipped answer.",
                    },
                    "callId": { "type": "string", "required": true, "description": "Tool call whose unanswered questions remain pending." },
                    "message": {
                        "type": "string",
                        "required": true,
                        "description": "How to continue while the questions stay answerable.",
                    },
                },
            },
            {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "answers": {
                        "type": "array",
                        "required": true,
                        "description": "Submitted answer batch with one item per question. A skipped question has empty selected and no custom; unlike pending, the user has completed the batch.",
                        "items": answer_item_schema(true),
                    },
                },
            },
        ],
    })
}
