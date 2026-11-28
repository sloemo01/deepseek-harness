//! Migration unit `u008c`: the native backend of the directory-picker seam —
//! port of `packages/host/directory-picker-native`.
//!
//! Registers the `native` directory-picker capability: one native OS chooser
//! on the host display per pick — macOS a scripted AppKit panel that installs
//! the standard Edit menu before opening `NSOpenPanel`, Linux Zenity with a
//! KDialog fallback, Windows the modern `IFileOpenDialog` conversation run on
//! a dedicated worker with a synthesized Alt press so the dialog activates as
//! foreground even when a background host spawned it.
//!
//! Module map (mirroring the TypeScript sources):
//! - [`native_picker`]: platform tier selection (`native-picker.ts`).
//! - [`runner`]: no-shell command boundary facade for `dsh-util-native-command`.
//! - [`win32_dialog`]: the abort-servicing driver (`win32-dialog.ts`).
//! - [`win32_dialog_host`]: the real worker spawn (`win32-dialog-host.ts`).
//! - [`win32_dialog_worker`]: worker protocol and sequencing (`win32-dialog-worker.ts`).
//! - [`win32_dialog_logic`]: pure COM conversation sequencing (`win32-dialog-logic.ts`).
//! - [`win32_dialog_bindings`]: FFI-backed Win32 bindings (`win32-dialog-bindings.ts`).
//! - [`service`]: the `ctx.directoryPicker` native implementation (`index.ts`).

pub mod native_picker;
pub mod runner;
pub mod service;
pub mod win32_dialog;
pub mod win32_dialog_bindings;
pub mod win32_dialog_host;
pub mod win32_dialog_logic;
pub mod win32_dialog_worker;

pub use native_picker::{
    DIALOG_TITLE as NATIVE_DIALOG_TITLE, DirectoryPickerInternals, PickerError,
    pick_native_directory,
};
pub use runner::{
    NativeCommandError, NativeCommandErrorCode, NativeCommandOutput, NativeCommandRunner,
    WindowVisibility,
};
pub use service::{DirectoryPickerNativeCapability, NativeDirectoryPicker};
pub use win32_dialog::{Win32DialogInternals, pick_win32_directory};
pub use win32_dialog_logic::{
    HRESULT_CANCELLED, Win32DialogBindings, Win32FolderDialog, run_folder_dialog,
};
pub use win32_dialog_worker::{Win32DialogWorkerData, Win32DialogWorkerMessage};
