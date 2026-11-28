//! Load-time validation and routed-model policy resolution.

use serde_json::Value;
use thiserror::Error;

use super::types::{
    BasicCompactionConfig, CompactionPolicyConfig, ModelCompactPolicyConfig, ResolvedCompactSpec,
    ResolvedConfig, ResolvedRetention, ResolvedTargetPolicy, RouteTarget,
};

/// Default request-pressure fraction for every routed model.
pub const DEFAULT_THRESHOLD_RATIO: f64 = 0.8;
/// Default verbatim-tail fraction for every routed model.
pub const DEFAULT_RETAIN_RATIO: f64 = 0.16;
/// Default reserved summarization headroom.
pub const DEFAULT_HEADROOM_TOKENS: u64 = 65_536;

const POLICY_CONFIG_KEYS: &[&str] = &[
    "thresholdRatio",
    "headroomTokens",
    "retainRatio",
    "retainTokens",
    "summarizationProvider",
    "summarizationModel",
    "maxTokens",
    "compactionRetries",
    "maxOverflowRetries",
];

/// Target-specific pressure configuration failure eligible for warning suppression.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
#[error("{message}")]
pub struct TargetPressureConfigError {
    /// Exact provider/model route used as the warning key.
    pub target_key: String,
    /// Actionable configuration failure detail.
    pub message: String,
}

impl TargetPressureConfigError {
    pub fn new(target_key: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            target_key: target_key.into(),
            message: message.into(),
        }
    }
}

/// Configuration validation failure.  Messages intentionally match the TypeScript
/// implementation because plugin-load diagnostics are user-visible behavior.
#[derive(Debug, Error, PartialEq)]
pub enum ConfigError {
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    TargetPressure(#[from] TargetPressureConfigError),
}

type ConfigResult<T> = Result<T, ConfigError>;

fn invalid<T>(message: impl Into<String>) -> ConfigResult<T> {
    Err(ConfigError::Invalid(message.into()))
}

/// Resolve and validate service defaults plus exact-target partial overrides.
pub fn resolve_config(config: &BasicCompactionConfig) -> ConfigResult<ResolvedConfig> {
    validate_policy(&config.policy, "BasicCompactionConfig")?;
    if let Some(auto) = config.auto {
        let _ = auto;
    }

    let headroom_tokens = config
        .policy
        .headroom_tokens
        .unwrap_or(DEFAULT_HEADROOM_TOKENS);
    let max_tokens = config.policy.max_tokens.unwrap_or(headroom_tokens);
    assert_positive_integer(
        "BasicCompactionConfig.maxTokens (explicit or from headroomTokens)",
        max_tokens,
    )?;
    let threshold_ratio = config
        .policy
        .threshold_ratio
        .unwrap_or(DEFAULT_THRESHOLD_RATIO);
    let retention = resolve_retention(
        &config.policy,
        ResolvedRetention::ratio(DEFAULT_RETAIN_RATIO),
    );
    validate_ratio_retention(threshold_ratio, retention, "BasicCompactionConfig")?;
    let mut model_policies = resolve_model_policies(&config.model_policies)?;
    for (index, policy) in model_policies.iter_mut().enumerate() {
        if policy.policy.max_tokens.is_none()
            && config.policy.max_tokens.is_none()
            && policy.policy.headroom_tokens.is_some()
        {
            policy.policy.max_tokens = policy.policy.headroom_tokens;
        }
        assert_positive_integer(
            &format!(
                "BasicCompactionConfig: modelPolicies[{index}].maxTokens (explicit or from headroomTokens)"
            ),
            policy.policy.max_tokens.unwrap_or(max_tokens),
        )?;
        validate_ratio_retention(
            policy.policy.threshold_ratio.unwrap_or(threshold_ratio),
            resolve_retention(&policy.policy, retention),
            &format!("BasicCompactionConfig: modelPolicies[{index}]"),
        )?;
    }

    Ok(ResolvedConfig {
        threshold_ratio,
        headroom_tokens,
        retention,
        summarization_provider: config
            .policy
            .summarization_provider
            .clone()
            .unwrap_or_default(),
        summarization_model: config
            .policy
            .summarization_model
            .clone()
            .unwrap_or_default(),
        max_tokens,
        compaction_retries: config.policy.compaction_retries.unwrap_or(1),
        max_overflow_retries: config.policy.max_overflow_retries.unwrap_or(1),
        model_policies,
        auto: config.auto.unwrap_or(true),
    })
}

/// Resolve untrusted plugin JSON while rejecting stale or misspelled keys before
/// defaults can hide them.  This is the parser boundary; typed Rust callers can
/// use [`resolve_config`] directly.
pub fn resolve_config_value(value: &Value) -> ConfigResult<ResolvedConfig> {
    let object = value
        .as_object()
        .ok_or_else(|| ConfigError::Invalid("BasicCompactionConfig must be an object".into()))?;
    validate_keys(
        object.keys().map(String::as_str),
        &[
            POLICY_CONFIG_KEYS,
            &["modelPolicies", "auto"],
        ]
        .concat(),
        "BasicCompactionConfig",
    )?;
    let config: BasicCompactionConfig = serde_json::from_value(value.clone()).map_err(|error| {
        ConfigError::Invalid(format!("BasicCompactionConfig: {error}"))
    })?;

    if let Some(raw_policies) = object.get("modelPolicies") {
        let array = raw_policies.as_array().ok_or_else(|| {
            ConfigError::Invalid("BasicCompactionConfig: modelPolicies must be an array".into())
        })?;
        for (index, raw) in array.iter().enumerate() {
            let name = format!("BasicCompactionConfig: modelPolicies[{index}]");
            let policy_object = raw
                .as_object()
                .ok_or_else(|| ConfigError::Invalid(format!("{name} must be an object")))?;
            validate_keys(
                policy_object.keys().map(String::as_str),
                &[&["provider", "model"][..], POLICY_CONFIG_KEYS].concat(),
                &name,
            )?;
        }
    }
    resolve_config(&config)
}

/// Merge the exact provider/model override over the validated default policy.
pub fn resolve_target_policy(
    config: &ResolvedConfig,
    target: &RouteTarget,
) -> ResolvedTargetPolicy {
    let policy_override = config
        .model_policies
        .iter()
        .find(|policy| policy.provider == target.provider && policy.model == target.model);
    let empty = CompactionPolicyConfig::default();
    let over = policy_override.map(|policy| &policy.policy).unwrap_or(&empty);
    ResolvedTargetPolicy {
        target: target.clone(),
        threshold_ratio: over.threshold_ratio.unwrap_or(config.threshold_ratio),
        headroom_tokens: over.headroom_tokens.unwrap_or(config.headroom_tokens),
        retention: resolve_retention(over, config.retention),
        summarization_provider: over
            .summarization_provider
            .clone()
            .unwrap_or_else(|| config.summarization_provider.clone()),
        summarization_model: over
            .summarization_model
            .clone()
            .unwrap_or_else(|| config.summarization_model.clone()),
        max_tokens: over.max_tokens.unwrap_or(config.max_tokens),
        compaction_retries: over.compaction_retries.unwrap_or(config.compaction_retries),
        max_overflow_retries: over
            .max_overflow_retries
            .unwrap_or(config.max_overflow_retries),
    }
}

/// Scale one routed policy into concrete token budgets for its model capacity.
///
/// Pressure is capped by both the window fraction and the capacity remaining
/// after the routed output reservation plus compaction headroom. Retention scales
/// the message budget before headroom is deducted.
pub fn resolve_compact_spec(
    policy: &ResolvedTargetPolicy,
    context_window: u64,
    reserved_completion_tokens: u64,
) -> Result<ResolvedCompactSpec, TargetPressureConfigError> {
    let target_key = format!("{}/{}", policy.target.provider, policy.target.model);
    if context_window == 0 {
        return Err(TargetPressureConfigError::new(
            target_key,
            format!(
                "BasicCompactionConfig: contextWindow ({context_window}) must be a positive integer"
            ),
        ));
    }
    let message_budget_tokens = context_window.checked_sub(reserved_completion_tokens);
    if message_budget_tokens.unwrap_or(0) == 0 {
        return Err(TargetPressureConfigError::new(
            target_key.clone(),
            format!(
                "compaction-basic: {target_key} reserves {reserved_completion_tokens} completion tokens of its {context_window}-token context window, leaving no message budget; configure the adapter model's contextWindow above the effective request maxTokens"
            ),
        ));
    }
    let message_budget_tokens = message_budget_tokens.expect("checked above");
    let pressure_budget_tokens = message_budget_tokens.checked_sub(policy.headroom_tokens);
    if pressure_budget_tokens.unwrap_or(0) == 0 {
        return Err(TargetPressureConfigError::new(
            target_key.clone(),
            format!(
                "compaction-basic: {target_key} reserves {reserved_completion_tokens} completion tokens and {} headroom tokens of its {context_window}-token context window, leaving no pressure budget; reduce the effective request maxTokens or compaction headroomTokens, or configure a larger adapter model contextWindow",
                policy.headroom_tokens
            ),
        ));
    }
    let pressure_budget_tokens = pressure_budget_tokens.expect("checked above");
    let threshold_tokens = ((context_window as f64 * policy.threshold_ratio).floor() as u64)
        .min(pressure_budget_tokens);
    let retain_tokens = match policy.retention.retain_tokens {
        Some(tokens) => tokens,
        None => (message_budget_tokens as f64 * policy.retention.retain_ratio.unwrap_or(0.0)).floor()
            as u64,
    };
    if retain_tokens >= threshold_tokens {
        return Err(TargetPressureConfigError::new(
            target_key.clone(),
            format!(
                "BasicCompactionConfig: {target_key} retainTokens ({retain_tokens}) must be less than threshold tokens {threshold_tokens}"
            ),
        ));
    }
    Ok(ResolvedCompactSpec {
        target: policy.target.clone(),
        context_window,
        threshold_ratio: policy.threshold_ratio,
        threshold_tokens,
        retain_tokens,
        summarization_provider: policy.summarization_provider.clone(),
        summarization_model: policy.summarization_model.clone(),
        max_tokens: policy.max_tokens,
        compaction_retries: policy.compaction_retries,
        max_overflow_retries: policy.max_overflow_retries,
    })
}

/// Choose an explicit retention form or inherit the already-resolved fallback.
fn resolve_retention(
    config: &CompactionPolicyConfig,
    fallback: ResolvedRetention,
) -> ResolvedRetention {
    if let Some(retain_tokens) = config.retain_tokens {
        ResolvedRetention::tokens(retain_tokens)
    } else if let Some(retain_ratio) = config.retain_ratio {
        ResolvedRetention::ratio(retain_ratio)
    } else {
        fallback
    }
}

/// Reject a capacity-independent retention conflict at plugin load.
fn validate_ratio_retention(
    threshold_ratio: f64,
    retention: ResolvedRetention,
    name: &str,
) -> ConfigResult<()> {
    if let Some(retain_ratio) = retention.retain_ratio {
        if retain_ratio >= threshold_ratio {
            return invalid(format!(
                "{name}: retainRatio ({retain_ratio}) must be less than the resolved thresholdRatio ({threshold_ratio})"
            ));
        }
    }
    Ok(())
}

/// Validate, detach, and reject duplicate exact-target policies.
fn resolve_model_policies(
    configured: &[ModelCompactPolicyConfig],
) -> ConfigResult<Vec<ModelCompactPolicyConfig>> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(configured.len());
    for (index, source) in configured.iter().enumerate() {
        let name = format!("BasicCompactionConfig: modelPolicies[{index}]");
        assert_non_empty_string(&format!("{name}.provider"), &source.provider)?;
        assert_non_empty_string(&format!("{name}.model"), &source.model)?;
        validate_policy(&source.policy, &name)?;
        let key = format!("{}\0{}", source.provider, source.model);
        if !seen.insert(key) {
            return invalid(format!(
                "BasicCompactionConfig: duplicate model policy for {}/{}",
                source.provider, source.model
            ));
        }
        out.push(source.clone());
    }
    Ok(out)
}

/// Validate the fields common to defaults and exact-target partial overrides.
fn validate_policy(config: &CompactionPolicyConfig, name: &str) -> ConfigResult<()> {
    if let Some(value) = config.threshold_ratio {
        assert_ratio(&format!("{name}.thresholdRatio"), value)?;
    }
    if let Some(value) = config.headroom_tokens {
        let _ = value;
    }
    if let Some(value) = config.retain_ratio {
        assert_ratio(&format!("{name}.retainRatio"), value)?;
    }
    if config.retain_ratio.is_some() && config.retain_tokens.is_some() {
        return invalid(format!(
            "{name}: retainRatio and retainTokens are mutually exclusive"
        ));
    }
    if let Some(value) = config.max_tokens {
        assert_positive_integer(&format!("{name}.maxTokens"), value)?;
    }
    validate_summarization_pair(config, name)
}

/// Require one scope to omit, clear, or replace the summarization target as a pair.
fn validate_summarization_pair(config: &CompactionPolicyConfig, name: &str) -> ConfigResult<()> {
    let provider = &config.summarization_provider;
    let model = &config.summarization_model;
    if provider.is_none() && model.is_none() {
        return Ok(());
    }
    if provider.is_none()
        || model.is_none()
        || (provider.as_deref().unwrap_or_default().is_empty()
            != model.as_deref().unwrap_or_default().is_empty())
    {
        return invalid(format!(
            "{name}: summarizationProvider and summarizationModel must be set together as an empty or non-empty pair"
        ));
    }
    Ok(())
}

fn validate_keys<'a>(
    keys: impl Iterator<Item = &'a str>,
    allowed: &[&str],
    name: &str,
) -> ConfigResult<()> {
    for key in keys {
        if !allowed.contains(&key) {
            return invalid(format!("{name}: unknown key \"{key}\""));
        }
    }
    Ok(())
}

fn assert_non_empty_string(name: &str, value: &str) -> ConfigResult<()> {
    if value.is_empty() {
        return invalid(format!("{name} must be a non-empty string"));
    }
    Ok(())
}

fn assert_positive_integer(name: &str, value: u64) -> ConfigResult<()> {
    if value == 0 {
        return invalid(format!("{name} ({value}) must be a positive integer"));
    }
    Ok(())
}

fn assert_ratio(name: &str, value: f64) -> ConfigResult<()> {
    if !value.is_finite() || value <= 0.0 || value > 1.0 {
        return invalid(format!("{name} ({value}) must be a number in (0, 1]"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_resolution_matches_typescript() {
        let resolved = resolve_config(&BasicCompactionConfig::default()).unwrap();
        assert_eq!(resolved.threshold_ratio, 0.8);
        assert_eq!(resolved.headroom_tokens, 65_536);
        assert_eq!(resolved.retention.retain_ratio, Some(0.16));
        assert_eq!(resolved.max_tokens, 65_536);
        assert_eq!(resolved.compaction_retries, 1);
        assert_eq!(resolved.max_overflow_retries, 1);
        assert!(resolved.auto);
    }

    #[test]
    fn exact_policy_scales_budgets() {
        let resolved = resolve_config(&BasicCompactionConfig::default()).unwrap();
        let target = RouteTarget {
            provider: "deepseek".into(),
            model: "chat".into(),
        };
        let policy = resolve_target_policy(&resolved, &target);
        let spec = resolve_compact_spec(&policy, 128_000, 8_192).unwrap();
        assert_eq!(spec.threshold_tokens, 54_272);
        assert_eq!(spec.retain_tokens, 19_169);
    }

    #[test]
    fn duplicate_model_policy_is_rejected() {
        let mut config = BasicCompactionConfig::default();
        config.model_policies.push(ModelCompactPolicyConfig {
            provider: "p".into(),
            model: "m".into(),
            policy: CompactionPolicyConfig::default(),
        });
        config.model_policies.push(config.model_policies[0].clone());
        let error = resolve_config(&config).unwrap_err().to_string();
        assert!(error.contains("duplicate model policy"));
    }
}
