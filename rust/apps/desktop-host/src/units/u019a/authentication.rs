//! Private Desktop parent-channel credential receipt.

use dsh_prelude::serde_json::Value;

/// Normal parent termination before or after private credential delivery.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopAuthenticationEndKind {
    Shutdown,
    Disconnected,
}

impl DesktopAuthenticationEndKind {
    pub fn message(self) -> &'static str {
        match self {
            Self::Shutdown => "Desktop authentication cancelled by shutdown",
            Self::Disconnected => "Desktop authentication channel disconnected",
        }
    }
}

/// Terminal authentication receiver state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DesktopAuthenticationOutcome {
    Secret(String),
    End(DesktopAuthenticationEndKind),
    Invalid(&'static str),
    Duplicate,
    Disposed,
}

/// Validate the exact private credential envelope and base64url shape.
pub fn validate_desktop_auth_message(message: &Value) -> Result<String, &'static str> {
    let Some(object) = message.as_object() else {
        return Err("Desktop authentication message is invalid");
    };
    if object.len() != 2
        || object.get("type").and_then(Value::as_str) != Some("desktop-auth")
        || !object.contains_key("secret")
    {
        return Err("Desktop authentication message is invalid");
    }
    let Some(secret) = object.get("secret").and_then(Value::as_str) else {
        return Err("Desktop authentication message is invalid");
    };
    if !is_valid_base64url_secret(secret) {
        return Err("Desktop authentication message is invalid");
    }
    Ok(secret.to_owned())
}

/// Node accepts exactly 43 unpadded base64url characters carrying 32 bytes.
pub fn is_valid_base64url_secret(secret: &str) -> bool {
    if secret.len() != 43
        || !secret
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return false;
    }
    decode_base64url(secret).is_some_and(|decoded| decoded.len() == 32)
}

fn base64url_value(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'-' => Some(62),
        b'_' => Some(63),
        _ => None,
    }
}

/// Decode unpadded base64url; malformed lengths are rejected.
pub fn decode_base64url(text: &str) -> Option<Vec<u8>> {
    if text.len() % 4 == 1 {
        return None;
    }
    let mut output = Vec::with_capacity(text.len() * 3 / 4 + 2);
    let mut accumulator = 0u32;
    let mut bits = 0u8;
    for byte in text.bytes() {
        accumulator = (accumulator << 6) | u32::from(base64url_value(byte)?);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            output.push((accumulator >> bits) as u8);
        }
    }
    Some(output)
}

/// Stateful receiver mirroring the TypeScript IPC listener. Unrelated messages
/// are ignored; shutdown/disconnect end normally; malformed or repeated
/// credentials are permanent failures.
#[derive(Clone, Debug, Default)]
pub struct DesktopSecretReceiver {
    outcome: Option<DesktopAuthenticationOutcome>,
    connected: bool,
}

impl DesktopSecretReceiver {
    pub fn new(connected: bool) -> Self {
        let mut receiver = Self {
            outcome: None,
            connected,
        };
        if !connected {
            receiver.disconnect();
        }
        receiver
    }

    pub fn is_finished(&self) -> bool {
        self.outcome.is_some()
    }

    pub fn outcome(&self) -> Option<&DesktopAuthenticationOutcome> {
        self.outcome.as_ref()
    }

    fn end(&mut self, outcome: DesktopAuthenticationOutcome) {
        if self.outcome.is_none() {
            self.outcome = Some(outcome);
        }
    }

    pub fn disconnect(&mut self) {
        self.connected = false;
        self.end(DesktopAuthenticationOutcome::End(
            DesktopAuthenticationEndKind::Disconnected,
        ));
    }

    pub fn dispose(&mut self) {
        self.end(DesktopAuthenticationOutcome::Disposed);
    }

    /// Process one private parent message. Returns the outcome only on the
    /// state transition, matching promise settlement semantics.
    pub fn on_message(&mut self, message: &Value) -> Option<DesktopAuthenticationOutcome> {
        if self.is_finished() {
            return None;
        }
        let Some(message_type) = message.get("type").and_then(Value::as_str) else {
            return None;
        };
        match message_type {
            "shutdown" => self.end(DesktopAuthenticationOutcome::End(
                DesktopAuthenticationEndKind::Shutdown,
            )),
            "desktop-auth" => {
                if matches!(self.outcome, Some(DesktopAuthenticationOutcome::Secret(_))) {
                    self.end(DesktopAuthenticationOutcome::Duplicate);
                } else {
                    match validate_desktop_auth_message(message) {
                        Ok(secret) => self.end(DesktopAuthenticationOutcome::Secret(secret)),
                        Err(reason) => self.end(DesktopAuthenticationOutcome::Invalid(reason)),
                    }
                }
            }
            _ => return None,
        }
        self.outcome.clone()
    }
}

/// Enforce duplicate delivery even after a successful first credential. This
/// is a separate method because the state machine above intentionally finishes
/// on success, while the IPC owner continues to listen until disposal.
pub fn validate_no_duplicate(received: bool) -> Result<(), &'static str> {
    if received {
        Err("Desktop authentication credential already received")
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use dsh_prelude::serde_json::json;

    use super::*;

    #[test]
    fn valid_secret_round_trips_base64url() {
        let secret = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        assert!(is_valid_base64url_secret(secret));
    }

    #[test]
    fn malformed_envelope_is_rejected() {
        let error = validate_desktop_auth_message(
            &json!({"type":"desktop-auth","secret":"bad","extra":true}),
        )
        .unwrap_err();
        assert_eq!(error, "Desktop authentication message is invalid");
    }

    #[test]
    fn shutdown_is_normal_end() {
        let mut receiver = DesktopSecretReceiver::new(true);
        let outcome = receiver.on_message(&json!({"type":"shutdown"})).unwrap();
        assert_eq!(
            outcome,
            DesktopAuthenticationOutcome::End(DesktopAuthenticationEndKind::Shutdown)
        );
    }
}
