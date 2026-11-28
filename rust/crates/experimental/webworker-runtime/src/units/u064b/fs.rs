//! `node:fs` bridge over the worker's in-memory VFS.
//!
//! JavaScript's overload ladders project to explicit Rust enums and snake-case
//! functions. Descriptor identity, byte cursors, hard-link behavior, error codes,
//! promise-face lazy-archive waits, and stream range/chunking follow the oracle.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, RwLock};
use std::thread;

use dsh_prelude::futures::FutureExt;
use serde::{Deserialize, Serialize};

use crate::units::u052a::posix_path::dirname;
use crate::units::u064c::memory::{
    MemoryVfs, VfsError, VfsMutation, VfsOpenFile, VfsResult, VfsStatsOrBigInt,
};

fn lock<'a, T>(mutex: &'a Mutex<T>) -> MutexGuard<'a, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

fn active_slot() -> &'static RwLock<Option<MemoryVfs>> {
    static ACTIVE: OnceLock<RwLock<Option<MemoryVfs>>> = OnceLock::new();
    ACTIVE.get_or_init(|| RwLock::new(None))
}

/// Publish the filesystem the `node:fs` proxy reads. This is the process-wide
/// slot normally fed by the worker entry's `setActiveVfs` integration.
pub fn set_active_vfs(vfs: MemoryVfs) {
    *active_slot()
        .write()
        .unwrap_or_else(|poison| poison.into_inner()) = Some(vfs);
}

/// Read the mounted filesystem or reproduce the worker-entry misconfiguration error.
pub fn require_active_vfs() -> VfsResult<MemoryVfs> {
    active_slot()
        .read()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone()
        .ok_or_else(|| VfsError {
            code: "ERR_DSH_VFS_UNMOUNTED".into(),
            path: String::new(),
            syscall: String::new(),
            message: "webworker vfs: no filesystem is mounted; the worker entry must call setActiveVfs before any node:fs access".into(),
        })
}

fn vfs() -> VfsResult<MemoryVfs> {
    require_active_vfs()
}

/// Node path argument: string, file URL, or UTF-8 bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathArg {
    Path(String),
    Url(String),
    Bytes(Vec<u8>),
}

impl From<&str> for PathArg {
    fn from(value: &str) -> Self {
        Self::Path(value.into())
    }
}
impl From<String> for PathArg {
    fn from(value: String) -> Self {
        Self::Path(value)
    }
}
impl From<&String> for PathArg {
    fn from(value: &String) -> Self {
        Self::Path(value.clone())
    }
}
impl From<Vec<u8>> for PathArg {
    fn from(value: Vec<u8>) -> Self {
        Self::Bytes(value)
    }
}
impl From<&[u8]> for PathArg {
    fn from(value: &[u8]) -> Self {
        Self::Bytes(value.to_vec())
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[index + 1..index + 3]) {
                if let Ok(value) = u8::from_str_radix(hex, 16) {
                    out.push(value);
                    index += 3;
                    continue;
                }
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn as_path(path: impl Into<PathArg>) -> String {
    match path.into() {
        PathArg::Path(path) => path,
        PathArg::Bytes(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        PathArg::Url(url) => {
            let without_query = url.split(['?', '#']).next().unwrap_or("");
            let path = if let Some(rest) = without_query.strip_prefix("file://") {
                rest
            } else if without_query.contains("://") {
                let scheme_end = without_query.find("://").map_or(0, |index| index + 3);
                let authority = &without_query[scheme_end..];
                match authority.find('/') {
                    Some(index) => &authority[index..],
                    None => "/",
                }
            } else {
                without_query
            };
            percent_decode(path)
        }
    }
}

/// Node `Dirent` subset returned with `withFileTypes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dirent {
    pub name: String,
    #[serde(rename = "parentPath")]
    pub parent_path: String,
    file: bool,
}

impl Dirent {
    pub fn new(name: impl Into<String>, parent_path: impl Into<String>, file: bool) -> Self {
        Self {
            name: name.into(),
            parent_path: parent_path.into(),
            file,
        }
    }
    pub fn is_file(&self) -> bool {
        self.file
    }
    pub fn is_directory(&self) -> bool {
        !self.file
    }
    pub fn is_symbolic_link(&self) -> bool {
        false
    }
}

pub mod constants {
    pub const F_OK: u32 = 0;
    pub const R_OK: u32 = 4;
    pub const W_OK: u32 = 2;
    pub const X_OK: u32 = 1;
    pub const COPYFILE_EXCL: u32 = 1;
    pub const O_RDONLY: u32 = 0;
    pub const O_WRONLY: u32 = 1;
    pub const O_RDWR: u32 = 2;
    pub const O_CREAT: u32 = 64;
    pub const O_TRUNC: u32 = 512;
    pub const O_APPEND: u32 = 1024;
}

/// Bytes or text, the union Node exposes through encoding-dependent overloads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileData {
    Bytes(Vec<u8>),
    Text(String),
}

impl FileData {
    pub fn into_bytes(self) -> Vec<u8> {
        match self {
            Self::Bytes(bytes) => bytes,
            Self::Text(text) => text.into_bytes(),
        }
    }
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            Self::Bytes(_) => None,
        }
    }
}

fn encode_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn encode_base64(bytes: &[u8], url_safe: bool) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let first = u32::from(chunk[0]);
        let second = u32::from(*chunk.get(1).unwrap_or(&0));
        let third = u32::from(*chunk.get(2).unwrap_or(&0));
        let value = (first << 16) | (second << 8) | third;
        for shift in [18, 12, 6, 0] {
            let index = ((value >> shift) & 63) as usize;
            out.push(ALPHABET[index] as char);
        }
        match chunk.len() {
            1 => {
                out.truncate(out.len() - 2);
                out.push_str("==");
            }
            2 => {
                out.truncate(out.len() - 1);
                out.push('=');
            }
            _ => {}
        }
    }
    if url_safe {
        out.chars()
            .map(|ch| match ch {
                '+' => '-',
                '/' => '_',
                other => other,
            })
            .collect()
    } else {
        out
    }
}

fn encode_bytes(bytes: &[u8], encoding: &str) -> VfsResult<String> {
    let normalized = encoding.to_ascii_lowercase();
    match normalized.as_str() {
        "utf8" | "utf-8" => Ok(String::from_utf8_lossy(bytes).into_owned()),
        "hex" => Ok(encode_hex(bytes)),
        "base64" => Ok(encode_base64(bytes, false)),
        "base64url" => Ok(encode_base64(bytes, true)),
        "latin1" | "binary" => Ok(bytes.iter().map(|byte| char::from(*byte)).collect()),
        "ascii" => Ok(bytes.iter().map(|byte| char::from(byte & 0x7f)).collect()),
        "ucs2" | "ucs-2" | "utf16le" | "utf-16le" => {
            let mut out = String::new();
            for pair in bytes.chunks(2) {
                let unit = u16::from(pair[0]) | (u16::from(*pair.get(1).unwrap_or(&0)) << 8);
                out.push(char::from_u32(u32::from(unit)).unwrap_or('\u{fffd}'));
            }
            Ok(out)
        }
        _ => Err(VfsError {
            code: "ERR_UNKNOWN_ENCODING".into(),
            path: String::new(),
            syscall: String::new(),
            message: format!("Unknown encoding: {encoding}"),
        }),
    }
}

fn numeric_mode(mode: impl Into<FileMode>) -> u32 {
    match mode.into() {
        FileMode::Number(mode) => mode,
        FileMode::OctalText(text) => {
            let digits: String = text
                .trim_start()
                .chars()
                .take_while(|ch| matches!(ch, '0'..='7'))
                .collect();
            u32::from_str_radix(&digits, 8).unwrap_or(0)
        }
    }
}

/// Node accepts numeric modes or octal strings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileMode {
    Number(u32),
    OctalText(String),
}
impl From<u32> for FileMode {
    fn from(value: u32) -> Self {
        Self::Number(value)
    }
}
impl From<&str> for FileMode {
    fn from(value: &str) -> Self {
        Self::OctalText(value.into())
    }
}

/// Read a file. `None` returns bytes; an encoding returns text.
pub fn read_file_sync(path: impl Into<PathArg>, encoding: Option<&str>) -> VfsResult<FileData> {
    let bytes = vfs()?.read_file_sync(&as_path(path))?;
    Ok(match encoding {
        None => FileData::Bytes(bytes),
        Some(encoding) => FileData::Text(encode_bytes(&bytes, encoding)?),
    })
}

pub fn write_file_sync(
    path: impl Into<PathArg>,
    data: impl Into<Vec<u8>>,
    mode: Option<u32>,
    flag: Option<&str>,
) -> VfsResult<()> {
    vfs()?.write_file_sync(&as_path(path), data, mode, flag)
}

pub fn write_text_sync(
    path: impl Into<PathArg>,
    text: &str,
    mode: Option<u32>,
    flag: Option<&str>,
) -> VfsResult<()> {
    write_file_sync(path, text.as_bytes().to_vec(), mode, flag)
}

pub fn append_file_sync(path: impl Into<PathArg>, data: impl Into<Vec<u8>>) -> VfsResult<()> {
    vfs()?.append_file_sync(&as_path(path), data)
}

pub fn exists_sync(path: impl Into<PathArg>) -> VfsResult<bool> {
    Ok(vfs()?.exists_sync(&as_path(path)))
}

pub fn stat_sync(path: impl Into<PathArg>, bigint: bool) -> VfsResult<VfsStatsOrBigInt> {
    vfs()?.stat_sync(&as_path(path), bigint)
}

pub fn lstat_sync(path: impl Into<PathArg>, bigint: bool) -> VfsResult<VfsStatsOrBigInt> {
    stat_sync(path, bigint)
}

pub fn realpath_sync(path: impl Into<PathArg>) -> VfsResult<String> {
    vfs()?.realpath_sync(&as_path(path))
}

pub async fn realpath(path: impl Into<PathArg>) -> VfsResult<String> {
    realpath_sync(path)
}

pub async fn stat(path: impl Into<PathArg>, bigint: bool) -> VfsResult<VfsStatsOrBigInt> {
    stat_sync(path, bigint)
}

pub async fn lstat(path: impl Into<PathArg>, bigint: bool) -> VfsResult<VfsStatsOrBigInt> {
    stat(path, bigint).await
}

pub fn chmod_sync(path: impl Into<PathArg>, mode: impl Into<FileMode>) -> VfsResult<()> {
    vfs()?.chmod_sync(&as_path(path), numeric_mode(mode))
}

pub fn readdir_sync(path: impl Into<PathArg>, with_file_types: bool) -> VfsResult<Vec<Dirent>> {
    let target = as_path(path);
    let entries = vfs()?.readdir_sync(&target, with_file_types)?;
    Ok(entries
        .into_iter()
        .map(|entry| {
            let is_file = entry.is_file();
            Dirent::new(entry.name, entry.parent_path, is_file)
        })
        .collect())
}

pub fn readdir_names_sync(path: impl Into<PathArg>) -> VfsResult<Vec<String>> {
    vfs()?.readdir_names_sync(&as_path(path))
}

pub fn mkdir_sync(
    path: impl Into<PathArg>,
    recursive: bool,
    mode: Option<u32>,
) -> VfsResult<Option<String>> {
    vfs()?.mkdir_sync(&as_path(path), recursive, mode)
}

pub fn mkdtemp_sync(prefix: &str) -> VfsResult<String> {
    // The Node bridge uses six random lowercase hex characters. UUID randomness
    // supplies the same alphabet and length without needing a secure-context API.
    let suffix = uuid::Uuid::new_v4().simple().to_string()[..6].to_owned();
    let target = format!("{prefix}{suffix}");
    vfs()?.mkdir_sync(&target, true, None)?;
    Ok(target)
}

pub fn rm_sync(path: impl Into<PathArg>, recursive: bool, force: bool) -> VfsResult<()> {
    vfs()?.rm_sync(&as_path(path), recursive, force)
}

pub fn unlink_sync(path: impl Into<PathArg>) -> VfsResult<()> {
    vfs()?.rm_sync(&as_path(path), false, false)
}

pub fn rename_sync(from: impl Into<PathArg>, to: impl Into<PathArg>) -> VfsResult<()> {
    vfs()?.rename_sync(&as_path(from), &as_path(to))
}

pub fn access_sync(path: impl Into<PathArg>) -> VfsResult<()> {
    vfs()?.realpath_sync(&as_path(path)).map(|_| ())
}

pub fn link_sync(from: impl Into<PathArg>, to: impl Into<PathArg>) -> VfsResult<()> {
    vfs()?.link_sync(&as_path(from), &as_path(to))
}

struct OpenDescriptor {
    file: VfsOpenFile,
    position: usize,
}

fn open_files() -> &'static Mutex<BTreeMap<i32, OpenDescriptor>> {
    static OPEN_FILES: OnceLock<Mutex<BTreeMap<i32, OpenDescriptor>>> = OnceLock::new();
    OPEN_FILES.get_or_init(|| Mutex::new(BTreeMap::new()))
}

static NEXT_FD: AtomicI32 = AtomicI32::new(3);

fn bad_file_descriptor(syscall: &str) -> VfsError {
    VfsError {
        code: "EBADF".into(),
        syscall: syscall.into(),
        path: String::new(),
        message: format!("EBADF: bad file descriptor, {syscall}"),
    }
}

fn descriptor(fd: i32, syscall: &str) -> VfsResult<(VfsOpenFile, usize)> {
    let files = lock(open_files());
    let Some(open) = files.get(&fd) else {
        return Err(bad_file_descriptor(syscall));
    };
    Ok((open.file.clone(), open.position))
}

/// Open a Node-style numeric descriptor. Descriptors start at 3 in each process.
pub fn open_sync(path: impl Into<PathArg>, flags: &str, mode: Option<u32>) -> VfsResult<i32> {
    let file = vfs()?.open_file_sync(&as_path(path), flags, mode)?;
    let fd = NEXT_FD.fetch_add(1, Ordering::SeqCst);
    lock(open_files()).insert(fd, OpenDescriptor { file, position: 0 });
    Ok(fd)
}

/// Read from a descriptor. `position=None` uses and advances its cursor.
pub fn read_sync(
    fd: i32,
    buffer: &mut [u8],
    offset: usize,
    length: usize,
    position: Option<usize>,
) -> VfsResult<usize> {
    if offset > buffer.len() || length > buffer.len().saturating_sub(offset) {
        return Err(VfsError {
            code: "ERR_OUT_OF_RANGE".into(),
            syscall: "read".into(),
            path: String::new(),
            message: "The value of \"length\" is out of range".into(),
        });
    }
    let (file, cursor) = descriptor(fd, "read")?;
    let from = position.unwrap_or(cursor);
    let bytes = file.read(from, length)?;
    buffer[offset..offset + bytes.len()].copy_from_slice(&bytes);
    if position.is_none() {
        if let Some(open) = lock(open_files()).get_mut(&fd) {
            open.position = from + bytes.len();
        }
    }
    Ok(bytes.len())
}

/// Write bytes or UTF-8 text through a descriptor.
pub fn write_sync(fd: i32, data: impl AsRef<[u8]>) -> VfsResult<usize> {
    let (file, cursor) = descriptor(fd, "write")?;
    let position = if file.append {
        file.stat().size as usize
    } else {
        cursor
    };
    let written = file.write(position, data.as_ref())?;
    if let Some(open) = lock(open_files()).get_mut(&fd) {
        open.position = position + written;
    }
    Ok(written)
}

pub fn close_sync(fd: i32) -> VfsResult<()> {
    if lock(open_files()).remove(&fd).is_none() {
        return Err(bad_file_descriptor("close"));
    }
    Ok(())
}

/// Open file handle (`fs.FileHandle` subset).
pub struct FileHandle {
    pub fd: i32,
    path: String,
    directory: bool,
    closed: Mutex<bool>,
}

impl FileHandle {
    fn ensure_open(&self, syscall: &str) -> VfsResult<()> {
        if *lock(&self.closed) {
            return Err(bad_file_descriptor(syscall));
        }
        Ok(())
    }

    pub async fn read_file(&self, encoding: Option<&str>) -> VfsResult<FileData> {
        self.ensure_open("read")?;
        if self.directory {
            return read_file_sync(&self.path, encoding);
        }
        let (file, position) = descriptor(self.fd, "read")?;
        let size = file.stat().size as usize;
        let bytes = file.read(position, size.saturating_sub(position))?;
        if let Some(open) = lock(open_files()).get_mut(&self.fd) {
            open.position += bytes.len();
        }
        Ok(match encoding {
            None => FileData::Bytes(bytes),
            Some(encoding) => FileData::Text(encode_bytes(&bytes, encoding)?),
        })
    }

    pub async fn write_file(&self, data: impl AsRef<[u8]>) -> VfsResult<()> {
        self.ensure_open("write")?;
        if self.directory {
            return write_file_sync(&self.path, data.as_ref().to_vec(), None, None);
        }
        write_sync(self.fd, data).map(|_| ())
    }

    pub async fn write(&self, data: impl AsRef<[u8]>) -> VfsResult<usize> {
        self.ensure_open("write")?;
        write_sync(self.fd, data)
    }

    pub async fn read(
        &self,
        buffer: &mut [u8],
        offset: usize,
        length: usize,
        position: Option<usize>,
    ) -> VfsResult<usize> {
        self.ensure_open("read")?;
        read_sync(self.fd, buffer, offset, length, position)
    }

    pub async fn chmod(&self, mode: impl Into<FileMode>) -> VfsResult<()> {
        self.ensure_open("fchmod")?;
        if self.directory {
            return chmod_sync(&self.path, mode);
        }
        descriptor(self.fd, "fchmod")?.0.chmod(numeric_mode(mode));
        Ok(())
    }

    pub async fn stat(&self, bigint: bool) -> VfsResult<VfsStatsOrBigInt> {
        self.ensure_open("fstat")?;
        if self.directory {
            return stat_sync(&self.path, bigint);
        }
        let file = descriptor(self.fd, "fstat")?.0;
        Ok(if bigint {
            VfsStatsOrBigInt::BigInt(file.stat_bigint())
        } else {
            VfsStatsOrBigInt::Plain(file.stat())
        })
    }

    pub async fn truncate(&self, length: usize) -> VfsResult<()> {
        self.ensure_open("ftruncate")?;
        if self.directory {
            return write_file_sync(&self.path, vec![0; length], None, None);
        }
        descriptor(self.fd, "ftruncate")?.0.truncate(length)
    }

    pub async fn sync(&self) -> Result<(), String> {
        self.ensure_open("fsync").map_err(|error| error.message)?;
        vfs().map_err(|error| error.message)?.flush().await
    }

    pub async fn datasync(&self) -> Result<(), String> {
        self.ensure_open("fdatasync")
            .map_err(|error| error.message)?;
        vfs().map_err(|error| error.message)?.flush().await
    }

    pub async fn close(&self) -> VfsResult<()> {
        let mut closed = lock(&self.closed);
        if *closed {
            return Ok(());
        }
        *closed = true;
        drop(closed);
        if self.fd != -1 {
            close_sync(self.fd)?;
        }
        Ok(())
    }
}

/// Open a file handle. Directories open read-only with fd `-1`.
pub fn open_handle_sync(
    path: impl Into<PathArg>,
    flags: &str,
    mode: Option<u32>,
) -> VfsResult<FileHandle> {
    let target = as_path(path);
    let filesystem = vfs()?;
    let directory = filesystem.exists_sync(&target)
        && filesystem
            .stat_sync(&target, false)
            .is_ok_and(|stats| stats.is_directory());
    let fd = if directory {
        -1
    } else {
        open_sync(&target, flags, mode)?
    };
    Ok(FileHandle {
        fd,
        path: target,
        directory,
        closed: Mutex::new(false),
    })
}

/// Options supported by the VFS-backed read stream.
#[derive(Debug, Clone)]
pub struct ReadStreamOptions {
    pub flags: Option<String>,
    pub encoding: Option<String>,
    pub auto_close: Option<bool>,
    pub emit_close: Option<bool>,
    pub start: Option<usize>,
    pub end: Option<usize>,
    pub high_water_mark: Option<usize>,
}

impl Default for ReadStreamOptions {
    fn default() -> Self {
        Self {
            flags: None,
            encoding: None,
            auto_close: None,
            emit_close: None,
            start: None,
            end: None,
            high_water_mark: None,
        }
    }
}

/// Readable file stream state. `next_chunk` preserves Node's inclusive `end`
/// range, high-water-mark chunking, descriptor identity, and byte accounting.
pub struct ReadStream {
    pub path: String,
    pub fd: Option<i32>,
    pub pending: bool,
    pub bytes_read: usize,
    start: usize,
    end: Option<usize>,
    flags: String,
    position: usize,
    high_water_mark: usize,
    auto_close: bool,
    opened: bool,
    failed: Option<VfsError>,
}

impl ReadStream {
    pub fn new(path: impl Into<PathArg>, options: ReadStreamOptions) -> Self {
        let start = options.start.unwrap_or(0);
        Self {
            path: as_path(path),
            fd: None,
            pending: true,
            bytes_read: 0,
            start,
            end: options.end,
            flags: options.flags.unwrap_or_else(|| "r".into()),
            position: start,
            high_water_mark: options.high_water_mark.unwrap_or(64 * 1024),
            auto_close: options.auto_close.unwrap_or(true),
            opened: false,
            failed: None,
        }
    }

    async fn open(&mut self) -> VfsResult<()> {
        if self.opened {
            return Ok(());
        }
        self.opened = true;
        if self.end.is_some_and(|end| end < self.start) {
            return Err(VfsError {
                code: "ERR_OUT_OF_RANGE".into(),
                syscall: "read".into(),
                path: self.path.clone(),
                message: "The value of \"start\" is out of range".into(),
            });
        }
        let filesystem = vfs()?;
        if let Some(wait) = filesystem.when_readable(&self.path) {
            wait.await?;
        }
        let fd = open_sync(&self.path, &self.flags, None)?;
        self.fd = Some(fd);
        self.pending = false;
        Ok(())
    }

    /// Read the next chunk. `Ok(None)` is end-of-file.
    pub async fn next_chunk(&mut self) -> VfsResult<Option<Vec<u8>>> {
        self.open().await?;
        let Some(fd) = self.fd else {
            return Ok(None);
        };
        let remaining = match self.end {
            Some(end) => end.saturating_sub(self.position).saturating_add(1),
            None => self.high_water_mark,
        }
        .min(self.high_water_mark);
        if remaining == 0 {
            self.finish();
            return Ok(None);
        }
        let mut buffer = vec![0; remaining];
        let count = match read_sync(fd, &mut buffer, 0, remaining, Some(self.position)) {
            Ok(count) => count,
            Err(error) => {
                self.failed = Some(error.clone());
                return Err(error);
            }
        };
        if count == 0 {
            self.finish();
            return Ok(None);
        }
        buffer.truncate(count);
        self.position += count;
        self.bytes_read += count;
        Ok(Some(buffer))
    }

    fn finish(&mut self) {
        if self.auto_close {
            self.close();
        }
    }

    pub fn close(&mut self) {
        if let Some(fd) = self.fd.take() {
            let _ = close_sync(fd);
        }
        self.pending = false;
    }

    /// Collect the remaining stream into one byte vector.
    pub async fn collect(mut self) -> VfsResult<Vec<u8>> {
        let mut out = Vec::new();
        while let Some(chunk) = self.next_chunk().await? {
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    }
}

/// Options supported by the VFS-backed write stream.
#[derive(Debug, Clone, Default)]
pub struct WriteStreamOptions {
    pub flags: Option<String>,
    pub encoding: Option<String>,
    pub mode: Option<u32>,
    pub auto_close: Option<bool>,
    pub emit_close: Option<bool>,
    pub start: Option<usize>,
    pub high_water_mark: Option<usize>,
}

/// Writable stream committing chunks through the descriptor face.
pub struct WriteStream {
    pub path: String,
    pub fd: Option<i32>,
    pub pending: bool,
    pub bytes_written: usize,
    auto_close: bool,
    construction_error: Option<VfsError>,
}

impl WriteStream {
    pub fn new(path: impl Into<PathArg>, options: WriteStreamOptions) -> Self {
        let target = as_path(path);
        let open = open_sync(
            &target,
            options.flags.as_deref().unwrap_or("w"),
            options.mode,
        );
        let (fd, error) = match open {
            Ok(fd) => {
                if let Some(start) = options.start {
                    if let Some(open) = lock(open_files()).get_mut(&fd) {
                        open.position = start;
                    }
                }
                (Some(fd), None)
            }
            Err(error) => (None, Some(error)),
        };
        Self {
            path: target,
            fd,
            pending: fd.is_none() && error.is_none(),
            bytes_written: 0,
            auto_close: options.auto_close.unwrap_or(true),
            construction_error: error,
        }
    }

    pub fn write(&mut self, data: impl AsRef<[u8]>) -> VfsResult<bool> {
        if let Some(error) = &self.construction_error {
            return Err(error.clone());
        }
        let Some(fd) = self.fd else {
            return Err(bad_file_descriptor("write"));
        };
        self.bytes_written += write_sync(fd, data)?;
        // The VFS commits synchronously, so no user-visible buffered amount ever
        // crosses the high-water mark; Node reports backpressure only for buffering.
        Ok(true)
    }

    pub fn end(&mut self, data: Option<&[u8]>) -> VfsResult<()> {
        if let Some(data) = data {
            self.write(data)?;
        }
        if self.auto_close {
            self.close();
        }
        Ok(())
    }

    pub fn close(&mut self) {
        if let Some(fd) = self.fd.take() {
            let _ = close_sync(fd);
        }
        self.pending = false;
    }
}

pub fn create_read_stream(path: impl Into<PathArg>, options: ReadStreamOptions) -> ReadStream {
    ReadStream::new(path, options)
}

pub fn create_write_stream(path: impl Into<PathArg>, options: WriteStreamOptions) -> WriteStream {
    WriteStream::new(path, options)
}

/// Open directory handle (`fs.Dir` subset) over a snapshot listing.
pub struct Dir {
    pub path: String,
    entries: Vec<Dirent>,
    index: Mutex<usize>,
}

impl Dir {
    pub async fn read(&self) -> Option<Dirent> {
        let mut index = lock(&self.index);
        let entry = self.entries.get(*index).cloned();
        *index += 1;
        entry
    }

    pub async fn close(&self) {
        *lock(&self.index) = self.entries.len();
    }

    pub fn close_sync(&self) {
        *lock(&self.index) = self.entries.len();
    }

    pub fn entries(&self) -> &[Dirent] {
        &self.entries
    }
}

pub fn opendir_sync(path: impl Into<PathArg>) -> VfsResult<Dir> {
    let target = as_path(path);
    let entries = readdir_sync(&target, true)?;
    Ok(Dir {
        path: target,
        entries,
        index: Mutex::new(0),
    })
}

fn watch_dispatcher() -> &'static Sender<Box<dyn FnOnce() + Send>> {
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

fn dispatch_watch(task: impl FnOnce() + Send + 'static) {
    let _ = watch_dispatcher().send(Box::new(task));
}

/// Filesystem change kind Node reports to watch listeners.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchEventType {
    Rename,
    Change,
}

impl WatchEventType {
    fn as_str(self) -> &'static str {
        match self {
            Self::Rename => "rename",
            Self::Change => "change",
        }
    }
}

pub type WatchListener = Arc<dyn Fn(WatchEventType, String) + Send + Sync>;

fn path_contains(parent: &str, child: &str) -> bool {
    parent == "/" || child == parent || child.starts_with(&format!("{parent}/"))
}

fn path_relative(parent: &str, child: &str) -> String {
    if child == parent {
        return String::new();
    }
    let prefix = if parent == "/" {
        "/".to_owned()
    } else {
        format!("{parent}/")
    };
    child.strip_prefix(&prefix).unwrap_or(child).into()
}

/// `fs.FSWatcher` over committed VFS mutations. Delivery is synchronous in the
/// native runtime; ordering still follows the committed mutation stream.
pub struct FSWatcher {
    target: String,
    directory: bool,
    recursive: bool,
    listener: Option<WatchListener>,
    closed: Arc<AtomicBool>,
    referenced: AtomicBool,
    dispose: Mutex<Option<Box<dyn Fn() + Send>>>,
}

impl FSWatcher {
    fn new(
        target: String,
        directory: bool,
        recursive: bool,
        listener: Option<WatchListener>,
    ) -> VfsResult<Self> {
        let filesystem = vfs()?;
        let closed = Arc::new(AtomicBool::new(false));
        let watcher_target = target.clone();
        let watcher_directory = directory;
        let watcher_listener = listener.clone();
        let closed_for_subscription = closed.clone();
        let dispose = filesystem.subscribe(move |mutation| {
            if closed_for_subscription.load(Ordering::SeqCst) {
                return;
            }
            let matches =
                mutation_matches(&mutation, &watcher_target, watcher_directory, recursive);
            if !matches {
                return;
            }
            let event_type = match &mutation {
                VfsMutation::Write {
                    entry_changed: false,
                    ..
                }
                | VfsMutation::Chmod { .. } => WatchEventType::Change,
                _ => WatchEventType::Rename,
            };
            let mutation_path = mutation_path(&mutation).to_owned();
            let filename = watcher_filename(
                &watcher_target,
                &mutation_path,
                watcher_directory,
                recursive,
            );
            if let Some(listener) = watcher_listener.clone() {
                dispatch_watch(move || listener(event_type, filename));
            }
        });
        Ok(Self {
            target,
            directory,
            recursive,
            listener,
            closed,
            referenced: AtomicBool::new(true),
            dispose: Mutex::new(Some(Box::new(dispose))),
        })
    }

    pub fn close(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Some(dispose) = lock(&self.dispose).take() {
            dispose();
        }
    }

    pub fn reference(&self) {
        self.referenced.store(true, Ordering::SeqCst);
    }
    pub fn unreference(&self) {
        self.referenced.store(false, Ordering::SeqCst);
    }
    pub fn has_ref(&self) -> bool {
        self.referenced.load(Ordering::SeqCst)
    }
    pub fn target(&self) -> &str {
        &self.target
    }
    pub fn watches_directory(&self) -> bool {
        self.directory
    }
    pub fn recursive(&self) -> bool {
        self.recursive
    }
    pub fn has_listener(&self) -> bool {
        self.listener.is_some()
    }
}

impl Drop for FSWatcher {
    fn drop(&mut self) {
        self.close();
    }
}

fn mutation_path(mutation: &VfsMutation) -> &str {
    match mutation {
        VfsMutation::Write { path, .. }
        | VfsMutation::Mkdir { path, .. }
        | VfsMutation::Remove { path }
        | VfsMutation::Chmod { path, .. } => path,
    }
}

fn mutation_matches(
    mutation: &VfsMutation,
    target: &str,
    directory: bool,
    recursive: bool,
) -> bool {
    let path = mutation_path(mutation);
    if path == target {
        return true;
    }
    if matches!(mutation, VfsMutation::Remove { .. }) && path_contains(path, target) {
        return true;
    }
    if !directory || !path_contains(target, path) {
        return false;
    }
    if recursive {
        return true;
    }
    let child = path_relative(target, path);
    !child.is_empty() && !child.starts_with("..") && !child.contains('/')
}

fn watcher_filename(target: &str, mutation_path: &str, directory: bool, recursive: bool) -> String {
    let relative = path_relative(target, mutation_path);
    if directory && path_contains(target, mutation_path) {
        if recursive {
            relative
        } else {
            relative.split('/').next().unwrap_or("").into()
        }
    } else {
        target.rsplit('/').next().unwrap_or(target).into()
    }
}

/// Watch one file or directory through the active VFS mutation stream.
pub fn watch_sync(
    path: impl Into<PathArg>,
    recursive: bool,
    listener: Option<WatchListener>,
) -> VfsResult<FSWatcher> {
    let target = as_path(path);
    let directory = stat_sync(&target, false)?.is_directory();
    FSWatcher::new(target, directory, recursive, listener)
}

pub type StatListener = Arc<dyn Fn(VfsStatsOrBigInt, VfsStatsOrBigInt) + Send + Sync>;

fn stats_changed(left: &VfsStatsOrBigInt, right: &VfsStatsOrBigInt) -> bool {
    left != right
}

fn stat_or_missing(path: &str, bigint: bool) -> VfsStatsOrBigInt {
    match stat_sync(path, bigint) {
        Ok(stats) => stats,
        Err(error) if error.code == "ENOENT" => {
            VfsStatsOrBigInt::Plain(crate::units::u064c::memory::VfsStats::missing())
        }
        Err(_) => VfsStatsOrBigInt::Plain(crate::units::u064c::memory::VfsStats::missing()),
    }
}

/// Poll-style stat watcher. The VFS mutation stream supplies the wakeups; the
/// comparison remains stat-based exactly like the oracle's interval check.
pub struct StatWatcher {
    pub path: String,
    bigint: bool,
    listener: StatListener,
    previous: Arc<Mutex<VfsStatsOrBigInt>>,
    stopped: Arc<AtomicBool>,
    referenced: AtomicBool,
    dispose: Mutex<Option<Box<dyn Fn() + Send>>>,
}

impl StatWatcher {
    fn new(path: String, bigint: bool, listener: StatListener) -> VfsResult<Self> {
        let filesystem = vfs()?;
        let previous = stat_or_missing(&path, bigint);
        let watcher_path = path.clone();
        let stopped = Arc::new(AtomicBool::new(false));
        let stopped_for_subscription = stopped.clone();
        let previous_shared = Arc::new(Mutex::new(previous));
        let previous_for_subscription = previous_shared.clone();
        let listener_for_subscription = listener.clone();
        let dispose = filesystem.subscribe(move |mutation| {
            let mutation_path = mutation_path(&mutation).to_owned();
            if !(path_contains(&watcher_path, &mutation_path)
                || path_contains(&mutation_path, &watcher_path))
            {
                return;
            }
            if stopped_for_subscription.load(Ordering::SeqCst) {
                return;
            }
            let watcher_path = watcher_path.clone();
            let previous_for_task = previous_for_subscription.clone();
            let listener_for_task = listener_for_subscription.clone();
            dispatch_watch(move || {
                let current = stat_or_missing(&watcher_path, bigint);
                let mut previous = lock(&previous_for_task);
                if stats_changed(&current, &previous) {
                    let old = previous.clone();
                    *previous = current.clone();
                    drop(previous);
                    listener_for_task(current, old);
                }
            });
        });
        Ok(Self {
            path,
            bigint,
            listener,
            previous: previous_shared,
            stopped,
            referenced: AtomicBool::new(true),
            dispose: Mutex::new(Some(Box::new(dispose))),
        })
    }

    pub fn stop(&self) {
        if self.stopped.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Some(dispose) = lock(&self.dispose).take() {
            dispose();
        }
    }
    pub fn reference(&self) {
        self.referenced.store(true, Ordering::SeqCst);
    }
    pub fn unreference(&self) {
        self.referenced.store(false, Ordering::SeqCst);
    }
    pub fn has_ref(&self) -> bool {
        self.referenced.load(Ordering::SeqCst)
    }
    pub fn uses_bigint(&self) -> bool {
        self.bigint
    }
    pub fn listener_count(&self) -> usize {
        let _ = &self.listener;
        1
    }
}

impl Drop for StatWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

fn stat_watchers() -> &'static Mutex<Vec<Arc<StatWatcher>>> {
    static WATCHERS: OnceLock<Mutex<Vec<Arc<StatWatcher>>>> = OnceLock::new();
    WATCHERS.get_or_init(|| Mutex::new(Vec::new()))
}

/// Watch stat transitions for one path.
pub fn watch_file(
    path: impl Into<PathArg>,
    bigint: bool,
    listener: StatListener,
) -> VfsResult<Arc<StatWatcher>> {
    let watcher = Arc::new(StatWatcher::new(as_path(path), bigint, listener)?);
    lock(stat_watchers()).push(watcher.clone());
    Ok(watcher)
}

/// Remove stat watchers for `path`. Node removes one matching listener; the
/// native representation stores one listener per watcher, so all watchers for
/// the path are removed when no listener identity is supplied.
pub fn unwatch_file(path: impl Into<PathArg>) {
    let target = as_path(path);
    lock(stat_watchers()).retain(|watcher| {
        if watcher.path == target {
            watcher.stop();
            false
        } else {
            true
        }
    });
}

/// One event yielded by the promise-style watch iterator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchEvent {
    pub event_type: WatchEventType,
    pub filename: String,
}

/// Rust async-iterator projection of `fs.promises.watch`.
pub struct PromiseWatch {
    receiver: tokio::sync::mpsc::UnboundedReceiver<WatchEvent>,
    watcher: Option<FSWatcher>,
}

impl PromiseWatch {
    /// Read the next event, or `None` after the iterator is closed.
    pub async fn next_event(&mut self) -> Option<WatchEvent> {
        self.receiver.recv().await
    }

    /// Close the underlying watcher and end iteration after queued events drain.
    pub fn close(&mut self) {
        if let Some(watcher) = self.watcher.take() {
            watcher.close();
        }
    }
}

impl Drop for PromiseWatch {
    fn drop(&mut self) {
        self.close();
    }
}

/// Promise face (`node:fs/promises`) over the same active VFS.
pub mod promises {
    use super::*;

    pub async fn read_file(
        path: impl Into<PathArg>,
        encoding: Option<&str>,
    ) -> VfsResult<FileData> {
        let target = as_path(path);
        let filesystem = vfs()?;
        if let Some(wait) = filesystem.when_readable(&target) {
            wait.await?;
        }
        read_file_sync(target, encoding)
    }

    pub async fn write_file(
        path: impl Into<PathArg>,
        data: impl Into<Vec<u8>>,
        mode: Option<u32>,
        flag: Option<&str>,
    ) -> VfsResult<()> {
        let target = as_path(path);
        if flag.is_some_and(|flag| flag.contains('x')) && exists_sync(&target)? {
            return Err(VfsError {
                code: "EEXIST".into(),
                syscall: "open".into(),
                path: target.clone(),
                message: format!("EEXIST: file already exists, open '{target}'"),
            });
        }
        if flag.is_some_and(|flag| flag.starts_with('a')) {
            append_file_sync(target, data)
        } else {
            write_file_sync(target, data, mode, flag)
        }
    }

    pub async fn append_file(path: impl Into<PathArg>, data: impl Into<Vec<u8>>) -> VfsResult<()> {
        append_file_sync(path, data)
    }

    pub async fn mkdir(
        path: impl Into<PathArg>,
        recursive: bool,
        mode: Option<u32>,
    ) -> VfsResult<Option<String>> {
        mkdir_sync(path, recursive, mode)
    }

    pub async fn mkdtemp(prefix: &str) -> VfsResult<String> {
        mkdtemp_sync(prefix)
    }

    pub async fn readdir(
        path: impl Into<PathArg>,
        with_file_types: bool,
    ) -> VfsResult<Vec<Dirent>> {
        readdir_sync(path, with_file_types)
    }

    pub async fn stat(path: impl Into<PathArg>, bigint: bool) -> VfsResult<VfsStatsOrBigInt> {
        stat_sync(path, bigint)
    }

    pub async fn lstat(path: impl Into<PathArg>, bigint: bool) -> VfsResult<VfsStatsOrBigInt> {
        lstat_sync(path, bigint)
    }

    pub async fn realpath(path: impl Into<PathArg>) -> VfsResult<String> {
        realpath_sync(path)
    }

    pub async fn rm(path: impl Into<PathArg>, recursive: bool, force: bool) -> VfsResult<()> {
        rm_sync(path, recursive, force)
    }

    pub async fn unlink(path: impl Into<PathArg>) -> VfsResult<()> {
        unlink_sync(path)
    }

    pub async fn rename(from: impl Into<PathArg>, to: impl Into<PathArg>) -> VfsResult<()> {
        rename_sync(from, to)
    }

    pub async fn access(path: impl Into<PathArg>) -> VfsResult<()> {
        access_sync(path)
    }

    pub async fn chmod(path: impl Into<PathArg>, mode: impl Into<FileMode>) -> VfsResult<()> {
        chmod_sync(path, mode)
    }

    fn cp_boxed(
        source: String,
        target: String,
    ) -> dsh_prelude::futures::future::BoxFuture<'static, VfsResult<()>> {
        async move {
            let filesystem = vfs()?;
            let stats = stat_sync(&source, false)?;
            if stats.is_directory() {
                mkdir_sync(&target, true, None)?;
                for name in readdir_names_sync(&source)? {
                    cp_boxed(format!("{source}/{name}"), format!("{target}/{name}")).await?;
                }
                return Ok(());
            }
            if let Some(parent) = Some(dirname(&target)) {
                mkdir_sync(parent, true, None)?;
            }
            if let Some(wait) = filesystem.when_readable(&source) {
                wait.await?;
            }
            write_file_sync(&target, filesystem.read_file_sync(&source)?, None, None)
        }
        .boxed()
    }

    /// Copy one file or directory tree, waiting for lazy files exactly where read does.
    pub async fn cp(from: impl Into<PathArg>, to: impl Into<PathArg>) -> VfsResult<()> {
        cp_boxed(as_path(from), as_path(to)).await
    }

    pub async fn link(from: impl Into<PathArg>, to: impl Into<PathArg>) -> VfsResult<()> {
        link_sync(from, to)
    }

    pub async fn open(
        path: impl Into<PathArg>,
        flags: &str,
        mode: Option<u32>,
    ) -> VfsResult<FileHandle> {
        let target = as_path(path);
        let filesystem = vfs()?;
        if let Some(wait) = filesystem.when_readable(&target) {
            wait.await?;
        }
        open_handle_sync(target, flags, mode)
    }

    pub async fn opendir(path: impl Into<PathArg>) -> VfsResult<Dir> {
        opendir_sync(path)
    }

    /// Open the asynchronous watch iterator. Events retain the callback watcher's
    /// rename/change classification and path projection.
    pub async fn watch(path: impl Into<PathArg>, recursive: bool) -> VfsResult<PromiseWatch> {
        let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
        let listener: WatchListener = Arc::new(move |event_type, filename| {
            let _ = sender.send(WatchEvent {
                event_type,
                filename,
            });
        });
        let watcher = watch_sync(path, recursive, Some(listener))?;
        Ok(PromiseWatch {
            receiver,
            watcher: Some(watcher),
        })
    }

    pub async fn truncate(path: impl Into<PathArg>, length: usize) -> VfsResult<()> {
        vfs()?.truncate_sync(&as_path(path), length)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_lock() -> MutexGuard<'static, ()> {
        static TEST_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        lock(TEST_LOCK.get_or_init(|| Mutex::new(())))
    }

    fn mounted() -> MemoryVfs {
        let vfs = MemoryVfs::new();
        set_active_vfs(vfs.clone());
        vfs
    }

    #[test]
    fn bridge_reads_writes_stats_and_lists() {
        let _guard = test_lock();
        mounted();
        mkdir_sync("/dsh/config", true, None).unwrap();
        write_text_sync("/dsh/config/cordis.yml", "- id: timer\n", None, None).unwrap();
        assert_eq!(
            read_file_sync("/dsh/config/cordis.yml", Some("utf8")).unwrap(),
            FileData::Text("- id: timer\n".into())
        );
        assert_eq!(
            readdir_names_sync("/dsh/config").unwrap(),
            vec!["cordis.yml"]
        );
        assert!(
            stat_sync("/dsh/config/cordis.yml", false)
                .unwrap()
                .is_file()
        );
    }

    #[test]
    fn descriptors_continue_cursor_and_reject_close_twice() {
        let _guard = test_lock();
        mounted();
        write_text_sync("/dsh/log", "abcdef", None, None).unwrap();
        let fd = open_sync("/dsh/log", "r", None).unwrap();
        let mut bytes = [0; 2];
        assert_eq!(read_sync(fd, &mut bytes, 0, 2, None).unwrap(), 2);
        assert_eq!(&bytes, b"ab");
        assert_eq!(read_sync(fd, &mut bytes, 0, 2, None).unwrap(), 2);
        assert_eq!(&bytes, b"cd");
        close_sync(fd).unwrap();
        assert_eq!(close_sync(fd).unwrap_err().code, "EBADF");
    }

    #[tokio::test]
    async fn append_handle_preserves_append_semantics() {
        let _guard = test_lock();
        mounted();
        write_text_sync("/dsh/log.jsonl", "header\n", None, None).unwrap();
        let handle = promises::open("/dsh/log.jsonl", "a", None).await.unwrap();
        handle.write_file("batch\n").await.unwrap();
        handle.close().await.unwrap();
        assert_eq!(
            read_file_sync("/dsh/log.jsonl", Some("utf8")).unwrap(),
            FileData::Text("header\nbatch\n".into())
        );
    }

    #[tokio::test]
    async fn read_stream_chunks_inclusive_ranges() {
        let _guard = test_lock();
        mounted();
        write_text_sync("/dsh/input", "0123456789", None, None).unwrap();
        let mut stream = create_read_stream(
            "/dsh/input",
            ReadStreamOptions {
                start: Some(2),
                end: Some(7),
                high_water_mark: Some(2),
                ..ReadStreamOptions::default()
            },
        );
        assert_eq!(stream.next_chunk().await.unwrap(), Some(b"23".to_vec()));
        assert_eq!(stream.next_chunk().await.unwrap(), Some(b"45".to_vec()));
        assert_eq!(stream.next_chunk().await.unwrap(), Some(b"67".to_vec()));
        assert_eq!(stream.next_chunk().await.unwrap(), None);
        assert_eq!(stream.bytes_read, 6);
    }
}
