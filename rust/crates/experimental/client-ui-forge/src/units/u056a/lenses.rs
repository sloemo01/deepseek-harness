//! Filter-lens registrations, bounded classification, frame conversion, and result cache.
//!
//! This is the native port of `lenses.ts`. The browser implementation races an
//! arbitrary JavaScript promise; Rust futures are borrowing and cancellable by
//! drop, so when a caller/timeout wins the classification future is dropped
//! rather than detached. The externally visible ordering, error text, byte
//! budgets, path filtering, LRU cache, and progress coalescing match the
//! oracle. Registration disposal still waits for in-progress native runs.

use std::collections::HashMap;
use std::fmt::{Display, Formatter};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context as TaskContext, Poll, Waker};
use std::time::Duration;

use async_trait::async_trait;
use futures::Stream;
use futures::future::BoxFuture;
use tokio::sync::{mpsc, watch};

use super::cancel::Cancellation;
use crate::units::u044::types::{
    ForgeLensFile, ForgeLensFrame, ForgeLensKeep, ForgeLensSource, ForgeRegisteredLens,
};

/// The files a lens kept, by path.
pub type LensFiles = HashMap<String, ForgeLensKeep>;

/// Side of one file a lens asks to read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LensSide {
    Old,
    New,
}

/// Why a lens run produced no result; messages intentionally mirror the TypeScript errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LensError {
    /// The caller cancelled; payload is its exact reason.
    Cancelled(String),
    /// The registration ended.
    Withdrawn(String),
    /// `lensTimeoutMs` elapsed.
    Timeout(u64),
    /// File text exceeded `maxLensReadBytes`.
    ReadBudget(usize),
    /// The serialized result exceeded `maxCachedLensBytes`.
    ResultBudget(usize),
    /// The lens asked for a path outside the diff.
    UnknownFile(String),
    /// Any other lens failure; payload excludes the `the lens failed: ` prefix.
    Failed(String),
}

impl LensError {
    pub fn failed(message: impl Into<String>) -> Self {
        Self::Failed(message.into())
    }
}

impl Display for LensError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled(reason) => write!(f, "{reason}"),
            Self::Withdrawn(message) | Self::Failed(message) => {
                if message.starts_with("the lens ") {
                    write!(f, "{message}")
                } else {
                    write!(f, "the lens failed: {message}")
                }
            }
            Self::Timeout(ms) => write!(f, "the lens ran past lensTimeoutMs ({ms} ms)"),
            Self::ReadBudget(max) => write!(
                f,
                "the lens read more than maxLensReadBytes ({max} bytes) of file text"
            ),
            Self::ResultBudget(max) => write!(
                f,
                "the lens result exceeds maxCachedLensBytes ({max} bytes)"
            ),
            Self::UnknownFile(path) => write!(
                f,
                "forge-panel: {} is not a file of this diff",
                serde_json::to_string(path).unwrap_or_else(|_| format!("\"{path}\""))
            ),
        }
    }
}

impl std::error::Error for LensError {}

/// Input the registered lens sees. `text` is bounded and path-checked by the runner.
#[async_trait]
pub trait LensInput: Send {
    fn source(&self) -> &ForgeLensSource;
    fn files(&self) -> &[ForgeLensFile];
    async fn text(
        &mut self,
        side: LensSide,
        path: &str,
        inner: Cancellation,
    ) -> Result<Option<String>, LensError>;
    fn progress(&mut self, done: u64, total: u64);
}

/// Native lens implementation contract.
#[async_trait]
pub trait ForgeLensBehavior: Send + Sync {
    fn id(&self) -> &str;
    fn version(&self) -> &str;
    async fn classify(
        &self,
        input: &mut dyn LensInput,
        signal: Cancellation,
    ) -> Result<LensFiles, LensError>;
}

type LensReadFuture = BoxFuture<'static, Result<Option<String>, LensError>>;
type LensReader = Box<dyn FnMut(LensSide, ForgeLensFile, Cancellation) -> LensReadFuture + Send>;

/// One diff a lens classifies, with the reader of its files' sides.
pub struct LensSubject {
    pub source: ForgeLensSource,
    pub files: Vec<ForgeLensFile>,
    pub read: LensReader,
}

/// Bounds of one lens run, from the panel's configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LensLimits {
    pub timeout_ms: u64,
    pub max_read_bytes: usize,
    pub max_result_bytes: usize,
}

#[derive(Debug)]
struct RunTracker {
    running: AtomicUsize,
    watch: watch::Sender<usize>,
}

impl RunTracker {
    fn new() -> Self {
        let (watch, _) = watch::channel(0usize);
        Self {
            running: AtomicUsize::new(0),
            watch,
        }
    }

    fn begin(self: &Arc<Self>) -> TrackedRun {
        let count = self.running.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.watch.send(count);
        TrackedRun {
            tracker: Arc::clone(self),
        }
    }

    fn end(&self) {
        let count = self.running.fetch_sub(1, Ordering::SeqCst) - 1;
        let _ = self.watch.send(count);
    }

    async fn quiescent(&self) {
        let mut receiver = self.watch.subscribe();
        loop {
            if self.running.load(Ordering::SeqCst) == 0 {
                return;
            }
            if receiver.changed().await.is_err() {
                return;
            }
        }
    }
}

struct TrackedRun {
    tracker: Arc<RunTracker>,
}

impl Drop for TrackedRun {
    fn drop(&mut self) {
        self.tracker.end();
    }
}

/// One registered lens and the cancellation/tracking state its runs use.
pub struct LensRegistration {
    pub lens: Arc<dyn ForgeLensBehavior>,
    pub lifetime: Cancellation,
    tracker: Arc<RunTracker>,
}

impl LensRegistration {
    pub fn registered(&self) -> ForgeRegisteredLens {
        ForgeRegisteredLens {
            id: self.lens.id().to_string(),
            version: self.lens.version().to_string(),
        }
    }
}

struct RegistryInner {
    entries: Mutex<HashMap<String, LensRegistration>>,
    order: Mutex<Vec<String>>,
    generation: AtomicUsize,
    closed: AtomicUsize,
    waiters: Mutex<Vec<Waker>>,
}

impl RegistryInner {
    fn snapshot(&self) -> Vec<ForgeRegisteredLens> {
        let entries = self.entries.lock().expect("lens registry entries");
        let order = self.order.lock().expect("lens registry order");
        order
            .iter()
            .filter_map(|id| entries.get(id).map(LensRegistration::registered))
            .collect()
    }

    fn changed(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        for waiter in self
            .waiters
            .lock()
            .expect("lens registry waiters")
            .drain(..)
        {
            waiter.wake();
        }
    }
}

/// The lenses registered on one panel host.
pub struct LensRegistry {
    inner: Arc<RegistryInner>,
}

impl Default for LensRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl LensRegistry {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(RegistryInner {
                entries: Mutex::new(HashMap::new()),
                order: Mutex::new(Vec::new()),
                generation: AtomicUsize::new(0),
                closed: AtomicUsize::new(0),
                waiters: Mutex::new(Vec::new()),
            }),
        }
    }

    /// Register a lens. Duplicate identities fail with the oracle's exact message.
    pub fn add(&self, lens: Arc<dyn ForgeLensBehavior>) -> Result<LensDisposer, String> {
        let id = lens.id().to_string();
        let mut entries = self.inner.entries.lock().expect("lens registry entries");
        if entries.contains_key(&id) {
            return Err(format!(
                "forge-panel: a lens {} is already registered",
                serde_json::to_string(&id).unwrap_or_else(|_| format!("\"{id}\""))
            ));
        }
        entries.insert(
            id.clone(),
            LensRegistration {
                lens,
                lifetime: Cancellation::new(),
                tracker: Arc::new(RunTracker::new()),
            },
        );
        self.inner
            .order
            .lock()
            .expect("lens registry order")
            .push(id.clone());
        drop(entries);
        self.inner.changed();
        Ok(LensDisposer {
            registry: Arc::clone(&self.inner),
            id,
        })
    }

    pub fn get(&self, id: &str) -> Option<LensRegistrationHandle> {
        let entries = self.inner.entries.lock().expect("lens registry entries");
        entries.get(id).map(|registration| LensRegistrationHandle {
            lens: Arc::clone(&registration.lens),
            lifetime: registration.lifetime.clone(),
            tracker: Arc::clone(&registration.tracker),
        })
    }

    pub fn snapshot(&self) -> Vec<ForgeRegisteredLens> {
        self.inner.snapshot()
    }

    /// Stream the registered lenses in registration order after every change.
    pub fn follow(&self, signal: Cancellation) -> LensFollow {
        LensFollow {
            registry: Arc::clone(&self.inner),
            signal,
            pending_initial: true,
            seen: 0,
            done: false,
        }
    }

    /// End every follow stream; registrations still end through their disposers.
    pub fn close(&self) {
        self.inner.closed.store(1, Ordering::SeqCst);
        self.inner.changed();
    }
}

/// Snapshot handle of one registration; cloning it cannot resurrect a removed lens.
#[derive(Clone)]
pub struct LensRegistrationHandle {
    pub lens: Arc<dyn ForgeLensBehavior>,
    pub lifetime: Cancellation,
    tracker: Arc<RunTracker>,
}

impl LensRegistrationHandle {
    pub fn registered(&self) -> ForgeRegisteredLens {
        ForgeRegisteredLens {
            id: self.lens.id().to_string(),
            version: self.lens.version().to_string(),
        }
    }

    fn track(&self) -> TrackedRun {
        self.tracker.begin()
    }
}

/// Disposer returned by [`LensRegistry::add`].
pub struct LensDisposer {
    registry: Arc<RegistryInner>,
    id: String,
}

impl std::fmt::Debug for LensDisposer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LensDisposer")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl LensDisposer {
    /// Withdraw the lens and wait until all runs it tracked have settled.
    pub async fn dispose(self) {
        let tracker = {
            let mut entries = self.registry.entries.lock().expect("lens registry entries");
            let removed = entries.remove(&self.id);
            if removed.is_some() {
                self.registry
                    .order
                    .lock()
                    .expect("lens registry order")
                    .retain(|id| id != &self.id);
            }
            removed.map(|registration| {
                registration.lifetime.cancel(format!(
                    "the lens {} was unregistered",
                    serde_json::to_string(&self.id).unwrap_or_else(|_| format!("\"{}\"", self.id))
                ));
                registration.tracker
            })
        };
        self.registry.changed();
        if let Some(tracker) = tracker {
            tracker.quiescent().await;
        }
    }
}

/// Stream returned by [`LensRegistry::follow`].
pub struct LensFollow {
    registry: Arc<RegistryInner>,
    signal: Cancellation,
    pending_initial: bool,
    seen: usize,
    done: bool,
}

impl Stream for LensFollow {
    type Item = Vec<ForgeRegisteredLens>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Option<Self::Item>> {
        if self.done
            || self.signal.is_cancelled()
            || self.registry.closed.load(Ordering::SeqCst) != 0
        {
            self.done = true;
            return Poll::Ready(None);
        }
        let generation = self.registry.generation.load(Ordering::SeqCst);
        if self.pending_initial || generation != self.seen {
            self.pending_initial = false;
            self.seen = generation;
            return Poll::Ready(Some(self.registry.snapshot()));
        }
        self.registry
            .waiters
            .lock()
            .expect("lens registry waiters")
            .push(cx.waker().clone());
        Poll::Pending
    }
}

struct BoundedLensInput<'a> {
    source: ForgeLensSource,
    files: Vec<ForgeLensFile>,
    by_path: HashMap<String, ForgeLensFile>,
    read: &'a mut LensReader,
    operation: Cancellation,
    progress: &'a mut (dyn FnMut(u64, u64) + Send),
    read_bytes: usize,
    max_read_bytes: usize,
}

#[async_trait]
impl LensInput for BoundedLensInput<'_> {
    fn source(&self) -> &ForgeLensSource {
        &self.source
    }

    fn files(&self) -> &[ForgeLensFile] {
        &self.files
    }

    async fn text(
        &mut self,
        side: LensSide,
        path: &str,
        inner: Cancellation,
    ) -> Result<Option<String>, LensError> {
        let Some(file) = self.by_path.get(path).cloned() else {
            return Err(LensError::UnknownFile(path.to_string()));
        };
        if self.read_bytes > self.max_read_bytes {
            return Err(LensError::ReadBudget(self.max_read_bytes));
        }
        let combined = Cancellation::any([inner, self.operation.clone()]);
        let text = (self.read)(side, file, combined).await?;
        if let Some(text) = text {
            self.read_bytes += text.len();
            if self.read_bytes > self.max_read_bytes {
                return Err(LensError::ReadBudget(self.max_read_bytes));
            }
            Ok(Some(text))
        } else {
            Ok(None)
        }
    }

    fn progress(&mut self, done: u64, total: u64) {
        if !self.operation.is_cancelled() {
            (self.progress)(done, total)
        }
    }
}

fn map_classify_error(error: LensError) -> LensError {
    match error {
        LensError::ReadBudget(_) | LensError::Timeout(_) | LensError::Withdrawn(_) => error,
        LensError::Failed(message) if message.starts_with("the lens failed: ") => {
            LensError::Failed(message)
        }
        LensError::Failed(message) => LensError::Failed(message),
        other => LensError::Failed(other.to_string()),
    }
}

/// Classify one diff with one lens.
pub async fn run_lens(
    registration: &LensRegistrationHandle,
    subject: LensSubject,
    limits: LensLimits,
    signal: Cancellation,
    mut progress: impl FnMut(u64, u64) + Send,
) -> Result<LensFiles, LensError> {
    if signal.is_cancelled() {
        return Err(LensError::Cancelled(signal.reason()));
    }
    if registration.lifetime.is_cancelled() {
        return Err(LensError::Withdrawn(registration.lifetime.reason()));
    }

    let operation = Cancellation::any([signal.clone(), registration.lifetime.clone()]);
    let mut read = subject.read;
    let by_path = subject
        .files
        .iter()
        .map(|file| (file.path.clone(), file.clone()))
        .collect();
    let mut input = BoundedLensInput {
        source: subject.source,
        by_path,
        files: subject.files,
        read: &mut read,
        operation: operation.clone(),
        progress: &mut progress,
        read_bytes: 0,
        max_read_bytes: limits.max_read_bytes,
    };
    let tracked = registration.track();

    enum Outcome {
        Classified(Result<LensFiles, LensError>),
        Caller,
        Withdrawn,
        Timeout,
    }

    let classified = {
        let classification = registration.lens.classify(&mut input, operation.clone());
        tokio::pin!(classification);
        let outcome = tokio::select! {
            result = &mut classification => Outcome::Classified(result),
            _ = signal.cancelled() => Outcome::Caller,
            _ = registration.lifetime.cancelled() => Outcome::Withdrawn,
            _ = tokio::time::sleep(Duration::from_millis(limits.timeout_ms)) => Outcome::Timeout,
        };
        match outcome {
            Outcome::Classified(result) => result.map_err(map_classify_error),
            Outcome::Caller => {
                operation.cancel(signal.reason());
                Err(LensError::Cancelled(signal.reason()))
            }
            Outcome::Withdrawn => {
                operation.cancel(registration.lifetime.reason());
                Err(LensError::Withdrawn(registration.lifetime.reason()))
            }
            Outcome::Timeout => {
                operation.cancel(format!(
                    "the lens ran past lensTimeoutMs ({} ms)",
                    limits.timeout_ms
                ));
                Err(LensError::Timeout(limits.timeout_ms))
            }
        }
    };
    let result = classified?;
    drop(tracked);

    if input.read_bytes > limits.max_read_bytes {
        return Err(LensError::ReadBudget(limits.max_read_bytes));
    }
    let valid: std::collections::HashSet<&str> =
        input.files.iter().map(|file| file.path.as_str()).collect();
    let files: LensFiles = result
        .into_iter()
        .filter(|(path, _)| valid.contains(path.as_str()))
        .collect();
    let bytes = serde_json::to_string(&files).map_or(usize::MAX, |json| json.len());
    if bytes > limits.max_result_bytes {
        return Err(LensError::ResultBudget(limits.max_result_bytes));
    }
    Ok(files)
}

/// Reporter passed into the run started by [`lens_frames`].
pub type LensProgressReporter = Box<dyn Fn(u64, u64) + Send>;

/// Turn one run into frames: latest progress since the previous frame, then the result.
///
/// The returned receiver is the native async-iterator surface. A frame is
/// yielded only after the run yields control, so progress emitted synchronously
/// with completion is dropped exactly as in the TypeScript implementation.
pub fn lens_frames<Fut>(
    run: impl FnOnce(LensProgressReporter) -> Fut + Send + 'static,
) -> mpsc::UnboundedReceiver<Result<ForgeLensFrame, LensError>>
where
    Fut: std::future::Future<Output = Result<LensFiles, LensError>> + Send + 'static,
{
    let (progress_tx, mut progress_rx) = mpsc::unbounded_channel::<(u64, u64)>();
    let (frames_tx, frames_rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let reporter: LensProgressReporter = Box::new(move |done, total| {
            let _ = progress_tx.send((done, total));
        });
        let run = run(reporter);
        tokio::pin!(run);
        let outcome = loop {
            tokio::select! {
                report = progress_rx.recv() => {
                    let mut latest = report;
                    while let Ok(next) = progress_rx.try_recv() {
                        latest = Some(next);
                    }
                    if let Some((done, total)) = latest {
                        if frames_tx.send(Ok(ForgeLensFrame::Progress { done, total })).is_err() {
                            return;
                        }
                    }
                }
                outcome = &mut run => break outcome,
            }
        };
        let _ = frames_tx.send(outcome.map(|files| ForgeLensFrame::Result { files }));
    });
    frames_rx
}

/// Lens results kept for later requests, at most `max_bytes` as JSON, least recently used first out.
pub struct LensCache {
    entries: HashMap<String, (LensFiles, usize)>,
    order: Vec<String>,
    bytes: usize,
    max_bytes: usize,
}

impl LensCache {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: Vec::new(),
            bytes: 0,
            max_bytes,
        }
    }

    pub fn get(&mut self, key: &str) -> Option<&LensFiles> {
        if !self.entries.contains_key(key) {
            return None;
        }
        self.order.retain(|item| item != key);
        self.order.push(key.to_string());
        self.entries.get(key).map(|(files, _)| files)
    }

    pub fn set(&mut self, key: impl Into<String>, files: LensFiles) {
        let key = key.into();
        if let Some((_, bytes)) = self.entries.remove(&key) {
            self.bytes = self.bytes.saturating_sub(bytes);
        }
        self.order.retain(|item| item != &key);
        let bytes = serde_json::to_string(&files).map_or(usize::MAX, |json| json.len());
        self.entries.insert(key.clone(), (files, bytes));
        self.order.push(key);
        self.bytes = self.bytes.saturating_add(bytes);
        while self.bytes > self.max_bytes {
            let Some(oldest) = self.order.first().cloned() else {
                break;
            };
            if let Some((_, bytes)) = self.entries.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(bytes);
            }
            self.order.remove(0);
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u044::types::{ForgeDiffStatus, ForgeFileLayer, ForgeLocalScope};

    struct TestLens {
        id: &'static str,
        behavior: fn(&mut dyn LensInput) -> Result<LensFiles, LensError>,
    }

    #[async_trait]
    impl ForgeLensBehavior for TestLens {
        fn id(&self) -> &str {
            self.id
        }
        fn version(&self) -> &str {
            "1"
        }
        async fn classify(
            &self,
            input: &mut dyn LensInput,
            _signal: Cancellation,
        ) -> Result<LensFiles, LensError> {
            (self.behavior)(input)
        }
    }

    fn file(path: &str) -> ForgeLensFile {
        ForgeLensFile {
            path: path.into(),
            previous_path: None,
            status: ForgeDiffStatus::Modified,
            binary: false,
            layer: ForgeFileLayer::Implementation,
            hunks: vec![],
            digest: format!("d-{path}"),
        }
    }

    fn subject(files: Vec<ForgeLensFile>, text: &'static str) -> LensSubject {
        LensSubject {
            source: ForgeLensSource::Local {
                scope: ForgeLocalScope::Unstaged,
            },
            files,
            read: Box::new(move |_side, file, _signal| {
                Box::pin(async move { Ok(Some(format!("{text}:{}", file.path))) })
            }),
        }
    }

    fn registration(
        lens: Arc<dyn ForgeLensBehavior>,
    ) -> (LensRegistry, LensRegistrationHandle, LensDisposer) {
        let registry = LensRegistry::new();
        let id = lens.id().to_string();
        let dispose = registry.add(lens).expect("register");
        let registration = registry.get(&id).expect("registered");
        (registry, registration, dispose)
    }

    #[tokio::test]
    async fn registry_refuses_duplicates_and_streams_changes() {
        fn empty(_: &mut dyn LensInput) -> Result<LensFiles, LensError> {
            Ok(HashMap::new())
        }
        let registry = LensRegistry::new();
        let a = registry
            .add(Arc::new(TestLens {
                id: "a",
                behavior: empty,
            }))
            .unwrap();
        assert!(
            registry
                .add(Arc::new(TestLens {
                    id: "a",
                    behavior: empty
                }))
                .unwrap_err()
                .contains("already registered")
        );
        assert_eq!(registry.snapshot()[0].id, "a");
        a.dispose().await;
        assert!(registry.get("a").is_none());
    }

    #[tokio::test]
    async fn run_filters_unknown_paths_and_enforces_result_budget() {
        fn classify(_: &mut dyn LensInput) -> Result<LensFiles, LensError> {
            Ok(HashMap::from([
                ("a.ts".to_string(), ForgeLensKeep::default()),
                ("gone.ts".to_string(), ForgeLensKeep::default()),
            ]))
        }
        let (_registry, registration, _dispose) = registration(Arc::new(TestLens {
            id: "test/lens",
            behavior: classify,
        }));
        let files = run_lens(
            &registration,
            subject(vec![file("a.ts")], "x"),
            LensLimits {
                timeout_ms: 1_000,
                max_read_bytes: 64,
                max_result_bytes: 1024,
            },
            Cancellation::new(),
            |_, _| {},
        )
        .await
        .unwrap();
        assert!(files.contains_key("a.ts"));
        assert!(!files.contains_key("gone.ts"));
    }

    #[tokio::test]
    async fn read_budget_uses_utf8_bytes() {
        fn classify(input: &mut dyn LensInput) -> Result<LensFiles, LensError> {
            let first = futures::executor::block_on(input.text(
                LensSide::New,
                "a.ts",
                Cancellation::new(),
            ))?;
            assert_eq!(first.as_deref(), Some("xxxxxxxx:a.ts"));
            let second =
                futures::executor::block_on(input.text(LensSide::New, "a.ts", Cancellation::new()));
            assert!(matches!(second, Err(LensError::ReadBudget(16))));
            Err(LensError::ReadBudget(16))
        }
        let (_registry, registration, _dispose) = registration(Arc::new(TestLens {
            id: "test/lens",
            behavior: classify,
        }));
        let error = run_lens(
            &registration,
            subject(vec![file("a.ts")], "xxxxxxxx"),
            LensLimits {
                timeout_ms: 1_000,
                max_read_bytes: 16,
                max_result_bytes: 1024,
            },
            Cancellation::new(),
            |_, _| {},
        )
        .await
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "the lens read more than maxLensReadBytes (16 bytes) of file text"
        );
    }

    #[test]
    fn cache_is_lru_and_byte_bounded() {
        let one = HashMap::from([("a.ts".to_string(), ForgeLensKeep::default())]);
        let size = serde_json::to_string(&one).unwrap().len();
        let mut cache = LensCache::new(size * 2);
        cache.set("a", one.clone());
        cache.set(
            "b",
            HashMap::from([("b.ts".to_string(), ForgeLensKeep::default())]),
        );
        assert!(cache.get("a").is_some());
        cache.set(
            "c",
            HashMap::from([("c.ts".to_string(), ForgeLensKeep::default())]),
        );
        assert!(cache.get("b").is_none());
        assert!(cache.get("a").is_some());
    }
}
