use std::sync::Arc;

use dsh_prelude::{
    anyhow::Error,
    futures::{StreamExt, channel::mpsc},
};
use dsh_ui_prelude::{
    ActiveTheme, Catalog, FocusRing,
    gpui::{
        Animation, AnimationExt, App, Context, FocusHandle, FontWeight, KeyDownEvent, Pixels,
        Render, ScrollHandle, Task, Window, div, prelude::*, px,
    },
    metrics::{motion, radius},
};

use super::{Subscription, WelcomeNoticeStore, WelcomeStatus, models_copy};

/// Shell-provided overlay geometry and system motion preference.
#[derive(Clone, Copy)]
pub struct WelcomeOverlay {
    pub frame_overlay_top: Pixels,
    pub frame_chrome_top: Pixels,
    pub reduce_motion: bool,
}

/// A blocking overlay for the versioned notice. Mount above the application
/// root and keep that root inert while this view returns a visible dialog.
pub struct WelcomeNotice {
    controller: Arc<WelcomeNoticeStore>,
    complete: Option<Box<dyn FnOnce(&mut Window, &mut App)>>,
    report_unexpected: Arc<dyn Fn(Error) + Send + Sync>,
    title: FocusHandle,
    button: FocusHandle,
    previous_focus: Option<FocusHandle>,
    scroll: ScrollHandle,
    overlay: WelcomeOverlay,
    visible: bool,
    saving: bool,
    _subscription: Subscription,
    _updates: Task<()>,
}

impl WelcomeNotice {
    /// Bind one coordinator occurrence. An already-acknowledged notice completes without rendering.
    pub fn new(
        controller: Arc<WelcomeNoticeStore>,
        overlay: WelcomeOverlay,
        complete: impl FnOnce(&mut Window, &mut App) + 'static,
        report_unexpected: impl Fn(Error) + Send + Sync + 'static,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (mut tx, mut rx) = mpsc::channel(1);
        let _ = tx.try_send(());
        let sender = std::sync::Mutex::new(tx);
        let subscription = controller.subscribe(Arc::new(move || {
            let _ = sender.lock().unwrap().try_send(());
        }));
        let updates = cx.spawn_in(window, async move |view, cx| {
            while rx.next().await.is_some() {
                if cx
                    .update(|window, cx| {
                        view.update(cx, |notice, cx| {
                            notice.sync(window, cx);
                            cx.notify();
                        })
                    })
                    .ok()
                    .and_then(Result::ok)
                    .is_none()
                {
                    break;
                }
            }
        });
        if controller.snapshot().status == WelcomeStatus::Idle {
            controller.load();
        }
        Self {
            controller,
            complete: Some(Box::new(complete)),
            report_unexpected: Arc::new(report_unexpected),
            title: cx.focus_handle().tab_stop(false),
            button: cx.focus_handle(),
            previous_focus: None,
            scroll: ScrollHandle::new(),
            overlay,
            visible: false,
            saving: false,
            _subscription: subscription,
            _updates: updates,
        }
    }

    /// The shell can use this to make its background inert before rendering.
    pub fn is_visible(&self) -> bool {
        let state = self.controller.snapshot();
        self.complete.is_some()
            && !state.acknowledged
            && !matches!(state.status, WelcomeStatus::Idle | WelcomeStatus::Loading)
    }

    /// Restore the previously focused control if the shell unmounts this step.
    pub fn restore_focus(&mut self, window: &mut Window) {
        if let Some(previous) = self.previous_focus.take() {
            previous.focus(window);
        }
    }

    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let visible = self.is_visible();
        if visible && !self.visible {
            self.previous_focus = window.focused(cx);
            self.title.focus(window);
        }
        if self.visible && !visible {
            self.restore_focus(window);
        }
        self.visible = visible;
        if self.controller.snapshot().acknowledged
            && let Some(complete) = self.complete.take()
        {
            cx.defer_in(window, move |_, window, cx| complete(window, cx));
        }
    }

    fn continue_notice(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving || self.controller.snapshot().status == WelcomeStatus::Saving {
            return;
        }
        self.saving = true;
        cx.notify();
        let controller = self.controller.clone();
        let report = self.report_unexpected.clone();
        cx.spawn_in(window, async move |view, cx| {
            if let Err(error) = controller.acknowledge().await {
                report(error);
            }
            let _ = cx.update(|window, cx| {
                view.update(cx, |notice, cx| {
                    notice.saving = false;
                    notice.sync(window, cx);
                    cx.notify();
                })
            });
        })
        .detach();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let disabled = self.saving || self.controller.snapshot().status == WelcomeStatus::Saving;
        match event.keystroke.key.as_str() {
            "tab" => {
                dsh_ui_prelude::InputModality::set(cx, dsh_ui_prelude::InputModality::Keyboard);
                if !disabled {
                    if !self.button.is_focused(window) {
                        self.scroll.scroll_to_bottom();
                    }
                    self.button.focus(window);
                }
                cx.notify();
                window.prevent_default();
            }
            "enter" | "space" if !disabled && self.button.is_focused(window) => {
                self.continue_notice(window, cx);
                window.prevent_default();
            }
            "escape" => window.prevent_default(),
            "up" | "down" | "pageup" | "pagedown" | "home" | "end" => {
                let mut offset = self.scroll.offset();
                let page = (self.scroll.bounds().size.height - px(40.)).max(px(0.));
                let bottom = -self.scroll.max_offset().height;
                offset.y = match event.keystroke.key.as_str() {
                    "up" => offset.y + px(40.),
                    "down" => offset.y - px(40.),
                    "pageup" => offset.y + page,
                    "pagedown" => offset.y - page,
                    "home" => px(0.),
                    "end" => bottom,
                    _ => unreachable!(),
                }
                .clamp(bottom, px(0.));
                self.scroll.set_offset(offset);
                cx.notify();
                window.prevent_default();
            }
            _ => {}
        }
        cx.stop_propagation();
    }
}

impl Render for WelcomeNotice {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync(window, cx);
        if !self.visible {
            return div();
        }
        let theme = cx.theme();
        let p = theme.palette;
        let shadow = theme.elevation_prominent(p.alias_border_l1);
        let font = theme.typography.text_family.clone();
        let locale = cx
            .try_global::<Catalog>()
            .map_or_else(Default::default, Catalog::locale);
        let title = models_copy(locale, "welcomeTitle").unwrap_or("");
        let body = models_copy(locale, "welcomeBody").unwrap_or("");
        let continue_label = models_copy(locale, "welcomeContinue").unwrap_or("");
        let error_label = models_copy(locale, "welcomeError").unwrap_or("");
        let state = self.controller.snapshot();
        let disabled = self.saving || state.status == WelcomeStatus::Saving;
        let narrow = window.viewport_size().width <= px(560.);
        let inset = self.overlay.frame_overlay_top.max(px(24.));
        let button = div()
            .id("welcome-continue")
            .track_focus(&self.button)
            .tab_stop(!disabled)
            .min_w(px(120.))
            .when(narrow, |button| button.w_full())
            .flex()
            .items_center()
            .justify_center()
            .h(px(36.))
            .px(px(14.))
            .rounded(px(radius::MD))
            .bg(p.alias_button_primary_fill)
            .text_color(p.alias_label_primary_foreground)
            .text_size(px(14.))
            .line_height(px(22.))
            .when(disabled, |button| button.opacity(0.4).cursor_not_allowed())
            .when(!disabled, |button| {
                button
                    .cursor_pointer()
                    .hover(move |style| style.bg(p.alias_button_primary_hover))
                    .focus_ring(cx)
                    .on_click(
                        cx.listener(|notice, _, window, cx| notice.continue_notice(window, cx)),
                    )
            })
            .child(continue_label);
        let dialog = div()
            .id("welcome-notice-card")
            .relative()
            .w_full()
            .max_w(px(600.))
            .max_h_full()
            .rounded(px(radius::PANEL))
            .bg(p.alias_bg_layer_2)
            .shadow(shadow)
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .id("welcome-notice-scroll")
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .p(px(if narrow { 24. } else { 28. }))
                    .child(
                        div()
                            .id("welcome-notice-title")
                            .track_focus(&self.title)
                            .text_size(px(20.))
                            .line_height(px(28.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.alias_label_primary)
                            .child(title),
                    )
                    .child(
                        div()
                            .mt(px(8.))
                            .flex()
                            .flex_col()
                            .gap(px(12.))
                            .text_size(px(14.))
                            .line_height(px(24.))
                            .text_color(p.alias_label_secondary)
                            .children(body.split("\n\n").map(|paragraph| div().child(paragraph))),
                    )
                    .when(state.error.is_some(), |content| {
                        content.child(
                            div()
                                .mt(px(16.))
                                .text_size(px(14.))
                                .line_height(px(22.))
                                .text_color(p.alias_state_error_primary)
                                .child(error_label),
                        )
                    })
                    .child(div().flex().justify_end().mt(px(24.)).child(button)),
            );
        let mask = div()
            .absolute()
            .inset_0()
            .top(self.overlay.frame_chrome_top)
            .bg(p.alias_bg_mask_1);
        let fade = || Animation::new(motion::STANDARD).with_easing(motion::ease_in_out);
        let (mask, dialog) = if self.overlay.reduce_motion {
            (mask.into_any_element(), dialog.into_any_element())
        } else {
            (
                mask.with_animation("welcome-mask-enter", fade(), |mask, delta| {
                    mask.opacity(delta)
                })
                .into_any_element(),
                dialog
                    .with_animation("welcome-dialog-enter", fade(), |dialog, delta| {
                        dialog.opacity(delta)
                    })
                    .into_any_element(),
            )
        };
        div().absolute().inset_0().child(
            div()
                .id("welcome-notice-overlay")
                .size_full()
                .occlude()
                .font_family(font)
                .flex()
                .items_center()
                .justify_center()
                .px(px(24.))
                .py(inset)
                .on_key_down(cx.listener(Self::key_down))
                .child(mask)
                .child(dialog),
        )
    }
}
