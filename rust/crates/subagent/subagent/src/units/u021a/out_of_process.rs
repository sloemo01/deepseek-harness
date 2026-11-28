//! Provider-side vocabulary for out-of-process subagent backends.

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use dsh_core::session_header::is_absolute_session_path;
use dsh_llm_llm::units::u085a::types::ContentBlock;
use dsh_prelude::futures::FutureExt;

use crate::units::u021a::cancellation::AbortSignal;
use crate::units::u021a::error::{SubagentError, SubagentErrorCode};
use crate::units::u021a::types::{
    BoxedSubagentResultFuture, BoxedUnitFuture, SubagentCapabilities, SubagentResult, SubagentRun,
    SubagentStopReason,
};

/// Maximum UTF-8 size of `SubagentResult.diagnostic`.
pub const MAX_SUBAGENT_DIAGNOSTIC_BYTES: usize = 4_096;
const DIAGNOSTIC_TRUNCATION_SUFFIX: &str = "\n[diagnostic truncated]";

/// Limit provider-authored failure detail without splitting a UTF-8 sequence.
pub fn limit_subagent_diagnostic(diagnostic: &str) -> String {
    if diagnostic.len() <= MAX_SUBAGENT_DIAGNOSTIC_BYTES {
        return diagnostic.to_owned();
    }
    let suffix_bytes = DIAGNOSTIC_TRUNCATION_SUFFIX.len();
    let mut prefix_bytes = MAX_SUBAGENT_DIAGNOSTIC_BYTES - suffix_bytes;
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
pub fn normalize_subagent_diagnostic(mut result: SubagentResult) -> SubagentResult {
    if let Some(diagnostic) = result.diagnostic.take() {
        result.diagnostic = Some(limit_subagent_diagnostic(&diagnostic));
    }
    result
}

/// The capability advertisement of an out-of-process backend: NONE.
pub const NO_START_CAPABILITIES: SubagentCapabilities = SubagentCapabilities::NONE;

/// Assert a configured timing bound is a positive finite number.
pub fn assert_positive_finite(prefix: &str, name: &str, value: f64) -> Result<(), String> {
    if !value.is_finite() || value <= 0.0 {
        Err(format!("{prefix}: {name} must be a positive finite number"))
    } else {
        Ok(())
    }
}

/// Whether `path` names an existing directory the harness can enter.
fn is_enterable_directory(path: &str) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if !metadata.is_dir() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // POSIX access(X_OK) is credential-aware. Rust's standard library exposes
        // no direct access(2) binding; requiring at least one execute bit is the
        // closest dependency-free approximation and preserves refusal of mode-600 dirs.
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Assert `cwd` can actually host the child: absolute and an existing enterable directory.
pub fn assert_usable_cwd(prefix: &str, label: &str, cwd: &str) -> Result<String, SubagentError> {
    if !is_absolute_session_path(cwd) && !Path::new(cwd).is_absolute() {
        return Err(SubagentError::new(
            format!("{prefix}: {label} must be an absolute path: {cwd}"),
            SubagentErrorCode::InvalidCwd,
        ));
    }
    if !is_enterable_directory(cwd) {
        return Err(SubagentError::new(
            format!("{prefix}: {label} is not an accessible directory: {cwd}"),
            SubagentErrorCode::InvalidCwd,
        ));
    }
    Ok(cwd.to_owned())
}

/// Inputs to `settle_run_result`.
pub struct RunResultSettlement<Fut, CollectOutput, CollectDiagnostic, Cancelled, OnError>
where
    Fut: Future<Output = Result<SubagentResult, SubagentError>>,
    CollectOutput: Fn() -> Vec<ContentBlock>,
    CollectDiagnostic: Fn() -> Option<String>,
    Cancelled: Fn() -> bool,
    OnError: Fn(&SubagentError, SubagentStopReason),
{
    pub attempt: Fut,
    pub collect_output: CollectOutput,
    pub collect_diagnostic: Option<CollectDiagnostic>,
    pub cancelled: Cancelled,
    pub on_error: Option<OnError>,
    pub signal: AbortSignal,
}

/// Settle an out-of-process run result under the seam contract: the result never
/// rejects after publication; post-publication transport failure flattens to `error`.
pub async fn settle_run_result<Fut, CollectOutput, CollectDiagnostic, Cancelled, OnError>(
    parts: RunResultSettlement<Fut, CollectOutput, CollectDiagnostic, Cancelled, OnError>,
) -> SubagentResult
where
    Fut: Future<Output = Result<SubagentResult, SubagentError>>,
    CollectOutput: Fn() -> Vec<ContentBlock>,
    CollectDiagnostic: Fn() -> Option<String>,
    Cancelled: Fn() -> bool,
    OnError: Fn(&SubagentError, SubagentStopReason),
{
    match parts.attempt.await {
        Ok(result) => {
            if (parts.cancelled)() {
                SubagentResult {
                    output: (parts.collect_output)(),
                    structured: None,
                    diagnostic: None,
                    stop_reason: SubagentStopReason::Aborted,
                }
            } else {
                normalize_subagent_diagnostic(result)
            }
        }
        Err(error) => {
            if (parts.cancelled)() || parts.signal.aborted() {
                return SubagentResult {
                    output: (parts.collect_output)(),
                    structured: None,
                    diagnostic: None,
                    stop_reason: SubagentStopReason::Aborted,
                };
            }
            if let Some(on_error) = &parts.on_error {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    on_error(&error, SubagentStopReason::Error)
                }))
                .ok();
            }
            let diagnostic = parts
                .collect_diagnostic
                .as_ref()
                .and_then(|collect| collect())
                .map(|value| limit_subagent_diagnostic(&value));
            SubagentResult {
                output: (parts.collect_output)(),
                structured: None,
                diagnostic,
                stop_reason: SubagentStopReason::Error,
            }
        }
    }
}

type SharedResult = dsh_prelude::futures::future::Shared<
    Pin<Box<dyn Future<Output = Result<SubagentResult, SubagentError>> + Send>>,
>;
type SharedTeardown = dsh_prelude::futures::future::Shared<
    Pin<Box<dyn Future<Output = Result<(), SubagentError>> + Send>>,
>;

struct RunHandleState {
    disposal: Mutex<Option<SharedTeardown>>,
    request_cancel: Box<dyn Fn() + Send + Sync>,
}

/// Published seam run handle for an out-of-process child. `dispose()` is idempotent.
pub struct SubprocessRunHandle {
    id: dsh_core::ids::SessionId,
    result: SharedResult,
    state: RunHandleState,
}

impl SubagentRun for SubprocessRunHandle {
    fn id(&self) -> dsh_core::ids::SessionId {
        self.id.clone()
    }

    fn result(&self) -> BoxedSubagentResultFuture {
        let shared = self.result.clone();
        Box::pin(async move { shared.await })
    }

    fn dispose(&self) -> BoxedUnitFuture {
        (self.state.request_cancel)();
        let disposal = {
            let guard = self.state.disposal.lock().expect("run disposal poisoned");
            guard.clone()
        };
        Box::pin(async move {
            match disposal {
                Some(disposal) => disposal.await,
                None => Ok(()),
            }
        })
    }
}

/// Construct a run handle from a never-rejecting result future, cancellation action,
/// and backend-owned teardown ladder.
pub fn subprocess_run_handle<ResultFut, TeardownFut, RequestCancel>(
    id: dsh_core::ids::SessionId,
    result: ResultFut,
    request_cancel: RequestCancel,
    teardown: TeardownFut,
) -> Arc<SubprocessRunHandle>
where
    ResultFut: Future<Output = Result<SubagentResult, SubagentError>> + Send + 'static,
    TeardownFut: Future<Output = Result<(), SubagentError>> + Send + 'static,
    RequestCancel: Fn() + Send + Sync + 'static,
{
    let result: Pin<Box<dyn Future<Output = Result<SubagentResult, SubagentError>> + Send>> =
        Box::pin(result);
    let teardown: Pin<Box<dyn Future<Output = Result<(), SubagentError>> + Send>> =
        Box::pin(teardown);
    Arc::new(SubprocessRunHandle {
        id,
        result: result.shared(),
        state: RunHandleState {
            disposal: Mutex::new(Some(teardown.shared())),
            request_cancel: Box::new(request_cancel),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_limit_preserves_utf8_boundary() {
        let diagnostic = "é".repeat(3000);
        let limited = limit_subagent_diagnostic(&diagnostic);
        assert!(limited.len() <= MAX_SUBAGENT_DIAGNOSTIC_BYTES);
        assert!(limited.ends_with(DIAGNOSTIC_TRUNCATION_SUFFIX));
    }
}
