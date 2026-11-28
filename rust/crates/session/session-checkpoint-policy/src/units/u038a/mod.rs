//! Migration unit `u038a`: semantic durability checkpoints for model requests,
//! top-level tool dispatch, and agent step boundaries.
//!
//! Port of `packages/session/session-checkpoint-policy/src/index.ts`.
//!
//! The TypeScript plugin installs three cordis waterfall listeners whose only
//! behavior is *when* durability flushes happen relative to side-effect
//! boundaries:
//!
//! - `llm/stream`: when the request names a live session, the downstream
//!   adapter stream is not even constructed until `sessions.flush(session)`
//!   has completed. A flush rejection prevents adapter dispatch entirely
//!   (fail-closed); without a session id or with an unknown session the chain
//!   is passed through unmodified.
//! - `tools/execute`: only top-level calls (`agent` present, `parent` absent)
//!   checkpoint; nested dispatches reuse the durable outer call. The flush is
//!   awaited before the tool body runs, and if the call's abort signal fired
//!   by the time the flush completed, the canonical aborted-before-dispatch
//!   result is materialized instead of invoking the tool body.
//! - `agent/pre-step`: everything committed by the preceding step is flushed
//!   before the next request boundary; the first step's flush is an
//!   intentional no-op beyond prompt intake.
//!
//! Cross-lane facades: `dsh-core-tools`, `dsh-core-agent`, and
//! `dsh-core-session` are still generated placeholders in this workspace, so
//! the canonical wire types (`ToolExecutionResult` and friends, exactly as
//! specified by `packages/core/tools/src/contracts.ts`) are ported here and
//! the flush/abort/session surfaces are generic parameters. Integration must
//! deduplicate these types into the core crates once they land and wire these
//! combinators into the cordis `Waterfall` chains; `ContentBlock` is already
//! reused from `dsh-llm-llm`, its canonical port location.

use futures::stream::{BoxStream, Stream, StreamExt};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use dsh_llm_llm::units::u085a::ContentBlock;

/// Cordis plugin name used by Loader diagnostics.
pub const NAME: &str = "session-checkpoint-policy";

/// Services whose request, tool, session, and persistence boundaries this policy joins.
pub const INJECT: [&str; 4] = ["llm", "sessionPersistence", "sessions", "tools"];

/// Canonical error code for cancellation after a tool body was invoked.
pub const TOOL_ABORTED: &str = "ABORTED";

/// Canonical error code for cancellation before a tool body was invoked.
pub const TOOL_ABORTED_BEFORE_DISPATCH: &str = "ABORTED_BEFORE_DISPATCH";

/// Model-facing text of a call cancelled before dispatch, exactly as the
/// TypeScript oracle renders it (including the `Error: ` envelope prefix).
pub const ABORTED_BEFORE_DISPATCH_TEXT: &str = "Error: tool call aborted before dispatch";

/// Structured failure message without the model-facing envelope.
pub const ABORTED_BEFORE_DISPATCH_MESSAGE: &str = "tool call aborted before dispatch";

/// Structured error metadata for a failed tool call (alongside the model-facing text).
///
/// Canonical port of `ToolErrorInfo` in `packages/core/tools/src/contracts.ts`;
/// see the module-level cross-lane facade note.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ToolErrorInfo {
    pub name: String,
    pub code: String,
    /// Optional raw user-facing detail; durable projections preserve it but
    /// model-facing content does not include it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Canonical failure detail; internal routing information remains optional.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ToolFailure {
    /// Human-readable failure message without the `Error: ` envelope.
    pub message: String,
    /// Internal error class/code used by policy and durable diagnostics.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub info: Option<ToolErrorInfo>,
}

/// Successful canonical tool execution.
///
/// `value`, `meta`, and `additionalContexts` are typed as `serde_json::Value`
/// pending the cross-lane ports of `JsonValue` (`dsh-util-values`) and
/// `UserMessage` (`dsh-core-session`); see the module-level facade note.
/// `additionalContexts` is a JSON array of user messages when present.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ToolExecutionSuccess {
    pub is_error: bool,
    /// Execution-local canonical value; deliberately omitted from durable events.
    pub value: serde_json::Value,
    pub content: Vec<ContentBlock>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meta: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub additional_contexts: Option<Vec<serde_json::Value>>,
    /// The agent loop stops after committing this successful result batch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub concludes_turn: Option<bool>,
}

impl ToolExecutionSuccess {
    /// Serialize field order and absence exactly as the TypeScript object
    /// literals do: `error` never appears on a success.
    fn wire_is_error(&self) -> bool {
        debug_assert!(!self.is_error, "success results carry isError: false");
        self.is_error
    }
}

/// Failed canonical tool execution; failures never carry a successful value.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ToolExecutionFailure {
    pub is_error: bool,
    pub error: ToolFailure,
    pub content: Vec<ContentBlock>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meta: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub additional_contexts: Option<Vec<serde_json::Value>>,
}

/// The discriminated, execution-local outcome of one tool call.
///
/// The `isError` boolean discriminates the variants on the wire, matching the
/// TypeScript union `ToolExecutionSuccess | ToolExecutionFailure`.
#[derive(Clone, Debug, PartialEq)]
pub enum ToolExecutionResult {
    Success(Box<ToolExecutionSuccess>),
    Failure(Box<ToolExecutionFailure>),
}

impl ToolExecutionResult {
    pub fn is_error(&self) -> bool {
        match self {
            Self::Success(success) => success.wire_is_error(),
            Self::Failure(_) => true,
        }
    }
}

impl Serialize for ToolExecutionResult {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Success(success) => success.serialize(serializer),
            Self::Failure(failure) => failure.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for ToolExecutionResult {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        let is_error = value
            .get("isError")
            .and_then(serde_json::Value::as_bool)
            .ok_or_else(|| {
                serde::de::Error::custom("tool execution result requires boolean isError")
            })?;
        if is_error {
            serde_json::from_value(value)
                .map(|failure| Self::Failure(Box::new(failure)))
                .map_err(serde::de::Error::custom)
        } else {
            serde_json::from_value(value)
                .map(|success| Self::Success(Box::new(success)))
                .map_err(serde::de::Error::custom)
        }
    }
}

/// Materialize the canonical result for a call cancelled before tool dispatch.
///
/// Exact port of `abortedBeforeDispatchResult()` in the oracle: the content is
/// the enveloped model-facing text, the failure message drops the envelope,
/// and the structured identity is `AbortError` / `ABORTED_BEFORE_DISPATCH`.
pub fn aborted_before_dispatch_result() -> ToolExecutionResult {
    ToolExecutionResult::Failure(Box::new(ToolExecutionFailure {
        is_error: true,
        error: ToolFailure {
            message: ABORTED_BEFORE_DISPATCH_MESSAGE.to_string(),
            info: Some(ToolErrorInfo {
                name: "AbortError".to_string(),
                code: TOOL_ABORTED_BEFORE_DISPATCH.to_string(),
                reason: None,
            }),
        },
        content: vec![ContentBlock::Text {
            text: ABORTED_BEFORE_DISPATCH_TEXT.to_string(),
        }],
        meta: None,
        additional_contexts: None,
    }))
}

/// Delay construction of the downstream model stream until the complete logged
/// request prefix is durable.
///
/// Exact port of `afterCheckpoint` in the oracle. The downstream stream
/// constructor `next` is not invoked until `flush` has resolved, so a flush
/// failure prevents adapter dispatch entirely. The TypeScript async generator
/// surfaces a flush rejection as a thrown stream error; this port yields one
/// `Err` item and then terminates, which is the faithful Rust stream
/// representation of the same failure — downstream chunks can only ever
/// appear as `Ok` items after durability.
pub fn after_checkpoint<T, E, Flush, Next, Downstream>(
    flush: Flush,
    next: Next,
) -> BoxStream<'static, Result<T, E>>
where
    T: Send + 'static,
    E: Send + 'static,
    Flush: Future<Output = Result<(), E>> + Send + 'static,
    Next: FnOnce() -> Downstream + Send + 'static,
    Downstream: Stream<Item = T> + Send + 'static,
{
    async_stream::stream! {
        if let Err(error) = flush.await {
            yield Err(error);
            return;
        }
        let mut downstream = Box::pin(next());
        while let Some(item) = downstream.next().await {
            yield Ok(item);
        }
    }
    .boxed()
}

/// The `llm/stream` listener behavior.
///
/// Exact port of the oracle's first listener:
/// - `session_id` absent (`options.sessionId === undefined`): pass the chain
///   through unmodified; the downstream constructor runs immediately.
/// - session unknown (`ctx.sessions.get` returns `undefined`): same passthrough.
/// - otherwise the downstream stream is deferred behind the session flush.
///
/// In both passthrough cases `next` is invoked synchronously during listener
/// evaluation, exactly like the oracle; in the checkpoint case it is invoked
/// only after the flush resolves. `flush` is the narrow cross-lane facade for
/// `ctx.sessions.flush(session)`; the session handle `S` is opaque to this
/// policy. All items are wrapped in `Ok`/`Err` uniformly so both branches
/// share one stream type; passthrough items are infallibly `Ok`.
pub fn llm_stream_with_checkpoint<S, T, E, Flush, FlushFut, Next, Downstream>(
    session_id: Option<&str>,
    lookup: impl FnOnce(&str) -> Option<S>,
    flush: Flush,
    next: Next,
) -> BoxStream<'static, Result<T, E>>
where
    T: Send + 'static,
    E: Send + 'static,
    Flush: FnOnce(S) -> FlushFut + Send + 'static,
    FlushFut: Future<Output = Result<(), E>> + Send + 'static,
    Next: FnOnce() -> Downstream + Send + 'static,
    Downstream: Stream<Item = T> + Send + 'static,
{
    let session = session_id.and_then(lookup);
    match session {
        None => {
            let downstream = next();
            downstream.map(Ok).boxed()
        }
        Some(session) => after_checkpoint(flush(session), next),
    }
}

/// The `tools/execute` listener behavior for one call.
///
/// Exact port of the oracle's second listener:
/// - calls without an agent, and nested dispatches (`parent` present), pass
///   through without any flush — nested calls reuse the durable outer call.
/// - top-level calls await the session flush before the tool body; a flush
///   failure is fail-closed and the body is never invoked.
/// - the abort signal is re-read *after* the flush completes: a call cancelled
///   while the flush was in flight materializes the canonical
///   aborted-before-dispatch result instead of running the tool body.
///
/// `next` is the downstream chain (the tool body side effect). `aborted` is a
/// closure over the call's cancellation signal, evaluated at the oracle's
/// exact observation point. `FlushError` propagates to the caller unchanged,
/// preserving the oracle's rejection value.
pub async fn checkpoint_tool_execute<E, Aborted, Next, NextFut>(
    has_agent: bool,
    has_parent: bool,
    flush: impl Future<Output = Result<(), E>> + Send,
    aborted: Aborted,
    next: Next,
) -> Result<ToolExecutionResult, E>
where
    Aborted: Fn() -> bool + Send,
    Next: FnOnce() -> NextFut + Send,
    NextFut: Future<Output = ToolExecutionResult> + Send,
{
    if !has_agent || has_parent {
        return Ok(next().await);
    }
    flush.await?;
    if aborted() {
        return Ok(aborted_before_dispatch_result());
    }
    Ok(next().await)
}

/// The `agent/pre-step` listener behavior for one step boundary.
///
/// Exact port of the oracle's third listener: before each request, persist
/// everything committed by the preceding step. The first step's flush is an
/// intentional no-op beyond any prompt intake, but it is still awaited — the
/// listener performs no step-number special-casing. The downstream decision is
/// passed through unchanged; a flush failure is fail-closed and the step is
/// never entered.
///
/// The decision type `D` is generic pending the cross-lane port of
/// `PreStepDecision` in `dsh-core-agent`; the policy never inspects it.
pub async fn checkpoint_pre_step<D, E, Flush, Next, NextFut>(
    flush: Flush,
    next: Next,
) -> Result<D, E>
where
    Flush: Future<Output = Result<(), E>> + Send,
    Next: FnOnce() -> NextFut + Send,
    NextFut: Future<Output = D> + Send,
{
    flush.await?;
    Ok(next().await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    };

    use futures::stream;

    #[test]
    fn plugin_metadata_matches_oracle() {
        assert_eq!(NAME, "session-checkpoint-policy");
        assert_eq!(INJECT, ["llm", "sessionPersistence", "sessions", "tools"]);
    }

    #[test]
    fn aborted_result_matches_oracle_shape() {
        let result = aborted_before_dispatch_result();
        assert!(result.is_error());
        let json = serde_json::to_value(&result).expect("serialize");
        assert_eq!(
            json,
            serde_json::json!({
                "isError": true,
                "error": {
                    "message": "tool call aborted before dispatch",
                    "info": { "name": "AbortError", "code": "ABORTED_BEFORE_DISPATCH" }
                },
                "content": [{ "type": "text", "text": "Error: tool call aborted before dispatch" }]
            })
        );
        // No success-only keys may leak onto the failure wire shape.
        assert!(json.get("value").is_none());
        assert!(json.get("concludesTurn").is_none());
    }

    #[test]
    fn result_round_trips_through_wire_form() {
        let result = aborted_before_dispatch_result();
        let json = serde_json::to_string(&result).expect("serialize");
        let parsed: ToolExecutionResult = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(parsed, result);
    }

    #[tokio::test]
    async fn checkpoint_delays_downstream_until_flush_resolves() {
        let order = Arc::new(Mutex::new(Vec::new()));
        let flush_order = order.clone();
        let next_order = order.clone();
        let stream = after_checkpoint(
            async move {
                flush_order.lock().expect("order").push("flush");
                Ok::<(), &'static str>(())
            },
            move || {
                next_order.lock().expect("order").push("next");
                stream::iter(vec![1, 2, 3])
            },
        );
        // Nothing is constructed before the first poll.
        assert!(order.lock().expect("order").is_empty());
        let items: Vec<_> = stream.collect().await;
        assert_eq!(items, vec![Ok(1), Ok(2), Ok(3)]);
        assert_eq!(order.lock().expect("order").as_slice(), ["flush", "next"]);
    }

    #[tokio::test]
    async fn checkpoint_flush_failure_never_constructs_downstream() {
        let constructed = Arc::new(AtomicBool::new(false));
        let flag = constructed.clone();
        let stream = after_checkpoint(async { Err::<(), _>("flush failed") }, move || {
            flag.store(true, Ordering::SeqCst);
            stream::iter(vec![1])
        });
        let items: Vec<_> = stream.collect().await;
        assert_eq!(items, vec![Err("flush failed")]);
        assert!(!constructed.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn llm_stream_bypasses_without_session_id() {
        let flushed = Arc::new(AtomicBool::new(false));
        let flush_flag = flushed.clone();
        let stream = llm_stream_with_checkpoint(
            None,
            |_id: &str| Some(()),
            move |_session: ()| {
                let flag = flush_flag.clone();
                async move {
                    flag.store(true, Ordering::SeqCst);
                    Ok::<(), &'static str>(())
                }
            },
            || stream::iter(vec!["chunk"]),
        );
        let items: Vec<_> = stream.collect().await;
        assert_eq!(items, vec![Ok("chunk")]);
        assert!(!flushed.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn llm_stream_bypasses_for_unknown_session() {
        let flushed = Arc::new(AtomicBool::new(false));
        let flush_flag = flushed.clone();
        let stream = llm_stream_with_checkpoint(
            Some("missing-session"),
            |_id: &str| None::<()>,
            move |_session: ()| {
                let flag = flush_flag.clone();
                async move {
                    flag.store(true, Ordering::SeqCst);
                    Ok::<(), &'static str>(())
                }
            },
            || stream::iter(vec!["chunk"]),
        );
        let items: Vec<_> = stream.collect().await;
        assert_eq!(items, vec![Ok("chunk")]);
        assert!(!flushed.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn llm_stream_checkpoints_known_session() {
        let flushes = Arc::new(AtomicUsize::new(0));
        let flush_count = flushes.clone();
        let stream = llm_stream_with_checkpoint(
            Some("session-1"),
            |id: &str| (id == "session-1").then(|| id.to_string()),
            move |session: String| {
                let count = flush_count.clone();
                async move {
                    assert_eq!(session, "session-1");
                    count.fetch_add(1, Ordering::SeqCst);
                    Ok::<(), &'static str>(())
                }
            },
            || stream::iter(vec![1, 2]),
        );
        let items: Vec<_> = stream.collect().await;
        assert_eq!(items, vec![Ok(1), Ok(2)]);
        assert_eq!(flushes.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn llm_stream_flush_failure_blocks_adapter_dispatch() {
        let dispatched = Arc::new(AtomicBool::new(false));
        let flag = dispatched.clone();
        let stream = llm_stream_with_checkpoint(
            Some("session-1"),
            |_: &str| Some(()),
            |_session: ()| async { Err::<(), _>("storage offline") },
            move || {
                flag.store(true, Ordering::SeqCst);
                stream::iter(vec![1])
            },
        );
        let items: Vec<_> = stream.collect().await;
        assert_eq!(items, vec![Err("storage offline")]);
        assert!(!dispatched.load(Ordering::SeqCst));
    }

    fn success_result() -> ToolExecutionResult {
        ToolExecutionResult::Success(Box::new(ToolExecutionSuccess {
            is_error: false,
            value: serde_json::json!(null),
            content: vec![ContentBlock::Text {
                text: "tool ran".to_string(),
            }],
            meta: None,
            additional_contexts: None,
            concludes_turn: None,
        }))
    }

    #[tokio::test]
    async fn tool_execute_bypasses_calls_without_agent() {
        let flushed = Arc::new(AtomicBool::new(false));
        let flag = flushed.clone();
        let result = checkpoint_tool_execute(
            false,
            false,
            async {
                flag.store(true, Ordering::SeqCst);
                Ok::<(), &'static str>(())
            },
            || false,
            || async { success_result() },
        )
        .await
        .expect("result");
        assert!(!result.is_error());
        assert!(!flushed.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn tool_execute_bypasses_nested_dispatches() {
        let flushed = Arc::new(AtomicBool::new(false));
        let flag = flushed.clone();
        let result = checkpoint_tool_execute(
            true,
            true,
            async {
                flag.store(true, Ordering::SeqCst);
                Ok::<(), &'static str>(())
            },
            || false,
            || async { success_result() },
        )
        .await
        .expect("result");
        assert!(!result.is_error());
        assert!(!flushed.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn tool_execute_flushes_before_top_level_body() {
        let order = Arc::new(Mutex::new(Vec::new()));
        let flush_order = order.clone();
        let body_order = order.clone();
        let result = checkpoint_tool_execute(
            true,
            false,
            async move {
                flush_order.lock().expect("order").push("flush");
                Ok::<(), &'static str>(())
            },
            || false,
            move || {
                let body_order = body_order.clone();
                async move {
                    body_order.lock().expect("order").push("body");
                    success_result()
                }
            },
        )
        .await
        .expect("result");
        assert!(!result.is_error());
        assert_eq!(order.lock().expect("order").as_slice(), ["flush", "body"]);
    }

    #[tokio::test]
    async fn tool_execute_aborts_after_flush_without_invoking_body() {
        let body_invoked = Arc::new(AtomicBool::new(false));
        let flag = body_invoked.clone();
        let result = checkpoint_tool_execute(
            true,
            false,
            async { Ok::<(), &'static str>(()) },
            || true,
            move || {
                let flag = flag.clone();
                async move {
                    flag.store(true, Ordering::SeqCst);
                    success_result()
                }
            },
        )
        .await
        .expect("result");
        assert!(!body_invoked.load(Ordering::SeqCst));
        assert_eq!(result, aborted_before_dispatch_result());
    }

    #[tokio::test]
    async fn tool_execute_observes_late_abort_signal() {
        // The signal is re-read after the flush: an abort that lands while the
        // flush is in flight must still materialize the canonical result.
        let aborted = Arc::new(AtomicBool::new(false));
        let signal = aborted.clone();
        let result = checkpoint_tool_execute(
            true,
            false,
            async move {
                signal.store(true, Ordering::SeqCst);
                Ok::<(), &'static str>(())
            },
            move || aborted.load(Ordering::SeqCst),
            || async { success_result() },
        )
        .await
        .expect("result");
        assert_eq!(result, aborted_before_dispatch_result());
    }

    #[tokio::test]
    async fn tool_execute_flush_failure_is_fail_closed() {
        let body_invoked = Arc::new(AtomicBool::new(false));
        let flag = body_invoked.clone();
        let result = checkpoint_tool_execute(
            true,
            false,
            async { Err::<(), _>("disk full") },
            || false,
            move || {
                let flag = flag.clone();
                async move {
                    flag.store(true, Ordering::SeqCst);
                    success_result()
                }
            },
        )
        .await;
        assert_eq!(result, Err("disk full"));
        assert!(!body_invoked.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn pre_step_flushes_before_entering() {
        let order = Arc::new(Mutex::new(Vec::new()));
        let flush_order = order.clone();
        let next_order = order.clone();
        let decision: Result<&str, &'static str> = checkpoint_pre_step(
            async move {
                flush_order.lock().expect("order").push("flush");
                Ok::<(), &'static str>(())
            },
            move || {
                let next_order = next_order.clone();
                async move {
                    next_order.lock().expect("order").push("next");
                    "enter"
                }
            },
        )
        .await;
        assert_eq!(decision, Ok("enter"));
        assert_eq!(order.lock().expect("order").as_slice(), ["flush", "next"]);
    }

    #[tokio::test]
    async fn pre_step_flush_failure_blocks_step_entry() {
        let entered = Arc::new(AtomicBool::new(false));
        let flag = entered.clone();
        let decision: Result<&str, &'static str> =
            checkpoint_pre_step(async { Err::<(), _>("flush failed") }, move || {
                let flag = flag.clone();
                async move {
                    flag.store(true, Ordering::SeqCst);
                    "enter"
                }
            })
            .await;
        assert_eq!(decision, Err("flush failed"));
        assert!(!entered.load(Ordering::SeqCst));
    }
}
