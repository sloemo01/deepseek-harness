//! Plugin configuration validation.
//!
//! Ports `Config`, `resolveConfig`, and `assertTarget` from the oracle
//! `packages/experimental/session-title-all-prompts-llm/src/index.ts`, plus
//! the `resolveSessionTitleLlmConfig` execution-control validation it embeds
//! from `packages/session/session-title-llm/src/index.ts` (owned by migration
//! unit `u027c` of crate `dsh-session-session-title-llm`, still a placeholder
//! at the time of writing — the integrator should deduplicate this validation
//! against that unit once it lands). Error strings and validation order are
//! reproduced verbatim.

use serde_json::Value;

/// `MAX_TIMER_DELAY_MS` from `@deepseek-ai/dsh-timeout`: the Node timer cap,
/// `2^31 - 1`.
pub const MAX_TIMER_DELAY_MS: u64 = 2_147_483_647;

/// Validated immutable provider policy, mirroring `ResolvedConfig` in the
/// oracle: the shared execution controls plus this provider's title-length
/// targets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedConfig {
    /// Maximum UTF-8 bytes in the provider-prepared user input.
    pub max_input_bytes: u64,
    /// Output-token cap for the title request, independent of conversation requests.
    pub max_output_tokens: u64,
    /// End-to-end auxiliary request deadline in milliseconds.
    pub timeout_ms: u64,
    /// Optional explicit provider route; always paired with `model`.
    pub provider: Option<String>,
    /// Optional explicit model id; always paired with `provider`.
    pub model: Option<String>,
    /// Target word count for non-CJK titles.
    pub target_words: u64,
    /// Target character count for Chinese, Japanese, or Korean titles.
    pub target_cjk_characters: u64,
}

/// One validation failure with the exact oracle message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError(pub String);

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ConfigError {}

fn err<T>(message: String) -> Result<T, ConfigError> {
    Err(ConfigError(message))
}

/// Mirror of the oracle's `Number.isInteger(value) && value > 0` over JSON.
fn positive_integer(value: Option<&Value>) -> Option<u64> {
    match value {
        Some(Value::Number(n)) => n
            .as_u64()
            .filter(|v| *v > 0)
            // JSON `3.0` is the JS integer 3; accept integral doubles too.
            .or_else(|| {
                n.as_f64()
                    .filter(|f| f.fract() == 0.0 && *f > 0.0)
                    .map(|f| f as u64)
            }),
        _ => None,
    }
}

/// Validate one positive integer limit; mirror of `assertPositiveInteger` /
/// `assertTarget`, which share the same message shape per owner prefix.
fn assert_positive_integer(
    prefix: &str,
    name: &str,
    value: Option<&Value>,
) -> Result<u64, ConfigError> {
    positive_integer(value)
        .ok_or_else(|| ConfigError(format!("{prefix}: {name} must be a positive integer")))
}

/// Validate the untrusted plugin configuration. Exact port of the oracle's
/// `resolveConfig`: the execution controls are validated first (including
/// unknown-key rejection), then `targetWords`, then `targetCjkCharacters`.
///
/// Accepts the configuration as a JSON object because the oracle validates a
/// dynamically keyed bag and rejects unknown keys.
pub fn resolve_config(config: &Value) -> Result<ResolvedConfig, ConfigError> {
    // resolveSessionTitleLlmConfig: configuration presence.
    let object = match config {
        Value::Object(map) => map,
        _ => return err("session-title-llm: configuration is required".to_string()),
    };
    // Unknown-key rejection runs over the keys remaining after
    // destructuring targetWords/targetCjkCharacters out.
    const EXECUTION_KEYS: [&str; 5] = [
        "maxInputBytes",
        "maxOutputTokens",
        "timeoutMs",
        "provider",
        "model",
    ];
    for key in object.keys() {
        if key != "targetWords"
            && key != "targetCjkCharacters"
            && !EXECUTION_KEYS.contains(&key.as_str())
        {
            return err(format!("session-title-llm: unknown config key \"{key}\""));
        }
    }
    let get = |name: &str| object.get(name);
    let max_input_bytes =
        assert_positive_integer("session-title-llm", "maxInputBytes", get("maxInputBytes"))?;
    let max_output_tokens = assert_positive_integer(
        "session-title-llm",
        "maxOutputTokens",
        get("maxOutputTokens"),
    )?;
    let timeout_ms = assert_positive_integer("session-title-llm", "timeoutMs", get("timeoutMs"))?;
    if timeout_ms > MAX_TIMER_DELAY_MS {
        return err(format!(
            "session-title-llm: timeoutMs must not exceed {MAX_TIMER_DELAY_MS}"
        ));
    }
    let provider = object.get("provider");
    let model = object.get("model");
    // Oracle key-presence semantics: `value.provider !== undefined`. A null
    // or otherwise present key counts as present and fails the string check.
    let has_provider = provider.is_some();
    let has_model = model.is_some();
    if has_provider != has_model {
        return err("session-title-llm: provider and model must be supplied together".to_string());
    }
    let mut provider_out = None;
    let mut model_out = None;
    if has_provider {
        match (provider, model) {
            (Some(Value::String(p)), Some(Value::String(m))) if !p.is_empty() && !m.is_empty() => {
                provider_out = Some(p.clone());
                model_out = Some(m.clone());
            }
            _ => {
                return err(
                    "session-title-llm: provider and model overrides must be non-empty strings"
                        .to_string(),
                );
            }
        }
    }
    // The oracle evaluates assertTarget('targetWords', ...) after
    // resolveSessionTitleLlmConfig returns, then targetCjkCharacters.
    let target_words = assert_positive_integer(
        "session-title-all-prompts-llm",
        "targetWords",
        get("targetWords"),
    )?;
    let target_cjk_characters = assert_positive_integer(
        "session-title-all-prompts-llm",
        "targetCjkCharacters",
        get("targetCjkCharacters"),
    )?;
    Ok(ResolvedConfig {
        max_input_bytes,
        max_output_tokens,
        timeout_ms,
        provider: provider_out,
        model: model_out,
        target_words,
        target_cjk_characters,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn valid() -> Value {
        json!({
            "targetWords": 6,
            "targetCjkCharacters": 14,
            "maxInputBytes": 8192,
            "maxOutputTokens": 64,
            "timeoutMs": 15000
        })
    }

    #[test]
    fn accepts_valid_config_without_route() {
        let resolved = resolve_config(&valid()).unwrap();
        assert_eq!(resolved.target_words, 6);
        assert_eq!(resolved.target_cjk_characters, 14);
        assert_eq!(resolved.provider, None);
        assert_eq!(resolved.model, None);
    }

    #[test]
    fn accepts_paired_route_override() {
        let mut config = valid();
        config["provider"] = json!("deepseek");
        config["model"] = json!("deepseek-chat");
        let resolved = resolve_config(&config).unwrap();
        assert_eq!(resolved.provider.as_deref(), Some("deepseek"));
        assert_eq!(resolved.model.as_deref(), Some("deepseek-chat"));
    }

    #[test]
    fn rejects_unknown_key_with_exact_message() {
        let mut config = valid();
        config["extra"] = json!(1);
        assert_eq!(
            resolve_config(&config).unwrap_err().0,
            "session-title-llm: unknown config key \"extra\""
        );
    }

    #[test]
    fn rejects_non_object() {
        assert_eq!(
            resolve_config(&json!(null)).unwrap_err().0,
            "session-title-llm: configuration is required"
        );
    }

    #[test]
    fn rejects_unpaired_route() {
        let mut config = valid();
        config["provider"] = json!("deepseek");
        assert_eq!(
            resolve_config(&config).unwrap_err().0,
            "session-title-llm: provider and model must be supplied together"
        );
    }

    #[test]
    fn rejects_empty_route_strings() {
        let mut config = valid();
        config["provider"] = json!("");
        config["model"] = json!("deepseek-chat");
        assert_eq!(
            resolve_config(&config).unwrap_err().0,
            "session-title-llm: provider and model overrides must be non-empty strings"
        );
    }

    #[test]
    fn rejects_bad_targets_after_execution_controls() {
        let mut config = valid();
        config["targetWords"] = json!(0);
        assert_eq!(
            resolve_config(&config).unwrap_err().0,
            "session-title-all-prompts-llm: targetWords must be a positive integer"
        );
        let mut config = valid();
        config["targetCjkCharacters"] = json!(1.5);
        assert_eq!(
            resolve_config(&config).unwrap_err().0,
            "session-title-all-prompts-llm: targetCjkCharacters must be a positive integer"
        );
    }

    #[test]
    fn rejects_timeout_above_max_timer_delay() {
        let mut config = valid();
        config["timeoutMs"] = json!(MAX_TIMER_DELAY_MS + 1);
        assert_eq!(
            resolve_config(&config).unwrap_err().0,
            "session-title-llm: timeoutMs must not exceed 2147483647"
        );
    }

    #[test]
    fn execution_control_errors_precede_target_errors() {
        let mut config = valid();
        config["maxInputBytes"] = json!(0);
        config["targetWords"] = json!(0);
        assert_eq!(
            resolve_config(&config).unwrap_err().0,
            "session-title-llm: maxInputBytes must be a positive integer"
        );
    }
}
