//! Synchronous in-memory filesystem behind the worker's Node compatibility surface.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::super::u052a::posix_path::{dirname, join, normalize, resolve};
use super::tar::parse_tar;

pub const DEFAULT_FILE_MODE: u32 = 0o644;
pub const DEFAULT_DIRECTORY_MODE: u32 = 0o755;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VfsError {
    pub code: &'static str,
    pub syscall: &'static str,
    pub path: String,
    pub message: String,
}

impl VfsError {
    fn new(code: &'static str, syscall: &'static str, path: impl Into<String>) -> Self {
        let path = path.into();
        Self {
            code,
            syscall,
            path: path.clone(),
            message: format!("{code}: {syscall} failed, {syscall} '{path}'"),
        }
    }
}

impl std::fmt::Display for VfsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for VfsError {}

pub type VfsResult<T> = Result<T, VfsError>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VfsStats {
    pub size: u64,
    pub ino: u64,
    pub mode: u32,
    #[serde(rename = "mtimeMs")]
    pub mtime_ms: f64,
    #[serde(rename = "ctimeMs")]
    pub ctime_ms: f64,
    #[serde(rename = "atimeMs")]
    pub atime_ms: f64,
    #[serde(rename = "birthtimeMs")]
    pub birthtime_ms: f64,
    pub directory: bool,
    pub nlink: u64,
}

impl VfsStats {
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VfsDirent {
    pub name: String,
    pub directory: bool,
}

#[derive(Debug, Clone)]
struct FileNode {
    bytes: Vec<u8>,
    mtime_ms: f64,
    mode: u32,
    identity: u64,
    links: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum VfsMutation {
    Write { path: String },
    Mkdir { path: String },
    Rename { from: String, to: String },
    Remove { path: String },
    Chmod { path: String, mode: u32 },
    Truncate { path: String, length: u64 },
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as f64)
        .unwrap_or(0.0)
}

fn key(path: &str) -> String {
    let absolute = normalize(&resolve(&[path]));
    if absolute.len() > 1 {
        absolute.trim_end_matches('/').into()
    } else {
        absolute
    }
}

/// Filesystem held in file and directory maps. Every public path is normalized to an
/// absolute POSIX path without a trailing separator. Permission bits round-trip but are
/// intentionally not enforced, matching the single-owner browser VFS oracle.
#[derive(Debug, Clone)]
pub struct MemoryVfs {
    files: BTreeMap<String, FileNode>,
    directories: BTreeSet<String>,
    directory_modes: BTreeMap<String, u32>,
    directory_mtimes: BTreeMap<String, f64>,
    identities: BTreeMap<String, u64>,
    last_identity: u64,
    mutations: Vec<VfsMutation>,
}

impl Default for MemoryVfs {
    fn default() -> Self {
        Self {
            files: BTreeMap::new(),
            directories: BTreeSet::from(["/".into()]),
            directory_modes: BTreeMap::new(),
            directory_mtimes: BTreeMap::new(),
            identities: BTreeMap::new(),
            last_identity: 0,
            mutations: vec![],
        }
    }
}

impl MemoryVfs {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn mutations(&self) -> &[VfsMutation] {
        &self.mutations
    }
    pub fn take_mutations(&mut self) -> Vec<VfsMutation> {
        std::mem::take(&mut self.mutations)
    }

    fn publish(&mut self, mutation: VfsMutation) {
        self.mutations.push(mutation);
    }

    fn identity_for(&mut self, path: &str) -> u64 {
        if let Some(identity) = self.identities.get(path) {
            return *identity;
        }
        self.last_identity += 1;
        self.identities.insert(path.into(), self.last_identity);
        self.last_identity
    }

    fn stats(
        &self,
        _path: &str,
        size: u64,
        mtime: f64,
        directory: bool,
        ino: u64,
        mode: u32,
        nlink: u64,
    ) -> VfsStats {
        VfsStats {
            size,
            ino,
            mtime_ms: mtime,
            ctime_ms: mtime,
            atime_ms: mtime,
            birthtime_ms: mtime,
            mode: (if directory { 0o040000 } else { 0o100000 }) | (mode & 0o777),
            directory,
            nlink,
        }
    }

    /// Seed file bytes without publishing a runtime mutation.
    pub fn seed(&mut self, path: &str, bytes: impl Into<Vec<u8>>) {
        let target = key(path);
        self.seed_directory(&dirname(&target));
        let identity = self.identity_for(&target);
        let node = FileNode {
            bytes: bytes.into(),
            mtime_ms: now_ms(),
            mode: DEFAULT_FILE_MODE,
            identity,
            links: BTreeSet::from([target.clone()]),
        };
        self.files.insert(target, node);
    }

    pub fn seed_directory(&mut self, path: &str) {
        let mut current = if path.starts_with('/') {
            String::new()
        } else {
            String::from("/")
        };
        for segment in normalize(path)
            .split('/')
            .filter(|segment| !segment.is_empty() && *segment != ".")
        {
            if segment == ".." {
                continue;
            }
            current.push('/');
            current.push_str(segment);
            self.directories.insert(current.clone());
        }
    }

    /// Mount all regular files and directories in one uncompressed tar image.
    pub fn seed_tar(&mut self, archive: &[u8], root: &str) -> Result<(), String> {
        for entry in parse_tar(archive)? {
            let path = key(&join(&[root, &entry.name]));
            if entry.directory {
                self.seed_directory(&path);
            } else {
                self.seed(&path, entry.bytes);
                if let Some(node) = self.files.get_mut(&path) {
                    node.mode = entry.mode & 0o777;
                }
            }
        }
        Ok(())
    }

    fn require_file(&self, syscall: &'static str, path: &str) -> VfsResult<&FileNode> {
        let target = key(path);
        if self.directories.contains(&target) {
            return Err(VfsError::new("EISDIR", syscall, target));
        }
        self.files
            .get(&target)
            .ok_or_else(|| VfsError::new("ENOENT", syscall, target))
    }

    pub fn read_file(&self, path: &str) -> VfsResult<Vec<u8>> {
        Ok(self.require_file("open", path)?.bytes.clone())
    }

    pub fn read_to_string(&self, path: &str) -> VfsResult<String> {
        String::from_utf8(self.read_file(path)?)
            .map_err(|_| VfsError::new("EILSEQ", "read", key(path)))
    }

    fn parent_directory(&self, syscall: &'static str, path: &str) -> VfsResult<String> {
        let parent = dirname(path);
        if !self.directories.contains(&parent) {
            return Err(VfsError::new("ENOENT", syscall, parent));
        }
        Ok(parent)
    }

    pub fn write_file(&mut self, path: &str, bytes: impl Into<Vec<u8>>) -> VfsResult<()> {
        let target = key(path);
        self.parent_directory("open", &target)?;
        if self.directories.contains(&target) {
            return Err(VfsError::new("EISDIR", "open", target));
        }
        let bytes = bytes.into();
        let time = now_ms();
        if let Some(node) = self.files.get_mut(&target) {
            node.bytes = bytes;
            node.mtime_ms = time;
        } else {
            let identity = self.identity_for(&target);
            self.files.insert(
                target.clone(),
                FileNode {
                    bytes,
                    mtime_ms: time,
                    mode: DEFAULT_FILE_MODE,
                    identity,
                    links: BTreeSet::from([target.clone()]),
                },
            );
        }
        self.touch_directory(&dirname(&target), time);
        self.publish(VfsMutation::Write { path: target });
        Ok(())
    }

    pub fn write_text(&mut self, path: &str, text: &str) -> VfsResult<()> {
        self.write_file(path, text.as_bytes().to_vec())
    }

    pub fn append_file(&mut self, path: &str, bytes: &[u8]) -> VfsResult<()> {
        let mut data = if self.exists(path) {
            self.read_file(path)?
        } else {
            vec![]
        };
        data.extend_from_slice(bytes);
        self.write_file(path, data)
    }

    fn touch_directory(&mut self, path: &str, time: f64) {
        if self.directories.contains(path) {
            self.directory_mtimes.insert(path.into(), time);
        }
    }

    pub fn mkdir(&mut self, path: &str, recursive: bool, mode: Option<u32>) -> VfsResult<()> {
        let target = key(path);
        if self.files.contains_key(&target) || self.directories.contains(&target) {
            return Err(VfsError::new("EEXIST", "mkdir", target));
        }
        if recursive {
            self.seed_directory(&target);
        } else {
            self.parent_directory("mkdir", &target)?;
            self.directories.insert(target.clone());
        }
        if let Some(mode) = mode {
            self.directory_modes.insert(target.clone(), mode & 0o777);
        }
        self.touch_directory(&dirname(&target), now_ms());
        self.publish(VfsMutation::Mkdir { path: target });
        Ok(())
    }

    pub fn exists(&self, path: &str) -> bool {
        let target = key(path);
        self.files.contains_key(&target) || self.directories.contains(&target)
    }

    pub fn stat(&self, path: &str) -> VfsResult<VfsStats> {
        let target = key(path);
        if let Some(node) = self.files.get(&target) {
            return Ok(self.stats(
                &target,
                node.bytes.len() as u64,
                node.mtime_ms,
                false,
                node.identity,
                node.mode,
                node.links.len() as u64,
            ));
        }
        if self.directories.contains(&target) {
            let mode = self
                .directory_modes
                .get(&target)
                .copied()
                .unwrap_or(DEFAULT_DIRECTORY_MODE);
            let mtime = self.directory_mtimes.get(&target).copied().unwrap_or(0.0);
            let ino = self.identities.get(&target).copied().unwrap_or(1);
            return Ok(self.stats(&target, 0, mtime, true, ino, mode, 1));
        }
        Err(VfsError::new("ENOENT", "stat", target))
    }

    pub fn readdir(&self, path: &str) -> VfsResult<Vec<String>> {
        Ok(self
            .readdir_dirents(path)?
            .into_iter()
            .map(|entry| entry.name)
            .collect())
    }

    pub fn readdir_dirents(&self, path: &str) -> VfsResult<Vec<VfsDirent>> {
        let target = key(path);
        if self.files.contains_key(&target) {
            return Err(VfsError::new("ENOTDIR", "scandir", target));
        }
        if !self.directories.contains(&target) {
            return Err(VfsError::new("ENOENT", "scandir", target));
        }
        let prefix = if target == "/" {
            "/".into()
        } else {
            format!("{target}/")
        };
        let mut names = BTreeMap::new();
        for directory in self.directories.range(prefix.clone()..) {
            if !directory.starts_with(&prefix) {
                break;
            }
            let rest = &directory[prefix.len()..];
            if rest.is_empty() || rest.contains('/') {
                continue;
            }
            names.insert(rest.to_owned(), true);
        }
        for file in self.files.range(prefix.clone()..).map(|(path, _)| path) {
            if !file.starts_with(&prefix) {
                break;
            }
            let rest = &file[prefix.len()..];
            if rest.is_empty() || rest.contains('/') {
                continue;
            }
            names.insert(rest.to_owned(), false);
        }
        Ok(names
            .into_iter()
            .map(|(name, directory)| VfsDirent { name, directory })
            .collect())
    }

    pub fn rename(&mut self, from: &str, to: &str) -> VfsResult<()> {
        let source = key(from);
        let target = key(to);
        if source == target {
            return Ok(());
        }
        self.parent_directory("rename", &target)?;
        if self.files.contains_key(&target) || self.directories.contains(&target) {
            return Err(VfsError::new("EEXIST", "rename", target));
        }
        if let Some(mut node) = self.files.remove(&source) {
            node.links.remove(&source);
            node.links.insert(target.clone());
            node.mtime_ms = now_ms();
            self.files.insert(target.clone(), node);
        } else if self.directories.contains(&source) {
            let moved_dirs: Vec<String> = self
                .directories
                .iter()
                .filter(|path| **path == source || path.starts_with(&format!("{source}/")))
                .cloned()
                .collect();
            let moved_files: Vec<String> = self
                .files
                .keys()
                .filter(|path| path.starts_with(&format!("{source}/")))
                .cloned()
                .collect();
            for path in moved_dirs {
                self.directories.remove(&path);
                self.directories
                    .insert(format!("{target}{}", &path[source.len()..]));
            }
            for path in moved_files {
                if let Some(mut node) = self.files.remove(&path) {
                    let next = format!("{target}{}", &path[source.len()..]);
                    node.links.remove(&path);
                    node.links.insert(next.clone());
                    self.files.insert(next, node);
                }
            }
        } else {
            return Err(VfsError::new("ENOENT", "rename", source));
        }
        self.publish(VfsMutation::Rename {
            from: source,
            to: target,
        });
        Ok(())
    }

    pub fn unlink(&mut self, path: &str) -> VfsResult<()> {
        let target = key(path);
        if self.directories.contains(&target) {
            return Err(VfsError::new("EISDIR", "unlink", target));
        }
        let Some(mut node) = self.files.remove(&target) else {
            return Err(VfsError::new("ENOENT", "unlink", target));
        };
        node.links.remove(&target);
        for link in node.links.iter() {
            if let Some(other) = self.files.get_mut(link) {
                other.links = node.links.clone();
            }
        }
        self.publish(VfsMutation::Remove { path: target });
        Ok(())
    }

    pub fn rm(&mut self, path: &str, recursive: bool, force: bool) -> VfsResult<()> {
        let target = key(path);
        if self.files.contains_key(&target) {
            return self.unlink(&target);
        }
        if !self.directories.contains(&target) {
            return if force {
                Ok(())
            } else {
                Err(VfsError::new("ENOENT", "rm", target))
            };
        }
        if target == "/" {
            return Err(VfsError::new("EPERM", "rm", target));
        }
        if !recursive && (!self.readdir(&target)?.is_empty()) {
            return Err(VfsError::new("ENOTEMPTY", "rm", target));
        }
        let prefix = format!("{target}/");
        let file_paths: Vec<String> = self
            .files
            .keys()
            .filter(|path| path.starts_with(&prefix))
            .cloned()
            .collect();
        for path in file_paths {
            self.files.remove(&path);
        }
        let dirs: Vec<String> = self
            .directories
            .iter()
            .filter(|dir| **dir == target || dir.starts_with(&prefix))
            .cloned()
            .collect();
        for dir in dirs {
            self.directories.remove(&dir);
        }
        self.publish(VfsMutation::Remove { path: target });
        Ok(())
    }

    pub fn link(&mut self, existing: &str, next: &str) -> VfsResult<()> {
        let existing = key(existing);
        let next = key(next);
        self.parent_directory("link", &next)?;
        if self.files.contains_key(&next) || self.directories.contains(&next) {
            return Err(VfsError::new("EEXIST", "link", next));
        }
        let Some(node) = self.files.get_mut(&existing) else {
            return Err(VfsError::new("ENOENT", "link", existing));
        };
        node.links.insert(next.clone());
        let clone = node.clone();
        self.files.insert(next.clone(), clone);
        self.publish(VfsMutation::Write { path: next });
        Ok(())
    }

    pub fn truncate(&mut self, path: &str, length: usize) -> VfsResult<()> {
        let target = key(path);
        let node = self
            .files
            .get_mut(&target)
            .ok_or_else(|| VfsError::new("ENOENT", "truncate", target.clone()))?;
        node.bytes.resize(length, 0);
        node.mtime_ms = now_ms();
        self.publish(VfsMutation::Truncate {
            path: target,
            length: length as u64,
        });
        Ok(())
    }

    pub fn chmod(&mut self, path: &str, mode: u32) -> VfsResult<()> {
        let target = key(path);
        if let Some(node) = self.files.get_mut(&target) {
            node.mode = mode & 0o777;
        } else if self.directories.contains(&target) {
            self.directory_modes.insert(target.clone(), mode & 0o777);
        } else {
            return Err(VfsError::new("ENOENT", "chmod", target));
        }
        self.publish(VfsMutation::Chmod { path: target, mode });
        Ok(())
    }

    pub fn mkdtemp(&mut self, prefix: &str) -> VfsResult<String> {
        for _ in 0..1000 {
            let suffix = format!("{:06x}", (now_ms() as u64 ^ randish()) & 0xff_ff_ff);
            let path = format!("{prefix}{suffix}");
            if !self.exists(&path) {
                self.mkdir(&path, false, Some(0o700))?;
                return Ok(key(&path));
            }
        }
        Err(VfsError::new("EEXIST", "mkdtemp", prefix))
    }

    pub fn file_names(&self) -> Vec<String> {
        self.files.keys().cloned().collect()
    }
}

fn randish() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.subsec_nanos() as u64 ^ duration.as_secs())
        .unwrap_or(1)
}
