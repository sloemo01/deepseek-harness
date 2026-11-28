//! Pinned upstream skill archive verification and extraction.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpstreamSkillSelection {
    pub repository: String,
    pub commit: String,
    pub directory: String,
    pub license: String,
    #[serde(default)]
    pub exclude: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpstreamSkillSet {
    #[serde(flatten)]
    pub selection: UpstreamSkillSelection,
    pub bytes: u64,
    pub sha256: String,
}

pub fn is_kept(selection: &UpstreamSkillSelection, path: &str) -> bool {
    path == selection.license
        || (path.starts_with(&format!("{}/", selection.directory))
            && !selection.exclude.iter().any(|x| x == path))
}

/// Validate one slash-separated repository-relative archive path before extraction.
pub fn validate_archive_path(path: &str) -> Result<PathBuf, String> {
    if path.is_empty() {
        return Err("the archive holds an empty path".into());
    }
    let mut out = PathBuf::new();
    for segment in path.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." || segment.contains('\\') {
            return Err(format!("the archive holds the unsafe path {path}"));
        }
        out.push(segment);
    }
    if Path::new(path)
        .components()
        .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(format!("the archive holds the unsafe path {path}"));
    }
    Ok(out)
}

/// Digest files by sorted paths plus exact byte lengths/content. Compression and
/// archive framing intentionally do not affect the digest.
pub fn digest_files(files: &BTreeMap<String, Vec<u8>>) -> String {
    let mut hash = Sha256::new();
    for (path, content) in files {
        hash.update(format!("{path}\0{}\0", content.len()).as_bytes());
        hash.update(content);
    }
    hex::encode(hash.finalize())
}

/// Write verified files beneath an existing destination after path validation.
pub fn write_files(files: &BTreeMap<String, Vec<u8>>, into: &Path) -> std::io::Result<()> {
    for (path, content) in files {
        let relative = validate_archive_path(path)
            .map_err(|message| std::io::Error::new(std::io::ErrorKind::InvalidInput, message))?;
        let file = into.join(relative);
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(file, content)?;
    }
    Ok(())
}

pub fn archive_url(base: &str, selection: &UpstreamSkillSelection) -> String {
    format!(
        "{}/{}/tar.gz/{}",
        base.trim_end_matches('/'),
        selection.repository,
        selection.commit
    )
}

/// Verify required license, aggregate byte bound, and pinned digest.
pub fn verify_files(
    set: &UpstreamSkillSet,
    files: &BTreeMap<String, Vec<u8>>,
) -> Result<(), String> {
    if !files.contains_key(&set.selection.license) {
        return Err(format!("the archive holds no {}", set.selection.license));
    }
    let bytes: u64 = files.values().map(|v| v.len() as u64).sum();
    if bytes > set.bytes {
        return Err(format!(
            "the kept files of the archive exceed {} bytes",
            set.bytes
        ));
    }
    let digest = digest_files(files);
    if digest != set.sha256 {
        return Err("the kept files do not match the pinned digest".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unsafe_paths_rejected() {
        assert!(validate_archive_path("a/../b").is_err());
        assert!(validate_archive_path("a/b").is_ok())
    }
}
