//! Migration unit `u090a`: DeepSeek API-key credential-plane resolution and official catalog controls.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use dsh_llm_llm::units::u085a::{LlmError, LlmNativeAuth};

pub const API_KEY_PROVIDER: &str = "deepseek-official";
pub const DEFAULT_CREDENTIAL_REFERENCE: &str = "DEEPSEEK_API_KEY";
pub const PUBLIC_BASE_URL: &str = "https://api.deepseek.com";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DeepSeekApiKeyConfig {
    #[serde(default = "default_credential")]
    pub credential: String,
    #[serde(skip_serializing_if = "Option::is_none", rename = "baseURL")]
    pub base_url: Option<String>,
    #[serde(default)]
    pub follow_official_models: bool,
}

fn default_credential() -> String {
    DEFAULT_CREDENTIAL_REFERENCE.into()
}
impl Default for DeepSeekApiKeyConfig {
    fn default() -> Self {
        Self {
            credential: default_credential(),
            base_url: None,
            follow_official_models: false,
        }
    }
}

/// Resolve API-key plugin configuration with explicit defaults and strict unknown-key rejection.
pub fn resolve_api_key_config(value: &Value) -> Result<DeepSeekApiKeyConfig, LlmError> {
    let Some(object) = value.as_object() else {
        return Err(LlmError::new(
            "llm-deepseek config must be an object",
            "INVALID_CONFIG",
        ));
    };
    for key in object.keys() {
        if !["credential", "baseURL", "followOfficialModels"].contains(&key.as_str()) {
            return Err(LlmError::new(
                format!("llm-deepseek: unsupported config key \"{key}\""),
                "INVALID_CONFIG",
            ));
        }
    }
    let config: DeepSeekApiKeyConfig = serde_json::from_value(value.clone()).map_err(|error| {
        LlmError::new(
            format!("llm-deepseek config is invalid: {error}"),
            "INVALID_CONFIG",
        )
    })?;
    if config.credential.trim().is_empty() {
        return Err(LlmError::new(
            "llm-deepseek: credential reference must be a non-empty string",
            "INVALID_CREDENTIAL",
        ));
    }
    if let Some(base) = &config.base_url {
        if !(base.starts_with("https://") || base.starts_with("http://")) {
            return Err(LlmError::new(
                "llm-deepseek: baseURL must be an HTTP(S) URL",
                "INVALID_CONFIG",
            ));
        }
    }
    Ok(config)
}

/// Same-origin check for following official `/models` only at the public endpoint.
pub fn same_official_origin(base_url: &str) -> bool {
    fn origin(url: &str) -> Option<String> {
        let rest = url
            .strip_prefix("https://")
            .or_else(|| url.strip_prefix("http://"))?;
        let host = rest
            .split('/')
            .next()?
            .split('?')
            .next()?
            .split('#')
            .next()?;
        Some(host.to_ascii_lowercase())
    }
    origin(base_url) == origin(PUBLIC_BASE_URL)
}

/// Official listing is followed only for an unmodified public-origin catalog endpoint.
pub fn should_follow_official_listing(
    config: &DeepSeekApiKeyConfig,
    builtin_catalog: bool,
) -> bool {
    config.follow_official_models
        && builtin_catalog
        && config.base_url.as_deref().is_none_or(same_official_origin)
}

/// Exact missing-credential diagnostic shape.
pub fn missing_api_key(provider: &str, credential: &str) -> LlmError {
    LlmError::new(
        format!(
            "llm-deepseek: no API key for provider route \"{provider}\"; store a credential referenced as \"{credential}\" or set the DEEPSEEK_API_KEY environment variable."
        ),
        "MISSING_CREDENTIAL",
    )
}

/// Authentication header plane: API keys use bearer auth for DeepSeek official-compatible endpoints.
pub fn authorization_header(api_key: &str) -> String {
    format!("Bearer {api_key}")
}

/// Some OpenAI-compatible proxies require x-api-key; DeepSeek itself accepts bearer auth.
pub fn proxy_auth_headers(api_key: &str, x_api_key: bool) -> Vec<(&'static str, String)> {
    if x_api_key {
        vec![("x-api-key", api_key.to_owned())]
    } else {
        vec![("authorization", authorization_header(api_key))]
    }
}

/// Native auth metadata exposed to configurable-provider inventory.
pub fn deepseek_native_auth() -> LlmNativeAuth {
    LlmNativeAuth {
        env: vec![DEFAULT_CREDENTIAL_REFERENCE.into()],
        oauth: false,
    }
}
