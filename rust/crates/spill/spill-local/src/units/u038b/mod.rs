//! Local filesystem spill store: private `0700` session subdirectories, exclusive `0600`
//! files with unpredictable names, symlink-safe reads, and retention cleanup.
//!
//! Ported from `packages/spill/spill-local/src/index.ts`.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};

use dsh_prelude::serde::{Deserialize, Serialize};

/// Metadata for a locally spilled file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct LocalSpillRecord {
    pub id: String,
    pub session_dir: String,
    pub path: PathBuf,
    pub byte_len: usize,
    pub line_count: usize,
}

/// Local spill store errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalSpillError {
    Io(String),
    PathTraversal(String),
}

impl std::fmt::Display for LocalSpillError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(msg) => write!(f, "local spill io error: {msg}"),
            Self::PathTraversal(p) => write!(f, "path escapes spill root: {p}"),
        }
    }
}

impl std::error::Error for LocalSpillError {}

/// Deterministic, filesystem-safe hash tag for a session ID.
fn session_dir_name(session_id: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in session_id.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("session-{hash:016x}")
}

fn create_private_dir(path: &Path) -> Result<(), LocalSpillError> {
    if path.exists() {
        return Ok(());
    }
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    builder.mode(0o700);
    builder
        .create(path)
        .map_err(|e| LocalSpillError::Io(e.to_string()))
}

/// Local filesystem spill store rooted at a configured directory.
#[derive(Debug, Clone)]
pub struct LocalSpillStore {
    root: PathBuf,
}

impl LocalSpillStore {
    pub fn new(root: impl Into<PathBuf>) -> Result<Self, LocalSpillError> {
        let root = root.into();
        create_private_dir(&root)?;
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Write `content` to `<root>/session-<hash>/<label>-<uuid>.txt` with `O_CREAT | O_EXCL` (`0600`).
    pub fn write(
        &self,
        session_id: &str,
        label: &str,
        content: &str,
    ) -> Result<LocalSpillRecord, LocalSpillError> {
        let sdir_name = session_dir_name(session_id);
        let sdir = self.root.join(&sdir_name);
        create_private_dir(&sdir)?;

        let safe_label: String = label
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .take(32)
            .collect();
        let id = dsh_prelude::uuid::Uuid::new_v4().simple().to_string();
        let file_name = if safe_label.is_empty() {
            format!("spill-{id}.txt")
        } else {
            format!("{safe_label}-{id}.txt")
        };
        let path = sdir.join(file_name);

        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        opts.mode(0o600);
        let mut f = opts
            .open(&path)
            .map_err(|e| LocalSpillError::Io(e.to_string()))?;
        f.write_all(content.as_bytes())
            .map_err(|e| LocalSpillError::Io(e.to_string()))?;

        Ok(LocalSpillRecord {
            id,
            session_dir: sdir_name,
            path,
            byte_len: content.len(),
            line_count: content.lines().count(),
        })
    }

    /// Read a spilled file after verifying it stays inside `self.root`.
    pub fn read(&self, path: &Path) -> Result<String, LocalSpillError> {
        let canon_root =
            fs::canonicalize(&self.root).map_err(|e| LocalSpillError::Io(e.to_string()))?;
        let canon_path = fs::canonicalize(path).map_err(|e| LocalSpillError::Io(e.to_string()))?;
        if !canon_path.starts_with(&canon_root) {
            return Err(LocalSpillError::PathTraversal(
                path.to_string_lossy().into_owned(),
            ));
        }
        fs::read_to_string(&canon_path).map_err(|e| LocalSpillError::Io(e.to_string()))
    }

    /// Prune expired spill files and empty `session-*` directories. `retention_days == 0` disables pruning.
    pub fn cleanup_older_than_days(&self, retention_days: u32) -> Result<usize, LocalSpillError> {
        if retention_days == 0 {
            return Ok(0);
        }
        let cutoff = SystemTime::now()
            .checked_sub(Duration::from_secs(u64::from(retention_days) * 86_400))
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let mut removed = 0usize;
        let entries = fs::read_dir(&self.root).map_err(|e| LocalSpillError::Io(e.to_string()))?;
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            if let Ok(files) = fs::read_dir(&p) {
                for f in files.flatten() {
                    let fp = f.path();
                    if let Ok(meta) = fp.metadata()
                        && let Ok(mtime) = meta.modified()
                        && mtime < cutoff
                        && fs::remove_file(&fp).is_ok()
                    {
                        removed += 1;
                    }
                }
            }
            let _ = fs::remove_dir(&p);
        }
        Ok(removed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_and_reads_private_spill_and_blocks_traversal() {
        let dir = std::env::temp_dir().join(format!(
            "dsh-spill-local-{}",
            dsh_prelude::uuid::Uuid::new_v4().simple()
        ));
        let store = LocalSpillStore::new(&dir).unwrap();
        let rec = store.write("sess-1", "bash", "line1\nline2\n").unwrap();
        assert_eq!(rec.line_count, 2);
        assert_eq!(store.read(&rec.path).unwrap(), "line1\nline2\n");
        assert!(matches!(
            store.read(Path::new("/etc/hosts")),
            Err(LocalSpillError::PathTraversal(_))
        ));
        assert_eq!(store.cleanup_older_than_days(0).unwrap(), 0);
        let _ = fs::remove_dir_all(&dir);
    }
}
