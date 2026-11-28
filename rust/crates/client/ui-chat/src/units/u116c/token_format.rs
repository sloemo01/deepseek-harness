//! Exact Chat token-count and cache-percentage formatting.

use dsh_ui_prelude::Locale;

pub use crate::units::u115a::format::{
    format_cache_hit_percent as format_cache_hit_percent_for_locale,
    format_exact_tokens as format_exact_tokens_for_locale,
    format_tokens as format_tokens_for_locale,
};

/// Translate one locale key with ordered substitutions, matching the `t` seat
/// passed through the web slot props.
pub trait ChatTranslator {
    fn translate(&self, key: &str, args: &[(&str, String)]) -> String;
}

impl<F> ChatTranslator for F
where
    F: Fn(&str, &[(&str, String)]) -> String,
{
    fn translate(&self, key: &str, args: &[(&str, String)]) -> String {
        self(key, args)
    }
}

fn scaled(candidate: f64) -> String {
    if candidate >= 100.0 {
        format!("{}", candidate.round() as u64)
    } else {
        let rounded = (candidate * 10.0).round() / 10.0;
        if rounded.fract() == 0.0 {
            format!("{}", rounded as u64)
        } else {
            format!("{rounded:.1}")
        }
    }
}

/// Compact token count: 517 / 12.2K / 517K / 1.2M.
pub fn format_tokens<T: ChatTranslator>(value: u64, t: &T) -> String {
    if value < 1_000 {
        value.to_string()
    } else if value < 1_000_000 {
        t.translate(
            "number.thousand",
            &[("value", scaled(value as f64 / 1_000.0))],
        )
    } else {
        t.translate(
            "number.million",
            &[("value", scaled(value as f64 / 1_000_000.0))],
        )
    }
}

/// Exact integer token count with locale-owned digit grouping.
pub fn format_exact_tokens<T: ChatTranslator>(value: u64, t: &T) -> String {
    let digits = value.to_string();
    let mut groups = Vec::new();
    let mut end = digits.len();
    while end > 0 {
        let start = end.saturating_sub(3);
        groups.push(&digits[start..end]);
        end = start;
    }
    groups.reverse();
    groups.join(&t.translate("number.groupSeparator", &[]))
}

/// Round a cache-read ratio to exact percentage units, with positive ties rounded up.
fn rounded_percent_units(cache_read_tokens: u64, denominator: u64, decimal_places: u8) -> u64 {
    let units_per_percent = if decimal_places == 0 { 1 } else { 10 };
    let scale = units_per_percent * 100;
    let doubled_scale = scale * 2;
    let denominator_quotient = denominator / doubled_scale;
    let denominator_remainder = denominator % doubled_scale;
    let mut lower = 0;
    let mut upper = scale;
    while lower < upper {
        let candidate = (lower + upper).div_ceil(2);
        let factor = candidate * 2 - 1;
        let threshold = factor * denominator_quotient
            + (factor * denominator_remainder).div_ceil(doubled_scale);
        if cache_read_tokens >= threshold {
            lower = candidate;
        } else {
            upper = candidate - 1;
        }
    }
    lower
}

fn display_percent_units(units: u64, decimal_places: u8) -> String {
    if decimal_places == 0 {
        return units.to_string();
    }
    let whole = units / 10;
    let tenths = units % 10;
    if tenths == 0 {
        whole.to_string()
    } else {
        format!("{whole}.{tenths}")
    }
}

/// Display-ready cache-hit share without rounding a partial hit to 100%.
///
/// `decimal_places` is the source type's `0 | 1`; nonzero values use tenths.
pub fn format_cache_hit_percent(
    cache_read_tokens: u64,
    prompt_tokens: u64,
    decimal_places: u8,
) -> Option<String> {
    format_cache_hit_percent_for_locale(cache_read_tokens, prompt_tokens, decimal_places)
}

/// Convenience adapter matching the migration crate's concrete locale enum.
pub fn format_tokens_locale(value: u64, locale: Locale) -> String {
    format_tokens_for_locale(value, locale)
}

/// Convenience adapter matching the migration crate's concrete locale enum.
pub fn format_exact_tokens_locale(value: u64, locale: Locale) -> String {
    format_exact_tokens_for_locale(value, locale)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn en(key: &str, args: &[(&str, String)]) -> String {
        match key {
            "number.thousand" => format!("{}K", args[0].1),
            "number.million" => format!("{}M", args[0].1),
            "number.groupSeparator" => ",".into(),
            _ => key.into(),
        }
    }

    #[test]
    fn compact_and_exact_counts_match_source_examples() {
        assert_eq!(format_tokens(517, &en), "517");
        assert_eq!(format_tokens(12_200, &en), "12.2K");
        assert_eq!(format_tokens(517_000, &en), "517K");
        assert_eq!(format_tokens(1_200_000, &en), "1.2M");
        assert_eq!(format_exact_tokens(12_345_678, &en), "12,345,678");
    }
}
