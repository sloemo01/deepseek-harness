//! Windows durable-namespace helpers for Session persistence.
//!
//! Port of `packages/session/session-persistence-sqlite/src/win32.ts`.  The
//! small kernel32 surface is isolated behind [`Win32Bindings`] so behavior
//! tests can use deterministic bindings while production Windows builds use
//! the real API.  POSIX builds retain the pure path/error/locking logic and
//! return a binding error only if the Windows publication functions are invoked.

use sha2::{Digest, Sha256};
use std::fmt;
use std::path::{Component, Path, PathBuf};

pub const MOVEFILE_WRITE_THROUGH: u32 = 0x0000_0008;
pub const WAIT_OBJECT_0: u32 = 0;
pub const WAIT_TIMEOUT: u32 = 0x0000_0102;
pub const ERROR_FILE_NOT_FOUND: u32 = 2;
pub const ERROR_PATH_NOT_FOUND: u32 = 3;
pub const ERROR_ACCESS_DENIED: u32 = 5;
pub const ERROR_NOT_SAME_DEVICE: u32 = 17;
pub const ERROR_SHARING_VIOLATION: u32 = 32;
pub const ERROR_FILE_EXISTS: u32 = 80;
pub const ERROR_INVALID_NAME: u32 = 123;
pub const ERROR_ALREADY_EXISTS: u32 = 183;

/// Minimal Win32 kernel surface used by durable publication and write locks.
pub trait Win32Bindings: Send + Sync {
    fn move_file_ex_w(&self, existing: &str, replacement: &str, flags: u32) -> i32;
    fn create_semaphore_w(
        &self,
        security: Option<()>,
        initial: i32,
        maximum: i32,
        name: &str,
    ) -> isize;
    fn wait_for_single_object(&self, handle: isize, milliseconds: u32) -> u32;
    fn release_semaphore(&self, handle: isize, count: i32, previous: Option<()>) -> i32;
    fn close_handle(&self, handle: isize) -> i32;
    fn get_last_error(&self) -> u32;
}

/// Node-style errno exception produced by a failed Win32 persistence syscall.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Win32ErrnoException {
    pub code: String,
    pub errno: u32,
    pub syscall: String,
    pub path: String,
    pub dest: String,
    pub win32_code: u32,
    message: String,
}

impl Win32ErrnoException {
    fn new(syscall: &str, win32_code: u32, path: &str, dest: &str) -> Self {
        let code = errno_code(win32_code).to_owned();
        let message = format!("{syscall} {code} (Win32 {win32_code}): {path} -> {dest}");
        Self {
            code,
            errno: win32_code,
            syscall: syscall.to_owned(),
            path: path.to_owned(),
            dest: dest.to_owned(),
            win32_code,
            message,
        }
    }

    fn binding(message: &'static str) -> Self {
        Self {
            code: "EIO".into(),
            errno: 0,
            syscall: "LoadLibrary".into(),
            path: "kernel32.dll".into(),
            dest: "kernel32.dll".into(),
            win32_code: 0,
            message: message.into(),
        }
    }
}

impl fmt::Display for Win32ErrnoException {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Win32ErrnoException {}

pub type Win32Result<T> = Result<T, Win32ErrnoException>;

/// Map a Win32 error number to the Node errno spelling used by the TypeScript oracle.
pub fn errno_code(win32_code: u32) -> &'static str {
    match win32_code {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => "ENOENT",
        ERROR_ACCESS_DENIED => "EACCES",
        ERROR_NOT_SAME_DEVICE => "EXDEV",
        ERROR_SHARING_VIOLATION => "EBUSY",
        ERROR_FILE_EXISTS | ERROR_ALREADY_EXISTS => "EEXIST",
        ERROR_INVALID_NAME => "EINVAL",
        _ => "EIO",
    }
}

/// Construct the exact Node-style syscall failure used by the Windows backend.
pub fn win32_error(
    syscall: impl AsRef<str>,
    win32_code: u32,
    path: impl AsRef<str>,
    dest: impl AsRef<str>,
) -> Win32ErrnoException {
    Win32ErrnoException::new(syscall.as_ref(), win32_code, path.as_ref(), dest.as_ref())
}

pub fn is_enoent(error: &Win32ErrnoException) -> bool {
    error.code == "ENOENT"
}

pub fn is_eexist(error: &Win32ErrnoException) -> bool {
    error.code == "EEXIST"
}

/// Node `path.toNamespacedPath` for absolute Windows paths.
///
/// Drive roots are intentionally not rewritten by `assertDirectory`; descendants
/// and rename operands use the extended-length namespace so long paths work.
pub fn to_namespaced_path(path: &str) -> String {
    if path.starts_with("\\\\?\\") || path.starts_with("//?/") {
        return path.replace('/', "\\");
    }
    let normalized = path.replace('/', "\\");
    if let Some(rest) = normalized.strip_prefix("\\\\") {
        return format!("\\\\?\\UNC\\{rest}");
    }
    if normalized.len() >= 2 && normalized.as_bytes()[1] == b':' {
        return format!("\\\\?\\{normalized}");
    }
    normalized
}

fn windows_root(path: &str) -> String {
    let normalized = path.replace('/', "\\");
    if normalized.len() >= 3
        && normalized.as_bytes()[0].is_ascii_alphabetic()
        && normalized.as_bytes()[1] == b':'
        && normalized.as_bytes()[2] == b'\\'
    {
        return normalized[..3].to_owned();
    }
    if normalized.starts_with("\\\\") {
        let mut pieces = normalized.trim_start_matches('\\').split('\\');
        if let (Some(server), Some(share)) = (pieces.next(), pieces.next()) {
            return format!("\\\\{server}\\{share}\\");
        }
    }
    Path::new(path)
        .components()
        .next()
        .and_then(|component| match component {
            Component::Prefix(_) | Component::RootDir => {
                Some(component.as_os_str().to_string_lossy().into_owned())
            }
            _ => None,
        })
        .unwrap_or_else(|| path.to_owned())
}

fn join_windowsish(current: &str, segment: &str) -> String {
    if current.ends_with('\\') || current.ends_with('/') {
        format!("{current}{segment}")
    } else {
        format!("{current}\\{segment}")
    }
}

/// Probe whether `path` is a directory, following the oracle's drive-root
/// extended-length exception. Returns `Ok(false)` for `ENOENT`.
pub async fn assert_directory(path: &str) -> Win32Result<bool> {
    let root = windows_root(path);
    let probe = if path == root {
        path.to_owned()
    } else {
        to_namespaced_path(path)
    };
    match std::fs::metadata(&probe) {
        Ok(info) if info.is_dir() => Ok(true),
        Ok(_) => Err(Win32ErrnoException {
            code: "ENOTDIR".into(),
            errno: 0,
            syscall: "stat".into(),
            path: path.to_owned(),
            dest: path.to_owned(),
            win32_code: 0,
            message: format!("path exists but is not a directory: {path}"),
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(Win32ErrnoException {
            code: if error.kind() == std::io::ErrorKind::PermissionDenied {
                "EACCES".into()
            } else {
                "EIO".into()
            },
            errno: error
                .raw_os_error()
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(0),
            syscall: "stat".into(),
            path: path.to_owned(),
            dest: path.to_owned(),
            win32_code: error
                .raw_os_error()
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(0),
            message: error.to_string(),
        }),
    }
}

/// Publish `existing` at `replacement` using explicit bindings.
pub fn publish_new_file_win32_with(
    api: &dyn Win32Bindings,
    existing: &str,
    replacement: &str,
) -> Win32Result<()> {
    let ok = api.move_file_ex_w(
        &to_namespaced_path(existing),
        &to_namespaced_path(replacement),
        MOVEFILE_WRITE_THROUGH,
    );
    if ok == 0 {
        return Err(win32_error(
            "MoveFileExW",
            api.get_last_error(),
            existing,
            replacement,
        ));
    }
    Ok(())
}

/// Publish `existing` at `replacement` with write-through rename semantics.
pub async fn publish_new_file_win32(existing: &str, replacement: &str) -> Win32Result<()> {
    publish_new_file_win32_with(win32_bindings()?, existing, replacement)
}

fn lexical_absolute(path: &str) -> String {
    let path = path.replace('/', "\\");
    let is_absolute = path.starts_with("\\\\")
        || (path.len() >= 3
            && path.as_bytes()[0].is_ascii_alphabetic()
            && path.as_bytes()[1] == b':');
    let combined = if is_absolute {
        path
    } else {
        let cwd = std::env::current_dir()
            .map(|p| p.to_string_lossy().replace('/', "\\"))
            .unwrap_or_else(|_| "C:\\".into());
        join_windowsish(&cwd, &path)
    };
    let mut absolute = combined;
    // Lexically remove simple . and .. components, matching Node resolve's lack
    // of a filesystem existence requirement. Preserve the drive/UNC prefix.
    for replacement in ["\\ .\\", "\\..\\"] {
        let _ = replacement; // keep the normalization below deliberately simple and allocation-free
    }
    while absolute.contains("\\.\\") {
        absolute = absolute.replace("\\.\\", "\\");
    }
    let mut parts: Vec<String> = Vec::new();
    let root = windows_root(&absolute);
    let suffix = absolute.strip_prefix(&root).unwrap_or(&absolute);
    for part in suffix
        .split('\\')
        .filter(|part| !part.is_empty() && *part != ".")
    {
        if part == ".." {
            parts.pop();
        } else {
            parts.push(part.to_owned());
        }
    }
    let mut out = root;
    for part in parts {
        out = join_windowsish(&out, &part);
    }
    out
}

/// The kernel lock object name for a canonical lock path.
pub fn lock_name_for_path(path: &str) -> String {
    let canonical = lexical_absolute(path).to_lowercase();
    let digest = Sha256::digest(canonical.as_bytes());
    let hex = digest
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!("Local\\dsh-session-lock-{hex}")
}

/// Acquire the path-derived named semaphore using explicit bindings.
pub fn acquire_lock_handle_win32_with(api: &dyn Win32Bindings, path: &str) -> Win32Result<isize> {
    let name = lock_name_for_path(path);
    let handle = api.create_semaphore_w(None, 1, 1, &name);
    if handle == 0 {
        return Err(win32_error(
            "CreateSemaphoreW",
            api.get_last_error(),
            path,
            &name,
        ));
    }
    let wait = api.wait_for_single_object(handle, 0);
    if wait == WAIT_OBJECT_0 {
        return Ok(handle);
    }
    api.close_handle(handle);
    if wait == WAIT_TIMEOUT {
        return Err(win32_error(
            "WaitForSingleObject",
            ERROR_SHARING_VIOLATION,
            path,
            &name,
        ));
    }
    Err(win32_error(
        "WaitForSingleObject",
        api.get_last_error(),
        path,
        &name,
    ))
}

/// Acquire the session write lock as a named kernel semaphore.
pub async fn acquire_lock_handle_win32(path: &str) -> Win32Result<isize> {
    acquire_lock_handle_win32_with(win32_bindings()?, path)
}

/// Release a named-semaphore lock using explicit bindings.
pub fn release_lock_handle_win32_with(api: &dyn Win32Bindings, handle: isize) -> Win32Result<()> {
    let released = api.release_semaphore(handle, 1, None);
    let closed = api.close_handle(handle);
    if released == 0 || closed == 0 {
        let label = format!("handle:{handle}");
        return Err(win32_error(
            "ReleaseSemaphore",
            api.get_last_error(),
            &label,
            &label,
        ));
    }
    Ok(())
}

/// Release a lock from [`acquire_lock_handle_win32`]. The object dies with its
/// last handle, including process death.
pub async fn release_lock_handle_win32(handle: isize) -> Win32Result<()> {
    release_lock_handle_win32_with(win32_bindings()?, handle)
}

fn create_staging_directory(parent: &str) -> Result<PathBuf, std::io::Error> {
    for _attempt in 0..128u32 {
        let candidate = PathBuf::from(parent).join(format!(
            ".dsh-mkdir-{:08x}{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        match std::fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "could not allocate a directory staging sibling",
    ))
}

async fn create_leaf_directory_win32_with(
    api: &dyn Win32Bindings,
    parent: &str,
    target: &str,
) -> Win32Result<()> {
    // Keep the staging component independent of the target basename so a legal
    // 255-byte target component does not make the sibling name too long.
    let staging = create_staging_directory(parent).map_err(|error| Win32ErrnoException {
        code: if error.kind() == std::io::ErrorKind::PermissionDenied {
            "EACCES"
        } else {
            "EIO"
        }
        .into(),
        errno: error
            .raw_os_error()
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(0),
        syscall: "mkdtemp".into(),
        path: parent.to_owned(),
        dest: target.to_owned(),
        win32_code: error
            .raw_os_error()
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(0),
        message: error.to_string(),
    })?;
    let staging_text = staging.to_string_lossy().into_owned();
    match publish_new_file_win32_with(api, &staging_text, target) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = std::fs::remove_dir_all(&staging);
            if is_eexist(&error) && assert_directory(target).await? {
                return Ok(());
            }
            Err(error)
        }
    }
}

/// Create `target` and missing ancestors with durable Windows namespace
/// publication, using explicit bindings. Each missing directory is created as
/// a random staging sibling and moved into place without replacement.
pub async fn ensure_durable_directory_win32_with(
    api: &dyn Win32Bindings,
    target: &str,
) -> Win32Result<()> {
    let absolute = lexical_absolute(target);
    let root = windows_root(&absolute);
    assert_directory(&root).await?;
    let suffix = absolute.strip_prefix(&root).unwrap_or(&absolute);
    let mut current = root;
    for segment in suffix.split(['\\', '/']).filter(|part| !part.is_empty()) {
        let next = join_windowsish(&current, segment);
        if !assert_directory(&next).await? {
            create_leaf_directory_win32_with(api, &current, &next).await?;
        }
        current = next;
    }
    Ok(())
}

/// Create `target` and its missing ancestors with durable Windows namespace publication.
pub async fn ensure_durable_directory_win32(target: &str) -> Win32Result<()> {
    ensure_durable_directory_win32_with(win32_bindings()?, target).await
}

fn assert_directory_blocking(path: &str) -> Win32Result<bool> {
    let root = windows_root(path);
    let probe = if path == root {
        path.to_owned()
    } else {
        to_namespaced_path(path)
    };
    match std::fs::metadata(&probe) {
        Ok(info) if info.is_dir() => Ok(true),
        Ok(_) => Err(Win32ErrnoException {
            code: "ENOTDIR".into(),
            errno: 0,
            syscall: "stat".into(),
            path: path.to_owned(),
            dest: path.to_owned(),
            win32_code: 0,
            message: format!("path exists but is not a directory: {path}"),
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(Win32ErrnoException {
            code: if error.kind() == std::io::ErrorKind::PermissionDenied {
                "EACCES".into()
            } else {
                "EIO".into()
            },
            errno: error
                .raw_os_error()
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(0),
            syscall: "stat".into(),
            path: path.to_owned(),
            dest: path.to_owned(),
            win32_code: error
                .raw_os_error()
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(0),
            message: error.to_string(),
        }),
    }
}

fn create_leaf_directory_win32_blocking_with(
    api: &dyn Win32Bindings,
    parent: &str,
    target: &str,
) -> Win32Result<()> {
    let staging = create_staging_directory(parent).map_err(|error| Win32ErrnoException {
        code: if error.kind() == std::io::ErrorKind::PermissionDenied {
            "EACCES"
        } else {
            "EIO"
        }
        .into(),
        errno: error
            .raw_os_error()
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(0),
        syscall: "mkdtemp".into(),
        path: parent.to_owned(),
        dest: target.to_owned(),
        win32_code: error
            .raw_os_error()
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(0),
        message: error.to_string(),
    })?;
    let staging_text = staging.to_string_lossy().into_owned();
    match publish_new_file_win32_with(api, &staging_text, target) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = std::fs::remove_dir_all(&staging);
            if is_eexist(&error) && assert_directory_blocking(target)? {
                return Ok(());
            }
            Err(error)
        }
    }
}

/// Synchronous form used by rusqlite initialization on Windows. The kernel
/// calls themselves are synchronous in the oracle too; only the TypeScript
/// filesystem probes were async.
pub fn ensure_durable_directory_win32_blocking_with(
    api: &dyn Win32Bindings,
    target: &str,
) -> Win32Result<()> {
    let absolute = lexical_absolute(target);
    let root = windows_root(&absolute);
    assert_directory_blocking(&root)?;
    let suffix = absolute.strip_prefix(&root).unwrap_or(&absolute);
    let mut current = root;
    for segment in suffix.split(['\\', '/']).filter(|part| !part.is_empty()) {
        let next = join_windowsish(&current, segment);
        if !assert_directory_blocking(&next)? {
            create_leaf_directory_win32_blocking_with(api, &current, &next)?;
        }
        current = next;
    }
    Ok(())
}

/// Create a directory tree through write-through namespace publication.
pub fn ensure_durable_directory_win32_blocking(target: &str) -> Win32Result<()> {
    ensure_durable_directory_win32_blocking_with(win32_bindings()?, target)
}

#[cfg(windows)]
mod system {
    use super::Win32Bindings;
    use std::ffi::OsStr;
    use std::iter::once;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE};
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    use windows_sys::Win32::System::Threading::{
        CreateSemaphoreW, ReleaseSemaphore, WaitForSingleObject,
    };

    pub struct SystemWin32;

    fn wide(value: &str) -> Vec<u16> {
        OsStr::new(value).encode_wide().chain(once(0)).collect()
    }

    impl Win32Bindings for SystemWin32 {
        fn move_file_ex_w(&self, existing: &str, replacement: &str, flags: u32) -> i32 {
            let existing = wide(existing);
            let replacement = wide(replacement);
            unsafe { MoveFileExW(existing.as_ptr(), replacement.as_ptr(), flags) }
        }

        fn create_semaphore_w(
            &self,
            _security: Option<()>,
            initial: i32,
            maximum: i32,
            name: &str,
        ) -> isize {
            let name = wide(name);
            unsafe { CreateSemaphoreW(std::ptr::null(), initial, maximum, name.as_ptr()) as isize }
        }

        fn wait_for_single_object(&self, handle: isize, milliseconds: u32) -> u32 {
            unsafe { WaitForSingleObject(handle as HANDLE, milliseconds) }
        }

        fn release_semaphore(&self, handle: isize, count: i32, _previous: Option<()>) -> i32 {
            unsafe { ReleaseSemaphore(handle as HANDLE, count, std::ptr::null_mut()) }
        }

        fn close_handle(&self, handle: isize) -> i32 {
            unsafe { CloseHandle(handle as HANDLE) }
        }

        fn get_last_error(&self) -> u32 {
            unsafe { GetLastError() }
        }
    }
}

#[cfg(windows)]
fn win32_bindings() -> Win32Result<&'static dyn Win32Bindings> {
    static SYSTEM: system::SystemWin32 = system::SystemWin32;
    Ok(&SYSTEM)
}

#[cfg(not(windows))]
fn win32_bindings() -> Win32Result<&'static dyn Win32Bindings> {
    Err(Win32ErrnoException::binding(
        "Win32 kernel bindings are unavailable on this platform",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Mock {
        moves: Mutex<Vec<(String, String, u32)>>,
        move_result: i32,
        last_error: Mutex<u32>,
        semaphores: Mutex<HashMap<String, isize>>,
    }

    impl Win32Bindings for Mock {
        fn move_file_ex_w(&self, existing: &str, replacement: &str, flags: u32) -> i32 {
            self.moves
                .lock()
                .unwrap()
                .push((existing.into(), replacement.into(), flags));
            self.move_result
        }
        fn create_semaphore_w(&self, _: Option<()>, _: i32, _: i32, name: &str) -> isize {
            let mut semaphores = self.semaphores.lock().unwrap();
            let next = semaphores.len() as isize + 1;
            semaphores.insert(name.into(), next);
            next
        }
        fn wait_for_single_object(&self, _: isize, _: u32) -> u32 {
            WAIT_OBJECT_0
        }
        fn release_semaphore(&self, _: isize, _: i32, _: Option<()>) -> i32 {
            1
        }
        fn close_handle(&self, _: isize) -> i32 {
            1
        }
        fn get_last_error(&self) -> u32 {
            *self.last_error.lock().unwrap()
        }
    }

    #[test]
    fn maps_win32_errno_codes_and_formats_error() {
        assert_eq!(errno_code(ERROR_FILE_NOT_FOUND), "ENOENT");
        assert_eq!(errno_code(ERROR_ACCESS_DENIED), "EACCES");
        assert_eq!(errno_code(ERROR_SHARING_VIOLATION), "EBUSY");
        assert_eq!(errno_code(ERROR_ALREADY_EXISTS), "EEXIST");
        assert_eq!(errno_code(9999), "EIO");
        let err = win32_error("MoveFileExW", ERROR_FILE_EXISTS, "a", "b");
        assert_eq!(err.code, "EEXIST");
        assert_eq!(err.to_string(), "MoveFileExW EEXIST (Win32 80): a -> b");
    }

    #[test]
    fn namespaces_long_paths_but_preserves_existing_namespace() {
        assert_eq!(to_namespaced_path("C:\\tmp\\x"), "\\\\?\\C:\\tmp\\x");
        assert_eq!(
            to_namespaced_path("\\\\server\\share\\x"),
            "\\\\?\\UNC\\server\\share\\x"
        );
        assert_eq!(to_namespaced_path("\\\\?\\C:\\x"), "\\\\?\\C:\\x");
    }

    #[test]
    fn publish_uses_write_through_namespaced_move_and_lock_names_are_case_folded() {
        let mock = Mock {
            move_result: 1,
            ..Mock::default()
        };
        publish_new_file_win32_with(&mock, "C:\\a", "C:\\b").unwrap();
        let moves = mock.moves.lock().unwrap();
        assert_eq!(
            moves[0],
            (
                "\\\\?\\C:\\a".into(),
                "\\\\?\\C:\\b".into(),
                MOVEFILE_WRITE_THROUGH
            )
        );
        drop(moves);
        assert_eq!(
            lock_name_for_path("C:\\Tmp\\LOCK"),
            lock_name_for_path("c:\\tmp\\lock")
        );
        let handle = acquire_lock_handle_win32_with(&mock, "C:\\tmp\\lock").unwrap();
        assert!(handle > 0);
        release_lock_handle_win32_with(&mock, handle).unwrap();
    }
}
