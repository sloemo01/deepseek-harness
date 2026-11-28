//! Browser login invitation and pairing wire types.

use serde::{Deserialize, Serialize};

pub type PairingRequestId = String;
pub type RemoteLoginId = String;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingCredential {
    pub id: PairingRequestId,
    /// Random credential, never the human-readable pairing code.
    pub secret: String,
}

impl PairingCredential {
    pub fn generate() -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            secret: super::base64::encode_base64_url(&rand::random::<[u8; 32]>()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingPairingRequest {
    pub id: PairingRequestId,
    pub code: String,
    pub authority: String,
    #[serde(rename = "sourceIp")]
    pub source_ip: Option<String>,
    #[serde(rename = "expiresInMs")]
    pub expires_in_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingTicket {
    #[serde(flatten)]
    pub pending: PendingPairingRequest,
    pub secret: String,
    #[serde(rename = "pollIntervalMs")]
    pub poll_interval_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PairingDecision {
    Allow,
    Deny,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PairingDecisionResult {
    Approved,
    Denied,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingRequestsValue {
    pub requests: Vec<PendingPairingRequest>,
    #[serde(rename = "pollIntervalMs")]
    pub poll_interval_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PairingStatus {
    Pending,
    Denied,
    Cancelled,
    Expired,
    SlowDown,
    Completed,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RemoteConnectionUnavailable {
    UnreachableHost,
    UntrustedHost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RemoteLoginState {
    None,
    Pending,
    Used,
    Expired,
    Cancelled,
    Replaced,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteConnectionStatus {
    pub url: String,
    pub availability: Result<(), RemoteConnectionUnavailable>,
    #[serde(rename = "loginUrlAllowed")]
    pub login_url_allowed: bool,
    pub ticket: RemoteLoginState,
    #[serde(rename = "pollIntervalMs")]
    pub poll_interval_ms: u64,
}

impl RemoteConnectionStatus {
    pub fn available(&self) -> bool {
        self.availability.is_ok()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteLoginTicket {
    pub id: RemoteLoginId,
    pub url: String,
    #[serde(rename = "lifetimeMs")]
    pub lifetime_ms: u64,
}
