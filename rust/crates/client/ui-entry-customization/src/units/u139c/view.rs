use std::rc::Rc;

use dsh_ui_prelude::{
    ActiveTheme, FocusRing, Locale,
    components::truncated,
    gpui::{
        AnyElement, App, Context, Div, IntoElement, Render, SharedString, Stateful, Window, div,
        prelude::*, px,
    },
    icon,
};

use super::{Action, Entry, Region, Row, copy::message, rows};

pub type EntryIcon = dyn Fn(&Entry<'_>) -> AnyElement;
pub type MenuAction = Rc<dyn Fn(Region, Action<'_>, &mut Window, &mut App)>;

pub fn menu_content(
    region: Region,
    entries: &[Entry<'_>],
    browsable: bool,
    locale: Locale,
    entry_icon: &EntryIcon,
    action: MenuAction,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    div().flex().flex_col().min_w_0().gap(px(2.)).children(
        rows(region, entries, browsable)
            .into_iter()
            .map(|entry| match entry {
                Row::Entry { entry, can_pin } => {
                    let id: SharedString = entry.id.to_owned().into();
                    let group: SharedString = format!("entry-{}", entry.id).into();
                    let open = action.clone();
                    let open_id = id.clone();
                    let pinned_id = id.clone();
                    let check = icon("check-outline").size(16.);
                    let row = button("entry-open", cx)
                        .w_full()
                        .when(can_pin, |row| {
                            row.pr(px(32.))
                                .child(div().size(px(16.)).flex_none().child(entry_icon(entry)))
                        })
                        .child(truncated(entry.label.to_owned()).flex_1().min_w_0())
                        .when(entry.active, |row| {
                            row.child(
                                div()
                                    .id("entry-active")
                                    .flex_none()
                                    .group_hover(group.clone(), |check| {
                                        check.opacity(if can_pin { 0. } else { 1. })
                                    })
                                    .text_color(p.alias_label_secondary)
                                    .child(check),
                            )
                        })
                        .on_click(move |_, window, cx| {
                            open(region, Action::Open(open_id.as_ref()), window, cx)
                        });
                    let mut wrapper = div().id(id).group(group.clone()).relative().child(row);
                    if can_pin {
                        let pin = action.clone();
                        let label: SharedString =
                            message(locale, "pin").replace("{name}", entry.label).into();
                        wrapper = wrapper.child(
                            button("entry-pin", cx)
                                .absolute()
                                .top(px(5.))
                                .right(px(6.))
                                .size(px(22.))
                                .px_0()
                                .justify_center()
                                .opacity(0.)
                                .text_color(p.alias_label_tertiary)
                                .group_hover(group, |pin| pin.opacity(1.))
                                .focus(|pin| pin.opacity(1.))
                                .tooltip(move |_, cx| cx.new(|_| Tooltip(label.clone())).into())
                                .child(icon("pin-outline").size(14.))
                                .on_click(move |_, window, cx| {
                                    pin(region, Action::Pin(pinned_id.as_ref()), window, cx)
                                }),
                        );
                    }
                    wrapper.into_any_element()
                }
                Row::Browse { separator_before } | Row::Create { separator_before } => {
                    let browse = matches!(entry, Row::Browse { .. });
                    let callback = action.clone();
                    div()
                        .when(separator_before, |row| {
                            row.mt(px(4.))
                                .pt(px(4.))
                                .border_t(px(0.5))
                                .border_color(p.alias_border_l2)
                        })
                        .child(
                            button(
                                if browse {
                                    "entry-browse"
                                } else {
                                    "entry-create"
                                },
                                cx,
                            )
                            .w_full()
                            .child(
                                icon(if browse {
                                    "plugin-pinwheel-outline"
                                } else {
                                    "plus-outline"
                                })
                                .size(16.),
                            )
                            .child(truncated(message(
                                locale,
                                if browse { "install" } else { "create" },
                            )))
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
                            }),
                        )
                        .into_any_element()
                }
            }),
    )
}

pub fn creator_prompt(region: Region, locale: Locale) -> &'static str {
    message(locale, region.prompt_key())
}

fn button(id: &'static str, cx: &App) -> Stateful<Div> {
    let p = cx.theme().palette;
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(8.))
        .min_h(px(32.))
        .px(px(8.))
        .rounded(px(8.))
        .text_size(px(13.))
        .text_color(p.alias_label_primary)
        .cursor_pointer()
        .focusable()
        .tab_index(0)
        .focus_ring_inset(cx)
        .hover(move |row| row.bg(p.alias_interactive_bg_hover))
        .active(move |row| row.bg(p.alias_interactive_bg_active))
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

#[cfg(test)]
mod tests {
    use super::*;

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
