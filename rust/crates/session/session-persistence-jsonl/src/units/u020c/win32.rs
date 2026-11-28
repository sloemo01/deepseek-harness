//! Windows durable namespace helpers for the JSONL backend.
//!
//! Ports `win32.ts`. The public functions compile on every platform so the
//! backend can keep one call site; Win32 kernel operations are active only in
//! `cfg(windows)` builds, while non-Windows callers receive an unsupported
//! operation error rather than accidentally using a non-durable fallback.

use std::error::Error;
use std::fmt::{Display, Formatter};
use std::path::{Component, Path, PathBuf};

#[cfg(windows)]
const MOVEFILE_WRITE_THROUGH: u32 = 0x0000_0008;
#[cfg(windows)]
const WAIT_OBJECT_0: u32 = 0;
#[cfg(windows)]
const WAIT_TIMEOUT: u32 = 0x0000_0102;
const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_PATH_NOT_FOUND: u32 = 3;
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_NOT_SAME_DEVICE: u32 = 17;
const ERROR_SHARING_VIOLATION: u32 = 32;
const ERROR_FILE_EXISTS: u32 = 80;
const ERROR_INVALID_NAME: u32 = 123;
const ERROR_ALREADY_EXISTS: u32 = 183;

/// Map one Win32 error code to the errno spelling used by the TypeScript oracle.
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

/// Node-style errno exception carrying the exact Win32 failure identity.
#[derive(Debug, Clone)]
pub struct Win32ErrnoException {
    pub code: &'static str,
    pub errno: u32,
    pub syscall: String,
    pub path: String,
    pub dest: String,
    pub win32_code: u32,
    message: String,
}

impl Win32ErrnoException {
    pub fn new(
        syscall: impl Into<String>,
        win32_code: u32,
        path: impl Into<String>,
        dest: impl Into<String>,
    ) -> Self {
        let syscall = syscall.into();
        let path = path.into();
        let dest = dest.into();
        let code = errno_code(win32_code);
        Self {
            code,
            errno: win32_code,
            message: format!("{syscall} {code} (Win32 {win32_code}): {path} -> {dest}"),
            syscall,
            path,
            dest,
            win32_code,
        }
    }
}

impl Display for Win32ErrnoException {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for Win32ErrnoException {}

/// Construct the oracle's Win32 errno exception.
pub fn win32_error(
    syscall: impl Into<String>,
    win32_code: u32,
    path: impl Into<String>,
    dest: impl Into<String>,
) -> Win32ErrnoException {
    Win32ErrnoException::new(syscall, win32_code, path, dest)
}

#[cfg(any(windows, test))]
fn hex_sha256(input: &str) -> String {
    super::sha256::sha256_hex(input.as_bytes())
}

fn unsupported(operation: &str, path: &str, dest: &str) -> Win32ErrnoException {
    Win32ErrnoException {
        code: "EIO",
        errno: 0,
        syscall: operation.to_owned(),
        path: path.to_owned(),
        dest: dest.to_owned(),
        win32_code: 0,
        message: format!(
            "{operation} EIO: Win32 durable namespace operations require Windows: {path} -> {dest}"
        ),
    }
}

#[cfg(windows)]
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
mod kernel {
    use std::ffi::c_void;

    pub type Handle = isize;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn MoveFileExW(existing: *const u16, replacement: *const u16, flags: u32) -> i32;
        pub fn CreateSemaphoreW(
            security: *mut c_void,
            initial: i32,
            maximum: i32,
            name: *const u16,
        ) -> Handle;
        pub fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
        pub fn ReleaseSemaphore(handle: Handle, count: i32, previous: *mut i32) -> i32;
        pub fn CloseHandle(handle: Handle) -> i32;
        pub fn GetLastError() -> u32;
    }
}

/// Convert an absolute Windows path to Node's extended-length namespace spelling.
pub fn to_namespaced_path(path: &str) -> String {
    if path.starts_with("\\\\?\\") || path.starts_with("//?/") {
        return path.replace('/', "\\");
    }
    if path.starts_with("\\\\") || path.starts_with("//") {
        return format!(
            "\\\\?\\UNC\\{}",
            path.trim_start_matches(['\\', '/']).replace('/', "\\")
        );
    }
    let normalized = path.replace('/', "\\");
    if normalized.len() >= 2 && normalized.as_bytes()[1] == b':' {
        format!("\\\\?\\{normalized}")
    } else {
        normalized
    }
}

#[cfg(windows)]
fn lexical_absolute(path: &str) -> String {
    let candidate = Path::new(path);
    if candidate.is_absolute() {
        return path.to_owned();
    }
    match std::path::absolute(candidate) {
        Ok(path) => path.to_string_lossy().into_owned(),
        Err(_) => path.to_owned(),
    }
}

/// Publish `existing` at `replacement` with Windows write-through rename
/// semantics. The destination must not already exist and the move must remain
/// within one volume.
pub async fn publish_new_file_win32(
    existing: impl AsRef<str>,
    replacement: impl AsRef<str>,
) -> Result<(), Win32ErrnoException> {
    let existing = existing.as_ref();
    let replacement = replacement.as_ref();
    #[cfg(windows)]
    {
        let source = wide(&to_namespaced_path(existing));
        let target = wide(&to_namespaced_path(replacement));
        let ok = unsafe {
            kernel::MoveFileExW(source.as_ptr(), target.as_ptr(), MOVEFILE_WRITE_THROUGH)
        };
        if ok == 0 {
            let code = unsafe { kernel::GetLastError() };
            return Err(win32_error("MoveFileExW", code, existing, replacement));
        }
        return Ok(());
    }
    #[cfg(not(windows))]
    {
        Err(unsupported("MoveFileExW", existing, replacement))
    }
}

/// Acquire the session write lock as a named kernel semaphore whose name is
/// derived from the canonical, case-folded lock path.
pub async fn acquire_lock_handle_win32(
    path: impl AsRef<str>,
) -> Result<isize, Win32ErrnoException> {
    let path = path.as_ref();
    #[cfg(windows)]
    {
        let canonical = lexical_absolute(path).to_lowercase();
        let name = format!("Local\\dsh-session-lock-{}", hex_sha256(&canonical));
        let wide_name = wide(&name);
        let handle =
            unsafe { kernel::CreateSemaphoreW(std::ptr::null_mut(), 1, 1, wide_name.as_ptr()) };
        if handle == 0 {
            let code = unsafe { kernel::GetLastError() };
            return Err(win32_error("CreateSemaphoreW", code, path, name));
        }
        let wait = unsafe { kernel::WaitForSingleObject(handle, 0) };
        if wait == WAIT_OBJECT_0 {
            return Ok(handle);
        }
        unsafe { kernel::CloseHandle(handle) };
        if wait == WAIT_TIMEOUT {
            return Err(win32_error(
                "WaitForSingleObject",
                ERROR_SHARING_VIOLATION,
                path,
                name,
            ));
        }
        let code = unsafe { kernel::GetLastError() };
        return Err(win32_error("WaitForSingleObject", code, path, name));
    }
    #[cfg(not(windows))]
    {
        Err(unsupported("CreateSemaphoreW", path, path))
    }
}

/// Restore the semaphore count and close one lock handle.
pub(crate) fn release_lock_handle_win32_sync(handle: isize) -> Result<(), Win32ErrnoException> {
    #[cfg(windows)]
    {
        let released = unsafe { kernel::ReleaseSemaphore(handle, 1, std::ptr::null_mut()) };
        let closed = unsafe { kernel::CloseHandle(handle) };
        if released == 0 || closed == 0 {
            let code = unsafe { kernel::GetLastError() };
            let path = format!("handle:{handle}");
            return Err(win32_error("ReleaseSemaphore", code, &path, &path));
        }
        return Ok(());
    }
    #[cfg(not(windows))]
    {
        let path = format!("handle:{handle}");
        Err(unsupported("ReleaseSemaphore", &path, &path))
    }
}

/// Restore the semaphore count and close one lock handle.
pub async fn release_lock_handle_win32(handle: isize) -> Result<(), Win32ErrnoException> {
    release_lock_handle_win32_sync(handle)
}

fn is_not_found(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::NotFound
}

async fn assert_directory(path: &Path) -> Result<bool, std::io::Error> {
    match tokio::fs::metadata(path).await {
        Ok(metadata) if metadata.is_dir() => Ok(true),
        Ok(_) => Err(std::io::Error::new(
            std::io::ErrorKind::NotADirectory,
            format!("path exists but is not a directory: {}", path.display()),
        )),
        Err(error) if is_not_found(&error) => Ok(false),
        Err(error) => Err(error),
    }
}

fn root_and_segments(absolute: &Path) -> Option<(PathBuf, Vec<String>)> {
    let mut components = absolute.components();
    let first = components.next()?;
    let root = match first {
        Component::Prefix(prefix) => {
            let mut root = PathBuf::from(prefix.as_os_str());
            if matches!(components.clone().next(), Some(Component::RootDir)) {
                let _ = components.next();
                root.push(std::path::MAIN_SEPARATOR.to_string());
            }
            root
        }
        Component::RootDir => PathBuf::from(std::path::MAIN_SEPARATOR.to_string()),
        _ => return None,
    };
    let segments = components
        .filter_map(|component| match component {
            Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    Some((root, segments))
}

async fn create_leaf_directory_win32(parent: &Path, target: &Path) -> Result<(), std::io::Error> {
    let token = format!(
        ".dsh-mkdir-{:016x}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    );
    let staging = parent.join(token);
    tokio::fs::create_dir(&staging).await?;
    match publish_new_file_win32(&staging.to_string_lossy(), &target.to_string_lossy()).await {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = tokio::fs::remove_dir_all(&staging).await;
            if error.code == "EEXIST" && assert_directory(target).await? {
                return Ok(());
            }
            Err(std::io::Error::other(error))
        }
    }
}

/// Create `target` and its missing ancestors with durable Windows namespace
/// publication. Races with another creator are accepted only after verifying
/// the winner is a directory.
pub async fn ensure_durable_directory_win32(
    target: impl AsRef<Path>,
) -> Result<(), std::io::Error> {
    let absolute = match std::path::absolute(target.as_ref()) {
        Ok(path) => path,
        Err(error) => return Err(error),
    };
    let Some((root, segments)) = root_and_segments(&absolute) else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("path is not absolute: {}", target.as_ref().display()),
        ));
    };
    assert_directory(&root).await?;
    let mut current = root;
    for segment in segments {
        let next = current.join(segment);
        if !assert_directory(&next).await? {
            create_leaf_directory_win32(&current, &next).await?;
        }
        current = next;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errno_mapping_matches_oracle() {
        assert_eq!(errno_code(2), "ENOENT");
        assert_eq!(errno_code(3), "ENOENT");
        assert_eq!(errno_code(5), "EACCES");
        assert_eq!(errno_code(17), "EXDEV");
        assert_eq!(errno_code(32), "EBUSY");
        assert_eq!(errno_code(80), "EEXIST");
        assert_eq!(errno_code(123), "EINVAL");
        assert_eq!(errno_code(999), "EIO");
    }

    #[test]
    fn error_shape_matches_node_errno_exception() {
        let err = win32_error("MoveFileExW", 80, "a", "b");
        assert_eq!(err.code, "EEXIST");
        assert_eq!(err.errno, 80);
        assert_eq!(err.syscall, "MoveFileExW");
        assert_eq!(err.path, "a");
        assert_eq!(err.dest, "b");
        assert_eq!(err.to_string(), "MoveFileExW EEXIST (Win32 80): a -> b");
    }

    #[test]
    fn namespaced_paths_cover_drive_and_unc_forms() {
        assert_eq!(to_namespaced_path("C:\\tmp\\x"), "\\\\?\\C:\\tmp\\x");
        assert_eq!(to_namespaced_path("C:/tmp/x"), "\\\\?\\C:\\tmp\\x");
        assert_eq!(
            to_namespaced_path("\\\\server\\share\\x"),
            "\\\\?\\UNC\\server\\share\\x"
        );
    }

    #[test]
    fn sha256_lowercase_hex_shape_is_stable() {
        assert_eq!(
            hex_sha256("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
