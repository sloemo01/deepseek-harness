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
use std::sync::Arc;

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
use dsh_api_session_controller::units::u003::wire::{
    SessionAddress, SessionCreateRequest, SessionCreateValue, SessionFollowFrame,
    SessionFollowRequest, SessionListValue, SessionProjectionBaseline, SessionPromptRequest,
    SessionRenameRequest, SessionRenameValue, SessionSummary, SessionWireEvent, SessionWireHeader,
};
use dsh_api_workspace_controller::units::u005a::{
    WorkspaceArchiveSessionRequest, WorkspaceArchiveValue, WorkspaceBaseline,
    WorkspaceCreateRequest, WorkspaceCreateValue, WorkspaceDeleteRequest, WorkspaceDeleteValue,
    WorkspaceFollowFrame, WorkspaceInsertBeforeRequest, WorkspaceInsertSessionBeforeRequest,
    WorkspaceOrderValue, WorkspacePinSessionRequest, WorkspacePinValue, WorkspaceRenameRequest,
    WorkspaceUnarchiveSessionRequest, WorkspaceUnpinSessionRequest, WorkspaceValue, WorkspaceView,
};
use dsh_core::events::EventEnvelope;
use dsh_core::ids::{SessionId as CoreSessionId, SessionSeq};
use dsh_core::session_header::SessionHeader as CoreSessionHeader;
use dsh_session_session_persistence::{
    SessionAccess, SessionHandle, SessionPersistence, SessionPersistenceCreateOptions,
};
use dsh_session_session_persistence_jsonl::JsonlCompression;
use dsh_session_session_persistence_jsonl::units::u020b::JsonlSessionPersistence;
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

fn failure_with_details(code: &str, message: impl Into<String>, details: Value) -> RemoteFailure {
    let details = details.as_object().cloned().unwrap_or_default();
    RemoteFailure::with_details(code, message.into(), details)
}

fn bad_request(message: impl Into<String>) -> RemoteFailure {
    failure("gateway/bad-request", message)
}

fn internal(message: impl Into<String>) -> RemoteFailure {
    failure("gateway/internal", message)
}

fn workspace_failure(error: WorkspaceError) -> RemoteFailure {
    match error {
        WorkspaceError::UnknownSession(error) => failure_with_details(
            "session/not-found",
            error.to_string(),
            json!({"sessionId": error.session_id.as_str()}),
        ),
        WorkspaceError::ActiveSession(error) => failure_with_details(
            "workspace/session-active",
            error.to_string(),
            json!({"sessionId": error.session_id.as_str(), "activity": error.activity}),
        ),
        WorkspaceError::ArchivedSessionPin(error) => {
            failure("gateway/bad-request", error.to_string())
        }
        WorkspaceError::OrderInvalid(error) => failure_with_details(
            "workspace/not-found",
            format!("Workspace \"{}\" not found", error.workspace_id.as_str()),
            json!({"workspaceId": error.workspace_id.as_str()}),
        ),
        other => failure("workspace/rejected", other.to_string()),
    }
}

fn workspace_not_found(workspace_id: &str) -> RemoteFailure {
    failure_with_details(
        "workspace/not-found",
        format!("Workspace \"{workspace_id}\" not found"),
        json!({"workspaceId": workspace_id}),
    )
}

fn session_workspace_not_found(workspace_id: &str) -> RemoteFailure {
    failure_with_details(
        "workspace/not-found",
        format!("workspace \"{workspace_id}\" not found"),
        json!({"workspaceId": workspace_id}),
    )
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
        delegation_depth: header.delegation_depth.map(|depth| depth as u32),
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

pub struct BrowserBackend {
    workspace: WorkspaceRegistry,
    persistence: JsonlSessionPersistence,
    catalog: Arc<MemorySessionCatalog>,
    handles: Mutex<HashMap<String, Arc<dyn SessionHandle>>>,
    workspace_events: broadcast::Sender<WorkspaceFollowFrame>,
    session_events: broadcast::Sender<(String, SessionWireEvent)>,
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
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .display()
            .to_string();
        let cwd = std::env::current_dir()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|_| "/".to_owned());
        Ok(Arc::new(Self {
            workspace,
            persistence,
            catalog,
            handles: Mutex::new(HashMap::new()),
            workspace_events,
            session_events,
            home,
            cwd,
        }))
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

    fn emit_workspace_order(&self) {
        self.emit_workspace(WorkspaceFollowFrame::Order {
            workspace_ids: self
                .workspace
                .list()
                .iter()
                .map(|workspace| workspace.id.as_str().to_owned())
                .collect(),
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
        for item in &events {
            let _ = self
                .session_events
                .send((session_id.to_owned(), wire_event(item)));
        }
        Ok(())
    }

    async fn workspace_initialize_default(&self) -> Result<Value, RemoteFailure> {
        let home = self.home.clone();
        let cwd = self.cwd.clone();
        let default_id = self.workspace.snapshot().state.default_workspace_id;
        let had_default = default_id
            .as_ref()
            .is_some_and(|id| self.workspace.get(id).is_some());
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
            if !had_default {
                self.emit_workspace_upsert(workspace);
                self.emit_workspace_order();
            }
            encode(WorkspaceValue {
                workspace: workspace_view(workspace),
            })
        } else {
            Ok(Value::Null)
        }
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
            .map_err(|error| {
                failure_with_details(
                    "workspace/invalid-path",
                    format!("cannot create a Workspace at \"{}\": {error}", request.path),
                    json!({"path": request.path}),
                )
            })?;
        let created = before != Some(workspace.id.as_str().to_owned());
        let view = workspace_view(&workspace);
        if created {
            self.emit_workspace_upsert(&workspace);
            self.emit_workspace_order();
        }
        encode(WorkspaceCreateValue {
            workspace: view,
            created,
        })
    }

    async fn workspace_rename(
        &self,
        request: WorkspaceRenameRequest,
    ) -> Result<Value, RemoteFailure> {
        if request.title.trim().is_empty() {
            return Err(bad_request("Workspace rename requires a non-blank title"));
        }
        let title = request.title.trim().to_owned();
        let id =
            dsh_workspace_workspace::units::u036b::WorkspaceId::from(request.workspace_id.as_str());
        let workspace = self
            .workspace
            .get(&id)
            .ok_or_else(|| workspace_not_found(&request.workspace_id))?;
        if title != workspace.title()
            && self
                .workspace
                .list()
                .iter()
                .any(|candidate| candidate.id != workspace.id && candidate.title() == title)
        {
            return Err(failure_with_details(
                "workspace/name-conflict",
                format!("Workspace name '{title}' is already in use"),
                json!({"name": title}),
            ));
        }
        if title != workspace.title() {
            workspace
                .set_title(title)
                .await
                .map_err(workspace_failure)?;
            self.emit_workspace_upsert(&workspace);
        }
        encode(WorkspaceValue {
            workspace: workspace_view(&workspace),
        })
    }

    async fn workspace_delete(
        &self,
        request: WorkspaceDeleteRequest,
    ) -> Result<Value, RemoteFailure> {
        let id =
            dsh_workspace_workspace::units::u036b::WorkspaceId::from(request.workspace_id.as_str());
        if !self
            .workspace
            .delete(&id)
            .await
            .map_err(workspace_failure)?
        {
            return Err(workspace_not_found(&request.workspace_id));
        }
        self.emit_workspace_order();
        self.emit_workspace(WorkspaceFollowFrame::Remove {
            workspace_id: request.workspace_id,
        });
        encode(WorkspaceDeleteValue { deleted: true })
    }

    async fn workspace_insert_before(
        &self,
        request: WorkspaceInsertBeforeRequest,
    ) -> Result<Value, RemoteFailure> {
        let id =
            dsh_workspace_workspace::units::u036b::WorkspaceId::from(request.workspace_id.as_str());
        let before = request
            .before_workspace_id
            .as_ref()
            .map(|id| dsh_workspace_workspace::units::u036b::WorkspaceId::from(id.as_str()));
        let workspace_ids = self
            .workspace
            .insert_before(&id, before.as_ref())
            .await
            .map_err(workspace_failure)?
            .into_iter()
            .map(|id| id.as_str().to_owned())
            .collect::<Vec<_>>();
        self.emit_workspace_order();
        encode(WorkspaceOrderValue { workspace_ids })
    }

    async fn workspace_insert_session_before(
        &self,
        request: WorkspaceInsertSessionBeforeRequest,
    ) -> Result<Value, RemoteFailure> {
        let workspace_id =
            dsh_workspace_workspace::units::u036b::WorkspaceId::from(request.workspace_id.as_str());
        let workspace = self
            .workspace
            .get(&workspace_id)
            .ok_or_else(|| workspace_not_found(&request.workspace_id))?;
        workspace
            .insert_session_before(
                WorkspaceSessionId::from(request.session_id.as_str()),
                request
                    .before_session_id
                    .as_ref()
                    .map(|id| WorkspaceSessionId::from(id.as_str())),
            )
            .await
            .map_err(|error| match error {
                WorkspaceError::MoveInvalid(error) => {
                    let mut details = serde_json::Map::new();
                    details.insert(
                        "workspaceId".to_owned(),
                        json!(request.workspace_id.as_str()),
                    );
                    details.insert("sessionId".to_owned(), json!(request.session_id.as_str()));
                    if let Some(before_session_id) = &request.before_session_id {
                        details.insert(
                            "beforeSessionId".to_owned(),
                            json!(before_session_id.as_str()),
                        );
                    }
                    failure_with_details(
                        "workspace/move-invalid",
                        error.to_string(),
                        Value::Object(details),
                    )
                }
                other => workspace_failure(other),
            })?;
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
            if let Ok((_header, events)) = self.read_session(snapshot.header.id.as_str()).await {
                if let Some(last) = events.last() {
                    updated_at = last.time;
                }
                blank = !events.iter().any(|event| event.kind == "user/message");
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
                projections: None,
            });
        }
        items.sort_by(|left, right| right.updated_at.cmp(&left.updated_at));
        encode(SessionListValue { items })
    }

    async fn session_create(&self, request: SessionCreateRequest) -> Result<Value, RemoteFailure> {
        if request.workspace_id.is_some() && request.cwd.is_some() {
            return Err(bad_request(
                "session.create accepts workspaceId or cwd, not both",
            ));
        }
        let workspace = if let Some(workspace_id) = &request.workspace_id {
            let id =
                dsh_workspace_workspace::units::u036b::WorkspaceId::from(workspace_id.as_str());
            Some(
                self.workspace
                    .get(&id)
                    .ok_or_else(|| session_workspace_not_found(workspace_id.as_str()))?,
            )
        } else {
            None
        };
        let cwd = workspace
            .as_ref()
            .map(|workspace| workspace.path())
            .or_else(|| request.cwd.clone())
            .unwrap_or_else(|| self.cwd.clone());
        tokio::fs::create_dir_all(&cwd).await.map_err(|error| {
            internal(format!(
                "failed to ensure project directory \"{cwd}\": {error}"
            ))
        })?;
        let cwd = tokio::fs::canonicalize(&cwd)
            .await
            .map_err(|error| {
                internal(format!(
                    "failed to ensure project directory \"{cwd}\": {error}"
                ))
            })?
            .display()
            .to_string();
        if !tokio::fs::metadata(&cwd)
            .await
            .map_err(|error| internal(format!("session cwd '{cwd}' is unavailable: {error}")))?
            .is_dir()
        {
            return Err(internal(format!(
                "failed to ensure project directory \"{cwd}\": path is not a directory"
            )));
        }

        let mut reusable_agent_preset = None;
        let mut reuse_id = None;
        let mut named_exists = false;
        if let Some(named) = &request.session_id {
            let named_core = CoreSessionId::from(named.as_str());
            named_exists = self
                .persistence
                .stat(&named_core)
                .await
                .map_err(|error| failure("session/create-failed", error.to_string()))?
                .is_some()
                || self.handles.lock().await.contains_key(named.as_str());
            if named_exists {
                let (stored_header, events) = self.read_session(named.as_str()).await?;
                if stored_header.origin.is_some() {
                    return Err(failure_with_details(
                        "session/agent-busy",
                        format!("session \"{named}\" is owned by subagent routing"),
                        json!({"reason": "use subagent delivery for this child session"}),
                    ));
                }
                if stored_header.cwd.as_deref() != Some(cwd.as_str()) {
                    let message = match &stored_header.cwd {
                        None => format!(
                            "session \"{named}\" records no cwd and cannot be adopted for \"{cwd}\""
                        ),
                        Some(existing) => {
                            format!("session \"{named}\" belongs to \"{existing}\", not \"{cwd}\"")
                        }
                    };
                    return Err(failure_with_details(
                        "session/conflict",
                        message,
                        json!({
                            "sessionId": named.as_str(),
                            "requestedCwd": cwd,
                            "existingCwd": stored_header.cwd,
                        }),
                    ));
                }
                let archived = self
                    .workspace
                    .archived_session_ids()
                    .iter()
                    .any(|id| id.as_str() == named.as_str());
                let member = workspace.as_ref().is_none_or(|workspace| {
                    workspace
                        .session_ids()
                        .iter()
                        .any(|id| id.as_str() == named.as_str())
                });
                let blank = !events.iter().any(|event| event.kind == "turn/start");
                if !archived && member && blank {
                    let already_open = self.handles.lock().await.contains_key(named.as_str());
                    if already_open {
                        reusable_agent_preset = stored_header.agent_preset.clone();
                        reuse_id = Some(named_core);
                    } else {
                        match self
                            .persistence
                            .open(&named_core, SessionAccess::Write)
                            .await
                        {
                            Ok(handle) => {
                                let handle: Arc<dyn SessionHandle> = Arc::from(handle);
                                self.handles
                                    .lock()
                                    .await
                                    .insert(named.as_str().to_owned(), handle);
                                reusable_agent_preset = stored_header.agent_preset.clone();
                                reuse_id = Some(named_core);
                            }
                            Err(dsh_session_session_persistence::errors::SessionPersistenceError::AlreadyOwned { .. }) => {}
                            Err(error) => {
                                return Err(failure("session/create-failed", error.to_string()));
                            }
                        }
                    }
                }
            }
        }

        let is_reuse = reuse_id.is_some();
        let id = reuse_id.clone().unwrap_or_else(|| {
            if let Some(named) = &request.session_id {
                if named_exists {
                    CoreSessionId::from(format!("session-{}", uuid::Uuid::new_v4()))
                } else {
                    CoreSessionId::from(named.as_str())
                }
            } else {
                CoreSessionId::from(format!("session-{}", uuid::Uuid::new_v4()))
            }
        });
        if !is_reuse {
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
            let handle: Arc<dyn SessionHandle> = Arc::from(handle);
            self.handles
                .lock()
                .await
                .insert(id.as_str().to_owned(), handle);
            self.remember_stored_header(&header);
        }
        if let Some(workspace) = &workspace {
            workspace
                .attach_session(WorkspaceSessionId::from(id.as_str()))
                .await
                .map_err(workspace_failure)?;
            self.emit_workspace_upsert(workspace);
        }
        encode(SessionCreateValue {
            session_id: id.as_str().into(),
            agent_preset: reusable_agent_preset.or(request.agent_preset),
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
        Err(failure(
            "session/agent-unavailable",
            "no production agent-loop/model adapter is composed for browser prompt execution yet",
        ))
    }

    async fn session_cancel(&self, session_id: String) -> Result<Value, RemoteFailure> {
        self.read_session(&session_id).await?;
        // No agent runtime is composed yet. Cancellation is therefore a real
        // no-op over an idle durable session rather than a fabricated stop.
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
        let (header, events) = self.read_session(session_id.as_str()).await?;
        let cursor = events
            .last()
            .map(|event| event.seq.get() as i64)
            .unwrap_or(-1);
        let records = events
            .iter()
            .map(
                |event| dsh_api_session_controller::units::u003::wire::SessionEventEntry {
                    event: wire_event(event),
                },
            )
            .collect::<Vec<_>>();
        let snapshot = SessionFollowFrame::Snapshot {
            header: wire_header(&header),
            cursor,
            records,
            has_more: false,
            projections: SessionProjectionBaseline {
                as_of_seq: cursor,
                values: Default::default(),
            },
            assistant_stream: None,
        };
        let session_key = session_id.as_str().to_owned();
        let mut receiver = self.session_events.subscribe();
        Ok(stream! {
            yield Ok(Some(serde_json::to_value(snapshot).unwrap_or(Value::Null)));
            loop {
                match receiver.recv().await {
                    Ok((id, event)) if id == session_key => {
                        yield Ok(Some(serde_json::to_value(SessionFollowFrame::Event { event }).unwrap_or(Value::Null)));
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
    register_unary(&mut dispatcher, "workspace", "delete", vec!["request"], {
        let backend = backend.clone();
        Arc::new(move |args, _invocation| {
            let backend = backend.clone();
            Box::pin(async move {
                let request = decode(&args, 0, "workspace/delete request")?;
                backend.workspace_delete(request).await
            })
        })
    });
    register_unary(
        &mut dispatcher,
        "workspace",
        "insertBefore",
        vec!["request"],
        {
            let backend = backend.clone();
            Arc::new(move |args, _invocation| {
                let backend = backend.clone();
                Box::pin(async move {
                    let request = decode(&args, 0, "workspace/insertBefore request")?;
                    backend.workspace_insert_before(request).await
                })
            })
        },
    );
    register_unary(
        &mut dispatcher,
        "workspace",
        "insertSessionBefore",
        vec!["request"],
        {
            let backend = backend.clone();
            Arc::new(move |args, _invocation| {
                let backend = backend.clone();
                Box::pin(async move {
                    let request = decode(&args, 0, "workspace/insertSessionBefore request")?;
                    backend.workspace_insert_session_before(request).await
                })
            })
        },
    );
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

    dispatcher
}

#[cfg(test)]
mod backend_composition_tests {
    use super::*;

    fn test_root(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("dsh-web-backend-{name}-{}", uuid::Uuid::new_v4()))
    }

    async fn backend(root: &Path) -> Arc<BrowserBackend> {
        std::fs::create_dir_all(root).unwrap();
        BrowserBackend::open(root).await.unwrap()
    }

    #[tokio::test]
    async fn initialize_default_returns_workspace_value_not_create_metadata() {
        let root = test_root("initialize-shape");
        let backend = backend(&root).await;
        let value = backend.workspace_initialize_default().await.unwrap();
        assert!(value.get("workspace").is_some(), "{value}");
        assert!(value.get("created").is_none(), "{value}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn workspace_mutation_surface_includes_delete_and_ordering() {
        let root = test_root("workspace-methods");
        let backend = backend(&root).await;
        let dispatcher = compose_dispatcher_with_backend(backend.clone());
        for endpoint in [
            "workspace/delete",
            "workspace/insertBefore",
            "workspace/insertSessionBefore",
        ] {
            assert!(dispatcher.claims_endpoint(endpoint), "missing {endpoint}");
        }

        let first_path = root.join("first");
        let second_path = root.join("second");
        std::fs::create_dir_all(&first_path).unwrap();
        std::fs::create_dir_all(&second_path).unwrap();
        let first = backend
            .workspace_create(WorkspaceCreateRequest {
                path: first_path.display().to_string(),
            })
            .await
            .unwrap();
        let second = backend
            .workspace_create(WorkspaceCreateRequest {
                path: second_path.display().to_string(),
            })
            .await
            .unwrap();
        let first_id = first["workspace"]["workspaceId"]
            .as_str()
            .unwrap()
            .to_owned();
        let second_id = second["workspace"]["workspaceId"]
            .as_str()
            .unwrap()
            .to_owned();
        let order = backend
            .workspace_insert_before(WorkspaceInsertBeforeRequest {
                workspace_id: first_id.clone().into(),
                before_workspace_id: Some(second_id.clone().into()),
            })
            .await
            .unwrap();
        assert_eq!(
            order["workspaceIds"],
            json!([first_id.clone(), second_id.clone()])
        );

        for session_id in ["session-one", "session-two"] {
            backend
                .session_create(SessionCreateRequest {
                    workspace_id: Some(first_id.clone().into()),
                    cwd: None,
                    session_id: Some(session_id.into()),
                    agent_preset: None,
                })
                .await
                .unwrap();
        }
        let workspace = backend
            .workspace_insert_session_before(WorkspaceInsertSessionBeforeRequest {
                workspace_id: first_id.clone().into(),
                session_id: "session-one".into(),
                before_session_id: Some("session-two".into()),
            })
            .await
            .unwrap();
        assert_eq!(
            workspace["workspace"]["sessionIds"],
            json!(["session-one", "session-two"])
        );

        let deleted = backend
            .workspace_delete(WorkspaceDeleteRequest {
                workspace_id: second_id.clone().into(),
            })
            .await
            .unwrap();
        assert_eq!(deleted, json!({"deleted": true}));
        let error = backend
            .workspace_delete(WorkspaceDeleteRequest {
                workspace_id: second_id.into(),
            })
            .await
            .unwrap_err();
        assert_eq!(error.code, "workspace/not-found");
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn session_create_rejects_workspace_and_cwd_together() {
        let root = test_root("create-conflict");
        let backend = backend(&root).await;
        let workspace_path = root.join("workspace");
        std::fs::create_dir_all(&workspace_path).unwrap();
        let workspace = backend
            .workspace_create(WorkspaceCreateRequest {
                path: workspace_path.display().to_string(),
            })
            .await
            .unwrap();
        let workspace_id = workspace["workspace"]["workspaceId"]
            .as_str()
            .unwrap()
            .to_owned();
        let error = backend
            .session_create(SessionCreateRequest {
                workspace_id: Some(workspace_id.into()),
                cwd: Some(workspace_path.display().to_string()),
                session_id: None,
                agent_preset: None,
            })
            .await
            .unwrap_err();
        assert_eq!(error.code, "gateway/bad-request");
        assert_eq!(
            error.message,
            "session.create accepts workspaceId or cwd, not both"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn session_create_reuses_named_blank_session_in_workspace() {
        let root = test_root("blank-reuse");
        let backend = backend(&root).await;
        let workspace_path = root.join("workspace");
        std::fs::create_dir_all(&workspace_path).unwrap();
        let workspace = backend
            .workspace_create(WorkspaceCreateRequest {
                path: workspace_path.display().to_string(),
            })
            .await
            .unwrap();
        let workspace_id = workspace["workspace"]["workspaceId"]
            .as_str()
            .unwrap()
            .to_owned();
        let request = SessionCreateRequest {
            workspace_id: Some(workspace_id.into()),
            cwd: None,
            session_id: Some("session-blank".into()),
            agent_preset: None,
        };
        let first = backend.session_create(request.clone()).await.unwrap();
        let second = backend.session_create(request).await.unwrap();
        assert_eq!(first["sessionId"], json!("session-blank"));
        assert_eq!(second, first);
        let sessions = backend.session_list().await.unwrap();
        assert_eq!(sessions["items"].as_array().unwrap().len(), 1, "{sessions}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn session_create_defaults_to_host_working_directory() {
        let root = test_root("create-default-cwd");
        let backend = backend(&root).await;
        let value = backend
            .session_create(SessionCreateRequest {
                workspace_id: None,
                cwd: None,
                session_id: Some("session-default-cwd".into()),
                agent_preset: None,
            })
            .await
            .unwrap();
        assert_eq!(value["sessionId"], json!("session-default-cwd"));
        let (_header, _events) = backend.read_session("session-default-cwd").await.unwrap();
        let _ = std::fs::remove_dir_all(root);
    }
}
