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

/// Directory handle returned by `opendir`; consumers only enumerate and close.
pub trait VfsDir {
    /// The path the handle was opened on.
    fn path(&self) -> &str;
    fn close(&mut self);
    /// Read the next entry name, or `None` at the end.
    fn read(&mut self) -> Option<String>;
}

/// File handle returned by `open`; the roster writes, syncs, and closes.
pub trait VfsFileHandle {
    fn write(&mut self, data: &[u8]) -> Result<usize, String>;
    fn write_file(&mut self, data: &[u8]) -> Result<(), String>;
    fn read_file(&self, options: VfsReadOptions) -> Result<Vec<u8>, String>;
    fn truncate(&mut self, length: Option<u64>) -> Result<(), String>;
    fn chmod(&mut self, mode: u32) -> Result<(), String>;
    fn stat(&self, options: VfsStatOptions) -> Result<VfsStats, String>;
    fn sync(&mut self) -> Result<(), String>;
    fn datasync(&mut self) -> Result<(), String>;
    fn close(&mut self) -> Result<(), String>;
}

/// Open-file identity used by synchronous Node-style descriptors.
pub trait VfsOpenFile {
    /// Whether reads are allowed by the flags used at open time.
    fn readable(&self) -> bool;
    /// Whether writes and truncation are allowed by the flags used at open time.
    fn writable(&self) -> bool;
    /// Whether each write targets the current end of the opened file.
    fn append(&self) -> bool;
    /// Read bytes from the opened file identity: at most `length` bytes from
    /// the absolute byte offset `position`.
    fn read(&self, position: u64, length: u64) -> Vec<u8>;
    /// Write bytes to the opened file identity, returning the count written.
    /// `position` is ignored for append descriptors.
    fn write(&mut self, position: u64, data: &[u8]) -> usize;
    /// Resize the opened file, zero-filling growth.
    fn truncate(&mut self, length: u64);
    /// Change permission bits on the opened file identity.
    fn chmod(&mut self, mode: u32);
    /// Read metadata from the opened file identity, including after rename or unlink.
    fn stat(&self) -> VfsStats;
    /// Read BigInt metadata from the opened file identity.
    fn stat_bigint(&self) -> VfsBigIntStats;
}

/// Files registered by path and size whose bytes arrive with one archive on
/// the first asynchronous read of any of them.
pub trait VfsDeferredArchive {
    /// Archive name quoted in refusals and fetch failures.
    fn name(&self) -> &str;
    /// Virtual directory the archive's relative entry names mount under.
    fn root(&self) -> &str;
    /// Every regular file the archive carries; anything else in it refuses the archive.
    fn files(&self) -> &[VfsDeferredFile];
    /// Fetch the archive, returning the uncompressed ustar bytes.
    fn load(&self) -> Result<Vec<u8>, String>;
}

/// Durable observer attached to the synchronous VFS.
pub trait VfsMutationSink {
    /// Record one completed mutation without delaying its caller.
    fn record(&mut self, mutation: VfsMutation);
    /// Settle all previously recorded mutations. Implementations report
    /// persistence failures and stop mirroring rather than rejecting, because
    /// the in-memory mutation has already committed.
    fn flush(&mut self);
}

/// Usage counters of the in-memory filesystem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VfsUsage {
    pub files: u64,
    pub directories: u64,
    pub bytes: u64,
}
