//! Token accounting helpers shared by step, turn, compaction, and totals rows.

use super::contract::StatsUsage;

/// Whether a value is a finite number.
pub fn is_number(value: Option<f64>) -> bool {
    value.is_some_and(f64::is_finite)
}

fn reported(usage: Option<&StatsUsage>) -> bool {
    usage.is_some_and(|usage| {
        usage.input_tokens.is_some()
            || usage.output_tokens.is_some()
            || usage.cache_read_tokens.is_some()
            || usage.cache_write_tokens.is_some()
    })
}

/// Prompt length: input, cache read, and cache write do not overlap.
pub fn context_tokens(usage: Option<&StatsUsage>) -> Option<f64> {
    if !reported(usage) {
        return None;
    }
    let usage = usage?;
    Some(
        usage.input_tokens.unwrap_or(0.0)
            + usage.cache_read_tokens.unwrap_or(0.0)
            + usage.cache_write_tokens.unwrap_or(0.0),
    )
}

/// Output tokens reported by one usage object.
pub fn output_tokens(usage: Option<&StatsUsage>) -> Option<f64> {
    if !reported(usage) {
        return None;
    }
    usage.and_then(|usage| usage.output_tokens)
}

/// Cache-read tokens reported by one usage object.
pub fn cache_read_tokens(usage: Option<&StatsUsage>) -> Option<f64> {
    usage.and_then(|usage| usage.cache_read_tokens)
}

/// Cache-write tokens reported by one usage object.
pub fn cache_write_tokens(usage: Option<&StatsUsage>) -> Option<f64> {
    usage.and_then(|usage| usage.cache_write_tokens)
}

/// Share of the prompt served from cache; null when it cannot be derived.
pub fn cache_hit_rate(usage: Option<&StatsUsage>) -> Option<f64> {
    let context = context_tokens(usage)?;
    if context <= 0.0 {
        return None;
    }
    let read = cache_read_tokens(usage)?;
    Some((read / context).min(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_accounting_matches_contract() {
        let usage = StatsUsage {
            input_tokens: Some(10.0),
            output_tokens: Some(7.0),
            cache_read_tokens: Some(4.0),
            cache_write_tokens: Some(2.0),
        };
        assert_eq!(context_tokens(Some(&usage)), Some(16.0));
        assert_eq!(output_tokens(Some(&usage)), Some(7.0));
        assert_eq!(cache_hit_rate(Some(&usage)), Some(0.25));
        assert_eq!(context_tokens(None), None);
    }
}
