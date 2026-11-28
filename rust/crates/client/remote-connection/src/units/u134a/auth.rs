//! Persistent Remote browser credentials signed with HMAC-SHA256.

use std::time::{SystemTime, UNIX_EPOCH};

use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

use super::base64::{decode_base64_url, encode_base64_url};

type HmacSha256 = Hmac<Sha256>;
const VERSION: u8 = 1;
const SECRET_BYTES: usize = 32;
const DAY_MS: u64 = 86_400_000;
const MAX_DATE_MS: u64 = 8_640_000_000_000_000;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn cookie_name(authority: &str) -> String {
    format!(
        "dsh-remote-{}",
        encode_base64_url(&Sha256::digest(authority.as_bytes()))
    )
}

fn authority(host: Option<&str>, secure: bool) -> Option<String> {
    let host = host?;
    if host.is_empty()
        || host
            .bytes()
            .any(|b| b.is_ascii_whitespace() || matches!(b, b'/' | b'\\' | b'?' | b'#' | b'@'))
    {
        return None;
    }
    Some(format!(
        "{}//{}",
        if secure { "https:" } else { "http:" },
        host.to_ascii_lowercase()
    ))
}

fn cookie_value(header: &str, name: &str) -> Option<String> {
    let mut found = None;
    for part in header.split(';') {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        if key.trim() != name {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(value.trim().to_owned());
    }
    found
}

/// Durable signing key and fixed cookie lifetime. The signing key bytes are supplied by the
/// native credential provider; creation/atomic persistence belongs to that provider adapter.
pub struct RemoteBrowserAuth {
    secret: [u8; SECRET_BYTES],
    lifetime_ms: u64,
}

impl RemoteBrowserAuth {
    pub fn new(secret: Vec<u8>, cookie_max_age_days: u64) -> Result<Self, String> {
        let lifetime_ms = cookie_max_age_days
            .checked_mul(DAY_MS)
            .ok_or("remote authentication lifetime overflow")?;
        if lifetime_ms == 0 || now_ms() + lifetime_ms > MAX_DATE_MS {
            return Err("Remote cookieMaxAgeDays must be positive whole days within the supported timestamp range".into());
        }
        let secret: [u8; SECRET_BYTES] = secret.try_into().map_err(|_| {
            "Remote browser-session credentials contain an invalid signing key".to_owned()
        })?;
        Ok(Self {
            secret,
            lifetime_ms,
        })
    }

    pub fn generate_secret() -> Vec<u8> {
        rand::random::<[u8; SECRET_BYTES]>().to_vec()
    }

    /// Sign a Remote browser credential after invitation/approval validation.
    pub fn create_session_cookie(&self, host: Option<&str>, secure: bool) -> Option<String> {
        let authority = authority(host, secure)?;
        let issued_at = now_ms();
        let expires_at = issued_at + self.lifetime_ms;
        let body = encode_base64_url(
            serde_json::json!({
                "version": VERSION,
                "authority": authority,
                "issuedAt": issued_at,
                "expiresAt": expires_at,
            })
            .to_string()
            .as_bytes(),
        );
        let signed = format!("v{VERSION}.{body}");
        let mut mac =
            HmacSha256::new_from_slice(&self.secret).expect("HMAC accepts arbitrary key lengths");
        mac.update(signed.as_bytes());
        let signature = encode_base64_url(&mac.finalize().into_bytes());
        let cookie = format!(
            "{}={}.{}; Max-Age={}; Path=/; Expires={}; HttpOnly; SameSite=Strict",
            cookie_name(&authority),
            signed,
            signature,
            self.lifetime_ms / 1000,
            chrono::DateTime::from_timestamp_millis(expires_at as i64)?
                .format("%a, %d %b %Y %H:%M:%S GMT")
        );
        Some(if secure {
            format!("{cookie}; Secure")
        } else {
            cookie
        })
    }

    /// Verify one unambiguous, authentic, unexpired credential for this listener authority.
    pub fn is_authenticated(
        &self,
        host: Option<&str>,
        cookie_header: Option<&str>,
        secure: bool,
    ) -> bool {
        let Some(authority) = authority(host, secure) else {
            return false;
        };
        let Some(value) =
            cookie_header.and_then(|header| cookie_value(header, &cookie_name(&authority)))
        else {
            return false;
        };
        let parts: Vec<&str> = value.split('.').collect();
        if parts.len() != 3 || parts[0] != format!("v{VERSION}") {
            return false;
        }
        let Some(supplied) = decode_base64_url(parts[2]) else {
            return false;
        };
        let mut mac =
            HmacSha256::new_from_slice(&self.secret).expect("HMAC accepts arbitrary key lengths");
        mac.update(format!("{}.{}", parts[0], parts[1]).as_bytes());
        let expected = mac.finalize().into_bytes();
        if supplied != expected.as_slice() {
            return false;
        }
        let Some(bytes) = decode_base64_url(parts[1]) else {
            return false;
        };
        let Ok(payload) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return false;
        };
        if payload.get("version").and_then(|v| v.as_u64()) != Some(VERSION as u64)
            || payload.get("authority").and_then(|v| v.as_str()) != Some(authority.as_str())
        {
            return false;
        }
        let Some(issued_at) = payload.get("issuedAt").and_then(|v| v.as_u64()) else {
            return false;
        };
        let Some(expires_at) = payload.get("expiresAt").and_then(|v| v.as_u64()) else {
            return false;
        };
        let now = now_ms();
        issued_at <= now
            && expires_at > now
            && expires_at > issued_at
            && expires_at - issued_at <= self.lifetime_ms
    }
}
