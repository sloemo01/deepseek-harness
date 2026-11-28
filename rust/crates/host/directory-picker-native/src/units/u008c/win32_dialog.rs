//! Driver for the Win32 folder dialog, port of `win32-dialog.ts`: spawns the
//! dialog worker (which blocks inside the modal `Show`), maps its message
//! protocol onto a future, and services aborts by posting `WM_CLOSE` to the
//! dialog thread's windows until the worker reports back. The real
//! process/window surface is injectable so every driver path is testable on
//! any platform.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::units::u008c::native_picker::PickerError;
use crate::units::u008c::win32_dialog_host::{
    SpawnedWorker, Win32DialogWorkerEvent, close_thread_windows as host_close_thread_windows,
    spawn_dialog_worker,
};
use crate::units::u008c::win32_dialog_worker::{Win32DialogWorkerData, Win32DialogWorkerMessage};

/// The dialog title every host shows.
pub const DIALOG_TITLE: &str = "Select Workspace Directory";

/// `WM_CLOSE` re-post cadence while an abort waits for the worker to unwind.
pub const CLOSE_RETRY_MS: u64 = 150;
/// Abort-service attempts before force-terminating the worker.
pub const CLOSE_MAX_ATTEMPTS: u32 = 20;

/// Injectable close-windows surface: posts `WM_CLOSE` to a thread's windows.
pub type CloseThreadWindowsFn =
    Arc<dyn Fn(u32) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>> + Send + Sync>;

/// Injectable worker spawn surface.
pub type SpawnWorkerFn = Arc<dyn Fn(Win32DialogWorkerData) -> SpawnedWorker + Send + Sync>;

/// Injectable process surface for deterministic driver tests.
pub struct Win32DialogInternals {
    /// Replaces the real worker spawn (`win32_dialog_host.rs`).
    pub spawn_worker: Option<SpawnWorkerFn>,
    /// Replaces the real `WM_CLOSE` poster (`win32_dialog_bindings.rs`).
    pub close_thread_windows: Option<CloseThreadWindowsFn>,
    /// Abort-service cadence override so tests never wait wall-clock time.
    pub close_retry_ms: Option<u64>,
}

impl Default for Win32DialogInternals {
    fn default() -> Self {
        Self {
            spawn_worker: None,
            close_thread_windows: None,
            close_retry_ms: None,
        }
    }
}

fn default_close_thread_windows(
    thread_id: u32,
) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>> {
    Box::pin(async move { host_close_thread_windows(thread_id).await })
}

fn aborted_error() -> PickerError {
    PickerError::new("native directory picker aborted")
}

/// Open the modern Win32 folder picker off the calling task.
///
/// * `signal` — caller lifetime; cancellation closes the dialog and errors.
/// * `internals` — worker/window hooks for deterministic tests.
///
/// Returns the selected path, or `None` when the user cancels.
pub async fn pick_win32_directory(
    signal: CancellationToken,
    internals: &Win32DialogInternals,
) -> Result<Option<String>, PickerError> {
    if signal.is_cancelled() {
        return Err(aborted_error());
    }
    let close_retry_ms = internals.close_retry_ms.unwrap_or(CLOSE_RETRY_MS);
    let close_windows_fn: CloseThreadWindowsFn = internals
        .close_thread_windows
        .clone()
        .unwrap_or_else(|| Arc::new(default_close_thread_windows));

    let mut worker = match &internals.spawn_worker {
        Some(spawn) => spawn(Win32DialogWorkerData {
            title: DIALOG_TITLE.to_string(),
        }),
        None => spawn_dialog_worker(Win32DialogWorkerData {
            title: DIALOG_TITLE.to_string(),
        }),
    };

    let mut dialog_thread_id: Option<u32> = None;
    let mut aborting = false;
    let mut close_attempts: u32 = 0;
    // The close ticker is armed only once an abort begins; `interval_at`
    // keeps the first tick one cadence out, matching the TypeScript
    // `setInterval` (whose immediate first close is the explicit post below).
    let mut ticker = tokio::time::interval_at(
        tokio::time::Instant::now() + Duration::from_millis(close_retry_ms),
        Duration::from_millis(close_retry_ms),
    );

    loop {
        tokio::select! {
            event = worker.events.recv() => {
                let Some(event) = event else {
                    // The channel closed without a terminal message: the
                    // worker ended before reporting, the TS `exit` event.
                    worker.handle.unref();
                    return Err(PickerError::new(
                        "win32 folder dialog worker exited before reporting a result",
                    ));
                };
                match event {
                    Win32DialogWorkerEvent::Message(Win32DialogWorkerMessage::Showing { thread_id }) => {
                        dialog_thread_id = Some(thread_id);
                        // An abort that raced ahead of this notice now has a
                        // window to hit.
                        if signal.is_cancelled() {
                            post_close(&close_windows_fn, dialog_thread_id);
                        }
                    }
                    Win32DialogWorkerEvent::Message(Win32DialogWorkerMessage::Done { path }) => {
                        worker.handle.unref();
                        if signal.is_cancelled() {
                            return Err(aborted_error());
                        }
                        return Ok(path);
                    }
                    Win32DialogWorkerEvent::Message(Win32DialogWorkerMessage::Error { message }) => {
                        worker.handle.unref();
                        return Err(PickerError::new(format!(
                            "win32 folder dialog failed: {message}"
                        )));
                    }
                    Win32DialogWorkerEvent::Error(message) => {
                        worker.handle.unref();
                        return Err(PickerError::new(message));
                    }
                    Win32DialogWorkerEvent::Exit => {
                        worker.handle.unref();
                        return Err(PickerError::new(
                            "win32 folder dialog worker exited before reporting a result",
                        ));
                    }
                }
            }
            () = signal.cancelled(), if !aborting => {
                aborting = true;
                service_abort_post(&close_windows_fn, dialog_thread_id);
            }
            _ = ticker.tick(), if aborting => {
                close_attempts += 1;
                if close_attempts > CLOSE_MAX_ATTEMPTS {
                    worker.handle.kill();
                    worker.handle.unref();
                    return Err(PickerError::new(
                        "native directory picker aborted (dialog unresponsive; worker killed)",
                    ));
                }
                service_abort_post(&close_windows_fn, dialog_thread_id);
            }
        }
    }
}

/// One close attempt. Before `showing` there is no window to close; the
/// budget in the driver still runs so a worker that never reports cannot
/// dangle the pick. A rejected close attempt is discarded: the interval
/// retries it and kill is the backstop.
fn post_close(close_windows: &CloseThreadWindowsFn, dialog_thread_id: Option<u32>) {
    let Some(thread_id) = dialog_thread_id else {
        return;
    };
    let future = close_windows(thread_id);
    tokio::spawn(async move {
        let _ = future.await;
    });
}

/// The abort-service entry: post immediately (the first `WM_CLOSE` can race
/// the window's creation), then let the ticker re-post.
fn service_abort_post(close_windows: &CloseThreadWindowsFn, dialog_thread_id: Option<u32>) {
    post_close(close_windows, dialog_thread_id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u008c::win32_dialog_host::Win32DialogWorkerHandle;
    use std::sync::Mutex;
    use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

    struct FakeHandle {
        killed: Arc<Mutex<bool>>,
    }

    impl Win32DialogWorkerHandle for FakeHandle {
        fn kill(&mut self) -> bool {
            *self.killed.lock().unwrap() = true;
            true
        }
        fn unref(&mut self) {}
    }

    /// Build a spawn surface whose worker replays `script` into the channel.
    /// When `hang` is set the sender leaks, simulating a worker stuck in the
    /// modal `Show`; otherwise the sender drops after the script, which the
    /// driver reads as the worker ending.
    fn fake_worker(
        script: Vec<Win32DialogWorkerEvent>,
        hang: bool,
    ) -> (SpawnWorkerFn, Arc<Mutex<bool>>) {
        let killed = Arc::new(Mutex::new(false));
        let killed_spawn = Arc::clone(&killed);
        let spawn: SpawnWorkerFn = Arc::new(move |_data| {
            let (sender, events) = unbounded_channel::<Win32DialogWorkerEvent>();
            for event in &script {
                let _ = sender.send(event.clone());
            }
            if hang {
                std::mem::forget(sender);
            }
            SpawnedWorker {
                events,
                handle: Box::new(FakeHandle {
                    killed: Arc::clone(&killed_spawn),
                }),
            }
        });
        (spawn, killed)
    }

    /// A spawn surface whose worker replays the script but keeps the sender
    /// alive until `release` fires, then posts `done` — the abort race shape.
    fn controllable_worker() -> (SpawnWorkerFn, UnboundedSender<Win32DialogWorkerEvent>) {
        let (control, inbox) = unbounded_channel::<Win32DialogWorkerEvent>();
        let inbox_slot = Arc::new(Mutex::new(Some(inbox)));
        let spawn: SpawnWorkerFn = Arc::new(move |_data| {
            let (sender, events) = unbounded_channel::<Win32DialogWorkerEvent>();
            let mut inbox = inbox_slot
                .lock()
                .unwrap()
                .take()
                .expect("controllable worker spawns once");
            tokio::spawn(async move {
                while let Some(event) = inbox.recv().await {
                    let _ = sender.send(event);
                }
                // Control channel closed: worker exits, sender drops.
            });
            SpawnedWorker {
                events,
                handle: Box::new(FakeHandle {
                    killed: Arc::new(Mutex::new(false)),
                }),
            }
        });
        (spawn, control)
    }

    fn close_recorder() -> (CloseThreadWindowsFn, Arc<Mutex<Vec<u32>>>) {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let calls_clone = Arc::clone(&calls);
        let close: CloseThreadWindowsFn = Arc::new(move |thread_id| {
            let calls = Arc::clone(&calls_clone);
            Box::pin(async move {
                calls.lock().unwrap().push(thread_id);
                Ok(())
            })
        });
        (close, calls)
    }

    fn done_message(path: Option<&str>) -> Win32DialogWorkerEvent {
        Win32DialogWorkerEvent::Message(Win32DialogWorkerMessage::Done {
            path: path.map(str::to_string),
        })
    }

    fn showing_message(thread_id: u32) -> Win32DialogWorkerEvent {
        Win32DialogWorkerEvent::Message(Win32DialogWorkerMessage::Showing { thread_id })
    }

    fn internals_with(spawn: SpawnWorkerFn) -> Win32DialogInternals {
        Win32DialogInternals {
            spawn_worker: Some(spawn),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn selection_resolves_the_path() {
        let (spawn, _killed) = fake_worker(
            vec![showing_message(9), done_message(Some("C:\\ws"))],
            false,
        );
        let path = pick_win32_directory(CancellationToken::new(), &internals_with(spawn))
            .await
            .unwrap();
        assert_eq!(path.as_deref(), Some("C:\\ws"));
    }

    #[tokio::test]
    async fn cancel_resolves_none() {
        let (spawn, _killed) = fake_worker(vec![showing_message(9), done_message(None)], false);
        let path = pick_win32_directory(CancellationToken::new(), &internals_with(spawn))
            .await
            .unwrap();
        assert_eq!(path, None);
    }

    #[tokio::test]
    async fn error_message_is_wrapped() {
        let (spawn, _killed) = fake_worker(
            vec![Win32DialogWorkerEvent::Message(
                Win32DialogWorkerMessage::Error {
                    message: "boom".to_string(),
                },
            )],
            false,
        );
        let error = pick_win32_directory(CancellationToken::new(), &internals_with(spawn))
            .await
            .unwrap_err();
        assert_eq!(error.message, "win32 folder dialog failed: boom");
    }

    #[tokio::test]
    async fn exit_before_reporting_fails() {
        let (spawn, _killed) = fake_worker(vec![Win32DialogWorkerEvent::Exit], false);
        let error = pick_win32_directory(CancellationToken::new(), &internals_with(spawn))
            .await
            .unwrap_err();
        assert_eq!(
            error.message,
            "win32 folder dialog worker exited before reporting a result"
        );
    }

    #[tokio::test]
    async fn ending_without_events_fails_like_an_exit() {
        // The channel closes with no events at all: the TS worker died at spawn.
        let (spawn, _killed) = fake_worker(vec![], false);
        let error = pick_win32_directory(CancellationToken::new(), &internals_with(spawn))
            .await
            .unwrap_err();
        assert_eq!(
            error.message,
            "win32 folder dialog worker exited before reporting a result"
        );
    }

    #[tokio::test]
    async fn abort_before_start_rejects_immediately() {
        let token = CancellationToken::new();
        token.cancel();
        let error = pick_win32_directory(token, &Win32DialogInternals::default())
            .await
            .unwrap_err();
        assert_eq!(error.message, "native directory picker aborted");
    }

    #[tokio::test(start_paused = true)]
    async fn abort_posts_wm_close_until_kill_budget_expires() {
        let (spawn, killed) = fake_worker(vec![showing_message(9)], true);
        let (close, calls) = close_recorder();
        let internals = Win32DialogInternals {
            spawn_worker: Some(spawn),
            close_thread_windows: Some(close),
            close_retry_ms: Some(1),
        };
        let token = CancellationToken::new();
        let join = tokio::spawn({
            let token = token.clone();
            async move { pick_win32_directory(token, &internals).await }
        });
        tokio::task::yield_now().await;
        token.cancel();
        let error = join.await.unwrap().unwrap_err();
        assert_eq!(
            error.message,
            "native directory picker aborted (dialog unresponsive; worker killed)"
        );
        assert!(*killed.lock().unwrap());
        let close_calls = calls.lock().unwrap();
        // The immediate post plus one per cadence tick, bounded by the budget.
        assert!(close_calls.len() >= 2);
        assert!(close_calls.iter().all(|id| *id == 9));
    }

    #[tokio::test]
    async fn done_arriving_during_abort_rejects_aborted() {
        let (spawn, control) = controllable_worker();
        let (close, _calls) = close_recorder();
        let internals = Win32DialogInternals {
            spawn_worker: Some(spawn),
            close_thread_windows: Some(close),
            close_retry_ms: Some(5),
        };
        let token = CancellationToken::new();
        let join = tokio::spawn({
            let token = token.clone();
            async move { pick_win32_directory(token, &internals).await }
        });
        control.send(showing_message(9)).unwrap();
        tokio::task::yield_now().await;
        token.cancel();
        control.send(done_message(Some("C:\\ws"))).unwrap();
        let error = join.await.unwrap().unwrap_err();
        assert_eq!(error.message, "native directory picker aborted");
    }

    #[tokio::test]
    async fn abort_before_showing_still_closes_once_the_window_exists() {
        let (spawn, control) = controllable_worker();
        let (close, calls) = close_recorder();
        let internals = Win32DialogInternals {
            spawn_worker: Some(spawn),
            close_thread_windows: Some(close),
            close_retry_ms: Some(5),
        };
        let token = CancellationToken::new();
        let join = tokio::spawn({
            let token = token.clone();
            async move { pick_win32_directory(token, &internals).await }
        });
        tokio::task::yield_now().await;
        // Abort before the showing notice: no window exists to close yet.
        token.cancel();
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(calls.lock().unwrap().is_empty());
        // The notice arriving late retro-fits a window onto the abort.
        control.send(showing_message(9)).unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(calls.lock().unwrap().contains(&9));
        control.send(done_message(None)).unwrap();
        let error = join.await.unwrap().unwrap_err();
        assert_eq!(error.message, "native directory picker aborted");
    }
}
