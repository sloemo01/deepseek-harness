//! Cross-process write-ownership lock for one session's artifact directory.
//!
//! Ports `lease.ts`: POSIX uses a non-blocking inode-verified `flock(2)` on
//! `session.lock`; Windows holds a named kernel semaphore derived from that
//! path. Contention maps to `SessionAlreadyOwned` and release is idempotent.

use dsh_core::ids::SessionId;
use dsh_session_session_persistence::SessionPersistenceError;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::win32::{acquire_lock_handle_win32, release_lock_handle_win32_sync};

/// Base name of the kernel lock file inside a session's directory.
pub const LEASE_FILENAME: &str = "session.lock";

#[cfg(unix)]
const LOCK_EX: i32 = 2;
#[cfg(unix)]
const LOCK_NB: i32 = 4;
#[cfg(unix)]
unsafe extern "C" {
    fn flock(fd: i32, operation: i32) -> i32;
}

/// The held kernel lock: a POSIX descriptor or a Win32 semaphore handle.
enum HeldLock {
    Posix(File),
    Win32(isize),
}

impl std::fmt::Debug for HeldLock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Posix(_) => f.write_str("HeldLock::Posix(..)"),
            Self::Win32(handle) => f.debug_tuple("HeldLock::Win32").field(handle).finish(),
        }
    }
}

/// Whether an OS error means another descriptor holds the lock.
pub fn is_lock_contention(error: &std::io::Error) -> bool {
    // flock(2) reports EAGAIN; some libcs spell it EWOULDBLOCK. Rust's
    // WouldBlock kind covers the platform-specific raw values (11 on Linux,
    // 35 on macOS/BSD).
    error.kind() == std::io::ErrorKind::WouldBlock
}

fn create_owner_only_dir(dir: &Path) -> Result<(), std::io::Error> {
    let builder = {
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
    };
    builder.create(dir)
}

#[cfg(unix)]
fn acquire_posix(dir: PathBuf, id: SessionId) -> Result<HeldLock, SessionPersistenceError> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::MetadataExt;

    let path = dir.join(LEASE_FILENAME);
    // Bounded retry: locking an inode a releasing creator just unlinked (or a
    // recreated path) re-opens the fresh file; steady state needs one pass.
    for _attempt in 0..3 {
        let handle = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path)?;
        let lock_result = unsafe { flock(handle.as_raw_fd(), LOCK_EX | LOCK_NB) };
        if lock_result != 0 {
            let error = std::io::Error::last_os_error();
            if is_lock_contention(&error) {
                return Err(SessionPersistenceError::AlreadyOwned { session_id: id });
            }
            return Err(error.into());
        }

        let held = handle.metadata()?;
        let current = match std::fs::metadata(&path) {
            Ok(metadata) => Some(metadata),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        if let Some(current) = current
            && current.ino() == held.ino()
            && current.dev() == held.dev()
        {
            return Ok(HeldLock::Posix(handle));
        }
        // The locked inode is no longer the file at the lock path: close it
        // and start over against whatever now stands there.
        drop(handle);
    }
    Err(SessionPersistenceError::AlreadyOwned { session_id: id })
}

/// One held write lock. Constructed only by [`SessionWriteLease::acquire`];
/// releasing closes the descriptor or kernel handle, which is what releases
/// the lock.
#[derive(Debug)]
pub struct SessionWriteLease {
    held: Mutex<Option<HeldLock>>,
    session_id: SessionId,
    directory: PathBuf,
}

impl SessionWriteLease {
    /// Acquire the session directory's kernel write lock, creating the
    /// directory owner-only when absent.
    pub async fn acquire(
        dir: impl AsRef<Path>,
        id: SessionId,
    ) -> Result<Self, SessionPersistenceError> {
        let dir = dir.as_ref().to_path_buf();
        create_owner_only_dir(&dir)?;
        let lock_path = dir.join(LEASE_FILENAME);
        let held = if cfg!(windows) {
            let handle = acquire_lock_handle_win32(lock_path.to_string_lossy().as_ref())
                .await
                .map_err(|error| {
                    if error.code == "EBUSY" {
                        SessionPersistenceError::AlreadyOwned {
                            session_id: id.clone(),
                        }
                    } else {
                        SessionPersistenceError::storage("SESSION_STORAGE_LOCK", error.to_string())
                    }
                })?;
            HeldLock::Win32(handle)
        } else {
            #[cfg(unix)]
            {
                acquire_posix(dir.clone(), id.clone())?
            }
            #[cfg(not(unix))]
            {
                return Err(SessionPersistenceError::storage(
                    "SESSION_STORAGE_LOCK",
                    "session write leases are unsupported on this platform",
                ));
            }
        };
        Ok(Self {
            held: Mutex::new(Some(held)),
            session_id: id,
            directory: dir,
        })
    }

    /// Verify that the POSIX inode this lease locked is still the inode at the
    /// lock path. Windows kernel object leases have no filesystem inode and
    /// remain valid while their handle is open.
    pub fn verify(&self) -> Result<(), SessionPersistenceError> {
        let held = self.held.lock().expect("session lease mutex poisoned");
        let Some(held) = held.as_ref() else {
            return Err(SessionPersistenceError::OwnershipLost {
                session_id: self.session_id.clone(),
            });
        };
        match held {
            HeldLock::Win32(_) => Ok(()),
            HeldLock::Posix(file) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    let before = file.metadata()?;
                    let after =
                        std::fs::metadata(self.directory.join(LEASE_FILENAME)).map_err(|_| {
                            SessionPersistenceError::OwnershipLost {
                                session_id: self.session_id.clone(),
                            }
                        })?;
                    if before.dev() != after.dev() || before.ino() != after.ino() {
                        return Err(SessionPersistenceError::OwnershipLost {
                            session_id: self.session_id.clone(),
                        });
                    }
                }
                Ok(())
            }
        }
    }

    /// Release the kernel lock by closing its descriptor or handle. The POSIX
    /// lock file is never removed. Idempotent.
    pub async fn release(&self) -> Result<(), SessionPersistenceError> {
        let held = self
            .held
            .lock()
            .expect("session lease mutex poisoned")
            .take();
        let Some(held) = held else { return Ok(()) };
        match held {
            HeldLock::Posix(file) => {
                drop(file);
                Ok(())
            }
            HeldLock::Win32(handle) => release_lock_handle_win32_sync(handle).map_err(|error| {
                SessionPersistenceError::storage("SESSION_STORAGE_LOCK_RELEASE", error.to_string())
            }),
        }
    }

    /// Whether this lease has already been released.
    pub fn is_released(&self) -> bool {
        self.held
            .lock()
            .expect("session lease mutex poisoned")
            .is_none()
    }
}

impl Drop for SessionWriteLease {
    fn drop(&mut self) {
        if let Some(held) = self
            .held
            .get_mut()
            .expect("session lease mutex poisoned")
            .take()
        {
            match held {
                HeldLock::Posix(file) => drop(file),
                HeldLock::Win32(handle) => {
                    let _ = release_lock_handle_win32_sync(handle);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "dsh-jsonl-lease-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        path
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn posix_lease_excludes_second_holder_and_release_readmits() {
        let dir = tempdir("contention");
        let id = SessionId::from("s1");
        let first = SessionWriteLease::acquire(&dir, id.clone()).await.unwrap();
        let second = SessionWriteLease::acquire(&dir, id.clone()).await;
        assert!(matches!(
            second,
            Err(SessionPersistenceError::AlreadyOwned { .. })
        ));
        first.release().await.unwrap();
        first.release().await.unwrap();
        let successor = SessionWriteLease::acquire(&dir, id).await.unwrap();
        successor.release().await.unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn posix_lease_detects_orphaned_inode() {
        let dir = tempdir("verify");
        let id = SessionId::from("s1");
        let first = SessionWriteLease::acquire(&dir, id).await.unwrap();
        first.verify().unwrap();
        std::fs::remove_file(dir.join(LEASE_FILENAME)).unwrap();
        assert!(matches!(
            first.verify(),
            Err(SessionPersistenceError::OwnershipLost { .. })
        ));
        first.release().await.unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }
}
