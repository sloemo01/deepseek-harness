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
                    Ok(vec![ContentBlock::Text {
                        text: value
                            .get("text")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .into(),
                    }])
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
        let kinds = agent
            .events()
            .into_iter()
            .map(|event| event.kind)
            .collect::<Vec<_>>();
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
    async fn cancellation_commits_exact_unknown_and_not_started_recovery_results() {
        let started = Arc::new(Notify::new());
        let agent = fixture_agent("composer-tool-unknown-outcome");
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
        assert_eq!(calls.len(), 1, "events: {events:?}");
        assert_eq!(results.len(), 2, "events: {events:?}");

        let unknown = results[0];
        let unknown_text = "The tool call was interrupted after it was recorded, but no result was durably recorded. Its outcome is unknown. Decide whether to retry from the tool semantics: retry only if the operation is read-only or idempotent; if it may have side effects, first verify external state or ask the user. Do not retry blindly.";
        assert_eq!(unknown.data["error"]["code"], json!("TOOL_OUTCOME_UNKNOWN"));
        assert_eq!(
            unknown.data["error"]["name"],
            json!("ToolOutcomeUnknownError")
        );
        assert_eq!(
            unknown.data["message"]["content"],
            json!([{ "type": "text", "text": unknown_text }])
        );
        assert_eq!(unknown.seq.get(), 8);
        assert_eq!(
            unknown.data["message"]["id"],
            json!("interrupted-tool-result-fixture-call-8")
        );
        assert_eq!(unknown.source_event_seqs, Some(json!([calls[0].seq.get()])));

        let not_started = results[1];
        let not_started_text = "The tool call was interrupted before the Harness recorded it as started. Retry it if it is still needed.";
        assert_eq!(not_started.data["error"]["code"], json!("TOOL_NOT_STARTED"));
        assert_eq!(
            not_started.data["error"]["name"],
            json!("ToolNotStartedError")
        );
        assert_eq!(
            not_started.data["message"]["content"],
            json!([{ "type": "text", "text": not_started_text }])
        );
        assert_eq!(not_started.seq.get(), 9);
        assert_eq!(
            not_started.data["message"]["id"],
            json!("interrupted-tool-result-fixture-call-2-9")
        );
        assert_eq!(not_started.source_event_seqs, None);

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
}
