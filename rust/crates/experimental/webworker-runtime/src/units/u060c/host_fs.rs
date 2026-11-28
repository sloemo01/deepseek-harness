//! The in-host filesystem for shell runs: [`ShellFileSystem`] straight over
//! the mounted in-memory VFS, ported from `fs-access.ts`'s `hostFileSystem`.
//!
//! This implementation answers from memory, exactly as the oracle's does once
//! the VFS is mounted in its thread.

use std::cell::RefCell;
use std::rc::Rc;

use crate::units::u052b::memory_vfs::MemoryVfs;

use super::posix::resolve2;
use super::shell_types::{ShellDirent, ShellFileSystem, ShellFsError, ShellFsResult, ShellStats};

/// Adapt the crate's synchronous in-memory VFS to the shell filesystem face.
pub struct MemoryShellFs {
    vfs: RefCell<MemoryVfs>,
}

impl MemoryShellFs {
    pub fn new(vfs: MemoryVfs) -> Rc<Self> {
        Rc::new(Self {
            vfs: RefCell::new(vfs),
        })
    }

    fn convert(error: crate::units::u052b::memory_vfs::VfsError) -> ShellFsError {
        ShellFsError {
            code: error.code.to_string(),
            syscall: error.syscall.to_string(),
            path: error.path,
            message: error.message,
        }
    }
}

impl ShellFileSystem for MemoryShellFs {
    fn stat(&self, path: &str) -> Option<ShellStats> {
        // Absence is the answer callers branch on; every failure mode of the
        // in-memory backend is also "this path holds nothing readable".
        let stats = self.vfs.borrow().stat(path).ok()?;
        Some(ShellStats {
            directory: stats.is_directory(),
            size: stats.size,
            mtime_ms: stats.mtime_ms,
        })
    }

    fn list(&self, path: &str) -> ShellFsResult<Vec<ShellDirent>> {
        let vfs = self.vfs.borrow();
        let mut names = vfs.readdir(path).map_err(|e| Self::convert(e))?;
        names.sort();
        let mut entries = Vec::new();
        for name in names {
            let directory = vfs
                .stat(&resolve2(path, &name))
                .map(|stats| stats.is_directory())
                .unwrap_or(false);
            entries.push(ShellDirent { name, directory });
        }
        Ok(entries)
    }

    fn read_text(&self, path: &str) -> ShellFsResult<String> {
        if self.stat(path).is_some_and(|stats| stats.directory) {
            return Err(ShellFsError {
                code: "EISDIR".to_string(),
                syscall: "read".to_string(),
                path: path.to_string(),
                message: format!("EISDIR: read failed, read '{path}'"),
            });
        }
        self.vfs
            .borrow()
            .read_to_string(path)
            .map_err(Self::convert)
    }

    fn write_text(&self, path: &str, text: &str, append: bool) -> ShellFsResult<()> {
        let mut vfs = self.vfs.borrow_mut();
        if append {
            vfs.append_file(path, text.as_bytes())
                .map_err(Self::convert)
        } else {
            vfs.write_text(path, text).map_err(Self::convert)
        }
    }

    fn mkdir(&self, path: &str, recursive: bool) -> ShellFsResult<()> {
        self.vfs
            .borrow_mut()
            .mkdir(path, recursive, None)
            .map_err(Self::convert)
    }

    fn remove(&self, path: &str, recursive: bool, force: bool) -> ShellFsResult<()> {
        self.vfs
            .borrow_mut()
            .rm(path, recursive, force)
            .map_err(Self::convert)
    }

    fn rename(&self, from: &str, to: &str) -> ShellFsResult<()> {
        self.vfs
            .borrow_mut()
            .rename(from, to)
            .map_err(Self::convert)
    }
}
