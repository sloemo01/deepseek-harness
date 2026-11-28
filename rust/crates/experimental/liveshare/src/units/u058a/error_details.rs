//! The typed `liveshareShares/*` remote-error detail contract.
//!
//! TypeScript declares these through `RemoteErrorDetailsMap` declaration merging; in Rust the same
//! contract is a set of stable code constants plus the serde shape each detail payload carries.
//! Every detail object is exactly the JSON the Remote error envelope already carries on the wire.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::api_types::OwnerIdentityStatus;

/// No share this host publishes carries the requested id.
pub const SHARE_NOT_FOUND: &str = "share-not-found";
/// A share-writing request named no share.
pub const MISSING_SHARE_ID: &str = "missing-share-id";
/// An addition named no usable Session id.
pub const MISSING_SESSION_IDS: &str = "missing-session-ids";
/// The composition mounts no Workspace registry, so source placement cannot be checked.
pub const WORKSPACE_UNAVAILABLE: &str = "workspace-unavailable";
/// A source Session belongs to no Workspace.
pub const SESSION_WORKSPACE_UNKNOWN: &str = "session-workspace-unknown";
/// A source Session belongs to a different Workspace than the share's other sources.
pub const SESSION_WORKSPACE_MISMATCH: &str = "session-workspace-mismatch";
/// A creation or publish check named no Session.
pub const MISSING_SESSION_ID: &str = "missing-session-id";
/// A permission update named neither the tier nor the fork switch.
pub const MISSING_PERMISSION: &str = "missing-permission";
/// The requested access mode is not one this build stores.
pub const INVALID_ACCESS_MODE: &str = "invalid-access-mode";
/// The requested lifetime is not a positive safe-integer count of minutes within the ceiling.
pub const INVALID_TTL: &str = "invalid-ttl";
/// The requested fork switch is not a boolean.
pub const INVALID_ALLOWS_FORK: &str = "invalid-allows-fork";
/// The requested tier is not one this build drives.
pub const INVALID_SESSION_MODE: &str = "invalid-session-mode";
/// The submitted capability selection is not a list of plugin groups.
pub const INVALID_CAPABILITIES: &str = "invalid-capabilities";
/// The requested Relay address is not a usable base URL.
pub const INVALID_RELAY: &str = "invalid-relay";
/// The posted Relay address is neither null nor a string, or does not normalize.
pub const INVALID_RELAY_URL: &str = "invalid-relay-url";
/// No Liveshare server address is saved, so the request has nowhere to publish or probe.
pub const RELAY_URL_REQUIRED: &str = "relay-url-required";
/// The Relay did not accept the registration this host attempted.
pub const RELAY_UNAVAILABLE: &str = "relay-unavailable";
/// The owner state file could not be written; the previous record is still in force.
pub const OWNER_STATE_UNAVAILABLE: &str = "owner-state-unavailable";
/// Another running host owns the owner state, so this host refuses to change the shares.
pub const OWNER_STATE_HELD: &str = "owner-state-held";
/// A submitted capability names a plugin that offers no viewer endpoints.
pub const UNKNOWN_PLUGIN: &str = "unknown-plugin";
/// A submitted policy names an endpoint the platform catalog does not offer.
pub const ENDPOINT_NOT_OFFERED: &str = "endpoint-not-offered";
/// The Relay's audit trail could not be read.
pub const AUDIT_UNAVAILABLE: &str = "audit-unavailable";

/// The Remote service namespace every one of these codes is reported under.
pub const LIVESHARE_SHARES_SERVICE: &str = "liveshareShares";

/// Qualify one code the way the wire envelope does: `liveshareShares/<code>`.
pub fn shares_remote_code(code: &str) -> String {
    format!("{LIVESHARE_SHARES_SERVICE}/{code}")
}

/// Detail payload of `share-not-found`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareNotFoundDetails {
    pub share_id: String,
}

/// Detail payload of `session-workspace-unknown`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWorkspaceUnknownDetails {
    pub session_id: String,
}

/// Detail payload of `session-workspace-mismatch`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWorkspaceMismatchDetails {
    pub session_id: String,
    pub workspace_id: String,
}

/// Detail payload of `invalid-relay`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvalidRelayDetails {
    pub relay: String,
}

/// Detail payload of `owner-login-required` and `relay-upgrade-required`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OwnerIdentityDetails {
    pub identity: OwnerIdentityStatus,
}

/// Detail payload of `relay-unavailable`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayUnavailableDetails {
    pub relay: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Detail payload of `unknown-plugin`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnknownPluginDetails {
    pub plugin: String,
}

/// Detail payload of `endpoint-not-offered`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndpointNotOfferedDetails {
    pub plugin: String,
    pub endpoint: String,
}

/// Detail payload of `audit-unavailable`; `body` carries a relay answer unchanged.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditUnavailableDetails {
    pub relay: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
}

/// Every detail payload as one envelope, so a caller can decode a Remote error without
/// restating the per-code shape.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum SharesErrorDetails {
    ShareNotFound(ShareNotFoundDetails),
    SessionWorkspaceUnknown(SessionWorkspaceUnknownDetails),
    SessionWorkspaceMismatch(SessionWorkspaceMismatchDetails),
    InvalidRelay(InvalidRelayDetails),
    OwnerIdentity(OwnerIdentityDetails),
    RelayUnavailable(RelayUnavailableDetails),
    UnknownPlugin(UnknownPluginDetails),
    EndpointNotOffered(EndpointNotOfferedDetails),
    AuditUnavailable(AuditUnavailableDetails),
    /// Codes whose contract is an empty object carry no fields.
    Empty,
    /// Any other JSON value passes through unchanged.
    Other(Value),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_codes_qualify_under_the_service_namespace() {
        assert_eq!(
            shares_remote_code(SHARE_NOT_FOUND),
            "liveshareShares/share-not-found"
        );
        assert_eq!(
            shares_remote_code(AUDIT_UNAVAILABLE),
            "liveshareShares/audit-unavailable"
        );
    }

    #[test]
    fn detail_payloads_serialize_in_wire_spelling() {
        let detail = AuditUnavailableDetails {
            relay: "https://relay.example".into(),
            status: Some(502),
            content_type: None,
            body: Some("bad gateway".into()),
        };
        let json = serde_json::to_value(&detail).unwrap();
        assert_eq!(json["relay"], "https://relay.example");
        assert_eq!(json["status"], 502);
        assert_eq!(json["body"], "bad gateway");
        assert!(json.get("contentType").is_none());
    }
}
