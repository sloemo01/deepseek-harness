//! Protocol-independent model capabilities and reasoning choices.

use dsh_llm_llm::units::u085a::{
    LlmModelBadge, LlmModelContext, LlmModelInfo, LlmModelReasoningInfo, LlmReasoningEffortInfo,
    LlmResolvedModelInfo, ModelModality,
};

use super::types::{DeepSeekCatalogModel, DeepSeekConnectionOptions};

fn effort(id: &str, name: &str, description: &str) -> LlmReasoningEffortInfo {
    LlmReasoningEffortInfo {
        id: id.into(),
        name: name.into(),
        description: Some(description.into()),
    }
}

fn reasoning_efforts() -> Vec<LlmReasoningEffortInfo> {
    vec![
        effort(
            "off",
            "Off",
            "Use for simple tasks that do not need reasoning.",
        ),
        effort(
            "low",
            "Low",
            "Prefer for routine or latency-sensitive tasks.",
        ),
        effort("high", "High", "The default balance for most tasks."),
        effort("max", "Max", "Reserve for the hardest quality-first tasks."),
    ]
}

/// Advertise one catalog entry.
pub fn catalog_model_info(
    provider: &str,
    model: &DeepSeekCatalogModel,
    badge: Option<LlmModelBadge>,
) -> LlmModelInfo {
    LlmModelInfo {
        provider: provider.into(),
        id: model.id.clone(),
        name: model.name.clone().unwrap_or_else(|| model.id.clone()),
        description: model.description.clone(),
        input_modalities: Some(
            model
                .input_modalities
                .clone()
                .unwrap_or_else(|| vec![ModelModality::Text]),
        ),
        badge,
    }
}

/// Resolve model capabilities against one configuration generation.
pub fn model_info(
    connection: &DeepSeekConnectionOptions,
    provider: &str,
    model: &str,
) -> LlmResolvedModelInfo {
    let configured = connection.models.iter().find(|entry| entry.id == model);
    let base = match configured {
        None => LlmModelInfo {
            provider: provider.into(),
            id: model.into(),
            name: model.into(),
            description: None,
            input_modalities: Some(vec![ModelModality::Text]),
            badge: None,
        },
        Some(configured) => catalog_model_info(provider, configured, None),
    };
    let thinking_disabled = connection.defaults.thinking.as_deref() == Some("disabled");
    let default_effort = if thinking_disabled {
        "off"
    } else {
        match connection.defaults.reasoning_effort.as_deref() {
            Some("off") => "off",
            Some("low") => "low",
            Some("max") => "max",
            _ => "high",
        }
    };
    LlmResolvedModelInfo {
        provider: base.provider,
        id: base.id,
        name: base.name,
        description: base.description,
        input_modalities: base.input_modalities,
        badge: base.badge,
        context: Some(LlmModelContext {
            context_window: configured
                .and_then(|entry| entry.context_window)
                .unwrap_or(connection.default_context_window),
        }),
        default_max_tokens: Some(
            configured
                .and_then(|entry| entry.max_tokens)
                .unwrap_or(connection.max_tokens),
        ),
        reasoning: Some(LlmModelReasoningInfo {
            efforts: if thinking_disabled {
                reasoning_efforts().into_iter().take(1).collect()
            } else {
                reasoning_efforts()
            },
            default_effort: Some(default_effort.into()),
        }),
        system_prompt_update: configured.and_then(|entry| entry.system_prompt_update.clone()),
        tool_update: configured.and_then(|entry| entry.tool_update),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u087b::types::{DeepSeekFilePolicy, RequestDefaults};
    use dsh_llm_llm::units::u085a::{ResolvedRetryPolicy, RetryMode};

    fn connection(models: Vec<DeepSeekCatalogModel>) -> DeepSeekConnectionOptions {
        DeepSeekConnectionOptions {
            base_url: "https://api.deepseek.com".into(),
            defaults: RequestDefaults::default(),
            max_tokens: 256_000,
            default_context_window: 1_000_000,
            models,
            stream_idle_timeout_ms: 300_000,
            max_request_files_bytes: 128 * 1024 * 1024,
            max_inline_request_image_bytes: 20 * 1024 * 1024,
            max_images_per_request: 600,
            image_offload_byte_quantum: 64 * 1024 * 1024,
            inline_image_offload_byte_quantum: 10 * 1024 * 1024,
            image_offload_count_quantum: 20,
            files_api_timeout_ms: 300_000,
            file_policy: DeepSeekFilePolicy {
                expires_after_seconds: 86_400,
                refresh_margin_seconds: 3_600,
                quota_cleanup_batch: 10,
                upload_concurrency: 2,
                upload_timeout_ms: 300_000,
                upload_max_retries: 2,
                upload_retry_delay_ms: 1_000,
            },
            retry_policy: ResolvedRetryPolicy {
                max_retries: 5,
                initial_delay_ms: 500,
                max_delay_ms: 10_000,
                jitter_ratio: 0.1,
                retryable_codes: vec![],
                mode: RetryMode::Normal,
            },
        }
    }

    #[test]
    fn uncatalogued_models_are_text_only_with_route_defaults() {
        let info = model_info(&connection(vec![]), "p", "future");
        assert_eq!(info.input_modalities, Some(vec![ModelModality::Text]));
        assert_eq!(info.context.unwrap().context_window, 1_000_000);
        assert_eq!(info.default_max_tokens, Some(256_000));
        assert_eq!(
            info.reasoning.unwrap().default_effort.as_deref(),
            Some("high")
        );
    }
}
