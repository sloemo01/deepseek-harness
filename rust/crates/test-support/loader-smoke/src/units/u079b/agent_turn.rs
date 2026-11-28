//! Test-only direct-agent turn driver shared by assembled Loader fixtures, ported from
//! `packages/test-support/loader-smoke/src/agent-turn.ts`.
//!
//! The original drives a live Cordis `Context`: it reads the `agents` service registry,
//! subscribes to typed `session/event` emissions, awaits agent idle, and flushes session
//! persistence. The Rust agent runtime does not yet expose those hooks as consumable
//! surfaces, so the orchestration is written against the [`FixtureAgentRegistry`] /
//! [`FixtureAgent`] seam, which captures exactly the operations the original performs.
//! An integration pass wires the seam to the real runtime without touching the
//! sequencing, gating, or usage-accumulation behavior implemented here.

use std::collections::HashMap;

use dsh_llm_llm::units::u085a::{
    ContentBlock, Message, MessageSource, StreamChunk, TokenUsage, create_user_message,
    expand_assistant_stream,
};
use dsh_prelude::async_trait;
use dsh_prelude::serde::Serialize;
use dsh_prelude::serde_json::Value;

/// Error type for the fixture-turn driver; messages match the TypeScript originals verbatim.
#[derive(Debug)]
pub struct FixtureTurnError(pub String);

impl std::fmt::Display for FixtureTurnError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for FixtureTurnError {}

fn error(message: impl Into<String>) -> FixtureTurnError {
    FixtureTurnError(message.into())
}

/// Result envelope consumed only by snapshot and composition tests.
#[derive(Clone, Debug, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase", tag = "type")]
pub enum FixtureTurnResult {
    #[serde(rename = "result")]
    Result {
        #[serde(rename = "sessionId")]
        session_id: String,
        output: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        usage: Option<TokenUsage>,
    },
}

/// One session event as the driver consumes it: the discriminator plus the payload.
///
/// The original receives the typed `SessionEvent` union; the Rust session runtime persists
/// the same payloads as JSON, so the driver reads the identical fields out of `data`.
#[derive(Clone, Debug)]
pub struct FixtureSessionEvent {
    /// The session the event belongs to; matched against the driving agent's session.
    pub session_id: String,
    /// The event discriminator (`agent/inbox/spliced`, `assistant/message`, `assistant/attempt`, ...).
    pub event_type: String,
    /// The event payload (`data` member of the durable envelope).
    pub data: Value,
}

/// The operations the original performs on one resolved root agent.
#[async_trait]
pub trait FixtureAgent: Send + Sync {
    /// The driving session's durable id.
    fn session_id(&self) -> String;
    /// Resolve once the agent has no in-flight or queued work.
    async fn when_idle(&self);
    /// Enqueue one user message with the `followup` preset.
    fn followup(&self, message: Message);
    /// Flush the durable session log, the original's `ctx.sessions.flush(agent.session)`.
    async fn flush(&self) -> Result<(), FixtureTurnError>;
}

/// The operations the original performs on the settled Loader context.
#[async_trait]
pub trait FixtureAgentRegistry: Send + Sync {
    /// The registered non-subagent agents, the original's
    /// `registry.list().filter(origin !== 'subagent')`.
    fn list_top_level(&self) -> Vec<std::sync::Arc<dyn FixtureAgent>>;
    /// Resolve on the next `agent/created` publication; the original waits for the first
    /// publication because configured agents publish asynchronously after persistence resumes.
    async fn await_next_created(&self);
    /// Subscribe to canonical session events; the receiver observes every event the original's
    /// `ctx.on('session/event', ...)` listener would. Implementations must deliver events in
    /// emission order and replay none that predate the subscription.
    fn subscribe_session_events(
        &self,
    ) -> std::pin::Pin<Box<dyn dsh_prelude::futures::Stream<Item = FixtureSessionEvent> + Send>>;
}

/// Options for one fixture turn against exactly one configured root agent.
pub struct FixtureTurnOptions {
    /// The task text delivered as the sole user-message text block.
    pub task: String,
    /// Optional canonical-event observer invoked with the session id and raw event payload.
    pub on_event: Option<Box<dyn FnMut(&str, &FixtureSessionEvent) + Send>>,
}

/// Sum one step's usage into the running total the way the original's `addUsage` does:
/// input/output always accumulate; the optional counters appear only when either side carries
/// them, missing sides counting as zero.
pub fn add_usage(total: Option<&TokenUsage>, step: &TokenUsage) -> TokenUsage {
    let pick = |select: fn(&TokenUsage) -> Option<u64>| -> Option<u64> {
        let from_total = total.and_then(select);
        let from_step = select(step);
        if from_total.is_none() && from_step.is_none() {
            None
        } else {
            Some(from_total.unwrap_or(0) + from_step.unwrap_or(0))
        }
    };
    TokenUsage {
        input_tokens: total.map_or(0, |t| t.input_tokens) + step.input_tokens,
        output_tokens: total.map_or(0, |t| t.output_tokens) + step.output_tokens,
        total_tokens: None,
        cache_read_tokens: pick(|t| t.cache_read_tokens),
        cache_write_tokens: pick(|t| t.cache_write_tokens),
        reasoning_tokens: pick(|t| t.reasoning_tokens),
    }
}

/// The joined text of an `assistant/message` payload, or `None` when it carries no text
/// blocks — the original's `assistantText`, reading `data.message.content`.
pub fn assistant_text(message_content: &Value) -> Option<String> {
    let blocks = message_content.as_array()?;
    let mut texts: Vec<&str> = Vec::new();
    for block in blocks {
        if block.get("type").and_then(Value::as_str) == Some("text") {
            if let Some(text) = block.get("text").and_then(Value::as_str) {
                texts.push(text);
            }
        }
    }
    if texts.is_empty() {
        return None;
    }
    Some(texts.concat())
}

/// Insertion-ordered `turn/step` usage accumulator mirroring the original's `Map`:
/// setting an existing key replaces the value without moving it.
#[derive(Default)]
struct UsageByStep {
    order: Vec<String>,
    values: HashMap<String, TokenUsage>,
}

impl UsageByStep {
    fn set(&mut self, key: String, usage: TokenUsage) {
        if !self.values.contains_key(&key) {
            self.order.push(key.clone());
        }
        self.values.insert(key, usage);
    }

    fn reduce(&self) -> Option<TokenUsage> {
        let mut total: Option<TokenUsage> = None;
        for key in &self.order {
            if let Some(step) = self.values.get(key) {
                total = Some(add_usage(total.as_ref(), step));
            }
        }
        total
    }
}

fn step_key(data: &Value) -> Option<String> {
    let turn = data.get("turn").and_then(Value::as_u64)?;
    let step = data.get("step").and_then(Value::as_u64)?;
    Some(format!("{turn}/{step}"))
}

fn parse_usage(value: &Value) -> Option<TokenUsage> {
    dsh_prelude::serde_json::from_value(value.clone()).ok()
}

/// Extract usage from an `assistant/attempt` payload by expanding its compact stream and
/// taking the last usage chunk, the original's `expandAssistantStream(...).findLast(...)`.
fn attempt_usage(data: &Value) -> Option<TokenUsage> {
    let stream_value = data.get("stream")?;
    let stream: Vec<dsh_llm_llm::units::u085a::AssistantStreamRecord> =
        dsh_prelude::serde_json::from_value(stream_value.clone()).ok()?;
    let chunks = expand_assistant_stream(&stream).ok()?;
    chunks.iter().rev().find_map(|member| match &member.chunk {
        StreamChunk::Usage { usage } => Some(*usage),
        _ => None,
    })
}

/// Resolve the single configured root agent, waiting for the first asynchronous publication
/// when a settled Loader has none yet.
pub async fn only_root_agent(
    registry: Option<&dyn FixtureAgentRegistry>,
) -> Result<std::sync::Arc<dyn FixtureAgent>, FixtureTurnError> {
    let Some(registry) = registry else {
        return Err(error(
            "fixture turn requires exactly one top-level agent, found 0",
        ));
    };
    if registry.list_top_level().is_empty() {
        registry.await_next_created().await;
    }
    let agents = registry.list_top_level();
    if agents.len() != 1 {
        return Err(error(format!(
            "fixture turn requires exactly one top-level agent, found {}",
            agents.len()
        )));
    }
    Ok(agents[0].clone())
}

/// Drive one task from its durable inbox receipt through whole-agent idle.
///
/// Events are ignored until the inbox splice carrying the enqueued message id arrives —
/// the original's `received` gate — after which every event reaches the observer,
/// `assistant/message` text replaces the output, and per-step usage accumulates from
/// either the message payload or the last usage chunk of an expanded attempt stream.
pub async fn run_fixture_turn(
    registry: Option<&dyn FixtureAgentRegistry>,
    mut options: FixtureTurnOptions,
) -> Result<FixtureTurnResult, FixtureTurnError> {
    let agent = only_root_agent(registry).await?;
    // `only_root_agent` fails when the registry is absent, so it is present past this point.
    let registry = registry.unwrap_or_else(|| unreachable!("registry checked above"));
    agent.when_idle().await;

    let message = create_user_message(
        vec![ContentBlock::Text {
            text: options.task.clone(),
        }],
        MessageSource::User,
    );
    let message_id = message.id().to_owned();
    let session_id = agent.session_id();

    let mut events = registry.subscribe_session_events();
    agent.followup(message);

    let mut received = false;
    let mut output = String::new();
    let mut usage_by_step = UsageByStep::default();

    // The listener body of the original: gate on the durable inbox receipt, mirror every
    // subsequent event to the observer, then fold output text and per-step usage.
    let process =
        |event: &FixtureSessionEvent,
         received: &mut bool,
         output: &mut String,
         usage_by_step: &mut UsageByStep,
         on_event: &mut Option<Box<dyn FnMut(&str, &FixtureSessionEvent) + Send>>| {
            if event.session_id != session_id {
                return;
            }
            if !*received {
                let is_receipt = event.event_type == "agent/inbox/spliced"
                    && event
                        .data
                        .get("inserted")
                        .and_then(Value::as_array)
                        .is_some_and(|inserted| {
                            inserted.iter().any(|member| {
                                member.get("id").and_then(Value::as_str)
                                    == Some(message_id.as_str())
                            })
                        });
                if !is_receipt {
                    return;
                }
                *received = true;
            }
            if let Some(observer) = on_event.as_deref_mut() {
                observer(&session_id, event);
            }
            match event.event_type.as_str() {
                "assistant/message" => {
                    if let Some(content) = event
                        .data
                        .get("message")
                        .and_then(|message| message.get("content"))
                    {
                        if let Some(text) = assistant_text(content) {
                            *output = text;
                        }
                    }
                    if let (Some(usage), Some(key)) = (
                        event.data.get("usage").and_then(parse_usage),
                        step_key(&event.data),
                    ) {
                        usage_by_step.set(key, usage);
                    }
                }
                "assistant/attempt" => {
                    if let (Some(usage), Some(key)) =
                        (attempt_usage(&event.data), step_key(&event.data))
                    {
                        usage_by_step.set(key, usage);
                    }
                }
                _ => {}
            }
        };

    use dsh_prelude::futures::StreamExt;
    let idle = agent.when_idle();
    dsh_prelude::tokio::pin!(idle);
    let mut idle_done = false;

    while !idle_done {
        dsh_prelude::tokio::select! {
            _ = &mut idle => {
                idle_done = true;
            }
            event = events.next() => {
                let Some(event) = event else { break };
                process(
                    &event,
                    &mut received,
                    &mut output,
                    &mut usage_by_step,
                    &mut options.on_event,
                );
            }
        }
    }

    // The original's listener stays registered until `whenIdle` resolves and is only then
    // disposed, so events already delivered before idle settlement still count. The seam
    // contract requires pre-idle events to be in the stream before `when_idle` resolves;
    // drain what is buffered without waiting for more.
    loop {
        let next = events.next();
        let drained = dsh_prelude::tokio::time::timeout(std::time::Duration::ZERO, next).await;
        match drained {
            Ok(Some(event)) => process(
                &event,
                &mut received,
                &mut output,
                &mut usage_by_step,
                &mut options.on_event,
            ),
            _ => break,
        }
    }

    agent.flush().await?;
    let usage = usage_by_step.reduce();
    Ok(FixtureTurnResult::Result {
        session_id,
        output,
        usage,
    })
}
