//! Reverse linear wall-clock axis shared by report columns.

use super::policy::{HISTORY_MS, MINUTE_MS};

/// One linear wall-clock axis shared by every report column.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimeScale {
    pub anchor: f64,
    pub start: f64,
    /// Full pixel height of the visible history window.
    pub height: f64,
}

impl TimeScale {
    pub fn new(anchor: f64, pixels_per_hour: f64) -> Self {
        Self {
            anchor,
            start: anchor - HISTORY_MS,
            height: HISTORY_MS / 3_600_000.0 * pixels_per_hour,
        }
    }

    pub fn clamp_time(&self, time: f64) -> f64 {
        time.max(self.start).min(self.anchor)
    }

    /// Map a wall-clock timestamp to the shared vertical axis.
    pub fn position(&self, time: f64) -> f64 {
        self.height * (1.0 - (self.clamp_time(time) - self.start) / HISTORY_MS)
    }

    /// Map a vertical offset back to wall-clock time.
    pub fn time(&self, position: f64) -> f64 {
        let fraction = position / self.height;
        self.clamp_time(self.anchor * (1.0 - fraction) + self.start * fraction)
    }

    /// Minute-resolution ticks, ordered newest first and separated enough for labels.
    /// Calendar rounding intentionally follows the d3-time contract for minute/hour/day
    /// ticks while staying dependency-free in native Rust.
    pub fn ticks(&self, top: f64, height: f64, spacing: f64) -> Vec<f64> {
        let newest = self.time(top);
        let oldest = self.time(top + height);
        let span = (newest - oldest).abs().max(MINUTE_MS);
        let target_count = (height / spacing).max(1.0).floor();
        let raw_step = span / target_count.max(1.0);
        let steps = [
            MINUTE_MS,
            5.0 * MINUTE_MS,
            15.0 * MINUTE_MS,
            30.0 * MINUTE_MS,
            3_600_000.0,
            3.0 * 3_600_000.0,
            6.0 * 3_600_000.0,
            12.0 * 3_600_000.0,
            86_400_000.0,
            7.0 * 86_400_000.0,
            30.0 * 86_400_000.0,
        ];
        let step = steps
            .iter()
            .copied()
            .find(|step| *step >= raw_step)
            .unwrap_or(30.0 * 86_400_000.0);
        let first = (oldest / step).ceil() * step;
        let mut values = vec![];
        let mut value = first;
        while value <= newest {
            if value % MINUTE_MS == 0.0 {
                values.push(value);
            }
            value += step;
        }
        values.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
        let mut previous = f64::NEG_INFINITY;
        values
            .into_iter()
            .filter(|value| {
                let position = self.position(*value);
                if position - previous < spacing * 0.65 {
                    return false;
                }
                previous = position;
                true
            })
            .collect()
    }
}

pub fn scale_at(zoom: f64, scales: &[f64]) -> f64 {
    if scales.is_empty() {
        return 0.0;
    }
    let position = zoom.clamp(0.0, scales.len() as f64 - 1.0);
    let lower = position.floor() as usize;
    let upper = position.ceil() as usize;
    let start = scales[lower.min(scales.len() - 1)];
    let end = scales[upper.min(scales.len() - 1)];
    start * (end / start).powf(position - lower as f64)
}

pub fn zoom_for(pixels: f64, scales: &[f64]) -> f64 {
    if scales.is_empty() {
        return 0.0;
    }
    let Some(upper) = scales.iter().position(|value| *value >= pixels) else {
        return scales.len() as f64 - 1.0;
    };
    if upper == 0 {
        return 0.0;
    }
    let low = scales[upper - 1];
    let high = scales[upper];
    upper as f64 - 1.0 + (pixels / low).ln() / (high / low).ln()
}
