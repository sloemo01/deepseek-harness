//! Browser product backend composition.
//!
//! This module is the composition root between the canonical Typert gateway and
//! the migrated Workspace/Session domain implementations. It registers real
//! Remote methods; it does not implement a parallel browser protocol.

use std::collections::HashMap;
use std::future::Future;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as SyncMutex};

use async_stream::stream;
use async_trait::async_trait;
use dsh_api_gateway::units::u001::error::RemoteFailure;
use dsh_api_gateway::units::u001::gateway::{
    GatewayInvocation, RegisteredRemoteMethod, RemoteMethodHandler, TypertGatewayDispatcher,
};
use dsh_api_gateway::units::u001::types::{
    InvocationDescriptor, InvocationParameterDescriptor, InvocationParameterSource,
    InvocationReceiver, RemoteMethodMode, TypertCodec,
};
use dsh_api_session_controller::units::u002::agent::{AgentCompositionRequest, AgentHostFacade};
use dsh_api_session_controller::units::u002::commands::CommandAgentResolver;
use dsh_api_session_controller::units::u002::composer::TurnCompositionServices;
use dsh_api_session_controller::units::u002::live::{LiveAgentHost, StaticDefaultModel};
use dsh_api_session_controller::units::u002::wire::ModelSelection as AgentModelSelection;
use dsh_api_session_controller::units::u003::wire::{
    AssistantStreamOutcome, LlmAttemptId, SessionAddress, SessionAssistantStreamFrame,
    SessionControlBaseline, SessionControlFrame, SessionCreateRequest, SessionCreateValue,
    SessionFollowFrame, SessionFollowRequest, SessionId as WireSessionId, SessionListValue,
    SessionProjectionBaseline, SessionProjectionChangeValue, SessionProjectionHints,
    SessionProjectionHintsKind, SessionProjectionsRequest, SessionProjectionsValue,
    SessionPromptRequest, SessionRenameRequest, SessionRenameValue, SessionSummary,
    SessionWireEvent, SessionWireHeader,
};
use dsh_api_session_controller::units::u010b::assistant_streams::SessionAssistantStreamsListener;
use dsh_api_workspace_controller::units::u005a::{
    WorkspaceArchiveSessionRequest, WorkspaceArchiveValue, WorkspaceBaseline,
    WorkspaceCreateRequest, WorkspaceCreateValue, WorkspaceFollowFrame, WorkspacePinSessionRequest,
    WorkspacePinValue, WorkspaceRenameRequest, WorkspaceUnarchiveSessionRequest,
    WorkspaceUnpinSessionRequest, WorkspaceValue, WorkspaceView,
};
use dsh_core::events::EventEnvelope;
use dsh_core::ids::{SessionId as CoreSessionId, SessionSeq};
use dsh_core::session_header::{SessionHeader as CoreSessionHeader, find_inherited_event_count};
use dsh_core_agent_loop::{AssistantEventType, AssistantFrame, AssistantSettlement, AttemptId};
use dsh_core_tools::units::u022a::ToolRegistry;
use dsh_session_session_persistence::{
    SessionAccess, SessionHandle, SessionPersistence, SessionPersistenceCreateOptions,
    SessionPersistenceRuntime,
};
use dsh_session_session_persistence_jsonl::JsonlCompression;
use dsh_session_session_persistence_jsonl::units::u020b::JsonlSessionPersistence;
use dsh_session_session_projection::integration::{SessionProjectionRuntime, projection_event};
use dsh_session_session_projection::units::u038a::{ProjectionEvent, ProjectionSession};
use dsh_workspace_workspace::units::u036b::{
    ArchiveSessionOptions, MemorySessionCatalog, SessionCatalog,
    SessionHeader as WorkspaceSessionHeader, SessionId as WorkspaceSessionId, WorkspaceDomainState,
    WorkspaceError, WorkspacePersistence, WorkspaceRecord, WorkspaceRegistry,
    WorkspaceRegistrySnapshot,
};
use futures::stream::{BoxStream, StreamExt};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::{Mutex, broadcast};

fn failure(code: &str, message: impl Into<String>) -> RemoteFailure {
    RemoteFailure::with_details(code, message.into(), serde_json::Map::new())
}

fn bad_request(message: impl Into<String>) -> RemoteFailure {
    failure("gateway/bad-request", message)
}

fn internal(message: impl Into<String>) -> RemoteFailure {
    failure("gateway/internal", message)
}

fn workspace_failure(error: WorkspaceError) -> RemoteFailure {
    failure("workspace/rejected", error.to_string())
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn workspace_header(header: &CoreSessionHeader) -> WorkspaceSessionHeader {
    WorkspaceSessionHeader {
        version: header.version,
        id: WorkspaceSessionId::from(header.id.as_str()),
        created_at: header.created_at as i64,
        cwd: header.cwd.clone(),
        parent_session: header
            .parent_session
            .as_ref()
            .map(|id| WorkspaceSessionId::from(id.as_str())),
        is_seeded: header.is_seeded,
        origin: header.origin.map(|_| "subagent".to_owned()),
        delegation_depth: header.delegation_depth.map(|depth| depth as u64),
        agent_preset: header.agent_preset.clone(),
    }
}

fn wire_header(header: &CoreSessionHeader) -> SessionWireHeader {
    SessionWireHeader {
        version: header.version,
        id: header.id.as_str().into(),
        created_at: header.created_at as i64,
        cwd: header.cwd.clone(),
        parent_session: header.parent_session.as_ref().map(|id| id.as_str().into()),
        is_seeded: header.is_seeded,
        origin: header
            .origin
            .map(|_| dsh_api_session_controller::units::u003::wire::SessionOrigin::Subagent),
        delegation_depth: header.delegation_depth.map(|depth| depth as u32),
        agent_preset: header.agent_preset.clone(),
    }
}

#[derive(Clone)]
enum BackendSessionStreamEvent {
    Durable(SessionWireEvent),
    Assistant(u64, SessionAssistantStreamFrame),
}

fn wire_attempt_id(attempt_id: &AttemptId) -> LlmAttemptId {
    // AttemptId is transparent over its canonical string identity but keeps the
    // inner field private to the loop crate.
    let value = serde_json::to_value(attempt_id).unwrap_or(Value::Null);
    LlmAttemptId::from(value.as_str().unwrap_or_default())
}

fn wire_assistant_frame(frame: AssistantFrame) -> SessionAssistantStreamFrame {
    match frame {
        AssistantFrame::Start {
            attempt_id,
            revision,
            position,
        } => SessionAssistantStreamFrame::Start {
            attempt_id: wire_attempt_id(&attempt_id),
            revision,
            started_after_seq: -1,
            turn: position.turn as u32,
            step: position.step as u32,
        },
        AssistantFrame::Chunk {
            attempt_id,
            revision,
            index,
            time,
            chunk,
        } => SessionAssistantStreamFrame::Chunk {
            attempt_id: wire_attempt_id(&attempt_id),
            revision,
            index: index as u64,
            time,
            chunk: serde_json::to_value(chunk).unwrap_or(Value::Null),
        },
        AssistantFrame::End {
            attempt_id,
            revision,
            index,
            outcome,
        } => SessionAssistantStreamFrame::End {
            attempt_id: wire_attempt_id(&attempt_id),
            revision,
            index: index as u64,
            outcome: match outcome {
                AssistantSettlement::Committed { event_type, seq } => {
                    AssistantStreamOutcome::Committed {
                        event_type: match event_type {
                            AssistantEventType::Message => {
                                dsh_api_session_controller::units::u003::wire::AssistantCommitEventType::Message
                            }
                            AssistantEventType::Attempt => {
                                dsh_api_session_controller::units::u003::wire::AssistantCommitEventType::Attempt
                            }
                        },
                        seq: seq.get() as i64,
                    }
                }
                AssistantSettlement::Abandoned => AssistantStreamOutcome::Abandoned,
            },
        },
    }
}

fn wire_event(event: &EventEnvelope) -> SessionWireEvent {
    SessionWireEvent {
        event_type: event.kind.clone(),
        seq: event.seq.get() as i64,
        time: event.time,
        data: event.data.clone(),
        ignorable: event.ignorable,
        source_event_seqs: event.source_event_seqs.clone(),
        surface_op: event.surface_op.clone(),
    }
}

fn event(kind: &str, seq: u64, data: Value) -> Result<EventEnvelope, RemoteFailure> {
    Ok(EventEnvelope {
        kind: kind.to_owned(),
        seq: SessionSeq::try_from(seq).map_err(|error| internal(error))?,
        time: now_ms(),
        data,
        ignorable: None,
        surface_op: if matches!(
            kind,
            "user/message"
                | "assistant/message"
                | "system/message"
                | "developer/message"
                | "tool/result"
        ) {
            Some(Value::String("append".into()))
        } else {
            None
        },
        source_event_seqs: None,
    })
}

fn workspace_view(workspace: &dsh_workspace_workspace::units::u036b::Workspace) -> WorkspaceView {
    WorkspaceView {
        workspace_id: workspace.id.as_str().to_owned(),
        path: workspace.path(),
        title: workspace.title(),
        session_ids: workspace
            .session_ids()
            .into_iter()
            .map(|id| id.as_str().to_owned())
            .collect(),
        created_at: workspace.created_at(),
        updated_at: workspace.updated_at(),
    }
}

fn write_json_atomic(path: &Path, value: &impl Serialize) -> Result<(), WorkspaceError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(WorkspaceError::from)?;
    }
    let temporary = path.with_extension(format!("tmp-{}", uuid::Uuid::new_v4().simple()));
    let bytes = serde_json::to_vec_pretty(value)
        .map_err(|error| WorkspaceError::storage(error.to_string()))?;
    let mut file = std::fs::File::create(&temporary).map_err(WorkspaceError::from)?;
    file.write_all(&bytes).map_err(WorkspaceError::from)?;
    file.sync_all().map_err(WorkspaceError::from)?;
    drop(file);
    std::fs::rename(&temporary, path).map_err(WorkspaceError::from)?;
    if let Some(parent) = path.parent()
        && let Ok(directory) = std::fs::File::open(parent)
    {
        let _ = directory.sync_all();
    }
    Ok(())
}

/// Durable file adapter for the workspace domain's explicit persistence seam.
/// The registry owns ordering and recovery; this adapter only stores the exact
/// barrier values it is handed.
struct FileWorkspacePersistence {
    root: PathBuf,
}

impl FileWorkspacePersistence {
    fn global_path(&self) -> PathBuf {
        self.root.join("global.json")
    }

    fn record_path(&self, id: &dsh_workspace_workspace::units::u036b::WorkspaceId) -> PathBuf {
        self.root
            .join("records")
            .join(format!("{}.json", id.as_str()))
    }

    fn load_snapshot(root: &Path) -> Result<WorkspaceRegistrySnapshot, WorkspaceError> {
        let global_path = root.join("global.json");
        let state = if global_path.is_file() {
            serde_json::from_slice::<WorkspaceDomainState>(
                &std::fs::read(&global_path).map_err(WorkspaceError::from)?,
            )
            .map_err(|error| {
                WorkspaceError::storage(format!("invalid workspace global state: {error}"))
            })?
        } else {
            WorkspaceDomainState::default()
        };
        let mut records = std::collections::BTreeMap::new();
        let directory = root.join("records");
        if directory.is_dir() {
            for entry in std::fs::read_dir(&directory).map_err(WorkspaceError::from)? {
                let entry = entry.map_err(WorkspaceError::from)?;
                let path = entry.path();
                if path.extension().and_then(|value| value.to_str()) != Some("json") {
                    continue;
                }
                let Some(stem) = path.file_stem().and_then(|value| value.to_str()) else {
                    continue;
                };
                let record: WorkspaceRecord =
                    serde_json::from_slice(&std::fs::read(&path).map_err(WorkspaceError::from)?)
                        .map_err(|error| {
                            WorkspaceError::storage(format!(
                                "invalid workspace record {}: {error}",
                                path.display()
                            ))
                        })?;
                records.insert(
                    dsh_workspace_workspace::units::u036b::WorkspaceId::from(stem),
                    record,
                );
            }
        }
        Ok(WorkspaceRegistrySnapshot { state, records })
    }
}

#[async_trait]
impl WorkspacePersistence for FileWorkspacePersistence {
    async fn write_global(&self, state: &WorkspaceDomainState) -> Result<(), WorkspaceError> {
        write_json_atomic(&self.global_path(), state)
    }

    async fn put_record(
        &self,
        id: &dsh_workspace_workspace::units::u036b::WorkspaceId,
        record: &WorkspaceRecord,
    ) -> Result<(), WorkspaceError> {
        write_json_atomic(&self.record_path(id), record)
    }

    async fn delete_record(
        &self,
        id: &dsh_workspace_workspace::units::u036b::WorkspaceId,
    ) -> Result<(), WorkspaceError> {
        match std::fs::remove_file(self.record_path(id)) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}

type BoxedUnitResult = Result<Value, RemoteFailure>;
type UnitFuture = Pin<Box<dyn Future<Output = BoxedUnitResult> + Send + 'static>>;
type UnitHandlerFn = Arc<dyn Fn(Vec<Value>, Arc<GatewayInvocation>) -> UnitFuture + Send + Sync>;

struct UnaryHandler {
    function: UnitHandlerFn,
}

#[async_trait]
impl RemoteMethodHandler for UnaryHandler {
    async fn invoke(
        &self,
        args: Vec<Value>,
        invocation: Arc<GatewayInvocation>,
    ) -> Result<Value, RemoteFailure> {
        (self.function)(args, invocation).await
    }
}

type StreamFuture = Pin<
    Box<
        dyn Future<
                Output = Result<
                    BoxStream<'static, Result<Option<Value>, RemoteFailure>>,
                    RemoteFailure,
                >,
            > + Send
            + 'static,
    >,
>;
type StreamHandlerFn =
    Arc<dyn Fn(Vec<Value>, Arc<GatewayInvocation>) -> StreamFuture + Send + Sync>;

struct StreamHandler {
    function: StreamHandlerFn,
}

#[async_trait]
impl RemoteMethodHandler for StreamHandler {
    async fn invoke(
        &self,
        _args: Vec<Value>,
        _invocation: Arc<GatewayInvocation>,
    ) -> Result<Value, RemoteFailure> {
        Err(failure(
            "gateway/signature-invalid",
            "stream Remote methods must be opened through the stream carrier",
        ))
    }

    async fn open_stream(
        &self,
        args: Vec<Value>,
        invocation: Arc<GatewayInvocation>,
    ) -> Result<BoxStream<'static, Result<Option<Value>, RemoteFailure>>, RemoteFailure> {
        (self.function)(args, invocation).await
    }
}

fn parameter(name: &str) -> InvocationParameterDescriptor {
    InvocationParameterDescriptor {
        name: name.to_owned(),
        wire: name.to_owned(),
        source: InvocationParameterSource::Json,
        lookup: None,
        codec: TypertCodec::SrcJson,
        accepts_undefined: true,
    }
}

fn descriptor(
    namespace: &str,
    method: &str,
    parameters: Vec<&str>,
    stream_mode: bool,
) -> InvocationDescriptor {
    InvocationDescriptor {
        id: format!("{namespace}/{method}"),
        service: "browserBackend".to_owned(),
        namespace: namespace.to_owned(),
        method: method.to_owned(),
        implementation: None,
        mode: stream_mode.then_some(RemoteMethodMode::Stream),
        invocation: InvocationReceiver::Direct,
        parameters: parameters.into_iter().map(parameter).collect(),
        uplink: None,
        cancellation: false,
        result: TypertCodec::SrcJson,
        scope: None,
    }
}

fn register_unary(
    dispatcher: &mut TypertGatewayDispatcher,
    namespace: &str,
    method: &str,
    parameters: Vec<&str>,
    function: UnitHandlerFn,
) {
    dispatcher.register(RegisteredRemoteMethod {
        descriptor: descriptor(namespace, method, parameters, false),
        resources: Vec::new(),
        handler: Arc::new(UnaryHandler { function }),
    });
}

fn register_stream(
    dispatcher: &mut TypertGatewayDispatcher,
    namespace: &str,
    method: &str,
    parameters: Vec<&str>,
    function: StreamHandlerFn,
) {
    dispatcher.register(RegisteredRemoteMethod {
        descriptor: descriptor(namespace, method, parameters, true),
        resources: Vec::new(),
        handler: Arc::new(StreamHandler { function }),
    });
}

fn decode<T: DeserializeOwned>(
    args: &[Value],
    index: usize,
    what: &str,
) -> Result<T, RemoteFailure> {
    let value = args
        .get(index)
        .cloned()
        .ok_or_else(|| bad_request(format!("missing {what}")))?;
    serde_json::from_value(value).map_err(|error| bad_request(format!("invalid {what}: {error}")))
}

fn encode(value: impl Serialize) -> Result<Value, RemoteFailure> {
    serde_json::to_value(value)
        .map_err(|error| internal(format!("result serialization failed: {error}")))
}

/// Cold-session projection facade: the registry's lazy catch-up folds the
/// persisted log in commit order, so a passive read serves exact values
/// without activating anything. The token is stable per session id for the
/// host process lifetime, so repeated reads advance the same watermark cells
/// incrementally instead of refolding — and the cells of one session never
/// duplicate. Events are shared by reference-counted slice rather than copied
/// into the facade.
struct BackendProjectionSession {
    token: u64,
    header_json: Value,
    inherited: u64,
    events: Arc<Vec<EventEnvelope>>,
}

impl ProjectionSession for BackendProjectionSession {
    fn token(&self) -> u64 {
        self.token
    }

    fn header(&self) -> Value {
        self.header_json.clone()
    }

    fn inherited_event_count(&self) -> u64 {
        self.inherited
    }

    fn seq(&self) -> u64 {
        self.events.len() as u64
    }

    fn events_since(&self, from: u64) -> Vec<ProjectionEvent> {
        self.events
            .iter()
            .skip(from as usize)
            .map(projection_event)
            .collect()
    }
}

pub struct BrowserBackend {
    workspace: WorkspaceRegistry,
    persistence: JsonlSessionPersistence,
    catalog: Arc<MemorySessionCatalog>,
    handles: Mutex<HashMap<String, Arc<dyn SessionHandle>>>,
    workspace_events: broadcast::Sender<WorkspaceFollowFrame>,
    session_events: broadcast::Sender<(String, BackendSessionStreamEvent)>,
    control_events: broadcast::Sender<SessionControlFrame>,
    projections: Arc<SessionProjectionRuntime>,
    projection_tokens: SyncMutex<HashMap<String, u64>>,
    projection_session_ids: Arc<SyncMutex<HashMap<u64, String>>>,
    next_projection_token: AtomicU64,
    live_stream_session_objects: SyncMutex<HashMap<String, u64>>,
    assistant_streams: Arc<SessionAssistantStreamsListener>,
    assistant_stream_order: Arc<SyncMutex<()>>,
    assistant_stream_publications: Arc<AtomicU64>,
    agent_host: LiveAgentHost,
    default_model: AgentModelSelection,
    home: String,
    cwd: String,
}

impl BrowserBackend {
    pub async fn open(state_root: &Path) -> Result<Arc<Self>, String> {
        let workspace_root = state_root.join("workspace");
        let session_root = state_root.join("sessions");
        std::fs::create_dir_all(&workspace_root).map_err(|error| error.to_string())?;
        std::fs::create_dir_all(&session_root).map_err(|error| error.to_string())?;
        let persistence = JsonlSessionPersistence::open_root(&session_root, JsonlCompression::Zstd)
            .map_err(|error| error.to_string())?;
        let stored = persistence
            .list()
            .await
            .map_err(|error| error.to_string())?
            .into_iter()
            .map(|snapshot| workspace_header(&snapshot.header))
            .collect::<Vec<_>>();
        let catalog = Arc::new(MemorySessionCatalog::new(stored));
        let snapshot = FileWorkspacePersistence::load_snapshot(&workspace_root)
            .map_err(|error| error.to_string())?;
        let workspace_persistence = Arc::new(FileWorkspacePersistence {
            root: workspace_root,
        });
        let workspace = WorkspaceRegistry::from_snapshot_with_persistence(
            catalog.clone() as Arc<dyn SessionCatalog>,
            snapshot,
            workspace_persistence,
        );
        workspace.start().await.map_err(|error| error.to_string())?;
        let (workspace_events, _) = broadcast::channel(256);
        let (session_events, _) = broadcast::channel(1024);
        let (control_events, _) = broadcast::channel(256);
        let projections = SessionProjectionRuntime::new();
        projections
            .register_ready_units()
            .map_err(|error| format!("projection unit registration failed: {error}"))?;
        let projection_session_ids: Arc<SyncMutex<HashMap<u64, String>>> =
            Arc::new(SyncMutex::new(HashMap::new()));
        {
            let control_sender = control_events.clone();
            let ids = Arc::clone(&projection_session_ids);
            projections
                .registry()
                .on_event_change(Box::new(move |token, changes, seq| {
                    let session_id = ids.lock().expect("poisoned").get(&token).cloned();
                    let Some(session_id) = session_id else {
                        return;
                    };
                    // A lagging or absent receiver drops the frame here; the
                    // control stream's next baseline realigns it, matching the
                    // follow streams' lagged-frame policy.
                    let _ = control_sender.send(SessionControlFrame::Projection {
                        session_id: session_id.into(),
                        seq,
                        changes: changes
                            .iter()
                            .map(|(key, value)| SessionProjectionChangeValue {
                                key: key.clone(),
                                val: value.clone(),
                            })
                            .collect(),
                    });
                }));
        }
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .display()
            .to_string();
        let cwd = std::env::current_dir()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|_| "/".to_owned());
        let default_model = AgentModelSelection {
            provider: std::env::var("DSH_BROWSER_MODEL_PROVIDER")
                .unwrap_or_else(|_| "nvidia-nim".to_owned()),
            model: std::env::var("DSH_BROWSER_MODEL")
                .unwrap_or_else(|_| "nvidia/nemotron-3.5-bolt-e4b".to_owned()),
            reasoning_effort: std::env::var("DSH_BROWSER_REASONING_EFFORT").ok(),
        };
        let persistence_runtime = SessionPersistenceRuntime::new(Arc::new(persistence.clone()));
        let agent_host = LiveAgentHost::with_persistence_runtime(
            persistence_runtime,
            Arc::new(StaticDefaultModel(default_model.clone())),
            None,
        )
        .with_turn_composition(TurnCompositionServices::nvidia_nim_smoke(Arc::new(
            ToolRegistry::new(),
        )));
        Ok(Arc::new(Self {
            workspace,
            persistence,
            catalog,
            handles: Mutex::new(HashMap::new()),
            workspace_events,
            session_events,
            control_events,
            projections,
            projection_tokens: SyncMutex::new(HashMap::new()),
            projection_session_ids,
            next_projection_token: AtomicU64::new(1),
            live_stream_session_objects: SyncMutex::new(HashMap::new()),
            assistant_streams: Arc::new(SessionAssistantStreamsListener::new()),
            assistant_stream_order: Arc::new(SyncMutex::new(())),
            assistant_stream_publications: Arc::new(AtomicU64::new(0)),
            agent_host,
            default_model,
            home,
            cwd,
        }))
    }

    /// Stable runtime token for one session id. Tokens are never reused across
    /// distinct sessions, so watermark cells of different sessions cannot
    /// alias; the maps grow only with the number of distinct sessions served,
    /// which the durable session set already bounds.
    fn projection_token(&self, session_id: &str) -> u64 {
        let mut tokens = self.projection_tokens.lock().expect("poisoned");
        if let Some(token) = tokens.get(session_id) {
            return *token;
        }
        let token = self.next_projection_token.fetch_add(1, Ordering::Relaxed);
        tokens.insert(session_id.to_owned(), token);
        self.projection_session_ids
            .lock()
            .expect("poisoned")
            .insert(token, session_id.to_owned());
        token
    }

    /// Forward committed events from the exact live Session object into the
    /// browser follow fanout. Persistence-backed agent writes do not pass
    /// through `append_events`, so without this edge the stream only learned
    /// about rare host-side mutations and missed every running turn.
    fn install_live_session_event_forwarding(&self, session_id: &str) {
        let id = CoreSessionId::from(session_id);
        let Some(agent) = self.agent_host.live_registry().get(&id) else {
            return;
        };
        let session = agent.session();
        let object_id = session.object_id();
        {
            let mut objects = self.live_stream_session_objects.lock().expect("poisoned");
            if objects.get(session_id) == Some(&object_id) {
                return;
            }
            objects.insert(session_id.to_owned(), object_id);
        }
        let sender = self.session_events.clone();
        let session_id_owned = session_id.to_owned();
        session.observe(Arc::new(move |event| {
            let _ = sender.send((
                session_id_owned.clone(),
                BackendSessionStreamEvent::Durable(wire_event(event)),
            ));
        }));
        if let Some(composer) = self.agent_host.facade_for(agent.clone()).turn_composer() {
            let sender = self.session_events.clone();
            let streams = self.assistant_streams.clone();
            let session_id_owned = session_id.to_owned();
            let agent_for_seq = agent.clone();
            let order = self.assistant_stream_order.clone();
            let publications = self.assistant_stream_publications.clone();
            composer.frames().observe(move |frame| {
                let mut wire = wire_assistant_frame(frame);
                let session_seq = agent_for_seq
                    .events()
                    .last()
                    .map_or(0, |event| event.seq.get() + 1)
                    as i64;
                let durable_cursor = if session_seq == 0 {
                    -1
                } else {
                    session_seq - 1
                };
                if let SessionAssistantStreamFrame::Start {
                    started_after_seq, ..
                } = &mut wire
                {
                    *started_after_seq = durable_cursor;
                }
                let publication = {
                    let _guard = order.lock().expect("poisoned");
                    streams.accept_agent_frame(
                        &WireSessionId::from(session_id_owned.as_str()),
                        &wire,
                        session_seq,
                    );
                    publications.fetch_add(1, Ordering::SeqCst) + 1
                };
                let _ = sender.send((
                    session_id_owned.clone(),
                    BackendSessionStreamEvent::Assistant(publication, wire),
                ));
            });
        }
    }

    /// One cold projection facade over a session's already-read events.
    fn projection_facade(
        &self,
        session_id: &str,
        header: &CoreSessionHeader,
        events: Arc<Vec<EventEnvelope>>,
    ) -> BackendProjectionSession {
        BackendProjectionSession {
            token: self.projection_token(session_id),
            header_json: serde_json::to_value(header).unwrap_or(Value::Null),
            inherited: find_inherited_event_count(&events).get(),
            events,
        }
    }

    /// Exact projection baseline at the session's current cursor. The
    /// registry's watermark cells advance incrementally across calls, so a
    /// repeated read folds only events committed since the previous read.
    fn projection_baseline(&self, facade: &BackendProjectionSession) -> SessionProjectionBaseline {
        let snapshot = self.projections.registry().snapshot(facade, None);
        SessionProjectionBaseline {
            as_of_seq: snapshot.as_of_seq,
            values: snapshot.values.into_iter().collect(),
        }
    }

    /// Summary-scoped projection hints for one list row, or `None` when no
    /// summary key carries a value — the oracle's `hintsOf` empty-block rule.
    /// The fold is exact rather than cache-served, so the watermark is in the
    /// session's own sequence space and the kind is `sequenced`.
    fn projection_hints(
        &self,
        facade: &BackendProjectionSession,
    ) -> Option<SessionProjectionHints> {
        let keys = self.projections.registry().summary_keys();
        let snapshot = self.projections.registry().snapshot(facade, Some(&keys));
        if snapshot.values.is_empty() {
            return None;
        }
        Some(SessionProjectionHints {
            kind: SessionProjectionHintsKind::Sequenced,
            as_of_seq: snapshot.as_of_seq,
            values: snapshot.values.into_iter().collect(),
        })
    }

    fn baseline(&self) -> WorkspaceBaseline {
        WorkspaceBaseline {
            items: self.workspace.list().iter().map(workspace_view).collect(),
            archived_session_ids: self
                .workspace
                .archived_session_ids()
                .into_iter()
                .map(|id| id.as_str().to_owned())
                .collect(),
            pinned_session_ids: self
                .workspace
                .pinned_session_ids()
                .into_iter()
                .map(|id| id.as_str().to_owned())
                .collect(),
        }
    }

    fn emit_workspace(&self, frame: WorkspaceFollowFrame) {
        let _ = self.workspace_events.send(frame);
    }

    fn emit_workspace_upsert(&self, workspace: &dsh_workspace_workspace::units::u036b::Workspace) {
        self.emit_workspace(WorkspaceFollowFrame::Upsert {
            workspace: Box::new(workspace_view(workspace)),
        });
    }

    fn emit_archive_pin(&self) {
        let baseline = self.baseline();
        self.emit_workspace(WorkspaceFollowFrame::Archived {
            archived_session_ids: baseline.archived_session_ids.clone(),
        });
        self.emit_workspace(WorkspaceFollowFrame::Pinned {
            pinned_session_ids: baseline.pinned_session_ids,
        });
    }

    fn remember_stored_header(&self, header: &CoreSessionHeader) {
        // The startup stored list comes from durable persistence. Newly created
        // handles are live for the rest of this host process, and the next boot
        // rediscovers their flushed headers through persistence.
        self.catalog.add_live(workspace_header(header));
    }

    async fn open_write_handle(
        &self,
        session_id: &str,
    ) -> Result<Arc<dyn SessionHandle>, RemoteFailure> {
        if let Some(handle) = self.handles.lock().await.get(session_id).cloned() {
            return Ok(handle);
        }
        let id = CoreSessionId::from(session_id);
        let handle = self
            .persistence
            .open(&id, SessionAccess::Write)
            .await
            .map_err(|error| failure("session/unavailable", error.to_string()))?;
        let handle: Arc<dyn SessionHandle> = Arc::from(handle);
        self.handles
            .lock()
            .await
            .insert(session_id.to_owned(), handle.clone());
        Ok(handle)
    }

    async fn read_session(
        &self,
        session_id: &str,
    ) -> Result<(CoreSessionHeader, Vec<EventEnvelope>), RemoteFailure> {
        let id = CoreSessionId::from(session_id);
        let handle = self
            .persistence
            .open(&id, SessionAccess::Read)
            .await
            .map_err(|error| failure("session/not-found", error.to_string()))?;
        let header = handle.header().clone();
        let mut events = Vec::new();
        let mut offset = 0u64;
        loop {
            let page = handle
                .read(offset, Some(512))
                .await
                .map_err(|error| failure("session/read-failed", error.to_string()))?;
            let count = page.events.len();
            events.extend(page.events);
            if count < 512 {
                break;
            }
            offset += count as u64;
        }
        Ok((header, events))
    }

    async fn append_events(
        &self,
        session_id: &str,
        events: Vec<EventEnvelope>,
    ) -> Result<(), RemoteFailure> {
        if events.is_empty() {
            return Ok(());
        }
        let handle = self.open_write_handle(session_id).await?;
        handle
            .append(&events)
            .await
            .map_err(|error| failure("session/write-failed", error.to_string()))?;
        handle
            .flush()
            .await
            .map_err(|error| failure("session/write-failed", error.to_string()))?;
        // Drive the projection registry synchronously at the commit point so
        // per-event control frames reflect every committed event. The facade
        // re-reads the durable log because a cold cell must fold the full
        // prefix before the new event; a warm cell advances incrementally and
        // the prefix read serves only its watermark catch-up. Appends are
        // rare host operations (rename today), so the re-read is bounded by
        // the session's own size.
        if let Ok((header, full)) = self.read_session(session_id).await {
            let facade = self.projection_facade(session_id, &header, Arc::new(full));
            for item in &events {
                self.projections
                    .registry()
                    .drive(&facade, &projection_event(item));
            }
        }
        for item in &events {
            let _ = self.session_events.send((
                session_id.to_owned(),
                BackendSessionStreamEvent::Durable(wire_event(item)),
            ));
        }
        Ok(())
    }

    async fn session_events(&self, request: Value) -> Result<Value, RemoteFailure> {
        let session_id = request
            .get("address")
            .and_then(|address| address.get("sessionId"))
            .and_then(Value::as_str)
            .ok_or_else(|| bad_request("session/events requires address.sessionId"))?;
        let max_messages = request
            .get("maxMessages")
            .and_then(Value::as_u64)
            .unwrap_or(128) as usize;
        let (_header, events) = self.read_session(session_id).await?;
        let start = events.len().saturating_sub(max_messages);
        encode(json!({
            "records": events[start..]
                .iter()
                .map(|event| json!({ "event": wire_event(event) }))
                .collect::<Vec<_>>(),
        }))
    }

    /// One non-activating projection read: the exact sequenced baseline at
    /// the session's current cursor. The oracle's migration-required arm has
    /// no analogue here because this host folds exactly rather than serving
    /// persisted-cache hints.
    async fn session_projections(
        &self,
        request: SessionProjectionsRequest,
    ) -> Result<Value, RemoteFailure> {
        let session_id = request.session_id.as_str().to_owned();
        let (header, events) = self.read_session(&session_id).await?;
        let facade = self.projection_facade(&session_id, &header, Arc::new(events));
        let baseline = self.projection_baseline(&facade);
        encode(Some(SessionProjectionsValue::Sequenced {
            as_of_seq: baseline.as_of_seq,
            values: baseline.values,
        }))
    }

    /// Host-wide live control stream: one baseline of every live (open-handle)
    /// session's projections followed by per-event projection frames. The
    /// browser backend's live set is the open write-handle set — the analogue
    /// of the oracle's attached-session list, since no agent runtime activates
    /// sessions here yet.
    async fn session_control_stream(
        &self,
    ) -> Result<BoxStream<'static, Result<Option<Value>, RemoteFailure>>, RemoteFailure> {
        let mut receiver = self.control_events.subscribe();
        let mut blocks = std::collections::BTreeMap::new();
        for session_id in self
            .handles
            .lock()
            .await
            .keys()
            .cloned()
            .collect::<Vec<_>>()
        {
            if let Ok((header, events)) = self.read_session(&session_id).await {
                let facade = self.projection_facade(&session_id, &header, Arc::new(events));
                let baseline = self.projection_baseline(&facade);
                blocks.insert(session_id.into(), baseline);
            }
        }
        Ok(stream! {
            yield Ok(Some(serde_json::to_value(SessionControlFrame::Baseline {
                value: SessionControlBaseline { projections: blocks },
            }).unwrap_or(Value::Null)));
            loop {
                match receiver.recv().await {
                    Ok(frame) => yield Ok(Some(serde_json::to_value(frame).unwrap_or(Value::Null))),
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        yield Err(failure("gateway/internal", "session control stream lagged"));
                        break;
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
        .boxed())
    }

    async fn workspace_initialize_default(&self) -> Result<Value, RemoteFailure> {
        let home = self.home.clone();
        let cwd = self.cwd.clone();
        let workspace = self
            .workspace
            .initialize_default(move || async move {
                Ok(
                    if tokio::fs::metadata(&home)
                        .await
                        .is_ok_and(|meta| meta.is_dir())
                    {
                        home
                    } else {
                        cwd
                    },
                )
            })
            .await
            .map_err(workspace_failure)?;
        if let Some(workspace) = &workspace {
            self.emit_workspace_upsert(workspace);
        }
        encode(json!({
            "workspace": workspace.as_ref().map(workspace_view),
            "created": workspace.is_some(),
        }))
    }

    async fn workspace_create(
        &self,
        request: WorkspaceCreateRequest,
    ) -> Result<Value, RemoteFailure> {
        if request.path.trim().is_empty() {
            return Err(bad_request("workspace/create requires a non-empty path"));
        }
        let before = self
            .workspace
            .resolve_by_path(&request.path)
            .await
            .map_err(workspace_failure)?
            .map(|workspace| workspace.id.as_str().to_owned());
        let workspace = self
            .workspace
            .create(&request.path, None)
            .await
            .map_err(workspace_failure)?;
        let view = workspace_view(&workspace);
        self.emit_workspace_upsert(&workspace);
        encode(WorkspaceCreateValue {
            workspace: view,
            created: before != Some(workspace.id.as_str().to_owned()),
        })
    }

    async fn workspace_rename(
        &self,
        request: WorkspaceRenameRequest,
    ) -> Result<Value, RemoteFailure> {
        if request.title.trim().is_empty() {
            return Err(bad_request("workspace/rename requires a non-empty title"));
        }
        let id =
            dsh_workspace_workspace::units::u036b::WorkspaceId::from(request.workspace_id.as_str());
        let workspace = self.workspace.get(&id).ok_or_else(|| {
            failure(
                "workspace/not-found",
                format!("unknown workspace '{}'", request.workspace_id),
            )
        })?;
        workspace
            .set_title(request.title)
            .await
            .map_err(workspace_failure)?;
        self.emit_workspace_upsert(&workspace);
        encode(WorkspaceValue {
            workspace: workspace_view(&workspace),
        })
    }

    async fn workspace_archive(
        &self,
        request: WorkspaceArchiveSessionRequest,
        archive: bool,
    ) -> Result<Value, RemoteFailure> {
        let session = WorkspaceSessionId::from(request.session_id.as_str());
        if archive {
            self.workspace
                .archive_session(
                    session,
                    ArchiveSessionOptions {
                        stop_activity: request.stop_activity.unwrap_or(false),
                    },
                )
                .await
        } else {
            self.workspace.unarchive_session(session).await
        }
        .map_err(workspace_failure)?;
        self.emit_archive_pin();
        encode(WorkspaceArchiveValue {
            archived_session_ids: self
                .workspace
                .archived_session_ids()
                .into_iter()
                .map(|id| id.as_str().to_owned())
                .collect(),
        })
    }

    async fn workspace_unarchive(
        &self,
        request: WorkspaceUnarchiveSessionRequest,
    ) -> Result<Value, RemoteFailure> {
        self.workspace_archive(
            WorkspaceArchiveSessionRequest {
                session_id: request.session_id,
                stop_activity: None,
            },
            false,
        )
        .await
    }

    async fn workspace_pin(
        &self,
        request: WorkspacePinSessionRequest,
        pin: bool,
    ) -> Result<Value, RemoteFailure> {
        let session = WorkspaceSessionId::from(request.session_id.as_str());
        if pin {
            self.workspace.pin_session(session).await
        } else {
            self.workspace.unpin_session(session).await
        }
        .map_err(workspace_failure)?;
        self.emit_archive_pin();
        encode(WorkspacePinValue {
            pinned_session_ids: self
                .workspace
                .pinned_session_ids()
                .into_iter()
                .map(|id| id.as_str().to_owned())
                .collect(),
        })
    }

    async fn workspace_unpin(
        &self,
        request: WorkspaceUnpinSessionRequest,
    ) -> Result<Value, RemoteFailure> {
        self.workspace_pin(
            WorkspacePinSessionRequest {
                session_id: request.session_id,
            },
            false,
        )
        .await
    }

    fn workspace_follow_stream(&self) -> BoxStream<'static, Result<Option<Value>, RemoteFailure>> {
        let baseline = self.baseline();
        let mut receiver = self.workspace_events.subscribe();
        stream! {
            yield Ok(Some(serde_json::to_value(WorkspaceFollowFrame::Baseline { value: Box::new(baseline) }).unwrap_or(Value::Null)));
            loop {
                match receiver.recv().await {
                    Ok(frame) => yield Ok(Some(serde_json::to_value(frame).unwrap_or(Value::Null))),
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        yield Err(failure("gateway/internal", "workspace follow stream lagged"));
                        break;
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
        .boxed()
    }

    async fn session_list(&self) -> Result<Value, RemoteFailure> {
        let snapshots = self
            .persistence
            .list()
            .await
            .map_err(|error| failure("session/list-failed", error.to_string()))?;
        let mut items = Vec::new();
        for snapshot in snapshots {
            let mut updated_at = snapshot.header.created_at as i64;
            let mut blank = snapshot.event_count.unwrap_or(0) == 0;
            let mut projections = None;
            if let Ok((header, events)) = self.read_session(snapshot.header.id.as_str()).await {
                if let Some(last) = events.last() {
                    updated_at = last.time;
                }
                blank = !events.iter().any(|event| event.kind == "user/message");
                let facade =
                    self.projection_facade(snapshot.header.id.as_str(), &header, Arc::new(events));
                projections = self.projection_hints(&facade);
            }
            items.push(SessionSummary {
                agent_available: self
                    .handles
                    .lock()
                    .await
                    .contains_key(snapshot.header.id.as_str()),
                format_status: None,
                session_id: snapshot.header.id.as_str().into(),
                updated_at,
                running: false,
                blank,
                parent_session_id: snapshot
                    .header
                    .parent_session
                    .as_ref()
                    .map(|id| id.as_str().into()),
                origin: snapshot.header.origin.map(|_| {
                    dsh_api_session_controller::units::u003::wire::SessionOrigin::Subagent
                }),
                cwd: snapshot.header.cwd.clone(),
                projections,
            });
        }
        items.sort_by(|left, right| right.updated_at.cmp(&left.updated_at));
        encode(SessionListValue { items })
    }

    async fn session_create(&self, request: SessionCreateRequest) -> Result<Value, RemoteFailure> {
        let workspace = if let Some(workspace_id) = &request.workspace_id {
            let id =
                dsh_workspace_workspace::units::u036b::WorkspaceId::from(workspace_id.as_str());
            Some(self.workspace.get(&id).ok_or_else(|| {
                failure(
                    "workspace/not-found",
                    format!("unknown workspace '{workspace_id}'"),
                )
            })?)
        } else {
            None
        };
        let cwd = if let Some(workspace) = &workspace {
            workspace.path()
        } else if let Some(cwd) = &request.cwd {
            tokio::fs::canonicalize(cwd)
                .await
                .map_err(|error| {
                    bad_request(format!("session cwd '{cwd}' does not resolve: {error}"))
                })?
                .display()
                .to_string()
        } else {
            return Err(bad_request("session/create requires workspaceId or cwd"));
        };
        if !tokio::fs::metadata(&cwd)
            .await
            .map_err(|error| bad_request(format!("session cwd '{cwd}' is unavailable: {error}")))?
            .is_dir()
        {
            return Err(bad_request(format!(
                "session cwd '{cwd}' is not a directory"
            )));
        }
        let id = request
            .session_id
            .as_ref()
            .map(|id| CoreSessionId::from(id.as_str()))
            .unwrap_or_default();
        let mut header = CoreSessionHeader::new(id.clone(), now_ms() as u64);
        header.cwd = Some(cwd);
        header.agent_preset = request.agent_preset.clone();
        header
            .validate(Some(&id))
            .map_err(|error| bad_request(error.to_string()))?;
        let handle = self
            .persistence
            .create(header.clone(), SessionPersistenceCreateOptions::default())
            .await
            .map_err(|error| failure("session/create-failed", error.to_string()))?;
        handle
            .flush()
            .await
            .map_err(|error| failure("session/create-failed", error.to_string()))?;
        // Close the constructor write handle before returning. Agent activation
        // resumes the durable session through SessionPersistenceRuntime and must
        // be the sole writer while a turn is live.
        handle
            .close()
            .await
            .map_err(|error| failure("session/create-failed", error.to_string()))?;
        self.remember_stored_header(&header);
        if let Some(workspace) = &workspace {
            workspace
                .attach_session(WorkspaceSessionId::from(id.as_str()))
                .await
                .map_err(workspace_failure)?;
            self.emit_workspace_upsert(workspace);
        }
        encode(SessionCreateValue {
            session_id: id.as_str().into(),
            agent_preset: request.agent_preset,
        })
    }

    async fn session_rename(&self, request: SessionRenameRequest) -> Result<Value, RemoteFailure> {
        if request.title.trim().is_empty() {
            return Err(bad_request("session/rename requires a non-empty title"));
        }
        let (_header, events) = self.read_session(request.session_id.as_str()).await?;
        let seq = events.len() as u64;
        let item = event(
            "session/title",
            seq,
            json!({"title":request.title,"messageSeqs":[],"source":{"kind":"user"}}),
        )?;
        self.append_events(request.session_id.as_str(), vec![item])
            .await?;
        encode(SessionRenameValue {
            title: request.title,
            seq: seq as i64,
        })
    }

    async fn session_prompt(&self, request: SessionPromptRequest) -> Result<Value, RemoteFailure> {
        let text = request
            .content
            .iter()
            .filter_map(|part| match part {
                dsh_api_session_controller::units::u003::wire::PromptContentPart::Text { text } => {
                    Some(text.clone())
                }
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        if text.trim().is_empty() {
            return Err(failure(
                "session/prompt-rejected",
                "only text prompt content is supported by the Rust browser backend composition so far",
            ));
        }
        self.read_session(request.session_id.as_str()).await?;
        let composition = AgentCompositionRequest {
            session_id: request.session_id.as_str().to_owned(),
            cwd: None,
            seed_events: None,
            parent_source: None,
            inherited_event_count: None,
            agent_preset: None,
            model: self.default_model.clone(),
            is_seeded: false,
        };
        if AgentHostFacade::live_agent(&self.agent_host, request.session_id.as_str()).is_none() {
            AgentHostFacade::resume_agent(&self.agent_host, composition)
                .await
                .map_err(|error| failure("session/agent-unavailable", error.to_string()))?;
        }
        self.install_live_session_event_forwarding(request.session_id.as_str());
        let agent = CommandAgentResolver::live_agent(&self.agent_host, request.session_id.as_str())
            .ok_or_else(|| {
                failure(
                    "session/agent-unavailable",
                    format!(
                        "session \"{}\" is not live after activation",
                        request.session_id.as_str()
                    ),
                )
            })?;
        let content = request
            .content
            .iter()
            .filter_map(|part| match part {
                dsh_api_session_controller::units::u003::wire::PromptContentPart::Text { text } => {
                    Some(json!({ "type": "text", "text": text }))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        let raw = json!({
            "id": uuid::Uuid::new_v4().to_string(),
            "role": "user",
            "content": content,
            "source": {
                "kind": "user",
                "rpcId": request.request_id.as_str(),
                "clientTimeZone": request.client_time_zone,
            },
        });
        let delivery =
            if request.mode == dsh_api_session_controller::units::u003::wire::PromptMode::Steer {
                agent.steer(raw)
            } else {
                agent.followup(raw)
            };
        delivery.map_err(|reason| {
            failure("session/agent-busy", format!("prompt rejected: {reason}"))
        })?;
        encode(json!({ "accepted": true }))
    }

    async fn session_cancel(&self, session_id: String) -> Result<Value, RemoteFailure> {
        self.read_session(&session_id).await?;
        let Some(agent) = CommandAgentResolver::live_agent(&self.agent_host, &session_id) else {
            return Err(failure(
                "session/not-found",
                format!("session \"{session_id}\" not found (not attached)"),
            ));
        };
        agent.cancel_user_keep_inbox().map_err(|reason| {
            failure("session/agent-busy", format!("prompt rejected: {reason}"))
        })?;
        encode(json!({"accepted": true}))
    }

    async fn session_follow_stream(
        &self,
        request: SessionFollowRequest,
    ) -> Result<BoxStream<'static, Result<Option<Value>, RemoteFailure>>, RemoteFailure> {
        let session_id = match request.address {
            SessionAddress::Session { session_id } => session_id,
            SessionAddress::Subagent { .. } => {
                return Err(failure(
                    "session/unavailable",
                    "subagent follow is not composed by the Rust browser backend yet",
                ));
            }
        };
        // Subscribe before snapshot assembly, then suppress replayed seqs in
        // the stream. This closes the read/subscribe race without depending on
        // the client to tolerate duplicate durable events.
        let mut receiver = self.session_events.subscribe();
        let core_id = CoreSessionId::from(session_id.as_str());
        if request.activate == Some(true) && self.agent_host.live_registry().get(&core_id).is_none()
        {
            AgentHostFacade::resume_agent(
                &self.agent_host,
                AgentCompositionRequest {
                    session_id: session_id.as_str().to_owned(),
                    cwd: None,
                    seed_events: None,
                    parent_source: None,
                    inherited_event_count: None,
                    agent_preset: None,
                    model: self.default_model.clone(),
                    is_seeded: false,
                },
            )
            .await
            .map_err(|error| failure("session/agent-unavailable", error.to_string()))?;
        }
        self.install_live_session_event_forwarding(session_id.as_str());
        let (header, events) = if let Some(agent) = self.agent_host.live_registry().get(&core_id) {
            (agent.header(), agent.events())
        } else {
            self.read_session(session_id.as_str()).await?
        };
        let cursor = events
            .last()
            .map(|event| event.seq.get() as i64)
            .unwrap_or(-1);
        let events = Arc::new(events);
        let facade = self.projection_facade(session_id.as_str(), &header, Arc::clone(&events));
        let projections = self.projection_baseline(&facade);
        let records = events
            .iter()
            .map(
                |event| dsh_api_session_controller::units::u003::wire::SessionEventEntry {
                    event: wire_event(event),
                },
            )
            .collect::<Vec<_>>();
        let (assistant_stream, assistant_baseline_publication) =
            if request.assistant_stream == Some(true) {
                let _guard = self.assistant_stream_order.lock().expect("poisoned");
                (
                    Some(
                        self.assistant_streams
                            .snapshot_for(&WireSessionId::from(session_id.as_str())),
                    ),
                    self.assistant_stream_publications.load(Ordering::SeqCst),
                )
            } else {
                (None, 0)
            };
        let snapshot = SessionFollowFrame::Snapshot {
            header: wire_header(&header),
            cursor,
            records,
            has_more: false,
            projections,
            assistant_stream,
        };
        let session_key = session_id.as_str().to_owned();
        let mut stream_cursor = cursor;
        let mut assistant_cursor = assistant_baseline_publication;
        let include_assistant = request.assistant_stream == Some(true);
        Ok(stream! {
            yield Ok(Some(serde_json::to_value(snapshot).unwrap_or(Value::Null)));
            loop {
                match receiver.recv().await {
                    Ok((id, BackendSessionStreamEvent::Durable(event))) if id == session_key => {
                        if event.seq > stream_cursor {
                            stream_cursor = event.seq;
                            yield Ok(Some(serde_json::to_value(SessionFollowFrame::Event { event }).unwrap_or(Value::Null)));
                        }
                    }
                    Ok((id, BackendSessionStreamEvent::Assistant(publication, frame))) if id == session_key => {
                        if include_assistant && publication > assistant_cursor {
                            assistant_cursor = publication;
                            yield Ok(Some(serde_json::to_value(SessionFollowFrame::AssistantStream { frame }).unwrap_or(Value::Null)));
                        }
                    }
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        yield Err(failure("gateway/internal", "session follow stream lagged"));
                        break;
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }.boxed())
    }
}

pub fn state_root() -> PathBuf {
    if let Some(path) = std::env::var_os("DSH_WEB_STATE_DIR").filter(|value| !value.is_empty()) {
        return PathBuf::from(path);
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    home.join(".dsh").join("web-backend")
}

pub async fn compose_dispatcher() -> Result<(TypertGatewayDispatcher, Arc<BrowserBackend>), String>
{
    let backend = BrowserBackend::open(&state_root()).await?;
    Ok((compose_dispatcher_with_backend(backend.clone()), backend))
}

pub fn compose_dispatcher_with_backend(backend: Arc<BrowserBackend>) -> TypertGatewayDispatcher {
    let mut dispatcher = TypertGatewayDispatcher::new();

    register_unary(&mut dispatcher, "workspace", "initializeDefault", vec![], {
        let backend = backend.clone();
        Arc::new(move |_args, _invocation| {
            let backend = backend.clone();
            Box::pin(async move { backend.workspace_initialize_default().await })
        })
    });
    register_unary(&mut dispatcher, "workspace", "create", vec!["request"], {
        let backend = backend.clone();
        Arc::new(move |args, _invocation| {
            let backend = backend.clone();
            Box::pin(async move {
                let request = decode(&args, 0, "workspace/create request")?;
                backend.workspace_create(request).await
            })
        })
    });
    register_unary(&mut dispatcher, "workspace", "rename", vec!["request"], {
        let backend = backend.clone();
        Arc::new(move |args, _invocation| {
            let backend = backend.clone();
            Box::pin(async move {
                let request = decode(&args, 0, "workspace/rename request")?;
                backend.workspace_rename(request).await
            })
        })
    });
    register_unary(
        &mut dispatcher,
        "workspace",
        "archiveSession",
        vec!["request"],
        {
            let backend = backend.clone();
            Arc::new(move |args, _invocation| {
                let backend = backend.clone();
                Box::pin(async move {
                    let request = decode(&args, 0, "workspace/archiveSession request")?;
                    backend.workspace_archive(request, true).await
                })
            })
        },
    );
    register_unary(
        &mut dispatcher,
        "workspace",
        "unarchiveSession",
        vec!["request"],
        {
            let backend = backend.clone();
            Arc::new(move |args, _invocation| {
                let backend = backend.clone();
                Box::pin(async move {
                    let request = decode(&args, 0, "workspace/unarchiveSession request")?;
                    backend.workspace_unarchive(request).await
                })
            })
        },
    );
    register_unary(
        &mut dispatcher,
        "workspace",
        "pinSession",
        vec!["request"],
        {
            let backend = backend.clone();
            Arc::new(move |args, _invocation| {
                let backend = backend.clone();
                Box::pin(async move {
                    let request = decode(&args, 0, "workspace/pinSession request")?;
                    backend.workspace_pin(request, true).await
                })
            })
        },
    );
    register_unary(
        &mut dispatcher,
        "workspace",
        "unpinSession",
        vec!["request"],
        {
            let backend = backend.clone();
            Arc::new(move |args, _invocation| {
                let backend = backend.clone();
                Box::pin(async move {
                    let request = decode(&args, 0, "workspace/unpinSession request")?;
                    backend.workspace_unpin(request).await
                })
            })
        },
    );
    register_stream(&mut dispatcher, "workspace", "follow", vec![], {
        let backend = backend.clone();
        Arc::new(move |_args, _invocation| {
            let backend = backend.clone();
            Box::pin(async move { Ok(backend.workspace_follow_stream()) })
        })
    });

    register_unary(&mut dispatcher, "session", "list", vec!["_request"], {
        let backend = backend.clone();
        Arc::new(move |_args, _invocation| {
            let backend = backend.clone();
            Box::pin(async move { backend.session_list().await })
        })
    });
    register_unary(&mut dispatcher, "session", "create", vec!["request"], {
        let backend = backend.clone();
        Arc::new(move |args, _invocation| {
            let backend = backend.clone();
            Box::pin(async move {
                let request = decode(&args, 0, "session/create request")?;
                backend.session_create(request).await
            })
        })
    });
    register_unary(&mut dispatcher, "session", "rename", vec!["request"], {
        let backend = backend.clone();
        Arc::new(move |args, _invocation| {
            let backend = backend.clone();
            Box::pin(async move {
                let request = decode(&args, 0, "session/rename request")?;
                backend.session_rename(request).await
            })
        })
    });
    register_unary(&mut dispatcher, "session", "prompt", vec!["request"], {
        let backend = backend.clone();
        Arc::new(move |args, _invocation| {
            let backend = backend.clone();
            Box::pin(async move {
                let request = decode(&args, 0, "session/prompt request")?;
                backend.session_prompt(request).await
            })
        })
    });
    register_unary(&mut dispatcher, "session", "events", vec!["request"], {
        let backend = backend.clone();
        Arc::new(move |args, _invocation| {
            let backend = backend.clone();
            Box::pin(async move {
                let request = decode(&args, 0, "session/events request")?;
                backend.session_events(request).await
            })
        })
    });
    register_unary(&mut dispatcher, "session", "cancel", vec!["request"], {
        let backend = backend.clone();
        Arc::new(move |args, _invocation| {
            let backend = backend.clone();
            Box::pin(async move {
                let request: dsh_api_session_controller::units::u003::wire::SessionCancelRequest =
                    decode(&args, 0, "session/cancel request")?;
                backend
                    .session_cancel(request.session_id.as_str().to_owned())
                    .await
            })
        })
    });
    register_stream(&mut dispatcher, "session", "follow", vec!["request"], {
        let backend = backend.clone();
        Arc::new(move |args, _invocation| {
            let backend = backend.clone();
            Box::pin(async move {
                let request = decode(&args, 0, "session/follow request")?;
                backend.session_follow_stream(request).await
            })
        })
    });
    register_unary(
        &mut dispatcher,
        "session",
        "projections",
        vec!["request"],
        {
            let backend = backend.clone();
            Arc::new(move |args, _invocation| {
                let backend = backend.clone();
                Box::pin(async move {
                    let request = decode(&args, 0, "session/projections request")?;
                    backend.session_projections(request).await
                })
            })
        },
    );
    register_stream(&mut dispatcher, "session", "control", vec![], {
        let backend = backend.clone();
        Arc::new(move |_args, _invocation| {
            let backend = backend.clone();
            Box::pin(async move { backend.session_control_stream().await })
        })
    });

    dispatcher
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_root() -> PathBuf {
        std::env::temp_dir().join(format!("dsh-web-projection-test-{}", uuid::Uuid::new_v4()))
    }

    async fn backend_with_session() -> (Arc<BrowserBackend>, String, PathBuf) {
        let root = test_root();
        let backend = BrowserBackend::open(&root).await.expect("open backend");
        let created = backend
            .session_create(SessionCreateRequest {
                workspace_id: None,
                cwd: Some(std::env::temp_dir().display().to_string()),
                session_id: None,
                agent_preset: None,
            })
            .await
            .expect("create session");
        let session_id = created["sessionId"]
            .as_str()
            .expect("session id")
            .to_owned();
        (backend, session_id, root)
    }

    #[tokio::test]
    async fn projections_read_serves_exact_registered_units() {
        let (backend, session_id, root) = backend_with_session().await;
        backend
            .session_rename(SessionRenameRequest {
                session_id: session_id.as_str().into(),
                title: "titled".into(),
            })
            .await
            .expect("rename");
        let value = backend
            .session_projections(SessionProjectionsRequest {
                session_id: session_id.as_str().into(),
            })
            .await
            .expect("projections read");
        assert_eq!(value["kind"], json!("sequenced"));
        assert_eq!(value["asOfSeq"], json!(0));
        let values = value["values"].as_object().expect("values object");
        for key in ["todos", "turnOutline", "sessionStats", "timeline"] {
            assert!(values.contains_key(key), "missing projection key {key}");
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn follow_snapshot_carries_real_projection_baseline() {
        let (backend, session_id, root) = backend_with_session().await;
        let mut stream = backend
            .session_follow_stream(SessionFollowRequest {
                address: SessionAddress::Session {
                    session_id: session_id.as_str().into(),
                },
                max_messages: None,
                turn_window: None,
                activate: None,
                assistant_stream: None,
            })
            .await
            .expect("follow stream");
        let first = stream
            .next()
            .await
            .expect("snapshot frame")
            .expect("frame ok");
        let frame = first.expect("frame value");
        assert_eq!(frame["type"], json!("snapshot"));
        let projections = &frame["projections"];
        let values = projections["values"].as_object().expect("values object");
        for key in ["todos", "turnOutline", "sessionStats", "timeline"] {
            assert!(values.contains_key(key), "missing baseline key {key}");
        }
        assert_eq!(projections["asOfSeq"], json!(-1));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn assistant_stream_wire_uses_oracle_field_names() {
        let outcome = serde_json::to_value(AssistantStreamOutcome::Committed {
            event_type:
                dsh_api_session_controller::units::u003::wire::AssistantCommitEventType::Message,
            seq: 7,
        })
        .expect("serialize outcome");
        assert_eq!(outcome["kind"], json!("committed"));
        assert_eq!(outcome["eventType"], json!("assistant/message"));
        assert!(outcome.get("type").is_none());
        assert!(outcome.get("event_type").is_none());
    }

    #[tokio::test]
    async fn follow_stream_publishes_live_agent_events_without_polling() {
        let (backend, session_id, root) = backend_with_session().await;
        let composition = AgentCompositionRequest {
            session_id: session_id.clone(),
            cwd: None,
            seed_events: None,
            parent_source: None,
            inherited_event_count: None,
            agent_preset: None,
            model: backend.default_model.clone(),
            is_seeded: false,
        };
        AgentHostFacade::resume_agent(&backend.agent_host, composition)
            .await
            .expect("resume agent");
        let mut stream = backend
            .session_follow_stream(SessionFollowRequest {
                address: SessionAddress::Session {
                    session_id: session_id.as_str().into(),
                },
                max_messages: None,
                turn_window: None,
                activate: None,
                assistant_stream: None,
            })
            .await
            .expect("follow stream");
        let first = stream
            .next()
            .await
            .expect("snapshot frame")
            .expect("frame ok");
        assert_eq!(first.expect("snapshot value")["type"], json!("snapshot"));
        let agent = AgentHostFacade::live_agent(&backend.agent_host, &session_id)
            .expect("live agent facade");
        agent
            .append_event("turn/start", json!({ "turn": 1 }))
            .await
            .expect("append live turn start");
        let live = tokio::time::timeout(std::time::Duration::from_secs(1), stream.next())
            .await
            .expect("live event arrives before any polling interval")
            .expect("event frame")
            .expect("frame ok")
            .expect("event value");
        assert_eq!(live["type"], json!("event"));
        assert_eq!(live["event"]["type"], json!("turn/start"));
        assert_eq!(live["event"]["data"]["turn"], json!(1));
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn follow_stream_publishes_live_assistant_frames_before_settlement() {
        let (backend, session_id, root) = backend_with_session().await;
        let composition = AgentCompositionRequest {
            session_id: session_id.clone(),
            cwd: None,
            seed_events: None,
            parent_source: None,
            inherited_event_count: None,
            agent_preset: None,
            model: backend.default_model.clone(),
            is_seeded: false,
        };
        AgentHostFacade::resume_agent(&backend.agent_host, composition)
            .await
            .expect("resume agent");
        let mut stream = backend
            .session_follow_stream(SessionFollowRequest {
                address: SessionAddress::Session {
                    session_id: session_id.as_str().into(),
                },
                max_messages: None,
                turn_window: None,
                activate: None,
                assistant_stream: Some(true),
            })
            .await
            .expect("follow stream");
        let first = stream
            .next()
            .await
            .expect("snapshot frame")
            .expect("frame ok")
            .expect("snapshot value");
        assert_eq!(first["type"], json!("snapshot"));
        assert_eq!(first["assistantStream"]["revision"], json!(0));
        let core_id = CoreSessionId::from(session_id.as_str());
        let agent = backend
            .agent_host
            .live_registry()
            .get(&core_id)
            .expect("live agent");
        let composer = backend
            .agent_host
            .facade_for(agent.clone())
            .turn_composer()
            .expect("turn composer");
        let turn_session =
            dsh_api_session_controller::units::u002::composer::LiveAgentTurnSession::new(
                agent,
                composer.frames(),
            );
        use dsh_core_agent_loop::TurnSession as _;
        let start: AssistantFrame = serde_json::from_value(json!({
            "type": "start",
            "attemptId": "attempt-live",
            "revision": 1,
            "turn": 1,
            "step": 1
        }))
        .expect("start frame");
        turn_session.publish_assistant_frame(start);
        let live_start = tokio::time::timeout(std::time::Duration::from_secs(1), stream.next())
            .await
            .expect("assistant start arrives live")
            .expect("start frame")
            .expect("frame ok")
            .expect("start value");
        assert_eq!(live_start["type"], json!("assistant-stream"));
        assert_eq!(live_start["frame"]["type"], json!("start"));
        assert_eq!(live_start["frame"]["startedAfterSeq"], json!(-1));
        let chunk: AssistantFrame = serde_json::from_value(json!({
            "type": "chunk",
            "attemptId": "attempt-live",
            "revision": 2,
            "index": 0,
            "time": 123,
            "chunk": {"type":"text-delta","index":0,"text":"partial"}
        }))
        .expect("chunk frame");
        turn_session.publish_assistant_frame(chunk);
        let live_chunk = tokio::time::timeout(std::time::Duration::from_secs(1), stream.next())
            .await
            .expect("assistant chunk arrives live")
            .expect("chunk frame")
            .expect("frame ok")
            .expect("chunk value");
        assert_eq!(live_chunk["type"], json!("assistant-stream"));
        assert_eq!(live_chunk["frame"]["type"], json!("chunk"));
        assert_eq!(live_chunk["frame"]["chunk"]["text"], json!("partial"));
        let mut reopened = backend
            .session_follow_stream(SessionFollowRequest {
                address: SessionAddress::Session {
                    session_id: session_id.as_str().into(),
                },
                max_messages: None,
                turn_window: None,
                activate: None,
                assistant_stream: Some(true),
            })
            .await
            .expect("reopened follow stream");
        let reopened_snapshot = reopened
            .next()
            .await
            .expect("reopened snapshot frame")
            .expect("frame ok")
            .expect("reopened snapshot value");
        assert_eq!(reopened_snapshot["assistantStream"]["revision"], json!(2));
        assert_eq!(
            reopened_snapshot["assistantStream"]["activeAttempt"]["stream"][0]["texts"][0],
            json!("partial")
        );
        let reset_start: AssistantFrame = serde_json::from_value(json!({
            "type": "start",
            "attemptId": "attempt-after-reattach",
            "revision": 1,
            "turn": 2,
            "step": 1
        }))
        .expect("reset start frame");
        turn_session.publish_assistant_frame(reset_start);
        let live_reset = tokio::time::timeout(std::time::Duration::from_secs(1), stream.next())
            .await
            .expect("lifecycle-reset assistant start is not suppressed by revision")
            .expect("reset start frame")
            .expect("frame ok")
            .expect("reset start value");
        assert_eq!(live_reset["type"], json!("assistant-stream"));
        assert_eq!(live_reset["frame"]["type"], json!("start"));
        assert_eq!(live_reset["frame"]["revision"], json!(1));
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn follow_stream_delivers_interrupted_turn_events_immediately() {
        let (backend, session_id, root) = backend_with_session().await;
        let composition = AgentCompositionRequest {
            session_id: session_id.clone(),
            cwd: None,
            seed_events: None,
            parent_source: None,
            inherited_event_count: None,
            agent_preset: None,
            model: backend.default_model.clone(),
            is_seeded: false,
        };
        AgentHostFacade::resume_agent(&backend.agent_host, composition)
            .await
            .expect("resume agent");
        let mut stream = backend
            .session_follow_stream(SessionFollowRequest {
                address: SessionAddress::Session {
                    session_id: session_id.as_str().into(),
                },
                max_messages: None,
                turn_window: None,
                activate: None,
                assistant_stream: Some(true),
            })
            .await
            .expect("follow stream");
        let snapshot = stream
            .next()
            .await
            .expect("snapshot frame")
            .expect("frame ok")
            .expect("snapshot value");
        assert_eq!(snapshot["type"], json!("snapshot"));
        let core_id = CoreSessionId::from(session_id.as_str());
        let core_agent = backend
            .agent_host
            .live_registry()
            .get(&core_id)
            .expect("live core agent");
        core_agent
            .append_surface_event(
                "user/message",
                json!({
                    "id": "user-cancel",
                    "role": "user",
                    "content": [{"type":"text","text":"cancel me"}],
                    "source": {"kind":"user"}
                }),
                json!("append"),
                None,
            )
            .expect("append user message");
        core_agent
            .append_surface_event(
                "assistant/message",
                json!({
                    "turn": 1,
                    "step": 1,
                    "message": {
                        "id": "assistant-interrupted",
                        "role": "assistant",
                        "content": [{"type":"text","text":"partial"}],
                        "source": {"kind":"model","provider":"fixture","model":"fixture"}
                    },
                    "stream": [],
                    "interrupted": true
                }),
                json!("append"),
                None,
            )
            .expect("append interrupted assistant message");
        let agent = AgentHostFacade::live_agent(&backend.agent_host, &session_id)
            .expect("live agent facade");
        agent
            .append_event(
                "turn/end",
                json!({"turn":1,"reason":{"kind":"aborted","reason":{"kind":"user"}}}),
            )
            .await
            .expect("append user-aborted turn end");
        let mut kinds = Vec::new();
        for _ in 0..3 {
            let frame = tokio::time::timeout(std::time::Duration::from_secs(1), stream.next())
                .await
                .expect("interrupted turn event arrives live")
                .expect("event frame")
                .expect("frame ok")
                .expect("event value");
            assert_eq!(frame["type"], json!("event"));
            kinds.push(
                frame["event"]["type"]
                    .as_str()
                    .expect("event kind")
                    .to_owned(),
            );
        }
        assert_eq!(kinds, vec!["user/message", "assistant/message", "turn/end"]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn follow_stream_sees_events_when_prompt_activates_a_cold_session() {
        let (backend, session_id, root) = backend_with_session().await;
        let mut stream = backend
            .session_follow_stream(SessionFollowRequest {
                address: SessionAddress::Session {
                    session_id: session_id.as_str().into(),
                },
                max_messages: None,
                turn_window: None,
                activate: None,
                assistant_stream: None,
            })
            .await
            .expect("follow stream");
        let first = stream
            .next()
            .await
            .expect("snapshot frame")
            .expect("frame ok");
        assert_eq!(first.expect("snapshot value")["type"], json!("snapshot"));
        backend
            .session_prompt(SessionPromptRequest {
                request_id: "request-cold-follow".into(),
                session_id: session_id.as_str().into(),
                mode: dsh_api_session_controller::units::u003::wire::PromptMode::Queue,
                content: vec![
                    dsh_api_session_controller::units::u003::wire::PromptContentPart::Text {
                        text: "hello".to_owned(),
                    },
                ],
                client_time_zone: None,
            })
            .await
            .expect("prompt accepted");
        let live = tokio::time::timeout(std::time::Duration::from_secs(1), async {
            loop {
                let frame = stream
                    .next()
                    .await
                    .expect("event frame")
                    .expect("frame ok")
                    .expect("event value");
                if frame["type"] == json!("event")
                    && frame["event"]["type"] == json!("user/message")
                {
                    break frame;
                }
            }
        })
        .await
        .expect("prompt event arrives before any polling interval");
        assert_eq!(live["event"]["type"], json!("user/message"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn control_stream_opens_with_baseline_and_follows_driven_changes() {
        let (backend, session_id, root) = backend_with_session().await;
        let mut stream = backend
            .session_control_stream()
            .await
            .expect("control stream");
        let first = stream
            .next()
            .await
            .expect("baseline frame")
            .expect("frame ok");
        let frame = first.expect("frame value");
        assert_eq!(frame["type"], json!("baseline"));
        assert!(
            frame["value"]["projections"][&session_id].is_object(),
            "live session carries a projection baseline block"
        );
        // A rename commits a session/title event; driving it through the
        // registry emits a per-event control frame when any view changes.
        backend
            .session_rename(SessionRenameRequest {
                session_id: session_id.as_str().into(),
                title: "renamed".into(),
            })
            .await
            .expect("rename");
        // session/title may not change any client-visible view; a projection
        // frame is emitted only when a view changed, so absence is legal too.
        // If one arrives it must carry the committed event's seq.
        if let Ok(Some(Ok(Some(frame)))) =
            tokio::time::timeout(std::time::Duration::from_millis(500), stream.next()).await
            && frame["type"] == json!("projection")
        {
            assert_eq!(frame["sessionId"], json!(session_id.as_str()));
            assert_eq!(frame["seq"], json!(0));
            assert!(frame["changes"].is_array());
        }
        // What must hold regardless: the committed event drove the registry,
        // so the exact read covers seq 0.
        let value = backend
            .session_projections(SessionProjectionsRequest {
                session_id: session_id.as_str().into(),
            })
            .await
            .expect("projections read");
        assert_eq!(value["asOfSeq"], json!(0));
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn session_list_rows_carry_summary_projection_hints() {
        let (backend, session_id, root) = backend_with_session().await;
        let list = backend.session_list().await.expect("list");
        let items = list["items"].as_array().expect("items");
        let row = items
            .iter()
            .find(|item| item["sessionId"] == json!(session_id.as_str()))
            .expect("row present");
        // Every summary-included key with a value must appear; todos declares
        // summary=false and must never appear even when present in the log.
        if let Some(hints) = row["projections"].as_object() {
            assert_eq!(hints["kind"], json!("sequenced"));
            assert!(
                !hints["values"]
                    .as_object()
                    .expect("hint values")
                    .contains_key("todos")
            );
        }
        let _ = std::fs::remove_dir_all(root);
    }
}
