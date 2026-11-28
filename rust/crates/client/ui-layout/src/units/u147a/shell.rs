use std::{rc::Rc, time::Instant};

use dsh_ui_prelude::{
    ActiveTheme, FocusRing, Locale, Platform,
    gpui::{
        self, App, Context, CursorStyle, Div, EventEmitter, FocusHandle, IntoElement, KeyDownEvent,
        MouseButton, MouseDownEvent, MouseMoveEvent, Render, SharedString, Stateful, Window,
        actions, div, prelude::*, px,
    },
    icon,
    metrics::motion,
};

use super::{Frame, FrameSlots, Layout, PanelId, Rightbar, ShellPaint, assemble};

actions!(layout, [ToggleSidebar]);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShellChrome {
    pub windows_caption: f32,
    pub reduce_motion: bool,
    pub reduce_transparency: bool,
}

impl ShellChrome {
    fn caption(self, platform: Platform, fullscreen: bool) -> f32 {
        if platform == Platform::Windows && !fullscreen {
            self.windows_caption.max(0.)
        } else {
            0.
        }
    }

    fn panel_top(self, platform: Platform, fullscreen: bool, drawer: bool) -> f32 {
        if drawer {
            let clearance = if platform == Platform::MacOs {
                48.
            } else {
                self.caption(platform, fullscreen)
            };
            (48. - clearance).max(0.)
        } else {
            0.
        }
    }
}

#[derive(Default)]
struct DrawerMotion {
    from: f32,
    open: bool,
    started: Option<Instant>,
}

impl DrawerMotion {
    fn at(&self, now: Instant) -> f32 {
        let target = if self.open { 1. } else { 0. };
        self.started.map_or(target, |started| {
            let elapsed = now.saturating_duration_since(started);
            let t = (elapsed.as_secs_f32() / motion::SLOW.as_secs_f32()).clamp(0., 1.);
            self.from + (target - self.from) * motion::ease_in_out(t)
        })
    }

    fn project(&mut self, drawer: bool, open: bool, reduce_motion: bool, now: Instant) -> f32 {
        if !drawer || reduce_motion {
            self.open = open;
            self.started = None;
        } else if self.open != open {
            self.from = self.at(now);
            self.open = open;
            self.started = Some(now);
        } else if self
            .started
            .is_some_and(|started| now.saturating_duration_since(started) >= motion::SLOW)
        {
            self.started = None;
        }
        self.at(now)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LayoutChange {
    Sidebar(f32),
    Rightbar(f32),
}

#[derive(Clone, Copy)]
enum Track {
    Sidebar,
    Rightbar,
}

struct Drag {
    track: Track,
    origin: f32,
    width: f32,
}

impl Drag {
    fn width(&self, x: f32) -> f32 {
        let offset = x - self.origin;
        match self.track {
            Track::Sidebar => self.width + offset,
            Track::Rightbar => self.width - offset,
        }
    }
}

pub type ShellSlots = Rc<dyn Fn(Frame, Option<&PanelId>, &mut Window, &mut App) -> FrameSlots>;

pub struct Shell {
    layout: Layout,
    slots: ShellSlots,
    focus: FocusHandle,
    return_focus: Option<FocusHandle>,
    drag: Option<Drag>,
    locale: Locale,
    chrome: ShellChrome,
    drawer_motion: DrawerMotion,
}

impl EventEmitter<LayoutChange> for Shell {}

fn toggle_label(locale: Locale) -> &'static str {
    match locale {
        Locale::En => "Toggle left sidebar",
        Locale::Zh => "展开／收起左侧栏",
        Locale::Ja => "左サイドバーを切り替え",
        Locale::Es => "Alternar barra lateral izquierda",
        Locale::Fr => "Basculer la barre latérale gauche",
        Locale::De => "Linke Seitenleiste umschalten",
        Locale::Ru => "Переключить левую боковую панель",
        Locale::Pt => "Alternar barra lateral esquerda",
    }
}

struct Tooltip(SharedString);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .rounded(px(8.))
            .px(px(8.))
            .py(px(4.))
            .text_size(px(12.))
            .bg(p.alias_tooltip_bg)
            .text_color(p.alias_tooltip_label)
            .child(self.0.clone())
    }
}

impl Shell {
    pub fn new(layout: Layout, locale: Locale, slots: ShellSlots, cx: &mut Context<Self>) -> Self {
        Self {
            layout,
            slots,
            focus: cx.focus_handle(),
            return_focus: None,
            drag: None,
            locale,
            chrome: ShellChrome::default(),
            drawer_motion: DrawerMotion::default(),
        }
    }

    pub fn project_chrome(&mut self, chrome: ShellChrome, cx: &mut Context<Self>) {
        self.chrome = chrome;
        cx.notify();
    }

    pub fn project(
        &mut self,
        panels: &[PanelId],
        rightbar: Rightbar,
        folded_landscape: bool,
        locale: Locale,
        cx: &mut Context<Self>,
    ) {
        self.layout.retain_panels(panels);
        self.layout.report_rightbar(rightbar);
        self.layout.set_folded_landscape(folded_landscape);
        self.locale = locale;
        cx.notify();
    }

    pub fn select_panel(
        &mut self,
        panel: Option<PanelId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_open = self.layout.frame().drawer_open;
        self.layout.select_panel(panel);
        if was_open {
            self.restore_focus(window);
        }
        cx.notify();
    }

    pub fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let was_open = self.layout.frame().drawer_open;
        self.layout.toggle_sidebar();
        if self.layout.frame().drawer_open {
            self.return_focus = window.focused(cx);
            window.focus(&self.focus);
        } else if was_open {
            self.restore_focus(window);
        }
        if self.layout.viewport >= super::SIDEBAR_AUTO_COLLAPSE {
            cx.emit(LayoutChange::Sidebar(self.layout.sidebar));
        }
        cx.notify();
    }

    fn restore_focus(&mut self, window: &mut Window) {
        if let Some(focus) = self.return_focus.take() {
            window.focus(&focus);
        }
    }

    fn close_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.layout.frame().drawer_open {
            self.toggle(window, cx);
        }
    }

    fn resize(&mut self, track: Track, width: f32, cx: &mut Context<Self>) {
        let change = match track {
            Track::Sidebar => {
                self.layout.set_sidebar_width(width);
                LayoutChange::Sidebar(self.layout.sidebar)
            }
            Track::Rightbar => {
                self.layout.set_right_width(width);
                LayoutChange::Rightbar(self.layout.right_width.unwrap_or(width))
            }
        };
        cx.emit(change);
        cx.notify();
    }

    fn handle(&self, track: Track, position: f32, width: f32, cx: &Context<Self>) -> Stateful<Div> {
        div()
            .id(match track {
                Track::Sidebar => "left-panel-resize",
                Track::Rightbar => "right-panel-resize",
            })
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(position - 4.))
            .w(px(8.))
            .cursor(CursorStyle::ResizeLeftRight)
            .focusable()
            .tab_index(0)
            .focus_ring_inset(cx)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.drag = Some(Drag {
                        track,
                        origin: f32::from(event.position.x),
                        width,
                    });
                    cx.stop_propagation();
                }),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                let distance = match event.keystroke.key.as_str() {
                    "left" => -16.,
                    "right" => 16.,
                    _ => return,
                };
                this.resize(
                    track,
                    Drag {
                        track,
                        origin: 0.,
                        width,
                    }
                    .width(distance),
                    cx,
                );
                cx.stop_propagation();
            }))
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.layout
            .resize_viewport(window.viewport_size().width.into());
        let frame = self.layout.frame();
        if !frame.drawer_open {
            self.restore_focus(window);
        }
        let drawer = self.drawer_motion.project(
            frame.drawer,
            frame.drawer_open,
            self.chrome.reduce_motion,
            Instant::now(),
        );
        if self.drawer_motion.started.is_some() {
            window.request_animation_frame();
        }
        let mut slots = (self.slots)(frame, self.layout.active_panel(), window, cx);
        let p = cx.theme().palette;
        let platform = self.layout.platform;
        let fullscreen = window.is_fullscreen();
        let chrome_left = if platform == Platform::MacOs && !fullscreen {
            88.
        } else {
            12.
        };
        if frame.leading {
            let label: SharedString = toggle_label(self.locale).into();
            slots.leading = Some(
                div()
                    .flex()
                    .gap(px(8.))
                    .items_center()
                    .child(
                        div()
                            .id("toggle-left-panel")
                            .focusable()
                            .tab_index(0)
                            .focus_ring_inset(cx)
                            .size(px(28.))
                            .rounded(px(8.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .text_color(p.alias_label_secondary)
                            .hover(move |button| button.bg(p.alias_interactive_bg_hover))
                            .active(move |button| button.bg(p.alias_interactive_bg_active))
                            .child(icon("panel-left-outline").size(16.))
                            .tooltip(move |_, cx| cx.new(|_| Tooltip(label.clone())).into())
                            .on_click(cx.listener(|this, _, window, cx| this.toggle(window, cx))),
                    )
                    .children(slots.leading.take())
                    .into_any_element(),
            );
        }
        let overlay = slots.overlay.take();
        let root = assemble(
            frame,
            slots,
            Some(ShellPaint {
                platform,
                leading: chrome_left,
                caption: self.chrome.caption(platform, fullscreen),
                panel_top: if self.layout.active_panel().is_some() {
                    self.chrome.panel_top(platform, fullscreen, frame.drawer)
                } else {
                    0.
                },
                reduce_transparency: self.chrome.reduce_transparency,
                drawer,
            }),
            cx.listener(|this, _, window, cx| this.close_drawer(window, cx)),
            cx,
        );
        div()
            .id("native-shell")
            .relative()
            .size_full()
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &ToggleSidebar, window, cx| this.toggle(window, cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if !event.is_held
                    && event.keystroke.key == "escape"
                    && this.layout.frame().drawer_open
                {
                    cx.stop_propagation();
                    this.close_drawer(window, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.drag = None;
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if !event.dragging() {
                    this.drag = None;
                    return;
                }
                if let Some(drag) = &this.drag {
                    this.resize(drag.track, drag.width(f32::from(event.position.x)), cx);
                }
            }))
            .child(root)
            .children(
                frame
                    .sidebar_handle
                    .map(|position| self.handle(Track::Sidebar, position, frame.sidebar_width, cx)),
            )
            .children(frame.rightbar_handle.map(|position| {
                self.handle(Track::Rightbar, position, frame.available_rightbar, cx)
            }))
            .children(overlay)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawer_panel_reserves_only_the_clearance_not_already_used_by_chrome() {
        let chrome = ShellChrome {
            windows_caption: 32.,
            ..ShellChrome::default()
        };
        assert_eq!(chrome.panel_top(Platform::Windows, false, true), 16.);
        assert_eq!(chrome.panel_top(Platform::Windows, true, true), 48.);
        assert_eq!(chrome.panel_top(Platform::MacOs, false, true), 0.);
        assert_eq!(chrome.panel_top(Platform::MacOs, true, true), 0.);
        assert_eq!(chrome.panel_top(Platform::Windows, false, false), 0.);
    }

    #[test]
    fn reversing_a_drawer_transition_starts_at_its_current_offset() {
        let mut drawer = DrawerMotion::default();
        let now = Instant::now();
        assert_eq!(drawer.project(true, true, false, now), 0.);
        let mid = now + motion::SLOW / 2;
        let position = drawer.project(true, true, false, mid);
        assert!(position > 0. && position < 1.);
        assert_eq!(drawer.project(true, false, false, mid), position);
        assert_eq!(drawer.project(true, false, false, mid + motion::SLOW), 0.);
        assert_eq!(drawer.project(true, true, true, mid), 1.);
    }

    #[test]
    fn resize_grows_left_and_right_panels_towards_the_center() {
        let left = Drag {
            track: Track::Sidebar,
            origin: 240.,
            width: 240.,
        };
        let right = Drag {
            track: Track::Rightbar,
            origin: 800.,
            width: 300.,
        };
        assert_eq!(left.width(256.), 256.);
        assert_eq!(right.width(784.), 316.);
    }
}
