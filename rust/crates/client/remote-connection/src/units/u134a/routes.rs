//! Anonymous login and pairing route behavior independent of the HTTP server adapter.

use serde_json::Value;

use super::pairing::{PairingPoll, PairingRequests};
use super::types::PairingCredential;

pub const MAX_PAIRING_BODY_BYTES: usize = 1024;
pub const MAX_LOGIN_TOKEN_BYTES: usize = 43;

/// Whether exactly one login parameter selects QR exchange without a Token query.
pub fn is_qr_login(query: &str) -> bool {
    let mut qr = 0usize;
    let mut token = false;
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if key == "login" && value == "qr" {
            qr += 1;
        }
        if key == "token" {
            token = true;
        }
    }
    qr == 1 && !token
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairingOperation {
    Request,
    Status,
    Cancel,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PairingRouteOutput {
    pub status: u16,
    pub body: Value,
    pub set_cookie: Option<String>,
}

/// Shared request route semantics after content-type/body validation.
pub fn handle_pairing_operation(
    operation: PairingOperation,
    requests: &mut PairingRequests,
    body: &str,
    authority: &str,
    source_ip: Option<String>,
    issue_cookie: impl FnOnce() -> Option<String>,
) -> PairingRouteOutput {
    if body.len() > MAX_PAIRING_BODY_BYTES {
        return PairingRouteOutput {
            status: 413,
            body: serde_json::json!({"status":"invalid"}),
            set_cookie: None,
        };
    }
    let Ok(value) = serde_json::from_str::<Value>(body) else {
        return PairingRouteOutput {
            status: 400,
            body: serde_json::json!({"status":"invalid"}),
            set_cookie: None,
        };
    };
    match operation {
        PairingOperation::Request => {
            let Some(id) = value.get("id").and_then(|v| v.as_str()) else {
                return invalid();
            };
            let Some(secret) = value.get("secret").and_then(|v| v.as_str()) else {
                return invalid();
            };
            if secret.len() != 43
                || !secret
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            {
                return invalid();
            }
            match requests.create(
                authority,
                source_ip,
                PairingCredential {
                    id: id.to_owned(),
                    secret: secret.to_owned(),
                },
            ) {
                Some(ticket) => PairingRouteOutput {
                    status: 200,
                    body: serde_json::to_value(ticket).unwrap_or_default(),
                    set_cookie: None,
                },
                None => unavailable(),
            }
        }
        PairingOperation::Status | PairingOperation::Cancel => {
            let Some(id) = value.get("id").and_then(|v| v.as_str()) else {
                return invalid();
            };
            let Some(secret) = value.get("secret").and_then(|v| v.as_str()) else {
                return invalid();
            };
            let poll = requests.poll(
                id,
                secret,
                authority,
                operation == PairingOperation::Cancel,
                issue_cookie,
            );
            let (status, body, cookie) = match poll {
                PairingPoll::Pending => (200, serde_json::json!({"status":"pending"}), None),
                PairingPoll::Denied => (200, serde_json::json!({"status":"denied"}), None),
                PairingPoll::Cancelled => (200, serde_json::json!({"status":"cancelled"}), None),
                PairingPoll::Expired => (200, serde_json::json!({"status":"expired"}), None),
                PairingPoll::SlowDown => (200, serde_json::json!({"status":"slow-down"}), None),
                PairingPoll::Unavailable => {
                    (503, serde_json::json!({"status":"unavailable"}), None)
                }
                PairingPoll::Completed(cookie) => {
                    (204, serde_json::json!({"status":"completed"}), Some(cookie))
                }
            };
            PairingRouteOutput {
                status,
                body,
                set_cookie: cookie,
            }
        }
    }
}

fn invalid() -> PairingRouteOutput {
    PairingRouteOutput {
        status: 400,
        body: serde_json::json!({"status":"invalid"}),
        set_cookie: None,
    }
}
fn unavailable() -> PairingRouteOutput {
    PairingRouteOutput {
        status: 503,
        body: serde_json::json!({"status":"unavailable"}),
        set_cookie: None,
    }
}
