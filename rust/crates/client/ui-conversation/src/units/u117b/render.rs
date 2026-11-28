//! GPUI render adapters for atomic composer quote/reference/command chips.
//!
//! The chip state and text projections stay platform-neutral in `nodes.rs`;
//! these functions own only native presentation. Geometry and colors mirror
//! `ReferenceChip.module.css`, `composer-editor.module.css`, and
//! `QuotePreview.module.css`.

use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    AnyElement, App, Div, InteractiveElement, IntoElement, ParentElement, PathBuilder,
    StatefulInteractiveElement, Styled, Window, canvas, div, point, px,
};
use dsh_ui_prelude::{ActiveTheme, FluentBuilder, FocusRing, icon};

use crate::units::u117a::draft_editor::{QuoteSummary, ReferenceAppearance};

/// User gestures emitted by composer atom presentation.
#[derive(Clone, Debug, PartialEq)]
pub enum ComposerAtomGesture {
    RemoveQuote,
}

pub type ComposerAtomDispatch = Rc<dyn Fn(ComposerAtomGesture, &mut Window, &mut App)>;

fn reference_glyph(appearance: ReferenceAppearance) -> Option<AnyElement> {
    let glyph = match appearance {
        ReferenceAppearance::Session => "new-chat-outline",
        ReferenceAppearance::File => "browse-outline",
        ReferenceAppearance::Folder => "folder-close",
    };
    Some(icon(glyph).size(14.0).into_any_element())
}

/// Render one inline reference chip body.
pub fn render_reference_chip(
    label: &str,
    appearance: Option<ReferenceAppearance>,
    invalid: bool,
    cx: &App,
) -> AnyElement {
    let palette = &cx.theme().palette;
    let color = if invalid {
        palette.alias_state_error_primary
    } else {
        palette.alias_state_business_primary
    };
    let mut chip = div()
        .flex()
        .items_baseline()
        .gap(px(3.0))
        .max_w(px(240.0))
        .px(px(4.0))
        .rounded(px(8.0))
        .text_color(color)
        .whitespace_nowrap()
        .overflow_hidden()
        .text_ellipsis()
        .when(invalid, |style| style.line_through().opacity(0.7));
    if let Some(icon) = appearance.and_then(reference_glyph) {
        chip = chip.child(icon);
    } else {
        chip = chip.child(
            div()
                .flex_none()
                .font_weight(dsh_ui_prelude::gpui::FontWeight::MEDIUM)
                .child("@"),
        );
    }
    chip.child(label.to_owned()).into_any_element()
}

/// Render the claimed command chip body. It deliberately uses the same
/// reference treatment and no marker glyph.
pub fn render_command_chip(token: &str, cx: &App) -> AnyElement {
    div()
        .flex()
        .items_center()
        .max_w(px(240.0))
        .px(px(4.0))
        .rounded(px(8.0))
        .text_color(cx.theme().palette.alias_state_business_primary)
        .whitespace_nowrap()
        .overflow_hidden()
        .text_ellipsis()
        .child(token.to_owned())
        .into_any_element()
}

fn quote_mark(cx: &App) -> AnyElement {
    let color: dsh_ui_prelude::gpui::Hsla = cx.theme().palette.alias_state_business_primary.into();
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let sx = f32::from(bounds.size.width) / 16.0;
            let sy = f32::from(bounds.size.height) / 16.0;
            let at = |x: f32, y: f32| {
                point(
                    bounds.origin.x + px((x + 6.8) * sx),
                    bounds.origin.y + px((y + 2.4) * sy),
                )
            };
            let mut first = PathBuilder::fill();
            first.move_to(at(2.8125, 0.583008));
            first.line_to(at(3.2002, 1.16602));
            first.cubic_bezier_to(
                at(1.88491, 2.41238),
                at(2.43912, 1.6713),
                at(1.60547, 3.25684),
            );
            first.line_to(at(2.98926, 3.25684));
            first.line_to(at(2.98926, 6.70605));
            first.line_to(at(0.0, 6.70605));
            first.line_to(at(0.0, 4.52148));
            first.cubic_bezier_to(at(2.42578, 0.0), at(0.0, 2.70313), at(0.9109, 1.00575));
            first.close();
            if let Ok(path) = first.build() {
                window.paint_path(path, color);
            }
            let mut second = PathBuilder::fill();
            second.move_to(at(7.50781, 0.583008));
            second.line_to(at(7.89551, 1.16602));
            second.cubic_bezier_to(
                at(6.58022, 2.41238),
                at(7.13443, 1.6713),
                at(6.30078, 3.25684),
            );
            second.line_to(at(7.68457, 3.25684));
            second.line_to(at(7.68457, 6.70605));
            second.line_to(at(4.69531, 6.70605));
            second.line_to(at(4.69531, 4.52148));
            second.cubic_bezier_to(at(7.12109, 0.0), at(4.69531, 2.70313), at(5.60621, 1.00575));
            second.close();
            if let Ok(path) = second.build() {
                window.paint_path(path, color);
            }
        },
    )
    .w(px(16.0))
    .h(px(16.0))
    .flex_none()
    .into_any_element()
}

/// Render one width-capped quote preview.
///
/// `summary` replaces exact text inline exactly as the oracle does: the label
/// is styled as the quote color and the body uses the secondary label color.
/// Removal is a separate button so pointer interaction never enters draft text.
pub fn render_quote_preview(
    text: &str,
    summary: Option<&QuoteSummary>,
    removal_label: Option<&str>,
    dispatch: Option<&ComposerAtomDispatch>,
    cx: &App,
) -> AnyElement {
    let palette = &cx.theme().palette;
    let mut quote = div()
        .flex()
        .items_center()
        .gap(px(4.0))
        .max_w(px(300.0))
        .text_color(palette.alias_state_business_primary)
        .text_size(px(14.0))
        .line_height(px(20.0))
        .whitespace_nowrap()
        .overflow_hidden();
    if let (Some(label), Some(dispatch)) = (removal_label, dispatch) {
        let click = dispatch.clone();
        quote = quote.child(
            div()
                .id("composer-quote-remove")
                .w(px(16.0))
                .h(px(16.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .focusable()
                .tab_index(0)
                .focus_ring(cx)
                .on_click(move |_, window, cx| click(ComposerAtomGesture::RemoveQuote, window, cx))
                .child(div().text_size(px(11.0)).child("×"))
                .into_any_element(),
        );
        let _accessible_remove_label = label;
    } else {
        quote = quote.child(quote_mark(cx));
    }

    let source = if let Some(summary) = summary {
        div()
            .flex()
            .items_baseline()
            .gap(px(4.0))
            .overflow_hidden()
            .text_ellipsis()
            .whitespace_nowrap()
            .child(
                div()
                    .text_color(palette.alias_state_business_primary)
                    .child(summary.label.clone()),
            )
            .child(
                div()
                    .text_color(palette.alias_label_secondary)
                    .child(summary.body.clone()),
            )
            .into_any_element()
    } else {
        div()
            .overflow_hidden()
            .text_ellipsis()
            .whitespace_nowrap()
            .child(text.to_owned())
            .into_any_element()
    };
    quote.child(source).into_any_element()
}
