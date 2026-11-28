use std::rc::Rc;

use dsh_ui_prelude::{
    ActiveTheme, FocusRing, InputModality, Locale,
    components::truncated,
    gpui::{
        AnyElement, App, Context, Div, ElementId, FocusHandle, IntoElement, Render, SharedString,
        Stateful, Window, div, prelude::*, px, relative,
    },
    icon,
    metrics::radius,
};

use super::{Action, Entry, Region, Row, copy::message, rows};

/// Exact `sidebar.panel.icon` factory arguments for one menu row. The browser
/// caller always passes `size: 16`; the shared menu-row stylesheet then normalizes
/// direct SVG output to the 14px icon column, which native adapters reproduce when
/// constructing the returned icon element.
pub struct EntryIconRequest<'a> {
    pub id: &'a str,
    pub size: u32,
    pub active: bool,
}

pub type EntryIcon = dyn for<'a> Fn(EntryIconRequest<'a>) -> AnyElement;
pub type MenuAction = Rc<dyn Fn(Region, Action<'_>, &mut Window, &mut App)>;

/// Stable focus handles for one sidebar entry row and its pin button.
///
/// GPUI focus handles must outlive individual frames. The owning native view
/// creates and stores one pair per entry id, then supplies them through
/// [`menu_content_with_focus`]; doing so preserves the source's `:focus-within`
/// pin/check exchange across re-renders.
#[derive(Clone)]
pub struct EntryFocusHandles {
    pub row: FocusHandle,
    pub pin: FocusHandle,
}

pub type EntryFocusLookup = dyn Fn(&str) -> EntryFocusHandles;

/// Complete owner-retained focus identity for one More-menu fragment.
///
/// Entry rows use the lookup; the two footer rows have stable handles so the
/// shell can reproduce the browser Menu's autoFocus, arrow walk, Escape, and
/// focus restoration behavior across re-renders.
pub struct EntryMenuFocusHandles<'a> {
    pub entries: &'a EntryFocusLookup,
    pub browse: FocusHandle,
    pub create: FocusHandle,
}

struct EntryFocusState {
    handles: EntryFocusHandles,
    within: bool,
    pin_focused: bool,
}

/// Render the fragment rows for a hover-capable desktop pointer environment.
///
/// The returned root is an unstyled column standing in for the React fragment;
/// every visual rule belongs to the rows themselves.
pub fn menu_content(
    region: Region,
    entries: &[Entry<'_>],
    browsable: bool,
    locale: Locale,
    entry_icon: &EntryIcon,
    action: MenuAction,
    cx: &App,
) -> Div {
    render_rows(
        region, entries, browsable, locale, entry_icon, action, true, None, cx,
    )
}

/// Render the rows with the `@media (hover: hover)` branch chosen explicitly.
/// On devices without hover the pin control is always visible and the active
/// check is hidden in the sidebar; hover-capable devices exchange them while
/// the row is hovered or keyboard focus is inside it.
pub fn menu_content_with_hover_capability(
    region: Region,
    entries: &[Entry<'_>],
    browsable: bool,
    locale: Locale,
    entry_icon: &EntryIcon,
    action: MenuAction,
    hover_capable: bool,
    cx: &App,
) -> Div {
    render_rows(
        region,
        entries,
        browsable,
        locale,
        entry_icon,
        action,
        hover_capable,
        None,
        cx,
    )
}

/// Render with owner-retained focus handles, the complete form of the adapter.
/// This form exactly reproduces keyboard `focus-within` for the pin button and
/// active check; simpler constructors still share every other visual and
/// behavioral rule but cannot preserve focus identity across frames.
#[allow(clippy::too_many_arguments)]
pub fn menu_content_with_focus(
    region: Region,
    entries: &[Entry<'_>],
    browsable: bool,
    locale: Locale,
    entry_icon: &EntryIcon,
    action: MenuAction,
    hover_capable: bool,
    focus: &EntryMenuFocusHandles<'_>,
    window: &Window,
    cx: &App,
) -> Div {
    render_rows(
        region,
        entries,
        browsable,
        locale,
        entry_icon,
        action,
        hover_capable,
        Some((focus, window)),
        cx,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_rows(
    region: Region,
    entries: &[Entry<'_>],
    browsable: bool,
    locale: Locale,
    entry_icon: &EntryIcon,
    action: MenuAction,
    hover_capable: bool,
    focus_lookup: Option<(&EntryMenuFocusHandles<'_>, &Window)>,
    cx: &App,
) -> Div {
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .children(
            rows(region, entries, browsable)
                .into_iter()
                .map(|entry| match entry {
                    Row::Entry { entry, can_pin } => {
                        let focus = focus_lookup.map(|(lookup, window)| {
                            let handles = (lookup.entries)(entry.id);
                            let within = handles.row.contains_focused(window, cx);
                            let pin_focused = handles.pin.is_focused(window);
                            EntryFocusState {
                                handles,
                                within,
                                pin_focused,
                            }
                        });
                        entry_row(
                            region,
                            entry,
                            can_pin,
                            locale,
                            entry_icon,
                            action.clone(),
                            hover_capable,
                            focus,
                            cx,
                        )
                    }
                    Row::Browse { separator_before } | Row::Create { separator_before } => {
                        let browse = matches!(entry, Row::Browse { .. });
                        let footer_focus =
                            focus_lookup.map(
                                |(focus, _)| {
                                    if browse { &focus.browse } else { &focus.create }
                                },
                            );
                        footer_row(
                            region,
                            browse,
                            separator_before,
                            locale,
                            action.clone(),
                            hover_capable,
                            footer_focus,
                            cx,
                        )
                    }
                }),
        )
}

#[allow(clippy::too_many_arguments)]
fn entry_row(
    region: Region,
    entry: &Entry<'_>,
    can_pin: bool,
    locale: Locale,
    entry_icon: &EntryIcon,
    action: MenuAction,
    hover_capable: bool,
    focus_state: Option<EntryFocusState>,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let key = entry.id;
    let group: SharedString = format!("entry-menu-row-{key}").into();
    let wrapper_id = ElementId::Name(SharedString::from(format!("entry-menu-entry-{key}")));
    let open_id = ElementId::Name(SharedString::from(format!("entry-menu-open-{key}")));
    let pin_id = ElementId::Name(SharedString::from(format!("entry-menu-pin-{key}")));
    let id: SharedString = entry.id.to_owned().into();
    let open_entry_id = id.clone();
    let key_entry_id = id.clone();
    let key_up_entry_id = id.clone();
    let pinned_entry_id = id.clone();
    let key_pinned_entry_id = id.clone();
    let key_up_pinned_entry_id = id.clone();
    let hover_fill = p.alias_interactive_bg_hover;
    let keyboard = InputModality::current(cx) == InputModality::Keyboard;
    let focus_within = focus_state.as_ref().is_some_and(|focus| focus.within);
    let pin_focused = focus_state.as_ref().is_some_and(|focus| focus.pin_focused);
    let reveal_for_focus = hover_capable && keyboard && focus_within;

    let pin_button = can_pin.then(|| {
        let pin = action.clone();
        let key_pin = action.clone();
        let key_up_pin = action.clone();
        let pin_tooltip: SharedString = message(locale, "pinTooltip").into();
        let focus_tooltip = pin_tooltip.clone();
        let mut button = div()
            .id(pin_id)
            .flex()
            .items_center()
            .justify_center()
            .size(px(22.))
            .px_0()
            .rounded(px(radius::SM))
            .text_color(p.alias_label_tertiary)
            .cursor_pointer()
            .focus_ring(cx)
            .focusable()
            .tab_index(0)
            .opacity(if hover_capable {
                if reveal_for_focus { 1. } else { 0. }
            } else {
                1.
            })
            .when(hover_capable, |pin| {
                pin.hover(move |pin| pin.text_color(p.alias_label_primary))
            })
            .child(icon("pin-outline").size(14.))
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                pin(region, Action::Pin(pinned_entry_id.as_ref()), window, cx)
            })
            .on_key_down(move |event, window, cx| {
                match event.keystroke.key.as_str() {
                    // HTML buttons activate on Enter keydown, including key repeat.
                    "enter" => {
                        cx.stop_propagation();
                        key_pin(
                            region,
                            Action::Pin(key_pinned_entry_id.as_ref()),
                            window,
                            cx,
                        );
                    }
                    // Space only prevents scrolling on keydown; activation is on keyup.
                    "space" => cx.stop_propagation(),
                    _ => {}
                }
            })
            .on_key_up(move |event, window, cx| {
                if event.keystroke.key.as_str() == "space" {
                    cx.stop_propagation();
                    key_up_pin(
                        region,
                        Action::Pin(key_up_pinned_entry_id.as_ref()),
                        window,
                        cx,
                    );
                }
            });
        if pin_focused {
            button = button.child(focus_tooltip_bubble(focus_tooltip, cx));
        } else {
            button = button.tooltip(move |_, cx| cx.new(|_| Tooltip(pin_tooltip.clone())).into());
        }
        if let Some(focus) = focus_state.as_ref() {
            button = button.track_focus(&focus.handles.pin);
        }
        if hover_capable {
            button = button.group_hover(group.clone(), |pin| pin.opacity(1.));
            if keyboard {
                button = button
                    .in_focus(|pin| pin.opacity(1.))
                    .focus(|pin| pin.opacity(1.));
            }
        }
        button
    });

    let open = action.clone();
    let key_open = action.clone();
    let key_up_open = action.clone();
    let mut row = menu_button(open_id, hover_capable, cx)
        .group_hover(group.clone(), move |row| row.bg(hover_fill))
        .when(can_pin, |row| {
            row.child(item_icon(
                entry_icon_shell(entry_icon(EntryIconRequest {
                    id: entry.id,
                    size: 16,
                    active: entry.active,
                }))
                .into_any_element(),
                cx,
            ))
        })
        .child(entry_label(entry, can_pin, cx));

    if entry.active && can_pin {
        let mark = div()
            .absolute()
            .right(px(9.))
            .top(relative(0.5))
            .mt(px(-8.))
            .size(px(16.))
            .flex_none()
            .text_color(p.alias_label_primary)
            .opacity(if hover_capable {
                if reveal_for_focus { 0. } else { 1. }
            } else {
                0.
            })
            .child(icon("check-outline").size(16.));
        row = row.child(if hover_capable {
            mark.group_hover(group.clone(), |check| check.opacity(0.))
        } else {
            mark
        });
    }

    if let Some(pin_button) = pin_button {
        row = row.child(
            div()
                .absolute()
                .right(px(6.))
                .top_0()
                .bottom_0()
                .flex()
                .items_center()
                .child(pin_button),
        );
    }
    if let Some(focus) = focus_state.as_ref() {
        row = row.track_focus(&focus.handles.row);
    }

    row = row
        .on_click(move |_, window, cx| {
            open(region, Action::Open(open_entry_id.as_ref()), window, cx)
        })
        .on_key_down(
            move |event, window, cx| match event.keystroke.key.as_str() {
                "enter" => {
                    cx.stop_propagation();
                    key_open(region, Action::Open(key_entry_id.as_ref()), window, cx);
                }
                "space" => cx.stop_propagation(),
                _ => {}
            },
        )
        .on_key_up(move |event, window, cx| {
            if event.keystroke.key.as_str() == "space" {
                cx.stop_propagation();
                key_up_open(region, Action::Open(key_up_entry_id.as_ref()), window, cx);
            }
        });

    div()
        .id(wrapper_id)
        .group(group)
        .relative()
        .w_full()
        .child(item_wrap(false, row, cx))
        .into_any_element()
}

fn entry_label(entry: &Entry<'_>, can_pin: bool, cx: &App) -> Div {
    let p = cx.theme().palette;
    let mut name = div()
        .flex()
        .items_center()
        .gap(px(8.))
        .w_full()
        .min_w_0()
        .when(can_pin, |name| name.pr(px(28.)))
        .child(
            div()
                .min_w_0()
                .whitespace_normal()
                .child(entry.label.to_owned()),
        );
    if entry.active && !can_pin {
        name = name.child(
            div()
                .flex_none()
                .ml_auto()
                .size(px(16.))
                .text_color(p.alias_label_primary)
                .child(icon("check-outline").size(16.)),
        );
    }
    div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .child(name)
}

/// Anchored focus-triggered pin tooltip (`side="bottom" align="end"`, 8px gap).
/// GPUI's native tooltip is mouse-positioned, so keyboard focus uses this anchored
/// bubble; it is mutually exclusive with the mouse tooltip because the native
/// builder is not registered while the pin is focused.
fn focus_tooltip_bubble(label: SharedString, cx: &App) -> Div {
    let p = cx.theme().palette;
    div()
        .absolute()
        .right(px(0.))
        .top(px(30.))
        .flex()
        .rounded(px(radius::SM))
        .px(px(7.))
        .py(px(3.))
        .text_size(px(13.))
        .line_height(px(20.))
        .bg(p.alias_tooltip_bg)
        .text_color(p.alias_tooltip_label)
        .whitespace_normal()
        .child(label)
}

/// The 16px `entryIcon` shell nested inside the menu row's 14px icon column.
/// The browser stylesheet sizes direct SVG descendants to the column; native
/// factory adapters perform that normalization for their concrete icon output.
fn entry_icon_shell(content: AnyElement) -> Div {
    div()
        .flex_none()
        .size(px(16.))
        .flex()
        .items_center()
        .justify_center()
        .child(content)
}

fn item_icon(content: AnyElement, cx: &App) -> Div {
    let p = cx.theme().palette;
    div()
        .flex_none()
        .size(px(14.))
        .flex()
        .items_center()
        .justify_center()
        .text_color(p.alias_menu_icon)
        .child(content)
}

#[allow(clippy::too_many_arguments)]
fn footer_row(
    region: Region,
    browse: bool,
    separator_before: bool,
    locale: Locale,
    action: MenuAction,
    hover_capable: bool,
    focus: Option<&FocusHandle>,
    cx: &App,
) -> AnyElement {
    let id = if browse {
        "entry-menu-browse"
    } else {
        "entry-menu-create"
    };
    let callback = action.clone();
    let key_callback = action.clone();
    let key_up_callback = action.clone();
    let mut row = menu_button(id, hover_capable, cx)
        .child(item_icon(
            icon(if browse {
                "plugin-pinwheel-outline"
            } else {
                "plus-outline"
            })
            .size(14.)
            .into_any_element(),
            cx,
        ))
        .child(
            truncated(message(locale, if browse { "install" } else { "create" }))
                .flex_1()
                .min_w_0(),
        )
        .on_click(move |_, window, cx| {
            callback(
                region,
                if browse {
                    Action::Browse
                } else {
                    Action::Create
                },
                window,
                cx,
            )
        })
        .on_key_down(
            move |event, window, cx| match event.keystroke.key.as_str() {
                "enter" => {
                    cx.stop_propagation();
                    key_callback(
                        region,
                        if browse {
                            Action::Browse
                        } else {
                            Action::Create
                        },
                        window,
                        cx,
                    );
                }
                "space" => cx.stop_propagation(),
                _ => {}
            },
        )
        .on_key_up(move |event, window, cx| {
            if event.keystroke.key.as_str() == "space" {
                cx.stop_propagation();
                key_up_callback(
                    region,
                    if browse {
                        Action::Browse
                    } else {
                        Action::Create
                    },
                    window,
                    cx,
                );
            }
        });
    if let Some(focus) = focus {
        row = row.track_focus(focus);
    }
    item_wrap(separator_before, row, cx).into_any_element()
}

fn item_wrap(separator_before: bool, row: Stateful<Div>, cx: &App) -> Div {
    let p = cx.theme().palette;
    let mut wrap = div().relative().w_full().flex().flex_col();
    if separator_before {
        wrap = wrap.child(div().h(px(0.5)).mx(px(8.)).my(px(3.)).bg(p.alias_border_l2));
    }
    wrap.child(row)
}

fn menu_button(id: impl Into<ElementId>, hover_capable: bool, cx: &App) -> Stateful<Div> {
    let p = cx.theme().palette;
    let hover_fill = p.alias_interactive_bg_hover;
    let row = div()
        .id(id)
        .relative()
        .flex()
        .items_center()
        .gap(px(6.))
        .w_full()
        .min_h(px(34.))
        .px(px(8.))
        .py(px(6.))
        .rounded(px(radius::MD))
        .text_size(px(13.))
        .line_height(px(20.))
        .text_color(p.alias_label_primary)
        .text_left()
        .cursor_pointer()
        .focusable()
        .tab_index(0);
    let row = if hover_capable {
        row.hover(move |row| row.bg(hover_fill))
    } else {
        row
    };
    if InputModality::current(cx) == InputModality::Keyboard {
        row.focus(move |row| row.bg(hover_fill))
    } else {
        row
    }
}

struct Tooltip(SharedString);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .rounded(px(radius::SM))
            .px(px(7.))
            .py(px(3.))
            .text_size(px(13.))
            .line_height(px(20.))
            .bg(p.alias_tooltip_bg)
            .text_color(p.alias_tooltip_label)
            .child(self.0.clone())
    }
}

/// Exact interpolated `aria-label` template for the pin button. GPUI's current
/// element API has no accessibility-label channel in this crate; the native shell
/// adapter consumes this value when that boundary is available.
pub fn pin_accessibility_label(locale: Locale, entry_name: &str) -> String {
    message(locale, "pin").replace("{name}", entry_name)
}

pub fn creator_prompt(region: Region, locale: Locale) -> &'static str {
    message(locale, region.prompt_key())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_accessibility_label_interpolates_the_entry_name() {
        assert_eq!(
            pin_accessibility_label(Locale::En, "Build tools"),
            "Pin Build tools to sidebar"
        );
        assert_eq!(
            pin_accessibility_label(Locale::Zh, "构建"),
            "将构建固定到侧边栏"
        );
    }

    #[test]
    fn each_region_has_a_distinct_creator_prompt_in_every_locale() {
        for locale in Locale::ALL {
            let sidebar = creator_prompt(Region::Sidebar, locale);
            let conversation = creator_prompt(Region::Conversation, locale);
            let rightbar = creator_prompt(Region::Rightbar, locale);
            assert!(!sidebar.is_empty() && !conversation.is_empty() && !rightbar.is_empty());
            assert_ne!(sidebar, conversation);
            assert_ne!(sidebar, rightbar);
            assert_ne!(rightbar, conversation);
        }
    }
}
