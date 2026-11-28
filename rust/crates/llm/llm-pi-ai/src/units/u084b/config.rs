//! Configuration schema and provider-profile validation for the pi-ai adapter.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::units::u084a::model::{catalog_models, catalog_provider};
use crate::units::u084c::pi::{PiModel, PiProvider, THINKING_LEVELS};
use crate::units::u084c::provider::{
    PiAiCatalogError, build_provider_with_catalog, pi_model_from_catalog, pi_provider_from_catalog,
    supported_protocols,
};

pub const DEFAULT_STREAM_IDLE_TIMEOUT_MS: f64 = 300_000.0;
pub const DEFAULT_MAX_REQUEST_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
pub const DEFAULT_MAX_REQUEST_IMAGES: u64 = 50;
pub const DEFAULT_IMAGE_OFFLOAD_COUNT_QUANTUM: u64 = 10;
pub const DEFAULT_REQUEST_IMAGE_BUDGET_COUNT: u64 = 20;
pub const DEFAULT_REQUEST_IMAGE_PIXEL_BUDGET: u64 = 2048 * 2048;
pub const DEFAULT_REQUEST_IMAGE_MAX_BYTES: u64 = 1024 * 1024;
pub const DEFAULT_CONTEXT_WINDOW: u64 = 1_000_000;
pub const DEFAULT_MAX_TOKENS: u64 = 128_000;
pub const MAX_TIMER_DELAY_MS: u64 = 2_147_483_647;
pub const DEFAULT_INPUT: [&str; 1] = ["text"];

pub type PiAiModality = String;
pub type PiAiCompatProfile = Map<String, Value>;
pub type PiAiReasoningEfforts = IndexMap<String, Option<String>>;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ThinkingBudgets {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minimal: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub low: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub medium: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub high: Option<f64>,
}

/// Configuration shared by one `models` entry or `modelOverrides` value.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PiAiModelOverride {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "contextWindow")]
    pub context_window: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "maxTokens")]
    pub max_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<Vec<PiAiModality>>,
    /// `false`, an effort map, or null/empty input retained for validation.
    #[serde(skip_serializing_if = "Option::is_none", rename = "reasoningEfforts")]
    pub reasoning_efforts: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compat: Option<PiAiCompatProfile>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// One configured model entry: an id plus catalog fields it overrides.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PiAiModelProfile {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "contextWindow")]
    pub context_window: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "maxTokens")]
    pub max_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<Vec<PiAiModality>>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "reasoningEfforts")]
    pub reasoning_efforts: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compat: Option<PiAiCompatProfile>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl From<(String, PiAiModelOverride)> for PiAiModelProfile {
    fn from((id, value): (String, PiAiModelOverride)) -> Self {
        Self {
            id,
            name: value.name,
            context_window: value.context_window,
            max_tokens: value.max_tokens,
            input: value.input,
            reasoning_efforts: value.reasoning_efforts,
            compat: value.compat,
            extra: value.extra,
        }
    }
}

/// Bounded exponential backoff configuration.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BackoffConfig {
    #[serde(skip_serializing_if = "Option::is_none", rename = "initialDelayMs")]
    pub initial_delay_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "maxDelayMs")]
    pub max_delay_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "jitterRatio")]
    pub jitter_ratio: Option<f64>,
}

/// Provider-owned model-request retry configuration.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "mode")]
pub enum RetryPolicyConfig {
    #[serde(rename = "normal")]
    Normal {
        #[serde(skip_serializing_if = "Option::is_none", rename = "maxRetries")]
        max_retries: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none", rename = "retryableCodes")]
        retryable_codes: Option<Vec<String>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        backoff: Option<BackoffConfig>,
    },
    #[serde(rename = "always")]
    Always {
        #[serde(skip_serializing_if = "Option::is_none")]
        backoff: Option<BackoffConfig>,
    },
}

/// Fully resolved immutable retry policy captured with a route.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "mode")]
pub enum ResolvedRetryPolicy {
    #[serde(rename = "normal")]
    Normal {
        #[serde(rename = "maxRetries")]
        max_retries: u64,
        #[serde(rename = "retryableCodes")]
        retryable_codes: Vec<String>,
        #[serde(rename = "initialDelayMs")]
        initial_delay_ms: f64,
        #[serde(rename = "maxDelayMs")]
        max_delay_ms: f64,
        #[serde(rename = "jitterRatio")]
        jitter_ratio: f64,
    },
    #[serde(rename = "always")]
    Always {
        #[serde(rename = "initialDelayMs")]
        initial_delay_ms: f64,
        #[serde(rename = "maxDelayMs")]
        max_delay_ms: f64,
        #[serde(rename = "jitterRatio")]
        jitter_ratio: f64,
    },
}

const DEFAULT_MAX_RETRIES: u64 = 5;
const DEFAULT_INITIAL_DELAY_MS: f64 = 500.0;
const DEFAULT_MAX_DELAY_MS: f64 = 10_000.0;
const DEFAULT_JITTER_RATIO: f64 = 0.1;
const DEFAULT_RETRYABLE_CODES: [&str; 5] = [
    "EMPTY_RESPONSE",
    "RATE_LIMIT",
    "SERVER",
    "TIMEOUT",
    "TRANSPORT",
];

fn retry_error(path: &str, detail: impl AsRef<str>) -> String {
    format!("{path} {}", detail.as_ref())
}

fn resolve_backoff(config: Option<BackoffConfig>, path: &str) -> Result<(f64, f64, f64), String> {
    let initial = config
        .and_then(|c| c.initial_delay_ms)
        .unwrap_or(DEFAULT_INITIAL_DELAY_MS);
    let max = config
        .and_then(|c| c.max_delay_ms)
        .unwrap_or(DEFAULT_MAX_DELAY_MS);
    let jitter = config
        .and_then(|c| c.jitter_ratio)
        .unwrap_or(DEFAULT_JITTER_RATIO);
    if !initial.is_finite() || initial <= 0.0 || initial > MAX_TIMER_DELAY_MS as f64 {
        return Err(retry_error(
            path,
            &format!(
                ".initialDelayMs must be a positive finite number no greater than {MAX_TIMER_DELAY_MS}"
            ),
        ));
    }
    if !max.is_finite() || max <= 0.0 || max > MAX_TIMER_DELAY_MS as f64 {
        return Err(retry_error(
            path,
            &format!(
                ".maxDelayMs must be a positive finite number no greater than {MAX_TIMER_DELAY_MS}"
            ),
        ));
    }
    if initial > max {
        return Err(retry_error(
            path,
            ".initialDelayMs must be less than or equal to maxDelayMs",
        ));
    }
    if !jitter.is_finite() || !(0.0..=1.0).contains(&jitter) {
        return Err(retry_error(path, ".jitterRatio must be between 0 and 1"));
    }
    Ok((initial, max, jitter))
}

/// Validate, default, and detach one provider-owned retry policy.
pub fn resolve_retry_policy_exact(
    config: Option<&RetryPolicyConfig>,
    path: &str,
) -> Result<ResolvedRetryPolicy, String> {
    let Some(config) = config else {
        let (initial_delay_ms, max_delay_ms, jitter_ratio) =
            resolve_backoff(None, &format!("{path}.backoff"))?;
        return Ok(ResolvedRetryPolicy::Normal {
            max_retries: DEFAULT_MAX_RETRIES,
            retryable_codes: DEFAULT_RETRYABLE_CODES
                .iter()
                .map(|code| (*code).into())
                .collect(),
            initial_delay_ms,
            max_delay_ms,
            jitter_ratio,
        });
    };
    match config {
        RetryPolicyConfig::Normal {
            max_retries,
            retryable_codes,
            backoff,
        } => {
            let max_retries_value = max_retries.unwrap_or(DEFAULT_MAX_RETRIES);
            let codes = retryable_codes.clone().unwrap_or_else(|| {
                DEFAULT_RETRYABLE_CODES
                    .iter()
                    .map(|code| (*code).into())
                    .collect()
            });
            if codes.is_empty() {
                return Err(format!("{path}.retryableCodes must not be empty"));
            }
            if codes.iter().any(|code| code.is_empty()) {
                return Err(format!(
                    "{path}.retryableCodes must contain only non-empty strings"
                ));
            }
            let mut unique = std::collections::HashSet::new();
            if codes.iter().any(|code| !unique.insert(code)) {
                return Err(format!("{path}.retryableCodes must not contain duplicates"));
            }
            let (initial_delay_ms, max_delay_ms, jitter_ratio) =
                resolve_backoff(*backoff, &format!("{path}.backoff"))?;
            Ok(ResolvedRetryPolicy::Normal {
                max_retries: max_retries_value,
                retryable_codes: codes,
                initial_delay_ms,
                max_delay_ms,
                jitter_ratio,
            })
        }
        RetryPolicyConfig::Always { backoff } => {
            let (initial_delay_ms, max_delay_ms, jitter_ratio) =
                resolve_backoff(*backoff, &format!("{path}.backoff"))?;
            Ok(ResolvedRetryPolicy::Always {
                initial_delay_ms,
                max_delay_ms,
                jitter_ratio,
            })
        }
    }
}

/// Configuration for one pi-ai provider route; the providers dict key is the route.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PiAiProviderProfile {
    #[serde(skip_serializing_if = "Option::is_none", rename = "apiKeyEnv")]
    pub api_key_env: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "displayName")]
    pub display_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "baseURL")]
    pub base_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub models: Option<Vec<PiAiModelProfile>>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "modelOverrides")]
    pub model_overrides: Option<IndexMap<String, PiAiModelOverride>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compat: Option<PiAiCompatProfile>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        rename = "defaultContextWindow"
    )]
    pub default_context_window: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "defaultMaxTokens")]
    pub default_max_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "defaultInput")]
    pub default_input: Option<Vec<PiAiModality>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub headers: Option<IndexMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "thinkingBudgets")]
    pub thinking_budgets: Option<ThinkingBudgets>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "cacheRetention")]
    pub cache_retention: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transport: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "timeoutMs")]
    pub timeout_ms: Option<f64>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        rename = "websocketConnectTimeoutMs"
    )]
    pub websocket_connect_timeout_ms: Option<f64>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        rename = "streamIdleTimeoutMs"
    )]
    pub stream_idle_timeout_ms: Option<f64>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        rename = "maxRequestImageBytes"
    )]
    pub max_request_image_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "maxRequestImages")]
    pub max_request_images: Option<u64>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        rename = "imageOffloadCountQuantum"
    )]
    pub image_offload_count_quantum: Option<u64>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        rename = "requestImageBudgetCount"
    )]
    pub request_image_budget_count: Option<u64>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        rename = "requestImagePixelBudget"
    )]
    pub request_image_pixel_budget: Option<u64>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        rename = "requestImageMaxDimension"
    )]
    pub request_image_max_dimension: Option<u64>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        rename = "requestImageMaxBytes"
    )]
    pub request_image_max_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "retryPolicy")]
    pub retry_policy: Option<RetryPolicyConfig>,
    /// Unknown/legacy members are retained so validation can reject removed
    /// fields instead of serde silently erasing them.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Validated profile with its route stamped and every adapter-owned default resolved.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedPiAiProviderProfile {
    pub provider: String,
    #[serde(rename = "displayName")]
    pub display_name: String,
    #[serde(skip_serializing_if = "Option::is_none", rename = "apiKeyEnv")]
    pub api_key_env: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "baseURL")]
    pub base_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compat: Option<PiAiCompatProfile>,
    #[serde(rename = "defaultContextWindow")]
    pub default_context_window: u64,
    #[serde(rename = "defaultMaxTokens")]
    pub default_max_tokens: u64,
    #[serde(rename = "defaultInput")]
    pub default_input: Vec<PiAiModality>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub headers: Option<IndexMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "thinkingBudgets")]
    pub thinking_budgets: Option<ThinkingBudgets>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "cacheRetention")]
    pub cache_retention: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transport: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "timeoutMs")]
    pub timeout_ms: Option<f64>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        rename = "websocketConnectTimeoutMs"
    )]
    pub websocket_connect_timeout_ms: Option<f64>,
    #[serde(rename = "streamIdleTimeoutMs")]
    pub stream_idle_timeout_ms: f64,
    #[serde(rename = "maxRequestImageBytes")]
    pub max_request_image_bytes: u64,
    #[serde(rename = "maxRequestImages")]
    pub max_request_images: u64,
    #[serde(rename = "imageOffloadCountQuantum")]
    pub image_offload_count_quantum: u64,
    #[serde(rename = "requestImageBudgetCount")]
    pub request_image_budget_count: u64,
    #[serde(rename = "requestImagePixelBudget")]
    pub request_image_pixel_budget: u64,
    #[serde(
        skip_serializing_if = "Option::is_none",
        rename = "requestImageMaxDimension"
    )]
    pub request_image_max_dimension: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "maxImageBytes")]
    pub max_image_bytes: Option<u64>,
    #[serde(rename = "retryPolicy")]
    pub retry_policy: ResolvedRetryPolicy,
    #[serde(skip)]
    pub pi_provider: Option<PiProvider>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "catalogError")]
    pub catalog_error: Option<String>,
    #[serde(rename = "modelErrors")]
    pub model_errors: IndexMap<String, String>,
    #[serde(rename = "configuredMaxTokens")]
    pub configured_max_tokens: IndexMap<String, u64>,
}

/// Plugin configuration: provider routes owned by this instance.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Config {
    #[serde(default)]
    pub providers: IndexMap<String, PiAiProviderProfile>,
}

pub type Options = Config;

/// Reject new or changed provider profiles that cannot be served. Unchanged
/// stored profiles may carry deferred catalog diagnostics and do not block
/// edits elsewhere.
pub fn assert_serviceable(config: &Options, previous: Option<&Options>) -> Result<(), String> {
    let mut changed = IndexMap::new();
    for (provider, profile) in &config.providers {
        let same = previous
            .and_then(|previous| previous.providers.get(provider))
            .is_some_and(|old| {
                serde_json::to_value(old).ok() == serde_json::to_value(profile).ok()
            });
        if !same {
            changed.insert(provider.clone(), profile.clone());
        }
    }
    resolve_profiles(&changed, "strict").map(|_| ())
}

/// Reject removed pre-release profile fields and name their replacements.
pub fn reject_removed_fields(provider: &str, source: &PiAiProviderProfile) -> Result<(), String> {
    if source.extra.contains_key("provider") {
        return Err(format!(
            "llm-pi-ai: provider \"{provider}\" sets \"provider\", which moved to the providers dict key"
        ));
    }
    if source.extra.contains_key("maxRetries") || source.extra.contains_key("maxRetryDelayMs") {
        return Err(format!(
            "llm-pi-ai: provider \"{provider}\" sets maxRetries or maxRetryDelayMs, which were removed; compose agent recovery with dsh-llm-retry"
        ));
    }
    Ok(())
}

fn valid_header_name(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}

fn valid_header_value(value: &str) -> bool {
    value
        .chars()
        .all(|ch| ch != '\0' && ch != '\r' && ch != '\n' && (ch as u32) <= 0xff)
}

/// Reject a profile header Fetch cannot put on a provider request.
pub fn assert_valid_headers(
    provider: &str,
    headers: Option<&IndexMap<String, String>>,
) -> Result<(), String> {
    for (name, value) in headers.into_iter().flatten() {
        if !valid_header_name(name) || !valid_header_value(value) {
            return Err(format!(
                "llm-pi-ai: provider \"{provider}\" header \"{name}\" is not valid for Fetch; use a valid HTTP field name and a single-line value representable as bytes"
            ));
        }
    }
    Ok(())
}

fn invalid(provider: &str, detail: impl AsRef<str>) -> PiAiCatalogError {
    PiAiCatalogError::invalid(provider, detail)
}

const COMPLETIONS_OFFERED: &[&str] = &[
    "supportsStore",
    "supportsDeveloperRole",
    "supportsReasoningEffort",
    "supportsUsageInStreaming",
    "supportsFinishReason",
    "maxTokensField",
    "requiresToolResultName",
    "requiresAssistantAfterToolResult",
    "requiresThinkingAsText",
    "requiresReasoningContentOnAssistantMessages",
    "thinkingFormat",
    "chatTemplateKwargs",
    "chatTemplateArgs",
    "supportsThinkingTokenBudget",
    "thinkingTokenBudgetField",
    "vllmPriority",
    "supportsStrictMode",
    "cacheControlFormat",
    "supportsLongCacheRetention",
];
const COMPLETIONS_WITHHELD: &[&str] = &[
    "openRouterRouting",
    "vercelGatewayRouting",
    "zaiToolStream",
    "supportsOpenAIGrammarTools",
    "sendSessionAffinityHeaders",
    "supportsMidConvoSystemMessages",
    "supportsMidConvoToolAdditions",
    "sessionAffinityFormat",
];
const RESPONSES_OFFERED: &[&str] = &[
    "supportsDeveloperRole",
    "supportsMaxOutputTokens",
    "supportsStrictMode",
    "supportsLongCacheRetention",
];
const RESPONSES_WITHHELD: &[&str] = &[
    "sessionAffinityFormat",
    "supportsOpenAIGrammarTools",
    "supportsAdditionalTools",
    "supportsToolSearch",
    "supportsExplicitPromptCacheMode",
    "supportsMidConvoSystemMessages",
    "supportsMidConvoEffort",
];
const ANTHROPIC_OFFERED: &[&str] = &[
    "supportsEagerToolInputStreaming",
    "supportsLongCacheRetention",
    "supportsCacheControlOnTools",
    "supportsTemperature",
    "forceAdaptiveThinking",
    "allowEmptySignature",
    "supportsStrictTools",
];
const ANTHROPIC_WITHHELD: &[&str] = &[
    "sendSessionAffinityHeaders",
    "sessionAffinityFormat",
    "supportsMidConvoSystemMessages",
    "supportsMidConvoToolChanges",
    "supportsMidConvoEffort",
    "allowedFallbackModels",
];
const BEDROCK_OFFERED: &[&str] = &["supportsStrictMode"];
const MISTRAL_WITHHELD: &[&str] = &["supportsMidConvoSystemMessages"];

fn compat_gate(api: &str) -> Option<(&'static [&'static str], &'static [&'static str])> {
    match api {
        "openai-completions" => Some((COMPLETIONS_OFFERED, COMPLETIONS_WITHHELD)),
        "openai-responses" | "azure-openai-responses" | "openai-codex-responses" => {
            Some((RESPONSES_OFFERED, RESPONSES_WITHHELD))
        }
        "anthropic-messages" => Some((ANTHROPIC_OFFERED, ANTHROPIC_WITHHELD)),
        "bedrock-converse-stream" => Some((BEDROCK_OFFERED, &[])),
        "mistral-conversations" => Some((&[], MISTRAL_WITHHELD)),
        _ => None,
    }
}

/// The protocols offering one compat field, in COMPAT_GATES order.
pub fn compat_protocols(field: &str) -> Vec<&'static str> {
    [
        "mistral-conversations",
        "openai-completions",
        "openai-responses",
        "azure-openai-responses",
        "openai-codex-responses",
        "anthropic-messages",
        "bedrock-converse-stream",
    ]
    .into_iter()
    .filter(|api| compat_gate(api).is_some_and(|(offered, _)| offered.contains(&field)))
    .collect()
}

/// The compat fields one protocol offers.
pub fn offered_compat_fields(api: &str) -> Vec<&'static str> {
    compat_gate(api)
        .map(|(offered, _)| offered.to_vec())
        .unwrap_or_default()
}

/// Every offered field name, deduplicated in gate order.
pub fn all_offered_compat_fields() -> Vec<&'static str> {
    let mut fields = Vec::new();
    for api in [
        "mistral-conversations",
        "openai-completions",
        "openai-responses",
        "azure-openai-responses",
        "openai-codex-responses",
        "anthropic-messages",
        "bedrock-converse-stream",
    ] {
        for field in offered_compat_fields(api) {
            if !fields.contains(&field) {
                fields.push(field);
            }
        }
    }
    fields
}

fn compat_declared_anywhere(field: &str) -> bool {
    [
        COMPLETIONS_OFFERED,
        COMPLETIONS_WITHHELD,
        RESPONSES_OFFERED,
        RESPONSES_WITHHELD,
        ANTHROPIC_OFFERED,
        ANTHROPIC_WITHHELD,
        BEDROCK_OFFERED,
        MISTRAL_WITHHELD,
    ]
    .iter()
    .any(|list| list.contains(&field))
}

/// Reject a compat key no protocol offers, before any model protocol resolves.
pub fn assert_offered_compat_fields(
    provider: &str,
    site: &str,
    compat: Option<&PiAiCompatProfile>,
) -> Result<(), PiAiCatalogError> {
    for (field, value) in compat.into_iter().flatten() {
        if compat_protocols(field).is_empty() {
            if compat_declared_anywhere(field) {
                return Err(invalid(
                    provider,
                    format!(
                        "{site} sets compat \"{field}\", which is not configurable here: pi-ai's installed catalog sets it for the vendors that need it, so name that provider as the route instead"
                    ),
                ));
            }
            return Err(invalid(
                provider,
                format!(
                    "{site} sets compat \"{field}\", which no wire protocol declares; the configurable switches are {}",
                    all_offered_compat_fields().join(", ")
                ),
            ));
        }
        if value.is_null() {
            return Err(invalid(
                provider,
                format!(
                    "{site} sets compat \"{field}\" with no value; give it one, or remove the key to leave the field to the next layer — the installed catalog entry, then pi-ai's own detection"
                ),
            ));
        }
    }
    Ok(())
}

fn configured_compat_entries(compat: Option<&PiAiCompatProfile>) -> Vec<(&String, &Value)> {
    compat
        .into_iter()
        .flatten()
        .filter(|(_, value)| !(value.is_object() && value.as_object().is_some_and(Map::is_empty)))
        .collect()
}

fn resolve_model_reasoning(
    provider: &str,
    entry: &PiAiModelProfile,
    base: Option<&PiModel>,
) -> Result<(bool, Option<IndexMap<String, Option<String>>>), PiAiCatalogError> {
    let Some(efforts) = &entry.reasoning_efforts else {
        return Ok((base.is_some_and(|base| base.reasoning), None));
    };
    if efforts.as_bool() == Some(false) {
        return Ok((false, None));
    }
    if efforts.is_null() || efforts.as_object().is_some_and(Map::is_empty) {
        return Err(invalid(
            provider,
            format!(
                "model \"{}\" has an empty reasoningEfforts; declare the offered levels, set false for a non-reasoning model, or omit the field to keep the installed catalog's capability",
                entry.id
            ),
        ));
    }
    let Some(object) = efforts.as_object() else {
        return Err(invalid(
            provider,
            format!(
                "model \"{}\" reasoningEfforts must be false or an object",
                entry.id
            ),
        ));
    };
    let mut declared = Vec::new();
    for level in THINKING_LEVELS {
        if let Some(wire) = object.get(level) {
            declared.push((level, wire));
        }
    }
    for (level, wire) in &declared {
        if wire.is_null() {
            if *level != "off" {
                return Err(invalid(
                    provider,
                    format!(
                        "model \"{}\" reasoningEfforts.{level} needs the wire value dispatch should send; only \"off\" may leave it empty",
                        entry.id
                    ),
                ));
            }
        } else if wire.as_str().is_none_or(str::is_empty) {
            return Err(invalid(
                provider,
                format!(
                    "model \"{}\" reasoningEfforts.{level} must not be an empty string",
                    entry.id
                ),
            ));
        }
    }
    if !declared.iter().any(|(level, _)| *level != "off") {
        return Err(invalid(
            provider,
            format!(
                "model \"{}\" reasoningEfforts offers no level beyond \"off\"; declare a thinking level, or set reasoningEfforts to false for a non-reasoning model",
                entry.id
            ),
        ));
    }
    let mut map = IndexMap::new();
    for level in THINKING_LEVELS {
        match object.get(level) {
            None => map.insert(level.into(), None),
            Some(Value::Null) => None,
            Some(value) => map.insert(level.into(), value.as_str().map(str::to_owned)),
        };
    }
    Ok((true, Some(map)))
}

fn resolve_model_compat(
    provider: &str,
    entry: &PiAiModelProfile,
    route: Option<&PiAiCompatProfile>,
    base: Option<&PiModel>,
    api: &str,
) -> Result<Option<Map<String, Value>>, PiAiCatalogError> {
    let gate = compat_gate(api);
    let mut configured = Map::new();
    for (field, value) in configured_compat_entries(route) {
        if gate.is_some_and(|(offered, _)| offered.contains(&field.as_str())) {
            configured.insert(field.clone(), value.clone());
        }
    }
    for (field, value) in configured_compat_entries(entry.compat.as_ref()) {
        if !gate.is_some_and(|(offered, _)| offered.contains(&field.as_str())) {
            let offered = offered_compat_fields(api);
            return Err(invalid(
                provider,
                format!(
                    "model \"{}\" sets compat \"{field}\", but its api is \"{api}\", which does not take it; that switch exists on {}, and \"{api}\" offers {}",
                    entry.id,
                    compat_protocols(field).join(", "),
                    if offered.is_empty() {
                        "no configurable compat".into()
                    } else {
                        offered.join(", ")
                    }
                ),
            ));
        }
        configured.insert(field.clone(), value.clone());
    }
    if configured.is_empty() {
        return Ok(None);
    }
    let inherited = base
        .filter(|base| base.api == api)
        .and_then(|base| base.compat.clone());
    let mut compat = inherited.unwrap_or_default();
    for (field, value) in configured {
        compat.insert(field, value);
    }
    Ok(Some(compat))
}

fn declared_input(configured: Option<&Vec<String>>) -> Option<Vec<String>> {
    configured.and_then(|input| (!input.is_empty()).then(|| input.clone()))
}

/// Catalog lookup seam normally implemented by the pi-ai catalog migration
/// unit. This unit consumes it without owning catalog dispatch.
pub trait PiAiCatalogSource {
    fn provider(&self, route: &str) -> Option<PiProvider>;
    fn models(&self, route: &str) -> IndexMap<String, PiModel>;
}

/// Catalog used before integration supplies the installed pi-ai registry:
/// every route is hand-declared. Catalog-route behavior requires the real hook.
pub struct NoInstalledCatalog;

impl PiAiCatalogSource for NoInstalledCatalog {
    fn provider(&self, _route: &str) -> Option<PiProvider> {
        None
    }

    fn models(&self, _route: &str) -> IndexMap<String, PiModel> {
        IndexMap::new()
    }
}

/// The installed pi-ai catalog, served from the embedded snapshot.
///
/// Conversion happens per route on demand rather than up front: the snapshot
/// holds every cataloged model of every provider, and materializing all of
/// them into the runtime vocabulary would double the snapshot's footprint for
/// the one or two routes a profile typically names. The parsed snapshot itself
/// is shared with the adapter unit through its own `OnceLock`.
pub struct InstalledCatalog;

impl PiAiCatalogSource for InstalledCatalog {
    fn provider(&self, route: &str) -> Option<PiProvider> {
        catalog_provider(route).map(pi_provider_from_catalog)
    }

    fn models(&self, route: &str) -> IndexMap<String, PiModel> {
        catalog_models(route)
            .iter()
            .map(|(id, model)| (id.clone(), pi_model_from_catalog(model)))
            .collect()
    }
}

/// Simple integration/testing catalog backed by provider values.
pub struct StaticCatalog {
    pub providers: IndexMap<String, PiProvider>,
}

impl PiAiCatalogSource for StaticCatalog {
    fn provider(&self, route: &str) -> Option<PiProvider> {
        self.providers.get(route).cloned()
    }

    fn models(&self, route: &str) -> IndexMap<String, PiModel> {
        self.providers
            .get(route)
            .map(|provider| {
                provider
                    .models
                    .iter()
                    .cloned()
                    .map(|model| (model.id.clone(), model))
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// The route-level facts model materialization reads.
pub struct RouteCatalogRequest<'a> {
    pub provider: &'a str,
    pub api: Option<&'a str>,
    pub base_url: Option<&'a str>,
    pub models: Option<&'a [PiAiModelProfile]>,
    pub model_overrides: Option<&'a IndexMap<String, PiAiModelOverride>>,
    pub compat: Option<&'a PiAiCompatProfile>,
    pub default_context_window: u64,
    pub default_max_tokens: u64,
    pub default_input: &'a [String],
}

/// One route's materialized catalog plus explicitly configured request caps.
pub struct RouteCatalog {
    pub models: Vec<PiModel>,
    pub model_errors: IndexMap<String, String>,
    pub configured_max_tokens: IndexMap<String, u64>,
}

fn shared_catalog_api(defaults: &IndexMap<String, PiModel>) -> Option<String> {
    let mut apis = defaults.values().map(|model| model.api.clone());
    let first = apis.next()?;
    apis.all(|api| api == first).then_some(first)
}

/// Materialize one route's catalog by merging installed catalog defaults under
/// configured entries. Strict validation rejects all failures; deferred
/// validation retains per-model diagnostics.
pub fn resolve_route_models_with_catalog(
    request: RouteCatalogRequest<'_>,
    validation: &str,
    catalog: &dyn PiAiCatalogSource,
) -> Result<RouteCatalog, PiAiCatalogError> {
    let provider = request.provider;
    let defaults = catalog.models(provider);
    let provider_base_url = catalog
        .provider(provider)
        .and_then(|provider| provider.base_url);
    let configured = request.models.unwrap_or(&[]);
    let empty_overrides = IndexMap::new();
    let overrides = request.model_overrides.unwrap_or(&empty_overrides);
    let mut model_errors = IndexMap::new();
    for (id, override_value) in overrides {
        if id.is_empty() {
            return Err(invalid(
                provider,
                "has a modelOverrides entry with an empty model id",
            ));
        }
        if defaults.is_empty() {
            return Err(invalid(
                provider,
                format!(
                    "sets modelOverrides for \"{id}\", but the installed catalog does not describe this route; a declared route spells every model out in its models list"
                ),
            ));
        }
        if !configured.is_empty() {
            return Err(invalid(
                provider,
                format!(
                    "sets modelOverrides for \"{id}\" beside a models list; models already replaces the served catalog, so declare the fields on its entries"
                ),
            ));
        }
        if !defaults.contains_key(id) {
            let message = format!(
                "modelOverrides names \"{id}\", which the installed catalog does not describe"
            );
            if validation == "strict" {
                return Err(invalid(provider, message));
            }
            model_errors.insert(
                id.clone(),
                format!("llm-pi-ai: provider \"{provider}\" {message}"),
            );
        }
        if override_value.extra.contains_key("id") {
            return Err(invalid(
                provider,
                format!("modelOverrides entry \"{id}\" sets \"id\", which is the dict key"),
            ));
        }
    }
    let entries: Vec<PiAiModelProfile> = if !configured.is_empty() {
        configured.to_vec()
    } else {
        defaults
            .values()
            .map(|model| {
                let id = model.id.clone();
                match overrides.get(&id) {
                    Some(override_value) => PiAiModelProfile::from((id, override_value.clone())),
                    None => PiAiModelProfile {
                        id,
                        ..PiAiModelProfile::default()
                    },
                }
            })
            .collect()
    };
    if entries.is_empty() {
        return Err(invalid(
            provider,
            "resolves no models; the installed catalog does not describe this route, so its models must be listed in configuration",
        ));
    }
    let route_api = shared_catalog_api(&defaults);
    assert_offered_compat_fields(provider, "route", request.compat)?;
    let mut seen = std::collections::HashSet::new();
    let mut configured_max_tokens = IndexMap::new();
    let mut models = Vec::new();
    for entry in entries {
        let outcome = (|| -> Result<PiModel, PiAiCatalogError> {
            assert_offered_compat_fields(
                provider,
                &format!("model \"{}\"", entry.id),
                entry.compat.as_ref(),
            )?;
            if entry.id.is_empty() {
                return Err(invalid(provider, "has a model with an empty id"));
            }
            if !seen.insert(entry.id.clone()) {
                return Err(invalid(
                    provider,
                    format!("lists model \"{}\" more than once", entry.id),
                ));
            }
            if entry.input.as_ref().is_some_and(|input| {
                input
                    .iter()
                    .any(|modality| !matches!(modality.as_str(), "text" | "image"))
            }) {
                return Err(invalid(
                    provider,
                    format!(
                        "model \"{}\" input must contain only text or image",
                        entry.id
                    ),
                ));
            }
            let base = defaults.get(&entry.id).cloned();
            let api = request
                .api
                .map(str::to_owned)
                .or_else(|| base.as_ref().map(|base| base.api.clone()))
                .or_else(|| route_api.clone());
            let Some(api) = api else {
                return Err(invalid(
                    provider,
                    format!(
                        "model \"{}\" needs an api; the installed catalog does not describe it, so set the route's api to the wire protocol its endpoint speaks",
                        entry.id
                    ),
                ));
            };
            let base_url = request
                .base_url
                .map(str::to_owned)
                .or_else(|| base.as_ref().map(|base| base.base_url.clone()))
                .or_else(|| provider_base_url.clone());
            let Some(base_url) = base_url else {
                return Err(invalid(
                    provider,
                    format!(
                        "model \"{}\" needs a baseURL; the installed catalog does not describe this route",
                        entry.id
                    ),
                ));
            };
            let context_window = entry
                .context_window
                .or_else(|| base.as_ref().map(|base| base.context_window))
                .unwrap_or(request.default_context_window);
            if context_window == 0 {
                return Err(invalid(
                    provider,
                    format!(
                        "model \"{}\" contextWindow must be a positive integer",
                        entry.id
                    ),
                ));
            }
            let max_tokens = entry
                .max_tokens
                .or_else(|| base.as_ref().map(|base| base.max_tokens))
                .unwrap_or(request.default_max_tokens);
            if max_tokens == 0 {
                return Err(invalid(
                    provider,
                    format!(
                        "model \"{}\" maxTokens must be a positive integer",
                        entry.id
                    ),
                ));
            }
            if let Some(max_tokens) = entry.max_tokens {
                configured_max_tokens.insert(entry.id.clone(), max_tokens);
            }
            let (reasoning, thinking_map) =
                resolve_model_reasoning(provider, &entry, base.as_ref())?;
            let compat =
                resolve_model_compat(provider, &entry, request.compat, base.as_ref(), &api)?;
            let base_name = base.as_ref().map(|base| base.name.clone());
            let mut model = base.unwrap_or(PiModel {
                id: entry.id.clone(),
                name: entry.name.clone().unwrap_or_else(|| entry.id.clone()),
                api: api.clone(),
                provider: provider.into(),
                base_url: base_url.clone(),
                input: request.default_input.to_vec(),
                input_limits: None,
                cost: PiModel::zero_cost(),
                headers: None,
                model_type: None,
                reasoning: false,
                thinking_level_map: None,
                prompt_cache: None,
                context_window,
                max_tokens,
                sampling_params: None,
                sampling_params_by_thinking_level: None,
                compat: None,
                extra: Map::new(),
            });
            model.id = entry.id.clone();
            model.name = entry
                .name
                .clone()
                .or(base_name)
                .unwrap_or_else(|| entry.id.clone());
            model.api = api.clone();
            model.provider = provider.into();
            model.base_url = base_url;
            model.input = declared_input(entry.input.as_ref())
                .or_else(|| {
                    if model.input.is_empty() {
                        None
                    } else {
                        Some(model.input.clone())
                    }
                })
                .unwrap_or_else(|| request.default_input.to_vec());
            model.context_window = context_window;
            model.max_tokens = max_tokens;
            model.reasoning = reasoning;
            if let Some(map) = thinking_map {
                model.thinking_level_map = Some(map.into_iter().collect());
            }
            if let Some(compat) = compat {
                model.compat = Some(compat);
            }
            Ok(model)
        })();
        match outcome {
            Ok(model) => models.push(model),
            Err(error) if validation == "deferred" => {
                model_errors.insert(entry.id.clone(), error.to_string());
            }
            Err(error) => return Err(error),
        }
    }
    let serviceable_models: Vec<_> = models
        .into_iter()
        .filter(|model| !model_errors.contains_key(&model.id))
        .collect();
    for (field, _) in configured_compat_entries(request.compat) {
        let takers = compat_protocols(field);
        if serviceable_models
            .iter()
            .any(|model| takers.contains(&model.api.as_str()))
        {
            continue;
        }
        return Err(invalid(
            provider,
            format!(
                "sets compat \"{field}\", but no model on the route speaks a protocol that takes it; it exists on {}",
                takers.join(", ")
            ),
        ));
    }
    Ok(RouteCatalog {
        models: serviceable_models,
        model_errors,
        configured_max_tokens,
    })
}

/// Resolve scalar defaults and materialize each route's serviceable models.
/// This integration-ready form accepts the installed catalog seam explicitly.
pub fn resolve_profiles_with_catalog(
    providers: Option<&IndexMap<String, PiAiProviderProfile>>,
    validation: &str,
    catalog: &dyn PiAiCatalogSource,
) -> Result<IndexMap<String, ResolvedPiAiProviderProfile>, String> {
    let mut resolved = IndexMap::new();
    for (provider, source) in providers.into_iter().flatten() {
        reject_removed_fields(provider, source)?;
        if source.extra.contains_key("imageTargetBytes") {
            return Err("llm-pi-ai: imageTargetBytes is not configurable; pi uses the effective per-image cap as the target".into());
        }
        if source.extra.contains_key("maxImageBytes") {
            return Err(format!(
                "llm-pi-ai: provider \"{provider}\" must use requestImageMaxBytes to set the per-image cap; maxImageBytes is internal"
            ));
        }
        if provider.is_empty() {
            return Err("llm-pi-ai: provider names must be non-empty".into());
        }
        if source.base_url.as_deref() == Some("") {
            return Err(format!(
                "llm-pi-ai: provider \"{provider}\" has an empty baseURL"
            ));
        }
        if source.display_name.as_deref() == Some("") {
            return Err(format!(
                "llm-pi-ai: provider \"{provider}\" has an empty displayName"
            ));
        }
        assert_valid_headers(provider, source.headers.as_ref())?;
        if let Some(reasoning) = source.reasoning.as_deref() {
            if !THINKING_LEVELS.contains(&reasoning) {
                return Err(format!(
                    "llm-pi-ai: provider \"{provider}\" reasoning must be one of {}",
                    THINKING_LEVELS.join(", ")
                ));
            }
        }
        if let Some(cache_retention) = source.cache_retention.as_deref() {
            if !["none", "short", "long"].contains(&cache_retention) {
                return Err(format!(
                    "llm-pi-ai: provider \"{provider}\" cacheRetention must be one of none, short, long"
                ));
            }
        }
        if let Some(transport) = source.transport.as_deref() {
            if !["sse", "websocket", "websocket-cached", "auto"].contains(&transport) {
                return Err(format!(
                    "llm-pi-ai: provider \"{provider}\" transport must be one of sse, websocket, websocket-cached, auto"
                ));
            }
        }
        for (field, value) in [
            ("timeoutMs", source.timeout_ms),
            (
                "websocketConnectTimeoutMs",
                source.websocket_connect_timeout_ms,
            ),
        ] {
            if let Some(value) = value {
                if !value.is_finite() || value <= 0.0 || value.fract() != 0.0 {
                    return Err(format!(
                        "llm-pi-ai: provider \"{provider}\" {field} must be a positive integer"
                    ));
                }
            }
        }
        if let Some(input) = &source.default_input {
            if input
                .iter()
                .any(|modality| !matches!(modality.as_str(), "text" | "image"))
            {
                return Err(format!(
                    "llm-pi-ai: provider \"{provider}\" defaultInput must contain only text or image"
                ));
            }
        }
        let stream_idle_timeout_ms = source
            .stream_idle_timeout_ms
            .unwrap_or(DEFAULT_STREAM_IDLE_TIMEOUT_MS);
        if !stream_idle_timeout_ms.is_finite()
            || stream_idle_timeout_ms <= 0.0
            || stream_idle_timeout_ms > MAX_TIMER_DELAY_MS as f64
        {
            return Err(format!(
                "llm-pi-ai: provider \"{provider}\" streamIdleTimeoutMs must be a positive finite number no greater than {MAX_TIMER_DELAY_MS}"
            ));
        }
        let max_request_image_bytes = source
            .max_request_image_bytes
            .unwrap_or(DEFAULT_MAX_REQUEST_IMAGE_BYTES);
        if max_request_image_bytes == 0 {
            return Err(format!(
                "llm-pi-ai: provider \"{provider}\" maxRequestImageBytes must be a positive integer"
            ));
        }
        let request_image_budget_count = source
            .request_image_budget_count
            .unwrap_or(DEFAULT_REQUEST_IMAGE_BUDGET_COUNT);
        if request_image_budget_count == 0 {
            return Err(format!(
                "llm-pi-ai: provider \"{provider}\" requestImageBudgetCount must be a positive safe integer"
            ));
        }
        if request_image_budget_count > max_request_image_bytes / 4 {
            return Err(format!(
                "llm-pi-ai: provider \"{provider}\" maxRequestImageBytes must allow four base64 bytes per requestImageBudgetCount"
            ));
        }
        let max_request_images = source
            .max_request_images
            .unwrap_or(DEFAULT_MAX_REQUEST_IMAGES);
        if max_request_images == 0 {
            return Err(format!(
                "llm-pi-ai: provider \"{provider}\" maxRequestImages must be a positive safe integer"
            ));
        }
        let image_offload_count_quantum = source
            .image_offload_count_quantum
            .unwrap_or_else(|| DEFAULT_IMAGE_OFFLOAD_COUNT_QUANTUM.min(max_request_images));
        if image_offload_count_quantum == 0 || image_offload_count_quantum > max_request_images {
            return Err(format!(
                "llm-pi-ai: provider \"{provider}\" imageOffloadCountQuantum must be a positive safe integer no greater than maxRequestImages"
            ));
        }
        let request_image_pixel_budget = source
            .request_image_pixel_budget
            .unwrap_or(DEFAULT_REQUEST_IMAGE_PIXEL_BUDGET);
        if request_image_pixel_budget == 0 {
            return Err(format!(
                "llm-pi-ai: provider \"{provider}\" requestImagePixelBudget must be a positive safe integer"
            ));
        }
        for (field, value) in [
            (
                "requestImageMaxDimension",
                source.request_image_max_dimension,
            ),
            ("requestImageMaxBytes", source.request_image_max_bytes),
        ] {
            if value == Some(0) {
                return Err(format!(
                    "llm-pi-ai: provider \"{provider}\" {field} must be a positive safe integer"
                ));
            }
        }
        let default_input = source
            .default_input
            .clone()
            .unwrap_or_else(|| DEFAULT_INPUT.iter().map(|value| (*value).into()).collect());
        if default_input.is_empty() {
            return Err(format!(
                "llm-pi-ai: provider \"{provider}\" defaultInput must name at least one modality"
            ));
        }
        if let Some(api) = source.api.as_deref() {
            if !supported_protocols().contains(&api) {
                return Err(format!(
                    "llm-pi-ai: provider \"{provider}\" names api \"{api}\", which this build cannot serve; supported protocols are {}",
                    supported_protocols().join(", ")
                ));
            }
        }
        let display_name = source
            .display_name
            .clone()
            .unwrap_or_else(|| provider.clone());
        // Both match arms assign before any read: the Ok arm takes the first
        // retained model diagnostic, the Err arm the resolution failure itself.
        let mut catalog_error: Option<String>;
        let mut pi_provider = None;
        let mut model_errors = IndexMap::new();
        let mut configured_max_tokens = IndexMap::new();
        match resolve_route_models_with_catalog(
            RouteCatalogRequest {
                provider,
                api: source.api.as_deref(),
                base_url: source.base_url.as_deref(),
                models: source.models.as_deref(),
                model_overrides: source.model_overrides.as_ref(),
                compat: source.compat.as_ref(),
                default_context_window: source
                    .default_context_window
                    .unwrap_or(DEFAULT_CONTEXT_WINDOW),
                default_max_tokens: source.default_max_tokens.unwrap_or(DEFAULT_MAX_TOKENS),
                default_input: &default_input,
            },
            validation,
            catalog,
        ) {
            Ok(route_catalog) => {
                catalog_error = route_catalog.model_errors.values().next().cloned();
                model_errors = route_catalog.model_errors;
                configured_max_tokens = route_catalog.configured_max_tokens;
                match build_provider_with_catalog(
                    &crate::units::u084c::provider::ProviderSpec {
                        provider: provider.clone(),
                        display_name: display_name.clone(),
                        api: source.api.clone(),
                        base_url: source.base_url.clone(),
                        models: route_catalog.models,
                        names_credential: source.api_key_env.is_some(),
                    },
                    catalog.provider(provider).as_ref(),
                ) {
                    Ok(provider_value) => pi_provider = Some(provider_value),
                    Err(error) => {
                        if validation == "strict" {
                            return Err(error);
                        }
                        catalog_error.get_or_insert(error);
                    }
                }
            }
            Err(error) => {
                if validation == "strict" {
                    return Err(error.to_string());
                }
                catalog_error = Some(error.to_string());
            }
        }
        let retry_path = format!("llm-pi-ai: provider \"{provider}\" retryPolicy");
        let retry_policy = resolve_retry_policy_exact(source.retry_policy.as_ref(), &retry_path)?;
        resolved.insert(
            provider.clone(),
            ResolvedPiAiProviderProfile {
                provider: provider.clone(),
                display_name,
                api_key_env: source.api_key_env.clone(),
                api: source.api.clone(),
                base_url: source.base_url.clone(),
                compat: source.compat.clone(),
                default_context_window: source
                    .default_context_window
                    .unwrap_or(DEFAULT_CONTEXT_WINDOW),
                default_max_tokens: source.default_max_tokens.unwrap_or(DEFAULT_MAX_TOKENS),
                default_input,
                headers: source.headers.clone(),
                reasoning: source.reasoning.clone(),
                thinking_budgets: source.thinking_budgets.clone(),
                cache_retention: source.cache_retention.clone(),
                transport: source.transport.clone(),
                timeout_ms: source.timeout_ms,
                websocket_connect_timeout_ms: source.websocket_connect_timeout_ms,
                stream_idle_timeout_ms,
                max_request_image_bytes,
                max_request_images,
                image_offload_count_quantum,
                request_image_budget_count,
                request_image_pixel_budget,
                request_image_max_dimension: source.request_image_max_dimension,
                max_image_bytes: source.request_image_max_bytes,
                retry_policy,
                pi_provider,
                catalog_error,
                model_errors,
                configured_max_tokens,
            },
        );
    }
    Ok(resolved)
}

/// Resolve profiles against the installed pi-ai catalog, exactly as the
/// oracle's `resolveProfiles` does: a route naming a catalog provider serves
/// its installed models unchanged unless the profile overrides them.
pub fn resolve_profiles(
    providers: &IndexMap<String, PiAiProviderProfile>,
    validation: &str,
) -> Result<IndexMap<String, ResolvedPiAiProviderProfile>, String> {
    resolve_profiles_with_catalog(Some(providers), validation, &InstalledCatalog)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn declared_model(id: &str) -> PiAiModelProfile {
        PiAiModelProfile {
            id: id.into(),
            name: Some(id.into()),
            context_window: Some(1024),
            max_tokens: Some(128),
            input: Some(vec!["text".into()]),
            reasoning_efforts: None,
            compat: None,
            extra: Map::new(),
        }
    }

    fn profile() -> PiAiProviderProfile {
        PiAiProviderProfile {
            api: Some("openai-completions".into()),
            base_url: Some("https://example.test/v1".into()),
            models: Some(vec![declared_model("m")]),
            ..PiAiProviderProfile::default()
        }
    }

    #[test]
    fn scalar_defaults_resolve_exactly() {
        let mut providers = IndexMap::new();
        providers.insert("acme".to_owned(), profile());
        let resolved = resolve_profiles(&providers, "strict").unwrap();
        let profile = resolved.get("acme").unwrap();
        assert_eq!(profile.stream_idle_timeout_ms, 300_000.0);
        assert_eq!(
            profile.max_request_image_bytes,
            DEFAULT_MAX_REQUEST_IMAGE_BYTES
        );
        assert_eq!(profile.max_request_images, 50);
        assert_eq!(profile.image_offload_count_quantum, 10);
        assert_eq!(profile.default_context_window, DEFAULT_CONTEXT_WINDOW);
        assert!(profile.pi_provider.is_some());
    }

    #[test]
    fn count_quantum_defaults_to_cap_when_route_is_smaller() {
        let mut profile = profile();
        profile.max_request_images = Some(3);
        let mut providers = IndexMap::new();
        providers.insert("acme".to_owned(), profile);
        let resolved = resolve_profiles(&providers, "strict").unwrap();
        assert_eq!(resolved["acme"].image_offload_count_quantum, 3);
    }

    #[test]
    fn removed_fields_are_rejected_by_name() {
        let mut profile = profile();
        profile.extra.insert("maxRetries".into(), json!(3));
        let mut providers = IndexMap::new();
        providers.insert("acme".to_owned(), profile);
        let error = resolve_profiles(&providers, "strict").unwrap_err();
        assert!(error.contains("maxRetries or maxRetryDelayMs"));
    }

    #[test]
    fn reasoning_efforts_pin_undeclared_levels_unsupported() {
        let mut model = declared_model("think");
        model.reasoning_efforts = Some(json!({"off": null, "high": "high", "max": "ultra"}));
        let mut profile = profile();
        profile.models = Some(vec![model]);
        let mut providers = IndexMap::new();
        providers.insert("acme".to_owned(), profile);
        let resolved = resolve_profiles(&providers, "strict").unwrap();
        let model = &resolved["acme"].pi_provider.as_ref().unwrap().models[0];
        assert!(model.reasoning);
        let map = model.thinking_level_map.as_ref().unwrap();
        assert_eq!(map.get("high"), Some(&Some("high".into())));
        assert_eq!(map.get("low"), Some(&None));
    }

    #[test]
    fn hand_declared_route_requires_models() {
        let mut providers = IndexMap::new();
        providers.insert("empty".to_owned(), PiAiProviderProfile::default());
        let error = resolve_profiles(&providers, "strict").unwrap_err();
        assert!(error.contains("resolves no models"));
    }

    #[test]
    fn compat_misspelling_is_rejected_before_resolution() {
        let mut profile = profile();
        profile.compat = Some(Map::from_iter([("notACompat".to_owned(), json!(true))]));
        let mut providers = IndexMap::new();
        providers.insert("acme".to_owned(), profile);
        let error = resolve_profiles(&providers, "strict").unwrap_err();
        assert!(error.contains("no wire protocol declares"));
    }

    #[test]
    fn catalog_route_serves_installed_models_without_configuration() {
        let mut providers = IndexMap::new();
        providers.insert("deepseek".to_owned(), PiAiProviderProfile::default());
        let resolved = resolve_profiles(&providers, "strict").unwrap();
        let profile = resolved.get("deepseek").unwrap();
        let provider = profile.pi_provider.as_ref().unwrap();
        assert!(
            provider.models.len() > 1,
            "the installed deepseek catalog ships more than one chat model"
        );
        assert!(
            provider
                .models
                .iter()
                .any(|model| model.id == "deepseek-flash")
        );
        assert_eq!(provider.implementation.as_deref(), Some("deepseek"));
        assert!(provider.auth.get("apiKey").is_some());
    }

    #[test]
    fn opencode_models_keep_their_own_endpoints_without_provider_base_url() {
        let mut providers = IndexMap::new();
        providers.insert("opencode".to_owned(), PiAiProviderProfile::default());
        let resolved = resolve_profiles(&providers, "strict").unwrap();
        let provider = resolved["opencode"].pi_provider.as_ref().unwrap();
        assert!(provider.base_url.is_none());
        assert!(!provider.models.is_empty());
        assert!(
            provider
                .models
                .iter()
                .all(|model| !model.base_url.is_empty())
        );
    }

    #[test]
    fn repointed_catalog_route_moves_protocol_and_keeps_endpoints_and_auth() {
        let mut profile = PiAiProviderProfile::default();
        profile.api = Some("openai-completions".into());
        let mut providers = IndexMap::new();
        providers.insert("openai".to_owned(), profile);
        let resolved = resolve_profiles(&providers, "strict").unwrap();
        let provider = resolved["openai"].pi_provider.as_ref().unwrap();
        assert!(
            provider
                .models
                .iter()
                .all(|model| model.api == "openai-completions")
        );
        assert!(
            provider
                .models
                .iter()
                .all(|model| model.base_url == "https://api.openai.com/v1")
        );
        assert_eq!(
            provider
                .auth
                .get("apiKey")
                .and_then(|api_key| api_key.get("name"))
                .and_then(Value::as_str),
            Some("OpenAI API key")
        );
    }

    #[test]
    fn nvidia_override_preserves_catalog_only_model_headers() {
        let source = crate::units::u084a::model::catalog_models("nvidia");
        let (headered_id, headered) = source
            .iter()
            .find(|(_, model)| model.extra.contains_key("headers"))
            .expect("the installed catalog ships nvidia models with headers");
        let expected_headers = headered.extra.get("headers").cloned().unwrap();
        let override_value = PiAiModelOverride {
            context_window: Some(4096),
            ..PiAiModelOverride::default()
        };
        let mut profile = PiAiProviderProfile::default();
        profile.model_overrides = Some(IndexMap::from([(headered_id.clone(), override_value)]));
        let mut providers = IndexMap::new();
        providers.insert("nvidia".to_owned(), profile);
        let resolved = resolve_profiles(&providers, "strict").unwrap();
        let provider = resolved["nvidia"].pi_provider.as_ref().unwrap();
        let model = provider
            .models
            .iter()
            .find(|model| model.id == *headered_id)
            .unwrap();
        assert_eq!(model.context_window, 4096);
        assert_eq!(
            serde_json::to_value(model.headers.as_ref().unwrap()).unwrap(),
            expected_headers
        );
    }

    #[test]
    fn oauth_only_catalog_route_gains_harness_api_key_only_when_credentialed() {
        let mut credentialed = PiAiProviderProfile::default();
        credentialed.api_key_env = Some("CODEX_KEY".into());
        let mut providers = IndexMap::new();
        providers.insert("openai-codex".to_owned(), credentialed);
        let resolved = resolve_profiles(&providers, "strict").unwrap();
        let auth = &resolved["openai-codex"].pi_provider.as_ref().unwrap().auth;
        assert!(auth.get("oauth").is_some());
        assert!(auth.get("apiKey").is_some());

        let mut providers = IndexMap::new();
        providers.insert("openai-codex".to_owned(), PiAiProviderProfile::default());
        let resolved = resolve_profiles(&providers, "strict").unwrap();
        let auth = &resolved["openai-codex"].pi_provider.as_ref().unwrap().auth;
        assert!(auth.get("oauth").is_some());
        assert!(auth.get("apiKey").is_none());
    }

    #[test]
    fn model_overrides_customize_one_catalog_model_and_keep_the_rest() {
        let catalog_size = crate::units::u084a::model::catalog_models("deepseek").len();
        let mut profile = PiAiProviderProfile::default();
        profile.model_overrides = Some(IndexMap::from([(
            "deepseek-flash".to_owned(),
            PiAiModelOverride {
                max_tokens: Some(4096),
                ..PiAiModelOverride::default()
            },
        )]));
        let mut providers = IndexMap::new();
        providers.insert("deepseek".to_owned(), profile);
        let resolved = resolve_profiles(&providers, "strict").unwrap();
        let provider = resolved["deepseek"].pi_provider.as_ref().unwrap();
        assert_eq!(provider.models.len(), catalog_size);
        let flash = provider
            .models
            .iter()
            .find(|model| model.id == "deepseek-flash")
            .unwrap();
        assert_eq!(flash.max_tokens, 4096);
        assert_eq!(
            resolved["deepseek"].configured_max_tokens["deepseek-flash"],
            4096
        );
    }

    #[test]
    fn deferred_resolution_retains_catalog_drift_diagnostics() {
        let mut profile = PiAiProviderProfile::default();
        profile.model_overrides = Some(IndexMap::from([(
            "removed-model".to_owned(),
            PiAiModelOverride::default(),
        )]));
        let mut providers = IndexMap::new();
        providers.insert("deepseek".to_owned(), profile);
        let resolved = resolve_profiles(&providers, "deferred").unwrap();
        let profile = resolved.get("deepseek").unwrap();
        assert!(profile.model_errors.contains_key("removed-model"));
        assert!(profile.catalog_error.is_some());
        assert!(profile.pi_provider.is_some());
        let error = resolve_profiles(&providers, "strict").unwrap_err();
        assert!(error.contains("removed-model"));
    }

    #[test]
    fn catalog_route_shares_its_protocol_with_added_models() {
        // deepseek's shipped models agree on one wire protocol, so a model the
        // installed catalog has not caught up with resolves it without the
        // route restating anything.
        let mut profile = PiAiProviderProfile::default();
        profile.models = Some(vec![PiAiModelProfile {
            id: "deepseek-preview".into(),
            context_window: Some(200_000),
            max_tokens: Some(8192),
            ..PiAiModelProfile::default()
        }]);
        let mut providers = IndexMap::new();
        providers.insert("deepseek".to_owned(), profile);
        let resolved = resolve_profiles(&providers, "strict").unwrap();
        let provider = resolved["deepseek"].pi_provider.as_ref().unwrap();
        assert_eq!(provider.models.len(), 1);
        assert_eq!(provider.models[0].api, "openai-completions");
        assert_eq!(provider.models[0].base_url, "https://api.deepseek.com");
        assert_eq!(provider.implementation.as_deref(), Some("deepseek"));
    }

    #[test]
    fn generated_provider_data_covers_the_embedded_catalog_in_order() {
        // The generated table covers every installed provider, including the
        // ones the adapter does not serve (a classifier-only catalog ships no
        // chat model, which is exactly pi-ai's own `builtinProviders` order).
        let embedded: Vec<String> = crate::units::u084a::model::embedded_catalog_provider_ids();
        let generated: Vec<String> = crate::units::u084a::model::provider_data()
            .iter()
            .map(|entry| entry.id.clone())
            .collect();
        assert_eq!(embedded, generated);
        let served = crate::units::u084a::model::catalog_provider_ids();
        let generated_served: Vec<&String> =
            generated.iter().filter(|id| served.contains(id)).collect();
        assert_eq!(
            served.iter().collect::<Vec<_>>(),
            generated_served,
            "served catalog order drifted from generated order"
        );
        for id in &embedded {
            assert!(
                crate::units::u084c::provider_data::provider_data(id).is_some(),
                "provider-data.generated rows drifted from the embedded catalog at {id}"
            );
        }
    }

    #[test]
    fn duplicated_generated_tables_do_not_drift() {
        for entry in crate::units::u084a::model::provider_data() {
            let row = crate::units::u084c::provider_data::provider_data(&entry.id)
                .expect("catalog provider missing from generated table");
            assert_eq!(
                entry.env,
                row.env
                    .iter()
                    .map(|value| (*value).to_owned())
                    .collect::<Vec<_>>(),
                "env drift at {}",
                entry.id
            );
            assert_eq!(
                entry.default_base_url.as_deref(),
                row.default_base_url,
                "defaultBaseURL drift at {}",
                entry.id
            );
            assert_eq!(
                entry.base_url_env.unwrap_or_default(),
                row.base_url_env
                    .unwrap_or_default()
                    .iter()
                    .map(|value| (*value).to_owned())
                    .collect::<Vec<_>>(),
                "baseURLEnv drift at {}",
                entry.id
            );
        }
    }

    #[test]
    fn served_postures_drop_classifier_only_and_keep_uncataloged_providers() {
        use crate::units::u084a::model::PiAiCatalogProvider;
        let posture = |chat: usize, all: usize| PiAiCatalogProvider {
            id: "posture".into(),
            name: "posture".into(),
            base_url: None,
            has_oauth: false,
            api_key_name: None,
            oauth_name: None,
            all_model_count: all,
            chat_models: (0..chat)
                .map(|index| crate::units::u084a::model::PiAiModel {
                    id: format!("chat-{index}"),
                    name: "chat".into(),
                    api: "openai-completions".into(),
                    base_url: None,
                    provider: "posture".into(),
                    reasoning: false,
                    input: Vec::new(),
                    context_window: None,
                    max_tokens: None,
                    extra: Map::new(),
                })
                .collect(),
        };
        assert!(posture(1, 1).serves_chat());
        assert!(!posture(0, 1).serves_chat());
        assert!(posture(0, 0).serves_chat());
    }
}
