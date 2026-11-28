//! Determinate task progress formatting, interaction state, and native GPUI presentation.

use dsh_ui_prelude::gpui::{self, AnyElement, App, div, px, relative};
use dsh_ui_prelude::{ActiveTheme, FluentBuilder, IntoElement, ParentElement, Styled};

use super::locales::TimelineCopy;
use crate::units::u053b::{PROGRESS_STATES, ProgressParts, TaskStatus};

/// Display precision accepted by settings (`0..=3`).
pub type ProgressPrecision = u8;

/// Keep incomplete work below 100 at the chosen display precision.
pub fn format_progress(value: f64, decimals: ProgressPrecision) -> String {
    let decimals = decimals.min(3) as usize;
    let percent = value.clamp(0.0, 1.0) * 100.0;
    let cap = if value < 1.0 {
        100.0 - 10_f64.powi(-(decimals as i32))
    } else {
        100.0
    };
    format!("{:.*}", decimals, percent.min(cap))
}

/// Show a task weight independently of progress precision: at most two decimals,
/// without trailing zeroes.
pub fn format_weight(weight: f64) -> String {
    let rounded = format!("{weight:.2}");
    let normalized: f64 = rounded.parse().unwrap_or(weight);
    format!("{normalized}")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProgressState {
    Done,
    Active,
    Pending,
    Blocked,
}

impl ProgressState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Active => "active",
            Self::Pending => "pending",
            Self::Blocked => "blocked",
        }
    }

    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Done => "completedWork",
            Self::Active => "activeWork",
            Self::Pending => "pendingWork",
            Self::Blocked => "blockedWork",
        }
    }

    pub const fn all() -> [Self; 4] {
        [Self::Done, Self::Active, Self::Pending, Self::Blocked]
    }
}

impl std::str::FromStr for ProgressState {
    type Err = ();
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "done" => Ok(Self::Done),
            "active" => Ok(Self::Active),
            "blocked" => Ok(Self::Blocked),
            "pending" => Ok(Self::Pending),
            _ => Err(()),
        }
    }
}

fn part<'a>(
    parts: &'a ProgressParts,
    state: ProgressState,
) -> &'a crate::units::u053b::tasks::ProgressPart {
    parts.get(state.as_str())
}

/// Interaction state owned by a native view. Timers live in the containing GPUI view;
/// `expand_after_delay` is the deterministic reducer invoked at the 500ms deadline.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProgressInteraction {
    pub hovered: Option<(ProgressState, bool)>,
    pub dismissed: bool,
}

impl ProgressInteraction {
    pub fn select(&mut self, state: Option<ProgressState>) {
        self.hovered = state.map(|state| (state, false));
    }

    pub fn clear(&mut self) {
        self.hovered = None;
        self.dismissed = false;
    }

    pub fn reset_for_parts(&mut self, segmented: bool) {
        if !segmented {
            self.clear();
        }
    }

    pub fn focus(&mut self, parts: &ProgressParts) {
        let first = ProgressState::all()
            .into_iter()
            .find(|state| part(parts, *state).fraction > 0.0);
        self.select(first);
    }

    pub fn expand_after_delay(&mut self, expected: ProgressState) {
        if self.hovered.is_some_and(|(state, _)| state == expected) {
            self.hovered = Some((expected, true));
        }
    }

    /// Returns whether the key was consumed, matching prevented default+propagation.
    pub fn key(&mut self, key: &str, parts: &ProgressParts, segmented: bool) -> bool {
        if segmented && key == "Escape" {
            self.hovered = None;
            self.dismissed = true;
            return true;
        }
        if key != "ArrowLeft" && key != "ArrowRight" {
            return false;
        }
        let visible: Vec<ProgressState> = ProgressState::all()
            .into_iter()
            .filter(|state| part(parts, *state).fraction > 0.0)
            .collect();
        if visible.is_empty() {
            return false;
        }
        let direction = if key == "ArrowRight" { 1isize } else { -1isize };
        let current = self
            .hovered
            .and_then(|(state, _)| visible.iter().position(|candidate| *candidate == state))
            .map(|index| index as isize);
        let index = match current {
            None if direction == 1 => 0,
            None => visible.len() - 1,
            Some(index) => (index + direction).rem_euclid(visible.len() as isize) as usize,
        };
        self.select(Some(visible[index]));
        true
    }
}

pub fn describe_part(
    parts: &ProgressParts,
    state: ProgressState,
    decimals: ProgressPrecision,
    copy: TimelineCopy<'_>,
) -> String {
    let item = part(parts, state);
    let percent = if state == ProgressState::Done {
        format_progress(item.fraction, decimals)
    } else {
        format!("{:.*}", decimals.min(3) as usize, item.fraction * 100.0)
    };
    copy.format(
        state.label_key(),
        &[("count", item.leaves.to_string()), ("percent", percent)],
    )
}

pub fn breakdown(
    parts: &ProgressParts,
    decimals: ProgressPrecision,
    copy: TimelineCopy<'_>,
) -> String {
    PROGRESS_STATES
        .iter()
        .filter_map(|name| name.parse::<ProgressState>().ok())
        .map(|state| describe_part(parts, state, decimals, copy))
        .collect::<Vec<_>>()
        .join("\n")
}

fn normalized_title(title: &str) -> String {
    title.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Tooltip lines after hover selection and its optional 500ms expansion.
pub fn tooltip_lines(
    parts: &ProgressParts,
    interaction: &ProgressInteraction,
    decimals: ProgressPrecision,
    copy: TimelineCopy<'_>,
) -> Vec<String> {
    let Some((state, expanded)) = interaction.hovered else {
        return ProgressState::all()
            .into_iter()
            .map(|state| describe_part(parts, state, decimals, copy))
            .collect();
    };
    let item = part(parts, state);
    let mut lines = vec![describe_part(parts, state, decimals, copy)];
    if expanded {
        let visible = if item.leaves > 6 { 5 } else { 6 };
        lines.extend(
            item.titles
                .iter()
                .take(visible)
                .map(|title| format!("- {}", normalized_title(title))),
        );
        if item.leaves > 6 {
            lines.push("- ...".into());
        }
    }
    lines
}

pub fn progress_aria_value_text(
    value: f64,
    decimals: ProgressPrecision,
    parts: Option<&ProgressParts>,
    copy: TimelineCopy<'_>,
) -> String {
    match parts {
        Some(parts) => breakdown(parts, decimals, copy),
        None => format!("{}%", format_progress(value, decimals)),
    }
}

fn status_color(status: TaskStatus, cx: &App) -> gpui::Rgba {
    let p = cx.theme().palette;
    match status {
        TaskStatus::Done => p.alias_state_success_primary,
        TaskStatus::Active => p.alias_state_business_primary,
        TaskStatus::Blocked => p.alias_state_warn_primary,
        TaskStatus::Pending | TaskStatus::Paused | TaskStatus::Retired => p.alias_label_secondary,
    }
}

fn segment_color(state: ProgressState, cx: &App) -> gpui::Rgba {
    let p = cx.theme().palette;
    match state {
        ProgressState::Done => p.alias_state_success_primary,
        ProgressState::Active => p.alias_state_business_primary,
        ProgressState::Pending => p.alias_bg_base,
        ProgressState::Blocked => p.alias_label_secondary,
    }
}

/// Native geometry of `.timeline-progress`. The logical ARIA values, keyboard interaction,
/// and tooltip text are exposed through [`progress_model`] and owned by the parent view.
///
/// GPUI has no CSS attribute tree; callers pass the already reduced interaction state. The
/// visual order and widths remain exact (`done/active/pending/blocked`, then the active-work
/// highlight), with the same 6px default height and 8px radius.
pub fn render_progress(
    value: f64,
    status: TaskStatus,
    parts: Option<&ProgressParts>,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let base = div()
        .flex()
        .flex_1()
        .min_w_0()
        .h(px(6.0))
        .bg(p.alias_bg_layer_1)
        .border(px(0.5))
        .border_color(p.alias_border_l1)
        .rounded(px(8.0))
        .overflow_hidden();
    match parts {
        None => base
            .child(
                div()
                    .h_full()
                    .w(relative(value.clamp(0.0, 1.0) as f32))
                    .rounded(px(8.0))
                    .bg(status_color(status, cx)),
            )
            .into_any_element(),
        Some(parts) => {
            let work = parts.done.fraction + parts.active.fraction;
            let tip = if parts.active.fraction > 0.0 {
                ProgressState::Active
            } else {
                ProgressState::Done
            };
            let mut row = base.relative();
            for state in ProgressState::all() {
                let width = part(parts, state).fraction.clamp(0.0, 1.0) as f32;
                row = row.child(
                    div()
                        .flex_none()
                        .h_full()
                        .w(relative(width))
                        .bg(segment_color(state, cx))
                        .when(state == ProgressState::Blocked, |element| {
                            // The CSS oracle uses a six-pixel diagonal stripe. Native canvas
                            // striping is owner-rendered in the panel integration; this base
                            // color preserves contrast when reduced-motion/no-canvas is active.
                            element.opacity(0.45)
                        })
                        .when(state == tip, |element| element.rounded_r(px(8.0))),
                );
            }
            row.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(relative(work.clamp(0.0, 1.0) as f32))
                    .rounded(px(8.0))
                    .when(status == TaskStatus::Active && work > 0.0, |element| {
                        element.bg(gpui::hsla(0.0, 0.0, 1.0, 0.08))
                    }),
            )
            .into_any_element()
        }
    }
}

/// Complete non-rendering model consumed by tests and by the GPUI adapter.
#[derive(Clone, Debug, PartialEq)]
pub struct ProgressModel {
    pub value_now: String,
    pub value_text: String,
    pub segmented: bool,
    pub focusable: bool,
    pub key_shortcuts: Option<&'static str>,
    pub tooltip: Option<String>,
}

pub fn progress_model(
    value: f64,
    decimals: ProgressPrecision,
    parts: Option<&ProgressParts>,
    interaction: Option<&ProgressInteraction>,
    copy: TimelineCopy<'_>,
) -> ProgressModel {
    let now = format_progress(value, decimals);
    let segmented = parts.is_some();
    let tooltip = parts.and_then(|parts| {
        let interaction = interaction.cloned().unwrap_or_default();
        if interaction.dismissed {
            None
        } else {
            Some(tooltip_lines(parts, &interaction, decimals, copy).join("\n"))
        }
    });
    ProgressModel {
        value_text: progress_aria_value_text(value, decimals, parts, copy),
        value_now: now,
        segmented,
        focusable: segmented,
        key_shortcuts: segmented.then_some("ArrowLeft ArrowRight"),
        tooltip,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u053b::tasks::ProgressPart;
    use crate::units::u053b::{measure_all, patch_tasks};

    #[test]
    fn formats_zero_to_three_decimal_places_and_reserves_completion() {
        assert_eq!(format_progress(1.0 / 3.0, 2), "33.33");
        assert_eq!(
            [0, 1, 2, 3].map(|decimals| format_progress(1.0 / 3.0, decimals)),
            ["33", "33.3", "33.33", "33.333"]
        );
        assert_eq!(format_progress(0.99999, 0), "99");
        assert_eq!(format_progress(0.99999, 3), "99.999");
        assert_eq!(format_progress(1.0, 2), "100.00");
    }

    #[test]
    fn formats_weight_without_trailing_zeros() {
        assert_eq!(format_weight(1.0), "1");
        assert_eq!(format_weight(1.2), "1.2");
        assert_eq!(format_weight(1.234), "1.23");
    }

    #[test]
    fn keyboard_cycles_only_visible_segments_and_escape_dismisses() {
        let mut parts = ProgressParts::default();
        parts.done = ProgressPart {
            fraction: 0.5,
            leaves: 1,
            titles: vec!["Done".into()],
        };
        parts.active = ProgressPart {
            fraction: 0.5,
            leaves: 1,
            titles: vec!["Work".into()],
        };
        let mut interaction = ProgressInteraction::default();
        interaction.focus(&parts);
        assert_eq!(interaction.hovered, Some((ProgressState::Done, false)));
        assert!(interaction.key("ArrowRight", &parts, true));
        assert_eq!(interaction.hovered, Some((ProgressState::Active, false)));
        assert!(interaction.key("ArrowRight", &parts, true));
        assert_eq!(interaction.hovered, Some((ProgressState::Done, false)));
        assert!(interaction.key("Escape", &parts, true));
        assert!(interaction.dismissed);
        assert_eq!(interaction.hovered, None);
    }

    #[test]
    fn expansion_bounds_titles_and_normalizes_whitespace() {
        let mut parts = ProgressParts::default();
        parts.active = ProgressPart {
            fraction: 1.0,
            leaves: 7,
            titles: (1..=7).map(|index| format!("Work\n  {index}\t")).collect(),
        };
        let interaction = ProgressInteraction {
            hovered: Some((ProgressState::Active, true)),
            dismissed: false,
        };
        let lines = tooltip_lines(&parts, &interaction, 2, TimelineCopy::new("en"));
        assert_eq!(lines.len(), 7);
        assert_eq!(lines[1], "- Work 1");
        assert_eq!(lines[5], "- Work 5");
        assert_eq!(lines[6], "- ...");
    }

    #[test]
    fn task_measure_oracle_shape_keeps_segment_order() {
        assert_eq!(PROGRESS_STATES, ["done", "active", "pending", "blocked"]);
        let tasks = patch_tasks(
            &[],
            &[crate::units::u053b::TaskPatch {
                id: "work".into(),
                title: Some("Work".into()),
                status: Some(crate::units::u053b::TaskStatus::Active),
                ..Default::default()
            }],
            1.0,
            20,
            "test",
        )
        .unwrap();
        let measure = measure_all(&tasks, true);
        let parts = measure
            .get(&None)
            .and_then(|measure| measure.parts.as_ref())
            .unwrap();
        assert_eq!(part(&parts, ProgressState::Active).fraction, 1.0);
    }
}
