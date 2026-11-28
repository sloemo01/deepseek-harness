//! Durable owner state and Relay-bound owner credentials.

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
};

use chrono::DateTime;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::types::{
    AccessMode, OwnerIdentityState, ShareAccess, ViewerPluginAccess, ViewerPluginPolicy,
    ViewerSessionMode,
};
use super::util::{base64_url, from_base64_url, normalize_relay_url};

/// The ACL one share carried when it was stored.
pub type ShareAccessSummary = ShareAccess;

/// One share this host keeps in its owner state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnerShare {
    pub share_id: String,
    /// Every source Session this share serves, primary first.
    pub session_ids: Vec<String>,
    pub session_title: String,
    pub access_mode: AccessMode,
    pub link: String,
    /// Relay base URL this share was published to; an override never rewrites existing shares.
    pub relay: String,
    pub gateway_token: String,
    pub allowed_subject_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access: Option<ShareAccessSummary>,
    #[serde(default)]
    pub revision: u64,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    pub allows_fork: bool,
    pub session_mode: ViewerSessionMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewer_plugins: Option<Vec<ViewerPluginPolicy>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewer_plugin_access: Option<ViewerPluginAccess>,
    pub online: bool,
}

impl OwnerShare {
    pub fn primary_session_id(&self) -> &str {
        self.session_ids.first().map(String::as_str).unwrap_or("")
    }
}

/// One share as the owner state file stores it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedOwnerShare {
    pub share_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_ids: Option<Vec<String>>,
    /// Legacy single source; read only, never written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub session_title: String,
    pub access_mode: AccessMode,
    pub relay: String,
    pub gateway_token: String,
    pub allowed_subject_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access: Option<ShareAccessSummary>,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allows_fork: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_mode: Option<ViewerSessionMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewer_plugins: Option<Vec<ViewerPluginPolicy>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewer_plugin_access: Option<ViewerPluginAccess>,
}

/// One Relay row this host stopped but has not deleted there yet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingRelayRemoval {
    pub relay: String,
    pub share_id: String,
    pub gateway_token: String,
}

/// Owner state read from disk.
#[derive(Clone, Debug)]
pub struct LoadedOwnerState {
    pub relay_url: Option<String>,
    pub instance_id: String,
    pub shares: HashMap<String, OwnerShare>,
    pub pending_removals: HashMap<String, PendingRelayRemoval>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OwnerStateFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    instance_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    relay_url: Option<String>,
    shares: Vec<PersistedOwnerShare>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pending_removals: Vec<PendingRelayRemoval>,
}

fn invalid_state(file: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "liveshare-share-host: invalid owner state file {}",
            file.display()
        ),
    )
}

fn new_instance_id() -> String {
    let uuid = uuid::Uuid::new_v4();
    base64_url(&uuid.as_bytes()[..9])
}

fn validate_persisted_share(value: &PersistedOwnerShare) -> bool {
    let has_sources = match &value.session_ids {
        Some(ids) => !ids.is_empty() && ids.iter().all(|id| !id.is_empty()),
        None => value.session_id.as_ref().is_some_and(|id| !id.is_empty()),
    };
    !value.share_id.is_empty()
        && has_sources
        && matches!(
            value.access_mode,
            AccessMode::Open | AccessMode::Selected | AccessMode::Approval
        )
        && !value.relay.is_empty()
        && !value.gateway_token.is_empty()
        && value
            .allowed_subject_ids
            .iter()
            .all(|subject| !subject.is_empty())
        && value.access.as_ref().is_none_or(|access| {
            !access.selected.is_empty()
                || access.selected.iter().all(|selection| {
                    !selection.provider_id.is_empty()
                        && !selection.tenant_id.is_empty()
                        && !selection.subject_id.is_empty()
                        && !selection.identity_key.is_empty()
                })
        })
}

fn restored_session_ids(value: &PersistedOwnerShare) -> Vec<String> {
    if let Some(ids) = &value.session_ids {
        return ids.clone();
    }
    vec![value.session_id.clone().unwrap_or_default()]
}

fn plugin_access_of(value: &PersistedOwnerShare) -> ViewerPluginAccess {
    if matches!(
        value.viewer_plugin_access,
        Some(ViewerPluginAccess::All | ViewerPluginAccess::Custom)
    ) {
        return value.viewer_plugin_access.unwrap_or_default();
    }
    if value
        .viewer_plugins
        .as_ref()
        .is_some_and(|plugins| !plugins.is_empty())
    {
        ViewerPluginAccess::Custom
    } else {
        ViewerPluginAccess::None
    }
}

/// Read this host's owner state file, creating an empty state when it does not exist.
pub fn load_owner_state(file: impl AsRef<Path>) -> io::Result<LoadedOwnerState> {
    let file = file.as_ref();
    if !file.exists() {
        return Ok(LoadedOwnerState {
            relay_url: None,
            instance_id: new_instance_id(),
            shares: HashMap::new(),
            pending_removals: HashMap::new(),
        });
    }
    let raw = fs::read_to_string(file)?;
    let parsed: OwnerStateFile = serde_json::from_str(&raw).map_err(|_| invalid_state(file))?;
    let relay_url = match parsed.relay_url {
        None => None,
        Some(value) if value.is_empty() => return Err(invalid_state(file)),
        Some(value) => Some(normalize_relay_url(&value).map_err(|_| invalid_state(file))?),
    };
    let instance_id = parsed
        .instance_id
        .filter(|value| !value.is_empty())
        .unwrap_or_else(new_instance_id);
    let mut shares = HashMap::new();
    for value in parsed.shares {
        if !validate_persisted_share(&value) {
            return Err(invalid_state(file));
        }
        let relay = normalize_relay_url(&value.relay).map_err(|_| invalid_state(file))?;
        let session_ids = restored_session_ids(&value);
        if session_ids.iter().any(String::is_empty) {
            return Err(invalid_state(file));
        }
        let viewer_plugins = value
            .viewer_plugins
            .clone()
            .filter(|plugins| !plugins.is_empty());
        let viewer_plugin_access = Some(plugin_access_of(&value));
        let share = OwnerShare {
            share_id: value.share_id.clone(),
            session_ids,
            session_title: value.session_title.clone(),
            access_mode: value.access_mode.stored(),
            link: format!("{relay}/?shareId={}", percent_encode_query(&value.share_id)),
            relay,
            gateway_token: value.gateway_token.clone(),
            allowed_subject_ids: value.allowed_subject_ids.clone(),
            access: value.access.map(|mut access| {
                access.mode = access.mode.stored();
                access
            }),
            revision: 1,
            created_at: value.created_at,
            expires_at: value.expires_at,
            session_mode: value.session_mode.unwrap_or(ViewerSessionMode::View),
            allows_fork: value.allows_fork == Some(true),
            viewer_plugins,
            viewer_plugin_access,
            online: false,
        };
        shares.insert(share.share_id.clone(), share);
    }
    let mut pending_removals = HashMap::new();
    for value in parsed.pending_removals {
        if value.relay.is_empty() || value.share_id.is_empty() || value.gateway_token.is_empty() {
            return Err(invalid_state(file));
        }
        let relay = normalize_relay_url(&value.relay).map_err(|_| invalid_state(file))?;
        pending_removals.insert(
            value.share_id.clone(),
            PendingRelayRemoval {
                relay,
                share_id: value.share_id,
                gateway_token: value.gateway_token,
            },
        );
    }
    Ok(LoadedOwnerState {
        relay_url,
        instance_id,
        shares,
        pending_removals,
    })
}

fn percent_encode_query(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(*byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// Write this host's owner state atomically with owner-only file permissions.
pub fn write_owner_state(
    file: impl AsRef<Path>,
    relay_url: Option<&str>,
    instance_id: &str,
    shares: &HashMap<String, OwnerShare>,
    pending_removals: &HashMap<String, PendingRelayRemoval>,
) -> io::Result<()> {
    let file = file.as_ref();
    let mut persisted: Vec<PersistedOwnerShare> = shares
        .values()
        .map(|share| PersistedOwnerShare {
            share_id: share.share_id.clone(),
            session_ids: Some(share.session_ids.clone()),
            session_id: None,
            session_title: share.session_title.clone(),
            access_mode: share.access_mode,
            relay: share.relay.clone(),
            gateway_token: share.gateway_token.clone(),
            allowed_subject_ids: share.allowed_subject_ids.clone(),
            access: share.access.clone(),
            created_at: share.created_at.clone(),
            expires_at: share.expires_at.clone(),
            allows_fork: share.allows_fork.then_some(true),
            session_mode: Some(share.session_mode),
            viewer_plugins: share.viewer_plugins.clone(),
            viewer_plugin_access: share.viewer_plugin_access,
        })
        .collect();
    persisted.sort_by(|left, right| left.share_id.cmp(&right.share_id));
    let mut removals: Vec<PendingRelayRemoval> = pending_removals.values().cloned().collect();
    removals.sort_by(|left, right| left.share_id.cmp(&right.share_id));
    let document = OwnerStateFile {
        instance_id: Some(instance_id.to_owned()),
        relay_url: relay_url.map(str::to_owned),
        shares: persisted,
        pending_removals: removals,
    };
    let content = serde_json::to_string_pretty(&document)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
        }
    }
    write_private_atomic(file, content.as_bytes())
}

fn write_private_atomic(file: &Path, bytes: &[u8]) -> io::Result<()> {
    let temporary: PathBuf = file.with_extension(format!("tmp-{}", uuid::Uuid::new_v4()));
    fs::write(&temporary, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&temporary, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(&temporary, file)
}

/// One stored credential and the Relay address it was issued for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredOwnerCredential {
    pub relay: String,
    pub credential: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<String>,
}

/// Read the stored credential; an absent or corrupt file reads as no credential.
pub fn load_owner_credential(file: impl AsRef<Path>) -> Option<StoredOwnerCredential> {
    let raw = fs::read_to_string(file).ok()?;
    let value: StoredOwnerCredential = serde_json::from_str(&raw).ok()?;
    if value.relay.is_empty() || value.credential.is_empty() {
        return None;
    }
    Some(value)
}

/// Persist one credential with owner-only permissions.
pub fn save_owner_credential(
    file: impl AsRef<Path>,
    value: &StoredOwnerCredential,
) -> io::Result<()> {
    let file = file.as_ref();
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    let content = serde_json::to_string_pretty(value)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    write_private_atomic(file, content.as_bytes())
}

/// Facts decoded from a credential without verifying its signature. These facts are
/// status presentation only and never authorize anything by themselves.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OwnerCredentialFacts {
    pub expires_at: Option<String>,
    pub display_name: Option<String>,
    pub subject_id: Option<String>,
    pub avatar_url: Option<String>,
}

/// Read identity facts out of a credential without verifying its signature.
pub fn decode_owner_credential(credential: &str) -> Option<OwnerCredentialFacts> {
    let dot = credential.rfind('.')?;
    if dot == 0 {
        return None;
    }
    let bytes = from_base64_url(&credential[..dot]).ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    let object = value.as_object()?;
    let expires_at = object
        .get("expiresAt")
        .and_then(Value::as_f64)
        .and_then(|milliseconds| {
            DateTime::from_timestamp_millis(milliseconds as i64)
                .map(|time| time.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
        });
    let string_field = |key: &str| {
        object
            .get(key)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    Some(OwnerCredentialFacts {
        expires_at,
        display_name: string_field("displayName"),
        subject_id: string_field("subjectId"),
        avatar_url: string_field("avatarUrl"),
    })
}

/// Read the horizon one Relay reported for a credential it accepted.
pub fn reported_owner_credential_expiry(reported: &Value) -> Option<String> {
    let text = reported.as_str().filter(|value| !value.is_empty())?;
    let parsed = DateTime::parse_from_rfc3339(text).ok()?;
    Some(parsed.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
}

/// Report the credential state for one Relay address.
pub fn owner_credential_state(
    stored: Option<&StoredOwnerCredential>,
    relay: &str,
    now_ms: i64,
) -> OwnerIdentityState {
    let Some(stored) = stored.filter(|stored| stored.relay == relay) else {
        return OwnerIdentityState::Unverified;
    };
    let Some(expires_at) = stored.expires_at.as_deref() else {
        return OwnerIdentityState::Verified;
    };
    match DateTime::parse_from_rfc3339(expires_at) {
        Ok(time) if time.timestamp_millis() > now_ms => OwnerIdentityState::Verified,
        _ => OwnerIdentityState::Expired,
    }
}

/// Delete the stored credential.
pub fn clear_owner_credential(file: impl AsRef<Path>) {
    let _ = fs::remove_file(file);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u049d::types::ShareAccessSelection;

    #[test]
    fn owner_state_round_trips_and_migrates_legacy_source() {
        let unique = uuid::Uuid::new_v4().to_string();
        let file = std::env::temp_dir().join(format!("dsh-liveshare-owner-{unique}.json"));
        let mut shares = HashMap::new();
        shares.insert(
            "s".into(),
            OwnerShare {
                share_id: "s".into(),
                session_ids: vec!["source".into()],
                session_title: "title".into(),
                access_mode: AccessMode::Open,
                link: "https://relay.example/?shareId=s".into(),
                relay: "https://relay.example".into(),
                gateway_token: "token".into(),
                allowed_subject_ids: vec![],
                access: Some(ShareAccess {
                    mode: AccessMode::Open,
                    selected: Vec::<ShareAccessSelection>::new(),
                    deployment_allowed_subject_ids: vec![],
                    share_allowed_subject_ids: vec![],
                    broadened_by_deployment_subjects: false,
                    identity_key_acl: true,
                }),
                revision: 1,
                created_at: "2026-01-01T00:00:00.000Z".into(),
                expires_at: None,
                allows_fork: true,
                session_mode: ViewerSessionMode::Write,
                viewer_plugins: None,
                viewer_plugin_access: Some(ViewerPluginAccess::None),
                online: false,
            },
        );
        write_owner_state(
            &file,
            Some("https://relay.example"),
            "instance",
            &shares,
            &HashMap::new(),
        )
        .unwrap();
        let loaded = load_owner_state(&file).unwrap();
        assert_eq!(loaded.instance_id, "instance");
        assert_eq!(loaded.shares["s"].session_ids, vec!["source"]);
        assert_eq!(loaded.shares["s"].session_mode, ViewerSessionMode::Write);
        let _ = fs::remove_file(file);
    }

    #[test]
    fn credential_state_is_bound_to_one_relay() {
        let credential = StoredOwnerCredential {
            relay: "https://a".into(),
            credential: "x".into(),
            expires_at: None,
            display_name: None,
            subject_id: None,
            avatar_url: None,
        };
        assert_eq!(
            owner_credential_state(Some(&credential), "https://a", 0),
            OwnerIdentityState::Verified
        );
        assert_eq!(
            owner_credential_state(Some(&credential), "https://b", 0),
            OwnerIdentityState::Unverified
        );
    }
}
