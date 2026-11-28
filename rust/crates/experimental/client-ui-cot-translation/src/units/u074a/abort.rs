//! Cancellation primitives with JavaScript `AbortController` semantics.

use std::sync::{Arc, Mutex};

use tokio_util::sync::CancellationToken;

/// Error produced by `throwIfAborted`: the caller's exact cancellation reason.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{reason}")]
pub struct AbortError {
    pub reason: String,
}

#[derive(Debug)]
struct AbortState {
    reason: Mutex<Option<String>>,
    token: CancellationToken,
}

/// One cancellation owner. Cloning it shares the same signal, matching the
/// single signal exposed by a JavaScript AbortController.
#[derive(Clone, Debug)]
pub struct AbortController {
    inner: Arc<AbortState>,
}

/// Clonable cancellation token passed across request boundaries.
#[derive(Clone, Debug)]
pub struct AbortSignal {
    inner: Arc<AbortState>,
}

impl Default for AbortController {
    fn default() -> Self {
        Self::new()
    }
}

impl AbortController {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(AbortState {
                reason: Mutex::new(None),
                token: CancellationToken::new(),
            }),
        }
    }

    pub fn signal(&self) -> AbortSignal {
        AbortSignal {
            inner: self.inner.clone(),
        }
    }

    /// Abort with a displayable reason. The first reason wins.
    pub fn abort(&self, reason: impl Into<String>) {
        let mut stored = self.inner.reason.lock().expect("abort reason poisoned");
        if stored.is_none() {
            *stored = Some(reason.into());
        }
        drop(stored);
        self.inner.token.cancel();
    }
}

impl AbortSignal {
    /// Construct an already-aborted signal, equivalent to `AbortSignal.abort`.
    pub fn aborted(reason: impl Into<String>) -> Self {
        let controller = AbortController::new();
        let signal = controller.signal();
        controller.abort(reason);
        signal
    }

    pub fn is_aborted(&self) -> bool {
        self.inner.token.is_cancelled()
    }

    pub fn reason(&self) -> Option<String> {
        self.inner
            .reason
            .lock()
            .expect("abort reason poisoned")
            .clone()
    }

    /// Throw the exact caller cancellation reason when aborted.
    pub fn throw_if_aborted(&self) -> Result<(), AbortError> {
        if self.is_aborted() {
            Err(AbortError {
                reason: self.reason().unwrap_or_else(|| "aborted".to_owned()),
            })
        } else {
            Ok(())
        }
    }

    /// Resolve when cancellation occurs. If already cancelled this is ready.
    pub async fn cancelled(&self) {
        self.inner.token.cancelled().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn first_reason_wins_and_is_observed_asynchronously() {
        let controller = AbortController::new();
        let signal = controller.signal();
        controller.abort("reader closed");
        controller.abort("later");
        assert!(signal.is_aborted());
        assert_eq!(signal.reason().as_deref(), Some("reader closed"));
        assert_eq!(
            signal.throw_if_aborted().unwrap_err().reason,
            "reader closed"
        );
        signal.cancelled().await;
    }
}
