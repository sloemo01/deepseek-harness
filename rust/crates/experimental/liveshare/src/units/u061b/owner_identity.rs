//! Owner identity and credential state for the share dialog.
use serde::{Deserialize, Serialize};
use serde_json::Value;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OwnerIdentityState {
    Verified,
    Expired,
    Unverified,
    RelayChanged,
    RelayUnsupported,
    Unknown,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnerIdentityStatus {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<OwnerIdentityState>,
    pub relay: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renewed: Option<bool>,
}
impl OwnerIdentityStatus {
    pub fn state_only(state: OwnerIdentityState, relay: impl Into<String>) -> Self {
        Self {
            state: Some(state),
            relay: relay.into(),
            ..Default::default()
        }
    }
    pub fn state(&self) -> OwnerIdentityState {
        self.state.unwrap_or(OwnerIdentityState::Unknown)
    }
}
pub fn unknown_owner_identity() -> OwnerIdentityStatus {
    OwnerIdentityStatus::state_only(OwnerIdentityState::Unknown, "")
}
fn read_text<'a>(source: Option<&'a serde_json::Map<String, Value>>, key: &str) -> Option<&'a str> {
    source?.get(key)?.as_str().filter(|value| !value.is_empty())
}
fn http_image(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}
pub fn read_owner_identity(value: Option<&Value>, relay: &str) -> OwnerIdentityStatus {
    let Some(body) = value.and_then(Value::as_object) else {
        return OwnerIdentityStatus::state_only(OwnerIdentityState::Unknown, relay);
    };
    let source = Some(body);
    let Some(state) = read_text(source, "state") else {
        return OwnerIdentityStatus::state_only(OwnerIdentityState::Unknown, relay);
    };
    let state = match state {
        "verified" => OwnerIdentityState::Verified,
        "expired" => OwnerIdentityState::Expired,
        "unverified" => OwnerIdentityState::Unverified,
        "relay-unsupported" => OwnerIdentityState::RelayUnsupported,
        _ => return OwnerIdentityStatus::state_only(OwnerIdentityState::Unknown, relay),
    };
    let reported = read_text(source, "relay");
    if reported.is_some_and(|reported| !relay.is_empty() && reported != relay) {
        return OwnerIdentityStatus {
            state: Some(OwnerIdentityState::RelayChanged),
            relay: relay.to_owned(),
            display_name: read_text(source, "displayName").map(str::to_owned),
            ..Default::default()
        };
    }
    let avatar = read_text(source, "avatarUrl").filter(|url| http_image(url));
    OwnerIdentityStatus {
        state: Some(state),
        relay: relay.to_owned(),
        display_name: read_text(source, "displayName").map(str::to_owned),
        avatar_url: avatar.map(str::to_owned),
        subject_id: read_text(source, "subjectId").map(str::to_owned),
        expires_at: read_text(source, "expiresAt").map(str::to_owned),
        renewed: (body.get("renewed") == Some(&Value::Bool(true))).then_some(true),
    }
}
pub fn may_create_share(status: &OwnerIdentityStatus) -> bool {
    status.state() == OwnerIdentityState::Verified
}
pub fn is_secret_parameter(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    lower.contains("token")
        || lower.contains("secret")
        || lower.contains("credential")
        || lower.contains("ticket")
        || lower.contains("signature")
        || lower.contains("passcode")
        || matches!(lower.as_str(), "code" | "key" | "sig" | "apikey")
}
fn search_params_encode(value: &str) -> String {
    let mut out = String::new();
    for &byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                out.push(char::from(byte))
            }
            b' ' => out.push('+'),
            byte => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}
pub fn login_return_url(current: &str) -> String {
    let Ok(mut url) = reqwest::Url::parse(current) else {
        return current.to_owned();
    };
    let kept: Vec<String> = url
        .query_pairs()
        .filter(|(key, _)| !is_secret_parameter(key))
        .map(|(key, value)| {
            format!(
                "{}={}",
                search_params_encode(&key),
                search_params_encode(&value)
            )
        })
        .collect();
    url.set_query(None);
    url.set_fragment(None);
    let mut text = url.to_string();
    if !kept.is_empty() {
        text.push('?');
        text.push_str(&kept.join("&"));
    }
    text
}
pub fn owner_login_href(relay: &str, current: &str) -> String {
    format!(
        "{}/__liveshare/auth/start?returnTo={}",
        relay.trim_end_matches('/'),
        dsh_experimental_liveshare_protocol::units::u083a::encode_uri_component(&login_return_url(
            current
        ))
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn relay_mismatch_is_not_reused() {
        let status = read_owner_identity(
            Some(&json!({"state":"verified","relay":"https://other","displayName":"Owner"})),
            "https://relay",
        );
        assert_eq!(status.state(), OwnerIdentityState::RelayChanged);
        assert!(!may_create_share(&status));
    }
    #[test]
    fn secrets_and_fragments_do_not_round_trip() {
        assert_eq!(
            login_return_url("https://dsh.example/session?shareId=s1&ownerStartupToken=x#/tab"),
            "https://dsh.example/session?shareId=s1"
        );
        assert_eq!(login_return_url("not a url"), "not a url");
    }
    #[test]
    fn owner_href_sanitizes_return() {
        assert_eq!(
            owner_login_href(
                "https://relay.example/",
                "https://dsh.example/?ownerStartupToken=s"
            ),
            "https://relay.example/__liveshare/auth/start?returnTo=https%3A%2F%2Fdsh.example%2F"
        );
    }
}
