//! Worker-side half of the Win32 folder dialog protocol, port of
//! `win32-dialog-worker.ts`. The TypeScript child process blocked inside the
//! modal `Show` so the host event loop stayed live, reporting over node's IPC
//! channel; it was a child process (not a thread) so a native fault stayed
//! contained. The Rust port keeps the exact message protocol and the
//! blocking-modal sequencing, while the transport is injectable: production
//! wires it to a dedicated thread (see `win32_dialog_host.rs` for the
//! containment trade-off the integrator may revisit with a helper binary).
//!
//! Protocol: `{kind:'showing',threadId}` right before the blocking call (the
//! driver's abort lever needs the native thread id), then exactly one of
//! `{kind:'done',path}` or `{kind:'error',message}`.

use serde::{Deserialize, Serialize};

use crate::units::u008c::win32_dialog_logic::Win32DialogBindings;
use crate::units::u008c::win32_dialog_logic::run_folder_dialog;

/// The driver-to-worker payload: the dialog title (passed via env in the
/// TypeScript child process; passed directly in the Rust port).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Win32DialogWorkerData {
    pub title: String,
}

/// One notice or outcome posted back to the driver. The serde wire form
/// matches the TypeScript IPC messages exactly: a `kind` tag with the
/// original camelCase field names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Win32DialogWorkerMessage {
    #[serde(rename = "showing")]
    Showing {
        #[serde(rename = "threadId")]
        thread_id: u32,
    },
    #[serde(rename = "done")]
    Done { path: Option<String> },
    #[serde(rename = "error")]
    Error { message: String },
}

/// Run the worker half of one pick against injectable bindings and an
/// injectable posting sink. Mirrors the worker entry's sequencing: the
/// `showing` notice carries the native thread id immediately before `Show`
/// blocks, then exactly one terminal `done`/`error` message follows — on a
/// failure the message is the error's full text (the TypeScript posted
/// `error.stack ?? error.message`).
pub fn run_dialog_worker(
    bindings: &dyn Win32DialogBindings,
    title: &str,
    post: impl Fn(Win32DialogWorkerMessage),
) {
    let showing_post = &post;
    let outcome = run_folder_dialog(bindings, title, move |thread_id| {
        showing_post(Win32DialogWorkerMessage::Showing { thread_id });
    });
    match outcome {
        Ok(path) => post(Win32DialogWorkerMessage::Done { path }),
        Err(message) => post(Win32DialogWorkerMessage::Error { message }),
    }
}

/// Validate the worker entry's configuration, mirroring the TypeScript
/// entry's loud startup failures (`DSH_DIALOG_TITLE is required`).
pub fn validate_worker_title(title: &str) -> Result<(), String> {
    if title.is_empty() {
        return Err("win32-dialog-worker: DSH_DIALOG_TITLE is required".to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u008c::win32_dialog_logic::{Win32DialogBindings, Win32FolderDialog};
    use std::sync::Mutex;

    struct CancellingDialog;
    impl Win32FolderDialog for CancellingDialog {
        fn set_options(&self, _options: u32) -> i32 {
            0
        }
        fn set_title(&self, _title: &str) -> i32 {
            0
        }
        fn show(&self) -> i32 {
            crate::units::u008c::win32_dialog_logic::HRESULT_CANCELLED
        }
        fn result_path(&self) -> (i32, Option<String>) {
            (0, None)
        }
        fn release(&self) {}
    }

    struct Bindings {
        thread_id: u32,
    }
    impl Win32DialogBindings for Bindings {
        fn set_thread_dpi_awareness(&self) {}
        fn co_initialize_sta(&self) -> i32 {
            0
        }
        fn co_uninitialize(&self) {}
        fn create_folder_dialog(&self) -> Result<Box<dyn Win32FolderDialog>, String> {
            Ok(Box::new(CancellingDialog))
        }
        fn current_thread_id(&self) -> u32 {
            self.thread_id
        }
        fn press_alt_for_foreground(&self) {}
    }

    #[test]
    fn worker_posts_showing_then_exactly_one_terminal_message() {
        let messages = Mutex::new(Vec::new());
        run_dialog_worker(&Bindings { thread_id: 77 }, "t", |message| {
            messages.lock().unwrap().push(message);
        });
        let messages = messages.lock().unwrap();
        assert_eq!(
            messages.as_slice(),
            [
                Win32DialogWorkerMessage::Showing { thread_id: 77 },
                Win32DialogWorkerMessage::Done { path: None },
            ]
        );
    }

    #[test]
    fn protocol_wire_form_matches_the_typescript_ipc_messages() {
        let showing =
            serde_json::to_string(&Win32DialogWorkerMessage::Showing { thread_id: 5 }).unwrap();
        assert_eq!(showing, r#"{"kind":"showing","threadId":5}"#);
        let done = serde_json::to_string(&Win32DialogWorkerMessage::Done {
            path: Some("C:\\x".to_string()),
        })
        .unwrap();
        assert_eq!(done, r#"{"kind":"done","path":"C:\\x"}"#);
        let cancel = serde_json::to_string(&Win32DialogWorkerMessage::Done { path: None }).unwrap();
        assert_eq!(cancel, r#"{"kind":"done","path":null}"#);
        let error = serde_json::to_string(&Win32DialogWorkerMessage::Error {
            message: "boom".to_string(),
        })
        .unwrap();
        assert_eq!(error, r#"{"kind":"error","message":"boom"}"#);
    }

    #[test]
    fn empty_title_fails_loud() {
        assert!(validate_worker_title("").is_err());
        assert!(validate_worker_title("x").is_ok());
    }
}
