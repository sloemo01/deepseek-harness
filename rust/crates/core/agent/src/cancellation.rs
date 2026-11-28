use dsh_prelude::tokio::sync::watch;
use serde::{Deserialize, Serialize};

/// The first cause supplied to the active turn. Each new turn gets a fresh signal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum CancelCause {
    User,
    Parent,
    Hook { reason: String },
    Disposed,
}

/// The driver-owned side of a cancellation signal.
pub struct CancelSource(watch::Sender<Option<CancelCause>>);

/// A read-only signal passed to model and tool implementations.
#[derive(Clone)]
pub struct Cancellation(watch::Receiver<Option<CancelCause>>);

impl CancelSource {
    pub fn new() -> (Self, Cancellation) {
        let (source, signal) = watch::channel(None);
        (Self(source), Cancellation(signal))
    }

    /// Returns true when this call set the cause.
    pub fn cancel(&self, cause: CancelCause) -> bool {
        self.0.send_if_modified(|current| {
            if current.is_some() {
                return false;
            }
            *current = Some(cause);
            true
        })
    }

    /// Whether any cause has been set.
    pub fn is_cancelled(&self) -> bool {
        self.0.borrow().is_some()
    }

    /// The first cause supplied, while the signal is settled.
    pub fn cause(&self) -> Option<CancelCause> {
        self.0.borrow().clone()
    }
}

impl Cancellation {
    pub fn cause(&self) -> Option<CancelCause> {
        self.0.borrow().clone()
    }

    /// Waits for cancellation. Releasing an uncancelled source leaves the signal uncancelled.
    pub async fn cancelled(&self) -> CancelCause {
        let mut signal = self.0.clone();
        loop {
            if let Some(cause) = signal.borrow_and_update().clone() {
                return cause;
            }
            if signal.changed().await.is_err() {
                return std::future::pending().await;
            }
        }
    }
}
