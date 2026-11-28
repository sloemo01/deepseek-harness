//! Behavioral tests mirroring the oracle's observable semantics: schema copy,
//! validation rules, translation shape, and execute outcomes for both modes.

use std::sync::{Arc, Mutex};

use dsh_prelude::async_trait;
use dsh_prelude::serde_json::{Value, json};

use super::facade::{
    AgentHandle, AskUserQuestionAnswer, AskUserQuestionAnswerItem, AskUserQuestionRequest,
    CancellationToken, TimedUserQuestionResult, ToolCallId, ToolDefinition, ToolError,
    ToolExecution, ToolRegistry, UserQuestions,
};
use super::schema::{PENDING_NOTICE, SKIPPED_ANSWER_GUIDANCE};
use super::{Config, Mode, apply};

/// Recorded service invocation for assertions.
#[derive(Debug)]
enum RecordedCall {
    Ask {
        keyed: bool,
        question_ids: Vec<String>,
    },
    AskTimed {
        call_id: ToolCallId,
        timeout_ms: u64,
    },
}

struct FakeUserQuestions {
    calls: Mutex<Vec<RecordedCall>>,
    outcome: FakeOutcome,
}

enum FakeOutcome {
    Answered,
    Pending,
}

impl FakeUserQuestions {
    fn answered() -> Arc<Self> {
        Arc::new(Self {
            calls: Mutex::new(Vec::new()),
            outcome: FakeOutcome::Answered,
        })
    }

    fn pending() -> Arc<Self> {
        Arc::new(Self {
            calls: Mutex::new(Vec::new()),
            outcome: FakeOutcome::Pending,
        })
    }
}

fn answer_batch(ids: &[String]) -> AskUserQuestionAnswer {
    AskUserQuestionAnswer {
        answers: ids
            .iter()
            .map(|id| AskUserQuestionAnswerItem {
                id: id.clone(),
                selected: vec![],
                custom: None,
            })
            .collect(),
    }
}

#[async_trait]
impl UserQuestions for FakeUserQuestions {
    async fn ask(
        &self,
        request: AskUserQuestionRequest,
    ) -> dsh_prelude::anyhow::Result<AskUserQuestionAnswer> {
        self.calls.lock().expect("lock").push(RecordedCall::Ask {
            keyed: request.wait.is_some(),
            question_ids: request
                .questions
                .iter()
                .map(|question| question.id.clone())
                .collect(),
        });
        Ok(answer_batch(
            &request
                .questions
                .iter()
                .map(|question| question.id.clone())
                .collect::<Vec<_>>(),
        ))
    }

    async fn ask_timed(
        &self,
        request: AskUserQuestionRequest,
        call_id: ToolCallId,
        timeout_ms: u64,
    ) -> dsh_prelude::anyhow::Result<TimedUserQuestionResult> {
        self.calls
            .lock()
            .expect("lock")
            .push(RecordedCall::AskTimed {
                call_id: call_id.clone(),
                timeout_ms,
            });
        match self.outcome {
            FakeOutcome::Answered => Ok(TimedUserQuestionResult::Answered(answer_batch(
                &request
                    .questions
                    .iter()
                    .map(|question| question.id.clone())
                    .collect::<Vec<_>>(),
            ))),
            FakeOutcome::Pending => Ok(TimedUserQuestionResult::Pending { call_id }),
        }
    }
}

struct VecRegistry {
    tools: Vec<ToolDefinition>,
}

impl ToolRegistry for VecRegistry {
    fn register(&mut self, definition: ToolDefinition) {
        self.tools.push(definition);
    }
}

fn execution(with_agent: bool) -> ToolExecution {
    ToolExecution {
        agent: with_agent.then(|| AgentHandle(Arc::new(()))),
        call_id: ToolCallId("call-1".to_string()),
        signal: CancellationToken::new(),
    }
}

fn args(questions: Value) -> Value {
    json!({ "questions": questions })
}

fn one_question() -> Value {
    json!([{
        "id": "q1",
        "question": "Which mode?",
        "header": "Choose Mode",
        "options": [{ "label": "A", "description": "fast" }],
        "multi_select": true,
    }])
}

fn legacy_tool(service: &Arc<FakeUserQuestions>) -> ToolDefinition {
    super::legacy::legacy_tool_definition(service.clone())
}

fn timed_tool(service: &Arc<FakeUserQuestions>, timeout: i64) -> ToolDefinition {
    super::timed::timed_tool_definition(service.clone(), timeout).expect("valid timeout")
}

#[test]
fn legacy_description_matches_oracle() {
    let expected = format!(
        "Ask the user a concise question when you need confirmation, a choice, or missing information before proceeding. {SKIPPED_ANSWER_GUIDANCE}"
    );
    assert_eq!(super::legacy::legacy_description(), expected);
}

#[test]
fn timed_description_matches_oracle() {
    let expected = format!(
        "Ask brief, direct, self-contained questions about missing information, preferences, or decisions. \
         Use user-facing terms; assume no knowledge of background work or internal names. \
         Use distinct stable question IDs. {SKIPPED_ANSWER_GUIDANCE} \
         A pending result instead means no answer batch arrived before the timeout and the user can still answer."
    );
    assert_eq!(super::timed::timed_description(), expected);
}

#[test]
fn skipped_answer_guidance_is_verbatim() {
    assert_eq!(
        SKIPPED_ANSWER_GUIDANCE,
        "An answer item with empty selected and no custom means the user skipped that question: continue without it, do not ask it again, and do not treat the skip as permission."
    );
}

#[test]
fn pending_notice_is_verbatim() {
    assert_eq!(
        PENDING_NOTICE,
        "No answer batch arrived before the timeout. This is pending, not a skipped answer. Continue useful independent work. The user can still answer; their reply will be a user message identified as answer_to_pending_question with this callId and the original questions. Do not treat this as permission."
    );
}

#[test]
fn legacy_schema_carries_no_timeout_parameter() {
    let service = FakeUserQuestions::answered();
    let tool = legacy_tool(&service);
    assert_eq!(tool.name, "ask_user_question");
    let properties = tool.parameters.as_object().expect("object schema");
    assert!(properties.contains_key("questions"));
    assert!(!properties.contains_key("timeout"));
    let description = properties["questions"]["description"]
        .as_str()
        .expect("string");
    assert_eq!(description, "Questions to ask the user before continuing.");
}

#[test]
fn timed_schema_carries_timeout_parameter_with_default() {
    let service = FakeUserQuestions::answered();
    let tool = timed_tool(&service, 120);
    let timeout = &tool.parameters["timeout"];
    assert_eq!(timeout["type"], json!("integer"));
    let description = timeout["description"].as_str().expect("string");
    assert_eq!(
        description,
        "Wait seconds for the entire batch (default 120); omit unless the user specifies a duration. Use -1 only when an answer is required before proceeding."
    );
    assert!(tool.output_schema.get("oneOf").is_some());
}

#[test]
fn config_defaults_match_oracle() {
    let config = Config::default();
    assert_eq!(config.mode, Mode::Legacy);
    assert_eq!(config.timeout, 120);
    config.validate().expect("default config valid");
}

#[test]
fn config_validation_rejects_out_of_range_timeouts() {
    for timeout in [0, -2, 2_147_484] {
        let config = Config {
            mode: Mode::Timed,
            timeout,
        };
        assert!(
            config.validate().is_err(),
            "timeout {timeout} must be rejected"
        );
    }
    for timeout in [-1, 1, 2_147_483] {
        let config = Config {
            mode: Mode::Timed,
            timeout,
        };
        config
            .validate()
            .unwrap_or_else(|error| panic!("timeout {timeout} must pass: {error}"));
    }
}

#[test]
fn apply_registers_legacy_by_default() {
    let service = FakeUserQuestions::answered();
    let mut registry = VecRegistry { tools: Vec::new() };
    apply(&mut registry, service, &Config::default()).expect("apply");
    assert_eq!(registry.tools.len(), 1);
    assert!(registry.tools[0].parameters.get("timeout").is_none());
}

#[test]
fn apply_registers_timed_when_configured() {
    let service = FakeUserQuestions::answered();
    let mut registry = VecRegistry { tools: Vec::new() };
    let config = Config {
        mode: Mode::Timed,
        timeout: 60,
    };
    apply(&mut registry, service, &config).expect("apply");
    assert_eq!(registry.tools.len(), 1);
    assert!(registry.tools[0].parameters.get("timeout").is_some());
}

#[test]
fn apply_rejects_invalid_config() {
    let service = FakeUserQuestions::answered();
    let mut registry = VecRegistry { tools: Vec::new() };
    let config = Config {
        mode: Mode::Timed,
        timeout: 0,
    };
    assert!(apply(&mut registry, service, &config).is_err());
    assert!(registry.tools.is_empty());
}

#[tokio::test(flavor = "current_thread")]
async fn legacy_execute_asks_unkeyed_and_maps_answers() {
    let service = FakeUserQuestions::answered();
    let tool = legacy_tool(&service);
    let exec = execution(true);
    let result = (tool.execute)(args(one_question()), &exec)
        .await
        .expect("execute");
    let answers = result["answers"].as_array().expect("answers array");
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0]["id"], json!("q1"));
    assert_eq!(answers[0]["selected"], json!([]));
    // A skipped answer omits `custom` entirely rather than nulling it.
    assert!(answers[0].get("custom").is_none());
    let calls = service.calls.lock().expect("lock");
    match &calls[..] {
        [RecordedCall::Ask { keyed, .. }] => assert!(!keyed),
        other => panic!("expected one unkeyed ask, got {other:?}"),
    }
}

#[tokio::test(flavor = "current_thread")]
async fn legacy_execute_works_without_agent() {
    let service = FakeUserQuestions::answered();
    let tool = legacy_tool(&service);
    let exec = execution(false);
    (tool.execute)(args(one_question()), &exec)
        .await
        .expect("legacy requires no agent");
}

#[tokio::test(flavor = "current_thread")]
async fn timed_execute_uses_default_timeout_in_milliseconds() {
    let service = FakeUserQuestions::answered();
    let tool = timed_tool(&service, 120);
    let exec = execution(true);
    (tool.execute)(args(one_question()), &exec)
        .await
        .expect("execute");
    let calls = service.calls.lock().expect("lock");
    match &calls[..] {
        [
            RecordedCall::AskTimed {
                timeout_ms,
                call_id,
            },
        ] => {
            assert_eq!(*timeout_ms, 120_000);
            assert_eq!(call_id, &ToolCallId("call-1".to_string()));
        }
        other => panic!("expected one timed ask, got {other:?}"),
    }
}

#[tokio::test(flavor = "current_thread")]
async fn timed_execute_timeout_argument_overrides_default() {
    let service = FakeUserQuestions::answered();
    let tool = timed_tool(&service, 120);
    let mut arguments = args(one_question());
    arguments["timeout"] = json!(5);
    let exec = execution(true);
    (tool.execute)(arguments, &exec).await.expect("execute");
    let calls = service.calls.lock().expect("lock");
    match &calls[..] {
        [RecordedCall::AskTimed { timeout_ms, .. }] => assert_eq!(*timeout_ms, 5_000),
        other => panic!("expected one timed ask, got {other:?}"),
    }
}

#[tokio::test(flavor = "current_thread")]
async fn timed_execute_pending_carries_notice_and_call_id() {
    let service = FakeUserQuestions::pending();
    let tool = timed_tool(&service, 120);
    let exec = execution(true);
    let result = (tool.execute)(args(one_question()), &exec)
        .await
        .expect("execute");
    assert_eq!(result["pending"], json!(true));
    assert_eq!(result["callId"], json!("call-1"));
    assert_eq!(result["message"], json!(PENDING_NOTICE));
}

#[tokio::test(flavor = "current_thread")]
async fn timed_execute_requires_agent_for_finite_timeout() {
    let service = FakeUserQuestions::answered();
    let tool = timed_tool(&service, 120);
    let exec = execution(false);
    let error = (tool.execute)(args(one_question()), &exec)
        .await
        .expect_err("must fail");
    match error {
        ToolError::ContextUnavailable(inner) => {
            assert_eq!(inner.0, "timed questions require a live agent");
        }
        other => panic!("expected context-unavailable error, got {other}"),
    }
}

#[tokio::test(flavor = "current_thread")]
async fn timed_execute_indefinite_wait_is_keyed_and_needs_no_agent() {
    let service = FakeUserQuestions::answered();
    let tool = timed_tool(&service, 120);
    let mut arguments = args(one_question());
    arguments["timeout"] = json!(-1);
    let exec = execution(false);
    let result = (tool.execute)(arguments, &exec)
        .await
        .expect("indefinite wait needs no agent");
    assert!(result.get("answers").is_some());
    let calls = service.calls.lock().expect("lock");
    match &calls[..] {
        [RecordedCall::Ask { keyed, .. }] => {
            assert!(keyed, "indefinite timed wait keys by call id")
        }
        other => panic!("expected one keyed ask, got {other:?}"),
    }
}

#[tokio::test(flavor = "current_thread")]
async fn timed_execute_rejects_duplicate_question_ids() {
    let service = FakeUserQuestions::answered();
    let tool = timed_tool(&service, 120);
    let arguments = args(json!([
        { "id": "dup", "question": "first" },
        { "id": "dup", "question": "second" },
    ]));
    let exec = execution(true);
    let error = (tool.execute)(arguments, &exec)
        .await
        .expect_err("must fail");
    match error {
        ToolError::Args(inner) => {
            assert_eq!(
                inner.0,
                vec!["question id \"dup\" must be unique within this call".to_string()]
            );
        }
        other => panic!("expected args error, got {other}"),
    }
}

#[tokio::test(flavor = "current_thread")]
async fn timed_execute_rejects_invalid_timeout_argument() {
    let service = FakeUserQuestions::answered();
    let tool = timed_tool(&service, 120);
    for bad in [json!(0), json!(2_147_484), json!(-5), json!(1.5)] {
        let mut arguments = args(one_question());
        arguments["timeout"] = bad.clone();
        let exec = execution(true);
        let error = (tool.execute)(arguments, &exec)
            .await
            .expect_err("must fail");
        match error {
            ToolError::Args(inner) => assert_eq!(
                inner.0,
                vec!["timeout must be -1 or a positive integer up to 2147483 seconds".to_string()],
                "timeout {bad}"
            ),
            other => panic!("expected args error, got {other}"),
        }
    }
}

#[test]
fn facade_error_messages_match_core_tool_contract() {
    let args_error = super::facade::ToolArgsError(vec!["first".into(), "second".into()]);
    assert_eq!(args_error.to_string(), "invalid arguments: first; second");

    let context_error =
        super::facade::ToolContextUnavailableError("timed questions require a live agent".into());
    assert_eq!(
        context_error.to_string(),
        "timed questions require a live agent"
    );
}

#[test]
fn render_serializes_compact_json() {
    let value = json!({ "answers": [] });
    let blocks = super::facade::render_json(&json!({}), &value);
    assert_eq!(blocks.len(), 1);
    match &blocks[0] {
        super::facade::ContentBlock::Text(text) => assert_eq!(text, r#"{"answers":[]}"#),
    }
}

#[test]
fn question_translation_preserves_optional_field_presence() {
    use super::questions::{parse_questions, question_request};
    let questions = parse_questions(&args(json!([
        { "id": "a", "question": "plain" },
        {
            "id": "b",
            "question": "full",
            "header": "Confirm",
            "options": [{ "label": "Yes" }],
            "multi_select": false,
        },
    ])))
    .expect("parse");
    let request = question_request(&questions, None, CancellationToken::new());
    assert_eq!(request.questions.len(), 2);
    assert!(request.questions[0].header.is_none());
    assert!(request.questions[0].options.is_none());
    assert!(request.questions[0].multi_select.is_none());
    assert_eq!(request.questions[1].header.as_deref(), Some("Confirm"));
    let options = request.questions[1].options.as_ref().expect("options");
    assert_eq!(options.len(), 1);
    assert_eq!(options[0].label, "Yes");
    assert!(options[0].description.is_none());
    assert_eq!(request.questions[1].multi_select, Some(false));
}

#[test]
fn service_item_serializes_camel_case() {
    use super::facade::AskUserQuestionItem;
    let item = AskUserQuestionItem {
        id: "q".to_string(),
        question: "text".to_string(),
        header: None,
        options: None,
        multi_select: Some(true),
    };
    let value = dsh_prelude::serde_json::to_value(&item).expect("serialize");
    assert!(value.get("multiSelect").is_some());
    assert!(value.get("multi_select").is_none());
}
