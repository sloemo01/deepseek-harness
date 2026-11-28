//! JSONL session storage runtime: per-handle mutation serialization, routed
//! live write-behind buffering, and in-process writer bookkeeping.
//!
//! Ports `storage.ts`. Rust represents the TypeScript promise chain with a
//! Tokio mutation mutex and represents close completion with explicit watcher
//! channels; externally visible ordering, durability, buffering, monotonic
//! reads, closed-handle precedence, and ownership bookkeeping are retained.

use super::cancellation::CancellationToken;
use async_trait::async_trait;
use dsh_core::events::EventEnvelope;
use dsh_core::ids::{MAX_SAFE_INTEGER, SessionId, SessionLogOffset};
use dsh_core::session_header::{SessionHeader, SessionSeedEventState};
use dsh_session_session_persistence::units::u034c::materialize_append_batch;
use dsh_session_session_persistence::{
    SessionAccess, SessionHandle, SessionHandleReadResult, SessionPersistenceError,
    SessionPersistenceRevision, assert_contiguous,
};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use super::lease::SessionWriteLease;

/// Maximum intentional wait before a routed live session batch starts writing.
pub const LIVE_WRITE_BATCH_MAX_DELAY_MS: u64 = 200;

/// Boxed close completion used by the backend tracker.
pub type CloseCompletion =
    Pin<Box<dyn Future<Output = Result<(), SessionPersistenceError>> + Send + 'static>>;

/// Cancellation options accepted by the oracle's read/append/flush methods.
#[derive(Debug, Clone, Default)]
pub struct JsonlOperationOptions {
    pub signal: Option<CancellationToken>,
}

impl JsonlOperationOptions {
    pub fn throw_if_aborted(&self) -> Result<(), SessionPersistenceError> {
        if self
            .signal
            .as_ref()
            .is_some_and(CancellationToken::is_cancelled)
        {
            return Err(SessionPersistenceError::InvalidArgument(
                "operation cancelled".into(),
            ));
        }
        Ok(())
    }
}

/// The file-storage primitives the handle drives on its owning service.
#[async_trait]
pub trait JsonlHandleStorage: Send + Sync {
    /// Append encoded lines; `is_materialized` selects create-vs-extend publication.
    async fn persist_batch(
        &self,
        header: &SessionHeader,
        events: &[EventEnvelope],
        is_materialized: bool,
        inherited_event_count: SessionLogOffset,
    ) -> Result<(), SessionPersistenceError>;

    /// Materialize the header-only artifact for an explicitly flushed empty session.
    async fn persist_header(
        &self,
        header: &SessionHeader,
        inherited_event_count: SessionLogOffset,
    ) -> Result<(), SessionPersistenceError>;

    /// Truncate a torn physical tail before the first new append lands.
    async fn truncate_torn_tail(
        &self,
        header: &SessionHeader,
        truncate_to: usize,
    ) -> Result<(), SessionPersistenceError>;

    /// Resolve the current-generation artifact path, or `None` when absent.
    async fn resolve_current_log(
        &self,
        id: &SessionId,
    ) -> Result<Option<String>, SessionPersistenceError>;

    /// Read and validate the stored log at `path`.
    async fn read_stored_log(
        &self,
        path: &str,
        expected_id: &SessionId,
    ) -> Result<SessionHandleReadResult, SessionPersistenceError>;

    /// Whether the id is still a created-but-unmaterialized session here.
    fn has_pending_session(&self, id: &SessionId) -> bool;

    /// Acquire the session's cross-process write lock in its artifact directory.
    async fn acquire_write_lease(
        &self,
        header: &SessionHeader,
    ) -> Result<SessionWriteLease, SessionPersistenceError>;

    /// Drop the handle's bookkeeping on close.
    fn release_handle(&self, handle: &JsonlSessionHandle, materialized: bool);
}

/// Mutable per-handle log state; a write handle is its session's single mutator.
#[derive(Debug, Clone)]
pub struct StorageHandleState {
    /// The stored next-seq (the logical end this handle knows).
    pub cursor: u64,
    /// Whether the session has a durable artifact yet.
    pub materialized: bool,
    /// Torn-tail truncation point, consumed by the first new append.
    pub torn_truncate_to: Option<usize>,
    /// Complete events recovered from the torn final frame; the first mutation rewrites them durably.
    pub recovered_tail: Option<Vec<EventEnvelope>>,
    /// Exact fork-inherited prefix length stored with the log; `0` when unseeded.
    pub inherited_event_count: SessionLogOffset,
    /// The validated stored prefix from a write open, served to reads until the first append.
    pub primed: Option<SessionHandleReadResult>,
}

impl StorageHandleState {
    pub fn new(inherited_event_count: SessionLogOffset) -> Self {
        Self {
            cursor: 0,
            materialized: false,
            torn_truncate_to: None,
            recovered_tail: None,
            inherited_event_count,
            primed: None,
        }
    }
}

fn slice_events(events: &[EventEnvelope], offset: u64, length: u64) -> Vec<EventEnvelope> {
    let Ok(start) = usize::try_from(offset) else {
        return Vec::new();
    };
    if start >= events.len() {
        return Vec::new();
    }
    let available = events.len() - start;
    let take = usize::try_from(length.min(available as u64)).unwrap_or(available);
    events[start..start + take].to_vec()
}

fn invalid_read_argument(kind: &str, value: u64) -> SessionPersistenceError {
    SessionPersistenceError::InvalidArgument(format!(
        "read {kind} must be a non-negative safe integer, got {value}"
    ))
}

#[derive(Default)]
struct CloseState {
    closing: bool,
    closed: bool,
    failure: Option<String>,
    waiters: Vec<tokio::sync::oneshot::Sender<Result<(), String>>>,
}

enum CloseStart {
    Run,
    Wait(tokio::sync::oneshot::Receiver<Result<(), String>>),
}

fn close_error(session_id: &SessionId, message: impl Into<String>) -> SessionPersistenceError {
    SessionPersistenceError::storage(
        "SESSION_STORAGE_CLOSE",
        format!("session \"{session_id}\": {}", message.into()),
    )
}

/// The JSONL session handle. Mutations serialize on a per-handle mutex;
/// reads re-scan the artifact on demand and never observe a shorter log than a
/// prior read on this handle. Routed live events buffer in a bounded window
/// and drain through the same mutation serialization as explicit appends.
pub struct JsonlSessionHandle {
    storage: Arc<dyn JsonlHandleStorage>,
    id: SessionId,
    header: SessionHeader,
    access: SessionAccess,
    state: Mutex<StorageHandleState>,
    lease: tokio::sync::Mutex<Option<SessionWriteLease>>,
    mutation_lock: tokio::sync::Mutex<()>,
    drain_lock: tokio::sync::Mutex<()>,
    close_state: Mutex<CloseState>,
    observed_length: Mutex<u64>,
    buffered: Mutex<Vec<EventEnvelope>>,
    batch_timer: Mutex<Option<tokio::task::JoinHandle<()>>>,
    drain_paused: Mutex<bool>,
    self_weak: OnceLock<Weak<Self>>,
}

impl std::fmt::Debug for JsonlSessionHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsonlSessionHandle")
            .field("id", &self.id)
            .field("access", &self.access)
            .finish_non_exhaustive()
    }
}

impl JsonlSessionHandle {
    /// Construct one handle. The return is shared because live-batch timers and
    /// backend teardown both retain the same object lifecycle as the oracle.
    pub fn new(
        storage: Arc<dyn JsonlHandleStorage>,
        id: SessionId,
        header: SessionHeader,
        access: SessionAccess,
        state: StorageHandleState,
        lease: Option<SessionWriteLease>,
    ) -> Arc<Self> {
        let handle = Arc::new(Self {
            storage,
            id,
            header,
            access,
            state: Mutex::new(state),
            lease: tokio::sync::Mutex::new(lease),
            mutation_lock: tokio::sync::Mutex::new(()),
            drain_lock: tokio::sync::Mutex::new(()),
            close_state: Mutex::new(CloseState::default()),
            observed_length: Mutex::new(0),
            buffered: Mutex::new(Vec::new()),
            batch_timer: Mutex::new(None),
            drain_paused: Mutex::new(false),
            self_weak: OnceLock::new(),
        });
        let _ = handle.self_weak.set(Arc::downgrade(&handle));
        handle
    }

    /// Exact fork-inherited prefix length stored with this session's log.
    pub fn inherited_event_count(&self) -> SessionLogOffset {
        self.state
            .lock()
            .expect("jsonl handle state poisoned")
            .inherited_event_count
    }

    pub fn id(&self) -> &SessionId {
        &self.id
    }

    pub fn header(&self) -> &SessionHeader {
        &self.header
    }

    pub fn access(&self) -> SessionAccess {
        self.access
    }

    /// Completion of an already-started close, including its final durability drain.
    pub fn close_completion(&self) -> Option<CloseCompletion> {
        let mut state = self.close_state.lock().expect("jsonl close state poisoned");
        if !state.closing && !state.closed {
            return None;
        }
        if state.closed {
            let failure = state.failure.clone();
            return Some(Box::pin(async move {
                match failure {
                    Some(message) => Err(SessionPersistenceError::storage(
                        "SESSION_STORAGE_CLOSE",
                        message,
                    )),
                    None => Ok(()),
                }
            }));
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        state.waiters.push(tx);
        let id = self.id.clone();
        Some(Box::pin(async move {
            match rx.await {
                Ok(Ok(())) => Ok(()),
                Ok(Err(message)) => Err(SessionPersistenceError::storage(
                    "SESSION_STORAGE_CLOSE",
                    message,
                )),
                Err(_) => Err(close_error(&id, "close completion waiter was dropped")),
            }
        }))
    }

    fn assert_open(&self, operation: &'static str) -> Result<(), SessionPersistenceError> {
        let state = self.close_state.lock().expect("jsonl close state poisoned");
        if state.closing || state.closed {
            return Err(SessionPersistenceError::HandleClosed {
                session_id: self.id.clone(),
                operation,
            });
        }
        Ok(())
    }

    fn check_signal(signal: Option<&CancellationToken>) -> Result<(), SessionPersistenceError> {
        if signal.is_some_and(CancellationToken::is_cancelled) {
            return Err(SessionPersistenceError::InvalidArgument(
                "operation cancelled".into(),
            ));
        }
        Ok(())
    }

    /// Read a slice of the valid contiguous logical log with optional cancellation.
    pub async fn read_with_options(
        &self,
        offset: u64,
        length: Option<u64>,
        signal: Option<&CancellationToken>,
    ) -> Result<SessionHandleReadResult, SessionPersistenceError> {
        // Closed-handle refusal precedes argument validation.
        self.assert_open("read")?;
        if offset > MAX_SAFE_INTEGER {
            return Err(invalid_read_argument("offset", offset));
        }
        let length = length.unwrap_or(MAX_SAFE_INTEGER);
        if length > MAX_SAFE_INTEGER {
            return Err(invalid_read_argument("length", length));
        }
        Self::check_signal(signal)?;

        let primed = self
            .state
            .lock()
            .expect("jsonl handle state poisoned")
            .primed
            .clone();
        if let Some(primed) = primed {
            if self.access == SessionAccess::Write {
                return Ok(self.read_primed(&primed, offset, length));
            }
            let current_path = self.storage.resolve_current_log(&self.id).await?;
            if current_path.is_none() {
                return Ok(self.read_primed(&primed, offset, length));
            }
            self.state
                .lock()
                .expect("jsonl handle state poisoned")
                .primed = None;
            return self
                .read_current(
                    &current_path.expect("checked above"),
                    offset,
                    length,
                    signal,
                )
                .await;
        }

        if self.access == SessionAccess::Write
            && !self
                .state
                .lock()
                .expect("jsonl handle state poisoned")
                .materialized
        {
            return Ok(SessionHandleReadResult {
                event_state: SessionSeedEventState::Detached,
                events: Vec::new(),
            });
        }

        if let Some(current_path) = self.storage.resolve_current_log(&self.id).await? {
            self.read_current(&current_path, offset, length, signal)
                .await
        } else if self.storage.has_pending_session(&self.id) {
            Ok(SessionHandleReadResult {
                event_state: SessionSeedEventState::Detached,
                events: Vec::new(),
            })
        } else {
            Err(SessionPersistenceError::NotFound {
                session_id: self.id.clone(),
            })
        }
    }

    fn read_primed(
        &self,
        source: &SessionHandleReadResult,
        offset: u64,
        length: u64,
    ) -> SessionHandleReadResult {
        let mut observed = self
            .observed_length
            .lock()
            .expect("jsonl observed length poisoned");
        *observed = (*observed).max(source.events.len() as u64);
        SessionHandleReadResult {
            event_state: source.event_state,
            events: slice_events(&source.events, offset, length),
        }
    }

    async fn read_current(
        &self,
        path: &str,
        offset: u64,
        length: u64,
        signal: Option<&CancellationToken>,
    ) -> Result<SessionHandleReadResult, SessionPersistenceError> {
        Self::check_signal(signal)?;
        let source = self.storage.read_stored_log(path, &self.id).await?;
        let mut observed = self
            .observed_length
            .lock()
            .expect("jsonl observed length poisoned");
        if (source.events.len() as u64) < *observed {
            return Err(SessionPersistenceError::corruption(format!(
                "session \"{}\": stored log shrank below a previously observed prefix ({} < {})",
                self.id,
                source.events.len(),
                *observed
            )));
        }
        *observed = source.events.len() as u64;
        drop(observed);
        Ok(SessionHandleReadResult {
            event_state: source.event_state,
            events: slice_events(&source.events, offset, length),
        })
    }

    /// Durably append a contiguous batch with optional cancellation.
    pub async fn append_with_options(
        &self,
        events: &[EventEnvelope],
        signal: Option<&CancellationToken>,
    ) -> Result<(), SessionPersistenceError> {
        self.assert_open("append")?;
        // Validate and deep-snapshot before queueing, so the checked value is
        // exactly the value persisted.
        let batch = materialize_append_batch(events)?;
        let _guard = self.mutation_lock.lock().await;
        self.assert_open("append")?;
        Self::check_signal(signal)?;
        self.persist_contiguous_locked(&batch).await
    }

    /// Durability barrier; materializes the artifact when nothing has been appended yet.
    pub async fn flush_with_options(
        &self,
        signal: Option<&CancellationToken>,
    ) -> Result<(), SessionPersistenceError> {
        self.assert_open("flush")?;
        let _guard = self.mutation_lock.lock().await;
        self.assert_open("flush")?;
        Self::check_signal(signal)?;
        if self.access != SessionAccess::Write {
            return Err(SessionPersistenceError::ReadOnly {
                session_id: self.id.clone(),
                operation: "flush",
            });
        }
        if self
            .state
            .lock()
            .expect("jsonl handle state poisoned")
            .materialized
        {
            return Ok(());
        }
        self.ensure_lease().await?;
        self.storage
            .persist_header(&self.header, self.inherited_event_count())
            .await?;
        self.state
            .lock()
            .expect("jsonl handle state poisoned")
            .materialized = true;
        Ok(())
    }

    /// Buffer one published live session event and arm the bounded batching window.
    pub fn enqueue_live(
        self: &Arc<Self>,
        event: EventEnvelope,
        report_background_failure: Arc<dyn Fn(SessionPersistenceError) + Send + Sync>,
    ) {
        self.buffered
            .lock()
            .expect("jsonl live buffer poisoned")
            .push(event);
        if self
            .batch_timer
            .lock()
            .expect("jsonl batch timer poisoned")
            .is_some()
            || *self
                .drain_paused
                .lock()
                .expect("jsonl drain state poisoned")
        {
            return;
        }
        let weak = self
            .self_weak
            .get()
            .cloned()
            .unwrap_or_else(|| Arc::downgrade(self));
        let reporter = report_background_failure;
        let join = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(LIVE_WRITE_BATCH_MAX_DELAY_MS)).await;
            let Some(handle) = weak.upgrade() else { return };
            // The timer's deadline has arrived before the drain starts; clear
            // the slot first so drain does not abort its own task.
            let _ = handle
                .batch_timer
                .lock()
                .expect("jsonl batch timer poisoned")
                .take();
            if let Err(error) = handle.drain_live().await {
                reporter(error);
            }
        });
        *self.batch_timer.lock().expect("jsonl batch timer poisoned") = Some(join);
    }

    /// Durably drain the routed live buffer through the mutation serializer.
    /// Concurrent callers serialize behind the same drain; a failure retains
    /// the batch in order so a later flush can retry loudly.
    pub async fn drain_live(&self) -> Result<(), SessionPersistenceError> {
        let _drain = self.drain_lock.lock().await;
        self.drain_buffered().await
    }

    async fn drain_buffered(&self) -> Result<(), SessionPersistenceError> {
        if let Some(timer) = self
            .batch_timer
            .lock()
            .expect("jsonl batch timer poisoned")
            .take()
        {
            timer.abort();
        }
        *self
            .drain_paused
            .lock()
            .expect("jsonl drain state poisoned") = false;
        loop {
            if self
                .buffered
                .lock()
                .expect("jsonl live buffer poisoned")
                .is_empty()
            {
                return Ok(());
            }
            let _mutation = self.mutation_lock.lock().await;
            let batch =
                std::mem::take(&mut *self.buffered.lock().expect("jsonl live buffer poisoned"));
            if batch.is_empty() {
                continue;
            }
            let materialized = materialize_append_batch(&batch)?;
            match self.persist_contiguous_locked(&materialized).await {
                Ok(()) => {}
                Err(error) => {
                    let mut buffered = self.buffered.lock().expect("jsonl live buffer poisoned");
                    let mut restored = batch;
                    restored.extend(std::mem::take(&mut *buffered));
                    *buffered = restored;
                    drop(buffered);
                    *self
                        .drain_paused
                        .lock()
                        .expect("jsonl drain state poisoned") = true;
                    return Err(error);
                }
            }
        }
    }

    async fn ensure_lease(&self) -> Result<(), SessionPersistenceError> {
        let mut lease = self.lease.lock().await;
        if lease.is_none() {
            *lease = Some(self.storage.acquire_write_lease(&self.header).await?);
        }
        Ok(())
    }

    /// Shared durable-append body: contiguity, ownership, torn-tail repair,
    /// storage write, and state advance. The caller must hold `mutation_lock`.
    async fn persist_contiguous_locked(
        &self,
        batch: &[EventEnvelope],
    ) -> Result<(), SessionPersistenceError> {
        if self.access != SessionAccess::Write {
            return Err(SessionPersistenceError::ReadOnly {
                session_id: self.id.clone(),
                operation: "append",
            });
        }
        if batch.is_empty() {
            return Ok(());
        }
        self.ensure_lease().await?;
        let (cursor, inherited, torn, recovered, materialized) = {
            let state = self.state.lock().expect("jsonl handle state poisoned");
            (
                state.cursor,
                state.inherited_event_count,
                state.torn_truncate_to,
                state.recovered_tail.clone(),
                state.materialized,
            )
        };
        let cursor_offset = SessionLogOffset::try_from(cursor).map_err(|_| {
            SessionPersistenceError::InvalidArgument("session cursor exceeds safe integer".into())
        })?;
        assert_contiguous(&self.id, batch, cursor_offset)?;

        // Commit torn-tail repair first, clearing each step's state only once
        // it lands so a failed step retries on the next mutation.
        if let Some(truncate_to) = torn {
            self.storage
                .truncate_torn_tail(&self.header, truncate_to)
                .await?;
            self.state
                .lock()
                .expect("jsonl handle state poisoned")
                .torn_truncate_to = None;
        }
        if let Some(recovered_tail) = recovered {
            if !recovered_tail.is_empty() {
                self.storage
                    .persist_batch(&self.header, &recovered_tail, materialized, inherited)
                    .await?;
            }
            self.state
                .lock()
                .expect("jsonl handle state poisoned")
                .recovered_tail = None;
        }
        self.storage
            .persist_batch(&self.header, batch, materialized, inherited)
            .await?;
        {
            let mut state = self.state.lock().expect("jsonl handle state poisoned");
            state.materialized = true;
            state.cursor += batch.len() as u64;
            state.primed = None;
            *self
                .observed_length
                .lock()
                .expect("jsonl observed length poisoned") = state.cursor;
        }
        Ok(())
    }

    fn begin_close(&self) -> CloseStart {
        let mut state = self.close_state.lock().expect("jsonl close state poisoned");
        if !state.closing && !state.closed {
            state.closing = true;
            return CloseStart::Run;
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        if state.closed {
            let _ = tx.send(match &state.failure {
                Some(message) => Err(message.clone()),
                None => Ok(()),
            });
        } else {
            state.waiters.push(tx);
        }
        CloseStart::Wait(rx)
    }

    async fn close_body(&self) -> Result<(), SessionPersistenceError> {
        let mut drain_failure = None;
        // Producers on other tasks may still publish while close waits for
        // in-flight mutations, so drain until a full pass leaves the buffer empty.
        loop {
            match self.drain_live().await {
                Ok(()) => {
                    if self
                        .buffered
                        .lock()
                        .expect("jsonl live buffer poisoned")
                        .is_empty()
                    {
                        break;
                    }
                }
                Err(error) => {
                    drain_failure = Some(error);
                    break;
                }
            }
        }

        let materialized = self
            .state
            .lock()
            .expect("jsonl handle state poisoned")
            .materialized;
        let release_result = {
            let lease = self.lease.lock().await.take();
            match lease {
                Some(lease) => lease.release().await,
                None => Ok(()),
            }
        };
        // Free the in-process claim no matter how lock release fares.
        self.storage.release_handle(self, materialized);

        match (drain_failure, release_result) {
            (Some(drain), Err(release)) => Err(SessionPersistenceError::storage(
                "SESSION_STORAGE_CLOSE",
                format!(
                    "session \"{}\": close failed to drain and to release its write lock: {drain}; {release}",
                    self.id
                ),
            )),
            (Some(drain), Ok(())) => Err(drain),
            (None, Err(release)) => Err(release),
            (None, Ok(())) => Ok(()),
        }
    }

    /// Release the handle. Idempotent and uncancellable; write handles first
    /// drain their routed live buffer through still-open storage.
    pub async fn close_handle(&self) -> Result<(), SessionPersistenceError> {
        match self.begin_close() {
            CloseStart::Wait(rx) => {
                return match rx.await {
                    Ok(Ok(())) => Ok(()),
                    Ok(Err(message)) => Err(SessionPersistenceError::storage(
                        "SESSION_STORAGE_CLOSE",
                        message,
                    )),
                    Err(_) => Err(close_error(&self.id, "close completion waiter was dropped")),
                };
            }
            CloseStart::Run => {}
        }

        let result = self.close_body().await;
        let failure = result.as_ref().err().map(ToString::to_string);
        let mut state = self.close_state.lock().expect("jsonl close state poisoned");
        state.closing = false;
        state.closed = true;
        state.failure = failure.clone();
        for waiter in state.waiters.drain(..) {
            let _ = waiter.send(match &failure {
                Some(message) => Err(message.clone()),
                None => Ok(()),
            });
        }
        result
    }
}

#[async_trait]
impl SessionHandle for JsonlSessionHandle {
    fn id(&self) -> &SessionId {
        self.id()
    }

    fn header(&self) -> &SessionHeader {
        self.header()
    }

    fn inherited_event_count(&self) -> SessionLogOffset {
        self.inherited_event_count()
    }

    fn access(&self) -> SessionAccess {
        self.access()
    }

    async fn read(
        &self,
        offset: u64,
        length: Option<usize>,
    ) -> Result<SessionHandleReadResult, SessionPersistenceError> {
        let length = length.map(|value| value as u64);
        self.read_with_options(offset, length, None).await
    }

    async fn append(&self, events: &[EventEnvelope]) -> Result<(), SessionPersistenceError> {
        self.append_with_options(events, None).await
    }

    async fn flush(&self) -> Result<(), SessionPersistenceError> {
        self.flush_with_options(None).await
    }

    async fn close(&self) -> Result<(), SessionPersistenceError> {
        self.close_handle().await
    }
}

/// One created-but-unmaterialized session tracked in this process only.
#[derive(Debug, Clone)]
pub struct PendingSession {
    pub header: SessionHeader,
    pub revision: SessionPersistenceRevision,
    /// Exact fork-inherited prefix length supplied at create.
    pub inherited_event_count: SessionLogOffset,
}

/// The JSONL backend's in-process bookkeeping: the single active writer per
/// session id, the open-handle set teardown closes, and created-but-
/// unmaterialized sessions this process can already observe.
pub struct JsonlBackendTracker {
    name: String,
    open_handles: Mutex<HashMap<usize, Arc<JsonlSessionHandle>>>,
    /// `None` marks a claim whose handle is still being constructed.
    writers: Mutex<HashMap<String, Option<Arc<JsonlSessionHandle>>>>,
    pending: Mutex<HashMap<String, PendingSession>>,
    counter: Mutex<u64>,
}

impl JsonlBackendTracker {
    /// @param name - backend label used in in-memory revision tokens and teardown errors.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            open_handles: Mutex::new(HashMap::new()),
            writers: Mutex::new(HashMap::new()),
            pending: Mutex::new(HashMap::new()),
            counter: Mutex::new(0),
        }
    }

    /// Claim write ownership and record the created session as pending.
    pub fn register_created(
        &self,
        header: SessionHeader,
        inherited_event_count: SessionLogOffset,
    ) -> Result<(), SessionPersistenceError> {
        let mut writers = self.writers.lock().expect("jsonl writers poisoned");
        if writers.contains_key(header.id.as_str()) {
            return Err(SessionPersistenceError::AlreadyExists {
                session_id: header.id,
            });
        }
        writers.insert(header.id.as_str().to_owned(), None);
        let mut counter = self.counter.lock().expect("jsonl tracker counter poisoned");
        *counter += 1;
        self.pending
            .lock()
            .expect("jsonl pending sessions poisoned")
            .insert(
                header.id.as_str().to_owned(),
                PendingSession {
                    header,
                    revision: SessionPersistenceRevision::from(format!(
                        "memory:{}:{}",
                        self.name, *counter
                    )),
                    inherited_event_count,
                },
            );
        Ok(())
    }

    /// Claim write ownership for an existing session.
    pub fn claim_write(&self, id: &SessionId) -> Result<(), SessionPersistenceError> {
        let mut writers = self.writers.lock().expect("jsonl writers poisoned");
        if writers.contains_key(id.as_str()) {
            return Err(SessionPersistenceError::AlreadyOwned {
                session_id: id.clone(),
            });
        }
        writers.insert(id.as_str().to_owned(), None);
        Ok(())
    }

    /// Roll a failed write open back.
    pub fn release_claim(&self, id: &SessionId) {
        self.writers
            .lock()
            .expect("jsonl writers poisoned")
            .remove(id.as_str());
    }

    /// The pending entry for a created-but-unmaterialized session, if any.
    pub fn pending_of(&self, id: &SessionId) -> Option<PendingSession> {
        self.pending
            .lock()
            .expect("jsonl pending sessions poisoned")
            .get(id.as_str())
            .cloned()
    }

    /// Whether this process still tracks a created-but-unmaterialized session.
    pub fn has_pending(&self, id: &SessionId) -> bool {
        self.pending
            .lock()
            .expect("jsonl pending sessions poisoned")
            .contains_key(id.as_str())
    }

    /// Join an already-started writer close before reading its stored history.
    pub fn close_completion(&self, id: &SessionId) -> Option<CloseCompletion> {
        self.writers
            .lock()
            .expect("jsonl writers poisoned")
            .get(id.as_str())
            .and_then(|writer| writer.as_ref())
            .and_then(|writer| writer.close_completion())
    }

    /// Iterate the pending sessions for listing.
    pub fn pending_entries(&self) -> Vec<(SessionId, PendingSession)> {
        self.pending
            .lock()
            .expect("jsonl pending sessions poisoned")
            .iter()
            .map(|(id, pending)| (SessionId::from(id.clone()), pending.clone()))
            .collect()
    }

    /// Drop a pending entry once the session materialized durably.
    pub fn materialized(&self, id: &SessionId) {
        self.pending
            .lock()
            .expect("jsonl pending sessions poisoned")
            .remove(id.as_str());
    }

    /// Track one open handle for teardown and, for a write handle, bind it as
    /// the session's live event route.
    pub fn adopt(&self, handle: &Arc<JsonlSessionHandle>) -> Arc<JsonlSessionHandle> {
        self.open_handles
            .lock()
            .expect("jsonl open handles poisoned")
            .insert(Arc::as_ptr(handle) as usize, handle.clone());
        if handle.access() == SessionAccess::Write {
            self.writers
                .lock()
                .expect("jsonl writers poisoned")
                .insert(handle.id().as_str().to_owned(), Some(handle.clone()));
        }
        handle.clone()
    }

    /// Release one handle's bookkeeping on close.
    pub fn release(&self, handle: &JsonlSessionHandle, materialized: bool) {
        self.open_handles
            .lock()
            .expect("jsonl open handles poisoned")
            .remove(&(std::ptr::from_ref(handle) as usize));
        if handle.access() != SessionAccess::Write {
            return;
        }
        self.writers
            .lock()
            .expect("jsonl writers poisoned")
            .remove(handle.id().as_str());
        if !materialized {
            self.pending
                .lock()
                .expect("jsonl pending sessions poisoned")
                .remove(handle.id().as_str());
        }
    }

    /// Drain and flush every active write handle — the service-wide durability barrier.
    pub async fn flush_all(&self) -> Result<(), SessionPersistenceError> {
        let writers: Vec<Arc<JsonlSessionHandle>> = self
            .writers
            .lock()
            .expect("jsonl writers poisoned")
            .values()
            .filter_map(Clone::clone)
            .collect();
        let mut errors = Vec::new();
        for writer in writers {
            let result = async {
                writer.drain_live().await?;
                writer.flush_with_options(None).await
            }
            .await;
            if let Err(error) = result {
                // A handle closed during the sweep counts as flushed: close itself
                // drained the routed buffer before refusing this flush.
                if matches!(error, SessionPersistenceError::HandleClosed { .. }) {
                    continue;
                }
                errors.push(error.to_string());
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(SessionPersistenceError::storage(
                "SESSION_STORAGE_FLUSH",
                format!("{} flush failed: {}", self.name, errors.join("; ")),
            ))
        }
    }

    /// Route one published live session event by id.
    pub fn route_session_event(
        &self,
        session_id: &SessionId,
        event: EventEnvelope,
        report_background_failure: Arc<dyn Fn(SessionPersistenceError) + Send + Sync>,
    ) {
        let writer = self
            .writers
            .lock()
            .expect("jsonl writers poisoned")
            .get(session_id.as_str())
            .cloned()
            .flatten();
        if let Some(writer) = writer {
            writer.enqueue_live(event, report_background_failure);
        }
    }

    /// Implement the oracle's `session/flush` listener body for one session.
    pub async fn flush_session(
        &self,
        session_id: &SessionId,
    ) -> Result<bool, SessionPersistenceError> {
        let writer = self
            .writers
            .lock()
            .expect("jsonl writers poisoned")
            .get(session_id.as_str())
            .cloned()
            .flatten();
        let Some(writer) = writer else {
            return Ok(false);
        };
        writer.drain_live().await?;
        writer.flush_with_options(None).await?;
        Ok(true)
    }

    /// Implement the oracle's `session/disposed` listener body for one session.
    pub async fn session_disposed(
        &self,
        session_id: &SessionId,
    ) -> Result<bool, SessionPersistenceError> {
        let writer = self
            .writers
            .lock()
            .expect("jsonl writers poisoned")
            .get(session_id.as_str())
            .cloned()
            .flatten();
        let Some(writer) = writer else {
            return Ok(false);
        };
        writer.close_handle().await?;
        Ok(true)
    }

    /// Close every open handle. The returned error aggregates all close failures
    /// into the provider-labelled message used by teardown.
    pub async fn close_open_handles(&self) -> Result<(), SessionPersistenceError> {
        let handles: Vec<Arc<JsonlSessionHandle>> = self
            .open_handles
            .lock()
            .expect("jsonl open handles poisoned")
            .values()
            .cloned()
            .collect();
        let mut errors = Vec::new();
        for handle in handles {
            if let Err(error) = handle.close_handle().await {
                errors.push(error.to_string());
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(SessionPersistenceError::storage(
                "SESSION_STORAGE_DISPOSE",
                format!("{} dispose failed: {}", self.name, errors.join("; ")),
            ))
        }
    }

    /// Number of open handles retained for teardown (test/diagnostic surface).
    pub fn open_handle_count(&self) -> usize {
        self.open_handles
            .lock()
            .expect("jsonl open handles poisoned")
            .len()
    }

    /// Writer ids currently claimed, including mid-construction claims.
    pub fn writer_ids(&self) -> HashSet<String> {
        self.writers
            .lock()
            .expect("jsonl writers poisoned")
            .keys()
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::{encode_event_line, encode_header_line};
    use dsh_core::ids::SessionSeq;
    use serde_json::json;
    use std::path::PathBuf;

    struct MemoryStorage {
        writes: Mutex<Vec<Vec<EventEnvelope>>>,
        headers: Mutex<Vec<SessionHeader>>,
        current: Mutex<Option<String>>,
        events: Mutex<Vec<EventEnvelope>>,
        released: Mutex<Vec<(SessionId, bool)>>,
    }

    impl MemoryStorage {
        fn new() -> Self {
            Self {
                writes: Mutex::new(Vec::new()),
                headers: Mutex::new(Vec::new()),
                current: Mutex::new(None),
                events: Mutex::new(Vec::new()),
                released: Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait]
    impl JsonlHandleStorage for MemoryStorage {
        async fn persist_batch(
            &self,
            _header: &SessionHeader,
            events: &[EventEnvelope],
            _is_materialized: bool,
            _inherited_event_count: SessionLogOffset,
        ) -> Result<(), SessionPersistenceError> {
            self.writes.lock().unwrap().push(events.to_vec());
            self.events.lock().unwrap().extend_from_slice(events);
            *self.current.lock().unwrap() = Some("memory".into());
            Ok(())
        }

        async fn persist_header(
            &self,
            header: &SessionHeader,
            _inherited_event_count: SessionLogOffset,
        ) -> Result<(), SessionPersistenceError> {
            self.headers.lock().unwrap().push(header.clone());
            *self.current.lock().unwrap() = Some("memory".into());
            Ok(())
        }

        async fn truncate_torn_tail(
            &self,
            _header: &SessionHeader,
            _truncate_to: usize,
        ) -> Result<(), SessionPersistenceError> {
            Ok(())
        }

        async fn resolve_current_log(
            &self,
            _id: &SessionId,
        ) -> Result<Option<String>, SessionPersistenceError> {
            Ok(self.current.lock().unwrap().clone())
        }

        async fn read_stored_log(
            &self,
            _path: &str,
            _expected_id: &SessionId,
        ) -> Result<SessionHandleReadResult, SessionPersistenceError> {
            Ok(SessionHandleReadResult {
                event_state: SessionSeedEventState::Frozen,
                events: self.events.lock().unwrap().clone(),
            })
        }

        fn has_pending_session(&self, _id: &SessionId) -> bool {
            false
        }

        async fn acquire_write_lease(
            &self,
            header: &SessionHeader,
        ) -> Result<SessionWriteLease, SessionPersistenceError> {
            let dir = std::env::temp_dir().join(format!(
                "dsh-jsonl-storage-test-lease-{}-{}",
                header.id.as_str(),
                std::process::id()
            ));
            SessionWriteLease::acquire(dir, header.id.clone()).await
        }

        fn release_handle(&self, handle: &JsonlSessionHandle, materialized: bool) {
            self.released
                .lock()
                .unwrap()
                .push((handle.id().clone(), materialized));
        }
    }

    fn header(id: &str) -> SessionHeader {
        SessionHeader::new(SessionId::from(id), 1)
    }

    fn event(seq: u64) -> EventEnvelope {
        EventEnvelope {
            kind: "turn/start".into(),
            seq: SessionSeq::try_from(seq).unwrap(),
            time: 1,
            data: json!({"turn": seq}),
            ignorable: None,
            surface_op: None,
            source_event_seqs: None,
        }
    }

    #[tokio::test]
    async fn append_flush_read_and_close_follow_handle_contract() {
        let storage = Arc::new(MemoryStorage::new());
        let handle = JsonlSessionHandle::new(
            storage.clone(),
            SessionId::from("s1"),
            header("s1"),
            SessionAccess::Write,
            StorageHandleState::new(SessionLogOffset::ZERO),
            None,
        );
        handle.append(&[event(0), event(1)]).await.unwrap();
        assert_eq!(storage.writes.lock().unwrap().len(), 1);
        let read = handle.read(1, Some(1)).await.unwrap();
        assert_eq!(read.events.len(), 1);
        assert_eq!(read.events[0].seq.get(), 1);
        handle.close().await.unwrap();
        assert!(matches!(
            handle.append(&[event(2)]).await,
            Err(SessionPersistenceError::HandleClosed { .. })
        ));
        assert_eq!(storage.released.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn empty_session_materializes_only_on_flush() {
        let storage = Arc::new(MemoryStorage::new());
        let handle = JsonlSessionHandle::new(
            storage.clone(),
            SessionId::from("s2"),
            header("s2"),
            SessionAccess::Write,
            StorageHandleState::new(SessionLogOffset::ZERO),
            None,
        );
        handle.append(&[]).await.unwrap();
        assert!(storage.headers.lock().unwrap().is_empty());
        handle.flush().await.unwrap();
        assert_eq!(storage.headers.lock().unwrap().len(), 1);
        handle.close().await.unwrap();
    }

    #[tokio::test]
    async fn tracker_enforces_write_claims_and_tracks_pending() {
        let tracker = JsonlBackendTracker::new("test");
        let meta = header("pending");
        tracker
            .register_created(meta.clone(), SessionLogOffset::ZERO)
            .unwrap();
        assert!(tracker.has_pending(&meta.id));
        assert!(matches!(
            tracker.register_created(meta.clone(), SessionLogOffset::ZERO),
            Err(SessionPersistenceError::AlreadyExists { .. })
        ));
        tracker.materialized(&meta.id);
        assert!(!tracker.has_pending(&meta.id));
        tracker.release_claim(&meta.id);
        tracker.claim_write(&meta.id).unwrap();
        assert!(matches!(
            tracker.claim_write(&meta.id),
            Err(SessionPersistenceError::AlreadyOwned { .. })
        ));
    }

    #[test]
    fn event_lines_remain_valid_test_fixtures() {
        let meta = header("fixture");
        let line = encode_header_line(&meta, None).unwrap();
        assert!(line.contains("\"type\":\"session\""));
        let event_line = encode_event_line(&event(0)).unwrap();
        assert!(event_line.contains("\"type\":\"turn/start\""));
        let _ = PathBuf::from("fixture");
    }
}
