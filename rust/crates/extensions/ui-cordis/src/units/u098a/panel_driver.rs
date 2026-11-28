//! Pending/error state machine for frame-wide panel lifecycle gestures.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, Weak};

use super::events::CordisDynamicPluginId;
use super::slots::CordisPanelActions;
use super::ui::PanelIntent;

/// Snapshot of the page-local action state React kept in `pending` and
/// `actionErrors`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PanelActionDriverSnapshot {
    pub pending: BTreeSet<CordisDynamicPluginId>,
    pub action_errors: HashMap<CordisDynamicPluginId, String>,
}

type Listener = Arc<dyn Fn() + Send + Sync>;

struct DriverState {
    snapshot: PanelActionDriverSnapshot,
    listeners: Vec<(usize, Listener)>,
    next_listener: usize,
}

/// Native equivalent of the panel's `runAction` wrapper.
///
/// The driver owns the exact single-flight/pending/error/refresh ordering. The
/// async verbs themselves remain behind `CordisPanelActions` because approval
/// and activation belong to the dynamic Client runner. Rust callbacks are
/// expected to fold transport failures into their result type rather than
/// throwing across the async boundary.
#[derive(Clone)]
pub struct CordisPanelActionDriver {
    actions: Arc<dyn CordisPanelActions>,
    state: Arc<Mutex<DriverState>>,
}

impl CordisPanelActionDriver {
    pub fn new(actions: Arc<dyn CordisPanelActions>) -> Self {
        Self {
            actions,
            state: Arc::new(Mutex::new(DriverState {
                snapshot: PanelActionDriverSnapshot::default(),
                listeners: Vec::new(),
                next_listener: 0,
            })),
        }
    }

    pub fn snapshot(&self) -> PanelActionDriverSnapshot {
        self.state
            .lock()
            .expect("panel action driver poisoned")
            .snapshot
            .clone()
    }

    pub fn subscribe(&self, listener: Listener) -> PanelActionDriverSubscription {
        let mut state = self.state.lock().expect("panel action driver poisoned");
        let id = state.next_listener;
        state.next_listener += 1;
        state.listeners.push((id, listener));
        PanelActionDriverSubscription {
            state: Arc::downgrade(&self.state),
            id,
        }
    }

    fn publish_with(&self, mutate: impl FnOnce(&mut PanelActionDriverSnapshot)) {
        let listeners = {
            let mut state = self.state.lock().expect("panel action driver poisoned");
            mutate(&mut state.snapshot);
            state
                .listeners
                .iter()
                .map(|(_, listener)| listener.clone())
                .collect::<Vec<_>>()
        };
        for listener in listeners {
            listener();
        }
    }

    /// Execute one intent unless another gesture for the same Plugin is pending.
    /// `close_panel` is invoked after a successful approval decision, matching
    /// the React row callbacks.
    pub fn execute(&self, intent: PanelIntent, close_panel: Option<Arc<dyn Fn() + Send + Sync>>) {
        let plugin_id = intent_plugin(&intent);
        {
            let state = self.state.lock().expect("panel action driver poisoned");
            if state.snapshot.pending.contains(&plugin_id) {
                return;
            }
        }
        self.publish_with(|snapshot| {
            snapshot.pending.insert(plugin_id.clone());
            snapshot.action_errors.remove(&plugin_id);
        });
        let actions = self.actions.clone();
        let state = self.state.clone();
        dsh_prelude::tokio::spawn(async move {
            let failure = match intent {
                PanelIntent::Approve {
                    request_id,
                    approve_future_versions,
                    ..
                } => match actions.approve(request_id, approve_future_versions).await {
                    Ok(()) => {
                        if let Some(close) = close_panel {
                            close();
                        }
                        None
                    }
                    Err(message) => Some(message),
                },
                PanelIntent::Decline { request_id, .. } => {
                    match actions.decline(request_id).await {
                        Ok(()) => {
                            if let Some(close) = close_panel {
                                close();
                            }
                            None
                        }
                        Err(message) => Some(message),
                    }
                }
                PanelIntent::Run { request, .. } => actions.run(request).await.err(),
                PanelIntent::Stop {
                    session_id,
                    plugin_id,
                } => action_failure(actions.stop(session_id, plugin_id).await),
                PanelIntent::Remove {
                    session_id,
                    plugin_id,
                } => action_failure(actions.remove(session_id, plugin_id).await),
            };
            let listeners = {
                let mut locked = state.lock().expect("panel action driver poisoned");
                locked.snapshot.pending.remove(&plugin_id);
                if let Some(message) = failure {
                    locked
                        .snapshot
                        .action_errors
                        .insert(plugin_id.clone(), message);
                }
                locked
                    .listeners
                    .iter()
                    .map(|(_, listener)| listener.clone())
                    .collect::<Vec<_>>()
            };
            for listener in listeners {
                listener();
            }
            actions.refresh();
        });
    }
}

fn intent_plugin(intent: &PanelIntent) -> CordisDynamicPluginId {
    match intent {
        PanelIntent::Approve { plugin_id, .. }
        | PanelIntent::Decline { plugin_id, .. }
        | PanelIntent::Run { plugin_id, .. }
        | PanelIntent::Stop { plugin_id, .. }
        | PanelIntent::Remove { plugin_id, .. } => plugin_id.clone(),
    }
}

fn action_failure(result: super::inventory::CordisActionResult) -> Option<String> {
    match result {
        super::inventory::CordisActionResult::Ok => None,
        super::inventory::CordisActionResult::Err { message } => {
            if message.is_empty() {
                Some("operation failed".to_owned())
            } else {
                Some(message)
            }
        }
    }
}

/// Ownership of one driver subscription.
pub struct PanelActionDriverSubscription {
    state: Weak<Mutex<DriverState>>,
    id: usize,
}

impl Drop for PanelActionDriverSubscription {
    fn drop(&mut self) {
        if let Some(state) = self.state.upgrade() {
            state
                .lock()
                .expect("panel action driver poisoned")
                .listeners
                .retain(|(id, _)| *id != self.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use dsh_prelude::async_trait;

    use super::*;
    use crate::units::u098a::events::{ApprovalRequestId, CordisUserRunRequest, SessionId};
    use crate::units::u098a::inventory::CordisActionResult;

    struct FakeActions {
        refresh: AtomicUsize,
        stop_result: Mutex<CordisActionResult>,
    }

    #[async_trait]
    impl CordisPanelActions for FakeActions {
        async fn approve(&self, _: ApprovalRequestId, _: bool) -> Result<(), String> {
            Ok(())
        }
        async fn decline(&self, _: ApprovalRequestId) -> Result<(), String> {
            Ok(())
        }
        async fn run(&self, _: CordisUserRunRequest) -> Result<(), String> {
            Ok(())
        }
        async fn stop(&self, _: SessionId, _: CordisDynamicPluginId) -> CordisActionResult {
            self.stop_result.lock().expect("result").clone()
        }
        async fn remove(&self, _: SessionId, _: CordisDynamicPluginId) -> CordisActionResult {
            CordisActionResult::ok()
        }
        fn refresh(&self) {
            self.refresh.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[dsh_prelude::tokio::test(flavor = "current_thread")]
    async fn stop_failure_is_stored_pending_clears_and_refresh_runs() {
        let actions = Arc::new(FakeActions {
            refresh: AtomicUsize::new(0),
            stop_result: Mutex::new(CordisActionResult::error("socket closed")),
        });
        let driver = CordisPanelActionDriver::new(actions.clone());
        driver.execute(
            PanelIntent::Stop {
                plugin_id: "plugin-1".into(),
                session_id: SessionId::new("session-1"),
            },
            None,
        );
        assert!(driver.snapshot().pending.contains(&"plugin-1".into()));
        for _ in 0..20 {
            if driver.snapshot().pending.is_empty() {
                break;
            }
            dsh_prelude::tokio::task::yield_now().await;
        }
        assert!(driver.snapshot().pending.is_empty());
        assert_eq!(
            driver
                .snapshot()
                .action_errors
                .get(&"plugin-1".into())
                .map(String::as_str),
            Some("socket closed")
        );
        assert_eq!(actions.refresh.load(Ordering::SeqCst), 1);
    }

    #[dsh_prelude::tokio::test(flavor = "current_thread")]
    async fn approval_decision_closes_panel_after_the_async_verb() {
        let actions = Arc::new(FakeActions {
            refresh: AtomicUsize::new(0),
            stop_result: Mutex::new(CordisActionResult::ok()),
        });
        let driver = CordisPanelActionDriver::new(actions);
        let closes = Arc::new(AtomicUsize::new(0));
        driver.execute(
            PanelIntent::Approve {
                plugin_id: "plugin-1".into(),
                request_id: ApprovalRequestId::new("approval-1"),
                approve_future_versions: false,
            },
            Some({
                let closes = closes.clone();
                Arc::new(move || {
                    closes.fetch_add(1, Ordering::SeqCst);
                })
            }),
        );
        for _ in 0..20 {
            if closes.load(Ordering::SeqCst) == 1 {
                break;
            }
            dsh_prelude::tokio::task::yield_now().await;
        }
        assert_eq!(closes.load(Ordering::SeqCst), 1);
    }
}
