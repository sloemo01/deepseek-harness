//! Provider-side vocabulary for out-of-process subagent backends.

use std::future::Future;
use std::path::Path;
use std::sync::Arc;

use dsh_prelude::async_trait;
use dsh_prelude::futures::future::{BoxFuture, FutureExt, Shared};
use dsh_prelude::tokio;

use crate::units::u021d::types::{
    AbortRegistration, CancellationToken, ContentBlock, SessionId, SubagentCapabilities,
    SubagentError, SubagentErrorCode, SubagentResult, SubagentRun, SubagentRunResult,
    SubagentStopReason,
};

/// Maximum UTF-8 size of `SubagentResult.diagnostic`.
pub const MAX_SUBAGENT_DIAGNOSTIC_BYTES: usize = 4_096;
pub const DIAGNOSTIC_TRUNCATION_SUFFIX: &str = "\n[diagnostic truncated]";

/// Limit provider-authored failure detail without splitting a UTF-8 sequence.
pub fn limit_subagent_diagnostic(diagnostic: &str) -> String {
    if diagnostic.len() <= MAX_SUBAGENT_DIAGNOSTIC_BYTES {
        return diagnostic.to_owned();
    }
    let mut prefix_bytes = MAX_SUBAGENT_DIAGNOSTIC_BYTES - DIAGNOSTIC_TRUNCATION_SUFFIX.len();
    while !diagnostic.is_char_boundary(prefix_bytes) {
        prefix_bytes -= 1;
    }
    format!(
        "{}{}",
        &diagnostic[..prefix_bytes],
        DIAGNOSTIC_TRUNCATION_SUFFIX
    )
}

/// Enforce the byte limit on a provider-returned diagnostic.
pub fn normalize_subagent_diagnostic(mut result: SubagentRunResult) -> SubagentRunResult {
    if let Some(diagnostic) = result.diagnostic.take() {
        result.diagnostic = Some(limit_subagent_diagnostic(&diagnostic));
    }
    result
}

/// The capability advertisement of an out-of-process backend: NONE.
pub const NO_START_CAPABILITIES: SubagentCapabilities = SubagentCapabilities {
    agent_options: false,
    agent_preset: false,
    output_schema: false,
    depth_limit: false,
};

/// Assert a configured timing bound is a positive finite number.
pub fn assert_positive_finite(prefix: &str, name: &str, value: f64) -> Result<(), String> {
    if !value.is_finite() || value <= 0.0 {
        Err(format!("{prefix}: {name} must be a positive finite number"))
    } else {
        Ok(())
    }
}

/// Whether `path` names an existing directory the harness can enter.
///
/// Unix uses the execute bits as the portable stdlib approximation of `access(X_OK)`;
/// the process-credentials-aware check is supplied by the subprocess integration layer.
fn is_enterable_directory(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if !metadata.is_dir() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Assert `cwd` is absolute and an existing enterable directory.
pub fn assert_usable_cwd(prefix: &str, label: &str, cwd: &str) -> SubagentResult<String> {
    if !Path::new(cwd).is_absolute() {
        return Err(SubagentError::new(
            format!("{prefix}: {label} must be an absolute path: {cwd}"),
            SubagentErrorCode::InvalidCwd,
        ));
    }
    if !is_enterable_directory(Path::new(cwd)) {
        return Err(SubagentError::new(
            format!("{prefix}: {label} is not an accessible directory: {cwd}"),
            SubagentErrorCode::InvalidCwd,
        ));
    }
    Ok(cwd.to_owned())
}

type OutputSnapshot = dyn Fn() -> Vec<ContentBlock> + Send + Sync;
type DiagnosticSnapshot = dyn Fn() -> Option<String> + Send + Sync;
type CancelledSnapshot = dyn Fn() -> bool + Send + Sync;
type ErrorSink = dyn Fn(SubagentError, SubagentStopReason) + Send + Sync;

/// Inputs to [`settle_run_result`]. The cancellation registration is removed on every path.
pub struct RunResultSettlement<F>
where
    F: Future<Output = SubagentResult<SubagentRunResult>>,
{
    pub attempt: F,
    pub collect_output: Arc<OutputSnapshot>,
    pub collect_diagnostic: Option<Arc<DiagnosticSnapshot>>,
    pub cancelled: Arc<CancelledSnapshot>,
    pub on_error: Option<Arc<ErrorSink>>,
    pub registration: AbortRegistration,
}

impl<F> RunResultSettlement<F>
where
    F: Future<Output = SubagentResult<SubagentRunResult>>,
{
    pub fn new(
        attempt: F,
        collect_output: Arc<OutputSnapshot>,
        cancelled: Arc<CancelledSnapshot>,
        registration: AbortRegistration,
    ) -> Self {
        Self {
            attempt,
            collect_output,
            collect_diagnostic: None,
            cancelled,
            on_error: None,
            registration,
        }
    }
}

/// Settle an out-of-process run result under the seam contract: after publication
/// the result resolves rather than rejecting. Cancellation wins over an already
/// queued completion or failure; other failures flatten to `stopReason: error`.
pub async fn settle_run_result<F>(parts: RunResultSettlement<F>) -> SubagentRunResult
where
    F: Future<Output = SubagentResult<SubagentRunResult>>,
{
    let outcome = parts.attempt.await;
    let result = match outcome {
        Ok(result) => {
            if (parts.cancelled)() {
                SubagentRunResult {
                    output: (parts.collect_output)(),
                    structured: None,
                    diagnostic: None,
                    stop_reason: SubagentStopReason::aborted(),
                }
            } else {
                normalize_subagent_diagnostic(result)
            }
        }
        Err(error) => {
            if (parts.cancelled)() {
                SubagentRunResult {
                    output: (parts.collect_output)(),
                    structured: None,
                    diagnostic: None,
                    stop_reason: SubagentStopReason::aborted(),
                }
            } else {
                if let Some(on_error) = &parts.on_error {
                    let error = error.clone();
                    let reason = SubagentStopReason::error();
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        on_error(error, reason)
                    }));
                }
                let diagnostic = parts
                    .collect_diagnostic
                    .as_ref()
                    .and_then(|collect| collect())
                    .map(|diagnostic| limit_subagent_diagnostic(&diagnostic));
                SubagentRunResult {
                    output: (parts.collect_output)(),
                    structured: None,
                    diagnostic,
                    stop_reason: SubagentStopReason::error(),
                }
            }
        }
    };
    parts.registration.remove();
    result
}

type Teardown = dyn Fn() -> BoxFuture<'static, SubagentResult<()>> + Send + Sync;

/// Native run handle for one out-of-process child.
pub struct OutOfProcessRun {
    id: SessionId,
    result: Shared<BoxFuture<'static, SubagentResult<SubagentRunResult>>>,
    registration: AbortRegistration,
    request_cancel: Arc<dyn Fn() + Send + Sync>,
    teardown: Arc<Teardown>,
    disposal: tokio::sync::Mutex<Option<Shared<BoxFuture<'static, SubagentResult<()>>>>>,
}

impl OutOfProcessRun {
    /// Publish the seam run handle. `dispose()` is idempotent and memoized.
    pub fn new(
        id: SessionId,
        result: BoxFuture<'static, SubagentResult<SubagentRunResult>>,
        registration: AbortRegistration,
        request_cancel: Arc<dyn Fn() + Send + Sync>,
        teardown: Arc<Teardown>,
    ) -> Self {
        Self {
            id,
            result: result.shared(),
            registration,
            request_cancel,
            teardown,
            disposal: tokio::sync::Mutex::new(None),
        }
    }

    pub fn shared_result(&self) -> Shared<BoxFuture<'static, SubagentResult<SubagentRunResult>>> {
        self.result.clone()
    }
}

#[async_trait]
impl SubagentRun for OutOfProcessRun {
    fn id(&self) -> SessionId {
        self.id.clone()
    }

    async fn result(&self) -> SubagentResult<SubagentRunResult> {
        self.result.clone().await
    }

    async fn dispose(&self) -> SubagentResult<()> {
        let disposal = {
            let mut slot = self.disposal.lock().await;
            if let Some(disposal) = &*slot {
                disposal.clone()
            } else {
                self.registration.remove();
                (self.request_cancel)();
                let teardown = self.teardown.clone();
                let future: BoxFuture<'static, SubagentResult<()>> =
                    Box::pin(async move { teardown().await });
                let disposal: Shared<BoxFuture<'static, SubagentResult<()>>> = future.shared();
                *slot = Some(disposal.clone());
                disposal
            }
        };
        disposal.await
    }
}

/// Inputs to [`subprocess_run_handle`].
pub struct SubprocessRunHandleParts {
    pub id: SessionId,
    pub result: BoxFuture<'static, SubagentResult<SubagentRunResult>>,
    pub registration: AbortRegistration,
    pub request_cancel: Arc<dyn Fn() + Send + Sync>,
    pub teardown: Arc<Teardown>,
}

/// Publish the seam run handle for an out-of-process child.
pub fn subprocess_run_handle(parts: SubprocessRunHandleParts) -> OutOfProcessRun {
    OutOfProcessRun::new(
        parts.id,
        parts.result,
        parts.registration,
        parts.request_cancel,
        parts.teardown,
    )
}

/// Convenience constructor used by backend implementations when wiring cancellation.
pub fn cancellation_registration(
    signal: &CancellationToken,
    on_abort: Arc<dyn Fn() + Send + Sync>,
) -> AbortRegistration {
    signal.on_cancel(on_abort)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use serde_json::json;

    use super::*;

    #[test]
    fn diagnostic_limit_preserves_utf8_and_visible_suffix() {
        let diagnostic = format!("{}💥", "a".repeat(5000));
        let limited = limit_subagent_diagnostic(&diagnostic);
        assert!(limited.len() <= MAX_SUBAGENT_DIAGNOSTIC_BYTES);
        assert!(limited.ends_with(DIAGNOSTIC_TRUNCATION_SUFFIX));
        assert!(limited.is_char_boundary(limited.len() - DIAGNOSTIC_TRUNCATION_SUFFIX.len()));
    }

    #[test]
    fn positive_finite_validation() {
        assert!(assert_positive_finite("p", "timeout", 1.0).is_ok());
        assert_eq!(
            assert_positive_finite("p", "timeout", 0.0).unwrap_err(),
            "p: timeout must be a positive finite number"
        );
        assert!(assert_positive_finite("p", "timeout", f64::NAN).is_err());
    }

    #[tokio::test]
    async fn cancellation_wins_over_attempt_completion() {
        let token = CancellationToken::new();
        let hits = Arc::new(AtomicUsize::new(0));
        let callback_hits = hits.clone();
        let registration = token.on_cancel(Arc::new(move || {
            callback_hits.fetch_add(1, Ordering::SeqCst);
        }));
        token.cancel();
        let output = vec![json!({"type":"text","text":"partial"})];
        let collected = output.clone();
        let settlement = RunResultSettlement::new(
            async {
                Ok(SubagentRunResult {
                    output: vec![],
                    structured: None,
                    diagnostic: None,
                    stop_reason: SubagentStopReason::completed(),
                })
            },
            Arc::new(move || collected.clone()),
            Arc::new(|| true),
            registration,
        );
        let result = settle_run_result(settlement).await;
        assert_eq!(result.stop_reason.as_str(), "aborted");
        assert_eq!(result.output, output);
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn disposal_is_memoized() {
        let token = CancellationToken::new();
        let registration = token.on_cancel(Arc::new(|| {}));
        let teardowns = Arc::new(AtomicUsize::new(0));
        let teardown_count = teardowns.clone();
        let handle = subprocess_run_handle(SubprocessRunHandleParts {
            id: "child".into(),
            result: Box::pin(async {
                Ok(SubagentRunResult {
                    output: vec![],
                    structured: None,
                    diagnostic: None,
                    stop_reason: SubagentStopReason::completed(),
                })
            }),
            registration,
            request_cancel: Arc::new(|| {}),
            teardown: Arc::new(move || -> BoxFuture<'static, SubagentResult<()>> {
                let teardown_count = teardown_count.clone();
                Box::pin(async move {
                    teardown_count.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                })
            }),
        });
        handle.dispose().await.unwrap();
        handle.dispose().await.unwrap();
        assert_eq!(teardowns.load(Ordering::SeqCst), 1);
    }
}
