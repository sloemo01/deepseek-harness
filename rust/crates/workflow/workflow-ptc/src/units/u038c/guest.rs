//! Guest-side host bindings, ordered progress delivery, and child callbacks.
//!
//! The JavaScript evaluator plugs in through [`WorkflowExecutionFactory`].
//! Everything around that evaluator — especially the one-batch-in-flight
//! progress ordering guarantee — is implemented natively here.

use super::runtime::{
    ChildHandle, ChildPort, ExecutionObserver, WorkflowExecution, WorkflowScript,
};
use super::types::{
    ChildResult, StartedWorkflowChild, WorkerInit, WorkflowAgentEndInfo, WorkflowAgentInfo,
    WorkflowChildRequest, WorkflowProgress, WorkflowResult, WorkflowStopReason,
};
use dsh_prelude::async_trait;
use dsh_prelude::serde_json;
use dsh_prelude::tokio;
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

/// JSON callbacks between one workflow guest and its owning host run.
#[async_trait]
pub trait WorkflowGuestHost: Send + Sync {
    async fn begin(&self) -> Result<WorkerInit, String>;
    async fn start_child(
        &self,
        request: super::types::ChildStartRequest,
    ) -> Result<StartedWorkflowChild, String>;
    async fn child_result(&self, request: WorkflowChildRequest) -> Result<ChildResult, String>;
    async fn dispose_child(&self, request: WorkflowChildRequest) -> Result<(), String>;
    async fn progress(&self, events: Vec<WorkflowProgress>) -> Result<(), String>;
}

#[derive(Default)]
struct ProgressState {
    queued: Vec<WorkflowProgress>,
    in_flight: bool,
    error: Option<String>,
}

struct ProgressInner {
    state: Mutex<ProgressState>,
    notify: Notify,
    host: Arc<dyn WorkflowGuestHost>,
}

/// One ordered progress pump. It coalesces every event queued while the prior
/// batch is unacknowledged and drops later queued narration after a batch
/// failure, exactly as the guest promise chain does.
#[derive(Clone)]
pub struct ProgressPump {
    inner: Arc<ProgressInner>,
}

impl ProgressPump {
    pub fn new(host: Arc<dyn WorkflowGuestHost>) -> Self {
        Self {
            inner: Arc::new(ProgressInner {
                state: Mutex::new(ProgressState::default()),
                notify: Notify::new(),
                host,
            }),
        }
    }

    pub fn send(&self, event: WorkflowProgress) {
        {
            let mut state = self.inner.state.lock().expect("progress state poisoned");
            if state.error.is_some() {
                return;
            }
            state.queued.push(event);
        }
        self.flush();
    }

    fn flush(&self) {
        let batch = {
            let mut state = self.inner.state.lock().expect("progress state poisoned");
            if state.in_flight || state.queued.is_empty() {
                return;
            }
            state.in_flight = true;
            std::mem::take(&mut state.queued)
        };
        let pump = self.clone();
        tokio::spawn(async move {
            let outcome = pump.inner.host.progress(batch).await;
            let mut retry = false;
            {
                let mut state = pump.inner.state.lock().expect("progress state poisoned");
                state.in_flight = false;
                match outcome {
                    Ok(()) => retry = !state.queued.is_empty(),
                    Err(error) => {
                        state.error = Some(error);
                        state.queued.clear();
                    }
                }
            }
            // Start the coalesced follow-up batch before waking drainers. The
            // promise-chain continuation in the source does the same, so a
            // drain can never observe a false idle gap between batches.
            if retry {
                pump.flush();
            }
            pump.inner.notify.notify_waiters();
        });
    }

    /// Wait until every accepted batch has been acknowledged (or failed).
    pub async fn drain(&self) {
        loop {
            let notified = self.inner.notify.notified();
            {
                let state = self.inner.state.lock().expect("progress state poisoned");
                if !state.in_flight {
                    return;
                }
            }
            notified.await;
        }
    }

    pub fn error(&self) -> Option<String> {
        self.inner
            .state
            .lock()
            .expect("progress state poisoned")
            .error
            .clone()
    }
}

struct PumpObserver {
    pump: ProgressPump,
}

impl ExecutionObserver for PumpObserver {
    fn phase(&self, title: &str) {
        self.pump.send(WorkflowProgress::Phase {
            title: title.to_owned(),
        });
    }

    fn log(&self, message: &str) {
        self.pump.send(WorkflowProgress::Log {
            message: message.to_owned(),
        });
    }

    fn agent_start(&self, info: &WorkflowAgentInfo) {
        self.pump
            .send(WorkflowProgress::AgentStart { info: info.clone() });
    }

    fn agent_end(&self, info: &WorkflowAgentEndInfo) {
        self.pump
            .send(WorkflowProgress::AgentEnd { info: info.clone() });
    }
}

struct GuestChildPort {
    host: Arc<dyn WorkflowGuestHost>,
    pump: ProgressPump,
}

#[async_trait]
impl ChildPort for GuestChildPort {
    async fn start_agent(
        &self,
        request: super::types::ChildStartRequest,
    ) -> Result<ChildHandle, String> {
        let StartedWorkflowChild { call_id, child_id } = self.host.start_child(request).await?;
        let result_host = Arc::clone(&self.host);
        // Spawn immediately: in the source merely calling the host binding
        // starts the result wait even when the script drops the agent promise.
        let result_task = tokio::spawn(async move {
            result_host
                .child_result(WorkflowChildRequest { call_id })
                .await
        });
        let result = async move {
            match result_task.await {
                Ok(result) => result,
                Err(error) => Err(error.to_string()),
            }
        };
        let dispose_host = Arc::clone(&self.host);
        let pump = self.pump.clone();
        Ok(ChildHandle::new(child_id, result, move || {
            let dispose_host = Arc::clone(&dispose_host);
            let pump = pump.clone();
            Box::pin(async move {
                // Start observers must receive the child while its host
                // registration is still live.
                pump.drain().await;
                dispose_host
                    .dispose_child(WorkflowChildRequest { call_id })
                    .await
            })
        }))
    }
}

/// Factory supplied by the JavaScript execution integration. Creation is the
/// point at which a body is compiled; compilation failures reject guest setup
/// before any child or terminal result, matching `new WorkflowExecution` in
/// the TypeScript guest.
pub trait WorkflowExecutionFactory: Send + Sync {
    fn create(
        &self,
        init: &WorkerInit,
        observer: Arc<dyn ExecutionObserver>,
        children: Arc<dyn ChildPort>,
    ) -> Result<(WorkflowExecution, Box<dyn WorkflowScript>), String>;
}

/// Run one workflow guest with one progress batch in flight. Initialization
/// and script-compilation failures reject; after execution starts, script
/// failures resolve through `WorkflowResult`.
pub async fn run_workflow_guest(
    host: Arc<dyn WorkflowGuestHost>,
    factory: &dyn WorkflowExecutionFactory,
) -> Result<WorkflowResult, String> {
    let init = host.begin().await?;
    let pump = ProgressPump::new(Arc::clone(&host));
    let observer: Arc<dyn ExecutionObserver> = Arc::new(PumpObserver { pump: pump.clone() });
    let children: Arc<dyn ChildPort> = Arc::new(GuestChildPort {
        host,
        pump: pump.clone(),
    });
    let (execution, script) = factory.create(&init, observer, children)?;
    let result = execution.drive(script).await;
    pump.drain().await;
    Ok(match pump.error() {
        None => result,
        Some(error) => WorkflowResult {
            value: serde_json::Value::Null,
            stop_reason: WorkflowStopReason::Error,
            error: Some(error),
            error_code: None,
            agents_started: result.agents_started,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::tokio;
    use super::{ProgressPump, WorkflowGuestHost};
    use crate::units::u038c::runtime::ClosureScript;
    use crate::units::u038c::types::{
        ChildResult, ChildStartRequest, StartedWorkflowChild, WorkerInit, WorkerLimits,
        WorkflowChildRequest, WorkflowMeta, WorkflowProgress,
    };
    use dsh_prelude::async_trait;
    use std::sync::{Arc, Mutex};
    use tokio::sync::Notify;

    struct Host {
        batches: Mutex<Vec<Vec<WorkflowProgress>>>,
        release_first: Arc<Notify>,
        started: Notify,
    }

    #[async_trait]
    impl WorkflowGuestHost for Host {
        async fn begin(&self) -> Result<WorkerInit, String> {
            Ok(WorkerInit {
                meta: WorkflowMeta {
                    name: "x".to_owned(),
                    description: "x".to_owned(),
                    when_to_use: None,
                    phases: None,
                },
                body: String::new(),
                args: None,
                limits: WorkerLimits {
                    max_concurrent_agents: 1,
                    max_total_agents: 1,
                    max_items_per_call: 1,
                    sync_timeout_ms: 1,
                },
            })
        }
        async fn start_child(
            &self,
            _request: ChildStartRequest,
        ) -> Result<StartedWorkflowChild, String> {
            unreachable!()
        }
        async fn child_result(
            &self,
            _request: WorkflowChildRequest,
        ) -> Result<ChildResult, String> {
            unreachable!()
        }
        async fn dispose_child(&self, _request: WorkflowChildRequest) -> Result<(), String> {
            unreachable!()
        }
        async fn progress(&self, events: Vec<WorkflowProgress>) -> Result<(), String> {
            let first = {
                let mut batches = self.batches.lock().expect("batches");
                batches.push(events.clone());
                batches.len() == 1
            };
            self.started.notify_one();
            if first {
                self.release_first.notified().await;
            }
            Ok(())
        }
    }

    #[tokio::test]
    async fn progress_coalesces_while_one_batch_is_in_flight() {
        let host = Arc::new(Host {
            batches: Mutex::new(Vec::new()),
            release_first: Arc::new(Notify::new()),
            started: Notify::new(),
        });
        let pump = ProgressPump::new(host.clone());
        pump.send(WorkflowProgress::Log {
            message: "0".to_owned(),
        });
        host.started.notified().await;
        for index in 1..10 {
            pump.send(WorkflowProgress::Log {
                message: index.to_string(),
            });
        }
        host.release_first.notify_one();
        pump.drain().await;
        let batches = host.batches.lock().expect("batches");
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0].len(), 1);
        assert_eq!(batches[1].len(), 9);
    }

    struct FailingHost;

    #[async_trait]
    impl WorkflowGuestHost for FailingHost {
        async fn begin(&self) -> Result<WorkerInit, String> {
            Ok(WorkerInit {
                meta: WorkflowMeta {
                    name: "x".to_owned(),
                    description: "x".to_owned(),
                    when_to_use: None,
                    phases: None,
                },
                body: String::new(),
                args: None,
                limits: WorkerLimits {
                    max_concurrent_agents: 1,
                    max_total_agents: 1,
                    max_items_per_call: 1,
                    sync_timeout_ms: 1,
                },
            })
        }
        async fn start_child(
            &self,
            _request: ChildStartRequest,
        ) -> Result<StartedWorkflowChild, String> {
            unreachable!()
        }
        async fn child_result(
            &self,
            _request: WorkflowChildRequest,
        ) -> Result<ChildResult, String> {
            unreachable!()
        }
        async fn dispose_child(&self, _request: WorkflowChildRequest) -> Result<(), String> {
            unreachable!()
        }
        async fn progress(&self, _events: Vec<WorkflowProgress>) -> Result<(), String> {
            Err("host progress failed".to_owned())
        }
    }

    struct NativeFactory;

    impl super::WorkflowExecutionFactory for NativeFactory {
        fn create(
            &self,
            init: &WorkerInit,
            observer: Arc<dyn super::ExecutionObserver>,
            children: Arc<dyn super::ChildPort>,
        ) -> Result<(super::WorkflowExecution, Box<dyn super::WorkflowScript>), String> {
            let execution =
                super::WorkflowExecution::new(&init.meta, init.limits, observer, children);
            Ok((
                execution,
                Box::new(ClosureScript::new(
                    |execution: super::WorkflowExecution| async move {
                        execution.log(" narrated");
                        Ok(None)
                    },
                )),
            ))
        }
    }

    #[tokio::test]
    async fn progress_failure_overrides_terminal_result() {
        let result = super::run_workflow_guest(Arc::new(FailingHost), &NativeFactory)
            .await
            .expect("guest completes with a data result");
        assert_eq!(
            result.stop_reason,
            crate::units::u038c::types::WorkflowStopReason::Error
        );
        assert_eq!(result.error.as_deref(), Some("host progress failed"));
    }
}
