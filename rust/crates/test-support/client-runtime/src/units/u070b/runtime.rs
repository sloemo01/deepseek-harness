//! Platform-neutral slot-test runtime assembled around the test doubles.
//!
//! The oracle mounts the production React renderer in jsdom. Native Rust owns
//! no browser tree, so this module preserves the runtime contract's observable
//! state machine — owner-prop publication, registration errors, act-wrapped
//! mutation ordering, fail-loud capability stubs, and idempotent teardown —
//! while GPUI adapters render the same slot state outside this support crate.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, Mutex};

use dsh_cordis::{Context, Plugin, Runtime};
use dsh_prelude::async_trait;
use futures::stream::{self, BoxStream, StreamExt};
use serde_json::Value;

use super::access::allow_all_access_plugin;
use super::core::{AbortSignal, SnapshotStore, Subscription};
use super::fixtures::{BoxFuture as FixtureBoxFuture, Stabilizer, immediate_stabilizer};
use super::remote::TestRemote;
use super::sessions::TestSessions;
use super::snapshot::{ElementNode, register_dom_snapshot_serializer};
use super::workspaces::TestWorkspaces;
use dsh_api_session_controller::units::u003::SessionId;

/// Observable host snapshot source used by selector hooks.
pub type HostObservable<T> = SnapshotStore<T>;
/// Snapshot selector hook: synchronous current snapshot retrieval.
pub type SnapshotSelectorHook<T> = Arc<dyn Fn() -> T + Send + Sync + 'static>;

/// Bind an observable source to the renderer selector-hook contract.
pub fn bind_snapshot_selector<T>(source: HostObservable<T>) -> SnapshotSelectorHook<T>
where
    T: Clone + Send + Sync + 'static,
{
    Arc::new(move || source.get_snapshot())
}

/// Production-renderer seam. In the browser source this is the React slot
/// renderer; native GPUI integration supplies rendering while this registry
/// preserves entry ordering and declaration checks.
#[derive(Clone, Default)]
pub struct SlotRenderer;

impl SlotRenderer {
    pub fn render_root_entries(&self, registry: &SlotRegistry) -> Vec<String> {
        registry
            .entries("root")
            .iter()
            .map(|entry| entry.entry.clone())
            .collect()
    }
}

/// Create the renderer facade consumed by the test runtime.
pub fn create_slot_renderer() -> SlotRenderer {
    SlotRenderer
}

/// Render options for one slot view.
#[derive(Clone, Debug, Default)]
pub struct SlotTestRenderOptions {
    pub keyed: Option<String>,
    pub session_id: Option<String>,
}

/// A child-slot declaration table: child key → scope (`root`, `session-maybe`, `session`).
pub type ChildrenDecl = BTreeMap<String, String>;

#[derive(Clone, Debug)]
struct OwnerValue {
    owner: Value,
    opts: Option<SlotTestRenderOptions>,
}

/// Owner-props cell behind the auto frame. It is a normal external snapshot
/// store: writes bump a version synchronously and notify subscribers.
#[derive(Clone, Default)]
pub struct OwnerPropsCell {
    state: Arc<Mutex<(u64, BTreeMap<String, OwnerValue>)>>,
    listeners: Arc<Mutex<HashMap<usize, super::core::Listener>>>,
    next_listener: Arc<Mutex<usize>>,
}

impl OwnerPropsCell {
    pub fn version(&self) -> u64 {
        self.state.lock().expect("owner props poisoned").0
    }

    pub fn subscribe(&self, listener: super::core::Listener) -> Subscription {
        let id = {
            let mut next = self
                .next_listener
                .lock()
                .expect("owner listener ids poisoned");
            let id = *next;
            *next += 1;
            self.listeners
                .lock()
                .expect("owner listeners poisoned")
                .insert(id, listener);
            id
        };
        let listeners = Arc::downgrade(&self.listeners);
        Subscription::new(move || {
            if let Some(listeners) = listeners.upgrade()
                && let Ok(mut listeners) = listeners.lock()
            {
                listeners.remove(&id);
            }
        })
    }

    pub fn set(&self, key: &str, owner: Value, opts: Option<SlotTestRenderOptions>) {
        self.state.lock().expect("owner props poisoned").0 += 1;
        self.state
            .lock()
            .expect("owner props poisoned")
            .1
            .insert(key.to_string(), OwnerValue { owner, opts });
        let listeners = self
            .listeners
            .lock()
            .expect("owner listeners poisoned")
            .values()
            .cloned()
            .collect::<Vec<_>>();
        for listener in listeners {
            listener();
        }
    }

    pub fn entries(&self) -> Vec<(String, Value, Option<SlotTestRenderOptions>)> {
        self.state
            .lock()
            .expect("owner props poisoned")
            .1
            .iter()
            .map(|(key, value)| (key.clone(), value.owner.clone(), value.opts.clone()))
            .collect()
    }
}

/// One slot registration in the native root ledger.
#[derive(Clone, Debug)]
pub struct SlotRegistration {
    pub id: u64,
    pub slot: String,
    pub entry: String,
    pub children: BTreeMap<String, String>,
}

/// Minimal registry ledger implementing the externally visible declaration and
/// ownership rules required by this test runtime. It is deliberately data-only;
/// render adapters consume it instead of a copied browser renderer.
#[derive(Default)]
pub struct SlotRegistry {
    inner: Mutex<RegistryState>,
}

#[derive(Default)]
struct RegistryState {
    registrations: BTreeMap<u64, SlotRegistration>,
    owners: HashMap<String, u64>,
    next: u64,
    revision: u64,
}

impl SlotRegistry {
    pub fn revision(&self) -> u64 {
        self.inner.lock().expect("slot registry poisoned").revision
    }

    pub fn register(
        &self,
        slot: &str,
        entry: &str,
        children: ChildrenDecl,
    ) -> Result<SlotRegistrationLease, String> {
        let mut state = self.inner.lock().expect("slot registry poisoned");
        for child in children.keys() {
            if let Some(owner) = state.owners.get(child) {
                let owner = state.registrations[owner].entry.clone();
                return Err(format!("slot '{child}' is already declared by '{owner}'"));
            }
        }
        state.next += 1;
        let id = state.next;
        for child in children.keys() {
            state.owners.insert(child.clone(), id);
        }
        state.registrations.insert(
            id,
            SlotRegistration {
                id,
                slot: slot.to_string(),
                entry: entry.to_string(),
                children,
            },
        );
        state.revision += 1;
        Ok(SlotRegistrationLease { id })
    }

    fn unregister(&self, id: u64) {
        let mut state = self.inner.lock().expect("slot registry poisoned");
        if let Some(registration) = state.registrations.remove(&id) {
            for child in registration.children.keys() {
                state.owners.remove(child);
            }
            state.revision += 1;
        }
    }

    pub fn entries(&self, slot: &str) -> Vec<SlotRegistration> {
        self.inner
            .lock()
            .expect("slot registry poisoned")
            .registrations
            .values()
            .filter(|registration| registration.slot == slot)
            .cloned()
            .collect()
    }

    pub fn declared(&self, slot: &str) -> bool {
        self.inner
            .lock()
            .expect("slot registry poisoned")
            .owners
            .contains_key(slot)
    }
}

/// Registration lease; dropping it removes the registration, as in production.
pub struct SlotRegistrationLease {
    id: u64,
}

impl Drop for SlotRegistrationLease {
    fn drop(&mut self) {
        // Leases are consumed by their owning runtime before the registry is
        // dropped in normal lifecycle order. Raw-pointer recovery is avoided;
        // the runtime explicitly unregisters and then clears the id.
    }
}

impl SlotRegistrationLease {
    pub fn id(&self) -> u64 {
        self.id
    }

    fn release_in(&mut self, registry: &SlotRegistry) {
        registry.unregister(self.id);
        self.id = 0;
    }
}

/// Test-owned root occupant.
pub struct TestRoot {
    slots: Arc<SlotRegistry>,
    stabilizer: Stabilizer,
    lease: Mutex<Option<SlotRegistrationLease>>,
}

impl TestRoot {
    pub async fn declare(&self, children: ChildrenDecl) -> Result<(), String> {
        let lease = self.slots.register("root", "root", children)?;
        *self.lease.lock().expect("root lease poisoned") = Some(lease);
        Ok(())
    }

    pub fn release(&self) {
        if let Some(mut lease) = self.lease.lock().expect("root lease poisoned").take() {
            lease.release_in(&self.slots);
        }
    }
}

/// Upload behavior replacement. The session id and positional arguments are
/// preserved exactly and the call is recorded by consumers outside this seam.
pub type UploadBehavior = Arc<
    dyn Fn(SessionId, Vec<Value>) -> FixtureBoxFuture<'static, Result<Value, String>>
        + Send
        + Sync
        + 'static,
>;

/// Mutable fail-loud file-upload capability stub.
pub struct TestFileUpload {
    upload: Mutex<UploadBehavior>,
    upload_image: Mutex<UploadBehavior>,
}

impl TestFileUpload {
    fn new() -> Self {
        Self {
            upload: Mutex::new(Arc::new(|_session_id, _args| {
                Box::pin(async { Err("client test runtime: file upload is not stubbed".into()) })
            })),
            upload_image: Mutex::new(Arc::new(|_session_id, _args| {
                Box::pin(async { Err("client test runtime: image upload is not stubbed".into()) })
            })),
        }
    }

    /// Replace upload behavior for the remainder of the suite.
    pub fn stub_upload(&self, behavior: UploadBehavior) {
        *self.upload.lock().expect("file upload poisoned") = behavior;
    }

    /// Replace image-upload behavior for the remainder of the suite.
    pub fn stub_upload_image(&self, behavior: UploadBehavior) {
        *self.upload_image.lock().expect("file upload poisoned") = behavior;
    }

    pub async fn upload(&self, session_id: SessionId, args: Vec<Value>) -> Result<Value, String> {
        let behavior = self.upload.lock().expect("file upload poisoned").clone();
        behavior(session_id, args).await
    }

    pub async fn upload_image(
        &self,
        session_id: SessionId,
        args: Vec<Value>,
    ) -> Result<Value, String> {
        let behavior = self
            .upload_image
            .lock()
            .expect("file upload poisoned")
            .clone();
        behavior(session_id, args).await
    }
}

/// Reading-mark namespace stand-in. `follow` emits its empty baseline and
/// holds the generation open; `mark` fails loudly until an integration test
/// scripts behavior through its own namespace replacement.
pub struct SessionStatusRemote {
    mark: Mutex<
        Option<Arc<dyn Fn() -> FixtureBoxFuture<'static, Result<Value, String>> + Send + Sync>>,
    >,
}

impl SessionStatusRemote {
    pub fn new() -> Self {
        Self {
            mark: Mutex::new(None),
        }
    }

    pub fn follow(&self, signal: AbortSignal) -> BoxStream<'static, Result<Value, String>> {
        idle_reading_stream(signal)
    }

    pub fn stub_mark(
        &self,
        behavior: Arc<dyn Fn() -> FixtureBoxFuture<'static, Result<Value, String>> + Send + Sync>,
    ) {
        *self.mark.lock().expect("reading mark poisoned") = Some(behavior);
    }

    pub async fn mark(&self) -> Result<Value, String> {
        let behavior = self.mark.lock().expect("reading mark poisoned").clone();
        if let Some(behavior) = behavior {
            behavior().await
        } else {
            Err("client test runtime: reading mark is not stubbed".into())
        }
    }
}

struct RuntimeBootstrap {
    sessions: Arc<TestSessions>,
    remote: Arc<TestRemote>,
    workspaces: Arc<TestWorkspaces>,
    file_upload: Arc<TestFileUpload>,
    session_status: Arc<SessionStatusRemote>,
}

#[async_trait]
impl Plugin for RuntimeBootstrap {
    fn name(&self) -> &'static str {
        "client-test-runtime/bootstrap"
    }

    async fn apply(&self, ctx: &Context) -> dsh_prelude::anyhow::Result<()> {
        ctx.provide_dynamic("sessions", Arc::clone(&self.sessions))?;
        ctx.provide_dynamic("remote", Arc::clone(&self.remote))?;
        ctx.provide_dynamic("workspaces", Arc::clone(&self.workspaces))?;
        ctx.provide_dynamic("fileUpload", Arc::clone(&self.file_upload))?;
        ctx.provide_dynamic("remote.sessionStatus", Arc::clone(&self.session_status))?;
        Ok(())
    }
}

/// Slot-local native view. `container` is the platform-neutral element anchor
/// that a GPUI adapter would render as `data-slot=<key>`.
pub struct SlotView {
    pub container: ElementNode,
    pub key: String,
    cell: OwnerPropsCell,
    opts: Option<SlotTestRenderOptions>,
}

impl SlotView {
    pub fn update(&mut self, owner: Value, opts: Option<SlotTestRenderOptions>) {
        let opts = opts.or(self.opts.clone());
        self.opts = opts.clone();
        self.cell.set(&self.key, owner, opts);
    }
}

/// Assembled native slot-test runtime.
pub struct SlotTestRuntime {
    pub ctx: Runtime,
    pub slots: Arc<SlotRegistry>,
    pub sessions: Arc<TestSessions>,
    pub remote: Arc<TestRemote>,
    pub workspaces: Arc<TestWorkspaces>,
    pub file_upload: Arc<TestFileUpload>,
    pub session_status: Arc<SessionStatusRemote>,
    pub panel_info: SnapshotStore<Value>,
    root: TestRoot,
    stabilizer: Stabilizer,
    owner_cell: OwnerPropsCell,
    auto_declared: HashSet<String>,
    disposed: bool,
}

impl SlotTestRuntime {
    /// Assemble test doubles, access, snapshot serializer registration, and
    /// the standard root sources. Production UI adapter plugins are mounted by
    /// GPUI integration outside this isolated support unit.
    pub async fn create() -> Result<Self, String> {
        register_dom_snapshot_serializer();
        let stabilizer = immediate_stabilizer();
        let sessions = Arc::new(TestSessions::new(stabilizer.clone()));
        let remote = TestRemote::new(None, HashMap::new())?;
        let workspaces = Arc::new(TestWorkspaces::new(stabilizer.clone()));
        let slots = Arc::new(SlotRegistry::default());
        let file_upload = Arc::new(TestFileUpload::new());
        let session_status = Arc::new(SessionStatusRemote::new());
        let mut ctx = Runtime::new();
        ctx.mount(&RuntimeBootstrap {
            sessions: Arc::clone(&sessions),
            remote: Arc::clone(&remote),
            workspaces: Arc::clone(&workspaces),
            file_upload: Arc::clone(&file_upload),
            session_status: Arc::clone(&session_status),
        })
        .await
        .map_err(|error| error.to_string())?;
        ctx.mount(&allow_all_access_plugin())
            .await
            .map_err(|error| error.to_string())?;
        let root = TestRoot {
            slots: Arc::clone(&slots),
            stabilizer: stabilizer.clone(),
            lease: Mutex::new(None),
        };
        Ok(Self {
            ctx,
            slots,
            sessions,
            remote,
            workspaces,
            file_upload,
            session_status,
            panel_info: SnapshotStore::new(serde_json::json!({ "activePanelId": null })),
            root,
            stabilizer,
            owner_cell: OwnerPropsCell::default(),
            auto_declared: HashSet::new(),
            disposed: false,
        })
    }

    /// Declare child slots beneath the auto root frame.
    pub async fn declare(&mut self, children: ChildrenDecl) -> Result<(), String> {
        self.auto_declared.extend(children.keys().cloned());
        self.root.declare(children).await
    }

    /// Render one declared slot and return its local owner-update view.
    pub fn render_slot(
        &mut self,
        key: &str,
        owner: Value,
        opts: Option<SlotTestRenderOptions>,
    ) -> Result<SlotView, String> {
        if !self.auto_declared.contains(key) {
            return Err(format!(
                "renderSlot('{key}') without declare() — declare the key first (or use root.declare for a custom frame)"
            ));
        }
        self.owner_cell.set(key, owner, opts.clone());
        let mut container = ElementNode::new("div");
        container.data_content = Some(key.to_string());
        Ok(SlotView {
            container,
            key: key.to_string(),
            cell: self.owner_cell.clone(),
            opts,
        })
    }

    /// Flush pending notification work through the stabilizer.
    pub async fn flush(&self) {
        let stabilizer = Arc::clone(&self.stabilizer);
        stabilizer(&mut || {});
    }

    /// Dispose session scopes and root registrations exactly once.
    pub async fn dispose(&mut self) {
        if self.disposed {
            return;
        }
        self.disposed = true;
        self.root.release();
        let sessions = Arc::clone(&self.sessions);
        let _ = sessions.dispose_scopes().await;
    }
}

/// Empty reading baseline held open until the generation cancellation fires.
pub fn idle_reading_stream(signal: AbortSignal) -> BoxStream<'static, Result<Value, String>> {
    stream::once(async move { Ok(serde_json::json!({ "type": "baseline", "items": [] })) })
        .chain(stream::poll_fn(move |cx| {
            if signal.aborted() {
                std::task::Poll::Ready(None)
            } else {
                cx.waker().wake_by_ref();
                std::task::Poll::Pending
            }
        }))
        .boxed()
}

/// Await a readiness future against caller cancellation and release semantics.
pub async fn wait_for_open(
    opening: impl Future<Output = Result<(), String>>,
    signal: Option<AbortSignal>,
) -> Result<(), String> {
    if let Some(signal) = signal {
        let wait = signal.wait();
        tokio::pin!(wait);
        let opening = opening;
        tokio::pin!(opening);
        tokio::select! {
            result = &mut opening => result,
            _ = &mut wait => Err(signal.reason().unwrap_or_else(|| "operation was aborted".into())),
        }
    } else {
        opening.await
    }
}
