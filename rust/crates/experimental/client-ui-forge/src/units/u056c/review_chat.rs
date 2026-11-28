//! The review page's chat tab as a native GPUI view, transcribed from
//! `packages/experimental/client-ui-forge/src/client/review-page/ReviewChat.tsx`:
//! a conversation about one change request in a blank Session of a Workspace,
//! shown with the New Session hero until its first message and as a transcript
//! afterwards.
//!
//! The conversation retention state machine — the externally visible behavior
//! of `useReviewConversation` and the workspace-pick interleaving guard — is
//! plain Rust; only the tab body rendering is GPUI-specific.

use dsh_ui_prelude::gpui::{Context, IntoElement, ParentElement, Render, Styled, Window};
use dsh_ui_prelude::{ActiveTheme, Locale, div, px};

use crate::units::u056c::copy;

/// The suggested prompts above the conversation, in order; `worktree` marks
/// the prompt that asks for a worktree before its first step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChatPrompt {
    pub key: &'static str,
    pub worktree: bool,
}

/// The suggested prompts in bar order, exactly as the oracle's `PROMPTS`.
pub const PROMPTS: [ChatPrompt; 3] = [
    ChatPrompt {
        key: "reviewPage.chat.prompt.review",
        worktree: false,
    },
    ChatPrompt {
        key: "reviewPage.chat.prompt.test",
        worktree: true,
    },
    ChatPrompt {
        key: "reviewPage.chat.prompt.checks",
        worktree: false,
    },
];

/// A request to fill the draft: the change request reference while the draft
/// is empty, or a suggested prompt that replaces the draft and quotes the
/// reference after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReviewDraft {
    /// Quote the reference only when the draft is empty.
    Reference,
    /// Replace the draft with the prompt text, then quote the reference.
    Prompt { text: String },
}

/// The session's open state as the chat reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionOpenState {
    Loading,
    Open,
    Failed,
}

/// The embedded conversation's phase, as the oracle computes it from the
/// session and conversation state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConversationPhase {
    /// The Session is still opening and is not known blank.
    Settling,
    /// The blank Session shows the New Session hero.
    Hero,
    /// The conversation shows its transcript or composer.
    Active,
}

/// Compute the conversation phase.
///
/// * `active` — active targets exist, the session is neither blank nor
///   awaiting its first turn, or it runs.
/// * `prompt_attempted` — a prompt was already attempted.
/// * `open_state` — the session's open state.
/// * `blank_summary` — the session list marks the session blank, or `None`
///   while unknown.
pub fn conversation_phase(
    active: bool,
    prompt_attempted: bool,
    open_state: SessionOpenState,
    blank_summary: Option<bool>,
) -> ConversationPhase {
    let settling = !active
        && !prompt_attempted
        && open_state == SessionOpenState::Loading
        && blank_summary != Some(true);
    let hero = !active
        && !prompt_attempted
        && (open_state == SessionOpenState::Open || blank_summary == Some(true));
    if settling {
        ConversationPhase::Settling
    } else if hero {
        ConversationPhase::Hero
    } else {
        ConversationPhase::Active
    }
}

/// The conversation the review page keeps for the change request it shows,
/// held while the page shows it. Native translation of the oracle's
/// `useReviewConversation` ref state.
#[derive(Default)]
pub struct ConversationHold {
    /// The retained session.
    pub held: Option<String>,
    /// Sessions whose draft already names the change request.
    filled: Vec<String>,
    /// Whether a connection is in flight; concurrent starts share it.
    pub connecting: bool,
    /// Whether no conversation could start.
    pub failed: bool,
}

impl ConversationHold {
    pub fn new() -> Self {
        Self::default()
    }

    /// Keep another Session as the conversation: the one held before is
    /// released once the new one is retained.
    pub fn hold(&mut self, session: &str) -> bool {
        if self.held.as_deref() == Some(session) {
            return false;
        }
        self.held = Some(session.to_owned());
        true
    }

    /// Record that a conversation's draft already names the change request.
    pub fn mark_filled(&mut self, session: &str) {
        if !self.filled.iter().any(|item| item == session) {
            self.filled.push(session.to_owned());
        }
    }

    /// Whether the draft of a session already names the change request.
    pub fn is_filled(&self, session: &str) -> bool {
        self.filled.iter().any(|item| item == session)
    }

    /// Release the held conversation, as the page does when it stops showing
    /// the change request.
    pub fn release(&mut self) {
        self.held = None;
    }
}

/// The workspace-pick interleaving guard of the chat tab: a picked Workspace
/// becomes the conversation only as the latest pick, while the tab still
/// shows the conversation the pick started from.
#[derive(Default)]
pub struct PickGuard {
    picks: u64,
    shown: Option<String>,
}

impl PickGuard {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record the conversation the tab now shows.
    pub fn show(&mut self, session: Option<String>) {
        self.shown = session;
    }

    /// Begin a pick from the currently shown conversation.
    ///
    /// Returns the pick's token, or `None` when no conversation is shown, in
    /// which case the oracle returns before connecting.
    pub fn begin(&mut self) -> Option<PickToken> {
        let started = self.shown.clone()?;
        self.picks += 1;
        Some(PickToken {
            pick: self.picks,
            started,
        })
    }

    /// Whether the pick is still the one the tab wants: the shown
    /// conversation is the one the pick started from, and no later pick
    /// began.
    pub fn wanted(&self, token: &PickToken) -> bool {
        self.shown.as_deref() == Some(token.started.as_str()) && self.picks == token.pick
    }
}

/// One in-flight workspace pick.
pub struct PickToken {
    pick: u64,
    /// The conversation the pick started from; staged null when the pick
    /// moves the conversation.
    pub started: String,
}

/// The chat tab as a GPUI view.
pub struct ReviewChatView {
    /// Whether no conversation could start, because no Workspace exists or
    /// connecting failed.
    pub failed: bool,
    /// The conversation's session, or `None` before one.
    pub session: Option<String>,
    /// The UI language.
    pub locale: Locale,
}

impl ReviewChatView {
    pub fn new(locale: Locale) -> Self {
        Self {
            failed: false,
            session: None,
            locale,
        }
    }

    fn t(&self, key: &str) -> String {
        copy::t(self.locale, key, &[])
    }
}

impl Render for ReviewChatView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.theme().palette;
        if self.failed {
            return div().flex().flex_1().items_center().justify_center().child(
                div()
                    .text_size(px(13.0))
                    .text_color(palette.alias_label_secondary)
                    .child(self.t("reviewPage.chat.unavailable")),
            );
        }
        if self.session.is_none() {
            return div().flex().flex_1().items_center().justify_center();
        }
        // The chat bar: suggested prompts, then the new-conversation and
        // open-in-main actions, above the embedded conversation.
        let mut prompts = div().flex().flex_row().gap(px(6.0));
        for prompt in PROMPTS {
            prompts = prompts.child(render_small_button(self.t(prompt.key), palette, false));
        }
        let bar = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .px(px(12.0))
            .py(px(6.0))
            .child(prompts)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(6.0))
                    .child(render_small_button(
                        self.t("reviewPage.chat.new"),
                        palette,
                        true,
                    ))
                    .child(render_small_button(
                        self.t("reviewPage.chat.openMain"),
                        palette,
                        true,
                    )),
            );
        div()
            .flex()
            .flex_col()
            .flex_1()
            .overflow_hidden()
            .text_color(palette.alias_label_primary)
            .child(bar)
            .child(div().flex().flex_col().flex_1().overflow_hidden())
    }
}

fn render_small_button(
    label: String,
    palette: dsh_ui_prelude::theme::Palette,
    ghost: bool,
) -> impl IntoElement {
    let mut button = div()
        .px(px(8.0))
        .py(px(2.0))
        .rounded(px(6.0))
        .cursor_pointer()
        .text_size(px(12.0))
        .text_color(palette.alias_label_primary)
        .child(label);
    if !ghost {
        button = button.border(px(1.0)).border_color(palette.alias_border_l2);
    }
    button
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phases() {
        // Loading without a blank mark settles.
        assert_eq!(
            conversation_phase(false, false, SessionOpenState::Loading, None),
            ConversationPhase::Settling
        );
        // Open and blank shows the hero.
        assert_eq!(
            conversation_phase(false, false, SessionOpenState::Open, Some(true)),
            ConversationPhase::Hero
        );
        assert_eq!(
            conversation_phase(false, false, SessionOpenState::Open, Some(false)),
            ConversationPhase::Hero
        );
        // Active targets, running, or an attempted prompt activate.
        assert_eq!(
            conversation_phase(true, false, SessionOpenState::Open, None),
            ConversationPhase::Active
        );
        assert_eq!(
            conversation_phase(false, true, SessionOpenState::Open, Some(true)),
            ConversationPhase::Active
        );
    }

    #[test]
    fn hold_and_fill() {
        let mut hold = ConversationHold::new();
        assert!(hold.hold("s1"));
        // Holding the same session again is a no-op.
        assert!(!hold.hold("s1"));
        assert!(hold.hold("s2"));
        hold.mark_filled("s2");
        assert!(hold.is_filled("s2"));
        assert!(!hold.is_filled("s1"));
        hold.release();
        assert_eq!(hold.held, None);
    }

    #[test]
    fn pick_guard_latest_wins() {
        let mut guard = PickGuard::new();
        guard.show(Some("s1".to_owned()));
        let first = guard.begin().expect("a conversation is shown");
        let second = guard.begin().expect("a conversation is shown");
        // The earlier pick is no longer wanted.
        assert!(!guard.wanted(&first));
        assert!(guard.wanted(&second));
        // Switching the shown conversation unwants even the latest pick.
        guard.show(Some("s2".to_owned()));
        assert!(!guard.wanted(&second));
        // Without a shown conversation no pick begins.
        guard.show(None);
        assert!(guard.begin().is_none());
    }

    #[test]
    fn prompts_match_oracle() {
        assert_eq!(PROMPTS.len(), 3);
        assert!(PROMPTS[1].worktree);
        assert_eq!(PROMPTS[0].key, "reviewPage.chat.prompt.review");
    }
}
