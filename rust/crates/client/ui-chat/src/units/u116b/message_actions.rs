//! Shared message copy/branch/clock action row.

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{AnyElement, App, ElementId, IntoElement, Window, div, px};
use dsh_ui_prelude::{ActiveTheme, FluentBuilder, Locale, icon};

use crate::units::u115a::locale::{common_t, t};
use crate::units::u116b::chrome::format_message_clock;
use crate::units::u116b::controls::{RowCallback, action_control, with_tooltip};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageClockSide {
    Start,
    End,
}

impl MessageClockSide {
    pub fn as_data(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::End => "end",
        }
    }
}

/// Branch state: absent hides the action; present-but-unavailable remains
/// focusable and explanatory, matching the source's aria-disabled button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BranchAction {
    Hidden,
    Available,
    Unavailable,
}

/// View state for `MessageIconActions`.
#[derive(Clone, Debug, PartialEq)]
pub struct MessageIconActionsModel {
    pub text: String,
    pub time: Option<i64>,
    pub now: i64,
    pub clock: MessageClockSide,
    pub copied: bool,
    pub branch: BranchAction,
}

impl MessageIconActionsModel {
    pub fn new(
        text: impl Into<String>,
        time: Option<i64>,
        now: i64,
        clock: MessageClockSide,
    ) -> Self {
        Self {
            text: text.into(),
            time,
            now,
            clock,
            copied: false,
            branch: BranchAction::Hidden,
        }
    }
}

/// Component-owned clipboard feedback state from `useClipboardCopy`.
///
/// Copy generations are invalidated only by unmount, not by starting another
/// copy; this intentionally preserves the source's exact late-settlement shape.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClipboardCopyInteraction {
    pub copied: bool,
    pub pending: bool,
    pub timer_active: bool,
    epoch: u64,
}

impl ClipboardCopyInteraction {
    /// Begin a write unless a write or success indication is already active.
    /// The integration performs the clipboard write and passes the returned
    /// epoch to [`Self::finish`].
    pub fn begin(&mut self) -> Option<u64> {
        if self.copied || self.pending {
            return None;
        }
        self.pending = true;
        Some(self.epoch)
    }

    /// Settle a write. Only an accepted write starts the one-second success
    /// indication; retired component epochs are ignored entirely.
    pub fn finish(&mut self, epoch: u64, accepted: bool) -> bool {
        if epoch != self.epoch || !self.pending {
            return false;
        }
        self.pending = false;
        if accepted {
            self.copied = true;
            self.timer_active = true;
        }
        true
    }

    /// Fire the one-second reset timer. Returns whether visible state changed.
    pub fn expire_success(&mut self) -> bool {
        if !self.timer_active {
            return false;
        }
        self.timer_active = false;
        self.copied = false;
        true
    }

    /// Unmount cleanup: invalidate late writes, clear pending state, and cancel
    /// the success timer. Copied visibility disappears with the component.
    pub fn unmount(&mut self) {
        self.epoch = self.epoch.wrapping_add(1).max(1);
        self.pending = false;
        self.timer_active = false;
        self.copied = false;
    }
}

fn clock_element(model: &MessageIconActionsModel, locale: Locale, cx: &App) -> Option<AnyElement> {
    let time = model.time?;
    let palette = cx.theme().palette;
    let start = model.clock == MessageClockSide::Start;
    Some(
        div()
            .when(start, |element| element.pr(px(12.0)))
            .text_size(px(if start { 13.0 } else { 12.0 }))
            .line_height(px(24.0))
            .whitespace_nowrap()
            .text_color(if start {
                palette.alias_label_tertiary
            } else {
                palette.alias_label_tertiary
            })
            .child(format_message_clock(time, model.now, locale))
            .into_any_element(),
    )
}

fn action_button(
    key: &str,
    glyph: &'static str,
    icon_size: f32,
    tooltip: String,
    unavailable: bool,
    callback: RowCallback,
    cx: &App,
) -> AnyElement {
    let palette = cx.theme().palette;
    // The source renders the unavailable action with `onClick` undefined: the
    // control stays focusable and explanatory but never activates.
    let callback = if unavailable {
        std::rc::Rc::new(|_: &mut Window, _: &mut App| {}) as RowCallback
    } else {
        callback
    };
    let button = action_control(
        ElementId::Name(format!("message-action-{key}").into()),
        div()
            .flex()
            .items_center()
            .justify_center()
            .size(px(28.0))
            .p(px(6.0))
            .rounded(px(6.0))
            .text_color(palette.alias_label_tertiary)
            .when(unavailable, |element| element.opacity(0.4))
            .child(icon(glyph).size(icon_size)),
        callback,
        cx,
    );
    let button = if unavailable {
        button
    } else {
        button.hover(move |style| {
            style
                .bg(palette.alias_interactive_bg_hover)
                .text_color(palette.alias_label_secondary)
        })
    };
    with_tooltip(button, tooltip).into_any_element()
}

/// Render the shared copy / extension / branch / usage / clock row.
///
/// `extra_actions` is the already-rendered `conversation.chat.assistant-actions`
/// slot content and `usage_action` the already-rendered Turn usage pill. Their
/// ordering exactly follows the source: copy, extras, branch, then end info.
pub fn render_message_icon_actions(
    key: &str,
    model: &MessageIconActionsModel,
    copy_action: RowCallback,
    branch_action: Option<RowCallback>,
    extra_actions: Vec<AnyElement>,
    usage_action: Option<AnyElement>,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    let clock_start = (model.clock == MessageClockSide::Start)
        .then(|| clock_element(model, locale, cx))
        .flatten();
    let clock_end = (model.clock == MessageClockSide::End)
        .then(|| clock_element(model, locale, cx))
        .flatten();
    let copy_label = if model.copied {
        common_t(locale, "copied")
    } else {
        common_t(locale, "copy")
    };
    let icon_size = if model.clock == MessageClockSide::End {
        16.0
    } else {
        15.0
    };
    let copy_icon = if model.copied {
        "check-outline"
    } else {
        "copy-outline"
    };
    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .h(px(28.0))
        .min_w_0();
    if let Some(clock) = clock_start {
        row = row.child(clock);
    }
    row = row.child(action_button(
        &format!("{key}-copy"),
        copy_icon,
        icon_size,
        copy_label,
        false,
        copy_action,
        cx,
    ));
    if !extra_actions.is_empty() {
        row = row.children(extra_actions);
    }
    if model.branch != BranchAction::Hidden {
        let unavailable = model.branch == BranchAction::Unavailable;
        let label = if unavailable {
            t(locale, "message.branchUnavailable")
        } else {
            t(locale, "message.branch")
        };
        row = row.child(action_button(
            &format!("{key}-branch"),
            "branch-outline",
            icon_size,
            label,
            unavailable,
            branch_action.unwrap_or_else(|| std::rc::Rc::new(|_, _| {})),
            cx,
        ));
    }
    if model.clock == MessageClockSide::End {
        let mut end = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .min_w_0()
            .ml(px(8.0))
            .text_color(cx.theme().palette.alias_label_tertiary);
        if let Some(usage) = usage_action {
            end = end.child(usage);
        }
        if let Some(clock) = clock_end {
            end = end.child(clock);
        }
        row = row.child(end);
    } else if let Some(usage) = usage_action {
        row = row.child(usage);
    }
    row.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_side_data_matches_source() {
        assert_eq!(MessageClockSide::Start.as_data(), "start");
        assert_eq!(MessageClockSide::End.as_data(), "end");
    }

    #[test]
    fn branch_visibility_is_tri_state() {
        assert_eq!(BranchAction::Hidden, BranchAction::Hidden);
        assert_ne!(BranchAction::Available, BranchAction::Unavailable);
    }

    #[test]
    fn clipboard_feedback_is_single_flight_and_retires_on_unmount() {
        let mut state = ClipboardCopyInteraction::default();
        let epoch = state.begin().unwrap();
        assert_eq!(state.begin(), None);
        assert!(state.finish(epoch, true));
        assert!(state.copied);
        assert_eq!(state.begin(), None);
        assert!(state.expire_success());
        assert!(!state.copied);
        let epoch = state.begin().unwrap();
        state.unmount();
        assert!(!state.finish(epoch, true));
        assert!(!state.copied);
    }
}
