//! Failure containment and shutdown coordination for the Inspector Worker.
//!
//! Port of `host/bridge/lifecycle.ts`. The Node `Worker` sits behind the narrow
//! [`InspectorWorkerHandle`] async facade so the exact lifecycle state machine —
//! readiness racing failure/exit/timeout, unexpected-exit containment, graceful
//! shutdown with forced termination — is platform-neutral and testable.

use std::sync::{Arc, Mutex};

use dsh_prelude::async_trait;
use dsh_prelude::serde_json::Value;

use crate::units::u046b::control::{InspectorWorkerControl, parse_inspector_worker_control};

/// Narrow worker-process seam mirroring the Node `worker_threads.Worker` surface
/// consumed by the lifecycle.
#[async_trait]
pub trait InspectorWorkerHandle: Send + Sync {
    /// Register a runtime error observer. Errors are sticky: the first failure wins.
    fn on_error(&self, listener: Box<dyn Fn(String) + Send + Sync>);

    /// Register a one-shot exit observer receiving the process exit code.
    fn once_exit(&self, listener: Box<dyn FnOnce(i32) + Send + Sync>);

    /// Register a control-message observer, returning its registration index.
    fn on_message(&self, listener: Box<dyn Fn(&Value) + Send + Sync>) -> usize;

    /// Detach one control-message observer.
    fn off_message(&self, registration: usize);

    /// Post one Host control message to the Worker.
    fn post_message(&self, message: Value);

    /// Forcibly terminate the Worker.
    async fn terminate(&self);
}

/// Narrow timer seam for readiness and shutdown deadlines.
#[async_trait]
pub trait LifecycleTimer: Send + Sync {
    /// Resolve after `ms` milliseconds.
    async fn sleep(&self, ms: u64);
}

struct Shared {
    failure: Mutex<Option<String>>,
    exit_code: Mutex<Option<i32>>,
    running: Mutex<bool>,
    expected_exit: Mutex<bool>,
    notified: Mutex<bool>,
    on_unexpected_exit: Mutex<Option<Box<dyn Fn(String) + Send + Sync>>>,
}

/// Tracks Worker termination without removing the listener that contains runtime errors.
pub struct InspectorWorkerLifecycle {
    worker: Arc<dyn InspectorWorkerHandle>,
    timer: Arc<dyn LifecycleTimer>,
    shared: Arc<Shared>,
}

impl InspectorWorkerLifecycle {
    pub fn new(worker: Arc<dyn InspectorWorkerHandle>, timer: Arc<dyn LifecycleTimer>) -> Self {
        let shared = Arc::new(Shared {
            failure: Mutex::new(None),
            exit_code: Mutex::new(None),
            running: Mutex::new(false),
            expected_exit: Mutex::new(false),
            notified: Mutex::new(false),
            on_unexpected_exit: Mutex::new(None),
        });
        let failure_shared = Arc::clone(&shared);
        worker.on_error(Box::new(move |error| {
            {
                let mut failure = failure_shared
                    .failure
                    .lock()
                    .expect("lifecycle lock poisoned");
                if failure.is_none() {
                    *failure = Some(error);
                }
            }
            notify_unexpected_exit(&failure_shared);
        }));
        let exit_shared = Arc::clone(&shared);
        worker.once_exit(Box::new(move |code| {
            *exit_shared
                .exit_code
                .lock()
                .expect("lifecycle lock poisoned") = Some(code);
            notify_unexpected_exit(&exit_shared);
        }));
        Self {
            worker,
            timer,
            shared,
        }
    }

    /// Worker exit code once its `exit` event has fired.
    pub fn exit_code(&self) -> Option<i32> {
        *self
            .shared
            .exit_code
            .lock()
            .expect("lifecycle lock poisoned")
    }

    /// Begin reporting an unexpected runtime exit through one contained callback.
    pub fn mark_running(&self, listener: Box<dyn Fn(String) + Send + Sync>) {
        *self.shared.running.lock().expect("lifecycle lock poisoned") = true;
        *self
            .shared
            .on_unexpected_exit
            .lock()
            .expect("lifecycle lock poisoned") = Some(listener);
        notify_unexpected_exit(&self.shared);
    }

    /// Mark subsequent Worker termination as owner-requested.
    pub fn expect_exit(&self) {
        *self
            .shared
            .expected_exit
            .lock()
            .expect("lifecycle lock poisoned") = true;
    }

    /// Terminate the Worker during failed initialization.
    pub async fn terminate(&self) {
        self.expect_exit();
        if self.exit_code().is_none() {
            self.worker.terminate().await;
        }
    }

    /// Request graceful shutdown and terminate after the deadline.
    pub async fn stop(&self, timeout_ms: u64) -> Result<(), String> {
        self.expect_exit();
        if self.exit_code().is_some() {
            return Ok(());
        }
        self.worker
            .post_message(dsh_prelude::serde_json::json!({ "type": "shutdown" }));
        // Race exit against the deadline: whichever settles first wins. The timer
        // seam is the integration point for the host runtime's clock.
        self.timer.sleep(timeout_ms).await;
        if self.exit_code().is_some() {
            return Ok(());
        }
        self.worker.terminate().await;
        Err(format!(
            "inspector Worker did not stop within {timeout_ms}ms and was terminated"
        ))
    }

    /// Wait for the validated ready frame while also observing startup failure and exit.
    pub async fn wait_for_ready(&self, timeout_ms: u64) -> Result<ReadyWorkerControl, String> {
        let (sender, mut receiver) = dsh_prelude::tokio::sync::mpsc::unbounded_channel();
        let registration = self.worker.on_message(Box::new(move |value| {
            let _ = sender.send(value.clone());
        }));
        let timer = Arc::clone(&self.timer);
        let timeout = dsh_prelude::tokio::spawn(async move {
            timer.sleep(timeout_ms).await;
        });
        let result = loop {
            if let Some(failure) = self
                .shared
                .failure
                .lock()
                .expect("lifecycle lock poisoned")
                .clone()
            {
                break Err(failure);
            }
            if let Some(code) = self.exit_code() {
                break Err(format!(
                    "inspector Worker exited before readiness (code {code})"
                ));
            }
            if timeout.is_finished() {
                break Err(format!(
                    "inspector Worker did not become ready within {timeout_ms}ms"
                ));
            }
            let value = match dsh_prelude::tokio::time::timeout(
                std::time::Duration::from_millis(1),
                receiver.recv(),
            )
            .await
            {
                Ok(Some(value)) => value,
                Ok(None) => break Err("inspector Worker control channel closed".to_owned()),
                Err(_) => continue,
            };
            match parse_inspector_worker_control(&value) {
                Err(error) => break Err(error),
                Ok(InspectorWorkerControl::Ready {
                    host,
                    port,
                    target_id,
                }) => {
                    break Ok(ReadyWorkerControl {
                        host,
                        port,
                        target_id,
                    });
                }
                Ok(InspectorWorkerControl::Failure { message }) => {
                    break Err(format!("inspector Worker failed: {message}"));
                }
                Ok(InspectorWorkerControl::Stopped) => {}
            }
        };
        self.worker.off_message(registration);
        timeout.abort();
        result
    }
}

/// Validated Worker endpoint fields from the ready control message.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReadyWorkerControl {
    pub host: String,
    pub port: u64,
    pub target_id: String,
}

fn notify_unexpected_exit(shared: &Arc<Shared>) {
    let running = *shared.running.lock().expect("lifecycle lock poisoned");
    let expected = *shared
        .expected_exit
        .lock()
        .expect("lifecycle lock poisoned");
    let notified = *shared.notified.lock().expect("lifecycle lock poisoned");
    let exit_code = *shared.exit_code.lock().expect("lifecycle lock poisoned");
    if !running || expected || notified || exit_code.is_none() {
        return;
    }
    *shared.notified.lock().expect("lifecycle lock poisoned") = true;
    let failure = shared
        .failure
        .lock()
        .expect("lifecycle lock poisoned")
        .clone();
    let error = failure.unwrap_or_else(|| {
        format!(
            "inspector Worker exited unexpectedly with code {}",
            exit_code.unwrap_or_default()
        )
    });
    if let Some(listener) = shared
        .on_unexpected_exit
        .lock()
        .expect("lifecycle lock poisoned")
        .as_ref()
    {
        listener(error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    struct MockWorker {
        messages: StdMutex<Vec<Value>>,
        terminated: StdMutex<bool>,
        message_listeners: StdMutex<Vec<(usize, Box<dyn Fn(&Value) + Send + Sync>)>>,
        next_registration: StdMutex<usize>,
    }

    impl MockWorker {
        fn new() -> Self {
            Self {
                messages: StdMutex::new(Vec::new()),
                terminated: StdMutex::new(false),
                message_listeners: StdMutex::new(Vec::new()),
                next_registration: StdMutex::new(0),
            }
        }

        fn emit(&self, value: Value) {
            for (_, listener) in self.message_listeners.lock().unwrap().iter() {
                listener(&value);
            }
        }
    }

    #[async_trait]
    impl InspectorWorkerHandle for MockWorker {
        fn on_error(&self, _listener: Box<dyn Fn(String) + Send + Sync>) {}

        fn once_exit(&self, _listener: Box<dyn FnOnce(i32) + Send + Sync>) {}

        fn on_message(&self, listener: Box<dyn Fn(&Value) + Send + Sync>) -> usize {
            let mut next = self.next_registration.lock().unwrap();
            *next += 1;
            self.message_listeners
                .lock()
                .unwrap()
                .push((*next, listener));
            *next
        }

        fn off_message(&self, registration: usize) {
            self.message_listeners
                .lock()
                .unwrap()
                .retain(|(index, _)| *index != registration);
        }

        fn post_message(&self, message: Value) {
            self.messages.lock().unwrap().push(message);
        }

        async fn terminate(&self) {
            *self.terminated.lock().unwrap() = true;
        }
    }

    struct InstantTimer;

    #[async_trait]
    impl LifecycleTimer for InstantTimer {
        async fn sleep(&self, _ms: u64) {}
    }

    #[test]
    fn unexpected_exit_is_reported_once_with_exit_code() {
        let worker = Arc::new(MockWorker::new());
        let lifecycle = InspectorWorkerLifecycle::new(worker, Arc::new(InstantTimer));
        let errors = Arc::new(StdMutex::new(Vec::new()));
        let collected = Arc::clone(&errors);
        lifecycle.mark_running(Box::new(move |error| {
            collected.lock().unwrap().push(error);
        }));
        *lifecycle.shared.exit_code.lock().unwrap() = Some(1);
        notify_unexpected_exit(&lifecycle.shared);
        notify_unexpected_exit(&lifecycle.shared);
        assert_eq!(
            errors.lock().unwrap().as_slice(),
            &["inspector Worker exited unexpectedly with code 1".to_owned()]
        );
    }

    #[test]
    fn expected_exit_is_not_reported() {
        let worker = Arc::new(MockWorker::new());
        let lifecycle = InspectorWorkerLifecycle::new(worker, Arc::new(InstantTimer));
        let errors = Arc::new(StdMutex::new(Vec::new()));
        let collected = Arc::clone(&errors);
        lifecycle.mark_running(Box::new(move |error| {
            collected.lock().unwrap().push(error);
        }));
        lifecycle.expect_exit();
        *lifecycle.shared.exit_code.lock().unwrap() = Some(1);
        notify_unexpected_exit(&lifecycle.shared);
        assert!(errors.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn stop_posts_shutdown_and_reports_forced_termination() {
        let worker = Arc::new(MockWorker::new());
        let lifecycle = InspectorWorkerLifecycle::new(worker.clone(), Arc::new(InstantTimer));
        let error = lifecycle.stop(500).await.unwrap_err();
        assert_eq!(
            error,
            "inspector Worker did not stop within 500ms and was terminated"
        );
        assert_eq!(
            worker.messages.lock().unwrap().as_slice(),
            &[dsh_prelude::serde_json::json!({ "type": "shutdown" })]
        );
        assert!(*worker.terminated.lock().unwrap());
    }

    #[tokio::test]
    async fn wait_for_ready_resolves_ready_identity() {
        let worker = Arc::new(MockWorker::new());
        let lifecycle = InspectorWorkerLifecycle::new(worker.clone(), Arc::new(InstantTimer));
        let emitter = dsh_prelude::tokio::spawn({
            let worker = worker.clone();
            async move {
                dsh_prelude::tokio::task::yield_now().await;
                worker.emit(dsh_prelude::serde_json::json!({
                    "type": "ready",
                    "host": "127.0.0.1",
                    "port": 9230,
                    "targetId": "target-1"
                }));
            }
        });
        let ready = lifecycle.wait_for_ready(1_000).await.unwrap();
        assert_eq!(ready.host, "127.0.0.1");
        assert_eq!(ready.port, 9230);
        assert_eq!(ready.target_id, "target-1");
        emitter.abort();
    }

    #[tokio::test]
    async fn wait_for_ready_rejects_worker_failure_messages() {
        let worker = Arc::new(MockWorker::new());
        let lifecycle = InspectorWorkerLifecycle::new(worker.clone(), Arc::new(InstantTimer));
        let emitter = dsh_prelude::tokio::spawn({
            let worker = worker.clone();
            async move {
                dsh_prelude::tokio::task::yield_now().await;
                worker.emit(dsh_prelude::serde_json::json!({
                    "type": "failure",
                    "message": "bind failed"
                }));
            }
        });
        assert_eq!(
            lifecycle.wait_for_ready(1_000).await.unwrap_err(),
            "inspector Worker failed: bind failed"
        );
        emitter.abort();
    }
}
