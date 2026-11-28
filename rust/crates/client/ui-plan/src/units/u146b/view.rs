use std::rc::Rc;

use dsh_ui_prelude::{
    ActiveTheme, FocusRing, Locale,
    components::truncated,
    gpui::{AnyElement, App, Div, ElementId, FontWeight, Stateful, Window, div, prelude::*, px},
    icon,
};

use super::{Plan, copy::message};

pub type OpenPlan = Rc<dyn Fn(&str, &mut Window, &mut App)>;
pub type Action = Rc<dyn Fn(&mut Window, &mut App)>;

fn press(body: Div, id: impl Into<ElementId>, run: Action, cx: &App) -> Stateful<Div> {
    let keyboard = run.clone();
    body.id(id)
        .focusable()
        .tab_index(0)
        .focus_ring_inset(cx)
        .cursor_pointer()
        .on_click(move |_, window, cx| run(window, cx))
        .on_key_down(move |event, window, cx| {
            if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                keyboard(window, cx);
            }
        })
}

pub fn cards(plans: &[Plan], locale: Locale, open: OpenPlan, cx: &App) -> Div {
    let p = cx.theme().palette;
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .children(plans.iter().enumerate().map(|(i, plan)| {
            let id = plan.call_id.clone();
            let open = open.clone();
            press(
                div()
                    .flex()
                    .w_full()
                    .h(px(60.))
                    .items_center()
                    .gap(px(10.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(16.))
                    .bg(p.alias_card_fill)
                    .text_color(p.alias_label_primary)
                    .child(
                        div()
                            .flex_none()
                            .size(px(40.))
                            .rounded(px(10.))
                            .bg(p.alias_card_tile_fill)
                            .border(px(0.5))
                            .border_color(p.alias_border_l1)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon("plan-outline").size(20.)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                truncated(plan.title.clone())
                                    .text_size(px(13.))
                                    .line_height(px(20.))
                                    .font_weight(FontWeight::MEDIUM),
                            )
                            .child(
                                truncated(message(locale, "preview.document"))
                                    .text_size(px(10.))
                                    .line_height(px(16.))
                                    .text_color(p.alias_label_tertiary),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .h(px(28.))
                            .px(px(8.))
                            .rounded(px(8.))
                            .border(px(0.5))
                            .border_color(p.alias_border_l3)
                            .bg(p.alias_button_floating_fill)
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .child(message(locale, "preview.action")),
                    ),
                ("plan-card", i),
                Rc::new(move |window, cx| open(&id, window, cx)),
                cx,
            )
            .hover(move |style| style.bg(p.alias_card_fill_hover))
            .active(move |style| style.bg(p.alias_interactive_bg_active))
        }))
}

pub fn review_link(locale: Locale, open: Action, cx: &App) -> Stateful<Div> {
    let p = cx.theme().palette;
    press(
        div()
            .flex()
            .gap(px(4.))
            .items_center()
            .text_color(p.alias_label_secondary)
            .child(message(locale, "preview.full"))
            .child(icon("chevron-right-outline").size(14.)),
        "plan-review-full",
        open,
        cx,
    )
    .hover(move |style| style.text_color(p.alias_label_primary))
}

pub fn mode_chip(
    active: bool,
    pending: bool,
    failed: bool,
    locale: Locale,
    exit_plan: Action,
    cx: &App,
) -> Option<Div> {
    if !active {
        return None;
    }
    let p = cx.theme().palette;
    let chip = div()
        .flex()
        .items_center()
        .h(px(28.))
        .min_w(px(34.))
        .gap(px(4.))
        .px(px(8.))
        .rounded(px(8.))
        .bg(p.alias_state_business_tertiary)
        .text_color(p.alias_state_business_primary)
        .text_size(px(13.))
        .line_height(px(20.))
        .font_weight(FontWeight::MEDIUM)
        .child(icon("plan-outline").size(14.))
        .child(message(locale, "chip.label"));
    let chip = if pending {
        chip.opacity(0.6).into_any_element()
    } else {
        press(chip, "plan-mode-exit", exit_plan, cx)
            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
            .active(move |style| style.bg(p.alias_interactive_bg_active))
            .into_any_element()
    };
    Some(
        div()
            .flex()
            .gap(px(6.))
            .items_center()
            .child(chip)
            .when(failed, |row| {
                row.child(
                    div()
                        .text_color(p.alias_state_error_primary)
                        .child(message(locale, "chip.exitFailed")),
                )
            }),
    )
}

pub enum Preview<'a> {
    Ready(&'a Plan),
    Loading,
    Failed(Option<&'a str>),
    Unavailable,
    Expired,
}

pub fn preview(
    state: Preview<'_>,
    compact: bool,
    locale: Locale,
    markdown: impl FnOnce(&str) -> AnyElement,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let root = div().id("plan-preview").size_full().overflow_y_scroll();
    if let Preview::Ready(plan) = state {
        return root
            .pt(px(if compact { 16. } else { 20. }))
            .px(px(if compact { 18. } else { 24. }))
            .pb(px(if compact { 32. } else { 40. }))
            .text_color(p.alias_label_primary)
            .text_size(px(14.))
            .line_height(px(24.5))
            .child(markdown(&plan.markdown));
    }
    let (key, error) = match state {
        Preview::Ready(_) => unreachable!(),
        Preview::Loading => ("preview.loading", None),
        Preview::Unavailable => ("preview.unavailable", None),
        Preview::Expired => ("preview.expired", None),
        Preview::Failed(reason) => ("preview.failed", reason),
    };
    root.p(px(24.))
        .text_color(p.alias_label_secondary)
        .text_size(px(14.))
        .child(message(locale, key))
        .children(error.map(|error| div().child(error.to_owned())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_locale_has_plan_navigation_review_and_failure_copy() {
        for locale in Locale::ALL {
            for key in [
                "preview.openNamed",
                "preview.full",
                "preview.failed",
                "chip.exitFailed",
            ] {
                assert!(!message(locale, key).is_empty());
            }
        }
    }
}
