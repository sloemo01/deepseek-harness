use std::time::{Duration, Instant};

use dsh_ui_prelude::gpui::{
    self, App, BoxShadow, Context, IntoElement, ParentElement, Render, Styled, Task, Window, point,
};
use dsh_ui_prelude::{ActiveTheme, Catalog, Locale, div, px, rgb};

const ENTER: Duration = Duration::from_millis(160);
const HOLD: Duration = Duration::from_secs(3);
const FADE: Duration = Duration::from_secs(1);

/// Exact locale-owned toast copy, resolved when the failure occurs.
pub const fn failure_copy(locale: Locale) -> &'static str {
    match locale {
        Locale::Zh => "拖放失败，请重试",
        Locale::En => "Drag failed. Try again.",
        Locale::Ja => "ドラッグ＆ドロップに失敗しました。もう一度お試しください。",
        Locale::Es => "Error al arrastrar. Intentar otra vez.",
        Locale::Fr => "Le glissement a échoué. Essayer à nouveau.",
        Locale::De => "Ziehen ist fehlgeschlagen. Versuchen Sie es erneut.",
        Locale::Ru => "uПеретащить не удалось. Попробуйте еще раз.",
        Locale::Pt => "Falha ao arrastar. Tente novamente.",
    }
}

/// A transient localized failure, including identity for repeated messages.
#[derive(Debug)]
pub struct FileDragFailure {
    pub text: &'static str,
    pub sequence: u64,
    shown_at: Instant,
}

/// Registration-owned shell overlay. Do not mount this under a drag source.
#[derive(Default)]
pub struct FileDragFeedback {
    failure: Option<FileDragFailure>,
    sequence: u64,
    timing: Option<Task<()>>,
    reduced_motion: bool,
}

impl FileDragFeedback {
    /// Bind a failure reporter to the shell-owned entity without retaining it.
    pub fn reporter(entity: &gpui::Entity<Self>) -> impl Fn(&mut App) + 'static {
        let entity = entity.downgrade();
        move |app| {
            let _ = entity.update(app, |feedback, cx| feedback.report_failure(cx));
        }
    }

    /// Show the latest failure using the current app locale and restart its lifetime.
    pub fn report_failure(&mut self, cx: &mut Context<Self>) {
        self.sequence += 1;
        self.failure = Some(FileDragFailure {
            text: failure_copy(cx.global::<Catalog>().locale()),
            sequence: self.sequence,
            shown_at: Instant::now(),
        });
        let sequence = self.sequence;
        let fade_start = cx.background_executor().timer(HOLD);
        let finish = cx.background_executor().timer(HOLD + FADE);
        self.timing = Some(cx.spawn(async move |entity, cx| {
            fade_start.await;
            let _ = entity.update(cx, |feedback, cx| {
                if feedback.sequence == sequence {
                    cx.notify();
                }
            });
            finish.await;
            let _ = entity.update(cx, |feedback, cx| {
                if feedback.sequence == sequence {
                    feedback.failure = None;
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    /// Clear feedback on plugin disposal.
    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.timing = None;
        self.failure = None;
        cx.notify();
    }

    /// Skip entry motion when requested by the platform; the usual fade remains.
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

impl Render for FileDragFeedback {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(failure) = &self.failure else {
            return div();
        };
        let elapsed = failure.shown_at.elapsed();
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
        let theme = cx.theme();
        let shadow = |offset, blur, alpha| BoxShadow {
            color: gpui::Hsla::from(rgb(0)).opacity(alpha),
            offset: point(px(0.0), px(offset)),
            blur_radius: px(blur),
            spread_radius: px(0.0),
        };
        div()
            .absolute()
            .top(px(40.0 + offset))
            .left(px(0.0))
            .right(px(0.0))
            .flex()
            .justify_center()
            .child(
                gpui::deferred(
                    div()
                        .max_w(
                            (window.viewport_size().width - px(48.0))
                                .max(px(0.0))
                                .min(px(640.0)),
                        )
                        .px(px(16.0))
                        .py(px(12.0))
                        .rounded(px(16.0))
                        .bg(theme.palette.alias_toast_bg)
                        .text_color(theme.palette.alias_toast_label)
                        .font_family(theme.typography.text_family.clone())
                        .text_size(px(14.0))
                        .line_height(px(22.0))
                        .shadow(vec![
                            shadow(0.0, 1.0, 0.2),
                            shadow(0.0, 4.0, 0.02),
                            shadow(12.0, 32.0, 0.08),
                        ])
                        .opacity(opacity)
                        .child(failure.text),
                )
                .with_priority(1100),
            )
    }
}
