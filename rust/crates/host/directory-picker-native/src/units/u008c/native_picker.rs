//! Cross-platform native single-directory chooser behind the native backend's
//! capability. Port of `native-picker.ts`: macOS runs the scripted AppKit
//! panel through the system JXA host, Windows delegates to the in-process
//! Win32 dialog driver, and Linux tries Zenity with a KDialog fallback.

use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use crate::units::u008c::runner::{
    NativeCommandError, NativeCommandRunner, SYSTEM_RUNNER, WindowVisibility,
};
use crate::units::u008c::win32_dialog::{Win32DialogInternals, pick_win32_directory};

/// The prompt every native chooser shows.
pub const DIALOG_TITLE: &str = "Select Workspace Directory";

/**
 * macOS panel source, run by the system JXA host (`osascript -l JavaScript`).
 *
 * A native panel resolves Cmd-C/Cmd-V/Cmd-A/Cmd-X as main-menu key equivalents
 * rather than as focused-field behavior, so the script installs that menu
 * before opening `NSOpenPanel`; AppleScript's `choose folder` runs in a helper
 * that has no menu, which leaves every text field of its panel (Go to Folder,
 * Search, Tags) un-pastable. Menu items stay untargeted, so AppKit enables
 * them against the responder chain that owns the panel's field editor. The
 * prompt arrives as argv, never as executable source, and a cancel prints an
 * empty line instead of failing. A cancelled panel still reports its
 * highlighted or current directory in `URLs`, so only an OK response reads
 * the selection. Activation is queued for the modal event loop; requesting it
 * before that loop starts can leave the panel inactive.
 */
pub const MAC_PANEL: &str = r#"
ObjC.import('AppKit');
function run(argv) {
  var app = $.NSApplication.sharedApplication;
  app.setActivationPolicy($.NSApplicationActivationPolicyAccessory);
  var mainMenu = $.NSMenu.alloc.init;
  mainMenu.addItem($.NSMenuItem.alloc.init);
  var editMenu = $.NSMenu.alloc.initWithTitle('Edit');
  var editItem = $.NSMenuItem.alloc.init;
  editItem.submenu = editMenu;
  mainMenu.addItem(editItem);
  editMenu.addItemWithTitleActionKeyEquivalent('Undo', 'undo:', 'z');
  editMenu.addItemWithTitleActionKeyEquivalent('Redo', 'redo:', 'Z');
  editMenu.addItemWithTitleActionKeyEquivalent('Cut', 'cut:', 'x');
  editMenu.addItemWithTitleActionKeyEquivalent('Copy', 'copy:', 'c');
  editMenu.addItemWithTitleActionKeyEquivalent('Paste', 'paste:', 'v');
  editMenu.addItemWithTitleActionKeyEquivalent('Select All', 'selectAll:', 'a');
  app.mainMenu = mainMenu;
  var panel = $.NSOpenPanel.openPanel;
  panel.canChooseFiles = false;
  panel.canChooseDirectories = true;
  panel.canCreateDirectories = true;
  panel.allowsMultipleSelection = false;
  panel.message = argv[0];
  $.NSOperationQueue.mainQueue.addOperationWithBlock(function() {
    app.activateIgnoringOtherApps(true);
  });
  if (panel.runModal !== $.NSModalResponseOK) return '';
  var urls = panel.URLs;
  if (urls.count < 1) return '';
  return ObjC.unwrap(urls.objectAtIndex(0).path);
}"#;

/// Failure of one picker operation. Plain message-carrying error mirroring
/// the TypeScript behavior of surfacing plain `Error`s.
#[derive(Clone, Debug)]
pub struct PickerError {
    pub message: String,
}

impl PickerError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for PickerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for PickerError {}

impl From<NativeCommandError> for PickerError {
    fn from(error: NativeCommandError) -> Self {
        Self::new(error.message)
    }
}

/// Injectable platform facts for deterministic adapter tests.
#[derive(Default)]
pub struct DirectoryPickerInternals {
    /// Overrides the host platform, spelled as node's `process.platform`
    /// (`darwin`, `win32`, `linux`, ...). `None` uses the build target.
    pub platform: Option<&'static str>,
    /// Overrides the native command runner.
    pub run: Option<Arc<dyn NativeCommandRunner>>,
    /// Replaces the in-process Win32 dialog for deterministic tests.
    pub pick_win32_dialog: Option<
        Arc<
            dyn Fn(
                    CancellationToken,
                ) -> std::pin::Pin<
                    Box<
                        dyn std::future::Future<Output = Result<Option<String>, PickerError>>
                            + Send,
                    >,
                > + Send
                + Sync,
        >,
    >,
}

fn output_path(stdout: &str) -> Option<String> {
    let path = stdout.trim_end_matches(['\r', '\n']);
    if path.is_empty() {
        None
    } else {
        Some(path.to_string())
    }
}

/// The current platform spelled as node's `process.platform`.
fn host_platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "darwin"
    } else if cfg!(target_os = "windows") {
        "win32"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "unknown"
    }
}

/// Open the platform directory picker.
///
/// * `signal` — caller/connection lifetime; cancellation terminates the
///   native command.
/// * `internals` — platform and runner hooks for deterministic tests.
///
/// Returns the selected path, or `None` when the user cancels.
pub async fn pick_native_directory(
    signal: &CancellationToken,
    internals: &DirectoryPickerInternals,
) -> Result<Option<String>, PickerError> {
    let platform = internals.platform.unwrap_or_else(|| host_platform());
    let default_runner;
    let run: &dyn NativeCommandRunner = match &internals.run {
        Some(runner) => runner.as_ref(),
        None => {
            default_runner = &SYSTEM_RUNNER;
            default_runner
        }
    };

    if platform == "darwin" {
        let args = vec![
            "-l".to_string(),
            "JavaScript".to_string(),
            "-e".to_string(),
            MAC_PANEL.to_string(),
            DIALOG_TITLE.to_string(),
        ];
        let result = run
            .run("osascript", &args, signal, WindowVisibility::Hidden)
            .await?;
        return Ok(output_path(&result.stdout));
    }

    if platform == "win32" {
        // The koffi-backed IFileOpenDialog equivalent — the modern picker
        // with per-monitor-v2 DPI and abort support. There is no fallback
        // tier: any failure surfaces as-is.
        if let Some(pick) = &internals.pick_win32_dialog {
            return pick(signal.clone()).await;
        }
        return pick_win32_directory(signal.clone(), &Win32DialogInternals::default()).await;
    }

    if platform == "linux" {
        let zenity_args = vec![
            "--file-selection".to_string(),
            "--directory".to_string(),
            format!("--title={DIALOG_TITLE}"),
        ];
        match run
            .run("zenity", &zenity_args, signal, WindowVisibility::Hidden)
            .await
        {
            Ok(result) => return Ok(output_path(&result.stdout)),
            Err(error) => {
                if signal.is_cancelled() {
                    return Err(error.into());
                }
                if error.exit_code() == Some(1) {
                    return Ok(None);
                }
                if !error.is_missing() {
                    return Err(error.into());
                }
            }
        }

        let kdialog_args = vec![
            "--getexistingdirectory".to_string(),
            ".".to_string(),
            "--title".to_string(),
            DIALOG_TITLE.to_string(),
        ];
        match run
            .run("kdialog", &kdialog_args, signal, WindowVisibility::Hidden)
            .await
        {
            Ok(result) => return Ok(output_path(&result.stdout)),
            Err(error) => {
                if signal.is_cancelled() {
                    return Err(error.into());
                }
                if error.exit_code() == Some(1) {
                    return Ok(None);
                }
                if error.is_missing() {
                    return Err(PickerError::new(
                        "no supported native directory picker found (install zenity or kdialog)",
                    ));
                }
                return Err(error.into());
            }
        }
    }

    Err(PickerError::new(format!(
        "native directory picker is unsupported on {platform}"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u008c::runner::{NativeCommandErrorCode, NativeCommandOutput};
    use dsh_prelude::async_trait;
    use std::sync::Mutex;

    struct FakeRunner {
        responses: Mutex<Vec<Result<NativeCommandOutput, NativeCommandError>>>,
        calls: Mutex<Vec<(String, Vec<String>)>>,
    }

    impl FakeRunner {
        fn new(responses: Vec<Result<NativeCommandOutput, NativeCommandError>>) -> Self {
            Self {
                responses: Mutex::new(responses.into_iter().rev().collect()),
                calls: Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait]
    impl NativeCommandRunner for FakeRunner {
        async fn run(
            &self,
            command: &str,
            args: &[String],
            _signal: &CancellationToken,
            _window: WindowVisibility,
        ) -> Result<NativeCommandOutput, NativeCommandError> {
            self.calls
                .lock()
                .unwrap()
                .push((command.to_string(), args.to_vec()));
            self.responses.lock().unwrap().pop().unwrap()
        }
    }

    fn failure(code: NativeCommandErrorCode) -> NativeCommandError {
        NativeCommandError {
            code,
            message: "command failed".to_string(),
            stdout: String::new(),
            stderr: String::new(),
        }
    }

    fn ok(stdout: &str) -> NativeCommandOutput {
        NativeCommandOutput {
            stdout: stdout.to_string(),
            stderr: String::new(),
        }
    }

    #[tokio::test]
    async fn macos_opens_edit_menu_panel_and_maps_empty_answer_to_none() {
        let run = Arc::new(FakeRunner::new(vec![
            Ok(ok("/Users/test/project/\n")),
            Ok(ok("\n")),
        ]));
        let internals = DirectoryPickerInternals {
            platform: Some("darwin"),
            run: Some(run.clone()),
            ..Default::default()
        };
        let signal = CancellationToken::new();
        let picked = pick_native_directory(&signal, &internals).await.unwrap();
        assert_eq!(picked.as_deref(), Some("/Users/test/project/"));

        let calls = run.calls.lock().unwrap();
        let (command, args) = &calls[0];
        assert_eq!(command, "osascript");
        assert_eq!(args[0..3], ["-l", "JavaScript", "-e"]);
        assert!(args[3].contains("addItemWithTitleActionKeyEquivalent('Paste', 'paste:', 'v')"));
        assert!(args[3].contains("canChooseDirectories = true"));
        assert!(args[3].contains("if (panel.runModal !== $.NSModalResponseOK) return '';"));
        assert_eq!(args[4], DIALOG_TITLE);
        drop(calls);

        let cancelled = pick_native_directory(&signal, &internals).await.unwrap();
        assert_eq!(cancelled, None);
    }

    #[tokio::test]
    async fn macos_panel_failure_surfaces_instead_of_reading_as_cancel() {
        let run = Arc::new(FakeRunner::new(vec![Err(failure(
            NativeCommandErrorCode::Exit(1),
        ))]));
        let internals = DirectoryPickerInternals {
            platform: Some("darwin"),
            run: Some(run),
            ..Default::default()
        };
        let error = pick_native_directory(&CancellationToken::new(), &internals)
            .await
            .unwrap_err();
        assert!(error.message.contains("command failed"));
    }

    #[tokio::test]
    async fn linux_zenity_exit_one_is_a_cancel() {
        let run = Arc::new(FakeRunner::new(vec![Err(failure(
            NativeCommandErrorCode::Exit(1),
        ))]));
        let internals = DirectoryPickerInternals {
            platform: Some("linux"),
            run: Some(run.clone()),
            ..Default::default()
        };
        let picked = pick_native_directory(&CancellationToken::new(), &internals)
            .await
            .unwrap();
        assert_eq!(picked, None);
        let calls = run.calls.lock().unwrap();
        assert_eq!(calls[0].0, "zenity");
        assert_eq!(
            calls[0].1,
            [
                "--file-selection",
                "--directory",
                "--title=Select Workspace Directory"
            ]
        );
    }

    #[tokio::test]
    async fn linux_missing_zenity_falls_back_to_kdialog() {
        let run = Arc::new(FakeRunner::new(vec![
            Err(failure(NativeCommandErrorCode::Missing)),
            Ok(ok("/home/test/project\n")),
        ]));
        let internals = DirectoryPickerInternals {
            platform: Some("linux"),
            run: Some(run.clone()),
            ..Default::default()
        };
        let picked = pick_native_directory(&CancellationToken::new(), &internals)
            .await
            .unwrap();
        assert_eq!(picked.as_deref(), Some("/home/test/project"));
        let calls = run.calls.lock().unwrap();
        assert_eq!(calls[1].0, "kdialog");
        assert_eq!(
            calls[1].1,
            [
                "--getexistingdirectory",
                ".",
                "--title",
                "Select Workspace Directory"
            ]
        );
    }

    #[tokio::test]
    async fn linux_missing_both_reports_install_hint() {
        let run = Arc::new(FakeRunner::new(vec![
            Err(failure(NativeCommandErrorCode::Missing)),
            Err(failure(NativeCommandErrorCode::Missing)),
        ]));
        let internals = DirectoryPickerInternals {
            platform: Some("linux"),
            run: Some(run),
            ..Default::default()
        };
        let error = pick_native_directory(&CancellationToken::new(), &internals)
            .await
            .unwrap_err();
        assert_eq!(
            error.message,
            "no supported native directory picker found (install zenity or kdialog)"
        );
    }

    #[tokio::test]
    async fn linux_zenity_real_failure_surfaces_without_fallback() {
        let run = Arc::new(FakeRunner::new(vec![Err(failure(
            NativeCommandErrorCode::Exit(2),
        ))]));
        let internals = DirectoryPickerInternals {
            platform: Some("linux"),
            run: Some(run.clone()),
            ..Default::default()
        };
        let error = pick_native_directory(&CancellationToken::new(), &internals)
            .await
            .unwrap_err();
        assert!(error.message.contains("command failed"));
        assert_eq!(run.calls.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn unsupported_platform_fails_loud() {
        let internals = DirectoryPickerInternals {
            platform: Some("freebsd"),
            ..Default::default()
        };
        let error = pick_native_directory(&CancellationToken::new(), &internals)
            .await
            .unwrap_err();
        assert_eq!(
            error.message,
            "native directory picker is unsupported on freebsd"
        );
    }

    #[tokio::test]
    async fn win32_delegates_to_injected_dialog() {
        let internals = DirectoryPickerInternals {
            platform: Some("win32"),
            pick_win32_dialog: Some(Arc::new(|_signal| {
                Box::pin(async { Ok(Some("C:\\workspace".to_string())) })
            })),
            ..Default::default()
        };
        let picked = pick_native_directory(&CancellationToken::new(), &internals)
            .await
            .unwrap();
        assert_eq!(picked.as_deref(), Some("C:\\workspace"));
    }
}
