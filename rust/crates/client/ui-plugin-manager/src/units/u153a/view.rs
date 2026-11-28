//! Native notices and bundle document chrome for the Plugins page.

use std::{
    cell::RefCell,
    f32::consts::TAU,
    rc::Rc,
    time::{Duration, Instant},
};

use dsh_ui_prelude::{
    ActiveTheme, FocusRing, Locale, Localize,
    gpui::{
        AnyElement, App, BoxShadow, Div, ElementId, FocusHandle, Hsla, PathBuilder, ScrollHandle,
        SharedString, Task, Window, canvas, deferred, div, http_client::Url, point, prelude::*, px,
        relative, rgba,
    },
    icon,
    metrics::radius,
};

use super::{
    detail::{BundleDetail, BundleDetailReads, DetailKey, DetailState},
    locale::lookup,
};

pub type Action = Rc<dyn Fn(&mut Window, &mut App)>;
pub type DismissNotice = Rc<dyn Fn(u64, &mut Window, &mut App)>;

fn copy(locale: Locale, key: &str) -> SharedString {
    lookup(locale, key).expect("localized Plugins copy").into()
}

/// The selected state belongs to the surrounding sidebar row.
pub fn plugins_panel_icon(edge: f32, foreground: Hsla) -> impl IntoElement {
    icon("plugin-pinwheel-outline").size(edge).color(foreground)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientSyncFailure {
    pub id: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClientSyncState {
    pub syncing: bool,
    pub failures: Vec<ClientSyncFailure>,
}

/// Application-relative clock and current accessibility motion preference.
#[derive(Clone, Copy)]
pub struct Motion {
    pub origin: Instant,
    pub reduced: bool,
}

fn status_line(text: SharedString, indicator: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .text_size(px(13.0))
        .line_height(px(20.0))
        .child(indicator)
        .child(text)
}

fn error_dot(color: Hsla) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(10.0))
        .child(div().size(px(6.0)).rounded_full().bg(color))
}

fn spinner(color: Hsla, motion: Motion, window: &mut Window) -> impl IntoElement {
    if !motion.reduced {
        window.request_animation_frame();
    }
    let phase = (motion.origin.elapsed().as_secs_f32() / 1.5).fract();
    let breath = css_ease(1.0 - (2.0 * phase - 1.0).abs(), (0.42, 0.0), (0.58, 1.0));
    let (angle, arc) = if motion.reduced {
        (3.0 / 9.5, 18.0 / 9.5)
    } else {
        (
            phase * TAU + 6.0 * breath / 9.5,
            (12.0 + 12.0 * breath) / 9.5,
        )
    };
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let center = bounds.center();
            let radius = 9.5 * 14.0 / 24.0;
            let at =
                |theta: f32| center + point(px(theta.cos() * radius), px(theta.sin() * radius));
            let circle = point(px(radius), px(radius));
            let stroke = px(2.0 * 14.0 / 24.0);
            let mut track = PathBuilder::stroke(stroke);
            track.move_to(at(0.0));
            track.arc_to(circle, px(0.0), false, true, at(TAU / 2.0));
            track.arc_to(circle, px(0.0), false, true, at(0.0));
            track.close();
            if let Ok(track) = track.build() {
                window.paint_path(track, color.opacity(0.25));
            }
            let mut arc_path = PathBuilder::stroke(stroke);
            arc_path.move_to(at(angle));
            arc_path.arc_to(circle, px(0.0), false, true, at(angle + arc));
            if let Ok(arc_path) = arc_path.build() {
                window.paint_path(arc_path, color);
            }
            for cap in [at(angle), at(angle + arc)] {
                let mut round = PathBuilder::fill();
                let r = stroke / 2.0;
                let a = cap + point(r, px(0.0));
                let b = cap - point(r, px(0.0));
                let radii = point(r, r);
                round.move_to(a);
                round.arc_to(radii, px(0.0), false, true, b);
                round.arc_to(radii, px(0.0), false, true, a);
                round.close();
                if let Ok(round) = round.build() {
                    window.paint_path(round, color);
                }
            }
        },
    )
    .flex_none()
    .size(px(14.0))
}

fn small_outline(
    id: &'static str,
    label: SharedString,
    enabled: bool,
    action: Action,
    cx: &App,
) -> impl IntoElement {
    let p = cx.theme().palette;
    let button = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(28.0))
        .px(px(10.0))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .rounded(px(radius::SM))
        .border(px(0.5))
        .border_color(p.alias_border_l3)
        .text_color(p.alias_label_primary)
        .whitespace_nowrap()
        .child(label);
    if enabled {
        button
            .tab_index(0)
            .focus_ring(cx)
            .cursor_pointer()
            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
            .on_click(move |_, window, cx| action(window, cx))
    } else {
        button.opacity(0.4).cursor_not_allowed()
    }
}

/// Ongoing synchronization can appear at the same time as failures from the preceding attempt.
pub fn client_sync_notice(
    sync: &ClientSyncState,
    locale: Locale,
    motion: Motion,
    retry: Action,
    window: &mut Window,
    cx: &App,
) -> Vec<AnyElement> {
    let p = cx.theme().palette;
    let muted = p.alias_label_tertiary;
    let error = p.alias_state_error_primary;
    let mut notices = Vec::new();
    if sync.syncing {
        notices.push(
            status_line(
                copy(locale, "clientSyncing"),
                spinner(muted.into(), motion, window),
            )
            .text_color(muted)
            .into_any_element(),
        );
    }
    if !sync.failures.is_empty() {
        let list = div()
            .flex()
            .flex_col()
            .min_w_0()
            .pl(px(16.0))
            .text_size(px(13.0))
            .line_height(px(20.0))
            .children(sync.failures.iter().map(|failure| {
                div()
                    .flex()
                    .relative()
                    .child(div().absolute().left(px(-12.0)).child("•"))
                    .child(format!("{}: {}", failure.id, failure.message))
            }));
        notices.push(
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .text_color(error)
                .child(
                    status_line(copy(locale, "clientSyncFailed"), error_dot(error.into()))
                        .text_color(muted),
                )
                .child(list)
                .child(small_outline(
                    "plugins-client-sync-retry",
                    copy(locale, "clientSyncRetry"),
                    !sync.syncing,
                    retry,
                    cx,
                ))
                .into_any_element(),
        );
    }
    notices
}

/// Copy and options passed to the shared native Markdown renderer.
#[derive(Clone)]
pub struct DetailMarkdownLabels {
    pub copy: SharedString,
    pub copied: SharedString,
    pub code: SharedString,
    pub wrap: SharedString,
    pub unwrap: SharedString,
    pub footnotes: SharedString,
}

/// Heading for the focusable region, loading label, and Markdown chrome.
#[derive(Clone)]
pub struct DetailDocumentLabels {
    pub title: SharedString,
    pub loading: SharedString,
    pub markdown: DetailMarkdownLabels,
}

impl DetailDocumentLabels {
    pub fn new(locale: Locale, cx: &App) -> Self {
        Self {
            title: copy(locale, "detailTitle"),
            loading: copy(locale, "detailLoading"),
            markdown: DetailMarkdownLabels {
                copy: cx.t("common", "copy"),
                copied: cx.t("common", "copied"),
                code: cx.t("common", "codeBlock.title"),
                wrap: cx.t("common", "codeBlock.wrap"),
                unwrap: cx.t("common", "codeBlock.unwrap"),
                footnotes: copy(locale, "detailFootnotes"),
            },
        }
    }
}

/// Shared native Markdown must omit raw HTML, keep relative links as text, and resolve
/// relative images using `image`. The auth-aware client fetches the returned Host URLs.
pub trait DetailMarkdown {
    fn render(
        &self,
        markdown: &str,
        labels: &DetailMarkdownLabels,
        image: Rc<dyn Fn(&str) -> Option<Url>>,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement;
}

/// Keep the focus and scroll handles for a mounted document across invalidations.
pub struct DetailSection<'a> {
    pub reads: Rc<BundleDetailReads>,
    pub key: &'a DetailKey,
    pub from_npm: bool,
    pub base: Url,
    pub scroll: &'a ScrollHandle,
    pub focus: &'a FocusHandle,
    pub locale: Locale,
    pub motion: Motion,
}

impl DetailSection<'_> {
    pub fn render(
        self,
        renderer: &dyn DetailMarkdown,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let palette = cx.theme().palette;
        self.reads.ensure(self.key, self.from_npm, window, cx);
        let snapshot = self.reads.snapshot();
        let body = match snapshot.get(self.key) {
            Some(DetailState::Ready(BundleDetail::None)) => return None,
            Some(DetailState::Ready(BundleDetail::Found { path, markdown, .. })) => {
                let labels = DetailDocumentLabels::new(self.locale, cx);
                let name = self.key.name.clone();
                let path = path.clone();
                let resolve = Rc::new(move |destination: &str| {
                    self.reads
                        .image(&self.base, &name, &path, destination, self.from_npm)
                });
                let document = renderer.render(markdown, &labels.markdown, resolve, window, cx);
                let keyboard_scroll = self.scroll.clone();
                let region_focus = self.focus.clone();
                div()
                    .id(ElementId::Name(labels.title))
                    .w_full()
                    .min_w_0()
                    .max_h(px(560.0).min(window.viewport_size().height * 0.6))
                    .py(px(12.0))
                    .pr(px(5.0))
                    .border_t(px(0.5))
                    .border_b(px(0.5))
                    .border_color(palette.alias_border_l1)
                    .track_focus(self.focus)
                    .tab_index(0)
                    .focus_ring(cx)
                    .overflow_y_scroll()
                    .track_scroll(self.scroll)
                    .on_key_down(move |event, window, cx| {
                        if !region_focus.is_focused(window) {
                            return;
                        }
                        let mut position = keyboard_scroll.offset();
                        let page = keyboard_scroll.bounds().size.height;
                        let bottom = -keyboard_scroll.max_offset().height;
                        position.y = match event.keystroke.key.as_str() {
                            "home" => px(0.0),
                            "end" => bottom,
                            "pageup" => position.y + page,
                            "pagedown" => position.y - page,
                            "up" => position.y + px(40.0),
                            "down" => position.y - px(40.0),
                            "space" if event.keystroke.modifiers.shift => position.y + page,
                            "space" => position.y - page,
                            _ => return,
                        }
                        .clamp(bottom, px(0.0));
                        keyboard_scroll.set_offset(position);
                        cx.stop_propagation();
                        window.request_animation_frame();
                    })
                    .child(document)
                    .into_any_element()
            }
            Some(DetailState::Error(failure)) => {
                let color = palette.alias_state_error_primary;
                let key = self.key.clone();
                let retry = Rc::new(move |window: &mut Window, cx: &mut App| {
                    self.reads.retry(key.clone(), self.from_npm, window, cx);
                });
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        status_line(
                            copy(self.locale, failure.locale_key()),
                            error_dot(color.into()),
                        )
                        .text_color(color),
                    )
                    .child(small_outline(
                        "plugins-bundle-detail-retry",
                        copy(self.locale, "retry"),
                        true,
                        retry,
                        cx,
                    ))
                    .into_any_element()
            }
            None | Some(DetailState::Loading) => {
                let opacity = if self.motion.reduced {
                    1.0
                } else {
                    window.request_animation_frame();
                    let phase = (self.motion.origin.elapsed().as_secs_f32() / 2.0).fract();
                    let travel = (1.0 - (phase / 0.4 - 1.0).abs()).max(0.0);
                    1.0 - 0.4 * css_ease(travel, (0.36, 0.0), (0.64, 1.0))
                };
                let bar = |width, limit| {
                    div()
                        .h(px(12.0))
                        .w(relative(width))
                        .max_w(px(limit))
                        .rounded(px(radius::XS))
                        .bg(palette.alias_bg_skeleton)
                        .opacity(opacity)
                };
                div()
                    .id(ElementId::Name(copy(self.locale, "detailLoading")))
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap(px(10.0))
                    .child(bar(0.9, 480.0))
                    .child(bar(0.9, 480.0))
                    .child(bar(0.5, 240.0))
                    .into_any_element()
            }
        };
        Some(div().min_w_0().w_full().child(body).into_any_element())
    }
}

const HOLD: Duration = Duration::from_secs(3);
const FADE: Duration = Duration::from_secs(1);
const ENTER: Duration = Duration::from_millis(160);

struct ToastLife {
    sequence: u64,
    started: Instant,
    dismiss: Rc<RefCell<DismissNotice>>,
    _timer: Task<()>,
}

/// Keeps the timer and animation in the shell overlay, independent of the main panel.
#[derive(Default)]
pub struct RefreshToast(Option<ToastLife>);

impl RefreshToast {
    /// Pass the current notice sequence only when its kind is refresh-failed.
    /// The dismiss handler receives that sequence so it can ignore stale completions.
    pub fn render(
        &mut self,
        refresh_failed: Option<u64>,
        locale: Locale,
        reduced_motion: bool,
        dismiss: DismissNotice,
        window: &mut Window,
        cx: &App,
    ) -> Option<AnyElement> {
        let Some(sequence) = refresh_failed else {
            self.0 = None;
            return None;
        };
        if self.0.as_ref().is_none_or(|life| life.sequence != sequence) {
            let latest = Rc::new(RefCell::new(dismiss.clone()));
            let on_done = latest.clone();
            let executor = cx.background_executor().clone();
            let started = Instant::now();
            let timer = window.spawn(cx, async move |cx| {
                executor.timer(HOLD.saturating_sub(started.elapsed())).await;
                let _closed_window = cx.update(|window, _| window.refresh());
                executor
                    .timer((HOLD + FADE).saturating_sub(started.elapsed()))
                    .await;
                let dismiss = on_done.borrow().clone();
                let _closed_window = cx.update(|window, cx| dismiss(sequence, window, cx));
            });
            self.0 = Some(ToastLife {
                sequence,
                started,
                dismiss: latest,
                _timer: timer,
            });
        }
        let life = self.0.as_ref().expect("toast mounted for current notice");
        life.dismiss.replace(dismiss);
        let elapsed = life.started.elapsed();
        if elapsed >= HOLD + FADE {
            return None;
        }
        let entrance = if !reduced_motion && elapsed < ENTER {
            window.request_animation_frame();
            css_ease(
                elapsed.as_secs_f32() / ENTER.as_secs_f32(),
                (0.0, 0.0),
                (0.58, 1.0),
            )
        } else {
            1.0
        };
        let exit = if elapsed >= HOLD {
            window.request_animation_frame();
            1.0 - css_ease(
                (elapsed - HOLD).as_secs_f32() / FADE.as_secs_f32(),
                (0.25, 0.1),
                (0.25, 1.0),
            )
        } else {
            1.0
        };
        let p = cx.theme().palette;
        let shadow = |y, blur, color| BoxShadow {
            color: rgba(color).into(),
            offset: point(px(0.0), px(y)),
            blur_radius: px(blur),
            spread_radius: px(0.0),
        };
        let toast = div()
            .absolute()
            .left_0()
            .right_0()
            .top(px(40.0 - 6.0 * (1.0 - entrance)))
            .flex()
            .justify_center()
            .px(px(24.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .max_w(px(640.0))
                    .min_w_0()
                    .px(px(16.0))
                    .py(px(12.0))
                    .rounded(px(radius::LG))
                    .bg(p.alias_toast_bg)
                    .text_color(p.alias_toast_label)
                    .text_size(px(14.0))
                    .line_height(px(22.0))
                    .shadow(vec![
                        shadow(0.0, 1.0, 0x00000033),
                        shadow(0.0, 4.0, 0x00000005),
                        shadow(12.0, 32.0, 0x00000014),
                    ])
                    .opacity(entrance * exit)
                    .child(icon("warning-outline").color(p.alias_state_warn_label))
                    .child(div().min_w_0().child(copy(locale, "refreshError"))),
            );
        // The bare overlay has no event handlers and leaves input with the underlying shell.
        Some(deferred(toast).with_priority(1100).into_any_element())
    }
}

fn css_ease(progress: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let bezier = |t: f32, a, b| {
        let inverse = 1.0 - t;
        3.0 * inverse * inverse * t * a + 3.0 * inverse * t * t * b + t * t * t
    };
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..12 {
        let t = (low + high) / 2.0;
        if bezier(t, a.0, b.0) < progress {
            low = t;
        } else {
            high = t;
        }
    }
    bezier((low + high) / 2.0, a.1, b.1)
}
