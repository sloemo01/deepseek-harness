//! Native GPUI presentation of command and reference chips.
//!
//! Metrics and colors are transcribed from `ReferenceChip.module.css` and
//! `composer-editor.module.css`: 0/4px shared padding, 8px radius, 3px glyph
//! gap, 240px maximum, truncating single-line label, business-primary ink,
//! tertiary business hover, file-open cursor, and error/strike/0.7 invalid
//! treatment. GPUI's text element has no per-span decoration knob on a plain
//! label; the invalid state keeps the exact color and opacity and is exposed
//! in [`ReferenceChipPresentation`] for the editor's shaped-text adapter.

use dsh_ui_prelude::gpui::{
    AnyElement, App, Div, InteractiveElement, IntoElement, ParentElement, Styled, div, px,
};
use dsh_ui_prelude::{ActiveTheme, icon, metrics::radius};

use crate::units::u117a::draft_editor::ReferenceAppearance;

/// Display inputs of the command chip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandChipProps {
    /// Claimed token without its argument separator, for example `/goal`.
    pub token: String,
}

/// Display inputs of one inline reference chip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReferenceChipProps {
    pub label: String,
    pub appearance: Option<ReferenceAppearance>,
    pub invalid: bool,
}

/// Style facts the shaped composer text adapter needs for exact invalid
/// rendering (including line-through).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReferenceChipPresentation {
    pub horizontal_padding: f32,
    pub radius: f32,
    pub gap: f32,
    pub max_width: f32,
    pub icon_size: f32,
    pub invalid_opacity: f32,
}

pub const REFERENCE_CHIP_PRESENTATION: ReferenceChipPresentation = ReferenceChipPresentation {
    horizontal_padding: 4.0,
    radius: radius::SM,
    gap: 3.0,
    max_width: 240.0,
    icon_size: 14.0,
    invalid_opacity: 0.7,
};

fn reference_icon_glyph(kind: ReferenceAppearance) -> &'static str {
    match kind {
        // `new-chat-outline` is the native prelude's current session glyph.
        // The primitive oracle's dedicated ChatLines artwork is not yet in the
        // shared generated icon table; integrators should swap this one name
        // when that asset lane lands.
        ReferenceAppearance::Session => "new-chat-outline",
        ReferenceAppearance::File => "browse-outline",
        ReferenceAppearance::Folder => "folder-close",
    }
}

fn chip_base(cx: &App) -> Div {
    let palette = cx.theme().palette;
    div()
        .flex()
        .items_baseline()
        .gap(px(REFERENCE_CHIP_PRESENTATION.gap))
        .max_w(px(REFERENCE_CHIP_PRESENTATION.max_width))
        .px(px(REFERENCE_CHIP_PRESENTATION.horizontal_padding))
        .rounded(px(REFERENCE_CHIP_PRESENTATION.radius))
        .text_color(palette.alias_state_business_primary)
        .hover(move |style| style.bg(palette.alias_state_business_tertiary))
}

fn truncating_label(label: String) -> Div {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .child(label)
}

/// Render the claimed command chip body.
pub fn command_chip(props: &CommandChipProps, cx: &App) -> AnyElement {
    chip_base(cx)
        .child(truncating_label(props.token.clone()))
        .into_any_element()
}

/// Render one inline reference chip.
pub fn reference_chip(props: &ReferenceChipProps, cx: &App) -> AnyElement {
    let palette = cx.theme().palette;
    let mut chip = chip_base(cx);
    if props.appearance == Some(ReferenceAppearance::File) && !props.invalid {
        chip = chip.cursor_pointer();
    }
    if props.invalid {
        chip = chip
            .text_color(palette.alias_state_error_primary)
            .opacity(REFERENCE_CHIP_PRESENTATION.invalid_opacity);
    }
    chip.child(match props.appearance {
        Some(kind) => div()
            .flex_none()
            .child(icon(reference_icon_glyph(kind)).size(REFERENCE_CHIP_PRESENTATION.icon_size))
            .into_any_element(),
        None => div()
            .flex_none()
            .font_weight(dsh_ui_prelude::gpui::FontWeight::MEDIUM)
            .child("@")
            .into_any_element(),
    })
    .child(truncating_label(props.label.clone()))
    .into_any_element()
}

/// Native decorator data used by the editor render adapter. In the browser
/// these elements were React portals into Lexical-owned host spans; native
/// composition keeps node identity and paints the same chip body inline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecoratorChip {
    pub key: String,
    pub label: String,
    pub appearance: Option<ReferenceAppearance>,
    pub invalid: bool,
}

/// Render the live decorator sequence in document order.
pub fn decorator_portals(decorators: &[DecoratorChip], cx: &App) -> Vec<AnyElement> {
    decorators
        .iter()
        .map(|chip| {
            reference_chip(
                &ReferenceChipProps {
                    label: chip.label.clone(),
                    appearance: chip.appearance,
                    invalid: chip.invalid,
                },
                cx,
            )
        })
        .collect()
}
