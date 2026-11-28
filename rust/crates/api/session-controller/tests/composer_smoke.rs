//! Real end-to-end smoke for the production composer lane.
//!
//! Run explicitly with:
//! `NVIDIA_NIM_API_KEY=... cargo test -p dsh-api-session-controller --test composer_smoke -- --ignored --nocapture`

use std::sync::Arc;
use std::time::{Duration, Instant};

use dsh_api_session_controller::units::u002::agent::{AgentCompositionRequest, AgentHostFacade};
use dsh_api_session_controller::units::u002::commands::CommandAgentResolver;
use dsh_api_session_controller::units::u002::composer::TurnCompositionServices;
use dsh_api_session_controller::units::u002::live::{
    LiveAgentHost, MaterializedSessionMap, StaticDefaultModel,
};
use dsh_api_session_controller::units::u002::wire::ModelSelection;
use dsh_core::ids::SessionId;
use dsh_core_agent::UserMessage;
use dsh_core_tools::units::u022a::ToolRegistry;
use dsh_prelude::serde_json::Value;

fn model() -> ModelSelection {
    ModelSelection {
        provider: "nvidia-nim".into(),
        model: "nvidia/nemotron-3.5-bolt-e4b".into(),
        reasoning_effort: None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a real NVIDIA_NIM_API_KEY and network access"]
async fn nvidia_nim_openai_completions_turn_smoke() {
    assert!(
        std::env::var("NVIDIA_NIM_API_KEY").is_ok(),
        "NVIDIA_NIM_API_KEY is required for this real-provider smoke"
    );
    let host = LiveAgentHost::new(
        dsh_core_agent::LiveAgentRegistry::new(),
        Arc::new(MaterializedSessionMap::new()),
        Arc::new(StaticDefaultModel(model())),
        None,
    )
    .with_turn_composition(TurnCompositionServices::nvidia_nim_smoke(Arc::new(
        ToolRegistry::new(),
    )));
    AgentHostFacade::create_agent(
        &host,
        AgentCompositionRequest {
            session_id: "composer-nim-smoke".into(),
            cwd: Some("/tmp".into()),
            seed_events: None,
            parent_source: None,
            inherited_event_count: None,
            agent_preset: None,
            model: model(),
            is_seeded: false,
        },
    )
    .await
    .expect("create composed live agent");
    let command_agent = CommandAgentResolver::live_agent(&host, "composer-nim-smoke")
        .expect("created agent is exposed through the production command facade");
    command_agent
        .followup(
            UserMessage::new_text(
                "Reply with exactly one short sentence describing what you are.",
                "rpc",
            )
            .into_value(),
        )
        .expect("admit prompt through CommandAgentFacade");

    let agent = host
        .live_registry()
        .get(&SessionId::from("composer-nim-smoke"))
        .expect("live agent object");
    let facade = host.facade_for(agent.clone());
    let composer = facade.turn_composer().expect("turn composer installed");
    let deadline = Instant::now() + Duration::from_secs(90);
    let mut settled = false;
    while Instant::now() < deadline {
        if agent.events().iter().any(|event| event.kind == "turn/end") {
            settled = true;
            break;
        }
        if let Some(error) = composer.last_error() {
            panic!("turn composition failed before settlement: {error}");
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(settled, "turn did not settle within 90 seconds");

    let assistant = agent
        .events()
        .into_iter()
        .find(|event| event.kind == "assistant/message")
        .expect("durable assistant message");
    let text = assistant
        .data
        .get("message")
        .and_then(|message| message.get("content"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|block| block.get("text").and_then(Value::as_str))
        .collect::<String>();
    println!(
        "events: {:?}",
        agent
            .events()
            .iter()
            .map(|event| event.kind.as_str())
            .collect::<Vec<_>>()
    );
    println!("streamed content: {text}");
    println!(
        "usage: {}",
        assistant.data.get("usage").cloned().unwrap_or(Value::Null)
    );
    assert!(!text.trim().is_empty(), "model produced visible text");
    assert!(
        assistant.data.get("usage").is_some(),
        "provider usage accounting was not committed"
    );
    assert_eq!(composer.last_error(), None);
}

mod fixture_tool_turn {
    use std::sync::Arc;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use dsh_api_session_controller::units::u002::composer::{
        AgentTurnComposer, TurnCompositionServices,
    };
    use dsh_core::events::SESSION_FORMAT_VERSION;
    use dsh_core::ids::{SessionId, ToolCallId};
    use dsh_core::session_header::SessionHeader;
    use dsh_core_agent::units::u031b::AgentOptions;
    use dsh_core_agent::{Agent, CancelCause, LiveAgentRegistry, UserMessage};
    use dsh_core_agent_loop::{
        Cancellation, Failure, FinishReason, ModelAdapter, ModelRequest, ModelRoute, ModelStream,
        PreparedModel, StreamChunk, TokenUsage,
    };
    use dsh_core_session::units::u023a::LiveSession;
    use dsh_core_tools::units::u022a::ToolRegistry;
    use dsh_core_tools::units::u022b::{
        ContentBlock, HarnessError, ToolDefinition, ToolOutputDefinition,
    };
    use dsh_prelude::async_trait;
    use dsh_prelude::futures::{FutureExt, stream};
    use dsh_prelude::serde_json::{Map, Value, json};
    use dsh_prelude::tokio::sync::Notify;
    use dsh_prelude::uuid::Uuid;
    use dsh_session_session_persistence::{
        SessionAccess, SessionPersistence, SessionPersistenceRuntime,
    };
    use dsh_session_session_persistence_jsonl::JsonlCompression;
    use dsh_session_session_persistence_jsonl::units::u020b::JsonlSessionPersistence;

    struct FixtureModel {
        calls: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl ModelAdapter for FixtureModel {
        async fn prepare(
            &self,
            route: &ModelRoute,
            _signal: &Cancellation,
        ) -> Result<Box<dyn PreparedModel>, Failure> {
            Ok(Box::new(FixturePrepared {
                route: route.clone(),
                calls: self.calls.clone(),
            }))
        }
    }

    struct FixturePrepared {
        route: ModelRoute,
        calls: Arc<AtomicUsize>,
    }

    impl PreparedModel for FixturePrepared {
        fn route(&self) -> &ModelRoute {
            &self.route
        }

        fn stream(
            self: Box<Self>,
            _request: ModelRequest,
            _signal: Cancellation,
        ) -> Result<ModelStream, Failure> {
            let usage = StreamChunk::Usage {
                usage: TokenUsage {
                    input_tokens: 1,
                    output_tokens: 1,
                    total_tokens: Some(2),
                    cache_read_tokens: None,
                    cache_write_tokens: None,
                    reasoning_tokens: None,
                },
            };
            let chunks = if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                vec![
                    Ok(StreamChunk::ToolCallDelta {
                        index: 0,
                        id: ToolCallId::from("fixture-call"),
                        name: Some("fixture_echo".into()),
                        arguments_delta: "{}".into(),
                    }),
                    Ok(StreamChunk::BlockEnd {
                        index: 0,
                        block: dsh_core_agent_loop::ContentBlock::ToolCall(
                            dsh_core_agent_loop::ToolRequest {
                                id: ToolCallId::from("fixture-call"),
                                name: "fixture_echo".into(),
                                arguments: "{}".into(),
                            },
                        ),
                    }),
                    Ok(StreamChunk::ToolCallDelta {
                        index: 1,
                        id: ToolCallId::from("fixture-call-2"),
                        name: Some("fixture_echo".into()),
                        arguments_delta: "{}".into(),
                    }),
                    Ok(StreamChunk::BlockEnd {
                        index: 1,
                        block: dsh_core_agent_loop::ContentBlock::ToolCall(
                            dsh_core_agent_loop::ToolRequest {
                                id: ToolCallId::from("fixture-call-2"),
                                name: "fixture_echo".into(),
                                arguments: "{}".into(),
                            },
                        ),
                    }),
                    Ok(usage),
                    Ok(StreamChunk::Finish {
                        reason: FinishReason::ToolCalls,
                        replay_state: None,
                    }),
                ]
            } else {
                vec![
                    Ok(StreamChunk::TextDelta {
                        index: 0,
                        text: "tool settled".into(),
                    }),
                    Ok(usage),
                    Ok(StreamChunk::Finish {
                        reason: FinishReason::Stop,
                        replay_state: None,
                    }),
                ]
            };
            Ok(Box::pin(stream::iter(chunks)))
        }
    }

    fn fixture_tool() -> ToolDefinition {
        let mut parameters = Map::new();
        parameters.insert("type".into(), json!("object"));
        parameters.insert("properties".into(), json!({}));
        ToolDefinition {
            name: "fixture_echo".into(),
            description: "fixture echo".into(),
            parameters,
            defer_loading: None,
            timeout_ms: None,
            output: ToolOutputDefinition {
                schema: json!({ "type": "object" }),
                render: Arc::new(|_arguments, value| {
                    Ok(vec![ContentBlock::text_block(
                        value
                            .get("text")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned(),
                    )])
                }),
                presentation_meta: None,
            },
            execute: Arc::new(|_arguments, _context| {
                async move { Ok(json!({ "text": "fixture output" })) }.boxed()
            }),
            project_content: None,
            finalize_content: None,
            is_concurrency_safe: None,
            present_call: None,
            present_result: None,
        }
    }

    struct RetryFixtureModel {
        calls: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl ModelAdapter for RetryFixtureModel {
        async fn prepare(
            &self,
            route: &ModelRoute,
            _signal: &Cancellation,
        ) -> Result<Box<dyn PreparedModel>, Failure> {
            Ok(Box::new(RetryFixturePrepared {
                route: route.clone(),
                calls: self.calls.clone(),
            }))
        }

        fn retry_policy(&self, provider: &str) -> Option<dsh_core_agent_loop::RequestRetryPolicy> {
            (provider == "fixture").then(dsh_core_agent_loop::RequestRetryPolicy::default_normal)
        }
    }

    struct RetryFixturePrepared {
        route: ModelRoute,
        calls: Arc<AtomicUsize>,
    }

    impl PreparedModel for RetryFixturePrepared {
        fn route(&self) -> &ModelRoute {
            &self.route
        }

        fn stream(
            self: Box<Self>,
            request: ModelRequest,
            _signal: Cancellation,
        ) -> Result<ModelStream, Failure> {
            let call = self.calls.fetch_add(1, Ordering::SeqCst);
            let projected = request
                .messages
                .iter()
                .filter_map(|message| serde_json::to_string(&message.message.content).ok())
                .collect::<String>();
            if call == 1 {
                assert!(projected.contains("retry"));
                assert!(!projected.contains("must not survive the failed attempt"));
            }
            let chunks = if call == 0 {
                vec![
                    Ok(StreamChunk::TextDelta {
                        index: 0,
                        text: "must not survive the failed attempt".into(),
                    }),
                    Err(Failure::new("RATE_LIMIT", "provider asked for a retry")),
                ]
            } else {
                vec![
                    Ok(StreamChunk::TextDelta {
                        index: 0,
                        text: "recovered".into(),
                    }),
                    Ok(StreamChunk::Finish {
                        reason: FinishReason::Stop,
                        replay_state: None,
                    }),
                ]
            };
            Ok(Box::pin(stream::iter(chunks)))
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn retryable_provider_failure_is_durable_then_retried_in_the_same_step() {
        let header = SessionHeader {
            version: SESSION_FORMAT_VERSION,
            id: SessionId::from("composer-retry-fixture"),
            created_at: 1,
            is_seeded: false,
            cwd: Some("/tmp".into()),
            parent_session: None,
            origin: None,
            delegation_depth: None,
            agent_preset: None,
        };
        let session = LiveSession::new(header, Vec::new()).unwrap();
        let registry = LiveAgentRegistry::new();
        let agent = registry
            .activate(
                session,
                AgentOptions {
                    provider: Some("fixture".into()),
                    model: Some("fixture-model".into()),
                    reasoning_effort: None,
                    max_tokens: None,
                },
            )
            .unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let services = TurnCompositionServices::new(
            Arc::new(RetryFixtureModel {
                calls: calls.clone(),
            }),
            Arc::new(ToolRegistry::new()),
        );
        let composer = AgentTurnComposer::install(agent.clone(), services);
        agent
            .followup(UserMessage::new_text("retry", "test"))
            .unwrap();
        for _ in 0..100 {
            if agent.events().iter().any(|event| event.kind == "turn/end") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let events = agent.events();
        let kinds = events
            .iter()
            .map(|event| event.kind.clone())
            .collect::<Vec<_>>();
        let retry_index = kinds
            .iter()
            .position(|kind| kind == "llm/retry")
            .unwrap_or_else(|| panic!("events: {kinds:?}"));
        let started_index = kinds
            .iter()
            .position(|kind| kind == "llm/retry-started")
            .unwrap_or_else(|| panic!("events: {kinds:?}"));
        let attempt_index = kinds
            .iter()
            .position(|kind| kind == "assistant/attempt")
            .unwrap_or_else(|| panic!("events: {kinds:?}"));
        assert!(attempt_index < retry_index, "events: {kinds:?}");
        assert!(retry_index < started_index, "events: {kinds:?}");
        assert_eq!(
            kinds.iter().filter(|kind| *kind == "step/start").count(),
            1,
            "events: {kinds:?}"
        );
        let retry = &events[retry_index];
        assert_eq!(retry.data["turn"], json!(1));
        assert_eq!(retry.data["step"], json!(1));
        assert_eq!(retry.data["provider"], json!("fixture"));
        assert_eq!(retry.data["mode"], json!("normal"));
        assert_eq!(retry.data["retry"], json!(1));
        assert_eq!(retry.data["maxRetries"], json!(5));
        assert_eq!(
            retry.data["policyKey"],
            json!(
                r#"["normal",5,["EMPTY_RESPONSE","RATE_LIMIT","SERVER","TIMEOUT","TRANSPORT"],500,10000,0.1]"#
            )
        );
        assert_eq!(retry.data["failure"]["code"], json!("RATE_LIMIT"));
        assert_eq!(
            retry.data["failure"]["message"],
            json!("provider asked for a retry")
        );
        let delay_ms = retry.data["delayMs"].as_f64().unwrap();
        assert!((450.0..=550.0).contains(&delay_ms), "delayMs: {delay_ms}");
        assert_eq!(events[started_index].data["retryId"], retry.data["retryId"]);
        assert_eq!(calls.load(Ordering::SeqCst), 2, "events: {kinds:?}");
        assert_eq!(composer.last_error(), None);
    }

    fn failing_tool() -> ToolDefinition {
        let mut tool = fixture_tool();
        tool.execute = Arc::new(|_arguments, _context| {
            async move {
                Err(HarnessError {
                    message: "internal failure detail".into(),
                    code: Some("FIXTURE_FAILURE".into()),
                    name: Some("FixtureFailureError".into()),
                    reason: Some("user-facing failure detail".into()),
                })
            }
            .boxed()
        });
        tool.finalize_content = Some(Arc::new(|_context, _result| {
            Ok(Some(vec![ContentBlock::Text {
                text: "redacted tool failure".into(),
                extra: Default::default(),
            }]))
        }));
        tool
    }

    fn blocking_tool(started: Arc<Notify>) -> ToolDefinition {
        let mut tool = fixture_tool();
        tool.execute = Arc::new(move |_arguments, context| {
            let started = started.clone();
            async move {
                started.notify_one();
                context.signal().wait().await;
                Ok(json!({ "text": "late output" }))
            }
            .boxed()
        });
        tool
    }

    fn fixture_agent(id: &str) -> Arc<Agent> {
        let header = SessionHeader {
            version: SESSION_FORMAT_VERSION,
            id: SessionId::from(id),
            created_at: 1,
            is_seeded: false,
            cwd: Some("/tmp".into()),
            parent_session: None,
            origin: None,
            delegation_depth: None,
            agent_preset: None,
        };
        let session = LiveSession::new(header, Vec::new()).unwrap();
        LiveAgentRegistry::new()
            .activate(
                session,
                AgentOptions {
                    provider: Some("fixture".into()),
                    model: Some("fixture-model".into()),
                    reasoning_effort: None,
                    max_tokens: None,
                },
            )
            .unwrap()
    }

    fn install_fixture_composer(
        agent: Arc<Agent>,
        tool: ToolDefinition,
    ) -> (
        Arc<AgentTurnComposer>,
        dsh_core_tools::units::u022a::ToolRegistration,
    ) {
        let tools = Arc::new(ToolRegistry::new());
        let registration = tools.register(Arc::new(tool)).unwrap();
        let services = TurnCompositionServices::new(
            Arc::new(FixtureModel {
                calls: Arc::new(AtomicUsize::new(0)),
            }),
            tools,
        );
        (AgentTurnComposer::install(agent, services), registration)
    }

    async fn wait_for_turn_end(agent: &Agent) {
        for _ in 0..200 {
            if agent.events().iter().any(|event| event.kind == "turn/end") {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let kinds = agent
            .events()
            .into_iter()
            .map(|event| event.kind)
            .collect::<Vec<_>>();
        panic!("turn did not settle; events: {kinds:?}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn canonical_tool_result_commits_and_enters_the_next_step() {
        let header = SessionHeader {
            version: SESSION_FORMAT_VERSION,
            id: SessionId::from("composer-fixture-tool"),
            created_at: 1,
            is_seeded: false,
            cwd: Some("/tmp".into()),
            parent_session: None,
            origin: None,
            delegation_depth: None,
            agent_preset: None,
        };
        let session = LiveSession::new(header, Vec::new()).unwrap();
        let registry = LiveAgentRegistry::new();
        let agent = registry
            .activate(
                session,
                AgentOptions {
                    provider: Some("fixture".into()),
                    model: Some("fixture-model".into()),
                    reasoning_effort: None,
                    max_tokens: None,
                },
            )
            .unwrap();
        let tools = Arc::new(ToolRegistry::new());
        let _registration = tools.register(Arc::new(fixture_tool())).unwrap();
        let services = TurnCompositionServices::new(
            Arc::new(FixtureModel {
                calls: Arc::new(AtomicUsize::new(0)),
            }),
            tools,
        );
        let composer = AgentTurnComposer::install(agent.clone(), services);
        agent
            .followup(UserMessage::new_text("use the fixture", "test"))
            .unwrap();
        for _ in 0..100 {
            if agent.events().iter().any(|event| event.kind == "turn/end") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let events = agent.events();
        let turn_start = events.iter().position(|event| event.kind == "turn/start");
        let first_claim = events.iter().position(|event| {
            event.kind == "agent/inbox/spliced"
                && event.data["inserted"]
                    .as_array()
                    .is_some_and(|inserted| inserted.is_empty())
        });
        let kinds = events
            .iter()
            .map(|event| event.kind.clone())
            .collect::<Vec<_>>();
        assert!(
            matches!((turn_start, first_claim), (Some(turn), Some(claim)) if turn < claim),
            "turn/start must precede first-step inbox claims, events: {kinds:?}"
        );
        assert!(
            kinds.iter().any(|kind| kind == "tool/call"),
            "events: {kinds:?}"
        );
        assert!(
            kinds.iter().any(|kind| kind == "tool/result"),
            "events: {kinds:?}"
        );
        assert!(
            kinds.iter().any(|kind| kind == "assistant/message"),
            "events: {kinds:?}"
        );
        assert_eq!(composer.last_error(), None);
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn empty_wake_still_commits_the_turn_boundary_without_a_model_call() {
        let header = SessionHeader {
            version: SESSION_FORMAT_VERSION,
            id: SessionId::from("composer-fixture-empty-wake"),
            created_at: 1,
            is_seeded: false,
            cwd: Some("/tmp".into()),
            parent_session: None,
            origin: None,
            delegation_depth: None,
            agent_preset: None,
        };
        let session = LiveSession::new(header, Vec::new()).unwrap();
        let registry = LiveAgentRegistry::new();
        let agent = registry
            .activate(
                session,
                AgentOptions {
                    provider: Some("fixture".into()),
                    model: Some("fixture-model".into()),
                    reasoning_effort: None,
                    max_tokens: None,
                },
            )
            .unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let services = TurnCompositionServices::new(
            Arc::new(FixtureModel {
                calls: calls.clone(),
            }),
            Arc::new(ToolRegistry::new()),
        );
        let composer = AgentTurnComposer::install(agent.clone(), services);
        composer.wake();
        for _ in 0..100 {
            if agent.events().iter().any(|event| event.kind == "turn/end") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let kinds = agent
            .events()
            .into_iter()
            .map(|event| event.kind)
            .collect::<Vec<_>>();
        assert!(
            kinds.iter().any(|kind| kind == "turn/start"),
            "events: {kinds:?}"
        );
        let end = agent
            .events()
            .into_iter()
            .find(|event| event.kind == "turn/end")
            .unwrap_or_else(|| panic!("events: {kinds:?}"));
        assert_eq!(end.data["reason"]["kind"], Value::from("completed"));
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn tool_failure_preserves_pipeline_content_and_error_identity_then_continues() {
        let agent = fixture_agent("composer-tool-failure");
        let (composer, _registration) = install_fixture_composer(agent.clone(), failing_tool());
        agent
            .followup(UserMessage::new_text("use the fixture", "test"))
            .unwrap();
        wait_for_turn_end(&agent).await;

        let events = agent.events();
        let results = events
            .iter()
            .filter(|event| event.kind == "tool/result")
            .collect::<Vec<_>>();
        assert_eq!(results.len(), 2, "events: {events:?}");
        let first = &results[0].data;
        assert_eq!(first["message"]["isError"], json!(true));
        assert_eq!(
            first["message"]["content"],
            json!([{ "type": "text", "text": "redacted tool failure" }])
        );
        assert_eq!(
            first["error"],
            json!({
                "name": "FixtureFailureError",
                "code": "FIXTURE_FAILURE",
                "reason": "user-facing failure detail"
            })
        );
        assert!(
            events.iter().any(|event| event.kind == "assistant/message"),
            "events: {events:?}"
        );
        let end = events
            .iter()
            .find(|event| event.kind == "turn/end")
            .expect("turn end");
        assert_eq!(end.data["reason"], json!({ "kind": "completed" }));
        assert_eq!(composer.last_error(), None);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn cancellation_commits_aborted_and_before_dispatch_results() {
        let started = Arc::new(Notify::new());
        let agent = fixture_agent("composer-tool-cancellation");
        let (composer, _registration) =
            install_fixture_composer(agent.clone(), blocking_tool(started.clone()));
        agent
            .followup(UserMessage::new_text("use the fixture", "test"))
            .unwrap();
        started.notified().await;
        agent.cancel(CancelCause::User, false).unwrap();
        wait_for_turn_end(&agent).await;

        let events = agent.events();
        let calls = events
            .iter()
            .filter(|event| event.kind == "tool/call")
            .collect::<Vec<_>>();
        let results = events
            .iter()
            .filter(|event| event.kind == "tool/result")
            .collect::<Vec<_>>();
        assert_eq!(
            calls
                .iter()
                .map(|event| event.data["callId"].clone())
                .collect::<Vec<_>>(),
            [json!("fixture-call"), json!("fixture-call-2")]
        );
        assert_eq!(results.len(), 2, "events: {events:?}");

        let aborted = results[0];
        assert_eq!(aborted.data["error"]["code"], json!("ABORTED"));
        assert_eq!(aborted.data["error"]["name"], json!("AbortError"));
        assert_eq!(
            aborted.data["message"]["content"],
            json!([{ "type": "text", "text": "Error: tool call aborted" }])
        );
        assert_eq!(aborted.source_event_seqs, Some(json!([calls[0].seq.get()])));

        let before_dispatch = results[1];
        assert_eq!(
            before_dispatch.data["error"]["code"],
            json!("ABORTED_BEFORE_DISPATCH")
        );
        assert_eq!(before_dispatch.data["error"]["name"], json!("AbortError"));
        assert_eq!(
            before_dispatch.data["message"]["content"],
            json!([{ "type": "text", "text": "Error: tool call aborted before dispatch" }])
        );
        assert_eq!(
            before_dispatch.source_event_seqs,
            Some(json!([calls[1].seq.get()]))
        );
        assert!(
            !events.iter().any(|event| {
                event.kind == "tool/result"
                    && matches!(
                        event.data["error"]["code"].as_str(),
                        Some("TOOL_OUTCOME_UNKNOWN" | "TOOL_NOT_STARTED")
                    )
            }),
            "ordinary cancellation must not synthesize unknown recovery results: {events:?}"
        );

        let end = events
            .iter()
            .find(|event| event.kind == "turn/end")
            .expect("turn end");
        assert_eq!(
            end.data["reason"],
            json!({ "kind": "aborted", "reason": { "kind": "user" } })
        );
        assert_eq!(composer.last_error(), None);
    }

    type RequestSummary = Vec<(
        dsh_core::events::MessageRole,
        Value,
        Option<dsh_core_agent_loop::ReplayState>,
        Option<Value>,
    )>;

    struct ReplayRecordingModel {
        calls: Arc<AtomicUsize>,
        requests: Arc<Mutex<Vec<RequestSummary>>>,
    }

    #[async_trait]
    impl ModelAdapter for ReplayRecordingModel {
        async fn prepare(
            &self,
            route: &ModelRoute,
            _signal: &Cancellation,
        ) -> Result<Box<dyn PreparedModel>, Failure> {
            Ok(Box::new(ReplayRecordingPrepared {
                route: route.clone(),
                calls: self.calls.clone(),
                requests: self.requests.clone(),
            }))
        }
    }

    struct ReplayRecordingPrepared {
        route: ModelRoute,
        calls: Arc<AtomicUsize>,
        requests: Arc<Mutex<Vec<RequestSummary>>>,
    }

    impl PreparedModel for ReplayRecordingPrepared {
        fn route(&self) -> &ModelRoute {
            &self.route
        }

        fn stream(
            self: Box<Self>,
            request: ModelRequest,
            _signal: Cancellation,
        ) -> Result<ModelStream, Failure> {
            self.requests.lock().unwrap().push(
                request
                    .messages
                    .iter()
                    .map(|message| {
                        (
                            message.message.role,
                            message.message.content.clone(),
                            message.replay_state.clone(),
                            message.message.source.clone(),
                        )
                    })
                    .collect(),
            );
            let call = self.calls.fetch_add(1, Ordering::SeqCst);
            let (text, replay_state) = if call == 0 {
                (
                    "first answer",
                    Some(dsh_core_agent_loop::ReplayState {
                        response: json!({ "responseId": "first-response" }),
                        blocks: Some(vec![json!({ "block": 0 })]),
                    }),
                )
            } else {
                ("resumed answer", None)
            };
            Ok(Box::pin(stream::iter(vec![
                Ok(StreamChunk::TextDelta {
                    index: 0,
                    text: text.into(),
                }),
                Ok(StreamChunk::Finish {
                    reason: FinishReason::Stop,
                    replay_state,
                }),
            ])))
        }
    }

    fn replay_session_header(id: &str) -> SessionHeader {
        SessionHeader {
            version: SESSION_FORMAT_VERSION,
            id: SessionId::from(id),
            created_at: 1,
            is_seeded: false,
            cwd: Some("/tmp".into()),
            parent_session: None,
            origin: None,
            delegation_depth: None,
            agent_preset: None,
        }
    }

    fn replay_agent_options() -> AgentOptions {
        AgentOptions {
            provider: Some("fixture".into()),
            model: Some("fixture-model".into()),
            reasoning_effort: None,
            max_tokens: None,
        }
    }

    struct RuntimeMaterialized(SessionPersistenceRuntime);

    impl dsh_api_session_controller::units::u002::live::MaterializedSessionProvider
        for RuntimeMaterialized
    {
        fn materialized_session(&self, session_id: &SessionId) -> Option<LiveSession> {
            self.0.materialized_session(session_id)
        }
    }

    async fn wait_for_turn_end_count(agent: &dsh_core_agent::Agent, count: usize) {
        for _ in 0..200 {
            if agent
                .events()
                .iter()
                .filter(|event| event.kind == "turn/end")
                .count()
                >= count
            {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!(
            "turn did not settle; events: {:?}",
            agent
                .events()
                .iter()
                .map(|event| event.kind.as_str())
                .collect::<Vec<_>>()
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn persisted_resume_replays_history_and_restored_inbox_in_the_next_turn() {
        let model = Arc::new(ReplayRecordingModel {
            calls: Arc::new(AtomicUsize::new(0)),
            requests: Arc::new(Mutex::new(Vec::new())),
        });
        let tools = Arc::new(ToolRegistry::new());
        let services = TurnCompositionServices::new(model.clone(), tools);

        let root = std::env::temp_dir().join(format!("dsh-composer-resume-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let warm_backend: Arc<dyn SessionPersistence> =
            Arc::new(JsonlSessionPersistence::open_root(&root, JsonlCompression::Zstd).unwrap());
        let warm_runtime = SessionPersistenceRuntime::new(warm_backend);
        let warm_session = warm_runtime
            .create_session(replay_session_header("composer-resume"))
            .await
            .unwrap();
        let warm_id = warm_session.id();
        let warm = warm_runtime
            .activate_agent(warm_session.clone(), replay_agent_options())
            .unwrap();
        let warm_composer = AgentTurnComposer::install(warm.clone(), services.clone());
        warm.followup(UserMessage::new_text("first prompt", "test"))
            .unwrap();
        wait_for_turn_end_count(&warm, 1).await;
        assert_eq!(warm_composer.last_error(), None);
        warm.inject(UserMessage::new_text("queued before restart", "test"))
            .unwrap();
        assert!(warm_runtime.flush_session(&warm_session).await.unwrap());
        warm_runtime.close_session(&warm_id).await.unwrap();
        drop(warm_composer);
        drop(warm);
        drop(warm_runtime);

        let cold_backend: Arc<dyn SessionPersistence> =
            Arc::new(JsonlSessionPersistence::open_root(&root, JsonlCompression::Zstd).unwrap());
        let cold_runtime = SessionPersistenceRuntime::new(cold_backend.clone());
        let materialized = cold_runtime.resume_session(&warm_id).await.unwrap();
        assert_eq!(materialized.events(), warm_session.events());
        let sessions = Arc::new(RuntimeMaterialized(cold_runtime.clone()));
        let host = dsh_api_session_controller::units::u002::live::LiveAgentHost::new(
            cold_runtime.agents(),
            sessions,
            Arc::new(
                dsh_api_session_controller::units::u002::live::StaticDefaultModel(
                    dsh_api_session_controller::units::u002::wire::ModelSelection {
                        provider: "fixture".into(),
                        model: "fixture-model".into(),
                        reasoning_effort: None,
                    },
                ),
            ),
            None,
        )
        .with_turn_composition(services);
        let request = dsh_api_session_controller::units::u002::agent::AgentCompositionRequest {
            session_id: "composer-resume".into(),
            cwd: Some("/tmp".into()),
            seed_events: None,
            parent_source: None,
            inherited_event_count: None,
            agent_preset: None,
            model: dsh_api_session_controller::units::u002::wire::ModelSelection {
                provider: "fixture".into(),
                model: "fixture-model".into(),
                reasoning_effort: None,
            },
            is_seeded: false,
        };
        let resumed_facade =
            dsh_api_session_controller::units::u002::agent::AgentHostFacade::resume_agent(
                &host, request,
            )
            .await
            .unwrap();
        drop(resumed_facade);
        let resumed = host
            .live_registry()
            .get(&SessionId::from("composer-resume"))
            .unwrap();
        resumed
            .followup(UserMessage::new_text("resume prompt", "test"))
            .unwrap();
        wait_for_turn_end_count(&resumed, 2).await;
        assert!(
            cold_runtime
                .flush_session(&resumed.session())
                .await
                .unwrap()
        );
        cold_runtime.close_session(&warm_id).await.unwrap();
        let stored_handle = cold_backend
            .open(&warm_id, SessionAccess::Read)
            .await
            .unwrap();
        let stored_events = stored_handle.read(0, None).await.unwrap().events;
        stored_handle.close().await.unwrap();
        assert_eq!(stored_events, resumed.events());

        let headers = resumed
            .events()
            .into_iter()
            .filter(|event| event.kind == "request/header")
            .collect::<Vec<_>>();
        assert_eq!(
            headers
                .iter()
                .map(|event| event.data["reason"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>(),
            ["initial", "resume"]
        );
        let turn_starts = resumed
            .events()
            .into_iter()
            .filter(|event| event.kind == "turn/start")
            .map(|event| event.data["turn"].as_u64().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(turn_starts, [1, 2]);

        let requests = model.requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        let second = &requests[1];
        let texts = second
            .iter()
            .filter(|(role, _, _, _)| *role == dsh_core::events::MessageRole::User)
            .filter_map(|(_, content, _, _)| {
                content.as_array()?.iter().find_map(|block| {
                    if block.get("type").and_then(Value::as_str) != Some("text") {
                        return None;
                    }
                    block.get("text").and_then(Value::as_str).map(str::to_owned)
                })
            })
            .collect::<Vec<_>>();
        assert_eq!(
            texts,
            ["first prompt", "queued before restart", "resume prompt"]
        );
        let assistant = second
            .iter()
            .find(|(role, _, _, _)| *role == dsh_core::events::MessageRole::Assistant)
            .expect("resumed request includes assistant history");
        assert_eq!(
            assistant.2.as_ref().expect("typed replay state").response,
            json!({ "responseId": "first-response" })
        );
        assert_eq!(
            assistant
                .3
                .as_ref()
                .expect("assistant source")
                .get("replayState")
                .unwrap(),
            &json!({
                "response": { "responseId": "first-response" },
                "blocks": [{ "block": 0 }]
            })
        );
    }
}

mod cancellation_during_model_stream {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use dsh_api_session_controller::units::u002::composer::{
        AgentTurnComposer, TurnCompositionServices,
    };
    use dsh_core::events::{MessageRole, SESSION_FORMAT_VERSION};
    use dsh_core::ids::SessionId;
    use dsh_core::session_header::SessionHeader;
    use dsh_core_agent::units::u031b::AgentOptions;
    use dsh_core_agent::{CancelCause, LiveAgentRegistry, UserMessage};
    use dsh_core_agent_loop::{
        AssistantFrame, Cancellation, Failure, ModelAdapter, ModelRequest, ModelRoute, ModelStream,
        PreparedModel, StreamChunk,
    };
    use dsh_core_session::units::u023a::LiveSession;
    use dsh_core_tools::units::u022a::ToolRegistry;
    use dsh_prelude::async_trait;
    use dsh_prelude::futures::{StreamExt, stream};
    use dsh_prelude::serde_json::{Value, json};
    use tokio::sync::Notify;

    struct DropProbe {
        dropped: Arc<AtomicBool>,
    }

    impl Drop for DropProbe {
        fn drop(&mut self) {
            self.dropped.store(true, Ordering::SeqCst);
        }
    }

    type CapturedRequests = Arc<Mutex<Vec<Vec<(String, Value)>>>>;

    struct PendingStreamModel {
        dropped: Arc<AtomicBool>,
        requests: CapturedRequests,
    }

    #[async_trait]
    impl ModelAdapter for PendingStreamModel {
        async fn prepare(
            &self,
            route: &ModelRoute,
            _signal: &Cancellation,
        ) -> Result<Box<dyn PreparedModel>, Failure> {
            Ok(Box::new(PendingStreamPrepared {
                route: route.clone(),
                dropped: self.dropped.clone(),
                requests: self.requests.clone(),
            }))
        }
    }

    struct PendingStreamPrepared {
        route: ModelRoute,
        dropped: Arc<AtomicBool>,
        requests: CapturedRequests,
    }

    impl PreparedModel for PendingStreamPrepared {
        fn route(&self) -> &ModelRoute {
            &self.route
        }

        fn stream(
            self: Box<Self>,
            request: ModelRequest,
            _signal: Cancellation,
        ) -> Result<ModelStream, Failure> {
            let captured = request
                .messages
                .iter()
                .map(|message| {
                    let role = match message.message.role {
                        MessageRole::System => "system",
                        MessageRole::Developer => "developer",
                        MessageRole::User => "user",
                        MessageRole::Assistant => "assistant",
                        MessageRole::Tool => "tool",
                    };
                    (role.to_owned(), message.message.content.clone())
                })
                .collect::<Vec<_>>();
            let mut requests = self.requests.lock().expect("captured requests poisoned");
            requests.push(captured);
            let first_request = requests.len() == 1;
            drop(requests);
            let inner = if first_request {
                stream::iter(vec![Ok::<_, Failure>(StreamChunk::TextDelta {
                    index: 0,
                    text: "partial".into(),
                })])
                .chain(stream::pending())
                .boxed()
            } else {
                stream::iter(vec![
                    Ok(StreamChunk::TextDelta {
                        index: 0,
                        text: "continued".into(),
                    }),
                    Ok(StreamChunk::Finish {
                        reason: dsh_core_agent_loop::FinishReason::Stop,
                        replay_state: None,
                    }),
                ])
                .boxed()
            };
            let probe = DropProbe {
                dropped: self.dropped,
            };
            Ok(
                stream::unfold((inner, probe), |(mut inner, probe)| async move {
                    inner.next().await.map(|item| (item, (inner, probe)))
                })
                .boxed(),
            )
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn cancellation_commits_the_streamed_prefix_and_releases_the_model_stream() {
        let header = SessionHeader {
            version: SESSION_FORMAT_VERSION,
            id: SessionId::from("composer-cancel-stream"),
            created_at: 1,
            is_seeded: false,
            cwd: Some("/tmp".into()),
            parent_session: None,
            origin: None,
            delegation_depth: None,
            agent_preset: None,
        };
        let session = LiveSession::new(header, Vec::new()).unwrap();
        let registry = LiveAgentRegistry::new();
        let agent = registry
            .activate(
                session,
                AgentOptions {
                    provider: Some("fixture".into()),
                    model: Some("fixture-model".into()),
                    reasoning_effort: None,
                    max_tokens: None,
                },
            )
            .unwrap();
        let dropped = Arc::new(AtomicBool::new(false));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let composer = AgentTurnComposer::install(
            agent.clone(),
            TurnCompositionServices::new(
                Arc::new(PendingStreamModel {
                    dropped: dropped.clone(),
                    requests: requests.clone(),
                }),
                Arc::new(ToolRegistry::new()),
            ),
        );
        let chunk_seen = Arc::new(Notify::new());
        composer.frames().observe({
            let chunk_seen = chunk_seen.clone();
            move |frame| {
                if matches!(frame, AssistantFrame::Chunk { .. }) {
                    chunk_seen.notify_one();
                }
            }
        });

        agent
            .followup(UserMessage::new_text("stream then hang", "test"))
            .unwrap();
        tokio::time::timeout(Duration::from_secs(2), chunk_seen.notified())
            .await
            .expect("model stream published its first chunk");
        agent.cancel(CancelCause::User, true).unwrap();
        tokio::time::timeout(Duration::from_secs(2), agent.when_idle())
            .await
            .expect("cancelled turn reached quiescence");

        assert!(
            dropped.load(Ordering::SeqCst),
            "the in-flight model stream was not dropped"
        );
        let events = agent.events();
        let kinds = events
            .iter()
            .map(|event| event.kind.as_str())
            .collect::<Vec<_>>();
        let assistant_index = kinds
            .iter()
            .position(|kind| *kind == "assistant/message")
            .expect("interrupted assistant message committed");
        let step_end = kinds
            .iter()
            .position(|kind| *kind == "step/end")
            .expect("step closed");
        let turn_end = kinds
            .iter()
            .position(|kind| *kind == "turn/end")
            .expect("turn closed");
        assert!(assistant_index < step_end, "events: {kinds:?}");
        assert!(step_end < turn_end, "events: {kinds:?}");

        let assistant = &events[assistant_index];
        assert_eq!(assistant.data.get("interrupted"), Some(&json!(true)));
        assert_eq!(
            assistant.data.pointer("/message/content"),
            Some(&json!([{ "type": "text", "text": "partial" }]))
        );
        let stream = assistant
            .data
            .get("stream")
            .and_then(|stream| stream.as_array())
            .expect("assistant stream records");
        assert!(
            stream.iter().any(|record| {
                record.get("type").and_then(|kind| kind.as_str()) == Some("text-chunks")
                    && record.get("texts") == Some(&json!(["partial"]))
            }),
            "stream records: {stream:?}"
        );
        assert_eq!(
            events[turn_end].data.get("reason"),
            Some(&json!({ "kind": "aborted", "reason": { "kind": "user" } }))
        );
        assert_eq!(composer.last_error(), None);

        agent
            .followup(UserMessage::new_text("continue", "test"))
            .unwrap();
        for _ in 0..100 {
            if agent
                .events()
                .iter()
                .filter(|event| event.kind == "turn/end")
                .count()
                == 2
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let events = agent.events();
        assert_eq!(
            events
                .iter()
                .filter(|event| event.kind == "turn/end")
                .count(),
            2,
            "continuation turn did not settle"
        );
        let requests = requests.lock().expect("captured requests poisoned");
        assert!(requests.len() >= 2, "requests: {requests:?}");
        assert!(
            requests[1].iter().any(|(role, content)| {
                role == "assistant" && content == &json!([{ "type": "text", "text": "partial" }])
            }),
            "second request did not replay the interrupted prefix: {requests:?}"
        );
        assert_eq!(composer.last_error(), None);
    }
}
