//! Exact signed millisecond spans.

use serde::{Deserialize, Serialize};

const MS_PER_SECOND: f64 = 1_000.0;
const SECONDS_PER_DAY: i64 = 86_400;
const SECONDS_PER_HOUR: i64 = 3_600;
const SECONDS_PER_MINUTE: i64 = 60;
const MAX_SPAN_MS: f64 = 9_007_199_254_740_991.0;

fn js_number(value: f64) -> String {
    if value.is_nan() {
        return "NaN".into();
    }
    if value == f64::INFINITY {
        return "Infinity".into();
    }
    if value == f64::NEG_INFINITY {
        return "-Infinity".into();
    }
    let absolute = value.abs();
    if absolute != 0.0 && !(1e-6..1e21).contains(&absolute) {
        let scientific = format!("{value:e}");
        if let Some((mantissa, exponent)) = scientific.split_once('e') {
            let sign = if exponent.starts_with('-') { "" } else { "+" };
            return format!("{mantissa}e{sign}{exponent}");
        }
        return scientific;
    }
    value.to_string()
}

/// One signed span of time in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Serialize, Deserialize)]
pub struct Duration {
    milliseconds: f64,
}

impl Duration {
    /// Build one span from an exactly representable finite millisecond count.
    pub fn from_milliseconds(milliseconds: f64) -> Result<Self, String> {
        if !milliseconds.is_finite() {
            return Err(format!(
                "duration milliseconds must be finite, got {}",
                js_number(milliseconds)
            ));
        }
        if milliseconds.abs() > MAX_SPAN_MS {
            return Err(format!(
                "duration milliseconds must not exceed {MAX_SPAN_MS} so its parts stay exact, got {}",
                js_number(milliseconds)
            ));
        }
        Ok(Self { milliseconds })
    }

    pub fn milliseconds(&self) -> f64 {
        self.milliseconds
    }

    /// Split a non-negative span into whole written parts.
    pub fn decompose(&self) -> Result<DurationParts, String> {
        if self.milliseconds < 0.0 {
            return Err("a negative duration has no whole-part decomposition".into());
        }
        let mut seconds = (self.milliseconds / MS_PER_SECOND).floor() as i64;
        let days = seconds / SECONDS_PER_DAY;
        seconds %= SECONDS_PER_DAY;
        let hours = seconds / SECONDS_PER_HOUR;
        seconds %= SECONDS_PER_HOUR;
        let minutes = seconds / SECONDS_PER_MINUTE;
        seconds %= SECONDS_PER_MINUTE;
        Ok(DurationParts {
            days,
            hours,
            minutes,
            seconds,
            milliseconds: self.milliseconds
                - (self.milliseconds / MS_PER_SECOND).floor() * MS_PER_SECOND,
        })
    }
}

/// Whole parts of one non-negative span.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DurationParts {
    pub days: i64,
    pub hours: i64,
    pub minutes: i64,
    pub seconds: i64,
    pub milliseconds: f64,
}
