//! Fork authorization, execution ceilings, durable child records, and tool refusals.

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::shared_tools::{SharedToolTier, shared_tool_names};
use super::types::{ViewerPluginAccess, ViewerPluginPolicy, ViewerSessionMode};

/// Every structured grant-refusal code a guard can emit.
pub const LIVESHARE_FORK_DENIED_CODES: [&str; 5] = [
    "FORK_LIMITS_UNINSTALLED",
    "FORK_CHILD_UNKNOWN",
    "FORK_CHILD_MISMATCH",
    "FORK_TOOL_NOT_PERMITTED",
    "FORK_PATHS_UNKNOWN",
];

/// Error name recorded on every liveshare grant refusal.
pub const LIVESHARE_FORK_DENIED_ERROR_NAME: &str = "LiveshareForkDeniedError";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LiveshareForkDeniedCode {
    #[serde(rename = "FORK_LIMITS_UNINSTALLED")]
    LimitsUninstalled,
    #[serde(rename = "FORK_CHILD_UNKNOWN")]
    ChildUnknown,
    #[serde(rename = "FORK_CHILD_MISMATCH")]
    ChildMismatch,
    #[serde(rename = "FORK_TOOL_NOT_PERMITTED")]
    ToolNotPermitted,
    #[serde(rename = "FORK_PATHS_UNKNOWN")]
    PathsUnknown,
}

impl LiveshareForkDeniedCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LimitsUninstalled => "FORK_LIMITS_UNINSTALLED",
            Self::ChildUnknown => "FORK_CHILD_UNKNOWN",
            Self::ChildMismatch => "FORK_CHILD_MISMATCH",
            Self::ToolNotPermitted => "FORK_TOOL_NOT_PERMITTED",
            Self::PathsUnknown => "FORK_PATHS_UNKNOWN",
        }
    }
}

/// A guard refusal: model-facing reason plus the structured identity the runtime records.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForkToolDenial {
    pub reason: String,
    pub info: ForkToolDenialInfo,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForkToolDenialInfo {
    pub name: String,
    pub code: String,
}

/// Build a guard refusal of the grant.
pub fn fork_tool_denial(
    reason: impl Into<String>,
    code: LiveshareForkDeniedCode,
) -> ForkToolDenial {
    ForkToolDenial {
        reason: reason.into(),
        info: ForkToolDenialInfo {
            name: LIVESHARE_FORK_DENIED_ERROR_NAME.to_owned(),
            code: code.as_str().to_owned(),
        },
    }
}

/// Build a guard refusal of a path outside the granted workspace.
pub fn outside_workspace_denial(reason: impl Into<String>) -> ForkToolDenial {
    ForkToolDenial {
        reason: reason.into(),
        info: ForkToolDenialInfo {
            name: "FsError".to_owned(),
            code: "FS_SANDBOX_DENIED".to_owned(),
        },
    }
}

/// Trusted viewer identity a Relay asserted for one request; never browser-supplied.
pub type ForkViewer = dsh_experimental_liveshare_protocol::units::u083a::IdentityTriple;

/// What the Relay knows about the share a fork request arrived through.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForkShareState {
    pub share_id: String,
    /// Source Sessions this share serves, primary first.
    pub session_ids: Vec<String>,
    pub allows_fork: bool,
    /// Whether the Relay admitted this viewer. This cannot be inferred from an empty ACL.
    pub viewer_admitted: bool,
    /// Tier the owner configured; absent means nothing is driven or forked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_mode: Option<ViewerSessionMode>,
    pub stopped: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewer_plugins: Option<Vec<ViewerPluginPolicy>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewer_plugin_access: Option<ViewerPluginAccess>,
}

/// One fork attempt, carried over the Relay channel with trusted metadata.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForkRequest {
    pub share_id: String,
    pub source_session_id: String,
    /// Completed prefix to fork at; absent forks the whole committed history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_seq: Option<u64>,
    /// Stable key so a retried creation returns the same child instead of making another.
    pub request_key: String,
}

/// Capabilities a forked session runs under.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForkCeiling {
    pub read_only: bool,
    pub allowed_tools: Vec<String>,
    pub denied_capabilities: Vec<String>,
}

fn denied_capabilities(include_writes: bool) -> Vec<String> {
    let mut names = vec![
        "bash",
        "pwsh",
        "cua",
        "plugin_manager",
        "schedule_create",
        "schedule_list",
        "schedule_delete",
        "schedule_update",
        "write",
        "edit",
        "settings-write",
        "credentials",
        "plugin-self-modification",
        "subagent",
        "workspace-write",
        "share-management",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect::<Vec<_>>();
    if include_writes {
        names.retain(|name| name != "write" && name != "edit");
    }
    names
}

/// The ceiling for a shared Session's view tier.
pub fn read_only_fork_ceiling() -> ForkCeiling {
    ForkCeiling {
        read_only: true,
        allowed_tools: shared_tool_names(SharedToolTier::View)
            .into_iter()
            .map(str::to_owned)
            .collect(),
        denied_capabilities: denied_capabilities(false),
    }
}

/// The bounded-write ceiling: the read surface plus confined `edit` and `write`.
pub fn write_fork_ceiling() -> ForkCeiling {
    ForkCeiling {
        read_only: true,
        allowed_tools: shared_tool_names(SharedToolTier::Write)
            .into_iter()
            .map(str::to_owned)
            .collect(),
        denied_capabilities: denied_capabilities(true),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ForkRefusal {
    ShareNotFound,
    ShareStopped,
    ShareExpired,
    ForkNotPermitted,
    ViewerNotAuthorized,
    SourceSessionMismatch,
}

impl ForkRefusal {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ShareNotFound => "share-not-found",
            Self::ShareStopped => "share-stopped",
            Self::ShareExpired => "share-expired",
            Self::ForkNotPermitted => "fork-not-permitted",
            Self::ViewerNotAuthorized => "viewer-not-authorized",
            Self::SourceSessionMismatch => "source-session-mismatch",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ForkDecision {
    Allowed {
        boundary: u64,
        ceiling: ForkCeiling,
        request_key: String,
    },
    Refused {
        code: ForkRefusal,
        message: String,
    },
}

impl ForkDecision {
    fn refuse(code: ForkRefusal, message: &'static str) -> Self {
        Self::Refused {
            code,
            message: message.to_owned(),
        }
    }

    pub fn is_allowed(&self) -> bool {
        matches!(self, Self::Allowed { .. })
    }
}

/// Whether one share's deadline has passed. Unparseable input is not an expiry;
/// invalid timestamps are rejected at parser/config boundaries before they reach here.
pub fn is_expired(expires_at: Option<&str>, now_ms: i64) -> bool {
    let Some(expires_at) = expires_at else {
        return false;
    };
    let Ok(parsed) = DateTime::parse_from_rfc3339(expires_at) else {
        return false;
    };
    parsed.timestamp_millis() <= now_ms
}

/// Decide one fork request in the protocol's exact refusal order.
pub fn decide_fork(
    share: Option<&ForkShareState>,
    request: &ForkRequest,
    now_ms: i64,
) -> ForkDecision {
    let Some(share) = share.filter(|share| share.share_id == request.share_id) else {
        return ForkDecision::refuse(ForkRefusal::ShareNotFound, "share is not registered");
    };
    if share.stopped {
        return ForkDecision::refuse(ForkRefusal::ShareStopped, "share is stopped");
    }
    if is_expired(share.expires_at.as_deref(), now_ms) {
        return ForkDecision::refuse(ForkRefusal::ShareExpired, "share has expired");
    }
    if !share.allows_fork {
        return ForkDecision::refuse(
            ForkRefusal::ForkNotPermitted,
            "the owner has not allowed forking this share",
        );
    }
    if !share.viewer_admitted {
        return ForkDecision::refuse(
            ForkRefusal::ViewerNotAuthorized,
            "viewer may not fork this share",
        );
    }
    if !share
        .session_ids
        .iter()
        .any(|id| id == &request.source_session_id)
    {
        return ForkDecision::refuse(
            ForkRefusal::SourceSessionMismatch,
            "the requested session is not one this share carries",
        );
    }
    ForkDecision::Allowed {
        boundary: request.at_seq.unwrap_or(0),
        ceiling: read_only_fork_ceiling(),
        request_key: request.request_key.clone(),
    }
}

/// One tool use a child is attempting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForkToolRequest {
    pub child_session_id: String,
    pub session_id: String,
    pub tool: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForkToolRefusal {
    CeilingUninstalled,
    ToolNotPermitted,
    ChildMismatch,
    PathOutsideWorkspace,
    PathsUnknown,
}

impl ForkToolRefusal {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CeilingUninstalled => "fork-ceiling-uninstalled",
            Self::ToolNotPermitted => "fork-tool-not-permitted",
            Self::ChildMismatch => "fork-child-mismatch",
            Self::PathOutsideWorkspace => "fork-path-outside-workspace",
            Self::PathsUnknown => "fork-paths-unknown",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForkToolDecision {
    Allowed,
    Refused {
        code: ForkToolRefusal,
        message: String,
    },
}

/// Decide one tool use by a forked child.
pub fn fork_tool_decision(
    ceiling: Option<&ForkCeiling>,
    request: &ForkToolRequest,
) -> ForkToolDecision {
    let Some(ceiling) = ceiling else {
        return ForkToolDecision::Refused {
            code: ForkToolRefusal::CeilingUninstalled,
            message: "read-only execution limits are not installed on this host".to_owned(),
        };
    };
    if request.session_id != request.child_session_id {
        return ForkToolDecision::Refused {
            code: ForkToolRefusal::ChildMismatch,
            message: "this session is not the fork this tool use came from".to_owned(),
        };
    }
    if !ceiling
        .allowed_tools
        .iter()
        .any(|tool| tool == &request.tool)
        || ceiling
            .denied_capabilities
            .iter()
            .any(|tool| tool == &request.tool)
    {
        return ForkToolDecision::Refused {
            code: ForkToolRefusal::ToolNotPermitted,
            message: format!("a fork may not use {}", request.tool),
        };
    }
    ForkToolDecision::Allowed
}

/// Trusted creator identity of one child session.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForkCreator {
    pub provider_id: String,
    pub tenant_id: String,
    pub subject_id: String,
}

/// One recorded child session and where it came from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForkRecord {
    pub child_session_id: String,
    pub share_id: String,
    pub source_session_id: String,
    pub boundary: u64,
    pub creator: ForkCreator,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForkPromptRefusal {
    UnknownChild,
    ViewerMismatch,
    SourceRevoked,
    CeilingUninstalled,
    PrepareFailed,
}

impl ForkPromptRefusal {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UnknownChild => "fork-unknown-child",
            Self::ViewerMismatch => "fork-viewer-mismatch",
            Self::SourceRevoked => "fork-source-revoked",
            Self::CeilingUninstalled => "fork-ceiling-uninstalled",
            Self::PrepareFailed => "fork-prepare-failed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForkPromptDecision {
    Allowed,
    Refused {
        code: ForkPromptRefusal,
        message: String,
    },
}

/// One logical fork request this host already served, so a retry resolves to its child.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForkOperation {
    pub key: String,
    /// Child this request produced; empty while the request is only reserved.
    pub child_session_id: String,
    pub boundary: u64,
    /// Whether the child was left ready to be driven.
    #[serde(default)]
    pub ready: bool,
    #[serde(default)]
    pub status: u16,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub body: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ForkRegistryFile {
    version: u8,
    forks: Vec<ForkRecord>,
    #[serde(default)]
    operations: Vec<ForkOperation>,
}

#[derive(Default)]
struct RegistryState {
    records: HashMap<String, ForkRecord>,
    operations: HashMap<String, ForkOperation>,
    enforced: HashMap<String, ForkCeiling>,
}

/// Child-session registry with owner-only persistence and a default-deny prompt gate.
///
/// Mutations are serialized by an in-process mutex, then committed through a sibling
/// cross-process writer lock and atomic rename. Readers deliberately treat a corrupt file
/// as empty at startup so unknown children are refused; the write path refuses to replace
/// content it cannot parse.
pub struct ForkRegistry {
    file: PathBuf,
    state: Arc<Mutex<RegistryState>>,
}

impl ForkRegistry {
    pub fn new(file: impl Into<PathBuf>) -> Self {
        let file = file.into();
        let state = match read_registry(&file) {
            Ok((forks, operations)) => RegistryState {
                records: forks
                    .into_iter()
                    .map(|record| (record.child_session_id.clone(), record))
                    .collect(),
                operations: operations
                    .into_iter()
                    .map(|operation| (operation.key.clone(), operation))
                    .collect(),
                enforced: HashMap::new(),
            },
            Err(_) => RegistryState::default(),
        };
        Self {
            file,
            state: Arc::new(Mutex::new(state)),
        }
    }

    pub fn operation_of(&self, key: &str) -> Option<ForkOperation> {
        self.state.lock().ok()?.operations.get(key).cloned()
    }

    /// Record one served fork under its logical identity.
    pub async fn record_operation(&self, operation: ForkOperation) -> io::Result<()> {
        let mut state = lock_state(&self.state)?;
        state.operations.insert(operation.key.clone(), operation);
        persist_locked(&self.file, &state)
    }

    /// Bind one logical request to its boundary before any child exists.
    pub async fn reserve_operation(&self, key: &str, boundary: u64) -> io::Result<()> {
        let mut state = lock_state(&self.state)?;
        if state.operations.contains_key(key) {
            return Ok(());
        }
        state.operations.insert(
            key.to_owned(),
            ForkOperation {
                key: key.to_owned(),
                child_session_id: String::new(),
                boundary,
                ready: false,
                status: 0,
                body: Value::Null,
            },
        );
        persist_locked(&self.file, &state)
    }

    /// Record that one child's own execution limit is installed.
    pub fn install_enforcement(&self, child_session_id: &str, ceiling: ForkCeiling) -> bool {
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        if !state.records.contains_key(child_session_id) {
            return false;
        }
        state.enforced.insert(child_session_id.to_owned(), ceiling);
        true
    }

    /// Record that one child's guard is gone, so its prompts are refused again.
    pub fn release_enforcement(&self, child_session_id: &str) {
        if let Ok(mut state) = self.state.lock() {
            state.enforced.remove(child_session_id);
        }
    }

    /// Whether one child's own execution limit is installed.
    pub fn enforcement_installed(&self, child_session_id: &str) -> bool {
        self.state.lock().is_ok_and(|state| {
            state
                .records
                .get(child_session_id)
                .is_some_and(|record| record.revoked_at.is_none())
                && state.enforced.contains_key(child_session_id)
        })
    }

    /// Record one child session, replacing an identical previous record.
    pub async fn record(&self, record: ForkRecord) -> io::Result<()> {
        let mut state = lock_state(&self.state)?;
        state
            .records
            .insert(record.child_session_id.clone(), record);
        persist_locked(&self.file, &state)
    }

    pub fn find(&self, child_session_id: &str) -> Option<ForkRecord> {
        self.state
            .lock()
            .ok()?
            .records
            .get(child_session_id)
            .cloned()
    }

    /// Children one viewer created, newest last in insertion-independent id order.
    pub fn list_for_creator(&self, creator: &ForkCreator) -> Vec<ForkRecord> {
        let mut records: Vec<ForkRecord> = self
            .state
            .lock()
            .map(|state| {
                state
                    .records
                    .values()
                    .filter(|record| &record.creator == creator)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        records.sort_by(|left, right| {
            left.created_at
                .cmp(&right.created_at)
                .then(left.child_session_id.cmp(&right.child_session_id))
        });
        records
    }

    /// Children one share produced, for the source owner's view.
    pub fn list_for_share(&self, share_id: &str) -> Vec<ForkRecord> {
        self.state
            .lock()
            .map(|state| {
                state
                    .records
                    .values()
                    .filter(|record| record.share_id == share_id)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Mark every child of one share revoked without deleting it.
    pub async fn revoke_share(&self, share_id: &str, now: &str) -> io::Result<()> {
        let mut state = lock_state(&self.state)?;
        for record in state.records.values_mut() {
            if record.share_id == share_id && record.revoked_at.is_none() {
                record.revoked_at = Some(now.to_owned());
            }
        }
        persist_locked(&self.file, &state)
    }

    /// Decide whether one child session may run a prompt.
    pub fn allows_prompt(
        &self,
        child_session_id: &str,
        viewer: &ForkCreator,
    ) -> ForkPromptDecision {
        let Ok(state) = self.state.lock() else {
            return ForkPromptDecision::Refused {
                code: ForkPromptRefusal::CeilingUninstalled,
                message: "read-only execution limits are not installed on this host".to_owned(),
            };
        };
        let Some(record) = state.records.get(child_session_id) else {
            return ForkPromptDecision::Refused {
                code: ForkPromptRefusal::UnknownChild,
                message: "this session is not a fork of a share".to_owned(),
            };
        };
        if &record.creator != viewer {
            return ForkPromptDecision::Refused {
                code: ForkPromptRefusal::ViewerMismatch,
                message: "this fork belongs to another viewer".to_owned(),
            };
        }
        if record.revoked_at.is_some() {
            return ForkPromptDecision::Refused {
                code: ForkPromptRefusal::SourceRevoked,
                message: "the share this fork came from is no longer active".to_owned(),
            };
        }
        if !state.enforced.contains_key(child_session_id) {
            return ForkPromptDecision::Refused {
                code: ForkPromptRefusal::CeilingUninstalled,
                message: "read-only execution limits are not installed on this host".to_owned(),
            };
        }
        ForkPromptDecision::Allowed
    }

    /// Ceiling installed for one child, or None while its prompts are refused.
    pub fn enforced_ceiling(&self, child_session_id: &str) -> Option<ForkCeiling> {
        if !self.enforcement_installed(child_session_id) {
            return None;
        }
        self.state
            .lock()
            .ok()?
            .enforced
            .get(child_session_id)
            .cloned()
    }
}

fn lock_state(
    state: &Arc<Mutex<RegistryState>>,
) -> io::Result<std::sync::MutexGuard<'_, RegistryState>> {
    state
        .lock()
        .map_err(|_| io::Error::other("liveshare fork registry mutex poisoned"))
}

fn read_registry(file: &Path) -> io::Result<(Vec<ForkRecord>, Vec<ForkOperation>)> {
    let raw = match fs::read_to_string(file) {
        Ok(raw) => raw,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok((Vec::new(), Vec::new()));
        }
        Err(error) => return Err(error),
    };
    let document: ForkRegistryFile = serde_json::from_str(&raw).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "liveshare: refusing to rewrite {}: not a version 1 fork registry document",
                file.display()
            ),
        )
    })?;
    if document.version != 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "liveshare: refusing to rewrite {}: not a version 1 fork registry document",
                file.display()
            ),
        ));
    }
    Ok((document.forks, document.operations))
}

fn persist_locked(file: &Path, state: &RegistryState) -> io::Result<()> {
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    let _guard = FileLock::acquire(file)?;
    let (mut forks, mut operations) = read_registry(file)?;
    merge_by_key(
        &mut forks,
        state.records.values().cloned().collect(),
        |record| record.child_session_id.clone(),
    );
    merge_by_key(
        &mut operations,
        state.operations.values().cloned().collect(),
        |operation| operation.key.clone(),
    );
    let document = ForkRegistryFile {
        version: 1,
        forks,
        operations,
    };
    write_file_atomic(file, &serde_json::to_string_pretty(&document)?)
}

fn merge_by_key<T>(base: &mut Vec<T>, changes: Vec<T>, key: impl Fn(&T) -> String) {
    let mut positions: HashMap<String, usize> = base
        .iter()
        .enumerate()
        .map(|(index, entry)| (key(entry), index))
        .collect();
    for change in changes {
        let change_key = key(&change);
        if let Some(index) = positions.get(&change_key).copied() {
            base[index] = change;
        } else {
            positions.insert(change_key, base.len());
            base.push(change);
        }
    }
}

struct FileLock {
    path: PathBuf,
}

impl FileLock {
    fn acquire(file: &Path) -> io::Result<Self> {
        let path = file.with_extension("lock");
        let start = Instant::now();
        loop {
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(_) => return Ok(Self { path }),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    if start.elapsed() > Duration::from_secs(10) {
                        return Err(io::Error::new(
                            io::ErrorKind::WouldBlock,
                            "liveshare registry writer lock timed out",
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => return Err(error),
            }
        }
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn write_file_atomic(file: &Path, content: &str) -> io::Result<()> {
    let temporary = file.with_extension(format!("tmp-{}", uuid::Uuid::new_v4()));
    fs::write(&temporary, content)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&temporary, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(&temporary, file)?;
    Ok(())
}

/// Current time in the ISO format every durable LiveShare record uses.
pub fn iso_now() -> String {
    Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn creator(id: &str) -> ForkCreator {
        ForkCreator {
            provider_id: "p".into(),
            tenant_id: "t".into(),
            subject_id: id.into(),
        }
    }

    #[test]
    fn fork_decision_refuses_in_security_order() {
        let mut share = ForkShareState {
            share_id: "s".into(),
            session_ids: vec!["source".into()],
            allows_fork: false,
            viewer_admitted: false,
            session_mode: Some(ViewerSessionMode::View),
            stopped: false,
            expires_at: None,
            viewer_plugins: None,
            viewer_plugin_access: None,
        };
        let request = ForkRequest {
            share_id: "s".into(),
            source_session_id: "source".into(),
            at_seq: None,
            request_key: "r".into(),
        };
        assert!(matches!(
            decide_fork(Some(&share), &request, 0),
            ForkDecision::Refused {
                code: ForkRefusal::ForkNotPermitted,
                ..
            }
        ));
        share.allows_fork = true;
        assert!(matches!(
            decide_fork(Some(&share), &request, 0),
            ForkDecision::Refused {
                code: ForkRefusal::ViewerNotAuthorized,
                ..
            }
        ));
        share.viewer_admitted = true;
        assert!(decide_fork(Some(&share), &request, 0).is_allowed());
    }

    #[tokio::test]
    async fn registry_persists_revocation_and_gates_prompts_per_child() {
        let unique = uuid::Uuid::new_v4().to_string();
        let file = std::env::temp_dir().join(format!("dsh-liveshare-forks-{unique}.json"));
        let registry = ForkRegistry::new(&file);
        let record = ForkRecord {
            child_session_id: "child".into(),
            share_id: "share".into(),
            source_session_id: "source".into(),
            boundary: 2,
            creator: creator("viewer"),
            created_at: iso_now(),
            revoked_at: None,
        };
        registry.record(record).await.unwrap();
        assert!(matches!(
            registry.allows_prompt("child", &creator("viewer")),
            ForkPromptDecision::Refused {
                code: ForkPromptRefusal::CeilingUninstalled,
                ..
            }
        ));
        registry.install_enforcement("child", read_only_fork_ceiling());
        assert_eq!(
            registry.allows_prompt("child", &creator("viewer")),
            ForkPromptDecision::Allowed
        );
        registry.revoke_share("share", &iso_now()).await.unwrap();
        let restored = ForkRegistry::new(&file);
        assert!(matches!(
            restored.allows_prompt("child", &creator("viewer")),
            ForkPromptDecision::Refused {
                code: ForkPromptRefusal::SourceRevoked,
                ..
            }
        ));
        let _ = fs::remove_file(file);
    }
}
