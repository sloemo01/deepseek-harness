//! Owner and viewer client-facing models, wire normalization, and security-safe URLs.

use serde_json::Value;

use dsh_ui_prelude::Locale;

use crate::units::u049d::{ShareCapabilityGroup, ViewerPluginAccess, ViewerSessionMode};

use super::liveshare_t;

/// Same-origin owner endpoints the share sign-in calls; mounted deployments append these
/// beneath the application's own base, never at the root.
pub const OWNER_ROUTES: OwnerRoutes = OwnerRoutes {
    owner_login_cancel: "api/liveshare.ownerLoginCancel",
    owner_login_redeem: "api/liveshare.ownerLoginRedeem",
    owner_login_start: "api/liveshare.ownerLoginStart",
};

#[derive(Clone, Copy, Debug)]
pub struct OwnerRoutes {
    pub owner_login_cancel: &'static str,
    pub owner_login_redeem: &'static str,
    pub owner_login_start: &'static str,
}

/// What the host reports about the owner identity this surface shares under. Client-only
/// states `relay-changed` and `unknown` are projections of a mismatched or unreadable host answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClientOwnerIdentityState {
    Verified,
    Expired,
    Unverified,
    RelayChanged,
    RelayUnsupported,
    Unknown,
}

/// Owner identity facts the dialog presents; the credential itself is never exposed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientOwnerIdentityStatus {
    pub state: ClientOwnerIdentityState,
    pub relay: String,
    pub display_name: Option<String>,
    pub avatar_url: Option<String>,
    pub subject_id: Option<String>,
    pub expires_at: Option<String>,
    pub renewed: bool,
}

impl ClientOwnerIdentityStatus {
    fn state_only(state: ClientOwnerIdentityState, relay: &str) -> Self {
        Self {
            state,
            relay: relay.to_owned(),
            display_name: None,
            avatar_url: None,
            subject_id: None,
            expires_at: None,
            renewed: false,
        }
    }
}

/// The one status the client keeps when the host reported none it can read.
pub fn unknown_owner_identity() -> ClientOwnerIdentityStatus {
    ClientOwnerIdentityStatus::state_only(ClientOwnerIdentityState::Unknown, "")
}

fn read_text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
}

fn http_image(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

/// Read the host identity answer for one Relay address. A state this build does not
/// know, a malformed object, or an answer for another Relay never reads as verified.
pub fn read_owner_identity(value: Option<&Value>, relay: &str) -> ClientOwnerIdentityStatus {
    let Some(body) = value.filter(|body| body.is_object()) else {
        return if relay.is_empty() {
            unknown_owner_identity()
        } else {
            ClientOwnerIdentityStatus::state_only(ClientOwnerIdentityState::Unknown, relay)
        };
    };
    let Some(state) = read_text(body, "state") else {
        return ClientOwnerIdentityStatus::state_only(ClientOwnerIdentityState::Unknown, relay);
    };
    let parsed_state = match state {
        "verified" => ClientOwnerIdentityState::Verified,
        "expired" => ClientOwnerIdentityState::Expired,
        "unverified" => ClientOwnerIdentityState::Unverified,
        "relay-unsupported" => ClientOwnerIdentityState::RelayUnsupported,
        _ => ClientOwnerIdentityState::Unknown,
    };
    if parsed_state == ClientOwnerIdentityState::Unknown {
        return ClientOwnerIdentityStatus::state_only(parsed_state, relay);
    }
    if let Some(reported) = read_text(body, "relay")
        && !relay.is_empty()
        && reported != relay
    {
        return ClientOwnerIdentityStatus {
            state: ClientOwnerIdentityState::RelayChanged,
            relay: relay.into(),
            display_name: read_text(body, "displayName").map(str::to_owned),
            avatar_url: None,
            subject_id: None,
            expires_at: None,
            renewed: false,
        };
    }
    ClientOwnerIdentityStatus {
        state: parsed_state,
        relay: relay.into(),
        display_name: read_text(body, "displayName").map(str::to_owned),
        avatar_url: read_text(body, "avatarUrl")
            .filter(|url| http_image(url))
            .map(str::to_owned),
        subject_id: read_text(body, "subjectId").map(str::to_owned),
        expires_at: read_text(body, "expiresAt").map(str::to_owned),
        renewed: body.get("renewed") == Some(&Value::Bool(true)),
    }
}

/// Only a verified identity may create a share. Unknown never becomes a hopeful yes.
pub fn may_create_share(status: &ClientOwnerIdentityStatus) -> bool {
    status.state == ClientOwnerIdentityState::Verified
}

/// Whether one query parameter names a credential rather than page state.
fn is_secret_parameter(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    lower.contains("token")
        || lower.contains("secret")
        || lower.contains("credential")
        || lower.contains("ticket")
        || lower.contains("signature")
        || lower.contains("passcode")
        || matches!(lower.as_str(), "code" | "key" | "sig" | "apikey")
}

/// Return address a login round trip may carry: every credential-looking parameter is
/// dropped and fragments never leave this page.
pub fn login_return_url(current: &str) -> String {
    let Ok(mut url) = reqwest::Url::parse(current) else {
        return current.to_owned();
    };
    let kept: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(key, _)| !is_secret_parameter(key))
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    if kept.is_empty() {
        url.set_query(None);
    } else {
        url.set_query(Some(
            &kept
                .iter()
                .map(|(key, value)| format!("{}={}", urlencoding(key), urlencoding(value)))
                .collect::<Vec<_>>()
                .join("&"),
        ));
    }
    url.set_fragment(None);
    url.to_string()
}

fn urlencoding(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            byte => format!("%{byte:02X}"),
        })
        .collect()
}

/// Relay entry that verifies an owner, with a sanitized return address.
pub fn owner_login_href(relay: &str, current: &str) -> String {
    let base = relay.trim_end_matches('/');
    format!(
        "{base}/__liveshare/auth/start?returnTo={}",
        urlencoding(&login_return_url(current))
    )
}

/// The two session modes in host wire/storage order.
pub const SESSION_MODES: [ViewerSessionMode; 2] =
    [ViewerSessionMode::View, ViewerSessionMode::Write];

/// Read a stored tier through this build's vocabulary. Retired `fork-readonly` reads as
/// view, because every such share is read-only under the current independent fork switch.
pub fn read_session_mode(value: Option<&str>) -> Option<ViewerSessionMode> {
    match value {
        Some("view") | Some("fork-readonly") => Some(ViewerSessionMode::View),
        Some("write") => Some(ViewerSessionMode::Write),
        _ => None,
    }
}

/// Browser-safe summary of the persisted ACL scope for one share.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConfirmedShareAccess {
    pub mode: crate::units::u049d::AccessMode,
    pub selected_count: usize,
    pub deployment_count: usize,
}

pub fn read_access(value: Option<&Value>) -> Option<ConfirmedShareAccess> {
    let access = value?;
    let mode = match access.get("mode").and_then(Value::as_str) {
        Some("open") => crate::units::u049d::AccessMode::Open,
        Some("selected") | Some("approval") => crate::units::u049d::AccessMode::Selected,
        _ => return None,
    };
    Some(ConfirmedShareAccess {
        mode,
        selected_count: access.get("selected").and_then(Value::as_array)?.len(),
        deployment_count: access
            .get("deploymentAllowedSubjectIds")
            .and_then(Value::as_array)?
            .len(),
    })
}

/// Read the host-reported catalog into presentable plugin offers. A malformed entry is
/// dropped rather than ticked: an unreadable offer is not one the owner may enable.
pub fn read_offered_plugins(value: Option<&Value>) -> Vec<ShareCapabilityGroup> {
    let Some(entries) = value.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut offered = Vec::new();
    for entry in entries {
        let Some(plugin) = entry
            .get("plugin")
            .and_then(Value::as_str)
            .filter(|plugin| !plugin.is_empty())
        else {
            continue;
        };
        let Some(endpoints) = entry.get("endpoints").and_then(Value::as_array) else {
            continue;
        };
        let mut names = Vec::with_capacity(endpoints.len());
        let mut valid = true;
        for endpoint in endpoints {
            let Some(endpoint) = endpoint.as_str() else {
                valid = false;
                break;
            };
            names.push(endpoint.to_owned());
        }
        if !valid {
            continue;
        }
        let mut group = ShareCapabilityGroup {
            plugin: plugin.to_owned(),
            package: None,
            titles: None,
            endpoints: names,
            descriptions: None,
        };
        if let Some(package) = entry
            .get("package")
            .and_then(Value::as_str)
            .filter(|package| !package.is_empty())
        {
            group.package = Some(package.to_owned());
        }
        if let Some(titles) = entry.get("titles").and_then(Value::as_object) {
            group.titles = Some(
                titles
                    .iter()
                    .filter_map(|(language, title)| {
                        title
                            .as_str()
                            .filter(|title| !title.is_empty())
                            .map(|title| (language.clone(), title.to_owned()))
                    })
                    .collect(),
            );
        }
        if let Some(descriptions) = entry.get("descriptions").and_then(Value::as_object) {
            group.descriptions = Some(
                descriptions
                    .iter()
                    .filter_map(|(endpoint, description)| {
                        description
                            .as_str()
                            .filter(|description| !description.is_empty())
                            .map(|description| (endpoint.clone(), description.to_owned()))
                    })
                    .collect(),
            );
        }
        offered.push(group);
    }
    offered
}

/// Host-reported global plugin switch; unknown or absent reads as none.
pub fn read_plugin_access(value: Option<&Value>) -> ViewerPluginAccess {
    match value.and_then(Value::as_str) {
        Some("all") => ViewerPluginAccess::All,
        Some("custom") => ViewerPluginAccess::Custom,
        _ => ViewerPluginAccess::None,
    }
}

/// Copy line the owner identity state states when it refuses creation.
pub fn identity_state_line(locale: Locale, status: &ClientOwnerIdentityStatus) -> String {
    match status.state {
        ClientOwnerIdentityState::Verified => String::new(),
        ClientOwnerIdentityState::Expired => liveshare_t(locale, "dialog.identity.expired", &[]),
        ClientOwnerIdentityState::Unverified => {
            liveshare_t(locale, "dialog.identity.unverified", &[])
        }
        ClientOwnerIdentityState::RelayChanged => {
            liveshare_t(locale, "dialog.identity.relayChanged", &[])
        }
        ClientOwnerIdentityState::RelayUnsupported => {
            liveshare_t(locale, "dialog.identity.relayUnsupported", &[])
        }
        ClientOwnerIdentityState::Unknown => liveshare_t(locale, "dialog.identity.unknown", &[]),
    }
}

/// Modal state of the pending managed-share hand-off.
#[derive(Clone, Debug, Default)]
pub struct ManagedShareNavigation {
    pending: Option<String>,
}

impl ManagedShareNavigation {
    pub fn remember(&mut self, session_id: impl Into<String>) {
        self.pending = Some(session_id.into());
    }

    pub fn take(&mut self, session_id: &str) -> bool {
        if self.pending.as_deref() == Some(session_id) {
            self.pending = None;
            true
        } else {
            false
        }
    }

    pub fn forget(&mut self) {
        self.pending = None;
    }
}

/// Create-form values. Narrowest permissions and closed plugin endpoints are defaults.
#[derive(Clone, Debug)]
pub struct ShareCreateFormModel {
    pub busy: bool,
    pub session_mode: ViewerSessionMode,
    pub allows_fork: bool,
    pub plugin_access: ViewerPluginAccess,
    pub ttl_minutes: Option<u64>,
    pub error: String,
}

impl Default for ShareCreateFormModel {
    fn default() -> Self {
        Self {
            busy: false,
            session_mode: ViewerSessionMode::View,
            allows_fork: false,
            plugin_access: ViewerPluginAccess::None,
            ttl_minutes: None,
            error: String::new(),
        }
    }
}

impl ShareCreateFormModel {
    pub fn can_create(&self, identity: &ClientOwnerIdentityStatus) -> bool {
        !self.busy && may_create_share(identity)
    }
}

/// Viewer-visible state machine. Retryable owner/relay states remain retryable forever;
/// terminal share states never drop into reconnect copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewerDisplayState {
    Ready,
    Connecting,
    Reconnecting,
    Offline,
    Invalid,
    Stopped,
    Expired,
    Reauthenticate,
    Unavailable,
}

impl ViewerDisplayState {
    pub fn retryable(self) -> bool {
        matches!(
            self,
            Self::Connecting | Self::Reconnecting | Self::Offline | Self::Unavailable
        )
    }

    pub fn message_key(self) -> &'static str {
        match self {
            Self::Ready => "viewer.loading",
            Self::Connecting => "viewer.status.connecting",
            Self::Reconnecting => "viewer.reconnecting",
            Self::Offline => "viewer.offline",
            Self::Invalid => "viewer.status.invalid",
            Self::Stopped => "viewer.status.stopped",
            Self::Expired => "viewer.status.expired",
            Self::Reauthenticate => "viewer.status.reauthenticate",
            Self::Unavailable => "viewer.status.unavailable",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn secret_parameters_never_leave_login_return_url() {
        assert_eq!(
            login_return_url("https://harness.example/app?token=secret&session=s&code=x#frag"),
            "https://harness.example/app?session=s"
        );
    }

    #[test]
    fn relay_mismatch_is_relay_changed_not_verified() {
        let status = read_owner_identity(
            Some(&json!({
                "state":"verified", "relay":"https://a.example", "displayName":"Owner"
            })),
            "https://b.example",
        );
        assert_eq!(status.state, ClientOwnerIdentityState::RelayChanged);
        assert!(!may_create_share(&status));
    }
}
