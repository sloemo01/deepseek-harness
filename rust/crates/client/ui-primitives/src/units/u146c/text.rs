//! Platform-neutral text/number formatting shared by client surfaces:
//! compact byte counts, relative-time bucketing, head/tail list caps and
//! markdown blockquote projection.

/// Byte count as compact user-facing size text (`312B`, `4.2KB`, `1.5MB`, `2.4GB`).
///
/// Whole-unit text with one decimal below ten of the chosen unit
/// (`file-size.ts`).
pub fn file_size_text(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes}B");
    }
    let kb = bytes as f64 / 1024.0;
    if kb < 1024.0 {
        return format!("{}KB", compact_unit(kb));
    }
    let mb = kb / 1024.0;
    if mb < 1024.0 {
        return format!("{}MB", compact_unit(mb));
    }
    let gb = mb / 1024.0;
    format!("{}GB", compact_unit(gb))
}

/// One decimal below ten of the unit, otherwise a rounded integer
/// (`kb < 10 ? kb.toFixed(1) : Math.round(kb)`).
fn compact_unit(value: f64) -> String {
    if value < 10.0 {
        // toFixed(1) rounds half away from zero for positive values, matching
        // the formatting below for every representable input here.
        format!("{value:.1}")
    } else {
        // Math.round: half towards positive infinity.
        format!("{}", (value + 0.5).floor() as u64)
    }
}

/// Relative-time bucket of a dated row's trailing label.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RelativeTimeUnit {
    Now,
    Minutes,
    Hours,
    Days,
    Months,
    Years,
}

impl RelativeTimeUnit {
    /// The lowercase token used in the TypeScript union.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Now => "now",
            Self::Minutes => "minutes",
            Self::Hours => "hours",
            Self::Days => "days",
            Self::Months => "months",
            Self::Years => "years",
        }
    }
}

/// Structured relative time: the bucket plus its magnitude (0 for `Now`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RelativeTime {
    pub unit: RelativeTimeUnit,
    pub n: u64,
}

const MINUTE_MS: u64 = 60_000;
const HOUR_MS: u64 = 3_600_000;
const DAY_MS: u64 = 86_400_000;

/// Compact relative time, as a structured bucket the renderer localizes
/// ("now"/"5min"/"3h"/"2d"/"4mo"/"1y" in en).
///
/// * `at` — epoch ms of the dated moment.
/// * `now` — current epoch ms (injected for pure rendering).
pub fn relative_time(at: u64, now: u64) -> RelativeTime {
    let diff = now.saturating_sub(at);
    if diff < MINUTE_MS {
        return RelativeTime {
            unit: RelativeTimeUnit::Now,
            n: 0,
        };
    }
    if diff < HOUR_MS {
        return RelativeTime {
            unit: RelativeTimeUnit::Minutes,
            n: diff / MINUTE_MS,
        };
    }
    if diff < DAY_MS {
        return RelativeTime {
            unit: RelativeTimeUnit::Hours,
            n: diff / HOUR_MS,
        };
    }
    if diff < 30 * DAY_MS {
        return RelativeTime {
            unit: RelativeTimeUnit::Days,
            n: diff / DAY_MS,
        };
    }
    if diff < 365 * DAY_MS {
        return RelativeTime {
            unit: RelativeTimeUnit::Months,
            n: diff / (30 * DAY_MS),
        };
    }
    RelativeTime {
        unit: RelativeTimeUnit::Years,
        n: diff / (365 * DAY_MS),
    }
}

/// The head/tail split metrics for a capped list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HeadTailCap {
    /// Rows beyond the cap (list length − maxLines); ≤ 0 means nothing is hidden.
    pub hidden: i64,
    /// Whether the list is over the cap and not expanded, so it shows a head/tail slice.
    pub capped: bool,
    /// Head-slice row count: `ceil(maxLines / 2)`.
    pub head_lines: u64,
    /// Tail-slice row count: the remainder after the head.
    pub tail_lines: u64,
}

/// Compute the head/tail cap metrics for a list of `total` rows against `max_lines`,
/// given whether the surface is expanded.
///
/// Pure arithmetic; the caller slices its own rows with `head_lines`/`tail_lines`
/// so a block can layer its own concerns on top (`head-tail-cap.ts`).
pub fn head_tail_cap(total: u64, max_lines: u64, expanded: bool) -> HeadTailCap {
    let hidden = total as i64 - max_lines as i64;
    let head_lines = max_lines.div_ceil(2);
    HeadTailCap {
        hidden,
        capped: hidden > 0 && !expanded,
        head_lines,
        tail_lines: max_lines - head_lines,
    }
}

/// Project selected visible text as an ordinary Markdown blockquote:
/// one `> `-prefixed line per normalized input line (`markdown/quote-text.ts`).
pub fn format_quote_text(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .split('\n')
        .map(|line| format!("> {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_sizes_use_one_decimal_below_ten_of_the_unit() {
        assert_eq!(file_size_text(0), "0B");
        assert_eq!(file_size_text(312), "312B");
        assert_eq!(file_size_text(1023), "1023B");
        assert_eq!(file_size_text(1024), "1.0KB");
        assert_eq!(file_size_text(4_301), "4.2KB");
        assert_eq!(file_size_text(15 * 1024), "15KB");
        assert_eq!(file_size_text(1024 * 1024), "1.0MB");
        assert_eq!(file_size_text(1_610_612), "1.5MB");
        assert_eq!(file_size_text(1024 * 1024 * 1024), "1.0GB");
        assert_eq!(file_size_text(2_577_326_694), "2.4GB");
        assert_eq!(file_size_text(11 * 1024 * 1024 * 1024), "11GB");
    }

    #[test]
    fn relative_time_buckets_match_the_oracle() {
        let now = 1_000_000_000_000;
        assert_eq!(
            relative_time(now, now),
            RelativeTime {
                unit: RelativeTimeUnit::Now,
                n: 0
            }
        );
        assert_eq!(
            relative_time(now - 59_999, now).unit,
            RelativeTimeUnit::Now
        );
        assert_eq!(
            relative_time(now - 60_000, now),
            RelativeTime {
                unit: RelativeTimeUnit::Minutes,
                n: 1
            }
        );
        assert_eq!(
            relative_time(now - 5 * 60_000, now).n,
            5
        );
        assert_eq!(
            relative_time(now - 3_600_000, now),
            RelativeTime {
                unit: RelativeTimeUnit::Hours,
                n: 1
            }
        );
        assert_eq!(
            relative_time(now - 86_400_000, now),
            RelativeTime {
                unit: RelativeTimeUnit::Days,
                n: 1
            }
        );
        assert_eq!(
            relative_time(now - 29 * 86_400_000, now).unit,
            RelativeTimeUnit::Days
        );
        assert_eq!(
            relative_time(now - 30 * 86_400_000, now),
            RelativeTime {
                unit: RelativeTimeUnit::Months,
                n: 1
            }
        );
        assert_eq!(
            relative_time(now - 365 * 86_400_000, now),
            RelativeTime {
                unit: RelativeTimeUnit::Years,
                n: 1
            }
        );
        // Future dates clamp to zero difference, matching Math.max(0, now - at).
        assert_eq!(
            relative_time(now + 86_400_000, now).unit,
            RelativeTimeUnit::Now
        );
    }

    #[test]
    fn head_tail_cap_splits_ceil_head_and_reports_hidden() {
        let cap = head_tail_cap(10, 5, false);
        assert_eq!(cap.hidden, 5);
        assert!(cap.capped);
        assert_eq!(cap.head_lines, 3);
        assert_eq!(cap.tail_lines, 2);
        assert!(!head_tail_cap(4, 5, false).capped);
        assert!(!head_tail_cap(10, 5, true).capped);
        assert_eq!(head_tail_cap(10, 4, false).head_lines, 2);
        assert_eq!(head_tail_cap(0, 4, false).hidden, -4);
    }

    #[test]
    fn quote_text_normalizes_line_endings_and_prefixes_every_line() {
        assert_eq!(format_quote_text("a\r\nb\rc\nd"), "> a\n> b\n> c\n> d");
        assert_eq!(format_quote_text(""), "> ");
    }
}
