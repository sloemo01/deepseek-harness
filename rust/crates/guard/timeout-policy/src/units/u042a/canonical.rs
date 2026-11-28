//! Canonical execute-waterfall binding for the timeout policy.

use std::sync::Arc;
use std::time::Duration;

use dsh_core_tools::units::u022a::ToolRegistry;
use dsh_core_tools::units::u022b::{
    BoxFuture, ExecuteOutput, HarnessError, Next, ToolErrorInfo, ToolExecutionResult,
    ToolRunContext,
};

use super::policy::TOOL_TIMEOUT;
use super::render_timeout_ms;

/// The structured result substituted when this policy's deadline wins.
pub fn canonical_timeout_result(timeout_ms: f64) -> ToolExecutionResult {
    let message = format!(
        "tool call timed out after {}ms",
        render_timeout_ms(timeout_ms)
    );
    ToolExecutionResult::failure(
        message,
        Some(ToolErrorInfo {
            name: "ToolTimeoutError".into(),
            code: TOOL_TIMEOUT.into(),
            reason: None,
        }),
    )
}

/// Canonical `tools/execute` listener. It looks up the visible definition in
/// the canonical registry, swaps in a fused signal for dispatch only, restores
/// the caller signal, and reclassifies the settled result only when its own
/// timeout won the fused abort race.
pub struct TimeoutExecuteListener {
    registry: Arc<ToolRegistry>,
}

struct TimeoutDispatchGuard<'a> {
    exec: &'a ToolRunContext,
    upstream: dsh_core_tools::units::u022b::ToolSignal,
    timer: tokio::task::JoinHandle<()>,
    upstream_watch: tokio::task::JoinHandle<()>,
}

impl Drop for TimeoutDispatchGuard<'_> {
    fn drop(&mut self) {
        self.exec.replace_signal(self.upstream.clone());
        self.timer.abort();
        self.upstream_watch.abort();
    }
}

impl TimeoutExecuteListener {
    pub fn new(registry: Arc<ToolRegistry>) -> Self {
        Self { registry }
    }
}

impl dsh_core_tools::units::u022b::WaterfallListener<ToolRunContext, ExecuteOutput>
    for TimeoutExecuteListener
{
    fn call<'a>(
        &'a self,
        exec: &'a ToolRunContext,
        next: Next<'a, ExecuteOutput>,
    ) -> BoxFuture<'a, ExecuteOutput> {
        Box::pin(async move {
            let scope = exec.agent.as_deref().map(dsh_core_agent::Agent::scope_key);
            let Some(tool) = self.registry.get(&exec.name, scope) else {
                return next.run().await;
            };
            let Some(timeout_ms) = tool.timeout_ms else {
                return next.run().await;
            };
            let upstream = exec.signal();
            let fused = dsh_core_tools::units::u022b::ToolSignal::new();
            let timer_signal = fused.clone();
            let timer = tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(timeout_ms as u64)).await;
                timer_signal.abort(HarnessError::abort(
                    format!(
                        "tool call timed out after {}ms",
                        render_timeout_ms(timeout_ms)
                    ),
                    TOOL_TIMEOUT,
                ));
            });
            let upstream_signal = fused.clone();
            let upstream_watch = {
                let upstream = upstream.clone();
                tokio::spawn(async move {
                    upstream.wait().await;
                    if let Some(reason) = upstream.reason() {
                        upstream_signal.abort(reason);
                    }
                })
            };
            exec.replace_signal(fused.clone());
            let dispatch_guard = TimeoutDispatchGuard {
                exec,
                upstream,
                timer,
                upstream_watch,
            };
            let outcome = next.run().await;
            drop(dispatch_guard);
            if fused.reason().and_then(|error| error.code).as_deref() == Some(TOOL_TIMEOUT) {
                Ok(canonical_timeout_result(timeout_ms))
            } else {
                outcome
            }
        })
    }
}

/// Install the policy on a pipeline produced by the canonical registry.
pub fn apply_canonical(
    registry: Arc<ToolRegistry>,
    pipeline: &dsh_core_tools::units::u022b::ToolExecutionPipeline,
) {
    pipeline.add_execute_listener(Arc::new(TimeoutExecuteListener::new(registry)));
}
