//! Token accounting helpers shared by the Statistics table's step and turn levels.
//! Mirrors `stats-usage.ts`.

use crate::units::u072b::contract::StatsUsage;

/// Whether a value is a finite number.
pub fn is_number(value: Option<f64>) -> bool {
    value.is_some_and(f64::is_finite)
}

/// Whether one usage object reported any token bucket.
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
    usage?.output_tokens
}

/// Cache-read tokens reported by one usage object.
pub fn cache_read_tokens(usage: Option<&StatsUsage>) -> Option<f64> {
    usage.and_then(|usage| usage.cache_read_tokens)
}

/// Cache-write tokens reported by one usage object.
pub fn cache_write_tokens(usage: Option<&StatsUsage>) -> Option<f64> {
    usage.and_then(|usage| usage.cache_write_tokens)
}

/// Share of the prompt served from cache; null when nothing was reported.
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

    fn usage(
        input: Option<f64>,
        output: Option<f64>,
        read: Option<f64>,
        write: Option<f64>,
    ) -> StatsUsage {
        StatsUsage {
            input_tokens: input,
            output_tokens: output,
            cache_read_tokens: read,
            cache_write_tokens: write,
        }
    }

    #[test]
    fn context_sums_input_and_cache_buckets() {
        let value = usage(Some(100.0), Some(5.0), Some(30.0), Some(20.0));
        assert_eq!(context_tokens(Some(&value)), Some(150.0));
        assert_eq!(output_tokens(Some(&value)), Some(5.0));
    }

    #[test]
    fn empty_usage_reports_nothing() {
        let value = usage(None, None, None, None);
        assert_eq!(context_tokens(Some(&value)), None);
        assert_eq!(output_tokens(Some(&value)), None);
        assert_eq!(context_tokens(None), None);
    }

    #[test]
    fn cache_hit_rate_is_capped_at_one() {
        let value = usage(Some(0.0), None, Some(200.0), Some(100.0));
        assert_eq!(cache_hit_rate(Some(&value)), Some(200.0 / 300.0));
        let none_read = usage(Some(10.0), None, None, None);
        assert_eq!(cache_hit_rate(Some(&none_read)), None);
        let zero = usage(Some(0.0), None, Some(0.0), Some(0.0));
        assert_eq!(cache_hit_rate(Some(&zero)), None);
    }
}
