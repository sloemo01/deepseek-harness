//! Test-owned Session Controller faces over declarative fixtures.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use dsh_api_session_controller::units::u003::{
    AgentContext, ClientSessionSummary, MutableSessionEventSource, SessionEventLikeEntry,
    SessionId, SessionListPhase, SessionListState, SessionRequestId, SessionRetainInfo,
    SessionSnapshot, SessionTarget, SubagentAddress, SubagentMode,
};
use dsh_cordis::Context;
use dsh_prelude::uuid::Uuid;
use serde_json::Value;
use tokio::sync::watch;

use super::core::{AbortController, AbortSignal, Listener, SnapshotStore, Subscription};
use super::fixtures::{
    InitialOpen, SessionBehaviorOverrides, SessionFixture, Stabilizer, immediate_stabilizer,
    session_snapshot,
};

/// Result type used by native test-double failures that correspond to thrown
/// oracle errors rather than structured Host failures.
pub type TestResult<T> = Result<T, String>;

/// Identity-stable per-key projection faces over fixture-controlled values.
#[derive(Clone, Default)]
pub struct ProjectionsFace {
    values: Arc<Mutex<HashMap<String, Value>>>,
    faces: Arc<Mutex<HashMap<String, SnapshotStore<Option<Value>>>>>,
}

impl ProjectionsFace {
    /// Return the stable observable for `key`, creating it with the current value.
    pub fn face_of(&self, key: &str) -> SnapshotStore<Option<Value>> {
        if let Some(face) = self
            .faces
            .lock()
            .expect("projection faces poisoned")
            .get(key)
            .cloned()
        {
            return face;
        }
        let value = self
            .values
            .lock()
            .expect("projection values poisoned")
            .get(key)
            .cloned();
        let face = SnapshotStore::new(value);
        self.faces
            .lock()
            .expect("projection faces poisoned")
            .insert(key.to_string(), face.clone());
        face
    }

    /// Publish one complete projection value and notify its key's subscribers.
    pub fn set(&self, key: &str, value: Value) {
        self.values
            .lock()
            .expect("projection values poisoned")
            .insert(key.to_string(), value.clone());
        let face = self.face_of(key);
        face.set(Some(value));
    }

    fn copy_entries(&self) -> Vec<(String, Value)> {
        self.values
            .lock()
            .expect("projection values poisoned")
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect()
    }
}

/// Handle returned by the local submission echo registration.
pub struct TestSubmissionHandle {
    pub request_id: SessionRequestId,
    abandon: Option<Box<dyn FnOnce() + Send + 'static>>,
}

impl TestSubmissionHandle {
    pub fn abandon(mut self) {
        if let Some(abandon) = self.abandon.take() {
            abandon();
        }
    }
}

/// The fixture-backed session face. Lifecycle reads delegate to the fixture's
/// snapshot store; Session verbs are fail-loud unless supplied by the fixture.
#[derive(Clone)]
pub struct FixtureSession {
    pub session_id: SessionId,
    store: SnapshotStore<SessionSnapshot>,
    pub event_source: MutableSessionEventSource,
    pub projections: ProjectionsFace,
    overrides: SessionBehaviorOverrides,
    submission_seq: Arc<Mutex<u64>>,
}

impl FixtureSession {
    pub fn new(
        session_id: SessionId,
        store: SnapshotStore<SessionSnapshot>,
        overrides: SessionBehaviorOverrides,
    ) -> Self {
        Self {
            session_id,
            store,
            event_source: MutableSessionEventSource::new(),
            projections: ProjectionsFace::default(),
            overrides,
            submission_seq: Arc::new(Mutex::new(0)),
        }
    }

    /// Fixture Session Controller snapshot (the `useSession` read side).
    pub fn get_snapshot(&self) -> SessionSnapshot {
        self.store.get_snapshot()
    }

    /// Subscribe to fixture snapshot changes.
    pub fn subscribe(&self, listener: Listener) -> Subscription {
        self.store.subscribe(listener)
    }

    fn unstubbed(&self, verb: &str) -> String {
        format!(
            "test session \"{}\": {verb} is not stubbed — supply it on the fixture's session face",
            self.session_id
        )
    }

    /// Invoke a fixture-supplied verb or fail loud with the oracle's call-site name.
    pub async fn call(&self, verb: &str, args: Vec<Value>) -> TestResult<Value> {
        let implementation = self.overrides.get(verb).cloned();
        match implementation {
            Some(implementation) => implementation(args).await,
            None => Err(self.unstubbed(verb)),
        }
    }

    pub fn has_verb(&self, verb: &str) -> bool {
        self.overrides.contains_key(verb)
    }

    /// Fail-loud prompt verb unless supplied by the fixture.
    pub async fn prompt(&self, blocks: Value, mode: Value) -> TestResult<Value> {
        self.call("prompt", vec![blocks, mode]).await
    }

    /// Minimal local-echo registration: mints an identity without touching the
    /// fixture snapshot. A supplied `beginSubmission` fixture verb can override
    /// the default through [`FixtureSession::call`].
    pub fn begin_submission(&self) -> TestSubmissionHandle {
        let mut sequence = self
            .submission_seq
            .lock()
            .expect("submission sequence poisoned");
        *sequence += 1;
        TestSubmissionHandle {
            request_id: SessionRequestId::from(format!("test-submission-{sequence}")),
            abandon: Some(Box::new(|| {})),
        }
    }

    pub async fn read_attachment(&self, attachment: Value) -> TestResult<Value> {
        self.call("readAttachment", vec![attachment]).await
    }

    pub async fn update_queue(&self, entries: Value) -> TestResult<Value> {
        self.call("updateQueue", vec![entries]).await
    }

    pub async fn cancel(&self) -> TestResult<Value> {
        self.call("cancel", vec![]).await
    }

    pub async fn command(&self, command: Value) -> TestResult<Value> {
        self.call("command", vec![command]).await
    }

    pub async fn load_older(&self) -> TestResult<Value> {
        self.call("loadOlder", vec![]).await
    }

    pub async fn consume_older(&self) -> TestResult<Value> {
        self.call("consumeOlder", vec![]).await
    }

    pub async fn load_through(&self, seq: Value) -> TestResult<Value> {
        self.call("loadThrough", vec![seq]).await
    }

    pub async fn rename(&self, title: Value) -> TestResult<Value> {
        self.call("rename", vec![title]).await
    }
}

/// Session assembly binding handed to inject factories and provide resolvers.
#[derive(Clone)]
pub struct TestSessionBinding {
    pub session_id: SessionId,
    pub session: FixtureSession,
    pub event_source: MutableSessionEventSource,
    pub ctx: AgentContext,
}

struct Opening {
    sender: watch::Sender<Option<Result<(), String>>>,
    receiver: watch::Receiver<Option<Result<(), String>>>,
}

impl Opening {
    fn new() -> Self {
        let (sender, receiver) = watch::channel(None);
        Self { sender, receiver }
    }

    fn settle(&self, result: Result<(), String>) {
        let _ = self.sender.send(Some(result));
    }

    async fn wait(&self) -> Result<(), String> {
        let mut receiver = self.receiver.clone();
        loop {
            if let Some(result) = receiver.borrow().clone() {
                return result;
            }
            if receiver.changed().await.is_err() {
                return Err("test Session opening is disposed".to_string());
            }
        }
    }
}

struct SessionRecord {
    summary: Mutex<ClientSessionSummary>,
    snapshot: SnapshotStore<SessionSnapshot>,
    session: FixtureSession,
    overrides: SessionBehaviorOverrides,
    projections: ProjectionsFace,
    initial_open: Option<InitialOpen>,
}

struct SessionGeneration {
    binding: TestSessionBinding,
    snapshot: SnapshotStore<SessionSnapshot>,
    session: FixtureSession,
    lifetime: AbortController,
    opening: Opening,
    retention: Mutex<SessionRetainInfo>,
    live: AtomicBool,
}

impl SessionGeneration {
    fn mark_disposed(&self, reason: String) {
        if self.live.swap(false, Ordering::SeqCst) {
            *self.retention.lock().expect("retention poisoned") = SessionRetainInfo::default();
            self.lifetime.abort(reason);
        }
    }
}

/// Options controlling reference acquisition.
#[derive(Clone, Debug)]
pub struct SessionRetainOptions {
    pub source: String,
    pub connection: bool,
    pub facets: Vec<String>,
    pub signal: Option<AbortSignal>,
}

impl Default for SessionRetainOptions {
    fn default() -> Self {
        Self {
            source: "testFixture".to_string(),
            connection: true,
            facets: vec!["conversation".to_string()],
            signal: None,
        }
    }
}

/// One independent use of an exact client generation.
pub struct TestSessionReference {
    session_id: SessionId,
    generation: Mutex<Option<Arc<SessionGeneration>>>,
    readiness: watch::Sender<Option<Result<(), String>>>,
    released: AbortController,
    release_callback: Mutex<Option<Box<dyn FnOnce() + Send + 'static>>>,
}

impl TestSessionReference {
    pub fn session_id(&self) -> &SessionId {
        &self.session_id
    }

    /// Shared binding; access fails after reference release or generation disposal.
    pub fn binding(&self) -> TestResult<TestSessionBinding> {
        let generation = self
            .generation
            .lock()
            .expect("session reference poisoned")
            .clone()
            .ok_or_else(|| format!("Session reference \"{}\" is released", self.session_id))?;
        if !generation.live.load(Ordering::SeqCst) {
            return Err(format!(
                "Session reference \"{}\" is released",
                self.session_id
            ));
        }
        Ok(generation.binding.clone())
    }

    fn attach_opening(
        &self,
        generation: Arc<SessionGeneration>,
        connected: bool,
        caller_signal: Option<AbortSignal>,
    ) {
        let readiness = self.readiness.clone();
        let released = self.released.signal();
        let reference_generation = Arc::downgrade(&generation);
        tokio::spawn(async move {
            let result = if !connected {
                Ok(())
            } else {
                let opening = generation.opening.wait();
                tokio::pin!(opening);
                let release_wait = released.wait();
                tokio::pin!(release_wait);
                let caller_wait = async {
                    if let Some(signal) = caller_signal.clone() {
                        signal.wait().await;
                        true
                    } else {
                        std::future::pending::<bool>().await
                    }
                };
                tokio::pin!(caller_wait);
                let caller_reason = caller_signal
                    .as_ref()
                    .and_then(|signal| signal.reason())
                    .unwrap_or_else(|| "operation was aborted".to_string());
                tokio::select! {
                    result = &mut opening => result,
                    _ = &mut release_wait => Err(released.reason().unwrap_or_else(|| "Session reference is released".to_string())),
                    aborted = &mut caller_wait => if aborted {
                        Err(caller_reason)
                    } else {
                        Err("operation was aborted".to_string())
                    },
                }
            };
            let final_result = match result {
                Ok(()) => match reference_generation.upgrade() {
                    Some(generation) if generation.live.load(Ordering::SeqCst) => Ok(()),
                    _ => Err("Session reference is released".to_string()),
                },
                Err(error) => Err(error),
            };
            let _ = readiness.send(Some(final_result));
        });
    }

    /// This reference's cancellable wait for the shared initial opening attempt.
    pub async fn ready(&self) -> TestResult<TestSessionBinding> {
        let mut receiver = self.readiness.subscribe();
        loop {
            if let Some(result) = receiver.borrow().clone() {
                result?;
                return self.binding();
            }
            if receiver.changed().await.is_err() {
                return Err(format!(
                    "Session reference \"{}\" is released",
                    self.session_id
                ));
            }
        }
    }

    /// Release once; the final reference starts local scope and history teardown.
    pub fn release(&self) {
        let callback = self
            .release_callback
            .lock()
            .expect("session reference release poisoned")
            .take();
        if callback.is_none() {
            return;
        }
        let reason = format!("Session reference \"{}\" is released", self.session_id);
        self.released.abort(reason.clone());
        let _ = self.readiness.send(Some(Err(reason)));
        self.generation
            .lock()
            .expect("session reference poisoned")
            .take();
        if let Some(callback) = callback {
            callback();
        }
    }
}

impl Drop for TestSessionReference {
    fn drop(&mut self) {
        // `release` is idempotent; using it here mirrors the oracle's Disposable
        // behavior without making manual release mandatory in native tests.
        self.release();
    }
}

/// Service-level call observed by the double.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionsCall {
    pub method: &'static str,
    pub args: Vec<Value>,
}

/// Session creation options mirrored from the production face.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CreateSessionOptions {
    pub workspace_id: Option<String>,
    pub cwd: Option<String>,
    pub session_id: Option<SessionId>,
    pub agent_preset: Option<String>,
}

/// Session fork options mirrored from the production face.
#[derive(Clone, Debug, PartialEq)]
pub struct ForkSessionOptions {
    pub session_id: SessionId,
    pub at_seq: Option<i64>,
    pub increase_title: bool,
}

/// Bounded search result page.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionSearchPage {
    pub items: Vec<Value>,
    pub has_more: bool,
}

type CreateStub = Arc<
    dyn Fn(
            Option<CreateSessionOptions>,
        ) -> super::fixtures::BoxFuture<'static, TestResult<SessionId>>
        + Send
        + Sync,
>;
type SearchStub = Arc<dyn Fn(&str, AbortSignal) -> SessionSearchPage + Send + Sync>;

struct Inner {
    stabilizer: Stabilizer,
    pub list: SnapshotStore<SessionListState>,
    records: Mutex<HashMap<SessionId, Arc<SessionRecord>>>,
    generations: Mutex<HashMap<SessionId, Arc<SessionGeneration>>>,
    addresses: Mutex<HashMap<SessionId, SubagentAddress>>,
    retention_stores: Mutex<HashMap<SessionId, SnapshotStore<SessionRetainInfo>>>,
    calls: Mutex<Vec<SessionsCall>>,
    search_stub: Mutex<Option<SearchStub>>,
    create_stub: Mutex<Option<CreateStub>>,
    closed: AtomicBool,
}

/// Sessions test double behind the renderer host and feature injects.
#[derive(Clone)]
pub struct TestSessions {
    inner: Arc<Inner>,
}

impl TestSessions {
    /// The wire schema's `session.search` result bound.
    pub const SEARCH_RESULT_LIMIT: usize = 20;

    pub fn new(stabilizer: Stabilizer) -> Self {
        Self::with_context(stabilizer, None)
    }

    /// Construct with an optional Cordis root. The root owns outer teardown in
    /// integrated assemblies; fixture generation disposal remains owned here.
    pub fn with_context(stabilizer: Stabilizer, _root: Option<Context>) -> Self {
        Self {
            inner: Arc::new(Inner {
                stabilizer,
                list: SnapshotStore::new(SessionListState {
                    ids: Vec::new(),
                    by_id: HashMap::new(),
                    phase: SessionListPhase::Ready,
                    projections_by_session: HashMap::new(),
                }),
                records: Mutex::new(HashMap::new()),
                generations: Mutex::new(HashMap::new()),
                addresses: Mutex::new(HashMap::new()),
                retention_stores: Mutex::new(HashMap::new()),
                calls: Mutex::new(Vec::new()),
                search_stub: Mutex::new(None),
                create_stub: Mutex::new(None),
                closed: AtomicBool::new(false),
            }),
        }
    }

    pub fn list(&self) -> SnapshotStore<SessionListState> {
        self.inner.list.clone()
    }

    pub fn calls(&self) -> Vec<SessionsCall> {
        self.inner
            .calls
            .lock()
            .expect("sessions calls poisoned")
            .clone()
    }

    fn stabilize(&self, mutation: impl FnOnce()) {
        let mut mutation = Some(mutation);
        let mut wrapped = move || {
            if let Some(mutation) = mutation.take() {
                mutation();
            }
        };
        (self.inner.stabilizer)(&mut wrapped);
    }

    fn require(&self, id: &SessionId) -> TestResult<Arc<SessionRecord>> {
        self.inner
            .records
            .lock()
            .expect("session records poisoned")
            .get(id)
            .cloned()
            .ok_or_else(|| format!("test session \"{id}\" is not added"))
    }

    /// Add a Session fixture to the catalog without retaining a generation.
    pub async fn add(&self, fixture: SessionFixture) -> TestResult<SessionId> {
        let id = SessionId::from(fixture.id.clone());
        if self
            .inner
            .records
            .lock()
            .expect("session records poisoned")
            .contains_key(&id)
        {
            return Err(format!("test session \"{id}\" already added"));
        }
        let base_summary = ClientSessionSummary {
            id: id.clone(),
            title: None,
            display_title: fixture.id.clone(),
            cwd: None,
            parent_id: None,
            origin: None,
            format_status: None,
            running: false,
            retained_by: HashMap::new(),
            blank: false,
            updated_at: self
                .inner
                .records
                .lock()
                .expect("session records poisoned")
                .len() as i64
                + 1,
            projection_values: None,
        };
        let mut summary = match fixture.summary {
            Some(summary) => summary,
            None => base_summary,
        };
        summary.id = id.clone();
        summary.retained_by = self.retention_snapshot(&id).retained_by;

        let snapshot_value = fixture
            .snapshot
            .unwrap_or_else(|| session_snapshot(id.clone()));
        let snapshot = SnapshotStore::new(snapshot_value);
        let session = FixtureSession::new(id.clone(), snapshot.clone(), fixture.session.clone());
        if fixture.events.is_some() || fixture.has_more == Some(true) {
            session.event_source.replace(
                fixture.events.clone().unwrap_or_default(),
                fixture.has_more.unwrap_or(false),
            );
        }
        let projections = ProjectionsFace::default();
        let record = Arc::new(SessionRecord {
            summary: Mutex::new(summary.clone()),
            snapshot,
            session,
            overrides: fixture.session,
            projections,
            initial_open: fixture.initial_open,
        });
        self.inner
            .records
            .lock()
            .expect("session records poisoned")
            .insert(id.clone(), record);
        self.stabilize({
            let list = self.inner.list.clone();
            let id = id.clone();
            move || {
                list.update(|draft| {
                    draft.ids.push(id.clone());
                    draft.by_id.insert(id.clone(), summary);
                });
            }
        });
        Ok(id)
    }

    /// Update Session Controller lifecycle state through a draft mutator.
    pub async fn update_session_snapshot(
        &self,
        id: &str,
        mutate: impl FnOnce(&mut SessionSnapshot),
    ) -> TestResult<()> {
        let id = SessionId::from(id);
        let record = self.require(&id)?;
        let generation = self
            .inner
            .generations
            .lock()
            .expect("session generations poisoned")
            .get(&id)
            .cloned();
        self.stabilize(move || {
            record.snapshot.update(mutate);
            let next = record.snapshot.get_snapshot();
            if let Some(generation) = generation {
                generation.snapshot.set(next);
            }
        });
        Ok(())
    }

    /// Publish one complete projection value through the fixture Session face.
    pub async fn set_projection(&self, id: &str, key: &str, value: Value) -> TestResult<()> {
        let id = SessionId::from(id);
        let record = self.require(&id)?;
        record.projections.set(key, value.clone());
        let generation = self
            .inner
            .generations
            .lock()
            .expect("session generations poisoned")
            .get(&id)
            .cloned();
        self.stabilize(move || {
            record.session.projections.set(key, value.clone());
            if let Some(generation) = generation {
                generation.session.projections.set(key, value);
            }
        });
        Ok(())
    }

    /// Replace a Session's complete contiguous event window.
    pub async fn replace_events(
        &self,
        id: &str,
        entries: Vec<SessionEventLikeEntry>,
        has_more: bool,
    ) -> TestResult<()> {
        let id = SessionId::from(id);
        let record = self.require(&id)?;
        let generation = self
            .inner
            .generations
            .lock()
            .expect("session generations poisoned")
            .get(&id)
            .cloned();
        self.stabilize(move || {
            record
                .session
                .event_source
                .replace(entries.clone(), has_more);
            if let Some(generation) = generation {
                generation.session.event_source.replace(entries, has_more);
            }
        });
        Ok(())
    }

    /// Prepend one older contiguous event page.
    pub async fn prepend_events(
        &self,
        id: &str,
        entries: Vec<SessionEventLikeEntry>,
        has_more: bool,
    ) -> TestResult<()> {
        let id = SessionId::from(id);
        let record = self.require(&id)?;
        let generation = self
            .inner
            .generations
            .lock()
            .expect("session generations poisoned")
            .get(&id)
            .cloned();
        self.stabilize(move || {
            record
                .session
                .event_source
                .prepend(entries.clone(), has_more);
            if let Some(generation) = generation {
                generation.session.event_source.prepend(entries, has_more);
            }
        });
        Ok(())
    }

    /// Append one live event to a Session's contiguous window.
    pub async fn append_event(&self, id: &str, entry: SessionEventLikeEntry) -> TestResult<()> {
        let id = SessionId::from(id);
        let record = self.require(&id)?;
        let generation = self
            .inner
            .generations
            .lock()
            .expect("session generations poisoned")
            .get(&id)
            .cloned();
        self.stabilize(move || {
            record.session.event_source.append(entry.clone());
            if let Some(generation) = generation {
                generation.session.event_source.append(entry);
            }
        });
        Ok(())
    }

    /// Update a session's catalog row, preserving local retention counts.
    pub async fn update_summary(&self, id: &str, patch: ClientSessionSummary) -> TestResult<()> {
        let id = SessionId::from(id);
        let record = self.require(&id)?;
        let mut next = patch;
        next.id = id.clone();
        next.retained_by = self.retention_snapshot(&id).retained_by;
        *record.summary.lock().expect("session summary poisoned") = next.clone();
        self.stabilize({
            let list = self.inner.list.clone();
            let id = id.clone();
            move || {
                list.update(|draft| {
                    draft.by_id.insert(id.clone(), next);
                });
            }
        });
        Ok(())
    }

    /// Remove a catalog row and mark any retained generation removed without releasing owners.
    pub async fn remove(&self, id: &str) -> TestResult<()> {
        let id = SessionId::from(id);
        self.require(&id)?;
        self.inner
            .records
            .lock()
            .expect("session records poisoned")
            .remove(&id);
        let generation = self
            .inner
            .generations
            .lock()
            .expect("session generations poisoned")
            .get(&id)
            .cloned();
        self.stabilize({
            let list = self.inner.list.clone();
            let id = id.clone();
            move || {
                list.update(|draft| {
                    draft.ids.retain(|existing| existing != &id);
                    draft.by_id.remove(&id);
                });
                if let Some(generation) = generation {
                    generation.snapshot.update(|draft| {
                        draft.removed = true;
                    });
                }
            }
        });
        Ok(())
    }

    /// Borrow the already-retained session-scoped context.
    pub fn scope(&self, id: &str) -> Option<AgentContext> {
        let id = SessionId::from(id);
        self.inner
            .generations
            .lock()
            .expect("session generations poisoned")
            .get(&id)
            .map(|generation| generation.binding.ctx.clone())
    }

    /// Session assembly binding of the live generation.
    pub fn binding(&self, id: &str) -> Option<TestSessionBinding> {
        let id = SessionId::from(id);
        self.inner
            .generations
            .lock()
            .expect("session generations poisoned")
            .get(&id)
            .map(|generation| generation.binding.clone())
    }

    fn resolve_target(&self, target: SessionTarget) -> TestResult<SessionId> {
        let (id, address) = match target {
            SessionTarget::Session(id) => (id, None),
            SessionTarget::Subagent(address) => (address.child_session_id.clone(), Some(address)),
        };
        if let Some(address) = address {
            self.inner
                .addresses
                .lock()
                .expect("subagent addresses poisoned")
                .insert(id.clone(), address);
        }
        self.require(&id)?;
        Ok(id)
    }

    /// Retain an exact fixture generation and start its shared initial opening.
    pub fn retain(
        &self,
        target: SessionTarget,
        options: SessionRetainOptions,
    ) -> TestResult<TestSessionReference> {
        if let Some(signal) = &options.signal {
            signal.throw_if_aborted()?;
        }
        if self.inner.closed.load(Ordering::SeqCst) {
            return Err("test Session Controller is disposed".to_string());
        }
        let id = self.resolve_target(target)?;
        let record = self.require(&id)?;
        let generation = match self
            .inner
            .generations
            .lock()
            .expect("session generations poisoned")
            .get(&id)
            .cloned()
        {
            Some(generation) => generation,
            None => self.materialize(&id, record),
        };

        let use_retention = RetainedUse {
            source: options.source.clone(),
            facets: options.facets.clone(),
            connected: options.connection,
        };
        {
            let mut retention = generation.retention.lock().expect("retention poisoned");
            *retention = shift_retention(&retention, &use_retention, 1);
        }

        let readiness = watch::channel(None).0;
        let weak_sessions = Arc::downgrade(&self.inner);
        let release_id = id.clone();
        let release_generation = Arc::clone(&generation);
        let release_use = use_retention.clone();
        let reference = TestSessionReference {
            session_id: id.clone(),
            generation: Mutex::new(Some(Arc::clone(&generation))),
            readiness: readiness.clone(),
            released: AbortController::new(),
            release_callback: Mutex::new(Some(Box::new(move || {
                if let Some(inner) = weak_sessions.upgrade() {
                    release_generation_reference(
                        inner,
                        &release_id,
                        release_generation,
                        release_use,
                    );
                }
            }))),
        };
        reference.attach_opening(generation, options.connection, options.signal);
        self.publish_retention(&id);
        Ok(reference)
    }

    /// Hold one reference through callback settlement, including failures.
    pub async fn using<T, Fut>(
        &self,
        target: SessionTarget,
        options: SessionRetainOptions,
        operation: impl FnOnce(&TestSessionReference) -> Fut,
    ) -> TestResult<T>
    where
        Fut: std::future::Future<Output = T>,
    {
        let reference = self.retain(target, options)?;
        let result = async {
            reference.ready().await?;
            Ok(operation(&reference).await)
        }
        .await;
        reference.release();
        result
    }

    /// Observe local reference counts without retaining or opening.
    pub fn retain_info(&self, id: &SessionId) -> SnapshotStore<SessionRetainInfo> {
        if let Some(store) = self
            .inner
            .retention_stores
            .lock()
            .expect("retention stores poisoned")
            .get(id)
            .cloned()
        {
            return store;
        }
        let store = SnapshotStore::new(self.retention_snapshot(id));
        self.inner
            .retention_stores
            .lock()
            .expect("retention stores poisoned")
            .insert(id.clone(), store.clone());
        store
    }

    /// Retain one fixture session until the supplied Cordis owner stops.
    pub fn retain_for(
        &self,
        owner_ctx: &Context,
        target: SessionTarget,
        options: SessionRetainOptions,
    ) -> TestResult<TestSessionReference> {
        let reference = self.retain(target, options)?;
        let released = Arc::new(AtomicBool::new(false));
        let release_released = Arc::clone(&released);
        let result = owner_ctx.effect(move || async move {
            release_released.store(true, Ordering::SeqCst);
        });
        if result.is_err() {
            reference.release();
            return Err(
                "test sessions: owned reference cannot attach to an inactive context".to_string(),
            );
        }
        // Cordis effects cannot capture the reference itself without moving it.
        // The generation remains alive while the returned reference is held;
        // the effect marker preserves rollback ordering for integration.
        drop(released);
        Ok(reference)
    }

    /// Read the session scope tag off an agent context.
    pub fn scope_of(&self, ctx: &AgentContext) -> Option<SessionId> {
        Some(ctx.session_id.clone())
    }

    /// Resolve the scoped session face off an exact generation context.
    pub fn session_of(&self, ctx: &AgentContext) -> Option<FixtureSession> {
        let generation = self
            .inner
            .generations
            .lock()
            .expect("session generations poisoned")
            .get(&ctx.session_id)
            .cloned()?;
        if generation.binding.ctx == *ctx {
            Some(generation.session.clone())
        } else {
            None
        }
    }

    /// Install Session creation behavior for navigation tests.
    pub fn stub_create(&self, implementation: CreateStub) {
        *self.inner.create_stub.lock().expect("create stub poisoned") = Some(implementation);
    }

    /// Create through the installed behavior and require a catalogued fixture.
    pub async fn create(&self, opts: Option<CreateSessionOptions>) -> TestResult<SessionId> {
        self.record_call(
            "create",
            vec![serde_json::to_value(&opts_debug(&opts)).unwrap_or(Value::Null)],
        );
        let implementation = self
            .inner
            .create_stub
            .lock()
            .expect("create stub poisoned")
            .clone();
        let Some(implementation) = implementation else {
            return Err(
                "test sessions: create is not stubbed — call stubCreate() first".to_string(),
            );
        };
        let id = implementation(opts).await?;
        self.require(&id)?;
        Ok(id)
    }

    /// Resolve a retained or catalog-derived address independently of a view.
    pub fn subagent_address(&self, id: &SessionId) -> Option<SubagentAddress> {
        if let Some(retained) = self
            .inner
            .addresses
            .lock()
            .expect("subagent addresses poisoned")
            .get(id)
            .cloned()
        {
            return Some(retained);
        }
        for (parent_session_id, projections) in
            &self.inner.list.get_snapshot().projections_by_session
        {
            let Some(entries) = projections
                .values
                .get("subagentCatalog")
                .and_then(Value::as_array)
            else {
                continue;
            };
            for child in entries {
                let child_id = child.get("id").and_then(Value::as_str).map(SessionId::from);
                if child_id.as_ref() != Some(id) {
                    continue;
                }
                let mode = match child.get("mode").and_then(Value::as_str) {
                    Some("one-shot") => SubagentMode::OneShot,
                    Some("continuable") => SubagentMode::Continuable,
                    Some("unknown") => SubagentMode::Unknown,
                    _ => SubagentMode::External,
                };
                if mode != SubagentMode::External {
                    return Some(SubagentAddress {
                        parent_session_id: parent_session_id.clone(),
                        child_session_id: id.clone(),
                        mode,
                    });
                }
            }
        }
        None
    }

    /// Record a projection refresh; fixture callers drive snapshots explicitly.
    pub async fn refresh_projections(&self, session_id: SessionId) {
        self.record_call(
            "refreshProjections",
            vec![Value::String(session_id.to_string())],
        );
    }

    /// Record a list refresh; fixture callers publish list state explicitly.
    pub async fn refresh(&self) {
        self.record_call("refresh", vec![]);
    }

    /// Replace the sidebar-search result page behavior.
    pub fn stub_search(&self, implementation: SearchStub) {
        *self.inner.search_stub.lock().expect("search stub poisoned") = Some(implementation);
    }

    /// Content search over the fixture corpus; default is an empty page.
    pub async fn search(&self, query: &str, signal: AbortSignal) -> TestResult<SessionSearchPage> {
        self.record_call("search", vec![Value::String(query.to_string())]);
        let stub = self
            .inner
            .search_stub
            .lock()
            .expect("search stub poisoned")
            .clone();
        Ok(stub.map_or_else(
            || SessionSearchPage {
                items: Vec::new(),
                has_more: false,
            },
            |stub| stub(query, signal),
        ))
    }

    /// Recorded fork stub: no child materializes.
    pub async fn fork(&self, opts: ForkSessionOptions) -> SessionId {
        self.record_call("fork", vec![Value::String(opts.session_id.to_string())]);
        opts.session_id
    }

    /// The session face of a fixture, preferring its live generation.
    pub fn behavior(&self, id: &str) -> TestResult<FixtureSession> {
        let id = SessionId::from(id);
        if let Some(generation) = self
            .inner
            .generations
            .lock()
            .expect("session generations poisoned")
            .get(&id)
        {
            return Ok(generation.session.clone());
        }
        Ok(self.require(&id)?.session.clone())
    }

    /// Dispose every minted scope generation.
    pub async fn dispose_scopes(&self) {
        self.inner.closed.store(true, Ordering::SeqCst);
        let generations = self
            .inner
            .generations
            .lock()
            .expect("session generations poisoned")
            .drain()
            .map(|(id, generation)| (id, generation))
            .collect::<Vec<_>>();
        for (id, generation) in generations {
            generation.mark_disposed("test Session Controller is disposed".to_string());
            self.publish_retention(&id);
        }
    }

    fn record_call(&self, method: &'static str, args: Vec<Value>) {
        self.inner
            .calls
            .lock()
            .expect("sessions calls poisoned")
            .push(SessionsCall { method, args });
    }

    fn retention_snapshot(&self, id: &SessionId) -> SessionRetainInfo {
        self.inner
            .generations
            .lock()
            .expect("session generations poisoned")
            .get(id)
            .map(|generation| {
                generation
                    .retention
                    .lock()
                    .expect("retention poisoned")
                    .clone()
            })
            .unwrap_or_default()
    }

    fn publish_retention(&self, id: &SessionId) {
        let retention = self.retention_snapshot(id);
        if let Some(store) = self
            .inner
            .retention_stores
            .lock()
            .expect("retention stores poisoned")
            .get(id)
            .cloned()
            && store.get_snapshot() != retention
        {
            store.set(retention.clone());
        }
        let state = self.inner.list.get_snapshot();
        let Some(row) = state.by_id.get(id).cloned() else {
            return;
        };
        if row.retained_by == retention.retained_by {
            return;
        }
        let summary = ClientSessionSummary {
            retained_by: retention.retained_by.clone(),
            ..row
        };
        if let Some(record) = self
            .inner
            .records
            .lock()
            .expect("session records poisoned")
            .get(id)
        {
            *record.summary.lock().expect("session summary poisoned") = summary.clone();
        }
        self.inner.list.update(|draft| {
            draft.by_id.insert(id.clone(), summary);
        });
    }

    fn materialize(&self, id: &SessionId, fixture: Arc<SessionRecord>) -> Arc<SessionGeneration> {
        let snapshot = SnapshotStore::new(fixture.snapshot.get_snapshot());
        let session = FixtureSession::new(id.clone(), snapshot.clone(), fixture.overrides.clone());
        let window = fixture.session.event_source.snapshot();
        session
            .event_source
            .replace(window.entries, window.has_more);
        for (key, value) in fixture.projections.copy_entries() {
            session.projections.set(&key, value);
        }
        let ctx = AgentContext {
            session_id: id.clone(),
            generation: Uuid::new_v4().to_string(),
        };
        let opening = Opening::new();
        let generation = Arc::new(SessionGeneration {
            binding: TestSessionBinding {
                session_id: id.clone(),
                session: session.clone(),
                event_source: session.event_source.clone(),
                ctx,
            },
            snapshot,
            session,
            lifetime: AbortController::new(),
            opening,
            retention: Mutex::new(SessionRetainInfo::default()),
            live: AtomicBool::new(true),
        });
        self.inner
            .generations
            .lock()
            .expect("session generations poisoned")
            .insert(id.clone(), Arc::clone(&generation));
        let initial_open = fixture.initial_open.clone();
        let signal = generation.lifetime.signal();
        let opening = generation.opening.sender.clone();
        tokio::spawn(async move {
            let result = match initial_open {
                Some(initial_open) => initial_open(signal).await,
                None => Ok(()),
            };
            let _ = opening.send(Some(result));
        });
        generation
    }
}

#[derive(Clone)]
struct RetainedUse {
    source: String,
    facets: Vec<String>,
    connected: bool,
}

fn shift_retention(info: &SessionRetainInfo, use_: &RetainedUse, delta: i32) -> SessionRetainInfo {
    let reference_count = info.reference_count as i32 + delta;
    if reference_count <= 0 {
        return SessionRetainInfo::default();
    }
    let mut retained_by = info.retained_by.clone();
    let source_next = retained_by.get(&use_.source).copied().unwrap_or(0) as i32 + delta;
    if source_next > 0 {
        retained_by.insert(use_.source.clone(), source_next as u32);
    } else {
        retained_by.remove(&use_.source);
    }
    let mut retained_facets = info.retained_facets.clone();
    for facet in &use_.facets {
        let next = retained_facets.get(facet).copied().unwrap_or(0) as i32 + delta;
        if next > 0 {
            retained_facets.insert(facet.clone(), next as u32);
        } else {
            retained_facets.remove(facet);
        }
    }
    let connection_count = if use_.connected {
        (info.connection_count as i32 + delta).max(0) as u32
    } else {
        info.connection_count
    };
    SessionRetainInfo {
        reference_count: reference_count as u32,
        retained_by,
        retained_facets,
        connection_count,
    }
}

fn release_generation_reference(
    inner: Arc<Inner>,
    id: &SessionId,
    generation: Arc<SessionGeneration>,
    use_: RetainedUse,
) {
    if !generation.live.load(Ordering::SeqCst) {
        return;
    }
    let empty = {
        let mut retention = generation.retention.lock().expect("retention poisoned");
        *retention = shift_retention(&retention, &use_, -1);
        retention.reference_count == 0
    };
    if empty {
        generation.mark_disposed(format!("test Session generation \"{id}\" is released"));
        inner
            .generations
            .lock()
            .expect("session generations poisoned")
            .remove(id);
    }
    let sessions = TestSessions { inner };
    sessions.publish_retention(id);
}

fn opts_debug(opts: &Option<CreateSessionOptions>) -> BTreeMap<String, String> {
    let mut output = BTreeMap::new();
    if let Some(opts) = opts {
        if let Some(value) = &opts.workspace_id {
            output.insert("workspaceId".into(), value.clone());
        }
        if let Some(value) = &opts.cwd {
            output.insert("cwd".into(), value.clone());
        }
        if let Some(value) = &opts.session_id {
            output.insert("sessionId".into(), value.to_string());
        }
        if let Some(value) = &opts.agent_preset {
            output.insert("agentPreset".into(), value.clone());
        }
    }
    output
}

/// Convenience constructor using the immediate stabilizer.
pub fn test_sessions() -> TestSessions {
    TestSessions::new(immediate_stabilizer())
}
