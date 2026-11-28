use dsh_ui_prelude::FluentBuilder;
use dsh_ui_prelude::{
    ActiveTheme, Platform, div,
    gpui::{
        self, Animation, AnimationExt, AnyElement, Context, Div, FontWeight, InteractiveElement,
        IntoElement, ObjectFit, ParentElement, StatefulInteractiveElement, Styled, StyledImage,
        Window, WindowControlArea, img, svg,
    },
    icon,
    icons::{IconWeight, icon_asset_path},
    px, rgb,
};

use super::{
    account::{Treatment, column, row},
    *,
};

const ASSET: &str = "assets/ui-settings-account/";

impl AccountUi {
    /// Whether the shell must suppress inputs in the application background.
    pub fn overlay_blocks_shell(&self) -> bool {
        self.current_layer().is_some()
    }

    fn current_layer(&self) -> Option<Layer> {
        if let Some(claim) = self.claim {
            return Some(Layer::Platform(claim.generation));
        }
        if let Some(kind) = self.confirmation {
            return Some(Layer::Confirmation(kind));
        }
        if self.onboarding_visible() {
            return Some(Layer::Intro(
                self.displayed_onboarding()
                    .map_or(Step::Welcome, |state| state.step),
            ));
        }
        if self.sign_out_impact.is_some() && self.snapshot.signed_in() {
            return Some(Layer::SignOut);
        }
        if !self.snapshot.signed_in()
            && ((self.snapshot.model_onboarding && self.snapshot.identity.is_some())
                || (self.snapshot.login_visible && !self.snapshot.model_onboarding))
        {
            return Some(Layer::Login);
        }
        if self.quota.is_some() && !self.quota_is_toast() && self.snapshot.signed_in() {
            return Some(Layer::Quota);
        }
        None
    }

    /// Attach at the window root above the work area, with native titlebar widgets above it.
    pub fn render_shell_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let layer = self.current_layer();
        if layer != self.layer {
            if self.layer.is_none() {
                self.previous_focus = window.focused(cx);
            }
            self.layer = layer;
            let target = match layer {
                Some(Layer::Platform(_)) => Some("account-platform-return"),
                Some(Layer::Intro(_)) => Some("account-intro-heading"),
                Some(Layer::Login | Layer::SignOut | Layer::Quota | Layer::Confirmation(_)) => {
                    Some(
                        [
                            "account-dialog-close",
                            "account-dialog-secondary",
                            "account-dialog-primary",
                        ]
                        .into_iter()
                        .find(|id| self.dialog_enabled(id))
                        .unwrap_or("account-dialog-focus"),
                    )
                }
                None => None,
            };
            if let Some(target) = target {
                self.focus_handle(target, cx).focus(window);
            } else if let Some(previous) = self.previous_focus.take() {
                previous.focus(window);
            }
        }
        match layer {
            Some(Layer::Platform(_)) => self.render_platform(window, cx),
            Some(Layer::Intro(_)) => self.render_intro(window, cx),
            Some(Layer::Confirmation(kind)) => row()
                .absolute()
                .inset_0()
                .child(self.render_intro(window, cx))
                .child(self.render_confirmation(kind, cx))
                .into_any_element(),
            Some(Layer::Login) => self.render_login(cx),
            Some(Layer::SignOut) => {
                self.render_sign_out(self.sign_out_impact.unwrap_or(SignOutImpact::Unknown), cx)
            }
            Some(Layer::Quota) => self.render_quota(cx),
            None if self.quota_is_toast() && self.quota.is_some() => {
                let p = &cx.theme().palette;
                row()
                    .absolute()
                    .bottom(px(28.0))
                    .left(px(24.0))
                    .gap(px(8.0))
                    .px(px(16.0))
                    .py(px(12.0))
                    .max_w(px(480.0))
                    .rounded(px(12.0))
                    .bg(p.alias_bg_layer_2)
                    .shadow_md()
                    .text_size(px(14.0))
                    .text_color(p.alias_label_primary)
                    .child(icon("warning-outline").size(18.0))
                    .children(self.quota.clone())
                    .into_any_element()
            }
            None => div().into_any_element(),
        }
    }

    fn displayed_onboarding(&self) -> Option<&Onboarding> {
        if self.onboarding.visible {
            Some(&self.onboarding)
        } else {
            self.last_visible.as_ref()
        }
    }

    fn render_platform(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(claim) = self.claim else {
            return div().into_any_element();
        };
        let p = cx.theme().palette.clone();
        let platform = cx.theme().platform;
        let button = row()
            .gap(px(8.0))
            .child(icon("chevron-left-outline").size(16.0))
            .child(self.t("backToHarness"));
        let back = self
            .control(
                "account-platform-return",
                button,
                Treatment::Ghost,
                false,
                |ui, _, cx| ui.return_platform(cx),
                cx,
            )
            .h(px(28.0))
            .px(px(6.0))
            .rounded(px(8.0))
            .text_color(p.alias_label_secondary);
        let header = row()
            .h(px(48.0))
            .flex_none()
            .px(px(16.0))
            .pt(px(4.0))
            .gap(px(24.0))
            .border_b(px(0.5))
            .border_color(p.alias_border_l1)
            .when(platform == Platform::MacOs, |s| {
                s.window_control_area(WindowControlArea::Drag)
                    .child(div().w(px(60.667)).h(px(14.0)))
            })
            .child(back);
        let content = match claim.status {
            PlatformStatus::Loading => {
                spinner(24.0, p.alias_label_secondary.into(), self.reduced_motion)
            }
            PlatformStatus::Loaded => div().into_any_element(),
            PlatformStatus::Failed => {
                let retry = self
                    .control(
                        "account-platform-retry",
                        self.t("platformRetry"),
                        Treatment::Outline,
                        false,
                        |ui, _, cx| {
                            if let Some(claim) = ui.claim {
                                ui.view_platform(claim.page, claim.owner, cx);
                            }
                        },
                        cx,
                    )
                    .h(px(32.0))
                    .px(px(12.0))
                    .text_size(px(13.0));
                column()
                    .items_center()
                    .gap(px(16.0))
                    .text_size(px(14.0))
                    .line_height(px(22.0))
                    .text_color(p.alias_label_tertiary)
                    .text_center()
                    .child(self.t("platformFailed"))
                    .child(retry)
                    .into_any_element()
            }
        };
        let weak = cx.weak_entity();
        let generation = claim.generation;
        let viewport = div()
            .absolute()
            .inset_0()
            .on_children_prepainted(move |bounds, window, cx| {
                let Some(bounds) = bounds.first().copied() else {
                    return;
                };
                let weak = weak.clone();
                window.defer(cx, move |_, cx| {
                    let _ = weak.update(cx, |ui, cx| {
                        if let Some(claim) = &mut ui.claim
                            && claim.generation == generation
                            && claim.bounds != Some(bounds)
                        {
                            claim.bounds = Some(bounds);
                            cx.emit(Command::PlatformBounds { generation, bounds });
                        }
                    });
                });
            })
            .child(div().size_full());
        column()
            .id("account-platform-overlay")
            .occlude()
            .absolute()
            .inset_0()
            .bg(p.alias_bg_base)
            .when(platform == Platform::Windows, |s| s.pt(px(40.0)))
            .tab_group()
            .on_key_down(cx.listener(|ui, e: &gpui::KeyDownEvent, window, cx| {
                if e.keystroke.key != "tab" {
                    return;
                }
                cx.stop_propagation();
                let back = ui.focus_handle("account-platform-return", cx);
                if back.is_focused(window)
                    && ui
                        .claim
                        .is_some_and(|claim| claim.status == PlatformStatus::Failed)
                {
                    ui.focus_handle("account-platform-retry", cx).focus(window);
                } else {
                    back.focus(window);
                }
            }))
            .child(header)
            .child(
                row()
                    .relative()
                    .flex_1()
                    .justify_center()
                    .child(viewport)
                    .child(content),
            )
            .into_any_element()
    }

    fn render_intro(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = cx.theme().palette.clone();
        let native = cx.theme().platform;
        let w = f32::from(window.viewport_size().width);
        let h = f32::from(window.viewport_size().height);
        let inset = if w <= 1100.0 {
            40.0
        } else {
            (w * 0.08333).clamp(40.0, 120.0)
        };
        let exiting = !self.onboarding.visible
            && self.onboarding.step == Step::Done
            && self.onboarding.status == Status::Ready;
        let heading = self.focus_handle("account-intro-heading", cx);
        let mut outer = column()
            .id("account-onboarding-overlay")
            .absolute()
            .inset_0()
            .tab_group()
            .track_focus(&heading)
            .text_color(p.alias_label_primary)
            .when(!exiting, |s| s.occlude())
            .when(native != Platform::MacOs, |s| s.bg(p.alias_bg_base));
        if native == Platform::MacOs {
            outer = outer.child(
                div()
                    .absolute()
                    .inset(px(8.0))
                    .window_control_area(WindowControlArea::Drag),
            );
        }
        if self.onboarding.status == Status::Loading {
            return outer
                .items_center()
                .justify_center()
                .text_color(p.alias_label_tertiary)
                .child(self.t("onboardingLoading"))
                .into_any_element();
        }
        let Some(state) = self.displayed_onboarding().cloned() else {
            return outer.into_any_element();
        };
        let busy =
            self.onboarding.status == Status::Saving || self.confirmation.is_some() || exiting;
        let page = match state.step {
            Step::Welcome => self.render_welcome(w, h, busy, cx),
            Step::Credit => self.render_credit(w, inset, h, &state, busy, cx),
            Step::Purpose | Step::Process => self.render_choices(w, inset, h, &state, busy, cx),
            Step::Done => div(),
        };
        let mut page = div()
            .relative()
            .w_full()
            .h(px(h.max(480.0)))
            .flex_none()
            .child(page);
        if !matches!(state.step, Step::Welcome | Step::Done) {
            let button = row()
                .gap(px(20.0))
                .child(
                    svg()
                        .path(format!("{ASSET}onboarding-back.svg"))
                        .w(px(17.0))
                        .h(px(14.0))
                        .text_color(p.alias_label_tertiary),
                )
                .child(self.t("onboardingBack"));
            let back = self.control(
                "account-onboarding-back",
                button,
                Treatment::Ghost,
                busy,
                |ui, _, cx| {
                    ui.track_page("onboarding_page_click", Some("back"), cx);
                    cx.emit(Command::Onboarding(OnboardingChange::Step(
                        ui.onboarding.step.previous(),
                    )));
                },
                cx,
            );
            let skip = self.control(
                "account-onboarding-skip",
                self.t("onboardingSkip"),
                Treatment::Ghost,
                busy,
                |ui, _, cx| {
                    ui.track_page("onboarding_page_click", Some("skip"), cx);
                    ui.show_confirmation(
                        if ui.onboarding.step == Step::Credit {
                            Confirmation::CreditSkip
                        } else {
                            Confirmation::Skip
                        },
                        cx,
                    );
                },
                cx,
            );
            page = page.child(
                row()
                    .absolute()
                    .left(px(inset))
                    .right(px(inset))
                    .bottom(px((h * 0.0761).clamp(24.0, 70.0)))
                    .justify_between()
                    .text_color(p.alias_label_tertiary)
                    .font_weight(FontWeight::LIGHT)
                    .child(back.px_0().text_size(px(16.0)))
                    .child(skip.px_0().text_size(px(16.0))),
            );
        }
        if self.onboarding.settings_error {
            let retry = self.control(
                "account-onboarding-retry",
                self.t("onboardingRetry"),
                Treatment::Outline,
                busy,
                |_, _, cx| cx.emit(Command::Onboarding(OnboardingChange::Retry)),
                cx,
            );
            page = page.child(
                row()
                    .absolute()
                    .left_0()
                    .right_0()
                    .justify_center()
                    .bottom(px(12.0))
                    .gap(px(8.0))
                    .child(self.t("onboardingSaveFailed"))
                    .child(retry),
            );
        }
        let stage = div()
            .id("account-onboarding-stage")
            .relative()
            .size_full()
            .when(h <= 560.0, |s| s.overflow_y_scroll())
            .when(h > 560.0, |s| s.overflow_hidden());
        let page = if self.reduced_motion {
            page.into_any_element()
        } else {
            page.with_animation(
                ("account-onboarding-enter", state.step as usize),
                Animation::new(Duration::from_millis(100)),
                |page, progress| page.opacity(progress),
            )
            .into_any_element()
        };
        outer = outer.child(stage.child(page));
        if exiting && !self.reduced_motion {
            outer
                .with_animation(
                    "account-onboarding-exit",
                    Animation::new(Duration::from_millis(180)),
                    |outer, progress| outer.opacity(1.0 - progress),
                )
                .into_any_element()
        } else {
            outer.into_any_element()
        }
    }

    fn render_welcome(
        &mut self,
        width: f32,
        height: f32,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let x = (width * 0.41667 - 300.0).clamp(64.0, 200.0);
        let art_x = if width <= 1200.0 {
            width * 0.73333 - 267.5
        } else {
            (width * 0.41667 + 112.5).min(712.5)
        };
        let art_y = if height >= 920.0 {
            height * 0.5 - 326.855
        } else {
            (height * 0.31608 - 157.65).clamp(32.0, 133.145)
        };
        let heading = row()
            .flex_wrap()
            .gap(px(8.0))
            .child(self.t("onboardingWelcome"))
            .child(
                div()
                    .font_family("Montserrat")
                    .font_weight(FontWeight::MEDIUM)
                    .child(self.t("onboardingBrand")),
            );
        let action = self
            .control(
                "account-onboarding-start",
                self.t("onboardingStart"),
                Treatment::Primary,
                busy,
                |ui, _, cx| {
                    ui.track_page("onboarding_page_click", Some("next"), cx);
                    cx.emit(Command::Onboarding(OnboardingChange::Step(Step::Credit)));
                },
                cx,
            )
            .w(px(240.0))
            .max_w_full()
            .h(px(44.0))
            .mt(px(60.0));
        let words = self
            .hero_copy(heading, self.t("onboardingIntroduction"), cx)
            .child(action);
        div()
            .absolute()
            .inset_0()
            .child(
                div()
                    .absolute()
                    .left(px(art_x - 67.0))
                    .top(px(art_y - 40.0))
                    .w(px(1331.0))
                    .h(px(882.0))
                    .child(self.illustration("welcome", cx)),
            )
            .child(
                row()
                    .absolute()
                    .left(px(x))
                    .top_0()
                    .bottom_0()
                    .w(px(520.0_f32.min((width - 2.0 * x).max(200.0))))
                    .child(words),
            )
    }

    fn illustration(&self, name: &str, cx: &Context<Self>) -> AnyElement {
        let suffix = match (
            self.t("onboardingArtworkLocale").as_ref() == "zh",
            Self::dark(cx),
        ) {
            (true, true) => "-zh-dark",
            (true, false) => "-zh",
            (false, true) => "-dark",
            _ => "",
        };
        img(SharedString::from(format!(
            "{ASSET}onboarding-{name}{suffix}.webp"
        )))
        .size_full()
        .object_fit(ObjectFit::Contain)
        .into_any_element()
    }

    fn hero_copy(
        &self,
        heading: impl IntoElement,
        description: SharedString,
        cx: &Context<Self>,
    ) -> Div {
        let p = &cx.theme().palette;
        column()
            .w_full()
            .font_weight(FontWeight::LIGHT)
            .when(self.locale == Locale::En, |s| s.font_family("Montserrat"))
            .child(
                div()
                    .text_size(px(28.0))
                    .line_height(px(48.0))
                    .child(heading),
            )
            .child(
                div()
                    .mt(px(24.0))
                    .text_size(px(16.0))
                    .line_height(px(28.0))
                    .text_color(p.alias_label_tertiary)
                    .child(description),
            )
    }

    fn render_credit(
        &mut self,
        width: f32,
        inset: f32,
        h: f32,
        state: &Onboarding,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let funded = state.credit_funded;
        let gap = ((width - 994.0) / 3.0).clamp(32.0, 164.0);
        let button = self
            .control(
                "account-onboarding-credit-primary",
                self.t(if funded {
                    "onboardingContinue"
                } else {
                    "onboardingTopUp"
                }),
                Treatment::Primary,
                busy || (!funded && !self.native_platform),
                move |ui, _, cx| {
                    if funded {
                        ui.track_page("onboarding_page_click", Some("continue"), cx);
                        cx.emit(Command::Onboarding(OnboardingChange::Step(Step::Purpose)));
                    } else {
                        ui.track_page("onboarding_page_click", Some("charge"), cx);
                        ui.recharge(cx);
                    }
                },
                cx,
            )
            .h(px(44.0))
            .max_w(px(160.0))
            .flex_1();
        let secondary_bg = if Self::dark(cx) {
            rgb(0x48494c)
        } else {
            cx.theme().palette.static_neutral_bluish_00
        };
        let other = self
            .control(
                "account-onboarding-credit-secondary",
                self.t(if funded {
                    "onboardingFundedTopUp"
                } else {
                    "onboardingLater"
                }),
                Treatment::Outline,
                busy || (funded && !self.native_platform),
                move |ui, _, cx| {
                    if funded {
                        ui.track_page("onboarding_page_click", Some("charge"), cx);
                        ui.recharge(cx);
                    } else {
                        ui.track_page("onboarding_page_click", Some("later"), cx);
                        if matches!(&ui.snapshot.balance, Some(Query::Ready(b)) if !b.funded()) {
                            ui.show_confirmation(Confirmation::Credit, cx);
                        } else {
                            cx.emit(Command::Onboarding(OnboardingChange::Step(Step::Purpose)));
                        }
                    }
                },
                cx,
            )
            .bg(secondary_bg)
            .h(px(44.0))
            .max_w(px(160.0))
            .flex_1();
        row()
            .absolute()
            .left(px(inset))
            .right(px(inset))
            .top_0()
            .bottom(px(10.0))
            .justify_center()
            .gap(px(gap))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .max_w(px(594.0))
                    .h(px(509.0_f32.min(h - 112.0)))
                    .child(self.illustration("recharge", cx)),
            )
            .child(
                self.hero_copy(
                    self.t("onboardingCredit"),
                    self.t("onboardingCreditDescription"),
                    cx,
                )
                .max_w(px(400.0))
                .flex_1()
                .child(
                    row()
                        .mt(px(if h <= 760.0 { 32.0 } else { 60.0 }))
                        .gap(px(24.0))
                        .child(button)
                        .child(other),
                ),
            )
    }

    fn render_choices(
        &mut self,
        width: f32,
        inset: f32,
        h: f32,
        state: &Onboarding,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let purpose = state.step == Step::Purpose;
        let palette = cx.theme().palette.clone();
        let available = (width - inset * 2.0).min(if purpose { 843.0 } else { 1130.0 });
        let title = if purpose {
            row()
                .justify_center()
                .flex_wrap()
                .gap(px(8.0))
                .child(self.t("onboardingPurposePrefix"))
                .child(
                    div()
                        .font_family("Montserrat")
                        .font_weight(FontWeight::MEDIUM)
                        .child(self.t("onboardingBrand")),
                )
                .child(self.t("onboardingPurposeSuffix"))
                .into_any_element()
        } else {
            self.t("onboardingProcess").into_any_element()
        };
        let subtitle = self.t(if purpose {
            "onboardingPurposeDescription"
        } else {
            "onboardingProcessDescription"
        });
        let compact = h <= 760.0;
        let mut cards = div()
            .flex()
            .w_full()
            .gap(px(if purpose { 17.0 } else { 16.0 }));
        if purpose {
            for (choice, id, label, detail, artwork, color) in [
                (
                    Purpose::Office,
                    "account-purpose-office",
                    "onboardingOffice",
                    "onboardingOfficeDescription",
                    "office",
                    0x8b76f6,
                ),
                (
                    Purpose::Development,
                    "account-purpose-development",
                    "onboardingDevelopment",
                    "onboardingDevelopmentDescription",
                    "code",
                    0x3964fe,
                ),
            ] {
                let selected = state.purpose.is_some_and(|value| value.selected(choice));
                let indicator = row()
                    .size(px(24.0))
                    .rounded(px(6.0))
                    .border_2()
                    .justify_center()
                    .border_color(if selected {
                        palette.alias_brand_primary
                    } else {
                        palette.alias_border_l2
                    })
                    .when(selected, |s| {
                        s.bg(palette.alias_brand_primary).child(
                            icon("check-outline")
                                .size(14.0)
                                .color(palette.alias_label_primary_foreground),
                        )
                    });
                let artwork = row()
                    .justify_between()
                    .gap(px(12.0))
                    .w_full()
                    .child(self.choice_image(artwork, 40.0))
                    .child(indicator);
                let content = self.card_content(self.t(label), self.t(detail), artwork, cx);
                cards = cards.child(self.choice_card(
                    id,
                    content,
                    selected,
                    compact,
                    busy,
                    color,
                    move |ui, _, cx| {
                        cx.emit(Command::Onboarding(OnboardingChange::Purpose(
                            Purpose::toggle(ui.onboarding.purpose, choice),
                        )));
                    },
                    cx,
                ));
            }
        } else {
            for (choice, id, label, detail, artwork, color, size) in [
                (
                    Process::Compact,
                    "account-process-compact",
                    "onboardingCompact",
                    "onboardingCompactDescription",
                    "compact",
                    0x8b76f6,
                    40.0,
                ),
                (
                    Process::Standard,
                    "account-process-standard",
                    "onboardingStandard",
                    "onboardingStandardDescription",
                    "standard",
                    0x3964fe,
                    36.0,
                ),
                (
                    Process::Detailed,
                    "account-process-detailed",
                    "onboardingDetailed",
                    "onboardingDetailedDescription",
                    "detailed",
                    0x2dc8eb,
                    36.0,
                ),
            ] {
                let selected = state.process == Some(choice);
                let tab = state.process.unwrap_or(Process::Compact) == choice;
                let focus = self.focus_handle(id, cx).tab_stop(tab);
                let artwork = row()
                    .size(px(40.0))
                    .justify_center()
                    .child(self.choice_image(artwork, size));
                let content = self.card_content(self.t(label), self.t(detail), artwork, cx);
                let mut card = self.choice_card(
                    id,
                    content,
                    selected,
                    compact,
                    busy,
                    color,
                    move |_, _, cx| cx.emit(Command::Onboarding(OnboardingChange::Process(choice))),
                    cx,
                );
                if !busy {
                    card = card
                        .track_focus(&focus)
                        .tab_stop(tab)
                        .on_key_down(cx.listener(move |ui, e: &gpui::KeyDownEvent, window, cx| {
                            let direction = match e.keystroke.key.as_str() {
                                "up" | "left" => -1,
                                "down" | "right" => 1,
                                _ => return,
                            };
                            let next = choice.advance(direction);
                            let id = match next {
                                Process::Compact => "account-process-compact",
                                Process::Standard => "account-process-standard",
                                Process::Detailed => "account-process-detailed",
                            };
                            ui.focus_handle(id, cx).focus(window);
                            cx.stop_propagation();
                            cx.emit(Command::Onboarding(OnboardingChange::Process(next)));
                        }));
                }
                cards = cards.child(card);
            }
        }
        let mut content = column()
            .w(px(available))
            .items_center()
            .child(
                column()
                    .items_center()
                    .text_center()
                    .when(self.locale == Locale::En, |s| s.font_family("Montserrat"))
                    .child(
                        div()
                            .text_size(px(28.0))
                            .line_height(px(39.0))
                            .font_weight(FontWeight::LIGHT)
                            .child(title),
                    )
                    .child(
                        div()
                            .mt(px(16.0))
                            .text_size(px(16.0))
                            .line_height(px(22.0))
                            .font_weight(FontWeight::LIGHT)
                            .text_color(palette.alias_label_tertiary)
                            .child(subtitle),
                    ),
            )
            .child(div().mt(px(48.0)).w_full().child(cards));
        if if purpose {
            state.purpose.is_some()
        } else {
            state.process.is_some()
        } {
            let key = if purpose {
                "onboardingContinue"
            } else {
                "onboardingEnter"
            };
            let action = self
                .control(
                    "account-onboarding-continue",
                    self.t(key),
                    Treatment::Primary,
                    busy,
                    move |ui, _, cx| {
                        ui.track_page("onboarding_page_click", Some("next"), cx);
                        cx.emit(Command::Onboarding(
                            if purpose && ui.onboarding.purpose != Some(Purpose::Office) {
                                OnboardingChange::Step(Step::Process)
                            } else {
                                OnboardingChange::Complete
                            },
                        ));
                    },
                    cx,
                )
                .w(px(240.0))
                .max_w_full()
                .h(px(44.0));
            content = content.child(
                div()
                    .mt(px(if compact { 40.0 } else { 100.0 }))
                    .child(action),
            );
        }
        row()
            .absolute()
            .left_0()
            .right_0()
            .top(px((h * 0.5 - if compact { 180.0 } else { 188.5 }).max(0.0)))
            .justify_center()
            .child(content)
    }

    fn choice_image(&self, name: &str, size: f32) -> AnyElement {
        img(SharedString::from(format!("{ASSET}onboarding-{name}.svg")))
            .size(px(size))
            .object_fit(ObjectFit::Contain)
            .into_any_element()
    }

    fn card_content(
        &self,
        title: SharedString,
        description: SharedString,
        art: Div,
        cx: &Context<Self>,
    ) -> Div {
        let palette = &cx.theme().palette;
        column()
            .w_full()
            .when(self.locale == Locale::En, |s| s.font_family("Montserrat"))
            .child(art)
            .child(
                div()
                    .mt(px(12.0))
                    .text_size(px(20.0))
                    .line_height(px(28.0))
                    .child(title),
            )
            .child(
                div()
                    .mt(px(8.0))
                    .text_size(px(15.0))
                    .line_height(px(21.0))
                    .font_weight(FontWeight::LIGHT)
                    .text_color(palette.alias_label_tertiary)
                    .child(description),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn choice_card(
        &mut self,
        id: &'static str,
        content: Div,
        selected: bool,
        compact: bool,
        busy: bool,
        accent: u32,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let p = cx.theme().palette.clone();
        let color: gpui::Hsla = if Self::dark(cx) {
            p.static_neutral_bluish_850
        } else {
            p.static_neutral_bluish_00
        }
        .into();
        self.control(id, content, Treatment::Ghost, busy, action, cx)
            .min_w_0()
            .h_auto()
            .min_h(px(if compact { 187.0 } else { 222.0 }))
            .flex_1()
            .items_start()
            .justify_start()
            .rounded(px(32.0))
            .px(px(32.5))
            .pt(px(if compact { 24.5 } else { 48.5 }))
            .pb(px(if compact { 32.5 } else { 64.5 }))
            .bg(color.opacity(0.8))
            .shadow_md()
            .border(px(if selected { 2.0 } else { 0.5 }))
            .border_color(if selected {
                rgb(accent)
            } else {
                p.alias_border_l2
            })
            .when(!busy, |s| {
                s.hover(move |s| {
                    s.bg(color.opacity(0.8)).border_color(if selected {
                        rgb(accent)
                    } else {
                        p.alias_border_l4
                    })
                })
            })
    }

    fn show_confirmation(&mut self, kind: Confirmation, cx: &mut Context<Self>) {
        self.confirmation = Some(kind);
        self.track_popup("onboarding_popup_view", None, cx);
        cx.notify();
    }

    fn track_popup(
        &self,
        event: &'static str,
        button: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        if let Some(kind) = self.confirmation {
            cx.emit(Command::Track {
                event,
                page: if kind == Confirmation::Skip {
                    "skip_setting"
                } else {
                    "skip_charge"
                },
                button,
                selected: None,
            });
        }
    }

    fn recharge(&mut self, cx: &mut Context<Self>) {
        self.confirmation = None;
        self.view_platform(Page::TopUp, Owner::Onboarding, cx);
    }

    fn render_confirmation(&mut self, kind: Confirmation, cx: &mut Context<Self>) -> AnyElement {
        let credit = kind != Confirmation::Skip;
        let busy = self.onboarding.status == Status::Saving;
        let secondary = self.control(
            "account-dialog-secondary",
            self.t(if credit {
                "onboardingUnderstood"
            } else {
                "onboardingKeepSetting"
            }),
            Treatment::Outline,
            busy,
            move |ui, _, cx| {
                ui.track_popup(
                    "onboarding_popup_click",
                    Some(if credit { "know" } else { "setting" }),
                    cx,
                );
                ui.confirmation = None;
                match kind {
                    Confirmation::Credit => {
                        cx.emit(Command::Onboarding(OnboardingChange::Step(Step::Purpose)))
                    }
                    Confirmation::CreditSkip => {
                        cx.emit(Command::Onboarding(OnboardingChange::Skip))
                    }
                    Confirmation::Skip => {}
                }
                cx.notify();
            },
            cx,
        );
        let primary = self.control(
            "account-dialog-primary",
            self.t(if credit {
                "onboardingGoTopUp"
            } else {
                "onboardingEnter"
            }),
            Treatment::Primary,
            busy || (credit && !self.native_platform),
            move |ui, _, cx| {
                ui.track_popup(
                    "onboarding_popup_click",
                    Some(if credit { "charge" } else { "enter" }),
                    cx,
                );
                if credit {
                    ui.recharge(cx);
                } else {
                    ui.confirmation = None;
                    cx.emit(Command::Onboarding(OnboardingChange::Skip));
                    cx.notify();
                }
            },
            cx,
        );
        let title = self.t(if credit {
            "onboardingNoCreditTitle"
        } else {
            "onboardingSkipTitle"
        });
        let description = self.t(if credit {
            "onboardingNoCreditDescription"
        } else {
            "onboardingSkipDescription"
        });
        self.dialog(
            title,
            description,
            secondary,
            primary,
            false,
            |ui, cx| {
                ui.track_popup("onboarding_popup_click", Some("close"), cx);
                ui.confirmation = None;
                cx.notify();
            },
            cx,
        )
    }
}

pub(super) fn spinner(size: f32, color: gpui::Hsla, reduced_motion: bool) -> AnyElement {
    let body = svg()
        .path(icon_asset_path("loading-outline", IconWeight::Regular))
        .text_color(color)
        .size(px(size));
    if reduced_motion {
        body.into_any_element()
    } else {
        body.with_animation(
            "account-spinner",
            Animation::new(Duration::from_secs(1)).repeat(),
            |svg, progress| {
                svg.with_transformation(gpui::Transformation::rotate(gpui::Radians(
                    std::f32::consts::TAU * progress,
                )))
            },
        )
        .into_any_element()
    }
}
