//! Native breadcrumb title-and-chevrons sibling switcher.

use std::rc::Rc;
use std::time::Duration;

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{
    self, AnyElement, App, Context, Entity, FocusHandle, KeyDownEvent, Render, SharedString, Timer,
    Window, div, px, relative,
};
use dsh_ui_prelude::metrics::radius;
use dsh_ui_prelude::{ActiveTheme, FocusRing};

use super::copy::SubagentCopy;
use super::model::*;
use super::tree::{CatalogActions, CatalogTreeView, UiAction};

/// Pixel-faithful two-chevron switcher glyph from the oracle SVG. The shared
/// icon set has a visually similar glyph, but its control points and stroke are
/// different, so this small canvas preserves the exact paths at native scale.
fn switcher_icon(color: gpui::Hsla) -> AnyElement {
    gpui::canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let scale = 16.0 / 20.0;
            let at = |x: f32, y: f32| {
                gpui::point(
                    bounds.origin.x + px(x * scale),
                    bounds.origin.y + px(y * scale),
                )
            };
            let mut path = gpui::PathBuilder::stroke(px(1.5 * scale));
            path.move_to(at(5.99951, 12.7));
            path.line_to(at(8.95546, 14.9478));
            path.cubic_bezier_to(
                at(9.87526, 15.488),
                at(9.40011, 15.2859),
                at(9.62244, 15.455),
            );
            path.cubic_bezier_to(
                at(10.1238, 15.488),
                at(9.95774, 15.4988),
                at(10.0413, 15.4988),
            );
            path.cubic_bezier_to(
                at(11.0436, 14.9478),
                at(10.3766, 15.455),
                at(10.5989, 15.2859),
            );
            path.line_to(at(13.9995, 12.7));
            path.move_to(at(13.9995, 7.7417));
            path.line_to(at(11.0436, 5.49387));
            path.cubic_bezier_to(
                at(10.1238, 4.95362),
                at(10.5989, 5.15574),
                at(10.3766, 4.98668),
            );
            path.cubic_bezier_to(
                at(9.87527, 4.95362),
                at(10.0413, 4.94283),
                at(9.95775, 4.94283),
            );
            path.cubic_bezier_to(
                at(8.95547, 5.49387),
                at(9.62245, 4.98668),
                at(9.40012, 5.15574),
            );
            path.line_to(at(5.99952, 7.7417));
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .size(px(16.0))
    .flex_none()
    .into_any_element()
}

/// Hover/pin lifecycle of the web switcher.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SwitcherOpen {
    #[default]
    Closed,
    Hover,
    Pinned,
    Keyboard,
}

/// Title-and-chevrons dropdown over the direct parent's subagent tree.
///
/// Hover opens after 150ms and leaving both surfaces closes a hover-open menu
/// after 120ms. Clicking pins it; Escape or an outside press closes it. With an
/// ancestor `open_title` callback the same click navigates instead of opening.
pub struct SubagentSwitcherView {
    tree: Entity<CatalogTreeView>,
    root_session_id: SessionId,
    current_session_id: SessionId,
    display_title: String,
    open_title: Option<UiAction>,
    actions: CatalogActions,
    open: SwitcherOpen,
    hover_serial: u64,
    trigger_focus: FocusHandle,
    menu_focus: FocusHandle,
}

impl SubagentSwitcherView {
    pub fn new(
        root_session_id: SessionId,
        current_session_id: SessionId,
        display_title: String,
        open_title: Option<UiAction>,
        copy: SubagentCopy,
        actions: CatalogActions,
        cx: &mut Context<Self>,
    ) -> Self {
        let weak = cx.weak_entity();
        let opened = actions.on_opened.clone();
        let tree_actions = CatalogActions {
            open_child: actions.open_child.clone(),
            open_child_aside: actions.open_child_aside.clone(),
            prepare_level: actions.prepare_level.clone(),
            on_opened: Rc::new(move |window, app| {
                opened(window, app);
                let _ = weak.update(app, |switcher, cx| switcher.close(false, window, cx));
            }),
        };
        let tree = cx.new(|_| {
            CatalogTreeView::new(
                root_session_id.clone(),
                Some(current_session_id.clone()),
                false,
                copy,
                tree_actions,
            )
        });
        Self {
            tree,
            root_session_id,
            current_session_id,
            display_title,
            open_title,
            actions,
            open: SwitcherOpen::Closed,
            hover_serial: 0,
            trigger_focus: cx.focus_handle().tab_stop(true),
            menu_focus: cx.focus_handle().tab_stop(true),
        }
    }

    /// Republish catalogs and summaries in both the switcher title and its tree.
    pub fn set_data(&mut self, catalogs: Catalogs, summaries: Summaries, cx: &mut Context<Self>) {
        self.tree.update(cx, |tree, cx| {
            tree.set_data(
                catalogs,
                summaries,
                Some(self.current_session_id.clone()),
                None,
                cx,
            );
        });
        cx.notify();
    }

    /// Forward the shell reduced-motion preference to spinner rows.
    pub fn set_reduced_motion(&mut self, reduced_motion: bool, cx: &mut Context<Self>) {
        self.tree
            .update(cx, |tree, cx| tree.set_reduced_motion(reduced_motion, cx));
        cx.notify();
    }

    fn cancel_hover(&mut self) {
        self.hover_serial = self.hover_serial.wrapping_add(1);
    }

    fn close(&mut self, restore_focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_hover();
        self.open = SwitcherOpen::Closed;
        if restore_focus {
            let focus = self.trigger_focus.clone();
            window.defer(cx, move |window, _| focus.focus(window));
        }
        cx.notify();
    }

    fn hover_in(&mut self, cx: &mut Context<Self>) {
        self.hover_serial = self.hover_serial.wrapping_add(1);
        if self.open != SwitcherOpen::Closed {
            return;
        }
        let serial = self.hover_serial;
        cx.spawn(async move |view, cx| {
            Timer::after(Duration::from_millis(150)).await;
            let _ = view.update(cx, |switcher, cx| {
                if switcher.hover_serial == serial && switcher.open == SwitcherOpen::Closed {
                    switcher.open = SwitcherOpen::Hover;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn hover_out(&mut self, cx: &mut Context<Self>) {
        self.hover_serial = self.hover_serial.wrapping_add(1);
        if self.open != SwitcherOpen::Hover {
            return;
        }
        let serial = self.hover_serial;
        cx.spawn(async move |view, cx| {
            Timer::after(Duration::from_millis(120)).await;
            let _ = view.update(cx, |switcher, cx| {
                if switcher.hover_serial == serial && switcher.open == SwitcherOpen::Hover {
                    switcher.open = SwitcherOpen::Closed;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn prepare_root(&self, window: &mut Window, cx: &mut App) {
        (self.actions.prepare_level)(self.root_session_id.clone(), window, cx);
    }

    fn open_keyboard_or_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open != SwitcherOpen::Closed {
            let tree = self.tree.clone();
            let menu_focus = self.menu_focus.clone();
            window.defer(cx, move |window, cx| {
                let focused = tree.update(cx, |tree, cx| tree.focus_first(window, cx));
                if !focused {
                    menu_focus.focus(window);
                }
            });
            return;
        }
        self.open = SwitcherOpen::Keyboard;
        self.prepare_root(window, cx);
        let tree = self.tree.clone();
        window.defer(cx, move |window, cx| {
            let _ = tree.update(cx, |tree, cx| tree.focus_first(window, cx));
        });
        cx.notify();
    }

    fn pin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_hover();
        self.open = SwitcherOpen::Pinned;
        self.prepare_root(window, cx);
        let focus = self.menu_focus.clone();
        window.defer(cx, move |window, _| focus.focus(window));
        cx.notify();
    }

    fn title(&self, cx: &App) -> String {
        let tree = self.tree.read(cx);
        tree.catalogs
            .get(&self.root_session_id)
            .and_then(|catalog| {
                catalog
                    .entries
                    .iter()
                    .find(|entry| entry.id == self.current_session_id)
            })
            .map(|entry| {
                entry
                    .label
                    .as_ref()
                    .filter(|label| !label.is_empty())
                    .cloned()
                    .unwrap_or_else(|| entry_name(entry))
            })
            .unwrap_or_else(|| self.display_title.clone())
    }
}

impl Render for SubagentSwitcherView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let title = self.title(cx);
        let shown = self.open != SwitcherOpen::Closed;
        let ancestor = self.open_title.is_some();
        let primary = p.alias_label_primary;
        let tertiary = p.alias_label_tertiary;
        let text_color = if ancestor { tertiary } else { primary };
        let open_title = self.open_title.clone();
        let trigger = div()
            .id(SharedString::from(format!(
                "subagent-switcher-{}",
                self.current_session_id
            )))
            .flex()
            .items_center()
            .gap(px(4.0))
            .min_w_0()
            .max_w(px(244.0))
            .min_h(px(28.0))
            .px(px(2.0))
            .py(px(3.0))
            .rounded(px(radius::SM))
            .cursor_pointer()
            .text_size(px(14.0))
            .line_height(px(20.0))
            .text_color(text_color)
            .when(!ancestor, |style| {
                style.font_weight(gpui::FontWeight::MEDIUM)
            })
            .hover(move |style| style.text_color(if ancestor { tertiary } else { primary }))
            .track_focus(&self.trigger_focus)
            .focus_ring(cx)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(title.clone()),
            )
            .child(switcher_icon(text_color.into()))
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                if *over {
                    this.hover_in(cx);
                } else {
                    this.hover_out(cx);
                }
            }))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.cancel_hover();
                if let Some(open_title) = &open_title {
                    this.close(false, window, cx);
                    open_title(window, cx);
                } else {
                    this.pin(window, cx);
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "arrowdown" && !event.is_held {
                    cx.stop_propagation();
                    this.open_keyboard_or_focus(window, cx);
                }
            }));

        let mut root = div()
            .relative()
            .flex()
            .items_center()
            .gap(px(10.0))
            .min_w_0()
            .ml(px(6.0))
            .child(trigger)
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                this.close(false, window, cx);
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && this.open != SwitcherOpen::Closed {
                    cx.stop_propagation();
                    this.close(true, window, cx);
                }
            }));

        if shown {
            let viewport = window.viewport_size();
            let width = (f32::from(viewport.width) - 32.0).max(0.0).min(360.0);
            let max_height = (f32::from(viewport.height) - 140.0).max(120.0).min(560.0);
            let menu_focus = self.menu_focus.clone();
            let menu = div()
                .id("subagent-switcher-menu")
                .occlude()
                .absolute()
                .top(relative(1.0))
                .left_0()
                .mt(px(5.0))
                .w(px(width))
                .max_w(px(width))
                .max_h(px(max_height))
                .p(px(6.0))
                .rounded(px(radius::LG))
                .bg(p.menu_surface_fill)
                .shadow(cx.theme().elevation_prominent(p.alias_border_l1))
                .track_focus(&menu_focus)
                .focus_ring(cx)
                .on_hover(cx.listener(|this, over: &bool, _, cx| {
                    if *over {
                        this.cancel_hover();
                    } else {
                        this.hover_out(cx);
                    }
                }))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    match event.keystroke.key.as_str() {
                        "escape" => {
                            cx.stop_propagation();
                            this.close(true, window, cx);
                        }
                        "arrowdown" | "home" => {
                            cx.stop_propagation();
                            let tree = this.tree.clone();
                            window.defer(cx, move |window, cx| {
                                let _ = tree.update(cx, |tree, cx| tree.focus_first(window, cx));
                            });
                        }
                        "arrowup" | "end" => {
                            cx.stop_propagation();
                            let tree = this.tree.clone();
                            window.defer(cx, move |window, cx| {
                                let _ = tree.update(cx, |tree, cx| {
                                    let rows = tree.visible_row_ids();
                                    if let Some(last) = rows.last().cloned() {
                                        tree.move_focus_public(
                                            Some(&last),
                                            TreeMoveFocus::End,
                                            window,
                                            cx,
                                        );
                                    }
                                });
                            });
                        }
                        _ => {}
                    }
                }))
                .child(
                    div()
                        .id(SharedString::from(format!(
                            "subagent-switcher-menu-body-{}",
                            self.current_session_id
                        )))
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(self.tree.clone()),
                );
            root = root.child(gpui::deferred(menu));
        }
        root
    }
}

/// Public wrapper around row focus used when a pinned menu itself has focus.
pub enum TreeMoveFocus {
    Home,
    End,
    Down,
    Up,
}

impl CatalogTreeView {
    /// Focus a row through the same ordered list as arrow-key navigation.
    pub fn move_focus_public(
        &mut self,
        current: Option<&str>,
        delta: TreeMoveFocus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self.visible_row_ids();
        if rows.is_empty() {
            return;
        }
        let index = current.and_then(|id| rows.iter().position(|row| row == id));
        let next = match delta {
            TreeMoveFocus::Home => 0,
            TreeMoveFocus::End => rows.len() - 1,
            TreeMoveFocus::Down => index.map_or(0, |index| (index + 1) % rows.len()),
            TreeMoveFocus::Up => index.map_or(rows.len() - 1, |index| {
                (index + rows.len() - 1) % rows.len()
            }),
        };
        let id = rows[next].clone();
        // `focus_for` is private because tree rows own normal keyboard focus;
        // this menu-edge path deliberately uses the same handle.
        self.focus_handle_for_row(&id, cx).focus(window);
    }
}
