use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dsh_ui_prelude::{
    ActiveTheme, FocusRing, Locale,
    gpui::{
        Animation, AnimationExt, App, Context, Div, EventEmitter, FontWeight, IntoElement, Render,
        SharedString, Stateful, Window, div, prelude::*, px, relative,
    },
    icon,
};

use super::{Controller, Event};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Account,
    Dismiss,
}

#[derive(Clone)]
pub struct CardAction {
    pub label: SharedString,
    pub primary: bool,
    pub target: Target,
}

#[derive(Clone)]
pub struct CardCopy {
    pub title: SharedString,
    pub body: SharedString,
    pub actions: Vec<CardAction>,
}

pub struct Interaction {
    pub id: String,
    pub event: Event,
}

pub struct NoticeStack {
    controller: Controller<CardCopy>,
    locale: Locale,
    visible: bool,
    reduce_motion: bool,
    promoted: Option<String>,
}

impl EventEmitter<Interaction> for NoticeStack {}

impl NoticeStack {
    pub fn new(controller: Controller<CardCopy>, locale: Locale) -> Self {
        Self {
            controller,
            locale,
            visible: false,
            reduce_motion: false,
            promoted: None,
        }
    }

    pub fn update_controller<T>(
        &mut self,
        update: impl FnOnce(&mut Controller<CardCopy>) -> T,
        cx: &mut Context<Self>,
    ) -> T {
        let outcome = update(&mut self.controller);
        cx.notify();
        outcome
    }

    pub fn presentation(
        &mut self,
        locale: Locale,
        visible: bool,
        reduce_motion: bool,
        cx: &mut Context<Self>,
    ) {
        self.locale = locale;
        self.visible = visible;
        self.reduce_motion = reduce_motion;
        if !visible || reduce_motion {
            self.promoted = None;
        }
        cx.notify();
    }

    fn interact(&mut self, id: &str, event: Event, cx: &mut Context<Self>) {
        if !self.visible {
            return;
        }
        let Some(event) = self.controller.interact(id, event, now_ms()) else {
            return;
        };
        if event == Event::Dismissed {
            self.promoted = self
                .controller
                .notices()
                .first()
                .map(|notice| notice.id.clone());
        }
        let update = event != Event::Displayed;
        cx.emit(Interaction {
            id: id.to_owned(),
            event,
        });
        if update {
            cx.notify();
        }
    }

    fn card(&self, id: &str, copy: &CardCopy, window: &Window, cx: &Context<Self>) -> Div {
        let p = cx.theme().palette;
        let id_for_close = id.to_owned();
        let close = control(
            div()
                .id("notice-close")
                .absolute()
                .top(px(6.))
                .right(px(6.))
                .size(px(18.))
                .text_color(p.alias_label_caption)
                .justify_center()
                .child(icon("close-outline").size(10.)),
            cx,
        )
        .tooltip({
            let label = CloseLabel(self.locale);
            move |_, cx| cx.new(|_| label).into()
        })
        .on_click(
            cx.listener(move |this, _, _, cx| this.interact(&id_for_close, Event::Dismissed, cx)),
        );
        div()
            .relative()
            .w_full()
            .p(px(20.))
            .rounded(px(16.))
            .shadow(cx.theme().elevation_panel(p.alias_border_l2))
            .bg(p.specific_input_major)
            .text_color(p.alias_label_secondary)
            .text_size(px(14.))
            .line_height(px(22.))
            .child(
                div()
                    .id("notice-copy")
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .max_h(window.viewport_size().height * 0.4)
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex()
                            .gap(px(2.))
                            .line_height(px(20.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(
                                div()
                                    .flex_none()
                                    .mt(px(1.))
                                    .text_color(p.alias_brand_primary)
                                    .child(icon("alarm-clock-outline").size(14.)),
                            )
                            .child(div().min_w_0().child(copy.title.clone())),
                    )
                    .child(div().child(copy.body.clone())),
            )
            .when(!copy.actions.is_empty(), |card| {
                card.child(div().flex().flex_wrap().gap(px(8.)).mt(px(12.)).children(
                    copy.actions.iter().enumerate().map(|(index, action)| {
                        let target = action.target;
                        let id = id.to_owned();
                        control(
                            div()
                                .id(("notice-action", index))
                                .px(px(10.))
                                .py(px(3.))
                                .min_h(px(28.))
                                .max_w_full()
                                .border_1()
                                .border_color(if action.primary {
                                    p.alias_button_primary_fill
                                } else {
                                    p.alias_border_l2
                                })
                                .when(action.primary, |button| {
                                    button.bg(p.alias_button_primary_fill)
                                })
                                .text_color(if action.primary {
                                    p.alias_label_on_color
                                } else {
                                    p.alias_label_primary
                                })
                                .child(action.label.clone()),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.interact(
                                &id,
                                match target {
                                    Target::Account => Event::CtaClicked,
                                    Target::Dismiss => Event::Dismissed,
                                },
                                cx,
                            )
                        }))
                    }),
                ))
            })
            .child(close)
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

fn control(button: Stateful<Div>, cx: &App) -> Stateful<Div> {
    button
        .flex()
        .items_center()
        .rounded(px(8.))
        .focusable()
        .tab_index(0)
        .focus_ring_inset(cx)
        .cursor_pointer()
        .hover(|button| button.opacity(0.85))
        .active(|button| button.opacity(0.72))
}

#[derive(Clone, Copy)]
struct CloseLabel(Locale);

impl Render for CloseLabel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let label = match self.0 {
            Locale::En => "Close",
            Locale::Zh => "关闭",
            Locale::Ja => "閉じる",
            Locale::Es => "Cerrar",
            Locale::Fr => "Fermer",
            Locale::De => "Schließen",
            Locale::Ru => "Закрыть",
            Locale::Pt => "Fechar",
        };
        let p = cx.theme().palette;
        div()
            .rounded(px(8.))
            .px(px(8.))
            .py(px(4.))
            .text_size(px(12.))
            .bg(p.alias_tooltip_bg)
            .text_color(p.alias_tooltip_label)
            .child(label)
    }
}

fn layer(depth: usize) -> (f32, f32) {
    (-4. * depth as f32, (252_f32 / 260.).powf(depth as f32))
}

impl Render for NoticeStack {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = now_ms();
        let mut notices = self
            .controller
            .notices()
            .iter()
            .filter(|notice| notice.live(now));
        let Some(front) = notices.next().filter(|_| self.visible) else {
            return div();
        };
        let id = front.id.clone();
        if window.is_window_active() {
            let entity = cx.weak_entity();
            let id = id.clone();
            window.on_next_frame(move |window, cx| {
                if window.is_window_active() {
                    let _ = entity.update(cx, |this, cx| this.interact(&id, Event::Displayed, cx));
                }
            });
        }
        let p = cx.theme().palette;
        let depth = notices.count();
        let card = self.card(&id, &front.copy, window, cx);
        let front = if !self.reduce_motion && self.promoted.as_deref() == Some(&id) {
            let (top, width) = layer(1);
            card.with_animation(
                SharedString::from(id),
                Animation::new(Duration::from_millis(250)).with_easing(|t| 1. - (1. - t).powi(3)),
                move |card, t| {
                    card.top(px(top * (1. - t)))
                        .w(relative(width + (1. - width) * t))
                },
            )
            .into_any_element()
        } else {
            card.into_any_element()
        };
        div()
            .relative()
            .w_full()
            .max_w(px(280.))
            .flex()
            .justify_center()
            .children((1..=depth).rev().map(|depth| {
                let (top, width) = layer(depth);
                div()
                    .absolute()
                    .top(px(top))
                    .bottom_0()
                    .w(relative(width))
                    .left(relative((1. - width) / 2.))
                    .rounded(px(16.))
                    .bg(p.specific_input_major)
                    .shadow(cx.theme().elevation_panel(p.alias_border_l2))
            }))
            .child(front)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deeper_layers_narrow_and_rise() {
        assert_eq!(layer(0), (0., 1.));
        assert_eq!(layer(2).0, -8.);
        assert!(layer(2).1 < layer(1).1);
    }
}
