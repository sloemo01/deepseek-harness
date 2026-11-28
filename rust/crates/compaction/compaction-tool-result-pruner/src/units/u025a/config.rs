//! Configuration resolution for deterministic tool-result pruning.

use super::types::{ResolvedConfig, ToolResultPruneConfig};

/// Fixed marker substituted for every removed middle span.
pub const PRUNE_MARKER: &str = "\n\n[... tool result middle pruned ...]\n\n";

/// Low-friction defaults for coding-agent tool output.
pub const DEFAULTS: ResolvedConfig = ResolvedConfig {
    threshold_chars: 8192,
    head_chars: 4096,
    tail_chars: 1024,
};

const CONFIG_KEYS: [&str; 3] = ["thresholdChars", "headChars", "tailChars"];

/// Count Unicode code points without splitting surrogate pairs.
///
/// Rust strings are valid UTF-8, so `chars()` already iterates Unicode scalar
/// values — the exact analogue of the oracle's `Array.from(text).length`,
/// which counts UTF-16 surrogate pairs as one code point.
pub fn code_point_length(text: &str) -> usize {
    text.chars().count()
}

/// Format a number the way JavaScript string interpolation renders it, so
/// validation error text matches the oracle byte for byte.
fn js_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e21 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

fn assert_positive_integer(name: &str, value: f64) -> Result<u64, String> {
    if value.fract() != 0.0 || value <= 0.0 || value.is_nan() {
        return Err(format!(
            "ToolResultPruneConfig: {name} ({}) must be a positive integer",
            js_number(value)
        ));
    }
    Ok(value as u64)
}

fn assert_non_negative_integer(name: &str, value: f64) -> Result<u64, String> {
    if value.fract() != 0.0 || value < 0.0 || value.is_nan() {
        return Err(format!(
            "ToolResultPruneConfig: {name} ({}) must be a non-negative integer",
            js_number(value)
        ));
    }
    Ok(value as u64)
}

/// Resolve and validate pruning budgets.
///
/// Error ordering and message text are wire-visible and match the oracle:
/// integer validation of `thresholdChars`, `headChars`, `tailChars` in that
/// order, then the emitted-budget check.
pub fn resolve_config(config: ToolResultPruneConfig) -> Result<ResolvedConfig, String> {
    let threshold = assert_positive_integer(
        "thresholdChars",
        config
            .threshold_chars
            .unwrap_or(DEFAULTS.threshold_chars as f64),
    )?;
    let head = assert_non_negative_integer(
        "headChars",
        config.head_chars.unwrap_or(DEFAULTS.head_chars as f64),
    )?;
    let tail = assert_non_negative_integer(
        "tailChars",
        config.tail_chars.unwrap_or(DEFAULTS.tail_chars as f64),
    )?;

    let emitted_chars = head + code_point_length(PRUNE_MARKER) as u64 + tail;
    if emitted_chars > threshold {
        return Err(format!(
            "ToolResultPruneConfig: headChars + marker + tailChars ({emitted_chars}) must be at most thresholdChars ({threshold})"
        ));
    }
    Ok(ResolvedConfig {
        threshold_chars: threshold,
        head_chars: head,
        tail_chars: tail,
    })
}

/// Resolve configuration from its raw JSON wire form, applying the oracle's
/// unknown-key rejection before numeric validation.
///
/// Non-numeric scalars fail the integer check, matching the oracle where
/// `Number.isInteger` rejects them; their interpolation uses the JSON text
/// rather than JavaScript's lossy string coercion.
pub fn resolve_config_json(value: &serde_json::Value) -> Result<ResolvedConfig, String> {
    let mut config = ToolResultPruneConfig::default();
    if let serde_json::Value::Object(map) = value {
        for (key, entry) in map {
            if !CONFIG_KEYS.contains(&key.as_str()) {
                return Err(format!(
                    "ToolResultPruneConfig: unknown key \"{key}\" (allowed: thresholdChars, headChars, tailChars)"
                ));
            }
            let number = entry.as_f64().unwrap_or(f64::NAN);
            match key.as_str() {
                "thresholdChars" => config.threshold_chars = Some(number),
                "headChars" => config.head_chars = Some(number),
                "tailChars" => config.tail_chars = Some(number),
                _ => unreachable!("key membership checked above"),
            }
        }
    }
    resolve_config(config)
}
