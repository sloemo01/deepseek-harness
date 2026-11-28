//! Semantic durability checkpoints for model requests, top-level tool dispatch,
//! and agent step boundaries.
//!
//! Port of `packages/session/session-checkpoint-policy/src/index.ts`.
//!
//! The plugin installs three waterfall listeners whose only behavior is *when*
//! durability flushes happen relative to side-effect boundaries:
//!
//! - `llm/stream`: when the request names a live session, the downstream
//!   adapter stream is not constructed until `sessions.flush(session)` has
//!   completed. A flush rejection prevents adapter dispatch entirely
//!   (fail-closed); without a session id or with an unknown session the chain
//!   is passed through unmodified.
//! - `tools/execute`: only top-level calls (`agent` present, `parent` absent)
//!   checkpoint; nested dispatches reuse the durable outer call. The flush is
//!   awaited before the tool body runs, and if the call's abort signal fired
//!   by the time the flush completed, the canonical aborted-before-dispatch
//!   result is materialized instead of invoking the tool body.
//! - `agent/pre-step`: everything committed by the preceding step is flushed
//!   before the next request boundary.
//!
//! Tool result contracts and the execution listener seam are the canonical
//! `dsh-core-tools` types. Session flushing remains a narrow service contract
//! here because the Rust `SessionStore` does not yet own the oracle's
//! `session/flush` parallel checkpoint; production composition must provide
//! that exact service behavior under `sessions`.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use dsh_cordis::{
    BoxFuture as CordisBoxFuture, Context, EVENT_PLANE_SERVICE_KEY, Plugin, SharedNext,
    SharedWaterfallListener,
};
use dsh_core_agent::units::u031b::ModelSelection;
use dsh_core_agent::{Agent, Cancellation, UserMessage};
use dsh_core_session::SessionId;
use dsh_core_session::units::u023a::LiveSession;
use dsh_core_tools::units::u022b::{
    self, ExecuteOutput, HarnessError, Next as ToolNext, ToolExecutionResult, ToolRunContext,
    WaterfallListener as ToolWaterfallListener,
};
use dsh_llm_llm::units::u085b::types::GenerateOptions;
use dsh_llm_llm::units::u085c::{
    LlmError, LlmRuntime, LlmStream, LlmStreamInterceptor, StreamNext,
};
use dsh_prelude::{anyhow, async_trait, futures::StreamExt};

/// Cordis plugin name used by Loader diagnostics.
pub const NAME: &str = "session-checkpoint-policy";

/// Services whose request, tool, session, and persistence boundaries this policy joins.
pub const INJECT: [&str; 4] = ["llm", "sessionPersistence", "sessions", "tools"];

/// Canonical error code for cancellation after a tool body was invoked.
pub const TOOL_ABORTED: &str = u022b::TOOL_ABORTED;

/// Canonical error code for cancellation before a tool body was invoked.
pub const TOOL_ABORTED_BEFORE_DISPATCH: &str = u022b::TOOL_ABORTED_BEFORE_DISPATCH;

/// Model-facing text of a call cancelled before dispatch, exactly as the
/// TypeScript oracle renders it (including the `Error: ` envelope prefix).
pub const ABORTED_BEFORE_DISPATCH_TEXT: &str = "Error: tool call aborted before dispatch";

/// Structured failure message without the model-facing envelope.
pub const ABORTED_BEFORE_DISPATCH_MESSAGE: &str = "tool call aborted before dispatch";

pub type CheckpointFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Narrow `ctx.sessions` contract required by this policy.
///
/// `get` is exact-live-session lookup and `flush` is the awaited durability
/// checkpoint owned by the oracle's SessionStore. The boolean return is the
/// oracle's "at least one durability listener participated" fact; the policy
/// intentionally discards it after successful settlement.
pub trait CheckpointSessions: Send + Sync {
    fn get(&self, id: &SessionId) -> Option<LiveSession>;

    fn flush<'a>(
        &'a self,
        session: LiveSession,
    ) -> CheckpointFuture<'a, Result<bool, HarnessError>>;
}

/// Service wrapper installed under Cordis's `sessions` key.
///
/// The wrapper keeps the injected service type unambiguous while the Rust core
/// session store is still missing its oracle flush implementation.
#[derive(Clone)]
pub struct CheckpointSessionsService(Arc<dyn CheckpointSessions>);

impl CheckpointSessionsService {
    pub fn new(sessions: Arc<dyn CheckpointSessions>) -> Self {
        Self(sessions)
    }

    pub fn inner(&self) -> Arc<dyn CheckpointSessions> {
        self.0.clone()
    }
}

/// Materialize the canonical result for a call cancelled before tool dispatch.
pub fn aborted_before_dispatch_result() -> ToolExecutionResult {
    u022b::tool_aborted_before_dispatch_result(None)
}

fn llm_flush_error(error: HarnessError) -> LlmError {
    let message = if error.message.is_empty() {
        "session flush failed".to_owned()
    } else {
        error.message
    };
    let code = error
        .code
        .filter(|code| !code.is_empty())
        .unwrap_or_else(|| "SESSION_FLUSH_FAILED".to_owned());
    LlmError::new(message, code)
}

/// The native `llm/stream` interceptor installed by this plugin.
pub struct CheckpointLlmStreamInterceptor {
    sessions: Arc<dyn CheckpointSessions>,
}

impl CheckpointLlmStreamInterceptor {
    pub fn new(sessions: Arc<dyn CheckpointSessions>) -> Self {
        Self { sessions }
    }
}

impl LlmStreamInterceptor for CheckpointLlmStreamInterceptor {
    fn intercept(&self, options: GenerateOptions, next: StreamNext) -> LlmStream {
        let Some(session_id) = options.session_id.clone() else {
            return next();
        };
        let Some(session) = self.sessions.get(&SessionId::from(session_id)) else {
            return next();
        };
        let sessions = self.sessions.clone();
        async_stream::stream! {
            if let Err(error) = sessions.flush(session).await {
                yield Err(llm_flush_error(error));
                return;
            }
            let mut downstream = Box::pin(next());
            while let Some(item) = downstream.next().await {
                yield item;
            }
        }
        .boxed()
    }
}

/// Canonical `tools/execute` listener installed into a core-tools pipeline.
///
/// `active` is the activation-owned removal switch. `ToolExecutionPipeline`
/// retains listener trait objects without a removal API, so unloading this
/// policy makes the retained shell semantically inert by delegating straight
/// to `next`; while mounted it implements the oracle listener exactly.
pub struct CheckpointToolExecuteListener {
    sessions: Arc<dyn CheckpointSessions>,
    active: Arc<AtomicBool>,
}

impl CheckpointToolExecuteListener {
    pub fn new(sessions: Arc<dyn CheckpointSessions>) -> Self {
        Self {
            sessions,
            active: Arc::new(AtomicBool::new(true)),
        }
    }

    pub fn active_handle(&self) -> Arc<AtomicBool> {
        self.active.clone()
    }
}

impl ToolWaterfallListener<ToolRunContext, ExecuteOutput> for CheckpointToolExecuteListener {
    fn call<'a>(
        &'a self,
        exec: &'a ToolRunContext,
        next: ToolNext<'a, ExecuteOutput>,
    ) -> CordisBoxFuture<'a, ExecuteOutput> {
        Box::pin(async move {
            if !self.active.load(Ordering::SeqCst) || exec.agent.is_none() || exec.parent.is_some()
            {
                return next.run().await;
            }
            let session = exec
                .agent
                .as_ref()
                .expect("agent presence checked above")
                .session();
            self.sessions.flush(session).await?;
            if exec.signal().aborted() {
                return Ok(aborted_before_dispatch_result());
            }
            next.run().await
        })
    }
}

/// Input of the canonical `agent/pre-step` waterfall contract.
///
/// The policy itself reads only `agent`; the remaining fields preserve the
/// oracle payload for other listeners in the same chain.
#[derive(Clone)]
pub struct PreStepInput {
    pub agent: Arc<Agent>,
    pub messages: Vec<UserMessage>,
    pub turn: u64,
    pub step: u64,
    pub signal: Cancellation,
    pub model_selection: ModelSelection,
}

/// Marker for the oracle's true-only `startsRequestSeries` declaration.
///
/// Rust has no literal-`true` type, so presence of this zero-sized marker is
/// the exact representable form: absent means no declaration and present means
/// `startsRequestSeries: true`; a false value cannot be constructed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StartsRequestSeries;

/// Whether and with which messages the loop enters a proposed step.
///
/// The Rust enum discriminant carries the oracle's `kind: 'reject' | 'enter'`
/// tag; downstream listeners must preserve `starts_request_series` and the
/// message batch unless they intentionally replace either one.
#[derive(Clone, Debug, PartialEq)]
pub enum PreStepDecision {
    Reject,
    Enter {
        messages: Vec<UserMessage>,
        starts_request_series: Option<StartsRequestSeries>,
    },
}

pub type PreStepOutput = Result<PreStepDecision, HarnessError>;

/// The `agent/pre-step` shared-waterfall listener installed by this plugin.
pub struct CheckpointPreStepListener {
    sessions: Arc<dyn CheckpointSessions>,
}

impl CheckpointPreStepListener {
    pub fn new(sessions: Arc<dyn CheckpointSessions>) -> Self {
        Self { sessions }
    }
}

impl SharedWaterfallListener<PreStepInput, PreStepOutput> for CheckpointPreStepListener {
    fn call(
        &self,
        input: PreStepInput,
        next: SharedNext<PreStepInput, PreStepOutput>,
    ) -> CordisBoxFuture<'static, PreStepOutput> {
        let sessions = self.sessions.clone();
        Box::pin(async move {
            sessions.flush(input.agent.session()).await?;
            next.run().await
        })
    }
}

/// Zero-configuration Cordis plugin equivalent of the oracle's exported
/// function plugin.
pub struct SessionCheckpointPolicyPlugin;

impl SessionCheckpointPolicyPlugin {
    pub const fn new() -> Self {
        Self
    }
}

impl Default for SessionCheckpointPolicyPlugin {
    fn default() -> Self {
        Self::new()
    }
}

fn missing(service: &str) -> anyhow::Error {
    anyhow::anyhow!("{NAME} requires injected service {service}")
}

#[async_trait]
impl Plugin for SessionCheckpointPolicyPlugin {
    fn name(&self) -> &'static str {
        NAME
    }

    async fn apply(&self, ctx: &Context) -> anyhow::Result<()> {
        if !ctx.has("sessionPersistence") {
            return Err(missing("sessionPersistence"));
        }
        let llm = ctx.get::<LlmRuntime>("llm").ok_or_else(|| missing("llm"))?;
        let sessions = ctx
            .get::<CheckpointSessionsService>("sessions")
            .ok_or_else(|| missing("sessions"))?
            .inner();
        let tools = ctx
            .get::<u022b::ToolExecutionPipeline>("tools")
            .ok_or_else(|| missing("tools"))?;
        let plane = ctx
            .get::<dsh_cordis::EventPlane>(EVENT_PLANE_SERVICE_KEY)
            .ok_or_else(|| anyhow::anyhow!("{NAME} requires the Cordis event plane"))?;

        let subscription = llm.on_stream_interceptor(Arc::new(
            CheckpointLlmStreamInterceptor::new(sessions.clone()),
        ));
        ctx.effect(move || async move {
            subscription.dispose();
        })?;

        let listener = Arc::new(CheckpointToolExecuteListener::new(sessions.clone()));
        tools.add_execute_listener(listener.clone());
        let active = listener.active_handle();
        ctx.effect(move || async move {
            active.store(false, Ordering::SeqCst);
        })?;

        plane
            .shared_waterfall::<PreStepInput, PreStepOutput>("agent/pre-step")
            .on(ctx, false, CheckpointPreStepListener::new(sessions))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;

    use dsh_cordis::{EventPlane, Runtime};
    use dsh_core_agent::units::u031b::AgentOptions;
    use dsh_core_session::{SESSION_FORMAT_VERSION, SessionHeader};
    use dsh_core_tools::units::u022a::ToolRegistry;
    use dsh_core_tools::units::u022b::{
        ContentBlock, DefineToolOptions, ScheduledToolDispatch, ScheduledToolPreparation,
        ToolDefinition, ToolExecutionInput, ToolSignal, define_tool,
    };
    use dsh_llm_llm::units::u085b::types::StreamChunk;
    use dsh_prelude::futures::stream;
    use dsh_prelude::serde_json::{Value, json};
    use dsh_prelude::tokio::sync::Notify;

    struct RecordingSessions {
        sessions: Mutex<HashMap<String, LiveSession>>,
        events: Mutex<Vec<String>>,
        failure: Mutex<Option<HarnessError>>,
        hook: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
        gate: Mutex<Option<Arc<Notify>>>,
    }

    impl RecordingSessions {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                sessions: Mutex::new(HashMap::new()),
                events: Mutex::new(Vec::new()),
                failure: Mutex::new(None),
                hook: Mutex::new(None),
                gate: Mutex::new(None),
            })
        }

        fn insert(self: &Arc<Self>, session: &LiveSession) {
            self.sessions
                .lock()
                .expect("sessions")
                .insert(session.id().as_str().to_owned(), session.clone());
        }

        fn set_failure(&self, error: HarnessError) {
            *self.failure.lock().expect("failure") = Some(error);
        }

        fn set_hook(&self, hook: impl Fn() + Send + Sync + 'static) {
            *self.hook.lock().expect("hook") = Some(Arc::new(hook));
        }

        fn set_gate(&self, gate: Arc<Notify>) {
            *self.gate.lock().expect("gate") = Some(gate);
        }

        fn events(&self) -> Vec<String> {
            self.events.lock().expect("events").clone()
        }
    }

    impl CheckpointSessions for RecordingSessions {
        fn get(&self, id: &SessionId) -> Option<LiveSession> {
            self.sessions
                .lock()
                .expect("sessions")
                .get(id.as_str())
                .cloned()
        }

        fn flush<'a>(
            &'a self,
            session: LiveSession,
        ) -> CheckpointFuture<'a, Result<bool, HarnessError>> {
            Box::pin(async move {
                self.events
                    .lock()
                    .expect("events")
                    .push(format!("flush:{}", session.id()));
                let gate = self.gate.lock().expect("gate").clone();
                if let Some(gate) = gate {
                    gate.notified().await;
                }
                let hook = self.hook.lock().expect("hook").clone();
                if let Some(hook) = hook {
                    hook();
                }
                if let Some(error) = self.failure.lock().expect("failure").clone() {
                    Err(error)
                } else {
                    Ok(true)
                }
            })
        }
    }

    struct Services {
        llm: Arc<LlmRuntime>,
        sessions: Arc<RecordingSessions>,
        tools: Arc<u022b::ToolExecutionPipeline>,
        plane: Arc<EventPlane>,
    }

    #[async_trait]
    impl Plugin for Services {
        fn name(&self) -> &'static str {
            "checkpoint-test-services"
        }

        async fn apply(&self, ctx: &Context) -> anyhow::Result<()> {
            ctx.provide("llm", self.llm.clone())?;
            ctx.provide(
                "sessions",
                Arc::new(CheckpointSessionsService::new(
                    self.sessions.clone() as Arc<dyn CheckpointSessions>
                )),
            )?;
            ctx.provide("tools", self.tools.clone())?;
            ctx.provide("sessionPersistence", Arc::new(()))?;
            ctx.provide(EVENT_PLANE_SERVICE_KEY, self.plane.clone())?;
            Ok(())
        }
    }

    struct Composition {
        runtime: Runtime,
        llm: Arc<LlmRuntime>,
        sessions: Arc<RecordingSessions>,
        pipeline: Arc<u022b::ToolExecutionPipeline>,
        plane: Arc<EventPlane>,
    }

    async fn compose(pipeline: Arc<u022b::ToolExecutionPipeline>) -> Composition {
        let llm = Arc::new(LlmRuntime::new());
        let sessions = RecordingSessions::new();
        let plane = Arc::new(EventPlane::new());
        let services = Services {
            llm: llm.clone(),
            sessions: sessions.clone(),
            tools: pipeline.clone(),
            plane: plane.clone(),
        };
        let mut runtime = Runtime::new();
        runtime.mount(&services).await.expect("services mount");
        runtime
            .mount(&SessionCheckpointPolicyPlugin::new())
            .await
            .expect("checkpoint policy mounts");
        Composition {
            runtime,
            llm,
            sessions,
            pipeline,
            plane,
        }
    }

    fn test_session(id: &str) -> LiveSession {
        let header = SessionHeader {
            version: SESSION_FORMAT_VERSION,
            id: SessionId::from(id),
            created_at: 1_700_000_000_000,
            is_seeded: false,
            cwd: Some("/tmp".into()),
            parent_session: None,
            origin: None,
            delegation_depth: Some(0),
            agent_preset: None,
        };
        LiveSession::new(header, vec![]).expect("live session")
    }

    fn test_agent(id: &str) -> Arc<Agent> {
        Agent::compose(test_session(id), AgentOptions::default()).expect("agent")
    }

    fn generate_options(session_id: Option<String>) -> GenerateOptions {
        GenerateOptions {
            provider: "test".into(),
            model: "model".into(),
            reasoning_effort: None,
            messages: Vec::new(),
            system: None,
            tools: None,
            tool_history: None,
            temperature: None,
            max_tokens: None,
            stop: None,
            signal: None,
            session_id,
            purpose: None,
        }
    }

    struct ProbeInterceptor {
        invoked: Arc<AtomicBool>,
    }

    impl LlmStreamInterceptor for ProbeInterceptor {
        fn intercept(&self, _options: GenerateOptions, _next: StreamNext) -> LlmStream {
            self.invoked.store(true, Ordering::SeqCst);
            stream::iter(vec![Ok(StreamChunk::TextDelta {
                index: 0.0,
                text: "chunk".into(),
            })])
            .boxed()
        }
    }

    fn echo_tool(body_invocations: Arc<AtomicUsize>) -> Arc<ToolDefinition> {
        Arc::new(
            define_tool(DefineToolOptions {
                name: "echo".into(),
                description: "Echo text".into(),
                parameters: json!({
                    "text": { "type": "string", "required": true }
                }),
                output_schema: json!({ "type": "string" }),
                render: Arc::new(|_args, value| {
                    Ok(vec![ContentBlock::Text {
                        text: value.as_str().expect("validated string").to_owned(),
                    }])
                }),
                presentation_meta: None,
                defer_loading: None,
                timeout_ms: None,
                is_concurrency_safe: None,
                execute: Arc::new(move |args, _exec| {
                    let body_invocations = body_invocations.clone();
                    Box::pin(async move {
                        body_invocations.fetch_add(1, Ordering::SeqCst);
                        Ok(args.get("text").cloned().expect("validated text"))
                    })
                }),
                project_content: None,
                finalize_content: None,
                present_call: None,
                present_result: None,
            })
            .expect("echo definition"),
        )
    }

    async fn dispatch_echo_input(
        pipeline: &u022b::ToolExecutionPipeline,
        agent: Option<Arc<Agent>>,
        parent: Option<u64>,
        signal: ToolSignal,
    ) -> ToolExecutionResult {
        let mut input =
            ToolExecutionInput::root("call-1", "echo", json!({ "text": "hello" }), signal);
        input.agent = agent;
        input.parent = parent;
        let preparation = pipeline.prepare(input).await;
        let ScheduledToolPreparation::Dispatch { exec } = preparation else {
            panic!("expected dispatch")
        };
        match pipeline.dispatch(exec).await {
            ScheduledToolDispatch::PostResult { result }
            | ScheduledToolDispatch::FinalResult { result } => result,
        }
    }

    async fn dispatch_echo(
        pipeline: &u022b::ToolExecutionPipeline,
        agent: Arc<Agent>,
        signal: ToolSignal,
    ) -> ToolExecutionResult {
        dispatch_echo_input(pipeline, Some(agent), None, signal).await
    }

    fn pre_step_input(agent: Arc<Agent>) -> PreStepInput {
        let (_source, signal) = dsh_core_agent::CancelSource::new();
        PreStepInput {
            agent,
            messages: vec![UserMessage::new_text("hello", "user")],
            turn: 1,
            step: 1,
            signal,
            model_selection: ModelSelection {
                provider: "test".into(),
                model: "model".into(),
                reasoning_effort: None,
            },
        }
    }

    #[test]
    fn plugin_metadata_matches_oracle() {
        assert_eq!(NAME, "session-checkpoint-policy");
        assert_eq!(INJECT, ["llm", "sessionPersistence", "sessions", "tools"]);
    }

    #[test]
    fn canonical_aborted_result_matches_oracle_wire_shape() {
        let result = aborted_before_dispatch_result();
        assert!(result.is_error);
        let json = serde_json::to_value(&result).expect("serialize");
        assert_eq!(
            json,
            json!({
                "isError": true,
                "error": {
                    "message": ABORTED_BEFORE_DISPATCH_MESSAGE,
                    "info": { "name": "AbortError", "code": TOOL_ABORTED_BEFORE_DISPATCH }
                },
                "content": [{ "type": "text", "text": ABORTED_BEFORE_DISPATCH_TEXT }]
            })
        );
        assert!(json.get("value").is_none());
        assert!(json.get("concludesTurn").is_none());
    }

    #[dsh_prelude::tokio::test]
    async fn real_cordis_llm_stream_flush_failure_blocks_adapter_dispatch() {
        let pipeline = Arc::new(u022b::ToolExecutionPipeline::new(
            u022b::ResolvedToolSet::empty(),
        ));
        let composition = compose(pipeline).await;
        let session = test_session("llm-flush-fails");
        composition.sessions.insert(&session);
        composition
            .sessions
            .set_failure(HarnessError::harness("storage offline", "STORAGE_OFFLINE"));
        let invoked = Arc::new(AtomicBool::new(false));
        let _probe_subscription =
            composition
                .llm
                .on_stream_interceptor(Arc::new(ProbeInterceptor {
                    invoked: invoked.clone(),
                }));

        let items = composition
            .llm
            .stream(generate_options(Some("llm-flush-fails".into())))
            .collect::<Vec<_>>()
            .await;

        assert_eq!(items.len(), 1);
        let error = items[0].as_ref().expect_err("flush failure item");
        assert_eq!(error.message(), "storage offline");
        assert_eq!(error.code(), "STORAGE_OFFLINE");
        assert!(!invoked.load(Ordering::SeqCst));
        composition.runtime.shutdown().await;
    }

    #[dsh_prelude::tokio::test]
    async fn real_cordis_llm_stream_delays_dispatch_until_flush_and_passes_unknown_sessions() {
        let pipeline = Arc::new(u022b::ToolExecutionPipeline::new(
            u022b::ResolvedToolSet::empty(),
        ));
        let composition = compose(pipeline).await;
        let session = test_session("llm-flush-gated");
        composition.sessions.insert(&session);
        let gate = Arc::new(Notify::new());
        composition.sessions.set_gate(gate.clone());
        let invoked = Arc::new(AtomicBool::new(false));
        let _probe_subscription =
            composition
                .llm
                .on_stream_interceptor(Arc::new(ProbeInterceptor {
                    invoked: invoked.clone(),
                }));

        let stream = composition
            .llm
            .stream(generate_options(Some("llm-flush-gated".into())));
        let collect = dsh_prelude::tokio::spawn(async move { stream.collect::<Vec<_>>().await });
        for _ in 0..20 {
            if !composition.sessions.events().is_empty() {
                break;
            }
            dsh_prelude::tokio::task::yield_now().await;
        }
        assert_eq!(composition.sessions.events(), ["flush:llm-flush-gated"]);
        assert!(!invoked.load(Ordering::SeqCst));
        gate.notify_one();
        let items = collect.await.expect("collect task");
        assert!(matches!(
            items.as_slice(),
            [Ok(StreamChunk::TextDelta { .. })]
        ));
        assert!(invoked.load(Ordering::SeqCst));

        let no_session_items = composition
            .llm
            .stream(generate_options(None))
            .collect::<Vec<_>>()
            .await;
        assert!(matches!(
            no_session_items.as_slice(),
            [Ok(StreamChunk::TextDelta { .. })]
        ));
        let unknown_items = composition
            .llm
            .stream(generate_options(Some("unknown".into())))
            .collect::<Vec<_>>()
            .await;
        assert!(matches!(
            unknown_items.as_slice(),
            [Ok(StreamChunk::TextDelta { .. })]
        ));
        composition.runtime.shutdown().await;
    }

    #[dsh_prelude::tokio::test]
    async fn real_cordis_tool_execute_flushes_top_level_calls_before_the_body() {
        let body_invocations = Arc::new(AtomicUsize::new(0));
        let registry = ToolRegistry::new();
        let _registration = registry
            .register(echo_tool(body_invocations.clone()))
            .expect("register echo");
        let pipeline = Arc::new(registry.execution_pipeline());
        let composition = compose(pipeline).await;

        let result = dispatch_echo(
            &composition.pipeline,
            test_agent("tool-flush-success"),
            ToolSignal::new(),
        )
        .await;

        assert!(!result.is_error);
        assert_eq!(result.value, Some(Value::String("hello".into())));
        assert_eq!(body_invocations.load(Ordering::SeqCst), 1);
        assert_eq!(composition.sessions.events(), ["flush:tool-flush-success"]);
        composition.runtime.shutdown().await;
    }

    #[dsh_prelude::tokio::test]
    async fn real_cordis_tool_execute_bypasses_agentless_and_nested_calls() {
        let body_invocations = Arc::new(AtomicUsize::new(0));
        let registry = ToolRegistry::new();
        let _registration = registry
            .register(echo_tool(body_invocations.clone()))
            .expect("register echo");
        let pipeline = Arc::new(registry.execution_pipeline());
        let composition = compose(pipeline).await;

        let agentless =
            dispatch_echo_input(&composition.pipeline, None, None, ToolSignal::new()).await;
        let nested = dispatch_echo_input(
            &composition.pipeline,
            Some(test_agent("nested-tool-agent")),
            Some(7),
            ToolSignal::new(),
        )
        .await;

        assert!(!agentless.is_error);
        assert!(!nested.is_error);
        assert_eq!(body_invocations.load(Ordering::SeqCst), 2);
        assert!(composition.sessions.events().is_empty());
        composition.runtime.shutdown().await;
    }

    #[dsh_prelude::tokio::test]
    async fn real_cordis_tool_execute_aborts_after_flush_without_invoking_body() {
        let body_invocations = Arc::new(AtomicUsize::new(0));
        let registry = ToolRegistry::new();
        let _registration = registry
            .register(echo_tool(body_invocations.clone()))
            .expect("register echo");
        let pipeline = Arc::new(registry.execution_pipeline());
        let composition = compose(pipeline).await;
        let agent = test_agent("tool-abort-agent");
        let signal = ToolSignal::new();
        let hook_signal = signal.clone();
        composition.sessions.set_hook(move || {
            hook_signal.abort(HarnessError::abort("user aborted", "ABORTED"));
        });

        let result = dispatch_echo(&composition.pipeline, agent, signal).await;

        assert_eq!(body_invocations.load(Ordering::SeqCst), 0);
        assert!(result.is_error);
        assert_eq!(
            result.error.as_ref().expect("error").message,
            ABORTED_BEFORE_DISPATCH_MESSAGE
        );
        assert_eq!(
            result
                .error
                .as_ref()
                .and_then(|failure| failure.info.as_ref())
                .map(|info| info.code.as_str()),
            Some(TOOL_ABORTED_BEFORE_DISPATCH)
        );
        assert_eq!(composition.sessions.events(), ["flush:tool-abort-agent"]);
        composition.runtime.shutdown().await;
    }

    #[dsh_prelude::tokio::test]
    async fn real_cordis_tool_execute_flush_failure_is_fail_closed() {
        let body_invocations = Arc::new(AtomicUsize::new(0));
        let registry = ToolRegistry::new();
        let _registration = registry
            .register(echo_tool(body_invocations.clone()))
            .expect("register echo");
        let pipeline = Arc::new(registry.execution_pipeline());
        let composition = compose(pipeline).await;
        composition
            .sessions
            .set_failure(HarnessError::harness("disk full", "STORAGE_FULL"));

        let result = dispatch_echo(
            &composition.pipeline,
            test_agent("tool-flush-fails"),
            ToolSignal::new(),
        )
        .await;

        assert_eq!(body_invocations.load(Ordering::SeqCst), 0);
        assert!(result.is_error);
        assert_eq!(result.error.as_ref().expect("error").message, "disk full");
        composition.runtime.shutdown().await;
    }

    #[dsh_prelude::tokio::test]
    async fn real_cordis_tool_execute_unloads_to_plain_passthrough() {
        let body_invocations = Arc::new(AtomicUsize::new(0));
        let registry = ToolRegistry::new();
        let _registration = registry
            .register(echo_tool(body_invocations.clone()))
            .expect("register echo");
        let pipeline = Arc::new(registry.execution_pipeline());
        let composition = compose(pipeline).await;
        composition.runtime.shutdown().await;

        let result = dispatch_echo(
            &composition.pipeline,
            test_agent("after-unload"),
            ToolSignal::new(),
        )
        .await;

        assert!(!result.is_error);
        assert_eq!(result.value, Some(Value::String("hello".into())));
        assert_eq!(body_invocations.load(Ordering::SeqCst), 1);
        assert!(composition.sessions.events().is_empty());
    }

    #[dsh_prelude::tokio::test]
    async fn real_cordis_pre_step_flushes_before_entering() {
        let pipeline = Arc::new(u022b::ToolExecutionPipeline::new(
            u022b::ResolvedToolSet::empty(),
        ));
        let composition = compose(pipeline).await;
        let waterfall = composition
            .plane
            .shared_waterfall::<PreStepInput, PreStepOutput>("agent/pre-step");
        let order = Arc::new(Mutex::new(Vec::new()));
        let next_order = order.clone();
        let input = pre_step_input(test_agent("pre-step-agent"));
        let decision = waterfall
            .dispatch(input, move |_input| {
                let next_order = next_order.clone();
                Box::pin(async move {
                    next_order.lock().expect("order").push("next");
                    Ok(PreStepDecision::Enter {
                        messages: Vec::new(),
                        starts_request_series: None,
                    })
                })
            })
            .await;

        assert!(matches!(decision, Ok(PreStepDecision::Enter { .. })));
        assert_eq!(composition.sessions.events(), ["flush:pre-step-agent"]);
        assert_eq!(order.lock().expect("order").as_slice(), ["next"]);
        composition.runtime.shutdown().await;
    }

    #[dsh_prelude::tokio::test]
    async fn real_cordis_pre_step_flush_failure_blocks_step_entry() {
        let pipeline = Arc::new(u022b::ToolExecutionPipeline::new(
            u022b::ResolvedToolSet::empty(),
        ));
        let composition = compose(pipeline).await;
        composition
            .sessions
            .set_failure(HarnessError::harness("flush failed", "STORAGE_OFFLINE"));
        let waterfall = composition
            .plane
            .shared_waterfall::<PreStepInput, PreStepOutput>("agent/pre-step");
        let entered = Arc::new(AtomicBool::new(false));
        let entered_fallback = entered.clone();
        let decision = waterfall
            .dispatch(
                pre_step_input(test_agent("pre-step-fails")),
                move |_input| {
                    let entered = entered_fallback.clone();
                    Box::pin(async move {
                        entered.store(true, Ordering::SeqCst);
                        Ok(PreStepDecision::Enter {
                            messages: Vec::new(),
                            starts_request_series: None,
                        })
                    })
                },
            )
            .await;

        let error = decision.expect_err("flush rejection");
        assert_eq!(error.message, "flush failed");
        assert!(!entered.load(Ordering::SeqCst));
        composition.runtime.shutdown().await;
    }

    #[dsh_prelude::tokio::test]
    async fn real_cordis_pre_step_registration_is_an_activation_effect() {
        let pipeline = Arc::new(u022b::ToolExecutionPipeline::new(
            u022b::ResolvedToolSet::empty(),
        ));
        let composition = compose(pipeline).await;
        let waterfall = composition
            .plane
            .shared_waterfall::<PreStepInput, PreStepOutput>("agent/pre-step");
        composition.runtime.shutdown().await;

        let decision = waterfall
            .dispatch(
                pre_step_input(test_agent("after-pre-step-unload")),
                |_input| {
                    Box::pin(async move {
                        Ok(PreStepDecision::Enter {
                            messages: Vec::new(),
                            starts_request_series: None,
                        })
                    })
                },
            )
            .await;

        assert!(matches!(decision, Ok(PreStepDecision::Enter { .. })));
        assert!(composition.sessions.events().is_empty());
    }
}
