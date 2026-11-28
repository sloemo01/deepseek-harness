//! Production turn-execution composition over the live Agent, agent-loop driver,
//! canonical tool registry, and OpenAI-compatible streaming provider client.
//!
//! This module is the bridge between independently migrated planes. It deliberately
//! keeps provider wire handling in `dsh-llm-llm`, tool policy in `dsh-core-tools`,
//! durable session validation in `dsh-core-session`, and turn mechanics in
//! `dsh-core-agent-loop`; the code here owns only adaptation and composition.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};

use dsh_core::events::MessageRole;
use dsh_core::{SessionSeq, events::Message as LoopMessage};
use dsh_core_agent::{Agent, CancelCause, InboxTarget, UserMessage};
use dsh_core_agent_loop::{
    AgentLoop, AssistantFrame, Failure, ModelAdapter, ModelRequest, ModelRoute, ModelStream,
    PreparedModel, RequestHeader, StepPosition, StepTools, StreamChunk, ToolDefinition, ToolError,
    ToolOutcome, ToolRequest, ToolResolver, ToolResult, TurnEndReason, TurnError, TurnEvent,
    TurnInput, TurnSession,
};
use dsh_core_session::units::u023a::derive_messages;
use dsh_core_tools::units::u022a::ToolRegistry;
use dsh_core_tools::units::u022b::{
    HarnessError, ResolvedToolSet, TOOL_ABORTED, ToolExecutionInput, ToolSignal,
};
use dsh_llm_llm::chat_completions::{
    ChatCompletions, ChatConfig, ChatEvent, FinishReason as ChatFinishReason, ProviderError,
    ProviderErrorKind, RetryPolicy,
};
use dsh_prelude::async_trait;
use dsh_prelude::futures::channel::mpsc;
use dsh_prelude::futures::{StreamExt, stream};
use dsh_prelude::serde_json::{Map, Value, json};
use dsh_prelude::tokio;
use dsh_prelude::uuid::Uuid;
use tokio_util::sync::CancellationToken;

use crate::units::u002::assistant_stream::{AssistantStreamAccumulator, TimedStreamChunk};

fn failure(code: impl Into<String>, message: impl Into<String>) -> Failure {
    Failure::new(code, message)
}

fn session_failure(error: impl std::fmt::Display) -> Failure {
    failure("SESSION_WRITE_FAILED", error.to_string())
}

fn content_value(content: &Value) -> Value {
    match content {
        Value::String(text) => json!([{ "type": "text", "text": text }]),
        Value::Array(_) => content.clone(),
        other => json!([{ "type": "text", "text": other.to_string() }]),
    }
}

fn default_source(role: MessageRole) -> Value {
    match role {
        MessageRole::System => json!({ "kind": "system-prompt" }),
        MessageRole::Developer => json!({ "kind": "agent-loop" }),
        MessageRole::User => json!({ "kind": "user" }),
        MessageRole::Assistant => json!({ "kind": "model" }),
        MessageRole::Tool => json!({ "kind": "tool" }),
    }
}

/// Canonical durable message carried through the loop contract. Metadata is
/// optional in the generic contract, but production composition always fills it.
pub fn canonical_loop_message(message: &LoopMessage) -> Value {
    let role = match message.role {
        MessageRole::System => "system",
        MessageRole::Developer => "developer",
        MessageRole::User => "user",
        MessageRole::Assistant => "assistant",
        MessageRole::Tool => "tool",
    };
    json!({
        "id": message.id.clone().unwrap_or_else(|| Uuid::new_v4().to_string()),
        "role": role,
        "content": content_value(&message.content),
        "source": message.source.clone().unwrap_or_else(|| default_source(message.role)),
    })
}

/// Convert one durable inbox user message into loop input without dropping its
/// stable identity or RPC provenance.
pub fn loop_message_from_user(value: &Value) -> Result<LoopMessage, Failure> {
    let role = value.get("role").and_then(Value::as_str).unwrap_or("user");
    if role != "user" {
        return Err(failure(
            "INVALID_INBOX_MESSAGE",
            "the agent inbox accepted a non-user message",
        ));
    }
    let content = value
        .get("content")
        .cloned()
        .ok_or_else(|| failure("INVALID_INBOX_MESSAGE", "inbox message has no content"))?;
    Ok(LoopMessage {
        role: MessageRole::User,
        content,
        id: value.get("id").and_then(Value::as_str).map(str::to_owned),
        source: value.get("source").cloned(),
        name: None,
    })
}

fn compact_stream(stream: &[dsh_core_agent_loop::TimedChunk]) -> Result<Vec<Value>, Failure> {
    let mut compact = AssistantStreamAccumulator::default();
    for timed in stream {
        let chunk = dsh_prelude::serde_json::to_value(&timed.chunk).map_err(|error| {
            failure(
                "STREAM_SERIALIZATION_FAILED",
                format!("failed to serialize assistant stream chunk: {error}"),
            )
        })?;
        compact
            .push(TimedStreamChunk {
                time: timed.time,
                chunk,
            })
            .map_err(|error| failure("STREAM_COMPACTION_FAILED", error))?;
    }
    Ok(compact.snapshot())
}

fn position(position: StepPosition) -> (u64, u64) {
    (position.turn, position.step)
}

fn header_payload(header: &RequestHeader, reason: dsh_core_agent_loop::HeaderReason) -> Value {
    let mut config = Map::new();
    config.insert("provider".into(), header.config.provider.clone().into());
    config.insert("model".into(), header.config.model.clone().into());
    if let Some(effort) = &header.config.reasoning_effort {
        config.insert("reasoningEffort".into(), effort.clone().into());
    }
    if let Some(max_tokens) = header.config.max_tokens {
        config.insert("maxTokens".into(), max_tokens.into());
    }
    let mut header_value = Map::new();
    header_value.insert("config".into(), Value::Object(config));
    if !header.tools.is_empty() {
        header_value.insert(
            "tools".into(),
            dsh_prelude::serde_json::to_value(&header.tools).unwrap_or(Value::Null),
        );
    }
    json!({
        "header": Value::Object(header_value),
        "reason": match reason {
            dsh_core_agent_loop::HeaderReason::Initial => "initial",
            dsh_core_agent_loop::HeaderReason::Resume => "resume",
            dsh_core_agent_loop::HeaderReason::Change => "change",
        },
    })
}

fn tool_output_parts(output: &Value) -> (Vec<Value>, Option<Value>) {
    if let Some(object) = output.as_object()
        && let Some(content) = object.get("content").and_then(Value::as_array)
    {
        return (
            content.clone(),
            object.get("meta").cloned().filter(|meta| !meta.is_null()),
        );
    }
    if let Some(content) = output.as_array() {
        return (content.clone(), None);
    }
    let text = output
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| output.to_string());
    (vec![json!({ "type": "text", "text": text })], None)
}

fn tool_result_payload(
    position_value: StepPosition,
    call_id: &str,
    result: &ToolResult,
    next_seq: u64,
) -> Result<Value, Failure> {
    let (turn, step) = position(position_value);
    let (content, is_error, error, meta) = match result {
        ToolResult::Output(output) => {
            let (content, meta) = tool_output_parts(output);
            (content, false, None, meta)
        }
        ToolResult::Error(tool_failure) => {
            let info = tool_failure.code.as_ref().map(|code| {
                let mut info = Map::new();
                info.insert(
                    "name".into(),
                    tool_failure
                        .name
                        .clone()
                        .unwrap_or_else(|| "HarnessError".into())
                        .into(),
                );
                info.insert("code".into(), code.clone().into());
                if let Some(reason) = &tool_failure.reason {
                    info.insert("reason".into(), reason.clone().into());
                }
                Value::Object(info)
            });
            (
                tool_failure.content.clone(),
                true,
                info,
                tool_failure.meta.clone(),
            )
        }
    };
    let mut data = Map::new();
    data.insert("turn".into(), turn.into());
    data.insert("step".into(), step.into());
    let recovery = matches!(
        error
            .as_ref()
            .and_then(|info| info.get("code"))
            .and_then(Value::as_str),
        Some("TOOL_OUTCOME_UNKNOWN" | "TOOL_NOT_STARTED")
    );
    let message_id = if recovery {
        format!("interrupted-tool-result-{call_id}-{next_seq}")
    } else {
        Uuid::new_v4().to_string()
    };
    data.insert(
        "message".into(),
        json!({
            "id": message_id,
            "role": "tool",
            "content": content,
            "source": { "kind": "tool", "callId": call_id },
            "toolCallId": call_id,
            "isError": is_error,
        }),
    );
    if let Some(error) = error {
        data.insert("error".into(), error);
    }
    if let Some(meta) = meta {
        data.insert("meta".into(), meta);
    }
    Ok(Value::Object(data))
}

fn event_payload(
    event: &TurnEvent,
    next_seq: u64,
) -> Result<(String, Value, Option<Value>, Option<Value>), Failure> {
    let append = Some(json!("append"));
    Ok(match event {
        TurnEvent::TurnStart { turn } => ("turn/start".into(), json!({ "turn": turn }), None, None),
        TurnEvent::TurnEnd { turn, reason } => (
            "turn/end".into(),
            json!({
                "turn": turn,
                "reason": dsh_prelude::serde_json::to_value(reason).map_err(|error| failure("TURN_EVENT_SERIALIZATION_FAILED", error.to_string()))?,
            }),
            None,
            None,
        ),
        TurnEvent::StepStart(position_value) | TurnEvent::StepEnd(position_value) => {
            let (turn, step) = position(*position_value);
            (
                if matches!(event, TurnEvent::StepStart(_)) {
                    "step/start"
                } else {
                    "step/end"
                }
                .into(),
                json!({ "turn": turn, "step": step }),
                None,
                None,
            )
        }
        TurnEvent::Input {
            position: position_value,
            message,
        } => {
            let (turn, step) = position(*position_value);
            let canonical = canonical_loop_message(message);
            match message.role {
                MessageRole::User => ("user/message".into(), canonical, append, None),
                MessageRole::Developer => (
                    "developer/message".into(),
                    json!({ "turn": turn, "step": step, "message": canonical }),
                    append,
                    None,
                ),
                MessageRole::System => (
                    "system/message".into(),
                    json!({ "turn": turn, "step": step, "message": canonical }),
                    append,
                    None,
                ),
                MessageRole::Assistant | MessageRole::Tool => {
                    return Err(failure(
                        "INVALID_INPUT_ROLE",
                        "turn input cannot write assistant or tool messages",
                    ));
                }
            }
        }
        TurnEvent::RequestHeader { header, reason } => (
            "request/header".into(),
            header_payload(header, *reason),
            None,
            None,
        ),
        TurnEvent::AssistantMessage(message) => {
            let (turn, step) = position(message.position);
            let mut source = Map::new();
            source.insert("kind".into(), "model".into());
            source.insert("provider".into(), message.route.provider.clone().into());
            source.insert("model".into(), message.route.model.clone().into());
            if let Some(replay) = &message.replay_state {
                source.insert(
                    "replayState".into(),
                    dsh_prelude::serde_json::to_value(replay).map_err(|error| {
                        failure("REPLAY_SERIALIZATION_FAILED", error.to_string())
                    })?,
                );
            }
            let mut data = Map::new();
            data.insert("turn".into(), turn.into());
            data.insert("step".into(), step.into());
            data.insert(
                "message".into(),
                json!({
                    "id": Uuid::new_v4().to_string(),
                    "role": "assistant",
                    "content": dsh_prelude::serde_json::to_value(&message.blocks).map_err(|error| failure("ASSISTANT_CONTENT_SERIALIZATION_FAILED", error.to_string()))?,
                    "source": Value::Object(source),
                }),
            );
            data.insert("stream".into(), compact_stream(&message.stream)?.into());
            if let Some(usage) = &message.usage {
                data.insert(
                    "usage".into(),
                    dsh_prelude::serde_json::to_value(usage).map_err(|error| {
                        failure("USAGE_SERIALIZATION_FAILED", error.to_string())
                    })?,
                );
            }
            if message.interrupted {
                data.insert("interrupted".into(), true.into());
            }
            (
                "assistant/message".into(),
                Value::Object(data),
                append,
                None,
            )
        }
        TurnEvent::AssistantAttempt {
            position: position_value,
            stream,
        } => {
            let (turn, step) = position(*position_value);
            (
                "assistant/attempt".into(),
                json!({ "turn": turn, "step": step, "stream": compact_stream(stream)? }),
                None,
                None,
            )
        }
        TurnEvent::ToolCall {
            position: position_value,
            call,
        } => {
            let (turn, step) = position(*position_value);
            (
                "tool/call".into(),
                json!({
                    "turn": turn,
                    "step": step,
                    "callId": call.id.as_str(),
                    "name": call.name,
                    "arguments": call.arguments,
                }),
                None,
                None,
            )
        }
        TurnEvent::ToolResult {
            position: position_value,
            call_id,
            call_seq,
            result,
        } => (
            "tool/result".into(),
            tool_result_payload(*position_value, call_id.as_str(), result, next_seq)?,
            append,
            call_seq.map(|seq| json!([seq.get()])),
        ),
    })
}

fn parse_route(config: &Value) -> Result<ModelRoute, String> {
    Ok(ModelRoute {
        provider: config
            .get("provider")
            .and_then(Value::as_str)
            .ok_or("request/header config.provider must be a string")?
            .to_owned(),
        model: config
            .get("model")
            .and_then(Value::as_str)
            .ok_or("request/header config.model must be a string")?
            .to_owned(),
        reasoning_effort: config
            .get("reasoningEffort")
            .and_then(Value::as_str)
            .map(str::to_owned),
        max_tokens: config.get("maxTokens").and_then(Value::as_u64),
    })
}

/// Process-local assistant-frame fanout for a production `TurnSession`.
#[derive(Default)]
pub struct AssistantFrameHub {
    observers: Mutex<Vec<Box<dyn Fn(AssistantFrame) + Send + Sync>>>,
    errors: Mutex<Vec<String>>,
}

impl AssistantFrameHub {
    pub fn observe(&self, observer: impl Fn(AssistantFrame) + Send + Sync + 'static) {
        self.observers
            .lock()
            .expect("assistant frame observers poisoned")
            .push(Box::new(observer));
    }

    pub fn turn_errors(&self) -> Vec<String> {
        self.errors
            .lock()
            .expect("assistant turn errors poisoned")
            .clone()
    }

    fn publish(&self, frame: AssistantFrame) {
        for observer in self
            .observers
            .lock()
            .expect("assistant frame observers poisoned")
            .iter()
        {
            observer(frame.clone());
        }
    }

    fn report(&self, turn: u64, error: &TurnError) {
        self.errors
            .lock()
            .expect("assistant turn errors poisoned")
            .push(format!("turn {turn}: {error}"));
    }
}

/// Production commit/projection boundary over the exact live Agent session log.
pub struct LiveAgentTurnSession {
    agent: Arc<Agent>,
    frames: Arc<AssistantFrameHub>,
}

impl LiveAgentTurnSession {
    pub fn new(agent: Arc<Agent>, frames: Arc<AssistantFrameHub>) -> Self {
        Self { agent, frames }
    }
}

#[async_trait]
impl TurnSession for LiveAgentTurnSession {
    async fn commit(&self, event: TurnEvent) -> Result<SessionSeq, Failure> {
        let next_seq = self
            .agent
            .events()
            .last()
            .map_or(0, |event| event.seq.get() + 1);
        let (kind, data, surface_op, source_event_seqs) = event_payload(&event, next_seq)?;
        let committed = if surface_op.is_some() {
            self.agent.append_surface_event(
                &kind,
                data,
                surface_op.expect("checked"),
                source_event_seqs,
            )
        } else {
            self.agent.append_event(&kind, data)
        }
        .map_err(session_failure)?;
        Ok(committed.seq)
    }

    async fn current_header(&self) -> Result<Option<RequestHeader>, Failure> {
        for event in self.agent.events().iter().rev() {
            if event.kind != "request/header" {
                continue;
            }
            let header = event
                .data
                .get("header")
                .cloned()
                .unwrap_or(event.data.clone());
            let config = header.get("config").cloned().ok_or_else(|| {
                failure("INVALID_SESSION_HISTORY", "request/header has no config")
            })?;
            let tools = header
                .get("tools")
                .and_then(Value::as_array)
                .map(|tools| {
                    tools
                        .iter()
                        .cloned()
                        .map(dsh_prelude::serde_json::from_value)
                        .collect::<Result<Vec<ToolDefinition>, _>>()
                })
                .transpose()
                .map_err(|error| {
                    failure(
                        "INVALID_SESSION_HISTORY",
                        format!("request/header tools are invalid: {error}"),
                    )
                })?
                .unwrap_or_default();
            return Ok(Some(RequestHeader {
                config: parse_route(&config)
                    .map_err(|error| failure("INVALID_SESSION_HISTORY", error))?,
                tools,
            }));
        }
        Ok(None)
    }

    async fn model_messages(&self) -> Result<Vec<dsh_core_agent_loop::ModelMessage>, Failure> {
        let messages = derive_messages(&self.agent.events())
            .map_err(|error| failure("INVALID_SESSION_HISTORY", error))?;
        let mut projected = Vec::new();
        for value in messages {
            let role = match value.get("role").and_then(Value::as_str) {
                Some("system") => MessageRole::System,
                Some("developer") => MessageRole::Developer,
                Some("user") => MessageRole::User,
                Some("assistant") => MessageRole::Assistant,
                Some("tool") => MessageRole::Tool,
                other => {
                    return Err(failure(
                        "INVALID_SESSION_HISTORY",
                        format!("surface message has unknown role {other:?}"),
                    ));
                }
            };
            let replay_state = value
                .get("source")
                .and_then(|source| source.get("replayState"))
                .cloned()
                .and_then(|value| dsh_prelude::serde_json::from_value(value).ok());
            projected.push(dsh_core_agent_loop::ModelMessage {
                message: LoopMessage {
                    role,
                    content: value
                        .get("content")
                        .cloned()
                        .unwrap_or(Value::Array(vec![])),
                    id: value.get("id").and_then(Value::as_str).map(str::to_owned),
                    source: value.get("source").cloned(),
                    name: None,
                },
                replay_state,
                tool_call_id: value
                    .get("toolCallId")
                    .and_then(Value::as_str)
                    .map(Into::into),
                is_error: value.get("isError").and_then(Value::as_bool) == Some(true),
            });
        }
        Ok(projected)
    }

    fn publish_assistant_frame(&self, frame: AssistantFrame) {
        self.frames.publish(frame);
    }

    fn report_turn_error(&self, turn: u64, error: &TurnError) {
        self.frames.report(turn, error);
    }
}

/// Production model adapter over the validated OpenAI Chat Completions streaming client.
pub struct OpenAiCompletionsModelAdapter {
    provider: String,
    base_url: String,
    api_key_env: String,
    retry: RetryPolicy,
    read_timeout: std::time::Duration,
}

impl OpenAiCompletionsModelAdapter {
    pub fn new(
        provider: impl Into<String>,
        base_url: impl Into<String>,
        api_key_env: impl Into<String>,
    ) -> Self {
        Self {
            provider: provider.into(),
            base_url: base_url.into(),
            api_key_env: api_key_env.into(),
            retry: RetryPolicy::default(),
            read_timeout: std::time::Duration::from_secs(300),
        }
    }

    /// The validated NVIDIA NIM fast-model route used by the end-to-end smoke.
    pub fn nvidia_nim() -> Self {
        Self::new(
            "nvidia-nim",
            "https://integrate.api.nvidia.com/v1",
            "NVIDIA_NIM_API_KEY",
        )
    }
}

fn provider_failure(error: &ProviderError) -> Failure {
    let mut failure = failure(
        format!("PROVIDER_{:?}", error.kind).to_uppercase(),
        error.to_string(),
    );
    failure.provider.status = error.status;
    failure.provider.provider_retry_after_ms =
        error.retry_after.map(|delay| delay.as_millis() as u64);
    failure
}

#[async_trait]
impl ModelAdapter for OpenAiCompletionsModelAdapter {
    async fn prepare(
        &self,
        route: &ModelRoute,
        signal: &dsh_core_agent_loop::Cancellation,
    ) -> Result<Box<dyn PreparedModel>, Failure> {
        if signal.cause().is_some() {
            return Err(failure("ABORTED", "model preparation was cancelled"));
        }
        if route.provider != self.provider {
            return Err(failure(
                "NO_ADAPTER",
                format!(
                    "no OpenAI completions adapter for provider \"{}\"",
                    route.provider
                ),
            ));
        }
        let client = ChatCompletions::new(ChatConfig {
            base_url: self.base_url.clone(),
            model: route.model.clone(),
            api_key_env: self.api_key_env.clone(),
            retry: self.retry,
            read_timeout: self.read_timeout,
        })
        .map_err(|error| provider_failure(&error))?;
        Ok(Box::new(OpenAiPreparedModel {
            route: route.clone(),
            client: Arc::new(client),
        }))
    }
}

struct OpenAiPreparedModel {
    route: ModelRoute,
    client: Arc<ChatCompletions>,
}

fn block_text(block: &Value) -> Option<String> {
    match block.get("type").and_then(Value::as_str) {
        Some("text" | "reasoning") => block.get("text").and_then(Value::as_str).map(str::to_owned),
        _ => None,
    }
}

fn content_parts(content: &Value) -> (String, Vec<Value>) {
    let mut text = String::new();
    let mut calls = Vec::new();
    match content {
        Value::String(value) => text.push_str(value),
        Value::Array(blocks) => {
            for block in blocks {
                if let Some(part) = block_text(block) {
                    text.push_str(&part);
                } else if block.get("type").and_then(Value::as_str) == Some("tool-call") {
                    calls.push(block.clone());
                }
            }
        }
        other => text.push_str(&other.to_string()),
    }
    (text, calls)
}

fn openai_message(message: &dsh_core_agent_loop::ModelMessage) -> Value {
    let (text, calls) = content_parts(&message.message.content);
    let role = match message.message.role {
        MessageRole::System => "system",
        MessageRole::Developer => "developer",
        MessageRole::User => "user",
        MessageRole::Assistant => "assistant",
        MessageRole::Tool => "tool",
    };
    let mut wire = Map::new();
    wire.insert("role".into(), role.into());
    wire.insert("content".into(), text.into());
    if role == "tool"
        && let Some(call_id) = &message.tool_call_id
    {
        wire.insert("tool_call_id".into(), call_id.as_str().into());
    }
    if role == "assistant" && !calls.is_empty() {
        wire.insert(
            "tool_calls".into(),
            calls
                .iter()
                .map(|call| {
                    json!({
                        "id": call.get("id").cloned().unwrap_or(Value::Null),
                        "type": "function",
                        "function": {
                            "name": call.get("name").cloned().unwrap_or(Value::Null),
                            "arguments": call.get("arguments").cloned().unwrap_or_else(|| json!("{}")),
                        }
                    })
                })
                .collect::<Vec<_>>()
                .into(),
        );
    }
    Value::Object(wire)
}

fn tool_wire(tool: &ToolDefinition) -> Value {
    json!({
        "type": "function",
        "function": {
            "name": tool.name,
            "description": tool.description,
            "parameters": tool.parameters,
        }
    })
}

fn provider_failure_chunk(kind: ProviderErrorKind) -> dsh_core_agent_loop::FinishReason {
    let failure = failure(
        format!("PROVIDER_{kind:?}").to_uppercase(),
        kind.to_string(),
    );
    if kind == ProviderErrorKind::Cancelled {
        dsh_core_agent_loop::FinishReason::Aborted { failure }
    } else {
        dsh_core_agent_loop::FinishReason::Error { failure }
    }
}

impl PreparedModel for OpenAiPreparedModel {
    fn route(&self) -> &ModelRoute {
        &self.route
    }

    fn stream(
        self: Box<Self>,
        request: ModelRequest,
        signal: dsh_core_agent_loop::Cancellation,
    ) -> Result<ModelStream, Failure> {
        let mut body = Map::new();
        body.insert(
            "messages".into(),
            request
                .messages
                .iter()
                .map(openai_message)
                .collect::<Vec<_>>()
                .into(),
        );
        if !request.header.tools.is_empty() {
            body.insert(
                "tools".into(),
                request
                    .header
                    .tools
                    .iter()
                    .map(tool_wire)
                    .collect::<Vec<_>>()
                    .into(),
            );
        }
        if let Some(max_tokens) = self.route.max_tokens {
            body.insert("max_tokens".into(), max_tokens.into());
        }
        if let Some(effort) = &self.route.reasoning_effort {
            body.insert("reasoning_effort".into(), effort.clone().into());
        }
        body.insert("stream_options".into(), json!({ "include_usage": true }));

        let token = CancellationToken::new();
        let bridge_token = token.clone();
        let bridge = tokio::spawn(async move {
            signal.cancelled().await;
            bridge_token.cancel();
        });
        let (mut sender, receiver) = mpsc::channel::<Result<StreamChunk, Failure>>(64);
        let client = self.client.clone();
        let worker_token = token.clone();
        tokio::spawn(async move {
            let mut tool_ids = BTreeMap::<u32, String>::new();
            let send = |item: Result<StreamChunk, Failure>, sender: &mut mpsc::Sender<_>| {
                sender.try_send(item).map_err(|_| ())
            };
            let stream = client.stream(body, worker_token);
            tokio::pin!(stream);
            while let Some(item) = stream.next().await {
                let chunks = match item {
                    Ok(ChatEvent::ReasoningDelta(text)) => {
                        vec![Ok(StreamChunk::ReasoningDelta { index: 0, text })]
                    }
                    Ok(ChatEvent::TextDelta(text)) => {
                        vec![Ok(StreamChunk::TextDelta { index: 1, text })]
                    }
                    Ok(ChatEvent::ToolCallDelta {
                        index,
                        id,
                        name,
                        arguments,
                    }) => {
                        let key = index;
                        let id = id
                            .filter(|id| !id.is_empty())
                            .or_else(|| tool_ids.get(&key).cloned())
                            .unwrap_or_else(|| format!("call-{key}"));
                        tool_ids.insert(key, id.clone());
                        vec![Ok(StreamChunk::ToolCallDelta {
                            index: u64::from(index) + 2,
                            id: id.into(),
                            name,
                            arguments_delta: arguments.unwrap_or_default(),
                        })]
                    }
                    Ok(ChatEvent::ToolCall(call)) => vec![Ok(StreamChunk::BlockEnd {
                        index: u64::from(call.index) + 2,
                        block: dsh_core_agent_loop::ContentBlock::ToolCall(ToolRequest {
                            id: call.id.into(),
                            name: call.name,
                            arguments: call.arguments,
                        }),
                    })],
                    Ok(ChatEvent::Usage(usage)) => vec![Ok(StreamChunk::Usage {
                        usage: dsh_core_agent_loop::TokenUsage {
                            input_tokens: usage.input_tokens,
                            output_tokens: usage.output_tokens,
                            total_tokens: usage.total_tokens,
                            cache_read_tokens: None,
                            cache_write_tokens: None,
                            reasoning_tokens: None,
                        },
                    })],
                    Ok(ChatEvent::Finish(reason)) => vec![Ok(StreamChunk::Finish {
                        reason: match reason {
                            ChatFinishReason::Stop => dsh_core_agent_loop::FinishReason::Stop,
                            ChatFinishReason::Length => {
                                dsh_core_agent_loop::FinishReason::MaxTokens
                            }
                            ChatFinishReason::ToolCalls => {
                                dsh_core_agent_loop::FinishReason::ToolCalls
                            }
                            ChatFinishReason::ContentFilter => {
                                provider_failure_chunk(ProviderErrorKind::InvalidRequest)
                            }
                            ChatFinishReason::Other(reason) => {
                                dsh_core_agent_loop::FinishReason::Error {
                                    failure: failure(
                                        "PROVIDER_FINISH_UNKNOWN",
                                        format!(
                                            "provider finished with unsupported reason \"{reason}\""
                                        ),
                                    ),
                                }
                            }
                        },
                        replay_state: None,
                    })],
                    Err(error) => vec![Err(provider_failure(&error))],
                };
                for chunk in chunks {
                    if send(chunk, &mut sender).is_err() {
                        return;
                    }
                }
            }
        });
        let guard = CompletionGuard {
            token,
            bridge: Some(bridge),
        };
        Ok(Box::pin(stream::unfold(
            (receiver, guard),
            |(mut receiver, guard)| async move {
                receiver.next().await.map(|item| (item, (receiver, guard)))
            },
        )))
    }
}

struct CompletionGuard {
    token: CancellationToken,
    bridge: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for CompletionGuard {
    fn drop(&mut self) {
        self.token.cancel();
        if let Some(bridge) = self.bridge.take() {
            bridge.abort();
        }
    }
}

/// Production resolver over the canonical tool registration adapter.
pub struct CanonicalToolResolver {
    agent: Arc<Agent>,
    registry: Arc<ToolRegistry>,
}

impl CanonicalToolResolver {
    pub fn new(agent: Arc<Agent>, registry: Arc<ToolRegistry>) -> Self {
        Self { agent, registry }
    }
}

#[async_trait]
impl ToolResolver for CanonicalToolResolver {
    async fn resolve(
        &self,
        _position: StepPosition,
        _route: &ModelRoute,
        signal: &dsh_core_agent_loop::Cancellation,
    ) -> Result<Box<dyn StepTools>, Failure> {
        if signal.cause().is_some() {
            return Err(failure("ABORTED", "tool admission was cancelled"));
        }
        let tool_set = self.registry.resolve_for_agent(&self.agent);
        let definitions = self
            .registry
            .definitions(Some(self.agent.scope_key()))
            .iter()
            .map(|definition| {
                let schema = definition.schema();
                ToolDefinition {
                    name: schema.name,
                    description: schema.description,
                    parameters: Value::Object(schema.parameters),
                    defer_loading: schema.defer_loading,
                }
            })
            .collect();
        Ok(Box::new(CanonicalStepTools {
            agent: self.agent.clone(),
            registry: self.registry.clone(),
            tool_set,
            definitions,
        }))
    }
}

struct CanonicalStepTools {
    agent: Arc<Agent>,
    registry: Arc<ToolRegistry>,
    tool_set: ResolvedToolSet,
    definitions: Vec<ToolDefinition>,
}

#[async_trait]
impl StepTools for CanonicalStepTools {
    fn definitions(&self) -> &[ToolDefinition] {
        &self.definitions
    }

    async fn execute(
        &self,
        call: &ToolRequest,
        signal: &dsh_core_agent_loop::Cancellation,
    ) -> Result<ToolOutcome, Failure> {
        let arguments = if call.arguments.trim().is_empty() {
            json!({})
        } else {
            dsh_prelude::serde_json::from_str(&call.arguments)
                .unwrap_or_else(|_| Value::String(call.arguments.clone()))
        };
        let tool_signal = ToolSignal::new();
        if let Some(cause) = signal.cause() {
            tool_signal.abort(HarnessError::named(
                "AbortError",
                format!("tool call aborted: {cause:?}"),
                TOOL_ABORTED,
            ));
        }
        let bridge_signal = signal.clone();
        let bridge_target = tool_signal.clone();
        let bridge = tokio::spawn(async move {
            let cause = bridge_signal.cancelled().await;
            bridge_target.abort(HarnessError::named(
                "AbortError",
                format!("tool call aborted: {cause:?}"),
                TOOL_ABORTED,
            ));
        });
        let input = ToolExecutionInput {
            call_id: call.id.as_str().to_owned(),
            root_call_id: None,
            name: call.name.clone(),
            schema: None,
            arguments,
            agent: Some(self.agent.clone()),
            tool_set: Some(self.tool_set.clone()),
            parent: None,
            signal: tool_signal,
        };
        let result = self.registry.execute_input(input).await;
        bridge.abort();
        for context in result.additional_contexts {
            if let Ok(value) = dsh_prelude::serde_json::to_value(&context)
                && let Ok(message) = UserMessage::from_value(value)
            {
                let _ = self.agent.inject(message);
            }
        }
        if result.is_error {
            let info = result
                .error
                .as_ref()
                .and_then(|failure| failure.info.as_ref());
            let content = result
                .content
                .iter()
                .map(dsh_prelude::serde_json::to_value)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| failure("TOOL_RESULT_SERIALIZATION_FAILED", error.to_string()))?;
            let tool_failure = result.error.clone().ok_or_else(|| {
                failure("TOOL_RESULT_INVALID", "tool failure had no failure detail")
            })?;
            let mut error = if let Some(info) = info {
                ToolError::with_info(
                    tool_failure.message,
                    info.name.clone(),
                    info.code.clone(),
                    info.reason.clone(),
                    content,
                )
            } else {
                ToolError::new(tool_failure.message, content)
            };
            error.meta = result.meta;
            return Ok(ToolOutcome::Failed(error));
        }
        let mut output = Map::new();
        output.insert(
            "content".into(),
            dsh_prelude::serde_json::to_value(&result.content)
                .map_err(|error| failure("TOOL_RESULT_SERIALIZATION_FAILED", error.to_string()))?,
        );
        if let Some(meta) = result.meta {
            output.insert("meta".into(), meta);
        }
        Ok(ToolOutcome::Success {
            output: Value::Object(output),
            concludes_turn: result.concludes_turn == Some(true),
        })
    }

    async fn dispose(self: Box<Self>) -> Result<(), Failure> {
        self.tool_set.dispose();
        Ok(())
    }
}

/// Shared production services needed to compose turns for every live agent.
#[derive(Clone)]
pub struct TurnCompositionServices {
    pub model: Arc<dyn ModelAdapter>,
    pub tool_registry: Arc<ToolRegistry>,
}

impl TurnCompositionServices {
    pub fn new(model: Arc<dyn ModelAdapter>, tool_registry: Arc<ToolRegistry>) -> Self {
        Self {
            model,
            tool_registry,
        }
    }

    pub fn nvidia_nim_smoke(tool_registry: Arc<ToolRegistry>) -> Self {
        Self::new(
            Arc::new(OpenAiCompletionsModelAdapter::nvidia_nim()),
            tool_registry,
        )
    }
}

/// React-loop-equivalent turn composer attached to one live Agent. It consumes
/// the durable inbox, opens the live phase seam, drives `AgentLoop`, and loops
/// honestly while queued input remains.
pub struct AgentTurnComposer {
    agent: Arc<Agent>,
    driver: Arc<AgentLoop>,
    session: Arc<LiveAgentTurnSession>,
    driving: AtomicBool,
    last_error: Mutex<Option<String>>,
}

impl AgentTurnComposer {
    pub fn install(agent: Arc<Agent>, services: TurnCompositionServices) -> Arc<Self> {
        let frames = Arc::new(AssistantFrameHub::default());
        let session = Arc::new(LiveAgentTurnSession::new(agent.clone(), frames));
        let tools = Arc::new(CanonicalToolResolver::new(
            agent.clone(),
            services.tool_registry,
        ));
        let last_turn = agent.turn_boundary().last_turn;
        let driver = Arc::new(AgentLoop::new(
            agent.id(),
            last_turn,
            session.clone(),
            services.model,
            tools,
        ));
        let composer = Arc::new(Self {
            agent,
            driver,
            session,
            driving: AtomicBool::new(false),
            last_error: Mutex::new(None),
        });
        let weak = Arc::downgrade(&composer);
        composer.agent.observe_wake(move || {
            if let Some(composer) = weak.upgrade() {
                composer.wake();
            }
        });
        composer
    }

    pub fn frames(&self) -> Arc<AssistantFrameHub> {
        self.session.frames.clone()
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error
            .lock()
            .expect("composer error lock poisoned")
            .clone()
    }

    pub fn wake(self: &Arc<Self>) {
        if self.driving.swap(true, Ordering::SeqCst) {
            return;
        }
        let composer = self.clone();
        if tokio::runtime::Handle::try_current().is_err() {
            self.driving.store(false, Ordering::SeqCst);
            *self
                .last_error
                .lock()
                .expect("composer error lock poisoned") =
                Some("turn execution requires a Tokio runtime".into());
            return;
        }
        tokio::spawn(async move {
            composer.drive().await;
            composer.driving.store(false, Ordering::SeqCst);
            if composer.agent.inbox_state().has_pending() && !composer.agent.is_disposed() {
                composer.wake();
            }
        });
    }

    async fn drive(self: &Arc<Self>) {
        loop {
            if self.agent.is_disposed() {
                return;
            }
            let boundary = self.agent.turn_boundary();
            let turn = boundary.last_turn.saturating_add(1);
            let signal = match self.agent.begin_driver_turn(turn) {
                Ok(signal) => signal,
                Err(error) => {
                    *self
                        .last_error
                        .lock()
                        .expect("composer error lock poisoned") = Some(error.to_string());
                    return;
                }
            };
            let mut claimed = match self.agent.claim_inbox(InboxTarget::NextStep, turn) {
                Ok(messages) => messages,
                Err(error) => {
                    self.agent.end_driver_turn(boundary.last_turn);
                    *self
                        .last_error
                        .lock()
                        .expect("composer error lock poisoned") = Some(error.to_string());
                    return;
                }
            };
            match self.agent.claim_inbox(InboxTarget::NextTurn, turn) {
                Ok(messages) => claimed.extend(messages),
                Err(error) => {
                    self.agent.end_driver_turn(boundary.last_turn);
                    *self
                        .last_error
                        .lock()
                        .expect("composer error lock poisoned") = Some(error.to_string());
                    return;
                }
            }
            if claimed.is_empty() {
                self.agent.end_driver_turn(boundary.last_turn);
                return;
            }
            let mut messages = Vec::new();
            let mut invalid = None;
            for message in &claimed {
                match loop_message_from_user(message.as_value()) {
                    Ok(message) => messages.push(message),
                    Err(error) => invalid = Some(error),
                }
            }
            if let Some(error) = invalid {
                self.agent.end_driver_turn(boundary.last_turn);
                *self
                    .last_error
                    .lock()
                    .expect("composer error lock poisoned") = Some(error.to_string());
                return;
            }
            let Some(selection) = self.agent.model_current() else {
                self.agent.end_driver_turn(boundary.last_turn);
                *self
                    .last_error
                    .lock()
                    .expect("composer error lock poisoned") =
                    Some("agent has no model selection for turn execution".into());
                return;
            };
            let route = ModelRoute {
                provider: selection.provider,
                model: selection.model,
                reasoning_effort: selection.reasoning_effort,
                max_tokens: self.agent.options().max_tokens,
            };
            let driver = self.driver.clone();
            let cancellation_bridge = tokio::spawn(async move {
                let cause = signal.cancelled().await;
                driver.cancel(cause);
            });
            let result = self.driver.run_turn(TurnInput { route, messages }).await;
            cancellation_bridge.abort();
            let committed_turn = self.agent.turn_boundary().last_turn;
            self.agent.end_driver_turn(committed_turn);
            match result {
                Ok(TurnEndReason::Completed | TurnEndReason::MaxTokens) => {}
                Ok(TurnEndReason::Aborted {
                    reason: CancelCause::User | CancelCause::Parent,
                }) => {}
                Ok(TurnEndReason::Aborted { .. }) => return,
                Ok(TurnEndReason::Error { error }) => {
                    *self
                        .last_error
                        .lock()
                        .expect("composer error lock poisoned") = Some(error.to_string());
                    return;
                }
                Err(error) => {
                    *self
                        .last_error
                        .lock()
                        .expect("composer error lock poisoned") = Some(error.to_string());
                    return;
                }
            }
            if !self.agent.inbox_state().has_pending() {
                return;
            }
        }
    }
}

impl Drop for AgentTurnComposer {
    fn drop(&mut self) {
        self.driver.cancel(CancelCause::Disposed);
    }
}

/// Weak owner retained in Agent wake observers without creating a reference cycle.
pub type WeakAgentTurnComposer = Weak<AgentTurnComposer>;

#[cfg(test)]
mod tests {
    use super::tool_result_payload;
    use dsh_core_agent_loop::{StepPosition, ToolError, ToolResult};
    use dsh_prelude::serde_json::json;

    #[test]
    fn tool_error_payload_preserves_pipeline_content_identity_and_meta() {
        let content = vec![
            json!({ "type": "text", "text": "redacted failure" }),
            json!({ "type": "image", "data": "image-bytes" }),
        ];
        let mut failure = ToolError::with_info(
            "internal detail",
            "FixtureFailureError",
            "FIXTURE_FAILURE",
            Some("safe detail".into()),
            content.clone(),
        );
        failure.meta = Some(json!({ "presentation": "redacted" }));

        let payload = tool_result_payload(
            StepPosition { turn: 2, step: 3 },
            "fixture-call",
            &ToolResult::Error(failure),
            11,
        )
        .unwrap();

        assert_eq!(payload["turn"], json!(2));
        assert_eq!(payload["step"], json!(3));
        assert_eq!(payload["message"]["content"], json!(content));
        assert_eq!(payload["message"]["isError"], json!(true));
        assert_eq!(
            payload["error"],
            json!({
                "name": "FixtureFailureError",
                "code": "FIXTURE_FAILURE",
                "reason": "safe detail"
            })
        );
        assert_eq!(payload["meta"], json!({ "presentation": "redacted" }));
    }

    #[test]
    fn recovery_error_payload_uses_deterministic_interrupted_id() {
        let text = "The tool call was interrupted before the Harness recorded it as started. Retry it if it is still needed.";
        let failure = ToolError::with_info(
            text,
            "ToolNotStartedError",
            "TOOL_NOT_STARTED",
            None,
            vec![json!({ "type": "text", "text": text })],
        );

        let payload = tool_result_payload(
            StepPosition { turn: 1, step: 1 },
            "missing-call",
            &ToolResult::Error(failure),
            17,
        )
        .unwrap();

        assert_eq!(
            payload["message"]["id"],
            json!("interrupted-tool-result-missing-call-17")
        );
        assert_eq!(
            payload["error"],
            json!({ "name": "ToolNotStartedError", "code": "TOOL_NOT_STARTED" })
        );
        assert!(payload.get("meta").is_none());
    }

    #[test]
    fn unstructured_tool_error_payload_omits_error_info() {
        let failure = ToolError::new(
            "plain failure",
            vec![json!({ "type": "text", "text": "Error: plain failure" })],
        );

        let payload = tool_result_payload(
            StepPosition { turn: 1, step: 1 },
            "plain-call",
            &ToolResult::Error(failure),
            5,
        )
        .unwrap();

        assert!(payload.get("error").is_none());
        assert_eq!(
            payload["message"]["content"],
            json!([{ "type": "text", "text": "Error: plain failure" }])
        );
    }
}
