//! Provider-owned request-retry policy configuration and exact resolution.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::LazyLock;

use dsh_vendor_schemastery::units::u102b::{Schema, SchemaValue};
use std::fmt::{Display, Formatter};

pub const DEFAULT_MAX_RETRIES: f64 = 5.0;
pub const DEFAULT_INITIAL_DELAY_MS: f64 = 500.0;
pub const DEFAULT_MAX_DELAY_MS: f64 = 10_000.0;
pub const DEFAULT_JITTER_RATIO: f64 = 0.1;
pub const MAX_TIMER_DELAY_MS: f64 = 2_147_483_647.0;
pub const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;
pub const DEFAULT_RETRYABLE_CODES: &[&str] = &[
    "EMPTY_RESPONSE",
    "RATE_LIMIT",
    "SERVER",
    "TIMEOUT",
    "TRANSPORT",
];

/// Built-in failure codes offered as retry-policy choices, in oracle definition order.
/// The canonical error taxonomy is owned by the runtime unit; this constant is
/// duplicated here because `retry-policy.ts` itself depends only on that taxonomy.
pub const RETRY_CODE_CHOICES: &[&str] = &[
    "EMPTY_RESPONSE",
    "MALFORMED_RESPONSE",
    "QUOTA",
    "RATE_LIMIT",
    "SERVER",
    "STREAM_CLOSED",
    "TIMEOUT",
    "TRANSPORT",
];

/// Bounded exponential backoff with symmetric jitter around each local delay.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BackoffConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initial_delay_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_delay_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jitter_ratio: Option<f64>,
}

/// Provider-owned model-request retry policy configuration. `always` retains
/// inactive normal-only fields so layered configuration can switch modes.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "mode")]
pub enum RetryPolicyConfig {
    #[serde(rename = "normal")]
    Normal {
        #[serde(skip_serializing_if = "Option::is_none", rename = "maxRetries")]
        max_retries: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none", rename = "retryableCodes")]
        retryable_codes: Option<Vec<String>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        backoff: Option<BackoffConfig>,
    },
    #[serde(rename = "always")]
    Always {
        #[serde(skip_serializing_if = "Option::is_none", rename = "maxRetries")]
        max_retries: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none", rename = "retryableCodes")]
        retryable_codes: Option<Vec<String>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        backoff: Option<BackoffConfig>,
    },
}

impl RetryPolicyConfig {
    pub fn normal() -> Self {
        Self::Normal {
            max_retries: None,
            retryable_codes: None,
            backoff: None,
        }
    }
    pub fn always() -> Self {
        Self::Always {
            max_retries: None,
            retryable_codes: None,
            backoff: None,
        }
    }
}

/// Fully resolved immutable provider policy captured with route registration.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "mode")]
pub enum ResolvedRetryPolicy {
    #[serde(rename = "normal")]
    Normal {
        #[serde(rename = "maxRetries")]
        max_retries: f64,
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

impl ResolvedRetryPolicy {
    pub fn backoff(&self) -> ResolvedRetryBackoff {
        match *self {
            Self::Normal {
                initial_delay_ms,
                max_delay_ms,
                jitter_ratio,
                ..
            }
            | Self::Always {
                initial_delay_ms,
                max_delay_ms,
                jitter_ratio,
            } => ResolvedRetryBackoff {
                initial_delay_ms,
                max_delay_ms,
                jitter_ratio,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedRetryBackoff {
    pub initial_delay_ms: f64,
    pub max_delay_ms: f64,
    pub jitter_ratio: f64,
}

fn schema_number(default: f64) -> Schema {
    Schema::number().default(SchemaValue::from(default))
}

fn backoff_schema() -> Schema {
    let mut object = BTreeMap::new();
    object.insert(
        "initialDelayMs".to_owned(),
        schema_number(DEFAULT_INITIAL_DELAY_MS)
            .min(5e-324)
            .max(MAX_TIMER_DELAY_MS),
    );
    object.insert(
        "maxDelayMs".to_owned(),
        schema_number(DEFAULT_MAX_DELAY_MS)
            .min(5e-324)
            .max(MAX_TIMER_DELAY_MS),
    );
    object.insert(
        "jitterRatio".to_owned(),
        schema_number(DEFAULT_JITTER_RATIO).min(0.0).max(1.0),
    );
    Schema::object(object)
}

fn retry_code_schema() -> Schema {
    let mut variants: Vec<Schema> = RETRY_CODE_CHOICES
        .iter()
        .map(|code| Schema::constant(*code))
        .collect();
    variants.push(Schema::string().min(1.0));
    Schema::union(variants)
}

fn retry_policy_schema_value() -> Schema {
    let backoff = backoff_schema();
    let mut normal = BTreeMap::new();
    normal.insert("mode".to_owned(), Schema::constant("normal").required(true));
    normal.insert(
        "maxRetries".to_owned(),
        Schema::number()
            .step(1.0)
            .min(0.0)
            .max(MAX_SAFE_INTEGER)
            .default(SchemaValue::from(DEFAULT_MAX_RETRIES)),
    );
    normal.insert(
        "retryableCodes".to_owned(),
        Schema::array(retry_code_schema())
            .min(1.0)
            .default(SchemaValue::Array(
                DEFAULT_RETRYABLE_CODES
                    .iter()
                    .map(|code| SchemaValue::from(*code))
                    .collect(),
            )),
    );
    normal.insert("backoff".to_owned(), backoff.clone());

    let mut always = BTreeMap::new();
    always.insert("mode".to_owned(), Schema::constant("always").required(true));
    always.insert("backoff".to_owned(), backoff);
    Schema::union(vec![Schema::object(normal), Schema::object(always)])
}

/// Cordis schema embedded by each concrete provider configuration. This is
/// the native schemastery form of the oracle's exported `RetryPolicySchema`.
pub static RETRY_POLICY_SCHEMA: LazyLock<Schema> = LazyLock::new(retry_policy_schema_value);

/// Construct a fresh copy of the provider retry schema for schema consumers
/// that attach their own metadata.
pub fn retry_policy_schema() -> Schema {
    LazyLock::force(&RETRY_POLICY_SCHEMA).clone()
}

/// Validation failure whose display text is the exact oracle diagnostic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RetryPolicyError(pub String);

impl Display for RetryPolicyError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for RetryPolicyError {}

fn invalid(message: impl Into<String>) -> RetryPolicyError {
    RetryPolicyError(message.into())
}

const NORMAL_POLICY_KEYS: &[&str] = &["mode", "maxRetries", "retryableCodes", "backoff"];
const ALWAYS_POLICY_KEYS: &[&str] = &["mode", "maxRetries", "retryableCodes", "backoff"];
const BACKOFF_KEYS: &[&str] = &["initialDelayMs", "maxDelayMs", "jitterRatio"];

fn validate_keys(
    object: &serde_json::Map<String, Value>,
    allowed: &[&str],
    path: &str,
) -> Result<(), RetryPolicyError> {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(invalid(format!("{path}: unknown key \"{key}\"")));
        }
    }
    Ok(())
}

fn resolve_backoff(
    config: Option<BackoffConfig>,
    path: &str,
) -> Result<ResolvedRetryBackoff, RetryPolicyError> {
    let initial_delay_ms = config
        .and_then(|backoff| backoff.initial_delay_ms)
        .unwrap_or(DEFAULT_INITIAL_DELAY_MS);
    let max_delay_ms = config
        .and_then(|backoff| backoff.max_delay_ms)
        .unwrap_or(DEFAULT_MAX_DELAY_MS);
    let jitter_ratio = config
        .and_then(|backoff| backoff.jitter_ratio)
        .unwrap_or(DEFAULT_JITTER_RATIO);

    if !initial_delay_ms.is_finite()
        || initial_delay_ms <= 0.0
        || initial_delay_ms > MAX_TIMER_DELAY_MS
    {
        return Err(invalid(format!(
            "{path}.initialDelayMs must be a positive finite number no greater than {}",
            MAX_TIMER_DELAY_MS as u64
        )));
    }
    if !max_delay_ms.is_finite() || max_delay_ms <= 0.0 || max_delay_ms > MAX_TIMER_DELAY_MS {
        return Err(invalid(format!(
            "{path}.maxDelayMs must be a positive finite number no greater than {}",
            MAX_TIMER_DELAY_MS as u64
        )));
    }
    if initial_delay_ms > max_delay_ms {
        return Err(invalid(format!(
            "{path}.initialDelayMs must be less than or equal to maxDelayMs"
        )));
    }
    if !jitter_ratio.is_finite() || !(0.0..=1.0).contains(&jitter_ratio) {
        return Err(invalid(format!(
            "{path}.jitterRatio must be between 0 and 1"
        )));
    }

    Ok(ResolvedRetryBackoff {
        initial_delay_ms,
        max_delay_ms,
        jitter_ratio,
    })
}

fn default_codes() -> Vec<String> {
    DEFAULT_RETRYABLE_CODES
        .iter()
        .map(|code| (*code).to_owned())
        .collect()
}

fn resolve_parts(
    mode: &str,
    max_retries: Option<f64>,
    retryable_codes: Option<Vec<String>>,
    backoff: Option<BackoffConfig>,
    path: &str,
) -> Result<ResolvedRetryPolicy, RetryPolicyError> {
    match mode {
        "normal" => {
            let max_retries_value = max_retries.unwrap_or(DEFAULT_MAX_RETRIES);
            if !max_retries_value.is_finite()
                || max_retries_value.fract() != 0.0
                || max_retries_value < 0.0
                || max_retries_value > MAX_SAFE_INTEGER
            {
                return Err(invalid(format!(
                    "{path}.maxRetries must be a non-negative safe integer"
                )));
            }
            let codes = retryable_codes.unwrap_or_else(default_codes);
            if codes.is_empty() {
                return Err(invalid(format!("{path}.retryableCodes must not be empty")));
            }
            if codes.iter().any(|code| code.is_empty()) {
                return Err(invalid(format!(
                    "{path}.retryableCodes must contain only non-empty strings"
                )));
            }
            let mut seen = std::collections::HashSet::new();
            if codes.iter().any(|code| !seen.insert(code)) {
                return Err(invalid(format!(
                    "{path}.retryableCodes must not contain duplicates"
                )));
            }
            let backoff = resolve_backoff(backoff, &format!("{path}.backoff"))?;
            Ok(ResolvedRetryPolicy::Normal {
                max_retries: max_retries_value,
                retryable_codes: codes,
                initial_delay_ms: backoff.initial_delay_ms,
                max_delay_ms: backoff.max_delay_ms,
                jitter_ratio: backoff.jitter_ratio,
            })
        }
        "always" => {
            let backoff = resolve_backoff(backoff, &format!("{path}.backoff"))?;
            Ok(ResolvedRetryPolicy::Always {
                initial_delay_ms: backoff.initial_delay_ms,
                max_delay_ms: backoff.max_delay_ms,
                jitter_ratio: backoff.jitter_ratio,
            })
        }
        _ => Err(invalid(format!(
            "{path}.mode must be \"normal\" or \"always\""
        ))),
    }
}

/// Validate, default, and detach one typed provider-owned retry policy.
pub fn resolve_retry_policy(
    config: Option<&RetryPolicyConfig>,
    path: &str,
) -> Result<ResolvedRetryPolicy, RetryPolicyError> {
    let Some(config) = config else {
        let backoff = resolve_backoff(None, &format!("{path}.backoff"))?;
        return Ok(ResolvedRetryPolicy::Normal {
            max_retries: DEFAULT_MAX_RETRIES,
            retryable_codes: default_codes(),
            initial_delay_ms: backoff.initial_delay_ms,
            max_delay_ms: backoff.max_delay_ms,
            jitter_ratio: backoff.jitter_ratio,
        });
    };
    match config.clone() {
        RetryPolicyConfig::Normal {
            max_retries,
            retryable_codes,
            backoff,
        } => resolve_parts("normal", max_retries, retryable_codes, backoff, path),
        RetryPolicyConfig::Always { backoff, .. } => {
            resolve_parts("always", None, None, backoff, path)
        }
    }
}

fn json_number(
    object: &serde_json::Map<String, Value>,
    key: &str,
    invalid_message: impl FnOnce() -> String,
) -> Result<Option<f64>, RetryPolicyError> {
    let Some(value) = object.get(key) else {
        return Ok(None);
    };
    value
        .as_f64()
        .map(Some)
        .ok_or_else(|| invalid(invalid_message()))
}

fn optional_backoff(
    object: &serde_json::Map<String, Value>,
    path: &str,
) -> Result<Option<BackoffConfig>, RetryPolicyError> {
    let Some(value) = object.get("backoff") else {
        return Ok(None);
    };
    let Some(backoff_object) = value.as_object() else {
        return Err(invalid(format!("{path}.backoff must be an object")));
    };
    validate_keys(backoff_object, BACKOFF_KEYS, &format!("{path}.backoff"))?;
    let backoff_path = format!("{path}.backoff");
    Ok(Some(BackoffConfig {
        initial_delay_ms: json_number(backoff_object, "initialDelayMs", || {
            format!(
                "{backoff_path}.initialDelayMs must be a positive finite number no greater than {}",
                MAX_TIMER_DELAY_MS as u64
            )
        })?,
        max_delay_ms: json_number(backoff_object, "maxDelayMs", || {
            format!(
                "{backoff_path}.maxDelayMs must be a positive finite number no greater than {}",
                MAX_TIMER_DELAY_MS as u64
            )
        })?,
        jitter_ratio: json_number(backoff_object, "jitterRatio", || {
            format!("{backoff_path}.jitterRatio must be between 0 and 1")
        })?,
    }))
}

/// Resolve one untrusted JSON/config-boundary value, including exact unknown-key
/// validation that statically typed Rust values cannot express.
pub fn resolve_retry_policy_json(
    value: Option<&Value>,
    path: &str,
) -> Result<ResolvedRetryPolicy, RetryPolicyError> {
    let Some(value) = value else {
        return resolve_retry_policy(None, path);
    };
    let Some(object) = value.as_object() else {
        return Err(invalid(format!(
            "{path}.mode must be \"normal\" or \"always\""
        )));
    };
    let mode = object.get("mode").and_then(Value::as_str).unwrap_or("");
    if mode != "normal" && mode != "always" {
        return Err(invalid(format!(
            "{path}.mode must be \"normal\" or \"always\""
        )));
    }
    validate_keys(
        object,
        match mode {
            "always" => ALWAYS_POLICY_KEYS,
            _ => NORMAL_POLICY_KEYS,
        },
        path,
    )?;
    let retryable_codes = if mode == "normal" {
        object
            .get("retryableCodes")
            .map(|codes| {
                let Some(items) = codes.as_array() else {
                    return Err(invalid(format!(
                        "{path}.retryableCodes must contain only non-empty strings"
                    )));
                };
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    let Some(code) = item.as_str() else {
                        return Err(invalid(format!(
                            "{path}.retryableCodes must contain only non-empty strings"
                        )));
                    };
                    out.push(code.to_owned());
                }
                Ok(out)
            })
            .transpose()?
    } else {
        // Always mode intentionally ignores inactive normal-only controls,
        // including malformed layered values.
        None
    };
    let max_retries = if mode == "normal" {
        json_number(object, "maxRetries", || {
            format!("{path}.maxRetries must be a non-negative safe integer")
        })?
    } else {
        // Always mode intentionally ignores inactive normal-only controls,
        // including malformed layered values.
        None
    };
    resolve_parts(
        mode,
        max_retries,
        retryable_codes,
        optional_backoff(object, path)?,
        path,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn resolves_normal_defaults() {
        assert_eq!(
            resolve_retry_policy(None, "provider.retryPolicy").unwrap(),
            ResolvedRetryPolicy::Normal {
                max_retries: 5.0,
                retryable_codes: vec![
                    "EMPTY_RESPONSE".into(),
                    "RATE_LIMIT".into(),
                    "SERVER".into(),
                    "TIMEOUT".into(),
                    "TRANSPORT".into()
                ],
                initial_delay_ms: 500.0,
                max_delay_ms: 10_000.0,
                jitter_ratio: 0.1,
            }
        );
    }

    #[test]
    fn detaches_configured_codes_and_ignores_layered_normal_fields_in_always() {
        let config = json!({"mode":"always","maxRetries":5,"retryableCodes":["SERVER"]});
        assert_eq!(
            resolve_retry_policy_json(Some(&config), "provider.retryPolicy").unwrap(),
            ResolvedRetryPolicy::Always {
                initial_delay_ms: 500.0,
                max_delay_ms: 10_000.0,
                jitter_ratio: 0.1,
            }
        );
    }

    #[test]
    fn exact_validation_diagnostics() {
        let cases = [
            (json!({"mode":"normal","maxRetries":-1}), "maxRetries"),
            (json!({"mode":"normal","maxRetries":1.5}), "maxRetries"),
            (
                json!({"mode":"always","backoff":{"initialDelayMs":0}}),
                "initialDelayMs",
            ),
            (
                json!({"mode":"normal","backoff":{"initialDelayMs":20,"maxDelayMs":10}}),
                "less than or equal",
            ),
            (
                json!({"mode":"always","backoff":{"jitterRatio":1.1}}),
                "jitterRatio",
            ),
            (
                json!({"mode":"normal","retryableCodes":[]}),
                "must not be empty",
            ),
            (
                json!({"mode":"normal","retryableCodes":["SERVER","SERVER"]}),
                "duplicates",
            ),
            (
                json!({"mode":"normal","retryableCodes":[""]}),
                "non-empty strings",
            ),
            (
                json!({"mode":"normal","maxRetires":1}),
                "unknown key \"maxRetires\"",
            ),
            (
                json!({"mode":"always","backoff":{"initialDelay":1}}),
                "unknown key \"initialDelay\"",
            ),
            (
                json!({"mode":"sometimes"}),
                "mode must be \"normal\" or \"always\"",
            ),
        ];
        for (config, expected) in cases {
            let error = resolve_retry_policy_json(Some(&config), "provider.retryPolicy")
                .unwrap_err()
                .to_string();
            assert!(
                error.contains(expected),
                "{error} does not contain {expected}"
            );
        }
    }

    #[test]
    fn always_mode_ignores_inactive_normal_fields_even_when_malformed() {
        let config = json!({
            "mode":"always",
            "maxRetries":"not a number",
            "retryableCodes":"not an array"
        });
        assert!(matches!(
            resolve_retry_policy_json(Some(&config), "provider.retryPolicy").unwrap(),
            ResolvedRetryPolicy::Always { .. }
        ));
    }

    #[test]
    fn schemastery_schema_accepts_modes_and_materializes_field_bounds() {
        for mode in ["normal", "always"] {
            assert!(
                RETRY_POLICY_SCHEMA
                    .validate_json(&json!({"mode": mode}))
                    .is_ok(),
                "schema rejected mode {mode}"
            );
        }
        assert!(
            RETRY_POLICY_SCHEMA
                .validate_json(&json!({"mode":"normal","maxRetries":1.5}))
                .is_err()
        );
    }
}
