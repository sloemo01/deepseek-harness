//! Inline user-text runs and reference chips.

use std::rc::Rc;

use dsh_ui_prelude::{
    ActiveTheme, div,
    gpui::{self, AnyElement, App, ElementId, IntoElement, SharedString, Window, prelude::*},
    icon, px,
};

/// Reference domains with distinct composer and transcript glyphs, plus slash-token kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReferenceChipAppearance {
    Session,
    File,
    Folder,
    Skill,
    Command,
}

impl ReferenceChipAppearance {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::File => "file",
            Self::Folder => "folder",
            Self::Skill => "skill",
            Self::Command => "command",
        }
    }

    pub const fn slash(self) -> bool {
        matches!(self, Self::Skill | Self::Command)
    }

    const fn glyph(self) -> Option<&'static str> {
        match self {
            Self::Session => Some("queue-outline"),
            Self::File => Some("browse-outline"),
            Self::Folder => Some("folder-close"),
            Self::Skill | Self::Command => None,
        }
    }
}

/// Render an uninterpreted inline text run. The host owns wrapping and typography.
pub fn user_text_run(text: impl Into<SharedString>) -> gpui::Div {
    div().child(text.into())
}

/// Decide whether a press activates a reference. Repeated pointer clicks and a
/// non-collapsed text selection never activate it; keyboard clicks (`detail == 0`) do.
pub fn reference_activation_allowed(detail: u32, selection_collapsed: bool) -> bool {
    if detail > 1 || (detail != 0 && !selection_collapsed) {
        return false;
    }
    true
}

/// Render a reference label or its explicitly supplied activation action.
/// Context-menu/object-menu binding remains a narrow facade in `context_menu`.
pub fn reference_chip(
    appearance: ReferenceChipAppearance,
    label: impl Into<SharedString>,
    activate: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    selection_collapsed: bool,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let label = label.into();
    let mut contents = div()
        .flex()
        .items_center()
        .mx(px(2.0))
        .text_color(p.alias_state_business_primary)
        .font_weight(gpui::FontWeight::MEDIUM)
        .max_w_full();
    if let Some(glyph) = appearance.glyph() {
        contents = contents.child(
            div()
                .mr(px(4.0))
                .size(px(16.0))
                .flex_none()
                .child(icon(glyph).size(16.0).color(p.alias_state_business_primary)),
        );
    }
    contents = contents.child(label.clone());
    if appearance.slash() {
        contents = contents.font_family(cx.theme().typography.code_family.clone());
    }
    match activate {
        None => contents.into_any_element(),
        Some(activate) => contents
            .id(ElementId::Name(SharedString::from(format!(
                "reference-chip-{}-{label}",
                appearance.as_str()
            ))))
            .cursor_pointer()
            .on_click(move |event, window, cx| {
                if reference_activation_allowed(event.click_count() as u32, selection_collapsed) {
                    activate(window, cx);
                }
            })
            .into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_activation_matches_click_detail_and_selection_rules() {
        assert!(reference_activation_allowed(0, false));
        assert!(reference_activation_allowed(1, true));
        assert!(!reference_activation_allowed(1, false));
        assert!(!reference_activation_allowed(2, true));
    }
}
