use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dsh_ui_prelude::{
    ActiveTheme, FocusRing, Locale,
    gpui::{
        self, Animation, AnimationExt, AnyElement, App, Context, Div, EventEmitter, FontWeight,
        Hsla, IntoElement, Render, SharedString, Stateful, Window, div, prelude::*, px, relative,
    },
    icon,
};

use super::{AccountNotification, Controller, Event, presentation_notices};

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
    open_account: Option<Rc<dyn Fn()>>,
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
            open_account: None,
        }
    }

    /// Install the Account-settings navigation callback invoked immediately
    /// after a non-dismiss CTA report gesture, matching `openAccount` in the source.
    pub fn on_open_account(&mut self, open_account: impl Fn() + 'static) {
        self.open_account = Some(Rc::new(open_account));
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

    /// Mirror the lifecycle/store snapshot into the GPUI card model without
    /// reordering. The async lifecycle remains the source of foreground
    /// retention, dedupe, reporting, and expiry semantics.
    pub fn sync_account_notices(
        &mut self,
        active: bool,
        notices: &[AccountNotification],
        cx: &mut Context<Self>,
    ) {
        self.controller.set_active(active);
        if active {
            self.controller
                .replace_snapshot(presentation_notices(notices), now_ms());
        }
        cx.notify();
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
        .rounded(px(4.))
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
                                    .text_color(p.alias_brand_primary_new_colorprimary_new_color)
                                    .child(notice_icon(
                                        p.alias_brand_primary_new_colorprimary_new_color.into(),
                                    )),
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
                        let open_account = self.open_account.clone();
                        let primary = action.primary;
                        let hover = if primary {
                            p.alias_button_primary_hover
                        } else {
                            p.alias_interactive_bg_hover
                        };
                        let border_color: Hsla = if primary {
                            gpui::transparent_black()
                        } else {
                            p.alias_border_l3.into()
                        };
                        let fill: Hsla = if primary {
                            p.alias_button_primary_fill.into()
                        } else {
                            gpui::transparent_black()
                        };
                        control(
                            div()
                                .id(("notice-action", index))
                                .px(px(10.))
                                .min_h(px(28.))
                                .max_w_full()
                                .gap(px(4.))
                                .justify_center()
                                .text_size(px(12.))
                                .line_height(px(18.))
                                .border(px(if primary { 0. } else { 0.5 }))
                                .border_color(border_color)
                                .bg(fill)
                                .text_color(if primary {
                                    p.alias_label_primary_foreground
                                } else {
                                    p.alias_label_primary
                                })
                                .child(action.label.clone()),
                            cx,
                        )
                        .rounded(px(8.))
                        .hover(move |button| button.bg(hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.interact(
                                &id,
                                match target {
                                    Target::Account => Event::CtaClicked,
                                    Target::Dismiss => Event::Dismissed,
                                },
                                cx,
                            );
                            if target == Target::Account {
                                if let Some(open_account) = &open_account {
                                    open_account();
                                }
                            }
                        }))
                    }),
                ))
            })
            .child(close)
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

/// The server-notice bell artwork from `AccountNotifications.tsx`, drawn in
/// `currentColor` without routing through a browser or an external image asset.
fn notice_icon(color: Hsla) -> AnyElement {
    gpui::canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let scale = bounds.size.width / px(14.);
            let at = |x: f32, y: f32| {
                gpui::point(
                    bounds.origin.x + px(x * scale),
                    bounds.origin.y + px(y * scale),
                )
            };
            let bell = |path: &mut gpui::PathBuilder| {
                path.move_to(at(3.6355, 6.93969));
                path.cubic_bezier_to(at(7.43768, 3.1375), at(3.6355, 4.8398), at(5.33779, 3.1375));
                path.cubic_bezier_to(
                    at(11.23987, 6.93968),
                    at(9.53757, 3.1375),
                    at(11.23987, 4.8398),
                );
                path.line_to(at(11.23987, 11.363));
                path.line_to(at(3.6355, 11.363));
                path.line_to(at(3.6355, 6.93969));
                path.close();
            };
            let mut fill = gpui::PathBuilder::fill();
            bell(&mut fill);
            if let Ok(fill) = fill.build() {
                window.paint_path(fill, color.opacity(0.2));
            }
            let mut outline = gpui::PathBuilder::stroke(px(0.875 * scale));
            bell(&mut outline);
            if let Ok(outline) = outline.build() {
                window.paint_path(outline, color);
            }
            let mut strokes = gpui::PathBuilder::stroke(px(0.875 * scale));
            strokes.move_to(at(1.641, 11.3645));
            strokes.line_to(at(12.36, 11.3645));
            strokes.move_to(at(5.053, 13.3095));
            strokes.line_to(at(8.9479, 13.3095));
            strokes.move_to(at(7.4375, 4.27422));
            strokes.line_to(at(7.4375, 2.701_379_12));
            if let Ok(strokes) = strokes.build() {
                window.paint_path(strokes, color);
            }
        },
    )
    .size(px(14.))
    .flex_none()
    .into_any_element()
}

fn control(button: Stateful<Div>, cx: &App) -> Stateful<Div> {
    button
        .flex()
        .items_center()
        .focusable()
        .tab_index(0)
        .focus_ring(cx)
        .cursor_pointer()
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
            window.on_next_frame(move |window, _cx| {
                // The browser waits for the task after the painted frame. A
                // second native frame is the closest GPUI boundary and never
                // reports before the first visible frame has been presented.
                if window.is_window_active() {
                    let entity = entity.clone();
                    let id = id.clone();
                    window.on_next_frame(move |window, cx| {
                        if window.is_window_active() {
                            let _ = entity
                                .update(cx, |this, cx| this.interact(&id, Event::Displayed, cx));
                        }
                    });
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
                    .h_full()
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
