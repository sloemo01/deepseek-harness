//! Ephemeral live-tool-result subscriptions (`watch-tool-result.ts`).
//!
//! The transport is a narrow async seam mirroring `ClientRemote`: opening a
//! watch returns a stream of availability frames. This module owns the exact
//! publication lifecycle — frames publish while subscribed, transport loss
//! clears to unavailable and reports once, and explicit disposal stops without
//! publishing a final frame.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use dsh_prelude::futures::{self, StreamExt};
use dsh_prelude::serde_json::Value as JsonValue;
use dsh_prelude::{anyhow, async_trait, tokio};

use crate::units::u132a::{SessionToolResultRequest, SessionToolResultValue};

/// Publish one inspected value; `None` denotes unavailable.
pub type PublishToolResult = Arc<dyn Fn(Option<JsonValue>) + Send + Sync + 'static>;
/// Diagnostic sink matching the TypeScript `report(error)` callback.
pub type ReportWatchError = Arc<dyn Fn(anyhow::Error) + Send + Sync + 'static>;

/// Narrow remote-transport seam used by the watcher.
#[async_trait]
pub trait LiveToolResultTransport: Send + Sync {
    /// Open one server stream for the request. Dropping the returned stream
    /// disposes the remote subscription.
    async fn open_watch(
        &self,
        request: SessionToolResultRequest,
    ) -> anyhow::Result<futures::stream::BoxStream<'static, anyhow::Result<SessionToolResultValue>>>;
}

struct SubscriptionState {
    stopped: AtomicBool,
    cleared: AtomicBool,
    publish: PublishToolResult,
}

impl SubscriptionState {
    fn clear_unless_stopped(&self) {
        if !self.stopped.load(Ordering::SeqCst) && !self.cleared.swap(true, Ordering::SeqCst) {
            (self.publish)(None);
        }
    }
}

/// Handle returned for one selected result. Dropping it is the TypeScript
/// unsubscribe function: the stream task is aborted and no final clear is sent.
pub struct ToolResultSubscription {
    state: Arc<SubscriptionState>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl ToolResultSubscription {
    /// Explicitly release the selected value.
    pub fn dispose(&self) {
        self.state.stopped.store(true, Ordering::SeqCst);
        if let Some(task) = self
            .task
            .lock()
            .expect("subscription mutex poisoned")
            .take()
        {
            task.abort();
        }
    }
}

impl Drop for ToolResultSubscription {
    fn drop(&mut self) {
        self.state.stopped.store(true, Ordering::SeqCst);
        if let Some(task) = self
            .task
            .get_mut()
            .expect("subscription mutex poisoned")
            .take()
        {
            task.abort();
        }
    }
}

/// Bind an ephemeral inspector stream factory to one Session.
pub fn create_tool_result_watcher<T>(
    remote: Arc<T>,
    session_id: impl Into<String>,
    report: ReportWatchError,
) -> impl Fn(u64, PublishToolResult) -> ToolResultSubscription
where
    T: LiveToolResultTransport + 'static,
{
    let session_id = session_id.into();
    move |seq, publish| {
        let state = Arc::new(SubscriptionState {
            stopped: AtomicBool::new(false),
            cleared: AtomicBool::new(false),
            publish,
        });
        let task_state = Arc::clone(&state);
        let task_remote = Arc::clone(&remote);
        let task_session = session_id.clone();
        let task_report = Arc::clone(&report);
        let task = tokio::spawn(async move {
            let request = SessionToolResultRequest {
                session_id: task_session,
                seq,
            };
            let open = task_remote.open_watch(request).await;
            match open {
                Ok(mut stream) => {
                    while !task_state.stopped.load(Ordering::SeqCst) {
                        let Some(frame) = stream.next().await else {
                            break;
                        };
                        match frame {
                            Ok(SessionToolResultValue::Available(value)) => {
                                if task_state.stopped.load(Ordering::SeqCst) {
                                    break;
                                }
                                (task_state.publish)(Some(value));
                            }
                            Ok(SessionToolResultValue::Unavailable) => {
                                if task_state.stopped.load(Ordering::SeqCst) {
                                    break;
                                }
                                (task_state.publish)(None);
                            }
                            Err(error) => {
                                if !task_state.stopped.load(Ordering::SeqCst) {
                                    task_state.clear_unless_stopped();
                                    task_report(error);
                                }
                                break;
                            }
                        }
                    }
                }
                Err(error) => {
                    if !task_state.stopped.load(Ordering::SeqCst) {
                        task_state.clear_unless_stopped();
                        task_report(error);
                    }
                }
            }
            task_state.clear_unless_stopped();
        });
        ToolResultSubscription {
            state,
            task: Mutex::new(Some(task)),
        }
    }
}
