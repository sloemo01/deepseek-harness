//! GPUI shell-overlay adapters for clipboard and pairing outcome toasts.
//!
//! These render adapters contain no business rules; sequence ownership and
//! dismissal semantics live in the platform-neutral controllers.

use std::sync::Arc;

use dsh_ui_prelude::{
    ActiveTheme,
    gpui::{self, Context, Render, Window, div, prelude::*, px},
    icon,
};

use super::types::{ApprovalNotice, ApprovalState, LoginLinkNotice, LoginLinkState};

/// Copy feedback that survives closing the settings panel.
pub struct LoginLinkToast {
    pub state: LoginLinkState,
    pub language: String,
    pub dismiss: Arc<dyn Fn(u64) + Send + Sync>,
}

impl LoginLinkToast {
    pub fn new(
        state: LoginLinkState,
        language: impl Into<String>,
        dismiss: Arc<dyn Fn(u64) + Send + Sync>,
    ) -> Self {
        Self {
            state,
            language: language.into(),
            dismiss,
        }
    }
}

impl Render for LoginLinkToast {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let Some(notice) = self.state.notice else {
            return div().id("remote-login-link-toast-empty");
        };
        let key = match notice {
            LoginLinkNotice::LinkCopied => "linkCopied",
            LoginLinkNotice::CopyFailed => "copyFailed",
        };
        let sequence = self.state.sequence;
        toast_shell(
            "remote-login-link-toast",
            super::locales::remote_connection_copy(&self.language, key),
            notice == LoginLinkNotice::LinkCopied,
            sequence,
            cx,
        )
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, _cx| (this.dismiss)(sequence)))
    }
}

/// Announce the owner decision even when Settings has closed.
pub struct PairingToast {
    pub state: ApprovalState,
    pub language: String,
    pub dismiss: Arc<dyn Fn() + Send + Sync>,
}

impl PairingToast {
    pub fn new(
        state: ApprovalState,
        language: impl Into<String>,
        dismiss: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        Self {
            state,
            language: language.into(),
            dismiss,
        }
    }
}

impl Render for PairingToast {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let Some(notice) = self.state.notice else {
            return div().id("remote-pairing-toast-empty");
        };
        let key = match notice {
            ApprovalNotice::Approved => "pairing.approved",
            ApprovalNotice::Denied => "pairing.denied",
            ApprovalNotice::Unavailable => "pairing.unavailable",
            ApprovalNotice::Failed => "pairing.failed",
        };
        toast_shell(
            "remote-pairing-toast",
            super::locales::remote_connection_copy(&self.language, key),
            matches!(notice, ApprovalNotice::Approved | ApprovalNotice::Denied),
            self.state.sequence,
            cx,
        )
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, _cx| (this.dismiss)()))
    }
}

fn toast_shell<T>(
    id: &'static str,
    text: &'static str,
    success: bool,
    sequence: u64,
    cx: &mut Context<T>,
) -> gpui::Stateful<gpui::Div>
where
    T: 'static,
{
    let palette = cx.theme().palette;
    div()
        .id(gpui::SharedString::from(format!("{id}-{sequence}")))
        .flex()
        .items_center()
        .gap(px(8.0))
        .px(px(12.0))
        .py(px(10.0))
        .rounded(px(12.0))
        .border(px(0.5))
        .border_color(if success {
            palette.alias_state_success_primary
        } else {
            palette.alias_state_warn_primary
        })
        .bg(palette.alias_bg_layer_1)
        .text_size(px(13.0))
        .line_height(px(20.0))
        .text_color(palette.alias_label_primary)
        .when(!success, |element| {
            element.child(
                icon("warning-outline")
                    .size(16.0)
                    .color(palette.alias_state_warn_primary),
            )
        })
        .child(div().flex_1().child(text))
}
