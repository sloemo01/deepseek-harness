//! Pure sequencing of the Win32 `IFileOpenDialog` folder-picker COM
//! conversation over injectable platform bindings, so every outcome path
//! (selection, cancellation, HRESULT failure, cleanup ordering) is testable on
//! any platform. Port of `win32-dialog-logic.ts`; the FFI-backed bindings live
//! in `win32_dialog_bindings.rs`, which only a real win32 process ever uses.

/// `HRESULT_FROM_WIN32(ERROR_CANCELLED)`: the user dismissed the dialog.
pub const HRESULT_CANCELLED: i32 = 0x800704c7u32 as i32;

/// `FOS_PICKFOLDERS`: the dialog selects directories, not files.
pub const FOS_PICKFOLDERS: u32 = 0x20;
/// `FOS_FORCEFILESYSTEM`: only results with a filesystem path can be chosen.
pub const FOS_FORCEFILESYSTEM: u32 = 0x40;
/// `FOS_NOCHANGEDIR`: never mutate the process working directory.
pub const FOS_NOCHANGEDIR: u32 = 0x8;

/// One created folder dialog: the vtable calls the sequencing needs.
pub trait Win32FolderDialog {
    /// `IFileDialog::SetOptions` with the `FOS_*` flag union.
    fn set_options(&self, options: u32) -> i32;
    /// `IFileDialog::SetTitle` with the dialog title text.
    fn set_title(&self, title: &str) -> i32;
    /// `IModalWindow::Show` with no owner window; blocks the calling thread
    /// until the user selects or dismisses (`HRESULT_CANCELLED` on dismissal).
    fn show(&self) -> i32;
    /// `IFileDialog::GetResult` + `IShellItem::GetDisplayName(SIGDN_FILESYSPATH)`,
    /// releasing the shell item and freeing the COM string.
    fn result_path(&self) -> (i32, Option<String>);
    /// Release the dialog's COM reference.
    fn release(&self);
}

/// The thread-level native surface the dialog sequencing runs against.
pub trait Win32DialogBindings {
    /**
     * Opt the calling thread into the best supported DPI awareness
     * (per-monitor-v2, then per-monitor, then system-aware), checking each
     * call's result. Best-effort on purpose: a host accepting none of them
     * (or lacking the API, pre-1607) still shows the modern dialog — possibly
     * blurry above 100 % scaling — because a cosmetic degradation must not
     * cost the tier.
     */
    fn set_thread_dpi_awareness(&self);
    /// `CoInitializeEx(COINIT_APARTMENTTHREADED)` on the calling thread.
    /// `S_FALSE` re-entry is still a success.
    fn co_initialize_sta(&self) -> i32;
    /// `CoUninitialize` on the calling thread — COM requires one pairing call
    /// for every successful (including `S_FALSE`) `CoInitializeEx`, even on a
    /// thread that exits right after the conversation.
    fn co_uninitialize(&self);
    /// `CoCreateInstance(CLSID_FileOpenDialog)`; errors when creation fails.
    fn create_folder_dialog(&self) -> Result<Box<dyn Win32FolderDialog>, String>;
    /// `GetCurrentThreadId` — the native id a driver needs to close this
    /// thread's windows from outside.
    fn current_thread_id(&self) -> u32;
    /**
     * Make the dialog that `Show` is about to create able to take the
     * foreground. Windows grants activation only to the foreground process,
     * to a process it started, or to a process that received recent input; a
     * worker spawned by a background host (the web GUI server) qualifies for
     * none, so the dialog would open behind every other window. Synthesizing
     * one Alt press (down, then up) through `keybd_event` counts this process
     * as the most recent input owner — a community-documented technique with
     * no documented contract. Call immediately before `Show`. When the
     * process already holds foreground rights (a console-launched CLI), the
     * press is inert, but the focused window still receives the lone Alt and
     * may briefly highlight its menu bar before the dialog activates.
     */
    fn press_alt_for_foreground(&self);
}

/// Throw when an HRESULT signals failure.
fn check(hr: i32, what: &str) -> Result<(), String> {
    if hr < 0 {
        return Err(format!(
            "{what} failed: HRESULT 0x{:x}",
            (hr as u32) // >>> 0 unsigned view of the HRESULT bits
        ));
    }
    Ok(())
}

/// Run one modal folder-picker conversation on the calling thread: DPI
/// opt-in, STA init, dialog creation, `Show`, and result extraction,
/// releasing the dialog on every path.
///
/// * `bindings` — the native surface (FFI-backed in production, fakes in tests).
/// * `title` — the dialog title text.
/// * `on_showing` — called with the native thread id immediately before the
///   blocking `Show`, so a driver on another thread can close the dialog.
///
/// Returns the selected filesystem path, or `None` when the user cancels.
pub fn run_folder_dialog(
    bindings: &dyn Win32DialogBindings,
    title: &str,
    on_showing: impl FnOnce(u32),
) -> Result<Option<String>, String> {
    bindings.set_thread_dpi_awareness();
    check(bindings.co_initialize_sta(), "CoInitializeEx")?;
    // From here the apartment is initialized (S_OK or S_FALSE) and must be
    // uninitialized exactly once on every path.
    let result = run_dialog_initialized(bindings, title, on_showing);
    bindings.co_uninitialize();
    result
}

fn run_dialog_initialized(
    bindings: &dyn Win32DialogBindings,
    title: &str,
    on_showing: impl FnOnce(u32),
) -> Result<Option<String>, String> {
    let dialog = bindings.create_folder_dialog()?;
    let result = run_dialog_conversation(bindings, dialog.as_ref(), title, on_showing);
    dialog.release();
    result
}

fn run_dialog_conversation(
    bindings: &dyn Win32DialogBindings,
    dialog: &dyn Win32FolderDialog,
    title: &str,
    on_showing: impl FnOnce(u32),
) -> Result<Option<String>, String> {
    check(
        dialog.set_options(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR),
        "SetOptions",
    )?;
    check(dialog.set_title(title), "SetTitle")?;
    on_showing(bindings.current_thread_id());
    bindings.press_alt_for_foreground();
    let shown = dialog.show();
    if shown == HRESULT_CANCELLED {
        return Ok(None);
    }
    check(shown, "Show")?;
    let (hr, path) = dialog.result_path();
    check(hr, "GetResult")?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    const E_FAIL: i32 = 0x80004005u32 as i32;
    const S_OK: i32 = 0;

    type Log = Arc<Mutex<Vec<String>>>;

    struct FakeDialog {
        show_hr: i32,
        result: (i32, Option<String>),
        log: Log,
    }

    impl Win32FolderDialog for FakeDialog {
        fn set_options(&self, options: u32) -> i32 {
            self.log
                .lock()
                .unwrap()
                .push(format!("setOptions:{options}"));
            S_OK
        }
        fn set_title(&self, title: &str) -> i32 {
            self.log.lock().unwrap().push(format!("setTitle:{title}"));
            S_OK
        }
        fn show(&self) -> i32 {
            self.log.lock().unwrap().push("show".to_string());
            self.show_hr
        }
        fn result_path(&self) -> (i32, Option<String>) {
            self.log.lock().unwrap().push("resultPath".to_string());
            self.result.clone()
        }
        fn release(&self) {
            self.log.lock().unwrap().push("release".to_string());
        }
    }

    struct FakeBindings {
        log: Log,
        show_hr: i32,
        result: (i32, Option<String>),
        co_init_hr: i32,
        thread_id: u32,
    }

    impl FakeBindings {
        fn new(show_hr: i32, result: (i32, Option<String>)) -> (Self, Log) {
            let log: Log = Arc::new(Mutex::new(Vec::new()));
            (
                Self {
                    log: Arc::clone(&log),
                    show_hr,
                    result,
                    co_init_hr: S_OK,
                    thread_id: 4242,
                },
                log,
            )
        }
    }

    impl Win32DialogBindings for FakeBindings {
        fn set_thread_dpi_awareness(&self) {
            self.log.lock().unwrap().push("dpi".to_string());
        }
        fn co_initialize_sta(&self) -> i32 {
            self.log.lock().unwrap().push("coInit".to_string());
            self.co_init_hr
        }
        fn co_uninitialize(&self) {
            self.log.lock().unwrap().push("coUninit".to_string());
        }
        fn create_folder_dialog(&self) -> Result<Box<dyn Win32FolderDialog>, String> {
            self.log.lock().unwrap().push("create".to_string());
            Ok(Box::new(FakeDialog {
                show_hr: self.show_hr,
                result: self.result.clone(),
                log: Arc::clone(&self.log),
            }))
        }
        fn current_thread_id(&self) -> u32 {
            self.thread_id
        }
        fn press_alt_for_foreground(&self) {
            self.log.lock().unwrap().push("alt".to_string());
        }
    }

    #[test]
    fn cancelled_show_returns_none_and_releases_in_order() {
        let (bindings, log) =
            FakeBindings::new(HRESULT_CANCELLED, (S_OK, Some("C:\\unused".to_string())));
        let mut shown_at = None;
        let path = run_folder_dialog(&bindings, "Pick a folder", |thread| {
            shown_at = Some(thread);
        })
        .unwrap();
        assert_eq!(path, None);
        assert_eq!(shown_at, Some(4242));
        assert_eq!(
            log.lock().unwrap().as_slice(),
            [
                "dpi",
                "coInit",
                "create",
                &format!(
                    "setOptions:{}",
                    FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR
                ),
                "setTitle:Pick a folder",
                "alt",
                "show",
                "release",
                "coUninit",
            ]
        );
    }

    #[test]
    fn selection_extracts_the_result_path() {
        let (bindings, log) = FakeBindings::new(S_OK, (S_OK, Some("C:\\picked".to_string())));
        let path = run_folder_dialog(&bindings, "t", |_| {}).unwrap();
        assert_eq!(path.as_deref(), Some("C:\\picked"));
        let events = log.lock().unwrap();
        assert!(events.contains(&"resultPath".to_string()));
        // The release pairs the creation even on success, and uninit pairs init.
        assert_eq!(events.last().unwrap(), "coUninit");
        let release = events.iter().position(|e| e == "release").unwrap();
        let uninit = events.iter().position(|e| e == "coUninit").unwrap();
        assert!(release < uninit);
    }

    #[test]
    fn hresult_failure_names_the_call_and_still_releases() {
        let (bindings, log) = FakeBindings::new(E_FAIL, (S_OK, None));
        let error = run_folder_dialog(&bindings, "t", |_| {}).unwrap_err();
        assert_eq!(error, "Show failed: HRESULT 0x80004005");
        let events = log.lock().unwrap();
        assert!(events.contains(&"release".to_string()));
        assert_eq!(events.last().unwrap(), "coUninit");
    }

    #[test]
    fn co_initialize_failure_skips_the_conversation() {
        let (mut bindings, log) = FakeBindings::new(S_OK, (S_OK, Some("C:\\x".to_string())));
        bindings.co_init_hr = E_FAIL;
        let error = run_folder_dialog(&bindings, "t", |_| {}).unwrap_err();
        assert_eq!(error, "CoInitializeEx failed: HRESULT 0x80004005");
        assert_eq!(log.lock().unwrap().as_slice(), ["dpi", "coInit"]);
    }
}
