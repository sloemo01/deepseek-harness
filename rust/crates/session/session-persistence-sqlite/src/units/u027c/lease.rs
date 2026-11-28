//! Cross-process Session write lease and path encoding facade.
//!
//! This is a local implementation of the oracle's `lease.ts`/`paths.ts`
//! behavior needed by `sqlite.ts`. It remains inside `u027c` because those
//! TypeScript modules belong to neighboring migration units; when those units
//! land, this facade can be replaced without changing the store's API.

use async_trait::async_trait;
use dsh_core::ids::SessionId;
use dsh_session_session_persistence::SessionPersistenceError;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

#[cfg(windows)]
use super::win32::{acquire_lock_handle_win32, release_lock_handle_win32};

pub const LEASE_FILENAME: &str = "session.lock";

/// One releasable ownership object. Implementations release by closing a
/// kernel object; dropping without release also closes it, matching process-death behavior.
#[async_trait]
pub trait SessionLease: Send {
    async fn release(self: Box<Self>) -> Result<(), SessionPersistenceError>;
}

/// Explicit no-op lease for embedding/tests that provide their own exclusion.
pub struct NoopSessionLease;

#[async_trait]
impl SessionLease for NoopSessionLease {
    async fn release(self: Box<Self>) -> Result<(), SessionPersistenceError> {
        Ok(())
    }
}

/// Composite artifact+database ownership held by one SQLite writer.
pub struct OwnedWriteLease {
    nodes: Vec<Box<dyn SessionLease>>,
}

impl OwnedWriteLease {
    pub fn new(nodes: Vec<Box<dyn SessionLease>>) -> Self {
        Self { nodes }
    }

    pub fn single(node: Box<dyn SessionLease>) -> Self {
        Self { nodes: vec![node] }
    }

    /// Release every node even when one fails. Multiple causes are represented
    /// in one stable storage error because the shared Rust error enum has no
    /// AggregateError equivalent.
    pub async fn release(mut self) -> Result<(), SessionPersistenceError> {
        let mut failures = Vec::new();
        for node in self.nodes.drain(..) {
            if let Err(error) = node.release().await {
                failures.push(error.to_string());
            }
        }
        match failures.len() {
            0 => Ok(()),
            1 => Err(SessionPersistenceError::storage(
                "SESSION_STORAGE_FAILED",
                failures.remove(0),
            )),
            _ => Err(SessionPersistenceError::storage(
                "SESSION_STORAGE_FAILED",
                format!(
                    "SQLite write ownership release failed: {}",
                    failures.join("; ")
                ),
            )),
        }
    }
}

struct PosixLease {
    file: Option<File>,
}

#[async_trait]
impl SessionLease for PosixLease {
    async fn release(mut self: Box<Self>) -> Result<(), SessionPersistenceError> {
        // Closing the descriptor is the lock release. The file itself is never removed.
        drop(self.file.take());
        Ok(())
    }
}

#[cfg(windows)]
struct Win32Lease {
    handle: isize,
}

#[cfg(windows)]
#[async_trait]
impl SessionLease for Win32Lease {
    async fn release(self: Box<Self>) -> Result<(), SessionPersistenceError> {
        release_lock_handle_win32(self.handle)
            .await
            .map_err(|error| {
                SessionPersistenceError::storage("SESSION_STORAGE_FAILED", error.to_string())
            })
    }
}

#[cfg(unix)]
fn try_lock_exclusive(file: &File) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(unix)]
fn same_inode(file: &File, path: &Path) -> std::io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let held = file.metadata()?;
    let current = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    Ok(held.ino() == current.ino() && held.dev() == current.dev())
}

fn lock_contention(error: &std::io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(code) if code == libc::EAGAIN || code == libc::EWOULDBLOCK
    )
}

/// Acquire the artifact-directory kernel write lock.
///
/// POSIX uses non-blocking `flock(2)` on `session.lock` and verifies the locked
/// inode is still the path's inode. Windows uses the named kernel semaphore.
pub async fn acquire_session_write_lease(
    dir: impl AsRef<Path>,
    id: &SessionId,
) -> Result<Box<dyn SessionLease>, SessionPersistenceError> {
    let dir = dir.as_ref();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        // Owner-only like materializePosix's directories. Recursive creation is
        // idempotent for an existing directory and applies the mode to new components.
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder.create(dir)?;
    }
    #[cfg(not(unix))]
    std::fs::create_dir_all(dir)?;
    let path = dir.join(LEASE_FILENAME);
    #[cfg(windows)]
    {
        match acquire_lock_handle_win32(&path.to_string_lossy()).await {
            Ok(handle) => return Ok(Box::new(Win32Lease { handle })),
            Err(error) if error.code == "EBUSY" => {
                return Err(SessionPersistenceError::AlreadyOwned {
                    session_id: id.clone(),
                });
            }
            Err(error) => {
                return Err(SessionPersistenceError::storage(
                    "SESSION_STORAGE_FAILED",
                    error.to_string(),
                ));
            }
        }
    }
    #[cfg(unix)]
    {
        for _attempt in 0..3 {
            let file = OpenOptions::new().write(true).create(true).open(&path)?;
            if let Err(error) = try_lock_exclusive(&file) {
                drop(file);
                if lock_contention(&error) {
                    return Err(SessionPersistenceError::AlreadyOwned {
                        session_id: id.clone(),
                    });
                }
                return Err(error.into());
            }
            if same_inode(&file, &path)? {
                return Ok(Box::new(PosixLease { file: Some(file) }));
            }
            drop(file);
        }
        return Err(SessionPersistenceError::AlreadyOwned {
            session_id: id.clone(),
        });
    }
    #[cfg(not(any(unix, windows)))]
    {
        Err(SessionPersistenceError::storage(
            "SESSION_STORAGE_FAILED",
            "Session write leases are unsupported on this platform",
        ))
    }
}

fn escape_utf16_units(raw: &str, separators_as_dash: bool) -> String {
    let mut out = String::new();
    let mut separator_run = false;
    for unit in raw.encode_utf16() {
        let ch = char::from_u32(u32::from(unit));
        if separators_as_dash && matches!(ch, Some('/') | Some('\\') | Some(':')) {
            if !separator_run {
                out.push('-');
            }
            separator_run = true;
        } else if ch.is_some_and(|ch| {
            ch != '~' && (ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
        }) {
            out.push(ch.expect("checked by is_some_and"));
            separator_run = false;
        } else {
            out.push('~');
            out.push_str(&format!("{unit:04X}"));
            separator_run = false;
        }
    }
    out
}

/// Encode an arbitrary non-empty Rust string as one injectively escaped path segment.
pub fn encode_segment(raw: &str) -> Result<String, SessionPersistenceError> {
    if raw.is_empty() {
        return Err(SessionPersistenceError::InvalidArgument(
            "cannot encode an empty path segment".into(),
        ));
    }
    if raw == "." {
        return Ok("~002E".into());
    }
    if raw == ".." {
        return Ok("~002E~002E".into());
    }
    Ok(escape_utf16_units(raw, false))
}

/// Human-navigable project key, bounded to the oracle's 251-character slug.
pub fn project_key(cwd: &str) -> Result<String, SessionPersistenceError> {
    if cwd.is_empty() {
        return Err(SessionPersistenceError::InvalidArgument(
            "cannot encode an empty project path".into(),
        ));
    }
    let readable = escape_utf16_units(cwd, true);
    let slug = readable.trim_start_matches('-');
    let slug = if slug.is_empty() { "root" } else { slug };
    // The oracle bounds UTF-16 code units, not Unicode scalar values.
    let mut units = 0usize;
    let truncated: String = slug
        .chars()
        .take_while(|ch| {
            let width = ch.len_utf16();
            if units + width > 251 {
                return false;
            }
            units += width;
            true
        })
        .collect();
    Ok(format!("--{truncated}--"))
}

pub fn project_dir(
    root: impl AsRef<Path>,
    cwd: Option<&str>,
) -> Result<PathBuf, SessionPersistenceError> {
    match cwd {
        None => Ok(root.as_ref().join("_no-cwd")),
        Some(cwd) => Ok(root.as_ref().join(project_key(cwd)?)),
    }
}

pub fn session_dir(
    root: impl AsRef<Path>,
    cwd: Option<&str>,
    id: &SessionId,
) -> Result<PathBuf, SessionPersistenceError> {
    Ok(project_dir(root, cwd)?.join(encode_segment(id.as_str())?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_segments_and_projects_like_the_typescript_oracle() {
        assert_eq!(encode_segment("abcXYZ_019.-").unwrap(), "abcXYZ_019.-");
        assert_eq!(encode_segment(".").unwrap(), "~002E");
        assert_eq!(encode_segment("..").unwrap(), "~002E~002E");
        assert_eq!(encode_segment("a/b\\c~d").unwrap(), "a~002Fb~005Cc~007Ed");
        assert_eq!(project_key("/tmp/project").unwrap(), "--tmp-project--");
        assert_eq!(project_key("/").unwrap(), "--root--");
    }
}
