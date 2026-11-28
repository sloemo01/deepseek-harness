//! Bounded, escalating process shutdown for long-lived CLI surfaces.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Maximum grace allowed for application-tree disposal before process exit.
pub const PROCESS_SHUTDOWN_TIMEOUT_MS: u64 = 5_000;

pub type BoxedUnitFuture = Pin<Box<dyn Future<Output = Result<(), String>> + Send>>;
pub type DisposeFn = Arc<dyn Fn() -> BoxedUnitFuture + Send + Sync>;
pub type ExitFn = Arc<dyn Fn(i32) + Send + Sync>;

#[derive(Debug)]
struct State {
    pending: bool,
    completed: bool,
    force_exited: bool,
}

/// Process-exit controller shared by normal completion and signal handlers.
/// Normal calls coalesce; a repeated interrupt escalates to immediate exit.
pub struct ProcessShutdown {
    dispose: DisposeFn,
    force_exit: ExitFn,
    complete: ExitFn,
    timeout: Duration,
    state: Arc<Mutex<State>>,
}

impl ProcessShutdown {
    pub fn new(
        dispose: DisposeFn,
        force_exit: ExitFn,
        complete: ExitFn,
        timeout: Duration,
    ) -> Self {
        Self {
            dispose,
            force_exit,
            complete,
            timeout,
            state: Arc::new(Mutex::new(State {
                pending: false,
                completed: false,
                force_exited: false,
            })),
        }
    }

    fn force_exit_once(&self, code: i32) {
        let should_call = {
            let mut state = self.state.lock().expect("process shutdown state poisoned");
            if state.force_exited {
                false
            } else {
                state.force_exited = true;
                true
            }
        };
        if should_call {
            (self.force_exit)(code);
        }
    }

    fn start(&self, code: i32, force_after_dispose: bool) -> bool {
        {
            let mut state = self.state.lock().expect("process shutdown state poisoned");
            if state.pending {
                return false;
            }
            state.pending = true;
        }

        let force_exit = Arc::clone(&self.force_exit);
        let timeout = self.timeout;
        let timeout_state = Arc::clone(&self.state);
        dsh_prelude::tokio::spawn(async move {
            dsh_prelude::tokio::time::sleep(timeout).await;
            let should_call = {
                let mut state = timeout_state
                    .lock()
                    .expect("process shutdown state poisoned");
                if state.force_exited || state.completed {
                    false
                } else {
                    state.force_exited = true;
                    true
                }
            };
            if should_call {
                force_exit(code);
            }
        });

        let dispose = Arc::clone(&self.dispose);
        let this_state = Arc::clone(&self.state);
        let force_exit = Arc::clone(&self.force_exit);
        let complete = Arc::clone(&self.complete);
        dsh_prelude::tokio::spawn(async move {
            let disposal = dispose().await;
            let action = {
                let mut state = this_state.lock().expect("process shutdown state poisoned");
                if state.force_exited || state.completed {
                    None
                } else if disposal.is_err() || force_after_dispose {
                    state.force_exited = true;
                    Some((force_exit, code))
                } else {
                    state.completed = true;
                    Some((complete, code))
                }
            };
            if let Some((callback, code)) = action {
                callback(code);
            }
        });
        true
    }

    /// Start or join graceful disposal before allowing natural completion.
    pub async fn shutdown(&self, code: i32) {
        self.start(code, false);
        // The TypeScript API returns the coalesced disposal promise. Waiting on
        // completion here gives native callers the same backpressure while the
        // timeout remains responsible for escalation in the background.
        loop {
            let done = {
                let state = self.state.lock().expect("process shutdown state poisoned");
                state.completed || state.force_exited
            };
            if done {
                break;
            }
            dsh_prelude::tokio::task::yield_now().await;
        }
    }

    /// Start graceful disposal followed by exit, or force exit immediately
    /// when shutdown is already running.
    pub fn interrupt(&self, code: i32) {
        if !self.start(code, true) {
            self.force_exit_once(code);
        }
    }

    pub fn is_finished(&self) -> bool {
        let state = self.state.lock().expect("process shutdown state poisoned");
        state.completed || state.force_exited
    }
}

/// Convenience constructor matching production defaults. Tests can use
/// `ProcessShutdown::new` with replacement callbacks and timeout.
pub fn create_process_shutdown(dispose: DisposeFn) -> ProcessShutdown {
    ProcessShutdown::new(
        dispose,
        Arc::new(|code| std::process::exit(code)),
        Arc::new(|_code| {
            // Rust has no mutable `process.exitCode`; the launcher integration
            // records the natural completion code and exits after quiescence.
        }),
        Duration::from_millis(PROCESS_SHUTDOWN_TIMEOUT_MS),
    )
}

/// Signal policy used by profile boot.
pub fn exit_code_for_signal(signal: &str) -> Option<i32> {
    match signal {
        "SIGTERM" => Some(0),
        "SIGINT" => Some(130),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signal_codes_are_stable() {
        assert_eq!(exit_code_for_signal("SIGTERM"), Some(0));
        assert_eq!(exit_code_for_signal("SIGINT"), Some(130));
    }
}
