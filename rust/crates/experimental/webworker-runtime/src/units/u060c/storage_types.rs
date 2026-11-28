//! Filesystem interfaces shared by every VFS backend, ported from
//! `packages/experimental/webworker-runtime/src/storage/types.ts`.
//!
//! Errors carry Node's `code` values because roster plugins branch on them
//! (`ENOENT` for optional files, `EACCES` for read-only trees).

/// Encodings the VFS accepts where Node accepts any `BufferEncoding`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VfsEncoding {
    Utf8,
}

/// Read options accepted by both the sync and promise faces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VfsReadOptions {
    pub encoding: Option<VfsEncoding>,
}

/// Node-compatible error with a `code`, as roster plugins expect.
pub trait VfsErrorLike {
    fn code(&self) -> &str;
    fn path(&self) -> &str;
    fn syscall(&self) -> &str;
}

/// Subset of `fs.Stats` the roster reads.
#[derive(Debug, Clone, PartialEq)]
pub struct VfsStats {
    pub size: u64,
    /// Stable file identity across rename and hard links; recreation receives another value.
    pub ino: u64,
    pub mtime_ms: f64,
    pub ctime_ms: f64,
    pub atime_ms: f64,
    pub birthtime_ms: f64,
    pub mode: u32,
    pub file: bool,
    pub directory: bool,
    pub symbolic_link: bool,
    pub fifo: bool,
    pub socket: bool,
    pub block_device: bool,
    pub character_device: bool,
}

impl VfsStats {
    pub fn is_file(&self) -> bool {
        self.file
    }
    pub fn is_directory(&self) -> bool {
        self.directory
    }
    pub fn is_symbolic_link(&self) -> bool {
        self.symbolic_link
    }
    pub fn is_fifo(&self) -> bool {
        self.fifo
    }
    pub fn is_socket(&self) -> bool {
        self.socket
    }
    pub fn is_block_device(&self) -> bool {
        self.block_device
    }
    pub fn is_character_device(&self) -> bool {
        self.character_device
    }
}

/// Stats as Node returns them under `{ bigint: true }`.
///
/// The filesystem service stats every target this way and then does arithmetic
/// on `mode` and builds its version token from `dev:ino:size:mtimeNs:ctimeNs`,
/// so these fields are load-bearing rather than decorative.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VfsBigIntStats {
    pub size: u64,
    pub mode: u64,
    /// One virtual device holds the whole image.
    pub dev: u64,
    /// File identity retained across rename and hard links; recreation gets a new one.
    pub ino: u64,
    pub nlink: u64,
    pub mtime_ms: u64,
    pub mtime_ns: u64,
    pub ctime_ms: u64,
    pub ctime_ns: u64,
    pub atime_ms: u64,
    pub atime_ns: u64,
    pub birthtime_ms: u64,
    pub birthtime_ns: u64,
    pub file: bool,
    pub directory: bool,
    pub symbolic_link: bool,
    pub fifo: bool,
    pub socket: bool,
    pub block_device: bool,
    pub character_device: bool,
}

impl VfsBigIntStats {
    pub fn is_file(&self) -> bool {
        self.file
    }
    pub fn is_directory(&self) -> bool {
        self.directory
    }
    pub fn is_symbolic_link(&self) -> bool {
        self.symbolic_link
    }
    pub fn is_fifo(&self) -> bool {
        self.fifo
    }
    pub fn is_socket(&self) -> bool {
        self.socket
    }
    pub fn is_block_device(&self) -> bool {
        self.block_device
    }
    pub fn is_character_device(&self) -> bool {
        self.character_device
    }
}

/// Stat option Node reads; `bigint` selects [`VfsBigIntStats`].
#[derive(Debug, Clone, Copy, Default)]
pub struct VfsStatOptions {
    pub bigint: bool,
}

/// Write options the roster passes; `flag` decides create and truncate behavior.
#[derive(Debug, Clone, Default)]
pub struct VfsWriteOptions {
    pub encoding: Option<VfsEncoding>,
    pub mode: Option<u32>,
    pub flag: Option<String>,
}

/// Explicit metadata for image or durable-store hydration.
#[derive(Debug, Clone, Copy, Default)]
pub struct VfsSeedOptions {
    pub mode: Option<u32>,
    pub mtime_ms: Option<f64>,
}

/// Directory entry as `readdir` with `withFileTypes` reports it.
#[derive(Debug, Clone)]
pub struct VfsDirent {
    pub name: String,
    pub parent_path: String,
    pub file: bool,
    pub directory: bool,
    pub symbolic_link: bool,
}

impl VfsDirent {
    pub fn is_file(&self) -> bool {
        self.file
    }
    pub fn is_directory(&self) -> bool {
        self.directory
    }
    pub fn is_symbolic_link(&self) -> bool {
        self.symbolic_link
    }
}

/// One completed change to the authoritative in-memory filesystem.
///
/// A durable mirror receives the post-write bytes, virtual permission bits, and
/// optional append offset. Rename is represented as source removal plus complete
/// destination mkdir/write records, so a sink never receives a path without the
/// state needed to materialize it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VfsMutation {
    Write {
        path: String,
        bytes: Vec<u8>,
        mode: u32,
        entry_changed: bool,
        appended_from: Option<u64>,
    },
    Mkdir {
        path: String,
        mode: u32,
    },
    Remove {
        path: String,
    },
    Chmod {
        path: String,
        mode: u32,
    },
}

/// One file a lazy archive carries, by its path relative to the archive root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VfsDeferredFile {
    /// Entry name inside the archive, relative to the archive root.
    pub path: String,
    /// Byte length the archive must hold for this entry.
    pub size: u64,
}
