use dsh_prelude::tokio::{sync::watch, task::JoinHandle};

/// AbortSignal-shaped cancellation token used at this migration boundary.
///
/// The TypeScript implementation distinguishes the first abort reason. Rust
/// callers receive the same first-reason-wins semantics through this token.
#[derive(Clone, Debug)]
pub struct AbortSignal {
    sender: watch::Sender<Option<String>>,
}

impl Default for AbortSignal {
    fn default() -> Self {
        Self::new()
    }
}

impl AbortSignal {
    pub fn new() -> Self {
        Self {
            sender: watch::Sender::new(None),
        }
    }

    pub fn aborted(reason: impl Into<String>) -> Self {
        let signal = Self::new();
        signal.abort(reason);
        signal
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

    pub fn throw_if_aborted(&self) -> Result<(), crate::units::u107b::Error> {
        match self.reason() {
            Some(reason) => Err(crate::units::u107b::Error::cancelled(reason)),
            None => Ok(()),
        }
    }

    pub async fn wait(&self) -> String {
        if let Some(reason) = self.reason() {
            return reason;
        }
        let mut receiver = self.sender.subscribe();
        receiver
            .wait_for(Option::is_some)
            .await
            .ok()
            .and_then(|value| value.clone())
            .unwrap_or_else(|| "operation cancelled".to_owned())
    }

    /// JavaScript `AbortSignal.any`: the first source reason wins.
    pub fn any(signals: impl IntoIterator<Item = AbortSignal>) -> Self {
        let signals: Vec<_> = signals.into_iter().collect();
        if let Some(reason) = signals.iter().find_map(AbortSignal::reason) {
            return Self::aborted(reason);
        }
        let combined = Self::new();
        for signal in signals {
            let combined = combined.clone();
            tokio_spawn(async move {
                let reason = signal.wait().await;
                combined.abort(reason);
            });
        }
        combined
    }
}

/// Spawn a small lifecycle task. Centralized so a runtime-less synchronous
/// construction fails loudly at the same point as JavaScript promise work
/// would fail without an event loop.
pub(crate) fn tokio_spawn<F>(future: F) -> JoinHandle<F::Output>
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    dsh_prelude::tokio::spawn(future)
}
