//! Native GPUI Remote connection settings section, QR login card, and pairing approvals.

use std::sync::Arc;

use dsh_ui_prelude::{
    ActiveTheme, FocusRing,
    gpui::{self, Context, FocusHandle, Render, Window, div, prelude::*, px},
    icon,
};

use super::types::{
    PairingDecision, PendingPairingRequest, RemoteConnectionStatus, RemoteLoginState,
    RemoteLoginTicket,
};

pub fn t(key: &str) -> &'static str {
    match key {
        "title" => "Remote connection",
        "addressTitle" => "Access address",
        "addressDescription" => {
            "Other devices can sign in to this Harness through the address below."
        }
        "qrTitle" => "QR code sign-in",
        "generate" => "Generate",
        "regenerate" => "Regenerate",
        "cancel" => "Cancel",
        "copyLink" => "Copy link",
        "retry" => "Retry",
        "pairing.title" => "Pairing requests",
        "pairing.description" => {
            "Compare the code shown on the requesting device before approving access."
        }
        "pairing.permission" => "Only approve a request you started yourself.",
        "pairing.code" => "Code",
        "pairing.sourceIp" => "Source IP",
        "pairing.sourceIpUnknown" => "Unknown",
        "pairing.approve" => "Approve",
        "pairing.deny" => "Deny",
        "pairing.readFailed" => "Failed to read pairing requests",
        "pairing.retry" => "Retry",
        "warningTitle" => "Keep this QR code private",
        "warning" => "Anyone who scans it before it is used can sign in.",
        "linkWarningTitle" => "Keep this link private",
        "linkWarning" => "Anyone who opens it before it is used can sign in.",
        "httpWarning" => "This insecure HTTP address exposes the credential to the network.",
        "expired" => "The QR code expired. Generate a new one.",
        "used" => "The QR code has been used.",
        "replaced" => "The QR code was replaced.",
        "loading" => "Loading",
        _ => "Remote connection",
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RemoteConnectionViewState {
    pub deployment: Option<RemoteConnectionStatus>,
    pub ticket: Option<RemoteLoginTicket>,
    pub phase: RemoteLoginState,
    pub remaining_seconds: u64,
    pub error: Option<String>,
    pub pairing_requests: Vec<PendingPairingRequest>,
    pub pairing_busy: bool,
}

impl Default for RemoteConnectionViewState {
    fn default() -> Self {
        Self {
            deployment: None,
            ticket: None,
            phase: RemoteLoginState::None,
            remaining_seconds: 0,
            error: None,
            pairing_requests: Vec::new(),
            pairing_busy: false,
        }
    }
}

pub trait RemoteConnectionActions: Send + Sync {
    fn create(&self);
    fn cancel(&self);
    fn copy_link(&self);
    fn reload(&self);
    fn decide(&self, id: &str, decision: PairingDecision);
}

pub struct RemoteConnectionSection {
    pub state: RemoteConnectionViewState,
    actions: Arc<dyn RemoteConnectionActions>,
    focus: FocusHandle,
}

impl RemoteConnectionSection {
    pub fn new(
        state: RemoteConnectionViewState,
        actions: Arc<dyn RemoteConnectionActions>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            state,
            actions,
            focus: cx.focus_handle(),
        }
    }

    fn button(
        &self,
        label: &'static str,
        primary: bool,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> impl gpui::IntoElement {
        let palette = cx.theme().palette;
        div()
            .id(gpui::SharedString::from(format!("remote-button-{label}")))
            .track_focus(&self.focus)
            .focus_ring(cx)
            .h(px(28.0))
            .px(px(12.0))
            .rounded(px(8.0))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(13.0))
            .line_height(px(20.0))
            .cursor_pointer()
            .when(primary, |style| {
                style
                    .bg(palette.alias_state_business_primary)
                    .text_color(palette.alias_label_on_color)
            })
            .when(!primary, |style| {
                style
                    .bg(palette.alias_bg_module_platform)
                    .text_color(palette.alias_label_primary)
                    .border(px(0.5))
                    .border_color(palette.alias_border_l2)
            })
            .hover(|style| {
                style.bg(if primary {
                    palette.alias_state_business_primary
                } else {
                    palette.alias_interactive_bg_hover
                })
            })
            .on_click(cx.listener(move |this, _, _, cx| action(this, cx)))
            .child(label)
    }

    fn notice(&self, text: &'static str, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let palette = cx.theme().palette;
        div()
            .flex()
            .gap(px(8.0))
            .p(px(12.0))
            .rounded(px(12.0))
            .border(px(0.5))
            .border_color(palette.alias_state_warn_primary)
            .bg(palette.alias_state_warn_tertiary)
            .child(
                icon("warning-outline")
                    .size(16.0)
                    .color(palette.alias_state_warn_primary),
            )
            .child(
                div()
                    .flex_1()
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .text_color(palette.alias_label_primary)
                    .child(text),
            )
    }

    fn card(&self, cx: &mut Context<Self>) -> gpui::Div {
        let palette = cx.theme().palette;
        div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .min_w_0()
            .p(px(16.0))
            .border(px(0.5))
            .border_color(palette.alias_border_l2)
            .rounded(px(20.0))
            .bg(palette.alias_bg_layer_1)
    }

    fn access_card(&self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let palette = cx.theme().palette;
        let url = self
            .state
            .deployment
            .as_ref()
            .map(|deployment| deployment.url.clone())
            .unwrap_or_default();
        self.card(cx)
            .child(
                div()
                    .text_size(px(14.0))
                    .line_height(px(22.0))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(t("addressTitle")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .h(px(28.0))
                            .flex_1()
                            .min_w_0()
                            .px(px(10.0))
                            .rounded(px(4.0))
                            .border(px(0.5))
                            .border_color(palette.alias_border_l2)
                            .flex()
                            .items_center()
                            .overflow_hidden()
                            .child(div().text_size(px(13.0)).line_height(px(20.0)).child(url)),
                    )
                    .child(
                        self.button(t("copyLink"), false, cx, |this, _| this.actions.copy_link()),
                    ),
            )
    }

    fn qr_card(&self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let palette = cx.theme().palette;
        let has_ticket =
            self.state.ticket.is_some() && self.state.phase == RemoteLoginState::Pending;
        let label = if has_ticket || self.state.phase != RemoteLoginState::None {
            t("regenerate")
        } else {
            t("generate")
        };
        let mut card =
            self.card(cx).child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .line_height(px(22.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(t("qrTitle")),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(self.button(label, true, cx, |this, _| this.actions.create()))
                            .when(self.state.ticket.is_some(), |row| {
                                row.child(self.button(t("cancel"), false, cx, |this, _| {
                                    this.actions.cancel()
                                }))
                            }),
                    ),
            );
        if has_ticket {
            let seconds = self.state.remaining_seconds;
            card = card
                .child(
                    div()
                        .size(px(240.0))
                        .mx_auto()
                        .rounded(px(8.0))
                        .bg(palette.alias_bg_module_platform)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(12.0))
                        .text_color(palette.alias_label_tertiary)
                        .child("QR"),
                )
                .child(
                    div()
                        .flex()
                        .justify_center()
                        .text_size(px(13.0))
                        .line_height(px(20.0))
                        .text_color(palette.alias_label_secondary)
                        .child(format!("Expires in {seconds}s")),
                )
                .child(self.notice(t("warning"), cx));
        }
        if self.state.phase == RemoteLoginState::Expired {
            card = card.child(self.notice(t("expired"), cx));
        }
        if matches!(
            self.state.phase,
            RemoteLoginState::Used | RemoteLoginState::Replaced
        ) {
            card = card.child(
                div()
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .text_color(palette.alias_label_secondary)
                    .child(if self.state.phase == RemoteLoginState::Used {
                        t("used")
                    } else {
                        t("replaced")
                    }),
            );
        }
        card
    }

    fn pairing_card(&self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let palette = cx.theme().palette;
        let mut card = self
            .card(cx)
            .child(
                div()
                    .text_size(px(14.0))
                    .line_height(px(22.0))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(t("pairing.title")),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .text_color(palette.alias_label_secondary)
                    .child(t("pairing.description")),
            );
        if !self.state.pairing_requests.is_empty() {
            card = card.child(self.notice(t("pairing.permission"), cx));
        }
        for request in &self.state.pairing_requests {
            let id = request.id.clone();
            let allow_id = id.clone();
            let deny_id = id.clone();
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .py(px(8.0))
                    .border_t(px(0.5))
                    .border_color(palette.alias_border_l2)
                    .child(
                        div()
                            .flex_1()
                            .child(
                                div()
                                    .flex()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .text_color(palette.alias_label_secondary)
                                            .child(t("pairing.code")),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(16.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .child(format!(
                                                "{} {}",
                                                &request.code[..4],
                                                &request.code[4..]
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .text_color(palette.alias_label_tertiary)
                                    .child(format!(
                                        "{}: {}",
                                        t("pairing.sourceIp"),
                                        request
                                            .source_ip
                                            .as_deref()
                                            .unwrap_or(t("pairing.sourceIpUnknown"))
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(self.button(t("pairing.approve"), true, cx, move |this, _| {
                                this.actions.decide(&allow_id, PairingDecision::Allow)
                            }))
                            .child(self.button(t("pairing.deny"), false, cx, move |this, _| {
                                this.actions.decide(&deny_id, PairingDecision::Deny)
                            })),
                    ),
            );
        }
        card
    }
}

impl Render for RemoteConnectionSection {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let palette = cx.theme().palette;
        let available = self
            .state
            .deployment
            .as_ref()
            .is_some_and(RemoteConnectionStatus::available);
        let mut section = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .w_full()
            .max_w(px(720.0))
            .min_w_0()
            .text_color(palette.alias_label_primary)
            .child(
                div()
                    .text_size(px(16.0))
                    .line_height(px(24.0))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(t("title")),
            )
            .child(
                div()
                    .text_size(px(14.0))
                    .line_height(px(22.0))
                    .text_color(palette.alias_label_tertiary)
                    .child(t("addressDescription")),
            )
            .child(self.access_card(cx));
        if available {
            section = section.child(self.qr_card(cx));
        }
        section.child(self.pairing_card(cx))
    }
}
