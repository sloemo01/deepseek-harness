//! Migration unit `u010a` for `packages/account/deepseek-account`.
//!
//! Implements client-safe account wire types, Platform header/cookie metadata,
//! strict profile and wallet projections, authorization URL/origin rules,
//! sign-in attempt state, notification projections, and bounded token revocation.

use std::collections::HashMap;
use std::sync::Mutex;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;
use tokio_util::sync::CancellationToken;

pub const ACCOUNT_TOKEN_HEADER: &str = "x-dsh-auth-token";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountClientMetadata {
    pub version: String,
    pub locale: String,
    pub timezone_offset_seconds: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SignInErrorCode {
    NoResponse,
    Network,
    Protocol,
    Expired,
    Storage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SignInAttemptPhase {
    Initializing,
    WaitingBrowser,
    Exchanging,
    Committing,
    Succeeded,
    Cancelled,
    Expired,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignInAttemptView {
    pub id: String,
    pub phase: SignInAttemptPhase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorize_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<SignInErrorCode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountLinks {
    pub usage_url: String,
    pub top_up_url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AccountStatus {
    SignedOut,
    CredentialStored,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountView {
    pub status: AccountStatus,
    pub links: AccountLinks,
    pub attempt: Option<SignInAttemptView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum AccountUpdate {
    Snapshot { state: AccountView },
    CredentialsChanged { state: AccountView },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountProfile {
    pub id: Option<String>,
    pub name: Option<String>,
    pub contact: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AccountCurrency {
    CNY,
    USD,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountWallet {
    pub currency: AccountCurrency,
    pub balance: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum AccountProfileDetail {
    Ready { value: AccountProfile },
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum AccountBalanceDetail {
    Ready {
        value: Vec<AccountWallet>,
        bonus_wallets: Vec<AccountWallet>,
    },
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountDetails {
    pub profile: AccountProfileDetail,
    pub balance: AccountBalanceDetail,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountNotificationEvent {
    Displayed,
    CtaClicked,
    Dismissed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountNotificationAction {
    pub label: String,
    pub style: String,
    pub target: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountNotification {
    pub id: String,
    pub created_at: String,
    pub display_until: Option<String>,
    pub title: String,
    pub body: String,
    pub actions: Vec<AccountNotificationAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountNotificationBatch {
    pub next_poll_after_seconds: u64,
    pub notifications: Vec<AccountNotification>,
}

#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
#[error("{kind}")]
pub struct PlatformAuthError {
    pub kind: &'static str,
}
impl PlatformAuthError {
    pub fn protocol() -> Self {
        Self { kind: "protocol" }
    }
    pub fn unauthorized() -> Self {
        Self {
            kind: "unauthorized",
        }
    }
}

/// Merge Cookie header pairs by case-sensitive name; later override pairs win
/// while unrelated cookies retain their first positions through the map scan.
pub fn merge_platform_cookies(base: &str, override_cookies: &str) -> String {
    let mut order = Vec::<String>::new();
    let mut cookies = HashMap::<String, String>::new();
    for header in [base, override_cookies] {
        for pair in header.split(';') {
            let Some(separator) = pair.find('=') else {
                continue;
            };
            if separator == 0 {
                continue;
            }
            let name = pair[..separator].trim().to_string();
            let value = pair[separator + 1..].trim().to_string();
            if name.is_empty() {
                continue;
            }
            if !cookies.contains_key(&name) {
                order.push(name.clone());
            }
            cookies.insert(name, value);
        }
    }
    order
        .into_iter()
        .filter_map(|name| cookies.get(&name).map(|value| format!("{name}={value}")))
        .collect::<Vec<_>>()
        .join("; ")
}

pub fn platform_wire_locale(locale: &str) -> &'static str {
    if locale.to_ascii_lowercase().split(['-', '_']).next() == Some("zh") {
        "zh_CN"
    } else {
        "en_US"
    }
}

pub fn desktop_client_headers(platform: Option<&str>) -> HashMap<&'static str, String> {
    let mut headers = HashMap::new();
    match platform {
        Some("win32") => {
            headers.insert("x-client-platform", "desktop-win".into());
        }
        Some("darwin") => {
            headers.insert("x-client-platform", "desktop-mac".into());
        }
        _ => {}
    }
    headers
}

/// Build Platform client identity headers. Bundle ID is intentionally empty.
pub fn platform_client_headers(
    platform: Option<&str>,
    client: &AccountClientMetadata,
) -> HashMap<String, String> {
    let mut out = HashMap::from([
        ("x-client-bundle-id".to_string(), String::new()),
        ("x-client-platform".to_string(), "web".to_string()),
        ("x-client-version".to_string(), client.version.clone()),
        (
            "x-client-locale".to_string(),
            platform_wire_locale(&client.locale).to_string(),
        ),
        (
            "x-client-timezone-offset".to_string(),
            client.timezone_offset_seconds.to_string(),
        ),
    ]);
    for (key, value) in desktop_client_headers(platform) {
        out.insert(key.into(), value);
    }
    out
}

fn decimal_grammar(value: &str) -> bool {
    let bytes = value.as_bytes();
    let mut i = usize::from(bytes.first() == Some(&b'-'));
    let start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    let integer = i - start;
    let mut fraction = 0usize;
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        let before = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        fraction = i - before;
    }
    if integer + fraction == 0 {
        return false;
    }
    if i < bytes.len() && matches!(bytes[i], b'e' | b'E') {
        i += 1;
        if i < bytes.len() && matches!(bytes[i], b'+' | b'-') {
            i += 1;
        }
        let before = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == before {
            return false;
        }
    }
    i == bytes.len()
}

/// Project Platform user data without retaining credentials or unneeded fields.
pub fn project_profile(value: &Value) -> Result<AccountProfile, PlatformAuthError> {
    let email = value.get("email").and_then(Value::as_str);
    let mobile = value.get("mobile").and_then(Value::as_str);
    let mobile_number = value.get("mobile_number").and_then(Value::as_str);
    if email.is_none() && mobile.is_none() && mobile_number.is_none() {
        return Err(PlatformAuthError::protocol());
    }
    let identity = value.get("id_profile");
    let name = identity
        .and_then(|v| v.get("name"))
        .and_then(Value::as_str)
        .filter(|v| !v.is_empty())
        .map(str::to_string);
    let avatar = identity
        .and_then(|v| v.get("picture"))
        .and_then(Value::as_str)
        .filter(|v| !v.is_empty())
        .map(str::to_string);
    Ok(AccountProfile {
        id: value.get("id").and_then(Value::as_str).map(str::to_string),
        avatar_url: avatar,
        name,
        contact: mobile.or(mobile_number).or(email).map(str::to_string),
    })
}

/// Project wallet summaries while retaining decimal strings exactly.
pub fn project_balance(
    value: &Value,
) -> Result<(Vec<AccountWallet>, Vec<AccountWallet>), PlatformAuthError> {
    fn wallets(value: Option<&Value>) -> Result<Vec<AccountWallet>, PlatformAuthError> {
        let Some(rows) = value.and_then(Value::as_array) else {
            return Err(PlatformAuthError::protocol());
        };
        rows.iter()
            .map(|row| {
                let currency = match row.get("currency").and_then(Value::as_str) {
                    Some("CNY") => AccountCurrency::CNY,
                    Some("USD") => AccountCurrency::USD,
                    _ => return Err(PlatformAuthError::protocol()),
                };
                let balance = row
                    .get("balance")
                    .and_then(Value::as_str)
                    .filter(|value| decimal_grammar(value))
                    .ok_or_else(PlatformAuthError::protocol)?;
                Ok(AccountWallet {
                    currency,
                    balance: balance.into(),
                })
            })
            .collect()
    }
    Ok((
        wallets(value.get("normal_wallets"))?,
        wallets(value.get("bonus_wallets"))?,
    ))
}

/// Require HTTPS origins except loopback HTTP explicitly enabled for development.
pub fn platform_origin(
    value: &str,
    allow_loopback_http: bool,
) -> Result<String, PlatformAuthError> {
    if let Some(rest) = value.strip_prefix("https://") {
        if !rest.is_empty() && !rest.contains(['/', '?', '#']) {
            return Ok(value.trim_end_matches('/').into());
        }
    }
    if allow_loopback_http && value.starts_with("http://") {
        let host = value[7..].split(['/', '?', '#']).next().unwrap_or("");
        let host = host.split(':').next().unwrap_or(host);
        if host == "localhost" || host == "127.0.0.1" || host == "[::1]" {
            return Ok(value.trim_end_matches('/').into());
        }
    }
    Err(PlatformAuthError::protocol())
}

/// Build browser URLs against the configured origin; account tokens never enter them.
pub fn browser_url(_value: &str, origin: &str, path: &str, rewrite_origin: bool) -> String {
    let path = if path.starts_with('/') {
        path
    } else {
        return path.into();
    };
    if rewrite_origin {
        format!("{}{}", origin.trim_end_matches('/'), path)
    } else {
        path.into()
    }
}

/// Only issuer-safe deployment headers may reach account API requests.
pub fn platform_headers(
    values: HashMap<String, String>,
) -> Result<HashMap<String, String>, PlatformAuthError> {
    for (name, value) in &values {
        if name.is_empty()
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || value.bytes().any(|b| b == 0 || b == b'\r' || b == b'\n')
        {
            return Err(PlatformAuthError::protocol());
        }
    }
    Ok(values)
}

/// Sign-in attempt machine: terminal outcomes remain visible until replaced,
/// while cancellation/expiry cannot overwrite success committed earlier.
#[derive(Default)]
pub struct SignInAttempts {
    latest: Mutex<Option<SignInAttemptView>>,
}
impl SignInAttempts {
    pub fn begin(&self, id: String, authorize_url: Option<String>, expires_at: Option<u64>) {
        *self.latest.lock().expect("sign-in attempts poisoned") = Some(SignInAttemptView {
            id,
            phase: SignInAttemptPhase::Initializing,
            authorize_url,
            expires_at,
            error_code: None,
        });
    }
    pub fn transition(
        &self,
        id: &str,
        phase: SignInAttemptPhase,
        error_code: Option<SignInErrorCode>,
    ) -> bool {
        let mut latest = self.latest.lock().expect("sign-in attempts poisoned");
        let Some(current) = latest.as_mut() else {
            return false;
        };
        if current.id != id {
            return false;
        }
        if matches!(current.phase, SignInAttemptPhase::Succeeded)
            && matches!(
                phase,
                SignInAttemptPhase::Cancelled | SignInAttemptPhase::Expired
            )
        {
            return false;
        }
        current.phase = phase;
        current.error_code = error_code;
        true
    }
    pub fn latest(&self) -> Option<SignInAttemptView> {
        self.latest
            .lock()
            .expect("sign-in attempts poisoned")
            .clone()
    }
}

/// Exponential logout retry plan in milliseconds for attempts after the first.
pub fn logout_retry_delays(policy: LogoutRetryPolicy) -> Vec<u64> {
    (1..=policy.max_retries)
        .map(|attempt| {
            policy
                .delay_ms
                .saturating_mul(1u64 << attempt.saturating_sub(1))
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogoutRetryPolicy {
    pub max_retries: u32,
    pub delay_ms: u64,
    pub request_timeout_ms: u64,
}

/// Revoke one captured grant without changing local state. The token is an
/// exact captured value, never re-read after a newer sign-in.
pub async fn revoke_account_with(
    mut attempt: impl FnMut(u32) -> futures::future::BoxFuture<'static, Result<(), String>>,
    policy: LogoutRetryPolicy,
    signal: CancellationToken,
) {
    for try_index in 0..=policy.max_retries {
        if signal.is_cancelled() {
            return;
        }
        if try_index > 0 {
            let delay = policy.delay_ms.saturating_mul(1u64 << (try_index - 1));
            tokio::select! {
                _ = tokio::time::sleep(std::time::Duration::from_millis(delay)) => {}
                _ = signal.cancelled() => return,
            }
        }
        if attempt(try_index).await.is_ok() {
            return;
        }
    }
}

/// Host-only credential projection. The headers carry the token; the value is
/// never serialized into account RPC state.
pub struct AccountRequestCredential {
    pub headers: HashMap<String, String>,
    revoked: CancellationToken,
}
impl AccountRequestCredential {
    pub fn new(token: &str) -> Self {
        Self {
            headers: HashMap::from([(ACCOUNT_TOKEN_HEADER.into(), token.into())]),
            revoked: CancellationToken::new(),
        }
    }
    pub fn revoked(&self) -> CancellationToken {
        self.revoked.clone()
    }
    pub fn revoke(&self) {
        self.revoked.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cookies_merge_case_sensitively() {
        assert_eq!(
            merge_platform_cookies("a=1; Theme=light", "a=2; b=3"),
            "a=2; Theme=light; b=3"
        );
    }
    #[test]
    fn decimals_include_bigjs_exponents() {
        assert!(decimal_grammar("0E-16"));
        assert!(decimal_grammar("1e+3"));
        assert!(!decimal_grammar("."));
    }
    #[test]
    fn locale_reduces_to_region() {
        assert_eq!(platform_wire_locale("zh-TW"), "zh_CN");
        assert_eq!(platform_wire_locale("en-US"), "en_US");
    }
}
