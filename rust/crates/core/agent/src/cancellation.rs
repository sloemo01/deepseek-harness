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
///
/// The optional secondary receiver is the exactly bounded two-owner link used
/// when an Agent phase and one loop-owned turn both have cancellation authority.
/// It is not a recursive or dynamically sized subscriber graph.
#[derive(Clone)]
pub struct Cancellation {
    primary: watch::Receiver<Option<CancelCause>>,
    secondary: Option<watch::Receiver<Option<CancelCause>>>,
}

impl CancelSource {
    pub fn new() -> (Self, Cancellation) {
        let (source, signal) = watch::channel(None);
        (
            Self(source),
            Cancellation {
                primary: signal,
                secondary: None,
            },
        )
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
    /// Link one external owner into this signal. Causes are observed directly
    /// from both receivers, so a cancellation committed before the link is
    /// visible synchronously and no forwarding task or race window exists.
    pub fn linked_with(&self, external: Cancellation) -> Self {
        assert!(
            self.secondary.is_none() && external.secondary.is_none(),
            "cancellation links accept exactly two unlinked owners"
        );
        Self {
            primary: self.primary.clone(),
            secondary: Some(external.primary),
        }
    }

    pub fn cause(&self) -> Option<CancelCause> {
        self.primary
            .borrow()
            .clone()
            .or_else(|| self.secondary.as_ref()?.borrow().clone())
    }

    /// Waits for cancellation. Releasing the only uncancelled source leaves
    /// that unlinked signal uncancelled; a linked owner that disappears simply
    /// can no longer cancel and stops being awaited.
    pub async fn cancelled(&self) -> CancelCause {
        loop {
            if let Some(cause) = self.cause() {
                return cause;
            }
            let mut primary = self.primary.clone();
            let Some(secondary) = &self.secondary else {
                if primary.changed().await.is_err() {
                    return std::future::pending().await;
                }
                continue;
            };
            let mut secondary = secondary.clone();
            if primary.is_closed() && secondary.is_closed() {
                return std::future::pending().await;
            }
            if primary.is_closed() {
                let _ = secondary.changed().await;
            } else if secondary.is_closed() {
                let _ = primary.changed().await;
            } else {
                dsh_prelude::tokio::select! {
                    _ = primary.changed() => {},
                    _ = secondary.changed() => {},
                }
            }
        }
    }
}
