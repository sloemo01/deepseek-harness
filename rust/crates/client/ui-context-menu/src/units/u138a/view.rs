use std::time::{Duration, Instant};

use std::rc::Rc;

use dsh_ui_prelude::{
    ActiveTheme, Locale,
    components::truncated,
    gpui::{
        AnyElement, App, Context, EventEmitter, FocusHandle, IntoElement, KeyDownEvent,
        MouseButton, MouseDownEvent, Pixels, Point, Render, Window, anchored, deferred, div,
        prelude::*, px,
    },
    icon,
};

use super::{Action, Execution, Icon, Occurrence, Read, Settled};

type Content<T> = Rc<dyn Fn(&T, &App) -> Option<AnyElement>>;
type Glyph = Rc<dyn Fn(&Icon, &App) -> Option<AnyElement>>;
type Shortcut = Rc<dyn Fn(&str) -> Option<String>>;

#[derive(Clone)]
pub struct Renderers<T> {
    pub content: Content<T>,
    pub icon: Glyph,
    pub shortcut: Shortcut,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Path {
    provider: String,
    ids: Vec<String>,
}

fn copy(locale: Locale) -> (&'static str, &'static str) {
    match locale {
        Locale::Zh => ("返回", "操作失败，请重试"),
        Locale::En => ("Back", "Could not complete the action. Try again."),
        Locale::Ja => ("戻る", "操作に失敗しました。再試行してください。"),
        Locale::Es => (
            "Atrás",
            "No se pudo completar la acción. Inténtelo de nuevo.",
        ),
        Locale::Fr => ("Retour", "Impossible de terminer l’action. Réessayez."),
        Locale::De => (
            "Zurück",
            "Die Aktion konnte nicht abgeschlossen werden. Versuchen Sie es erneut.",
        ),
        Locale::Ru => ("Назад", "Не удалось выполнить действие. Повторите попытку."),
        Locale::Pt => (
            "Voltar",
            "Não foi possível concluir a ação. Tente novamente.",
        ),
    }
}

/// Retained dismissal phase (`exiting` in the primitive menu surface).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuExit {
    Dismiss,
    Replace,
}

/// The menu was dismissed without selecting a data action.
pub struct MenuClosed;

pub struct Menu<T, A> {
    occurrence: Option<Occurrence<T, A>>,
    anchor: Point<Pixels>,
    focus: FocusHandle,
    return_focus: Option<FocusHandle>,
    submenu: Option<Path>,
    highlight: Option<Path>,
    locale: Locale,
    renderers: Renderers<T>,
    shown_at: Option<Instant>,
    exiting: Option<(MenuExit, Instant)>,
    reduced_motion: bool,
}

impl<T: 'static, A: 'static> EventEmitter<Execution<A>> for Menu<T, A> {}
impl<T: 'static, A: 'static> EventEmitter<MenuClosed> for Menu<T, A> {}

impl<T: 'static, A: 'static> Menu<T, A> {
    pub fn new(locale: Locale, renderers: Renderers<T>, cx: &mut Context<Self>) -> Self {
        Self {
            occurrence: None,
            anchor: Point::default(),
            focus: cx.focus_handle(),
            return_focus: None,
            submenu: None,
            highlight: None,
            locale,
            renderers,
            shown_at: None,
            exiting: None,
            reduced_motion: false,
        }
    }

    pub fn show(
        &mut self,
        occurrence: Occurrence<T, A>,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.occurrence.is_none() && self.return_focus.is_none() {
            self.return_focus = window.focused(cx);
        }
        self.occurrence = Some(occurrence);
        self.anchor = anchor;
        self.submenu = None;
        self.highlight = None;
        self.shown_at = Some(Instant::now());
        self.exiting = None;
        window.focus(&self.focus);
        cx.notify();
    }

    pub fn prepare(
        &mut self,
        provider: &str,
        asynchronous: bool,
        cx: &mut Context<Self>,
    ) -> Option<Read> {
        let read = self.occurrence.as_mut()?.prepare(provider, asynchronous)?;
        cx.notify();
        Some(read)
    }

    pub fn settle(
        &mut self,
        read: Read,
        actions: Option<Vec<Action<A>>>,
        cx: &mut Context<Self>,
    ) -> Settled {
        let Some(occurrence) = &mut self.occurrence else {
            return Settled::Stale;
        };
        let result = occurrence.settle(read, actions);
        if result != Settled::Stale {
            cx.notify();
        }
        result
    }

    fn dismiss_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let was_open = self.occurrence.take().is_some();
        self.submenu = None;
        self.highlight = None;
        self.shown_at = None;
        self.exiting = None;
        if let Some(focus) = self.return_focus.take() {
            window.focus(&focus);
        }
        cx.notify();
        was_open
    }

    /// Close without selection and report that owner-controlled state must close too.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dismiss_view(window, cx) {
            cx.emit(MenuClosed);
        }
    }

    /// Preserve focus captured when asynchronous preparation began.
    pub fn set_return_focus(&mut self, focus: Option<FocusHandle>) {
        self.return_focus = focus;
    }

    /// Update locale copy and owner-provided row/content renderers.
    pub fn configure(&mut self, locale: Locale, renderers: Renderers<T>, cx: &mut Context<Self>) {
        self.locale = locale;
        self.renderers = renderers;
        cx.notify();
    }

    /// Replace rows in the embedded occurrence after a reactive resolution update.
    pub fn replace_embedded_actions(&mut self, actions: Vec<Action<A>>, cx: &mut Context<Self>) {
        if let Some(occurrence) = &mut self.occurrence {
            occurrence.replace_embedded_actions(actions);
            cx.notify();
        }
    }

    /// Retain this occurrence in its short dismissal/replacement phase.
    pub fn set_exiting(&mut self, exit: Option<MenuExit>, cx: &mut Context<Self>) {
        let current = self.exiting.map(|(phase, _)| phase);
        if current == exit {
            return;
        }
        self.exiting = exit.map(|phase| (phase, Instant::now()));
        cx.notify();
    }

    /// Match reduced-motion platform behavior for menu surface fades.
    pub fn set_reduced_motion(&mut self, reduced: bool, cx: &mut Context<Self>) {
        self.reduced_motion = reduced;
        cx.notify();
    }

    fn rows(&self) -> Vec<(Path, &Action<A>)> {
        let Some(occurrence) = &self.occurrence else {
            return Vec::new();
        };
        if let Some(path) = &self.submenu
            && let Some(children) = self
                .action(path)
                .filter(|action| !action.view.disabled)
                .and_then(|action| action.children.as_deref())
        {
            return children
                .iter()
                .map(|action| {
                    let mut path = path.clone();
                    path.ids.push(action.view.id.clone());
                    (path, action)
                })
                .collect();
        }
        let mut rows: Vec<_> = occurrence
            .actions()
            .flat_map(|(provider, actions)| {
                actions.iter().map(move |action| {
                    (
                        Path {
                            provider: provider.to_owned(),
                            ids: vec![action.view.id.clone()],
                        },
                        action,
                    )
                })
            })
            .collect();
        rows.sort_by_key(|(_, action)| action.view.after_content);
        rows
    }

    fn action(&self, path: &Path) -> Option<&Action<A>> {
        let (_, mut actions) = self
            .occurrence
            .as_ref()?
            .actions()
            .find(|(provider, _)| *provider == path.provider)?;
        let (leaf, parents) = path.ids.split_last()?;
        for id in parents {
            actions = actions
                .iter()
                .find(|action| action.view.id == *id && !action.view.disabled)?
                .children
                .as_deref()?;
        }
        actions.iter().find(|action| action.view.id == *leaf)
    }

    fn invoke(
        &mut self,
        path: Path,
        submenu_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(action) = self.action(&path).filter(|action| !action.view.disabled) else {
            return;
        };
        if action.children.is_some() {
            self.submenu = Some(path);
            self.highlight = self
                .rows()
                .into_iter()
                .find(|(_, action)| !action.view.disabled)
                .map(|(path, _)| path);
            cx.notify();
        } else if !submenu_only {
            let ids: Vec<_> = path.ids.iter().map(String::as_str).collect();
            if let Some(mut execution) = self
                .occurrence
                .as_mut()
                .and_then(|occurrence| occurrence.select(&path.provider, &ids))
            {
                self.dismiss_view(window, cx);
                if execution.failure_label.is_none() {
                    execution.failure_label = Some(copy(self.locale).1.into());
                }
                cx.emit(execution);
            }
        }
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.submenu.take() else {
            return;
        };
        let mut parent = path.clone();
        parent.ids.pop();
        self.submenu = (!parent.ids.is_empty()).then_some(parent);
        self.highlight = Some(path);
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.control
            || event.keystroke.modifiers.alt
            || event.keystroke.modifiers.platform
        {
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" => {
                if self.submenu.is_some() {
                    self.back(cx);
                } else {
                    self.close(window, cx);
                }
            }
            "tab" if event.keystroke.modifiers.shift => self.close(window, cx),
            "tab" => {
                if let Some(path) = self.highlight.clone() {
                    self.invoke(path, false, window, cx);
                } else {
                    self.highlight = self
                        .rows()
                        .into_iter()
                        .find(|(_, action)| !action.view.disabled)
                        .map(|(path, _)| path);
                    cx.notify();
                }
            }
            "left" if self.submenu.is_some() => self.back(cx),
            "up" | "down" | "home" | "end" => {
                let rows: Vec<_> = self
                    .rows()
                    .into_iter()
                    .filter(|(_, action)| !action.view.disabled)
                    .map(|(path, _)| path)
                    .collect();
                if rows.is_empty() {
                    return;
                }
                let current = rows
                    .iter()
                    .position(|path| Some(path) == self.highlight.as_ref());
                let len = rows.len();
                let next = match event.keystroke.key.as_str() {
                    "home" => 0,
                    "end" => len - 1,
                    "up" => current.map_or(len - 1, |index| (index + len - 1) % len),
                    _ => current.map_or(0, |index| (index + 1) % len),
                };
                self.highlight = Some(rows[next].clone());
                cx.notify();
            }
            "enter" | "space" | "right" if !event.is_held => {
                if let Some(path) = self.highlight.clone() {
                    self.invoke(path, event.keystroke.key == "right", window, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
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

impl<T: 'static, A: 'static> Render for Menu<T, A> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(occurrence) = &self.occurrence else {
            return div();
        };
        let theme = cx.theme();
        let p = theme.palette;
        let shadow = theme.elevation_panel(p.alias_border_l1);
        let rows = self.rows();
        let nested = self
            .submenu
            .as_ref()
            .and_then(|path| self.action(path))
            .is_some_and(|action| !action.view.disabled && action.children.is_some());
        let content = (!nested)
            .then(|| (self.renderers.content)(occurrence.target(), cx))
            .flatten();
        let footer = if nested {
            rows.len()
        } else {
            rows.iter()
                .position(|(_, action)| action.view.after_content)
                .unwrap_or(rows.len())
        };
        let mut reserve_icon = vec![false; rows.len()];
        let mut group_start = 0usize;
        for index in 0..=rows.len() {
            let boundary = index == rows.len() || rows[index].1.view.separator_before;
            if boundary {
                if rows[group_start..index]
                    .iter()
                    .any(|(_, action)| action.view.icon.is_some())
                {
                    reserve_icon[group_start..index].fill(true);
                }
                group_start = index;
            }
        }
        let render_row = |(index, (path, action)): (usize, &(Path, &Action<A>))| {
            let view = &action.view;
            let click = path.clone();
            let row = div()
                .id(("context-action", index))
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(34.))
                .px(px(8.))
                .rounded(px(8.))
                .text_size(px(13.))
                .line_height(px(20.))
                .text_color(if view.danger {
                    p.alias_state_error_primary
                } else {
                    p.alias_label_primary
                })
                .when(view.icon.is_some() || reserve_icon[index], |row| {
                    row.child(
                        div()
                            .w(px(14.))
                            .h(px(14.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(if view.danger {
                                p.alias_state_error_primary
                            } else {
                                p.alias_menu_icon
                            })
                            .children(
                                view.icon
                                    .as_ref()
                                    .and_then(|icon| (self.renderers.icon)(icon, cx)),
                            ),
                    )
                })
                .child(truncated(view.label.clone()).flex_1())
                .children(
                    view.command_id
                        .as_deref()
                        .and_then(|id| (self.renderers.shortcut)(id))
                        .map(|shortcut| {
                            div()
                                .text_size(px(11.))
                                .text_color(p.alias_label_caption)
                                .child(shortcut)
                        }),
                )
                .when(action.children.is_some(), |row| {
                    row.child(icon("chevron-right-outline").size(14.))
                });
            let row = if view.disabled {
                row.opacity(0.4)
            } else {
                row.cursor_pointer()
                    .when(Some(path) == self.highlight.as_ref(), |row| {
                        row.bg(p.alias_interactive_bg_hover)
                    })
                    .hover(move |style| {
                        style.bg(if view.danger {
                            p.alias_interactive_bg_hover_danger
                        } else {
                            p.alias_interactive_bg_hover
                        })
                    })
                    .active(move |style| style.bg(p.alias_interactive_bg_active))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.invoke(click.clone(), false, window, cx)
                    }))
            };
            div()
                .when(view.separator_before && index != 0, |row| {
                    row.child(div().mx(px(8.)).my(px(3.)).h(px(0.5)).bg(p.alias_border_l2))
                })
                .child(row)
        };
        if rows.is_empty() && content.is_none() {
            return div();
        }
        let opacity = if self.reduced_motion {
            if self.exiting.is_some() { 0.0 } else { 1.0 }
        } else if let Some((exit, started)) = self.exiting {
            let duration = Duration::from_millis(match exit {
                MenuExit::Dismiss => super::store::MENU_TRANSITION_DISMISS_MS,
                MenuExit::Replace => super::store::MENU_TRANSITION_REPLACE_MS,
            });
            let elapsed = started.elapsed();
            if elapsed >= duration {
                0.0
            } else {
                window.request_animation_frame();
                1.0 - cubic_progress(
                    elapsed.as_secs_f32() / duration.as_secs_f32(),
                    0.42,
                    0.0,
                    1.0,
                    1.0,
                )
            }
        } else if let Some(started) = self.shown_at {
            let duration = Duration::from_millis(super::store::MENU_TRANSITION_ENTER_MS);
            let elapsed = started.elapsed();
            if elapsed >= duration {
                1.0
            } else {
                window.request_animation_frame();
                cubic_progress(
                    elapsed.as_secs_f32() / duration.as_secs_f32(),
                    0.0,
                    0.0,
                    0.58,
                    1.0,
                )
            }
        } else {
            1.0
        };
        let panel = div()
            .id("context-menu")
            .track_focus(&self.focus)
            .min_w(px(144.).min(window.viewport_size().width - px(24.)))
            .max_w(px(360.).min(window.viewport_size().width - px(24.)))
            .max_h(window.viewport_size().height - px(24.))
            .flex_col()
            .p(px(4.))
            .rounded(px(12.))
            .bg(p.specific_menu)
            .shadow(shadow)
            .opacity(opacity)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, window, cx| {
                if event.button != MouseButton::Right {
                    this.close(window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.close(window, cx);
                }),
            )
            .when(nested, |panel| {
                panel.child(
                    div()
                        .id("context-menu-back")
                        .flex()
                        .gap(px(6.))
                        .items_center()
                        .h(px(34.))
                        .px(px(8.))
                        .rounded(px(8.))
                        .cursor_pointer()
                        .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                        .active(move |style| style.bg(p.alias_interactive_bg_active))
                        .child(icon("chevron-left-outline").size(14.))
                        .child(copy(self.locale).0)
                        .on_click(cx.listener(|this, _, _, cx| this.back(cx))),
                )
            })
            .child(
                div()
                    .id("context-menu-scroll")
                    .flex_col()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(rows.iter().enumerate().take(footer).map(&render_row))
                    .children(content),
            )
            .when(footer < rows.len(), |panel| {
                let first_footer_is_separator = rows
                    .get(footer)
                    .is_some_and(|(_, action)| action.view.separator_before);
                panel.child(
                    div()
                        .flex_none()
                        .flex_col()
                        .when(!first_footer_is_separator, |footer_rows| {
                            footer_rows
                                .mt(px(3.))
                                .pt(px(3.))
                                .border_t(px(0.5))
                                .border_color(p.alias_border_l2)
                        })
                        .children(rows.iter().enumerate().skip(footer).map(render_row)),
                )
            });
        div().child(deferred(
            anchored()
                .position(self.anchor)
                .snap_to_window_with_margin(px(12.))
                .child(panel),
        ))
    }
}
