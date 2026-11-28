//! Workspace domain (`version: 2`): durable workspace records, canonical path
//! identity, header-validated session membership, ordering, archive/pin state,
//! and pending-mutation recovery.
//!
//! Ported from `packages/workspace/workspace/src/{entity,index,paths,spec,types}.ts`.
//! The state machine remains implementation-owned here; production composition
//! opens the real storage domain, reads session persistence, and dispatches the
//! oracle waterfall/parallel archive events through native Cordis activation
//! effects.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::future::Future;
use std::io;
use std::ops::Deref;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, Weak};

use dsh_cordis::{
    BoxFuture as CordisBoxFuture, Context as CordisContext, ContextError, EVENT_PLANE_SERVICE_KEY,
    EventPlane, Plugin, SharedWaterfall,
};
use dsh_core_session::{
    SessionHeader as CoreSessionHeader, SessionId as CoreSessionId, SessionOrigin,
};
use dsh_prelude::async_trait;
use dsh_prelude::chrono::{DateTime, SecondsFormat, Utc};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::tokio::sync::Mutex as AsyncMutex;
use dsh_prelude::tracing;
use dsh_prelude::uuid::Uuid;
use dsh_session_session_persistence::{SessionPersistence, SessionPersistenceService};
use dsh_storage_storage_domain::units::u032c::{
    Domain, DomainFacility, DomainGlobal, DomainGlobalSpec, DomainSpec, DomainTableSpec, KvTable,
};

pub const WORKSPACE_DOMAIN_NAME: &str = "workspace";
pub const WORKSPACE_DOMAIN_VERSION: u32 = 2;
pub const WORKSPACE_TABLE_NAME: &str = "workspaces";
/// Cordis service key of the composed registry, exactly as the oracle Context type.
pub const WORKSPACE_REGISTRY_SERVICE_KEY: &str = "workspaceRegistry";
/// Native service key carrying the typed parallel-event endpoints. Waterfall
/// composition itself uses the canonical event-plane name below.
pub const WORKSPACE_EVENTS_SERVICE_KEY: &str = "workspaceEvents";
pub const STORAGE_DOMAIN_SERVICE_KEY: &str = "storageDomain";
pub const SESSION_PERSISTENCE_SERVICE_KEY: &str = "sessionPersistence";
pub const SESSIONS_SERVICE_KEY: &str = "sessions";
pub const WORKSPACE_SESSION_ACTIVITY_EVENT: &str = "workspace/session-activity";
pub const WORKSPACE_SESSION_STOP_EVENT: &str = "workspace/session-stop";
pub const WORKSPACE_SESSION_ARCHIVED_EVENT: &str = "workspace/session-archived";
pub const WORKSPACE_SESSION_UNARCHIVING_EVENT: &str = "workspace/session-unarchiving";
/// Oracle injection declaration of the workspace service.
pub const WORKSPACE_REGISTRY_INJECT: [&str; 2] =
    [STORAGE_DOMAIN_SERVICE_KEY, SESSION_PERSISTENCE_SERVICE_KEY];

/// Rust projection of `defineDomain({ name: "workspace", version: 2, ... })`.
/// Schemas are represented by the serde/validator functions below because the
/// zod runtime itself is TypeScript-only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceDomainSpec {
    pub name: &'static str,
    pub version: u32,
    pub tables: &'static [&'static str],
    pub initial_global: WorkspaceDomainState,
}

/// The single source of the workspace domain identity, version, tables, and
/// initial global value.
pub fn workspace_domain_spec() -> WorkspaceDomainSpec {
    WorkspaceDomainSpec {
        name: WORKSPACE_DOMAIN_NAME,
        version: WORKSPACE_DOMAIN_VERSION,
        tables: &[WORKSPACE_TABLE_NAME],
        initial_global: WorkspaceDomainState::default(),
    }
}

macro_rules! branded_id {
    ($name:ident, $factory:ident) => {
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(crate = "dsh_prelude::serde", transparent)]
        pub struct $name(String);

        impl $name {
            pub fn new(id: impl Into<String>) -> Self {
                Self(id.into())
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }

        impl Deref for $name {
            type Target = str;

            fn deref(&self) -> &Self::Target {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        /// Runtime-preserving counterpart of the TypeScript compile-time brand factory.
        pub fn $factory(id: impl Into<String>) -> $name {
            $name::new(id)
        }
    };
}

branded_id!(WorkspaceId, workspace_id);
branded_id!(SessionId, session_id);

/// Merge-extensible TypeScript activity-key map. Rust providers use strings
/// for unknown merged keys; this marker preserves the public vocabulary type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SessionActivityKindMap;

pub type SessionActivityKind = String;

/// Internal bootstrap grouping projection retained for parity with the
/// TypeScript registry implementation.
#[derive(Debug, Clone, PartialEq)]
pub struct BootstrapGroup {
    pub path: String,
    pub headers: Vec<SessionHeader>,
    pub newest_at: i64,
}

/// Durable shape of one row in the `workspaces` table. The row key carries the
/// workspace id; the value intentionally does not repeat it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct WorkspaceRecord {
    pub path: String,
    pub title: String,
    pub session_ids: Vec<SessionId>,
    pub created_at: String,
    pub updated_at: String,
}

/// Recoverable two-write mutation marker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    crate = "dsh_prelude::serde",
    rename_all = "camelCase",
    tag = "operation"
)]
pub enum PendingWorkspaceMutation {
    #[serde(rename = "create")]
    Create {
        #[serde(rename = "workspaceId")]
        workspace_id: WorkspaceId,
    },
    #[serde(rename = "delete")]
    Delete {
        #[serde(rename = "workspaceId")]
        workspace_id: WorkspaceId,
    },
}

impl PendingWorkspaceMutation {
    pub fn workspace_id(&self) -> &WorkspaceId {
        match self {
            Self::Create { workspace_id } | Self::Delete { workspace_id } => workspace_id,
        }
    }

    pub fn operation_name(&self) -> &'static str {
        match self {
            Self::Create { .. } => "create",
            Self::Delete { .. } => "delete",
        }
    }
}

/// Durable registry state. `archivedSessionIds` and `pinnedSessionIds` default
/// to empty for media written before those fields existed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct WorkspaceDomainState {
    pub initialized: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_workspace_id: Option<WorkspaceId>,
    pub workspace_ids: Vec<WorkspaceId>,
    #[serde(default)]
    pub archived_session_ids: Vec<SessionId>,
    #[serde(default)]
    pub pinned_session_ids: Vec<SessionId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_mutation: Option<PendingWorkspaceMutation>,
}

impl Default for WorkspaceDomainState {
    fn default() -> Self {
        Self {
            initialized: false,
            default_workspace_id: None,
            workspace_ids: Vec::new(),
            archived_session_ids: Vec::new(),
            pinned_session_ids: Vec::new(),
            pending_mutation: None,
        }
    }
}

/// Complete in-memory image of the durable domain, used by the storage
/// integration seam and by tests of bootstrap/recovery behavior.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct WorkspaceRegistrySnapshot {
    pub state: WorkspaceDomainState,
    pub records: BTreeMap<WorkspaceId, WorkspaceRecord>,
}

/// Validate one durable workspace row at the storage/wire boundary.
pub fn parse_workspace_record(
    value: dsh_prelude::serde_json::Value,
) -> Result<WorkspaceRecord, WorkspaceError> {
    dsh_prelude::serde_json::from_value(value)
        .map_err(|error| WorkspaceError::storage(format!("invalid workspace record: {error}")))
}

/// Validate durable registry global state, including schema defaults for
/// archive/pin fields absent from pre-field media.
pub fn parse_workspace_domain_state(
    value: dsh_prelude::serde_json::Value,
) -> Result<WorkspaceDomainState, WorkspaceError> {
    // zod `.optional()` accepts an absent key but rejects an explicit null;
    // serde's `Option` alone would treat both as absence.
    for key in ["defaultWorkspaceId", "pendingMutation"] {
        if value
            .get(key)
            .is_some_and(dsh_prelude::serde_json::Value::is_null)
        {
            return Err(WorkspaceError::storage(format!(
                "invalid workspace domain state: `{key}` must not be null"
            )));
        }
    }
    dsh_prelude::serde_json::from_value(value).map_err(|error| {
        WorkspaceError::storage(format!("invalid workspace domain state: {error}"))
    })
}

fn validate_workspace_record_schema(
    value: &dsh_prelude::serde_json::Value,
) -> Result<dsh_prelude::serde_json::Value, String> {
    let parsed = parse_workspace_record(value.clone()).map_err(|error| error.to_string())?;
    dsh_prelude::serde_json::to_value(parsed).map_err(|error| error.to_string())
}

fn validate_workspace_domain_state_schema(
    value: &dsh_prelude::serde_json::Value,
) -> Result<dsh_prelude::serde_json::Value, String> {
    let parsed = parse_workspace_domain_state(value.clone()).map_err(|error| error.to_string())?;
    dsh_prelude::serde_json::to_value(parsed).map_err(|error| error.to_string())
}

/// The workspace declaration in the storage-domain crate's native spec plane.
///
/// This is the composition-facing counterpart of [`workspace_domain_spec`]:
/// identity, version, table set, initial global value, and schema validation
/// all derive from the same serde contracts used at the durable boundary.
pub fn workspace_storage_domain_spec() -> DomainSpec {
    let initial = dsh_prelude::serde_json::to_value(WorkspaceDomainState::default())
        .expect("default workspace domain state serializes");
    let spec = DomainSpec {
        name: WORKSPACE_DOMAIN_NAME.into(),
        version: WORKSPACE_DOMAIN_VERSION,
        layout: None,
        compatible_versions: Vec::new(),
        invalid_records: None,
        global: Some(DomainGlobalSpec {
            schema: Arc::new(validate_workspace_domain_state_schema),
            initial,
        }),
        tables: HashMap::from([(
            WORKSPACE_TABLE_NAME.into(),
            DomainTableSpec {
                value_schema: Arc::new(validate_workspace_record_schema),
            },
        )]),
    };
    dsh_storage_storage_domain::units::u032c::define_domain(spec)
        .expect("workspace domain declaration is statically valid")
}

/// The immutable session metadata needed by workspace membership validation.
/// Field names and scalar representations mirror `SessionHeader` on the wire.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionHeader {
    pub version: u32,
    pub id: SessionId,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session: Option<SessionId>,
    pub is_seeded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegation_depth: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_preset: Option<String>,
}

impl SessionHeader {
    pub fn new(id: impl Into<SessionId>, created_at: i64, cwd: Option<String>) -> Self {
        Self {
            version: 4,
            id: id.into(),
            created_at,
            cwd,
            parent_session: None,
            is_seeded: false,
            origin: None,
            delegation_depth: None,
            agent_preset: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionActivityItem {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionActivity {
    pub kind: SessionActivityKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<SessionActivityItem>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionActivityRequest {
    pub session_id: SessionId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ArchiveSessionOptions {
    pub stop_activity: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceMoveInvalidError {
    pub message: String,
}

impl WorkspaceMoveInvalidError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for WorkspaceMoveInvalidError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for WorkspaceMoveInvalidError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceUnknownSessionError {
    pub session_id: SessionId,
    pub verb: &'static str,
}

impl WorkspaceUnknownSessionError {
    pub fn new(session_id: SessionId, verb: &'static str) -> Self {
        Self { session_id, verb }
    }
}

impl fmt::Display for WorkspaceUnknownSessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "cannot {} session '{}': live sessions and session persistence hold no such session",
            self.verb, self.session_id
        )
    }
}

impl std::error::Error for WorkspaceUnknownSessionError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceActiveSessionError {
    pub session_id: SessionId,
    pub activity: Vec<SessionActivity>,
}

impl fmt::Display for WorkspaceActiveSessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kinds = self
            .activity
            .iter()
            .map(|entry| entry.kind.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        write!(
            f,
            "cannot archive session '{}': the session is active ({kinds})",
            self.session_id
        )
    }
}

impl std::error::Error for WorkspaceActiveSessionError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceArchivedSessionPinError {
    pub session_id: SessionId,
}

impl fmt::Display for WorkspaceArchivedSessionPinError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "cannot pin session '{}': the session is archived",
            self.session_id
        )
    }
}

impl std::error::Error for WorkspaceArchivedSessionPinError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceOrderInvalidError {
    pub workspace_id: WorkspaceId,
}

impl fmt::Display for WorkspaceOrderInvalidError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "cannot reorder unknown workspace '{}'",
            self.workspace_id
        )
    }
}

impl std::error::Error for WorkspaceOrderInvalidError {}

/// Error type used by this self-contained migration unit. Storage and event
/// integration errors retain their message in `Storage`/`Internal`; typed
/// user-visible failures keep the dedicated TypeScript error equivalents.
#[derive(Debug)]
pub enum WorkspaceError {
    MoveInvalid(WorkspaceMoveInvalidError),
    UnknownSession(WorkspaceUnknownSessionError),
    ActiveSession(WorkspaceActiveSessionError),
    ArchivedSessionPin(WorkspaceArchivedSessionPinError),
    OrderInvalid(WorkspaceOrderInvalidError),
    NotFullyQualified(String),
    Io {
        kind: io::ErrorKind,
        message: String,
    },
    Storage(String),
    Internal(String),
}

impl WorkspaceError {
    pub fn internal(message: impl Into<String>) -> Self {
        Self::Internal(message.into())
    }

    pub fn storage(message: impl Into<String>) -> Self {
        Self::Storage(message.into())
    }

    fn from_path_error(error: WorkspacePathError) -> Self {
        match error {
            WorkspacePathError::NotFullyQualified(path) => Self::NotFullyQualified(path),
            WorkspacePathError::Io(error) => Self::from(error),
        }
    }
}

impl fmt::Display for WorkspaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MoveInvalid(error) => error.fmt(f),
            Self::UnknownSession(error) => error.fmt(f),
            Self::ActiveSession(error) => error.fmt(f),
            Self::ArchivedSessionPin(error) => error.fmt(f),
            Self::OrderInvalid(error) => error.fmt(f),
            Self::NotFullyQualified(path) => {
                write!(f, "Workspace path is not fully qualified: '{path}'")
            }
            Self::Io { message, .. } | Self::Storage(message) | Self::Internal(message) => {
                f.write_str(message)
            }
        }
    }
}

impl std::error::Error for WorkspaceError {}

impl From<io::Error> for WorkspaceError {
    fn from(error: io::Error) -> Self {
        Self::Io {
            kind: error.kind(),
            message: error.to_string(),
        }
    }
}

impl From<WorkspaceMoveInvalidError> for WorkspaceError {
    fn from(error: WorkspaceMoveInvalidError) -> Self {
        Self::MoveInvalid(error)
    }
}

impl From<WorkspaceUnknownSessionError> for WorkspaceError {
    fn from(error: WorkspaceUnknownSessionError) -> Self {
        Self::UnknownSession(error)
    }
}

impl From<WorkspaceActiveSessionError> for WorkspaceError {
    fn from(error: WorkspaceActiveSessionError) -> Self {
        Self::ActiveSession(error)
    }
}

impl From<WorkspaceArchivedSessionPinError> for WorkspaceError {
    fn from(error: WorkspaceArchivedSessionPinError) -> Self {
        Self::ArchivedSessionPin(error)
    }
}

impl From<WorkspaceOrderInvalidError> for WorkspaceError {
    fn from(error: WorkspaceOrderInvalidError) -> Self {
        Self::OrderInvalid(error)
    }
}

#[derive(Debug)]
pub enum WorkspacePathError {
    NotFullyQualified(String),
    Io(io::Error),
}

impl WorkspacePathError {
    fn io_kind(&self) -> Option<io::ErrorKind> {
        match self {
            Self::NotFullyQualified(_) => None,
            Self::Io(error) => Some(error.kind()),
        }
    }
}

impl fmt::Display for WorkspacePathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFullyQualified(path) => {
                write!(f, "Workspace path is not fully qualified: '{path}'")
            }
            Self::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for WorkspacePathError {}

fn host_platform() -> &'static str {
    match std::env::consts::OS {
        "windows" => "win32",
        "macos" => "darwin",
        other => other,
    }
}

fn is_unc_absolute(path: &str) -> bool {
    let rest = if let Some(rest) = path.strip_prefix("\\\\") {
        rest
    } else if let Some(rest) = path.strip_prefix("//") {
        rest
    } else {
        return false;
    };
    let mut parts = rest.split(['\\', '/']).filter(|part| !part.is_empty());
    parts.next().is_some() && parts.next().is_some()
}

fn win32_absolute(path: &str) -> bool {
    let bytes = path.as_bytes();
    let drive_absolute = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');
    drive_absolute || is_unc_absolute(path)
}

/// Check whether a path names one fixed Host location without process cwd or
/// current-drive resolution. `platform` uses Node's platform spelling.
pub fn fully_qualified_workspace_path(path: &str, platform: &str) -> bool {
    if platform != "win32" {
        return path.starts_with('/');
    }
    win32_absolute(path)
}

/// Host-platform convenience wrapper for [`fully_qualified_workspace_path`].
pub fn fully_qualified_workspace_path_on_host(path: &str) -> bool {
    fully_qualified_workspace_path(path, host_platform())
}

fn basename_separators(path: &str, separators: &[char]) -> String {
    if path.is_empty() {
        return String::new();
    }
    let trimmed = path.trim_end_matches(separators);
    if trimmed.is_empty() {
        return String::new();
    }
    trimmed
        .rsplit(separators)
        .next()
        .unwrap_or_default()
        .to_owned()
}

fn parse_root(path: &str, platform: &str) -> String {
    if platform == "win32" {
        let bytes = path.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            if bytes.len() >= 3 && (bytes[2] == b'\\' || bytes[2] == b'/') {
                return path[..3].to_owned();
            }
            return path[..2].to_owned();
        }
        if is_unc_absolute(path) {
            let normalized = path.replace('/', "\\");
            let parts = normalized
                .trim_start_matches('\\')
                .split('\\')
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>();
            if parts.len() >= 2 {
                return format!("\\\\{}\\{}\\", parts[0], parts[1]);
            }
        }
        if path.starts_with('\\') {
            return "\\".to_owned();
        }
        if path.starts_with('/') {
            return "/".to_owned();
        }
        String::new()
    } else if path.starts_with('/') {
        "/".to_owned()
    } else {
        String::new()
    }
}

/// Derive a non-empty default title from a canonical Workspace path.
pub fn default_workspace_title(path: &str, platform: &str) -> String {
    let root = parse_root(path, platform);
    if !root.is_empty() && path == root {
        return root;
    }
    let basename = if platform == "win32" {
        basename_separators(path, &['\\', '/'])
    } else {
        basename_separators(path, &['/'])
    };
    if basename.is_empty() {
        parse_root(path, platform)
    } else {
        basename
    }
}

/// Canonicalize a fully qualified directory path through the Host realpath
/// service. Relative spellings reject before process cwd or current-drive
/// resolution can affect identity.
pub async fn realpath_normalize(path: &str) -> Result<String, WorkspacePathError> {
    if !fully_qualified_workspace_path_on_host(path) {
        return Err(WorkspacePathError::NotFullyQualified(path.to_owned()));
    }
    dsh_prelude::tokio::fs::canonicalize(path)
        .await
        .map(|resolved| resolved.to_string_lossy().into_owned())
        .map_err(WorkspacePathError::Io)
}

/// Synchronous lexical/filesystem canonicalization retained for integration
/// points that already stand outside an async context. Unlike
/// [`realpath_normalize`], filesystem absence falls back to the input spelling.
pub fn normalize_workspace_path(path: impl AsRef<Path>) -> String {
    let path = path.as_ref();
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

/// Session catalog seam supplied by the live Session store and session
/// persistence integration. A list failure must propagate rather than become
/// a false unknown-session result.
#[async_trait]
pub trait SessionCatalog: Send + Sync {
    async fn list_stored_headers(&self) -> Result<Vec<SessionHeader>, WorkspaceError>;

    fn live_header(&self, _id: &SessionId) -> Option<SessionHeader> {
        None
    }

    fn live_headers(&self) -> Vec<SessionHeader> {
        Vec::new()
    }

    /// Whether the live Session store peer exists. Session persistence is a
    /// mandatory part of this catalog; only the live store is optional.
    fn live_session_store_available(&self) -> bool {
        true
    }
}

/// In-memory catalog useful for tests and for the first native bootstrap.
#[derive(Default)]
pub struct MemorySessionCatalog {
    stored: RwLock<Vec<SessionHeader>>,
    live: RwLock<HashMap<SessionId, SessionHeader>>,
    live_store_available: RwLock<bool>,
}

impl MemorySessionCatalog {
    pub fn new(stored: Vec<SessionHeader>) -> Self {
        Self {
            stored: RwLock::new(stored),
            live: RwLock::new(HashMap::new()),
            live_store_available: RwLock::new(true),
        }
    }

    pub fn set_stored(&self, headers: Vec<SessionHeader>) {
        *self.stored.write().expect("session catalog lock poisoned") = headers;
    }

    pub fn add_live(&self, header: SessionHeader) {
        self.live
            .write()
            .expect("session catalog lock poisoned")
            .insert(header.id.clone(), header);
    }

    pub fn set_live_store_available(&self, available: bool) {
        *self
            .live_store_available
            .write()
            .expect("session catalog lock poisoned") = available;
    }
}

#[async_trait]
impl SessionCatalog for MemorySessionCatalog {
    async fn list_stored_headers(&self) -> Result<Vec<SessionHeader>, WorkspaceError> {
        Ok(self
            .stored
            .read()
            .expect("session catalog lock poisoned")
            .clone())
    }

    fn live_header(&self, id: &SessionId) -> Option<SessionHeader> {
        self.live
            .read()
            .expect("session catalog lock poisoned")
            .get(id)
            .cloned()
    }

    fn live_headers(&self) -> Vec<SessionHeader> {
        if !self.live_session_store_available() {
            return Vec::new();
        }
        self.live
            .read()
            .expect("session catalog lock poisoned")
            .values()
            .cloned()
            .collect()
    }

    fn live_session_store_available(&self) -> bool {
        *self
            .live_store_available
            .read()
            .expect("session catalog lock poisoned")
    }
}

fn workspace_session_id(id: &CoreSessionId) -> SessionId {
    SessionId::new(id.as_str())
}

fn core_session_id(id: &SessionId) -> CoreSessionId {
    CoreSessionId::from(id.as_str())
}

/// Convert the canonical core Session header into this crate's wire projection.
/// The conversion is field-for-field; `createdAt` is already validated as a
/// JavaScript safe integer by session persistence, so it always fits `i64`.
pub fn workspace_header_from_core(header: &CoreSessionHeader) -> SessionHeader {
    SessionHeader {
        version: header.version,
        id: workspace_session_id(&header.id),
        created_at: header.created_at as i64,
        cwd: header.cwd.clone(),
        parent_session: header.parent_session.as_ref().map(workspace_session_id),
        is_seeded: header.is_seeded,
        origin: header.origin.map(|origin| match origin {
            SessionOrigin::Subagent => "subagent".to_owned(),
        }),
        delegation_depth: header.delegation_depth,
        agent_preset: header.agent_preset.clone(),
    }
}

/// Live-session header index consumed through the optional `sessions` peer.
/// This is the narrow part of the oracle Session store the workspace service
/// uses; it deliberately exposes immutable headers rather than live-session
/// mutation or event history.
pub trait WorkspaceLiveSessionIndex: Send + Sync {
    fn header(&self, id: &SessionId) -> Option<SessionHeader>;
    fn headers(&self) -> Vec<SessionHeader>;
}

/// Adapter for the canonical core `SessionStore` when composition publishes it
/// directly as `sessions`.
pub struct SessionStoreLiveIndex {
    store: dsh_core_session::units::u023a::SessionStore,
}

impl SessionStoreLiveIndex {
    pub fn new(store: dsh_core_session::units::u023a::SessionStore) -> Self {
        Self { store }
    }
}

impl WorkspaceLiveSessionIndex for SessionStoreLiveIndex {
    fn header(&self, id: &SessionId) -> Option<SessionHeader> {
        self.store
            .get(&core_session_id(id))
            .map(|session| workspace_header_from_core(&session.header()))
    }

    fn headers(&self) -> Vec<SessionHeader> {
        self.store
            .list_ids()
            .into_iter()
            .filter_map(|id| self.store.get(&id))
            .map(|session| workspace_header_from_core(&session.header()))
            .collect()
    }
}

/// Service wrapper a composition can publish under `sessions` when its concrete
/// session store has a different ownership type.
pub struct WorkspaceLiveSessionsService(pub Arc<dyn WorkspaceLiveSessionIndex>);

impl WorkspaceLiveSessionsService {
    pub fn new(index: Arc<dyn WorkspaceLiveSessionIndex>) -> Self {
        Self(index)
    }

    pub fn inner(&self) -> Arc<dyn WorkspaceLiveSessionIndex> {
        self.0.clone()
    }
}

/// Session catalog backed by the mandatory `sessionPersistence` service and
/// the optional live `sessions` peer. Persistence list failures propagate as
/// storage failures; they are never collapsed into an unknown-session answer.
pub struct SessionPersistenceCatalog {
    persistence: Arc<dyn SessionPersistence>,
    live: Option<Arc<dyn WorkspaceLiveSessionIndex>>,
}

impl SessionPersistenceCatalog {
    pub fn new(
        persistence: Arc<dyn SessionPersistence>,
        live: Option<Arc<dyn WorkspaceLiveSessionIndex>>,
    ) -> Self {
        Self { persistence, live }
    }

    pub fn from_service(
        service: &SessionPersistenceService,
        live: Option<Arc<dyn WorkspaceLiveSessionIndex>>,
    ) -> Self {
        Self::new(service.backend(), live)
    }
}

#[async_trait]
impl SessionCatalog for SessionPersistenceCatalog {
    async fn list_stored_headers(&self) -> Result<Vec<SessionHeader>, WorkspaceError> {
        let snapshots = self
            .persistence
            .list()
            .await
            .map_err(|error| WorkspaceError::storage(error.to_string()))?;
        Ok(snapshots
            .iter()
            .map(|snapshot| workspace_header_from_core(&snapshot.header))
            .collect())
    }

    fn live_header(&self, id: &SessionId) -> Option<SessionHeader> {
        self.live.as_ref()?.header(id)
    }

    fn live_headers(&self) -> Vec<SessionHeader> {
        self.live
            .as_ref()
            .map_or_else(Vec::new, |live| live.headers())
    }

    fn live_session_store_available(&self) -> bool {
        self.live.is_some()
    }
}

/// Provider seam for the Cordis waterfall/parallel events. Registration order
/// is listener order; activity entries concatenate in that order because each
/// TypeScript waterfall listener prepends its entries to `next()`.
#[async_trait]
pub trait WorkspaceActivityProvider: Send + Sync {
    async fn activity(
        &self,
        _session_id: &SessionId,
    ) -> Result<Vec<SessionActivity>, WorkspaceError> {
        Ok(Vec::new())
    }

    async fn stop(&self, _session_id: &SessionId) -> Result<(), WorkspaceError> {
        Ok(())
    }

    async fn archived(&self, _session_id: &SessionId) -> Result<(), WorkspaceError> {
        Ok(())
    }

    async fn unarchiving(&self, _session_id: &SessionId) -> Result<(), WorkspaceError> {
        Ok(())
    }
}

/// Result type of the canonical `workspace/session-activity` shared waterfall.
/// The explicit `Result` preserves the oracle's listener-rejection behavior;
/// the innermost registry fallback is always `Ok(vec![])`.
pub type WorkspaceActivityResult = Result<Vec<SessionActivity>, WorkspaceError>;
pub type WorkspaceActivityWaterfall =
    SharedWaterfall<SessionActivityRequest, WorkspaceActivityResult>;

/// Async parallel-listener callback for the workspace archive lifecycle events.
pub type WorkspaceParallelCallback = Arc<
    dyn Fn(SessionActivityRequest) -> CordisBoxFuture<'static, Result<(), WorkspaceError>>
        + Send
        + Sync,
>;

type ParallelEntry = (u64, WorkspaceParallelCallback);
static NEXT_PARALLEL_LISTENER_ID: AtomicU64 = AtomicU64::new(1);

/// Idempotent removal of one parallel-event registration.
pub struct WorkspaceParallelDisposer {
    listeners: Weak<Mutex<Vec<ParallelEntry>>>,
    token: u64,
    active: Arc<AtomicBool>,
}

impl Clone for WorkspaceParallelDisposer {
    fn clone(&self) -> Self {
        Self {
            listeners: self.listeners.clone(),
            token: self.token,
            active: self.active.clone(),
        }
    }
}

impl WorkspaceParallelDisposer {
    /// Remove this exact registration. The first live removal reports `true`.
    pub fn dispose(&self) -> bool {
        if !self.active.swap(false, Ordering::SeqCst) {
            return false;
        }
        if let Some(listeners) = self.listeners.upgrade() {
            listeners
                .lock()
                .expect("workspace parallel listeners poisoned")
                .retain(|(token, _)| *token != self.token);
        }
        true
    }
}

/// Async parallel event used by the archive lifecycle.
///
/// Dispatch snapshots the active registrations, settles every listener even
/// when some fail, and returns all failures in registration order. There is no
/// queue: listener memory is bounded by live effect-scoped registrations, and
/// each dispatch releases its snapshot as soon as settlement completes.
pub struct WorkspaceParallelEvent {
    name: &'static str,
    listeners: Arc<Mutex<Vec<ParallelEntry>>>,
}

impl WorkspaceParallelEvent {
    pub fn new(name: &'static str) -> Self {
        Self {
            name,
            listeners: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    /// Register one effect-scoped listener. Native Cordis activations own
    /// removal exactly as they do for notification and waterfall listeners.
    pub fn on(
        &self,
        ctx: &CordisContext,
        prepend: bool,
        listener: WorkspaceParallelCallback,
    ) -> Result<WorkspaceParallelDisposer, ContextError> {
        let token = NEXT_PARALLEL_LISTENER_ID.fetch_add(1, Ordering::Relaxed);
        {
            let mut listeners = self
                .listeners
                .lock()
                .expect("workspace parallel listeners poisoned");
            if prepend {
                listeners.insert(0, (token, listener));
            } else {
                listeners.push((token, listener));
            }
        }
        let disposer = WorkspaceParallelDisposer {
            listeners: Arc::downgrade(&self.listeners),
            token,
            active: Arc::new(AtomicBool::new(true)),
        };
        let cleanup = disposer.clone();
        let registration = ctx.effect(move || async move {
            cleanup.dispose();
        });
        if let Err(error) = registration {
            disposer.dispose();
            return Err(error);
        }
        Ok(disposer)
    }

    /// Settle all listeners concurrently and collect every failure.
    pub async fn dispatch(&self, request: SessionActivityRequest) -> Vec<WorkspaceError> {
        let listeners = self
            .listeners
            .lock()
            .expect("workspace parallel listeners poisoned")
            .iter()
            .map(|(_, listener)| listener.clone())
            .collect::<Vec<_>>();
        dsh_prelude::futures::future::join_all(
            listeners
                .into_iter()
                .map(|listener| listener(request.clone())),
        )
        .await
        .into_iter()
        .filter_map(Result::err)
        .collect()
    }

    pub fn listener_count(&self) -> usize {
        self.listeners
            .lock()
            .expect("workspace parallel listeners poisoned")
            .len()
    }
}

/// Typed workspace event endpoints used by the composed service.
///
/// `session-activity` lives on the shared Cordis event plane under the exact
/// oracle event name. The three parallel events are instance-owned typed
/// endpoints because the native event plane currently models synchronous
/// notifications and shared waterfalls, while the oracle contract requires
/// asynchronous all-settled parallel dispatch.
#[derive(Clone)]
pub struct WorkspaceEvents {
    activity: Arc<WorkspaceActivityWaterfall>,
    stop: Arc<WorkspaceParallelEvent>,
    archived: Arc<WorkspaceParallelEvent>,
    unarchiving: Arc<WorkspaceParallelEvent>,
}

impl WorkspaceEvents {
    pub fn new(plane: &EventPlane) -> Self {
        Self {
            activity: plane.shared_waterfall::<SessionActivityRequest, WorkspaceActivityResult>(
                WORKSPACE_SESSION_ACTIVITY_EVENT,
            ),
            stop: Arc::new(WorkspaceParallelEvent::new(WORKSPACE_SESSION_STOP_EVENT)),
            archived: Arc::new(WorkspaceParallelEvent::new(
                WORKSPACE_SESSION_ARCHIVED_EVENT,
            )),
            unarchiving: Arc::new(WorkspaceParallelEvent::new(
                WORKSPACE_SESSION_UNARCHIVING_EVENT,
            )),
        }
    }

    /// Event set for isolated state-machine use. Composed production instances
    /// must use [`WorkspaceEvents::new`] over the runtime plane instead.
    pub fn isolated() -> Self {
        Self::new(&EventPlane::new())
    }

    pub fn activity_waterfall(&self) -> Arc<WorkspaceActivityWaterfall> {
        self.activity.clone()
    }

    pub fn stop_event(&self) -> Arc<WorkspaceParallelEvent> {
        self.stop.clone()
    }

    pub fn archived_event(&self) -> Arc<WorkspaceParallelEvent> {
        self.archived.clone()
    }

    pub fn unarchiving_event(&self) -> Arc<WorkspaceParallelEvent> {
        self.unarchiving.clone()
    }

    async fn activity(
        &self,
        request: SessionActivityRequest,
    ) -> Result<Vec<SessionActivity>, WorkspaceError> {
        self.activity
            .dispatch(request, |_input| Box::pin(async { Ok(Vec::new()) }))
            .await
    }

    async fn stop_errors(&self, request: SessionActivityRequest) -> Vec<WorkspaceError> {
        self.stop.dispatch(request).await
    }

    async fn archived_errors(&self, request: SessionActivityRequest) -> Vec<WorkspaceError> {
        self.archived.dispatch(request).await
    }

    async fn unarchiving_errors(&self, request: SessionActivityRequest) -> Vec<WorkspaceError> {
        self.unarchiving.dispatch(request).await
    }
}

/// Durable-write seam for the storage-domain integration. The registry keeps
/// its hot cache in memory, but every state transition calls the matching
/// barrier before publishing that transition. Implementations can forward the
/// write to real storage or inject failures while exercising recovery; a
/// failed barrier leaves the cache unpublished, exactly like a failed domain
/// write in the TypeScript implementation.
#[async_trait]
pub trait WorkspacePersistence: Send + Sync {
    async fn write_global(&self, _state: &WorkspaceDomainState) -> Result<(), WorkspaceError> {
        Ok(())
    }

    async fn put_record(
        &self,
        _id: &WorkspaceId,
        _record: &WorkspaceRecord,
    ) -> Result<(), WorkspaceError> {
        Ok(())
    }

    async fn delete_record(&self, _id: &WorkspaceId) -> Result<(), WorkspaceError> {
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct NoopWorkspacePersistence;

#[async_trait]
impl WorkspacePersistence for NoopWorkspacePersistence {}

fn domain_error(error: impl fmt::Display) -> WorkspaceError {
    WorkspaceError::storage(error.to_string())
}

/// Persistence barrier backed by the real open storage-domain handles.
///
/// Every method serializes the typed workspace value at the domain boundary
/// and awaits the domain write before the registry publishes its hot-cache
/// transition. Backend/domain failures pass through as storage failures rather
/// than being converted into logical unknown or validation results.
pub struct DomainWorkspacePersistence {
    global: DomainGlobal,
    table: KvTable,
}

impl DomainWorkspacePersistence {
    pub fn new(domain: &Domain) -> Result<Self, WorkspaceError> {
        Ok(Self {
            global: domain.global().map_err(domain_error)?,
            table: domain.table(WORKSPACE_TABLE_NAME).map_err(domain_error)?,
        })
    }
}

#[async_trait]
impl WorkspacePersistence for DomainWorkspacePersistence {
    async fn write_global(&self, state: &WorkspaceDomainState) -> Result<(), WorkspaceError> {
        let value = dsh_prelude::serde_json::to_value(state)
            .map_err(|error| WorkspaceError::internal(error.to_string()))?;
        self.global.set(value).await.map_err(domain_error)
    }

    async fn put_record(
        &self,
        id: &WorkspaceId,
        record: &WorkspaceRecord,
    ) -> Result<(), WorkspaceError> {
        let value = dsh_prelude::serde_json::to_value(record)
            .map_err(|error| WorkspaceError::internal(error.to_string()))?;
        self.table
            .put(id.as_str(), value)
            .await
            .map_err(domain_error)
    }

    async fn delete_record(&self, id: &WorkspaceId) -> Result<(), WorkspaceError> {
        self.table
            .delete(id.as_str())
            .await
            .map(|_| ())
            .map_err(domain_error)
    }
}

/// Read the complete authoritative image of an open workspace domain.
pub fn workspace_snapshot_from_domain(
    domain: &Domain,
) -> Result<WorkspaceRegistrySnapshot, WorkspaceError> {
    let global = domain.global().map_err(domain_error)?;
    let state = parse_workspace_domain_state(global.get().map_err(domain_error)?)?;
    let table = domain.table(WORKSPACE_TABLE_NAME).map_err(domain_error)?;
    let mut records = BTreeMap::new();
    for (key, value) in table.entries().map_err(domain_error)? {
        records.insert(WorkspaceId::new(key), parse_workspace_record(value)?);
    }
    Ok(WorkspaceRegistrySnapshot { state, records })
}

#[derive(Debug, Default)]
struct SessionPathIndex {
    headers: HashMap<SessionId, SessionHeader>,
    session_paths: HashMap<SessionId, String>,
    missing_session_paths: HashSet<SessionId>,
    invalid_session_paths: HashMap<SessionId, String>,
}

struct RegistryInner {
    state: RwLock<WorkspaceDomainState>,
    records: RwLock<HashMap<WorkspaceId, WorkspaceRecord>>,
    entity_snapshots: RwLock<HashMap<WorkspaceId, Arc<RwLock<WorkspaceRecord>>>>,
    index: RwLock<SessionPathIndex>,
    operation: AsyncMutex<()>,
    started: RwLock<bool>,
    catalog: Arc<dyn SessionCatalog>,
    persistence: Arc<dyn WorkspacePersistence>,
    activity_providers: RwLock<Vec<Arc<dyn WorkspaceActivityProvider>>>,
    events: WorkspaceEvents,
}

impl RegistryInner {
    fn state(&self) -> WorkspaceDomainState {
        self.state
            .read()
            .expect("workspace state lock poisoned")
            .clone()
    }

    fn set_state(&self, state: WorkspaceDomainState) {
        *self.state.write().expect("workspace state lock poisoned") = state;
    }

    fn entity_snapshot(
        &self,
        id: &WorkspaceId,
        record: WorkspaceRecord,
    ) -> Arc<RwLock<WorkspaceRecord>> {
        self.entity_snapshots
            .write()
            .expect("workspace entity cache lock poisoned")
            .entry(id.clone())
            .or_insert_with(|| Arc::new(RwLock::new(record)))
            .clone()
    }

    fn candidate_matches(&self, id: &SessionId, path: &str) -> bool {
        let index = self.index.read().expect("session index lock poisoned");
        index
            .session_paths
            .get(id)
            .is_some_and(|candidate| candidate == path)
            || index.missing_session_paths.contains(id)
    }

    fn session_header(&self, id: &SessionId) -> Result<SessionHeader, WorkspaceError> {
        self.index
            .read()
            .expect("session index lock poisoned")
            .headers
            .get(id)
            .cloned()
            .ok_or_else(|| {
                WorkspaceError::internal(format!(
                    "workspace member '{id}' has no indexed session header"
                ))
            })
    }

    fn remember_session_path(&self, id: &SessionId, path: String) {
        let mut index = self.index.write().expect("session index lock poisoned");
        index.session_paths.insert(id.clone(), path);
        index.missing_session_paths.remove(id);
        index.invalid_session_paths.remove(id);
    }
}

async fn durable_set_state(
    inner: &RegistryInner,
    state: WorkspaceDomainState,
) -> Result<(), WorkspaceError> {
    inner.persistence.write_global(&state).await?;
    inner.set_state(state);
    Ok(())
}

async fn durable_put_record(
    inner: &RegistryInner,
    id: WorkspaceId,
    record: WorkspaceRecord,
) -> Result<(), WorkspaceError> {
    inner.persistence.put_record(&id, &record).await?;
    inner
        .records
        .write()
        .expect("workspace records lock poisoned")
        .insert(id, record);
    Ok(())
}

async fn durable_delete_record(
    inner: &RegistryInner,
    id: &WorkspaceId,
) -> Result<(), WorkspaceError> {
    inner.persistence.delete_record(id).await?;
    inner
        .records
        .write()
        .expect("workspace records lock poisoned")
        .remove(id);
    Ok(())
}

fn aggregate_workspace_error(
    first: WorkspaceError,
    second: WorkspaceError,
    message: &str,
) -> WorkspaceError {
    WorkspaceError::internal(format!("{message}: {first}; {second}"))
}

fn same_ids<T: PartialEq>(left: &[T], right: &[T]) -> bool {
    left == right
}

fn compare_headers(left: &SessionHeader, right: &SessionHeader) -> std::cmp::Ordering {
    right
        .created_at
        .cmp(&left.created_at)
        .then_with(|| left.id.cmp(&right.id))
}

fn iso_from_epoch_ms(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms)
        .map(|instant| instant.to_rfc3339_opts(SecondsFormat::Millis, true))
        .unwrap_or_else(|| {
            DateTime::from_timestamp_millis(0)
                .expect("epoch timestamp")
                .to_rfc3339_opts(SecondsFormat::Millis, true)
        })
}

fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn parse_iso_ms(value: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|instant| instant.timestamp_millis())
}

/// One workspace handle. Consumers see immutable snapshots for scalar fields;
/// mutations go through the registry write chain and stamp `updatedAt` exactly
/// once per committed durable mutation.
#[derive(Clone)]
pub struct Workspace {
    pub id: WorkspaceId,
    inner: Arc<RegistryInner>,
    snapshot: Arc<RwLock<WorkspaceRecord>>,
}

impl PartialEq for Workspace {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id && Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl Eq for Workspace {}

impl fmt::Debug for Workspace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Workspace").field("id", &self.id).finish()
    }
}

impl Workspace {
    fn new_handle(inner: Arc<RegistryInner>, id: WorkspaceId, record: WorkspaceRecord) -> Self {
        let snapshot = inner.entity_snapshot(&id, record);
        Self {
            id,
            inner,
            snapshot,
        }
    }

    fn snapshot_record(&self) -> WorkspaceRecord {
        self.snapshot
            .read()
            .expect("workspace snapshot lock poisoned")
            .clone()
    }

    fn stored_record(&self) -> Result<WorkspaceRecord, WorkspaceError> {
        self.inner
            .records
            .read()
            .expect("workspace records lock poisoned")
            .get(&self.id)
            .cloned()
            .ok_or_else(|| {
                WorkspaceError::internal(format!(
                    "workspace registry order references missing workspace '{}'",
                    self.id
                ))
            })
    }

    pub fn path(&self) -> String {
        self.snapshot_record().path
    }

    pub fn title(&self) -> String {
        self.snapshot_record().title
    }

    pub fn created_at(&self) -> String {
        self.snapshot_record().created_at
    }

    pub fn updated_at(&self) -> String {
        self.snapshot_record().updated_at
    }

    /// Header-validated members in manual order. Missing-directory candidates
    /// are preserved; absent headers, invalid cwd facts, and mismatches are not.
    pub fn session_ids(&self) -> Vec<SessionId> {
        let record = self.snapshot_record();
        record
            .session_ids
            .iter()
            .filter(|id| self.inner.candidate_matches(id, &record.path))
            .cloned()
            .collect()
    }

    pub fn session_headers(&self) -> Result<Vec<SessionHeader>, WorkspaceError> {
        self.session_ids()
            .iter()
            .map(|id| self.inner.session_header(id))
            .collect()
    }

    pub async fn set_title(&self, title: impl Into<String>) -> Result<(), WorkspaceError> {
        let title = title.into();
        self.mutate_with_write_mode(
            move |mut record| {
                record.title = title;
                Ok(record)
            },
            true,
        )
        .await
    }

    /// Prepend a session after validating that its stored/live canonical cwd
    /// equals this workspace's immutable canonical path.
    pub async fn attach_session(
        &self,
        session_id: impl Into<SessionId>,
    ) -> Result<(), WorkspaceError> {
        let session_id = session_id.into();
        let snapshot = self.snapshot_record();
        if !snapshot.session_ids.contains(&session_id) {
            let header = read_session_header(&self.inner, &session_id).await?;
            let workspace_path = snapshot.path.clone();
            let Some(raw_cwd) = header.cwd.clone() else {
                return Err(WorkspaceError::internal(format!(
                    "cannot attach session '{session_id}' to workspace '{workspace_path}': its stored header carries no cwd to validate against"
                )));
            };
            let cwd = match realpath_normalize(&raw_cwd).await {
                Ok(cwd) => cwd,
                Err(_error) => {
                    return Err(WorkspaceError::internal(format!(
                        "cannot attach session '{session_id}' to workspace '{workspace_path}': its cwd '{raw_cwd}' does not resolve, so it cannot be validated"
                    )));
                }
            };
            let metadata = dsh_prelude::tokio::fs::metadata(&cwd)
                .await
                .map_err(WorkspaceError::from)?;
            if !metadata.is_dir() {
                return Err(WorkspaceError::internal(format!(
                    "cannot attach session '{session_id}' to workspace '{workspace_path}': its cwd '{raw_cwd}' is not a directory"
                )));
            }
            if cwd != workspace_path {
                return Err(WorkspaceError::internal(format!(
                    "cannot attach session '{session_id}' to workspace '{workspace_path}': its cwd resolves to '{cwd}'"
                )));
            }
            self.inner.remember_session_path(&session_id, cwd);
        }
        self.mutate(move |mut record| {
            if !record.session_ids.contains(&session_id) {
                record.session_ids.insert(0, session_id);
            }
            Ok(record)
        })
        .await
    }

    /// Move an accounted session DOM-insertBefore-like within the manual order.
    pub async fn insert_session_before(
        &self,
        session_id: impl Into<SessionId>,
        before_session_id: Option<SessionId>,
    ) -> Result<(), WorkspaceError> {
        let session_id = session_id.into();
        self.mutate(move |mut record| {
            if !record.session_ids.contains(&session_id) {
                return Err(WorkspaceMoveInvalidError::new(format!(
                    "cannot move session '{session_id}' in workspace '{}': the session is not accounted",
                    record.path
                )).into());
            }
            if let Some(anchor) = &before_session_id {
                if !record.session_ids.contains(anchor) {
                    return Err(WorkspaceMoveInvalidError::new(format!(
                        "cannot move session '{session_id}' before '{anchor}' in workspace '{}': the anchor session is not accounted",
                        record.path
                    )).into());
                }
            }
            if before_session_id.as_ref() == Some(&session_id) {
                return Ok(record);
            }
            let without = record
                .session_ids
                .iter()
                .filter(|id| **id != session_id)
                .cloned()
                .collect::<Vec<_>>();
            let at = before_session_id
                .as_ref()
                .and_then(|anchor| without.iter().position(|id| id == anchor))
                .unwrap_or(without.len());
            let mut session_ids = without[..at].to_vec();
            session_ids.push(session_id.clone());
            session_ids.extend(without[at..].iter().cloned());
            if session_ids != record.session_ids {
                record.session_ids = session_ids;
            }
            Ok(record)
        })
        .await
    }

    pub async fn detach_session(
        &self,
        session_id: impl Into<SessionId>,
    ) -> Result<(), WorkspaceError> {
        let session_id = session_id.into();
        self.mutate(move |mut record| {
            record.session_ids.retain(|id| id != &session_id);
            Ok(record)
        })
        .await
    }

    /// Uncached live directory check. Failure or a non-directory means
    /// `missing-dir`; the durable record is never mutated by this check.
    pub async fn status(&self) -> Result<&'static str, WorkspaceError> {
        let path = self.snapshot_record().path;
        match dsh_prelude::tokio::fs::metadata(&path).await {
            Ok(metadata) if metadata.is_dir() => Ok("ok"),
            _ => Ok("missing-dir"),
        }
    }

    async fn mutate<F>(&self, f: F) -> Result<(), WorkspaceError>
    where
        F: FnOnce(WorkspaceRecord) -> Result<WorkspaceRecord, WorkspaceError> + Send,
    {
        self.mutate_with_write_mode(f, false).await
    }

    /// `force_write` represents the TypeScript object-identity distinction:
    /// `setTitle` always constructs a new record, while idempotent attach,
    /// detach, and reorder paths return the current object verbatim for a
    /// write-free no-op.
    async fn mutate_with_write_mode<F>(&self, f: F, force_write: bool) -> Result<(), WorkspaceError>
    where
        F: FnOnce(WorkspaceRecord) -> Result<WorkspaceRecord, WorkspaceError> + Send,
    {
        let _guard = self.inner.operation.lock().await;
        recover_pending_mutation(&self.inner).await?;
        let current = self.stored_record()?;
        let changed = f(current.clone())?;
        let session_ids = changed
            .session_ids
            .iter()
            .filter(|id| self.inner.candidate_matches(id, &changed.path))
            .cloned()
            .collect::<Vec<_>>();
        if !force_write && changed == current && session_ids.len() == current.session_ids.len() {
            return Ok(());
        }
        let mut next = changed;
        next.session_ids = session_ids;
        next.updated_at = now_iso();
        durable_put_record(&self.inner, self.id.clone(), next.clone()).await?;
        *self
            .snapshot
            .write()
            .expect("workspace snapshot lock poisoned") = next;
        Ok(())
    }
}

/// The single `Workspace` implementation in the TypeScript package. The
/// public interface and private entity are one native type in Rust; this alias
/// preserves the source implementation name for integration code.
pub type WorkspaceEntity = Workspace;

async fn read_session_header(
    inner: &Arc<RegistryInner>,
    id: &SessionId,
) -> Result<SessionHeader, WorkspaceError> {
    if let Some(live) = inner.catalog.live_header(id) {
        inner
            .index
            .write()
            .expect("session index lock poisoned")
            .headers
            .insert(id.clone(), live.clone());
        return Ok(live);
    }
    if let Some(cached) = inner
        .index
        .read()
        .expect("session index lock poisoned")
        .headers
        .get(id)
        .cloned()
    {
        return Ok(cached);
    }
    let headers = inner.catalog.list_stored_headers().await?;
    index_headers(inner, &headers).await?;
    let header = inner
        .index
        .read()
        .expect("session index lock poisoned")
        .headers
        .get(id)
        .cloned();
    header.ok_or_else(|| {
        WorkspaceError::internal(format!(
            "cannot validate session '{id}': session persistence holds no such session"
        ))
    })
}

async fn index_header(inner: &Arc<RegistryInner>, header: SessionHeader) {
    enum Outcome {
        NoCwd,
        Valid(String),
        Missing(String),
        Invalid(String),
    }

    let outcome = if let Some(cwd) = header.cwd.clone() {
        match realpath_normalize(&cwd).await {
            Ok(path) => match dsh_prelude::tokio::fs::metadata(&path).await {
                Ok(metadata) if metadata.is_dir() => Outcome::Valid(path),
                Ok(_) => Outcome::Invalid(format!("cwd '{cwd}' is not a directory")),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    Outcome::Missing(format!("cwd '{cwd}' does not resolve"))
                }
                Err(_) => Outcome::Invalid(format!("cwd '{cwd}' does not resolve")),
            },
            Err(error) => {
                if fully_qualified_workspace_path_on_host(&cwd)
                    && error.io_kind() == Some(io::ErrorKind::NotFound)
                {
                    Outcome::Missing(format!("cwd '{cwd}' does not resolve"))
                } else {
                    Outcome::Invalid(format!("cwd '{cwd}' does not resolve"))
                }
            }
        }
    } else {
        Outcome::NoCwd
    };

    let mut index = inner.index.write().expect("session index lock poisoned");
    let id = header.id.clone();
    index.headers.insert(id.clone(), header);
    index.session_paths.remove(&id);
    index.missing_session_paths.remove(&id);
    match outcome {
        Outcome::NoCwd => {
            index
                .invalid_session_paths
                .insert(id, "header has no cwd".to_owned());
        }
        Outcome::Valid(path) => {
            index.session_paths.insert(id.clone(), path);
            index.invalid_session_paths.remove(&id);
        }
        Outcome::Missing(reason) => {
            index.missing_session_paths.insert(id.clone());
            index.invalid_session_paths.insert(id, reason);
        }
        Outcome::Invalid(reason) => {
            index.invalid_session_paths.insert(id, reason);
        }
    }
}

async fn index_headers(
    inner: &Arc<RegistryInner>,
    headers: &[SessionHeader],
) -> Result<(), WorkspaceError> {
    for header in headers {
        index_header(inner, header.clone()).await;
    }
    Ok(())
}

async fn replace_header_index(
    inner: &Arc<RegistryInner>,
    headers: &[SessionHeader],
) -> Result<(), WorkspaceError> {
    *inner.index.write().expect("session index lock poisoned") = SessionPathIndex::default();
    index_headers(inner, headers).await
}

fn validate_stored_state(
    state: &WorkspaceDomainState,
    records: &HashMap<WorkspaceId, WorkspaceRecord>,
) -> Result<(), WorkspaceError> {
    let mut order = HashSet::new();
    for id in &state.workspace_ids {
        if !order.insert(id.clone()) {
            return Err(WorkspaceError::internal(format!(
                "workspace domain is inconsistent: registry order repeats workspace '{id}'"
            )));
        }
        if !records.contains_key(id) {
            return Err(WorkspaceError::internal(format!(
                "workspace domain is inconsistent: registry order references missing workspace '{id}'"
            )));
        }
    }
    if state.initialized && order.len() != records.len() {
        let orphan = records
            .keys()
            .find(|id| !order.contains(*id))
            .cloned()
            .unwrap_or_else(|| WorkspaceId::new("<unknown>"));
        return Err(WorkspaceError::internal(format!(
            "workspace domain is inconsistent: workspace '{orphan}' is absent from registry order"
        )));
    }

    let mut paths = HashMap::<String, WorkspaceId>::new();
    let mut accounted = HashMap::<SessionId, WorkspaceId>::new();
    for (id, record) in records {
        if let Some(holder) = paths.get(&record.path) {
            return Err(WorkspaceError::internal(format!(
                "workspace domain is inconsistent: path '{}' is claimed by both workspace '{holder}' and workspace '{id}'",
                record.path
            )));
        }
        paths.insert(record.path.clone(), id.clone());
        for session_id in &record.session_ids {
            if let Some(holder) = accounted.get(session_id) {
                return Err(WorkspaceError::internal(format!(
                    "workspace domain is inconsistent: session '{session_id}' is accounted by both workspace '{holder}' and workspace '{id}'"
                )));
            }
            accounted.insert(session_id.clone(), id.clone());
        }
    }
    Ok(())
}

async fn recover_pending_mutation(inner: &Arc<RegistryInner>) -> Result<(), WorkspaceError> {
    let state = inner.state();
    let Some(pending) = state.pending_mutation.clone() else {
        return Ok(());
    };
    let id = pending.workspace_id().clone();
    if state.workspace_ids.contains(&id) {
        return Err(WorkspaceError::internal(format!(
            "workspace domain is inconsistent: pending {} workspace '{id}' is still present in registry order",
            pending.operation_name()
        )));
    }
    durable_delete_record(inner, &id).await?;
    let mut next = state;
    next.pending_mutation = None;
    durable_set_state(inner, next).await?;
    Ok(())
}

/// Durable workspace registry state machine. All mutating public operations
/// serialize through one operation chain, matching the TypeScript registry's
/// `operationTail` and the domain write-chain ordering guarantees.
#[derive(Clone)]
pub struct WorkspaceRegistry {
    inner: Arc<RegistryInner>,
}

impl WorkspaceRegistry {
    pub fn new(catalog: Arc<dyn SessionCatalog>) -> Self {
        Self::with_persistence(catalog, Arc::new(NoopWorkspacePersistence))
    }

    pub fn with_persistence(
        catalog: Arc<dyn SessionCatalog>,
        persistence: Arc<dyn WorkspacePersistence>,
    ) -> Self {
        Self::with_persistence_and_events(catalog, persistence, WorkspaceEvents::isolated())
    }

    pub fn with_persistence_and_events(
        catalog: Arc<dyn SessionCatalog>,
        persistence: Arc<dyn WorkspacePersistence>,
        events: WorkspaceEvents,
    ) -> Self {
        Self {
            inner: Arc::new(RegistryInner {
                state: RwLock::new(WorkspaceDomainState::default()),
                records: RwLock::new(HashMap::new()),
                entity_snapshots: RwLock::new(HashMap::new()),
                index: RwLock::new(SessionPathIndex::default()),
                operation: AsyncMutex::new(()),
                started: RwLock::new(false),
                catalog,
                persistence,
                activity_providers: RwLock::new(Vec::new()),
                events,
            }),
        }
    }

    pub fn from_snapshot(
        catalog: Arc<dyn SessionCatalog>,
        snapshot: WorkspaceRegistrySnapshot,
    ) -> Self {
        Self::from_snapshot_with_persistence(catalog, snapshot, Arc::new(NoopWorkspacePersistence))
    }

    pub fn from_snapshot_with_persistence(
        catalog: Arc<dyn SessionCatalog>,
        snapshot: WorkspaceRegistrySnapshot,
        persistence: Arc<dyn WorkspacePersistence>,
    ) -> Self {
        Self::from_snapshot_with_persistence_and_events(
            catalog,
            snapshot,
            persistence,
            WorkspaceEvents::isolated(),
        )
    }

    pub fn from_snapshot_with_persistence_and_events(
        catalog: Arc<dyn SessionCatalog>,
        snapshot: WorkspaceRegistrySnapshot,
        persistence: Arc<dyn WorkspacePersistence>,
        events: WorkspaceEvents,
    ) -> Self {
        let registry = Self::with_persistence_and_events(catalog, persistence, events);
        registry.inner.set_state(snapshot.state);
        *registry
            .inner
            .records
            .write()
            .expect("workspace records lock poisoned") = snapshot.records.into_iter().collect();
        registry
    }

    pub async fn open(catalog: Arc<dyn SessionCatalog>) -> Result<Self, WorkspaceError> {
        Self::open_with_persistence(catalog, Arc::new(NoopWorkspacePersistence)).await
    }

    pub async fn open_with_persistence(
        catalog: Arc<dyn SessionCatalog>,
        persistence: Arc<dyn WorkspacePersistence>,
    ) -> Result<Self, WorkspaceError> {
        Self::open_with_persistence_and_events(catalog, persistence, WorkspaceEvents::isolated())
            .await
    }

    pub async fn open_with_persistence_and_events(
        catalog: Arc<dyn SessionCatalog>,
        persistence: Arc<dyn WorkspacePersistence>,
        events: WorkspaceEvents,
    ) -> Result<Self, WorkspaceError> {
        let registry = Self::with_persistence_and_events(catalog, persistence, events);
        registry.start().await?;
        Ok(registry)
    }

    /// Typed event endpoints used by this registry. In composed service use
    /// the waterfall is the runtime-wide Cordis waterfall; parallel endpoints
    /// are the same effect-scoped objects published as `workspaceEvents`.
    pub fn events(&self) -> WorkspaceEvents {
        self.inner.events.clone()
    }

    pub fn register_activity_provider(&self, provider: Arc<dyn WorkspaceActivityProvider>) {
        self.inner
            .activity_providers
            .write()
            .expect("activity provider lock poisoned")
            .push(provider);
    }

    pub fn snapshot(&self) -> WorkspaceRegistrySnapshot {
        WorkspaceRegistrySnapshot {
            state: self.inner.state(),
            records: self
                .inner
                .records
                .read()
                .expect("workspace records lock poisoned")
                .iter()
                .map(|(id, record)| (id.clone(), record.clone()))
                .collect(),
        }
    }

    fn require_started(&self) -> Result<(), WorkspaceError> {
        if !*self
            .inner
            .started
            .read()
            .expect("workspace lifecycle lock poisoned")
        {
            return Err(WorkspaceError::internal(
                "workspace registry is not started yet",
            ));
        }
        Ok(())
    }

    /// Open the domain state machine: recover one explicit pending mutation,
    /// validate durable invariants, complete the one-time header bootstrap,
    /// index live sessions, and report filtered candidates.
    pub async fn start(&self) -> Result<(), WorkspaceError> {
        recover_pending_mutation(&self.inner).await?;
        {
            let state = self.inner.state();
            let records = self
                .inner
                .records
                .read()
                .expect("workspace records lock poisoned")
                .clone();
            validate_stored_state(&state, &records)?;
        }

        if !self.inner.state().initialized {
            let headers = self.inner.catalog.list_stored_headers().await?;
            replace_header_index(&self.inner, &headers).await?;
            self.bootstrap(&headers).await?;
        } else if !self
            .inner
            .records
            .read()
            .expect("workspace records lock poisoned")
            .is_empty()
        {
            let headers = self.inner.catalog.list_stored_headers().await?;
            replace_header_index(&self.inner, &headers).await?;
        }

        let live = self.inner.catalog.live_headers();
        index_headers(&self.inner, &live).await?;
        {
            let state = self.inner.state();
            let records = self
                .inner
                .records
                .read()
                .expect("workspace records lock poisoned")
                .clone();
            validate_stored_state(&state, &records)?;
        }
        self.report_filtered_candidates();
        *self
            .inner
            .started
            .write()
            .expect("workspace lifecycle lock poisoned") = true;
        Ok(())
    }

    /// Create or reuse a workspace for an existing fully qualified directory.
    /// New registrations prepend to durable registry order; a canonical-path
    /// repeat returns the existing entity without retitling it.
    pub async fn create(
        &self,
        path: &str,
        title: Option<String>,
    ) -> Result<Workspace, WorkspaceError> {
        let canonical = realpath_normalize(path)
            .await
            .map_err(WorkspaceError::from_path_error)?;
        let metadata = dsh_prelude::tokio::fs::metadata(&canonical)
            .await
            .map_err(WorkspaceError::from)?;
        if !metadata.is_dir() {
            return Err(WorkspaceError::internal(format!(
                "cannot create a workspace at '{canonical}': path is not a directory"
            )));
        }
        let _guard = self.inner.operation.lock().await;
        self.require_started()?;
        recover_pending_mutation(&self.inner).await?;
        self.create_canonical(canonical, title, false).await
    }

    /// Initialize the first-use Workspace only while registry, live sessions,
    /// and stored history are all empty. The durable default identity is
    /// retained even when its registration is later deleted.
    pub async fn initialize_default<F, Fut>(
        &self,
        resolve_directory: F,
    ) -> Result<Option<Workspace>, WorkspaceError>
    where
        F: FnOnce() -> Fut + Send,
        Fut: Future<Output = Result<String, WorkspaceError>> + Send,
    {
        let _guard = self.inner.operation.lock().await;
        self.require_started()?;
        recover_pending_mutation(&self.inner).await?;
        let state = self.inner.state();
        if let Some(id) = state.default_workspace_id.clone() {
            return Ok(self.get(&id));
        }
        if !self.inner.catalog.live_session_store_available() {
            return Err(WorkspaceError::internal(
                "default Workspace initialization requires the Session store",
            ));
        }
        if !state.workspace_ids.is_empty()
            || !state.archived_session_ids.is_empty()
            || !self.inner.catalog.live_headers().is_empty()
            || !self.inner.catalog.list_stored_headers().await?.is_empty()
        {
            return Ok(None);
        }

        let path = resolve_directory().await?;
        if !fully_qualified_workspace_path_on_host(&path) {
            return Err(WorkspaceError::NotFullyQualified(path));
        }
        dsh_prelude::tokio::fs::create_dir_all(&path)
            .await
            .map_err(WorkspaceError::from)?;
        let canonical = realpath_normalize(&path)
            .await
            .map_err(WorkspaceError::from_path_error)?;
        if !self.inner.catalog.live_headers().is_empty()
            || !self.inner.catalog.list_stored_headers().await?.is_empty()
        {
            return Ok(None);
        }
        self.create_canonical(
            canonical,
            Some(default_workspace_title(&path, host_platform())),
            true,
        )
        .await
        .map(Some)
    }

    async fn create_canonical(
        &self,
        canonical: String,
        title: Option<String>,
        first_use: bool,
    ) -> Result<Workspace, WorkspaceError> {
        if let Some(existing) = self
            .inner
            .records
            .read()
            .expect("workspace records lock poisoned")
            .iter()
            .find(|(_, record)| record.path == canonical)
            .map(|(id, _)| id.clone())
        {
            return self.get(&existing).ok_or_else(|| {
                WorkspaceError::internal(format!(
                    "workspace registry order references missing workspace '{existing}'"
                ))
            });
        }

        let id = workspace_id(Uuid::new_v4().to_string());
        let now = now_iso();
        let record = WorkspaceRecord {
            path: canonical.clone(),
            title: title.unwrap_or_else(|| default_workspace_title(&canonical, host_platform())),
            session_ids: Vec::new(),
            created_at: now.clone(),
            updated_at: now,
        };
        let state = self.inner.state();
        let mut pending = state.clone();
        pending.pending_mutation = Some(PendingWorkspaceMutation::Create {
            workspace_id: id.clone(),
        });
        if let Err(error) = durable_set_state(&self.inner, pending).await {
            return Err(error);
        }
        if let Err(error) = durable_put_record(&self.inner, id.clone(), record.clone()).await {
            return match durable_set_state(&self.inner, state.clone()).await {
                Ok(()) => Err(error),
                Err(rollback_error) => Err(aggregate_workspace_error(
                    error,
                    rollback_error,
                    &format!(
                        "workspace '{id}' record write and pending-marker rollback both failed"
                    ),
                )),
            };
        }

        let mut next = state.clone();
        next.pending_mutation = None;
        next.initialized = true;
        if first_use {
            next.default_workspace_id = Some(id.clone());
        }
        next.workspace_ids.insert(0, id.clone());
        if let Err(error) = durable_set_state(&self.inner, next).await {
            if let Err(rollback_error) = durable_delete_record(&self.inner, &id).await {
                return Err(aggregate_workspace_error(
                    error,
                    rollback_error,
                    &format!(
                        "workspace '{id}' order write and record rollback both failed; the pending marker remains recoverable"
                    ),
                ));
            }
            if let Err(rollback_error) = durable_set_state(&self.inner, state).await {
                return Err(aggregate_workspace_error(
                    error,
                    rollback_error,
                    &format!(
                        "workspace '{id}' order write and pending-marker rollback both failed"
                    ),
                ));
            }
            return Err(error);
        }
        Ok(Workspace::new_handle(Arc::clone(&self.inner), id, record))
    }

    pub fn get(&self, id: &WorkspaceId) -> Option<Workspace> {
        let state = self.inner.state();
        if !state.workspace_ids.contains(id) {
            return None;
        }
        let record = self
            .inner
            .records
            .read()
            .expect("workspace records lock poisoned")
            .get(id)
            .cloned()?;
        Some(Workspace::new_handle(
            Arc::clone(&self.inner),
            id.clone(),
            record,
        ))
    }

    /// Synchronous workspace projection in durable registry order.
    pub fn list(&self) -> Vec<Workspace> {
        self.require_started()
            .expect("workspace registry is not started yet");
        self.inner
            .state()
            .workspace_ids
            .iter()
            .map(|id| {
                self.get(id).unwrap_or_else(|| {
                    panic!("workspace registry order references missing workspace '{id}'")
                })
            })
            .collect()
    }

    /// Delete one workspace registration while retaining its directory and all
    /// session logs. Unknown ids are an idempotent no-op.
    pub async fn delete(&self, id: &WorkspaceId) -> Result<bool, WorkspaceError> {
        let _guard = self.inner.operation.lock().await;
        self.require_started()?;
        recover_pending_mutation(&self.inner).await?;
        if self.get(id).is_none() {
            return Ok(false);
        }
        let state = self.inner.state();
        let mut next = state.clone();
        next.pending_mutation = Some(PendingWorkspaceMutation::Delete {
            workspace_id: id.clone(),
        });
        next.workspace_ids.retain(|workspace_id| workspace_id != id);
        next.initialized = true;
        durable_set_state(&self.inner, next).await?;
        let entity_snapshot = self
            .inner
            .entity_snapshots
            .write()
            .expect("workspace entity cache lock poisoned")
            .remove(id);
        if let Err(error) = durable_delete_record(&self.inner, id).await {
            return match durable_set_state(&self.inner, state).await {
                Ok(()) => {
                    if let Some(snapshot) = entity_snapshot {
                        self.inner
                            .entity_snapshots
                            .write()
                            .expect("workspace entity cache lock poisoned")
                            .insert(id.clone(), snapshot);
                    }
                    Err(error)
                }
                Err(rollback_error) => Err(aggregate_workspace_error(
                    error,
                    rollback_error,
                    &format!(
                        "workspace '{id}' record deletion and registry-order rollback both failed"
                    ),
                )),
            };
        }
        let mut done = self.inner.state();
        done.pending_mutation = None;
        if let Err(error) = durable_set_state(&self.inner, done).await {
            tracing::warn!(
                "workspace '{}' was deleted but its pending marker could not be cleared: {}",
                id,
                error
            );
        }
        Ok(true)
    }

    /// Move one workspace in durable display order. With no anchor the id is
    /// appended; self-anchor or an already correct position is write-free.
    pub async fn insert_before(
        &self,
        id: &WorkspaceId,
        before_id: Option<&WorkspaceId>,
    ) -> Result<Vec<WorkspaceId>, WorkspaceError> {
        let _guard = self.inner.operation.lock().await;
        self.require_started()?;
        recover_pending_mutation(&self.inner).await?;
        let state = self.inner.state();
        if !state.workspace_ids.contains(id) {
            return Err(WorkspaceOrderInvalidError {
                workspace_id: id.clone(),
            }
            .into());
        }
        if let Some(anchor) = before_id {
            if !state.workspace_ids.contains(anchor) {
                return Err(WorkspaceOrderInvalidError {
                    workspace_id: anchor.clone(),
                }
                .into());
            }
        }
        if before_id == Some(id) {
            return Ok(state.workspace_ids);
        }
        let without = state
            .workspace_ids
            .iter()
            .filter(|workspace_id| *workspace_id != id)
            .cloned()
            .collect::<Vec<_>>();
        let at = before_id
            .and_then(|anchor| {
                without
                    .iter()
                    .position(|workspace_id| workspace_id == anchor)
            })
            .unwrap_or(without.len());
        let mut workspace_ids = without[..at].to_vec();
        workspace_ids.push(id.clone());
        workspace_ids.extend(without[at..].iter().cloned());
        if same_ids(&workspace_ids, &state.workspace_ids) {
            return Ok(state.workspace_ids);
        }
        let mut next = state;
        next.workspace_ids = workspace_ids.clone();
        durable_set_state(&self.inner, next).await?;
        Ok(workspace_ids)
    }

    pub fn archived_session_ids(&self) -> Vec<SessionId> {
        self.require_started()
            .expect("workspace registry is not started yet");
        self.inner.state().archived_session_ids
    }

    pub async fn archive_session(
        &self,
        session_id: impl Into<SessionId>,
        options: ArchiveSessionOptions,
    ) -> Result<(), WorkspaceError> {
        let session_id = session_id.into();
        let _guard = self.inner.operation.lock().await;
        self.require_started()?;
        recover_pending_mutation(&self.inner).await?;
        if self
            .inner
            .state()
            .archived_session_ids
            .contains(&session_id)
        {
            return Ok(());
        }
        if !self.session_known(&session_id).await? {
            return Err(WorkspaceUnknownSessionError::new(session_id, "archive").into());
        }
        if !options.stop_activity {
            let request = SessionActivityRequest {
                session_id: session_id.clone(),
            };
            let mut activity = self.inner.events.activity(request).await?;
            let providers = self.activity_providers();
            for provider in providers {
                activity.extend(provider.activity(&session_id).await?);
            }
            if !activity.is_empty() {
                return Err(WorkspaceActiveSessionError {
                    session_id,
                    activity,
                }
                .into());
            }
        }
        let mut state = self.inner.state();
        state.archived_session_ids.push(session_id.clone());
        state.pinned_session_ids.retain(|id| id != &session_id);
        durable_set_state(&self.inner, state).await?;
        let request = SessionActivityRequest {
            session_id: session_id.clone(),
        };
        if options.stop_activity {
            for error in self.inner.events.stop_errors(request.clone()).await {
                tracing::warn!(
                    "workspace: stopping session '{}' for archive failed: {}",
                    session_id,
                    error
                );
            }
            let providers = self.activity_providers();
            let results = dsh_prelude::futures::future::join_all(
                providers.iter().map(|provider| provider.stop(&session_id)),
            )
            .await;
            for error in results.into_iter().filter_map(Result::err) {
                tracing::warn!(
                    "workspace: stopping session '{}' for archive failed: {}",
                    session_id,
                    error
                );
            }
        }
        for error in self.inner.events.archived_errors(request).await {
            tracing::warn!(
                "Session archived, but archive follow-up admission failed: {}",
                error
            );
        }
        let providers = self.activity_providers();
        let results = dsh_prelude::futures::future::join_all(
            providers
                .iter()
                .map(|provider| provider.archived(&session_id)),
        )
        .await;
        for error in results.into_iter().filter_map(Result::err) {
            tracing::warn!(
                "Session archived, but archive follow-up admission failed: {}",
                error
            );
        }
        Ok(())
    }

    pub async fn unarchive_session(
        &self,
        session_id: impl Into<SessionId>,
    ) -> Result<(), WorkspaceError> {
        let session_id = session_id.into();
        let _guard = self.inner.operation.lock().await;
        self.require_started()?;
        recover_pending_mutation(&self.inner).await?;
        if !self
            .inner
            .state()
            .archived_session_ids
            .contains(&session_id)
        {
            return Ok(());
        }
        let mut failures = self
            .inner
            .events
            .unarchiving_errors(SessionActivityRequest {
                session_id: session_id.clone(),
            })
            .await
            .into_iter()
            .map(|error| error.to_string())
            .collect::<Vec<_>>();
        let providers = self.activity_providers();
        let results = dsh_prelude::futures::future::join_all(
            providers
                .iter()
                .map(|provider| provider.unarchiving(&session_id)),
        )
        .await;
        failures.extend(
            results
                .into_iter()
                .filter_map(Result::err)
                .map(|error| error.to_string()),
        );
        if !failures.is_empty() {
            return Err(WorkspaceError::internal(failures.join("; ")));
        }
        let mut state = self.inner.state();
        state.archived_session_ids.retain(|id| id != &session_id);
        durable_set_state(&self.inner, state).await?;
        Ok(())
    }

    pub fn pinned_session_ids(&self) -> Vec<SessionId> {
        self.require_started()
            .expect("workspace registry is not started yet");
        self.inner.state().pinned_session_ids
    }

    /// Pin a known, unarchived session by prepending it to pin order. A repeat
    /// is idempotent and does not reorder the existing pin.
    pub async fn pin_session(
        &self,
        session_id: impl Into<SessionId>,
    ) -> Result<(), WorkspaceError> {
        let session_id = session_id.into();
        let _guard = self.inner.operation.lock().await;
        self.require_started()?;
        recover_pending_mutation(&self.inner).await?;
        if self.inner.state().pinned_session_ids.contains(&session_id) {
            return Ok(());
        }
        if self
            .inner
            .state()
            .archived_session_ids
            .contains(&session_id)
        {
            return Err(WorkspaceArchivedSessionPinError { session_id }.into());
        }
        if !self.session_known(&session_id).await? {
            return Err(WorkspaceUnknownSessionError::new(session_id, "pin").into());
        }
        let mut state = self.inner.state();
        state.pinned_session_ids.insert(0, session_id);
        durable_set_state(&self.inner, state).await?;
        Ok(())
    }

    pub async fn unpin_session(
        &self,
        session_id: impl Into<SessionId>,
    ) -> Result<(), WorkspaceError> {
        let session_id = session_id.into();
        let _guard = self.inner.operation.lock().await;
        self.require_started()?;
        recover_pending_mutation(&self.inner).await?;
        if !self.inner.state().pinned_session_ids.contains(&session_id) {
            return Ok(());
        }
        let mut state = self.inner.state();
        state.pinned_session_ids.retain(|id| id != &session_id);
        durable_set_state(&self.inner, state).await?;
        Ok(())
    }

    /// Resolve by canonical directory without creating or mutating state.
    pub async fn resolve_by_path(&self, path: &str) -> Result<Option<Workspace>, WorkspaceError> {
        let canonical = realpath_normalize(path)
            .await
            .map_err(WorkspaceError::from_path_error)?;
        let id = self
            .inner
            .records
            .read()
            .expect("workspace records lock poisoned")
            .iter()
            .find(|(_, record)| record.path == canonical)
            .map(|(id, _)| id.clone());
        Ok(id.and_then(|id| self.get(&id)))
    }

    async fn session_known(&self, id: &SessionId) -> Result<bool, WorkspaceError> {
        if self.inner.catalog.live_header(id).is_some() {
            return Ok(true);
        }
        if self
            .inner
            .index
            .read()
            .expect("session index lock poisoned")
            .headers
            .contains_key(id)
        {
            return Ok(true);
        }
        let headers = self.inner.catalog.list_stored_headers().await?;
        index_headers(&self.inner, &headers).await?;
        Ok(self
            .inner
            .index
            .read()
            .expect("session index lock poisoned")
            .headers
            .contains_key(id))
    }

    fn activity_providers(&self) -> Vec<Arc<dyn WorkspaceActivityProvider>> {
        self.inner
            .activity_providers
            .read()
            .expect("activity provider lock poisoned")
            .clone()
    }

    async fn bootstrap(&self, headers: &[SessionHeader]) -> Result<(), WorkspaceError> {
        let mut groups_by_path = HashMap::<String, Vec<SessionHeader>>::new();
        {
            let index = self
                .inner
                .index
                .read()
                .expect("session index lock poisoned");
            for header in headers {
                if let Some(path) = index.session_paths.get(&header.id) {
                    groups_by_path
                        .entry(path.clone())
                        .or_default()
                        .push(header.clone());
                }
            }
        }
        let mut groups = groups_by_path
            .into_iter()
            .map(|(path, mut group_headers)| {
                group_headers.sort_by(compare_headers);
                let newest_at = group_headers
                    .first()
                    .map(|header| header.created_at)
                    .unwrap_or(0);
                (path, group_headers, newest_at)
            })
            .collect::<Vec<_>>();
        groups.sort_by(
            |(left_path, _, left_newest), (right_path, _, right_newest)| {
                right_newest
                    .cmp(left_newest)
                    .then_with(|| left_path.cmp(right_path))
            },
        );

        let mut by_path = HashMap::<String, WorkspaceId>::new();
        let mut accounted = HashMap::<SessionId, WorkspaceId>::new();
        {
            let records = self
                .inner
                .records
                .read()
                .expect("workspace records lock poisoned");
            for (id, record) in records.iter() {
                by_path.insert(record.path.clone(), id.clone());
                for session_id in &record.session_ids {
                    accounted.insert(session_id.clone(), id.clone());
                }
            }
        }

        for (path, group_headers, newest_at) in &groups {
            let existing = by_path.get(path).cloned();
            if let Some(id) = existing {
                let current = self
                    .inner
                    .records
                    .read()
                    .expect("workspace records lock poisoned")
                    .get(&id)
                    .cloned()
                    .ok_or_else(|| {
                        WorkspaceError::internal(format!(
                            "workspace registry order references missing workspace '{id}'"
                        ))
                    })?;
                let historical = group_headers
                    .iter()
                    .map(|header| header.id.clone())
                    .filter(|session_id| {
                        accounted.get(session_id).is_none_or(|holder| holder == &id)
                    })
                    .collect::<Vec<_>>();
                let historical_set = historical.iter().cloned().collect::<HashSet<_>>();
                let mut session_ids = historical.clone();
                session_ids.extend(
                    current
                        .session_ids
                        .iter()
                        .filter(|session_id| !historical_set.contains(*session_id))
                        .cloned(),
                );
                if session_ids != current.session_ids {
                    let mut next = current;
                    next.session_ids = session_ids;
                    next.updated_at = now_iso();
                    durable_put_record(&self.inner, id.clone(), next).await?;
                }
                for session_id in historical {
                    accounted.insert(session_id, id.clone());
                }
            } else {
                let session_ids = group_headers
                    .iter()
                    .map(|header| header.id.clone())
                    .filter(|session_id| !accounted.contains_key(session_id))
                    .collect::<Vec<_>>();
                if session_ids.is_empty() {
                    continue;
                }
                let id = workspace_id(Uuid::new_v4().to_string());
                let created_at = iso_from_epoch_ms(*newest_at);
                let record = WorkspaceRecord {
                    path: path.clone(),
                    title: default_workspace_title(path, host_platform()),
                    session_ids: session_ids.clone(),
                    created_at: created_at.clone(),
                    updated_at: created_at,
                };
                durable_put_record(&self.inner, id.clone(), record).await?;
                by_path.insert(path.clone(), id.clone());
                for session_id in session_ids {
                    accounted.insert(session_id, id.clone());
                }
            }
        }

        let state = self.inner.state();
        let group_rank = groups
            .iter()
            .map(|(path, _, newest)| (path.clone(), *newest))
            .collect::<HashMap<_, _>>();
        let prior_rank = state
            .workspace_ids
            .iter()
            .enumerate()
            .map(|(index, id)| (id.clone(), index))
            .collect::<HashMap<_, _>>();
        let entries = self
            .inner
            .records
            .read()
            .expect("workspace records lock poisoned")
            .iter()
            .map(|(id, record)| (id.clone(), record.clone()))
            .collect::<Vec<_>>();
        let mut sortable = entries;
        sortable.sort_by(|(left_id, left), (right_id, right)| {
            let left_time = group_rank
                .get(&left.path)
                .copied()
                .or_else(|| parse_iso_ms(&left.created_at));
            let right_time = group_rank
                .get(&right.path)
                .copied()
                .or_else(|| parse_iso_ms(&right.created_at));
            // JavaScript treats a NaN sort-comparator result as equality;
            // an unparsable durable timestamp therefore falls through to the
            // prior-order and id tie breakers instead of sorting as epoch zero.
            let time_order = match (left_time, right_time) {
                (Some(left), Some(right)) => right.cmp(&left),
                _ => std::cmp::Ordering::Equal,
            };
            time_order
                .then_with(|| {
                    prior_rank
                        .get(left_id)
                        .copied()
                        .unwrap_or(usize::MAX)
                        .cmp(&prior_rank.get(right_id).copied().unwrap_or(usize::MAX))
                })
                .then_with(|| left_id.cmp(right_id))
        });
        let workspace_ids = sortable.into_iter().map(|(id, _)| id).collect::<Vec<_>>();
        let state = self.inner.state();
        if !same_ids(&state.workspace_ids, &workspace_ids) {
            durable_set_state(
                &self.inner,
                WorkspaceDomainState {
                    initialized: false,
                    default_workspace_id: None,
                    workspace_ids: workspace_ids.clone(),
                    archived_session_ids: state.archived_session_ids.clone(),
                    pinned_session_ids: state.pinned_session_ids.clone(),
                    pending_mutation: None,
                },
            )
            .await?;
        }
        durable_set_state(
            &self.inner,
            WorkspaceDomainState {
                initialized: true,
                default_workspace_id: None,
                workspace_ids,
                archived_session_ids: state.archived_session_ids,
                pinned_session_ids: state.pinned_session_ids,
                pending_mutation: None,
            },
        )
        .await?;
        Ok(())
    }

    fn report_filtered_candidates(&self) {
        let records = self
            .inner
            .records
            .read()
            .expect("workspace records lock poisoned")
            .clone();
        for (workspace_id, record) in records {
            for session_id in &record.session_ids {
                if self.inner.candidate_matches(session_id, &record.path) {
                    continue;
                }
                let index = self
                    .inner
                    .index
                    .read()
                    .expect("session index lock poisoned");
                let reason = index
                    .invalid_session_paths
                    .get(session_id)
                    .cloned()
                    .unwrap_or_else(|| {
                        if index.headers.contains_key(session_id) {
                            let path = index
                                .session_paths
                                .get(session_id)
                                .map(String::as_str)
                                .unwrap_or("<unresolved>");
                            format!(
                                "canonical cwd '{path}' differs from workspace path '{}'",
                                record.path
                            )
                        } else {
                            "session header is missing".to_owned()
                        }
                    });
                drop(index);
                tracing::warn!(
                    "workspace '{}' filtered session '{}' from membership: {}",
                    workspace_id,
                    session_id,
                    reason
                );
            }
        }
    }
}

fn missing_injected_service(service: &str) -> WorkspaceError {
    WorkspaceError::internal(format!(
        "workspace registry requires injected service {service}"
    ))
}

fn context_error(error: ContextError) -> WorkspaceError {
    WorkspaceError::internal(error.to_string())
}

fn live_session_index_from_context(
    ctx: &CordisContext,
) -> Option<Arc<dyn WorkspaceLiveSessionIndex>> {
    if let Some(service) = ctx.get::<WorkspaceLiveSessionsService>(SESSIONS_SERVICE_KEY) {
        return Some(service.inner());
    }
    ctx.get::<dsh_core_session::units::u023a::SessionStore>(SESSIONS_SERVICE_KEY)
        .map(|store| {
            Arc::new(SessionStoreLiveIndex::new((*store).clone()))
                as Arc<dyn WorkspaceLiveSessionIndex>
        })
}

/// Construct and start the registry over an already open workspace domain.
/// The domain image is the authoritative input; startup recovery and bootstrap
/// write through the same domain handles rather than a separate state-machine
/// copy.
pub async fn open_workspace_registry_domain(
    domain: &Domain,
    catalog: Arc<dyn SessionCatalog>,
    events: WorkspaceEvents,
) -> Result<WorkspaceRegistry, WorkspaceError> {
    let persistence = Arc::new(DomainWorkspacePersistence::new(domain)?);
    let snapshot = workspace_snapshot_from_domain(domain)?;
    let registry = WorkspaceRegistry::from_snapshot_with_persistence_and_events(
        catalog,
        snapshot,
        persistence,
        events,
    );
    registry.start().await?;
    Ok(registry)
}

/// Install the oracle service composition in one native Cordis activation.
///
/// The mandatory injected peers are `storageDomain` and `sessionPersistence`;
/// the ambient native event plane is additionally required because the oracle's
/// archive behavior is event-composed rather than self-contained. The optional
/// `sessions` service is consumed when present, matching the oracle's optional
/// live-store lookup. The opened domain is closed by activation teardown.
pub async fn install_workspace_registry(
    ctx: &CordisContext,
) -> Result<Arc<WorkspaceRegistry>, WorkspaceError> {
    if ctx.has(WORKSPACE_REGISTRY_SERVICE_KEY) {
        return Err(WorkspaceError::internal(format!(
            "service {WORKSPACE_REGISTRY_SERVICE_KEY} already has a provider"
        )));
    }
    let storage_domain = ctx
        .get::<DomainFacility>(STORAGE_DOMAIN_SERVICE_KEY)
        .ok_or_else(|| missing_injected_service(STORAGE_DOMAIN_SERVICE_KEY))?;
    let session_persistence = ctx
        .get::<SessionPersistenceService>(SESSION_PERSISTENCE_SERVICE_KEY)
        .ok_or_else(|| missing_injected_service(SESSION_PERSISTENCE_SERVICE_KEY))?;
    let plane = ctx
        .get::<EventPlane>(EVENT_PLANE_SERVICE_KEY)
        .ok_or_else(|| missing_injected_service(EVENT_PLANE_SERVICE_KEY))?;

    let existing_events = ctx.get::<WorkspaceEvents>(WORKSPACE_EVENTS_SERVICE_KEY);
    let events = existing_events
        .clone()
        .unwrap_or_else(|| Arc::new(WorkspaceEvents::new(&plane)));
    let live = live_session_index_from_context(ctx);
    let catalog = Arc::new(SessionPersistenceCatalog::from_service(
        &session_persistence,
        live,
    ));

    let domain = storage_domain
        .open(workspace_storage_domain_spec())
        .await
        .map_err(domain_error)?;
    let closing_domain = domain.clone();
    if let Err(error) = ctx.effect(move || async move {
        if let Err(error) = closing_domain.close().await {
            tracing::warn!("workspace domain close failed during teardown: {error}");
        }
    }) {
        let _ = domain.close().await;
        return Err(context_error(error));
    }

    let registry =
        match open_workspace_registry_domain(&domain, catalog, events.as_ref().clone()).await {
            Ok(registry) => registry,
            Err(error) => {
                let _ = domain.close().await;
                return Err(error);
            }
        };

    if existing_events.is_none() {
        if let Err(error) = ctx.provide(WORKSPACE_EVENTS_SERVICE_KEY, events) {
            let _ = domain.close().await;
            return Err(context_error(error));
        }
    }
    let registry = Arc::new(registry);
    if let Err(error) = ctx.provide(WORKSPACE_REGISTRY_SERVICE_KEY, registry.clone()) {
        let _ = domain.close().await;
        return Err(context_error(error));
    }
    Ok(registry)
}

/// Native Cordis plugin equivalent of the oracle's default-exported
/// `WorkspaceRegistry` service class. Mount providers for `storageDomain`,
/// `sessionPersistence`, and the native event plane before this plugin.
pub struct WorkspaceRegistryPlugin;

impl WorkspaceRegistryPlugin {
    pub fn new() -> Self {
        Self
    }
}

impl Default for WorkspaceRegistryPlugin {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Plugin for WorkspaceRegistryPlugin {
    fn name(&self) -> &'static str {
        "workspace"
    }

    async fn apply(&self, ctx: &CordisContext) -> dsh_prelude::anyhow::Result<()> {
        install_workspace_registry(ctx)
            .await
            .map_err(dsh_prelude::anyhow::Error::msg)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_cordis::{EventPlaneProvider, Runtime, SharedNext, SharedWaterfallListener};
    use dsh_core_session::SESSION_FORMAT_VERSION;
    use dsh_session_session_persistence::{
        SessionAccess, SessionHandle, SessionPersistenceCreateOptions, SessionPersistenceError,
        SessionPersistenceRevision, SessionPersistenceSnapshot,
    };
    use dsh_storage_storage::units::u034c::Storage;
    use dsh_storage_storage_domain::units::u032c::Config as StorageDomainConfig;
    use dsh_storage_storage_json::units::u029b::{Config as JsonStorageConfig, JsonStorageBackend};

    fn catalog(headers: Vec<SessionHeader>) -> Arc<MemorySessionCatalog> {
        Arc::new(MemorySessionCatalog::new(headers))
    }

    #[derive(Default)]
    struct ScriptedPersistence {
        globals: std::sync::atomic::AtomicUsize,
        puts: std::sync::atomic::AtomicUsize,
        deletes: std::sync::atomic::AtomicUsize,
        fail_globals: RwLock<Vec<usize>>,
        fail_puts: RwLock<Vec<usize>>,
        fail_deletes: RwLock<Vec<usize>>,
    }

    impl ScriptedPersistence {
        fn fail_global_at(&self, at: usize) {
            self.fail_globals.write().unwrap().push(at);
        }

        fn fail_delete_at(&self, at: usize) {
            self.fail_deletes.write().unwrap().push(at);
        }
    }

    #[dsh_prelude::async_trait]
    impl WorkspacePersistence for ScriptedPersistence {
        async fn write_global(&self, _state: &WorkspaceDomainState) -> Result<(), WorkspaceError> {
            let at = self
                .globals
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                + 1;
            if self.fail_globals.read().unwrap().contains(&at) {
                return Err(WorkspaceError::storage("scripted global failure"));
            }
            Ok(())
        }

        async fn put_record(
            &self,
            _id: &WorkspaceId,
            _record: &WorkspaceRecord,
        ) -> Result<(), WorkspaceError> {
            let at = self.puts.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            if self.fail_puts.read().unwrap().contains(&at) {
                return Err(WorkspaceError::storage("scripted put failure"));
            }
            Ok(())
        }

        async fn delete_record(&self, _id: &WorkspaceId) -> Result<(), WorkspaceError> {
            let at = self
                .deletes
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                + 1;
            if self.fail_deletes.read().unwrap().contains(&at) {
                return Err(WorkspaceError::storage("scripted delete failure"));
            }
            Ok(())
        }
    }

    fn temp_dir(name: &str) -> String {
        let root = std::env::temp_dir().join(format!("dsh-workspace-rust-{}", Uuid::new_v4()));
        let path = root.join(name);
        std::fs::create_dir_all(&path).expect("create temp directory");
        std::fs::canonicalize(path)
            .expect("canonical temp directory")
            .to_string_lossy()
            .into_owned()
    }

    struct RefusingActivity;

    impl SharedWaterfallListener<SessionActivityRequest, WorkspaceActivityResult> for RefusingActivity {
        fn call(
            &self,
            _input: SessionActivityRequest,
            next: SharedNext<SessionActivityRequest, WorkspaceActivityResult>,
        ) -> CordisBoxFuture<'static, WorkspaceActivityResult> {
            Box::pin(async move {
                let mut rest = next.run().await?;
                rest.insert(
                    0,
                    SessionActivity {
                        kind: "turn".to_owned(),
                        items: None,
                    },
                );
                Ok(rest)
            })
        }
    }

    fn recording_parallel_callback(
        label: &'static str,
        calls: Arc<Mutex<Vec<&'static str>>>,
        fail: bool,
    ) -> WorkspaceParallelCallback {
        Arc::new(move |_request| {
            let calls = calls.clone();
            Box::pin(async move {
                calls.lock().expect("parallel calls poisoned").push(label);
                if fail {
                    Err(WorkspaceError::internal(format!("{label} failed")))
                } else {
                    Ok(())
                }
            })
        })
    }

    struct ArchiveEventPlugin {
        events: WorkspaceEvents,
        calls: Arc<Mutex<Vec<&'static str>>>,
        fail_unarchiving: Arc<AtomicBool>,
    }

    #[async_trait]
    impl Plugin for ArchiveEventPlugin {
        fn name(&self) -> &'static str {
            "archive-event-test"
        }

        async fn apply(&self, ctx: &CordisContext) -> dsh_prelude::anyhow::Result<()> {
            self.events
                .activity_waterfall()
                .on(ctx, false, RefusingActivity)?;
            self.events.stop_event().on(
                ctx,
                false,
                recording_parallel_callback("stop", self.calls.clone(), false),
            )?;
            self.events.archived_event().on(
                ctx,
                false,
                recording_parallel_callback("archived", self.calls.clone(), false),
            )?;
            let fail = self.fail_unarchiving.clone();
            self.events.unarchiving_event().on(
                ctx,
                false,
                Arc::new(move |_request| {
                    let fail = fail.clone();
                    Box::pin(async move {
                        if fail.load(Ordering::SeqCst) {
                            Err(WorkspaceError::internal("unarchiving failed"))
                        } else {
                            Ok(())
                        }
                    })
                }),
            )?;
            let second_fail = self.fail_unarchiving.clone();
            self.events.unarchiving_event().on(
                ctx,
                false,
                Arc::new(move |_request| {
                    let fail = second_fail.clone();
                    Box::pin(async move {
                        if fail.load(Ordering::SeqCst) {
                            Err(WorkspaceError::internal("second unarchiving failed"))
                        } else {
                            Ok(())
                        }
                    })
                }),
            )?;
            Ok(())
        }
    }

    struct StaticPersistence {
        headers: Vec<CoreSessionHeader>,
    }

    impl StaticPersistence {
        fn new(headers: Vec<CoreSessionHeader>) -> Self {
            Self { headers }
        }

        fn unavailable<T>(&self) -> Result<T, SessionPersistenceError> {
            Err(SessionPersistenceError::InvalidArgument(
                "static persistence test double only implements list/stat".into(),
            ))
        }
    }

    #[async_trait]
    impl SessionPersistence for StaticPersistence {
        async fn create(
            &self,
            _header: CoreSessionHeader,
            _options: SessionPersistenceCreateOptions,
        ) -> Result<Box<dyn SessionHandle>, SessionPersistenceError> {
            self.unavailable()
        }

        async fn open(
            &self,
            _id: &CoreSessionId,
            _access: SessionAccess,
        ) -> Result<Box<dyn SessionHandle>, SessionPersistenceError> {
            self.unavailable()
        }

        async fn flush(&self) -> Result<(), SessionPersistenceError> {
            Ok(())
        }

        async fn stat(
            &self,
            id: &CoreSessionId,
        ) -> Result<Option<SessionPersistenceSnapshot>, SessionPersistenceError> {
            Ok(self
                .headers
                .iter()
                .find(|header| &header.id == id)
                .map(|header| SessionPersistenceSnapshot {
                    header: header.clone(),
                    format_status: None,
                    revision: SessionPersistenceRevision::from("static"),
                    event_count: Some(0),
                    size_bytes: Some(0),
                    location: None,
                }))
        }

        async fn list(&self) -> Result<Vec<SessionPersistenceSnapshot>, SessionPersistenceError> {
            Ok(self
                .headers
                .iter()
                .map(|header| SessionPersistenceSnapshot {
                    header: header.clone(),
                    format_status: None,
                    revision: SessionPersistenceRevision::from("static"),
                    event_count: Some(0),
                    size_bytes: Some(0),
                    location: None,
                })
                .collect())
        }
    }

    fn core_header(id: &str, created_at: u64, cwd: Option<String>) -> CoreSessionHeader {
        CoreSessionHeader {
            version: SESSION_FORMAT_VERSION,
            id: CoreSessionId::from(id),
            created_at,
            is_seeded: false,
            cwd,
            parent_session: None,
            origin: None,
            delegation_depth: None,
            agent_preset: None,
        }
    }

    struct CompositionProviders {
        storage_domain: Arc<DomainFacility>,
        session_persistence: Arc<SessionPersistenceService>,
    }

    #[async_trait]
    impl Plugin for CompositionProviders {
        fn name(&self) -> &'static str {
            "workspace-composition-providers"
        }

        async fn apply(&self, ctx: &CordisContext) -> dsh_prelude::anyhow::Result<()> {
            ctx.provide(STORAGE_DOMAIN_SERVICE_KEY, self.storage_domain.clone())?;
            ctx.provide(
                SESSION_PERSISTENCE_SERVICE_KEY,
                self.session_persistence.clone(),
            )?;
            Ok(())
        }
    }

    #[test]
    fn path_functions_match_node_platform_semantics() {
        assert!(fully_qualified_workspace_path("C:\\", "win32"));
        assert!(fully_qualified_workspace_path("C:\\work", "win32"));
        assert!(fully_qualified_workspace_path("\\\\server\\share", "win32"));
        assert!(!fully_qualified_workspace_path("C:", "win32"));
        assert!(!fully_qualified_workspace_path("C:work", "win32"));
        assert!(!fully_qualified_workspace_path("\\work", "win32"));
        assert!(fully_qualified_workspace_path("/", "linux"));
        assert!(fully_qualified_workspace_path("/work", "darwin"));
        assert!(!fully_qualified_workspace_path("work", "linux"));
        assert_eq!(default_workspace_title("C:\\", "win32"), "C:\\");
        assert_eq!(default_workspace_title("C:\\work", "win32"), "work");
        assert_eq!(
            default_workspace_title("\\\\server\\share", "win32"),
            "share"
        );
        assert_eq!(default_workspace_title("/", "linux"), "/");
        assert_eq!(default_workspace_title("/work/", "darwin"), "work");
    }

    #[test]
    fn durable_state_uses_wire_field_names_and_defaults() {
        let json = dsh_prelude::serde_json::json!({
            "initialized": false,
            "workspaceIds": []
        });
        let state: WorkspaceDomainState = dsh_prelude::serde_json::from_value(json).unwrap();
        assert!(!state.initialized);
        assert!(state.archived_session_ids.is_empty());
        assert!(state.pinned_session_ids.is_empty());
        assert!(state.default_workspace_id.is_none());

        let record = WorkspaceRecord {
            path: "/tmp/work".into(),
            title: "work".into(),
            session_ids: vec![session_id("s1")],
            created_at: "2026-07-24T00:00:00.000Z".into(),
            updated_at: "2026-07-24T00:00:00.000Z".into(),
        };
        let encoded = dsh_prelude::serde_json::to_value(&record).unwrap();
        assert!(encoded.get("sessionIds").is_some());
        assert!(encoded.get("createdAt").is_some());
        assert!(encoded.get("id").is_none());

        let pending = PendingWorkspaceMutation::Create {
            workspace_id: workspace_id("w1"),
        };
        assert_eq!(
            dsh_prelude::serde_json::to_value(&pending).unwrap(),
            dsh_prelude::serde_json::json!({
                "operation": "create",
                "workspaceId": "w1"
            })
        );
    }

    #[test]
    fn bootstrap_groups_by_canonical_cwd_newest_first() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime");
        runtime.block_on(async {
            let older = temp_dir("older");
            let newer = temp_dir("newer");
            let store = catalog(vec![
                SessionHeader::new("older-first", 100, Some(older.clone())),
                SessionHeader::new("newer-only", 500, Some(newer.clone())),
                SessionHeader::new("older-latest", 300, Some(older.clone())),
                SessionHeader::new("no-cwd", 900, None),
            ]);
            let registry = WorkspaceRegistry::open(store).await.unwrap();
            let paths = registry
                .list()
                .iter()
                .map(Workspace::path)
                .collect::<Vec<_>>();
            assert_eq!(paths, vec![newer.clone(), older.clone()]);
            let memberships = registry
                .list()
                .iter()
                .map(|workspace| {
                    workspace
                        .session_ids()
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>();
            assert_eq!(
                memberships,
                vec![vec!["newer-only"], vec!["older-latest", "older-first"]]
            );
        });
    }

    #[test]
    fn create_reuses_canonical_path_and_workspace_order_moves() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime");
        runtime.block_on(async {
            let first_dir = temp_dir("first");
            let second_dir = temp_dir("second");
            let registry = WorkspaceRegistry::open(catalog(vec![])).await.unwrap();
            let first = registry
                .create(&first_dir, Some("Original".into()))
                .await
                .unwrap();
            let second = registry.create(&second_dir, None).await.unwrap();
            let reused = registry
                .create(&first_dir, Some("Ignored".into()))
                .await
                .unwrap();
            assert_eq!(reused, first);
            assert_eq!(first.title(), "Original");
            assert_eq!(registry.list(), vec![second.clone(), first.clone()]);
            let order = registry
                .insert_before(&first.id, Some(&second.id))
                .await
                .unwrap();
            assert_eq!(order, vec![first.id.clone(), second.id.clone()]);
        });
    }

    #[test]
    fn attach_prepends_and_move_rejects_unaccounted_anchor() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime");
        runtime.block_on(async {
            let dir = temp_dir("members");
            let store = catalog(vec![]);
            let registry = WorkspaceRegistry::open(store.clone()).await.unwrap();
            store.set_stored(vec![
                SessionHeader::new("s1", 100, Some(dir.clone())),
                SessionHeader::new("s2", 200, Some(dir.clone())),
            ]);
            let workspace = registry.create(&dir, None).await.unwrap();
            workspace.attach_session("s1").await.unwrap();
            workspace.attach_session("s2").await.unwrap();
            assert_eq!(
                workspace
                    .session_ids()
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>(),
                vec!["s2", "s1"]
            );
            workspace
                .insert_session_before("missing", Some(session_id("s1")))
                .await
                .unwrap_err();
            workspace.insert_session_before("s2", None).await.unwrap();
            assert_eq!(
                workspace
                    .session_ids()
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>(),
                vec!["s1", "s2"]
            );
        });
    }

    #[test]
    fn archive_drops_pin_and_pin_order_prepends() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime");
        runtime.block_on(async {
            let store = catalog(vec![
                SessionHeader::new("s1", 100, None),
                SessionHeader::new("s2", 200, None),
            ]);
            let registry = WorkspaceRegistry::open(store).await.unwrap();
            registry.pin_session("s1").await.unwrap();
            registry.pin_session("s2").await.unwrap();
            assert_eq!(
                registry
                    .pinned_session_ids()
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>(),
                vec!["s2", "s1"]
            );
            registry
                .archive_session("s1", ArchiveSessionOptions::default())
                .await
                .unwrap();
            assert_eq!(
                registry
                    .archived_session_ids()
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>(),
                vec!["s1"]
            );
            assert_eq!(
                registry
                    .pinned_session_ids()
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>(),
                vec!["s2"]
            );
            let error = registry.pin_session("s1").await.unwrap_err();
            assert!(matches!(error, WorkspaceError::ArchivedSessionPin(_)));
        });
    }

    #[test]
    fn missing_directory_candidate_is_preserved_but_invalid_is_filtered() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime");
        runtime.block_on(async {
            let dir = temp_dir("missing-member");
            let missing = format!("{dir}/missing-child");
            let store = catalog(vec![
                SessionHeader::new("missing", 100, Some(missing)),
                SessionHeader::new("no-cwd", 200, None),
            ]);
            let registry = WorkspaceRegistry::new(store);
            let mut snapshot = registry.snapshot();
            let id = workspace_id("w1");
            snapshot.records.insert(
                id.clone(),
                WorkspaceRecord {
                    path: dir,
                    title: "missing-member".into(),
                    session_ids: vec![session_id("missing"), session_id("no-cwd")],
                    created_at: "2026-07-24T00:00:00.000Z".into(),
                    updated_at: "2026-07-24T00:00:00.000Z".into(),
                },
            );
            snapshot.state.initialized = true;
            snapshot.state.workspace_ids = vec![id.clone()];
            let registry =
                WorkspaceRegistry::from_snapshot(registry.inner.catalog.clone(), snapshot);
            registry.start().await.unwrap();
            assert_eq!(
                registry
                    .get(&id)
                    .unwrap()
                    .session_ids()
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>(),
                vec!["missing"]
            );
        });
    }
    #[test]
    fn create_rolls_back_record_when_order_write_fails() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime");
        runtime.block_on(async {
            let dir = temp_dir("order-write-failure");
            let persistence = Arc::new(ScriptedPersistence::default());
            persistence.fail_global_at(3);
            let registry =
                WorkspaceRegistry::open_with_persistence(catalog(vec![]), persistence.clone())
                    .await
                    .unwrap();
            let error = registry.create(&dir, None).await.unwrap_err();
            assert!(error.to_string().contains("scripted global failure"));
            let snapshot = registry.snapshot();
            assert!(snapshot.records.is_empty());
            assert!(snapshot.state.workspace_ids.is_empty());
            assert!(snapshot.state.pending_mutation.is_none());

            persistence.fail_globals.write().unwrap().clear();
            assert!(registry.create(&dir, None).await.is_ok());
            assert_eq!(registry.list().len(), 1);
        });
    }

    #[test]
    fn failed_create_record_rollback_leaves_recoverable_pending_marker() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime");
        runtime.block_on(async {
            let dir = temp_dir("create-rollback-failure");
            let persistence = Arc::new(ScriptedPersistence::default());
            persistence.fail_global_at(3);
            persistence.fail_delete_at(1);
            let registry =
                WorkspaceRegistry::open_with_persistence(catalog(vec![]), persistence.clone())
                    .await
                    .unwrap();
            let error = registry.create(&dir, None).await.unwrap_err();
            assert!(error.to_string().contains("record rollback both failed"));
            let snapshot = registry.snapshot();
            assert_eq!(snapshot.records.len(), 1);
            assert!(snapshot.state.workspace_ids.is_empty());
            assert!(matches!(
                snapshot.state.pending_mutation,
                Some(PendingWorkspaceMutation::Create { .. })
            ));

            persistence.fail_globals.write().unwrap().clear();
            persistence.fail_deletes.write().unwrap().clear();
            assert!(registry.create(&dir, None).await.is_ok());
            let snapshot = registry.snapshot();
            assert_eq!(snapshot.records.len(), 1);
            assert_eq!(snapshot.state.workspace_ids.len(), 1);
            assert!(snapshot.state.pending_mutation.is_none());
        });
    }
    #[test]
    fn delete_failure_rolls_back_order_and_deleted_handle_keeps_snapshot() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime");
        runtime.block_on(async {
            let dir = temp_dir("delete-failure");
            let persistence = Arc::new(ScriptedPersistence::default());
            let registry =
                WorkspaceRegistry::open_with_persistence(catalog(vec![]), persistence.clone())
                    .await
                    .unwrap();
            let workspace = registry.create(&dir, Some("kept".into())).await.unwrap();
            persistence.fail_delete_at(1);
            let error = registry.delete(&workspace.id).await.unwrap_err();
            assert!(error.to_string().contains("scripted delete failure"));
            assert_eq!(registry.list(), vec![workspace.clone()]);
            assert_eq!(workspace.title(), "kept");

            persistence.fail_deletes.write().unwrap().clear();
            assert!(registry.delete(&workspace.id).await.unwrap());
            assert!(registry.get(&workspace.id).is_none());
            assert_eq!(workspace.title(), "kept");
            assert_eq!(workspace.path(), dir);
            assert_eq!(registry.delete(&workspace.id).await.unwrap(), false);
        });
    }
    #[test]
    fn first_use_initializes_once_and_retains_default_marker_after_delete() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime");
        runtime.block_on(async {
            let root = temp_dir("first-use");
            let desired = format!("{root}/nested/Workspace");
            let registry = WorkspaceRegistry::open(catalog(vec![])).await.unwrap();
            let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let calls_in_closure = calls.clone();
            let desired_in_closure = desired.clone();
            let workspace = registry
                .initialize_default(move || {
                    calls_in_closure.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let desired = desired_in_closure.clone();
                    async move { Ok(desired) }
                })
                .await
                .unwrap()
                .unwrap();
            assert_eq!(workspace.title(), "Workspace");
            assert_eq!(workspace.path(), desired);
            assert_eq!(
                registry.snapshot().state.default_workspace_id,
                Some(workspace.id.clone())
            );

            let repeated = registry
                .initialize_default(|| async { Ok(String::from("/unused")) })
                .await
                .unwrap()
                .unwrap();
            assert_eq!(repeated, workspace);
            assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);

            assert!(registry.delete(&workspace.id).await.unwrap());
            assert!(
                registry
                    .initialize_default(|| async { Ok(String::from("/unused")) })
                    .await
                    .unwrap()
                    .is_none()
            );
            assert_eq!(
                registry.snapshot().state.default_workspace_id,
                Some(workspace.id.clone())
            );
        });
    }

    #[test]
    fn attach_rejects_missing_unresolved_nondirectory_and_mismatched_cwd() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime");
        runtime.block_on(async {
            let dir = temp_dir("attach-validation");
            let other = temp_dir("attach-other");
            let file = format!("{other}/plain.txt");
            std::fs::write(&file, "file").unwrap();
            let missing = format!("{other}/missing");
            let store = catalog(vec![]);
            let registry = WorkspaceRegistry::open(store.clone()).await.unwrap();
            store.set_stored(vec![
                SessionHeader::new("no-cwd", 1, None),
                SessionHeader::new("missing", 2, Some(missing.clone())),
                SessionHeader::new("file", 3, Some(file.clone())),
                SessionHeader::new("other", 4, Some(other.clone())),
            ]);
            let workspace = registry.create(&dir, None).await.unwrap();

            let error = workspace.attach_session("no-cwd").await.unwrap_err();
            assert!(error.to_string().contains("carries no cwd"));
            let error = workspace.attach_session("missing").await.unwrap_err();
            assert!(error.to_string().contains("does not resolve"));
            let error = workspace.attach_session("file").await.unwrap_err();
            assert!(error.to_string().contains("is not a directory"));
            let error = workspace.attach_session("other").await.unwrap_err();
            assert!(error.to_string().contains("its cwd resolves to"));
            assert!(workspace.session_ids().is_empty());
        });
    }

    #[test]
    fn archive_events_refuse_dispatch_and_are_effect_scoped() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime");
        runtime.block_on(async {
            let events = WorkspaceEvents::isolated();
            let registry = WorkspaceRegistry::with_persistence_and_events(
                catalog(vec![SessionHeader::new("s1", 1, None)]),
                Arc::new(NoopWorkspacePersistence),
                events.clone(),
            );
            registry.start().await.unwrap();
            let calls = Arc::new(Mutex::new(Vec::new()));
            let fail_unarchiving = Arc::new(AtomicBool::new(false));
            let plugin = ArchiveEventPlugin {
                events: events.clone(),
                calls: calls.clone(),
                fail_unarchiving: fail_unarchiving.clone(),
            };
            let mut runtime = Runtime::new();
            runtime.mount(&plugin).await.unwrap();

            let error = registry
                .archive_session("s1", ArchiveSessionOptions::default())
                .await
                .unwrap_err();
            assert!(matches!(error, WorkspaceError::ActiveSession(_)));
            assert!(calls.lock().unwrap().is_empty());

            registry
                .archive_session(
                    "s1",
                    ArchiveSessionOptions {
                        stop_activity: true,
                    },
                )
                .await
                .unwrap();
            assert_eq!(*calls.lock().unwrap(), vec!["stop", "archived"]);

            fail_unarchiving.store(true, Ordering::SeqCst);
            let error = registry.unarchive_session("s1").await.unwrap_err();
            assert!(error.to_string().contains("unarchiving failed"));
            assert!(error.to_string().contains("second unarchiving failed"));
            assert_eq!(
                registry
                    .archived_session_ids()
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>(),
                vec!["s1"]
            );

            fail_unarchiving.store(false, Ordering::SeqCst);
            registry.unarchive_session("s1").await.unwrap();
            assert!(registry.archived_session_ids().is_empty());

            runtime.shutdown().await;
            assert_eq!(events.stop_event().listener_count(), 0);
            assert_eq!(events.archived_event().listener_count(), 0);
            assert_eq!(events.unarchiving_event().listener_count(), 0);
            registry
                .archive_session(
                    "s1",
                    ArchiveSessionOptions {
                        stop_activity: true,
                    },
                )
                .await
                .unwrap();
            assert_eq!(*calls.lock().unwrap(), vec!["stop", "archived"]);
        });
    }

    #[test]
    fn plugin_composes_storage_session_persistence_and_workspace_services() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime");
        runtime.block_on(async {
            let workspace_dir = temp_dir("composed-workspace");
            let storage_root = std::path::PathBuf::from(temp_dir("workspace-storage"));
            let storage = Storage::default();
            let json_backend = Arc::new(JsonStorageBackend::new(JsonStorageConfig {
                root: storage_root.clone(),
            }));
            let _registration = storage.backend.register("json", json_backend).unwrap();
            let facility = Arc::new(DomainFacility::new(
                storage,
                StorageDomainConfig {
                    backend: "json".to_owned(),
                    routes: HashMap::new(),
                },
            ));
            let persistence = Arc::new(SessionPersistenceService::new(Arc::new(
                StaticPersistence::new(vec![core_header(
                    "persisted",
                    10,
                    Some(workspace_dir.clone()),
                )]),
            )));
            let plane = Arc::new(EventPlane::new());
            let plane_provider = EventPlaneProvider::new(plane.clone());
            let providers = CompositionProviders {
                storage_domain: facility.clone(),
                session_persistence: persistence,
            };
            let workspace_plugin = WorkspaceRegistryPlugin::new();
            let mut runtime = Runtime::new();
            runtime.mount(&plane_provider).await.unwrap();
            runtime.mount(&providers).await.unwrap();
            runtime.mount(&workspace_plugin).await.unwrap();

            let registry = runtime
                .get::<WorkspaceRegistry>(WORKSPACE_REGISTRY_SERVICE_KEY)
                .expect("workspace registry service is published");
            let published_events = runtime
                .get::<WorkspaceEvents>(WORKSPACE_EVENTS_SERVICE_KEY)
                .expect("workspace events service is published");
            assert_eq!(published_events.stop_event().listener_count(), 0);
            assert_eq!(registry.list().len(), 1);
            assert_eq!(registry.list()[0].path(), workspace_dir);
            assert_eq!(
                registry.list()[0]
                    .session_ids()
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>(),
                vec!["persisted"]
            );
            assert!(storage_root.join("workspace.json").exists());

            runtime.shutdown().await;

            let reopened = facility
                .open(workspace_storage_domain_spec())
                .await
                .expect("workspace domain reopens after plugin teardown");
            let snapshot =
                workspace_snapshot_from_domain(&reopened).expect("read durable workspace snapshot");
            assert!(snapshot.state.initialized);
            assert_eq!(snapshot.records.len(), 1);
            reopened.close().await.unwrap();
        });
    }
}
