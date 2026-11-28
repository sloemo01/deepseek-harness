//! Local-filesystem implementation of `ctx.fileReferences`.
//!
//! Rust port of `packages/context/file-reference-local/src/index.ts` and
//! `search.ts`. Host-workspace discovery for `@file` completion: the index
//! contains paths only — selected values remain ordinary prompt text and
//! file contents stay behind the model-facing `read` tool.
//!
//! Cross-lane facades: [`WorkingDirectory`] narrows the working-directory
//! service; the integration layer adapts [`LocalFileReferenceService`] onto
//! `dsh-context-file-reference`'s provider contract and wires the
//! `context:file-reference` prompt section per agent.

use dsh_prelude::{async_trait, tokio};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub mod search {
    pub use super::*;
}

/// Default maximum file and directory candidates rendered for one query.
pub const DEFAULT_FILE_SEARCH_MAX_RESULTS: u64 = 20;
/// Default maximum entries retained in one workspace search index.
pub const DEFAULT_FILE_SEARCH_MAX_ENTRIES: u64 = 50_000;
/// Directory basenames omitted from traversal unless the deployment overrides
/// them.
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

/// One indexed candidate: a workspace-relative forward-slashed path and kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalFileCandidate {
    pub path: String,
    pub kind: LocalFileKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalFileKind {
    File,
    Directory,
}

impl LocalFileKind {
    fn rank(self) -> u8 {
        match self {
            Self::Directory => 0,
            Self::File => 1,
        }
    }
    fn bonus(self) -> i64 {
        match self {
            Self::Directory => 25,
            Self::File => 0,
        }
    }
}

/// Resolved limits and exclusions for one workspace index.
#[derive(Debug, Clone)]
pub struct FileSearchConfig {
    pub max_results: u64,
    pub max_entries: u64,
    pub excluded_directories: Vec<String>,
}

impl Default for FileSearchConfig {
    fn default() -> Self {
        Self {
            max_results: DEFAULT_FILE_SEARCH_MAX_RESULTS,
            max_entries: DEFAULT_FILE_SEARCH_MAX_ENTRIES,
            excluded_directories: DEFAULT_FILE_SEARCH_EXCLUDED_DIRECTORIES
                .iter()
                .map(|name| (*name).to_string())
                .collect(),
        }
    }
}

impl FileSearchConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.max_results == 0 {
            return Err(
                "file-reference-local: maxResults must be a positive safe integer".to_string(),
            );
        }
        if self.max_entries == 0 {
            return Err(
                "file-reference-local: maxEntries must be a positive safe integer".to_string(),
            );
        }
        if self
            .excluded_directories
            .iter()
            .any(|name| name.is_empty() || name.contains('/') || name.contains('\\'))
        {
            return Err(
                "file-reference-local: excludedDirectories entries must be non-empty directory basenames"
                    .to_string(),
            );
        }
        Ok(())
    }
}

/// Cancellable, reusable fuzzy index rooted at one agent working directory.
/// Directory-scoped queries list live state; bare fuzzy queries share one
/// bounded traversal. Only the first query of a workspace waits for that
/// traversal — an invalidated index keeps answering while its replacement
/// builds behind the caret.
#[derive(Clone)]
pub struct WorkspaceFileSearch {
    root: Arc<PathBuf>,
    config: Arc<FileSearchConfig>,
    excluded: Arc<HashSet<String>>,
    settled: Arc<Mutex<Option<SettledIndex>>>,
    generation: Arc<Mutex<Option<Arc<tokio::sync::Mutex<Option<Arc<Vec<LocalFileCandidate>>>>>>>>,
    invalidations: Arc<AtomicU64>,
    disposed: Arc<AtomicBool>,
}

struct SettledIndex {
    entries: Arc<Vec<LocalFileCandidate>>,
    started_at: u64,
}

impl WorkspaceFileSearch {
    pub fn new(root: &Path, config: FileSearchConfig) -> Result<Self, String> {
        config.validate()?;
        Ok(Self {
            root: Arc::new(root.to_path_buf()),
            excluded: Arc::new(config.excluded_directories.iter().cloned().collect()),
            config: Arc::new(config),
            settled: Arc::new(Mutex::new(None)),
            generation: Arc::new(Mutex::new(None)),
            invalidations: Arc::new(AtomicU64::new(0)),
            disposed: Arc::new(AtomicBool::new(false)),
        })
    }

    /// Mark the index stale so a later bare query observes a fresh tree. The
    /// stale entries are kept and keep answering.
    pub fn invalidate(&self) {
        self.invalidations.fetch_add(1, Ordering::SeqCst);
    }

    /// Abort traversal and make later queries return no candidates.
    pub fn dispose(&self) {
        self.disposed.store(true, Ordering::SeqCst);
        *self.generation.lock().expect("poisoned") = None;
        *self.settled.lock().expect("poisoned") = None;
    }

    /// Ranked path candidates for the current token; `raw_query` is the path
    /// text following `@` or `@"`.
    pub async fn list(&self, raw_query: &str) -> Vec<LocalFileCandidate> {
        if self.disposed.load(Ordering::SeqCst) {
            return Vec::new();
        }
        let query = raw_query.replace('\\', "/");
        let slash = query.rfind('/');
        if query.is_empty() || slash.is_some() {
            let directory = slash.map_or("", |index| &query[..=index]);
            let fragment = slash.map_or("", |index| &query[index + 1..]);
            return self.list_directory(directory, fragment).await;
        }
        let indexed = self.index_for().await;
        rank_candidates(
            indexed
                .iter()
                .filter(|candidate| visible_for_global_query(&candidate.path, &query))
                .cloned()
                .collect(),
            &query,
            self.config.max_results,
        )
    }

    /// Entries a bare fuzzy query ranks. A stale index answers immediately
    /// while its replacement builds in the background.
    async fn index_for(&self) -> Arc<Vec<LocalFileCandidate>> {
        let settled_entries = {
            let settled = self.settled.lock().expect("poisoned");
            settled
                .as_ref()
                .map(|settled| (settled.entries.clone(), settled.started_at))
        };
        match settled_entries {
            None => self.ensure_index().await,
            Some((entries, started_at)) => {
                if started_at < self.invalidations.load(Ordering::SeqCst) {
                    let clone = self.clone();
                    tokio::spawn(async move {
                        let _ = clone.ensure_index().await;
                    });
                }
                entries
            }
        }
    }

    async fn ensure_index(&self) -> Arc<Vec<LocalFileCandidate>> {
        let cell = {
            let mut generation = self.generation.lock().expect("poisoned");
            match generation.clone() {
                Some(cell) => cell,
                None => {
                    let cell: Arc<tokio::sync::Mutex<Option<Arc<Vec<LocalFileCandidate>>>>> =
                        Arc::new(tokio::sync::Mutex::new(None));
                    *generation = Some(cell.clone());
                    let search = self.clone();
                    let scan_cell = cell.clone();
                    let started_at = self.invalidations.load(Ordering::SeqCst);
                    tokio::spawn(async move {
                        let entries = Arc::new(search.scan_workspace().await);
                        *scan_cell.lock().await = Some(entries.clone());
                        if !search.disposed.load(Ordering::SeqCst) {
                            *search.generation.lock().expect("poisoned") = None;
                            *search.settled.lock().expect("poisoned") = Some(SettledIndex {
                                entries: entries.clone(),
                                started_at,
                            });
                        }
                    });
                    cell
                }
            }
        };
        // Wait for the scan to publish.
        loop {
            if let Some(entries) = cell.lock().await.clone() {
                return entries;
            }
            if self.disposed.load(Ordering::SeqCst) {
                return Arc::new(Vec::new());
            }
            tokio::task::yield_now().await;
        }
    }

    /// Breadth-first bounded traversal of the workspace.
    async fn scan_workspace(&self) -> Vec<LocalFileCandidate> {
        let mut indexed: Vec<LocalFileCandidate> = Vec::new();
        let mut queue: Vec<(PathBuf, String)> = vec![((*self.root).clone(), String::new())];
        let mut cursor = 0;
        while cursor < queue.len() && (indexed.len() as u64) < self.config.max_entries {
            if self.disposed.load(Ordering::SeqCst) {
                return indexed;
            }
            let (absolute, relative) = queue[cursor].clone();
            cursor += 1;
            let mut entries = read_directory_sorted(&absolute).await;
            entries.sort_by(|left, right| left.0.cmp(&right.0));
            for (name, is_dir, is_file) in entries {
                if self.disposed.load(Ordering::SeqCst) {
                    return indexed;
                }
                let path = if relative.is_empty() {
                    name.clone()
                } else {
                    format!("{relative}/{name}")
                };
                if is_dir {
                    if self.excluded.contains(&name) {
                        continue;
                    }
                    indexed.push(LocalFileCandidate {
                        path: path.clone(),
                        kind: LocalFileKind::Directory,
                    });
                    queue.push((absolute.join(&name), path));
                } else if is_file {
                    indexed.push(LocalFileCandidate {
                        path,
                        kind: LocalFileKind::File,
                    });
                }
                if indexed.len() as u64 >= self.config.max_entries {
                    break;
                }
            }
        }
        indexed
    }

    async fn list_directory(
        &self,
        display_directory: &str,
        fragment: &str,
    ) -> Vec<LocalFileCandidate> {
        if display_directory
            .split('/')
            .any(|segment| self.excluded.contains(segment))
        {
            return Vec::new();
        }
        let Some(absolute) = resolve_display_directory(&self.root, display_directory).await else {
            return Vec::new();
        };
        let entries = read_directory_sorted(&absolute).await;
        let mut candidates = Vec::new();
        for (name, is_dir, is_file) in entries {
            if name.starts_with('.') && !fragment.starts_with('.') {
                continue;
            }
            if is_dir {
                if self.excluded.contains(&name) {
                    continue;
                }
                candidates.push(LocalFileCandidate {
                    path: format!("{display_directory}{name}"),
                    kind: LocalFileKind::Directory,
                });
            } else if is_file {
                candidates.push(LocalFileCandidate {
                    path: format!("{display_directory}{name}"),
                    kind: LocalFileKind::File,
                });
            }
        }
        rank_candidates(candidates, fragment, self.config.max_results)
    }
}

/// Read one directory's entries as (name, is_dir, is_file); unreadable
/// directories contribute nothing.
async fn read_directory_sorted(absolute: &Path) -> Vec<(String, bool, bool)> {
    let mut out = Vec::new();
    let Ok(mut read) = tokio::fs::read_dir(absolute).await else {
        return out;
    };
    while let Ok(Some(entry)) = read.next_entry().await {
        let Ok(kind) = entry.file_type().await else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().to_string();
        out.push((name, kind.is_dir(), kind.is_file()));
    }
    out
}

/// Resolve a display directory against the root, rejecting escapes and
/// symlinked segments.
async fn resolve_display_directory(root: &Path, display_directory: &str) -> Option<PathBuf> {
    let resolved_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let absolute = if display_directory.is_empty() {
        resolved_root.clone()
    } else {
        resolved_root.join(display_directory)
    };
    let from_root = absolute.strip_prefix(&resolved_root).ok()?.to_path_buf();
    let mut current = resolved_root.clone();
    for segment in from_root.components() {
        current = current.join(segment.as_os_str());
        let status = tokio::fs::symlink_metadata(&current).await.ok()?;
        if status.file_type().is_symlink() || !status.is_dir() {
            return None;
        }
    }
    Some(absolute)
}

/// Hidden segments are invisible to global queries that never mention them.
pub fn visible_for_global_query(path: &str, query: &str) -> bool {
    if query.starts_with('.') || query.contains("/.") {
        return true;
    }
    !path.split('/').any(|segment| segment.starts_with('.'))
}

/// Deterministic candidate ranking.
pub fn rank_candidates(
    candidates: Vec<LocalFileCandidate>,
    query: &str,
    limit: u64,
) -> Vec<LocalFileCandidate> {
    let mut ranked: Vec<(LocalFileCandidate, i64)> = candidates
        .into_iter()
        .filter_map(|candidate| score_candidate(&candidate, query).map(|score| (candidate, score)))
        .collect();
    ranked.sort_by(|(lc, ls), (rc, rs)| {
        rs.cmp(ls)
            .then_with(|| lc.kind.rank().cmp(&rc.kind.rank()))
            .then_with(|| {
                if query.is_empty() {
                    std::cmp::Ordering::Equal
                } else {
                    lc.path.len().cmp(&rc.path.len())
                }
            })
            .then_with(|| lc.path.cmp(&rc.path))
    });
    ranked.truncate(limit as usize);
    ranked.into_iter().map(|(candidate, _)| candidate).collect()
}

fn score_candidate(candidate: &LocalFileCandidate, query: &str) -> Option<i64> {
    if query.is_empty() {
        return Some(0);
    }
    let path = candidate.path.to_lowercase();
    let slash = path.rfind('/');
    let name = slash.map_or(path.as_str(), |index| &path[index + 1..]);
    let needle = query.to_lowercase();
    let bonus = candidate.kind.bonus();
    if name == needle {
        return Some(1000 + bonus);
    }
    if name.starts_with(&needle) {
        return Some(900 + bonus);
    }
    if name.contains(&needle) {
        return Some(700 + bonus);
    }
    if path.contains(&needle) {
        return Some(500 + bonus);
    }
    subsequence_score(&path, &needle).map(|subsequence| 300 + subsequence + bonus)
}

fn subsequence_score(target: &str, query: &str) -> Option<i64> {
    let bytes = target.as_bytes();
    let mut target_index = 0usize;
    let mut gap = 0i64;
    for character in query.bytes() {
        let found = bytes[target_index..]
            .iter()
            .position(|byte| *byte == character)
            .map(|position| position + target_index);
        let found = found?;
        gap += (found - target_index) as i64;
        target_index = found + 1;
    }
    Some((100 - gap).max(0))
}

/// Narrow working-directory facade.
#[async_trait]
pub trait WorkingDirectory: Send + Sync {
    async fn ensure(&self) -> Result<PathBuf, String>;
}

/// Local-filesystem owner of the file-reference discovery service. Per-agent
/// caches keyed on cwd; `tool/result` events invalidate the index.
pub struct LocalFileReferenceService<W: WorkingDirectory> {
    config: FileSearchConfig,
    working_directory: Arc<W>,
    searches: Mutex<std::collections::HashMap<String, (PathBuf, Arc<WorkspaceFileSearch>)>>,
}

impl<W: WorkingDirectory> LocalFileReferenceService<W> {
    pub fn new(config: FileSearchConfig, working_directory: Arc<W>) -> Result<Arc<Self>, String> {
        config.validate()?;
        Ok(Arc::new(Self {
            config,
            working_directory,
            searches: Mutex::new(std::collections::HashMap::new()),
        }))
    }

    /// List candidates for one agent (keyed by `agent_key`), reusing the
    /// per-cwd search index.
    pub async fn list(
        &self,
        agent_key: &str,
        query: &str,
    ) -> Result<Vec<LocalFileCandidate>, String> {
        let cwd = self.working_directory.ensure().await?;
        let search = {
            let mut searches = self.searches.lock().expect("poisoned");
            match searches.get(agent_key) {
                Some((cached_cwd, search)) if *cached_cwd == cwd => search.clone(),
                other => {
                    if let Some((_, old)) = other {
                        old.dispose();
                    }
                    let search = Arc::new(WorkspaceFileSearch::new(&cwd, self.config.clone())?);
                    searches.insert(agent_key.to_string(), (cwd, search.clone()));
                    search
                }
            }
        };
        Ok(search.list(query).await)
    }

    /// Invalidate one agent's index, e.g. after a `tool/result` event.
    pub fn invalidate(&self, agent_key: &str) {
        if let Some((_, search)) = self.searches.lock().expect("poisoned").get(agent_key) {
            search.invalidate();
        }
    }

    /// Drop one agent's index on disposal.
    pub fn remove_agent(&self, agent_key: &str) {
        if let Some((_, search)) = self.searches.lock().expect("poisoned").remove(agent_key) {
            search.dispose();
        }
    }

    /// Dispose every cached search.
    pub fn dispose_all(&self) {
        for (_, (_, search)) in self.searches.lock().expect("poisoned").drain() {
            search.dispose();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_exact_prefix_and_subsequence() {
        let candidates = vec![
            LocalFileCandidate {
                path: "src/index.ts".to_string(),
                kind: LocalFileKind::File,
            },
            LocalFileCandidate {
                path: "src".to_string(),
                kind: LocalFileKind::Directory,
            },
            LocalFileCandidate {
                path: "docs/readme.md".to_string(),
                kind: LocalFileKind::File,
            },
        ];
        let ranked = rank_candidates(candidates.clone(), "src", 20);
        assert_eq!(ranked[0].path, "src");
        assert!(rank_candidates(candidates.clone(), "zzz", 20).is_empty());
        let fuzzy = rank_candidates(candidates, "srt", 20);
        assert!(!fuzzy.is_empty());
    }

    #[test]
    fn hidden_visibility_rule() {
        assert!(!visible_for_global_query("src/.hidden/x.ts", "x"));
        assert!(visible_for_global_query("src/.hidden/x.ts", ".x"));
        assert!(visible_for_global_query("src/x.ts", "x"));
    }

    #[test]
    fn config_validation() {
        assert!(FileSearchConfig::default().validate().is_ok());
        let mut bad = FileSearchConfig::default();
        bad.max_results = 0;
        assert!(bad.validate().is_err());
        let mut bad2 = FileSearchConfig::default();
        bad2.excluded_directories = vec!["a/b".to_string()];
        assert!(bad2.validate().is_err());
    }

    #[tokio::test]
    async fn search_lists_workspace() {
        let dir = std::env::temp_dir().join(format!("frl-test-{}", uuid_v4()));
        tokio::fs::create_dir_all(dir.join("src"))
            .await
            .expect("mkdir");
        tokio::fs::write(dir.join("src/main.rs"), "fn main(){}")
            .await
            .expect("write");
        tokio::fs::write(dir.join("README.md"), "x")
            .await
            .expect("write");
        let search = WorkspaceFileSearch::new(&dir, FileSearchConfig::default()).expect("valid");
        let results = search.list("main").await;
        assert!(results.iter().any(|c| c.path == "src/main.rs"));
        let scoped = search.list("src/").await;
        assert!(scoped.iter().any(|c| c.path == "src/main.rs"));
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }

    fn uuid_v4() -> String {
        use std::time::{SystemTime, UNIX_EPOCH};
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        format!("{nanos:x}")
    }
}
