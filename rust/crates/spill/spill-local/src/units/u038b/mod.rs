//! Local filesystem spill backend ported from `packages/spill/spill-local`.
//!
//! Files are written below a private session-scoped directory with an
//! unpredictable exclusive owner-only file name. The startup cleanup sweep is
//! deliberately best-effort and refuses symlinked or group/world-writable
//! directories so planted filesystem entries cannot redirect deletion.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use dsh_spill_spill::units::u029b::{SaveTextSpill, SpillLocator, SpillRef, SpillStore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// Prefix shared by default-root creation and startup discovery.
pub const DEFAULT_ROOT_PREFIX: &str = "dsh-spill-";
const MS_PER_DAY: u64 = 24 * 60 * 60 * 1000;

/// Plugin configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    /// Root directory. Omitted uses a lazily-created private per-process temp root.
    pub root: Option<PathBuf>,
    /// Age after which files are swept; zero disables cleanup. Defaults to 30.
    #[serde(default = "default_cleanup_period_days")]
    pub cleanup_period_days: u64,
}

const fn default_cleanup_period_days() -> u64 {
    30
}

fn random_hex(bytes: usize) -> String {
    let uuid = Uuid::new_v4().simple().to_string();
    uuid[..bytes * 2].to_string()
}

fn random_alphanumeric(length: usize) -> String {
    let mut out = String::new();
    while out.len() < length {
        for ch in Uuid::new_v4().simple().to_string().chars() {
            if ch.is_ascii_alphanumeric() {
                out.push(ch);
                if out.len() == length {
                    break;
                }
            }
        }
    }
    out
}

static DEFAULT_ROOT: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();

/// Return the lazily-created private per-process spill root.
pub fn private_root() -> std::io::Result<PathBuf> {
    let slot = DEFAULT_ROOT.get_or_init(|| Mutex::new(None));
    let mut guard = slot.lock().expect("spill default root poisoned");
    if let Some(path) = guard.as_ref() {
        return Ok(path.clone());
    }
    let base = std::env::temp_dir();
    for _ in 0..32 {
        let candidate = base.join(format!("{DEFAULT_ROOT_PREFIX}{}", random_alphanumeric(6)));
        match fs::create_dir(&candidate) {
            Ok(()) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&candidate, fs::Permissions::from_mode(0o700))?;
                }
                *guard = Some(candidate.clone());
                return Ok(candidate);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "could not allocate a unique spill root",
    ))
}

/// Encode arbitrary text as one injective filesystem-safe path segment. This
/// mirrors the TypeScript UTF-16 code-unit escaping exactly for valid Unicode
/// strings: safe ASCII stays literal, every other code unit becomes `~XXXX`.
pub fn encode_segment(raw: &str) -> String {
    if raw.is_empty() {
        return "~".into();
    }
    if raw == "." {
        return "~002E".into();
    }
    if raw == ".." {
        return "~002E~002E".into();
    }
    let mut out = String::new();
    for unit in raw.encode_utf16() {
        if let Some(ch) = char::from_u32(u32::from(unit)) {
            if ch != '~' && (ch.is_ascii_alphanumeric() || ch == '.' || ch == '_' || ch == '-') {
                out.push(ch);
                continue;
            }
        }
        out.push_str(&format!("~{unit:04X}"));
    }
    out
}

/// Stable session-scoped directory below a spill root.
pub fn session_dir(root: &Path, session_id: &str) -> PathBuf {
    let digest = Sha256::digest(session_id.as_bytes());
    root.join(format!("session-{}", hex::encode(&digest[..6])))
}

/// Inputs needed to save one local spill file.
pub struct SaveTextOptions<'a> {
    pub root: &'a Path,
    pub session_id: &'a str,
    pub suggested_name: &'a str,
    pub content: &'a str,
}

/// A written spill file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedText {
    pub path: PathBuf,
    pub bytes: usize,
}

/// Write text to a fresh 0600 file below its private session directory.
pub fn save_text_file(options: SaveTextOptions<'_>) -> std::io::Result<SavedText> {
    let dir = session_dir(options.root, options.session_id);
    let path = dir.join(format!(
        "{}-{}",
        random_hex(6),
        encode_segment(options.suggested_name)
    ));
    loop {
        fs::create_dir_all(&dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
        }
        let mut open = OpenOptions::new();
        open.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            open.mode(0o600);
        }
        match open.open(&path) {
            Ok(mut file) => {
                file.write_all(options.content.as_bytes())?;
                file.sync_all()?;
                return Ok(SavedText {
                    path,
                    bytes: options.content.len(),
                });
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        }
    }
}

/// A one-argument warning sink. Warning failures are contained by the sweep.
pub type WarnFn<'a> = &'a dyn Fn(&str);

fn warn_safely(warn: WarnFn<'_>, message: &str) {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| warn(message))).ok();
}

#[cfg(unix)]
fn trusted_directory(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    metadata.is_dir()
        && metadata.uid() == unsafe { libc::geteuid() }
        && (metadata.mode() & 0o022) == 0
}

#[cfg(not(unix))]
fn trusted_directory(metadata: &fs::Metadata) -> bool {
    metadata.is_dir()
}

fn protected_ancestors(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let uid = unsafe { libc::geteuid() };
        let mut child = path.to_path_buf();
        let mut child_uid = match fs::symlink_metadata(&child) {
            Ok(metadata) => metadata.uid(),
            Err(_) => return false,
        };
        loop {
            let Some(parent) = child.parent().map(Path::to_path_buf) else {
                return true;
            };
            if parent == child {
                return true;
            }
            let Ok(metadata) = fs::symlink_metadata(&parent) else {
                return false;
            };
            if !metadata.is_dir() {
                return false;
            }
            let writable_by_others = (metadata.mode() & 0o022) != 0;
            let sticky = (metadata.mode() & 0o1000) != 0;
            if writable_by_others && !sticky {
                return false;
            }
            if writable_by_others && child_uid != uid {
                return false;
            }
            child_uid = metadata.uid();
            child = parent;
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        true
    }
}

#[derive(Debug, Clone)]
struct ResolvedRoot {
    path: PathBuf,
    identity: String,
}

fn root_identity(_path: &Path, metadata: &fs::Metadata) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        format!("{}:{}", metadata.dev(), metadata.ino())
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        _path.to_string_lossy().to_lowercase()
    }
}

fn resolve_root(path: &Path, allow_symlink: bool, warn: WarnFn<'_>) -> Option<ResolvedRoot> {
    let initial = fs::symlink_metadata(path).ok()?;
    if initial.file_type().is_symlink() {
        if !allow_symlink {
            return None;
        }
    } else if !trusted_directory(&initial) {
        warn_safely(
            warn,
            &format!(
                "spill-local: skipped unsafe root {}: expected a directory owned by the current user and not writable by group or others",
                path.display()
            ),
        );
        return None;
    }
    let canonical = fs::canonicalize(path).ok()?;
    let metadata = fs::symlink_metadata(&canonical).ok()?;
    if !trusted_directory(&metadata) || !protected_ancestors(&canonical) {
        warn_safely(
            warn,
            &format!(
                "spill-local: skipped unsafe root {}: expected a current-user-owned directory with protected write and ancestor permissions",
                canonical.display()
            ),
        );
        return None;
    }
    Some(ResolvedRoot {
        identity: root_identity(&canonical, &metadata),
        path: canonical,
    })
}

/// One root to sweep, plus whether the root itself may be pruned once empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SweepRoot {
    pub path: PathBuf,
    pub prune_when_empty: bool,
}

fn is_default_root_name(name: &str) -> bool {
    name.len() == DEFAULT_ROOT_PREFIX.len() + 6
        && name.starts_with(DEFAULT_ROOT_PREFIX)
        && name[DEFAULT_ROOT_PREFIX.len()..]
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric())
}

fn is_session_dir_name(name: &str) -> bool {
    name.len() == 20
        && name.starts_with("session-")
        && name[8..]
            .chars()
            .all(|ch| ch.is_ascii_digit() || ('a'..='f').contains(&ch))
}

fn mtime_ms(metadata: &fs::Metadata) -> u64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

fn unlink_idempotent(path: &Path, warn: WarnFn<'_>) {
    match fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => warn_safely(
            warn,
            &format!("spill-local: failed to delete {}: {error}", path.display()),
        ),
    }
}

fn sweep_session_dir(dir: &Path, cutoff_ms: u64, warn: WarnFn<'_>) -> bool {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            warn_safely(
                warn,
                &format!("spill-local: failed to read {}: {error}", dir.display()),
            );
            return false;
        }
    };
    let mut remaining = 0usize;
    for entry in entries.flatten() {
        remaining += 1;
        let path = entry.path();
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) => {
                if error.kind() == std::io::ErrorKind::NotFound {
                    remaining -= 1;
                } else {
                    warn_safely(
                        warn,
                        &format!("spill-local: failed to stat {}: {error}", path.display()),
                    );
                }
                continue;
            }
        };
        if !metadata.is_file() || mtime_ms(&metadata) >= cutoff_ms {
            continue;
        }
        unlink_idempotent(&path, warn);
        remaining -= 1;
    }
    remaining == 0
}

/// Best-effort cleanup sweep. Every filesystem and warning-sink failure is
/// contained; the function itself never fails.
pub fn sweep_spill_roots(roots: &[SweepRoot], cutoff_ms: u64, warn: WarnFn<'_>) {
    let mut trusted = Vec::<(String, SweepRoot)>::new();
    for candidate in roots {
        let Some(resolved) = resolve_root(&candidate.path, false, warn) else {
            continue;
        };
        if let Some((_, existing)) = trusted
            .iter_mut()
            .find(|(identity, _)| *identity == resolved.identity)
        {
            existing.prune_when_empty &= candidate.prune_when_empty;
        } else {
            trusted.push((
                resolved.identity,
                SweepRoot {
                    path: resolved.path,
                    prune_when_empty: candidate.prune_when_empty,
                },
            ));
        }
    }
    for (_, root) in trusted {
        let entries = match fs::read_dir(&root.path) {
            Ok(entries) => entries,
            Err(error) => {
                if error.kind() != std::io::ErrorKind::NotFound {
                    warn_safely(
                        warn,
                        &format!(
                            "spill-local: failed to read root {}: {error}",
                            root.path.display()
                        ),
                    );
                }
                continue;
            }
        };
        let mut root_emptiable = true;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !is_session_dir_name(&name) {
                root_emptiable = false;
                continue;
            }
            let dir = entry.path();
            let Ok(metadata) = fs::symlink_metadata(&dir) else {
                continue;
            };
            if !trusted_directory(&metadata) {
                warn_safely(
                    warn,
                    &format!(
                        "spill-local: skipped unsafe session directory {}",
                        dir.display()
                    ),
                );
                root_emptiable = false;
                continue;
            }
            if !sweep_session_dir(&dir, cutoff_ms, warn) {
                root_emptiable = false;
                continue;
            }
            if fs::remove_dir(&dir).is_err() {
                root_emptiable = false;
            }
        }
        if root.prune_when_empty && root_emptiable {
            let _ = fs::remove_dir(&root.path);
        }
    }
}

/// Discover trusted prior `dsh-spill-<6 chars>` roots directly below `base`.
pub fn discover_default_roots(base: &Path, warn: WarnFn<'_>) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(base) else {
        warn_safely(
            warn,
            &format!(
                "spill-local: failed to scan {} for default roots",
                base.display()
            ),
        );
        return Vec::new();
    };
    let mut roots = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !is_default_root_name(&name) {
            continue;
        }
        if let Some(root) = resolve_root(&entry.path(), false, warn) {
            roots.push(root.path);
        }
    }
    roots
}

/// Gather and de-duplicate trusted roots for one startup sweep.
pub fn gather_sweep_roots(
    active_root: &Path,
    default_roots_base: &Path,
    warn: WarnFn<'_>,
) -> Vec<SweepRoot> {
    let mut roots = Vec::<(String, SweepRoot)>::new();
    for path in discover_default_roots(default_roots_base, warn) {
        if let Some(resolved) = resolve_root(&path, false, warn) {
            roots.push((
                resolved.identity,
                SweepRoot {
                    path: resolved.path,
                    prune_when_empty: true,
                },
            ));
        }
    }
    if let Some(active) = resolve_root(active_root, true, warn) {
        roots.retain(|(identity, _)| *identity != active.identity);
        roots.push((
            active.identity,
            SweepRoot {
                path: active.path,
                prune_when_empty: false,
            },
        ));
    }
    roots.into_iter().map(|(_, root)| root).collect()
}

/// Host-filesystem spill backend.
pub struct LocalSpillStore {
    pub root: PathBuf,
    pub config: Config,
}

impl LocalSpillStore {
    pub fn new(config: Config) -> std::io::Result<Self> {
        let root = match &config.root {
            Some(root) => fs::canonicalize(root).unwrap_or_else(|_| root.clone()),
            None => private_root()?,
        };
        Ok(Self { root, config })
    }

    /// Run the one-shot cleanup sweep. This method is best-effort and never
    /// throws, matching the TypeScript startup sweep contract.
    pub fn run_cleanup(&self, warn: WarnFn<'_>) {
        if self.config.cleanup_period_days == 0 {
            return;
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let cutoff = now.saturating_sub(self.config.cleanup_period_days * MS_PER_DAY);
        let roots = gather_sweep_roots(&self.root, &std::env::temp_dir(), warn);
        sweep_spill_roots(&roots, cutoff, warn);
    }
}

#[async_trait]
impl SpillStore for LocalSpillStore {
    async fn save_text(&self, input: SaveTextSpill) -> std::io::Result<SpillRef> {
        let saved = save_text_file(SaveTextOptions {
            root: &self.root,
            session_id: &input.owner.session_id,
            suggested_name: &input.suggested_name,
            content: &input.content,
        })?;
        Ok(SpillRef {
            locator: SpillLocator(saved.path.to_string_lossy().to_string()),
            bytes: saved.bytes,
            retrieval_hint: "Use read with offset/limit, or grep this path to search within it."
                .into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_encoding_is_injective_and_traversal_safe() {
        assert_eq!(encode_segment(""), "~");
        assert_eq!(encode_segment("."), "~002E");
        assert_eq!(encode_segment(".."), "~002E~002E");
        assert_eq!(encode_segment("a/b\\c"), "a~002Fb~005Cc");
        assert_eq!(encode_segment("ok_name-1.txt"), "ok_name-1.txt");
    }

    #[test]
    fn session_directory_is_sha256_prefix() {
        let dir = session_dir(Path::new("/tmp/root"), "session");
        assert!(dir.to_string_lossy().starts_with("/tmp/root/session-"));
        assert_eq!(dir.file_name().unwrap().len(), 20);
    }

    #[test]
    fn save_text_persists_verbatim_utf8() {
        let root = std::env::temp_dir().join(format!("dsh-spill-test-{}", random_hex(6)));
        fs::create_dir(&root).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let saved = save_text_file(SaveTextOptions {
            root: &root,
            session_id: "s",
            suggested_name: "x.txt",
            content: "hello 😀",
        })
        .unwrap();
        assert_eq!(fs::read_to_string(&saved.path).unwrap(), "hello 😀");
        assert_eq!(saved.bytes, 10);
        let _ = fs::remove_dir_all(root);
    }
}
