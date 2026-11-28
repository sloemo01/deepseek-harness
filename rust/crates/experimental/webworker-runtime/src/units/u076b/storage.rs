//! Process-wide mounted-filesystem slot.

use std::sync::{Arc, OnceLock, RwLock};

use crate::units::u052b::memory_vfs::MemoryVfs;

use super::error::NodeError;

/// Shared handle to the mounted in-memory filesystem.
pub type ActiveVfs = Arc<RwLock<MemoryVfs>>;

static ACTIVE: OnceLock<RwLock<Option<ActiveVfs>>> = OnceLock::new();

fn slot() -> &'static RwLock<Option<ActiveVfs>> {
    ACTIVE.get_or_init(|| RwLock::new(None))
}

/// Publish the filesystem the `node:fs` proxy reads.
pub fn set_active_vfs(vfs: ActiveVfs) {
    *slot().write().expect("active vfs slot poisoned") = Some(vfs);
}

/// Replace the slot with a fresh filesystem and return its handle.
pub fn mount_memory_vfs(vfs: MemoryVfs) -> ActiveVfs {
    let handle = Arc::new(RwLock::new(vfs));
    set_active_vfs(handle.clone());
    handle
}

/// Read the mounted filesystem, or fail with the oracle's exact diagnostic.
pub fn require_active_vfs() -> Result<ActiveVfs, NodeError> {
    slot()
        .read()
        .expect("active vfs slot poisoned")
        .clone()
        .ok_or_else(|| {
            NodeError::new(
                "webworker vfs: no filesystem is mounted; the worker entry must call setActiveVfs before any node:fs access",
            )
        })
}

/// Test hook/cleanup counterpart. The TypeScript oracle exposes no unmount; this
/// native-only helper is used by tests so independent cases cannot leak state.
#[cfg(test)]
pub fn clear_active_vfs() {
    *slot().write().expect("active vfs slot poisoned") = None;
}
