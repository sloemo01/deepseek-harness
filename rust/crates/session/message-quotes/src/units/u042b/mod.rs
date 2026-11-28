//! Migration unit `u042b`: the browser Quote plugin of
//! `packages/session/message-quotes` as native GPUI code.
//!
//! Contents, mirroring the oracle layout:
//! * [`quote_text`] — `quote-text.ts`: explicit blockquote recognition and decoding.
//! * [`quote_rule`] — `quote-rule.ts`: the UserText rule producing atomic quote
//!   nodes and inline `\n\n` separator replacements.
//! * [`locales`] — `locales.ts`: the `messageQuotes` dictionary in eight languages.
//! * [`quote_mark`] — the QuotePreview mark glyph painted with native paths.
//! * [`quoted_user_text`] — `QuotedUserText.tsx`: the inert sent-quote excerpt
//!   chip with its clipped-only hover popover.
//! * [`quote_selection`] — `QuoteSelection.tsx` plus the interaction admission
//!   of `client/index.ts`: the floating `quote.add` selection action.
//!
//! Oracle details that have no native counterpart:
//! * The action's `onPointerDown` `preventDefault` exists to keep the browser
//!   selection alive when the button is pressed; native GPUI clicks never
//!   clear a text selection, so there is nothing to prevent.
//! * Offsets are UTF-8 byte positions instead of UTF-16 units; they only ever
//!   slice the same string they were computed from, so semantics are unchanged.

mod locales;
mod quote_mark;
mod quote_rule;
mod quote_selection;
mod quote_text;
mod quoted_user_text;

pub use locales::{DICTIONARIES, NS, QUOTE_ADD_KEY, quote_add_copy, t};
pub use quote_mark::{QUOTE_MARK_BOX, QuoteMark};
pub use quote_rule::{
    QuoteRuleMatch, RULE_ID, RULE_ORDER, SEPARATOR_DISPLAY, SEPARATOR_TEXT, quote_rule_match,
};
pub use quote_selection::{
    ACTION_FONT_SIZE, ACTION_LINE_HEIGHT, ACTION_PADDING_X, ACTION_PADDING_Y, ACTION_RADIUS,
    ACTION_SLOT, InteractionTrigger, QuoteInputActions, QuoteSelectionAction, SessionWritability,
    TextInteractionRuntime, activate, admit_interaction,
};
pub use quote_text::{MessageQuoteRange, message_quote_ranges, quote_text_of};
pub use quoted_user_text::{
    CHIP_GAP, CHIP_MAX_WIDTH, EXCERPT_WIDTH_BUDGET, NODE_PRIORITY, NODE_SLOT, POPOVER_MAX_WIDTH,
    QuotedUserText, collapse_inline,
};

/// Browser plugin name (`name` in the oracle entry).
pub const NAME: &str = "message-quotes";

/// Services the oracle plugin declares in `inject`: `slots`, `locale`,
/// `sessions`, `uiConversation`. Their native counterparts are the documented
/// facades in [`quote_selection`]; the slots themselves are named by
/// [`quote_selection::ACTION_SLOT`] and [`quoted_user_text::NODE_SLOT`].
pub const INJECT: &[&str] = &["slots", "locale", "sessions", "uiConversation"];

/// Register the client package without adding Host behavior (oracle `src/index.ts`).
pub fn apply() {}
