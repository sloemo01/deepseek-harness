use std::rc::Rc;

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{self, AnyElement, App, Window, div, px};
use dsh_ui_prelude::metrics::radius;
use dsh_ui_prelude::{ActiveTheme, FocusRing, icon};

use super::dialog::FeedbackDialogState;
use super::locales::FeedbackCopy;
use super::types::{FeedbackCategory, MessageFeedbackRating};

pub type UiAction = Rc<dyn Fn(&mut Window, &mut App)>;
pub type RatingAction = Rc<dyn Fn(MessageFeedbackRating, &mut Window, &mut App)>;
pub type CategoryAction = Rc<dyn Fn(Option<FeedbackCategory>, &mut Window, &mut App)>;

fn action_button(
    id: &'static str,
    label: &'static str,
    glyph: &'static str,
    active: bool,
    pending: bool,
    rating: MessageFeedbackRating,
    choose: RatingAction,
    seed: UiAction,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let color = if active {
        p.alias_label_primary
    } else {
        p.alias_label_tertiary
    };
    let mut element = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(28.0))
        .rounded(px(radius::SM))
        .text_color(color)
        .tooltip(move |_, cx| {
            let label = label.to_owned();
            cx.new(|_| FeedbackTooltip(label)).into()
        })
        .child(icon(glyph).size(16.0).color(color));
    if pending {
        element = element.cursor_default().opacity(0.55);
    } else {
        element = element
            .cursor_pointer()
            .focusable()
            .tab_index(0)
            .focus_ring(cx)
            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
            .on_click(move |_, window, cx| choose(rating, window, cx))
            .on_hover(move |hovering, window, cx| {
                if *hovering {
                    seed(window, cx)
                }
            });
    }
    element.into_any_element()
}

struct FeedbackTooltip(String);

impl Render for FeedbackTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(radius::SM))
            .bg(p.alias_tooltip_bg)
            .text_color(p.alias_tooltip_label)
            .text_size(px(12.0))
            .child(self.0.clone())
    }
}

/// Native message-level Like/Dislike controls. `rating` is the committed
/// rating; unrecorded choices open the dialog while a recorded matching rating retracts.
pub fn message_feedback_actions(
    rating: Option<MessageFeedbackRating>,
    pending: bool,
    failure: Option<String>,
    load_failed: bool,
    copy: FeedbackCopy,
    choose: RatingAction,
    seed: UiAction,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let like_label = if rating == Some(MessageFeedbackRating::Positive) {
        copy.action_like_active
    } else {
        copy.action_like
    };
    let dislike_label = if rating == Some(MessageFeedbackRating::Negative) {
        copy.action_dislike_active
    } else {
        copy.action_dislike
    };
    let mut row = div()
        .flex()
        .items_center()
        .gap(px(2.0))
        .child(action_button(
            "feedback-like",
            like_label,
            if rating == Some(MessageFeedbackRating::Positive) {
                "like-fill"
            } else {
                "like-outline"
            },
            rating == Some(MessageFeedbackRating::Positive),
            pending,
            MessageFeedbackRating::Positive,
            choose.clone(),
            seed.clone(),
            cx,
        ))
        .child(action_button(
            "feedback-dislike",
            dislike_label,
            if rating == Some(MessageFeedbackRating::Negative) {
                "dislike-fill"
            } else {
                "dislike-outline"
            },
            rating == Some(MessageFeedbackRating::Negative),
            pending,
            MessageFeedbackRating::Negative,
            choose,
            seed,
            cx,
        ));
    let notice = failure.or(if load_failed {
        Some(copy.error_load.to_owned())
    } else {
        None
    });
    if let Some(notice) = notice {
        row = row.child(
            div()
                .text_color(p.alias_state_error_primary)
                .text_size(px(12.0))
                .line_height(px(18.0))
                .child(notice),
        );
    }
    row.into_any_element()
}

fn chip(
    category: FeedbackCategory,
    selected: bool,
    disabled: bool,
    copy: FeedbackCopy,
    edit: CategoryAction,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let mut element = div()
        .id(("feedback-category", category as u32))
        .px(px(8.0))
        .h(px(26.0))
        .flex()
        .items_center()
        .rounded(px(radius::SM))
        .text_size(px(13.0))
        .line_height(px(18.0))
        .text_color(if selected {
            p.alias_label_primary
        } else {
            p.alias_label_secondary
        })
        .bg(if selected {
            p.alias_interactive_bg_active
        } else {
            p.alias_interactive_bg_hover
        })
        .child(copy.category(category));
    if !disabled {
        element = element
            .cursor_pointer()
            .on_click(move |_, window, cx| edit((!selected).then_some(category), window, cx));
    } else {
        element = element.cursor_default().opacity(0.6);
    }
    element.into_any_element()
}

/// Native overlay presentation for the dialog plus success/failure notices.
/// Text editing is exposed through `text_edit` by the host composer adapter;
/// this function preserves the exact visible structure and state ownership.
pub fn feedback_dialog(
    state: &FeedbackDialogState,
    copy: FeedbackCopy,
    edit_category: CategoryAction,
    submit: UiAction,
    dismiss: UiAction,
    failure: Option<String>,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let mut root = div().flex().flex_col().gap(px(8.0));
    if state.toast > 0 && failure.is_none() {
        root = root.child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .h(px(36.0))
                .px(px(14.0))
                .rounded(px(16.0))
                .bg(p.alias_toast_bg)
                .text_color(p.alias_toast_label)
                .text_size(px(14.0))
                .child(copy.toast_recorded),
        );
    }
    if let Some(failure) = failure {
        root = root.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .h(px(36.0))
                .px(px(14.0))
                .rounded(px(16.0))
                .bg(p.alias_toast_bg)
                .text_color(p.alias_toast_label)
                .text_size(px(14.0))
                .child(
                    icon("warning-outline")
                        .size(16.0)
                        .color(p.alias_toast_label),
                )
                .child(failure),
        );
    }
    if state.target.is_some() {
        let categories = FeedbackCategory::ALL
            .into_iter()
            .map(|category| {
                chip(
                    category,
                    state.category == Some(category),
                    state.submitting,
                    copy,
                    edit_category.clone(),
                    cx,
                )
            })
            .collect::<Vec<_>>();
        root = root.child(
            div()
                .flex()
                .flex_col()
                .w(px(520.0))
                .max_w_full()
                .rounded(px(radius::LG))
                .bg(p.alias_bg_layer_2)
                .border(px(1.0))
                .border_color(p.alias_border_l2)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .px(px(16.0))
                        .h(px(48.0))
                        .border_b(px(0.5))
                        .border_color(p.alias_border_l2)
                        .text_color(p.alias_label_primary)
                        .text_size(px(15.0))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(div().flex_1().child(copy.dialog_title))
                        .child(
                            div()
                                .id("feedback-close")
                                .cursor_pointer()
                                .on_click(move |_, window, cx| dismiss(window, cx))
                                .child(
                                    icon("close-outline")
                                        .size(16.0)
                                        .color(p.alias_label_secondary),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.0))
                        .px(px(16.0))
                        .pt(px(14.0))
                        .children(categories),
                )
                .child(
                    div()
                        .m(px(16.0))
                        .min_h(px(128.0))
                        .p(px(10.0))
                        .rounded(px(radius::MD))
                        .bg(p.specific_input_major)
                        .text_color(if state.text.is_empty() {
                            p.alias_label_tertiary
                        } else {
                            p.alias_label_primary
                        })
                        .text_size(px(13.0))
                        .line_height(px(20.0))
                        .child(if state.text.is_empty() {
                            copy.dialog_hint.to_owned()
                        } else {
                            state.text.clone()
                        }),
                )
                .child(
                    div().flex().justify_end().px(px(16.0)).pb(px(16.0)).child(
                        div()
                            .id("feedback-submit")
                            .px(px(14.0))
                            .h(px(32.0))
                            .flex()
                            .items_center()
                            .rounded(px(radius::MD))
                            .bg(p.alias_button_primary_fill)
                            .text_color(p.alias_label_primary_inverted)
                            .text_size(px(13.0))
                            .when(state.submitting, |element| element.opacity(0.6))
                            .when(!state.submitting, |element| {
                                element
                                    .cursor_pointer()
                                    .on_click(move |_, window, cx| submit(window, cx))
                            })
                            .child(if state.submitting {
                                "Submitting"
                            } else {
                                "Submit"
                            }),
                    ),
                ),
        );
    }
    root.into_any_element()
}
