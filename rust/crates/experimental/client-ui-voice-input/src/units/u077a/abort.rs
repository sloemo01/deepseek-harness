//! Cancellation primitives with browser `AbortController` semantics.

use std::sync::{Arc, Mutex};

use dsh_prelude::tokio::sync::watch;

#[derive(Debug)]
struct AbortState {
    reason: Mutex<Option<String>>,
    changed: watch::Sender<bool>,
}

/// Cancellation owner. Cloning it shares one signal, as with a JavaScript
/// AbortController; the first abort reason wins.
#[derive(Clone, Debug)]
pub struct VoiceAbortController {
    inner: Arc<AbortState>,
}

/// Clonable cancellation token passed to transcription transports.
#[derive(Clone, Debug)]
pub struct VoiceAbortSignal {
    inner: Arc<AbortState>,
    changed: watch::Receiver<bool>,
}

impl Default for VoiceAbortController {
    fn default() -> Self {
        Self::new()
    }
}

impl VoiceAbortController {
    pub fn new() -> Self {
        let (changed, _) = watch::channel(false);
        Self {
            inner: Arc::new(AbortState {
                reason: Mutex::new(None),
                changed,
            }),
        }
    }

    pub fn signal(&self) -> VoiceAbortSignal {
        VoiceAbortSignal {
            changed: self.inner.changed.subscribe(),
            inner: self.inner.clone(),
        }
    }

    /// Abort with a displayable reason. The first reason wins and all current
    /// and future signal observers synchronously observe cancellation.
    pub fn abort(&self, reason: impl Into<String>) {
        let mut stored = self.inner.reason.lock().expect("abort reason poisoned");
        if stored.is_none() {
            *stored = Some(reason.into());
        }
        drop(stored);
        self.inner.changed.send_replace(true);
    }
}

impl VoiceAbortSignal {
    /// Construct an already-aborted signal, equivalent to `AbortSignal.abort`.
    pub fn aborted(reason: impl Into<String>) -> Self {
        let controller = VoiceAbortController::new();
        let signal = controller.signal();
        controller.abort(reason);
        signal
    }

    pub fn is_aborted(&self) -> bool {
        *self.changed.borrow()
    }

    pub fn reason(&self) -> Option<String> {
        self.inner
            .reason
            .lock()
            .expect("abort reason poisoned")
            .clone()
    }

    /// Resolve when cancellation occurs. If already cancelled this is ready.
    pub async fn cancelled(&self) {
        if self.is_aborted() {
            return;
        }
        let mut changed = self.changed.clone();
        let _ = changed.changed().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_reason_wins_and_late_subscription_observes_cancellation() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let controller = VoiceAbortController::new();
            let signal = controller.signal();
            controller.abort("reader closed");
            controller.abort("later");
            assert!(signal.is_aborted());
            assert_eq!(signal.reason().as_deref(), Some("reader closed"));
            let late = controller.signal();
            assert!(late.is_aborted());
            late.cancelled().await;
        });
    }
}
