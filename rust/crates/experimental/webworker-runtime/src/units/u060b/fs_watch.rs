//! Node filesystem watching semantics over the worker VFS.
//!
//! The TypeScript oracle receives committed VFS mutations through a synchronous
//! subscription and delivers callbacks in the async context captured when the
//! watcher was created. The current Rust VFS owner lane does not expose that
//! subscription yet, so this module implements the exact matching, filename,
//! event-classification, missing-stat, and stat-polling state machines as
//! platform-neutral units. Integration obligation: feed [`FsWatcher::mutation`]
//! from the VFS mutation stream and dispatch the returned events through the
//! async-context scheduler.

use std::collections::HashMap;

use super::node_path::{SEP, basename, relative, resolve};
use crate::units::u052b::memory_vfs::{VfsMutation, VfsStats};

/// Path input accepted by the JavaScript facade. URLs are represented as text
/// here because the worker VFS only supports `file:` paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathArg {
    Text(String),
    FileUrl(String),
    Bytes(Vec<u8>),
}

impl PathArg {
    pub fn resolve(&self) -> Result<String, String> {
        match self {
            Self::Text(path) => Ok(resolve(&[path])),
            Self::FileUrl(url) => {
                if !url.starts_with("file://") {
                    return Err(format!("webworker vfs: not a file URL: {url}"));
                }
                let path = url["file://".len()..]
                    .split(['?', '#'])
                    .next()
                    .unwrap_or("")
                    .replace("%20", " ");
                Ok(resolve(&[&path]))
            }
            Self::Bytes(bytes) => {
                let text = String::from_utf8(bytes.clone()).map_err(|error| error.to_string())?;
                Ok(resolve(&[&text]))
            }
        }
    }
}

impl From<&str> for PathArg {
    fn from(value: &str) -> Self {
        Self::Text(value.into())
    }
}

/// Options shared by callback and promise watch faces.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WatchOptions {
    pub persistent: Option<bool>,
    pub recursive: Option<bool>,
    /// `Some("buffer")` requests byte filenames; every other encoding yields text.
    pub encoding: Option<String>,
    pub signal_aborted: bool,
}

/// Poll-style watch options.
#[derive(Debug, Clone, PartialEq)]
pub struct WatchFileOptions {
    pub persistent: Option<bool>,
    pub interval: Option<u64>,
    pub bigint: Option<bool>,
}

impl Default for WatchFileOptions {
    fn default() -> Self {
        Self {
            persistent: None,
            interval: Some(5007),
            bigint: Some(false),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchEventType {
    Rename,
    Change,
}

impl WatchEventType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rename => "rename",
            Self::Change => "change",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchFilename {
    Text(String),
    Bytes(Vec<u8>),
    Null,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchEvent {
    pub event_type: WatchEventType,
    pub filename: WatchFilename,
}

/// Rich mutation shape the oracle's watcher consumes. `entry_changed` is part
/// of the VFS wire contract and distinguishes content writes from directory
/// entry creation/replacement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchMutation {
    Write { path: String, entry_changed: bool },
    Mkdir { path: String },
    Remove { path: String },
    Chmod { path: String },
}

impl WatchMutation {
    pub fn path(&self) -> &str {
        match self {
            Self::Write { path, .. }
            | Self::Mkdir { path }
            | Self::Remove { path }
            | Self::Chmod { path } => path,
        }
    }

    /// Convert the current Rust VFS mutation shape. That shape does not yet
    /// carry `entryChanged`; a write is conservatively treated as a content
    /// write, and rename is represented as removal plus creation by the VFS
    /// integration adapter.
    pub fn from_vfs(mutation: &VfsMutation) -> Vec<Self> {
        match mutation {
            VfsMutation::Write { path } => vec![Self::Write {
                path: path.clone(),
                entry_changed: false,
            }],
            VfsMutation::Mkdir { path } => vec![Self::Mkdir { path: path.clone() }],
            VfsMutation::Remove { path } => vec![Self::Remove { path: path.clone() }],
            VfsMutation::Chmod { path, .. } => vec![Self::Chmod { path: path.clone() }],
            VfsMutation::Truncate { path, .. } => vec![Self::Write {
                path: path.clone(),
                entry_changed: false,
            }],
            VfsMutation::Rename { from, to } => vec![
                Self::Remove { path: from.clone() },
                Self::Mkdir { path: to.clone() },
            ],
        }
    }
}

pub fn contains(parent: &str, child: &str) -> bool {
    parent == "/" || child == parent || child.starts_with(&format!("{parent}{SEP}"))
}

pub fn overlaps(left: &str, right: &str) -> bool {
    contains(left, right) || contains(right, left)
}

/// `fs.FSWatcher` matching and filename state machine.
#[derive(Debug, Clone)]
pub struct FsWatcher {
    target: String,
    directory: bool,
    options: WatchOptions,
    closed: bool,
    referenced: bool,
}

impl FsWatcher {
    pub fn new(target: String, directory: bool, options: WatchOptions) -> Self {
        Self {
            target,
            directory,
            referenced: options.persistent.unwrap_or(true),
            options,
            closed: false,
        }
    }

    pub fn target(&self) -> &str {
        &self.target
    }

    pub fn close(&mut self) -> bool {
        if self.closed {
            return false;
        }
        self.closed = true;
        true
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }

    pub fn ref_handle(&mut self) {
        self.referenced = true;
    }

    pub fn unref(&mut self) {
        self.referenced = false;
    }

    pub fn has_ref(&self) -> bool {
        self.referenced
    }

    /// Exact oracle matching rule.
    pub fn matches(&self, mutation: &WatchMutation) -> bool {
        let path = mutation.path();
        if path == self.target {
            return true;
        }
        if matches!(mutation, WatchMutation::Remove { .. }) && contains(path, &self.target) {
            return true;
        }
        if !self.directory || !contains(&self.target, path) {
            return false;
        }
        if self.options.recursive == Some(true) {
            return true;
        }
        let child = relative(&self.target, path);
        !child.is_empty() && !child.starts_with("..") && !child.contains(SEP)
    }

    /// Exact event type rule, including `entryChanged` semantics.
    pub fn event_type(mutation: &WatchMutation) -> WatchEventType {
        if matches!(
            mutation,
            WatchMutation::Write {
                entry_changed: false,
                ..
            } | WatchMutation::Chmod { .. }
        ) {
            WatchEventType::Change
        } else {
            WatchEventType::Rename
        }
    }

    /// Exact filename projection: recursive watches retain the full relative
    /// path; non-recursive directory watches answer the immediate child; file
    /// watches answer their own basename.
    pub fn filename(&self, path: &str) -> WatchFilename {
        let relative_path = relative(&self.target, path);
        let value = if self.directory && contains(&self.target, path) {
            if self.options.recursive == Some(true) {
                relative_path
            } else {
                relative_path.split(SEP).next().unwrap_or("").to_owned()
            }
        } else {
            basename(&self.target, None)
        };
        if self.options.encoding.as_deref() == Some("buffer") {
            WatchFilename::Bytes(value.into_bytes())
        } else {
            WatchFilename::Text(value)
        }
    }

    /// Consume one mutation and produce the event Node would queue, or `None`.
    pub fn mutation(&mut self, mutation: &WatchMutation) -> Option<WatchEvent> {
        if self.closed || !self.matches(mutation) {
            return None;
        }
        Some(WatchEvent {
            event_type: Self::event_type(mutation),
            filename: self.filename(mutation.path()),
        })
    }
}

/// Numeric stat fields relevant to Node's watcher equality. This shape keeps
/// bigint and number faces unified because Rust integers already carry exact
/// values.
#[derive(Debug, Clone, PartialEq)]
pub struct WatchStats {
    pub size: u64,
    pub ino: u64,
    pub mtime_ms: f64,
    pub mode: u32,
    pub is_file: bool,
    pub is_directory: bool,
}

impl WatchStats {
    pub fn missing() -> Self {
        Self {
            size: 0,
            ino: 0,
            mtime_ms: 0.0,
            mode: 0,
            is_file: false,
            is_directory: false,
        }
    }

    pub fn from_vfs(stats: &VfsStats) -> Self {
        Self {
            size: stats.size,
            ino: stats.ino,
            mtime_ms: stats.mtime_ms,
            mode: stats.mode,
            is_file: stats.is_file(),
            is_directory: stats.is_directory(),
        }
    }
}

pub fn stats_changed(left: &WatchStats, right: &WatchStats) -> bool {
    left.size != right.size
        || left.mtime_ms != right.mtime_ms
        || left.mode != right.mode
        || left.ino != right.ino
        || left.is_file != right.is_file
        || left.is_directory != right.is_directory
}

/// `fs.StatWatcher` state machine. The host scheduler calls [`poll`](Self::poll)
/// after `interval` milliseconds or when an overlapping mutation arrives.
#[derive(Debug, Clone)]
pub struct StatWatcher {
    pub path: String,
    pub interval: u64,
    pub bigint: bool,
    previous: WatchStats,
    stopped: bool,
    referenced: bool,
    pending: bool,
}

impl StatWatcher {
    pub fn new(path: String, options: WatchFileOptions, initial: Option<WatchStats>) -> Self {
        let previous = initial.unwrap_or_else(WatchStats::missing);
        Self {
            path,
            interval: options.interval.unwrap_or(5007),
            bigint: options.bigint.unwrap_or(false),
            pending: !previous.is_file && !previous.is_directory,
            previous,
            stopped: false,
            referenced: options.persistent.unwrap_or(true),
        }
    }

    /// Whether an overlapping mutation schedules a stat comparison.
    pub fn mutation(&mut self, mutation: &WatchMutation) -> bool {
        if overlaps(&self.path, mutation.path()) {
            self.pending = true;
        }
        self.pending
    }

    /// Perform the poll. Return `(current, previous)` exactly when Node would
    /// emit `change`; update retained state either way.
    pub fn poll(
        &mut self,
        current: WatchStats,
        initial_missing: bool,
    ) -> Option<(WatchStats, WatchStats)> {
        if self.stopped || !self.pending {
            return None;
        }
        self.pending = false;
        let previous = std::mem::replace(&mut self.previous, current.clone());
        if initial_missing || stats_changed(&current, &previous) {
            Some((current, previous))
        } else {
            None
        }
    }

    pub fn schedule(&mut self) {
        if !self.stopped {
            self.pending = true;
        }
    }

    pub fn stop(&mut self) -> bool {
        if self.stopped {
            return false;
        }
        self.stopped = true;
        self.pending = false;
        true
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped
    }

    pub fn ref_handle(&mut self) {
        self.referenced = true;
    }

    pub fn unref(&mut self) {
        self.referenced = false;
    }

    pub fn has_ref(&self) -> bool {
        self.referenced
    }
}

/// Shared watchFile registry keyed by resolved path, matching Node's shared
/// StatWatcher behavior. Listener identity is integration-owned in Rust, so
/// this registry tracks listener count precisely and exposes removal-driven
/// stopping semantics.
#[derive(Default)]
pub struct StatWatcherRegistry {
    watchers: HashMap<String, (StatWatcher, usize)>,
}

impl StatWatcherRegistry {
    pub fn watch(
        &mut self,
        path: &str,
        options: WatchFileOptions,
        initial: Option<WatchStats>,
    ) -> &mut StatWatcher {
        let key = resolve(&[path]);
        let entry = self
            .watchers
            .entry(key.clone())
            .or_insert_with(|| (StatWatcher::new(key, options, initial), 0));
        entry.1 += 1;
        &mut entry.0
    }

    /// Remove one listener, or all when `count` is `None`; stop once no
    /// listeners remain, exactly as `unwatchFile` does.
    pub fn unwatch(&mut self, path: &str, count: Option<usize>) -> bool {
        let key = resolve(&[path]);
        let Some((watcher, listeners)) = self.watchers.get_mut(&key) else {
            return false;
        };
        *listeners = match count {
            None => 0,
            Some(value) => listeners.saturating_sub(value),
        };
        if *listeners == 0 {
            watcher.stop();
            self.watchers.remove(&key);
            return true;
        }
        false
    }

    pub fn watcher(&mut self, path: &str) -> Option<&mut StatWatcher> {
        self.watchers
            .get_mut(&resolve(&[path]))
            .map(|entry| &mut entry.0)
    }

    pub fn len(&self) -> usize {
        self.watchers.len()
    }
}

/// Exact listener-argument failure text.
pub fn missing_listener_error() -> &'static str {
    "The \"listener\" argument must be of type function"
}

/// Create the callback watcher after the caller has stat'ed the target. The
/// active-VFS lane performs the stat; keeping it outside this constructor keeps
/// IO ownership explicit in Rust.
pub fn watch(
    path: PathArg,
    target_is_directory: bool,
    options: WatchOptions,
) -> Result<FsWatcher, String> {
    let target = path.resolve()?;
    Ok(FsWatcher::new(target, target_is_directory, options))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchNext {
    Event(WatchEvent),
    Done,
    Pending,
}

/// State machine of the promise-based `fs.promises.watch` iterator. Native
/// async integration supplies the waiting primitive; this type preserves the
/// oracle's exact queue, close, failure, and one-shot-error ordering.
#[derive(Debug, Default)]
pub struct WatchAsyncState {
    queued: std::collections::VecDeque<WatchEvent>,
    failure: Option<String>,
    closed: bool,
}

impl WatchAsyncState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_event(&mut self, event: WatchEvent) {
        if !self.closed && self.failure.is_none() {
            self.queued.push_back(event);
        }
    }

    /// Failure clears queued events, closes the watcher, and is reported to
    /// exactly one `next` consumer; later pending consumers settle done.
    pub fn settle_failure(&mut self, reason: impl Into<String>) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.queued.clear();
        self.failure = Some(reason.into());
    }

    pub fn close(&mut self) {
        self.closed = true;
        self.queued.clear();
        self.failure = None;
    }

    /// Pull one already-available event. `Pending` means integration should
    /// suspend the task until `push_event`, failure, or close.
    pub fn next(&mut self) -> Result<WatchNext, String> {
        if let Some(reason) = self.failure.take() {
            return Err(reason);
        }
        if let Some(event) = self.queued.pop_front() {
            return Ok(WatchNext::Event(event));
        }
        if self.closed {
            return Ok(WatchNext::Done);
        }
        Ok(WatchNext::Pending)
    }

    /// AsyncIterator.return: close and settle done.
    pub fn return_done(&mut self) -> WatchNext {
        self.close();
        WatchNext::Done
    }

    /// AsyncIterator.throw: close, then forward the caller's exact reason.
    pub fn throw_reason(&mut self, reason: impl Into<String>) -> String {
        self.close();
        reason.into()
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }
}

/// Exact abort error shape used by the oracle's abort-error module.
pub fn abort_error(reason: Option<&str>) -> String {
    match reason {
        Some(reason) if !reason.is_empty() => format!("AbortError: {reason}"),
        _ => "AbortError: The operation was aborted".into(),
    }
}

/// Register one stat-poll listener in an explicit registry. Rust exposes the
/// registry owner rather than the oracle's module-global map, while preserving
/// resolved-path sharing and exact listener validation.
pub fn watch_file<'a>(
    registry: &'a mut StatWatcherRegistry,
    path: &str,
    options: WatchFileOptions,
    initial: Option<WatchStats>,
    listener_present: bool,
) -> Result<&'a mut StatWatcher, String> {
    if !listener_present {
        return Err(missing_listener_error().into());
    }
    Ok(registry.watch(path, options, initial))
}

/// Remove listeners through the explicit registry; `None` removes all.
pub fn unwatch_file(registry: &mut StatWatcherRegistry, path: &str, count: Option<usize>) -> bool {
    registry.unwatch(path, count)
}

/// Promise-watch facade pairing the callback watcher with its iterator state.
pub struct WatchAsync {
    watcher: FsWatcher,
    state: WatchAsyncState,
}

impl WatchAsync {
    pub fn watcher(&self) -> &FsWatcher {
        &self.watcher
    }

    pub fn state(&mut self) -> &mut WatchAsyncState {
        &mut self.state
    }

    /// Feed one VFS mutation into the watcher and queue a matching event.
    pub fn mutation(&mut self, mutation: &WatchMutation) {
        if let Some(event) = self.watcher.mutation(mutation) {
            self.state.push_event(event);
        }
    }

    pub fn next(&mut self) -> Result<WatchNext, String> {
        self.state.next()
    }

    pub fn close(&mut self) -> WatchNext {
        self.watcher.close();
        self.state.return_done()
    }
}

/// Construct the lazy async iterator face. Native integration starts mutation
/// feeding on first `next`; the state machine itself retains oracle ordering.
pub fn watch_async(
    path: PathArg,
    target_is_directory: bool,
    options: WatchOptions,
) -> Result<WatchAsync, String> {
    let watcher = watch(path, target_is_directory, options)?;
    Ok(WatchAsync {
        watcher,
        state: WatchAsyncState::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn watcher(target: &str, directory: bool, recursive: bool) -> FsWatcher {
        FsWatcher::new(
            target.into(),
            directory,
            WatchOptions {
                recursive: Some(recursive),
                ..WatchOptions::default()
            },
        )
    }

    #[test]
    fn matcher_and_filename_follow_node_worker_oracle() {
        let mut direct = watcher("/dsh/dir", true, false);
        let child = WatchMutation::Write {
            path: "/dsh/dir/package.json".into(),
            entry_changed: true,
        };
        let nested = WatchMutation::Write {
            path: "/dsh/dir/nested/package.json".into(),
            entry_changed: true,
        };
        assert!(direct.matches(&child));
        assert!(!direct.matches(&nested));
        assert_eq!(
            direct.mutation(&child),
            Some(WatchEvent {
                event_type: WatchEventType::Rename,
                filename: WatchFilename::Text("package.json".into()),
            })
        );

        let recursive = watcher("/dsh/dir", true, true);
        assert!(recursive.matches(&nested));
        assert_eq!(
            recursive.filename("/dsh/dir/nested/package.json"),
            WatchFilename::Text("nested/package.json".into())
        );
    }

    #[test]
    fn event_type_distinguishes_content_write_from_entry_change() {
        assert_eq!(
            FsWatcher::event_type(&WatchMutation::Write {
                path: "/x".into(),
                entry_changed: false,
            }),
            WatchEventType::Change
        );
        assert_eq!(
            FsWatcher::event_type(&WatchMutation::Write {
                path: "/x".into(),
                entry_changed: true,
            }),
            WatchEventType::Rename
        );
        assert_eq!(
            FsWatcher::event_type(&WatchMutation::Chmod { path: "/x".into() }),
            WatchEventType::Change
        );
        assert_eq!(
            FsWatcher::event_type(&WatchMutation::Remove { path: "/x".into() }),
            WatchEventType::Rename
        );
    }

    #[test]
    fn stat_watcher_reports_initial_missing_and_changes_once() {
        let mut watcher =
            StatWatcher::new("/dsh/missing".into(), WatchFileOptions::default(), None);
        assert!(watcher.pending);
        let appeared = WatchStats {
            size: 1,
            ino: 9,
            mtime_ms: 10.0,
            mode: 0o100644,
            is_file: true,
            is_directory: false,
        };
        let event = watcher
            .poll(appeared.clone(), true)
            .expect("initial missing event");
        assert_eq!(event.0, appeared);
        assert_eq!(event.1, WatchStats::missing());
        assert_eq!(watcher.poll(appeared.clone(), false), None);
        let changed = WatchStats {
            mtime_ms: 11.0,
            ..appeared
        };
        watcher.schedule();
        assert!(watcher.poll(changed, false).is_some());
    }
    #[test]
    fn watch_async_state_matches_iterator_ordering() {
        let mut state = WatchAsyncState::new();
        let event = WatchEvent {
            event_type: WatchEventType::Change,
            filename: WatchFilename::Text("x".into()),
        };
        state.push_event(event.clone());
        assert_eq!(state.next().unwrap(), WatchNext::Event(event));
        assert_eq!(state.next().unwrap(), WatchNext::Pending);
        state.settle_failure("boom");
        assert_eq!(state.next().unwrap_err(), "boom");
        assert_eq!(state.next().unwrap(), WatchNext::Done);
        assert!(state.is_closed());
    }
}
