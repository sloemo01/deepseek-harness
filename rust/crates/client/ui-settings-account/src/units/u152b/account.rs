use dsh_ui_prelude::FluentBuilder;
use dsh_ui_prelude::{
    ActiveTheme, FocusRing, Palette, div,
    gpui::{
        self, AnyElement, Context, Div, FontWeight, InteractiveElement, IntoElement, ObjectFit,
        ParentElement, Stateful, StatefulInteractiveElement, Styled, StyledImage, Window, img,
    },
    icon, px,
};

use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Treatment {
    Ghost,
    Outline,
    Primary,
    Link,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WalletRow {
    Purchased,
    Granted,
}

pub(super) fn column() -> Div {
    div().flex().flex_col().min_w_0()
}
pub(super) fn row() -> Div {
    div().flex().items_center().min_w_0()
}

fn wallet_separator(locale: Locale) -> char {
    match locale {
        Locale::De | Locale::Pt => '.',
        Locale::Fr => '\u{202f}',
        Locale::Ru => '\u{a0}',
        _ => ',',
    }
}

impl AccountUi {
    pub(super) fn control(
        &mut self,
        id: &'static str,
        content: impl IntoElement,
        treatment: Treatment,
        disabled: bool,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let palette = &cx.theme().palette;
        let mut control = row()
            .id(id)
            .justify_center()
            .gap(px(8.0))
            .flex_none()
            .h(px(36.0))
            .min_w(px(58.0))
            .px(px(14.0))
            .rounded(px(12.0))
            .text_size(px(14.0))
            .line_height(px(22.0))
            .child(content);
        let hover = palette.alias_interactive_bg_hover;
        match treatment {
            Treatment::Primary => {
                let primary_hover = palette.alias_button_primary_hover;
                control = control
                    .bg(palette.alias_button_primary_fill)
                    .text_color(palette.alias_label_primary_foreground)
                    .font_weight(FontWeight::MEDIUM);
                if !disabled {
                    control = control.hover(move |s| s.bg(primary_hover));
                }
            }
            Treatment::Outline => {
                control = control
                    .border(px(0.5))
                    .border_color(palette.alias_border_l3);
            }
            Treatment::Link => {
                control = control
                    .min_w_0()
                    .h_auto()
                    .px_0()
                    .rounded(px(4.0))
                    .underline();
            }
            Treatment::Ghost => {}
        }
        if disabled {
            return control.opacity(0.45);
        }
        if matches!(treatment, Treatment::Outline | Treatment::Ghost) {
            control = control.hover(move |s| s.bg(hover));
        }
        let focus = self.focus_handle(id, cx).tab_stop(true);
        let on_key = action.clone();
        control
            .track_focus(&focus)
            .focus_ring(cx)
            .cursor_pointer()
            .on_click(cx.listener(move |ui, _, window, cx| {
                focus.focus(window);
                action(ui, window, cx);
            }))
            .on_key_down(
                cx.listener(move |ui, event: &gpui::KeyDownEvent, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        cx.stop_propagation();
                        on_key(ui, window, cx);
                    }
                }),
            )
    }

    fn avatar(&self, size: f32, palette: &Palette, cx: &Context<Self>) -> Div {
        let fallback = icon("user-outline")
            .medium()
            .size(16.0)
            .color(palette.alias_label_tertiary);
        let picture = self
            .snapshot
            .signed_in()
            .then_some(self.snapshot.avatar.as_ref())
            .flatten();
        row()
            .size(px(size))
            .flex_none()
            .justify_center()
            .rounded_full()
            .overflow_hidden()
            .bg(palette.alias_bg_skeleton)
            .child(match picture {
                Some(picture) => img(picture.image.clone())
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .with_fallback({
                        let color = palette.alias_label_tertiary;
                        let weak = cx.weak_entity();
                        let generation = picture.generation;
                        move || {
                            let weak = weak.clone();
                            row()
                                .size_full()
                                .justify_center()
                                .on_children_prepainted(move |_, window, cx| {
                                    let weak = weak.clone();
                                    window.defer(cx, move |_, cx| {
                                        let _ = weak.update(cx, |ui, cx| {
                                            if ui.snapshot.avatar.as_ref().is_some_and(|avatar| {
                                                avatar.generation == generation
                                            }) {
                                                ui.snapshot.avatar = None;
                                                cx.emit(Command::AvatarFailed { generation });
                                                cx.notify();
                                            }
                                        });
                                    });
                                })
                                .child(icon("user-outline").medium().size(16.0).color(color))
                                .into_any_element()
                        }
                    })
                    .into_any_element(),
                None => fallback.into_any_element(),
            })
    }

    /// Sidebar contribution above the account launcher.
    pub fn render_notices(&self) -> AnyElement {
        let active = self.snapshot.signed_in()
            && !self.snapshot.model_onboarding
            && !self.onboarding_visible();
        div()
            .mx(px(2.0))
            .w_full()
            .children(self.notifications.as_ref().map(|render| render(active)))
            .into_any_element()
    }

    /// Sidebar launcher (wide account/More row or narrow icon button).
    pub fn render_menu(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let palette = cx.theme().palette.clone();
        let signed = self.snapshot.signed_in();
        let label = if signed {
            self.snapshot
                .profile
                .as_ref()
                .map(|_| {
                    self.snapshot
                        .profile()
                        .and_then(|profile| {
                            profile.name.clone().or_else(|| profile.contact.clone())
                        })
                        .unwrap_or_else(|| self.t("signedIn"))
                })
                .unwrap_or_default()
        } else {
            self.t("more")
        };
        let graphic = if signed {
            self.avatar(24.0, &palette, cx).into_any_element()
        } else {
            icon("ellipsis-outline")
                .medium()
                .size(14.0)
                .into_any_element()
        };
        let content = row()
            .gap(px(8.0))
            .child(graphic)
            .children(self.wide.then(|| div().truncate().child(label)));
        let trigger = self
            .control(
                "account-menu",
                content,
                Treatment::Ghost,
                false,
                |ui, window, cx| {
                    ui.menu_open = !ui.menu_open;
                    if ui.menu_open {
                        let target = ui.focus_handle("account-menu-settings", cx);
                        target.focus(window);
                    }
                    cx.notify();
                },
                cx,
            )
            .min_w_0()
            .px(px(if !self.wide {
                0.0
            } else if signed {
                6.0
            } else {
                9.0
            }))
            .when(self.wide, |s| {
                s.w_full()
                    .justify_start()
                    .h(px(if signed { 44.0 } else { 32.0 }))
            })
            .when(!self.wide, |s| s.size(px(36.0)));
        let mut root = column()
            .relative()
            .flex_1()
            .text_color(palette.alias_label_primary)
            .when(signed && self.wide, |s| s.mx(px(2.0)))
            .child(trigger);
        if self.menu_open {
            let mut panel = column()
                .id("account-popover")
                .occlude()
                .absolute()
                .bottom_full()
                .left_0()
                .mb(px(4.0))
                .p(px(4.0))
                .min_w(px(124.0))
                .max_w(px(280.0))
                .rounded(px(16.0))
                .border(px(0.5))
                .border_color(palette.alias_border_l2)
                .bg(palette.alias_bg_layer_2)
                .shadow_md()
                .on_mouse_down_out(cx.listener(|ui, _: &gpui::MouseDownEvent, _, cx| {
                    ui.menu_open = false;
                    cx.notify();
                }))
                .on_key_down(cx.listener(|ui, event: &gpui::KeyDownEvent, window, cx| {
                    let choices = [
                        "account-menu-settings",
                        "account-menu-contact",
                        "account-menu-session",
                    ];
                    match event.keystroke.key.as_str() {
                        "escape" | "tab" => {
                            ui.close_menu(window, cx);
                            if event.keystroke.key == "escape" {
                                cx.stop_propagation();
                            }
                        }
                        "up" | "down" | "home" | "end" => {
                            let count = if ui.pending.is_some() && ui.snapshot.signed_in() {
                                2
                            } else {
                                3
                            };
                            let current = choices
                                .iter()
                                .position(|id| {
                                    ui.handles.get(id).is_some_and(|h| h.is_focused(window))
                                })
                                .unwrap_or_default();
                            let next = match event.keystroke.key.as_str() {
                                "up" => (current + count - 1) % count,
                                "down" => (current + 1) % count,
                                "home" => 0,
                                _ => count - 1,
                            };
                            ui.focus_handle(choices[next], cx).focus(window);
                            cx.stop_propagation();
                        }
                        _ => {}
                    }
                }));
            let options = [
                (
                    "account-menu-settings",
                    "settings",
                    "settings-outline",
                    false,
                ),
                (
                    "account-menu-contact",
                    "contactUs",
                    "paper-plane-outline",
                    false,
                ),
                (
                    "account-menu-session",
                    if signed { "signOut" } else { "signIn" },
                    "user-outline",
                    signed && self.pending.is_some(),
                ),
            ];
            for (id, label, glyph, disabled) in options {
                let artwork = if label == "signOut" {
                    logout_icon(palette.alias_label_primary.into())
                } else {
                    icon(glyph).size(14.0).into_any_element()
                };
                let content = row()
                    .gap(px(8.0))
                    .w_full()
                    .child(artwork)
                    .child(div().truncate().child(self.t(label)))
                    .children(if label == "settings" {
                        self.settings_shortcut.as_ref().map(|text| {
                            div()
                                .ml_auto()
                                .px(px(4.0))
                                .text_color(palette.alias_label_tertiary)
                                .child(text.clone())
                        })
                    } else {
                        None
                    });
                panel = panel.child(
                    self.control(
                        id,
                        content,
                        Treatment::Ghost,
                        disabled,
                        move |ui, window, cx| {
                            if label == "signOut" {
                                ui.request(Pending::CheckRunning, cx);
                            } else {
                                ui.close_menu(window, cx);
                                match label {
                                    "settings" => cx.emit(Command::OpenSettings { account: false }),
                                    "contactUs" => cx.emit(Command::Contact),
                                    _ => ui.request(Pending::Start, cx),
                                }
                            }
                        },
                        cx,
                    )
                    .min_w_0()
                    .w_full()
                    .px(px(10.0))
                    .h(px(40.0))
                    .justify_start(),
                );
            }
            root = root.child(gpui::deferred(panel).with_priority(1));
        }
        if let Some(message) = self.notice {
            root = root.child(
                div()
                    .absolute()
                    .bottom_full()
                    .left_0()
                    .mb(px(8.0))
                    .rounded(px(12.0))
                    .p(px(12.0))
                    .bg(palette.alias_bg_layer_2)
                    .text_size(px(14.0))
                    .shadow_md()
                    .child(self.t(message)),
            );
        }
        root.into_any_element()
    }

    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu_open = false;
        self.focus_handle("account-menu", cx).focus(window);
        cx.notify();
    }

    /// Account section of the Settings window.
    pub fn render_section(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = cx.theme().palette.clone();
        let phase = self.snapshot.attempt().map(|a| a.phase);
        let busy = self.pending.is_some();
        let signed = self.snapshot.signed_in();
        let failed = self.failed || self.snapshot.stream_failed;
        if !signed && !phase.is_some_and(Phase::active) {
            let title = self.t("settingsSignedOutTitle");
            let description = self.t(if failed {
                "failed"
            } else {
                "settingsSignedOutDescription"
            });
            let button = self
                .control(
                    "account-section-sign-in",
                    self.t("signIn"),
                    Treatment::Primary,
                    busy || self.snapshot.identity.is_none(),
                    |ui, _, cx| ui.request(Pending::Start, cx),
                    cx,
                )
                .min_w(px(72.0));
            return column()
                .size_full()
                .justify_center()
                .items_center()
                .gap(px(20.0))
                .text_color(p.alias_label_primary)
                .child(
                    column()
                        .gap(px(4.0))
                        .text_center()
                        .child(div().text_size(px(14.0)).line_height(px(22.0)).child(title))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .line_height(px(18.0))
                                .text_color(p.alias_label_tertiary)
                                .child(description),
                        ),
                )
                .child(button)
                .into_any_element();
        }

        let name = if signed {
            self.snapshot
                .profile()
                .and_then(|profile| profile.name.clone())
                .unwrap_or_else(|| self.t("signedIn"))
        } else {
            self.t("signedOut")
        };
        let status = if failed {
            self.t("failed")
        } else if let Some(key) = phase.and_then(Phase::status_key) {
            self.t(key)
        } else if signed {
            self.snapshot
                .profile()
                .and_then(|profile| profile.contact.clone())
                .unwrap_or_else(|| {
                    self.t(if self.snapshot.profile.is_none() {
                        "loading"
                    } else {
                        "profileUnavailable"
                    })
                })
        } else {
            self.t("signInDescription")
        };
        let card = |d: Div| {
            d.px(px(16.0))
                .py(px(12.0))
                .rounded(px(20.0))
                .border(px(0.5))
                .border_color(p.alias_border_l4)
                .bg(p.alias_bg_layer_2)
        };
        let mut identity = card(row().justify_between().gap(px(16.0))).child(
            row()
                .gap(px(10.0))
                .min_h(px(44.0))
                .child(self.avatar(32.0, &p, cx))
                .child(
                    column()
                        .child(
                            div()
                                .truncate()
                                .text_size(px(14.0))
                                .font_weight(FontWeight::MEDIUM)
                                .child(name),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_color(p.alias_label_tertiary)
                                .child(status),
                        ),
                ),
        );
        if let Some(url) = self
            .snapshot
            .identity
            .as_ref()
            .filter(|i| i.signed_in)
            .map(|i| i.account_url.clone())
        {
            let label = row()
                .gap(px(2.0))
                .child(self.t("accountInfo"))
                .child(icon("right-up-outline").size(12.0));
            identity = identity.child(
                self.control(
                    "account-information",
                    label,
                    Treatment::Ghost,
                    false,
                    move |_, _, cx| {
                        cx.emit(Command::OpenExternal(url.clone()));
                    },
                    cx,
                )
                .px_0()
                .text_size(px(13.0)),
            );
        }
        let mut section = column()
            .gap(px(16.0))
            .py(px(8.0))
            .w_full()
            .text_color(p.alias_label_primary)
            .text_size(px(13.0))
            .line_height(px(22.0))
            .child(identity);
        if let Some(phase) = phase.filter(|phase| phase.active()) {
            let mut actions = row().justify_end().gap(px(10.0));
            if let Some(url) = self
                .snapshot
                .attempt()
                .and_then(|attempt| attempt.authorize_url.clone())
            {
                actions = actions.child(self.control(
                    "account-section-browser",
                    self.t("open"),
                    Treatment::Outline,
                    false,
                    move |_, _, cx| {
                        cx.emit(Command::OpenAuthorization {
                            dark: Self::dark(cx),
                            url: url.clone(),
                        });
                    },
                    cx,
                ));
            }
            section = section.child(actions.child(self.control(
                "account-section-cancel",
                self.t("cancel"),
                Treatment::Outline,
                busy || phase == Phase::Committing,
                |ui, _, cx| ui.request(Pending::Cancel, cx),
                cx,
            )));
        }
        let purchases = self.render_wallet(WalletRow::Purchased, &p, cx);
        let mut balance = card(column().gap(px(8.0))).child(purchases);
        let divider = || div().w_full().h(px(0.5)).bg(p.alias_border_l2);
        if signed
            && !matches!(&self.snapshot.balance, Some(Query::Ready(wallets)) if !wallets.granted.iter().any(Wallet::positive))
        {
            balance =
                balance
                    .child(divider())
                    .child(self.render_wallet(WalletRow::Granted, &p, cx));
        }
        let usage = self.platform_button(
            "account-usage",
            Page::Usage,
            "usage",
            Treatment::Outline,
            cx,
        );
        let top_up = self.platform_button(
            "account-top-up",
            Page::TopUp,
            "topUp",
            Treatment::Primary,
            cx,
        );
        balance = balance.child(divider()).child(
            row()
                .min_h(px(40.0))
                .py(px(6.0))
                .justify_between()
                .child(
                    div()
                        .text_color(p.alias_label_tertiary)
                        .child(self.t("more")),
                )
                .child(
                    row()
                        .flex_wrap()
                        .justify_end()
                        .gap(px(10.0))
                        .child(usage)
                        .child(top_up),
                ),
        );
        section.child(balance).into_any_element()
    }

    fn platform_button(
        &mut self,
        id: &'static str,
        page: Page,
        label: &'static str,
        treatment: Treatment,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = cx.theme().palette.clone();
        self.control(
            id,
            self.t(label),
            treatment,
            self.snapshot.identity.is_none(),
            move |ui, _, cx| {
                if ui.native_platform && ui.snapshot.signed_in() {
                    ui.view_platform(page, Owner::Settings, cx);
                } else if let Some(identity) = &ui.snapshot.identity {
                    cx.emit(Command::OpenExternal(match page {
                        Page::Usage => identity.usage_url.clone(),
                        Page::TopUp => identity.top_up_url.clone(),
                    }));
                }
            },
            cx,
        )
        .when(treatment == Treatment::Link, |s| {
            s.text_size(px(13.0))
                .text_color(p.alias_label_tertiary)
                .hover(move |s| s.text_color(p.alias_label_primary))
        })
    }

    fn render_wallet(&mut self, kind: WalletRow, p: &Palette, cx: &mut Context<Self>) -> Div {
        let label = self.t(if kind == WalletRow::Purchased {
            "balance"
        } else {
            "bonusBalance"
        });
        let text = |text| {
            div()
                .text_color(p.alias_label_tertiary)
                .child(text)
                .into_any_element()
        };
        let value = if !self.snapshot.signed_in() {
            text(self.t("balanceSignedOut"))
        } else if let Some(state) = &self.snapshot.balance {
            let amounts = match state {
                Query::Ready(wallets) => match kind {
                    WalletRow::Purchased => wallets.purchased.iter().collect::<Vec<_>>(),
                    WalletRow::Granted => wallets.granted.iter().filter(|w| w.positive()).collect(),
                },
                Query::Failed => Vec::new(),
            };
            if amounts.is_empty() {
                self.platform_button(
                    if kind == WalletRow::Purchased {
                        "account-wallet-usage"
                    } else {
                        "account-bonus-usage"
                    },
                    Page::Usage,
                    "balanceUnavailable",
                    Treatment::Link,
                    cx,
                )
                .into_any_element()
            } else {
                row()
                    .justify_end()
                    .flex_wrap()
                    .text_size(px(18.0))
                    .line_height(px(28.0))
                    .font_weight(FontWeight(510.0))
                    .children(amounts.into_iter().enumerate().map(|(idx, wallet)| {
                        let amount = wallet.display(wallet_separator(self.locale));
                        div().child(if idx == 0 {
                            amount
                        } else {
                            format!(" + {amount}")
                        })
                    }))
                    .into_any_element()
            }
        } else {
            text(self.t("loading"))
        };
        row()
            .min_h(px(40.0))
            .py(px(6.0))
            .justify_between()
            .gap(px(16.0))
            .child(label)
            .child(value)
    }

    pub(super) fn close_login(&mut self, cx: &mut Context<Self>) {
        self.snapshot.login_visible = false;
        cx.emit(Command::SetLoginVisible(false));
        if self.snapshot.model_onboarding {
            cx.emit(Command::CompleteModelOnboarding);
        }
        cx.notify();
    }

    fn dismiss_login(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_some()
            || self
                .snapshot
                .attempt()
                .is_some_and(|a| a.phase == Phase::Committing)
        {
            return;
        }
        if self.snapshot.attempt().is_some_and(|a| a.phase.active()) {
            self.request(Pending::CancelThenClose, cx);
        } else {
            self.close_login(cx);
        }
    }

    pub(super) fn render_login(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let attempt = self.snapshot.attempt().cloned();
        let phase = attempt.as_ref().map(|a| a.phase);
        let busy = self.pending.is_some();
        let committing = phase == Some(Phase::Committing);
        let expired = phase == Some(Phase::Expired);
        let active = busy || phase.is_some_and(Phase::active);
        let local_failure =
            self.failed || self.snapshot.login_failed || self.snapshot.stream_failed;
        let error = local_failure || phase == Some(Phase::Failed);
        let waiting = active && !error;
        let title = self.t(if error {
            "failureTitle"
        } else if active {
            "browserTitle"
        } else if expired {
            "timeoutTitle"
        } else {
            "loginTitle"
        });
        let description = if waiting {
            let copy_details =
                attempt.and_then(|attempt| attempt.authorize_url.map(|url| (attempt.id, url)));
            let link = self.control(
                "account-login-copy",
                self.t(self.copy_feedback.unwrap_or("copyLink")),
                Treatment::Link,
                copy_details.is_none(),
                move |_, _, cx| {
                    if let Some((attempt, url)) = &copy_details {
                        cx.emit(Command::CopyAuthorization {
                            attempt: attempt.clone(),
                            url: url.clone(),
                            dark: Self::dark(cx),
                        });
                    }
                },
                cx,
            );
            row()
                .flex_wrap()
                .child(self.t("browserPrompt"))
                .child(link)
                .child(self.t("browserDescription"))
                .into_any_element()
        } else {
            div()
                .child(self.t(if error {
                    if !local_failure && attempt.is_some_and(|a| a.no_response) {
                        "noResponse"
                    } else {
                        "failed"
                    }
                } else if expired {
                    "timeoutDescription"
                } else {
                    "loginDescription"
                }))
                .into_any_element()
        };
        let side = self
            .control(
                "account-dialog-secondary",
                self.t(if active { "cancel" } else { "addApiKey" }),
                Treatment::Outline,
                committing || busy,
                move |ui, _, cx| {
                    if active {
                        ui.dismiss_login(cx);
                    } else {
                        ui.snapshot.login_visible = false;
                        cx.emit(Command::SetLoginVisible(false));
                        cx.emit(Command::UseApiKey {
                            model_onboarding: ui.snapshot.model_onboarding,
                        });
                        cx.notify();
                    }
                },
                cx,
            )
            .min_w(px(72.0));
        let primary = if waiting {
            super::onboarding::spinner(
                16.0,
                cx.theme().palette.alias_label_primary_foreground.into(),
                self.reduced_motion,
            )
        } else {
            self.t(if error || expired { "retry" } else { "signIn" })
                .into_any_element()
        };
        let primary = self
            .control(
                "account-dialog-primary",
                primary,
                Treatment::Primary,
                busy || committing || waiting || self.snapshot.identity.is_none(),
                move |ui, _, cx| {
                    ui.request(
                        if active {
                            Pending::CancelThenStart
                        } else {
                            Pending::Start
                        },
                        cx,
                    );
                },
                cx,
            )
            .min_w(px(72.0));
        self.dialog(
            title,
            description,
            side,
            primary,
            busy || committing,
            Self::dismiss_login,
            cx,
        )
    }

    pub(super) fn render_sign_out(
        &mut self,
        impact: SignOutImpact,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = self.pending.is_some();
        let cancel = self
            .control(
                "account-dialog-secondary",
                self.t("cancel"),
                Treatment::Outline,
                busy,
                |ui, _, cx| ui.dismiss_sign_out(cx),
                cx,
            )
            .min_w(px(72.0));
        let confirm = self
            .control(
                "account-dialog-primary",
                self.t("signOut"),
                Treatment::Primary,
                busy,
                |ui, _, cx| ui.request(Pending::SignOut, cx),
                cx,
            )
            .min_w(px(72.0));
        let text = column()
            .gap(px(8.0))
            .child(self.t(impact.description()))
            .children(self.failed.then(|| self.t("failed")));
        self.dialog(
            self.t("signOut"),
            text,
            cancel,
            confirm,
            busy,
            Self::dismiss_sign_out,
            cx,
        )
    }

    fn dismiss_sign_out(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_none() {
            self.sign_out_impact = None;
            cx.notify();
        }
    }

    pub(super) fn render_quota(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let cancel = self.control(
            "account-dialog-secondary",
            self.t("cancel"),
            Treatment::Outline,
            false,
            |ui, _, cx| {
                ui.dismiss_quota(cx);
                cx.notify();
            },
            cx,
        );
        let top_up = self.control(
            "account-dialog-primary",
            self.t("quotaTopUp"),
            Treatment::Primary,
            false,
            |ui, _, cx| {
                if !ui.holding_quota {
                    ui.holding_quota = true;
                    cx.emit(Command::HoldQuota);
                }
                ui.view_platform(Page::TopUp, Owner::Quota, cx);
            },
            cx,
        );
        self.dialog(
            self.t("quotaTitle"),
            self.t("quotaDescription"),
            cancel,
            top_up,
            false,
            |ui, cx| {
                ui.dismiss_quota(cx);
                cx.notify();
            },
            cx,
        )
    }

    pub(super) fn dialog(
        &mut self,
        title: SharedString,
        description: impl IntoElement,
        secondary: impl IntoElement,
        primary: impl IntoElement,
        blocked: bool,
        dismiss: fn(&mut Self, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = cx.theme().palette.clone();
        let close = self
            .control(
                "account-dialog-close",
                icon("close-outline").size(14.0),
                Treatment::Ghost,
                blocked,
                move |ui, _, cx| dismiss(ui, cx),
                cx,
            )
            .min_w_0()
            .size(px(28.0))
            .px_0()
            .rounded(px(8.0));
        let panel = column()
            .id("account-dialog-panel")
            .occlude()
            .w(px(380.0))
            .max_w_full()
            .rounded(px(20.0))
            .bg(p.alias_bg_layer_2)
            .border(px(0.5))
            .border_color(p.alias_border_inverted)
            .shadow_lg()
            .child(
                row()
                    .justify_between()
                    .gap(px(8.0))
                    .px(px(24.0))
                    .pt(px(22.0))
                    .pb(px(12.0))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(px(16.0))
                            .line_height(px(24.0))
                            .child(title),
                    )
                    .child(close),
            )
            .child(
                div()
                    .px(px(24.0))
                    .text_size(px(14.0))
                    .line_height(px(22.0))
                    .child(description),
            )
            .child(
                row()
                    .justify_end()
                    .px(px(24.0))
                    .pt(px(20.0))
                    .pb(px(24.0))
                    .gap(px(8.0))
                    .child(secondary)
                    .child(primary),
            );
        row()
            .id("account-dialog-mask")
            .occlude()
            .absolute()
            .inset_0()
            .justify_center()
            .p(px(24.0))
            .bg(p.alias_bg_mask_1)
            .text_color(p.alias_label_primary)
            .tab_group()
            .track_focus(&self.focus_handle("account-dialog-focus", cx))
            .on_mouse_down_out(|_, _, _| {})
            .on_key_down(cx.listener(move |ui, e: &gpui::KeyDownEvent, window, cx| {
                match e.keystroke.key.as_str() {
                    "escape" => {
                        cx.stop_propagation();
                        dismiss(ui, cx);
                    }
                    "tab" => {
                        cx.stop_propagation();
                        let ids = [
                            "account-dialog-close",
                            "account-login-copy",
                            "account-dialog-secondary",
                            "account-dialog-primary",
                        ];
                        let choices: Vec<_> =
                            ids.into_iter().filter(|id| ui.dialog_enabled(id)).collect();
                        if choices.is_empty() {
                            return;
                        }
                        let current = choices.iter().position(|id| {
                            ui.handles.get(id).is_some_and(|f| f.is_focused(window))
                        });
                        let backward = e.keystroke.modifiers.shift;
                        let next = match (current, backward) {
                            (Some(i), true) => (i + choices.len() - 1) % choices.len(),
                            (Some(i), false) => (i + 1) % choices.len(),
                            (None, true) => choices.len() - 1,
                            (None, false) => 0,
                        };
                        ui.focus_handle(choices[next], cx).focus(window);
                    }
                    _ => {}
                }
            }))
            .child(panel.on_mouse_down_out(
                cx.listener(move |ui, _: &gpui::MouseDownEvent, _, cx| dismiss(ui, cx)),
            ))
            .into_any_element()
    }

    pub(super) fn dialog_enabled(&self, id: &str) -> bool {
        let busy = self.pending.is_some();
        match self.layer {
            Some(Layer::Login) => {
                let phase = self.snapshot.attempt().map(|a| a.phase);
                let active = phase.is_some_and(Phase::active);
                let failure = self.failed
                    || self.snapshot.login_failed
                    || self.snapshot.stream_failed
                    || phase == Some(Phase::Failed);
                match id {
                    "account-login-copy" => {
                        active
                            && !failure
                            && self
                                .snapshot
                                .attempt()
                                .is_some_and(|a| a.authorize_url.is_some())
                    }
                    "account-dialog-primary" => {
                        !busy
                            && (!active || failure)
                            && phase != Some(Phase::Committing)
                            && self.snapshot.identity.is_some()
                    }
                    _ => !busy && phase != Some(Phase::Committing),
                }
            }
            Some(Layer::SignOut) => !busy && id != "account-login-copy",
            Some(Layer::Confirmation(kind)) => {
                id != "account-login-copy"
                    && (id == "account-dialog-close" || self.onboarding.status != Status::Saving)
                    && (id != "account-dialog-primary"
                        || kind == Confirmation::Skip
                        || self.native_platform)
            }
            _ => id != "account-login-copy",
        }
    }
}

fn logout_icon(color: gpui::Hsla) -> AnyElement {
    gpui::canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let s = 14.0 / 17.0;
            let at = |x: f32, y: f32| {
                gpui::point(
                    bounds.origin.x + px((x + 0.5) * s),
                    bounds.origin.y + px((y + 0.5) * s),
                )
            };
            let mut path = gpui::PathBuilder::stroke(px(1.0));
            path.move_to(at(5.5, 1.5));
            path.line_to(at(3.0, 1.5));
            path.cubic_bezier_to(at(1.5, 3.0), at(2.17, 1.5), at(1.5, 2.17));
            path.line_to(at(1.5, 13.0));
            path.cubic_bezier_to(at(3.0, 14.5), at(1.5, 13.83), at(2.17, 14.5));
            path.line_to(at(5.5, 14.5));
            path.move_to(at(5.0, 8.0));
            path.line_to(at(14.5, 8.0));
            path.move_to(at(10.5, 4.0));
            path.line_to(at(14.5, 8.0));
            path.line_to(at(10.5, 12.0));
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .size(px(14.0))
    .flex_none()
    .into_any_element()
}
