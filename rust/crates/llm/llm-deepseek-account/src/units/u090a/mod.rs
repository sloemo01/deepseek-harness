//! Migration unit `u090a`: DeepSeek account credential-plane configuration, model overrides, and lifecycle facades.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use dsh_llm_llm::units::u085a::{LlmError, LlmResolvedModelInfo, ModelModality};

pub const ACCOUNT_PROVIDER: &str = "deepseek-account";
pub const MODELS_CONFIG_REJECTION: &str = "llm-deepseek-account: models is no longer configurable; the account /models listing supplies the catalog.";

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DeepSeekAccountConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_reasoning_effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_overrides: Option<BTreeMap<String, ModelOverride>>,
    #[serde(flatten)]
    pub unknown: BTreeMap<String, Value>,
}

/// Validated sparse model metadata override. `id` is not overridable.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ModelOverride {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_modalities: Option<Vec<ModelModality>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_max_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_prompt_update: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_update: Option<String>,
}

pub fn validate_reasoning_effort(value: &str) -> Result<(), LlmError> {
    if ["off", "low", "high", "max"].contains(&value) {
        Ok(())
    } else {
        Err(LlmError::new(
            format!(
                "llm-deepseek-account: defaultReasoningEffort \"{value}\" must be one of off, low, high, max"
            ),
            "INVALID_CONFIG",
        ))
    }
}

/// Resolve account plugin configuration. `models` is rejected loudly because `/models` owns discovery.
pub fn resolve_account_config(value: &Value) -> Result<DeepSeekAccountConfig, LlmError> {
    let Some(object) = value.as_object() else {
        return Err(LlmError::new(
            "llm-deepseek-account config must be an object",
            "INVALID_CONFIG",
        ));
    };
    if object.contains_key("models") {
        return Err(LlmError::new(MODELS_CONFIG_REJECTION, "INVALID_CONFIG"));
    }
    for key in object.keys() {
        if !["defaultReasoningEffort", "modelOverrides"].contains(&key.as_str()) {
            return Err(LlmError::new(
                format!("llm-deepseek-account: unsupported config key \"{key}\""),
                "INVALID_CONFIG",
            ));
        }
    }
    let config: DeepSeekAccountConfig = serde_json::from_value(value.clone()).map_err(|error| {
        LlmError::new(
            format!("llm-deepseek-account config is invalid: {error}"),
            "INVALID_CONFIG",
        )
    })?;
    if let Some(effort) = &config.default_reasoning_effort {
        validate_reasoning_effort(effort)?
    }
    if let Some(overrides) = &config.model_overrides {
        let mut seen = HashSet::new();
        for (model, override_) in overrides {
            if model.trim().is_empty() {
                return Err(LlmError::new(
                    "llm-deepseek-account: modelOverrides keys must be non-empty model ids",
                    "INVALID_CONFIG",
                ));
            }
            if !seen.insert(model) {
                return Err(LlmError::new(
                    format!("llm-deepseek-account: duplicate model override \"{model}\""),
                    "INVALID_CONFIG",
                ));
            }
            if override_.name.as_deref() == Some("") {
                return Err(LlmError::new(
                    format!(
                        "llm-deepseek-account: model override \"{model}\" name must be non-empty"
                    ),
                    "INVALID_CONFIG",
                ));
            }
            if override_.context_window == Some(0) {
                return Err(LlmError::new(
                    format!(
                        "llm-deepseek-account: model override \"{model}\" contextWindow must be positive"
                    ),
                    "INVALID_CONFIG",
                ));
            }
            if override_.default_max_tokens == Some(0) {
                return Err(LlmError::new(
                    format!(
                        "llm-deepseek-account: model override \"{model}\" defaultMaxTokens must be positive"
                    ),
                    "INVALID_CONFIG",
                ));
            }
        }
    }
    Ok(config)
}

/// Strip unset fields and empty arrays from an override before catalog merge.
pub fn normalize_override(value: &Value) -> Result<Option<ModelOverride>, LlmError> {
    if value.get("id").is_some() {
        return Err(LlmError::new(
            "llm-deepseek-account: model override cannot set id",
            "INVALID_CONFIG",
        ));
    }
    let mut override_: ModelOverride = serde_json::from_value(value.clone()).map_err(|error| {
        LlmError::new(
            format!("llm-deepseek-account: model override is invalid: {error}"),
            "INVALID_CONFIG",
        )
    })?;
    if override_
        .input_modalities
        .as_ref()
        .is_some_and(Vec::is_empty)
    {
        override_.input_modalities = None
    }
    let empty = ModelOverride::default();
    Ok((override_ != empty).then_some(override_))
}

/// Apply one validated sparse override to exact model facts.
pub fn apply_model_override(
    mut info: LlmResolvedModelInfo,
    override_: &ModelOverride,
) -> LlmResolvedModelInfo {
    if let Some(name) = &override_.name {
        info.name = name.clone()
    }
    if let Some(description) = &override_.description {
        info.description = Some(description.clone())
    }
    if let Some(modalities) = &override_.input_modalities {
        info.input_modalities = Some(modalities.clone())
    }
    if let Some(window) = override_.context_window {
        info.context = Some(dsh_llm_llm::units::u085a::LlmModelContext {
            context_window: window,
        });
    }
    if let Some(max) = override_.default_max_tokens {
        info.default_max_tokens = Some(max)
    }
    if let Some(system) = &override_.system_prompt_update {
        info.system_prompt_update = Some(system.clone())
    }
    info
}

/// Account credentials revocations cancel dependent running tasks before removal is committed.
#[derive(Default)]
pub struct AccountTaskCancellation {
    pub cancelled: tokio::sync::RwLock<Vec<String>>,
}

impl AccountTaskCancellation {
    pub async fn cancel_tasks(&self, tasks: &[String]) {
        self.cancelled.write().await.extend(tasks.iter().cloned());
    }

    pub async fn handle_revoked(&self, credential_id: &str, tasks: &[String]) {
        let _credential = credential_id;
        self.cancel_tasks(tasks).await;
    }
}

/// Exact error family for unavailable account credentials.
pub fn account_sign_in_required() -> LlmError {
    LlmError::new(
        "llm-deepseek-account: sign in to a DeepSeek account before using this provider",
        "ACCOUNT_SIGN_IN_REQUIRED",
    )
}

pub fn account_token_invalid() -> LlmError {
    LlmError::new(
        "llm-deepseek-account: the DeepSeek account token is no longer valid; sign in again",
        "ACCOUNT_TOKEN_INVALID",
    )
}
