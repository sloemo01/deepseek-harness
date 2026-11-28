//! Local filesystem `@file` discovery for workspace completion.
//!
//! Ported from `packages/context/file-reference-local/src/index.ts` and
//! `packages/context/file-reference-local/src/search.ts`.
//!
//! The TypeScript package additionally wires a cordis service
//! (`LocalFileReferenceService`) into agent lifecycle, system-prompt
//! sections, and session events. Those integration hooks depend on the
//! cordis runtime, which has no Rust counterpart yet; the portable search,
//! ranking, and configuration behavior lives here.

use std::fs;
use std::path::{Path, PathBuf};

mod search;

pub use search::{
    CandidateKind, FileReferenceCandidate, FileSearchConfig, SearchError, WorkspaceFileSearch,
};

/// Default maximum file and directory candidates rendered for one query.
pub const DEFAULT_FILE_SEARCH_MAX_RESULTS: usize = 20;
/// Default maximum entries retained in one workspace search index.
pub const DEFAULT_FILE_SEARCH_MAX_ENTRIES: usize = 50_000;
/// Directory basenames omitted from traversal unless the deployment overrides
/// them. `lib` is deliberately absent: Ruby gems and many npm packages keep
/// their sources there.
pub const DEFAULT_FILE_SEARCH_EXCLUDED_DIRECTORIES: [&str; 15] = [
    ".git",
    "node_modules",
    "dist",
    "build",
    "out",
    "coverage",
    "target",
    ".next",
    ".nuxt",
    ".turbo",
    ".venv",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".gradle",
];

/// Optional local file-reference discovery configuration (`Config` in
/// `index.ts`); every field falls back to its default when absent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalFileReferenceConfig {
    /// Maximum ranked candidates returned for one query.
    pub max_results: Option<usize>,
    /// Maximum indexed files and directories per agent workspace.
    pub max_entries: Option<usize>,
    /// Directory basenames never traversed or offered.
    pub excluded_directories: Option<Vec<String>>,
}

impl LocalFileReferenceConfig {
    /// Resolve the optional deployment configuration into the limits and
    /// exclusions of one workspace index, validating exactly as the
    /// TypeScript service constructor does.
    pub fn resolve(&self) -> Result<FileSearchConfig, SearchError> {
        let config = FileSearchConfig {
            max_results: self.max_results.unwrap_or(DEFAULT_FILE_SEARCH_MAX_RESULTS),
            max_entries: self.max_entries.unwrap_or(DEFAULT_FILE_SEARCH_MAX_ENTRIES),
            excluded_directories: self.excluded_directories.clone().unwrap_or_else(|| {
                DEFAULT_FILE_SEARCH_EXCLUDED_DIRECTORIES
                    .iter()
                    .map(|name| (*name).to_owned())
                    .collect()
            }),
        };
        validate_config(&config)?;
        Ok(config)
    }
}

/// Validation applied by the `LocalFileReferenceService` constructor.
pub fn validate_config(config: &FileSearchConfig) -> Result<(), SearchError> {
    if config.max_results == 0 {
        return Err(SearchError::invalid_config(
            "file-reference-local: maxResults must be a positive safe integer",
        ));
    }
    if config.max_entries == 0 {
        return Err(SearchError::invalid_config(
            "file-reference-local: maxEntries must be a positive safe integer",
        ));
    }
    if config
        .excluded_directories
        .iter()
        .any(|name| name.is_empty() || name.contains('/') || name.contains('\\'))
    {
        return Err(SearchError::invalid_config(
            "file-reference-local: excludedDirectories entries must be non-empty directory basenames",
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedLocalFile {
    pub path: PathBuf,
    pub content: String,
    pub truncated: bool,
}

/// Resolve one workspace-relative file reference, slice an optional 1-based
/// line range, and bound the returned content to `max_bytes`.
pub fn resolve_local_file_reference(
    root: &Path,
    rel_path: &str,
    start_line: Option<usize>,
    end_line: Option<usize>,
    max_bytes: usize,
) -> Result<ResolvedLocalFile, String> {
    let canon_root = fs::canonicalize(root).map_err(|e| e.to_string())?;
    let target = fs::canonicalize(root.join(rel_path)).map_err(|e| e.to_string())?;
    if !target.starts_with(&canon_root) {
        return Err(format!(
            "file reference `{rel_path}` escapes workspace root"
        ));
    }
    let raw = fs::read_to_string(&target).map_err(|e| e.to_string())?;
    let selected = if let Some(start) = start_line {
        let s = start.saturating_sub(1);
        let e = end_line.unwrap_or(usize::MAX);
        raw.lines()
            .enumerate()
            .filter(|(i, _)| *i >= s && *i < e)
            .map(|(_, l)| l)
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        raw
    };
    let truncated = selected.len() > max_bytes;
    let content = if truncated {
        let mut end = max_bytes;
        while end > 0 && !selected.is_char_boundary(end) {
            end -= 1;
        }
        selected[..end].to_owned()
    } else {
        selected
    };
    Ok(ResolvedLocalFile {
        path: target,
        content,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_sliced_file_and_blocks_escape() {
        let dir = std::env::temp_dir().join(format!(
            "dsh-file-ref-{}",
            dsh_prelude::uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.txt"), "l1\nl2\nl3\nl4").unwrap();
        let res = resolve_local_file_reference(&dir, "a.txt", Some(2), Some(3), 1024).unwrap();
        assert_eq!(res.content, "l2\nl3");
        assert!(!res.truncated);
        assert!(resolve_local_file_reference(&dir, "/etc/hosts", None, None, 1024).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_applies_defaults_and_validates() {
        let config = LocalFileReferenceConfig::default().resolve().unwrap();
        assert_eq!(config.max_results, DEFAULT_FILE_SEARCH_MAX_RESULTS);
        assert_eq!(config.max_entries, DEFAULT_FILE_SEARCH_MAX_ENTRIES);
        assert_eq!(
            config.excluded_directories.len(),
            DEFAULT_FILE_SEARCH_EXCLUDED_DIRECTORIES.len()
        );

        let zero = LocalFileReferenceConfig {
            max_results: Some(0),
            ..Default::default()
        };
        let error = zero.resolve().unwrap_err();
        assert_eq!(
            error.to_string(),
            "file-reference-local: maxResults must be a positive safe integer"
        );

        let slash = LocalFileReferenceConfig {
            excluded_directories: Some(vec!["a/b".to_owned()]),
            ..Default::default()
        };
        assert!(slash.resolve().is_err());
    }
}
