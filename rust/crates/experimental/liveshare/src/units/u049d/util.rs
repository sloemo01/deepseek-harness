//! Wire, URL, retry, registration, and encoding utilities owned by the LiveShare host.

use base64::Engine as _;
use dsh_experimental_liveshare_protocol::units::u083a::{
    LIVESHARE_CAPABILITIES, LIVESHARE_PROTOCOL_VERSION, TunnelShareSpec,
};
use serde_json::Value;

/// Longest wait one `stream-next` poll holds before it reports a retryable wait.
pub const STREAM_POLL_HOLD_MS: u64 = 10_000;
/// Most stream values one `stream-next` answer carries.
pub const STREAM_BATCH_MAX: usize = 64;
/// How long one answer waits for values already queued behind its first one.
pub const STREAM_BATCH_WINDOW_MS: u64 = 4;
/// Slack a held poll may spend beyond its own hold before the host is the slow hop.
pub const STREAM_POLL_SLACK_MS: u64 = 2_000;
/// Per-read budget of the viewer page, above every inner hop's budget.
pub const VIEWER_READ_TIMEOUT_MS: u64 = 25_000;

/// Unpadded RFC 4648 base64url encoding.
pub fn base64_url(value: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD
        .encode(value)
        .replace('+', "-")
        .replace('/', "_")
        .trim_end_matches('=')
        .to_owned()
}

/// Decode padded or unpadded base64url text.
pub fn from_base64_url(text: &str) -> Result<Vec<u8>, base64::DecodeError> {
    let standard = text.replace('-', "+").replace('_', "/");
    let padded = format!("{standard}{}", "=".repeat((4 - standard.len() % 4) % 4));
    base64::engine::general_purpose::STANDARD.decode(padded)
}

/// Normalize a public Relay base URL by removing query, hash, credentials, and trailing slashes.
pub fn normalize_relay_url(value: &str) -> Result<String, String> {
    if value.is_empty() {
        return Err("liveshare relayUrl must not be empty".to_owned());
    }
    let mut url = reqwest::Url::parse(value)
        .map_err(|_| "liveshare relayUrl must be an absolute URL".to_owned())?;
    if url.scheme() != "http" && url.scheme() != "https" {
        return Err("liveshare relayUrl must use http or https".to_owned());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("liveshare relayUrl must not include credentials".to_owned());
    }
    url.set_query(None);
    url.set_fragment(None);
    let path = url.path().trim_end_matches('/').to_owned();
    url.set_path(&path);
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

/// Split one Relay base URL into its origin and trailing-slash-free base path.
pub fn relay_endpoint(relay: &str) -> Result<(String, String), String> {
    let normalized = normalize_relay_url(relay)?;
    let url = reqwest::Url::parse(&normalized)
        .map_err(|_| "liveshare relayUrl must be an absolute URL".to_owned())?;
    let origin = url.origin().unicode_serialization();
    Ok((origin, url.path().trim_end_matches('/').to_owned()))
}

/// Progress of one reconnect sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetryBackoff {
    /// Delay to wait before the next attempt.
    pub delay_ms: u64,
    /// Attempts since the last stable connection.
    pub attempt: u64,
}

/// Schedule of a connection that has not yet proven itself stable.
pub const INITIAL_RETRY_BACKOFF: RetryBackoff = RetryBackoff {
    delay_ms: 500,
    attempt: 0,
};
/// Ceiling for the doubling delay: a failing peer is retried, never hammered.
pub const RETRY_BACKOFF_MAX_MS: u64 = 10_000;
/// A connection that stays up this long is healthy, so the next failure starts over.
pub const RETRY_STABLE_MS: u64 = 30_000;

/// Advance the schedule after one failed attempt.
pub fn retry_backoff_next(state: RetryBackoff) -> RetryBackoff {
    RetryBackoff {
        delay_ms: (state.delay_ms * 2).min(RETRY_BACKOFF_MAX_MS),
        attempt: state.attempt + 1,
    }
}

/// Schedule for a connection that has proven itself stable.
pub fn retry_backoff_settled() -> RetryBackoff {
    INITIAL_RETRY_BACKOFF
}

/// The Relay handshake statuses that end a registration for good.
pub const RELAY_REFUSAL_STATUSES: [u16; 4] = [401, 403, 410, 426];

/// Read one handshake status as a decision about the registration it carried.
pub fn relay_refusal(status: Option<u16>) -> Option<String> {
    status
        .filter(|status| RELAY_REFUSAL_STATUSES.contains(status))
        .map(|status| format!("relay refused registration status={status}"))
}

/// Read one reported registration failure as the Relay status that decided it.
pub fn relay_refusal_status(message: &str) -> Option<u16> {
    let status = message
        .strip_prefix("relay refused registration status=")?
        .parse::<u16>()
        .ok()?;
    RELAY_REFUSAL_STATUSES.contains(&status).then_some(status)
}

fn append_query(url: &mut reqwest::Url, key: &str, value: &str) {
    url.query_pairs_mut().append_pair(key, value);
}

/// Build the WebSocket URL one share registers with.
///
/// Absent optionals stay absent rather than being sent empty; the Relay reads a missing
/// `sessionMode` as view-only and missing `allowsFork` as no forking.
pub fn registration_url(spec: &TunnelShareSpec) -> Result<reqwest::Url, String> {
    let (origin, base_path) = relay_endpoint(&spec.relay)?;
    let mut url = reqwest::Url::parse(&format!("{origin}{base_path}/__tunnel_gateway__"))
        .map_err(|_| "liveshare relayUrl must be an absolute URL".to_owned())?;
    let websocket_scheme = if url.scheme() == "https" { "wss" } else { "ws" };
    url.set_scheme(websocket_scheme)
        .map_err(|_| "liveshare relayUrl must use http or https".to_owned())?;
    append_query(&mut url, "shareId", &spec.share_id);
    append_query(&mut url, "sessionId", &spec.session_id);
    append_query(&mut url, "sessionTitle", &spec.session_title);
    append_query(&mut url, "accessMode", spec.access_mode.as_str());
    append_query(&mut url, "ownerDisplayName", &spec.owner_display_name);
    if let Some(version) = spec
        .dsh_version
        .as_deref()
        .filter(|value| !value.is_empty())
    {
        append_query(&mut url, "dshVersion", version);
    }
    if let Some(platform) = spec.platform {
        append_query(&mut url, "platform", platform.as_str());
    }
    if let Some(id) = spec
        .owner_instance_id
        .as_deref()
        .filter(|value| !value.is_empty())
    {
        append_query(&mut url, "ownerInstanceId", id);
    }
    append_query(
        &mut url,
        "protocolVersion",
        &LIVESHARE_PROTOCOL_VERSION.to_string(),
    );
    append_query(&mut url, "capabilities", &LIVESHARE_CAPABILITIES.join(","));
    if spec.allows_fork == Some(true) {
        append_query(&mut url, "allowsFork", "1");
    }
    if let Some(mode) = spec.session_mode {
        append_query(&mut url, "sessionMode", mode.as_str());
    }
    if let Some(provider) = spec
        .owner_provider_id
        .as_deref()
        .filter(|value| !value.is_empty())
    {
        append_query(&mut url, "ownerProviderId", provider);
    }
    if let Some(tenant) = spec
        .owner_tenant_id
        .as_deref()
        .filter(|value| !value.is_empty())
    {
        append_query(&mut url, "ownerTenantId", tenant);
    }
    for subject in &spec.allowed_subject_ids {
        append_query(&mut url, "allowedSubjectId", subject);
    }
    if let Some(expires_at) = spec.expires_at.as_deref().filter(|value| !value.is_empty()) {
        append_query(&mut url, "expiresAt", expires_at);
    }
    Ok(url)
}

/// Whether one value is a plain record, the only object shape wire payloads may take.
pub fn is_record(value: &Value) -> bool {
    value.as_object().is_some()
}

/// HTTP JSON response body and content type used by the owner routes.
#[derive(Clone, Debug, PartialEq)]
pub struct JsonResponse {
    pub status: u16,
    pub body: String,
    pub content_type: &'static str,
}

/// Answer one JSON payload with the content type the owner routes use.
pub fn json_response(value: &Value, status: u16) -> JsonResponse {
    JsonResponse {
        status,
        body: serde_json::to_string(value).unwrap_or_else(|_| "null".to_owned()),
        content_type: "application/json; charset=utf-8",
    }
}

/// Read one JSON request body; absent or malformed bodies are undefined-equivalent.
pub fn read_json_body(bytes: &[u8]) -> Option<Value> {
    serde_json::from_slice(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relay_url_normalization_matches_public_contract() {
        assert_eq!(
            normalize_relay_url("https://example.test/base///?x=1#top").unwrap(),
            "https://example.test/base"
        );
        assert!(normalize_relay_url("ftp://example.test").is_err());
        assert!(normalize_relay_url("https://u:p@example.test").is_err());
        assert!(normalize_relay_url("relative/path").is_err());
    }

    #[test]
    fn permanent_refusals_round_trip() {
        let message = relay_refusal(Some(426)).unwrap();
        assert_eq!(relay_refusal_status(&message), Some(426));
        assert_eq!(relay_refusal(Some(503)), None);
    }

    #[test]
    fn backoff_doubles_to_ceiling_and_settles() {
        let first = retry_backoff_next(INITIAL_RETRY_BACKOFF);
        assert_eq!(
            first,
            RetryBackoff {
                delay_ms: 1_000,
                attempt: 1
            }
        );
        let mut state = first;
        for _ in 0..20 {
            state = retry_backoff_next(state);
        }
        assert_eq!(state.delay_ms, RETRY_BACKOFF_MAX_MS);
        assert_eq!(retry_backoff_settled(), INITIAL_RETRY_BACKOFF);
    }
}
