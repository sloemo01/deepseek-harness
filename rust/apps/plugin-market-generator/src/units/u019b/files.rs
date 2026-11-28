//! Atomic file writes and read-only package file trees.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use dsh_prelude::anyhow::{Result, anyhow};

/// Largest manifest, locale, or workspace file read, in bytes.
pub const MAX_TEXT_FILE_BYTES: usize = 1024 * 1024;

/// Backing bytes for one regular file.
#[derive(Clone)]
pub enum FileData {
    Bytes(Arc<Vec<u8>>),
    GitBlob {
        repository: Arc<crate::units::u019b::fetchers::GitRepository>,
        blob: String,
    },
}

/// One regular file of a [`PackageFiles`] tree.
#[derive(Clone)]
pub struct FileEntry {
    pub size: usize,
    pub data: FileData,
}

impl FileEntry {
    pub fn bytes(bytes: impl Into<Vec<u8>>) -> Self {
        let bytes = Arc::new(bytes.into());
        Self {
            size: bytes.len(),
            data: FileData::Bytes(bytes),
        }
    }

    pub async fn read(&self) -> Result<Vec<u8>> {
        match &self.data {
            FileData::Bytes(bytes) => Ok((**bytes).clone()),
            FileData::GitBlob { repository, blob } => repository.cat_blob(blob).await,
        }
    }
}

/// Names directly inside one directory.
#[derive(Default)]
struct Children {
    directories: BTreeSet<String>,
    files: BTreeSet<String>,
}

/// The regular files of an npm tarball or a Git tree, addressed by normalized
/// POSIX paths relative to the tree root.
#[derive(Clone)]
pub struct PackageFiles {
    files: Arc<BTreeMap<String, FileEntry>>,
    children: Arc<HashMap<String, Children>>,
}

impl PackageFiles {
    pub fn new(files: BTreeMap<String, FileEntry>) -> Self {
        let mut children = HashMap::<String, Children>::new();
        for path in files.keys() {
            let segments = path.split('/').collect::<Vec<_>>();
            for (depth, name) in segments.iter().enumerate() {
                let directory = segments[..depth].join("/");
                let entry = children.entry(directory).or_default();
                if depth == segments.len() - 1 {
                    entry.files.insert((*name).to_owned());
                } else {
                    entry.directories.insert((*name).to_owned());
                }
            }
        }
        Self {
            files: Arc::new(files),
            children: Arc::new(children),
        }
    }

    /// Resolve a relative reference inside the tree, rejecting absolute paths
    /// and references that escape the root.
    pub fn resolve(base: &str, reference: &str) -> Option<String> {
        if reference.starts_with('/') {
            return None;
        }
        let mut segments: Vec<&str> = if base.is_empty() {
            Vec::new()
        } else {
            base.split('/').collect()
        };
        for segment in reference.split('/') {
            match segment {
                "" | "." => {}
                ".." => {
                    if segments.pop().is_none() {
                        return None;
                    }
                }
                part => segments.push(part),
            }
        }
        Some(segments.join("/"))
    }

    pub fn file(&self, path: &str) -> Option<&FileEntry> {
        self.files.get(path)
    }

    /// Read a text file, enforcing the common text-file byte limit.
    pub async fn read(&self, path: &str) -> Result<Option<Vec<u8>>> {
        let Some(file) = self.files.get(path) else {
            return Ok(None);
        };
        if file.size > MAX_TEXT_FILE_BYTES {
            return Err(anyhow!("{} exceeds {} bytes", path, MAX_TEXT_FILE_BYTES));
        }
        Ok(Some(file.read().await?))
    }

    pub fn directories(&self, dir: &str) -> Vec<String> {
        self.children
            .get(dir)
            .map(|children| children.directories.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn file_names(&self, dir: &str) -> Vec<String> {
        self.children
            .get(dir)
            .map(|children| children.files.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Return the files below `dir`, rerooted at that directory.
    pub fn within(&self, dir: &str) -> Self {
        if dir.is_empty() {
            return self.clone();
        }
        let prefix = format!("{dir}/");
        let inside = self
            .files
            .iter()
            .filter_map(|(path, entry)| {
                path.strip_prefix(&prefix)
                    .map(|relative| (relative.to_owned(), entry.clone()))
            })
            .collect();
        Self::new(inside)
    }

    #[cfg(test)]
    pub fn from_strings(entries: &[(&str, &str)]) -> Self {
        Self::new(
            entries
                .iter()
                .map(|(path, text)| ((*path).to_owned(), FileEntry::bytes(text.as_bytes())))
                .collect(),
        )
    }
}

/// Write bytes through a temporary sibling and rename. An identical existing
/// file is left untouched, preserving its modification time.
pub fn write_if_changed(file: impl AsRef<Path>, contents: impl AsRef<[u8]>) -> Result<bool> {
    let file = file.as_ref();
    let bytes = contents.as_ref();
    if file.exists() && fs::read(file).is_ok_and(|existing| existing == bytes) {
        return Ok(false);
    }
    if let Some(parent) = file
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    let unique = format!(
        ".tmp-{}-{:x}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    );
    let temporary: PathBuf = file.with_file_name(format!(
        "{}{}",
        file.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("output"),
        unique
    ));
    fs::write(&temporary, bytes)?;
    fs::rename(&temporary, file)?;
    Ok(true)
}

/// Parse a JSON file written by [`write_if_changed`], treating absent or
/// malformed files as absent.
pub fn read_json_file(file: impl AsRef<Path>) -> Option<serde_json::Value> {
    serde_json::from_str(&fs::read_to_string(file).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_references_inside_tree() {
        assert_eq!(PackageFiles::resolve("", "./a/b").as_deref(), Some("a/b"));
        assert_eq!(PackageFiles::resolve("a", "../c").as_deref(), Some("c"));
        assert_eq!(PackageFiles::resolve("a", "../.."), None);
        assert_eq!(PackageFiles::resolve("", "/etc/passwd"), None);
        assert_eq!(PackageFiles::resolve("a", ".").as_deref(), Some("a"));
        assert_eq!(PackageFiles::resolve("", "x/").as_deref(), Some("x"));
    }

    #[test]
    fn lists_and_reroots_children() {
        let files =
            PackageFiles::from_strings(&[("a/x.json", "1"), ("a/b/y.json", "2"), ("z", "3")]);
        assert_eq!(files.directories(""), vec!["a"]);
        assert_eq!(files.file_names(""), vec!["z"]);
        assert_eq!(files.file_names("a"), vec!["x.json"]);
        let bytes = dsh_prelude::futures::executor::block_on(files.within("a").read("b/y.json"))
            .unwrap()
            .unwrap();
        assert_eq!(bytes, b"2");
    }
}
