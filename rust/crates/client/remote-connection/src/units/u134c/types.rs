//! Platform-neutral client state and remote-wire facades for Remote connection.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::super::u134a::{
    PairingDecision, PairingDecisionResult, PairingRequestId, PairingRequestsValue,
    RemoteConnectionStatus, RemoteLoginState, RemoteLoginTicket,
};

/// Typed remote failure. Transport adapters preserve the server/business code when one exists.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemoteError {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub details: serde_json::Value,
}

impl RemoteError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details: serde_json::json!({}),
        }
    }

    pub fn read_failed() -> Self {
        Self::new("pairing/read-failed", "Could not read pairing requests.")
    }
}

/// Generated-remote result envelope corresponding to TypeScript `RemoteResult<T>`.
///
/// Its durable/wire JSON shape is exactly `{ "ok": true, "value": ... }` or
/// `{ "ok": false, "error": ... }`; the enum is only the Rust representation.
#[derive(Clone, Debug, PartialEq)]
pub enum RemoteOutcome<T> {
    Ok { value: T },
    Err { error: RemoteError },
}

impl<T: Serialize> Serialize for RemoteOutcome<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Ok { value } => {
                serde_json::json!({"ok": true, "value": value}).serialize(serializer)
            }
            Self::Err { error } => {
                serde_json::json!({"ok": false, "error": error}).serialize(serializer)
            }
        }
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for RemoteOutcome<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Repr<T> {
            ok: bool,
            value: Option<T>,
            error: Option<RemoteError>,
        }
        match Repr::deserialize(deserializer)? {
            Repr {
                ok: true,
                value: Some(value),
                ..
            } => Ok(Self::Ok { value }),
            Repr {
                ok: false,
                error: Some(error),
                ..
            } => Ok(Self::Err { error }),
            Repr { ok: true, .. } => Err(serde::de::Error::missing_field("value")),
            Repr { ok: false, .. } => Err(serde::de::Error::missing_field("error")),
        }
    }
}

impl<T> RemoteOutcome<T> {
    pub fn ok(value: T) -> Self {
        Self::Ok { value }
    }

    pub fn err(error: RemoteError) -> Self {
        Self::Err { error }
    }

    pub fn value(self) -> Option<T> {
        match self {
            Self::Ok { value } => Some(value),
            Self::Err { .. } => None,
        }
    }

    pub fn is_ok(&self) -> bool {
        matches!(self, Self::Ok { .. })
    }
}

/// Link readiness and clipboard feedback; credentials must never be persisted or logged.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginLinkState {
    /// Tokenized address displayed by the settings panel and used for explicit clipboard writes.
    pub url: Option<String>,
    /// Credential-read or clipboard activity; failed reads leave the clean address copyable.
    pub phase: LoginLinkPhase,
    /// Whether the credential warning is enabled for the current settings visit.
    pub copied: bool,
    /// Transient clipboard outcome presented by the shell overlay.
    pub notice: Option<LoginLinkNotice>,
    /// Identity of the latest notice; older toast completion cannot dismiss it.
    pub sequence: u64,
}

impl Default for LoginLinkState {
    fn default() -> Self {
        Self {
            url: None,
            phase: LoginLinkPhase::Loading,
            copied: false,
            notice: None,
            sequence: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LoginLinkPhase {
    Loading,
    Ready,
    Copying,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LoginLinkNotice {
    LinkCopied,
    CopyFailed,
}

/// Mutation state shared by approval controls and the persistent notice.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalState {
    pub available: bool,
    pub busy: bool,
    pub notice: Option<ApprovalNotice>,
    pub sequence: u64,
}

impl Default for ApprovalState {
    fn default() -> Self {
        Self {
            available: false,
            busy: false,
            notice: None,
            sequence: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ApprovalNotice {
    Approved,
    Denied,
    Unavailable,
    Failed,
}

impl From<PairingDecisionResult> for ApprovalNotice {
    fn from(value: PairingDecisionResult) -> Self {
        match value {
            PairingDecisionResult::Approved => Self::Approved,
            PairingDecisionResult::Denied => Self::Denied,
            PairingDecisionResult::Unavailable => Self::Unavailable,
        }
    }
}

/// Settings panel state, including uncertain outcomes that hide the QR.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemoteConnectionState {
    /// Advertised address and prerequisites; `None` until a deployment read succeeds.
    pub deployment: Option<RemoteConnectionStatus>,
    /// Current operation or invitation outcome; only pending permits displaying the QR credential.
    pub phase: RemoteConnectionPhase,
    /// Secret invitation, retained during uncertain outcomes for status recovery.
    pub ticket: Option<RemoteLoginTicket>,
    /// Failure owned by the panel; `None` after a successful read or new operation.
    pub error: Option<RemoteConnectionFailure>,
    /// Remaining invitation lifetime in whole seconds against the monotonic clock.
    pub remaining_seconds: u64,
    /// Keep countdown and warning visible during a QR operation; never re-exposes a hidden credential.
    pub retain_details: bool,
}

impl Default for RemoteConnectionState {
    fn default() -> Self {
        Self {
            deployment: None,
            phase: RemoteConnectionPhase::Loading,
            ticket: None,
            error: None,
            remaining_seconds: 0,
            retain_details: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RemoteConnectionPhase {
    Loading,
    Ready,
    Creating,
    Pending,
    Cancelling,
    Used,
    Expired,
    Cancelled,
    Replaced,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RemoteConnectionFailure {
    LoadFailed,
    CreateFailed,
    CancelFailed,
    StatusFailed,
}

impl RemoteConnectionPhase {
    pub fn from_login_state(state: RemoteLoginState) -> Self {
        match state {
            RemoteLoginState::None => Self::Replaced,
            RemoteLoginState::Pending => Self::Pending,
            RemoteLoginState::Used => Self::Used,
            RemoteLoginState::Expired => Self::Expired,
            RemoteLoginState::Cancelled => Self::Cancelled,
            RemoteLoginState::Replaced => Self::Replaced,
        }
    }
}

pub type DevicePairingValue = PairingRequestsValue;
pub type DevicePairingId = PairingRequestId;
pub type OwnerPairingDecision = PairingDecision;
