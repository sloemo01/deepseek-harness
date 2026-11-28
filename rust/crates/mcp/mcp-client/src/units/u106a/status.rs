//! Thread-safe status cell retained across connection supervisors.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, RwLock};

use super::types::{McpCloseResult, McpConnectionStatus};

type Listener = Arc<dyn Fn(&McpConnectionStatus) + Send + Sync>;
type WarningSink = Arc<dyn Fn(&str, &str) + Send + Sync>;

struct StatusState {
    value: McpConnectionStatus,
    close_result: McpCloseResult,
    listeners: Vec<(u64, Listener)>,
    next_listener: u64,
    warn: WarningSink,
}

/// Read-and-observe handle over one instance's [`McpConnectionStatus`].
///
/// The cell survives reloads of the owning plugin fiber. Observers are invoked
/// synchronously in publish order; panics are contained and reported without
/// affecting the supervisor or later observers.
#[derive(Clone)]
pub struct McpStatusCell {
    state: Arc<RwLock<StatusState>>,
}

impl Default for McpStatusCell {
    fn default() -> Self {
        Self::new(|_, _| {})
    }
}

impl McpStatusCell {
    pub fn new(warn: impl Fn(&str, &str) + Send + Sync + 'static) -> Self {
        Self {
            state: Arc::new(RwLock::new(StatusState {
                value: McpConnectionStatus::Connecting { attempt: 0 },
                close_result: McpCloseResult {
                    close_confirmed: true,
                    cleanup_error: None,
                },
                listeners: Vec::new(),
                next_listener: 0,
                warn: Arc::new(warn),
            })),
        }
    }

    pub fn current(&self) -> McpConnectionStatus {
        self.state.read().unwrap().value.clone()
    }

    pub fn closure(&self) -> McpCloseResult {
        self.state.read().unwrap().close_result.clone()
    }

    /// Mark the next generation's closure as unconfirmed.
    pub fn opened(&self) {
        self.state.write().unwrap().close_result = McpCloseResult {
            close_confirmed: false,
            cleanup_error: None,
        };
    }

    /// Record cleanup without publishing a connection-status transition.
    pub fn record_closure(&self, result: McpCloseResult) {
        self.state.write().unwrap().close_result = result;
    }

    /// Remove existing observers without discarding the readable status or cleanup result.
    pub fn detach(&self) {
        self.state.write().unwrap().listeners.clear();
    }

    /// Associate future observer diagnostics with a new supervisor.
    pub fn set_warning_sink(&self, warn: impl Fn(&str, &str) + Send + Sync + 'static) {
        self.state.write().unwrap().warn = Arc::new(warn);
    }

    /// Observe status transitions. The returned disposer removes this observer.
    pub fn on_change(
        &self,
        callback: impl Fn(&McpConnectionStatus) + Send + Sync + 'static,
    ) -> impl FnOnce() {
        let id = {
            let mut state = self.state.write().unwrap();
            let id = state.next_listener;
            state.next_listener += 1;
            state.listeners.push((id, Arc::new(callback)));
            id
        };
        let state = self.state.clone();
        move || {
            if let Ok(mut state) = state.write() {
                state.listeners.retain(|(listener, _)| *listener != id);
            }
        }
    }

    /// Publish the next status at its commit point, then notify observers.
    /// Listeners are cloned out of the write lock; a removed listener already
    /// selected for this publication may still run, matching JavaScript's
    /// iteration over a snapshot of the insertion-ordered Set.
    pub fn update(&self, next: McpConnectionStatus) {
        let (listeners, warn) = {
            let mut state = self.state.write().unwrap();
            state.value = next.clone();
            (state.listeners.clone(), state.warn.clone())
        };
        for (_, listener) in listeners {
            if catch_unwind(AssertUnwindSafe(|| listener(&next))).is_err() {
                warn("an onChange status observer failed", "observer panicked");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn publication_is_ordered_and_observer_removal_is_exact() {
        let cell = McpStatusCell::default();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen2 = Arc::new(Mutex::new(Vec::new()));
        let target = seen.clone();
        let dispose = cell.on_change(move |status| {
            target.lock().unwrap().push(match status {
                McpConnectionStatus::Connecting { .. } => "connecting",
                _ => "other",
            });
        });
        let target2 = seen2.clone();
        let _dispose_second = cell.on_change(move |status| {
            target2.lock().unwrap().push(match status {
                McpConnectionStatus::Connecting { .. } => "connecting",
                _ => "other",
            });
        });
        cell.update(McpConnectionStatus::Connecting { attempt: 1 });
        dispose();
        cell.update(McpConnectionStatus::Connected {
            tool_count: 2,
            connected_at: 3,
        });
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert_eq!(seen2.lock().unwrap().len(), 2);
    }

    #[test]
    fn a_panicking_observer_is_contained() {
        let warnings = Arc::new(Mutex::new(Vec::new()));
        let warning_target = warnings.clone();
        let cell = McpStatusCell::new(move |message, detail| {
            warning_target
                .lock()
                .unwrap()
                .push((message.to_owned(), detail.to_owned()));
        });
        let _dispose = cell.on_change(|_| panic!("broken observer"));
        cell.update(McpConnectionStatus::Connecting { attempt: 1 });
        assert_eq!(warnings.lock().unwrap().len(), 1);
    }
}
