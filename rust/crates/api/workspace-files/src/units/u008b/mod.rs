//! Migration unit `u008b` for `packages/api/workspace-files`.
//!
//! Implements the `workspaceFiles` wire vocabulary, bounded streaming text
//! pages and byte windows, workspace-relative directory/search semantics,
//! and target-scoped change-frame logic behind narrow filesystem facades.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use dsh_prelude::serde::{Deserialize, Serialize};
use futures::Stream;
use tokio_util::sync::CancellationToken;

#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
#[error("{detail}")]
pub struct WorkspaceFileError {
    pub code: &'static str,
    pub detail: String,
    pub path: String,
    pub limit: Option<u64>,
}
impl WorkspaceFileError {
    pub fn new(code: &'static str, detail: impl Into<String>, path: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
            path: path.into(),
            limit: None,
        }
    }
    pub fn too_large(path: impl Into<String>, limit: u64, offset: u64, last: u64) -> Self {
        let path = path.into();
        Self {
            code: "workspace-file/too-large",
            detail: format!("lines {offset}-{last} of \"{path}\" exceed the {limit} byte cap"),
            path,
            limit: Some(limit),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFileStat {
    pub absolute_path: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceFileRange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFileText {
    #[serde(flatten)]
    pub stat: WorkspaceFileStat,
    pub offset: u64,
    pub text: String,
    pub lines: u64,
    pub eof: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceByteRange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceByteReadOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<WorkspaceByteRange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_file: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFileBytes {
    #[serde(flatten)]
    pub stat: WorkspaceFileStat,
    pub offset: u64,
    #[serde(with = "serde_bytes")]
    pub data: Vec<u8>,
    pub eof: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkspaceEntryType {
    File,
    Directory,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceDirectoryEntry {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: WorkspaceEntryType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceDirectoryListing {
    pub path: String,
    pub entries: Vec<WorkspaceDirectoryEntry>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFileSearchRequest {
    pub query: String,
    #[serde(default)]
    pub excluded_paths: Vec<String>,
    #[serde(default)]
    pub include_hidden: bool,
    #[serde(default = "default_true")]
    pub respect_gitignore: bool,
}
fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceFileSearchMatch {
    pub path: String,
    #[serde(rename = "type")]
    pub kind: WorkspaceEntryType,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceFileSearchResult {
    pub matches: Vec<WorkspaceFileSearchMatch>,
    pub truncated: bool,
    pub incomplete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkspaceFileChange {
    Changed {
        absolute_path: String,
        version: String,
    },
    Absent {
        absolute_path: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum WorkspaceFileWatchFrame {
    Ready,
    Change { change: WorkspaceFileChange },
}

pub fn integer_at_least(value: u64, min: u64, name: &str) -> Result<u64, WorkspaceFileError> {
    if value < min {
        Err(WorkspaceFileError::new(
            "gateway/bad-request",
            format!("{name} must be a safe integer of at least {min}"),
            "",
        ))
    } else {
        Ok(value)
    }
}

/// Cut lines `offset..offset+limit-1` from decoded chunks, stopping at the first
/// character past the page. Text bytes are charged only for the requested page.
pub fn cut_page_text(
    input: &str,
    offset: u64,
    limit: u64,
    max_bytes: u64,
    path: &str,
) -> Result<(String, u64, bool), WorkspaceFileError> {
    integer_at_least(offset, 1, "offset")?;
    integer_at_least(limit, 1, "limit")?;
    let last = offset + limit - 1;
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut bytes = 0u64;
    let mut line_number = 1u64;
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if line_number > last {
            return Ok((lines.join("\n"), lines.len() as u64, false));
        }
        if c == '\n' {
            if line_number >= offset {
                if !lines.is_empty() {
                    bytes += 1;
                }
                lines.push(std::mem::take(&mut current));
            }
            line_number += 1;
            continue;
        }
        if line_number >= offset {
            let mut buf = [0; 4];
            bytes += c.encode_utf8(&mut buf).len() as u64;
            if bytes > max_bytes {
                return Err(WorkspaceFileError::too_large(path, max_bytes, offset, last));
            }
            current.push(c);
        }
        if chars.peek().is_none() {
            // EOF below finalizes the current line after the loop.
        }
    }
    if line_number <= last
        && (!current.is_empty() || input.is_empty() || input.ends_with('\n') == false)
    {
        if line_number >= offset {
            if !lines.is_empty() {
                bytes += 1;
            }
            lines.push(current);
        }
    }
    let _ = bytes;
    Ok((lines.join("\n"), lines.len() as u64, true))
}

pub fn page_is_binary(text: &str) -> bool {
    text.contains('\0')
}

/// Read one raw byte window. A request for more than the cap is refused rather
/// than shortened; a complete read uses `max_file_bytes`.
pub fn cut_file_bytes(
    bytes: &[u8],
    range: Option<WorkspaceByteRange>,
    max_bytes: u64,
    max_file_bytes: u64,
    path: &str,
) -> Result<(u64, Vec<u8>, bool), WorkspaceFileError> {
    let (offset, length) = match range {
        Some(range) => (range.offset.unwrap_or(0), range.length.unwrap_or(max_bytes)),
        None => (0, max_file_bytes),
    };
    if length > max_bytes && range.is_some() {
        return Err(WorkspaceFileError::new(
            "workspace-file/too-large",
            format!("byte window of \"{path}\" exceeds the {max_bytes} byte cap"),
            path,
        ));
    }
    if range.is_none() && bytes.len() as u64 > max_file_bytes {
        return Err(WorkspaceFileError::new(
            "workspace-file/too-large",
            format!("file \"{path}\" exceeds the {max_file_bytes} byte cap"),
            path,
        ));
    }
    let start = usize::try_from(offset)
        .unwrap_or(usize::MAX)
        .min(bytes.len());
    let end = start
        .saturating_add(usize::try_from(length).unwrap_or(usize::MAX))
        .min(bytes.len());
    Ok((offset, bytes[start..end].to_vec(), end >= bytes.len()))
}

/// Workspace path of target relative to root using canonical `/` URI-style
/// paths; empty for the root itself.
pub fn workspace_path_of(root_url: &str, target_url: &str) -> String {
    fn strip(value: &str) -> &str {
        value
            .strip_prefix("file://")
            .unwrap_or(value)
            .trim_end_matches('/')
    }
    let root = strip(root_url);
    let target = strip(target_url);
    if target == root {
        return String::new();
    }
    target
        .strip_prefix(&format!("{root}/"))
        .unwrap_or(target)
        .replace('%', "%")
}

/// Resolve a workspace-relative path lexically and reject escape outside root.
pub fn resolve_workspace_child(
    root: &Path,
    workspace_path: &str,
) -> Result<PathBuf, WorkspaceFileError> {
    let mut out = root.to_path_buf();
    for part in workspace_path.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.contains('\\') || part.contains('\0') {
            return Err(WorkspaceFileError::new(
                "workspace-file/outside-workspace",
                "Path is outside the workspace",
                workspace_path,
            ));
        }
        out.push(part);
    }
    Ok(out)
}

pub const VCS_NAMES: &[&str] = &[".git", ".svn", ".hg", ".bzr", ".jj", ".sl"];

/// Pure search projection over a bounded listed-file set. Directories are
/// inferred ancestors; matching uses lowercase names unless the query has `/`.
pub fn search_listed_files(
    files: impl IntoIterator<Item = String>,
    query: &str,
    excluded_paths: &[String],
    max_results: usize,
    max_entries: usize,
) -> WorkspaceFileSearchResult {
    let needle = query.trim().to_lowercase();
    let by_path = query.contains('/');
    let mut entries = BTreeMap::<String, WorkspaceEntryType>::new();
    let mut listed = 0usize;
    let mut incomplete = false;
    'files: for path in files {
        if listed == max_entries {
            incomplete = true;
            break;
        }
        listed += 1;
        let normalized = path.replace('\\', "/").trim_matches('/').to_string();
        if normalized.is_empty() {
            continue;
        }
        let mut parts: Vec<&str> = normalized.split('/').collect();
        if parts.iter().any(|part| VCS_NAMES.contains(part)) {
            continue;
        }
        for excluded in excluded_paths {
            if excluded.contains('/') {
                if normalized == *excluded || normalized.starts_with(&format!("{excluded}/")) {
                    continue 'files;
                }
            } else if parts.iter().any(|part| part == excluded) {
                continue 'files;
            }
        }
        let mut insert_match = |path: String, kind: WorkspaceEntryType| {
            let name = path.rsplit('/').next().unwrap_or(&path);
            if (if by_path {
                path.to_lowercase()
            } else {
                name.to_lowercase()
            })
            .contains(&needle)
            {
                entries.insert(path, kind);
            }
        };
        insert_match(normalized.clone(), WorkspaceEntryType::File);
        while parts.len() > 1 {
            parts.pop();
            insert_match(parts.join("/"), WorkspaceEntryType::Directory);
        }
    }
    let mut matches: Vec<_> = entries
        .into_iter()
        .map(|(path, kind)| WorkspaceFileSearchMatch { path, kind })
        .collect();
    matches.sort_by(|a, b| {
        let depth = a
            .path
            .matches('/')
            .count()
            .cmp(&b.path.matches('/').count());
        depth.then_with(|| a.path.cmp(&b.path))
    });
    let truncated = matches.len() > max_results;
    matches.truncate(max_results);
    WorkspaceFileSearchResult {
        matches,
        truncated,
        incomplete,
    }
}

/// Directory listing projection: backend-stable name order cut to the cap.
pub fn list_directory(
    path: &str,
    mut entries: Vec<WorkspaceDirectoryEntry>,
    max_entries: usize,
) -> WorkspaceDirectoryListing {
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    let truncated = entries.len() > max_entries;
    entries.truncate(max_entries);
    WorkspaceDirectoryListing {
        path: path.into(),
        entries,
        truncated,
    }
}

/// Narrow target-stat facade used by the change feed.
pub trait WorkspaceFileTargetFacade: Send + Sync {
    fn stat_version(&self, path: &str) -> Result<Option<String>, String>;
    fn target_key(&self, path: &str) -> String {
        path.into()
    }
}

/// Convert one queued/live filesystem invalidation to a wire change only when
/// it belongs to the watched target; other observations are dropped.
pub fn observed_change_frame(
    facade: &dyn WorkspaceFileTargetFacade,
    watched_target: &str,
    observed_target: &str,
    absolute_path: &str,
) -> Result<Option<WorkspaceFileWatchFrame>, WorkspaceFileError> {
    if facade.target_key(observed_target) != facade.target_key(watched_target) {
        return Ok(None);
    }
    match facade.stat_version(watched_target) {
        Ok(Some(version)) => Ok(Some(WorkspaceFileWatchFrame::Change {
            change: WorkspaceFileChange::Changed {
                absolute_path: absolute_path.into(),
                version,
            },
        })),
        Ok(None) => Ok(Some(WorkspaceFileWatchFrame::Change {
            change: WorkspaceFileChange::Absent {
                absolute_path: absolute_path.into(),
            },
        })),
        Err(error) => Err(WorkspaceFileError::new(
            "workspace-file/watch-unsupported",
            error,
            watched_target,
        )),
    }
}

/// Stream adapter for a watch generation: `ready` first, then frames supplied
/// by the filesystem invalidation source. Queued frames are dropped on close.
pub fn workspace_watch_stream(
    frames: tokio::sync::mpsc::UnboundedReceiver<WorkspaceFileWatchFrame>,
    signal: CancellationToken,
) -> impl Stream<Item = WorkspaceFileWatchFrame> + Send + 'static {
    let mut frames = frames;
    async_stream::stream! {
        if signal.is_cancelled() { return; }
        yield WorkspaceFileWatchFrame::Ready;
        loop {
            tokio::select! {
                _ = signal.cancelled() => return,
                frame = frames.recv() => {
                    let Some(frame) = frame else { return; };
                    yield frame;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn page_offsets_are_one_based() {
        let (text, lines, eof) = cut_page_text("a\nb\nc", 2, 1, 100, "x").unwrap();
        assert_eq!((text.as_str(), lines, eof), ("b", 1, false));
    }
    #[test]
    fn search_infers_directories_shallow_first() {
        let result = search_listed_files(vec!["src/deep/file.rs".into()], "src", &[], 10, 10);
        assert_eq!(result.matches[0].path, "src");
    }
}
