//! Plugin configuration and complete request-local resolution for DeepSeek.
//!
//! Rust migration of `packages/llm/llm-deepseek/src/config.ts` and
//! `defaults.ts`/`models.ts`. Error messages are oracle-exact; the oracle
//! throws plain `Error` at configuration time, so resolution failures are
//! strings carrying the same text.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use dsh_llm_llm::units::u085a::{
    ModelModality, RetryPolicyOptions, ToolUpdate, resolve_retry_policy,
};

use super::listing_config::MAX_TIMER_DELAY_MS;
use super::types::{
    DeepSeekCatalogModel, DeepSeekConnectionOptions, DeepSeekFilePolicy, ImagePixelBudget,
    ImagePixelBudgetLow, RequestDefaults,
};

/// Provider hard encoded-byte limit for one request image.
pub const MAX_IMAGE_BYTES: u64 = 32 * 1024 * 1024;
/// Default explicit lifetime for uploaded images.
pub const DEFAULT_FILE_EXPIRY_SECONDS: u64 = 7 * 24 * 60 * 60;
/// Default proactive refresh window for indexed file ids.
pub const DEFAULT_FILE_REFRESH_MARGIN_SECONDS: u64 = 60 * 60;
/// Default number of oldest harness-owned files removed on quota recovery.
pub const DEFAULT_FILE_QUOTA_CLEANUP_BATCH: u64 = 100;
/// Maximum simultaneous Files uploads per model request.
pub const MAX_FILE_UPLOAD_CONCURRENCY: u64 = 3;
/// Maximum additional upload attempts per image.
pub const MAX_FILE_UPLOAD_RETRIES: u64 = 2;
/// Local wait after an upload is rate limited, in milliseconds.
pub const DEFAULT_FILE_UPLOAD_RETRY_DELAY_MS: u64 = 500;
/// Default deadline for resolving one request image through the Files API.
pub const DEFAULT_FILES_API_TIMEOUT_MS: u64 = 20_000;
/// Default bound on accumulated base64 image payload after Files API fallback.
pub const DEFAULT_MAX_REQUEST_FILES_BYTES: u64 = 128 * 1024 * 1024;
/// Default per-request image count cap.
pub const DEFAULT_MAX_IMAGES_PER_REQUEST: u64 = 600;

pub const DEFAULT_STREAM_IDLE_TIMEOUT_MS: u64 = 300_000;
pub const DEFAULT_CONTEXT_WINDOW: u64 = 1_000_000;
pub const DEFAULT_MAX_TOKENS: u64 = 256_000;
pub const DEFAULT_MAX_INLINE_REQUEST_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
pub const DEFAULT_IMAGE_OFFLOAD_BYTE_QUANTUM: u64 = 64 * 1024 * 1024;
pub const DEFAULT_INLINE_IMAGE_OFFLOAD_BYTE_QUANTUM: u64 = 10 * 1024 * 1024;
pub const DEFAULT_IMAGE_OFFLOAD_COUNT_QUANTUM: u64 = 20;

/// Public API default; the internal endpoint comes from `$DEEPSEEK_BASE_URL`.
pub const PUBLIC_BASE_URL: &str = "https://api.deepseek.com/anthropic";

/// Environment variable naming this provider's endpoint, honored only from trusted layers.
pub const BASE_URL_ENV: &str = "DEEPSEEK_BASE_URL";

const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

/// Context window of both official models, as the official `/models` listing declares it.
const OFFICIAL_CONTEXT_WINDOW: u64 = 1_048_576;

/// Advisory official model entries; deployments may replace the catalog.
fn default_model_inputs() -> Vec<CatalogModelInput> {
    vec![
        CatalogModelInput {
            id: "deepseek-flash".into(),
            name: Some("DeepSeek-V4.1-Flash".into()),
            description: None,
            context_window: Some(OFFICIAL_CONTEXT_WINDOW as f64),
            max_tokens: None,
            input_modalities: Some(vec!["text".into(), "image".into()]),
            image_pixel_budget: None,
            image_target_bytes: None,
            system_prompt_update: Some("in-history".into()),
            tool_update: Some("addition-only".into()),
            extra: Map::new(),
        },
        CatalogModelInput {
            id: "deepseek-v4-pro".into(),
            name: Some("DeepSeek-V4-Pro".into()),
            description: Some("Stronger agentic coding, knowledge, and difficult reasoning; suited to complex or quality-critical tasks at higher cost.".into()),
            context_window: Some(OFFICIAL_CONTEXT_WINDOW as f64),
            max_tokens: None,
            input_modalities: None,
            image_pixel_budget: None,
            image_target_bytes: None,
            system_prompt_update: None,
            tool_update: None,
            extra: Map::new(),
        },
    ]
}

/// One catalog model as configuration input, before resolution validates and
/// detaches it. Numbers stay `f64` so fractional inputs meet the same integer
/// validation as the oracle; unknown keys survive in `extra` so legacy keys
/// fail loud exactly as `Object.hasOwn` detects them in the oracle.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CatalogModelInput {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_window: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_modalities: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_pixel_budget: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_target_bytes: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_prompt_update: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_update: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Plain deployment inputs of the Messages protocol, mirroring the oracle's
/// `Options`; every field is optional because schema defaults are re-judged
/// here for programmatic construction and unvalidated settings snapshots.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DeepSeekOptions {
    #[serde(skip_serializing_if = "Option::is_none", rename = "baseURL")]
    pub base_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_context_window: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub models: Option<Vec<CatalogModelInput>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream_idle_timeout_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_request_files_bytes: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_inline_request_image_bytes: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_images_per_request: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_offload_byte_quantum: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inline_image_offload_byte_quantum: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_offload_count_quantum: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_upload_concurrency: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_upload_max_retries: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_upload_retry_delay_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files_api_timeout_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_expires_after_seconds: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_refresh_margin_seconds: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_quota_cleanup_batch: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_policy: Option<RetryPolicyOptions>,
    /// Presence detection only: the oracle rejects `protocol` by key, whatever its value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub protocol: Option<Value>,
}

fn positive_safe_integer(value: f64) -> bool {
    value.is_finite() && value.fract() == 0.0 && value > 0.0 && value <= MAX_SAFE_INTEGER as f64
}

/// Whether a resolved catalog is the built-in one, which is what a `models`
/// setting nobody customized resolves to.
pub fn is_built_in_catalog(models: &[DeepSeekCatalogModel]) -> bool {
    resolve_models(None).map(|built_in| built_in == models).unwrap_or(false)
}

/// Resolve, validate, and detach the advisory model catalog.
pub fn resolve_models(
    models: Option<&[CatalogModelInput]>,
) -> Result<Vec<DeepSeekCatalogModel>, String> {
    let default;
    let input = match models {
        Some(models) => models,
        None => {
            default = default_model_inputs();
            &default
        }
    };
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(input.len());
    for model in input {
        if model.extra.contains_key("imageDetail") {
            return Err(
                "llm-deepseek: catalog model imageDetail is no longer supported; use imagePixelBudget"
                    .into(),
            );
        }
        if model.id.is_empty() {
            return Err("llm-deepseek: catalog model ids must be non-empty".into());
        }
        if model.name.as_deref() == Some("") {
            return Err(format!(
                "llm-deepseek: catalog model \"{}\" has an empty name",
                model.id
            ));
        }
        if let Some(context_window) = model.context_window {
            if context_window.fract() != 0.0 || context_window <= 0.0 || !context_window.is_finite()
            {
                return Err(format!(
                    "llm-deepseek: catalog model \"{}\" contextWindow must be a positive integer",
                    model.id
                ));
            }
        }
        if let Some(max_tokens) = model.max_tokens {
            if max_tokens.fract() != 0.0 || max_tokens <= 0.0 || !max_tokens.is_finite() {
                return Err(format!(
                    "llm-deepseek: catalog model \"{}\" maxTokens must be a positive integer",
                    model.id
                ));
            }
        }
        let input_modalities: Vec<String> = model
            .input_modalities
            .clone()
            .unwrap_or_else(|| vec!["text".into()]);
        if input_modalities.is_empty() {
            return Err(format!(
                "llm-deepseek: catalog model \"{}\" inputModalities must not be empty",
                model.id
            ));
        }
        if input_modalities
            .iter()
            .any(|modality| modality != "text" && modality != "image")
        {
            return Err(format!(
                "llm-deepseek: catalog model \"{}\" inputModalities must contain only \"text\" and \"image\"",
                model.id
            ));
        }
        {
            let mut unique = std::collections::HashSet::new();
            if input_modalities.iter().any(|m| !unique.insert(m)) {
                return Err(format!(
                    "llm-deepseek: catalog model \"{}\" inputModalities must not contain duplicates",
                    model.id
                ));
            }
        }
        let has_image = input_modalities.iter().any(|modality| modality == "image");
        if model.extra.contains_key("imageMaxBytes") {
            return Err(
                "llm-deepseek: replace model imageMaxBytes with imageTargetBytes for the encoded-byte target"
                    .into(),
            );
        }
        if !has_image && (model.image_pixel_budget.is_some() || model.image_target_bytes.is_some())
        {
            return Err(format!(
                "llm-deepseek: text-only catalog model \"{}\" cannot declare image request limits",
                model.id
            ));
        }
        let image_pixel_budget = match &model.image_pixel_budget {
            None => None,
            Some(Value::String(text)) if text == "low" => {
                Some(ImagePixelBudget::Low(ImagePixelBudgetLow::Low))
            }
            Some(Value::Number(number)) => match number.as_f64() {
                Some(value) if positive_safe_integer(value) => {
                    Some(ImagePixelBudget::Pixels(value as u64))
                }
                _ => {
                    return Err(format!(
                        "llm-deepseek: catalog model \"{}\" imagePixelBudget must be \"low\" or a positive safe integer",
                        model.id
                    ));
                }
            },
            _ => {
                return Err(format!(
                    "llm-deepseek: catalog model \"{}\" imagePixelBudget must be \"low\" or a positive safe integer",
                    model.id
                ));
            }
        };
        if let Some(target) = model.image_target_bytes {
            if !positive_safe_integer(target) || target > MAX_IMAGE_BYTES as f64 {
                return Err(format!(
                    "llm-deepseek: catalog model \"{}\" imageTargetBytes must be a positive safe integer no greater than 32 MiB",
                    model.id
                ));
            }
        }
        if let Some(update) = &model.system_prompt_update {
            if update != "in-history" {
                return Err(format!(
                    "llm-deepseek: catalog model \"{}\" systemPromptUpdate must be \"in-history\" when present",
                    model.id
                ));
            }
        }
        if let Some(update) = &model.tool_update {
            if update != "in-history" && update != "addition-only" {
                return Err(format!(
                    "llm-deepseek: catalog model \"{}\" toolUpdate must be \"in-history\" or \"addition-only\" when present",
                    model.id
                ));
            }
        }
        if !seen.insert(model.id.clone()) {
            return Err(format!(
                "llm-deepseek: duplicate catalog model \"{}\"",
                model.id
            ));
        }
        out.push(DeepSeekCatalogModel {
            id: model.id.clone(),
            name: model.name.clone(),
            description: model.description.clone(),
            context_window: model.context_window.map(|value| value as u64),
            max_tokens: model.max_tokens.map(|value| value as u64),
            system_prompt_update: model.system_prompt_update.clone(),
            tool_update: model.tool_update.as_deref().map(|update| match update {
                "in-history" => ToolUpdate::InHistory,
                _ => ToolUpdate::AdditionOnly,
            }),
            input_modalities: Some(
                input_modalities
                    .iter()
                    .map(|modality| {
                        if modality == "image" {
                            ModelModality::Image
                        } else {
                            ModelModality::Text
                        }
                    })
                    .collect(),
            ),
            image_pixel_budget: if has_image { image_pixel_budget } else { None },
            image_target_bytes: if has_image {
                Some(
                    model
                        .image_target_bytes
                        .map(|value| value as u64)
                        .unwrap_or(super::request_pricing::DEFAULT_REQUEST_IMAGE_TARGET_BYTES),
                )
            } else {
                None
            },
        });
    }
    Ok(out)
}

/// The one explicit resolve step from raw config to validated protocol
/// settings. `environment_base_url` is the trusted launch layer's
/// `DEEPSEEK_BASE_URL` when present.
pub fn resolve_adapter_options(
    config: &DeepSeekOptions,
    environment_base_url: Option<&str>,
) -> Result<DeepSeekConnectionOptions, String> {
    if config.protocol.is_some() {
        return Err(
            "llm-deepseek: protocol is not configurable; remove it and use a Messages-compatible baseURL"
                .into(),
        );
    }
    if config.thinking.as_deref() == Some("disabled")
        && config.reasoning_effort.is_some()
        && config.reasoning_effort.as_deref() != Some("off")
    {
        return Err(
            "llm-deepseek: only reasoningEffort \"off\" can be configured when thinking is disabled"
                .into(),
        );
    }
    if let Some(window) = config.default_context_window {
        if window.fract() != 0.0 || window <= 0.0 || !window.is_finite() {
            return Err("llm-deepseek: defaultContextWindow must be a positive integer".into());
        }
    }
    if let Some(max_tokens) = config.max_tokens {
        if !positive_safe_integer(max_tokens) {
            return Err("llm-deepseek: maxTokens must be a positive safe integer".into());
        }
    }
    let stream_idle_timeout_ms =
        config.stream_idle_timeout_ms.unwrap_or(DEFAULT_STREAM_IDLE_TIMEOUT_MS as f64);
    if !stream_idle_timeout_ms.is_finite()
        || stream_idle_timeout_ms <= 0.0
        || stream_idle_timeout_ms > MAX_TIMER_DELAY_MS as f64
    {
        return Err(format!(
            "llm-deepseek: streamIdleTimeoutMs must be a positive finite number no greater than {MAX_TIMER_DELAY_MS}"
        ));
    }
    let max_request_files_bytes = config
        .max_request_files_bytes
        .unwrap_or(DEFAULT_MAX_REQUEST_FILES_BYTES as f64);
    if !positive_safe_integer(max_request_files_bytes) {
        return Err("llm-deepseek: maxRequestFilesBytes must be a positive safe integer".into());
    }
    let max_inline_request_image_bytes = config
        .max_inline_request_image_bytes
        .unwrap_or(DEFAULT_MAX_INLINE_REQUEST_IMAGE_BYTES as f64);
    if !positive_safe_integer(max_inline_request_image_bytes) {
        return Err(
            "llm-deepseek: maxInlineRequestImageBytes must be a positive safe integer".into(),
        );
    }
    let max_images_per_request = config
        .max_images_per_request
        .unwrap_or(DEFAULT_MAX_IMAGES_PER_REQUEST as f64);
    if !positive_safe_integer(max_images_per_request) {
        return Err("llm-deepseek: maxImagesPerRequest must be a positive safe integer".into());
    }
    let image_offload_byte_quantum = config
        .image_offload_byte_quantum
        .unwrap_or(DEFAULT_IMAGE_OFFLOAD_BYTE_QUANTUM as f64);
    if !positive_safe_integer(image_offload_byte_quantum) {
        return Err("llm-deepseek: imageOffloadByteQuantum must be a positive safe integer".into());
    }
    if image_offload_byte_quantum > max_request_files_bytes {
        return Err(
            "llm-deepseek: imageOffloadByteQuantum must not exceed maxRequestFilesBytes".into(),
        );
    }
    let inline_image_offload_byte_quantum = config
        .inline_image_offload_byte_quantum
        .unwrap_or(DEFAULT_INLINE_IMAGE_OFFLOAD_BYTE_QUANTUM as f64);
    if !positive_safe_integer(inline_image_offload_byte_quantum) {
        return Err(
            "llm-deepseek: inlineImageOffloadByteQuantum must be a positive safe integer".into(),
        );
    }
    if inline_image_offload_byte_quantum > max_inline_request_image_bytes {
        return Err(
            "llm-deepseek: inlineImageOffloadByteQuantum must not exceed maxInlineRequestImageBytes"
                .into(),
        );
    }
    let image_offload_count_quantum = config
        .image_offload_count_quantum
        .unwrap_or(DEFAULT_IMAGE_OFFLOAD_COUNT_QUANTUM as f64);
    if !positive_safe_integer(image_offload_count_quantum) {
        return Err(
            "llm-deepseek: imageOffloadCountQuantum must be a positive safe integer".into(),
        );
    }
    if image_offload_count_quantum > max_images_per_request {
        return Err(
            "llm-deepseek: imageOffloadCountQuantum must not exceed maxImagesPerRequest".into(),
        );
    }
    let file_upload_concurrency = config
        .file_upload_concurrency
        .unwrap_or(MAX_FILE_UPLOAD_CONCURRENCY as f64);
    if file_upload_concurrency.fract() != 0.0
        || file_upload_concurrency < 1.0
        || file_upload_concurrency > MAX_FILE_UPLOAD_CONCURRENCY as f64
    {
        return Err(format!(
            "llm-deepseek: fileUploadConcurrency must be an integer from 1 through {MAX_FILE_UPLOAD_CONCURRENCY}"
        ));
    }
    let file_upload_max_retries = config
        .file_upload_max_retries
        .unwrap_or(MAX_FILE_UPLOAD_RETRIES as f64);
    if file_upload_max_retries.fract() != 0.0
        || file_upload_max_retries < 0.0
        || file_upload_max_retries > MAX_FILE_UPLOAD_RETRIES as f64
    {
        return Err(format!(
            "llm-deepseek: fileUploadMaxRetries must be an integer from 0 through {MAX_FILE_UPLOAD_RETRIES}"
        ));
    }
    let file_upload_retry_delay_ms = config
        .file_upload_retry_delay_ms
        .unwrap_or(DEFAULT_FILE_UPLOAD_RETRY_DELAY_MS as f64);
    if file_upload_retry_delay_ms.fract() != 0.0
        || file_upload_retry_delay_ms < 1.0
        || file_upload_retry_delay_ms > MAX_TIMER_DELAY_MS as f64
    {
        return Err(format!(
            "llm-deepseek: fileUploadRetryDelayMs must be an integer from 1 through {MAX_TIMER_DELAY_MS}"
        ));
    }
    let files_api_timeout_ms =
        config.files_api_timeout_ms.unwrap_or(DEFAULT_FILES_API_TIMEOUT_MS as f64);
    if !files_api_timeout_ms.is_finite()
        || files_api_timeout_ms <= 0.0
        || files_api_timeout_ms > MAX_TIMER_DELAY_MS as f64
    {
        return Err(format!(
            "llm-deepseek: filesApiTimeoutMs must be a positive finite number no greater than {MAX_TIMER_DELAY_MS}"
        ));
    }
    let file_expires_after_seconds = config
        .file_expires_after_seconds
        .unwrap_or(DEFAULT_FILE_EXPIRY_SECONDS as f64);
    if !positive_safe_integer(file_expires_after_seconds)
        || file_expires_after_seconds < 3_600.0
        || file_expires_after_seconds > 2_592_000.0
    {
        return Err(
            "llm-deepseek: fileExpiresAfterSeconds must be an integer from 3600 through 2592000"
                .into(),
        );
    }
    let file_refresh_margin_seconds = config
        .file_refresh_margin_seconds
        .unwrap_or(DEFAULT_FILE_REFRESH_MARGIN_SECONDS as f64);
    if !(file_refresh_margin_seconds.is_finite()
        && file_refresh_margin_seconds.fract() == 0.0
        && file_refresh_margin_seconds >= 0.0
        && file_refresh_margin_seconds < file_expires_after_seconds)
    {
        return Err(
            "llm-deepseek: fileRefreshMarginSeconds must be a non-negative integer below fileExpiresAfterSeconds"
                .into(),
        );
    }
    let file_quota_cleanup_batch = config
        .file_quota_cleanup_batch
        .unwrap_or(DEFAULT_FILE_QUOTA_CLEANUP_BATCH as f64);
    if !positive_safe_integer(file_quota_cleanup_batch)
        || file_quota_cleanup_batch > 1_000.0
    {
        return Err(
            "llm-deepseek: fileQuotaCleanupBatch must be an integer from 1 through 1000".into(),
        );
    }
    let base_url = config
        .base_url
        .clone()
        .or_else(|| environment_base_url.map(str::to_owned))
        .unwrap_or_else(|| PUBLIC_BASE_URL.into());
    let parsed = url::Url::parse(&base_url)
        .map_err(|_| invalid_base_url_message())?;
    if !(parsed.scheme() == "http" || parsed.scheme() == "https")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(invalid_base_url_message());
    }
    let retry_policy = resolve_retry_policy(config.retry_policy.as_ref()).map_err(|error| {
        format!("llm-deepseek: retryPolicy {}", error.failure.message)
    })?;
    Ok(DeepSeekConnectionOptions {
        base_url,
        defaults: RequestDefaults {
            thinking: config.thinking.clone(),
            reasoning_effort: config.reasoning_effort.clone(),
        },
        max_tokens: config.max_tokens.map(|value| value as u64).unwrap_or(DEFAULT_MAX_TOKENS),
        default_context_window: config
            .default_context_window
            .map(|value| value as u64)
            .unwrap_or(DEFAULT_CONTEXT_WINDOW),
        models: resolve_models(config.models.as_deref())?,
        stream_idle_timeout_ms: stream_idle_timeout_ms as u64,
        max_request_files_bytes: max_request_files_bytes as u64,
        max_inline_request_image_bytes: max_inline_request_image_bytes as u64,
        max_images_per_request: max_images_per_request as u64,
        image_offload_byte_quantum: image_offload_byte_quantum as u64,
        inline_image_offload_byte_quantum: inline_image_offload_byte_quantum as u64,
        image_offload_count_quantum: image_offload_count_quantum as u64,
        files_api_timeout_ms: files_api_timeout_ms as u64,
        file_policy: DeepSeekFilePolicy {
            upload_concurrency: file_upload_concurrency as usize,
            upload_timeout_ms: files_api_timeout_ms as u64,
            expires_after_seconds: file_expires_after_seconds as u64,
            refresh_margin_seconds: file_refresh_margin_seconds as u64,
            quota_cleanup_batch: file_quota_cleanup_batch as u64,
            upload_max_retries: file_upload_max_retries as u32,
            upload_retry_delay_ms: file_upload_retry_delay_ms as u64,
        },
        retry_policy,
    })
}

fn invalid_base_url_message() -> String {
    "llm-deepseek: Messages baseURL must be an HTTP(S) root without credentials, query, or fragment"
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_catalog_matches_default_resolution() {
        let resolved = resolve_adapter_options(&DeepSeekOptions::default(), None).unwrap();
        assert!(is_built_in_catalog(&resolved.models));
        assert_eq!(resolved.models.len(), 2);
        assert_eq!(resolved.base_url, "https://api.deepseek.com/anthropic");
        let flash = &resolved.models[0];
        assert_eq!(flash.context_window, Some(1_048_576));
        assert_eq!(flash.system_prompt_update.as_deref(), Some("in-history"));
        assert_eq!(flash.tool_update, Some(ToolUpdate::AdditionOnly));
        assert!(
            flash
                .input_modalities
                .as_ref()
                .is_some_and(|m| m.contains(&ModelModality::Image))
        );
        // The oracle default for inputModalities is ["text"], so the pro model is text-only.
        let pro = &resolved.models[1];
        assert_eq!(pro.input_modalities, Some(vec![ModelModality::Text]));
        assert_eq!(pro.image_target_bytes, None);
    }

    #[test]
    fn oracle_exact_validation_messages() {
        let mut options = DeepSeekOptions::default();
        options.protocol = Some(Value::Null);
        assert_eq!(
            resolve_adapter_options(&options, None).unwrap_err(),
            "llm-deepseek: protocol is not configurable; remove it and use a Messages-compatible baseURL"
        );
        let mut options = DeepSeekOptions::default();
        options.thinking = Some("disabled".into());
        options.reasoning_effort = Some("high".into());
        assert_eq!(
            resolve_adapter_options(&options, None).unwrap_err(),
            "llm-deepseek: only reasoningEffort \"off\" can be configured when thinking is disabled"
        );
        let mut options = DeepSeekOptions::default();
        options.models = Some(vec![CatalogModelInput {
            id: "x".into(),
            extra: {
                let mut extra = Map::new();
                extra.insert("imageDetail".into(), Value::String("high".into()));
                extra
            },
            ..CatalogModelInput::default()
        }]);
        assert_eq!(
            resolve_adapter_options(&options, None).unwrap_err(),
            "llm-deepseek: catalog model imageDetail is no longer supported; use imagePixelBudget"
        );
    }

    #[test]
    fn environment_base_url_is_honored_below_explicit_config() {
        let resolved = resolve_adapter_options(
            &DeepSeekOptions::default(),
            Some("https://gateway.internal/anthropic"),
        )
        .unwrap();
        assert_eq!(resolved.base_url, "https://gateway.internal/anthropic");
        let mut options = DeepSeekOptions::default();
        options.base_url = Some("https://explicit.example.com".into());
        let resolved =
            resolve_adapter_options(&options, Some("https://gateway.internal")).unwrap();
        assert_eq!(resolved.base_url, "https://explicit.example.com");
    }
}
