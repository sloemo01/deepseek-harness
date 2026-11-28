//! Progress formatting and native progress-bar presentation.

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{self, App, div, px, relative};
use dsh_ui_prelude::theme::ActiveTheme;

use crate::units::u053b::records::TaskStatus;
use crate::units::u053b::tasks::{PROGRESS_STATES, ProgressParts};
use crate::units::u057c::copy;
use crate::units::u057c::style;

/// Keep incomplete work below 100 at the chosen display precision.
pub fn format_progress(value: f64, decimals: u32) -> String {
    let percent = value.clamp(0.0, 1.0) * 100.0;
    let cap = if value < 1.0 {
        100.0 - 10f64.powi(-(decimals as i32))
    } else {
        100.0
    };
    format!("{:.*}", decimals as usize, percent.min(cap))
}

/// Show a stored sibling weight rounded to at most two decimal places, without trailing zeros.
pub fn format_weight(weight: f64) -> String {
    let rounded = (weight * 100.0).round() / 100.0;
    if rounded.fract() == 0.0 {
        format!("{}", rounded as i64)
    } else {
        format!("{rounded:.2}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    }
}

pub fn progress_part_key(state: &str) -> &'static str {
    match state {
        "done" => "completedWork",
        "active" => "activeWork",
        "blocked" => "blockedWork",
        _ => "pendingWork",
    }
}

/// Accessible value text and tooltip breakdown for segmented progress.
pub fn progress_breakdown(parts: &ProgressParts, decimals: u32, language: &str) -> String {
    PROGRESS_STATES
        .iter()
        .map(|state| {
            let part = parts.get(state);
            let percent = if *state == "done" {
                format_progress(part.fraction, decimals)
            } else {
                format!("{:.*}", decimals as usize, part.fraction * 100.0)
            };
            let count = part.leaves.to_string();
            copy::translate(
                language,
                progress_part_key(state),
                &[("count", count.as_str()), ("percent", percent.as_str())],
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn visible_progress_states(parts: &ProgressParts) -> Vec<&'static str> {
    PROGRESS_STATES
        .iter()
        .copied()
        .filter(|state| parts.get(state).fraction > 0.0)
        .collect()
}

/// Keyboard cycling order of segmented progress (`ArrowLeft`/`ArrowRight`).
pub fn cycle_progress_state(
    parts: &ProgressParts,
    current: Option<&str>,
    direction: i32,
) -> Option<&'static str> {
    let visible = visible_progress_states(parts);
    if visible.is_empty() {
        return None;
    }
    let index = current.and_then(|item| visible.iter().position(|state| *state == item));
    let next = match index {
        None if direction >= 0 => 0,
        None => visible.len() - 1,
        Some(index) => {
            let len = visible.len() as i32;
            ((index as i32 + direction + len) % len) as usize
        }
    };
    Some(visible[next])
}

/// Native equivalent of the determinate `.timeline-progress` bar. Segment hover tooltip
/// expansion is represented by the caller's state; the paint geometry and status colors are exact.
pub fn progress_bar(
    value: f64,
    status: TaskStatus,
    parts: Option<&ProgressParts>,
    compact: bool,
    cx: &App,
) -> gpui::Div {
    let theme = cx.theme();
    let height = if compact {
        px(style::TASK_PROGRESS_HEIGHT)
    } else {
        px(style::PROGRESS_HEIGHT)
    };
    let mut bar = div()
        .flex()
        .h(height)
        .w_full()
        .min_w_0()
        .rounded(px(8.0))
        .border_1()
        .border_color(theme.palette.alias_border_l1)
        .bg(theme.palette.alias_bg_layer_1)
        .overflow_hidden();
    if let Some(parts) = parts {
        for state in PROGRESS_STATES {
            let part = parts.get(state);
            if part.fraction <= 0.0 {
                continue;
            }
            let color = match state {
                "done" => theme.palette.alias_state_success_primary,
                "active" => theme.palette.alias_state_business_primary,
                "blocked" => theme.palette.alias_label_secondary,
                _ => theme.palette.alias_bg_base,
            };
            bar = bar.child(
                div()
                    .h_full()
                    .w(relative(part.fraction.clamp(0.0, 1.0) as f32))
                    .bg(color),
            );
        }
    } else {
        let color = style::status_color(theme, status.as_str());
        bar = bar.child(
            div()
                .h_full()
                .w(relative(value.clamp(0.0, 1.0) as f32))
                .bg(color),
        );
    }
    bar
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_caps_incomplete_values() {
        assert_eq!(format_progress(1.0, 2), "100.00");
        assert_eq!(format_progress(0.99999, 2), "99.99");
        assert_eq!(format_progress(0.5, 0), "50");
    }

    #[test]
    fn weight_uses_two_decimal_display() {
        assert_eq!(format_weight(1.0), "1");
        assert_eq!(format_weight(1.234), "1.23");
    }
}
