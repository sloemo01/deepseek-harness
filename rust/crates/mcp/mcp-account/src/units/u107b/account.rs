//! Server account projection and presentation logic.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use crate::units::u107b::types::LocalizedText;
use dsh_prelude::async_trait;
use dsh_prelude::serde::de;
use dsh_prelude::serde::ser::SerializeMap;
use dsh_prelude::serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::units::u107b::locales::{McpAccountKey, text};
use crate::units::u107b::types::McpAccountCopy;

/// The page's operations: authorize the server, sign out of it, and restart it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum McpAccountKind {
    Connect,
    SignOut,
    Retry,
}

impl McpAccountKind {
    /// The operation kind used by the page protocol.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Connect => "connect",
            Self::SignOut => "sign-out",
            Self::Retry => "retry",
        }
    }
}

/// Identifies one Host-owned account operation across browsers.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", transparent)]
pub struct ConnectorOperationId(pub String);

impl fmt::Display for ConnectorOperationId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Identity used to cancel only the selected OAuth authorization attempt.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", transparent)]
pub struct McpOAuthAttemptId(pub String);

/// Every OAuth authorization phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum McpOAuthPhase {
    Starting,
    WaitingBrowser,
    Exchanging,
    Committing,
    Authorized,
    Cancelled,
    Failed,
}

impl McpOAuthPhase {
    /// The running subset, or `None` once the attempt is final.
    pub const fn running(self) -> Option<RunningPhase> {
        match self {
            Self::Starting => Some(RunningPhase::Starting),
            Self::WaitingBrowser => Some(RunningPhase::WaitingBrowser),
            Self::Exchanging => Some(RunningPhase::Exchanging),
            Self::Committing => Some(RunningPhase::Committing),
            Self::Authorized | Self::Cancelled | Self::Failed => None,
        }
    }
}

/// The phases of an authorization that has not finished.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum RunningPhase {
    Starting,
    WaitingBrowser,
    Exchanging,
    Committing,
}

/// Whether the phase is still running.
pub fn is_running(phase: McpOAuthPhase) -> bool {
    phase.running().is_some()
}

/// The page follows an authorization by the manager's attempt identity.
pub fn operation_id(id: &str) -> ConnectorOperationId {
    ConnectorOperationId(id.to_owned())
}

/// Actionable reasons a passive OAuth connection awaits explicit authorization.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum McpAuthorizationReason {
    Missing,
    Expired,
    Binding,
    Rejected,
    Scope,
}

/// Transport closure and local cleanup are reported independently.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct McpCloseResult {
    pub close_confirmed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cleanup_error: Option<String>,
}

/// Supervisor reasons for terminal connection failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum McpConnectionFailureReason {
    GaveUp,
    ReconnectDisabled,
    UnclosedGeneration,
}

/// Status of one managed server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum McpManagedServerStatus {
    Closed {
        result: McpCloseResult,
    },
    WaitingCredentials {
        last_error: String,
    },
    WaitingAuthorization {
        reason: McpAuthorizationReason,
        last_error: String,
    },
    Connecting {
        attempt: u64,
    },
    Connected {
        tool_count: u64,
        connected_at: u64,
    },
    Reconnecting {
        attempt: u64,
        max_attempts: u64,
        next_retry_at_ms: u64,
        last_error: String,
    },
    FailedSupervisor {
        reason: McpConnectionFailureReason,
        last_error: Option<String>,
    },
    Disabled,
    FailedLoad {
        last_error: String,
    },
    FailedCleanup {
        result: McpCloseResult,
    },
}

impl McpManagedServerStatus {
    /// Whether restarting the server is the recovery offered by the account section.
    pub fn restart_recovers(&self) -> bool {
        match self {
            Self::Closed { .. } | Self::FailedLoad { .. } => true,
            Self::FailedSupervisor { reason, .. } => {
                matches!(
                    reason,
                    McpConnectionFailureReason::GaveUp
                        | McpConnectionFailureReason::ReconnectDisabled
                )
            }
            _ => false,
        }
    }
}

impl Serialize for McpManagedServerStatus {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut map = serializer.serialize_map(None)?;
        match self {
            Self::Closed { result } => {
                map.serialize_entry("state", "closed")?;
                map.serialize_entry("result", result)?;
            }
            Self::WaitingCredentials { last_error } => {
                map.serialize_entry("state", "waiting-credentials")?;
                map.serialize_entry("lastError", last_error)?;
            }
            Self::WaitingAuthorization { reason, last_error } => {
                map.serialize_entry("state", "waiting-authorization")?;
                map.serialize_entry("reason", reason)?;
                map.serialize_entry("lastError", last_error)?;
            }
            Self::Connecting { attempt } => {
                map.serialize_entry("state", "connecting")?;
                map.serialize_entry("attempt", attempt)?;
            }
            Self::Connected {
                tool_count,
                connected_at,
            } => {
                map.serialize_entry("state", "connected")?;
                map.serialize_entry("toolCount", tool_count)?;
                map.serialize_entry("connectedAt", connected_at)?;
            }
            Self::Reconnecting {
                attempt,
                max_attempts,
                next_retry_at_ms,
                last_error,
            } => {
                map.serialize_entry("state", "reconnecting")?;
                map.serialize_entry("attempt", attempt)?;
                map.serialize_entry("maxAttempts", max_attempts)?;
                map.serialize_entry("nextRetryAtMs", next_retry_at_ms)?;
                map.serialize_entry("lastError", last_error)?;
            }
            Self::FailedSupervisor { reason, last_error } => {
                map.serialize_entry("state", "failed")?;
                map.serialize_entry("reason", reason)?;
                if let Some(last_error) = last_error {
                    map.serialize_entry("lastError", last_error)?;
                }
            }
            Self::Disabled => {
                map.serialize_entry("state", "disabled")?;
            }
            Self::FailedLoad { last_error } => {
                map.serialize_entry("state", "failed")?;
                map.serialize_entry("reason", "load")?;
                map.serialize_entry("lastError", last_error)?;
            }
            Self::FailedCleanup { result } => {
                map.serialize_entry("state", "failed")?;
                map.serialize_entry("reason", "cleanup")?;
                map.serialize_entry("result", result)?;
            }
        }
        map.end()
    }
}

#[derive(Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
struct StatusRepresentation {
    state: String,
    reason: Option<String>,
    result: Option<McpCloseResult>,
    last_error: Option<String>,
    attempt: Option<u64>,
    tool_count: Option<u64>,
    connected_at: Option<u64>,
    max_attempts: Option<u64>,
    next_retry_at_ms: Option<u64>,
}

fn required<T, E>(value: Option<T>, field: &'static str) -> Result<T, E>
where
    E: de::Error,
{
    value.ok_or_else(|| E::missing_field(field))
}

fn authorization_reason<E>(value: &str) -> Result<McpAuthorizationReason, E>
where
    E: de::Error,
{
    match value {
        "missing" => Ok(McpAuthorizationReason::Missing),
        "expired" => Ok(McpAuthorizationReason::Expired),
        "binding" => Ok(McpAuthorizationReason::Binding),
        "rejected" => Ok(McpAuthorizationReason::Rejected),
        "scope" => Ok(McpAuthorizationReason::Scope),
        _ => Err(E::custom(format!("unknown authorization reason {value}"))),
    }
}

fn connection_failure_reason<E>(value: &str) -> Result<McpConnectionFailureReason, E>
where
    E: de::Error,
{
    match value {
        "gave-up" => Ok(McpConnectionFailureReason::GaveUp),
        "reconnect-disabled" => Ok(McpConnectionFailureReason::ReconnectDisabled),
        "unclosed-generation" => Ok(McpConnectionFailureReason::UnclosedGeneration),
        _ => Err(E::custom(format!(
            "unknown connection failure reason {value}"
        ))),
    }
}

impl<'de> Deserialize<'de> for McpManagedServerStatus {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = StatusRepresentation::deserialize(deserializer)?;
        match raw.state.as_str() {
            "closed" => Ok(Self::Closed {
                result: required(raw.result, "result")?,
            }),
            "waiting-credentials" => Ok(Self::WaitingCredentials {
                last_error: required(raw.last_error, "lastError")?,
            }),
            "waiting-authorization" => Ok(Self::WaitingAuthorization {
                reason: authorization_reason(&required(raw.reason, "reason")?)?,
                last_error: required(raw.last_error, "lastError")?,
            }),
            "connecting" => Ok(Self::Connecting {
                attempt: required(raw.attempt, "attempt")?,
            }),
            "connected" => Ok(Self::Connected {
                tool_count: required(raw.tool_count, "toolCount")?,
                connected_at: required(raw.connected_at, "connectedAt")?,
            }),
            "reconnecting" => Ok(Self::Reconnecting {
                attempt: required(raw.attempt, "attempt")?,
                max_attempts: required(raw.max_attempts, "maxAttempts")?,
                next_retry_at_ms: required(raw.next_retry_at_ms, "nextRetryAtMs")?,
                last_error: required(raw.last_error, "lastError")?,
            }),
            "disabled" => Ok(Self::Disabled),
            "failed" => match required(raw.reason, "reason")?.as_str() {
                "load" => Ok(Self::FailedLoad {
                    last_error: required(raw.last_error, "lastError")?,
                }),
                "cleanup" => Ok(Self::FailedCleanup {
                    result: required(raw.result, "result")?,
                }),
                reason => Ok(Self::FailedSupervisor {
                    reason: connection_failure_reason(reason)?,
                    last_error: raw.last_error,
                }),
            },
            state => Err(de::Error::custom(format!(
                "unknown managed server state {state}"
            ))),
        }
    }
}

/// Observable authorization state without secrets.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct McpOAuthAttemptView {
    pub id: McpOAuthAttemptId,
    pub phase: McpOAuthPhase,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authorization_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

/// One managed server as a management surface lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct McpManagedServerView {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authorization: Option<McpOAuthAttemptView>,
    pub name: String,
    pub configured: bool,
    pub status: McpManagedServerStatus,
}

/// The account operation in progress.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ConnectorOperation {
    pub id: ConnectorOperationId,
    pub kind: McpAccountKind,
    pub phase: RunningPhase,
    pub cancellable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authorization_url: Option<String>,
}

/// The operation outcome reported to the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum ConnectorOperationOutcome {
    Succeeded,
    Cancelled,
    Failed,
}

/// The most recent finished operation, kept until another one starts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ConnectorOperationResult {
    pub id: ConnectorOperationId,
    pub kind: McpAccountKind,
    pub outcome: ConnectorOperationOutcome,
}

/// The complete account view; observers reread it after each change.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct McpAccountView {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<McpManagedServerView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation: Option<ConnectorOperation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<ConnectorOperationResult>,
}

/// What the Plugins page shows about an account.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum ConnectorAccountPhase {
    Checking,
    Connecting,
    Connected,
    Disconnected,
    Unavailable,
}

/// What a section button does.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "kind", rename_all = "lowercase")]
pub enum ConnectorAccountCommand {
    Start { operation: String },
    Cancel,
    Open,
}

impl ConnectorAccountCommand {
    fn start(operation: McpAccountKind) -> Self {
        Self::Start {
            operation: operation.as_str().to_owned(),
        }
    }
}

/// The question a button asks before it runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ConnectorAccountConfirmation {
    pub title: LocalizedText,
    pub body: LocalizedText,
    pub label: LocalizedText,
}

/// Button emphasis; absence means the registry's outline default.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum ConnectorAccountButtonVariant {
    Primary,
    Ghost,
}

/// One button in the section.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ConnectorAccountButton {
    pub label: LocalizedText,
    pub command: ConnectorAccountCommand,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant: Option<ConnectorAccountButtonVariant>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirm: Option<ConnectorAccountConfirmation>,
}

/// One extra row under the status line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ConnectorAccountNote {
    pub text: LocalizedText,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub button: Option<ConnectorAccountButton>,
}

/// A failed operation as the section reports it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ConnectorAccountFailure {
    pub text: LocalizedText,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Vec<String>>,
}

/// What the section shows for the current view.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ConnectorAccountDisplay {
    pub phase: ConnectorAccountPhase,
    pub status: LocalizedText,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub badge: Option<LocalizedText>,
    pub buttons: Vec<ConnectorAccountButton>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connect: Option<ConnectorAccountCommand>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<LocalizedText>,
    pub notes: Vec<ConnectorAccountNote>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<ConnectorAccountFailure>,
}

/// The section's fixed text that names the service or uses its wording.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ConnectorAccountCopy {
    pub title: LocalizedText,
    pub hint: LocalizedText,
    pub activation: ConnectorAccountActivationCopy,
}

/// Activation copy after the section copy has added the connect label.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ConnectorAccountActivationCopy {
    pub title: LocalizedText,
    pub body: LocalizedText,
    pub connect: LocalizedText,
}

/// One operation a page button may start, with its success notice.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ConnectorAccountOperation {
    pub kind: McpAccountKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice: Option<LocalizedText>,
}

/// Error returned by the manager boundary or the connector account registry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountError {
    pub code: &'static str,
    pub message: String,
}

impl AccountError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for AccountError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for AccountError {}

/// A manager status listener; the string is the server whose status changed.
pub type StatusListener = Arc<dyn Fn(&str) + Send + Sync + 'static>;
/// Removes one manager status subscription.
pub type StatusUnsubscribe = Box<dyn FnOnce() + Send + 'static>;

/// The MCP manager surface used by the account source.
#[async_trait]
pub trait McpManager: Send + Sync {
    /// The current managed server list.
    fn list(&self) -> Vec<McpManagedServerView>;
    /// Subscribe to status changes. The returned closure removes the subscription.
    fn observe_status(&self, listener: StatusListener) -> StatusUnsubscribe;
    async fn start_authorization(&self, server: &str) -> Result<McpOAuthAttemptView, AccountError>;
    async fn cancel_authorization(
        &self,
        server: &str,
        attempt: &McpOAuthAttemptId,
    ) -> Result<(), AccountError>;
    async fn sign_out(&self, server: &str) -> Result<(), AccountError>;
    async fn restart(&self, server: &str) -> Result<(), AccountError>;
}

type SharedListener = Arc<dyn Fn() + Send + Sync + 'static>;

#[derive(Default)]
struct ListenerRegistry {
    next: u64,
    listeners: BTreeMap<u64, SharedListener>,
}

/// Reads one server's account from the MCP manager and runs page operations through it.
pub struct ServerAccount {
    manager: Arc<dyn McpManager>,
    server: String,
    finished: Mutex<Option<ConnectorOperationResult>>,
    listeners: Mutex<ListenerRegistry>,
}

impl ServerAccount {
    pub fn new(manager: Arc<dyn McpManager>, server: impl Into<String>) -> Self {
        Self {
            manager,
            server: server.into(),
            finished: Mutex::new(None),
            listeners: Mutex::new(ListenerRegistry::default()),
        }
    }

    /// The server name with the manager.
    pub fn server(&self) -> &str {
        &self.server
    }

    /// The server's view, with a running authorization as the operation and the latest finished operation.
    pub fn snapshot(&self) -> McpAccountView {
        let account = self
            .manager
            .list()
            .into_iter()
            .find(|view| view.name == self.server);
        let finished = self.finished.lock().expect("MCP account state").clone();
        let Some(attempt) = account
            .as_ref()
            .and_then(|account| account.authorization.as_ref())
            .cloned()
        else {
            return McpAccountView {
                account,
                operation: None,
                result: finished,
            };
        };
        let id = operation_id(&attempt.id.0);
        if let Some(phase) = attempt.phase.running() {
            return McpAccountView {
                account,
                operation: Some(ConnectorOperation {
                    id,
                    kind: McpAccountKind::Connect,
                    phase,
                    cancellable: true,
                    authorization_url: attempt.authorization_url.clone(),
                }),
                result: None,
            };
        }
        let outcome = match attempt.phase {
            McpOAuthPhase::Authorized => ConnectorOperationOutcome::Succeeded,
            McpOAuthPhase::Cancelled => ConnectorOperationOutcome::Cancelled,
            McpOAuthPhase::Failed => ConnectorOperationOutcome::Failed,
            _ => unreachable!("running authorization phase was handled"),
        };
        McpAccountView {
            account,
            operation: None,
            result: Some(finished.unwrap_or(ConnectorOperationResult {
                id,
                kind: McpAccountKind::Connect,
                outcome,
            })),
        }
    }

    /// Observe this server's status changes and local finished operations until the guard drops.
    pub fn observe(
        self: &Arc<Self>,
        listener: impl Fn() + Send + Sync + 'static,
    ) -> AccountObservation {
        let listener: SharedListener = Arc::new(listener);
        let id = {
            let mut listeners = self.listeners.lock().expect("MCP account listeners");
            listeners.next += 1;
            let id = listeners.next;
            listeners.listeners.insert(id, listener.clone());
            id
        };
        let server = self.server.clone();
        let unsubscribe = self.manager.observe_status(Arc::new(move |name| {
            if name == server {
                listener();
            }
        }));
        AccountObservation {
            account: Arc::clone(self),
            id,
            unsubscribe: Some(unsubscribe),
        }
    }

    /// The manager publishes every change of the server, so there is nothing to check.
    pub fn refresh(&self) {}

    /// Start one page operation through the manager.
    pub async fn start(&self, kind: McpAccountKind) -> Result<ConnectorOperationId, AccountError> {
        match kind {
            McpAccountKind::Connect => {
                self.finished.lock().expect("MCP account state").take();
                let attempt = self.manager.start_authorization(&self.server).await?;
                Ok(operation_id(&attempt.id.0))
            }
            McpAccountKind::SignOut => {
                self.manager.sign_out(&self.server).await?;
                Ok(self.finish(kind))
            }
            McpAccountKind::Retry => {
                self.manager.restart(&self.server).await?;
                Ok(self.finish(kind))
            }
        }
    }

    /// Cancel an authorization attempt; the manager ignores any other identity.
    pub async fn cancel(&self, id: &ConnectorOperationId) -> Result<(), AccountError> {
        self.manager
            .cancel_authorization(&self.server, &McpOAuthAttemptId(id.0.clone()))
            .await
    }

    fn finish(&self, kind: McpAccountKind) -> ConnectorOperationId {
        let id = operation_id(&uuid::Uuid::new_v4().to_string());
        {
            *self.finished.lock().expect("MCP account state") = Some(ConnectorOperationResult {
                id: id.clone(),
                kind,
                outcome: ConnectorOperationOutcome::Succeeded,
            });
        }
        let listeners: Vec<_> = self
            .listeners
            .lock()
            .expect("MCP account listeners")
            .listeners
            .values()
            .cloned()
            .collect();
        for listener in listeners {
            listener();
        }
        id
    }
}

/// Removes one account observation when dropped.
pub struct AccountObservation {
    account: Arc<ServerAccount>,
    id: u64,
    unsubscribe: Option<StatusUnsubscribe>,
}

impl Drop for AccountObservation {
    fn drop(&mut self) {
        self.account
            .listeners
            .lock()
            .expect("MCP account listeners")
            .listeners
            .remove(&self.id);
        if let Some(unsubscribe) = self.unsubscribe.take() {
            unsubscribe();
        }
    }
}

fn cancel_button() -> ConnectorAccountButton {
    ConnectorAccountButton {
        label: text(McpAccountKey::ActionCancel),
        command: ConnectorAccountCommand::Cancel,
        variant: Some(ConnectorAccountButtonVariant::Ghost),
        confirm: None,
    }
}

fn connecting(
    status: McpAccountKey,
    detail: LocalizedText,
    buttons: Vec<ConnectorAccountButton>,
) -> ConnectorAccountDisplay {
    ConnectorAccountDisplay {
        phase: ConnectorAccountPhase::Connecting,
        status: text(status),
        badge: Some(text(McpAccountKey::BadgeConnecting)),
        buttons,
        connect: None,
        detail: Some(detail),
        notes: Vec::new(),
        failure: None,
    }
}

fn unavailable(
    retryable: bool,
    failure: Option<ConnectorAccountFailure>,
) -> ConnectorAccountDisplay {
    let buttons = if retryable {
        vec![ConnectorAccountButton {
            label: text(McpAccountKey::ActionRetry),
            command: ConnectorAccountCommand::start(McpAccountKind::Retry),
            variant: None,
            confirm: None,
        }]
    } else {
        Vec::new()
    };
    ConnectorAccountDisplay {
        phase: ConnectorAccountPhase::Unavailable,
        status: text(McpAccountKey::StatusUnavailable),
        badge: Some(text(McpAccountKey::BadgeUnavailable)),
        buttons,
        connect: None,
        detail: Some(text(McpAccountKey::DetailUnavailable)),
        notes: Vec::new(),
        failure,
    }
}

fn reconnect_detail(reason: McpAuthorizationReason, copy: &McpAccountCopy) -> LocalizedText {
    match reason {
        McpAuthorizationReason::Rejected => copy.detail.rejected.clone(),
        McpAuthorizationReason::Scope => copy.detail.scope.clone(),
        McpAuthorizationReason::Expired => text(McpAccountKey::DetailReconnectExpired),
        McpAuthorizationReason::Binding => text(McpAccountKey::DetailReconnectBinding),
        McpAuthorizationReason::Missing => {
            unreachable!("missing authorization is disconnected copy")
        }
    }
}

/// What the section shows for one server.
pub fn present(view: &McpAccountView, copy: &McpAccountCopy) -> ConnectorAccountDisplay {
    let Some(server) = &view.account else {
        return ConnectorAccountDisplay {
            phase: ConnectorAccountPhase::Checking,
            status: text(McpAccountKey::StatusChecking),
            badge: None,
            buttons: Vec::new(),
            connect: None,
            detail: None,
            notes: Vec::new(),
            failure: None,
        };
    };
    let attempt = server.authorization.as_ref();
    match attempt.map(|attempt| attempt.phase) {
        Some(McpOAuthPhase::WaitingBrowser) => {
            return connecting(
                McpAccountKey::StatusWaitingBrowser,
                copy.detail.waiting_browser.clone(),
                vec![
                    ConnectorAccountButton {
                        label: text(McpAccountKey::ActionOpen),
                        command: ConnectorAccountCommand::Open,
                        variant: Some(ConnectorAccountButtonVariant::Primary),
                        confirm: None,
                    },
                    cancel_button(),
                ],
            );
        }
        Some(McpOAuthPhase::Starting | McpOAuthPhase::Exchanging | McpOAuthPhase::Committing) => {
            return connecting(
                McpAccountKey::StatusAuthorizing,
                copy.detail.authorizing.clone(),
                vec![cancel_button()],
            );
        }
        _ => {}
    }
    let failure = if attempt.is_some_and(|attempt| attempt.phase == McpOAuthPhase::Failed) {
        Some(ConnectorAccountFailure {
            text: text(McpAccountKey::Failed),
            details: None,
        })
    } else {
        None
    };
    match &server.status {
        McpManagedServerStatus::Connected { .. } => {
            let sign_out = text(McpAccountKey::ActionSignOut);
            ConnectorAccountDisplay {
                phase: ConnectorAccountPhase::Connected,
                status: text(McpAccountKey::StatusConnected),
                badge: Some(text(McpAccountKey::BadgeConnected)),
                buttons: vec![
                    ConnectorAccountButton {
                        label: text(McpAccountKey::ActionReauthorize),
                        command: ConnectorAccountCommand::start(McpAccountKind::Connect),
                        variant: None,
                        confirm: None,
                    },
                    ConnectorAccountButton {
                        label: sign_out.clone(),
                        command: ConnectorAccountCommand::start(McpAccountKind::SignOut),
                        variant: None,
                        confirm: Some(ConnectorAccountConfirmation {
                            title: copy.sign_out.title.clone(),
                            body: copy.sign_out.body.clone(),
                            label: sign_out,
                        }),
                    },
                ],
                connect: None,
                detail: Some(copy.detail.connected.clone()),
                notes: Vec::new(),
                failure: None,
            }
        }
        McpManagedServerStatus::Connecting { .. } | McpManagedServerStatus::Reconnecting { .. } => {
            connecting(
                McpAccountKey::StatusConnecting,
                copy.detail.connecting.clone(),
                Vec::new(),
            )
        }
        McpManagedServerStatus::WaitingAuthorization { reason, .. } => {
            let connect = ConnectorAccountCommand::start(McpAccountKind::Connect);
            if *reason == McpAuthorizationReason::Missing {
                ConnectorAccountDisplay {
                    phase: ConnectorAccountPhase::Disconnected,
                    status: text(McpAccountKey::StatusDisconnected),
                    badge: Some(text(McpAccountKey::BadgeDisconnected)),
                    buttons: vec![ConnectorAccountButton {
                        label: copy.connect.clone(),
                        command: connect.clone(),
                        variant: Some(ConnectorAccountButtonVariant::Primary),
                        confirm: None,
                    }],
                    connect: Some(connect),
                    detail: Some(copy.detail.disconnected.clone()),
                    notes: Vec::new(),
                    failure,
                }
            } else {
                ConnectorAccountDisplay {
                    phase: ConnectorAccountPhase::Disconnected,
                    status: text(McpAccountKey::StatusReconnect),
                    badge: Some(text(McpAccountKey::BadgeReconnect)),
                    buttons: vec![ConnectorAccountButton {
                        label: text(McpAccountKey::ActionReconnect),
                        command: connect.clone(),
                        variant: Some(ConnectorAccountButtonVariant::Primary),
                        confirm: None,
                    }],
                    connect: Some(connect),
                    detail: Some(reconnect_detail(*reason, copy)),
                    notes: Vec::new(),
                    failure,
                }
            }
        }
        McpManagedServerStatus::Closed { .. } => unavailable(true, failure),
        McpManagedServerStatus::WaitingCredentials { .. } | McpManagedServerStatus::Disabled => {
            unavailable(false, failure)
        }
        McpManagedServerStatus::FailedSupervisor { reason, .. } => unavailable(
            matches!(
                reason,
                McpConnectionFailureReason::GaveUp | McpConnectionFailureReason::ReconnectDisabled
            ),
            failure,
        ),
        McpManagedServerStatus::FailedLoad { .. } => unavailable(true, failure),
        McpManagedServerStatus::FailedCleanup { .. } => unavailable(false, failure),
    }
}

/// The section's fixed text: connector title and activation prompt plus the shared browser hint.
pub fn section_copy(copy: &McpAccountCopy) -> ConnectorAccountCopy {
    ConnectorAccountCopy {
        title: copy.title.clone(),
        hint: text(McpAccountKey::HostBrowser),
        activation: ConnectorAccountActivationCopy {
            title: copy.activation.title.clone(),
            body: copy.activation.body.clone(),
            connect: copy.connect.clone(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u107b::types::{
        McpAccountActivationCopy, McpAccountDetailCopy, McpAccountNoticeCopy, McpAccountSignOutCopy,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn plain(value: &str) -> LocalizedText {
        LocalizedText::Plain(value.to_owned())
    }

    pub(crate) fn copy() -> McpAccountCopy {
        McpAccountCopy {
            title: plain("Acme account"),
            connect: plain("Connect Acme"),
            activation: McpAccountActivationCopy {
                title: plain("Connect Acme?"),
                body: plain("The connector is on."),
            },
            detail: McpAccountDetailCopy {
                disconnected: plain("Connect to use Acme."),
                waiting_browser: plain("Confirm in the Acme page."),
                authorizing: plain("Saving the Acme grant."),
                connecting: plain("Connecting to Acme."),
                connected: plain("Ask the agent to use Acme."),
                rejected: plain("Acme rejected the grant."),
                scope: plain("Acme needs a permission."),
            },
            sign_out: McpAccountSignOutCopy {
                title: plain("Sign out of Acme?"),
                body: plain("The saved grant is removed."),
            },
            notice: McpAccountNoticeCopy {
                connected: plain("Acme connected"),
                signed_out: plain("Signed out of Acme"),
            },
        }
    }

    pub(crate) fn missing() -> McpManagedServerStatus {
        McpManagedServerStatus::WaitingAuthorization {
            reason: McpAuthorizationReason::Missing,
            last_error: "none".into(),
        }
    }

    pub(crate) fn server(
        status: McpManagedServerStatus,
        authorization: Option<McpOAuthAttemptView>,
    ) -> McpManagedServerView {
        McpManagedServerView {
            name: "acme".into(),
            configured: true,
            status,
            authorization,
        }
    }

    pub(crate) fn attempt(phase: McpOAuthPhase) -> McpOAuthAttemptView {
        McpOAuthAttemptView {
            id: McpOAuthAttemptId("attempt-1".into()),
            phase,
            authorization_url: None,
            last_error: None,
        }
    }

    pub(crate) fn language<'a>(text: &'a LocalizedText, language: &str) -> Option<&'a str> {
        match text {
            LocalizedText::Plain(value) => (language == "en").then_some(value.as_str()),
            LocalizedText::Localized(values) => values.get(language).map(String::as_str),
        }
    }

    struct FakeManager {
        servers: Mutex<Vec<McpManagedServerView>>,
        listeners: Arc<Mutex<BTreeMap<u64, StatusListener>>>,
        next_listener: AtomicUsize,
        starts: AtomicUsize,
        cancels: AtomicUsize,
        sign_outs: AtomicUsize,
        restarts: AtomicUsize,
        fail_restart: Mutex<Option<AccountError>>,
    }

    impl FakeManager {
        fn new(servers: Vec<McpManagedServerView>) -> Self {
            Self {
                servers: Mutex::new(servers),
                listeners: Arc::new(Mutex::new(BTreeMap::new())),
                next_listener: AtomicUsize::new(0),
                starts: AtomicUsize::new(0),
                cancels: AtomicUsize::new(0),
                sign_outs: AtomicUsize::new(0),
                restarts: AtomicUsize::new(0),
                fail_restart: Mutex::new(None),
            }
        }

        fn emit(&self, server: &str) {
            let listeners: Vec<_> = self
                .listeners
                .lock()
                .expect("manager listeners")
                .values()
                .cloned()
                .collect();
            for listener in listeners {
                listener(server);
            }
        }
    }

    #[async_trait]
    impl McpManager for FakeManager {
        fn list(&self) -> Vec<McpManagedServerView> {
            self.servers.lock().expect("manager servers").clone()
        }

        fn observe_status(&self, listener: StatusListener) -> StatusUnsubscribe {
            let id = self.next_listener.fetch_add(1, Ordering::SeqCst) as u64 + 1;
            self.listeners
                .lock()
                .expect("manager listeners")
                .insert(id, listener);
            let listeners = self.listeners.clone();
            Box::new(move || {
                listeners.lock().expect("manager listeners").remove(&id);
            })
        }

        async fn start_authorization(
            &self,
            server: &str,
        ) -> Result<McpOAuthAttemptView, AccountError> {
            assert_eq!(server, "acme");
            self.starts.fetch_add(1, Ordering::SeqCst);
            Ok(attempt(McpOAuthPhase::Starting))
        }

        async fn cancel_authorization(
            &self,
            server: &str,
            attempt_id: &McpOAuthAttemptId,
        ) -> Result<(), AccountError> {
            assert_eq!(server, "acme");
            assert_eq!(attempt_id.0, "attempt-1");
            self.cancels.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        async fn sign_out(&self, server: &str) -> Result<(), AccountError> {
            assert_eq!(server, "acme");
            self.sign_outs.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        async fn restart(&self, server: &str) -> Result<(), AccountError> {
            assert_eq!(server, "acme");
            self.restarts.fetch_add(1, Ordering::SeqCst);
            if let Some(error) = self.fail_restart.lock().expect("manager failure").take() {
                return Err(error);
            }
            Ok(())
        }
    }

    #[test]
    fn shows_each_status_with_shared_copy_and_connector_text() {
        let copy = copy();
        let checking = present(&McpAccountView::default(), &copy);
        assert_eq!(checking.phase, ConnectorAccountPhase::Checking);
        assert!(checking.badge.is_none());
        assert!(checking.buttons.is_empty());

        let view = McpAccountView {
            account: Some(server(
                McpManagedServerStatus::Connected {
                    tool_count: 1,
                    connected_at: 0,
                },
                None,
            )),
            ..McpAccountView::default()
        };
        let connected = present(&view, &copy);
        assert_eq!(connected.phase, ConnectorAccountPhase::Connected);
        assert_eq!(
            language(connected.badge.as_ref().unwrap(), "zh"),
            Some("已连接")
        );
        assert_eq!(connected.detail, Some(plain("Ask the agent to use Acme.")));
        assert_eq!(connected.buttons.len(), 2);
        assert_eq!(
            language(&connected.buttons[0].label, "en"),
            Some("Authorize again")
        );
        assert_eq!(
            connected.buttons[0].command,
            ConnectorAccountCommand::start(McpAccountKind::Connect)
        );
        assert_eq!(
            connected.buttons[1].confirm.as_ref().unwrap().title,
            plain("Sign out of Acme?")
        );

        let connected_with_failed_attempt = present(
            &McpAccountView {
                account: Some(server(
                    McpManagedServerStatus::Connected {
                        tool_count: 1,
                        connected_at: 0,
                    },
                    Some(attempt(McpOAuthPhase::Failed)),
                )),
                ..McpAccountView::default()
            },
            &copy,
        );
        assert!(connected_with_failed_attempt.failure.is_none());
    }

    #[test]
    fn presents_connect_reconnect_and_running_authorization_exactly() {
        let copy = copy();
        let missing_view = McpAccountView {
            account: Some(server(missing(), None)),
            ..McpAccountView::default()
        };
        let disconnected = present(&missing_view, &copy);
        assert_eq!(disconnected.phase, ConnectorAccountPhase::Disconnected);
        assert_eq!(disconnected.detail, Some(plain("Connect to use Acme.")));
        assert_eq!(
            disconnected.connect,
            Some(ConnectorAccountCommand::start(McpAccountKind::Connect))
        );
        assert_eq!(disconnected.buttons[0].label, plain("Connect Acme"));
        assert_eq!(
            disconnected.buttons[0].variant,
            Some(ConnectorAccountButtonVariant::Primary)
        );

        for (reason, expected) in [
            (
                McpAuthorizationReason::Rejected,
                plain("Acme rejected the grant."),
            ),
            (
                McpAuthorizationReason::Scope,
                plain("Acme needs a permission."),
            ),
        ] {
            let view = McpAccountView {
                account: Some(server(
                    McpManagedServerStatus::WaitingAuthorization {
                        reason,
                        last_error: "x".into(),
                    },
                    None,
                )),
                ..McpAccountView::default()
            };
            assert_eq!(present(&view, &copy).detail, Some(expected));
        }
        let expired = McpAccountView {
            account: Some(server(
                McpManagedServerStatus::WaitingAuthorization {
                    reason: McpAuthorizationReason::Expired,
                    last_error: "x".into(),
                },
                None,
            )),
            ..McpAccountView::default()
        };
        let expired = present(&expired, &copy);
        assert_eq!(
            language(expired.detail.as_ref().unwrap(), "zh"),
            Some("授权已过期，请重新连接。")
        );
        assert_eq!(
            language(&expired.buttons[0].label, "en"),
            Some("Connect again")
        );

        let mut waiting_attempt = attempt(McpOAuthPhase::WaitingBrowser);
        waiting_attempt.authorization_url = Some("https://acme.example/authorize".into());
        let waiting = present(
            &McpAccountView {
                account: Some(server(missing(), Some(waiting_attempt))),
                ..McpAccountView::default()
            },
            &copy,
        );
        assert_eq!(waiting.phase, ConnectorAccountPhase::Connecting);
        assert_eq!(
            language(&waiting.status, "zh"),
            Some("等待你在浏览器中确认")
        );
        assert_eq!(waiting.detail, Some(plain("Confirm in the Acme page.")));
        assert_eq!(
            waiting
                .buttons
                .iter()
                .map(|button| button.command.clone())
                .collect::<Vec<_>>(),
            vec![
                ConnectorAccountCommand::Open,
                ConnectorAccountCommand::Cancel
            ]
        );

        for phase in [
            McpOAuthPhase::Starting,
            McpOAuthPhase::Exchanging,
            McpOAuthPhase::Committing,
        ] {
            let display = present(
                &McpAccountView {
                    account: Some(server(missing(), Some(attempt(phase)))),
                    ..McpAccountView::default()
                },
                &copy,
            );
            assert_eq!(display.detail, Some(plain("Saving the Acme grant.")));
            assert_eq!(display.buttons.len(), 1);
            assert_eq!(display.buttons[0].command, ConnectorAccountCommand::Cancel);
        }

        let failed = present(
            &McpAccountView {
                account: Some(server(missing(), Some(attempt(McpOAuthPhase::Failed)))),
                ..McpAccountView::default()
            },
            &copy,
        );
        assert_eq!(
            language(&failed.failure.as_ref().unwrap().text, "zh"),
            Some("授权未完成，请重试")
        );
        let cancelled = present(
            &McpAccountView {
                account: Some(server(missing(), Some(attempt(McpOAuthPhase::Cancelled)))),
                ..McpAccountView::default()
            },
            &copy,
        );
        assert!(cancelled.failure.is_none());
    }

    #[test]
    fn offers_retry_only_where_restart_recovers_the_server() {
        let copy = copy();
        let retry_command = ConnectorAccountCommand::start(McpAccountKind::Retry);
        for status in [
            McpManagedServerStatus::Closed {
                result: McpCloseResult {
                    close_confirmed: true,
                    cleanup_error: None,
                },
            },
            McpManagedServerStatus::FailedSupervisor {
                reason: McpConnectionFailureReason::GaveUp,
                last_error: None,
            },
            McpManagedServerStatus::FailedLoad {
                last_error: "x".into(),
            },
        ] {
            let display = present(
                &McpAccountView {
                    account: Some(server(status, None)),
                    ..McpAccountView::default()
                },
                &copy,
            );
            assert_eq!(display.phase, ConnectorAccountPhase::Unavailable);
            assert_eq!(display.buttons.len(), 1);
            assert_eq!(display.buttons[0].command, retry_command);
        }
        for status in [
            McpManagedServerStatus::WaitingCredentials {
                last_error: "x".into(),
            },
            McpManagedServerStatus::Disabled,
            McpManagedServerStatus::FailedSupervisor {
                reason: McpConnectionFailureReason::UnclosedGeneration,
                last_error: None,
            },
            McpManagedServerStatus::FailedCleanup {
                result: McpCloseResult {
                    close_confirmed: false,
                    cleanup_error: None,
                },
            },
        ] {
            let display = present(
                &McpAccountView {
                    account: Some(server(status, None)),
                    ..McpAccountView::default()
                },
                &copy,
            );
            assert_eq!(display.phase, ConnectorAccountPhase::Unavailable);
            assert!(display.buttons.is_empty());
        }
    }

    #[test]
    fn fills_section_copy_with_connector_text_and_browser_hint() {
        let copy = section_copy(&copy());
        assert_eq!(copy.title, plain("Acme account"));
        assert_eq!(
            language(&copy.hint, "zh"),
            Some("授权需要在运行 DSH 的这台电脑上的浏览器中完成。")
        );
        assert_eq!(copy.activation.title, plain("Connect Acme?"));
        assert_eq!(copy.activation.body, plain("The connector is on."));
        assert_eq!(copy.activation.connect, plain("Connect Acme"));
        let LocalizedText::Localized(languages) = &copy.hint else {
            panic!("browser hint is localized")
        };
        for language in ["en", "zh", "ja", "es", "fr", "de", "ru", "pt"] {
            assert!(languages.contains_key(language), "missing {language}");
        }
        assert_eq!(languages.len(), 8);
    }

    #[tokio::test]
    async fn publishes_running_and_finished_authorizations() {
        let manager = Arc::new(FakeManager::new(Vec::new()));
        let account = ServerAccount::new(manager.clone(), "acme");
        assert_eq!(account.snapshot(), McpAccountView::default());

        let mut waiting = attempt(McpOAuthPhase::WaitingBrowser);
        waiting.authorization_url = Some("https://acme.example/authorize".into());
        *manager.servers.lock().expect("manager servers") = vec![server(missing(), Some(waiting))];
        let operation = account.snapshot().operation.unwrap();
        assert_eq!(operation.id.0, "attempt-1");
        assert_eq!(operation.kind, McpAccountKind::Connect);
        assert_eq!(operation.phase, RunningPhase::WaitingBrowser);
        assert!(operation.cancellable);
        assert_eq!(
            operation.authorization_url.as_deref(),
            Some("https://acme.example/authorize")
        );

        for (phase, outcome) in [
            (
                McpOAuthPhase::Authorized,
                ConnectorOperationOutcome::Succeeded,
            ),
            (
                McpOAuthPhase::Cancelled,
                ConnectorOperationOutcome::Cancelled,
            ),
            (McpOAuthPhase::Failed, ConnectorOperationOutcome::Failed),
        ] {
            *manager.servers.lock().expect("manager servers") =
                vec![server(missing(), Some(attempt(phase)))];
            let snapshot = account.snapshot();
            assert!(snapshot.operation.is_none());
            assert_eq!(snapshot.result.unwrap().outcome, outcome);
        }
    }

    #[tokio::test]
    async fn starts_operations_and_reports_finished_results_until_next_authorization() {
        let manager = Arc::new(FakeManager::new(vec![server(
            missing(),
            Some(attempt(McpOAuthPhase::Authorized)),
        )]));
        let account = Arc::new(ServerAccount::new(manager.clone(), "acme"));
        let changes = Arc::new(AtomicUsize::new(0));
        let changed = changes.clone();
        let observation = account.observe(move || {
            changed.fetch_add(1, Ordering::SeqCst);
        });

        let signed_out = account.start(McpAccountKind::SignOut).await.unwrap();
        assert_eq!(manager.sign_outs.load(Ordering::SeqCst), 1);
        assert_eq!(changes.load(Ordering::SeqCst), 1);
        let result = account.snapshot().result.unwrap();
        assert_eq!(result.id, signed_out);
        assert_eq!(result.kind, McpAccountKind::SignOut);
        assert_eq!(result.outcome, ConnectorOperationOutcome::Succeeded);

        let restarted = account.start(McpAccountKind::Retry).await.unwrap();
        assert_eq!(manager.restarts.load(Ordering::SeqCst), 1);
        assert_eq!(account.snapshot().result.unwrap().id, restarted);

        *manager.servers.lock().expect("manager servers") = vec![server(missing(), None)];
        assert_eq!(account.snapshot().result.unwrap().id, restarted);
        let started = account.start(McpAccountKind::Connect).await.unwrap();
        assert_eq!(started.0, "attempt-1");
        assert!(account.snapshot().result.is_none());
        account
            .cancel(&ConnectorOperationId("attempt-1".into()))
            .await
            .unwrap();
        assert_eq!(manager.cancels.load(Ordering::SeqCst), 1);
        drop(observation);
    }

    #[tokio::test]
    async fn observes_only_this_server_until_the_guard_drops() {
        let manager = Arc::new(FakeManager::new(Vec::new()));
        let account = Arc::new(ServerAccount::new(manager.clone(), "acme"));
        let changes = Arc::new(AtomicUsize::new(0));
        let changed = changes.clone();
        let observation = account.observe(move || {
            changed.fetch_add(1, Ordering::SeqCst);
        });
        manager.emit("other");
        assert_eq!(changes.load(Ordering::SeqCst), 0);
        manager.emit("acme");
        assert_eq!(changes.load(Ordering::SeqCst), 1);
        drop(observation);
        manager.emit("acme");
        assert_eq!(changes.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn preserves_wire_field_names_and_discriminants() {
        use dsh_prelude::serde_json::{json, to_value};

        assert_eq!(
            to_value(McpManagedServerStatus::WaitingAuthorization {
                reason: McpAuthorizationReason::Binding,
                last_error: "stale".into(),
            })
            .unwrap(),
            json!({
                "state": "waiting-authorization",
                "reason": "binding",
                "lastError": "stale"
            })
        );
        assert_eq!(
            to_value(McpManagedServerStatus::Reconnecting {
                attempt: 2,
                max_attempts: 3,
                next_retry_at_ms: 40,
                last_error: "offline".into(),
            })
            .unwrap(),
            json!({
                "state": "reconnecting",
                "attempt": 2,
                "maxAttempts": 3,
                "nextRetryAtMs": 40,
                "lastError": "offline"
            })
        );
        assert_eq!(
            to_value(McpManagedServerStatus::FailedCleanup {
                result: McpCloseResult {
                    close_confirmed: false,
                    cleanup_error: Some("leftover".into()),
                },
            })
            .unwrap(),
            json!({
                "state": "failed",
                "reason": "cleanup",
                "result": {
                    "closeConfirmed": false,
                    "cleanupError": "leftover"
                }
            })
        );
        assert_eq!(
            to_value(ConnectorAccountCommand::Start {
                operation: "sign-out".into(),
            })
            .unwrap(),
            json!({"kind": "start", "operation": "sign-out"})
        );
        assert_eq!(
            to_value(McpAccountKind::SignOut).unwrap(),
            json!("sign-out")
        );
    }
}
