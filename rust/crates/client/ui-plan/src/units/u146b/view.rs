use std::rc::Rc;

use dsh_ui_prelude::{
    ActiveTheme, FocusRing, Locale,
    components::truncated,
    gpui::{
        AnyElement, App, Context, Div, ElementId, FontWeight, Render, Rgba, SharedString, Stateful,
        Window, div, prelude::*, px,
    },
    icon,
    metrics::radius,
};

use super::{Plan, behavior::chip_target, copy::message};

pub type OpenPlan = Rc<dyn Fn(&str, &mut Window, &mut App)>;
pub type Action = Rc<dyn Fn(&mut Window, &mut App)>;

struct TextTooltip(SharedString);

impl Render for TextTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .px(px(8.))
            .py(px(4.))
            .rounded_md()
            .max_w(px(360.))
            .bg(p.alias_tooltip_bg)
            .text_color(p.alias_tooltip_label)
            .text_size(px(12.))
            .child(self.0.clone())
    }
}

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

fn mix(from: Rgba, to: Rgba, t: f32) -> Rgba {
    let channel = |a: f32, b: f32| a + (b - a) * t;
    Rgba {
        r: channel(from.r, to.r),
        g: channel(from.g, to.g),
        b: channel(from.b, to.b),
        a: channel(from.a, to.a),
    }
}

/// Persistent transcript cards in invocation order. An empty collection renders nothing.
pub fn cards(plans: &[Plan], locale: Locale, open: OpenPlan, cx: &App) -> Option<Div> {
    if plans.is_empty() {
        return None;
    }
    let p = cx.theme().palette;
    Some(
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .children(plans.iter().map(|plan| {
                let id = plan.call_id.clone();
                let open = open.clone();
                press(
                    div()
                        .flex()
                        .w_full()
                        .min_w_0()
                        .h(px(60.))
                        .items_center()
                        .gap(px(10.))
                        .px(px(10.))
                        .py(px(8.))
                        .border(px(0.5))
                        .border_color(p.alias_border_l1)
                        .rounded(px(radius::LG))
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
                                .child(icon("deliver-doc").size(20.).color(p.static_deepseek_500)),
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
                                .py(px(4.))
                                .rounded(px(radius::SM))
                                .border(px(0.5))
                                .border_color(p.alias_border_l3)
                                .bg(p.alias_button_floating_fill)
                                .text_size(px(12.))
                                .line_height(px(18.))
                                .child(message(locale, "preview.action")),
                        ),
                    (
                        ElementId::from("plan-card"),
                        SharedString::from(plan.call_id.clone()),
                    ),
                    Rc::new(move |window, cx| open(&id, window, cx)),
                    cx,
                )
                .hover(move |style| style.bg(p.alias_card_fill_hover))
            })),
    )
}

/// Manual opener for a logged or temporary pending-review document.
pub fn review_link(locale: Locale, open: Action, cx: &App) -> Stateful<Div> {
    let p = cx.theme().palette;
    let label: SharedString = message(locale, "preview.open").into();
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
    .tooltip(move |_, cx: &mut App| cx.new(|_| TextTooltip(label.clone())).into())
    .hover(move |style| style.text_color(p.alias_label_primary))
}

/// Composer plan-mode status.
///
/// `active` and `pending` are the host projection, not client optimism; the
/// effective target is their XOR. `leaving` is the local in-flight `/plan off`
/// promise state. Failure details stay unlocalized and are exposed as the
/// error tooltip, while the visible failure line uses plan-owned copy.
#[allow(clippy::too_many_arguments)]
pub fn mode_chip(
    active: bool,
    pending: bool,
    locked: bool,
    leaving: bool,
    failure: Option<&str>,
    locale: Locale,
    exit_plan: Action,
    cx: &App,
) -> Option<Div> {
    if !chip_target(active, pending) {
        return None;
    }
    let disabled = locked || leaving;
    let p = cx.theme().palette;
    let hover_fill = mix(
        p.alias_state_business_tertiary,
        p.alias_state_business_primary,
        0.06,
    );
    let mut rest = div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(icon("plan-outline").size(14.));
    let mut close = div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .opacity(0.)
        .child(icon("close-circle-fill").size(14.));
    if !disabled {
        rest = rest.group_hover("plan-mode-chip", |style| style.opacity(0.));
        close = close.group_hover("plan-mode-chip", |style| style.opacity(1.));
    }
    let chip = div()
        .group("plan-mode-chip")
        .flex()
        .items_center()
        .h(px(28.))
        .min_w(px(34.))
        .gap(px(4.))
        .px(px(8.))
        .rounded(px(radius::SM))
        .bg(p.alias_state_business_tertiary)
        .text_color(p.alias_state_business_primary)
        .text_size(px(13.))
        .line_height(px(20.))
        .font_weight(FontWeight::MEDIUM)
        .child(
            div()
                .relative()
                .flex_none()
                .size(px(14.))
                .child(rest)
                .child(close),
        )
        .child(message(locale, "chip.label"));
    let title: SharedString = message(locale, "chip.on.title").into();
    let chip = if disabled {
        chip.opacity(0.6).into_any_element()
    } else {
        press(chip, "plan-mode-exit", exit_plan, cx)
            .tooltip(move |_, cx: &mut App| cx.new(|_| TextTooltip(title.clone())).into())
            .hover(move |style| style.bg(hover_fill))
            .into_any_element()
    };
    Some(
        div()
            .flex()
            .gap(px(6.))
            .items_center()
            .child(chip)
            .children(failure.map(|reason| {
                let reason: SharedString = reason.to_owned().into();
                div()
                    .id("plan-exit-failure")
                    .text_color(p.alias_state_error_primary)
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .tooltip(move |_, cx: &mut App| cx.new(|_| TextTooltip(reason.clone())).into())
                    .child(message(locale, "chip.exitFailed"))
            })),
    )
}

/// Complete Markdown document shown by the sidebar, with a call id only when
/// it came from durable history. Temporary review documents intentionally do
/// not acquire one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreviewDocument<'a> {
    pub title: &'a str,
    pub markdown: &'a str,
    pub call_id: Option<&'a str>,
}

pub fn logged_document(plan: &Plan) -> PreviewDocument<'_> {
    PreviewDocument {
        title: &plan.title,
        markdown: &plan.markdown,
        call_id: Some(&plan.call_id),
    }
}

pub fn temporary_document(document: &super::plugin::PlanDocumentParams) -> PreviewDocument<'_> {
    PreviewDocument {
        title: &document.title,
        markdown: &document.markdown,
        call_id: None,
    }
}

/// Resource states relevant to the TypeScript preview branch order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceStatus {
    None,
    Loading,
    Ready,
    Failed,
}

pub enum Preview<'a> {
    Ready(PreviewDocument<'a>),
    Loading,
    Failed(Option<&'a str>),
    Unavailable,
    Expired,
}

/// Apply `PlanPreview`'s exact branch order: any document wins; temporary
/// absence is expired; otherwise resource `none`, failure, and loading states
/// decide in that order.
pub fn preview_state<'a>(
    temporary: bool,
    temporary_document: Option<PreviewDocument<'a>>,
    resource_status: ResourceStatus,
    resource_document: Option<PreviewDocument<'a>>,
    failure: Option<&'a str>,
) -> Preview<'a> {
    if let Some(document) = temporary_document.or(resource_document) {
        return Preview::Ready(document);
    }
    if temporary {
        return Preview::Expired;
    }
    match resource_status {
        ResourceStatus::None => Preview::Unavailable,
        ResourceStatus::Failed => Preview::Failed(failure),
        ResourceStatus::Loading | ResourceStatus::Ready => Preview::Loading,
    }
}

/// Scrollable read-only Markdown preview. The caller supplies the shared native
/// Markdown renderer so this crate does not duplicate the document implementation.
pub fn preview(
    state: Preview<'_>,
    compact: bool,
    locale: Locale,
    markdown: impl FnOnce(&str) -> AnyElement,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let root = div().id("plan-preview").size_full().overflow_y_scroll();
    if let Preview::Ready(document) = state {
        return root
            .pt(px(if compact { 16. } else { 20. }))
            .px(px(if compact { 18. } else { 24. }))
            .pb(px(if compact { 32. } else { 40. }))
            .text_color(p.alias_label_primary)
            .text_size(px(14.))
            .line_height(px(24.5))
            .child(markdown(document.markdown));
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

/// Sidebar tab label: decorative file icon followed by the recovered document
/// heading, or the initial localized tab title while history loads.
pub fn title(text: impl Into<SharedString>, cx: &App) -> Div {
    let p = cx.theme().palette;
    div()
        .flex()
        .items_center()
        .gap(px(4.))
        .min_w_0()
        .child(
            icon("deliver-doc")
                .size(16.)
                .color(p.static_neutral_bluish_300),
        )
        .child(truncated(text.into()))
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

    #[test]
    fn chip_projection_target_is_xor() {
        assert!(chip_target(true, false));
        assert!(chip_target(false, true));
        assert!(!chip_target(false, false));
        assert!(!chip_target(true, true));
    }
}
