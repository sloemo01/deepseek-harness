//! Native account commands and Gateway state stream; credentials never leave the shell.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use dsh_account_deepseek_account::units::u010a::{
    AccountClientMetadata, AccountLinks, AccountStatus, AccountUpdate, AccountView,
    SignInAttemptView,
};
use dsh_api_gateway::units::u001::protocol::{
    REMOTE_STREAM_MUX_PATH, RemoteStreamClientMessage, RemoteStreamServerMessage,
    parse_remote_stream_server_message, remote_stream_client_message_to_value,
};
use dsh_prelude::{
    anyhow::{Result, anyhow, bail, ensure},
    async_trait,
    serde_json::{Value, json},
};

/// Authenticated unary caller shared with native onboarding.
#[async_trait]
pub trait AccountInvoke: Send + Sync {
    async fn invoke(&self, namespace: &str, method: &str, args: Value) -> Result<Value>;
}

fn validate_browser_destination(value: &str) -> Result<()> {
    let url = url::Url::parse(value)
        .map_err(|_| anyhow!("desktop account: invalid browser destination"))?;
    let hostname = url.host_str().unwrap_or("");
    let loopback = matches!(hostname, "localhost" | "127.0.0.1" | "::1" | "[::1]");
    ensure!(
        url.username().is_empty()
            && url.password().is_none()
            && (url.scheme() == "https" || (loopback && url.scheme() == "http")),
        "desktop account: invalid browser destination"
    );
    Ok(())
}

fn optional_string<'a>(
    object: &'a dsh_prelude::serde_json::Map<String, Value>,
    key: &str,
) -> Result<Option<&'a str>> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value)),
        Some(_) => Err(anyhow!("desktop account: invalid attempt")),
    }
}

/// Decode the UI-safe state received across HTTP or WebSocket with exact field validation.
pub fn account_view(value: &Value) -> Result<AccountView> {
    let object = value
        .as_object()
        .ok_or_else(|| anyhow!("desktop account: invalid state"))?;
    if !object.contains_key("status") || !object.contains_key("attempt") {
        bail!("desktop account: invalid state");
    }
    let status = match object.get("status").and_then(Value::as_str) {
        Some("signed-out") => AccountStatus::SignedOut,
        Some("credential-stored") => AccountStatus::CredentialStored,
        _ => bail!("desktop account: invalid state"),
    };
    let links_object = object
        .get("links")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow!("desktop account: invalid platform links"))?;
    let usage_url = links_object
        .get("usageUrl")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("desktop account: invalid platform links"))?;
    let top_up_url = links_object
        .get("topUpUrl")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("desktop account: invalid platform links"))?;
    validate_browser_destination(usage_url)?;
    validate_browser_destination(top_up_url)?;
    let attempt = match object.get("attempt") {
        Some(Value::Null) => None,
        Some(Value::Object(attempt_object)) => {
            let id = attempt_object
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("desktop account: invalid attempt"))?;
            let phase_text = attempt_object
                .get("phase")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("desktop account: invalid attempt"))?;
            let phase = serde_plain_enum(phase_text)
                .ok_or_else(|| anyhow!("desktop account: invalid attempt"))?;
            let authorize_url = optional_string(attempt_object, "authorizeUrl")?;
            if let Some(url) = authorize_url {
                validate_browser_destination(url)?;
            }
            let expires_at = match attempt_object.get("expiresAt") {
                None | Some(Value::Null) => None,
                Some(Value::Number(number)) => number.as_u64(),
                Some(_) => None,
            };
            if attempt_object.contains_key("expiresAt") && expires_at.is_none() {
                bail!("desktop account: invalid attempt");
            }
            let error_code = match optional_string(attempt_object, "errorCode")? {
                None => None,
                Some(value) => Some(
                    sign_in_error_code(value)
                        .ok_or_else(|| anyhow!("desktop account: invalid attempt"))?,
                ),
            };
            Some(SignInAttemptView {
                id: id.into(),
                phase,
                authorize_url: authorize_url.map(str::to_owned),
                expires_at,
                error_code,
            })
        }
        _ => bail!("desktop account: invalid attempt"),
    };
    Ok(AccountView {
        status,
        links: AccountLinks {
            usage_url: usage_url.into(),
            top_up_url: top_up_url.into(),
        },
        attempt,
    })
}

fn serde_plain_enum(
    value: &str,
) -> Option<dsh_account_deepseek_account::units::u010a::SignInAttemptPhase> {
    use dsh_account_deepseek_account::units::u010a::SignInAttemptPhase::*;
    Some(match value {
        "initializing" => Initializing,
        "waiting-browser" => WaitingBrowser,
        "exchanging" => Exchanging,
        "committing" => Committing,
        "succeeded" => Succeeded,
        "cancelled" => Cancelled,
        "expired" => Expired,
        "failed" => Failed,
        _ => return None,
    })
}

fn sign_in_error_code(
    value: &str,
) -> Option<dsh_account_deepseek_account::units::u010a::SignInErrorCode> {
    use dsh_account_deepseek_account::units::u010a::SignInErrorCode::*;
    Some(match value {
        "no-response" => NoResponse,
        "network" => Network,
        "protocol" => Protocol,
        "expired" => Expired,
        "storage" => Storage,
        _ => return None,
    })
}

/// One mux WebSocket owned by a watcher connection attempt.
#[async_trait]
pub trait AccountWebSocket: Send {
    async fn send_text(&mut self, text: String) -> Result<()>;
    /// `None` is transport close/error. The implementation owns max-payload enforcement.
    async fn recv_text(&mut self) -> Option<String>;
    async fn close(&mut self);
}

/// Transport seam. Production integration connects with `cookie` and `origin`
/// headers and a 65,536-byte maximum payload through the host WebSocket stack.
#[async_trait]
pub trait AccountWebSocketFactory: Send + Sync {
    async fn connect(
        &self,
        url: &str,
        cookie: &str,
        origin: &str,
    ) -> Result<Box<dyn AccountWebSocket>>;
}

pub struct AccountWatchSubscription {
    closed: Arc<AtomicBool>,
}

impl Drop for AccountWatchSubscription {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::SeqCst);
    }
}

/// Native account operations and explicitly owned stream lifetime.
pub struct DesktopAccountBackend {
    origin: String,
    invoke: Arc<dyn AccountInvoke>,
    cookie: String,
    sockets: Arc<dyn AccountWebSocketFactory>,
}

/// Connect native account operations to the standard authenticated Web backend.
pub fn desktop_account_backend(
    origin: String,
    invoke: Arc<dyn AccountInvoke>,
    cookie: String,
    sockets: Arc<dyn AccountWebSocketFactory>,
) -> Result<DesktopAccountBackend> {
    DesktopAccountBackend::new(origin, invoke, cookie, sockets)
}

impl DesktopAccountBackend {
    pub fn new(
        origin: String,
        invoke: Arc<dyn AccountInvoke>,
        cookie: String,
        sockets: Arc<dyn AccountWebSocketFactory>,
    ) -> Result<Self> {
        // Validate eagerly exactly where call construction relies on origin parsing.
        url::Url::parse(&origin)?;
        Ok(Self {
            origin,
            invoke,
            cookie,
            sockets,
        })
    }

    async fn call(&self, method: &str, args: Value) -> Result<AccountView> {
        account_view(&self.invoke.invoke("account", method, args).await?)
    }

    pub async fn state(&self) -> Result<AccountView> {
        self.call("getState", json!({})).await
    }

    pub async fn start(&self, client: AccountClientMetadata) -> Result<AccountView> {
        let callback_origin = url::Url::parse(&self.origin)?
            .origin()
            .ascii_serialization();
        self.call(
            "startSignIn",
            json!({
                "client": client,
                "callbackOrigin": callback_origin,
                "loginSource": "desktop",
            }),
        )
        .await
    }

    pub async fn cancel(&self, attempt_id: &str) -> Result<AccountView> {
        self.call("cancelSignIn", json!({ "attemptId": attempt_id }))
            .await
    }

    pub async fn sign_out(&self, client: AccountClientMetadata) -> Result<AccountView> {
        self.call("signOut", json!({ "client": client })).await
    }

    /// Watch account, live-expiry and analytics-policy streams. Dropping the
    /// subscription closes ownership; reconnects occur once per second after failure.
    pub fn watch(
        &self,
        listener: Arc<dyn Fn(AccountView) + Send + Sync>,
        failed: Arc<dyn Fn() + Send + Sync>,
        expired: Arc<dyn Fn() + Send + Sync>,
        analytics_enabled_changed: Option<Arc<dyn Fn(bool) + Send + Sync>>,
    ) -> AccountWatchSubscription {
        let closed = Arc::new(AtomicBool::new(false));
        let task_closed = Arc::clone(&closed);
        let origin = self.origin.clone();
        let cookie = self.cookie.clone();
        let sockets = Arc::clone(&self.sockets);
        dsh_prelude::tokio::spawn(async move {
            while !task_closed.load(Ordering::SeqCst) {
                let stream_id = dsh_prelude::uuid::Uuid::new_v4().to_string();
                let expiry_stream_id = dsh_prelude::uuid::Uuid::new_v4().to_string();
                let analytics_stream_id = dsh_prelude::uuid::Uuid::new_v4().to_string();
                let mut url = match url::Url::parse(&origin)
                    .and_then(|base| base.join(REMOTE_STREAM_MUX_PATH))
                {
                    Ok(url) => url,
                    Err(_) => return,
                };
                let scheme = if url.scheme() == "https" { "wss" } else { "ws" };
                let _ = url.set_scheme(scheme);
                let mut socket = match sockets.connect(url.as_str(), &cookie, &origin).await {
                    Ok(socket) => socket,
                    Err(_) => {
                        if let Some(callback) = &analytics_enabled_changed {
                            callback(false);
                        }
                        failed();
                        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                        continue;
                    }
                };
                for (id, endpoint) in [
                    (&analytics_stream_id, "productAnalytics/watchPolicy"),
                    (&expiry_stream_id, "account/watchExpiry"),
                    (&stream_id, "account/watch"),
                ] {
                    if analytics_enabled_changed.is_none()
                        && endpoint == "productAnalytics/watchPolicy"
                    {
                        continue;
                    }
                    let frame =
                        remote_stream_client_message_to_value(&RemoteStreamClientMessage::Open {
                            stream_id: id.clone(),
                            endpoint: endpoint.into(),
                            payload: json!({ "args": {} }),
                        });
                    if socket.send_text(frame.to_string()).await.is_err() {
                        break;
                    }
                }
                let mut reopen = false;
                while !task_closed.load(Ordering::SeqCst) {
                    let Some(text) = socket.recv_text().await else {
                        reopen = true;
                        break;
                    };
                    let valid = process_stream_frame(
                        &text,
                        &stream_id,
                        &expiry_stream_id,
                        &analytics_stream_id,
                        &listener,
                        &expired,
                        analytics_enabled_changed.as_deref(),
                    );
                    if !valid {
                        socket.close().await;
                        reopen = true;
                        break;
                    }
                    // A terminal frame for the account stream closes and retries the mux.
                    if terminal_account_frame(&text, &stream_id) {
                        socket.close().await;
                        reopen = true;
                        break;
                    }
                }
                socket.close().await;
                if reopen && !task_closed.load(Ordering::SeqCst) {
                    if let Some(callback) = &analytics_enabled_changed {
                        callback(false);
                    }
                    failed();
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                }
            }
        });
        AccountWatchSubscription { closed }
    }
}

fn process_stream_frame(
    text: &str,
    stream_id: &str,
    expiry_stream_id: &str,
    analytics_stream_id: &str,
    listener: &Arc<dyn Fn(AccountView) + Send + Sync>,
    expired: &Arc<dyn Fn() + Send + Sync>,
    analytics_enabled_changed: Option<&(dyn Fn(bool) + Send + Sync)>,
) -> bool {
    let Ok(frame) = parse_remote_stream_server_message(text) else {
        return false;
    };
    match frame {
        RemoteStreamServerMessage::Item {
            stream_id: id,
            value,
            ..
        } if id == analytics_stream_id => {
            if let Some(callback) = analytics_enabled_changed {
                callback(value.as_ref().and_then(Value::as_bool).unwrap_or(false));
            }
            true
        }
        RemoteStreamServerMessage::Item {
            stream_id: id,
            value,
            ..
        } if id == expiry_stream_id => {
            if value.as_ref().and_then(Value::as_str) == Some("session-expired") {
                expired();
                true
            } else {
                false
            }
        }
        RemoteStreamServerMessage::Item {
            stream_id: id,
            value: Some(value),
            ..
        } if id == stream_id => {
            let Ok(update) = dsh_prelude::serde_json::from_value::<AccountUpdate>(value) else {
                return false;
            };
            let state = match update {
                AccountUpdate::Snapshot { state } | AccountUpdate::CredentialsChanged { state } => {
                    state
                }
            };
            match account_view(&dsh_prelude::serde_json::to_value(&state).unwrap_or(Value::Null)) {
                Ok(state) => {
                    listener(state);
                    true
                }
                Err(_) => false,
            }
        }
        RemoteStreamServerMessage::End { stream_id: id }
        | RemoteStreamServerMessage::Error { stream_id: id, .. }
            if id == analytics_stream_id =>
        {
            if let Some(callback) = analytics_enabled_changed {
                callback(false);
            }
            true
        }
        RemoteStreamServerMessage::End { stream_id: id }
        | RemoteStreamServerMessage::Error { stream_id: id, .. } => id == stream_id,
        _ => false,
    }
}

fn terminal_account_frame(text: &str, stream_id: &str) -> bool {
    matches!(
        parse_remote_stream_server_message(text),
        Ok(RemoteStreamServerMessage::End { stream_id: id } | RemoteStreamServerMessage::Error { stream_id: id, .. }) if id == stream_id
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_account_projection_and_browser_destinations() {
        let value = json!({
            "status": "signed-out",
            "links": { "usageUrl": "https://example.com/usage", "topUpUrl": "https://example.com/topup" },
            "attempt": null,
        });
        let view = account_view(&value).unwrap();
        assert_eq!(view.status, AccountStatus::SignedOut);
        assert!(account_view(&json!({
            "status":"signed-out",
            "links":{"usageUrl":"https://user:pass@example.com/","topUpUrl":"https://example.com/"},
            "attempt":null
        })).is_err());
        assert!(
            account_view(&json!({
                "status":"signed-out",
                "links":{"usageUrl":"http://example.com/","topUpUrl":"https://example.com/"},
                "attempt":null
            }))
            .is_err()
        );
        assert!(
            account_view(&json!({
                "status":"signed-out",
                "links":{"usageUrl":"http://127.0.0.1:3000/","topUpUrl":"https://example.com/"},
                "attempt":null
            }))
            .is_ok()
        );
    }
}
