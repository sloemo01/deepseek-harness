//! Hot-module-reload dependency classification and transactional reload state.
//!
//! File watching and actual host plugin replacement are intentionally narrow
//! integration hooks; this unit implements the upstream graph fixed point,
//! atomic plugin dependency expansion, cache backup/rollback bookkeeping, and
//! debounced stash semantics in native Rust.

use dsh_vendor_loader::units::u101b::{ModuleKey, ModuleLoadCache, ModuleRecord};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

pub fn is_excluded_url(url: &str) -> bool {
    url.starts_with("node:") || url.contains("/node_modules/")
}

/// Result of the upstream accepted/declined fixed point.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChangeAnalysis {
    pub accepted: BTreeSet<ModuleKey>,
    pub declined: BTreeSet<ModuleKey>,
}

/// Classify changed files. A file is accepted when directly stashed or when any
/// dependent is accepted; it is declined when external/excluded or no dependent
/// can accept it. Iteration continues to a fixed point, then unresolved cycles
/// are declined exactly like upstream's final pending pass.
pub fn analyze_changes(
    cache: &ModuleLoadCache,
    stashed: &BTreeSet<ModuleKey>,
    externals: &BTreeSet<ModuleKey>,
) -> ChangeAnalysis {
    let mut accepted: HashSet<ModuleKey> = stashed.iter().cloned().collect();
    let mut declined: HashSet<ModuleKey> = externals.iter().cloned().collect();
    let mut pending: Vec<ModuleKey> = Vec::new();
    for url in stashed {
        for dependent in cache
            .get(url)
            .map(|record| record.dependencies.clone())
            .unwrap_or_default()
        {
            if accepted.contains(&dependent)
                || declined.contains(&dependent)
                || is_excluded_url(&dependent.0)
            {
                continue;
            }
            if !pending.contains(&dependent) {
                pending.push(dependent);
            }
        }
    }
    loop {
        let mut index = 0;
        let mut updated = false;
        while index < pending.len() {
            let url = pending[index].clone();
            let dependents: Vec<_> = cache
                .get(&url)
                .map(|record| record.dependencies.clone())
                .unwrap_or_default()
                .into_iter()
                .collect();
            let mut is_declined = true;
            let mut is_accepted = false;
            for dependent in dependents {
                if declined.contains(&dependent) || is_excluded_url(&dependent.0) {
                    continue;
                }
                if accepted.contains(&dependent) {
                    is_accepted = true;
                    break;
                }
                is_declined = false;
                if !pending.contains(&dependent) {
                    updated = true;
                    pending.push(dependent);
                }
            }
            if is_accepted || is_declined {
                updated = true;
                pending.remove(index);
                if is_accepted {
                    accepted.insert(url);
                } else {
                    declined.insert(url);
                }
            } else {
                index += 1;
            }
        }
        if !updated {
            break;
        }
    }
    for url in pending {
        declined.insert(url);
    }
    ChangeAnalysis {
        accepted: accepted.into_iter().collect(),
        declined: declined.into_iter().collect(),
    }
}

/// One plugin entry treated as an atomic reload unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginReload {
    pub plugin: String,
    pub filename: ModuleKey,
    pub dependencies: BTreeSet<ModuleKey>,
}

/// Cache backup used to roll back failed re-imports.
#[derive(Debug, Clone, Default)]
pub struct CacheBackup {
    pub records: BTreeMap<ModuleKey, Option<ModuleRecord>>,
}

impl CacheBackup {
    pub fn capture(cache: &ModuleLoadCache, accepted: &BTreeSet<ModuleKey>) -> Self {
        Self {
            records: accepted
                .iter()
                .map(|key| (key.clone(), cache.get(key).cloned()))
                .collect(),
        }
    }

    pub fn clear_accepted(&self, cache: &mut ModuleLoadCache) {
        for key in self.records.keys() {
            cache.remove(key);
        }
    }

    pub fn rollback(&self, cache: &mut ModuleLoadCache) {
        for (key, record) in &self.records {
            if let Some(record) = record.clone() {
                cache.insert(record);
            } else {
                cache.remove(key);
            }
        }
    }
}

/// Compute atomic plugin reloads. Entry files not in declined are candidates;
/// if any dependency is accepted, the whole dependency tree is added to accepted.
pub fn plan_plugin_reloads(
    cache: &ModuleLoadCache,
    analysis: &mut ChangeAnalysis,
    plugin_entries: &BTreeMap<String, ModuleKey>,
) -> Vec<PluginReload> {
    let mut output = Vec::new();
    for (plugin, filename) in plugin_entries {
        if analysis.declined.contains(filename) {
            continue;
        }
        analysis.declined.remove(filename);
        let dependencies: BTreeSet<_> = cache
            .dependency_tree(filename)
            .into_iter()
            .filter(|key| !analysis.declined.contains(key))
            .collect();
        analysis.declined.insert(filename.clone());
        if !dependencies
            .iter()
            .any(|dep| analysis.accepted.contains(dep))
        {
            continue;
        }
        for dep in &dependencies {
            analysis.accepted.insert(dep.clone());
        }
        output.push(PluginReload {
            plugin: plugin.clone(),
            filename: filename.clone(),
            dependencies,
        });
    }
    output
}

/// Debounced stash for file changes. Hosts call `stash_change` from their watch
/// integration; `take_stashed` is invoked after their debounce interval.
#[derive(Default)]
pub struct ChangeStash {
    files: Mutex<BTreeSet<ModuleKey>>,
}

impl ChangeStash {
    pub fn stash_change(&self, url: ModuleKey) -> StashAction {
        self.files.lock().expect("stash poisoned").insert(url);
        StashAction::DebouncePartialReload
    }

    pub fn take_stashed(&self) -> BTreeSet<ModuleKey> {
        std::mem::take(&mut *self.files.lock().expect("stash poisoned"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StashAction {
    DebouncePartialReload,
}

/// Routing decision for one changed filesystem path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeDecision {
    FullReload,
    PartialReload,
    RefreshInclude(PathBuf),
    Ignore,
}

/// Decide whether a file change is external, module-backed, include-backed, or irrelevant.
pub fn decide_change(
    cache: &ModuleLoadCache,
    filename: &Path,
    url: ModuleKey,
    externals: &BTreeSet<ModuleKey>,
    include_files: &[PathBuf],
) -> ChangeDecision {
    if externals.contains(&url) {
        return ChangeDecision::FullReload;
    }
    if cache.contains(&url) {
        return ChangeDecision::PartialReload;
    }
    if include_files.iter().any(|include| include == filename) {
        return ChangeDecision::RefreshInclude(filename.to_path_buf());
    }
    ChangeDecision::Ignore
}

/// Transactional reload outcome. On failure callers restore `backup`, dispose the
/// replacement plugin if one was registered, and re-register the old runtime.
#[derive(Debug)]
pub struct ReloadTransaction {
    pub backup: CacheBackup,
    pub reloads: Vec<PluginReload>,
}

impl ReloadTransaction {
    pub fn prepare(
        cache: &ModuleLoadCache,
        analysis: &mut ChangeAnalysis,
        plugin_entries: &BTreeMap<String, ModuleKey>,
    ) -> Self {
        let reloads = plan_plugin_reloads(cache, analysis, plugin_entries);
        let backup = CacheBackup::capture(cache, &analysis.accepted);
        Self { backup, reloads }
    }
}

/// Formats build errors in the upstream style consumed by the HMR logger.
pub fn format_build_error(error: &dyn std::error::Error) -> String {
    let text = error.to_string();
    if text.contains("failed to") {
        text
    } else {
        format!("failed to reload plugin: {text}")
    }
}

/// Format esbuild-style diagnostics with a small Babel-code-frame equivalent.
/// Locationless diagnostics are returned as plain text. Source read failures are
/// represented explicitly instead of being silently discarded.
pub fn format_build_diagnostics(errors: &[BuildDiagnostic]) -> Vec<String> {
    errors
        .iter()
        .map(|error| {
            let (Some(file), Some(line), Some(column)) = (&error.file, error.line, error.column)
            else {
                return error.text.clone();
            };
            let source = match std::fs::read_to_string(file) {
                Ok(source) => source,
                Err(read_error) => {
                    return format!(
                        "File: {}:{}:{}\n{}",
                        file.display(),
                        line,
                        column,
                        read_error
                    );
                }
            };
            let lines: Vec<_> = source.lines().collect();
            let start = line.saturating_sub(2).max(1);
            let end = (line + 1).min(lines.len());
            let width = line_gutter_width(end);
            let mut frame = format!("File: {}:{}:{}\n", file.display(), line, column);
            for number in start..=end {
                let text = lines.get(number - 1).copied().unwrap_or("");
                if number == line {
                    frame.push_str(&format!("> {:>width$} | {}\n", number, text, width = width));
                    frame.push_str(&format!(
                        "  {:>width$} | {}^ {}\n",
                        "",
                        " ".repeat(column.saturating_sub(1)),
                        error.text,
                        width = width
                    ));
                } else {
                    frame.push_str(&format!("  {:>width$} | {}\n", number, text, width = width));
                }
            }
            frame.trim_end().to_owned()
        })
        .collect()
}

/// Native watcher configuration mirroring upstream defaults.
#[derive(Debug, Clone)]
pub struct HmrConfig {
    pub base: Option<PathBuf>,
    pub root: Vec<PathBuf>,
    pub ignored: Vec<String>,
    pub debounce: Duration,
}

impl Default for HmrConfig {
    fn default() -> Self {
        Self {
            base: None,
            root: vec![PathBuf::from(".")],
            ignored: vec![
                "**/node_modules".into(),
                "**/.*".into(),
                "cache".into(),
                "data".into(),
            ],
            debounce: Duration::from_millis(100),
        }
    }
}

/// Host integration callbacks for watch decisions. Implementations own the
/// actual loader exit, include refresh, and partial reload transaction.
pub trait HmrHost: Send + Sync + 'static {
    fn full_reload(&self);
    fn partial_reload(&self, files: BTreeSet<ModuleKey>);
    fn refresh_include(&self, path: PathBuf);
    fn error(&self, message: String);
}

fn glob_match(pattern: &str, path: &str) -> bool {
    if pattern == path {
        return true;
    }
    if pattern == "**" {
        return true;
    }
    if let Some(suffix) = pattern.strip_prefix("**/") {
        return path == suffix
            || path.ends_with(&format!("/{suffix}"))
            || path.split('/').any(|part| part == suffix);
    }
    if !pattern.contains('*') && !pattern.contains('?') {
        return path == pattern || path.split('/').any(|part| part == pattern);
    }
    // Small glob matcher for `*` and `?`; path-segment crossing `**` is handled above.
    fn inner(pattern: &[u8], text: &[u8]) -> bool {
        if pattern.is_empty() {
            return text.is_empty();
        }
        match pattern[0] {
            b'*' => (0..=text.len()).any(|count| inner(&pattern[1..], &text[count..])),
            b'?' => !text.is_empty() && inner(&pattern[1..], &text[1..]),
            ch => !text.is_empty() && text[0] == ch && inner(&pattern[1..], &text[1..]),
        }
    }
    inner(pattern.as_bytes(), path.as_bytes())
}

fn snapshot_files(
    root: &Path,
    ignored: &[String],
    output: &mut BTreeMap<PathBuf, std::time::SystemTime>,
) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let relative = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        if ignored.iter().any(|pattern| glob_match(pattern, &relative)) {
            continue;
        }
        if path.is_dir() {
            snapshot_files(&path, ignored, output);
        } else if let Ok(metadata) = entry.metadata()
            && let Ok(modified) = metadata.modified()
        {
            output.insert(path, modified);
        }
    }
}

/// Stop handle for the polling watcher.
pub struct WatcherHandle {
    stop: Arc<std::sync::atomic::AtomicBool>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl WatcherHandle {
    pub fn close(&self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(thread) = self.thread.lock().expect("watcher poisoned").take() {
            let _ = thread.join();
        }
    }
}

impl Drop for WatcherHandle {
    fn drop(&mut self) {
        self.close();
    }
}

/// Start a native recursive watcher. It ignores initial state, applies ignored
/// patterns relative to each root, batches changes for `debounce`, and routes
/// them through the same external/module/include decision function as upstream.
pub fn watch<H: HmrHost>(
    config: HmrConfig,
    cache: Arc<std::sync::RwLock<ModuleLoadCache>>,
    externals: BTreeSet<ModuleKey>,
    include_files: Vec<PathBuf>,
    host: Arc<H>,
) -> WatcherHandle {
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop2 = stop.clone();
    let thread = std::thread::spawn(move || {
        let mut previous = BTreeMap::new();
        for root in &config.root {
            snapshot_files(root, &config.ignored, &mut previous);
        }
        let interval = config
            .debounce
            .min(Duration::from_millis(200))
            .max(Duration::from_millis(20));
        while !stop2.load(std::sync::atomic::Ordering::SeqCst) {
            std::thread::sleep(interval);
            let mut current = BTreeMap::new();
            for root in &config.root {
                snapshot_files(root, &config.ignored, &mut current);
            }
            let changed: Vec<PathBuf> = current
                .iter()
                .filter_map(|(path, modified)| {
                    (previous.get(path) != Some(modified)).then(|| path.clone())
                })
                .collect();
            previous = current;
            if changed.is_empty() {
                continue;
            }
            std::thread::sleep(config.debounce);
            let mut partial = BTreeSet::new();
            for path in changed {
                let url = ModuleKey(format!(
                    "file://{}",
                    path.canonicalize()
                        .unwrap_or_else(|_| path.clone())
                        .display()
                ));
                let decision = {
                    let cache = cache.read().expect("hmr cache poisoned");
                    decide_change(&cache, &path, url.clone(), &externals, &include_files)
                };
                match decision {
                    ChangeDecision::FullReload => {
                        host.full_reload();
                        return;
                    }
                    ChangeDecision::PartialReload => {
                        partial.insert(url);
                    }
                    ChangeDecision::RefreshInclude(path) => host.refresh_include(path),
                    ChangeDecision::Ignore => {}
                }
            }
            if !partial.is_empty() {
                host.partial_reload(partial);
            }
        }
    });
    WatcherHandle {
        stop,
        thread: Mutex::new(Some(thread)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(value: &str) -> ModuleKey {
        ModuleKey(value.into())
    }
    fn record(value: &str, deps: &[&str]) -> ModuleRecord {
        ModuleRecord {
            key: key(value),
            filename: None,
            plugin_names: vec![],
            dependencies: deps.iter().map(|v| key(v)).collect(),
            side_effect: false,
        }
    }

    #[test]
    fn changed_leaf_marks_plugin_dependency_for_reload() {
        let mut cache = ModuleLoadCache::default();
        cache.insert(record("leaf", &[]));
        cache.insert(record("parent", &["leaf"]));
        let mut analysis =
            analyze_changes(&cache, &BTreeSet::from([key("leaf")]), &BTreeSet::new());
        assert!(analysis.accepted.contains(&key("leaf")));
        let reloads = plan_plugin_reloads(
            &cache,
            &mut analysis,
            &BTreeMap::from([("plugin".into(), key("parent"))]),
        );
        assert_eq!(reloads.len(), 1);
        assert!(analysis.accepted.contains(&key("parent")));
    }

    #[test]
    fn externals_are_declined() {
        let cache = ModuleLoadCache::default();
        let analysis = analyze_changes(&cache, &BTreeSet::new(), &BTreeSet::from([key("main")]));
        assert!(analysis.declined.contains(&key("main")));
    }

    #[test]
    fn backup_restores_removed_records() {
        let mut cache = ModuleLoadCache::default();
        cache.insert(record("a", &[]));
        let backup = CacheBackup::capture(&cache, &BTreeSet::from([key("a")]));
        backup.clear_accepted(&mut cache);
        assert!(!cache.contains(&key("a")));
        backup.rollback(&mut cache);
        assert!(cache.contains(&key("a")));
    }
}

/// One esbuild-like diagnostic used by HMR build error reporting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildDiagnostic {
    pub text: String,
    pub file: Option<PathBuf>,
    pub line: Option<usize>,
    pub column: Option<usize>,
}

fn line_gutter_width(line: usize) -> usize {
    line.to_string().len()
}
