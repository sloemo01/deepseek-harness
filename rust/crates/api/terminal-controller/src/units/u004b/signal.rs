//! Small cancellation token shared by terminal and retention state machines.
//!
//! The TypeScript oracle uses `AbortSignal`. Rust integration layers can bridge task cancellation or protocol
//! cancellation into this explicit token without tying the migrated model to one transport.

use dsh_prelude::tokio::sync::watch;
use std::fmt::{Display, Formatter};

/// A cooperative cancellation signal carrying the same kind of caller-owned reason as `AbortSignal.reason`.
#[derive(Clone, Debug)]
pub struct CancelToken {
    sender: watch::Sender<Option<String>>,
}

impl Default for CancelToken {
    fn default() -> Self {
        Self::new()
    }
}

impl CancelToken {
    pub fn new() -> Self {
        Self {
            sender: watch::Sender::new(None),
        }
    }

    /// Create an already-aborted token.
    pub fn aborted(reason: impl Into<String>) -> Self {
        let token = Self::new();
        token.abort(reason);
        token
    }

    pub fn abort(&self, reason: impl Into<String>) {
        let reason = reason.into();
        self.sender.send_if_modified(|current| {
            if current.is_some() {
                return false;
            }
            *current = Some(reason);
            true
        });
    }

    pub fn is_aborted(&self) -> bool {
        self.sender.borrow().is_some()
    }

    pub fn reason(&self) -> Option<String> {
        self.sender.borrow().clone()
    }

    pub async fn cancelled(&self) {
        let mut receiver = self.sender.subscribe();
        let _ = receiver.wait_for(Option::is_some).await;
    }

    pub fn throw_if_aborted(&self) -> Result<(), Cancelled> {
        match self.reason() {
            Some(reason) => Err(Cancelled(reason)),
            None => Ok(()),
        }
    }
}

/// Cancellation rejection carrying the exact caller reason text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cancelled(pub String);

impl Display for Cancelled {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for Cancelled {}
