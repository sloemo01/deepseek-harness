//! Process-group header and capped-body behavior from `ChatGroupSeat` styles.
//!
//! The group-seat component itself belongs to the neighboring projection unit;
//! this module owns the CSS contract assigned here: minimum-duration live
//! titles, activity icon mapping, disclosure metrics, height caps, scroll-edge
//! fades, and the exact settled/live label composition.

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{AnyElement, App, ElementId, IntoElement, div, px};
use dsh_ui_prelude::{ActiveTheme, FluentBuilder, Locale, icon};

use crate::units::u115a::locale::{t, t_with};
use crate::units::u115a::model::{ProcessActivity, ProcessActivitySummary, ProcessGroupData};
use crate::units::u116b::controls::{RowCallback, action_control};

pub const PROCESS_TITLE_MINIMUM_MS: u64 = 150;
pub const PROCESS_BODY_MAX_HEIGHT_PX: f32 = 400.0;
pub const PROCESS_BODY_VIEWPORT_FRACTION: f32 = 0.5;
pub const PROCESS_BODY_FADE_PX: f32 = 24.0;
pub const PROCESS_TITLE_LINE_HEIGHT_PX: f32 = 24.0;
pub const PROCESS_LEADING_BOX_PX: f32 = 16.0;
pub const PROCESS_ICON_PX: f32 = 14.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessTitleActivity {
    Thinking,
    Activity(ProcessActivity),
}

impl ProcessTitleActivity {
    pub fn key(self) -> &'static str {
        match self {
            Self::Thinking => "thinking",
            Self::Activity(activity) => process_activity_key(activity),
        }
    }
}

pub fn process_activity_key(activity: ProcessActivity) -> &'static str {
    match activity {
        ProcessActivity::Read => "read",
        ProcessActivity::ReadImage => "readImage",
        ProcessActivity::Search => "search",
        ProcessActivity::Write => "write",
        ProcessActivity::Edit => "edit",
        ProcessActivity::Commands => "commands",
        ProcessActivity::Code => "code",
        ProcessActivity::WebSearch => "webSearch",
        ProcessActivity::WebFetch => "webFetch",
        ProcessActivity::Subagents => "subagents",
        ProcessActivity::Plan => "plan",
        ProcessActivity::Questions => "questions",
        ProcessActivity::Tools => "tools",
        ProcessActivity::Context => "context",
    }
}

/// Native catalog glyph for one process activity. Size is applied by the
/// caller because `commands`, searches, and planning icons use intrinsic 16px
/// artwork in the source while several compact kinds use explicit 14px.
pub fn process_activity_icon(activity: ProcessTitleActivity) -> &'static str {
    match activity {
        ProcessTitleActivity::Thinking => "think-outline",
        ProcessTitleActivity::Activity(
            ProcessActivity::Read | ProcessActivity::ReadImage | ProcessActivity::WebFetch,
        ) => "browse-outline",
        ProcessTitleActivity::Activity(ProcessActivity::Search) => "search-outline",
        ProcessTitleActivity::Activity(ProcessActivity::Edit | ProcessActivity::Write) => {
            "edit-outline"
        }
        ProcessTitleActivity::Activity(ProcessActivity::Commands) => "api-outline",
        ProcessTitleActivity::Activity(ProcessActivity::Code) => "code-outline",
        ProcessTitleActivity::Activity(ProcessActivity::WebSearch) => "globe-outline",
        ProcessTitleActivity::Activity(ProcessActivity::Subagents) => "agent-preset-outline",
        ProcessTitleActivity::Activity(ProcessActivity::Plan) => "plan-outline",
        ProcessTitleActivity::Activity(ProcessActivity::Questions) => "question-outline",
        ProcessTitleActivity::Activity(ProcessActivity::Tools) => "sparkle",
        ProcessTitleActivity::Activity(ProcessActivity::Context) => "context-injection-outline",
    }
}

/// Live process title desired by the current projection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveProcessTitle {
    pub activity: ProcessTitleActivity,
    pub detail: String,
    pub preparing: bool,
}

impl LiveProcessTitle {
    pub fn from_summary(summary: &ProcessActivitySummary) -> Self {
        Self {
            activity: summary
                .running
                .map(ProcessTitleActivity::Activity)
                .unwrap_or(ProcessTitleActivity::Thinking),
            detail: summary.running_detail.clone(),
            preparing: summary.preparing,
        }
    }
}

/// Local state for the 150ms minimum display duration. The desired value is
/// not stored here; as in the source, the latest render value is captured when
/// a delayed commit fires.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StableLiveProcessTitleState {
    pub displayed: LiveProcessTitle,
    pub displayed_at_ms: u64,
}

impl StableLiveProcessTitleState {
    pub fn new(desired: LiveProcessTitle, now_ms: u64) -> Self {
        Self {
            displayed: desired,
            displayed_at_ms: now_ms,
        }
    }

    /// Compute whether a desired active-title change commits immediately or
    /// after this many milliseconds. Inactive groups bypass stabilization in
    /// display without disturbing the stored displayed value.
    pub fn change_delay_ms(
        &self,
        desired: &LiveProcessTitle,
        active: bool,
        now_ms: u64,
    ) -> Option<u64> {
        if !active || self.displayed == *desired {
            return None;
        }
        let elapsed = now_ms.saturating_sub(self.displayed_at_ms);
        Some(PROCESS_TITLE_MINIMUM_MS.saturating_sub(elapsed))
    }

    /// Commit the latest desired value when the delay expires.
    pub fn commit(&mut self, desired: LiveProcessTitle, now_ms: u64) {
        self.displayed = desired;
        self.displayed_at_ms = now_ms;
    }

    pub fn visible<'a>(
        &'a self,
        desired: &'a LiveProcessTitle,
        active: bool,
    ) -> &'a LiveProcessTitle {
        if active { &self.displayed } else { desired }
    }
}

fn lowercase_first(label: &str) -> String {
    let mut chars = label.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// Compose a closed group's localized title from its top three categories.
pub fn process_group_title(summary: &ProcessActivitySummary, locale: Locale) -> String {
    let labels: Vec<String> = summary
        .counts
        .iter()
        .take(3)
        .map(|count| {
            t(
                locale,
                &format!(
                    "message.stepProcess.done.{}",
                    process_activity_key(count.kind)
                ),
            )
        })
        .collect();
    let Some(first) = labels.first().cloned() else {
        return t(locale, "message.stepProcess.done.thinking");
    };
    let Some(second) = labels.get(1).cloned() else {
        return first;
    };
    if labels.len() == 2 {
        let prefix = t(locale, "message.stepProcess.sharedPrefix");
        let shared =
            !prefix.is_empty() && first.starts_with(&prefix) && second.starts_with(&prefix);
        let continued = if shared {
            second
                .chars()
                .skip(prefix.chars().count())
                .collect::<String>()
        } else {
            second
        };
        return t_with(
            locale,
            "message.stepProcess.joinTwo",
            &[("first", first), ("second", lowercase_first(&continued))],
        );
    }
    let title = std::iter::once(first)
        .chain(labels.iter().skip(1).map(|label| lowercase_first(label)))
        .collect::<Vec<_>>()
        .join(&t(locale, "message.stepProcess.comma"));
    if summary.counts.len() > 3 {
        t_with(locale, "message.stepProcess.more", &[("title", title)])
    } else {
        title
    }
}

/// Compose the header's visible label and optional live detail.
pub fn process_group_header_text(
    data: &ProcessGroupData,
    live: &LiveProcessTitle,
    detailed: bool,
    locale: Locale,
) -> String {
    let label = if data.closed {
        process_group_title(&data.summary, locale)
    } else if live.preparing {
        let activity = if live.activity == ProcessTitleActivity::Thinking {
            ProcessTitleActivity::Activity(ProcessActivity::Tools)
        } else {
            live.activity
        };
        t(
            locale,
            &format!("message.stepProcess.prepare.{}", activity.key()),
        )
    } else {
        t(
            locale,
            &format!("message.stepProcess.{}", live.activity.key()),
        )
    };
    let detail = if detailed && !data.closed {
        live.detail.as_str()
    } else {
        ""
    };
    if detail.is_empty() {
        label
    } else {
        format!(
            "{label}{}{detail}",
            t(locale, "message.turnProcess.separator")
        )
    }
}

/// Render the process disclosure header. Activity/chevron cross-fade is a
/// CSS sibling effect unavailable in this isolated retained-style tree; the
/// native adapter exposes the same hit target and swaps to the disclosure
/// chevron while open.
pub fn render_process_group_header(
    key: &str,
    title: &str,
    activity: ProcessTitleActivity,
    running: bool,
    open: bool,
    toggle: RowCallback,
    content_font_delta: f32,
    cx: &App,
) -> AnyElement {
    let palette = cx.theme().palette;
    let glyph = if open {
        "chevron-up-outline"
    } else {
        process_activity_icon(activity)
    };
    let icon_size = PROCESS_ICON_PX + content_font_delta;
    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .min_w_0()
        .max_w_full()
        .line_height(px(PROCESS_TITLE_LINE_HEIGHT_PX + content_font_delta))
        .text_size(px(14.0 + content_font_delta))
        .text_color(if running {
            palette.alias_label_shimmer
        } else {
            palette.alias_label_tertiary
        })
        .when(open, |element| element.pb(px(8.0)))
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .size(px(PROCESS_LEADING_BOX_PX + content_font_delta))
                .child(icon(glyph).size(icon_size)),
        )
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(title.to_owned()),
        );
    action_control(
        ElementId::Name(format!("process-group-{key}").into()),
        header,
        toggle,
        cx,
    )
    .into_any_element()
}

/// Scroll edges drive the two 24px masks. Equality means no scrollable range.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ProcessScrollEdges {
    pub can_scroll_up: bool,
    pub can_scroll_down: bool,
}

pub fn process_scroll_edges(
    scroll_top: f32,
    client_height: f32,
    scroll_height: f32,
) -> ProcessScrollEdges {
    ProcessScrollEdges {
        can_scroll_up: scroll_top > 0.0,
        can_scroll_down: scroll_top + client_height < scroll_height,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessBodyFade {
    None,
    Top,
    Bottom,
    Both,
}

impl ProcessBodyFade {
    pub fn from_edges(edges: ProcessScrollEdges, capped: bool) -> Self {
        if !capped {
            return Self::None;
        }
        match (edges.can_scroll_up, edges.can_scroll_down) {
            (true, true) => Self::Both,
            (true, false) => Self::Top,
            (false, true) => Self::Bottom,
            (false, false) => Self::None,
        }
    }
}

/// CSS cap: `min(400px, 50vh)` for the supplied viewport height.
pub fn process_body_cap_px(viewport_height: f32) -> f32 {
    PROCESS_BODY_MAX_HEIGHT_PX.min(viewport_height * PROCESS_BODY_VIEWPORT_FRACTION)
}

/// Whether the body keeps its capped scrolling form. With next-input timing,
/// only a group shown in capped form closes from that cap; otherwise the
/// current grouped/open state decides.
pub fn process_body_capped(
    grouped: bool,
    defer_completed_turns: bool,
    open: bool,
    closing_cap: bool,
) -> bool {
    grouped && (!defer_completed_turns || if open { true } else { closing_cap })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u115a::model::ProcessActivityCount;

    #[test]
    fn live_title_enforces_minimum_display_duration() {
        let first = LiveProcessTitle {
            activity: ProcessTitleActivity::Thinking,
            detail: String::new(),
            preparing: false,
        };
        let second = LiveProcessTitle {
            activity: ProcessTitleActivity::Activity(ProcessActivity::Read),
            detail: "file".into(),
            preparing: false,
        };
        let mut state = StableLiveProcessTitleState::new(first.clone(), 1_000);
        assert_eq!(state.change_delay_ms(&second, true, 1_050), Some(100));
        assert_eq!(state.change_delay_ms(&second, false, 1_050), None);
        assert_eq!(state.change_delay_ms(&second, true, 1_150), Some(0));
        state.commit(second.clone(), 1_150);
        assert_eq!(state.visible(&first, true), &second);
        assert_eq!(state.visible(&first, false), &first);
    }

    #[test]
    fn process_title_uses_shared_prefix_and_more_rule() {
        let summary = ProcessActivitySummary {
            counts: vec![
                ProcessActivityCount {
                    kind: ProcessActivity::Read,
                    count: 2,
                },
                ProcessActivityCount {
                    kind: ProcessActivity::Search,
                    count: 1,
                },
            ],
            running: None,
            running_detail: String::new(),
            preparing: false,
        };
        assert_eq!(
            process_group_title(&summary, Locale::En),
            "Read files and searched code"
        );
    }

    #[test]
    fn body_cap_and_fades_match_css_contract() {
        assert_eq!(process_body_cap_px(1_000.0), 400.0);
        assert_eq!(process_body_cap_px(600.0), 300.0);
        let edges = process_scroll_edges(10.0, 100.0, 300.0);
        assert_eq!(
            ProcessBodyFade::from_edges(edges, true),
            ProcessBodyFade::Both
        );
        assert!(process_body_capped(true, true, true, false));
        assert!(!process_body_capped(true, true, false, false));
        assert!(process_body_capped(true, true, false, true));
        assert!(!process_body_capped(false, false, true, true));
    }
}
