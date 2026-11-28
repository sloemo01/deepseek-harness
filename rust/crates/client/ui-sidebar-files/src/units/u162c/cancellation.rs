//! Hierarchical cancellation tokens used by directory and search lifetimes.
//!
//! A child token cancels when its own `cancel` runs or when any ancestor in the
//! chain cancels, matching `AbortSignal.any` without tying callers to a browser.

use std::sync::Arc;

use dsh_prelude::futures::future::select_all;
use dsh_prelude::tokio::sync::watch;

#[derive(Clone)]
pub struct CancellationToken {
    chain: Arc<Vec<watch::Sender<bool>>>,
    own: usize,
}

impl Default for CancellationToken {
    fn default() -> Self {
        Self::new()
    }
}

impl CancellationToken {
    /// Create a root token.
    pub fn new() -> Self {
        let (sender, _) = watch::channel(false);
        Self {
            chain: Arc::new(vec![sender]),
            own: 0,
        }
    }

    /// Create a token that ends with this token or with its own cancellation.
    pub fn child(&self) -> Self {
        let (sender, _) = watch::channel(false);
        let mut chain = (*self.chain).clone();
        chain.push(sender);
        let own = chain.len() - 1;
        Self {
            chain: Arc::new(chain),
            own,
        }
    }

    /// Cancel this node, including every descendant token derived from it.
    pub fn cancel(&self) {
        let _ = self.chain[self.own].send(true);
    }

    /// Whether this token or any ancestor is cancelled.
    pub fn is_cancelled(&self) -> bool {
        self.chain.iter().any(|sender| *sender.borrow())
    }

    /// Wait until this token or any ancestor is cancelled.
    pub async fn cancelled(&self) {
        if self.is_cancelled() {
            return;
        }
        let waits: Vec<_> = self
            .chain
            .iter()
            .map(|sender| {
                let mut receiver = sender.subscribe();
                Box::pin(async move {
                    let _ = receiver.wait_for(|value| *value).await;
                })
            })
            .collect();
        let _ = select_all(waits).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn child_observes_parent_and_not_reverse() {
        let runtime = dsh_prelude::tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let parent = CancellationToken::new();
            let child = parent.child();
            parent.cancel();
            child.cancelled().await;
            assert!(child.is_cancelled());

            let parent = CancellationToken::new();
            let child = parent.child();
            child.cancel();
            assert!(child.is_cancelled());
            assert!(!parent.is_cancelled());
        });
    }
}
