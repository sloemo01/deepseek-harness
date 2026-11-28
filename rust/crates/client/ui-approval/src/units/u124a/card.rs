//! Approval card (`ApprovalCard.tsx`, `ApprovalPanel.tsx`, `ApprovalPanel.module.css`).
//!
//! The answer state machine is target-neutral; [`render_card`] draws it with
//! GPUI using the same geometry and theme aliases as the Web card.

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::{ActiveTheme, div, gpui, px};
use gpui::{App, SharedString};

use super::l10n::t;

/// Decision sent back to the pending interaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalDecision {
    AllowedOnce,
    AllowedAlways,
    Rejected,
}

impl ApprovalDecision {
    /// Wire value of `approval.answer(...)`.
    pub fn wire(self) -> &'static str {
        match self {
            Self::AllowedOnce => "allowed-once",
            Self::AllowedAlways => "allowed-always",
            Self::Rejected => "rejected",
        }
    }
}

/// Matched pending approval (`ApprovalComposerProps['matched']`).
#[derive(Clone, Debug, PartialEq)]
pub struct PendingApproval {
    pub key: String,
    pub tool_name: String,
    pub call_id: Option<String>,
    pub reason: Option<String>,
    pub description: Option<String>,
    pub subject_name: Option<String>,
    pub warning: Option<String>,
    pub allow_label: Option<String>,
    pub can_always: bool,
    pub answerable: bool,
}

impl PendingApproval {
    /// Card headline: the display reason, else the localized escalation sentence.
    pub fn title(&self, lang: &str) -> String {
        self.reason
            .clone()
            .unwrap_or_else(|| t(lang, "escalation", &[("toolName", &self.tool_name)]))
    }
}

/// Keyboard input relevant to the card's Enter/Escape shortcuts.
#[derive(Clone, Copy, Debug, Default)]
pub struct CardKey<'a> {
    pub key: &'a str,
    pub modifiers: bool,
    pub repeat: bool,
    pub composing: bool,
    /// Focus is inside a text field, select, or editable region.
    pub in_editable: bool,
    /// Focus is on a button or link (Enter activates it instead).
    pub on_button: bool,
}

/// Answer flow for one request key; a new key starts a fresh flow.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ApprovalFlow {
    pub request_key: String,
    pub answered: bool,
    waiting: bool,
}

impl ApprovalFlow {
    pub fn new(request_key: impl Into<String>) -> Self {
        Self {
            request_key: request_key.into(),
            answered: false,
            waiting: false,
        }
    }

    /// Begin answering; returns the decision to send, or `None` when ignored.
    pub fn answer(
        &mut self,
        decision: ApprovalDecision,
        answerable: bool,
    ) -> Option<ApprovalDecision> {
        if self.waiting || !answerable {
            return None;
        }
        self.waiting = true;
        self.answered = true;
        Some(decision)
    }

    /// A failed send re-enables the card while it is still answerable.
    pub fn send_failed(&mut self, still_answerable: bool) {
        if still_answerable {
            self.waiting = false;
            self.answered = false;
        }
    }

    /// Enter allows once, Escape rejects; modifiers, repeats, IME, and fields opt out.
    pub fn key(&mut self, key: CardKey<'_>, answerable: bool) -> Option<ApprovalDecision> {
        if key.in_editable || key.modifiers || !matches!(key.key, "enter" | "escape") {
            return None;
        }
        if key.key == "enter" && key.on_button {
            return None;
        }
        if key.repeat || key.composing {
            return None;
        }
        let decision = if key.key == "enter" {
            ApprovalDecision::AllowedOnce
        } else {
            ApprovalDecision::Rejected
        };
        self.answer(decision, answerable)
    }
}

fn button(
    id: &'static str,
    label: String,
    primary: bool,
    disabled: bool,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let p = cx.theme().palette;
    let base = div()
        .id(id)
        .px(px(16.))
        .h(px(32.))
        .flex()
        .items_center()
        .rounded(px(dsh_ui_prelude::metrics::radius::PILL))
        .text_size(px(14.))
        .child(SharedString::from(label));
    let styled = if primary {
        base.bg(p.alias_button_primary_fill)
            .text_color(p.alias_label_on_color)
    } else {
        base.border_1()
            .border_color(p.alias_border_l2)
            .text_color(p.alias_label_primary)
    };
    if disabled {
        styled.opacity(0.4)
    } else {
        styled.cursor_pointer()
    }
}

/// Draw the card. `on_answer` receives the decision chosen by click.
pub fn render_card(
    approval: &PendingApproval,
    flow: &ApprovalFlow,
    lang: &str,
    detail: Option<gpui::AnyElement>,
    on_answer: impl Fn(ApprovalDecision, &mut gpui::Window, &mut App) + Clone + 'static,
    cx: &App,
) -> gpui::Div {
    let p = cx.theme().palette;
    let disabled = flow.answered;
    let mut actions = div().flex().justify_end().gap(px(8.)).p(px(16.));
    let entries: Vec<(&'static str, String, bool, ApprovalDecision)> = {
        let mut v = vec![
            (
                "approval-reject",
                t(lang, "reject", &[]),
                false,
                ApprovalDecision::Rejected,
            ),
            (
                "approval-allow",
                approval
                    .allow_label
                    .clone()
                    .unwrap_or_else(|| t(lang, "allowOnce", &[])),
                !approval.can_always,
                ApprovalDecision::AllowedOnce,
            ),
        ];
        if approval.can_always {
            v.push((
                "approval-always",
                t(lang, "allowAlways", &[]),
                true,
                ApprovalDecision::AllowedAlways,
            ));
        }
        v
    };
    for (id, label, primary, decision) in entries {
        let handler = on_answer.clone();
        let mut b = button(id, label, primary, disabled, cx);
        if !disabled {
            b = b.on_click(move |_, window, cx| handler(decision, window, cx));
        }
        actions = actions.child(b);
    }
    let mut heading = div().flex().flex_wrap().items_center().gap(px(8.)).child(
        div()
            .text_size(px(15.))
            .line_height(px(24.))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(p.alias_label_primary)
            .child(SharedString::from(approval.title(lang))),
    );
    if let Some(w) = &approval.warning {
        heading = heading.child(
            div()
                .px(px(6.))
                .rounded(px(dsh_ui_prelude::metrics::radius::XS))
                .bg(p.alias_state_warn_tertiary)
                .text_color(p.alias_state_warn_primary)
                .text_size(px(12.))
                .child(SharedString::from(w.clone())),
        );
    }
    let mut body = div()
        .id("approval-body")
        .flex()
        .flex_col()
        .gap(px(6.))
        .px(px(16.))
        .pt(px(12.))
        .max_h(px(240.))
        .overflow_y_scroll();
    if let Some(name) = &approval.subject_name {
        body = body.child(
            div()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(SharedString::from(name.clone())),
        );
    }
    body = body.child(heading);
    if let Some(d) = &approval.description {
        body = body.child(
            div()
                .text_size(px(14.))
                .text_color(p.alias_label_secondary)
                .child(SharedString::from(d.clone())),
        );
    }
    if let Some(detail) = detail {
        body = body.child(detail);
    }
    let strip_color = if flow.answered {
        p.alias_state_business_primary
    } else {
        p.alias_state_warn_primary
    };
    div()
        .flex()
        .flex_col()
        .items_center()
        .pt(px(8.))
        .pb(px(12.))
        .px(px(16.))
        .child(
            div()
                .w_full()
                .overflow_hidden()
                .border_1()
                .border_color(p.alias_state_warn_secondary)
                .rounded(px(dsh_ui_prelude::metrics::radius::XL))
                .bg(p.alias_card_fill)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(16.))
                        .py(px(10.))
                        .bg(p.alias_state_warn_tertiary)
                        .text_color(p.alias_state_warn_primary)
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .child(div().size(px(8.)).rounded_full().bg(strip_color))
                        .child(SharedString::from(t(lang, "waiting", &[]))),
                )
                .child(body)
                .child(actions),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_once_until_send_fails() {
        let mut f = ApprovalFlow::new("k");
        assert_eq!(
            f.answer(ApprovalDecision::AllowedOnce, true),
            Some(ApprovalDecision::AllowedOnce)
        );
        assert_eq!(f.answer(ApprovalDecision::Rejected, true), None);
        f.send_failed(true);
        assert!(!f.answered);
        assert_eq!(f.answer(ApprovalDecision::Rejected, false), None);
    }

    #[test]
    fn keyboard_shortcuts_respect_guards() {
        let mut f = ApprovalFlow::new("k");
        assert_eq!(
            f.key(
                CardKey {
                    key: "enter",
                    on_button: true,
                    ..Default::default()
                },
                true
            ),
            None
        );
        assert_eq!(
            f.key(
                CardKey {
                    key: "escape",
                    composing: true,
                    ..Default::default()
                },
                true
            ),
            None
        );
        assert_eq!(
            f.key(
                CardKey {
                    key: "escape",
                    ..Default::default()
                },
                true
            ),
            Some(ApprovalDecision::Rejected)
        );
    }

    #[test]
    fn title_falls_back_to_escalation() {
        let a = PendingApproval {
            key: "k".into(),
            tool_name: "bash".into(),
            call_id: None,
            reason: None,
            description: None,
            subject_name: None,
            warning: None,
            allow_label: None,
            can_always: false,
            answerable: true,
        };
        assert_eq!(a.title("zh"), "工具 bash 请求越权执行");
    }
}
