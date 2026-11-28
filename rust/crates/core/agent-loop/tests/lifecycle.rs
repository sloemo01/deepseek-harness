use dsh_core::{
    SessionSeq,
    events::{Message, MessageRole},
};
use dsh_core_agent_loop::*;
use dsh_prelude::{
    async_trait,
    futures::{Future, StreamExt, stream},
    serde_json::{Value, json},
    tokio::{self, sync::Notify},
};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};

enum Observed {
    Event(TurnEvent),
    Frame(AssistantFrame),
    ModelRequest(Vec<ModelMessage>),
    ToolExecution(String),
    ToolDisposal,
    Error { turn: u64, description: String },
}

#[derive(Default)]
struct Fixture {
    observed: Mutex<Vec<Observed>>,
    streams: Mutex<VecDeque<ModelStream>>,
    step_inputs: Mutex<VecDeque<Vec<Message>>>,
    fail_event: Option<&'static str>,
    fail_tool_execution: Option<Failure>,
    block_tool: bool,
    tool_started: Notify,
    tool_cancelled: Notify,
    release_tool: Notify,
    cancel_on_tool_call: Mutex<Option<Arc<AgentLoop>>>,
    chunk_seen: Notify,
}

#[async_trait]
impl TurnSession for Fixture {
    async fn commit(&self, event: TurnEvent) -> Result<SessionSeq, Failure> {
        if self.fail_event == Some(event.kind()) {
            return Err(Failure::new("WRITE_FAILED", "injected commit failure"));
        }
        let cancel_driver = if matches!(&event, TurnEvent::ToolCall { .. }) {
            self.cancel_on_tool_call.lock().unwrap().clone()
        } else {
            None
        };
        let seq = {
            let mut observed = self.observed.lock().unwrap();
            let seq = observed
                .iter()
                .filter(|entry| matches!(entry, Observed::Event(_)))
                .count() as u64;
            observed.push(Observed::Event(event));
            seq
        };
        if let Some(driver) = cancel_driver {
            driver.cancel(CancelCause::User);
        }
        Ok(seq.try_into().unwrap())
    }

    async fn current_header(&self) -> Result<Option<RequestHeader>, Failure> {
        Ok(self
            .observed
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find_map(|entry| match entry {
                Observed::Event(TurnEvent::RequestHeader { header, .. }) => Some(header.clone()),
                _ => None,
            }))
    }

    async fn claim_step_input(&self, _position: StepPosition) -> Result<Vec<Message>, Failure> {
        Ok(self
            .step_inputs
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_default())
    }

    async fn model_messages(&self) -> Result<Vec<ModelMessage>, Failure> {
        Ok(self
            .observed
            .lock()
            .unwrap()
            .iter()
            .filter_map(|entry| match entry {
                Observed::Event(TurnEvent::Input { message, .. }) => Some(message.clone().into()),
                Observed::Event(TurnEvent::AssistantMessage(message)) => Some(ModelMessage {
                    message: Message {
                        role: MessageRole::Assistant,
                        content: json!(message.blocks),
                        id: None,
                        source: None,
                        name: None,
                    },
                    replay_state: message.replay_state.clone(),
                    tool_call_id: None,
                    is_error: false,
                }),
                Observed::Event(TurnEvent::ToolResult {
                    call_id, result, ..
                }) => Some(ModelMessage {
                    message: Message {
                        role: MessageRole::Tool,
                        content: match result {
                            ToolResult::Output(output) => output.clone(),
                            ToolResult::Error(_) => Value::Null,
                        },
                        id: None,
                        source: None,
                        name: None,
                    },
                    replay_state: None,
                    tool_call_id: Some(call_id.clone()),
                    is_error: matches!(result, ToolResult::Error(_)),
                }),
                _ => None,
            })
            .collect())
    }

    fn publish_assistant_frame(&self, frame: AssistantFrame) {
        if matches!(frame, AssistantFrame::Chunk { .. }) {
            self.chunk_seen.notify_one();
        }
        self.observed.lock().unwrap().push(Observed::Frame(frame));
    }

    fn report_turn_error(&self, turn: u64, error: &TurnError) {
        self.observed.lock().unwrap().push(Observed::Error {
            turn,
            description: error.to_string(),
        });
    }
}

struct Adapter(Arc<Fixture>);

#[async_trait]
impl ModelAdapter for Adapter {
    async fn prepare(
        &self,
        route: &ModelRoute,
        _signal: &Cancellation,
    ) -> Result<Box<dyn PreparedModel>, Failure> {
        Ok(Box::new(Prepared {
            fixture: self.0.clone(),
            route: route.clone(),
        }))
    }
}

struct Prepared {
    fixture: Arc<Fixture>,
    route: ModelRoute,
}

impl PreparedModel for Prepared {
    fn route(&self) -> &ModelRoute {
        &self.route
    }

    fn stream(
        self: Box<Self>,
        request: ModelRequest,
        _signal: Cancellation,
    ) -> Result<ModelStream, Failure> {
        self.fixture
            .observed
            .lock()
            .unwrap()
            .push(Observed::ModelRequest(request.messages));
        Ok(self.fixture.streams.lock().unwrap().pop_front().unwrap())
    }
}

#[async_trait]
impl ToolResolver for Adapter {
    async fn resolve(
        &self,
        _position: StepPosition,
        _route: &ModelRoute,
        _signal: &Cancellation,
    ) -> Result<Box<dyn StepTools>, Failure> {
        Ok(Box::new(Adapter(self.0.clone())))
    }
}

#[async_trait]
impl StepTools for Adapter {
    fn definitions(&self) -> &[ToolDefinition] {
        &[]
    }

    async fn execute(
        &self,
        call: &ToolRequest,
        signal: &Cancellation,
    ) -> Result<ToolOutcome, Failure> {
        self.0
            .observed
            .lock()
            .unwrap()
            .push(Observed::ToolExecution(call.id.as_str().to_owned()));
        if let Some(failure) = &self.0.fail_tool_execution {
            return Err(failure.clone());
        }
        if self.0.block_tool {
            self.0.tool_started.notify_one();
            signal.cancelled().await;
            self.0.tool_cancelled.notify_one();
            self.0.release_tool.notified().await;
            return Ok(ToolOutcome::Interrupted);
        }
        Ok(ToolOutcome::Success {
            output: json!("tool output"),
            concludes_turn: false,
        })
    }

    async fn dispose(self: Box<Self>) -> Result<(), Failure> {
        self.0.observed.lock().unwrap().push(Observed::ToolDisposal);
        Ok(())
    }
}

impl Fixture {
    fn driver(self: &Arc<Self>) -> Arc<AgentLoop> {
        let adapter = Arc::new(Adapter(self.clone()));
        Arc::new(AgentLoop::new(
            "fixture".into(),
            0,
            self.clone(),
            adapter.clone(),
            adapter,
        ))
    }

    fn queue(&self, chunks: impl IntoIterator<IntoIter: Send + 'static, Item = StreamChunk>) {
        self.streams
            .lock()
            .unwrap()
            .push_back(stream::iter(chunks.into_iter().map(Ok)).boxed());
    }
}

fn run(scenario: impl Future<Output = ()>) {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap()
        .block_on(async {
            tokio::time::timeout(Duration::from_secs(5), scenario)
                .await
                .unwrap();
        });
}

fn input() -> TurnInput {
    TurnInput {
        route: ModelRoute {
            provider: "fixture".into(),
            model: "model".into(),
            reasoning_effort: None,
            max_tokens: None,
        },
        messages: vec![Message {
            role: MessageRole::User,
            content: json!("prompt"),
            id: None,
            source: None,
            name: None,
        }],
    }
}

fn text_delta(text: &str) -> StreamChunk {
    StreamChunk::TextDelta {
        index: 1,
        text: text.into(),
    }
}

fn call_delta(index: u64, id: &str) -> StreamChunk {
    StreamChunk::ToolCallDelta {
        index,
        id: id.into(),
        name: Some("fixture_tool".into()),
        arguments_delta: "{}".into(),
    }
}

fn trace(observed: &[Observed]) -> Vec<&str> {
    observed
        .iter()
        .map(|entry| match entry {
            Observed::Event(event) => event.kind(),
            Observed::Frame(AssistantFrame::Start { .. }) => "stream/start",
            Observed::Frame(AssistantFrame::Chunk { .. }) => "stream/chunk",
            Observed::Frame(AssistantFrame::End { .. }) => "stream/end",
            Observed::ModelRequest(_) => "model/request",
            Observed::ToolExecution(_) => "tool/execute",
            Observed::ToolDisposal => "tools/dispose",
            Observed::Error { .. } => "agent/error",
        })
        .collect()
}

#[test]
fn tool_result_enters_the_next_committed_model_request() {
    run(async {
        let fixture = Arc::new(Fixture::default());
        fixture.queue([call_delta(0, "first")]);
        fixture.queue([text_delta("answer")]);
        assert_eq!(
            fixture.driver().run_turn(input()).await.unwrap(),
            TurnEndReason::Completed
        );
        let observed = fixture.observed.lock().unwrap();
        assert_eq!(
            trace(&observed),
            [
                "turn/start",
                "step/start",
                "user/message",
                "request/header",
                "model/request",
                "stream/start",
                "stream/chunk",
                "assistant/message",
                "stream/end",
                "tool/call",
                "tool/execute",
                "tool/result",
                "step/end",
                "tools/dispose",
                "step/start",
                "model/request",
                "stream/start",
                "stream/chunk",
                "assistant/message",
                "stream/end",
                "step/end",
                "tools/dispose",
                "turn/end",
            ]
        );
        assert!(matches!(
            &observed[15],
            Observed::ModelRequest(messages)
                if messages.iter().map(|message| message.message.role).eq([MessageRole::User, MessageRole::Assistant, MessageRole::Tool])
                && messages[2].tool_call_id.as_ref().unwrap().as_str() == "first"
                && messages[2].message.content == json!("tool output")
        ));
        assert!(matches!(&observed[10], Observed::ToolExecution(id) if id == "first"));
        assert!(matches!(
            &observed[19], Observed::Frame(AssistantFrame::End {
                revision: 6, index: 1, outcome: AssistantSettlement::Committed {
                    event_type: AssistantEventType::Message, seq,
                }, ..
            }) if seq.get() == 9
        ));
    });
}

#[test]
fn assistant_message_retains_compact_delta_runs_not_a_second_raw_chunk_log() {
    run(async {
        let fixture = Arc::new(Fixture::default());
        fixture.queue([
            text_delta("he"),
            text_delta("llo"),
            StreamChunk::Finish {
                reason: FinishReason::Stop,
                replay_state: None,
            },
        ]);
        assert_eq!(
            fixture.driver().run_turn(input()).await.unwrap(),
            TurnEndReason::Completed
        );
        let observed = fixture.observed.lock().unwrap();
        let message = observed
            .iter()
            .find_map(|entry| match entry {
                Observed::Event(TurnEvent::AssistantMessage(message)) => Some(message),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            message.stream.len(),
            2,
            "same-index deltas must compact into one run plus the finish chunk"
        );
        assert!(matches!(
            &message.stream[0],
            AssistantStreamRecord::TextChunks { texts, dt, .. }
                if texts == &["he".to_owned(), "llo".to_owned()] && dt.len() == 1
        ));
        assert!(matches!(
            &message.stream[1],
            AssistantStreamRecord::Chunk {
                chunk: StreamChunk::Finish {
                    reason: FinishReason::Stop,
                    ..
                },
                ..
            }
        ));
    });
}

#[test]
fn externally_cancelled_signal_is_visible_before_turn_admission() {
    run(async {
        let fixture = Arc::new(Fixture::default());
        fixture.queue([text_delta("must not run")]);
        let driver = fixture.driver();
        let (source, external) = dsh_core_agent::CancelSource::new();
        assert!(source.cancel(CancelCause::User));

        assert_eq!(
            driver
                .run_turn_with_cancellation(input(), Some(external))
                .await
                .unwrap(),
            TurnEndReason::Aborted {
                reason: CancelCause::User
            }
        );
        let observed = fixture.observed.lock().unwrap();
        assert!(
            !observed
                .iter()
                .any(|entry| matches!(entry, Observed::ModelRequest(_)))
        );
    });
}

#[test]
fn next_step_input_continues_a_completed_turn_without_a_new_turn_boundary() {
    run(async {
        let fixture = Arc::new(Fixture::default());
        let steering = Message {
            role: MessageRole::User,
            content: json!("steering"),
            id: None,
            source: None,
            name: None,
        };
        fixture
            .step_inputs
            .lock()
            .unwrap()
            .push_back(vec![steering]);
        fixture.queue([
            text_delta("first"),
            StreamChunk::Finish {
                reason: FinishReason::Stop,
                replay_state: None,
            },
        ]);
        fixture.queue([
            text_delta("second"),
            StreamChunk::Finish {
                reason: FinishReason::Stop,
                replay_state: None,
            },
        ]);

        assert_eq!(
            fixture.driver().run_turn(input()).await.unwrap(),
            TurnEndReason::Completed
        );
        let observed = fixture.observed.lock().unwrap();
        assert_eq!(
            observed
                .iter()
                .filter(|entry| matches!(entry, Observed::Event(TurnEvent::StepStart(_))))
                .count(),
            2
        );
        assert_eq!(
            observed
                .iter()
                .filter(|entry| matches!(entry, Observed::Event(TurnEvent::TurnStart { .. })))
                .count(),
            1
        );
        assert!(observed.iter().any(|entry| matches!(
            entry,
            Observed::Event(TurnEvent::Input {
                position: StepPosition { turn: 1, step: 2 },
                message,
            }) if message.content == json!("steering")
        )));
    });
}

#[test]
fn cancellation_commits_the_visible_prefix_and_balances_the_turn() {
    run(async {
        let fixture = Arc::new(Fixture::default());
        let pending = stream::iter([Ok(text_delta("partial")), Ok(call_delta(2, "unfinished"))])
            .chain(stream::pending())
            .boxed();
        fixture.streams.lock().unwrap().push_back(pending);
        let driver = fixture.driver();
        let worker = tokio::spawn({
            let driver = driver.clone();
            async move { driver.run_turn(input()).await }
        });
        fixture.chunk_seen.notified().await;
        assert!(driver.cancel(CancelCause::User));
        assert!(!driver.cancel(CancelCause::Parent));
        assert_eq!(
            worker.await.unwrap().unwrap(),
            TurnEndReason::Aborted {
                reason: CancelCause::User
            }
        );

        let observed = fixture.observed.lock().unwrap();
        assert!(observed.iter().any(|entry| matches!(
            entry, Observed::Event(TurnEvent::AssistantMessage(message))
                if message.interrupted && message.blocks == [ContentBlock::Text { text: "partial".into() }]
        )));
        let trace = trace(&observed);
        assert!(trace.ends_with(&[
            "assistant/message",
            "stream/end",
            "step/end",
            "tools/dispose",
            "turn/end"
        ]));
        assert!(!trace.contains(&"tool/execute"));
    });
}

#[test]
fn cancellation_after_call_record_but_before_dispatch_is_known_not_unknown() {
    run(async {
        let fixture = Arc::new(Fixture::default());
        fixture.queue([call_delta(0, "recorded"), call_delta(1, "queued")]);
        let driver = fixture.driver();
        *fixture.cancel_on_tool_call.lock().unwrap() = Some(driver.clone());
        assert_eq!(
            driver.run_turn(input()).await.unwrap(),
            TurnEndReason::Aborted {
                reason: CancelCause::User
            }
        );

        let observed = fixture.observed.lock().unwrap();
        assert!(!trace(&observed).contains(&"tool/execute"));
        let recovered: Vec<_> = observed
            .iter()
            .filter_map(|entry| match entry {
                Observed::Event(TurnEvent::ToolResult {
                    call_id,
                    call_seq,
                    result: ToolResult::Error(error),
                    ..
                }) => Some((
                    call_id.as_str(),
                    call_seq.is_some(),
                    error.code.as_deref(),
                    error.content.clone(),
                )),
                _ => None,
            })
            .collect();
        assert_eq!(
            recovered,
            [
                (
                    "recorded",
                    true,
                    Some("ABORTED_BEFORE_DISPATCH"),
                    vec![
                        json!({ "type": "text", "text": "Error: tool call aborted before dispatch" })
                    ]
                ),
                (
                    "queued",
                    true,
                    Some("ABORTED_BEFORE_DISPATCH"),
                    vec![
                        json!({ "type": "text", "text": "Error: tool call aborted before dispatch" })
                    ]
                )
            ]
        );
    });
}

#[test]
fn infrastructure_tool_failure_recovers_unknown_outcomes_and_reports_the_turn_error() {
    run(async {
        let fixture = Arc::new(Fixture {
            fail_tool_execution: Some(Failure::new("EXECUTOR_INFRA", "executor exploded")),
            ..Fixture::default()
        });
        fixture.queue([call_delta(0, "started"), call_delta(1, "queued")]);
        let result = fixture.driver().run_turn(input()).await;
        assert!(matches!(
            result,
            Err(TurnError::Work {
                stage: WorkStage::ToolExecution,
                failure,
                ..
            }) if failure.code == "EXECUTOR_INFRA"
        ));

        let observed = fixture.observed.lock().unwrap();
        let recovered: Vec<_> = observed
            .iter()
            .filter_map(|entry| match entry {
                Observed::Event(TurnEvent::ToolResult {
                    call_id,
                    call_seq,
                    result: ToolResult::Error(error),
                    ..
                }) => Some((call_id.as_str(), call_seq.is_some(), error.code.as_deref())),
                _ => None,
            })
            .collect();
        assert_eq!(
            recovered,
            [
                ("started", true, Some("TOOL_OUTCOME_UNKNOWN")),
                ("queued", false, Some("TOOL_NOT_STARTED"))
            ]
        );
        assert!(matches!(
            observed.iter().rev().find_map(|entry| match entry {
                Observed::Event(TurnEvent::TurnEnd { reason, .. }) => Some(reason),
                _ => None,
            }),
            Some(TurnEndReason::Error { error }) if error.code == "EXECUTOR_INFRA"
        ));
        assert!(matches!(
            observed.last(),
            Some(Observed::Error { turn: 1, description })
                if description.contains("EXECUTOR_INFRA") && description.contains("executor exploded")
        ));
    });
}

#[test]
fn disposal_stops_admission_and_drains_a_detached_tool_with_both_disposers_waiting() {
    run(async {
        let fixture = Arc::new(Fixture {
            block_tool: true,
            ..Fixture::default()
        });
        fixture.queue([call_delta(0, "started"), call_delta(1, "queued")]);
        let driver = fixture.driver();
        let waiter = tokio::spawn({
            let driver = driver.clone();
            async move { driver.run_turn(input()).await }
        });
        fixture.tool_started.notified().await;
        assert!(matches!(
            driver.run_turn(input()).await,
            Err(TurnError::Busy)
        ));
        waiter.abort();
        assert!(waiter.await.unwrap_err().is_cancelled());

        let mut first = Box::pin(driver.dispose());
        let mut second = Box::pin(driver.dispose());
        assert!(dsh_prelude::futures::poll!(first.as_mut()).is_pending());
        assert!(dsh_prelude::futures::poll!(second.as_mut()).is_pending());
        fixture.tool_cancelled.notified().await;
        assert!(matches!(
            driver.run_turn(input()).await,
            Err(TurnError::Closed)
        ));
        fixture.release_tool.notify_one();
        tokio::join!(first, second);

        let observed = fixture.observed.lock().unwrap();
        assert!(trace(&observed).ends_with(&[
            "tool/call",
            "tool/execute",
            "tool/result",
            "tool/call",
            "tool/result",
            "step/end",
            "tools/dispose",
            "turn/end",
        ]));
        let recovered: Vec<_> = observed
            .iter()
            .filter_map(|entry| match entry {
                Observed::Event(TurnEvent::ToolResult {
                    call_id,
                    call_seq,
                    result: ToolResult::Error(error),
                    ..
                }) => Some((call_id.as_str(), call_seq.is_some(), error.code.as_deref())),
                _ => None,
            })
            .collect();
        assert_eq!(
            recovered,
            [
                ("started", true, Some("TOOL_OUTCOME_UNKNOWN")),
                ("queued", true, Some("ABORTED_BEFORE_DISPATCH"))
            ]
        );
        assert!(matches!(
            observed.last(),
            Some(Observed::Event(TurnEvent::TurnEnd {
                reason: TurnEndReason::Aborted {
                    reason: CancelCause::Disposed
                },
                ..
            }))
        ));
    });
}

#[test]
fn provider_failure_and_rejected_settlement_keep_both_errors_and_abandon_the_stream() {
    run(async {
        let fixture = Arc::new(Fixture {
            fail_event: Some("assistant/attempt"),
            ..Fixture::default()
        });
        fixture.queue([StreamChunk::Finish {
            reason: FinishReason::Error {
                failure: Failure::new("PROVIDER_FAILURE", "injected provider error"),
            },
            replay_state: None,
        }]);
        let driver = fixture.driver();
        let result = driver.run_turn(input()).await;
        assert!(
            matches!(result, Err(TurnError::Settlement { primary, settlement })
                if matches!(primary.as_ref(), TurnError::Work { failure, .. } if failure.code == "PROVIDER_FAILURE")
                && matches!(settlement.as_ref(), TurnError::Session { operation: "assistant/attempt", .. })
            )
        );
        assert!(matches!(
            driver.run_turn(input()).await,
            Err(TurnError::Closed)
        ));
        let observed = fixture.observed.lock().unwrap();
        assert!(trace(&observed).ends_with(&[
            "stream/chunk",
            "stream/end",
            "tools/dispose",
            "agent/error"
        ]));
        assert!(observed.iter().any(|entry| matches!(
            entry,
            Observed::Frame(AssistantFrame::End {
                index: 1,
                outcome: AssistantSettlement::Abandoned,
                ..
            })
        )));
        assert!(
            matches!(observed.last(), Some(Observed::Error { turn: 1, description })
                if description.contains("PROVIDER_FAILURE") && description.contains("WRITE_FAILED")
            )
        );
    });
}

#[test]
fn max_tokens_omits_tool_calls_and_prunes_aligned_replay_metadata() {
    run(async {
        let fixture = Arc::new(Fixture::default());
        fixture.queue([
            call_delta(0, "partial"),
            text_delta("answer"),
            StreamChunk::Finish {
                reason: FinishReason::MaxTokens,
                replay_state: Some(ReplayState {
                    response: json!("provider"),
                    blocks: Some(vec![json!(0), json!(1)]),
                }),
            },
        ]);
        assert_eq!(
            fixture.driver().run_turn(input()).await.unwrap(),
            TurnEndReason::MaxTokens
        );
        let observed = fixture.observed.lock().unwrap();
        assert!(!trace(&observed).contains(&"tool/execute"));
        assert!(observed.iter().any(|entry| matches!(
            entry, Observed::Event(TurnEvent::AssistantMessage(message))
                if message.blocks == [ContentBlock::Text { text: "answer".into() }]
                && message.replay_state.as_ref().unwrap().blocks == Some(vec![json!(1)])
        )));
    });
}
