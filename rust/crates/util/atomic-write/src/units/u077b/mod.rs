//! Atomic file replacement and cross-process writer coordination.

use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use dsh_prelude::tokio::fs;
use dsh_prelude::uuid::Uuid;
use sha2::{Digest, Sha256};

const WINDOWS_RENAME_RETRY_INITIAL_MS: u64 = 20;
const WINDOWS_RENAME_RETRY_MAX_MS: u64 = 200;
const WINDOWS_RENAME_RETRY_LIMIT: usize = 8;
const LOCK_RETRY_INITIAL_MS: u64 = 20;
const LOCK_RETRY_MAX_MS: u64 = 200;
pub const DEFAULT_LOCK_WAIT_MS: u64 = 2_000;

/// Filesystem options for [`write_file_atomic`]; `mode` is required so the
/// permission decision stays visible at every call site.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriteFileAtomicOptions {
    /// Permission bits stamped on the fresh temp inode and carried through the rename.
    pub mode: u32,
    /// Permission bits for parent directories this call creates.
    pub dir_mode: Option<u32>,
}

fn random_suffix() -> String {
    Uuid::new_v4().simple().to_string()[..12].to_string()
}

async fn write_exclusive(path: &Path, content: &[u8], mode: u32) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        options.mode(mode);
    }
    #[cfg(not(unix))]
    {
        let _ = mode;
    }
    let mut file = options.open(path).await?;
    use dsh_prelude::tokio::io::AsyncWriteExt;
    file.write_all(content).await?;
    file.flush().await?;
    Ok(())
}

fn transient_windows_rename_error(error: &io::Error) -> bool {
    if !cfg!(windows) {
        return false;
    }
    matches!(error.kind(), io::ErrorKind::PermissionDenied)
        || matches!(error.raw_os_error(), Some(5 | 32 | 33))
}

/// Replace the target after bounded retries for transient Windows interference.
async fn rename_atomic_temp(temp: &Path, filename: &Path) -> io::Result<()> {
    let mut delay = WINDOWS_RENAME_RETRY_INITIAL_MS;
    for retries in 0.. {
        match fs::rename(temp, filename).await {
            Ok(()) => return Ok(()),
            Err(error) => {
                if !transient_windows_rename_error(&error) || retries >= WINDOWS_RENAME_RETRY_LIMIT
                {
                    return Err(error);
                }
            }
        }
        dsh_prelude::tokio::time::sleep(Duration::from_millis(delay)).await;
        delay = (delay * 2).min(WINDOWS_RENAME_RETRY_MAX_MS);
    }
    unreachable!()
}

/// Replace `filename` with `content` in one atomic step, creating parent
/// directories. Readers observe either the old or new complete content. Crash
/// durability (fsync) is intentionally out of scope, matching the oracle.
pub async fn write_file_atomic(
    filename: impl AsRef<Path>,
    content: impl AsRef<[u8]>,
    options: WriteFileAtomicOptions,
) -> io::Result<()> {
    let filename = filename.as_ref();
    if let Some(parent) = filename.parent() {
        fs::create_dir_all(parent).await?;
        #[cfg(unix)]
        if let Some(mode) = options.dir_mode {
            use std::os::unix::fs::PermissionsExt;
            if parent.exists() {
                let _ = fs::set_permissions(parent, std::fs::Permissions::from_mode(mode)).await;
            }
        }
    }
    let temp = PathBuf::from(format!("{}.{}.tmp", filename.display(), random_suffix()));
    let result = async {
        write_exclusive(&temp, content.as_ref(), options.mode).await?;
        rename_atomic_temp(&temp, filename).await
    }
    .await;
    if result.is_err() {
        let _ = fs::remove_file(&temp).await;
    }
    result
}

/// Whether the holder a `<pid>\n` record names is proven gone.
fn holder_exited(record: &str) -> bool {
    if !record.ends_with('\n')
        || !record[..record.len().saturating_sub(1)]
            .chars()
            .all(|c| c.is_ascii_digit())
    {
        return false;
    }
    let Ok(pid) = record.trim().parse::<u32>() else {
        return false;
    };
    if pid == 0 || pid > 0x7fff_ffff || pid == std::process::id() {
        return false;
    }
    #[cfg(unix)]
    {
        let result = unsafe { libc::kill(pid as libc::pid_t, 0) };
        if result == 0 {
            return false;
        }
        return io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
    }
    #[cfg(not(unix))]
    {
        // Conservative portability behavior: never take over a lock whose
        // holder cannot be proven absent on this platform.
        let _ = pid;
        false
    }
}

async fn read_lock_record(lock_path: &Path) -> Option<String> {
    fs::read_to_string(lock_path).await.ok()
}

fn sha256_hex(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Remove the lock when its recorded holder exited, serializing equal-record
/// contenders through a claim file named by that record.
async fn take_over_exited_lock(lock_path: &Path) -> io::Result<bool> {
    let Some(record) = read_lock_record(lock_path).await else {
        return Ok(false);
    };
    if !holder_exited(&record) {
        return Ok(false);
    }
    let digest = sha256_hex(&record);
    let claim = PathBuf::from(format!(
        "{}.takeover-{}",
        lock_path.display(),
        &digest[..16]
    ));
    match write_exclusive(
        &claim,
        format!("{}\n", std::process::id()).as_bytes(),
        0o600,
    )
    .await
    {
        Ok(()) => {}
        Err(error)
            if error.kind() == io::ErrorKind::AlreadyExists
                || error.kind() == io::ErrorKind::PermissionDenied =>
        {
            return Ok(false);
        }
        Err(error) => return Err(error),
    }
    let result = async {
        if read_lock_record(lock_path).await.as_deref() != Some(record.as_str())
            || !holder_exited(&record)
        {
            return Ok(false);
        }
        match fs::remove_file(lock_path).await {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(true),
            Err(_) => Ok(false),
        }
    }
    .await;
    let _ = fs::remove_file(&claim).await;
    result
}

/// Options for one [`with_file_lock`] acquisition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FileLockOptions {
    /// Maximum time to wait for the lock, in milliseconds.
    pub wait_ms: Option<u64>,
}

/// A lock acquisition failure. `FILE_LOCK_TIMEOUT` means another writer still
/// held the lock at the wait deadline and the operation did not start.
#[derive(Debug)]
pub struct FileLockError {
    /// The contended `<filename>.lock` path.
    pub lock_path: PathBuf,
}

impl std::fmt::Display for FileLockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "atomic-write: timed out waiting for the writer lock at {}",
            self.lock_path.display()
        )
    }
}

impl std::error::Error for FileLockError {}

impl FileLockError {
    /// Stable machine-routable failure class.
    pub const CODE: &'static str = "FILE_LOCK_TIMEOUT";
}

/// Errors produced by lock acquisition or by the caller's operation.
#[derive(Debug)]
pub enum WithFileLockError<E> {
    LockTimeout(FileLockError),
    Io(io::Error),
    Operation(E),
}

impl<E: std::fmt::Display> std::fmt::Display for WithFileLockError<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::LockTimeout(error) => error.fmt(f),
            Self::Io(error) => error.fmt(f),
            Self::Operation(error) => error.fmt(f),
        }
    }
}

impl<E: std::error::Error + 'static> std::error::Error for WithFileLockError<E> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::LockTimeout(error) => Some(error),
            Self::Io(error) => Some(error),
            Self::Operation(error) => Some(error),
        }
    }
}

async fn is_lock_contention(error: &io::Error, lock_path: &Path) -> bool {
    if error.kind() == io::ErrorKind::AlreadyExists {
        return true;
    }
    if error.kind() != io::ErrorKind::PermissionDenied {
        return false;
    }
    fs::symlink_metadata(lock_path).await.is_ok()
}

/// Hold the cross-process writer lock for `filename` around one operation.
/// The lock is an exclusively created `<filename>.lock` sibling recording its
/// holder PID; contention backs off exponentially and times out. Stale locks
/// are taken over only when their recorded process is proven absent.
pub async fn with_file_lock<F, Fut, T, E>(
    filename: impl AsRef<Path>,
    operation: F,
    options: FileLockOptions,
) -> Result<T, WithFileLockError<E>>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<T, E>>,
{
    let lock_path = PathBuf::from(format!("{}.lock", filename.as_ref().display()));
    let wait_ms = options.wait_ms.unwrap_or(DEFAULT_LOCK_WAIT_MS);
    let deadline = Instant::now() + Duration::from_millis(wait_ms);
    let mut delay = LOCK_RETRY_INITIAL_MS;
    let mut retried_unconfirmed_permission_error = false;
    loop {
        match write_exclusive(
            &lock_path,
            format!("{}\n", std::process::id()).as_bytes(),
            0o600,
        )
        .await
        {
            Ok(()) => break,
            Err(error) => {
                if !is_lock_contention(&error, &lock_path).await {
                    if !cfg!(windows)
                        || error.kind() != io::ErrorKind::PermissionDenied
                        || retried_unconfirmed_permission_error
                    {
                        return Err(WithFileLockError::Io(error));
                    }
                    retried_unconfirmed_permission_error = true;
                } else if take_over_exited_lock(&lock_path)
                    .await
                    .map_err(WithFileLockError::Io)?
                {
                    continue;
                }
            }
        }
        if Instant::now() >= deadline {
            return Err(WithFileLockError::LockTimeout(FileLockError { lock_path }));
        }
        dsh_prelude::tokio::time::sleep(Duration::from_millis(delay)).await;
        delay = (delay * 2).min(LOCK_RETRY_MAX_MS);
    }

    let result = operation().await.map_err(WithFileLockError::Operation);
    let _ = fs::remove_file(&lock_path).await;
    result
}

/// Convenience wrapper for operations whose failure type is [`io::Error`].
pub async fn with_file_lock_io<F, Fut, T>(
    filename: impl AsRef<Path>,
    operation: F,
    options: FileLockOptions,
) -> Result<T, WithFileLockError<io::Error>>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = io::Result<T>>,
{
    with_file_lock(filename, operation, options).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("dsh-atomic-write-{}-{name}", std::process::id()))
    }

    #[test]
    fn atomic_write_replaces_complete_content() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let path = temp_path("write");
            write_file_atomic(
                &path,
                b"one",
                WriteFileAtomicOptions {
                    mode: 0o600,
                    dir_mode: Some(0o700),
                },
            )
            .await
            .unwrap();
            write_file_atomic(
                &path,
                b"two",
                WriteFileAtomicOptions {
                    mode: 0o600,
                    dir_mode: None,
                },
            )
            .await
            .unwrap();
            assert_eq!(fs::read(&path).await.unwrap(), b"two");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(
                    fs::metadata(&path).await.unwrap().permissions().mode() & 0o777,
                    0o600
                );
            }
            let _ = fs::remove_file(path).await;
        });
    }

    #[test]
    fn file_lock_releases_after_operation_error() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let path = temp_path("lock");
            fs::write(&path, b"x").await.unwrap();
            let result = with_file_lock_io(
                &path,
                || async { Err::<(), _>(io::Error::new(io::ErrorKind::Other, "operation failed")) },
                FileLockOptions::default(),
            )
            .await;
            assert!(matches!(result, Err(WithFileLockError::Operation(_))));
            assert!(!path.with_extension("lock").exists());
            assert!(!PathBuf::from(format!("{}.lock", path.display())).exists());
            let _ = fs::remove_file(path).await;
        });
    }

    #[test]
    fn dead_holder_lock_is_taken_over() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let path = temp_path("stale");
            let lock = PathBuf::from(format!("{}.lock", path.display()));
            fs::write(&lock, b"99999999\n").await.unwrap();
            let value = with_file_lock_io(
                &path,
                || async { Ok(7) },
                FileLockOptions { wait_ms: Some(100) },
            )
            .await
            .unwrap();
            assert_eq!(value, 7);
            assert!(!lock.exists());
        });
    }
}
