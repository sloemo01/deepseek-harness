//! Owner-facing LiveShare API types and typed failures.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use dsh_experimental_liveshare_protocol::units::u083a::ViewerSessionMode;

/// Whether this host currently holds an owner credential the Relay will accept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OwnerIdentityState {
    Verified,
    Expired,
    Unverified,
    RelayUnsupported,
}

/// Result of binding this host's existing shares to its verified identity.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimOutcome {
    /// Shares the Relay bound to this identity.
    pub claimed: u64,
    /// Shares already bound to this identity, so the Relay left them untouched.
    pub skipped: u64,
}

/// One owner identity report. The credential itself is never part of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnerIdentityStatus {
    pub state: OwnerIdentityState,
    /// Relay base URL the credential is bound to.
    pub relay: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renewed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim: Option<ClaimOutcome>,
}

/// One viewer identity selected by a share's ACL, resolved from its canonical key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareAccessSelection {
    pub provider_id: String,
    pub tenant_id: String,
    pub subject_id: String,
    pub identity_key: String,
}

/// Confirmed ACL scope of one share, as the owner panel reads it back.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareAccess {
    pub mode: AccessMode,
    pub selected: Vec<ShareAccessSelection>,
    pub deployment_allowed_subject_ids: Vec<String>,
    pub share_allowed_subject_ids: Vec<String>,
    pub broadened_by_deployment_subjects: bool,
    pub identity_key_acl: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AccessMode {
    Open,
    Selected,
    /// Retired persisted spelling. It is accepted only by the storage loader and never emitted.
    Approval,
}

impl AccessMode {
    pub fn stored(self) -> Self {
        match self {
            Self::Approval => Self::Selected,
            mode => mode,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Selected => "selected",
            Self::Approval => "approval",
        }
    }
}

/// One plugin's Remote methods, as the share panel and the share record both use.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareCapabilityGroup {
    /// Plugin namespace the methods belong to.
    pub plugin: String,
    /// npm package that registered the namespace, when the Host could resolve it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    /// Localized plugin titles from the package's locale files, keyed by language.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub titles: Option<std::collections::BTreeMap<String, String>>,
    /// Remote endpoint names of that plugin, sorted.
    pub endpoints: Vec<String>,
    /// One-line method descriptions keyed by endpoint, when the Host registers one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub descriptions: Option<std::collections::BTreeMap<String, String>>,
}

/// Global switch over installed-plugin methods.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ViewerPluginAccess {
    All,
    #[default]
    None,
    Custom,
}

/// One share's exposure for one plugin: all offered methods, none, or an explicit subset.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewerPluginPolicy {
    pub plugin: String,
    pub mode: ViewerPluginPolicyMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoints: Option<Vec<String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ViewerPluginPolicyMode {
    All,
    None,
    Selected,
}

/// One owner-created share as the management panel lists it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnerShareView {
    pub share_id: String,
    /// Primary source Session, derived from the first entry of `session_ids`.
    pub session_id: String,
    /// Every source Session this share serves, primary first.
    pub session_ids: Vec<String>,
    pub session_title: String,
    pub link: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    pub allows_fork: bool,
    pub session_mode: ViewerSessionMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewer_plugin_access: Option<ViewerPluginAccess>,
    #[serde(default)]
    pub viewer_plugins: Vec<ViewerPluginPolicy>,
    pub online: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access: Option<ShareAccess>,
}

/// The owner's share list.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct OwnerShareList {
    pub shares: Vec<OwnerShareView>,
}

/// One share-creation request.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateShareRequest {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_mode: Option<AccessMode>,
    /// Lifetime in minutes; absent means the share never expires.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_minutes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_subject_ids: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allows_fork: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_mode: Option<ViewerSessionMode>,
}

/// One created share, echoing the values it was stored with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedShare {
    pub link: String,
    pub share_id: String,
    pub session_id: String,
    pub session_ids: Vec<String>,
    pub session_mode: ViewerSessionMode,
    pub access: ShareAccess,
}

/// One request to add source Sessions to an existing share.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddShareSessionsRequest {
    pub share_id: String,
    pub session_ids: Vec<String>,
}

/// The source Sessions one share serves after an addition.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareSessions {
    pub share_id: String,
    pub session_ids: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StopShareRequest {
    pub share_id: String,
}

/// One stopped share; `unreachable` means the Relay row is still owed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StopShareResult {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<String>,
}

/// One share permission update; omitted fields keep their stored value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSharePermissionsRequest {
    pub share_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_mode: Option<ViewerSessionMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allows_fork: Option<bool>,
    /// New lifetime in minutes; null clears the deadline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_minutes: Option<Option<u64>>,
}

/// Permissions one share now carries.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharePermissions {
    pub share_id: String,
    pub session_mode: ViewerSessionMode,
    pub allows_fork: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
}

/// One share policy update; absent policies clear the selection.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetShareCapabilitiesRequest {
    pub share_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewer_plugin_access: Option<ViewerPluginAccess>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewer_plugins: Option<Vec<ViewerPluginPolicy>>,
}

/// One share's stored policies.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareCapabilities {
    pub share_id: String,
    pub viewer_plugin_access: ViewerPluginAccess,
    pub viewer_plugins: Vec<ViewerPluginPolicy>,
}

/// The installed plugins whose Remote methods the Host currently offers to share viewers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ShareCapabilityOffers {
    pub capabilities: Vec<ShareCapabilityGroup>,
}

/// The address the owner saved in the Share dialog and the address new shares publish to.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnerRelayState {
    /// Legacy configured address; this build never sets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configured: Option<String>,
    /// Address the owner saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(rename = "override")]
    pub override_: Option<String>,
    /// Address new shares publish to; absent while no address is saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective: Option<String>,
}

/// One Relay address selection; null clears the override.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetRelayRequest {
    pub relay_url: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct OwnerIdentityRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<String>,
}

/// Anonymous connectivity check of the effective Relay.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayConnectivityView {
    pub ok: bool,
    /// True when the address answered at all, including with a refusal an anonymous request gets.
    pub http_reachable: bool,
    pub blocking: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestPublishRequest {
    pub session_id: String,
}

/// Permission check of one throwaway registration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RelayPublishView {
    pub ok: bool,
    pub blocking: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareAuditRequest {
    pub share_id: String,
}

/// One durable Relay audit entry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareAuditEntryView {
    pub id: String,
    pub action: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<Value>,
}

/// The Relay's durable audit trail for one share.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ShareAudit {
    pub events: Vec<ShareAuditEntryView>,
}

/// Error code the owner host answers when creation lacks a verified identity.
pub const OWNER_LOGIN_REQUIRED: &str = "owner-login-required";
/// Error code answered when the Relay predates identity binding.
pub const RELAY_UPGRADE_REQUIRED: &str = "relay-upgrade-required";

/// Label a verified subject that carries no display name.
pub fn identity_subject_label(subject_id: &str) -> String {
    let trimmed = subject_id.trim();
    let tail = trimmed.rsplit(':').next().unwrap_or(trimmed);
    if tail.is_empty() {
        trimmed.to_owned()
    } else {
        tail.to_owned()
    }
}

/// Stable LiveShare operation error.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LiveshareError {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub details: Value,
}

impl LiveshareError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details: Value::Object(Default::default()),
        }
    }

    pub fn with_details(
        code: impl Into<String>,
        message: impl Into<String>,
        details: Value,
    ) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details,
        }
    }

    pub fn remote_code(&self, service: &str) -> String {
        format!("{service}/{}", self.code)
    }
}

impl std::fmt::Display for LiveshareError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for LiveshareError {}

pub type LiveshareResult<T> = Result<T, LiveshareError>;
