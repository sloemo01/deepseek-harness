//! In-memory virtual filesystem backing the worker's Node compatibility face.
//!
//! The implementation preserves the oracle's synchronous authority, hard-link
//! identity, mutation publication, lazy archive registration, image seeding,
//! and Node-shaped error codes. Rust exposes the asynchronous faces as inherent
//! `async` methods rather than as a JavaScript `promises` object.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use dsh_prelude::futures::FutureExt;
use dsh_prelude::futures::future::{BoxFuture, Shared};
use serde::{Deserialize, Serialize};

use crate::units::u052a::image_layout::IMAGE_OVERLAY_DIRECTORIES;
use crate::units::u052a::posix_path::{dirname, join, normalize, resolve};

pub const DEFAULT_FILE_MODE: u32 = 0o644;
pub const DEFAULT_DIRECTORY_MODE: u32 = 0o755;
const SEP: char = '/';

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as f64)
        .unwrap_or(0.0)
}

fn lock<'a, T>(mutex: &'a Mutex<T>) -> MutexGuard<'a, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Node-compatible filesystem error. Consumers branch on `code`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VfsError {
    pub code: String,
    pub path: String,
    pub syscall: String,
    pub message: String,
}

impl VfsError {
    pub fn new(
        code: impl Into<String>,
        syscall: impl Into<String>,
        path: impl Into<String>,
        detail: Option<String>,
    ) -> Self {
        let code = code.into();
        let syscall = syscall.into();
        let path = path.into();
        let message = format!(
            "{code}: {} failed, {syscall} '{path}'",
            detail.unwrap_or_else(|| syscall.clone())
        );
        Self {
            code,
            path,
            syscall,
            message,
        }
    }

    fn invalid_flags(flags: &str) -> Self {
        Self {
            code: "ERR_INVALID_ARG_VALUE".into(),
            path: String::new(),
            syscall: String::new(),
            message: format!("The argument 'flags' is invalid. Received '{flags}'"),
        }
    }

    fn deferred(syscall: &str, target: &str, archive: &str) -> Self {
        Self {
            code: "ERR_DSH_VFS_DEFERRED".into(),
            path: target.into(),
            syscall: syscall.into(),
            message: format!(
                "ERR_DSH_VFS_DEFERRED: {syscall} cannot wait for '{target}', which lazy archive {archive} supplies on its first asynchronous read"
            ),
        }
    }
}

impl fmt::Display for VfsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for VfsError {}

pub type VfsResult<T> = Result<T, VfsError>;

fn fail<T>(code: &str, syscall: &str, path: impl Into<String>) -> VfsResult<T> {
    Err(VfsError::new(code, syscall, path, None))
}

/// Plain stats shape. Time-valued JavaScript `Date` members project to their
/// millisecond values in Rust; all four times are identical in this VFS.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VfsStats {
    pub size: u64,
    pub ino: u64,
    #[serde(rename = "mtimeMs")]
    pub mtime_ms: f64,
    #[serde(rename = "ctimeMs")]
    pub ctime_ms: f64,
    #[serde(rename = "atimeMs")]
    pub atime_ms: f64,
    #[serde(rename = "birthtimeMs")]
    pub birthtime_ms: f64,
    pub mode: u32,
    directory: bool,
}

impl VfsStats {
    /// Synthetic stats for a missing path, used by stat watchers as the
    /// pre-create/post-delete comparison point.
    pub fn missing() -> Self {
        Self {
            size: 0,
            ino: 0,
            mtime_ms: 0.0,
            ctime_ms: 0.0,
            atime_ms: 0.0,
            birthtime_ms: 0.0,
            mode: 0,
            directory: false,
        }
    }

    pub fn is_file(&self) -> bool {
        !self.directory
    }
    pub fn is_directory(&self) -> bool {
        self.directory
    }
    pub fn is_symbolic_link(&self) -> bool {
        false
    }
    pub fn is_fifo(&self) -> bool {
        false
    }
    pub fn is_socket(&self) -> bool {
        false
    }
    pub fn is_block_device(&self) -> bool {
        false
    }
    pub fn is_character_device(&self) -> bool {
        false
    }
}

fn stats_of(size: u64, mtime_ms: f64, directory: bool, ino: u64, mode: u32) -> VfsStats {
    VfsStats {
        size,
        ino,
        mtime_ms,
        ctime_ms: mtime_ms,
        atime_ms: mtime_ms,
        birthtime_ms: mtime_ms,
        mode: (if directory { 0o040000 } else { 0o100000 }) | (mode & 0o777),
        directory,
    }
}

/// Stats shape selected by Node's `{ bigint: true }` option.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VfsBigIntStats {
    pub size: u64,
    pub mode: u64,
    pub dev: u64,
    pub ino: u64,
    pub nlink: u64,
    #[serde(rename = "mtimeMs")]
    pub mtime_ms: u64,
    #[serde(rename = "mtimeNs")]
    pub mtime_ns: u64,
    #[serde(rename = "ctimeMs")]
    pub ctime_ms: u64,
    #[serde(rename = "ctimeNs")]
    pub ctime_ns: u64,
    #[serde(rename = "atimeMs")]
    pub atime_ms: u64,
    #[serde(rename = "atimeNs")]
    pub atime_ns: u64,
    #[serde(rename = "birthtimeMs")]
    pub birthtime_ms: u64,
    #[serde(rename = "birthtimeNs")]
    pub birthtime_ns: u64,
    directory: bool,
}

impl VfsBigIntStats {
    pub fn is_file(&self) -> bool {
        !self.directory
    }
    pub fn is_directory(&self) -> bool {
        self.directory
    }
    pub fn is_symbolic_link(&self) -> bool {
        false
    }
    pub fn is_fifo(&self) -> bool {
        false
    }
    pub fn is_socket(&self) -> bool {
        false
    }
    pub fn is_block_device(&self) -> bool {
        false
    }
    pub fn is_character_device(&self) -> bool {
        false
    }
}

fn bigint_stats_of(
    size: u64,
    mtime_ms: f64,
    directory: bool,
    ino: u64,
    mode: u32,
    nlink: u64,
) -> VfsBigIntStats {
    let milliseconds = mtime_ms.trunc().max(0.0) as u64;
    let nanoseconds = milliseconds.saturating_mul(1_000_000);
    VfsBigIntStats {
        size,
        mode: u64::from((if directory { 0o040000 } else { 0o100000 }) | (mode & 0o777)),
        dev: 1,
        ino,
        nlink,
        mtime_ms: milliseconds,
        mtime_ns: nanoseconds,
        ctime_ms: milliseconds,
        ctime_ns: nanoseconds,
        atime_ms: milliseconds,
        atime_ns: nanoseconds,
        birthtime_ms: milliseconds,
        birthtime_ns: nanoseconds,
        directory,
    }
}

/// Directory entry reported by `readdir` with file types.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VfsDirent {
    pub name: String,
    pub parent_path: String,
    directory: bool,
}

impl VfsDirent {
    pub fn is_file(&self) -> bool {
        !self.directory
    }
    pub fn is_directory(&self) -> bool {
        self.directory
    }
    pub fn is_symbolic_link(&self) -> bool {
        false
    }
}

/// One committed mutation in the shape durable mirrors consume.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum VfsMutation {
    Write {
        path: String,
        bytes: Vec<u8>,
        mode: u32,
        #[serde(rename = "entryChanged")]
        entry_changed: bool,
        #[serde(rename = "appendedFrom", skip_serializing_if = "Option::is_none")]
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

pub type VfsMutationListener = Arc<dyn Fn(VfsMutation) + Send + Sync>;

/// Durable write-behind observer. Implementations report persistence failure
/// in their own sink; the in-memory mutation has already committed.
pub trait VfsMutationSink: Send + Sync {
    fn record(&self, mutation: VfsMutation);
    fn flush(&self) -> BoxFuture<'static, Result<(), String>>;
}

/// Loader for one lazy archive.
pub type VfsArchiveLoader =
    Arc<dyn Fn() -> Pin<Box<dyn Future<Output = Result<Vec<u8>, String>> + Send>> + Send + Sync>;

#[derive(Clone)]
pub struct VfsDeferredFileSpec {
    pub path: String,
    pub size: usize,
}

pub struct VfsDeferredArchive {
    pub name: String,
    pub root: String,
    pub files: Vec<VfsDeferredFileSpec>,
    pub load: VfsArchiveLoader,
}

type FetchFuture = Shared<BoxFuture<'static, Result<(), Arc<VfsError>>>>;

struct DeferredArchiveState {
    name: String,
    root: String,
    load: VfsArchiveLoader,
    files: BTreeMap<String, usize>,
    fetching: Mutex<Option<FetchFuture>>,
}

impl fmt::Debug for DeferredArchiveState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeferredArchiveState")
            .field("name", &self.name)
            .field("root", &self.root)
            .field("files", &self.files)
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
struct DeferredFile {
    size: usize,
    mode: u32,
    mtime_ms: f64,
    archive: Arc<DeferredArchiveState>,
}

#[derive(Debug)]
struct FileNode {
    bytes: Vec<u8>,
    mtime_ms: f64,
    mode: u32,
    identity: Option<u64>,
    /// Insertion-ordered path set: one entry normally, several for hard links.
    paths: Vec<String>,
}

impl FileNode {
    fn add_path(&mut self, path: &str) {
        if !self.paths.iter().any(|known| known == path) {
            self.paths.push(path.into());
        }
    }

    fn remove_path(&mut self, path: &str) {
        self.paths.retain(|known| known != path);
    }
}

#[derive(Debug)]
struct VfsState {
    files: BTreeMap<String, Arc<Mutex<FileNode>>>,
    deferred: BTreeMap<String, DeferredFile>,
    directories: BTreeSet<String>,
    directory_modes: BTreeMap<String, u32>,
    directory_mtimes: BTreeMap<String, f64>,
    identities: BTreeMap<String, u64>,
    last_identity: u64,
    temporaries: u64,
}

impl Default for VfsState {
    fn default() -> Self {
        Self {
            files: BTreeMap::new(),
            deferred: BTreeMap::new(),
            directories: BTreeSet::from(["/".into()]),
            directory_modes: BTreeMap::new(),
            directory_mtimes: BTreeMap::new(),
            identities: BTreeMap::new(),
            last_identity: 0,
            temporaries: 0,
        }
    }
}

#[derive(Debug)]
struct MemoryVfsInner {
    state: Mutex<VfsState>,
    sink: Mutex<Option<Arc<dyn VfsMutationSink>>>,
    listeners: Mutex<BTreeMap<u64, VfsMutationListener>>,
    next_listener: Mutex<u64>,
}

fn mutation_dispatcher() -> &'static Sender<Box<dyn FnOnce() + Send>> {
    static DISPATCHER: OnceLock<Sender<Box<dyn FnOnce() + Send>>> = OnceLock::new();
    DISPATCHER.get_or_init(|| {
        let (sender, receiver) = channel::<Box<dyn FnOnce() + Send>>();
        thread::spawn(move || {
            while let Ok(task) = receiver.recv() {
                task();
            }
        });
        sender
    })
}

fn dispatch_mutation_listener(listener: VfsMutationListener, mutation: VfsMutation) {
    let _ = mutation_dispatcher().send(Box::new(move || {
        if catch_unwind(AssertUnwindSafe(|| listener(mutation))).is_err() {
            eprintln!("webworker vfs: mutation observer failed");
        }
    }));
}

fn publish_inner(inner: &Arc<MemoryVfsInner>, mutation: VfsMutation) {
    let sink = lock(&inner.sink).clone();
    if let Some(sink) = sink {
        let mutation_for_sink = mutation.clone();
        let _ = catch_unwind(AssertUnwindSafe(|| sink.record(mutation_for_sink)));
    }
    let listeners: Vec<VfsMutationListener> = lock(&inner.listeners).values().cloned().collect();
    for listener in listeners {
        dispatch_mutation_listener(listener, mutation.clone());
    }
}

fn key(path: &str) -> String {
    let absolute = normalize(&resolve(&[path]));
    if absolute.len() > 1 && absolute.ends_with(SEP) {
        absolute[..absolute.len() - 1].into()
    } else {
        absolute
    }
}

#[derive(Debug, Clone, Copy)]
pub struct OpenMode {
    readable: bool,
    writable: bool,
    append: bool,
    create: bool,
    truncate: bool,
    exclusive: bool,
}

/// Parse the Node string flags supported by the compatibility filesystem.
pub fn parse_open_mode(flags: &str) -> VfsResult<OpenMode> {
    let mut chars = flags.chars();
    let base = chars.next().unwrap_or('\0');
    let suffix: Vec<char> = chars.collect();
    let valid_suffix = suffix.iter().all(|flag| matches!(flag, '+' | 'x' | 's'));
    let unique_suffix = suffix.iter().collect::<BTreeSet<_>>().len() == suffix.len();
    if (!matches!(base, 'r' | 'w' | 'a') || !valid_suffix || !unique_suffix)
        || (base == 'r' && flags.contains('x'))
    {
        return Err(VfsError::invalid_flags(flags));
    }
    Ok(OpenMode {
        readable: base == 'r' || flags.contains('+'),
        writable: base != 'r' || flags.contains('+'),
        append: base == 'a',
        create: base == 'w' || base == 'a',
        truncate: base == 'w',
        exclusive: flags.contains('x'),
    })
}

fn resize(bytes: &[u8], length: usize) -> Vec<u8> {
    let mut resized = vec![0; length];
    let copied = length.min(bytes.len());
    resized[..copied].copy_from_slice(&bytes[..copied]);
    resized
}

fn touch_node(node: &mut FileNode) -> f64 {
    let now = now_ms();
    node.mtime_ms = now.max(node.mtime_ms + 1.0);
    node.mtime_ms
}

/// Synchronous in-memory filesystem authority. Cloning shares one filesystem.
#[derive(Clone)]
pub struct MemoryVfs {
    inner: Arc<MemoryVfsInner>,
}

impl fmt::Debug for MemoryVfs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = lock(&self.inner.state);
        f.debug_struct("MemoryVfs")
            .field("files", &state.files.len())
            .field("directories", &state.directories.len())
            .field("deferred", &state.deferred.len())
            .finish()
    }
}

impl Default for MemoryVfs {
    fn default() -> Self {
        Self::new()
    }
}

impl MemoryVfs {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(MemoryVfsInner {
                state: Mutex::new(VfsState::default()),
                sink: Mutex::new(None),
                listeners: Mutex::new(BTreeMap::new()),
                next_listener: Mutex::new(0),
            }),
        }
    }

    pub fn with_sink(sink: Arc<dyn VfsMutationSink>) -> Self {
        let vfs = Self::new();
        *lock(&vfs.inner.sink) = Some(sink);
        vfs
    }

    /// Settle the durable sink without changing in-memory success.
    pub async fn flush(&self) -> Result<(), String> {
        let sink = lock(&self.inner.sink).clone();
        match sink {
            Some(sink) => sink.flush().await,
            None => Ok(()),
        }
    }

    /// Observe committed runtime mutations. Image seeding is deliberately silent.
    pub fn subscribe<F>(&self, listener: F) -> impl Fn() + Send + 'static
    where
        F: Fn(VfsMutation) + Send + Sync + 'static,
    {
        let id = {
            let mut next = lock(&self.inner.next_listener);
            *next += 1;
            *next
        };
        lock(&self.inner.listeners).insert(id, Arc::new(listener));
        let inner = self.inner.clone();
        move || {
            lock(&inner.listeners).remove(&id);
        }
    }

    fn publish(&self, mutation: VfsMutation) {
        publish_inner(&self.inner, mutation);
    }

    fn publish_file(&self, node: &Arc<Mutex<FileNode>>, appended_from: Option<u64>) {
        let (paths, bytes, mode) = {
            let node = lock(node);
            (node.paths.clone(), node.bytes.clone(), node.mode)
        };
        for path in paths {
            self.publish(VfsMutation::Write {
                path,
                bytes: bytes.clone(),
                mode,
                entry_changed: false,
                appended_from,
            });
        }
    }

    fn replace_file(
        &self,
        node: &Arc<Mutex<FileNode>>,
        bytes: Vec<u8>,
        appended_from: Option<u64>,
    ) {
        {
            let mut node = lock(node);
            node.bytes = bytes;
            touch_node(&mut node);
        }
        self.publish_file(node, appended_from);
    }

    fn write_file_node(
        &self,
        node: &Arc<Mutex<FileNode>>,
        position: usize,
        data: &[u8],
        force_append: bool,
    ) -> usize {
        let (offset, previous_len) = {
            let node = lock(node);
            (
                if force_append {
                    node.bytes.len()
                } else {
                    position
                },
                node.bytes.len(),
            )
        };
        let mut bytes = {
            let node = lock(node);
            let mut bytes = vec![0; node.bytes.len().max(offset + data.len())];
            bytes[..node.bytes.len()].copy_from_slice(&node.bytes);
            bytes
        };
        bytes[offset..offset + data.len()].copy_from_slice(data);
        self.replace_file(
            node,
            bytes,
            (offset == previous_len).then_some(previous_len as u64),
        );
        data.len()
    }

    fn truncate_file(&self, node: &Arc<Mutex<FileNode>>, length: usize) {
        let bytes = {
            let node = lock(node);
            resize(&node.bytes, length)
        };
        self.replace_file(node, bytes, None);
    }

    fn chmod_file(&self, node: &Arc<Mutex<FileNode>>, mode: u32) {
        let (paths, bits) = {
            let mut node = lock(node);
            node.mode = mode & 0o777;
            (node.paths.clone(), node.mode)
        };
        for path in paths {
            self.publish(VfsMutation::Chmod { path, mode: bits });
        }
    }

    fn identity_of_file(&self, state: &mut VfsState, node: &Arc<Mutex<FileNode>>) -> u64 {
        let existing = lock(node).identity;
        if let Some(identity) = existing {
            return identity;
        }
        state.last_identity += 1;
        lock(node).identity = Some(state.last_identity);
        state.last_identity
    }

    fn identity_of_path(&self, state: &mut VfsState, target: &str) -> u64 {
        if let Some(identity) = state.identities.get(target) {
            return *identity;
        }
        state.last_identity += 1;
        state.identities.insert(target.into(), state.last_identity);
        state.last_identity
    }

    fn set_file(state: &mut VfsState, path: &str, node: Arc<Mutex<FileNode>>) {
        if let Some(previous) = state.files.get(path).cloned() {
            if Arc::ptr_eq(&previous, &node) {
                return;
            }
            lock(&previous).remove_path(path);
        }
        state.files.insert(path.into(), node.clone());
        lock(&node).add_path(path);
    }

    fn delete_file(state: &mut VfsState, path: &str) -> Option<Arc<Mutex<FileNode>>> {
        let node = state.files.remove(path)?;
        lock(&node).remove_path(path);
        Some(node)
    }

    fn create_file_in_state(
        &self,
        state: &mut VfsState,
        target: &str,
        bytes: Vec<u8>,
        mode: u32,
    ) -> Arc<Mutex<FileNode>> {
        let node = Arc::new(Mutex::new(FileNode {
            bytes: bytes.clone(),
            mtime_ms: now_ms(),
            mode,
            identity: None,
            paths: vec![],
        }));
        Self::set_file(state, target, node.clone());
        self.touch_directory_in_state(state, &dirname(target));
        self.publish(VfsMutation::Write {
            path: target.into(),
            bytes,
            mode,
            entry_changed: true,
            appended_from: None,
        });
        node
    }

    fn seed_directory_in_state(
        state: &mut VfsState,
        path: &str,
        mode: Option<u32>,
        mtime_ms: Option<f64>,
    ) -> VfsResult<()> {
        let target = key(path);
        if !state.directories.contains(&target) {
            let parent = dirname(&target);
            if parent != target {
                Self::seed_directory_in_state(state, &parent, None, None)?;
            }
            if state.files.contains_key(&target) || state.deferred.contains_key(&target) {
                return fail("EEXIST", "mkdir", target);
            }
            state.directories.insert(target.clone());
            state
                .directory_mtimes
                .insert(target.clone(), mtime_ms.unwrap_or_else(now_ms));
            let previous = state.directory_mtimes.get(&parent).copied();
            let now = now_ms();
            state
                .directory_mtimes
                .insert(parent, previous.map_or(now, |old| now.max(old + 1.0)));
        }
        if let Some(mode) = mode {
            state.directory_modes.insert(target.clone(), mode & 0o777);
        }
        if let Some(mtime) = mtime_ms {
            state.directory_mtimes.insert(target, mtime);
        }
        Ok(())
    }

    fn touch_directory_in_state(state: &mut VfsState, target: &str) {
        if !state.directories.contains(target) {
            return;
        }
        let previous = state.directory_mtimes.get(target).copied();
        let now = now_ms();
        state.directory_mtimes.insert(
            target.into(),
            previous.map_or(now, |old| now.max(old + 1.0)),
        );
    }

    fn forget_identity_in_state(state: &mut VfsState, target: &str) {
        state.identities.remove(target);
        let prefix = format!("{target}{SEP}");
        let keys: Vec<String> = state.identities.keys().cloned().collect();
        for known in keys {
            if known.starts_with(&prefix) {
                state.identities.remove(&known);
            }
        }
    }

    fn require_arrived_in_state(
        &self,
        state: &VfsState,
        syscall: &str,
        target: &str,
    ) -> VfsResult<()> {
        if let Some(file) = state.deferred.get(target) {
            return Err(VfsError::deferred(syscall, target, &file.archive.name));
        }
        Ok(())
    }

    /// Register files whose bytes arrive with one archive on their first async read.
    pub fn defer_archive(&self, archive: VfsDeferredArchive) -> VfsResult<()> {
        let mut state = lock(&self.inner.state);
        let root = key(&archive.root);
        let mut files = BTreeMap::new();
        for file in &archive.files {
            let target = key(&join(&[&root, &file.path]));
            if state.files.contains_key(&target)
                || state.directories.contains(&target)
                || state.deferred.contains_key(&target)
                || files.contains_key(&target)
            {
                return Err(VfsError {
                    code: "ERR_DSH_VFS_REGISTERED".into(),
                    syscall: "deferArchive".into(),
                    path: target.clone(),
                    message: format!(
                        "webworker vfs: {target} is already registered, so lazy archive {} cannot supply it",
                        archive.name
                    ),
                });
            }
            files.insert(target, file.size);
        }
        let state_archive = Arc::new(DeferredArchiveState {
            name: archive.name,
            root,
            load: archive.load,
            files: files.clone(),
            fetching: Mutex::new(None),
        });
        let mtime_ms = now_ms();
        for (target, size) in files {
            Self::seed_directory_in_state(&mut state, &dirname(&target), None, None)?;
            state.deferred.insert(
                target.clone(),
                DeferredFile {
                    size,
                    mode: DEFAULT_FILE_MODE,
                    mtime_ms,
                    archive: state_archive.clone(),
                },
            );
            Self::touch_directory_in_state(&mut state, &dirname(&target));
        }
        Ok(())
    }

    /// Future settling when the lazy archive supplying `path` has arrived.
    pub fn when_readable(&self, path: &str) -> Option<BoxFuture<'static, Result<(), VfsError>>> {
        let target = key(path);
        let archive = {
            let state = lock(&self.inner.state);
            state.deferred.get(&target).map(|file| file.archive.clone())
        }?;
        let fetching = {
            let mut slot = lock(&archive.fetching);
            if let Some(fetching) = slot.as_ref() {
                fetching.clone()
            } else {
                let inner = self.inner.clone();
                let archive_for_fetch = archive.clone();
                let future = async move {
                    fetch_archive(inner, archive_for_fetch)
                        .await
                        .map_err(Arc::new)
                }
                .boxed()
                .shared();
                *slot = Some(future.clone());
                future
            }
        };
        let archive_for_clear = archive.clone();
        Some(
            async move {
                let result = fetching.await;
                match result {
                    Ok(()) => Ok(()),
                    Err(error) => {
                        *lock(&archive_for_clear.fetching) = None;
                        Err((*error).clone())
                    }
                }
            }
            .boxed(),
        )
    }

    /// Read file bytes. Synchronous reads of deferred files are refused.
    pub fn read_file_sync(&self, path: &str) -> VfsResult<Vec<u8>> {
        let target = key(path);
        let state = lock(&self.inner.state);
        self.require_arrived_in_state(&state, "open", &target)?;
        if let Some(node) = state.files.get(&target) {
            return Ok(lock(node).bytes.clone());
        }
        if state.directories.contains(&target) {
            return fail("EISDIR", "read", target);
        }
        fail("ENOENT", "open", target)
    }

    /// Read using JavaScript `TextDecoder` semantics: malformed UTF-8 is replaced.
    pub fn read_file_sync_text(&self, path: &str) -> VfsResult<String> {
        Ok(String::from_utf8_lossy(&self.read_file_sync(path)?).into_owned())
    }

    pub fn exists_sync(&self, path: &str) -> bool {
        let target = key(path);
        let state = lock(&self.inner.state);
        state.files.contains_key(&target)
            || state.directories.contains(&target)
            || state.deferred.contains_key(&target)
    }

    pub fn stat_sync(&self, path: &str, bigint: bool) -> VfsResult<VfsStatsOrBigInt> {
        let target = key(path);
        let mut state = lock(&self.inner.state);
        let node = state.files.get(&target).cloned();
        let deferred = state.deferred.get(&target);
        let (size, mtime_ms, directory, mode) = if let Some(node) = &node {
            let node = lock(node);
            (node.bytes.len() as u64, node.mtime_ms, false, node.mode)
        } else if let Some(deferred) = deferred {
            (
                deferred.size as u64,
                deferred.mtime_ms,
                false,
                deferred.mode,
            )
        } else if state.directories.contains(&target) {
            (
                0,
                state.directory_mtimes.get(&target).copied().unwrap_or(0.0),
                true,
                state
                    .directory_modes
                    .get(&target)
                    .copied()
                    .unwrap_or(DEFAULT_DIRECTORY_MODE),
            )
        } else {
            return fail("ENOENT", "stat", target);
        };
        let identity = if let Some(node) = &node {
            self.identity_of_file(&mut state, node)
        } else {
            self.identity_of_path(&mut state, &target)
        };
        let nlink = node
            .as_ref()
            .map(|node| lock(node).paths.len() as u64)
            .unwrap_or(1);
        Ok(if bigint {
            VfsStatsOrBigInt::BigInt(bigint_stats_of(
                size, mtime_ms, directory, identity, mode, nlink,
            ))
        } else {
            VfsStatsOrBigInt::Plain(stats_of(size, mtime_ms, directory, identity, mode))
        })
    }

    pub fn realpath_sync(&self, path: &str) -> VfsResult<String> {
        let target = key(path);
        if !self.exists_sync(&target) {
            return fail("ENOENT", "realpath", target);
        }
        Ok(target)
    }

    pub fn readdir_sync(&self, path: &str, with_file_types: bool) -> VfsResult<Vec<VfsDirent>> {
        let target = key(path);
        let state = lock(&self.inner.state);
        if !state.directories.contains(&target) {
            if state.files.contains_key(&target) || state.deferred.contains_key(&target) {
                return fail("ENOTDIR", "scandir", target);
            }
            return fail("ENOENT", "scandir", target);
        }
        let prefix = if target == "/" {
            "/".into()
        } else {
            format!("{target}/")
        };
        let mut names = BTreeSet::new();
        for candidate in state
            .files
            .keys()
            .chain(state.deferred.keys())
            .chain(state.directories.iter())
        {
            if !candidate.starts_with(&prefix) || candidate == &target {
                continue;
            }
            let rest = &candidate[prefix.len()..];
            if rest.is_empty() {
                continue;
            }
            names.insert(rest.split(SEP).next().unwrap_or(rest).to_owned());
        }
        drop(state);
        let mut entries = Vec::new();
        for name in names {
            let child = join(&[&target, &name]);
            let directory = if with_file_types {
                match self.stat_sync(&child, false)? {
                    VfsStatsOrBigInt::Plain(stats) => stats.is_directory(),
                    VfsStatsOrBigInt::BigInt(stats) => stats.is_directory(),
                }
            } else {
                false
            };
            entries.push(VfsDirent {
                name,
                parent_path: target.clone(),
                directory,
            });
        }
        Ok(entries)
    }

    pub fn readdir_names_sync(&self, path: &str) -> VfsResult<Vec<String>> {
        Ok(self
            .readdir_sync(path, false)?
            .into_iter()
            .map(|entry| entry.name)
            .collect())
    }

    pub fn mkdir_sync(
        &self,
        path: &str,
        recursive: bool,
        mode: Option<u32>,
    ) -> VfsResult<Option<String>> {
        let target = key(path);
        let mut state = lock(&self.inner.state);
        if state.files.contains_key(&target) || state.deferred.contains_key(&target) {
            return fail("EEXIST", "mkdir", target);
        }
        if state.directories.contains(&target) {
            if recursive {
                return Ok(None);
            }
            return fail("EEXIST", "mkdir", target);
        }
        let parent = dirname(&target);
        if !state.directories.contains(&parent) && !recursive {
            return fail("ENOENT", "mkdir", target);
        }
        // Collect target first and then every missing ancestor. Creating in reverse
        // order reproduces the recursive oracle's parent-before-child mutation order.
        let mut missing = vec![target.clone()];
        let mut cursor = parent;
        while !state.directories.contains(&cursor) {
            if state.files.contains_key(&cursor) || state.deferred.contains_key(&cursor) {
                return fail("EEXIST", "mkdir", cursor);
            }
            missing.push(cursor.clone());
            let next = dirname(&cursor);
            if next == cursor {
                break;
            }
            cursor = next;
        }
        for directory in missing.iter().rev() {
            if state.files.contains_key(directory) || state.deferred.contains_key(directory) {
                return fail("EEXIST", "mkdir", directory.clone());
            }
            let bits = if directory == &target {
                mode.unwrap_or(DEFAULT_DIRECTORY_MODE) & 0o777
            } else {
                DEFAULT_DIRECTORY_MODE
            };
            Self::create_directory_in_state(&self.inner, &mut state, directory, bits);
        }
        Ok(Some(target))
    }

    fn create_directory_in_state(
        inner: &Arc<MemoryVfsInner>,
        state: &mut VfsState,
        target: &str,
        mode: u32,
    ) {
        state.directories.insert(target.into());
        Self::touch_directory_in_state(state, target);
        Self::touch_directory_in_state(state, &dirname(target));
        if mode != DEFAULT_DIRECTORY_MODE {
            state.directory_modes.insert(target.into(), mode);
        }
        publish_inner(
            inner,
            VfsMutation::Mkdir {
                path: target.into(),
                mode,
            },
        );
    }

    pub fn write_file_sync(
        &self,
        path: &str,
        data: impl Into<Vec<u8>>,
        mode: Option<u32>,
        flag: Option<&str>,
    ) -> VfsResult<()> {
        let target = key(path);
        let mut state = lock(&self.inner.state);
        self.require_arrived_in_state(&state, "open", &target)?;
        if state.directories.contains(&target) {
            return fail("EISDIR", "open", target);
        }
        if !state.directories.contains(&dirname(&target)) {
            return fail("ENOENT", "open", target);
        }
        let flag = flag.unwrap_or("w");
        let existing = state.files.get(&target).cloned();
        if flag.starts_with("wx") && existing.is_some() {
            return fail("EEXIST", "open", target);
        }
        let bytes = data.into();
        if flag.starts_with('a') {
            if let Some(node) = existing {
                self.write_file_node(&node, 0, &bytes, true);
            } else {
                let mode = mode.map_or(DEFAULT_FILE_MODE, |mode| mode & 0o777);
                self.create_file_in_state(&mut state, &target, bytes, mode);
            }
            return Ok(());
        }
        if let Some(node) = existing {
            self.replace_file(&node, bytes, None);
            return Ok(());
        }
        let mode = mode.map_or(DEFAULT_FILE_MODE, |mode| mode & 0o777);
        self.create_file_in_state(&mut state, &target, bytes, mode);
        Ok(())
    }

    pub fn write_text_sync(
        &self,
        path: &str,
        text: &str,
        mode: Option<u32>,
        flag: Option<&str>,
    ) -> VfsResult<()> {
        self.write_file_sync(path, text.as_bytes().to_vec(), mode, flag)
    }

    pub fn append_file_sync(&self, path: &str, data: impl Into<Vec<u8>>) -> VfsResult<()> {
        let target = key(path);
        let mut state = lock(&self.inner.state);
        self.require_arrived_in_state(&state, "open", &target)?;
        let bytes = data.into();
        if let Some(node) = state.files.get(&target).cloned() {
            self.write_file_node(&node, 0, &bytes, true);
            return Ok(());
        }
        drop(state);
        self.write_file_sync(&target, bytes, None, None)
    }

    /// Open and retain one file identity until its descriptor closes.
    pub fn open_file_sync(
        &self,
        path: &str,
        flags: &str,
        mode: Option<u32>,
    ) -> VfsResult<VfsOpenFile> {
        let target = key(path);
        let access = parse_open_mode(flags)?;
        let mut state = lock(&self.inner.state);
        self.require_arrived_in_state(&state, "open", &target)?;
        if state.directories.contains(&target) {
            return fail("EISDIR", "open", target);
        }
        let existing = state.files.get(&target).cloned();
        if access.exclusive && existing.is_some() {
            return fail("EEXIST", "open", target);
        }
        if !access.create && existing.is_none() {
            return fail("ENOENT", "open", target);
        }
        let node = if let Some(node) = existing {
            if access.truncate {
                self.truncate_file(&node, 0);
            }
            node
        } else {
            if !state.directories.contains(&dirname(&target)) {
                return fail("ENOENT", "open", target);
            }
            self.create_file_in_state(
                &mut state,
                &target,
                vec![],
                mode.map_or(DEFAULT_FILE_MODE, |mode| mode & 0o777),
            )
        };
        Ok(VfsOpenFile {
            inner: self.inner.clone(),
            vfs: self.clone(),
            node,
            path: target,
            readable: access.readable,
            writable: access.writable,
            append: access.append,
        })
    }

    /// Open a promise-style file handle. Directories open read-only.
    pub fn open(&self, path: &str, flags: &str, mode: Option<u32>) -> VfsResult<VfsFileHandle> {
        let target = key(path);
        if self.exists_sync(&target)
            && matches!(self.stat_sync(&target, false), Ok(VfsStatsOrBigInt::Plain(ref stats)) if stats.is_directory())
        {
            if !flags.starts_with('r') {
                return fail("EISDIR", "open", target);
            }
            return Ok(VfsFileHandle::directory(self.clone(), target));
        }
        let file = self.open_file_sync(&target, flags, mode)?;
        Ok(VfsFileHandle::file(self.clone(), target, file))
    }

    /// Open a directory snapshot handle.
    pub fn opendir(&self, path: &str) -> VfsResult<VfsDir> {
        let target = key(path);
        let entries = self.readdir_sync(&target, true)?;
        Ok(VfsDir {
            path: target,
            entries,
            cursor: std::sync::atomic::AtomicUsize::new(0),
        })
    }

    pub fn rename_sync(&self, from: &str, to: &str) -> VfsResult<()> {
        let source = key(from);
        let destination = key(to);
        let mut state = lock(&self.inner.state);
        self.require_arrived_in_state(&state, "rename", &source)?;
        self.require_arrived_in_state(&state, "rename", &destination)?;
        if source == destination {
            return Ok(());
        }
        if let Some(node) = state.files.get(&source).cloned() {
            if state.directories.contains(&destination) {
                return fail("EISDIR", "rename", destination);
            }
            if !state.directories.contains(&dirname(&destination)) {
                return fail("ENOENT", "rename", destination);
            }
            if state
                .files
                .get(&destination)
                .is_some_and(|other| Arc::ptr_eq(other, &node))
            {
                return Ok(());
            }
            Self::delete_file(&mut state, &source);
            Self::set_file(&mut state, &destination, node.clone());
            Self::forget_identity_in_state(&mut state, &source);
            Self::forget_identity_in_state(&mut state, &destination);
            Self::touch_directory_in_state(&mut state, &dirname(&source));
            Self::touch_directory_in_state(&mut state, &dirname(&destination));
            self.publish(VfsMutation::Remove { path: source });
            let (bytes, mode) = {
                let node = lock(&node);
                (node.bytes.clone(), node.mode)
            };
            self.publish(VfsMutation::Write {
                path: destination,
                bytes,
                mode,
                entry_changed: true,
                appended_from: None,
            });
            return Ok(());
        }
        if !state.directories.contains(&source) {
            return fail("ENOENT", "rename", source);
        }
        if state.files.contains_key(&destination) {
            return fail("ENOTDIR", "rename", destination);
        }
        if !state.directories.contains(&dirname(&destination)) {
            return fail("ENOENT", "rename", destination);
        }
        let prefix = format!("{source}{SEP}");
        let registered: Vec<String> = state
            .deferred
            .keys()
            .filter(|path| path.starts_with(&prefix))
            .cloned()
            .collect();
        for registered in registered {
            self.require_arrived_in_state(&state, "rename", &registered)?;
        }
        if state.directories.contains(&destination) {
            let has_children = state
                .files
                .keys()
                .chain(state.deferred.keys())
                .chain(state.directories.iter())
                .any(|candidate| {
                    candidate != &destination
                        && candidate.starts_with(&format!("{destination}{SEP}"))
                });
            if has_children {
                return fail("ENOTEMPTY", "rename", destination);
            }
            state.directories.remove(&destination);
            state.directory_modes.remove(&destination);
            state.directory_mtimes.remove(&destination);
        }
        let file_paths: Vec<String> = state
            .files
            .keys()
            .filter(|path| path.starts_with(&prefix))
            .cloned()
            .collect();
        let mut moved_files = Vec::new();
        for candidate in file_paths {
            if let Some(node) = Self::delete_file(&mut state, &candidate) {
                let target = join(&[&destination, &candidate[prefix.len()..]]);
                Self::set_file(&mut state, &target, node.clone());
                let (bytes, mode) = {
                    let node = lock(&node);
                    (node.bytes.clone(), node.mode)
                };
                moved_files.push((target, bytes, mode));
            }
        }
        let directories: Vec<String> = state
            .directories
            .iter()
            .filter(|path| path.starts_with(&prefix) || **path == source)
            .cloned()
            .collect();
        let mut moved_directories = Vec::new();
        for candidate in directories {
            let moved = if candidate == source {
                destination.clone()
            } else {
                join(&[&destination, &candidate[prefix.len()..]])
            };
            state.directories.remove(&candidate);
            state.directories.insert(moved.clone());
            let bits = state.directory_modes.remove(&candidate);
            if let Some(bits) = bits {
                state.directory_modes.insert(moved.clone(), bits);
            }
            let mtime = state.directory_mtimes.remove(&candidate);
            if let Some(mtime) = mtime {
                state.directory_mtimes.insert(moved.clone(), mtime);
            }
            moved_directories.push((moved, bits.unwrap_or(DEFAULT_DIRECTORY_MODE)));
        }
        Self::forget_identity_in_state(&mut state, &source);
        Self::forget_identity_in_state(&mut state, &destination);
        Self::touch_directory_in_state(&mut state, &dirname(&source));
        Self::touch_directory_in_state(&mut state, &dirname(&destination));
        self.publish(VfsMutation::Remove { path: source });
        for (path, mode) in moved_directories {
            self.publish(VfsMutation::Mkdir { path, mode });
        }
        for (path, bytes, mode) in moved_files {
            self.publish(VfsMutation::Write {
                path,
                bytes,
                mode,
                entry_changed: true,
                appended_from: None,
            });
        }
        Ok(())
    }

    pub fn link_sync(&self, existing: &str, next: &str) -> VfsResult<()> {
        let source = key(existing);
        let target = key(next);
        let mut state = lock(&self.inner.state);
        self.require_arrived_in_state(&state, "link", &source)?;
        let Some(node) = state.files.get(&source).cloned() else {
            return fail("ENOENT", "link", source);
        };
        if state.files.contains_key(&target)
            || state.directories.contains(&target)
            || state.deferred.contains_key(&target)
        {
            return fail("EEXIST", "link", target);
        }
        if !state.directories.contains(&dirname(&target)) {
            return fail("ENOENT", "link", target);
        }
        Self::set_file(&mut state, &target, node.clone());
        Self::touch_directory_in_state(&mut state, &dirname(&target));
        let (bytes, mode) = {
            let node = lock(&node);
            (node.bytes.clone(), node.mode)
        };
        self.publish(VfsMutation::Write {
            path: target,
            bytes,
            mode,
            entry_changed: true,
            appended_from: None,
        });
        Ok(())
    }

    pub fn truncate_sync(&self, path: &str, length: usize) -> VfsResult<()> {
        let target = key(path);
        let state = lock(&self.inner.state);
        self.require_arrived_in_state(&state, "truncate", &target)?;
        let Some(node) = state.files.get(&target).cloned() else {
            return fail("ENOENT", "truncate", target);
        };
        self.truncate_file(&node, length);
        Ok(())
    }

    pub fn chmod_sync(&self, path: &str, mode: u32) -> VfsResult<()> {
        let target = key(path);
        let mut state = lock(&self.inner.state);
        self.require_arrived_in_state(&state, "chmod", &target)?;
        if let Some(node) = state.files.get(&target).cloned() {
            self.chmod_file(&node, mode);
            return Ok(());
        }
        if state.directories.contains(&target) {
            let bits = mode & 0o777;
            state.directory_modes.insert(target.clone(), bits);
            self.publish(VfsMutation::Chmod {
                path: target,
                mode: bits,
            });
            return Ok(());
        }
        fail("ENOENT", "chmod", target)
    }

    pub fn unlink_sync(&self, path: &str) -> VfsResult<()> {
        let target = key(path);
        let mut state = lock(&self.inner.state);
        let removed_file = Self::delete_file(&mut state, &target).is_some();
        let removed_deferred = state.deferred.remove(&target).is_some();
        if !removed_file && !removed_deferred {
            return fail("ENOENT", "unlink", target);
        }
        Self::forget_identity_in_state(&mut state, &target);
        Self::touch_directory_in_state(&mut state, &dirname(&target));
        self.publish(VfsMutation::Remove { path: target });
        Ok(())
    }

    pub fn rm_sync(&self, path: &str, recursive: bool, force: bool) -> VfsResult<()> {
        let target = key(path);
        let mut state = lock(&self.inner.state);
        if Self::delete_file(&mut state, &target).is_some()
            || state.deferred.remove(&target).is_some()
        {
            Self::forget_identity_in_state(&mut state, &target);
            Self::touch_directory_in_state(&mut state, &dirname(&target));
            self.publish(VfsMutation::Remove { path: target });
            return Ok(());
        }
        if state.directories.contains(&target) {
            if !recursive {
                return fail("ERR_FS_EISDIR", "rm", target);
            }
            let prefix = format!("{target}{SEP}");
            let files: Vec<String> = state
                .files
                .keys()
                .filter(|path| path.starts_with(&prefix))
                .cloned()
                .collect();
            for candidate in files {
                Self::delete_file(&mut state, &candidate);
            }
            let deferred: Vec<String> = state
                .deferred
                .keys()
                .filter(|path| path.starts_with(&prefix))
                .cloned()
                .collect();
            for candidate in deferred {
                state.deferred.remove(&candidate);
            }
            let directories: Vec<String> = state
                .directories
                .iter()
                .filter(|path| path.starts_with(&prefix) || **path == target)
                .cloned()
                .collect();
            for candidate in directories {
                state.directories.remove(&candidate);
                state.directory_modes.remove(&candidate);
                state.directory_mtimes.remove(&candidate);
            }
            Self::forget_identity_in_state(&mut state, &target);
            Self::touch_directory_in_state(&mut state, &dirname(&target));
            self.publish(VfsMutation::Remove { path: target });
            return Ok(());
        }
        if force {
            Ok(())
        } else {
            fail("ENOENT", "rm", target)
        }
    }

    pub fn mkdtemp_sync(&self, prefix: &str) -> VfsResult<String> {
        let mut state = lock(&self.inner.state);
        state.temporaries += 1;
        let temporary = state.temporaries;
        drop(state);
        // Match JavaScript's Date.now().toString(36) plus the monotonic temporary counter.
        let target = encode_base36_prefixed(prefix, now_ms() as u64, temporary);
        self.mkdir_sync(&target, true, None)?;
        Ok(key(&target))
    }

    /// Seed file bytes and parents without publishing a runtime mutation.
    pub fn seed(
        &self,
        path: &str,
        data: impl Into<Vec<u8>>,
        mode: Option<u32>,
        mtime_ms: Option<f64>,
    ) {
        let target = key(path);
        let mut state = lock(&self.inner.state);
        let parent = dirname(&target);
        let _ = Self::seed_directory_in_state(&mut state, &parent, None, None);
        state.deferred.remove(&target);
        let node = Arc::new(Mutex::new(FileNode {
            bytes: data.into(),
            mtime_ms: mtime_ms.unwrap_or_else(now_ms),
            mode: mode.map_or(DEFAULT_FILE_MODE, |mode| mode & 0o777),
            identity: None,
            paths: vec![],
        }));
        Self::set_file(&mut state, &target, node);
        Self::touch_directory_in_state(&mut state, &parent);
    }

    pub fn seed_text(&self, path: &str, text: &str) {
        self.seed(path, text.as_bytes().to_vec(), None, None);
    }

    /// Seed a directory and its parents without publishing a mutation.
    pub fn seed_directory(&self, path: &str, mode: Option<u32>, mtime_ms: Option<f64>) {
        let mut state = lock(&self.inner.state);
        let _ = Self::seed_directory_in_state(&mut state, path, mode, mtime_ms);
    }

    pub fn usage(&self) -> VfsUsage {
        let state = lock(&self.inner.state);
        VfsUsage {
            files: state.files.len(),
            directories: state.directories.len(),
            bytes: state
                .files
                .values()
                .map(|node| lock(node).bytes.len())
                .sum(),
        }
    }

    // Promise-face equivalents. They first settle lazy archives exactly where
    // the TypeScript object does.
    pub async fn read_file(&self, path: &str) -> VfsResult<Vec<u8>> {
        if let Some(wait) = self.when_readable(path) {
            wait.await?;
        }
        self.read_file_sync(path)
    }

    pub async fn read_file_text(&self, path: &str) -> VfsResult<String> {
        Ok(String::from_utf8_lossy(&self.read_file(path).await?).into_owned())
    }

    pub async fn open_async(
        &self,
        path: &str,
        flags: &str,
        mode: Option<u32>,
    ) -> VfsResult<VfsFileHandle> {
        if let Some(wait) = self.when_readable(path) {
            wait.await?;
        }
        self.open(path, flags, mode)
    }

    pub async fn access(&self, path: &str) -> VfsResult<()> {
        if !self.exists_sync(path) {
            return fail("ENOENT", "access", key(path));
        }
        Ok(())
    }
}

fn encode_base36_prefixed(prefix: &str, time: u64, temporary: u64) -> String {
    fn base36(mut value: u64) -> String {
        const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
        if value == 0 {
            return "0".into();
        }
        let mut out = Vec::new();
        while value > 0 {
            out.push(DIGITS[(value % 36) as usize]);
            value /= 36;
        }
        out.reverse();
        String::from_utf8(out).unwrap_or_default()
    }
    format!("{prefix}{}{}", base36(time), base36(temporary))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VfsUsage {
    pub files: usize,
    pub directories: usize,
    pub bytes: usize,
}

/// Plain or BigInt-selected stats.
#[derive(Debug, Clone, PartialEq)]
pub enum VfsStatsOrBigInt {
    Plain(VfsStats),
    BigInt(VfsBigIntStats),
}

impl VfsStatsOrBigInt {
    pub fn is_file(&self) -> bool {
        match self {
            Self::Plain(stats) => stats.is_file(),
            Self::BigInt(stats) => stats.is_file(),
        }
    }
    pub fn is_directory(&self) -> bool {
        match self {
            Self::Plain(stats) => stats.is_directory(),
            Self::BigInt(stats) => stats.is_directory(),
        }
    }
    pub fn size(&self) -> u64 {
        match self {
            Self::Plain(stats) => stats.size,
            Self::BigInt(stats) => stats.size,
        }
    }
    pub fn ino(&self) -> u64 {
        match self {
            Self::Plain(stats) => stats.ino,
            Self::BigInt(stats) => stats.ino,
        }
    }
    pub fn mode(&self) -> u64 {
        match self {
            Self::Plain(stats) => u64::from(stats.mode),
            Self::BigInt(stats) => stats.mode,
        }
    }
}

/// Open identity retained by one Node-style descriptor.
pub struct VfsOpenFile {
    inner: Arc<MemoryVfsInner>,
    vfs: MemoryVfs,
    node: Arc<Mutex<FileNode>>,
    path: String,
    pub readable: bool,
    pub writable: bool,
    pub append: bool,
}

impl Clone for VfsOpenFile {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            vfs: self.vfs.clone(),
            node: self.node.clone(),
            path: self.path.clone(),
            readable: self.readable,
            writable: self.writable,
            append: self.append,
        }
    }
}

impl VfsOpenFile {
    pub fn read(&self, position: usize, length: usize) -> VfsResult<Vec<u8>> {
        if !self.readable {
            return fail("EBADF", "read", self.path.clone());
        }
        let node = lock(&self.node);
        if position >= node.bytes.len() {
            return Ok(vec![]);
        }
        let end = position.saturating_add(length).min(node.bytes.len());
        Ok(node.bytes[position..end].to_vec())
    }

    pub fn write(&self, position: usize, data: &[u8]) -> VfsResult<usize> {
        if !self.writable {
            return fail("EBADF", "write", self.path.clone());
        }
        Ok(self
            .vfs
            .write_file_node(&self.node, position, data, self.append))
    }

    pub fn truncate(&self, length: usize) -> VfsResult<()> {
        if !self.writable {
            return fail("EINVAL", "ftruncate", self.path.clone());
        }
        self.vfs.truncate_file(&self.node, length);
        Ok(())
    }

    pub fn chmod(&self, mode: u32) {
        self.vfs.chmod_file(&self.node, mode);
    }

    pub fn stat(&self) -> VfsStats {
        let node = self.node.clone();
        let (size, mtime, mode) = {
            let node = lock(&node);
            (node.bytes.len() as u64, node.mtime_ms, node.mode)
        };
        let mut state = lock(&self.inner.state);
        let identity = self.vfs.identity_of_file(&mut state, &node);
        stats_of(size, mtime, false, identity, mode)
    }

    pub fn stat_bigint(&self) -> VfsBigIntStats {
        let node = self.node.clone();
        let (size, mtime, mode, nlink) = {
            let node = lock(&node);
            (
                node.bytes.len() as u64,
                node.mtime_ms,
                node.mode,
                node.paths.len() as u64,
            )
        };
        let mut state = lock(&self.inner.state);
        let identity = self.vfs.identity_of_file(&mut state, &node);
        bigint_stats_of(size, mtime, false, identity, mode, nlink)
    }
}

/// Promise-style file handle with a cursor independent of descriptor tables.
pub struct VfsFileHandle {
    vfs: MemoryVfs,
    path: String,
    kind: VfsFileHandleKind,
    position: Mutex<usize>,
    closed: Mutex<bool>,
}

enum VfsFileHandleKind {
    File(VfsOpenFile),
    Directory,
}

impl VfsFileHandle {
    fn file(vfs: MemoryVfs, path: String, file: VfsOpenFile) -> Self {
        Self {
            vfs,
            path,
            kind: VfsFileHandleKind::File(file),
            position: Mutex::new(0),
            closed: Mutex::new(false),
        }
    }

    fn directory(vfs: MemoryVfs, path: String) -> Self {
        Self {
            vfs,
            path,
            kind: VfsFileHandleKind::Directory,
            position: Mutex::new(0),
            closed: Mutex::new(false),
        }
    }

    fn current_file(&self, syscall: &str) -> VfsResult<&VfsOpenFile> {
        if *lock(&self.closed) {
            return fail("EBADF", syscall, self.path.clone());
        }
        match &self.kind {
            VfsFileHandleKind::File(file) => Ok(file),
            VfsFileHandleKind::Directory => fail("EISDIR", syscall, self.path.clone()),
        }
    }

    pub async fn write(&self, data: impl AsRef<[u8]>) -> VfsResult<u64> {
        let file = self.current_file("write")?.clone();
        let mut position = lock(&self.position);
        let offset = if file.append {
            file.stat().size as usize
        } else {
            *position
        };
        let written = file.write(offset, data.as_ref())?;
        *position = offset + written;
        Ok(written as u64)
    }

    pub async fn write_file(&self, data: impl AsRef<[u8]>) -> VfsResult<()> {
        self.write(data).await.map(|_| ())
    }

    pub async fn read_file(&self) -> VfsResult<Vec<u8>> {
        let file = self.current_file("read")?.clone();
        let mut position = lock(&self.position);
        let size = file.stat().size as usize;
        let bytes = file.read(*position, size.saturating_sub(*position))?;
        *position += bytes.len();
        Ok(bytes)
    }

    pub async fn read_file_text(&self) -> VfsResult<String> {
        Ok(String::from_utf8_lossy(&self.read_file().await?).into_owned())
    }

    pub async fn truncate(&self, length: usize) -> VfsResult<()> {
        self.current_file("ftruncate")?.truncate(length)
    }

    pub async fn chmod(&self, mode: u32) -> VfsResult<()> {
        match &self.kind {
            VfsFileHandleKind::Directory => self.vfs.chmod_sync(&self.path, mode),
            VfsFileHandleKind::File(file) => {
                self.current_file("fchmod")?;
                file.chmod(mode);
                Ok(())
            }
        }
    }

    pub async fn stat(&self, bigint: bool) -> VfsResult<VfsStatsOrBigInt> {
        match &self.kind {
            VfsFileHandleKind::Directory => self.vfs.stat_sync(&self.path, bigint),
            VfsFileHandleKind::File(file) => {
                self.current_file("fstat")?;
                Ok(if bigint {
                    VfsStatsOrBigInt::BigInt(file.stat_bigint())
                } else {
                    VfsStatsOrBigInt::Plain(file.stat())
                })
            }
        }
    }

    pub async fn sync(&self) -> Result<(), String> {
        if matches!(&self.kind, VfsFileHandleKind::File(_)) {
            self.current_file("fsync").map_err(|error| error.message)?;
        }
        self.vfs.flush().await
    }

    pub async fn datasync(&self) -> Result<(), String> {
        if matches!(&self.kind, VfsFileHandleKind::File(_)) {
            self.current_file("fdatasync")
                .map_err(|error| error.message)?;
        }
        self.vfs.flush().await
    }

    pub async fn close(&self) {
        *lock(&self.closed) = true;
    }
}

/// Snapshot directory handle.
pub struct VfsDir {
    pub path: String,
    entries: Vec<VfsDirent>,
    cursor: std::sync::atomic::AtomicUsize,
}

impl VfsDir {
    pub async fn read(&self) -> Option<VfsDirent> {
        let index = self
            .cursor
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.entries.get(index).cloned()
    }

    pub async fn close(&self) {
        self.cursor
            .store(self.entries.len(), std::sync::atomic::Ordering::SeqCst);
    }

    pub fn close_sync(&self) {
        self.cursor
            .store(self.entries.len(), std::sync::atomic::Ordering::SeqCst);
    }

    pub fn entries(&self) -> &[VfsDirent] {
        &self.entries
    }
}

async fn fetch_archive(
    inner: Arc<MemoryVfsInner>,
    archive: Arc<DeferredArchiveState>,
) -> Result<(), VfsError> {
    let bytes = (archive.load)().await.map_err(|_error| VfsError {
        code: "ERR_DSH_VFS_LAZY_ARCHIVE".into(),
        syscall: "read".into(),
        path: archive.root.clone(),
        message: format!(
            "webworker vfs: lazy archive {} could not be fetched",
            archive.name
        ),
    })?;
    let entries = parse_tar_exact(&bytes).map_err(|message| VfsError {
        code: "ERR_DSH_VFS_LAZY_ARCHIVE".into(),
        syscall: "read".into(),
        path: archive.root.clone(),
        message,
    })?;
    let mut arrived = BTreeMap::new();
    for entry in entries {
        if entry.directory {
            continue;
        }
        let relative = entry.name.strip_prefix("./").unwrap_or(&entry.name);
        let target = key(&join(&[&archive.root, relative]));
        let Some(size) = archive.files.get(&target) else {
            return Err(VfsError {
                code: "ERR_DSH_VFS_LAZY_ARCHIVE".into(),
                syscall: "read".into(),
                path: target,
                message: format!(
                    "webworker vfs: lazy archive {} carries unregistered entry \"{relative}\"",
                    archive.name
                ),
            });
        };
        if entry.bytes.len() != *size {
            return Err(VfsError {
                code: "ERR_DSH_VFS_LAZY_ARCHIVE".into(),
                syscall: "read".into(),
                path: target.clone(),
                message: format!(
                    "webworker vfs: lazy archive {} holds {} bytes for {target}, registered as {size}",
                    archive.name,
                    entry.bytes.len()
                ),
            });
        }
        arrived.insert(target, entry.bytes);
    }
    for target in archive.files.keys() {
        if !arrived.contains_key(target) {
            return Err(VfsError {
                code: "ERR_DSH_VFS_LAZY_ARCHIVE".into(),
                syscall: "read".into(),
                path: target.clone(),
                message: format!(
                    "webworker vfs: lazy archive {} lacks registered file {target}",
                    archive.name
                ),
            });
        }
    }
    let mut state = lock(&inner.state);
    for (target, bytes) in arrived {
        let Some(file) = state.deferred.get(&target) else {
            continue;
        };
        if !Arc::ptr_eq(&file.archive, &archive) {
            continue;
        }
        let file = state.deferred.remove(&target).unwrap();
        let identity = state.identities.remove(&target);
        MemoryVfs::set_file(
            &mut state,
            &target,
            Arc::new(Mutex::new(FileNode {
                bytes,
                mtime_ms: file.mtime_ms,
                mode: file.mode,
                identity,
                paths: vec![],
            })),
        );
    }
    Ok(())
}

#[derive(Debug)]
struct ExactTarEntry {
    name: String,
    bytes: Vec<u8>,
    directory: bool,
    mode: u32,
}

const BLOCK: usize = 512;

fn read_tar_field(header: &[u8], offset: usize, length: usize) -> String {
    let end = header[offset..offset + length]
        .iter()
        .position(|byte| *byte == 0)
        .map_or(offset + length, |at| offset + at);
    String::from_utf8_lossy(&header[offset..end]).into_owned()
}

/// Parse the plain ustar subset exactly as `storage/tar.ts` does.
fn parse_tar_exact(archive: &[u8]) -> Result<Vec<ExactTarEntry>, String> {
    let mut entries = Vec::new();
    let mut offset = 0;
    while offset + BLOCK <= archive.len() {
        let header = &archive[offset..offset + BLOCK];
        if header.iter().all(|byte| *byte == 0) {
            break;
        }
        let short = read_tar_field(header, 0, 100);
        let prefix = read_tar_field(header, 345, 155);
        let name = if prefix.is_empty() {
            short
        } else {
            format!("{prefix}/{short}")
        };
        let size_text = read_tar_field(header, 124, 12);
        let size = usize::from_str_radix(size_text.trim().trim_end_matches('\0'), 8).unwrap_or(0);
        let mode_text = read_tar_field(header, 100, 8);
        let mode =
            u32::from_str_radix(mode_text.trim().trim_end_matches('\0'), 8).unwrap_or(0) & 0o777;
        let typeflag = header[156];
        let directory = typeflag == b'5' || name.ends_with('/');
        if typeflag != b'0' && typeflag != 0 && typeflag != b'5' {
            return Err(format!(
                "vfs tar: unsupported entry type {} for \"{name}\"",
                typeflag as char
            ));
        }
        let data_start = offset + BLOCK;
        let data_end = data_start.saturating_add(size).min(archive.len());
        entries.push(ExactTarEntry {
            name,
            bytes: archive[data_start..data_end].to_vec(),
            directory,
            mode,
        });
        offset = data_start + size.div_ceil(BLOCK) * BLOCK;
    }
    Ok(entries)
}

/// Mount a tar image produced by the build-time collector.
pub fn load_vfs_image(image: &[u8], root: &str, vfs: &MemoryVfs) -> Result<(), String> {
    vfs.seed_directory(root, None, None);
    for entry in parse_tar_exact(image)? {
        let relative = entry.name.strip_prefix("./").unwrap_or(&entry.name);
        if relative.starts_with(SEP) {
            return Err(format!(
                "webworker vfs: image entry must be relative to {root}, received \"{}\"",
                entry.name
            ));
        }
        let target = join(&[root, relative]);
        if entry.directory {
            vfs.seed_directory(&target, Some(entry.mode), None);
        } else {
            vfs.seed(&target, entry.bytes, Some(entry.mode), None);
        }
    }
    Ok(())
}

/// Apply one ordered data overlay to an already mounted base image.
pub fn load_vfs_overlay(image: &[u8], root: &str, vfs: &MemoryVfs) -> Result<(), String> {
    for entry in parse_tar_exact(image)? {
        let relative = entry.name.strip_prefix("./").unwrap_or(&entry.name);
        let path = relative.strip_suffix('/').unwrap_or(relative);
        let segments: Vec<&str> = path.split('/').collect();
        if path.is_empty()
            || relative.starts_with(SEP)
            || segments
                .iter()
                .any(|segment| segment.is_empty() || *segment == "." || *segment == "..")
            || !IMAGE_OVERLAY_DIRECTORIES.contains(&segments[0])
        {
            return Err(format!(
                "webworker vfs: overlay entry must stay under {}, received \"{}\"",
                IMAGE_OVERLAY_DIRECTORIES.join("/ or "),
                entry.name
            ));
        }
        let target = join(&[root, path]);
        if entry.directory {
            vfs.seed_directory(&target, Some(entry.mode), None);
            continue;
        }
        if vfs.exists_sync(&target)
            && vfs
                .stat_sync(&target, false)
                .is_ok_and(|stats| stats.is_directory())
        {
            return Err(format!(
                "webworker vfs: overlay file cannot replace directory \"{target}\""
            ));
        }
        vfs.seed(&target, entry.bytes, Some(entry.mode), None);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(vfs: &MemoryVfs, path: &str) -> String {
        vfs.read_file_sync_text(path).unwrap()
    }

    #[test]
    fn hard_links_share_identity_bytes_mode_and_mutations() {
        let vfs = MemoryVfs::new();
        vfs.seed_text("/dsh/session.jsonl", "committed\n");
        vfs.link_sync("/dsh/session.jsonl", "/dsh/session-latest.jsonl")
            .unwrap();
        let first = vfs.stat_sync("/dsh/session.jsonl", true).unwrap().ino();
        assert_eq!(
            vfs.stat_sync("/dsh/session-latest.jsonl", true)
                .unwrap()
                .ino(),
            first
        );
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_clone = seen.clone();
        let _dispose = vfs.subscribe(move |mutation| {
            lock(&seen_clone).push(mutation);
        });
        vfs.append_file_sync("/dsh/session.jsonl", b"appended\n".to_vec())
            .unwrap();
        assert_eq!(
            text(&vfs, "/dsh/session-latest.jsonl"),
            "committed\nappended\n"
        );
        for _ in 0..100 {
            if lock(&seen).len() >= 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let paths: Vec<String> = lock(&seen)
            .iter()
            .map(|mutation| match mutation {
                VfsMutation::Write { path, .. } => path.clone(),
                VfsMutation::Mkdir { path, .. }
                | VfsMutation::Remove { path }
                | VfsMutation::Chmod { path, .. } => path.clone(),
            })
            .collect();
        assert_eq!(
            paths,
            vec!["/dsh/session.jsonl", "/dsh/session-latest.jsonl"]
        );
    }

    #[test]
    fn directory_rename_rejects_before_mutation_and_moves_tree() {
        let vfs = MemoryVfs::new();
        vfs.seed_text("/dsh/source/nested/file", "source");
        vfs.seed_text("/dsh/file", "destination");
        assert_eq!(
            vfs.rename_sync("/dsh/source", "/dsh/file")
                .unwrap_err()
                .code,
            "ENOTDIR"
        );
        vfs.seed_directory("/dsh/empty", None, None);
        vfs.rename_sync("/dsh/source", "/dsh/empty").unwrap();
        assert!(!vfs.exists_sync("/dsh/source"));
        assert_eq!(text(&vfs, "/dsh/empty/nested/file"), "source");
    }

    #[test]
    fn mtimes_advance_on_every_write() {
        let vfs = MemoryVfs::new();
        vfs.seed_text("/dsh/log", "one");
        let first = match vfs.stat_sync("/dsh/log", false).unwrap() {
            VfsStatsOrBigInt::Plain(stats) => stats.mtime_ms,
            _ => unreachable!(),
        };
        vfs.write_text_sync("/dsh/log", "two", None, None).unwrap();
        let second = match vfs.stat_sync("/dsh/log", false).unwrap() {
            VfsStatsOrBigInt::Plain(stats) => stats.mtime_ms,
            _ => unreachable!(),
        };
        assert!(second > first);
    }

    #[test]
    fn open_descriptor_survives_replacement_and_unlink() {
        let vfs = MemoryVfs::new();
        vfs.seed_text("/dsh/file", "original");
        let descriptor = vfs.open_file_sync("/dsh/file", "r", None).unwrap();
        vfs.rename_sync("/dsh/file", "/dsh/moved").unwrap();
        vfs.write_text_sync("/dsh/file", "replacement", None, None)
            .unwrap();
        vfs.unlink_sync("/dsh/moved").unwrap();
        assert_eq!(descriptor.read(0, 20).unwrap(), b"original");
    }

    #[test]
    fn resize_zero_extends() {
        let vfs = MemoryVfs::new();
        vfs.seed("/dsh/file", vec![1, 2], None, None);
        vfs.truncate_sync("/dsh/file", 5).unwrap();
        assert_eq!(
            vfs.read_file_sync("/dsh/file").unwrap(),
            vec![1, 2, 0, 0, 0]
        );
    }
}
