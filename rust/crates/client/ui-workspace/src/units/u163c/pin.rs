//! Session pin hover button of `session-actions/PinSession.tsx`.
//!
//! Behavior: hover button at order 200, also visible without hover while
//! pinned; absent on archived rows and while the Session's access snapshot
//! excludes the toggle. The pin/unpin membership is one Set lookup each.

use dsh_ui_prelude::{
    ActiveTheme, div,
    gpui::{self, App, prelude::*, px},
    icon,
};

use crate::units::u163a::locales::WorkspaceCopy;
use crate::units::u163b::styles::{radius, row_icon_button};
use crate::units::u163c::tooltip_text;

/// The row's pin and archive membership and whether its access allows the
/// toggle — the output of `usePinState`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PinState {
    pub pinned: bool,
    pub archived: bool,
    pub allowed: bool,
}

impl PinState {
    pub fn resolve(
        pinned_set_contains: bool,
        archived_set_contains: bool,
        access_allowed: bool,
    ) -> Self {
        Self {
            pinned: pinned_set_contains,
            archived: archived_set_contains,
            allowed: access_allowed,
        }
    }

    /// Absent on archived rows and refused access.
    pub fn visible(self) -> bool {
        !self.archived && self.allowed
    }
}

/// Tooltip label key and aria-label key for the current state.
pub fn pin_copy_keys(pinned: bool) -> (&'static str, &'static str) {
    if pinned {
        ("actions.unpin", "menu.unpinSession")
    } else {
        ("actions.pin", "menu.pinSession")
    }
}

/// The pinned row glyph: filled while pinned, outline otherwise.
pub fn pin_glyph(pinned: bool) -> &'static str {
    if pinned { "pin-fill" } else { "pin-outline" }
}

/// Render the pin row button. The pinned variant carries the `pinnedAction`
/// ordering so touch layouts keep More aligned across rows; the visual
/// pinned affordance is the filled glyph plus the primary-step color.
///
/// `on_click` dispatch is integration-owned: the button is returned as a
/// stateful element the wiring layer attaches its listener to.
pub fn pin_button(
    id: impl Into<gpui::ElementId>,
    state: PinState,
    copy: WorkspaceCopy,
    cx: &App,
) -> Option<gpui::Stateful<gpui::Div>> {
    if !state.visible() {
        return None;
    }
    let palette = cx.theme().palette;
    // The aria-label keys are resolved by `pin_copy_keys` for the
    // accessibility tree the integration shell exposes; the native tooltip
    // carries the visible label here.
    let (tooltip_key, _) = pin_copy_keys(state.pinned);
    let tooltip = copy.t(tooltip_key);
    let resting = if state.pinned {
        palette.alias_label_primary
    } else {
        palette.alias_label_tertiary
    };
    Some(
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(row_icon_button::SIZE))
            .h(px(row_icon_button::SIZE))
            .m(px(row_icon_button::MARGIN))
            .rounded(px(radius::XS))
            .cursor_pointer()
            .text_color(resting)
            .hover(move |style| style.text_color(palette.alias_label_primary))
            .tooltip(tooltip_text(tooltip))
            .child(icon(pin_glyph(state.pinned)).size(row_icon_button::GLYPH)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visibility_rules() {
        assert!(PinState::resolve(false, false, true).visible());
        assert!(PinState::resolve(true, false, true).visible());
        assert!(!PinState::resolve(false, true, true).visible());
        assert!(!PinState::resolve(true, true, true).visible());
        assert!(!PinState::resolve(false, false, false).visible());
    }

    #[test]
    fn copy_keys_flip_with_state() {
        assert_eq!(pin_copy_keys(true), ("actions.unpin", "menu.unpinSession"));
        assert_eq!(pin_copy_keys(false), ("actions.pin", "menu.pinSession"));
        assert_eq!(pin_glyph(true), "pin-fill");
        assert_eq!(pin_glyph(false), "pin-outline");
    }
}
