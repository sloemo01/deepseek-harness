//! Native transient feedback (`Toast`) used by the context-menu overlay.

use std::time::{Duration, Instant};

use dsh_ui_prelude::{
    ActiveTheme, div,
    gpui::{
        self, BoxShadow, Context, EventEmitter, IntoElement, Render, Task, Window, point,
        prelude::*,
    },
    icon, px, rgb,
};

use super::store::{Notice, TOAST_FADE_MS, TOAST_HOLD_MS};

const ENTER: Duration = Duration::from_millis(160);
const HOLD: Duration = Duration::from_millis(TOAST_HOLD_MS);
const FADE: Duration = Duration::from_millis(TOAST_FADE_MS);

/// The toast completed its fade and must be unmounted or cleared by the owner.
pub struct ToastDone;

struct Shown {
    notice: Notice,
    sequence: u64,
    shown_at: Instant,
}

/// Shell-owned transient top-center banner. The surface itself carries no
/// interactive element; only the inline action is clickable, matching the
/// pointer-through web toast.
#[derive(Default)]
pub struct ContextMenuToast {
    shown: Option<Shown>,
    sequence: u64,
    timing: Option<Task<()>>,
    reduced_motion: bool,
}

impl EventEmitter<ToastDone> for ContextMenuToast {}

impl ContextMenuToast {
    /// Show a notice, restarting the lifetime when its identity changes.
    pub fn show(&mut self, notice: Notice, cx: &mut Context<Self>) {
        self.sequence += 1;
        let sequence = self.sequence;
        self.shown = Some(Shown {
            notice,
            sequence,
            shown_at: Instant::now(),
        });
        let fade_start = cx.background_executor().timer(HOLD);
        let finish = cx.background_executor().timer(HOLD + FADE);
        self.timing = Some(cx.spawn(async move |entity, cx| {
            fade_start.await;
            let _ = entity.update(cx, |toast, cx| {
                if toast.sequence == sequence {
                    cx.notify();
                }
            });
            finish.await;
            let _ = entity.update(cx, |toast, cx| {
                if toast.sequence == sequence {
                    toast.shown = None;
                    cx.emit(ToastDone);
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.timing = None;
        self.shown = None;
        cx.notify();
    }

    /// Skip entry motion when the platform requests reduced motion; the timed fade remains.
    pub fn set_reduced_motion(&mut self, value: bool, cx: &mut Context<Self>) {
        self.reduced_motion = value;
        cx.notify();
    }
}

fn cubic_progress(progress: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    let sample = |t: f32, a: f32, b: f32| {
        let u = 1.0 - t;
        3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
    };
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..16 {
        let t = (low + high) / 2.0;
        if sample(t, x1, x2) < progress {
            low = t;
        } else {
            high = t;
        }
    }
    sample((low + high) / 2.0, y1, y2)
}

impl Render for ContextMenuToast {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(shown) = &self.shown else {
            return div();
        };
        let elapsed = shown.shown_at.elapsed();
        if elapsed >= HOLD + FADE {
            return div();
        }
        let (opacity, offset) = if !self.reduced_motion && elapsed < ENTER {
            let opacity = cubic_progress(
                elapsed.as_secs_f32() / ENTER.as_secs_f32(),
                0.0,
                0.0,
                0.58,
                1.0,
            );
            window.request_animation_frame();
            (opacity, -6.0 * (1.0 - opacity))
        } else if elapsed >= HOLD {
            let fade = cubic_progress(
                (elapsed - HOLD).as_secs_f32() / FADE.as_secs_f32(),
                0.25,
                0.1,
                0.25,
                1.0,
            );
            window.request_animation_frame();
            (1.0 - fade, 0.0)
        } else {
            (1.0, 0.0)
        };
        let p = cx.theme().palette;
        let shadow = |offset, blur, alpha| BoxShadow {
            color: gpui::Hsla::from(rgb(0)).opacity(alpha),
            offset: point(px(0.0), px(offset)),
            blur_radius: px(blur),
            spread_radius: px(0.0),
        };
        let notice = shown.notice.clone();
        div()
            .absolute()
            .top(px(40.0 + offset))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                gpui::deferred(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .max_w(
                            (window.viewport_size().width - px(48.0))
                                .max(px(0.0))
                                .min(px(640.0)),
                        )
                        .px(px(16.0))
                        .py(px(12.0))
                        .rounded(px(16.0))
                        .bg(p.alias_toast_bg)
                        .text_color(p.alias_toast_label)
                        .text_size(px(14.0))
                        .line_height(px(22.0))
                        .shadow(vec![
                            shadow(0.0, 1.0, 0.2),
                            shadow(0.0, 4.0, 0.02),
                            shadow(12.0, 32.0, 0.08),
                        ])
                        .opacity(opacity)
                        .when(notice.success, |toast| {
                            toast.child(
                                icon("check-circle-outline")
                                    .size(16.0)
                                    .color(p.alias_state_success_primary),
                            )
                        })
                        .child(div().min_w_0().child(notice.text.clone()).children(
                            notice.action.map(|action| {
                                div()
                                    .id(("context-menu-toast-action", shown.sequence as usize))
                                    .flex()
                                    .mx(px(3.0))
                                    .cursor_pointer()
                                    .text_color(p.alias_toast_action)
                                    .hover(|style| style.opacity(0.8))
                                    .on_click(move |_, _, _| (action.on_click)())
                                    .child(action.label)
                            }),
                        )),
                )
                .with_priority(1100),
            )
    }
}
