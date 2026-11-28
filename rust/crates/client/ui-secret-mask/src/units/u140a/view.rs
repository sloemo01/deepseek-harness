//! Masked credential presentation with a per-value reveal control in
//! interactive text.
//!
//! Ported from `packages/client/ui-secret-mask/src/client/SecretText.tsx` and
//! `SecretText.module.css` to native GPUI. The platform-neutral pieces (mask
//! splitting, reveal state) stay in plain functions and types so a future
//! Rust/Leptos/WASM browser UI can reuse them; only the render adapter at the
//! bottom is GPUI-specific.
//!
//! Adaptation notes within the isolated ownership boundary:
//!
//! * The TS component inlines its own eye artwork ([`EYE_PATH`] /
//!   [`EYE_OFF_PATH`]). GPUI renders SVGs from assets, so the adapter uses the
//!   product `eye-outline` / `eye-off-outline` glyphs at medium weight, which
//!   share the 16px viewBox and 1.3 stroke width. The exact source path data
//!   is kept here for a future exact renderer.
//! * The TS mask run paints asterisk tiles through a CSS mask while keeping
//!   the asterisk characters for copying and assistive technology. The adapter
//!   draws the asterisk characters themselves; copy semantics are unchanged
//!   because the drawn text is the same asterisks.
//! * `aria-pressed` / `aria-label` have no GPUI 0.2 exposure; the localized
//!   label is attached as the control's tooltip and the pressed state is
//!   tracked in the view state.

use dsh_ui_prelude::gpui::{
    App, Context, Div, IntoElement, Render, SharedString, Window, div, prelude::*, px,
};
use dsh_ui_prelude::{ActiveTheme, FocusRing, Locale, icon};

use super::locales::{self, SECRET_HIDE, SECRET_REVEAL};
use super::masks::MASK;

/// The shared eye contour of both control glyphs.
pub const EYE_CONTOUR: &str = "M1.5 8C2.9 5.25 5.25 3.5 8 3.5C10.75 3.5 13.1 5.25 14.5 8C13.1 10.75 10.75 12.5 8 12.5C5.25 12.5 2.9 10.75 1.5 8Z";
/// Hidden-state glyph: the contour plus its pupil.
pub const EYE_PATH: &str = "M1.5 8C2.9 5.25 5.25 3.5 8 3.5C10.75 3.5 13.1 5.25 14.5 8C13.1 10.75 10.75 12.5 8 12.5C5.25 12.5 2.9 10.75 1.5 8ZM10 8C10 9.1 9.1 10 8 10C6.9 10 6 9.1 6 8C6 6.9 6.9 6 8 6C9.1 6 10 6.9 10 8Z";
/// The struck-through glyph drops the pupil so it stays distinct at text size.
pub const EYE_OFF_PATH: &str = "M1.5 8C2.9 5.25 5.25 3.5 8 3.5C10.75 3.5 13.1 5.25 14.5 8C13.1 10.75 10.75 12.5 8 12.5C5.25 12.5 2.9 10.75 1.5 8ZM2.5 2.5L13.5 13.5";

/// One piece of the masked form: either a run of mask characters or kept text.
///
/// Splitting mirrors `MaskedText`: mask runs keep their characters for copying
/// and assistive technology but draw centered marks in the browser original.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MaskSegment {
    /// A maximal run of mask characters.
    Marks(String),
    /// Kept text between mask runs (prefixes, boundary lines, line breaks).
    Kept(String),
}

/// Split the masked form into kept text and mask runs, exactly the
/// `(\*+)`-splitting of the TS `MaskedText` component: a leading mask run
/// stays a run, empty pieces drop, and every other piece keeps its order.
pub fn split_masked(masked: &str) -> Vec<MaskSegment> {
    let mut segments = Vec::new();
    let mut marks = String::new();
    let mut kept = String::new();
    for ch in masked.chars() {
        if ch == MASK {
            if !kept.is_empty() {
                segments.push(MaskSegment::Kept(std::mem::take(&mut kept)));
            }
            marks.push(ch);
        } else {
            if !marks.is_empty() {
                segments.push(MaskSegment::Marks(std::mem::take(&mut marks)));
            }
            kept.push(ch);
        }
    }
    if !marks.is_empty() {
        segments.push(MaskSegment::Marks(marks));
    }
    if !kept.is_empty() {
        segments.push(MaskSegment::Kept(kept));
    }
    segments
}

/// Per-value reveal state. Holding the revealed value instead of a flag
/// re-masks a different credential that reuses this element.
///
/// This is the platform-neutral port of the `useState<string | undefined>`
/// logic in `SecretText`; the pre-existing [`super::Reveal`] revision form is
/// the same state machine keyed differently.
#[derive(Default)]
pub struct RevealValue {
    revealed_raw: Option<String>,
}

impl RevealValue {
    /// Whether the control currently shows the original value. Non-interactive
    /// text never reveals.
    pub fn is_revealed(&self, interactive: bool, raw: &str) -> bool {
        interactive && self.revealed_raw.as_deref() == Some(raw)
    }

    /// The text to draw: the original when revealed, the masked form otherwise.
    pub fn display<'a>(&self, interactive: bool, raw: &'a str, masked: &'a str) -> &'a str {
        if self.is_revealed(interactive, raw) {
            raw
        } else {
            masked
        }
    }

    /// Toggle the reveal state for `raw`; non-interactive text stays masked.
    pub fn toggle(&mut self, interactive: bool, raw: &str) {
        if !interactive {
            return;
        }
        if self.revealed_raw.as_deref() == Some(raw) {
            self.revealed_raw = None;
        } else {
            self.revealed_raw = Some(raw.to_owned());
        }
    }
}

/// The `secret` node renderer: draws one credential masked; interactive text
/// adds a control that reveals or hides this value. Every mount, and every
/// different original value at the same position, starts masked.
pub struct SecretText {
    /// Original spelling of the credential range.
    raw: SharedString,
    /// Masked display form from the `secret` node data.
    masked: SharedString,
    /// Whether the surrounding text is interactive (adds the reveal control).
    interactive: bool,
    reveal: RevealValue,
    locale: Locale,
}

impl SecretText {
    pub fn new(
        raw: impl Into<SharedString>,
        masked: impl Into<SharedString>,
        interactive: bool,
        locale: Locale,
    ) -> Self {
        Self {
            raw: raw.into(),
            masked: masked.into(),
            interactive,
            reveal: RevealValue::default(),
            locale,
        }
    }

    /// Replace the rendered node, as when a different credential reuses this
    /// element. Because the reveal state holds the revealed value rather than
    /// a flag, a different original starts masked without any explicit reset.
    pub fn update(
        &mut self,
        raw: impl Into<SharedString>,
        masked: impl Into<SharedString>,
        interactive: bool,
        locale: Locale,
        cx: &mut Context<Self>,
    ) {
        self.raw = raw.into();
        self.masked = masked.into();
        self.interactive = interactive;
        self.locale = locale;
        cx.notify();
    }

    pub fn is_revealed(&self) -> bool {
        self.reveal.is_revealed(self.interactive, &self.raw)
    }

    /// The label the control exposes for the current state (`aria-label` in
    /// the browser original).
    pub fn control_label(&self) -> &'static str {
        locales::t(
            self.locale,
            if self.is_revealed() {
                SECRET_HIDE
            } else {
                SECRET_REVEAL
            },
        )
    }

    fn value(&self, cx: &App) -> Div {
        let p = cx.theme().palette;
        let container = div().min_w_0();
        if self.is_revealed() {
            return container.child(self.raw.clone());
        }
        // Split the masked form into kept text and mask runs; mask runs draw
        // their asterisk characters in the surrounding color, keeping the
        // original advance of one tile per character.
        let mut row = container;
        for segment in split_masked(&self.masked) {
            row = match segment {
                MaskSegment::Marks(marks) => row.child(
                    div()
                        .flex_none()
                        .text_color(p.alias_label_primary)
                        .child(marks),
                ),
                MaskSegment::Kept(kept) => row.child(kept),
            };
        }
        row
    }
}

impl Render for SecretText {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let revealed = self.is_revealed();
        // `.secret`: a monospace box; the value and the control are flex items
        // centered on one axis. `font-size: 0.875em` resolves against the
        // surrounding text when the integration layer supplies its size; the
        // standalone default tracks the 14px conversation body size.
        let typography = &cx.theme().typography;
        let code_family = typography.code_family.clone();
        // `font-size: 0.875em` against the surrounding text size.
        let size = typography.content_font_size * 0.875;
        let mut container = div()
            .flex()
            .items_center()
            .max_w_full()
            .mx(px(2.))
            .font_family(code_family)
            .text_size(px(size))
            .child(self.value(cx).into_any_element());
        if self.interactive {
            let label: SharedString = self.control_label().into();
            let glyph = if revealed {
                "eye-off-outline"
            } else {
                "eye-outline"
            };
            let toggle = div()
                .id("secret-toggle")
                .flex()
                .flex_none()
                .items_center()
                .p(px(0.))
                .cursor_pointer()
                .text_color(p.alias_label_secondary)
                .hover(move |style| style.text_color(p.alias_label_primary))
                .focusable()
                .tab_index(0)
                .focus_ring(cx)
                .rounded(px(2.))
                .tooltip(move |_, cx| cx.new(|_| ToggleLabel(label.clone())).into())
                .on_click(cx.listener(|this, _, _, cx| {
                    let raw = this.raw.clone();
                    this.reveal.toggle(this.interactive, &raw);
                    cx.notify();
                }))
                .child(icon(glyph).medium().size(size));
            container = container.child(toggle.into_any_element());
        }
        container
    }
}

struct ToggleLabel(SharedString);

impl Render for ToggleLabel {
    fn render(&mut self, _: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().child(self.0.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eye_artwork_constants_match_the_source() {
        assert!(EYE_PATH.contains("M10 8C10 9.1 9.1 10 8 10"));
        assert!(EYE_OFF_PATH.contains("M2.5 2.5L13.5 13.5"));
        assert!(!EYE_OFF_PATH.contains("M10 8C10 9.1"));
    }

    #[test]
    fn split_masked_separates_runs_from_kept_text() {
        let segments = split_masked("sk-0123********\n********");
        assert_eq!(
            segments,
            vec![
                MaskSegment::Kept("sk-0123".to_string()),
                MaskSegment::Marks("********".to_string()),
                MaskSegment::Kept("\n".to_string()),
                MaskSegment::Marks("********".to_string()),
            ]
        );
        assert_eq!(
            split_masked("***"),
            vec![MaskSegment::Marks("***".to_string())]
        );
        assert_eq!(
            split_masked("abc"),
            vec![MaskSegment::Kept("abc".to_string())]
        );
        assert!(split_masked("").is_empty());
    }

    #[test]
    fn reveal_holds_the_value_not_a_flag() {
        let mut reveal = RevealValue::default();
        assert!(!reveal.is_revealed(true, "value"));
        assert_eq!(reveal.display(true, "value", "*****"), "*****");
        reveal.toggle(true, "value");
        assert!(reveal.is_revealed(true, "value"));
        assert_eq!(reveal.display(true, "value", "*****"), "value");
        // A different credential reusing the element starts masked.
        assert!(!reveal.is_revealed(true, "other"));
        assert_eq!(reveal.display(true, "other", "#####"), "#####");
        reveal.toggle(true, "value");
        assert!(!reveal.is_revealed(true, "value"));
        // Non-interactive text never reveals.
        reveal.toggle(true, "value");
        assert!(reveal.is_revealed(true, "value"));
        assert!(!reveal.is_revealed(false, "value"));
        assert_eq!(reveal.display(false, "value", "*****"), "*****");
        reveal.toggle(false, "other");
        assert!(!reveal.is_revealed(false, "other"));
    }
}
