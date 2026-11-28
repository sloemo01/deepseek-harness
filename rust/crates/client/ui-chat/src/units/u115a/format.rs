//! Pure display formatting shared by Chat rows, statistics, and navigation.

use dsh_prelude::chrono::{Datelike, Local, TimeZone, Timelike};
use dsh_ui_prelude::Locale;

use crate::units::u115a::locale::{common_t, t_with};

/// Compact token count: 517 / 12.2K / 517K / 1.2M.
pub fn format_tokens(value: u64, locale: Locale) -> String {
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
    if value < 1_000 {
        value.to_string()
    } else if value < 1_000_000 {
        common_t(locale, "number.thousand").replace("{value}", &scaled(value as f64 / 1_000.0))
    } else {
        common_t(locale, "number.million").replace("{value}", &scaled(value as f64 / 1_000_000.0))
    }
}

/// Exact integer token count with locale-owned digit grouping.
pub fn format_exact_tokens(value: u64, locale: Locale) -> String {
    let digits = value.to_string();
    let mut groups = Vec::new();
    let bytes = digits.as_bytes();
    let mut end = bytes.len();
    while end > 0 {
        let start = end.saturating_sub(3);
        groups.push(&digits[start..end]);
        end = start;
    }
    groups.reverse();
    groups.join(&crate::units::u115a::locale::t(
        locale,
        "number.groupSeparator",
    ))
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
pub fn format_cache_hit_percent(
    cache_read_tokens: u64,
    prompt_tokens: u64,
    decimal_places: u8,
) -> Option<String> {
    if prompt_tokens == 0 {
        return None;
    }
    let missed_input_tokens = prompt_tokens.saturating_sub(cache_read_tokens);
    if missed_input_tokens == 0 {
        return Some("100".into());
    }
    let rounded_units = rounded_percent_units(cache_read_tokens, prompt_tokens, decimal_places);
    let full_hit_units = if decimal_places == 0 { 100 } else { 1_000 };
    if rounded_units < full_hit_units {
        return Some(display_percent_units(rounded_units, decimal_places));
    }

    let mut distinguishing_places = 1u32;
    let mut scaled_double_gap = missed_input_tokens.saturating_mul(200);
    let denominator_tens = prompt_tokens / 10;
    while scaled_double_gap <= denominator_tens {
        scaled_double_gap = scaled_double_gap.saturating_mul(10);
        distinguishing_places += 1;
    }
    let denominator_ones = prompt_tokens % 10;
    let mut rounded_loss = 5u64;
    for loss in 1..5u64 {
        let factor = loss * 2 + 1;
        let threshold = factor * denominator_tens + factor * denominator_ones / 10;
        if scaled_double_gap <= threshold {
            rounded_loss = loss;
            break;
        }
    }
    Some(format!(
        "99.{}{}",
        "9".repeat((distinguishing_places - 1) as usize),
        10 - rounded_loss
    ))
}

/// Prepare complete or streaming reasoning for display.
pub fn reasoning_text(text: &str) -> &str {
    if !text.starts_with('<') {
        return text;
    }
    const OPENING: &str = "<signature>";
    if OPENING.starts_with(text) {
        return "";
    }
    if !text.starts_with(OPENING) {
        return text;
    }
    const CLOSING: &str = "</signature>";
    let Some(end) = text.find(CLOSING) else {
        return "";
    };
    let mut start = end + CLOSING.len();
    let bytes = text.as_bytes();
    while start < bytes.len() {
        if bytes[start] == b'\n' {
            start += 1;
        } else if bytes[start] == b'\r' && bytes.get(start + 1) == Some(&b'\n') {
            start += 2;
        } else {
            break;
        }
    }
    &text[start..]
}

/// Whitespace-collapsed bounded preview used identically by the loaded rail and host outline.
pub fn preview_text<'a>(parts: impl IntoIterator<Item = &'a str>, limit: usize) -> String {
    let mut text = String::new();
    let mut unread = false;
    for part in parts {
        if text.len() >= limit * 2 {
            unread = true;
            break;
        }
        let clipped = part.len() > limit * 2;
        let chunk = if clipped { &part[..limit * 2] } else { part };
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(chunk);
        if clipped {
            unread = true;
            break;
        }
    }
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.chars().count() > limit.saturating_sub(1) {
        let cut: String = normalized.chars().take(limit.saturating_sub(1)).collect();
        format!("{}…", cut.trim_end())
    } else if unread {
        format!("{normalized}…")
    } else {
        normalized
    }
}

/// One numeric value or localized unit in an elapsed-time label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunDurationPart {
    pub text: String,
    pub numeric: bool,
}

/// Build elapsed-time fragments; negatives clamp to zero and fractions floor.
pub fn format_run_duration(ms: i64, locale: Locale) -> Vec<RunDurationPart> {
    let total = (ms.max(0) as u64) / 1000;
    let hours = total / 3600;
    let minutes = total / 60 % 60;
    let seconds = total % 60;
    let mut parts = Vec::new();
    if hours > 0 {
        parts.push(RunDurationPart {
            text: hours.to_string(),
            numeric: true,
        });
        parts.push(RunDurationPart {
            text: crate::units::u115a::locale::t(locale, "duration.hourUnit"),
            numeric: false,
        });
    }
    if total >= 60 {
        parts.push(RunDurationPart {
            text: minutes.to_string(),
            numeric: true,
        });
        parts.push(RunDurationPart {
            text: crate::units::u115a::locale::t(locale, "duration.minuteUnit"),
            numeric: false,
        });
    }
    parts.push(RunDurationPart {
        text: seconds.to_string(),
        numeric: true,
    });
    parts.push(RunDurationPart {
        text: crate::units::u115a::locale::t(locale, "duration.secondUnit"),
        numeric: false,
    });
    parts
}

/// Decode-throughput figure: whole tokens from ten up, one decimal below.
pub fn format_tokens_per_second(tps: f64) -> String {
    let clamped = tps.max(0.0);
    if clamped >= 10.0 {
        format!("{}", clamped.round() as u64)
    } else {
        let rounded = (clamped * 10.0).round() / 10.0;
        if rounded.fract() == 0.0 {
            format!("{}", rounded as u64)
        } else {
            format!("{rounded:.1}")
        }
    }
}

fn local_datetime(ms: i64) -> dsh_prelude::chrono::DateTime<Local> {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .unwrap_or_else(Local::now)
}

fn pad2(n: u32) -> String {
    format!("{n:02}")
}

/// Compact local timestamp for message actions, matching `formatMessageClock`.
pub fn format_message_clock(time_ms: i64, now_ms: i64, locale: Locale) -> String {
    let d = local_datetime(time_ms);
    let n = local_datetime(now_ms);
    let clock = format!("{}:{}", pad2(d.hour()), pad2(d.minute()));
    if d.year() == n.year() && d.month() == n.month() && d.day() == n.day() {
        return clock;
    }
    let args = [
        ("y", d.year().to_string()),
        ("m", d.month().to_string()),
        ("d", d.day().to_string()),
    ];
    let key = if d.year() == n.year() {
        "clock.md"
    } else {
        "clock.ymd"
    };
    format!("{} {clock}", t_with(locale, key, &args))
}

/// Extract Markdown text only from a valid compaction/summary event payload.
pub fn compaction_summary_text(
    event_type: &str,
    data: &dsh_prelude::serde_json::Value,
) -> Option<String> {
    if event_type != "compaction/summary" {
        return None;
    }
    let blocks = data.get("summary")?.as_array()?;
    let mut text = String::new();
    for block in blocks {
        if block.get("type").and_then(|v| v.as_str()) != Some("text") {
            continue;
        }
        text.push_str(block.get("text")?.as_str()?);
    }
    (!text.trim().is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_and_exact_token_counts_follow_source_rules() {
        assert_eq!(format_tokens(517, Locale::En), "517");
        assert_eq!(format_tokens(12_200, Locale::En), "12.2K");
        assert_eq!(format_tokens(517_000, Locale::En), "517K");
        assert_eq!(format_tokens(1_200_000, Locale::En), "1.2M");
        assert_eq!(format_exact_tokens(12_345_678, Locale::En), "12,345,678");
    }

    #[test]
    fn cache_hit_never_rounds_a_partial_hit_to_100() {
        assert_eq!(
            format_cache_hit_percent(999, 1000, 0).as_deref(),
            Some("99.9")
        );
        assert_eq!(
            format_cache_hit_percent(1000, 1000, 0).as_deref(),
            Some("100")
        );
        assert_eq!(format_cache_hit_percent(0, 1000, 0).as_deref(), Some("0"));
        assert_eq!(format_cache_hit_percent(1, 0, 0), None);
    }

    #[test]
    fn signature_reasoning_is_hidden_until_closed() {
        assert_eq!(reasoning_text("<signature>abc"), "");
        assert_eq!(
            reasoning_text("<signature>abc</signature>\nvisible"),
            "visible"
        );
        assert_eq!(reasoning_text("plain"), "plain");
    }

    #[test]
    fn duration_parts_match_units_without_leading_zeroes() {
        let parts = format_run_duration(3_661_000, Locale::En);
        let text: String = parts.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(text, "1h 1m 1s");
    }
}
