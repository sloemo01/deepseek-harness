//! Rust port of `packages/util/atomic-write` (unit `u077b`).
//!
//! Atomic file replacement and writer coordination.
//! [`write_file_atomic`] writes a random-suffix sibling with exclusive create
//! and the caller's permission bits, then renames it over the target, so
//! readers observe either the old or the new complete content and a replaced
//! file ends up with exactly the stated mode. [`with_file_lock`] serializes
//! cross-process writers of one file through a `wx`-created `<file>.lock`
//! sibling, so a read-modify-write cycle can never resurrect a state another
//! writer just replaced; readers stay lock-free because the rename commit is
//! atomic. A lock whose recorded holder process no longer exists is taken over.

use std::error::Error;
use std::fmt::{self, Display, Formatter};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use dsh_prelude::tokio::time::{Duration, sleep};

const WINDOWS_RENAME_RETRY_INITIAL_MS: u64 = 20;
const WINDOWS_RENAME_RETRY_MAX_MS: u64 = 200;
const WINDOWS_RENAME_RETRY_LIMIT: u32 = 8;

/// Whether Windows reported temporary interference with an atomic replacement.
fn is_transient_windows_rename_error(error: &io::Error) -> bool {
    if !cfg!(windows) {
        return false;
    }
    // EACCES, EBUSY, EPERM surface as PermissionDenied or OS-specific raw codes.
    matches!(error.kind(), io::ErrorKind::PermissionDenied)
        || matches!(error.raw_os_error(), Some(5 | 32 | 33))
}

/// Filesystem options for [`write_file_atomic`]; `mode` is required so the
/// permission decision stays visible at every call site.
#[derive(Debug, Clone, Copy)]
pub struct WriteFileAtomicOptions {
    /// Permission bits stamped on the fresh temp inode and carried through the
    /// rename (subject to the process umask, like every fresh inode).
    pub mode: u32,
    /// Permission bits for parent directories this call creates (subject to
    /// the umask; existing directories keep their mode). `None` uses the
    /// mkdir default — pass `0o700` when the tree holds user-private data.
    pub dir_mode: Option<u32>,
}

#[cfg(unix)]
fn write_exclusive(path: &Path, content: &[u8], mode: u32) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)?;
    use io::Write;
    file.write_all(content)
}

#[cfg(not(unix))]
fn write_exclusive(path: &Path, content: &[u8], _mode: u32) -> io::Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    use io::Write;
    file.write_all(content)
}

#[cfg(unix)]
fn create_dir_all_with_mode(path: &Path, dir_mode: Option<u32>) -> io::Result<()> {
    // Build the tree segment by segment so the mode applies to the directories
    // this call creates while existing directories keep theirs.
    use std::os::unix::fs::DirBuilderExt;
    let mut missing: Vec<&Path> = Vec::new();
    let mut cursor = path;
    loop {
        if cursor.exists() {
            break;
        }
        missing.push(cursor);
        match cursor.parent() {
            Some(parent) => cursor = parent,
            None => break,
        }
    }
    for dir in missing.into_iter().rev() {
        let mut builder = fs::DirBuilder::new();
        if let Some(mode) = dir_mode {
            builder.mode(mode);
        }
        match builder.create(dir) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

#[cfg(not(unix))]
fn create_dir_all_with_mode(path: &Path, _dir_mode: Option<u32>) -> io::Result<()> {
    fs::create_dir_all(path)
}

fn random_suffix() -> String {
    // Six random bytes rendered as hex, matching the TypeScript temp naming.
    let bytes: [u8; 6] = rand_bytes();
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn rand_bytes<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    fill_random(&mut out);
    out
}

#[cfg(unix)]
fn fill_random(buf: &mut [u8]) {
    use io::Read;
    if let Ok(mut urandom) = fs::File::open("/dev/urandom") {
        if urandom.read_exact(buf).is_ok() {
            return;
        }
    }
    fill_random_fallback(buf);
}

#[cfg(not(unix))]
fn fill_random(buf: &mut [u8]) {
    fill_random_fallback(buf);
}

fn fill_random_fallback(buf: &mut [u8]) {
    // xorshift seeded from the clock and pid: fallback only, never reached on unix.
    let mut state = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9e3779b97f4a7c15)
        ^ (std::process::id() as u64) << 32;
    for byte in buf.iter_mut() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        *byte = state as u8;
    }
}

/// Replace `filename` with `content` in one atomic step, creating parent
/// directories. See the module documentation for the full protocol contract.
pub async fn write_file_atomic(
    filename: impl AsRef<Path>,
    content: impl AsRef<[u8]>,
    options: WriteFileAtomicOptions,
) -> io::Result<()> {
    let filename = filename.as_ref();
    if let Some(parent) = filename.parent() {
        if !parent.as_os_str().is_empty() {
            create_dir_all_with_mode(parent, options.dir_mode)?;
        }
    }
    // TODO(settings-atomic-durability): Use a replacement that fsyncs the file
    // and parent directory and preserves owner-only permissions on Windows.
    let temp = PathBuf::from(format!("{}.{}.tmp", filename.display(), random_suffix()));
    let result = write_exclusive(&temp, content.as_ref(), options.mode)
        .and_then(|()| sync_rename_atomic_temp(&temp, filename));
    if let Err(error) = result {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    Ok(())
}

fn sync_rename_atomic_temp(temp: &Path, filename: &Path) -> io::Result<()> {
    // The async retry loop is for Windows transient interference; on other
    // platforms one rename attempt is the whole protocol.
    match fs::rename(temp, filename) {
        Ok(()) => Ok(()),
        Err(error) => {
            if is_transient_windows_rename_error(&error) {
                // Blocking retry loop is reached only on Windows, where the
                // caller is already off the async critical path.
                let mut delay = WINDOWS_RENAME_RETRY_INITIAL_MS;
                for retries in 0..WINDOWS_RENAME_RETRY_LIMIT {
                    std::thread::sleep(Duration::from_millis(delay));
                    delay = (delay * 2).min(WINDOWS_RENAME_RETRY_MAX_MS);
                    match fs::rename(temp, filename) {
                        Ok(()) => return Ok(()),
                        Err(retry_error) if retries + 1 >= WINDOWS_RENAME_RETRY_LIMIT => {
                            return Err(retry_error);
                        }
                        Err(_) => {}
                    }
                }
            }
            Err(error)
        }
    }
}

/// Whether the holder a `<pid>\n` record names is proven gone: a signal probe
/// finds no such process.
fn holder_exited(record: &str) -> bool {
    // Any other content is being written or was cut short, which proves nothing.
    if !record.ends_with('\n')
        || !record[..record.len() - 1]
            .chars()
            .all(|c| c.is_ascii_digit())
        || record.len() == 1
    {
        return false;
    }
    let pid: u64 = match record.trim().parse() {
        Ok(pid) => pid,
        Err(_) => return false,
    };
    // PID 0 addresses the caller's process group; the probe accepts only positive int32 PIDs.
    if pid == 0 || pid > 0x7fffffff {
        return false;
    }
    // This process is running; a probe that cannot see itself must not take over its own lock.
    if pid == std::process::id() as u64 {
        return false;
    }
    process_exists(pid as u32)
        .map(|exists| !exists)
        .unwrap_or(false)
}

/// Probe whether a process exists, mirroring `process.kill(pid, 0)` semantics:
/// `None` when the probe itself is inconclusive, `Some(false)` on ESRCH.
#[cfg(unix)]
fn process_exists(pid: u32) -> Option<bool> {
    // SAFETY: kill with signal 0 performs error checking without sending a signal.
    let result = unsafe { libc::kill(pid as libc::pid_t, 0) };
    if result == 0 {
        return Some(true);
    }
    let error = io::Error::last_os_error();
    match error.raw_os_error() {
        // EPERM means the process exists under another user.
        Some(1) => Some(true),
        Some(3) => Some(false), // ESRCH
        _ => None,
    }
}

#[cfg(not(unix))]
fn process_exists(_pid: u32) -> Option<bool> {
    None
}

/// The lock file's content, or `None` when it cannot be read.
fn read_lock_record(lock_path: &Path) -> Option<String> {
    fs::read_to_string(lock_path).ok()
}

fn sha256_hex_prefix(input: &str, hex_chars: usize) -> String {
    // Small SHA-256 implementation for the claim-file name; a full digest is
    // computed and then truncated exactly like `.digest('hex').slice(0, 16)`.
    let digest = sha256(input.as_bytes());
    digest[..hex_chars / 2]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Remove the lock when its recorded holder exited. See the TypeScript original
/// for the full takeover protocol; this port follows it step for step.
fn take_over_exited_lock(lock_path: &Path) -> io::Result<bool> {
    let record = match read_lock_record(lock_path) {
        Some(record) if holder_exited(&record) => record,
        _ => return Ok(false),
    };
    let claim = PathBuf::from(format!(
        "{}.takeover-{}",
        lock_path.display(),
        sha256_hex_prefix(&record, 16)
    ));
    match write_exclusive(
        &claim,
        format!("{}\n", std::process::id()).as_bytes(),
        0o600,
    ) {
        Ok(()) => {}
        Err(error) => {
            // Another contender owns the claim for this record, or Windows still
            // deletes the claim it released.
            if error.kind() == io::ErrorKind::AlreadyExists
                || error.kind() == io::ErrorKind::PermissionDenied
            {
                return Ok(false);
            }
            return Err(error);
        }
    }
    let result = (|| {
        if read_lock_record(lock_path).as_deref() != Some(record.as_str())
            || !holder_exited(&record)
        {
            return false;
        }
        if fs::remove_file(lock_path).is_err() {
            // Windows can refuse the removal while other software briefly holds
            // the file; the next attempt retries.
            return false;
        }
        true
    })();
    // A claim left behind names a record that is no longer the lock, so it
    // blocks no later takeover.
    let _ = fs::remove_file(&claim);
    Ok(result)
}

/// Retry cadence for a contended lock — robustness invariants of the
/// cross-process write protocol rather than deployment tunables.
const LOCK_RETRY_INITIAL_MS: u64 = 20;
const LOCK_RETRY_MAX_MS: u64 = 200;

/// How long a contender waits when the caller states no limit — sized for the
/// render-and-rename cycle every call site had when this package was written.
pub const DEFAULT_LOCK_WAIT_MS: u64 = 2_000;

/// Options for one [`with_file_lock`] acquisition.
#[derive(Debug, Clone, Default)]
pub struct FileLockOptions {
    /// Maximum time to wait for the lock, in milliseconds. State one when the
    /// holder's operation legitimately runs longer than file work. `None`
    /// waits [`DEFAULT_LOCK_WAIT_MS`].
    pub wait_ms: Option<u64>,
}

/// A [`with_file_lock`] acquisition failure. `FILE_LOCK_TIMEOUT`: another
/// writer still held the lock at the wait deadline and the operation did not
/// start, so the caller may retry after that writer finishes.
#[derive(Debug)]
pub struct FileLockError {
    /// The contended `<filename>.lock` path.
    pub lock_path: PathBuf,
}

impl FileLockError {
    /// Stable machine-routable failure class.
    pub const CODE: &'static str = "FILE_LOCK_TIMEOUT";
}

impl Display for FileLockError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "atomic-write: timed out waiting for the writer lock at {}",
            self.lock_path.display()
        )
    }
}

impl Error for FileLockError {}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Hold the cross-process writer lock for `filename` around one operation.
/// The parent directory must exist. Returns the operation's result; the lock
/// releases on both outcomes.
pub async fn with_file_lock<F, T>(
    filename: impl AsRef<Path>,
    operation: F,
    options: FileLockOptions,
) -> Result<T, WithFileLockError>
where
    F: std::future::Future<Output = T>,
{
    let filename = filename.as_ref();
    let lock_path = PathBuf::from(format!("{}.lock", filename.display()));
    let deadline_ms = now_ms() + options.wait_ms.unwrap_or(DEFAULT_LOCK_WAIT_MS);
    let mut delay = LOCK_RETRY_INITIAL_MS;
    let mut retried_unconfirmed_permission_error = false;
    loop {
        match write_exclusive(
            &lock_path,
            format!("{}\n", std::process::id()).as_bytes(),
            0o600,
        ) {
            Ok(()) => break,
            Err(error) => {
                let contention = is_lock_contention(&error, &lock_path);
                if !contention {
                    // Windows can release the competing lock between exclusive
                    // create and the existence probe.
                    if !(cfg!(windows)
                        && error.kind() == io::ErrorKind::PermissionDenied
                        && !retried_unconfirmed_permission_error)
                    {
                        return Err(WithFileLockError::Io(error));
                    }
                    retried_unconfirmed_permission_error = true;
                } else if take_over_exited_lock(&lock_path).map_err(WithFileLockError::Io)? {
                    continue;
                }
            }
        }
        if now_ms() >= deadline_ms {
            return Err(WithFileLockError::Timeout(FileLockError {
                lock_path: lock_path.clone(),
            }));
        }
        sleep(Duration::from_millis(delay)).await;
        delay = (delay * 2).min(LOCK_RETRY_MAX_MS);
    }
    let result = operation.await;
    let _ = fs::remove_file(&lock_path);
    Ok(result)
}

/// Whether an exclusive create found an existing lock.
fn is_lock_contention(error: &io::Error, lock_path: &Path) -> bool {
    if error.kind() == io::ErrorKind::AlreadyExists {
        return true;
    }
    if error.kind() != io::ErrorKind::PermissionDenied {
        return false;
    }
    // Keep the original EPERM authoritative when lock existence is unproven.
    lock_path.symlink_metadata().is_ok()
}

/// Failure of [`with_file_lock`]: acquisition timeout or an IO error.
#[derive(Debug)]
pub enum WithFileLockError {
    /// The lock was still held at the wait deadline.
    Timeout(FileLockError),
    /// Filesystem failure outside contention handling.
    Io(io::Error),
}

impl Display for WithFileLockError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Timeout(error) => Display::fmt(error, f),
            Self::Io(error) => Display::fmt(error, f),
        }
    }
}

impl Error for WithFileLockError {}

// Minimal SHA-256 compression function — enough for the takeover claim name,
// which needs only a stable content-derived digest.
fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64) * 8;
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in message.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_known_vectors() {
        // SHA-256("") and SHA-256("abc") from the specification.
        let empty = sha256(b"");
        assert_eq!(
            empty.iter().map(|b| format!("{b:02x}")).collect::<String>(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        let abc = sha256(b"abc");
        assert_eq!(
            abc.iter().map(|b| format!("{b:02x}")).collect::<String>(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn holder_exited_validates_record_shape() {
        assert!(!holder_exited("garbage"));
        assert!(!holder_exited("0\n"));
        assert!(!holder_exited(&format!("{}\n", std::process::id())));
        assert!(!holder_exited("99999999999999\n"));
    }

    #[dsh_prelude::tokio::test]
    async fn atomic_write_replaces_content() {
        let dir = std::env::temp_dir().join(format!("dsh-aw-test-{}", random_suffix()));
        let file = dir.join("nested").join("out.txt");
        write_file_atomic(
            &file,
            "hello",
            WriteFileAtomicOptions {
                mode: 0o600,
                dir_mode: Some(0o700),
            },
        )
        .await
        .unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "hello");
        write_file_atomic(
            &file,
            "world",
            WriteFileAtomicOptions {
                mode: 0o600,
                dir_mode: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "world");
        let _ = fs::remove_dir_all(&dir);
    }

    #[dsh_prelude::tokio::test]
    async fn file_lock_serializes_and_releases() {
        let dir = std::env::temp_dir().join(format!("dsh-aw-lock-{}", random_suffix()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("state.json");
        let result: Result<usize, _> =
            with_file_lock(&file, async { 42usize }, FileLockOptions::default()).await;
        assert_eq!(result.unwrap(), 42);
        assert!(!PathBuf::from(format!("{}.lock", file.display())).exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
