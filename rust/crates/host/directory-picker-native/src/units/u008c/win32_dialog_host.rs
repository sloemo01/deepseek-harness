//! Real-process half of the Win32 dialog driver, port of
//! `win32-dialog-host.ts`: spawn the dialog worker and close a dialog
//! thread's windows.
//!
//! Cross-lane facade note: the TypeScript spawned a node child process so a
//! native fault inside the modal COM call stayed contained and never wedged
//! the host. The Rust migration has no shipped helper binary yet, so the
//! default worker below runs the same blocking conversation on a dedicated
//! detached OS thread with the identical message protocol. Consequences,
//! documented for the integrator:
//!
//! * A detached thread never blocks process exit — the same guarantee the
//!   TypeScript driver's `unref()` provided.
//! * `kill()` cannot force-terminate a stuck thread the way node's child
//!   kill could; it reports `false` and the wedged thread simply never
//!   reports. Once a Rust helper binary exists, replace this spawner with a
//!   child-process one to restore the crash-containment tier.

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::units::u008c::win32_dialog_bindings::load_win32_dialog_bindings;
use crate::units::u008c::win32_dialog_worker::{
    Win32DialogWorkerData, Win32DialogWorkerMessage, run_dialog_worker, validate_worker_title,
};

pub use crate::units::u008c::win32_dialog_bindings::close_thread_windows;

/// One event on the driver's view of the worker, mirroring node's child
/// process events: protocol `message`s, a transport `error`, or `exit`
/// before/after reporting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Win32DialogWorkerEvent {
    Message(Win32DialogWorkerMessage),
    Error(String),
    Exit,
}

/// The kill/unref half of the child-process surface the driver drives.
pub trait Win32DialogWorkerHandle: Send {
    /// Force-stop the worker; the abort path's last resort when `WM_CLOSE`
    /// never lands. Returns whether a kill signal was delivered.
    fn kill(&mut self) -> bool;
    /// Release the event-loop reference. Called once the pick settles so a
    /// worker stuck in the native modal call never blocks process exit. The
    /// thread-backed worker is detached by construction, so this is a no-op.
    fn unref(&mut self);
}

/// The full spawned-worker surface: an event stream plus the handle.
pub struct SpawnedWorker {
    pub events: UnboundedReceiver<Win32DialogWorkerEvent>,
    pub handle: Box<dyn Win32DialogWorkerHandle>,
}

struct ThreadWorkerHandle {
    join: Option<std::thread::JoinHandle<()>>,
}

impl Win32DialogWorkerHandle for ThreadWorkerHandle {
    fn kill(&mut self) -> bool {
        // See the module docs: Rust cannot force-terminate a thread. The
        // detached modal conversation is left to the process lifetime exactly
        // as the TypeScript `unref` left a wedged child to it.
        false
    }

    fn unref(&mut self) {
        // Detach: dropping the join handle never blocks on the thread.
        drop(self.join.take());
    }
}

/// Spawn the real dialog worker: a dedicated thread that runs the modal
/// folder conversation and posts the protocol messages into the channel.
///
/// The TypeScript child exited when its event loop drained after posting the
/// terminal message; here the terminal message is the last send, after which
/// the thread ends. A receiver that drops early (the settled driver) mirrors
/// the TS `disconnect → exit(0)` rule: sends fail silently and the thread
/// unwinds without orphaning work.
pub fn spawn_dialog_worker(data: Win32DialogWorkerData) -> SpawnedWorker {
    let (sender, events) = unbounded_channel::<Win32DialogWorkerEvent>();
    let join = std::thread::spawn(move || {
        run_worker_body(data, sender);
    });
    SpawnedWorker {
        events,
        handle: Box::new(ThreadWorkerHandle { join: Some(join) }),
    }
}

fn run_worker_body(data: Win32DialogWorkerData, sender: UnboundedSender<Win32DialogWorkerEvent>) {
    if let Err(message) = validate_worker_title(&data.title) {
        let _ = sender.send(Win32DialogWorkerEvent::Message(
            Win32DialogWorkerMessage::Error { message },
        ));
        return;
    }
    let bindings = match load_win32_dialog_bindings() {
        Ok(bindings) => bindings,
        Err(message) => {
            let _ = sender.send(Win32DialogWorkerEvent::Message(
                Win32DialogWorkerMessage::Error { message },
            ));
            return;
        }
    };
    run_dialog_worker(bindings.as_ref(), &data.title, |message| {
        // A settled driver (or a dead receiver) must not orphan a dialog
        // still on screen; failed sends are the Rust analog of the TS
        // disconnect-exit rule.
        let _ = sender.send(Win32DialogWorkerEvent::Message(message));
    });
}
