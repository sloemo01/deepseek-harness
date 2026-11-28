//! Native welcome operations using the shared Web authentication and RPC APIs.
//!
//! HTTP/WebSocket carriers are injected; envelope validation, credential-reference discovery,
//! preference parsing, batching, secret-free failure behavior, and browser-destination policy are
//! implemented here exactly as in `apps/desktop/src/welcome-backend.ts`.

use std::{collections::HashMap, sync::Arc, time::Duration};

use dsh_prelude::{
    async_trait,
    serde::{Deserialize, Serialize},
    serde_json::{Value, json},
    uuid::Uuid,
};
use url::Url;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum ThemePreference {
    Light,
    Dark,
    System,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WelcomeState {
    pub logged_in: bool,
    pub has_api_key: bool,
    pub writable: bool,
    pub locale_preference: Option<String>,
    pub theme_preference: ThemePreference,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WelcomeSaveResult {
    pub ok: bool,
}

#[derive(Clone, Debug)]
pub struct HostHttpResponse {
    pub status: u16,
    pub body: Value,
}

/// Authenticated unary HTTP carrier. Implementations must use POST, explicit `Cookie`,
/// `content-type: application/json`, redirect:error, no cookie jar, and caller cancellation.
#[async_trait]
pub trait WelcomeHttpTransport: Send + Sync {
    async fn post(
        &self,
        url: &str,
        cookie: &str,
        body: &str,
        timeout: Option<Duration>,
    ) -> Result<HostHttpResponse, String>;
}

struct HostRpc<T> {
    origin: String,
    cookie: String,
    transport: Arc<T>,
}

impl<T: WelcomeHttpTransport> HostRpc<T> {
    async fn invoke(
        &self,
        namespace: &str,
        method: &str,
        args: Value,
        timeout: Option<Duration>,
    ) -> Result<Value, String> {
        let rpc_id = Uuid::new_v4().to_string();
        let method_name = format!("{namespace}/{method}");
        let url = Url::parse(&self.origin)
            .and_then(|origin| origin.join(&format!("/api/{method_name}")))
            .map_err(|_| "desktop welcome: Web request failed".to_string())?
            .to_string();
        let body = json!({
            "type": "client-request",
            "rpcId": rpc_id,
            "method": method_name,
            "payload": {"args": args},
        })
        .to_string();
        let response = self
            .transport
            .post(&url, &self.cookie, &body, timeout)
            .await
            .map_err(|_| "desktop welcome: Web request failed".to_string())?;
        if !(200..300).contains(&response.status) {
            return Err("desktop welcome: Web request failed".to_string());
        }
        let envelope = response.body;
        let valid = envelope.get("type") == Some(&json!("server-response"))
            && envelope.get("rpcId") == Some(&json!(rpc_id))
            && envelope.get("result").and_then(Value::as_object).is_some()
            && envelope.get("result").and_then(|result| result.get("ok")) == Some(&json!(true));
        if !valid {
            return Err("desktop welcome: Web RPC failed".to_string());
        }
        Ok(envelope["result"]
            .get("value")
            .cloned()
            .unwrap_or(Value::Null))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AccountStatus {
    SignedOut,
    CredentialStored,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountLinks {
    pub usage_url: String,
    pub top_up_url: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AccountView {
    pub status: AccountStatus,
    pub links: AccountLinks,
    /// Attempt data is retained as validated JSON because attempt phases are owned by the
    /// account backend lane. Shape and destination validation occur before it reaches UI.
    pub attempt: Value,
}

fn validate_browser_destination(value: &str) -> Result<(), String> {
    let url = Url::parse(value)
        .map_err(|_| "desktop account: invalid browser destination".to_string())?;
    let loopback = matches!(
        url.host_str(),
        Some("localhost" | "127.0.0.1" | "::1" | "[::1]")
    );
    if !url.username().is_empty()
        || url.password().is_some()
        || !(url.scheme() == "https" || (loopback && url.scheme() == "http"))
    {
        return Err("desktop account: invalid browser destination".to_string());
    }
    Ok(())
}

/// Decode the UI-safe account state received across RPC. This is the narrow cross-lane facade
/// for `account-backend.ts`; its stream lifecycle remains an integration obligation.
pub fn account_view(value: &Value) -> Result<AccountView, String> {
    let status = match value.get("status").and_then(Value::as_str) {
        Some("signed-out") => AccountStatus::SignedOut,
        Some("credential-stored") => AccountStatus::CredentialStored,
        _ => return Err("desktop account: invalid state".to_string()),
    };
    if !value
        .as_object()
        .is_some_and(|object| object.contains_key("attempt"))
    {
        return Err("desktop account: invalid state".to_string());
    }
    let links = value
        .get("links")
        .and_then(Value::as_object)
        .ok_or_else(|| "desktop account: invalid platform links".to_string())?;
    let usage_url = links
        .get("usageUrl")
        .and_then(Value::as_str)
        .ok_or_else(|| "desktop account: invalid platform links".to_string())?
        .to_string();
    let top_up_url = links
        .get("topUpUrl")
        .and_then(Value::as_str)
        .ok_or_else(|| "desktop account: invalid platform links".to_string())?
        .to_string();
    validate_browser_destination(&usage_url)?;
    validate_browser_destination(&top_up_url)?;
    let attempt = value.get("attempt").cloned().unwrap_or(Value::Null);
    if !attempt.is_null() {
        let object = attempt
            .as_object()
            .ok_or_else(|| "desktop account: invalid attempt".to_string())?;
        let valid_phase = matches!(
            object.get("phase").and_then(Value::as_str),
            Some(
                "initializing"
                    | "waiting-browser"
                    | "exchanging"
                    | "committing"
                    | "succeeded"
                    | "cancelled"
                    | "expired"
                    | "failed"
            )
        );
        if !object.get("id").is_some_and(Value::is_string) || !valid_phase {
            return Err("desktop account: invalid attempt".to_string());
        }
        if let Some(url) = object.get("authorizeUrl") {
            let url = url
                .as_str()
                .ok_or_else(|| "desktop account: invalid attempt".to_string())?;
            validate_browser_destination(url)?;
        }
        if let Some(expires) = object.get("expiresAt") {
            if !expires.is_number() {
                return Err("desktop account: invalid attempt".to_string());
            }
        }
        if let Some(code) = object.get("errorCode") {
            if !matches!(
                code.as_str(),
                Some("no-response" | "network" | "protocol" | "expired" | "storage")
            ) {
                return Err("desktop account: invalid attempt".to_string());
            }
        }
    }
    Ok(AccountView {
        status,
        links: AccountLinks {
            usage_url,
            top_up_url,
        },
        attempt,
    })
}

/// Native account operations backed by the same unary RPC invocation.
pub struct DesktopAccountBackend<T: WelcomeHttpTransport> {
    rpc: Arc<HostRpc<T>>,
}

impl<T: WelcomeHttpTransport> DesktopAccountBackend<T> {
    async fn call(&self, method: &str, args: Value) -> Result<AccountView, String> {
        account_view(&self.rpc.invoke("account", method, args, None).await?)
    }

    pub async fn state(&self) -> Result<AccountView, String> {
        self.call("getState", json!({})).await
    }

    pub async fn start(&self, client: Value) -> Result<AccountView, String> {
        let callback_origin = Url::parse(&self.rpc.origin)
            .map(|url| url.origin().ascii_serialization())
            .unwrap_or_else(|_| self.rpc.origin.clone());
        self.call(
            "startSignIn",
            json!({"client": client, "callbackOrigin": callback_origin, "loginSource": "desktop"}),
        )
        .await
    }

    pub async fn cancel(&self, attempt_id: &str) -> Result<AccountView, String> {
        self.call("cancelSignIn", json!({"attemptId": attempt_id}))
            .await
    }

    pub async fn sign_out(&self, client: Value) -> Result<AccountView, String> {
        self.call("signOut", json!({"client": client})).await
    }
}

pub struct DesktopWelcomeBackend<T: WelcomeHttpTransport> {
    rpc: Arc<HostRpc<T>>,
    pub account: DesktopAccountBackend<T>,
}

struct SettingsAndReference {
    namespaces: Vec<Value>,
    reference: Option<String>,
}

impl<T: WelcomeHttpTransport> DesktopWelcomeBackend<T> {
    pub fn connect(host_url: &str, cookie: String, transport: T) -> Result<Self, String> {
        let origin = Url::parse(host_url)
            .map_err(|_| "desktop welcome: invalid Host URL".to_string())?
            .origin()
            .ascii_serialization();
        let rpc = Arc::new(HostRpc {
            origin,
            cookie,
            transport: Arc::new(transport),
        });
        Ok(Self {
            account: DesktopAccountBackend {
                rpc: Arc::clone(&rpc),
            },
            rpc,
        })
    }

    async fn settings_and_reference(&self) -> Result<SettingsAndReference, String> {
        let settings = self
            .rpc
            .invoke("settings", "describe", json!({}), None)
            .await?;
        let Some(namespaces) = settings.get("namespaces").and_then(Value::as_array) else {
            return Err("desktop welcome: missing settings namespaces".to_string());
        };
        let official = namespaces
            .iter()
            .find(|item| item.get("ns") == Some(&json!("llm-deepseek")));
        let Some(official) = official else {
            return Ok(SettingsAndReference {
                namespaces: namespaces.clone(),
                reference: None,
            });
        };
        let reference = official
            .get("value")
            .and_then(Value::as_object)
            .and_then(|value| value.get("apiKeyEnv"))
            .and_then(Value::as_str)
            .ok_or_else(|| {
                "desktop welcome: missing official DeepSeek credential reference".to_string()
            })?;
        Ok(SettingsAndReference {
            namespaces: namespaces.clone(),
            reference: Some(reference.to_string()),
        })
    }

    fn locale_preference(namespaces: &[Value]) -> Result<Option<String>, String> {
        let locale = namespaces
            .iter()
            .find(|item| item.get("ns") == Some(&json!("locale")));
        let Some(value) = locale
            .and_then(|item| item.get("value"))
            .and_then(Value::as_object)
        else {
            return Err("desktop welcome: invalid locale preference".to_string());
        };
        match value.get("preference") {
            None => Ok(None),
            Some(Value::String(preference)) => Ok(Some(preference.clone())),
            _ => Err("desktop welcome: invalid locale preference".to_string()),
        }
    }

    fn theme_preference(namespaces: &[Value]) -> ThemePreference {
        let Some(theme) = namespaces
            .iter()
            .find(|item| item.get("ns") == Some(&json!("ui-theme")))
        else {
            return ThemePreference::System;
        };
        match theme
            .get("value")
            .and_then(|value| value.get("preference"))
            .and_then(Value::as_str)
        {
            Some("light") => ThemePreference::Light,
            Some("dark") => ThemePreference::Dark,
            Some("system") => ThemePreference::System,
            _ => {
                eprintln!(
                    "desktop appearance: invalid Host theme preference; using system appearance"
                );
                ThemePreference::System
            }
        }
    }

    pub async fn read(&self) -> Result<WelcomeState, String> {
        let SettingsAndReference {
            namespaces,
            reference,
        } = self.settings_and_reference().await?;
        let providers = self
            .rpc
            .invoke("llm", "listConfigurableProviders", json!({}), None)
            .await?;
        let Some(providers) = providers.as_array() else {
            return Err("desktop welcome: invalid provider directory".to_string());
        };
        let mut refs = Vec::<String>::new();
        for provider in providers {
            let (Some(settings_ns), Some(settings_path)) = (
                provider.get("settingsNs").and_then(Value::as_str),
                provider.get("settingsPath").and_then(Value::as_array),
            ) else {
                return Err("desktop welcome: invalid provider settings address".to_string());
            };
            let namespace = namespaces
                .iter()
                .find(|item| item.get("ns") == Some(&json!(settings_ns)));
            let mut value = namespace
                .and_then(|item| item.get("value"))
                .cloned()
                .unwrap_or(Value::Null);
            for key in settings_path {
                let Some(key) = key.as_str() else {
                    return Err("desktop welcome: invalid provider settings path".to_string());
                };
                value = value
                    .as_object()
                    .and_then(|object| object.get(key))
                    .cloned()
                    .unwrap_or(Value::Null);
            }
            if let Some(reference) = value.get("apiKeyEnv").and_then(Value::as_str) {
                refs.push(reference.to_string());
            }
        }
        let mut unique = Vec::new();
        if let Some(reference) = &reference {
            unique.push(reference.clone());
        }
        for item in refs {
            if !unique.contains(&item) {
                unique.push(item);
            }
        }
        let mut states = HashMap::<String, Value>::new();
        for chunk in unique.chunks(64) {
            let batch = self
                .rpc
                .invoke("credentials", "describe", json!({"refs": chunk}), None)
                .await?;
            let Some(batch) = batch.as_object() else {
                return Err("desktop welcome: invalid credential metadata".to_string());
            };
            for (key, value) in batch {
                states.insert(key.clone(), value.clone());
            }
        }
        if let Some(reference) = &reference {
            if !states.get(reference).is_some_and(Value::is_object) {
                return Err("desktop welcome: missing credential metadata".to_string());
            }
        }
        let account = self.account.state().await?;
        Ok(WelcomeState {
            logged_in: account.status == AccountStatus::CredentialStored,
            has_api_key: states
                .values()
                .any(|value| value.get("configured") == Some(&json!(true))),
            writable: reference.as_ref().is_some_and(|reference| {
                states
                    .get(reference)
                    .and_then(|value| value.get("writable"))
                    == Some(&json!(true))
            }),
            locale_preference: Self::locale_preference(&namespaces)?,
            theme_preference: Self::theme_preference(&namespaces),
        })
    }

    pub async fn analytics_enabled(&self) -> Result<bool, String> {
        let enabled = self
            .rpc
            .invoke(
                "productAnalytics",
                "enabled",
                json!({}),
                Some(Duration::from_secs(1)),
            )
            .await?;
        enabled
            .as_bool()
            .ok_or_else(|| "desktop analytics: invalid collection policy".to_string())
    }

    pub async fn report(&self, event: Value) -> Result<(), String> {
        self.rpc
            .invoke(
                "productAnalytics",
                "report",
                json!({"event": event}),
                Some(Duration::from_secs(1)),
            )
            .await?;
        Ok(())
    }

    pub async fn read_locale_preference(&self) -> Result<Option<String>, String> {
        let settings = self
            .rpc
            .invoke("settings", "describe", json!({}), None)
            .await?;
        let Some(namespaces) = settings.get("namespaces").and_then(Value::as_array) else {
            return Err("desktop welcome: missing settings namespaces".to_string());
        };
        Self::locale_preference(namespaces)
    }

    /// Save a user-entered official provider key. Provider diagnostics may contain credentials;
    /// failure is intentionally reduced to `{ok:false}`.
    pub async fn save(&self, api_key: &str) -> WelcomeSaveResult {
        if api_key.is_empty() || !api_key.bytes().all(|byte| (0x21..=0x7e).contains(&byte)) {
            return WelcomeSaveResult { ok: false };
        }
        let result = async {
            let SettingsAndReference { reference, .. } = self.settings_and_reference().await?;
            let Some(reference) = reference else {
                return Err("missing reference".to_string());
            };
            self.rpc
                .invoke(
                    "credentials",
                    "set",
                    json!({"ref": reference, "value": api_key}),
                    None,
                )
                .await?;
            Ok::<(), String>(())
        }
        .await;
        WelcomeSaveResult { ok: result.is_ok() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct Transport {
        requests: Mutex<Vec<(String, String)>>,
        responder: fn(&str, &str) -> Value,
    }

    #[async_trait]
    impl WelcomeHttpTransport for Transport {
        async fn post(
            &self,
            url: &str,
            _cookie: &str,
            body: &str,
            _timeout: Option<Duration>,
        ) -> Result<HostHttpResponse, String> {
            self.requests
                .lock()
                .unwrap()
                .push((url.to_string(), body.to_string()));
            let request: Value = dsh_prelude::serde_json::from_str(body).unwrap();
            Ok(HostHttpResponse {
                status: 200,
                body: json!({"type":"server-response","rpcId":request["rpcId"],"result":{"ok":true,"value":(self.responder)(url, body)}}),
            })
        }
    }

    fn namespaces() -> Value {
        json!({"namespaces":[
            {"ns":"llm-deepseek","value":{"apiKeyEnv":"DEEPSEEK_API_KEY"}},
            {"ns":"locale","value":{"preference":"zh-CN"}},
            {"ns":"ui-theme","value":{"preference":"dark"}}
        ]})
    }

    fn responder(url: &str, _body: &str) -> Value {
        if url.ends_with("/api/settings/describe") {
            return namespaces();
        }
        if url.ends_with("/api/llm/listConfigurableProviders") {
            return json!([]);
        }
        if url.ends_with("/api/credentials/describe") {
            return json!({"DEEPSEEK_API_KEY":{"configured":true,"writable":true}});
        }
        if url.ends_with("/api/account/getState") {
            return json!({"status":"credential-stored","links":{"usageUrl":"https://example.com/usage","topUpUrl":"https://example.com/topup"},"attempt":null});
        }
        json!(null)
    }

    #[tokio::test]
    async fn reads_welcome_state_and_posts_rpc_envelope() {
        let transport = Transport {
            requests: Mutex::new(Vec::new()),
            responder,
        };
        let backend = DesktopWelcomeBackend::connect(
            "http://127.0.0.1:3080/path",
            "cookie".into(),
            transport,
        )
        .unwrap();
        let state = backend.read().await.unwrap();
        assert!(state.logged_in);
        assert!(state.has_api_key);
        assert!(state.writable);
        assert_eq!(state.locale_preference.as_deref(), Some("zh-CN"));
        assert_eq!(state.theme_preference, ThemePreference::Dark);
    }

    #[tokio::test]
    async fn save_rejects_non_ascii_or_whitespace_without_network() {
        struct Never;
        #[async_trait]
        impl WelcomeHttpTransport for Never {
            async fn post(
                &self,
                _url: &str,
                _cookie: &str,
                _body: &str,
                _timeout: Option<Duration>,
            ) -> Result<HostHttpResponse, String> {
                panic!("must not send")
            }
        }
        let backend =
            DesktopWelcomeBackend::connect("http://127.0.0.1:3080", "cookie".into(), Never)
                .unwrap();
        assert!(!backend.save("with space").await.ok);
        assert!(!backend.save("中文").await.ok);
    }
}
