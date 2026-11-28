//! Cooperative tool-call timeout enforcer.
//!
//! The wrapper arms the tool-declared deadline and maps its own expiry to
//! `TOOL_TIMEOUT` without racing or abandoning the tool future.

use std::{
    panic::{AssertUnwindSafe, resume_unwind},
    sync::{Arc, Mutex},
};

use dsh_cordis::{BoxFuture, Context, Next, Plugin, Waterfall, WaterfallListener};
use dsh_llm_llm::units::u085a::ContentBlock;
use dsh_prelude::{anyhow, async_trait, futures::FutureExt};

use super::{
    CancellationSignal, ToolErrorInfo, ToolExecutionResult, ToolFailure, deadline,
    render_timeout_ms, timeout_of,
};

/// The code owned by this plugin, used both as the internal deadline
/// classification code and as the structured error `code` on the replacement
/// tool result.
pub const TOOL_TIMEOUT: &str = "TOOL_TIMEOUT";

/// Cordis plugin name used by loader diagnostics.
pub const PLUGIN_NAME: &str = "timeout-policy";

/// The tool registry service this plugin wraps (`tools/execute`) and reads.
pub const INJECT: [&str; 1] = ["tools"];

/// The structured result substituted when this plugin's deadline wins.
pub fn tool_timeout_result(timeout_ms: f64) -> ToolExecutionResult {
    let message = format!(
        "tool call timed out after {}ms",
        render_timeout_ms(timeout_ms)
    );
    ToolExecutionResult::failure(
        vec![ContentBlock::Text {
            text: format!("Error: {message}"),
        }],
        ToolFailure {
            info: Some(ToolErrorInfo {
                name: "ToolTimeoutError".to_owned(),
                code: TOOL_TIMEOUT.to_owned(),
                reason: None,
            }),
            message,
        },
    )
}

/// Minimal dispatch state this policy reads and temporarily rewrites.
///
/// Cross-lane facade: the canonical Rust tool execution object belongs to
/// `dsh-core-tools`, which is not implemented yet. `A` is the future Agent
/// identity type; keeping it generic avoids inventing an ownership or wire
/// representation for agents here. The signal is interior-mutable because the
/// TypeScript `tools/execute` contract deliberately replaces `exec.signal` for
/// the delegated lifetime and restores it before post-execute listeners run.
pub struct ToolDispatchExecution<A> {
    name: String,
    agent: Option<A>,
    signal: Mutex<CancellationSignal>,
}

impl<A> ToolDispatchExecution<A> {
    pub fn new(name: impl Into<String>, agent: Option<A>, signal: CancellationSignal) -> Self {
        Self {
            name: name.into(),
            agent,
            signal: Mutex::new(signal),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn agent(&self) -> Option<&A> {
        self.agent.as_ref()
    }

    pub fn signal(&self) -> CancellationSignal {
        self.signal.lock().expect("tool signal lock").clone()
    }

    /// Replace the visible signal and return the previous one. Callers that use
    /// this around-dispatch hook must restore the returned signal; the policy
    /// does so even when the delegated future panics.
    pub fn replace_signal(&self, replacement: CancellationSignal) -> CancellationSignal {
        std::mem::replace(
            &mut *self.signal.lock().expect("tool signal lock"),
            replacement,
        )
    }
}

/// Registry lookup required by the wrapper. Implementations must apply the
/// same visibility semantics as `ctx.tools.get(exec.name, exec.agent)`.
pub trait ToolTimeoutLookup<A> {
    fn timeout_ms(&self, exec: &ToolDispatchExecution<A>) -> Option<f64>;
}

/// Enforce the declared cooperative timeout around one delegated dispatch.
///
/// A tool without a budget delegates unchanged. For a budgeted tool the caller
/// signal is fused with the timer, swapped onto `exec` for dispatch, restored
/// before this function returns (including on panic), and the delegated result
/// is replaced only when this wrapper's own `TOOL_TIMEOUT` timer won the fused
/// abort race. The delegated future is never abandoned: replacement happens
/// only after it settles.
pub async fn enforce_timeout<A, R, Fut>(
    tools: &R,
    exec: &ToolDispatchExecution<A>,
    next: impl FnOnce() -> Fut,
) -> ToolExecutionOutcome
where
    R: ToolTimeoutLookup<A> + ?Sized,
    Fut: std::future::Future<Output = ToolExecutionOutcome>,
{
    let Some(timeout_ms) = tools.timeout_ms(exec) else {
        return next().await;
    };

    let deadline =
        deadline(Some(&exec.signal()), timeout_ms, TOOL_TIMEOUT).map_err(anyhow::Error::from)?;
    let upstream = exec.replace_signal(deadline.signal().clone());
    let outcome = AssertUnwindSafe(next()).catch_unwind().await;
    exec.replace_signal(upstream);
    let result = match outcome {
        Ok(outcome) => outcome?,
        Err(payload) => resume_unwind(payload),
    };
    let timed_out = timeout_of(deadline.signal(), TOOL_TIMEOUT).is_some();
    drop(deadline);
    if timed_out {
        Ok(tool_timeout_result(timeout_ms))
    } else {
        Ok(result)
    }
}

/// `tools/execute` outcome through the waterfall. `Err` is the Rust analogue
/// of a rejected promise; ordinary tool failures remain `Ok` values whose
/// result has `isError: true`.
pub type ToolExecutionOutcome = anyhow::Result<ToolExecutionResult>;

/// Tool-runtime surface needed to install this plugin over `tools/execute`.
///
/// Cross-lane facade: the production implementation should be provided by the
/// Rust tool runtime. The waterfall input type is intentionally the same
/// narrow facade type used by [`enforce_timeout`].
pub trait ToolTimeoutRuntime<A>: ToolTimeoutLookup<A> + Send + Sync {
    fn execute_waterfall(&self) -> &Waterfall<ToolDispatchExecution<A>, ToolExecutionOutcome>;
}

struct TimeoutExecuteListener<A> {
    tools: Arc<dyn ToolTimeoutRuntime<A>>,
}

impl<A> WaterfallListener<ToolDispatchExecution<A>, ToolExecutionOutcome>
    for TimeoutExecuteListener<A>
where
    A: Send + Sync + 'static,
{
    fn call<'a>(
        &'a self,
        exec: &'a ToolDispatchExecution<A>,
        next: Next<'a, ToolExecutionOutcome>,
    ) -> BoxFuture<'a, ToolExecutionOutcome> {
        Box::pin(
            async move { enforce_timeout(self.tools.as_ref(), exec, move || next.run()).await },
        )
    }
}

/// Zero-configuration Cordis plugin equivalent of the TypeScript `apply`.
pub struct TimeoutPolicyPlugin<A> {
    tools: Arc<dyn ToolTimeoutRuntime<A>>,
}

impl<A> TimeoutPolicyPlugin<A> {
    pub fn new(tools: Arc<dyn ToolTimeoutRuntime<A>>) -> Self {
        Self { tools }
    }
}

#[async_trait]
impl<A> Plugin for TimeoutPolicyPlugin<A>
where
    A: Send + Sync + 'static,
{
    fn name(&self) -> &'static str {
        PLUGIN_NAME
    }

    async fn apply(&self, ctx: &Context) -> anyhow::Result<()> {
        self.tools.execute_waterfall().on(
            ctx,
            false,
            TimeoutExecuteListener {
                tools: self.tools.clone(),
            },
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u042a::TimeoutReason;
    use serde_json::json;
    use std::collections::HashMap;

    #[derive(Default)]
    struct StaticLookup(HashMap<&'static str, f64>);

    impl ToolTimeoutLookup<()> for StaticLookup {
        fn timeout_ms(&self, exec: &ToolDispatchExecution<()>) -> Option<f64> {
            self.0.get(exec.name()).copied()
        }
    }

    fn success() -> ToolExecutionResult {
        ToolExecutionResult::success(
            vec![ContentBlock::Text {
                text: "ok".to_owned(),
            }],
            json!([{ "type": "text", "text": "ok" }]),
        )
    }

    fn timeout_error() -> ToolExecutionResult {
        tool_timeout_result(100.0)
    }

    #[test]
    fn timeout_result_has_exact_model_and_error_shape() {
        assert_eq!(
            serde_json::to_value(timeout_error()).unwrap(),
            json!({
                "isError": true,
                "error": {
                    "message": "tool call timed out after 100ms",
                    "info": { "name": "ToolTimeoutError", "code": "TOOL_TIMEOUT" }
                },
                "content": [{ "type": "text", "text": "Error: tool call timed out after 100ms" }]
            })
        );
    }

    #[tokio::test]
    async fn unbudgeted_tool_delegates_without_touching_signal() {
        let tools = StaticLookup::default();
        let upstream = CancellationSignal::new();
        let exec = ToolDispatchExecution::new("probe", None, upstream.clone());
        let seen = std::sync::Mutex::new(None);

        let result = enforce_timeout(&tools, &exec, || async {
            *seen.lock().unwrap() = Some(exec.signal());
            Ok(success())
        })
        .await
        .unwrap();

        assert!(!result.is_error());
        assert!(seen.lock().unwrap().as_ref().unwrap().same(&upstream));
        assert!(exec.signal().same(&upstream));
    }

    #[tokio::test]
    async fn budgeted_fast_tool_keeps_result_and_restores_signal() {
        let tools = StaticLookup(HashMap::from([("fast", 10_000.0)]));
        let upstream = CancellationSignal::new();
        let exec = ToolDispatchExecution::new("fast", None, upstream.clone());
        let seen = std::sync::Mutex::new(None);

        let result = enforce_timeout(&tools, &exec, || async {
            *seen.lock().unwrap() = Some(exec.signal());
            Ok(success())
        })
        .await
        .unwrap();

        assert!(!result.is_error());
        let seen = seen.lock().unwrap().clone().unwrap();
        assert!(!seen.same(&upstream));
        assert!(exec.signal().same(&upstream));
    }

    #[tokio::test]
    async fn cooperative_settlement_after_deadline_is_replaced_with_tool_timeout() {
        let tools = StaticLookup(HashMap::from([("slow", 25.0)]));
        let exec = ToolDispatchExecution::new("slow", None, CancellationSignal::new());

        let result = enforce_timeout(&tools, &exec, || async {
            exec.signal().aborted().await;
            Ok(success())
        })
        .await
        .unwrap();

        assert_eq!(
            serde_json::to_value(result).unwrap(),
            serde_json::to_value(tool_timeout_result(25.0)).unwrap()
        );
    }

    #[tokio::test]
    async fn upstream_abort_first_is_not_reclassified_as_timeout() {
        let tools = StaticLookup(HashMap::from([("slow", 100.0)]));
        let upstream = CancellationSignal::new();
        let exec = ToolDispatchExecution::new("slow", None, upstream.clone());
        let expected = ToolExecutionResult::failure(
            vec![ContentBlock::Text {
                text: "Error: tool call aborted".to_owned(),
            }],
            ToolFailure {
                message: "tool call aborted".to_owned(),
                info: Some(ToolErrorInfo {
                    name: "AbortError".to_owned(),
                    code: "ABORTED".to_owned(),
                    reason: None,
                }),
            },
        );
        let aborting = {
            let upstream = upstream.clone();
            async move {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                upstream.abort_upstream(Some("user cancelled".to_owned()));
            }
        };
        let enforcing = enforce_timeout(&tools, &exec, || async {
            exec.signal().aborted().await;
            Ok(expected.clone())
        });

        let (result, ()) = tokio::join!(enforcing, aborting);
        let result = result.unwrap();
        assert_ne!(
            serde_json::to_value(&result).unwrap(),
            serde_json::to_value(tool_timeout_result(100.0)).unwrap()
        );
        assert_eq!(
            serde_json::to_value(result).unwrap()["error"]["info"]["code"],
            json!("ABORTED")
        );
    }

    #[tokio::test]
    async fn foreign_timeout_code_is_not_reclassified_as_this_policy_timeout() {
        let tools = StaticLookup(HashMap::from([("slow", 10_000.0)]));
        let upstream = CancellationSignal::new();
        let foreign = upstream.clone();
        let exec = ToolDispatchExecution::new("slow", None, upstream);

        let result = enforce_timeout(&tools, &exec, || async {
            foreign.abort_timeout(TimeoutReason::new("OUTER_TIMEOUT", 10.0));
            exec.signal().aborted().await;
            Ok(success())
        })
        .await
        .unwrap();

        assert!(!result.is_error());
    }

    #[tokio::test]
    async fn unschedulable_budget_rejects_before_delegation() {
        let tools = StaticLookup(HashMap::from([("bad", f64::NAN)]));
        let upstream = CancellationSignal::new();
        let exec = ToolDispatchExecution::new("bad", None, upstream.clone());
        let called = std::sync::Mutex::new(false);

        let error = enforce_timeout(&tools, &exec, || async {
            *called.lock().unwrap() = true;
            Ok(success())
        })
        .await
        .unwrap_err();

        assert_eq!(
            error.to_string(),
            "deadline timeoutMs must be a positive finite number no greater than 2147483647"
        );
        assert!(!*called.lock().unwrap());
        assert!(exec.signal().same(&upstream));
    }

    #[tokio::test]
    async fn timeout_first_survives_a_later_caller_abort() {
        let tools = StaticLookup(HashMap::from([("slow", 20.0)]));
        let upstream = CancellationSignal::new();
        let abort_later = upstream.clone();
        let exec = ToolDispatchExecution::new("slow", None, upstream);

        let result = enforce_timeout(&tools, &exec, || async {
            exec.signal().aborted().await;
            abort_later.abort();
            Ok(success())
        })
        .await
        .unwrap();

        assert_eq!(
            serde_json::to_value(result).unwrap(),
            serde_json::to_value(tool_timeout_result(20.0)).unwrap()
        );
    }

    struct FakeRuntime {
        waterfall: Waterfall<ToolDispatchExecution<()>, ToolExecutionOutcome>,
        timeouts: HashMap<&'static str, f64>,
    }

    impl ToolTimeoutLookup<()> for FakeRuntime {
        fn timeout_ms(&self, exec: &ToolDispatchExecution<()>) -> Option<f64> {
            self.timeouts.get(exec.name()).copied()
        }
    }

    impl ToolTimeoutRuntime<()> for FakeRuntime {
        fn execute_waterfall(&self) -> &Waterfall<ToolDispatchExecution<()>, ToolExecutionOutcome> {
            &self.waterfall
        }
    }

    #[tokio::test]
    async fn cordis_plugin_wraps_dispatch_and_shutdown_removes_listener() {
        let runtime_service = Arc::new(FakeRuntime {
            waterfall: Waterfall::new(),
            timeouts: HashMap::from([("probe", 10_000.0)]),
        });
        let plugin = TimeoutPolicyPlugin::new(runtime_service.clone());
        let mut runtime = dsh_cordis::Runtime::new();
        runtime.mount(&plugin).await.unwrap();

        let upstream = CancellationSignal::new();
        let exec = ToolDispatchExecution::new("probe", None, upstream.clone());
        let seen = std::sync::Mutex::new(None);
        let result = runtime_service
            .waterfall
            .dispatch(&exec, || {
                Box::pin(async {
                    *seen.lock().unwrap() = Some(exec.signal());
                    Ok(success())
                })
            })
            .await
            .unwrap();
        assert!(!result.is_error());
        assert!(!seen.lock().unwrap().as_ref().unwrap().same(&upstream));

        runtime.shutdown().await;
        runtime_service
            .waterfall
            .dispatch(&exec, || {
                Box::pin(async {
                    *seen.lock().unwrap() = Some(exec.signal());
                    Ok(success())
                })
            })
            .await
            .unwrap();
        assert!(seen.lock().unwrap().as_ref().unwrap().same(&upstream));
    }
}
