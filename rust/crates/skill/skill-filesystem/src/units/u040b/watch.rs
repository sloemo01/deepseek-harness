//! Bounded filesystem watching and mutation invalidation for skill roots.
//!
//! The TypeScript provider uses Chokidar native events when available. This Rust port
//! keeps the same externally visible invalidation contract with a bounded per-root
//! polling watcher: only catalog-relevant entries are compared, writes must remain
//! stable for the configured threshold, missing roots are re-probed until recreated,
//! project roots are bounded by insertion-order eviction, and disposal contains late work.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, SystemTime};

use dsh_prelude::tokio;
use dsh_prelude::tokio::task::JoinHandle;
use dsh_prelude::tokio::time::{self, Instant, MissedTickBehavior};

use crate::units::u040b::model::{
    AbortController, ResolvedWatchConfig, SkillFilesystemError, SkillLogger, SkillRoot,
    SkillWatchEvent, mutation_tool_name,
};
use crate::units::u040b::paths::{contained_segments, is_absent_io_error, resolve_path};

/// Exact catalog relevance predicate used for watcher events.
pub fn is_relevant_watch_event(
    root: &SkillRoot,
    event: SkillWatchEvent,
    path: impl AsRef<Path>,
) -> bool {
    let Some(segments) = contained_segments(&root.path, path) else {
        return false;
    };
    if segments.is_empty() {
        return matches!(event, SkillWatchEvent::AddDir | SkillWatchEvent::UnlinkDir);
    }
    if root.skip_system == Some(true) && segments.first().is_some_and(|part| part == ".system") {
        return false;
    }
    if segments.len() == 1 {
        if matches!(event, SkillWatchEvent::AddDir | SkillWatchEvent::UnlinkDir) {
            return true;
        }
        return segments.first().is_some_and(|part| part.ends_with(".md"));
    }
    segments.len() == 2
        && segments.get(1).is_some_and(|part| part == "SKILL.md")
        && !matches!(event, SkillWatchEvent::AddDir | SkillWatchEvent::UnlinkDir)
}

/// Exact first-party mutation relevance predicate used by `fs/observed`.
pub fn is_potential_skill_path(root: &SkillRoot, path: impl AsRef<Path>) -> bool {
    let Some(segments) = contained_segments(&root.path, path) else {
        return false;
    };
    if segments.is_empty() || segments.len() > 2 {
        return false;
    }
    if root.skip_system == Some(true) && segments.first().is_some_and(|part| part == ".system") {
        return false;
    }
    if segments.len() == 1 {
        segments.first().is_some_and(|part| part.ends_with(".md"))
    } else {
        segments.get(1).is_some_and(|part| part == "SKILL.md")
    }
}

/// Return whether a first-party actor object represents a mutating `edit` or `write` tool.
pub fn mutation_tool_name_for_actor(actor_name: Option<&str>) -> Option<&'static str> {
    mutation_tool_name(actor_name)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct EntryFingerprint {
    length: u64,
    modified: Option<SystemTime>,
    is_file: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
struct WatchFingerprint {
    root_is_directory: bool,
    root_entry: Option<EntryFingerprint>,
    entries: BTreeMap<PathBuf, EntryFingerprint>,
}

async fn fingerprint_file(path: &Path, follow_symlinks: bool) -> io::Result<EntryFingerprint> {
    let metadata = if follow_symlinks {
        tokio::fs::metadata(path).await?
    } else {
        tokio::fs::symlink_metadata(path).await?
    };
    Ok(EntryFingerprint {
        length: metadata.len(),
        modified: metadata.modified().ok(),
        is_file: metadata.is_file(),
    })
}

fn absent_or_empty(error: io::Error) -> io::Result<WatchFingerprint> {
    if is_absent_io_error(&error) {
        Ok(WatchFingerprint::default())
    } else {
        Err(error)
    }
}

/// Snapshot only entries whose creation, deletion, or content can change the catalog.
async fn scan_skill_watch(root: &SkillRoot, follow_symlinks: bool) -> io::Result<WatchFingerprint> {
    let root_path = PathBuf::from(&root.path);
    let root_metadata = if follow_symlinks {
        tokio::fs::metadata(&root_path).await
    } else {
        tokio::fs::symlink_metadata(&root_path).await
    };
    let root_metadata = match root_metadata {
        Ok(metadata) => metadata,
        Err(error) => return absent_or_empty(error),
    };
    if !root_metadata.is_dir() {
        return Ok(WatchFingerprint {
            root_is_directory: false,
            root_entry: root_metadata
                .file_type()
                .is_symlink()
                .then(|| EntryFingerprint {
                    length: root_metadata.len(),
                    modified: root_metadata.modified().ok(),
                    is_file: root_metadata.is_file(),
                }),
            entries: BTreeMap::new(),
        });
    }
    let mut fingerprint = WatchFingerprint {
        root_is_directory: true,
        root_entry: None,
        entries: BTreeMap::new(),
    };
    let mut entries = match tokio::fs::read_dir(&root_path).await {
        Ok(entries) => entries,
        Err(error) => return absent_or_empty(error),
    };
    while let Some(entry) = entries.next_entry().await? {
        let name = entry.file_name().to_string_lossy().into_owned();
        if root.skip_system == Some(true) && name == ".system" {
            continue;
        }
        let entry_path = entry.path();
        let file_type = match entry.file_type().await {
            Ok(file_type) => file_type,
            Err(error) if is_absent_io_error(&error) => continue,
            Err(error) => return Err(error),
        };
        let is_symlink = file_type.is_symlink();
        let follows_to_directory = if file_type.is_dir() {
            true
        } else if is_symlink && follow_symlinks {
            match tokio::fs::metadata(&entry_path).await {
                Ok(metadata) => metadata.is_dir(),
                Err(error) if is_absent_io_error(&error) => false,
                Err(error) => return Err(error),
            }
        } else {
            false
        };
        if follows_to_directory {
            let skill_path = entry_path.join("SKILL.md");
            match fingerprint_file(&skill_path, follow_symlinks).await {
                Ok(file) if file.is_file => {
                    fingerprint.entries.insert(skill_path, file);
                }
                Ok(_) => {}
                Err(error) if is_absent_io_error(&error) => {}
                Err(error) => return Err(error),
            }
            continue;
        }
        let is_flat_markdown = name.ends_with(".md")
            && (file_type.is_file() || is_symlink)
            && (!is_symlink || follow_symlinks || file_type.is_symlink());
        if is_flat_markdown {
            match fingerprint_file(&entry_path, follow_symlinks).await {
                Ok(file) => {
                    fingerprint.entries.insert(entry_path, file);
                }
                Err(error) if is_absent_io_error(&error) => {}
                Err(error) => return Err(error),
            }
        }
    }
    Ok(fingerprint)
}

struct WatchRootState {
    root: SkillRoot,
    owners: HashSet<String>,
    task: Option<JoinHandle<()>>,
    spawning: bool,
}

#[derive(Default)]
struct WatchManagerState {
    roots: HashMap<String, WatchRootState>,
    projects: VecDeque<(String, HashSet<String>)>,
    closing: bool,
    invalidation_queued: bool,
    opening_scans: HashMap<String, usize>,
}

/// Owns bounded host watchers while discovery and reads remain on filesystem services.
pub struct SkillWatchManager {
    state: Mutex<WatchManagerState>,
    lifecycle: AbortController,
    invalidate: Arc<dyn Fn() + Send + Sync>,
    config: ResolvedWatchConfig,
    logger: Arc<dyn SkillLogger>,
    dispose_lock: dsh_prelude::tokio::sync::Mutex<()>,
}

impl SkillWatchManager {
    pub fn new(
        invalidate: impl Fn() + Send + Sync + 'static,
        config: ResolvedWatchConfig,
        logger: Arc<dyn SkillLogger>,
    ) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(WatchManagerState::default()),
            lifecycle: AbortController::new(),
            invalidate: Arc::new(invalidate),
            config,
            logger,
            dispose_lock: dsh_prelude::tokio::sync::Mutex::new(()),
        })
    }

    fn touch_project(state: &mut WatchManagerState, project_root: &str, paths: HashSet<String>) {
        if let Some(index) = state
            .projects
            .iter()
            .position(|(existing, _)| existing == project_root)
        {
            state.projects.remove(index);
        }
        state.projects.push_back((project_root.to_owned(), paths));
    }

    /// Retain roots for this lookup and evict least-recently observed projects beyond the bound.
    pub async fn observe_roots(
        self: &Arc<Self>,
        roots: &[SkillRoot],
    ) -> Result<(), SkillFilesystemError> {
        if self.is_closing() {
            return Ok(());
        }
        let mut project_roots: BTreeMap<String, Vec<SkillRoot>> = BTreeMap::new();
        let mut retained = Vec::new();
        for root in roots {
            if let Some(project_root) = &root.project_root {
                project_roots
                    .entry(project_root.clone())
                    .or_default()
                    .push(root.clone());
            } else {
                retained.push((root.clone(), format!("shared:{}", root.path)));
            }
        }
        {
            let mut state = self.lock_state();
            for (project_root, grouped) in &project_roots {
                let paths = grouped.iter().map(|root| root.path.clone()).collect();
                Self::touch_project(&mut state, project_root, paths);
            }
        }
        for (project_root, grouped) in project_roots {
            let owner = format!("project:{project_root}");
            for root in grouped {
                retained.push((root, owner.clone()));
            }
        }
        let retain_results = dsh_prelude::futures::future::join_all(
            retained
                .into_iter()
                .map(|(root, owner)| self.retain_root(root, owner)),
        )
        .await;
        for result in retain_results {
            result?;
        }
        let mut evicted = Vec::new();
        {
            let mut state = self.lock_state();
            while state.projects.len() > self.config.max_projects {
                if let Some((project_root, paths)) = state.projects.pop_front() {
                    evicted.push((project_root, paths));
                } else {
                    break;
                }
            }
        }
        let mut evicted_any = false;
        for (project_root, paths) in evicted {
            let owner = format!("project:{project_root}");
            for path in paths {
                self.release_root(&path, &owner).await;
            }
            evicted_any = true;
        }
        if evicted_any {
            (self.invalidate)();
        }
        Ok(())
    }

    /// Invalidate synchronously for a first-party filesystem mutation under a retained root.
    pub fn observe_host_mutation(&self, path: impl AsRef<Path>) {
        if self.is_closing() {
            return;
        }
        let normalized = resolve_path(path);
        let matched = {
            let state = self.lock_state();
            state
                .roots
                .values()
                .any(|entry| is_potential_skill_path(&entry.root, &normalized))
        };
        if matched {
            (self.invalidate)();
        }
    }

    pub fn is_closing(&self) -> bool {
        self.lock_state().closing
    }

    /// Close every watcher and contain late filesystem callbacks. Repeated calls are safe.
    pub async fn dispose(&self) {
        let _dispose_guard = self.dispose_lock.lock().await;
        let tasks = {
            let mut state = self.lock_state();
            if state.closing {
                Vec::new()
            } else {
                state.closing = true;
                self.lifecycle
                    .abort_with_reason("skill-filesystem watcher disposed");
                state.projects.clear();
                state
                    .roots
                    .drain()
                    .filter_map(|(_, mut entry)| entry.task.take())
                    .collect::<Vec<_>>()
            }
        };
        self.lifecycle
            .abort_with_reason("skill-filesystem watcher disposed");
        for task in tasks {
            task.abort();
            let _ = task.await;
        }
        self.wait_for_opening_scans(None).await;
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, WatchManagerState> {
        self.state.lock().expect("skill watch state poisoned")
    }

    async fn retain_root(
        self: &Arc<Self>,
        root: SkillRoot,
        owner: String,
    ) -> Result<(), SkillFilesystemError> {
        let should_open = {
            let mut state = self.lock_state();
            let entry = state
                .roots
                .entry(root.path.clone())
                .or_insert_with(|| WatchRootState {
                    root: root.clone(),
                    owners: HashSet::new(),
                    task: None,
                    spawning: false,
                });
            entry.owners.insert(owner);
            if self.config.enabled && entry.task.is_none() && !entry.spawning {
                entry.spawning = true;
                *state.opening_scans.entry(root.path.clone()).or_insert(0) += 1;
                true
            } else {
                false
            }
        };
        if !self.config.enabled || !should_open {
            return Ok(());
        }
        let initial = match scan_skill_watch(&root, self.config.follow_symlinks).await {
            Ok(initial) => initial,
            Err(error) => {
                self.end_opening_scan(&root.path);
                {
                    let mut state = self.lock_state();
                    if let Some(entry) = state.roots.get_mut(&root.path) {
                        entry.spawning = false;
                    }
                }
                self.logger.warn(&format!(
                    "skill-filesystem: failed to watch {}: {error}",
                    root.path
                ));
                return Err(SkillFilesystemError::new(error.to_string()));
            }
        };
        self.end_opening_scan(&root.path);
        let (spawn, root_for_task) = {
            let mut state = self.lock_state();
            let closing = state.closing;
            match state.roots.get_mut(&root.path) {
                None => (false, root.clone()),
                Some(entry) => {
                    entry.spawning = false;
                    if closing || entry.owners.is_empty() || entry.task.is_some() {
                        (false, entry.root.clone())
                    } else {
                        (true, entry.root.clone())
                    }
                }
            }
        };
        if spawn {
            let signal = self.lifecycle.signal();
            let config = self.config.clone();
            let logger = self.logger.clone();
            let weak = Arc::downgrade(self);
            let task_root = root_for_task.clone();
            let handle = tokio::spawn(run_watch_task(
                weak, task_root, initial, config, logger, signal,
            ));
            let mut state = self.lock_state();
            let closing = state.closing;
            if let Some(entry) = state.roots.get_mut(&root.path) {
                if !closing && !entry.owners.is_empty() && entry.task.is_none() {
                    entry.task = Some(handle);
                } else {
                    handle.abort();
                }
            } else {
                handle.abort();
            }
        }
        Ok(())
    }

    async fn release_root(&self, path: &str, owner: &str) {
        let task = {
            let mut state = self.lock_state();
            let Some(entry) = state.roots.get_mut(path) else {
                return;
            };
            entry.owners.remove(owner);
            if !entry.owners.is_empty() {
                return;
            }
            state
                .roots
                .remove(path)
                .and_then(|mut entry| entry.task.take())
        };
        self.wait_for_opening_scans(Some(path)).await;
        if let Some(task) = task {
            task.abort();
            let _ = task.await;
        }
    }

    fn end_opening_scan(&self, path: &str) {
        let mut state = self.lock_state();
        if let Some(count) = state.opening_scans.get_mut(path) {
            *count -= 1;
            if *count == 0 {
                state.opening_scans.remove(path);
            }
        }
    }

    async fn wait_for_opening_scans(&self, path: Option<&str>) {
        loop {
            let open = {
                let state = self.lock_state();
                match path {
                    Some(path) => state.opening_scans.get(path).copied().unwrap_or(0),
                    None => state.opening_scans.values().sum(),
                }
            };
            if open == 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    fn queue_invalidation(self: &Arc<Self>) {
        let should_spawn = {
            let mut state = self.lock_state();
            if state.closing || state.invalidation_queued {
                false
            } else {
                state.invalidation_queued = true;
                true
            }
        };
        if !should_spawn {
            return;
        }
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            tokio::task::yield_now().await;
            let Some(manager) = weak.upgrade() else {
                return;
            };
            let invalidate = {
                let mut state = manager.lock_state();
                state.invalidation_queued = false;
                if state.closing {
                    None
                } else {
                    Some(manager.invalidate.clone())
                }
            };
            if let Some(invalidate) = invalidate {
                invalidate();
            }
        });
    }
}

async fn run_watch_task(
    weak: Weak<SkillWatchManager>,
    root: SkillRoot,
    initial: WatchFingerprint,
    config: ResolvedWatchConfig,
    logger: Arc<dyn SkillLogger>,
    signal: crate::units::u040b::model::AbortSignal,
) {
    let mut stable = initial;
    let mut pending: Option<(WatchFingerprint, Instant)> = None;
    let mut interval = time::interval(Duration::from_millis(config.poll_interval_ms));
    interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            biased;
            _ = signal.cancelled() => return,
            _ = interval.tick() => {}
        }
        let Some(manager) = weak.upgrade() else {
            return;
        };
        let current = match scan_skill_watch(&root, config.follow_symlinks).await {
            Ok(current) => current,
            Err(error) => {
                logger.warn(&format!(
                    "skill-filesystem: watcher for {} failed: {error}",
                    root.path
                ));
                manager.queue_invalidation();
                continue;
            }
        };
        if current == stable {
            pending = None;
            continue;
        }
        let removed_catalog_entry = (stable.root_is_directory && !current.root_is_directory)
            || stable
                .entries
                .keys()
                .any(|path| !current.entries.contains_key(path));
        if removed_catalog_entry {
            stable = current;
            pending = None;
            manager.queue_invalidation();
            continue;
        }
        match &pending {
            Some((pending_fingerprint, since))
                if *pending_fingerprint == current
                    && since.elapsed() >= Duration::from_millis(config.stability_threshold_ms) =>
            {
                stable = current;
                pending = None;
                manager.queue_invalidation();
            }
            Some((pending_fingerprint, _)) if *pending_fingerprint == current => {}
            _ => pending = Some((current, Instant::now())),
        }
    }
}
