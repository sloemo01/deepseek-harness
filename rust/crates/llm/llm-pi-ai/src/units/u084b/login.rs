//! Translation between pi-ai AuthInteraction events and neutral authorization UI.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::units::u084c::pi::PiProvider;

/// Catalog providers whose OAuth login this adapter does not offer. pi-ai's
/// Sign in with ChatGPT requires a stable installation device id which the
/// harness deliberately does not supply to a third-party account sign-in.
pub const UNSERVED_OAUTH: [&str; 1] = ["openai"];

/// One way a provider login can be offered, most preferred first.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PiAuthorizationMethod {
    pub id: String,
    pub label: String,
}

fn object<'a>(value: Option<&'a Value>) -> Option<&'a serde_json::Map<String, Value>> {
    value.and_then(Value::as_object)
}

/// The login methods one catalog provider offers. OAuth appears only when it
/// has a runnable login and is not in UNSERVED_OAUTH; API-key appears when the
/// provider collects its key interactively.
pub fn login_methods(provider: Option<&PiProvider>) -> Vec<PiAuthorizationMethod> {
    let mut methods = Vec::new();
    let auth = provider.and_then(|provider| object(Some(&provider.auth)));
    let oauth = auth.and_then(|auth| object(auth.get("oauth")));
    let oauth_login = oauth.is_some_and(|oauth| oauth.get("login").is_some());
    if oauth_login
        && provider.is_some_and(|provider| !UNSERVED_OAUTH.contains(&provider.id.as_str()))
    {
        let oauth = oauth.unwrap();
        let label = oauth
            .get("loginLabel")
            .or_else(|| oauth.get("name"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        methods.push(PiAuthorizationMethod {
            id: "oauth".into(),
            label: label.into(),
        });
    }
    let api_key = auth.and_then(|auth| object(auth.get("apiKey")));
    if api_key.is_some_and(|api_key| api_key.get("login").is_some()) {
        methods.push(PiAuthorizationMethod {
            id: "api-key".into(),
            label: api_key
                .and_then(|api_key| api_key.get("name"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .into(),
        });
    }
    methods
}

/// pi-ai authentication event subset plus forward-compatible raw fallback.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum PiAuthEvent {
    #[serde(rename = "info")]
    Info {
        message: String,
        #[serde(default)]
        links: Option<Vec<PiAuthLink>>,
    },
    #[serde(rename = "auth_url")]
    AuthUrl {
        url: String,
        #[serde(default)]
        instructions: Option<String>,
    },
    #[serde(rename = "device_code")]
    DeviceCode {
        #[serde(rename = "verificationUri")]
        verification_uri: String,
        #[serde(rename = "userCode")]
        user_code: String,
    },
    #[serde(rename = "progress")]
    Progress { message: String },
    #[serde(other)]
    Other,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PiAuthLink {
    pub url: String,
}

/// Neutral notice shown for one authentication event.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PiAuthorizationNotice {
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

/// Restate one pi-ai login event in neutral notice vocabulary.
pub fn relay_notice(event: &PiAuthEvent) -> PiAuthorizationNotice {
    match event {
        PiAuthEvent::Info { message, links } => PiAuthorizationNotice {
            message: message.clone(),
            url: links
                .as_ref()
                .and_then(|links| links.first())
                .map(|link| link.url.clone()),
            code: None,
        },
        PiAuthEvent::AuthUrl { url, instructions } => PiAuthorizationNotice {
            message: instructions
                .clone()
                .unwrap_or_else(|| "Open this page to continue signing in.".into()),
            url: Some(url.clone()),
            code: None,
        },
        PiAuthEvent::DeviceCode {
            verification_uri,
            user_code,
        } => PiAuthorizationNotice {
            message: "Enter this code on the verification page to finish signing in.".into(),
            url: Some(verification_uri.clone()),
            code: Some(user_code.clone()),
        },
        PiAuthEvent::Progress { message } => PiAuthorizationNotice {
            message: message.clone(),
            url: None,
            code: None,
        },
        PiAuthEvent::Other => PiAuthorizationNotice {
            message: "Signing in…".into(),
            url: None,
            code: None,
        },
    }
}

/// pi-ai prompt input as a self-contained serde value.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum PiAuthPrompt {
    #[serde(rename = "select")]
    Select {
        message: String,
        options: Vec<PiAuthPromptOption>,
        #[serde(default)]
        signal: Option<CancellationTokenSerde>,
    },
    #[serde(rename = "secret")]
    Secret {
        message: String,
        #[serde(default)]
        placeholder: Option<String>,
        #[serde(default)]
        signal: Option<CancellationTokenSerde>,
    },
    #[serde(rename = "text")]
    Text {
        message: String,
        #[serde(default)]
        placeholder: Option<String>,
        #[serde(default)]
        signal: Option<CancellationTokenSerde>,
    },
    #[serde(rename = "manual_code")]
    ManualCode {
        message: String,
        #[serde(default)]
        placeholder: Option<String>,
        #[serde(default)]
        signal: Option<CancellationTokenSerde>,
    },
}

/// Cancellation tokens are runtime handles and do not serialize; this marker
/// preserves the prompt slot structurally without pretending one has a wire form.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct CancellationTokenSerde;

impl From<CancellationTokenSerde> for CancellationToken {
    fn from(_: CancellationTokenSerde) -> Self {
        CancellationToken::new()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PiAuthPromptOption {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Neutral prompt vocabulary. `manual_code` is plain text because surfaces do
/// not distinguish how the human acquired the answer; the racing cancellation
/// signal is retained.
#[derive(Clone, Debug)]
pub enum PiAuthorizationPrompt {
    Select {
        message: String,
        options: Vec<PiAuthPromptOption>,
        signal: Option<CancellationToken>,
    },
    Secret {
        message: String,
        placeholder: Option<String>,
        signal: Option<CancellationToken>,
    },
    Text {
        message: String,
        placeholder: Option<String>,
        signal: Option<CancellationToken>,
    },
}

fn runtime_signal(signal: &Option<CancellationTokenSerde>) -> Option<CancellationToken> {
    signal.clone().map(CancellationToken::from)
}

/// Restate one pi-ai prompt in neutral prompt vocabulary.
pub fn restate_prompt(prompt: &PiAuthPrompt) -> PiAuthorizationPrompt {
    match prompt {
        PiAuthPrompt::Select {
            message,
            options,
            signal,
        } => PiAuthorizationPrompt::Select {
            message: message.clone(),
            options: options.clone(),
            signal: runtime_signal(signal),
        },
        PiAuthPrompt::Secret {
            message,
            placeholder,
            signal,
        } => PiAuthorizationPrompt::Secret {
            message: message.clone(),
            placeholder: placeholder.clone(),
            signal: runtime_signal(signal),
        },
        PiAuthPrompt::Text {
            message,
            placeholder,
            signal,
        }
        | PiAuthPrompt::ManualCode {
            message,
            placeholder,
            signal,
        } => PiAuthorizationPrompt::Text {
            message: message.clone(),
            placeholder: placeholder.clone(),
            signal: runtime_signal(signal),
        },
    }
}

/// Facts needed to register one catalog sign-in flow when Cordis injection is available.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PiAiLoginFlowSpec {
    pub provider_id: String,
    pub label: String,
    pub methods: Vec<PiAuthorizationMethod>,
}

/// Build the flow facts for one catalog provider. Missing providers and
/// providers with no methods produce no flow.
pub fn login_flow_spec(provider: Option<&PiProvider>) -> Option<PiAiLoginFlowSpec> {
    let provider = provider?;
    let methods = login_methods(Some(provider));
    (!methods.is_empty()).then(|| PiAiLoginFlowSpec {
        provider_id: provider.id.clone(),
        label: provider.name.clone(),
        methods,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::units::u084c::pi::PiProvider;

    fn provider(id: &str, auth: Value) -> PiProvider {
        PiProvider {
            id: id.into(),
            name: id.into(),
            base_url: None,
            auth,
            models: Default::default(),
            implementation: Some("test".into()),
        }
    }

    #[test]
    fn openai_oauth_is_unserved_but_interactive_api_key_remains() {
        let p = provider(
            "openai",
            json!({"oauth":{"name":"OAuth","login":true},"apiKey":{"name":"API key","login":true}}),
        );
        let methods = login_methods(Some(&p));
        assert_eq!(methods.len(), 1);
        assert_eq!(methods[0].id, "api-key");
    }

    #[test]
    fn device_code_notice_carries_url_and_code() {
        let notice = relay_notice(&PiAuthEvent::DeviceCode {
            verification_uri: "https://verify".into(),
            user_code: "CODE".into(),
        });
        assert_eq!(notice.url.as_deref(), Some("https://verify"));
        assert_eq!(notice.code.as_deref(), Some("CODE"));
    }

    #[test]
    fn manual_code_restates_as_text() {
        let restated = restate_prompt(&PiAuthPrompt::ManualCode {
            message: "Paste it".into(),
            placeholder: None,
            signal: None,
        });
        assert!(matches!(restated, PiAuthorizationPrompt::Text { .. }));
    }
}
