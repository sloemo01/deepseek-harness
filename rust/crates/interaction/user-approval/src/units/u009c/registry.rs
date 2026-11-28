//! Native scoped answerer waterfall.
//!
//! Cordis' dynamic event bus is not yet fully implemented by the neighboring
//! Rust lanes, so this registry owns the exact semantics the oracle relies on:
//! one ordered listener chain, scope filtering by exact agent identity,
//! one-shot `next` delegation, effect-style disposal, a fail-closed fallback,
//! and containment of synchronous or asynchronous answerer failures.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex};

use dsh_prelude::anyhow;
use dsh_prelude::futures::future::BoxFuture;
use dsh_prelude::futures::{Future, FutureExt};

use super::facades::{ApprovalAgent, ApprovalAgentKey};
use super::request::ApprovalRequest;
use super::types::ApprovalOutcome;

/// One raw answerer reply. `Invalid` represents a rogue non-vocabulary return
/// crossing a dynamic boundary; the service normalizes it to `unavailable`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnswererResponse {
    Outcome(ApprovalOutcome),
    Invalid,
}

impl From<ApprovalOutcome> for AnswererResponse {
    fn from(outcome: ApprovalOutcome) -> Self {
        Self::Outcome(outcome)
    }
}

/// Result type crossing the answerer callback boundary.
pub type AnswererResult = Result<AnswererResponse, anyhow::Error>;

/// Continuation invoking the remainder of the answerer chain.
pub type ApprovalAnswererNext = Arc<dyn Fn() -> BoxFuture<'static, AnswererResult> + Send + Sync>;

/// One answerer listener. Returning without running `next` claims the single
/// decision slot; running `next` delegates down the ordered chain.
pub type ApprovalAnswerer = Arc<
    dyn Fn(ApprovalRequest, ApprovalAnswererNext) -> BoxFuture<'static, AnswererResult>
        + Send
        + Sync,
>;

/// Build an answerer closure without handwriting the boxed future.
pub fn answerer_fn<F, Fut>(listener: F) -> ApprovalAnswerer
where
    F: Fn(ApprovalRequest, ApprovalAnswererNext) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = AnswererResult> + Send + 'static,
{
    Arc::new(move |request, next| Box::pin(listener(request, next)))
}

/// Convenience constructor for a deterministic answerer.
pub fn immediate_answerer(outcome: ApprovalOutcome) -> ApprovalAnswerer {
    answerer_fn(move |_, _| async move { Ok(AnswererResponse::Outcome(outcome)) })
}

/// Convenience constructor representing a rogue dynamic answerer result.
pub fn invalid_answerer() -> ApprovalAnswerer {
    answerer_fn(|_, _| async { Ok(AnswererResponse::Invalid) })
}

#[derive(Clone)]
struct AnswererEntry {
    id: usize,
    // Retaining the scoped handle keeps its object identity alive for the
    // registration lifetime and prevents address reuse from ever aliasing a
    // later agent onto this exact-identity slot.
    scope: Option<Arc<dyn ApprovalAgent>>,
    listener: ApprovalAnswerer,
}

/// Instance-owned native answerer waterfall. Dispatch snapshots registrations,
/// so a listener disposed while a question is pending finishes that question;
/// disposal prevents participation in later dispatches.
#[derive(Default)]
pub struct ApprovalAnswererRegistry {
    entries: Mutex<Vec<AnswererEntry>>,
}

impl ApprovalAnswererRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a global listener (`scope == None`) or an exact-agent scoped
    /// listener. `prepend` unshifts ahead of existing listeners, mirroring
    /// Cordis. The returned disposer removes exactly this registration.
    pub fn register(
        self: &Arc<Self>,
        scope: Option<&Arc<dyn ApprovalAgent>>,
        prepend: bool,
        listener: ApprovalAnswerer,
    ) -> impl Fn() + Send + Sync + 'static {
        let scope = scope.map(Arc::clone);
        let id = {
            let mut entries = self.entries.lock().expect("approval answerers poisoned");
            let id = entries.iter().map(|entry| entry.id).max().unwrap_or(0) + 1;
            let entry = AnswererEntry {
                id,
                scope,
                listener,
            };
            if prepend {
                entries.insert(0, entry);
            } else {
                entries.push(entry);
            }
            id
        };
        let registry = Arc::clone(self);
        move || {
            registry
                .entries
                .lock()
                .expect("approval answerers poisoned")
                .retain(|entry| entry.id != id);
        }
    }

    /// Dispatch the matching global and exact-agent scoped listeners. The
    /// fallback is the fail-closed `unavailable` outcome of the oracle.
    pub fn dispatch(&self, request: ApprovalRequest) -> BoxFuture<'static, AnswererResult> {
        let key = ApprovalAgentKey::of(request.agent());
        let listeners: Vec<ApprovalAnswerer> = self
            .entries
            .lock()
            .expect("approval answerers poisoned")
            .iter()
            .filter(|entry| {
                entry
                    .scope
                    .as_ref()
                    .is_none_or(|scope| ApprovalAgentKey::of(scope) == key)
            })
            .map(|entry| entry.listener.clone())
            .collect();
        dispatch_listeners(listeners, 0, request)
    }
}

fn dispatch_listeners(
    listeners: Vec<ApprovalAnswerer>,
    index: usize,
    request: ApprovalRequest,
) -> BoxFuture<'static, AnswererResult> {
    async move {
        let Some(listener) = listeners.get(index).cloned() else {
            return Ok(AnswererResponse::Outcome(ApprovalOutcome::Unavailable));
        };
        let next_listeners = listeners.clone();
        let next_request = request.clone();
        let called = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let next: ApprovalAnswererNext = Arc::new(move || {
            if called.swap(true, std::sync::atomic::Ordering::SeqCst) {
                return Box::pin(async { Err(anyhow::anyhow!("next() called multiple times")) })
                    as BoxFuture<'static, AnswererResult>;
            }
            dispatch_listeners(next_listeners.clone(), index + 1, next_request.clone())
        });
        invoke_contained(listener, request, next).await
    }
    .boxed()
}

/// Invoke one dynamic callback while preserving the oracle's containment
/// guarantee for both synchronous throws and asynchronous rejections. Rust
/// panics are translated into the same callback failure class; the service
/// then fails the question closed rather than the caller open.
async fn invoke_contained(
    listener: ApprovalAnswerer,
    request: ApprovalRequest,
    next: ApprovalAnswererNext,
) -> AnswererResult {
    let invoked = catch_unwind(AssertUnwindSafe(|| listener(request, next)));
    let future = match invoked {
        Ok(future) => future,
        Err(_) => {
            return Err(anyhow::anyhow!(
                "approval answerer panicked before returning"
            ));
        }
    };
    match AssertUnwindSafe(future).catch_unwind().await {
        Ok(result) => result,
        Err(_) => Err(anyhow::anyhow!("approval answerer panicked while pending")),
    }
}

/// Normalize one contained chain result to the closed outcome vocabulary.
pub fn normalize_answerer_result(result: AnswererResult) -> ApprovalOutcome {
    match result {
        Ok(AnswererResponse::Outcome(outcome)) => outcome,
        Ok(AnswererResponse::Invalid) | Err(_) => ApprovalOutcome::Unavailable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u009c::facades::{ApprovalSession, MemoryApprovalSession};
    use crate::units::u009c::types::UserApprovalMessage;
    use std::sync::Mutex as StdMutex;

    struct TestAgent {
        session: Arc<MemoryApprovalSession>,
    }

    impl ApprovalAgent for TestAgent {
        fn session(&self) -> Arc<dyn ApprovalSession> {
            self.session.clone()
        }

        fn inject_policy_notice(&self, _message: UserApprovalMessage) -> Result<(), anyhow::Error> {
            Ok(())
        }
    }

    fn request(agent: &Arc<dyn ApprovalAgent>) -> ApprovalRequest {
        ApprovalRequest::new(agent.clone(), "echo")
    }

    #[tokio::test]
    async fn first_answerer_claims_and_delegation_reaches_fallback() {
        let registry = Arc::new(ApprovalAnswererRegistry::new());
        let session = Arc::new(MemoryApprovalSession::new());
        let agent: Arc<dyn ApprovalAgent> = Arc::new(TestAgent { session });
        let ran_second = Arc::new(StdMutex::new(false));
        let _keep_first = registry.register(
            None,
            false,
            immediate_answerer(ApprovalOutcome::AllowedOnce),
        );
        let ran = ran_second.clone();
        let _keep_second = registry.register(
            None,
            false,
            answerer_fn(move |_, _| {
                let ran = ran.clone();
                async move {
                    *ran.lock().unwrap() = true;
                    Ok(AnswererResponse::Outcome(ApprovalOutcome::Rejected))
                }
            }),
        );
        let result = registry.dispatch(request(&agent)).await.unwrap();
        assert_eq!(
            result,
            AnswererResponse::Outcome(ApprovalOutcome::AllowedOnce)
        );
        assert_eq!(*ran_second.lock().unwrap(), false);

        let delegating = Arc::new(ApprovalAnswererRegistry::new());
        let _keep_delegating = delegating.register(
            None,
            false,
            answerer_fn(|_, next| async move { next().await }),
        );
        let result = delegating.dispatch(request(&agent)).await.unwrap();
        assert_eq!(
            result,
            AnswererResponse::Outcome(ApprovalOutcome::Unavailable)
        );
    }

    #[tokio::test]
    async fn next_is_one_shot_like_the_cordis_waterfall_continuation() {
        let registry = Arc::new(ApprovalAnswererRegistry::new());
        let session = Arc::new(MemoryApprovalSession::new());
        let agent: Arc<dyn ApprovalAgent> = Arc::new(TestAgent { session });
        let _keep = registry.register(
            None,
            false,
            answerer_fn(|_, next| async move {
                let first = next().await;
                assert!(matches!(
                    first,
                    Ok(AnswererResponse::Outcome(ApprovalOutcome::Unavailable))
                ));
                next().await
            }),
        );

        let error = registry.dispatch(request(&agent)).await.unwrap_err();
        assert_eq!(error.to_string(), "next() called multiple times");
    }
}
