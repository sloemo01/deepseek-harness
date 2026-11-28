//! FFI-backed Win32 bindings for the folder dialog: the COM vtable calls
//! behind [`Win32DialogBindings`] plus the cross-thread window closer the
//! driver uses to service aborts. Port of `win32-dialog-bindings.ts` — where
//! the TypeScript original loads `koffi` lazily and calls through vtable slot
//! offsets, the Rust port declares the same frozen Windows ABI directly. All
//! COM vtable slots, GUIDs, `FOS_*` and `SIGDN_FILESYSPATH` values are frozen
//! Windows ABI since Vista.
//!
//! The module compiles on every platform; the real bindings only exist under
//! `cfg(windows)`, and non-Windows callers receive the same failure shape the
//! TypeScript produced on POSIX (an ole32 load failure).

use crate::units::u008c::win32_dialog_logic::Win32DialogBindings;

/// `HRESULT_FROM_WIN32`-style failure message matching the TS/koffi surface.
#[cfg(not(windows))]
const UNAVAILABLE: &str = "ole32.dll: win32 dialog bindings are unavailable on this platform";

/// Load the dialog bindings for this thread.
///
/// On Windows this performs no loading beyond what the loader already did —
/// the FFI declarations are direct — while on every other platform it fails
/// the way the TypeScript koffi load of `ole32.dll` failed on POSIX.
pub fn load_win32_dialog_bindings() -> Result<Box<dyn Win32DialogBindings>, String> {
    #[cfg(windows)]
    {
        Ok(Box::new(imp::Bindings))
    }
    #[cfg(not(windows))]
    {
        Err(UNAVAILABLE.to_string())
    }
}

/// Post `WM_CLOSE` to every window of a native thread — the driver's abort
/// lever against the worker blocked inside `Show`, after which `Show` returns
/// `HRESULT_CANCELLED` and the worker unwinds normally.
///
/// * `thread_id` — the dialog thread's native id (from the `showing` notice).
pub async fn close_thread_windows(thread_id: u32) -> Result<(), String> {
    #[cfg(windows)]
    {
        imp::close_thread_windows(thread_id)
    }
    #[cfg(not(windows))]
    {
        let _ = thread_id;
        Err(UNAVAILABLE.to_string())
    }
}

#[cfg(windows)]
mod imp {
    //! Raw `ole32`/`user32`/`kernel32` FFI. The dialog object is a COM
    //! interface pointer whose first word is the vtable pointer; methods are
    //! called through the same slot offsets the TypeScript koffi layer used.

    use super::super::win32_dialog_logic::{Win32DialogBindings, Win32FolderDialog};
    use std::ffi::c_void;

    const COINIT_APARTMENTTHREADED: u32 = 0x2;
    const CLSCTX_INPROC_SERVER: u32 = 0x1;
    const SIGDN_FILESYSPATH: i32 = 0x80058000u32 as i32;
    /// Thread DPI awareness contexts, best first: per-monitor-v2 (Windows 10
    /// 1703+), per-monitor (1607+), then system-aware.
    /// `SetThreadDpiAwarenessContext` returns NULL for an unsupported context
    /// instead of throwing, so the caller cascades to the best one the host
    /// accepts; DPI stays a cosmetic best-effort.
    const DPI_AWARENESS_CONTEXTS: [isize; 3] = [-4, -3, -2];
    const WM_CLOSE: u32 = 0x10;
    /// `VK_MENU`: the synthesized Alt press's virtual key.
    const VK_MENU: u8 = 0x12;
    /// `KEYEVENTF_KEYUP`: the synthesized Alt press's release flag.
    const KEYEVENTF_KEYUP: u32 = 0x2;

    /// IFileOpenDialog vtable slots (IUnknown 0-2, IModalWindow 3, IFileDialog 4+).
    const SLOT_RELEASE: usize = 2;
    const SLOT_SHOW: usize = 3;
    const SLOT_SET_OPTIONS: usize = 9;
    const SLOT_SET_TITLE: usize = 17;
    const SLOT_GET_RESULT: usize = 20;
    /// IShellItem vtable slot for `GetDisplayName`.
    const SLOT_GET_DISPLAY_NAME: usize = 5;

    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> i32;
        fn CoUninitialize();
        fn CoCreateInstance(
            clsid: *const c_void,
            outer: *mut c_void,
            clsctx: u32,
            iid: *const c_void,
            out: *mut *mut c_void,
        ) -> i32;
        fn CoTaskMemFree(pv: *mut c_void);
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThreadId() -> u32;
        fn LoadLibraryW(name: *const u16) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const i8) -> *mut c_void;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn keybd_event(vk: u8, scan: u8, flags: u32, extra: usize);
        fn EnumThreadWindows(
            thread: u32,
            callback: unsafe extern "system" fn(*mut c_void, isize) -> i32,
            lparam: isize,
        ) -> i32;
        fn PostMessageW(hwnd: *mut c_void, message: u32, wparam: usize, lparam: isize) -> i32;
    }

    type SetThreadDpiAwarenessContextFn = unsafe extern "system" fn(isize) -> isize;

    /// Encode a canonical GUID string as its 16 little-endian bytes — the
    /// in-memory layout CoCreateInstance expects.
    fn guid_bytes(text: &str) -> [u8; 16] {
        let hex: String = text.chars().filter(|c| *c != '-').collect();
        let raw: Vec<u8> = (0..16)
            .map(|index| u8::from_str_radix(&hex[index * 2..index * 2 + 2], 16).unwrap())
            .collect();
        let mut bytes = [0u8; 16];
        // The first three fields are little-endian u32/u16/u16; the rest is verbatim.
        bytes[0] = raw[3];
        bytes[1] = raw[2];
        bytes[2] = raw[1];
        bytes[3] = raw[0];
        bytes[4] = raw[5];
        bytes[5] = raw[4];
        bytes[6] = raw[7];
        bytes[7] = raw[6];
        bytes[8..].copy_from_slice(&raw[8..]);
        bytes
    }

    fn clsid_file_open_dialog() -> [u8; 16] {
        guid_bytes("dc1c5a9c-e88a-4dde-a5a1-60f82a20aef7")
    }

    fn iid_ifile_open_dialog() -> [u8; 16] {
        guid_bytes("d57c7288-d4ad-4768-be02-9d969532d960")
    }

    /// Read the vtable entry at `slot` of COM object `object`.
    ///
    /// # Safety
    /// `object` must be a live COM interface pointer; `slot` must index a
    /// method with a signature matching the caller's transmute target.
    unsafe fn vtable_entry(object: *mut c_void, slot: usize) -> *mut c_void {
        let vtable = unsafe { *(object as *const *const *mut c_void) };
        unsafe { *vtable.add(slot) }
    }

    /// `SetThreadDpiAwarenessContext` must be resolved dynamically: a static
    /// import would refuse to load the whole binary on pre-1607 Windows,
    /// where the TypeScript koffi lookup simply failed and the dialog still
    /// opened (blurry above 100 % scaling, but modern).
    fn set_thread_dpi_awareness_context() -> Option<SetThreadDpiAwarenessContextFn> {
        let wide: Vec<u16> = "user32.dll\0".encode_utf16().collect();
        let module = unsafe { LoadLibraryW(wide.as_ptr()) };
        if module.is_null() {
            return None;
        }
        let symbol = unsafe { GetProcAddress(module, c"SetThreadDpiAwarenessContext".as_ptr()) };
        if symbol.is_null() {
            return None;
        }
        Some(unsafe { std::mem::transmute::<*mut c_void, SetThreadDpiAwarenessContextFn>(symbol) })
    }

    pub struct Bindings;

    impl Win32DialogBindings for Bindings {
        fn set_thread_dpi_awareness(&self) {
            let Some(set_context) = set_thread_dpi_awareness_context() else {
                // Symbol absent (pre-1607 Windows): no per-thread DPI control
                // exists. Proceed anyway — the cost is a blurry dialog above
                // 100 % scaling on museum hosts, and the modern picker still
                // beats dropping to the legacy 5.1 tree over a cosmetic concern.
                return;
            };
            for context in DPI_AWARENESS_CONTEXTS {
                if unsafe { set_context(context) } != 0 {
                    return;
                }
            }
            // Unreachable in practice (SYSTEM_AWARE is accepted wherever the
            // symbol exists); if a host ever refuses everything, the dialog
            // still works — just without a DPI opt-in.
        }

        fn co_initialize_sta(&self) -> i32 {
            unsafe { CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED) }
        }

        fn co_uninitialize(&self) {
            unsafe { CoUninitialize() }
        }

        fn current_thread_id(&self) -> u32 {
            unsafe { GetCurrentThreadId() }
        }

        fn press_alt_for_foreground(&self) {
            unsafe {
                keybd_event(VK_MENU, 0, 0, 0);
                keybd_event(VK_MENU, 0, KEYEVENTF_KEYUP, 0);
            }
        }

        fn create_folder_dialog(&self) -> Result<Box<dyn Win32FolderDialog>, String> {
            let clsid = clsid_file_open_dialog();
            let iid = iid_ifile_open_dialog();
            let mut out: *mut c_void = std::ptr::null_mut();
            let created = unsafe {
                CoCreateInstance(
                    clsid.as_ptr() as *const c_void,
                    std::ptr::null_mut(),
                    CLSCTX_INPROC_SERVER,
                    iid.as_ptr() as *const c_void,
                    &mut out,
                )
            };
            if created < 0 {
                return Err(format!(
                    "CoCreateInstance(FileOpenDialog) failed: HRESULT 0x{:x}",
                    created as u32
                ));
            }
            if out.is_null() {
                return Err("CoCreateInstance(FileOpenDialog) returned no object".to_string());
            }
            Ok(Box::new(ComFolderDialog { object: out }))
        }
    }

    struct ComFolderDialog {
        object: *mut c_void,
    }

    // The dialog is created, used, and released on the one thread that owns
    // the STA conversation; the worker thread never shares it.
    unsafe impl Send for ComFolderDialog {}

    type ReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;
    type ShowFn = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;
    type SetOptionsFn = unsafe extern "system" fn(*mut c_void, u32) -> i32;
    type SetTitleFn = unsafe extern "system" fn(*mut c_void, *const u16) -> i32;
    type GetResultFn = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32;
    type GetDisplayNameFn = unsafe extern "system" fn(*mut c_void, i32, *mut *mut u16) -> i32;

    unsafe fn method<Fn>(object: *mut c_void, slot: usize) -> Fn {
        let entry = unsafe { vtable_entry(object, slot) };
        unsafe { std::mem::transmute_copy::<*mut c_void, Fn>(&entry) }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    impl Win32FolderDialog for ComFolderDialog {
        fn set_options(&self, options: u32) -> i32 {
            let call: SetOptionsFn = unsafe { method(self.object, SLOT_SET_OPTIONS) };
            unsafe { call(self.object, options) }
        }

        fn set_title(&self, title: &str) -> i32 {
            let call: SetTitleFn = unsafe { method(self.object, SLOT_SET_TITLE) };
            let title = wide(title);
            unsafe { call(self.object, title.as_ptr()) }
        }

        fn show(&self) -> i32 {
            let call: ShowFn = unsafe { method(self.object, SLOT_SHOW) };
            unsafe { call(self.object, std::ptr::null_mut()) }
        }

        fn result_path(&self) -> (i32, Option<String>) {
            let get_result: GetResultFn = unsafe { method(self.object, SLOT_GET_RESULT) };
            let mut item: *mut c_void = std::ptr::null_mut();
            let got_item = unsafe { get_result(self.object, &mut item) };
            if got_item < 0 {
                return (got_item, None);
            }
            // Every path below releases the shell item exactly once.
            let result = read_display_name(item);
            let release: ReleaseFn = unsafe { method(item, SLOT_RELEASE) };
            unsafe { release(item) };
            result
        }

        fn release(&self) {
            let call: ReleaseFn = unsafe { method(self.object, SLOT_RELEASE) };
            unsafe { call(self.object) };
        }
    }

    fn read_display_name(item: *mut c_void) -> (i32, Option<String>) {
        let get_name: GetDisplayNameFn = unsafe { method(item, SLOT_GET_DISPLAY_NAME) };
        let mut name: *mut u16 = std::ptr::null_mut();
        let got_name = unsafe { get_name(item, SIGDN_FILESYSPATH, &mut name) };
        if got_name < 0 {
            return (got_name, None);
        }
        // The COM string is CoTaskMem-owned and freed on every path.
        let path = if name.is_null() {
            None
        } else {
            let mut length = 0usize;
            while unsafe { *name.add(length) } != 0 {
                length += 1;
            }
            let slice = unsafe { std::slice::from_raw_parts(name, length) };
            Some(String::from_utf16_lossy(slice))
        };
        unsafe { CoTaskMemFree(name as *mut c_void) };
        (got_name, path)
    }

    /// The `EnumThreadWindows` callback: post `WM_CLOSE` and keep enumerating.
    unsafe extern "system" fn close_one_window(hwnd: *mut c_void, _lparam: isize) -> i32 {
        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
        1
    }

    pub fn close_thread_windows(thread_id: u32) -> Result<(), String> {
        unsafe {
            EnumThreadWindows(thread_id, close_one_window, 0);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(windows))]
    #[tokio::test]
    async fn non_windows_bindings_fail_like_an_ole32_load() {
        let error = match load_win32_dialog_bindings() {
            Err(error) => error,
            Ok(_) => panic!("non-windows bindings must not load"),
        };
        assert!(error.contains("ole32"));
        let error = close_thread_windows(1).await.unwrap_err();
        assert!(error.contains("ole32"));
    }
}
