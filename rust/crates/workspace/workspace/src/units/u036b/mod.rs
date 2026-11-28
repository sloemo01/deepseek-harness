//! Workspace domain (`version: 2`): durable workspace records, canonical path
//! identity, header-validated session membership, ordering, archive/pin state,
//! and pending-mutation recovery.
//!
//! Ported from `packages/workspace/workspace/src/{entity,index,paths,spec,types}.ts`.
//! The crate is deliberately independent of the unfinished Cordis/storage migration
//! units: persistence and session-catalog integration enter through the traits in
//! this module while the state machine and durable data format remain here.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::future::Future;
use std::io;
use std::ops::Deref;
use std::path::Path;
use std::sync::{Arc, RwLock};

use dsh_prelude::async_trait;
use dsh_prelude::chrono::{DateTime, SecondsFormat, Utc};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::tokio::sync::Mutex as AsyncMutex;
use dsh_prelude::tracing;
use dsh_prelude::uuid::Uuid;

pub const WORKSPACE_DOMAIN_NAME: &str = "workspace";
pub const WORKSPACE_DOMAIN_VERSION: u32 = 2;
pub const WORKSPACE_TABLE_NAME: &str = "workspaces";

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

pub type SessionActivityKind = String;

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
    Create { workspace_id: WorkspaceId },
    #[serde(rename = "delete")]
    Delete { workspace_id: WorkspaceId },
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
    pub delegation_depth: Option<u32>,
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
}

/// In-memory catalog useful for tests and for the first native bootstrap.
#[derive(Default)]
pub struct MemorySessionCatalog {
    stored: RwLock<Vec<SessionHeader>>,
    live: RwLock<HashMap<SessionId, SessionHeader>>,
}

impl MemorySessionCatalog {
    pub fn new(stored: Vec<SessionHeader>) -> Self {
        Self {
            stored: RwLock::new(stored),
            live: RwLock::new(HashMap::new()),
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
        self.live
            .read()
            .expect("session catalog lock poisoned")
            .values()
            .cloned()
            .collect()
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
    index: RwLock<SessionPathIndex>,
    operation: AsyncMutex<()>,
    catalog: Arc<dyn SessionCatalog>,
    activity_providers: RwLock<Vec<Arc<dyn WorkspaceActivityProvider>>>,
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

fn parse_iso_ms(value: &str) -> i64 {
    DateTime::parse_from_rfc3339(value)
        .map(|instant| instant.timestamp_millis())
        .unwrap_or(0)
}

/// One workspace handle. Consumers see immutable snapshots for scalar fields;
/// mutations go through the registry write chain and stamp `updatedAt` exactly
/// once per committed durable mutation.
#[derive(Clone)]
pub struct Workspace {
    pub id: WorkspaceId,
    inner: Arc<RegistryInner>,
}

impl PartialEq for Workspace {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for Workspace {}

impl fmt::Debug for Workspace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Workspace").field("id", &self.id).finish()
    }
}

impl Workspace {
    fn record(&self) -> Result<WorkspaceRecord, WorkspaceError> {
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
        self.record()
            .expect("workspace handle outlived its record")
            .path
    }

    pub fn title(&self) -> String {
        self.record()
            .expect("workspace handle outlived its record")
            .title
    }

    pub fn created_at(&self) -> String {
        self.record()
            .expect("workspace handle outlived its record")
            .created_at
    }

    pub fn updated_at(&self) -> String {
        self.record()
            .expect("workspace handle outlived its record")
            .updated_at
    }

    /// Header-validated members in manual order. Missing-directory candidates
    /// are preserved; absent headers, invalid cwd facts, and mismatches are not.
    pub fn session_ids(&self) -> Vec<SessionId> {
        let Ok(record) = self.record() else {
            return Vec::new();
        };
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
        self.mutate(move |mut record| {
            record.title = title;
            Ok(record)
        })
        .await
    }

    /// Prepend a session after validating that its stored/live canonical cwd
    /// equals this workspace's immutable canonical path.
    pub async fn attach_session(
        &self,
        session_id: impl Into<SessionId>,
    ) -> Result<(), WorkspaceError> {
        let session_id = session_id.into();
        let snapshot = self.record()?;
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
        let path = self.record()?.path;
        match dsh_prelude::tokio::fs::metadata(&path).await {
            Ok(metadata) if metadata.is_dir() => Ok("ok"),
            _ => Ok("missing-dir"),
        }
    }

    async fn mutate<F>(&self, f: F) -> Result<(), WorkspaceError>
    where
        F: FnOnce(WorkspaceRecord) -> Result<WorkspaceRecord, WorkspaceError> + Send,
    {
        let _guard = self.inner.operation.lock().await;
        recover_pending_mutation(&self.inner)?;
        let current = self.record()?;
        let changed = f(current.clone())?;
        let session_ids = changed
            .session_ids
            .iter()
            .filter(|id| self.inner.candidate_matches(id, &changed.path))
            .cloned()
            .collect::<Vec<_>>();
        if changed == current && session_ids.len() == current.session_ids.len() {
            return Ok(());
        }
        let mut next = changed;
        next.session_ids = session_ids;
        next.updated_at = now_iso();
        self.inner
            .records
            .write()
            .expect("workspace records lock poisoned")
            .insert(self.id.clone(), next);
        Ok(())
    }
}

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

fn recover_pending_mutation(inner: &Arc<RegistryInner>) -> Result<(), WorkspaceError> {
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
    inner
        .records
        .write()
        .expect("workspace records lock poisoned")
        .remove(&id);
    let mut next = state;
    next.pending_mutation = None;
    inner.set_state(next);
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
        Self {
            inner: Arc::new(RegistryInner {
                state: RwLock::new(WorkspaceDomainState::default()),
                records: RwLock::new(HashMap::new()),
                index: RwLock::new(SessionPathIndex::default()),
                operation: AsyncMutex::new(()),
                catalog,
                activity_providers: RwLock::new(Vec::new()),
            }),
        }
    }

    pub fn from_snapshot(
        catalog: Arc<dyn SessionCatalog>,
        snapshot: WorkspaceRegistrySnapshot,
    ) -> Self {
        let registry = Self::new(catalog);
        registry.inner.set_state(snapshot.state);
        *registry
            .inner
            .records
            .write()
            .expect("workspace records lock poisoned") = snapshot.records.into_iter().collect();
        registry
    }

    pub async fn open(catalog: Arc<dyn SessionCatalog>) -> Result<Self, WorkspaceError> {
        let registry = Self::new(catalog);
        registry.start().await?;
        Ok(registry)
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

    /// Open the domain state machine: recover one explicit pending mutation,
    /// validate durable invariants, complete the one-time header bootstrap,
    /// index live sessions, and report filtered candidates.
    pub async fn start(&self) -> Result<(), WorkspaceError> {
        recover_pending_mutation(&self.inner)?;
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
            self.bootstrap(&headers)?;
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
        recover_pending_mutation(&self.inner)?;
        self.create_canonical(canonical, title, false)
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
        recover_pending_mutation(&self.inner)?;
        let state = self.inner.state();
        if let Some(id) = state.default_workspace_id.clone() {
            return Ok(self.get(&id));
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
        .map(Some)
    }

    fn create_canonical(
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
        self.inner.set_state(pending);
        self.inner
            .records
            .write()
            .expect("workspace records lock poisoned")
            .insert(id.clone(), record);
        let mut next = state;
        next.pending_mutation = None;
        next.initialized = true;
        if first_use {
            next.default_workspace_id = Some(id.clone());
        }
        next.workspace_ids.insert(0, id.clone());
        self.inner.set_state(next);
        Ok(Workspace {
            id,
            inner: Arc::clone(&self.inner),
        })
    }

    pub fn get(&self, id: &WorkspaceId) -> Option<Workspace> {
        let state = self.inner.state();
        if !state.workspace_ids.contains(id) {
            return None;
        }
        if !self
            .inner
            .records
            .read()
            .expect("workspace records lock poisoned")
            .contains_key(id)
        {
            return None;
        }
        Some(Workspace {
            id: id.clone(),
            inner: Arc::clone(&self.inner),
        })
    }

    /// Synchronous workspace projection in durable registry order.
    pub fn list(&self) -> Vec<Workspace> {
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
        recover_pending_mutation(&self.inner)?;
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
        self.inner.set_state(next);
        self.inner
            .records
            .write()
            .expect("workspace records lock poisoned")
            .remove(id);
        let mut done = self.inner.state();
        done.pending_mutation = None;
        self.inner.set_state(done);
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
        recover_pending_mutation(&self.inner)?;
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
        self.inner.set_state(next);
        Ok(workspace_ids)
    }

    pub fn archived_session_ids(&self) -> Vec<SessionId> {
        self.inner.state().archived_session_ids
    }

    pub async fn archive_session(
        &self,
        session_id: impl Into<SessionId>,
        options: ArchiveSessionOptions,
    ) -> Result<(), WorkspaceError> {
        let session_id = session_id.into();
        let _guard = self.inner.operation.lock().await;
        recover_pending_mutation(&self.inner)?;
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
            let mut activity = Vec::new();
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
        self.inner.set_state(state);
        if options.stop_activity {
            for provider in self.activity_providers() {
                if let Err(error) = provider.stop(&session_id).await {
                    tracing::warn!(
                        "workspace: stopping session '{}' for archive failed: {}",
                        session_id,
                        error
                    );
                }
            }
        }
        for provider in self.activity_providers() {
            if let Err(error) = provider.archived(&session_id).await {
                tracing::warn!(
                    "Session archived, but archive follow-up admission failed: {}",
                    error
                );
            }
        }
        Ok(())
    }

    pub async fn unarchive_session(
        &self,
        session_id: impl Into<SessionId>,
    ) -> Result<(), WorkspaceError> {
        let session_id = session_id.into();
        let _guard = self.inner.operation.lock().await;
        recover_pending_mutation(&self.inner)?;
        if !self
            .inner
            .state()
            .archived_session_ids
            .contains(&session_id)
        {
            return Ok(());
        }
        for provider in self.activity_providers() {
            provider.unarchiving(&session_id).await?;
        }
        let mut state = self.inner.state();
        state.archived_session_ids.retain(|id| id != &session_id);
        self.inner.set_state(state);
        Ok(())
    }

    pub fn pinned_session_ids(&self) -> Vec<SessionId> {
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
        recover_pending_mutation(&self.inner)?;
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
        self.inner.set_state(state);
        Ok(())
    }

    pub async fn unpin_session(
        &self,
        session_id: impl Into<SessionId>,
    ) -> Result<(), WorkspaceError> {
        let session_id = session_id.into();
        let _guard = self.inner.operation.lock().await;
        recover_pending_mutation(&self.inner)?;
        if !self.inner.state().pinned_session_ids.contains(&session_id) {
            return Ok(());
        }
        let mut state = self.inner.state();
        state.pinned_session_ids.retain(|id| id != &session_id);
        self.inner.set_state(state);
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

    fn bootstrap(&self, headers: &[SessionHeader]) -> Result<(), WorkspaceError> {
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
                    self.inner
                        .records
                        .write()
                        .expect("workspace records lock poisoned")
                        .insert(id.clone(), next);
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
                self.inner
                    .records
                    .write()
                    .expect("workspace records lock poisoned")
                    .insert(id.clone(), record);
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
                .unwrap_or_else(|| parse_iso_ms(&left.created_at));
            let right_time = group_rank
                .get(&right.path)
                .copied()
                .unwrap_or_else(|| parse_iso_ms(&right.created_at));
            right_time
                .cmp(&left_time)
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
        let mut next = self.inner.state();
        next.initialized = true;
        next.workspace_ids = workspace_ids;
        self.inner.set_state(next);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog(headers: Vec<SessionHeader>) -> Arc<MemorySessionCatalog> {
        Arc::new(MemorySessionCatalog::new(headers))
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
            let store = catalog(vec![
                SessionHeader::new("s1", 100, Some(dir.clone())),
                SessionHeader::new("s2", 200, Some(dir.clone())),
            ]);
            let registry = WorkspaceRegistry::open(store).await.unwrap();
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
}
