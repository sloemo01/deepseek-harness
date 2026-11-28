//! Parent-process ownership of the private Desktop authentication handshake.

use base64::Engine;
use dsh_prelude::serde::Serialize;
use dsh_prelude::tokio::sync::OnceCell;

/// Private host authentication message. The secret is never included in errors.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename = "desktop-auth", crate = "dsh_prelude::serde")]
pub struct DesktopAuthMessage {
    pub secret: String,
}

/// One credential and one delivery operation for an owned Host process.
pub struct DesktopParentAuthentication {
    secret: String,
    delivery: OnceCell<Result<(), String>>,
}

impl Default for DesktopParentAuthentication {
    fn default() -> Self {
        Self::new()
    }
}

impl DesktopParentAuthentication {
    pub fn new() -> Self {
        let mut bytes = [0_u8; 32];
        // `uuid` uses a CSPRNG; concatenating two v4 UUIDs provides exactly 32 bytes.
        let a = dsh_prelude::uuid::Uuid::new_v4();
        let b = dsh_prelude::uuid::Uuid::new_v4();
        bytes[..16].copy_from_slice(a.as_bytes());
        bytes[16..].copy_from_slice(b.as_bytes());
        Self {
            secret: base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes),
            delivery: OnceCell::new(),
        }
    }

    pub fn message(&self) -> DesktopAuthMessage {
        DesktopAuthMessage {
            secret: self.secret.clone(),
        }
    }

    /// Record the result of one credential handoff. The host transport remains owned by
    /// the caller so IPC errors can be stripped of any message payload before reaching this type.
    pub async fn record_delivery(&self, result: Result<(), ()>) -> Result<(), String> {
        self.delivery
            .get_or_init(|| async {
                result.map_err(|()| "dsh desktop host authentication handoff failed".to_string())
            })
            .await
            .clone()
    }

    /// Return the main-process cookie only after a successful handoff.
    pub async fn ready_cookie(&self) -> Result<String, String> {
        match self.delivery.get() {
            None => Err("dsh desktop host became ready before the authentication handoff".into()),
            Some(Err(error)) => Err(error.clone()),
            Some(Ok(())) => Ok(format!("dsh-desktop-session={}", self.secret)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[dsh_prelude::tokio::test]
    async fn cookie_requires_successful_delivery() {
        let auth = DesktopParentAuthentication::new();
        assert!(
            auth.ready_cookie()
                .await
                .unwrap_err()
                .contains("became ready")
        );
        assert!(auth.record_delivery(Ok(())).await.is_ok());
        assert!(
            auth.ready_cookie()
                .await
                .unwrap()
                .starts_with("dsh-desktop-session=")
        );
        assert!(auth.record_delivery(Err(())).await.is_ok());
    }
}
