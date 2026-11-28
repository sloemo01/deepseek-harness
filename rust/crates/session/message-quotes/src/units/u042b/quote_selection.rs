//! Quote action rendered through the Chat text-interaction Slot.
//!
//! Port of `packages/session/message-quotes/src/client/QuoteSelection.tsx` and
//! the interaction admission registered in `client/index.ts`. The floating
//! button follows `QuoteSelection.module.css` exactly: `padding: 5px 10px`,
//! fully rounded (`border-radius: 999px`), floating-button fill with the panel
//! elevation over the `--dsw-alias-border-l3` stroke color, primary label in
//! the `--dsw-font-xs-13` text token (13px/20px, weight 400), hover and
//! keyboard-focus fill `--dsw-alias-button-floating-hover`.
//!
//! Cross-lane seams (documented facades, narrow by design):
//! * [`SessionWritability`] mirrors the two facts the oracle reads off the
//!   session snapshot (`removed`, `subagent.address.mode`); the session
//!   controller lane owns the real snapshot type.
//! * [`TextInteractionRuntime`] mirrors the slot's `readText` / `clearSelection`
//!   / `dismiss` owner props; the chat lane owns the selection overlay.
//! * [`QuoteInputActions`] mirrors the composer `inputActions.insertQuote`;
//!   the composer lane owns the draft store.

use dsh_ui_prelude::{
    ActiveTheme, Catalog, FocusRing, div,
    gpui::{
        Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Render,
        StatefulInteractiveElement, Styled, Window, px,
    },
};

use super::locales::quote_add_copy;

/// `--dsw-font-xs-13`: 13px size, 20px line height, weight 400.
pub const ACTION_FONT_SIZE: f32 = 13.0;
pub const ACTION_LINE_HEIGHT: f32 = 20.0;
/// `border-radius: 999px` (fully rounded pill).
pub const ACTION_RADIUS: f32 = 999.0;
/// `padding: 5px 10px` — vertical, then horizontal.
pub const ACTION_PADDING_Y: f32 = 5.0;
pub const ACTION_PADDING_X: f32 = 10.0;

/// The two session facts gating the action (`useSession` selector in the oracle).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionWritability {
    /// `session.removed` — a deleted session admits no interaction.
    pub removed: bool,
    /// `session.subagent?.address.mode === 'continuable'`; `None` when the
    /// session is not a subagent run, which the oracle treats as writable.
    pub subagent_continuable: Option<bool>,
}

impl SessionWritability {
    /// `!s.removed && (s.subagent === null || s.subagent.address.mode === 'continuable')`.
    pub fn writable(self) -> bool {
        !self.removed && self.subagent_continuable != Some(false)
    }
}

/// Interaction triggers recognized by the oracle registration; only
/// `selection` admissions open the quote action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InteractionTrigger {
    Selection,
    Other,
}

/// Admission logic of the registered `conversation` interaction handler:
/// `trigger === 'selection'`, non-empty selectable text, an existing session
/// binding, and a writable session.
///
/// The oracle reads `request.readText() === null` and dismisses afterwards;
/// here `has_text` carries that boolean and `binding_exists` the session
/// binding lookup, keeping this pure decision inside the lane.
pub fn admit_interaction(
    trigger: InteractionTrigger,
    has_text: bool,
    binding_exists: bool,
    session: SessionWritability,
) -> bool {
    trigger == InteractionTrigger::Selection && has_text && binding_exists && session.writable()
}

/// The slot runtime seats the oracle destructures from its owner props.
pub trait TextInteractionRuntime {
    /// `readText()` — the current selection text, or `None` when no usable
    /// selection remains.
    fn read_text(&mut self) -> Option<String>;
    /// `clearSelection()` — drop the browser selection after a successful insert.
    fn clear_selection(&mut self);
    /// `dismiss()` — close the text-interaction surface.
    fn dismiss(&mut self);
}

/// The composer seat (`inputActions.insertQuote`); returns whether the quote
/// was inserted into the draft.
pub trait QuoteInputActions {
    fn insert_quote(&mut self, text: &str) -> bool;
}

/// The click behavior of the oracle action, in exact order: read the
/// selection, dismiss when it vanished, insert the quote, and only then clear
/// the selection and dismiss — a failed insert keeps the surface open.
pub fn activate(
    runtime: &mut impl TextInteractionRuntime,
    input_actions: &mut impl QuoteInputActions,
) {
    let Some(text) = runtime.read_text() else {
        runtime.dismiss();
        return;
    };
    if !input_actions.insert_quote(&text) {
        return;
    }
    runtime.clear_selection();
    runtime.dismiss();
}

/// The floating `quote.add` button (`css.action`), keyed by the seat callbacks
/// of the embedding text-interaction surface.
pub struct QuoteSelectionAction<R, I> {
    runtime: R,
    input_actions: I,
    enabled: bool,
}

impl<R: TextInteractionRuntime + 'static, I: QuoteInputActions + 'static>
    QuoteSelectionAction<R, I>
{
    pub fn new(runtime: R, input_actions: I, session: SessionWritability) -> Self {
        Self {
            runtime,
            input_actions,
            enabled: session.writable(),
        }
    }
}

impl<R, I> Render for QuoteSelectionAction<R, I>
where
    R: TextInteractionRuntime + 'static,
    I: QuoteInputActions + 'static,
{
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.theme().palette;
        // `useEffect(() => { if (!enabled) dismiss() }, …)`: the surface is
        // closed by its owner when the session becomes unwritable, and the
        // oracle renders nothing (`return null`).
        if !self.enabled {
            // Stateless empty shell: invisible and zero-sized, like the oracle's `null`.
            return div().id("quote-selection-action");
        }
        let label = quote_add_copy(cx.global::<Catalog>().locale());
        let hover_fill = palette.alias_button_floating_hover;
        div()
            .id("quote-selection-action")
            .flex_none()
            .cursor_pointer()
            .px(px(ACTION_PADDING_X))
            .py(px(ACTION_PADDING_Y))
            .rounded(px(ACTION_RADIUS))
            .bg(palette.alias_button_floating_fill)
            // `--dsw-elevation-stroke-color: --dsw-alias-border-l3` under `box-shadow: --dsw-elevation-panel`.
            .shadow(cx.theme().elevation_panel(palette.alias_border_l3))
            .text_color(palette.alias_label_primary)
            .text_size(px(ACTION_FONT_SIZE))
            .line_height(px(ACTION_LINE_HEIGHT))
            .font_weight(FontWeight(400.0))
            // `@media (hover: hover) { .action:hover }` — GPUI hover styles
            // only apply to pointer hover, matching the media query.
            .hover(move |style| style.bg(hover_fill))
            // `.action:focus-visible` uses the same hover fill.
            .focus_ring(cx)
            .child(label)
            .on_click(cx.listener(|this, _event, _window, cx| {
                cx.stop_propagation();
                activate(&mut this.runtime, &mut this.input_actions);
            }))
    }
}

/// Slot registration identity (`conversation.chat.text-interaction`, key `quote`).
pub const ACTION_SLOT: (&str, &str) = ("conversation.chat.text-interaction", "quote");

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeRuntime {
        text: Option<String>,
        cleared: bool,
        dismissed: bool,
    }

    impl TextInteractionRuntime for FakeRuntime {
        fn read_text(&mut self) -> Option<String> {
            self.text.clone()
        }
        fn clear_selection(&mut self) {
            self.cleared = true;
        }
        fn dismiss(&mut self) {
            self.dismissed = true;
        }
    }

    struct FakeInput {
        accept: bool,
        inserted: Vec<String>,
    }

    impl QuoteInputActions for FakeInput {
        fn insert_quote(&mut self, text: &str) -> bool {
            self.inserted.push(text.to_string());
            self.accept
        }
    }

    const WRITABLE: SessionWritability = SessionWritability {
        removed: false,
        subagent_continuable: None,
    };

    #[test]
    fn writability_matches_the_oracle_selector() {
        assert!(WRITABLE.writable());
        assert!(
            !SessionWritability {
                removed: true,
                subagent_continuable: None,
            }
            .writable()
        );
        assert!(
            SessionWritability {
                removed: false,
                subagent_continuable: Some(true),
            }
            .writable()
        );
        assert!(
            !SessionWritability {
                removed: false,
                subagent_continuable: Some(false),
            }
            .writable()
        );
    }

    #[test]
    fn admission_requires_selection_text_binding_and_writable_session() {
        assert!(admit_interaction(
            InteractionTrigger::Selection,
            true,
            true,
            WRITABLE
        ));
        assert!(!admit_interaction(
            InteractionTrigger::Other,
            true,
            true,
            WRITABLE
        ));
        assert!(!admit_interaction(
            InteractionTrigger::Selection,
            false,
            true,
            WRITABLE
        ));
        assert!(!admit_interaction(
            InteractionTrigger::Selection,
            true,
            false,
            WRITABLE
        ));
        assert!(!admit_interaction(
            InteractionTrigger::Selection,
            true,
            true,
            SessionWritability {
                removed: true,
                subagent_continuable: None,
            }
        ));
    }

    #[test]
    fn activation_inserts_clears_and_dismisses_in_order() {
        let mut runtime = FakeRuntime {
            text: Some("quoted".into()),
            cleared: false,
            dismissed: false,
        };
        let mut input = FakeInput {
            accept: true,
            inserted: vec![],
        };
        activate(&mut runtime, &mut input);
        assert_eq!(input.inserted, vec!["quoted".to_string()]);
        assert!(runtime.cleared);
        assert!(runtime.dismissed);
    }

    #[test]
    fn activation_dismisses_without_insert_when_selection_vanished() {
        let mut runtime = FakeRuntime {
            text: None,
            cleared: false,
            dismissed: false,
        };
        let mut input = FakeInput {
            accept: true,
            inserted: vec![],
        };
        activate(&mut runtime, &mut input);
        assert!(input.inserted.is_empty());
        assert!(!runtime.cleared);
        assert!(runtime.dismissed);
    }

    #[test]
    fn failed_insert_keeps_selection_and_surface() {
        let mut runtime = FakeRuntime {
            text: Some("quoted".into()),
            cleared: false,
            dismissed: false,
        };
        let mut input = FakeInput {
            accept: false,
            inserted: vec![],
        };
        activate(&mut runtime, &mut input);
        assert_eq!(input.inserted, vec!["quoted".to_string()]);
        assert!(!runtime.cleared);
        assert!(!runtime.dismissed);
    }
}
