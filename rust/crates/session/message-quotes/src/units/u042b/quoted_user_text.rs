//! Literal display for text-derived quote nodes.
//!
//! Port of `packages/session/message-quotes/src/client/QuotedUserText.tsx`,
//! which renders the shared `QuotePreview` primitive in its inert form (no
//! removal control, no structured summary). The primitive itself lives in the
//! `ui-primitives` package — outside this lane — so the exact inert surface
//! the oracle consumes is implemented here as a narrow native equivalent:
//! the width-capped inline chip with its quote mark, single-line ellipsized
//! excerpt, and a hover popover with the full text that opens only while the
//! excerpt is clipped (`openDelayMs={0}`, `inline`, `grouped`, `fitContent`).

use dsh_ui_prelude::{
    ActiveTheme, div,
    gpui::{
        self, Context, Corner, InteractiveElement, IntoElement, ParentElement, Render,
        SharedString, StatefulInteractiveElement, Styled, Window, anchored, deferred, point, px,
        relative,
    },
    metrics::radius,
};

use super::quote_mark::{QUOTE_MARK_BOX, QuoteMark};

/// `max-width: min(80%, 300px)` — the 300px leg of the chip width cap.
pub const CHIP_MAX_WIDTH: f32 = 300.0;
/// `gap: 4px` between the mark and the excerpt.
pub const CHIP_GAP: f32 = 4.0;
/// `INLINE_PREVIEW_WIDTH` of the oracle HoverCard: the popover width cap.
pub const POPOVER_MAX_WIDTH: f32 = 300.0;
/// Width budget for the excerpt text inside the chip (cap minus mark and gap).
pub const EXCERPT_WIDTH_BUDGET: f32 = CHIP_MAX_WIDTH - QUOTE_MARK_BOX - CHIP_GAP;

/// Collapse whitespace exactly like the oracle's `white-space: nowrap` inline
/// rendering: every whitespace run (including line breaks) becomes one space.
pub fn collapse_inline(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for c in text.chars() {
        if c.is_whitespace() {
            pending_space = !out.is_empty();
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(c);
        }
    }
    out
}

/// Inert sent-quote excerpt (`UserTextNodeProps<'quote'>` in the oracle).
///
/// Construct one per quote node with the decoded excerpt text
/// (`quoteRule`'s `data.text`); the entity carries no other state because the
/// sent quote is immutable.
pub struct QuotedUserText {
    text: SharedString,
    hovered: bool,
}

impl QuotedUserText {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            hovered: false,
        }
    }

    /// The decoded excerpt exactly as produced by the quote rule.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Measure whether the single-line excerpt is clipped at the width cap,
    /// using the same font the chip renders with. The oracle measures
    /// `scrollWidth > clientWidth` against `min(80%, 300px)`; the percentage
    /// leg depends on the embedding prose column, which is owned by the
    /// conversation lane, so the 300px budget is the stable native bound and
    /// narrower columns only clip further.
    pub fn is_clipped(&self, window: &mut Window, font_size: f32) -> bool {
        let inline = collapse_inline(&self.text);
        if inline.is_empty() {
            return false;
        }
        let style = window.text_style();
        let run = gpui::TextRun {
            len: inline.len(),
            font: style.font(),
            color: style.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window
            .text_system()
            .shape_line(inline.into(), px(font_size), &[run], None);
        line.width > px(EXCERPT_WIDTH_BUDGET)
    }
}

impl Render for QuotedUserText {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let palette = theme.palette;
        let font_size = theme.typography.content_font_size;
        let line_height = 20.0 + theme.typography.delta();
        let text_family = theme.typography.text_family.clone();
        let clipped = self.is_clipped(window, font_size);
        let inline = collapse_inline(&self.text);

        let mark_color = palette.alias_state_business_primary;
        let mut chip = div()
            .id("quoted-user-text")
            // `display: inline-flex; align-items: baseline` — the percentage
            // leg of `max-width: min(80%, 300px)` binds on this outer box.
            .max_w(relative(0.8))
            .on_hover(cx.listener(|this, over: &bool, _window, cx| {
                this.hovered = *over;
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(CHIP_GAP))
                    .max_w(px(CHIP_MAX_WIDTH))
                    .min_w_0()
                    .overflow_hidden()
                    .font_family(text_family)
                    .text_size(px(font_size))
                    .line_height(px(line_height))
                    .text_color(palette.alias_state_business_primary)
                    // `.marker` is `align-self: center` inside the baseline row.
                    .child(
                        div()
                            .flex_none()
                            .size(px(QUOTE_MARK_BOX))
                            .child(QuoteMark::new().color(mark_color)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(inline),
                    ),
            );

        if self.hovered && clipped {
            // The oracle card: `fitContent` width within a 300px cap, menu
            // material fill, panel elevation, 16px radius; the excerpt popover
            // text insets a further 8px 10px inside the card's own 8px padding.
            let stroke = palette.alias_border_l3;
            let shadow = cx.theme().elevation_panel(stroke);
            let popover = div()
                .max_w(px(POPOVER_MAX_WIDTH))
                .rounded(px(radius::LG))
                .bg(palette.specific_menu)
                .shadow(shadow)
                .p(px(8.0))
                .child(
                    div()
                        .px(px(10.0))
                        .py(px(8.0))
                        .text_size(px(14.0))
                        .line_height(px(20.0))
                        .text_color(palette.alias_label_primary)
                        // `white-space: pre-wrap; overflow-wrap: anywhere`.
                        .child(self.text.clone()),
                );
            chip = chip.child(
                deferred(
                    anchored()
                        .anchor(Corner::TopLeft)
                        .snap_to_window()
                        // Below the anchor, the oracle's first fitting fallback.
                        .offset(point(px(0.0), px(line_height + 4.0)))
                        .child(popover),
                )
                .with_priority(1),
            );
        }
        chip
    }
}

/// The registered node identity (`conversation.user.text.node` slot key `quote`).
pub const NODE_SLOT: (&str, &str) = ("conversation.user.text.node", "quote");
/// Registration priority of the node renderer in the oracle manifest.
pub const NODE_PRIORITY: i32 = 100;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collapses_whitespace_like_nowrap() {
        assert_eq!(collapse_inline("a b"), "a b");
        assert_eq!(collapse_inline("a\nb"), "a b");
        assert_eq!(collapse_inline("a \n\t  b"), "a b");
        assert_eq!(collapse_inline("  lead"), "lead");
        assert_eq!(collapse_inline("trail  "), "trail");
        assert_eq!(collapse_inline(""), "");
    }

    #[test]
    fn width_budget_matches_oracle_css() {
        assert_eq!(EXCERPT_WIDTH_BUDGET, 280.0);
    }
}
