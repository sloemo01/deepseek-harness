//! Host-workspace discovery for `@file` completion. The index contains paths
//! only: selected values remain ordinary prompt text and file contents stay
//! behind the model-facing `read` tool.
//!
//! Ported from `packages/context/file-reference-local/src/search.ts`.

use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

/// One indexed or directory-listed completion candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileReferenceCandidate {
    pub path: String,
    pub kind: CandidateKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandidateKind {
    File,
    Directory,
}

/// Resolved limits and exclusions for one workspace index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSearchConfig {
    /// Maximum ranked candidates returned for one query.
    pub max_results: usize,
    /// Maximum indexed files and directories.
    pub max_entries: usize,
    /// Directory basenames never traversed or offered.
    pub excluded_directories: Vec<String>,
}

/// Failure of a search operation or configuration validation.
#[derive(Debug)]
pub struct SearchError {
    message: String,
}

impl SearchError {
    pub(crate) fn invalid_config(message: &'static str) -> Self {
        Self {
            message: message.to_owned(),
        }
    }

    fn scan(message: String) -> Self {
        Self { message }
    }

    fn aborted() -> Self {
        Self {
            message: "file search aborted".to_owned(),
        }
    }
}

impl fmt::Display for SearchError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for SearchError {}

struct SettledIndex {
    entries: Vec<FileReferenceCandidate>,
    started_at: u64,
}

struct Generation {
    abort: Arc<AtomicBool>,
}

struct SearchState {
    settled: Option<SettledIndex>,
    generation: Option<Generation>,
    /// Monotonic invalidation counter; a settled index below it is stale.
    invalidations: u64,
    disposed: bool,
}

struct Inner {
    root: PathBuf,
    config: FileSearchConfig,
    excluded_directories: HashSet<String>,
    state: Mutex<SearchState>,
}

/// Cancellable, reusable fuzzy index rooted at one agent working directory.
/// Directory-scoped queries list live state; bare fuzzy queries share one
/// bounded traversal. Only the first query of a workspace waits for that
/// traversal — an invalidated index keeps answering while its replacement
/// builds behind the caret.
pub struct WorkspaceFileSearch {
    inner: Arc<Inner>,
}

impl WorkspaceFileSearch {
    pub fn new(root: impl Into<PathBuf>, config: FileSearchConfig) -> Result<Self, SearchError> {
        if config.max_results == 0 {
            return Err(SearchError::invalid_config(
                "file search maxResults must be a positive safe integer",
            ));
        }
        if config.max_entries == 0 {
            return Err(SearchError::invalid_config(
                "file search maxEntries must be a positive safe integer",
            ));
        }
        if config
            .excluded_directories
            .iter()
            .any(|name| name.is_empty() || name.contains('/') || name.contains('\\'))
        {
            return Err(SearchError::invalid_config(
                "file search excludedDirectories entries must be non-empty directory basenames",
            ));
        }
        Ok(Self {
            inner: Arc::new(Inner {
                root: root.into(),
                excluded_directories: config.excluded_directories.iter().cloned().collect(),
                config,
                state: Mutex::new(SearchState {
                    settled: None,
                    generation: None,
                    invalidations: 0,
                    disposed: false,
                }),
            }),
        })
    }

    /// Return ranked path candidates for the current token.
    ///
    /// `raw_query` is the path text following `@` or `@"`; the result is at
    /// most `max_results` deterministic candidates.
    pub fn list(&self, raw_query: &str) -> Result<Vec<FileReferenceCandidate>, SearchError> {
        {
            let state = self.inner.state.lock().unwrap();
            if state.disposed {
                return Ok(Vec::new());
            }
        }
        let query = raw_query.replace('\\', "/");
        let slash = query.rfind('/');
        if query.is_empty() || slash.is_some() {
            let directory = match slash {
                Some(index) => &query[..=index],
                None => "",
            };
            let fragment = match slash {
                Some(index) => &query[index + 1..],
                None => "",
            };
            return self.list_directory(directory, fragment);
        }
        let indexed = self.index_for()?;
        Ok(rank_candidates(
            indexed
                .iter()
                .filter(|candidate| visible_for_global_query(&candidate.path, &query))
                .cloned()
                .collect(),
            &query,
            self.inner.config.max_results,
        ))
    }

    /// Mark the index stale so a later bare query observes a fresh tree.
    ///
    /// The stale entries are kept and keep answering: a rebuild costs one
    /// traversal of the whole workspace, and putting that in front of the
    /// caret is what a caller invalidating on every tool result would
    /// otherwise pay.
    pub fn invalidate(&self) {
        let mut state = self.inner.state.lock().unwrap();
        state.invalidations += 1;
    }

    /// Abort traversal and make later queries return no candidates.
    pub fn dispose(&self) {
        let mut state = self.inner.state.lock().unwrap();
        if state.disposed {
            return;
        }
        state.disposed = true;
        if let Some(generation) = state.generation.take() {
            generation.abort.store(true, Ordering::SeqCst);
        }
        state.settled = None;
    }

    /// The entries a bare fuzzy query ranks. Only the first query of a
    /// workspace waits for a traversal; afterwards a stale index answers
    /// immediately and its replacement builds in the background.
    fn index_for(&self) -> Result<Vec<FileReferenceCandidate>, SearchError> {
        enum Plan {
            Scan(Arc<AtomicBool>),
            Stale(Vec<FileReferenceCandidate>),
        }
        let plan = {
            let mut state = self.inner.state.lock().unwrap();
            match &state.settled {
                None => {
                    if let Some(generation) = &state.generation {
                        Plan::Scan(generation.abort.clone())
                    } else {
                        let abort = Arc::new(AtomicBool::new(false));
                        state.generation = Some(Generation {
                            abort: abort.clone(),
                        });
                        Plan::Scan(abort)
                    }
                }
                Some(settled) => {
                    let stale = settled.started_at < state.invalidations;
                    let entries = settled.entries.clone();
                    if stale && state.generation.is_none() {
                        self.spawn_background_refresh(&mut state);
                    }
                    Plan::Stale(entries)
                }
            }
        };
        match plan {
            Plan::Stale(entries) => Ok(entries),
            Plan::Scan(abort) => {
                let started_at = self.inner.state.lock().unwrap().invalidations;
                let result = scan_workspace(
                    &self.inner.root,
                    &self.inner.config,
                    &self.inner.excluded_directories,
                    &abort,
                );
                let mut state = self.inner.state.lock().unwrap();
                state.generation = None;
                match result {
                    Ok(entries) => {
                        if !state.disposed {
                            state.settled = Some(SettledIndex {
                                entries: entries.clone(),
                                started_at,
                            });
                        }
                        Ok(entries)
                    }
                    Err(error) => Err(error),
                }
            }
        }
    }

    fn spawn_background_refresh(&self, state: &mut SearchState) {
        let abort = Arc::new(AtomicBool::new(false));
        state.generation = Some(Generation {
            abort: abort.clone(),
        });
        let started_at = state.invalidations;
        let inner = self.inner.clone();
        thread::spawn(move || {
            // A background refresh failure is not any caller's error: the
            // stale entries still answer and `settled.started_at` stays
            // behind, so the next bare query starts a fresh attempt.
            let result = scan_workspace(
                &inner.root,
                &inner.config,
                &inner.excluded_directories,
                &abort,
            );
            let mut state = inner.state.lock().unwrap();
            state.generation = None;
            if let Ok(entries) = result {
                if !state.disposed {
                    state.settled = Some(SettledIndex {
                        entries,
                        started_at,
                    });
                }
            }
        });
    }

    fn list_directory(
        &self,
        display_directory: &str,
        fragment: &str,
    ) -> Result<Vec<FileReferenceCandidate>, SearchError> {
        if display_directory
            .split('/')
            .any(|segment| self.inner.excluded_directories.contains(segment))
        {
            return Ok(Vec::new());
        }
        let Some(absolute) = resolve_display_directory(&self.inner.root, display_directory) else {
            return Ok(Vec::new());
        };
        let entries = read_directory(&absolute)?;
        let mut candidates: Vec<FileReferenceCandidate> = Vec::new();
        for entry in entries {
            if entry.name.starts_with('.') && !fragment.starts_with('.') {
                continue;
            }
            if entry.is_directory {
                if self.inner.excluded_directories.contains(&entry.name) {
                    continue;
                }
                candidates.push(FileReferenceCandidate {
                    path: format!("{display_directory}{}", entry.name),
                    kind: CandidateKind::Directory,
                });
            } else if entry.is_file {
                candidates.push(FileReferenceCandidate {
                    path: format!("{display_directory}{}", entry.name),
                    kind: CandidateKind::File,
                });
            }
        }
        Ok(rank_candidates(
            candidates,
            fragment,
            self.inner.config.max_results,
        ))
    }
}

impl Drop for WorkspaceFileSearch {
    fn drop(&mut self) {
        if let Ok(mut state) = self.inner.state.lock() {
            if let Some(generation) = state.generation.take() {
                generation.abort.store(true, Ordering::SeqCst);
            }
        }
    }
}

struct DirEntry {
    name: String,
    is_directory: bool,
    is_file: bool,
}

/// Read one directory's entries sorted by name. Unreadable subtrees
/// contribute no candidates; other readable branches remain useful and
/// autocomplete is advisory.
fn read_directory(absolute: &Path) -> Result<Vec<DirEntry>, SearchError> {
    let read = match fs::read_dir(absolute) {
        Ok(read) => read,
        Err(_) => return Ok(Vec::new()),
    };
    let mut entries = Vec::new();
    for entry in read {
        let entry = entry.map_err(|error| SearchError::scan(error.to_string()))?;
        let file_type = entry
            .file_type()
            .map_err(|error| SearchError::scan(error.to_string()))?;
        entries.push(DirEntry {
            name: entry.file_name().to_string_lossy().into_owned(),
            is_directory: file_type.is_dir(),
            is_file: file_type.is_file(),
        });
    }
    entries.sort_by(|left, right| compare_text_ord(&left.name, &right.name));
    Ok(entries)
}

/// The root is not a subtree: an unreadable branch costs its own candidates,
/// but an unreadable root means the traversal learned nothing, so the error
/// propagates instead of publishing an empty index.
fn read_workspace_root(absolute: &Path) -> Result<Vec<DirEntry>, SearchError> {
    let read = fs::read_dir(absolute).map_err(|error| SearchError::scan(error.to_string()))?;
    let mut entries = Vec::new();
    for entry in read {
        let entry = entry.map_err(|error| SearchError::scan(error.to_string()))?;
        let file_type = entry
            .file_type()
            .map_err(|error| SearchError::scan(error.to_string()))?;
        entries.push(DirEntry {
            name: entry.file_name().to_string_lossy().into_owned(),
            is_directory: file_type.is_dir(),
            is_file: file_type.is_file(),
        });
    }
    entries.sort_by(|left, right| compare_text_ord(&left.name, &right.name));
    Ok(entries)
}

fn check_abort(abort: &AtomicBool) -> Result<(), SearchError> {
    if abort.load(Ordering::SeqCst) {
        Err(SearchError::aborted())
    } else {
        Ok(())
    }
}

fn scan_workspace(
    root: &Path,
    config: &FileSearchConfig,
    excluded_directories: &HashSet<String>,
    abort: &AtomicBool,
) -> Result<Vec<FileReferenceCandidate>, SearchError> {
    let mut indexed: Vec<FileReferenceCandidate> = Vec::new();
    let mut directories: Vec<(PathBuf, String)> = vec![(root.to_path_buf(), String::new())];
    let mut cursor = 0;
    while cursor < directories.len() && indexed.len() < config.max_entries {
        check_abort(abort)?;
        let (absolute, relative) = directories[cursor].clone();
        let entries = if cursor == 0 {
            read_workspace_root(&absolute)?
        } else {
            read_directory(&absolute)?
        };
        for entry in entries {
            check_abort(abort)?;
            let path = if relative.is_empty() {
                entry.name.clone()
            } else {
                format!("{relative}/{}", entry.name)
            };
            if entry.is_directory {
                if excluded_directories.contains(&entry.name) {
                    continue;
                }
                indexed.push(FileReferenceCandidate {
                    path: path.clone(),
                    kind: CandidateKind::Directory,
                });
                directories.push((absolute.join(&entry.name), path));
            } else if entry.is_file {
                indexed.push(FileReferenceCandidate {
                    path,
                    kind: CandidateKind::File,
                });
            }
            if indexed.len() >= config.max_entries {
                break;
            }
        }
        cursor += 1;
    }
    Ok(indexed)
}

/// Resolve a display-relative directory against the workspace root, refusing
/// escapes, symlinked segments, and non-directories exactly like the
/// TypeScript `resolveDisplayDirectory`.
fn resolve_display_directory(root: &Path, display_directory: &str) -> Option<PathBuf> {
    let resolved_root = normalize_path(root);
    let absolute = if display_directory.is_empty() {
        resolved_root.clone()
    } else {
        normalize_path(&resolved_root.join(display_directory))
    };
    let from_root = absolute.strip_prefix(&resolved_root).ok()?;
    let mut current = resolved_root;
    for component in from_root.components() {
        let Component::Normal(segment) = component else {
            return None;
        };
        current = current.join(segment);
        let status = fs::symlink_metadata(&current).ok()?;
        let file_type = status.file_type();
        if file_type.is_symlink() || !file_type.is_dir() {
            return None;
        }
    }
    Some(absolute)
}

/// Lexically normalize a path the way Node's `path.resolve` does: `.` and
/// `..` segments are folded without touching the filesystem.
fn normalize_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.pop() {
                    normalized.push("..");
                }
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

fn visible_for_global_query(path: &str, query: &str) -> bool {
    if query.starts_with('.') || query.contains("/.") {
        return true;
    }
    !path.split('/').any(|segment| segment.starts_with('.'))
}

fn rank_candidates(
    candidates: Vec<FileReferenceCandidate>,
    query: &str,
    limit: usize,
) -> Vec<FileReferenceCandidate> {
    let mut ranked: Vec<(FileReferenceCandidate, i64)> = Vec::new();
    for candidate in candidates {
        if let Some(score) = score_candidate(&candidate, query) {
            ranked.push((candidate, score));
        }
    }
    let empty_query = query.is_empty();
    ranked.sort_by(|left, right| {
        right
            .1
            .cmp(&left.1)
            .then(kind_rank(&left.0.kind).cmp(&kind_rank(&right.0.kind)))
            .then(if empty_query {
                std::cmp::Ordering::Equal
            } else {
                left.0.path.len().cmp(&right.0.path.len())
            })
            .then(compare_text_ord(&left.0.path, &right.0.path))
    });
    ranked
        .into_iter()
        .take(limit)
        .map(|(candidate, _)| candidate)
        .collect()
}

fn score_candidate(candidate: &FileReferenceCandidate, query: &str) -> Option<i64> {
    if query.is_empty() {
        return Some(0);
    }
    let path = candidate.path.to_lowercase();
    let name = match path.rfind('/') {
        Some(index) => &path[index + 1..],
        None => path.as_str(),
    };
    let needle = query.to_lowercase();
    let directory_bonus: i64 = if candidate.kind == CandidateKind::Directory {
        25
    } else {
        0
    };
    if name == needle {
        return Some(1_000 + directory_bonus);
    }
    if name.starts_with(&needle) {
        return Some(900 + directory_bonus);
    }
    if name.contains(&needle) {
        return Some(700 + directory_bonus);
    }
    if path.contains(&needle) {
        return Some(500 + directory_bonus);
    }
    subsequence_score(&path, &needle).map(|subsequence| 300 + subsequence + directory_bonus)
}

fn subsequence_score(target: &str, query: &str) -> Option<i64> {
    let target: Vec<char> = target.chars().collect();
    let mut target_index = 0usize;
    let mut gap: i64 = 0;
    for character in query.chars() {
        let found = target[target_index.min(target.len())..]
            .iter()
            .position(|candidate| *candidate == character)
            .map(|position| position + target_index.min(target.len()));
        let found = found?;
        gap += (found - target_index) as i64;
        target_index = found + 1;
    }
    Some((100 - gap).max(0))
}

fn kind_rank(kind: &CandidateKind) -> i64 {
    match kind {
        CandidateKind::Directory => 0,
        CandidateKind::File => 1,
    }
}

fn compare_text_ord(left: &str, right: &str) -> std::cmp::Ordering {
    left.cmp(right)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn config() -> FileSearchConfig {
        FileSearchConfig {
            max_results: 20,
            max_entries: 50_000,
            excluded_directories: vec![
                ".git".to_owned(),
                "node_modules".to_owned(),
                "dist".to_owned(),
            ],
        }
    }

    fn workspace(files: &[&str]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "dsh-file-search-{}",
            dsh_prelude::uuid::Uuid::new_v4().simple()
        ));
        for file in files {
            let path = dir.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "x").unwrap();
        }
        dir
    }

    fn paths(candidates: &[FileReferenceCandidate]) -> Vec<String> {
        candidates.iter().map(|c| c.path.clone()).collect()
    }

    #[test]
    fn constructor_rejects_invalid_config() {
        let zero_results = FileSearchConfig {
            max_results: 0,
            ..config()
        };
        assert_eq!(
            match WorkspaceFileSearch::new("/tmp", zero_results) {
                Ok(_) => panic!("zero max_results must be rejected"),
                Err(error) => error.to_string(),
            },
            "file search maxResults must be a positive safe integer"
        );
        let slashed = FileSearchConfig {
            excluded_directories: vec!["a\\b".to_owned()],
            ..config()
        };
        assert!(WorkspaceFileSearch::new("/tmp", slashed).is_err());
    }

    #[test]
    fn empty_query_lists_root_directory_live() {
        let dir = workspace(&["alpha.txt", "beta/gamma.txt"]);
        let search = WorkspaceFileSearch::new(&dir, config()).unwrap();
        let candidates = search.list("").unwrap();
        let paths = paths(&candidates);
        // Directories rank before files at equal score; root-only listing.
        assert_eq!(paths, vec!["beta".to_owned(), "alpha.txt".to_owned()]);
        assert_eq!(candidates[0].kind, CandidateKind::Directory);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn slash_query_lists_subdirectory_and_matches_fragment() {
        let dir = workspace(&["beta/gamma.txt", "beta/gasket.txt", "beta/other.rs"]);
        let search = WorkspaceFileSearch::new(&dir, config()).unwrap();
        let candidates = search.list("beta/ga").unwrap();
        assert_eq!(
            paths(&candidates),
            vec!["beta/gamma.txt".to_owned(), "beta/gasket.txt".to_owned()]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn backslash_query_is_treated_as_slash() {
        let dir = workspace(&["beta/gamma.txt"]);
        let search = WorkspaceFileSearch::new(&dir, config()).unwrap();
        let candidates = search.list("beta\\gamma").unwrap();
        assert_eq!(paths(&candidates), vec!["beta/gamma.txt".to_owned()]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bare_query_fuzzy_matches_across_tree() {
        let dir = workspace(&["src/main.rs", "src/domain/mod.rs", "README.md"]);
        let search = WorkspaceFileSearch::new(&dir, config()).unwrap();
        let candidates = search.list("main").unwrap();
        assert_eq!(paths(&candidates)[0], "src/main.rs".to_owned());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn global_query_hides_dotfiles_unless_query_asks() {
        let dir = workspace(&[".hidden/secret.txt", "visible.txt"]);
        let search = WorkspaceFileSearch::new(&dir, config()).unwrap();
        let candidates = search.list("secret").unwrap();
        assert!(paths(&candidates).is_empty());
        let candidates = search.list(".hidden").unwrap();
        assert!(!paths(&candidates).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn excluded_directories_are_neither_indexed_nor_listed() {
        let dir = workspace(&["node_modules/pkg/index.js", "src/app.ts"]);
        let search = WorkspaceFileSearch::new(&dir, config()).unwrap();
        let candidates = search.list("index").unwrap();
        assert!(paths(&candidates).is_empty());
        // Even a direct directory-scoped query into an excluded subtree is empty.
        assert!(search.list("node_modules/").unwrap().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn directory_listing_hides_dotfiles_unless_fragment_asks() {
        let dir = workspace(&["sub/.env", "sub/visible.txt"]);
        let search = WorkspaceFileSearch::new(&dir, config()).unwrap();
        assert_eq!(
            paths(&search.list("sub/").unwrap()),
            vec!["sub/visible.txt".to_owned()]
        );
        // A dotted fragment unhides dotfiles, but the fragment still fuzzy
        // ranks every visible entry: `visible.txt` contains `.` too, and the
        // exact-prefix `.env` outranks it.
        let dotted = search.list("sub/.").unwrap();
        assert_eq!(
            paths(&dotted),
            vec!["sub/.env".to_owned(), "sub/visible.txt".to_owned()]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn escape_outside_root_is_refused() {
        let dir = workspace(&["a/b.txt"]);
        let search = WorkspaceFileSearch::new(&dir, config()).unwrap();
        assert!(search.list("../").unwrap().is_empty());
        assert!(search.list("a/../../").unwrap().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn exact_match_beats_prefix_beats_substring() {
        let dir = workspace(&["abc.txt", "abcdef.txt", "xxabcxx.txt"]);
        let search = WorkspaceFileSearch::new(&dir, config()).unwrap();
        let candidates = search.list("abc").unwrap();
        assert_eq!(
            paths(&candidates),
            vec![
                "abc.txt".to_owned(),
                "abcdef.txt".to_owned(),
                "xxabcxx.txt".to_owned()
            ]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn subsequence_matching_scores_by_gap() {
        let dir = workspace(&["axbxc.txt", "abc.txt"]);
        let search = WorkspaceFileSearch::new(&dir, config()).unwrap();
        let candidates = search.list("abc").unwrap();
        assert_eq!(paths(&candidates)[0], "abc.txt".to_owned());
        assert!(paths(&candidates).contains(&"axbxc.txt".to_owned()));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn max_results_bounds_output() {
        let dir = workspace(&["m1.txt", "m2.txt", "m3.txt"]);
        let mut limited = config();
        limited.max_results = 2;
        let search = WorkspaceFileSearch::new(&dir, limited).unwrap();
        assert_eq!(search.list("m").unwrap().len(), 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalidate_keeps_stale_answers_and_refreshes_in_background() {
        let dir = workspace(&["first-file.txt"]);
        let search = WorkspaceFileSearch::new(&dir, config()).unwrap();
        let before = search.list("first-file").unwrap();
        assert_eq!(paths(&before), vec!["first-file.txt".to_owned()]);
        fs::write(dir.join("second-file.txt"), "x").unwrap();
        search.invalidate();
        // The stale index still answers immediately.
        let stale = search.list("second-file").unwrap();
        assert!(paths(&stale).is_empty());
        // The background replacement eventually observes the new tree.
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            search.invalidate();
            let candidates = search.list("second-file").unwrap();
            if !candidates.is_empty() {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "background refresh never settled"
            );
            thread::sleep(Duration::from_millis(10));
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn dispose_returns_no_candidates() {
        let dir = workspace(&["a.txt"]);
        let search = WorkspaceFileSearch::new(&dir, config()).unwrap();
        assert!(!search.list("a").unwrap().is_empty());
        search.dispose();
        assert!(search.list("a").unwrap().is_empty());
        assert!(search.list("").unwrap().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn max_entries_bounds_index() {
        let dir = workspace(&["e1.txt", "e2.txt", "e3.txt"]);
        let mut capped = config();
        capped.max_entries = 2;
        let search = WorkspaceFileSearch::new(&dir, capped).unwrap();
        let candidates = search.list("e").unwrap();
        assert!(candidates.len() <= 2);
        let _ = fs::remove_dir_all(&dir);
    }
}
