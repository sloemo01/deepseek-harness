//! Native GPUI presentation for the question composer, plan review, and reply bubble.
//!
//! Render functions translate the JSX node structure and CSS metrics. Interactive
//! behavior remains in `flow.rs` and the `PendingQuestion` carrier; callbacks are
//! synchronous dispatch seams supplied by the owning GPUI entity.

use std::rc::Rc;

use crate::units::u123c::contract::{
    PendingQuestion, PlanReview, QuestionAnswerChannel, QuestionCardSnapshot, QuestionDismissal,
    QuestionWaitState,
};
use crate::units::u123c::locales::{translate, translate_common, translate_seconds};
use crate::units::u123c::reply::{QuestionReplyData, reply_answer_values, reply_clipboard_text};
use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{self, AnyElement, App, Window, div, px};
use dsh_ui_prelude::metrics::radius;
use dsh_ui_prelude::{ActiveTheme, FocusRing, Locale, icon};

use super::flow::{
    BusyKind, ExpandedCopyId, QuestionFlowState, extract_markdown_plain_text,
    parse_recommended_label, wait_status_text,
};

pub type UiAction = Rc<dyn Fn(&mut Window, &mut App)>;
pub type LabelAction = Rc<dyn Fn(&str, &mut Window, &mut App)>;
pub type CopyToggleAction = Rc<dyn Fn(ExpandedCopyId, &mut Window, &mut App)>;

#[derive(Clone)]
pub struct QuestionFlowActions {
    pub choose: LabelAction,
    pub previous: UiAction,
    pub next: UiAction,
    pub continue_flow: UiAction,
    pub submit: UiAction,
    pub skip: UiAction,
    pub dismiss: UiAction,
    pub minimize: UiAction,
    pub take_time: UiAction,
    pub toggle_copy: CopyToggleAction,
}

fn palette_button(
    id: impl Into<gpui::ElementId>,
    label: String,
    primary: bool,
    disabled: bool,
    action: UiAction,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let mut el = div()
        .id(id)
        .min_h(px(32.0))
        .px(px(12.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(radius::MD))
        .border(px(1.0))
        .border_color(if primary {
            gpui::rgba(0x00000000)
        } else {
            p.alias_border_l2
        })
        .bg(if primary {
            p.alias_button_primary_fill
        } else {
            gpui::rgba(0x00000000)
        })
        .text_size(px(13.0))
        .line_height(px(18.0))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(if primary {
            p.alias_label_primary_inverted
        } else {
            p.alias_label_primary
        })
        .child(label);
    if disabled {
        el = el.opacity(0.55).cursor_default();
    } else {
        let key_action = action.clone();
        el = el
            .cursor_pointer()
            .focusable()
            .tab_index(0)
            .focus_ring(cx)
            .hover(move |style| {
                if primary {
                    style.bg(p.alias_button_primary_hover)
                } else {
                    style.bg(p.alias_interactive_bg_hover)
                }
            })
            .on_click(move |_, window, cx| action(window, cx))
            .on_key_down(move |event, window, cx| {
                if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    key_action(window, cx);
                }
            });
    }
    el.into_any_element()
}

fn icon_button(
    id: impl Into<gpui::ElementId>,
    aria_label: String,
    icon_name: &'static str,
    size: f32,
    disabled: bool,
    action: UiAction,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let mut el = div()
        .id(id)
        .relative()
        .size(px(24.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(radius::SM))
        .text_color(if disabled {
            p.alias_label_dimmed
        } else {
            p.alias_label_tertiary
        })
        .child(icon(icon_name).size(size))
        .child(
            div()
                .id(("aria", aria_label.len() as u64))
                .absolute()
                .size(px(0.0))
                .overflow_hidden()
                .invisible()
                .child(aria_label),
        );
    if disabled {
        el = el.cursor_default();
    } else {
        let key_action = action.clone();
        el = el
            .cursor_pointer()
            .focusable()
            .tab_index(0)
            .focus_ring(cx)
            .hover(move |style| {
                style
                    .bg(p.alias_interactive_bg_hover)
                    .text_color(p.alias_label_primary)
            })
            .on_click(move |_, window, cx| action(window, cx))
            .on_key_down(move |event, window, cx| {
                if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    key_action(window, cx);
                }
            });
    }
    el.into_any_element()
}

fn option_indicator(
    multi: bool,
    selected: bool,
    number: usize,
    edit: bool,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let mut indicator = div()
        .size(px(20.0))
        .mt(px(2.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(radius::XS))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .font_weight(gpui::FontWeight::MEDIUM);
    if multi {
        indicator = indicator.child(
            div()
                .size(px(14.0))
                .rounded(px(radius::XS))
                .border(px(0.5))
                .border_color(if selected {
                    p.alias_label_primary
                } else {
                    p.alias_border_l4
                })
                .bg(if selected {
                    p.alias_label_primary
                } else {
                    gpui::rgba(0x00000000)
                })
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.alias_label_primary_inverted)
                .children(selected.then(|| icon("check-outline").size(12.0).into_any_element())),
        );
    } else {
        indicator = indicator
            .bg(p.alias_bg_module_platform)
            .text_color(p.alias_label_secondary)
            .child(if edit {
                icon("edit-outline").size(12.0).into_any_element()
            } else {
                div().child(number.to_string()).into_any_element()
            });
    }
    indicator.into_any_element()
}

fn wait_controls(
    card: &QuestionCardSnapshot,
    review: bool,
    locale: Locale,
    take_time: UiAction,
    cx: &App,
) -> Vec<AnyElement> {
    let p = cx.theme().palette;
    let mut out = Vec::new();
    if let Some(countdown) = card.countdown
        && !matches!(
            card.wait_state,
            QuestionWaitState::Waiting | QuestionWaitState::Editing | QuestionWaitState::Continued
        )
    {
        out.push(
            div()
                .text_size(px(12.0))
                .line_height(px(24.0))
                .text_color(p.alias_label_secondary)
                .child(translate_seconds(
                    locale,
                    if countdown.running {
                        "wait.countdown"
                    } else {
                        "wait.paused"
                    },
                    countdown.remaining_ms.div_ceil(1_000),
                ))
                .into_any_element(),
        );
        out.push(palette_button(
            "question-take-time",
            translate(locale, "wait.takeTime").to_owned(),
            false,
            false,
            take_time,
            cx,
        ));
    }
    if let Some(text) =
        wait_status_text(locale, card.countdown, card.wait_state, card.state, review)
        && (review
            || card.state == crate::units::u123c::contract::UserQuestionState::Continued
            || matches!(
                card.wait_state,
                QuestionWaitState::Waiting | QuestionWaitState::Editing
            ))
    {
        out.push(
            div()
                .text_size(px(12.0))
                .line_height(px(24.0))
                .text_color(p.alias_label_secondary)
                .child(text)
                .into_any_element(),
        );
    }
    out
}

/// Generic multi-question card. The structure follows `QuestionComposer.tsx`:
/// header, scrollable question/detail/option surface, then pager/status/actions.
pub fn question_composer_view(
    pending: &PendingQuestion,
    state: &QuestionFlowState,
    card: &QuestionCardSnapshot,
    locale: Locale,
    max_height: f32,
    compact: bool,
    answer_focus: Option<&gpui::FocusHandle>,
    answer_scroll: &gpui::ScrollHandle,
    custom_editor: Option<AnyElement>,
    actions: QuestionFlowActions,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    if state.questions.is_empty() {
        return div().into_any_element();
    }
    let index = state.index.min(state.questions.len() - 1);
    let question = &state.questions[index];
    let draft = &state.drafts[index];
    let locked = state.locked();
    let expanded = state.expanded_copies();
    let title_size = if compact { 15.0 } else { 16.0 };
    let title_height = if compact { 21.0 } else { 22.0 };
    let mut header_left = div().flex_1().min_w(px(0.0)).flex().flex_col();
    if let Some(header) = &question.header {
        header_left = header_left.child(
            div()
                .mb(px(5.0))
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(p.alias_label_tertiary)
                .child(header.clone()),
        );
    }
    if state.minimized {
        header_left = header_left.child(
            div()
                .text_size(px(title_size))
                .line_height(px(title_height))
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(question.question.clone()),
        );
    }

    let mut header_actions = div()
        .flex()
        .items_center()
        .gap(px(4.0))
        .flex_shrink_0()
        .children(wait_controls(
            card,
            state.review,
            locale,
            actions.take_time.clone(),
            cx,
        ));
    header_actions = header_actions
        .child(icon_button(
            "question-minimize",
            translate(
                locale,
                if state.minimized {
                    "nav.maximize"
                } else {
                    "nav.minimize"
                },
            )
            .to_owned(),
            if state.minimized {
                "chevron-up-outline"
            } else {
                "chevron-down-outline"
            },
            18.0,
            state.busy.is_some(),
            actions.minimize.clone(),
            cx,
        ))
        .child(icon_button(
            "question-dismiss",
            translate(
                locale,
                if pending.dismissal == QuestionDismissal::Hide {
                    "nav.close"
                } else {
                    "nav.cancel"
                },
            )
            .to_owned(),
            "close-outline",
            15.0,
            state.busy.is_some(),
            actions.dismiss.clone(),
            cx,
        ));

    if state.minimized {
        return div()
            .flex()
            .justify_center()
            .px(px(16.0))
            .pt(px(6.0))
            .pb(px(10.0))
            .child(
                div()
                    .w_full()
                    .max_w(px(748.0))
                    .rounded(px(radius::XL))
                    .bg(p.specific_input_major)
                    .shadow(cx.theme().elevation_panel(p.alias_border_l2_darkmode_thin))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .justify_between()
                            .gap(px(16.0))
                            .pl(px(if compact { 18.0 } else { 24.0 }))
                            .pr(px(if compact { 12.0 } else { 20.0 }))
                            .pt(px(if compact { 10.0 } else { 20.0 }))
                            .pb(px(14.0))
                            .child(header_left)
                            .child(header_actions),
                    ),
            )
            .into_any_element();
    }

    let question_expanded = expanded.contains(&ExpandedCopyId::Question);
    let mut body = div()
        .id(("question-body", index as u64))
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(answer_scroll);
    if let Some(focus) = answer_focus {
        body = body.track_focus(focus);
    }
    body = body.child(
        div()
            .flex()
            .items_start()
            .mt(px(5.0))
            .mx(px(24.0))
            .pb(if question_expanded { px(24.0) } else { px(0.0) })
            .child(
                div()
                    .flex_1()
                    .max_h(if question_expanded {
                        px(520.0)
                    } else {
                        px(68.0)
                    })
                    .overflow_hidden()
                    .text_size(px(title_size))
                    .line_height(px(title_height))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(question.question.clone()),
            )
            .child(icon_button(
                "question-copy-toggle",
                translate(
                    locale,
                    if question_expanded {
                        "text.collapse"
                    } else {
                        "text.expand"
                    },
                )
                .to_owned(),
                if question_expanded {
                    "chevron-up-outline"
                } else {
                    "chevron-down-outline"
                },
                16.0,
                false,
                {
                    let toggle = actions.toggle_copy.clone();
                    Rc::new(move |w, c| toggle(ExpandedCopyId::Question, w, c))
                },
                cx,
            )),
    );

    if let Some(detail) = &question.detail {
        body = body.child(
            div()
                .mx(px(24.0))
                .mb(px(8.0))
                .text_size(px(14.0))
                .line_height(px(22.0))
                .text_color(p.alias_label_secondary)
                .child(detail.clone()),
        );
    }

    let mut options = div()
        .flex()
        .flex_col()
        .gap(px(1.0))
        .mt(px(8.0))
        .px(px(if compact { 8.0 } else { 12.0 }))
        .py(px(4.0));
    for (option_index, option) in question.options.iter().enumerate() {
        let selected = draft.selected.iter().any(|label| label == &option.label);
        let (display_label, recommended) = parse_recommended_label(&option.label);
        let copy_id = ExpandedCopyId::Option(option_index);
        let description_expanded = expanded.contains(&copy_id);
        let choose = actions.choose.clone();
        let submit_key = actions.submit.clone();
        let raw_label = option.label.clone();
        let mut row = div()
            .id(("question-option", option_index as u64))
            .relative()
            .w_full()
            .min_h(px(40.0))
            .flex_shrink_0()
            .rounded(px(radius::MD))
            .border(px(0.5))
            .border_color(if selected && !question.multi_select {
                p.alias_border_l2
            } else {
                gpui::rgba(0x00000000)
            })
            .bg(if selected && !question.multi_select {
                p.alias_interactive_bg_hover
            } else {
                gpui::rgba(0x00000000)
            })
            .child(
                div()
                    .id(("question-option-focus", option_index as u64))
                    .flex()
                    .items_start()
                    .gap(px(8.0))
                    .w_full()
                    .min_h(px(40.0))
                    .pl(px(if compact { 6.0 } else { 8.0 }))
                    .pr(px(if compact { 6.0 } else { 12.0 }))
                    .py(px(8.0))
                    .pb(if description_expanded {
                        px(32.0)
                    } else {
                        px(8.0)
                    })
                    .cursor_pointer()
                    .focusable()
                    .tab_index(0)
                    .focus_ring(cx)
                    .on_click(move |_, window, cx| {
                        if !locked {
                            choose(&raw_label, window, cx)
                        }
                    })
                    .on_key_down(move |event, window, cx| {
                        if !locked && !event.is_held && event.keystroke.key.as_str() == "enter" {
                            cx.stop_propagation();
                            submit_key(window, cx);
                        }
                    })
                    .child(option_indicator(
                        question.multi_select,
                        selected,
                        option_index + 1,
                        false,
                        cx,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_baseline()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(px(14.0))
                                            .line_height(px(24.0))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .child(display_label),
                                    )
                                    .children(recommended.then(|| {
                                        div()
                                            .px(px(4.0))
                                            .rounded(px(radius::XS))
                                            .bg(p.specific_sidebar_nav_item_active_accent)
                                            .text_color(p.alias_button_info_fill)
                                            .text_size(px(11.0))
                                            .line_height(px(18.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .child(translate(locale, "option.recommended"))
                                            .into_any_element()
                                    })),
                            )
                            .children(
                                option
                                    .description
                                    .as_ref()
                                    .filter(|d| !d.trim().is_empty())
                                    .map(|description| {
                                        div()
                                            .max_h(if description_expanded {
                                                px(520.0)
                                            } else {
                                                px(42.0)
                                            })
                                            .overflow_hidden()
                                            .text_size(px(13.0))
                                            .line_height(px(20.0))
                                            .text_color(p.alias_label_tertiary)
                                            .child(description.clone())
                                            .into_any_element()
                                    }),
                            ),
                    ),
            );
        if option
            .description
            .as_ref()
            .is_some_and(|d| !d.trim().is_empty())
        {
            let toggle = actions.toggle_copy.clone();
            row = row.child(
                div()
                    .absolute()
                    .right(px(if compact { 2.0 } else { 8.0 }))
                    .bottom(px(6.0))
                    .child(icon_button(
                        ("question-option-toggle", option_index as u64),
                        translate(
                            locale,
                            if description_expanded {
                                "text.collapse"
                            } else {
                                "text.expand"
                            },
                        )
                        .to_owned(),
                        if description_expanded {
                            "chevron-up-outline"
                        } else {
                            "chevron-down-outline"
                        },
                        16.0,
                        false,
                        Rc::new(move |w, c| toggle(copy_id, w, c)),
                        cx,
                    )),
            );
        }
        options = options.child(row);
    }

    if state.review && draft.skipped {
        options = options.child(
            div()
                .px(px(12.0))
                .py(px(8.0))
                .text_size(px(14.0))
                .line_height(px(24.0))
                .text_color(p.alias_label_tertiary)
                .child(translate(locale, "review.skipped")),
        );
    }

    if !state.review || !draft.custom.is_empty() {
        let custom_content = custom_editor.unwrap_or_else(|| {
            div()
                .w_full()
                .min_h(px(24.0))
                .text_size(px(14.0))
                .line_height(px(24.0))
                .text_color(if draft.custom.is_empty() {
                    p.alias_label_caption
                } else {
                    p.alias_label_primary
                })
                .child(if draft.custom.is_empty() {
                    translate(locale, "custom.placeholder").to_owned()
                } else {
                    draft.custom.clone()
                })
                .into_any_element()
        });
        if question.options.is_empty() {
            options = options.child(
                div()
                    .min_h(px(64.0))
                    .mx(px(12.0))
                    .rounded(px(radius::LG))
                    .border(px(0.5))
                    .border_color(p.alias_border_l4)
                    .bg(p.alias_bg_module_platform)
                    .px(px(12.0))
                    .py(px(8.0))
                    .child(
                        div()
                            .id(("custom-input-scroll", index as u64))
                            .w_full()
                            .max_h(px(144.0))
                            .overflow_y_scroll()
                            .child(custom_content),
                    ),
            );
        } else {
            options = options.child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.0))
                    .min_h(px(40.0))
                    .pl(px(if compact { 6.0 } else { 8.0 }))
                    .pr(px(if compact { 6.0 } else { 12.0 }))
                    .py(px(8.0))
                    .rounded(px(radius::MD))
                    .border(px(0.5))
                    .border_color(if !draft.custom.is_empty() {
                        p.alias_border_l2
                    } else {
                        gpui::rgba(0x00000000)
                    })
                    .bg(if !draft.custom.is_empty() {
                        p.alias_interactive_bg_hover
                    } else {
                        gpui::rgba(0x00000000)
                    })
                    .child(option_indicator(
                        question.multi_select,
                        !draft.custom.is_empty(),
                        0,
                        true,
                        cx,
                    ))
                    .child(
                        div()
                            .id(("custom-input-scroll", index as u64))
                            .flex_1()
                            .min_w(px(0.0))
                            .max_h(px(144.0))
                            .overflow_y_scroll()
                            .child(custom_content),
                    ),
            );
        }
    }
    body = body.child(options);

    let last = index + 1 == state.questions.len();
    let can_submit = card.channel != QuestionAnswerChannel::None;
    let feedback = state
        .feedback
        .as_ref()
        .map(|feedback| feedback.render(locale));
    let footer_base = div().flex();
    let footer_base = if compact {
        footer_base.items_end()
    } else {
        footer_base.items_center()
    };
    let footer = footer_base
        .justify_between()
        .gap(px(12.0))
        .flex_shrink_0()
        .mt(px(12.0))
        .pl(px(if compact { 10.0 } else { 19.0 }))
        .pr(px(if compact { 10.0 } else { 24.0 }))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(icon_button(
                    "question-prev",
                    translate(locale, "nav.prev").to_owned(),
                    "chevron-left-outline",
                    16.0,
                    index == 0 || state.busy.is_some(),
                    actions.previous.clone(),
                    cx,
                ))
                .child(
                    div()
                        .px(px(4.0))
                        .text_size(px(14.0))
                        .line_height(px(24.0))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(p.alias_label_secondary)
                        .child(format!("{} / {}", index + 1, state.questions.len())),
                )
                .child(icon_button(
                    "question-next",
                    translate(locale, "nav.next").to_owned(),
                    "chevron-right-outline",
                    16.0,
                    last || state.busy.is_some(),
                    actions.next.clone(),
                    cx,
                )),
        )
        .child(
            div()
                .flex_1()
                .min_h(px(16.0))
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(p.alias_state_error_primary)
                .text_align(gpui::TextAlign::Right)
                .child(feedback.unwrap_or_default()),
        )
        .children((!state.review).then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .flex_shrink_0()
                .child(palette_button(
                    "question-skip",
                    translate(locale, "action.skip").to_owned(),
                    false,
                    state.busy.is_some(),
                    actions.skip.clone(),
                    cx,
                ))
                .child(palette_button(
                    "question-continue",
                    if state.busy == Some(BusyKind::Answer) {
                        // `submitting` is a shared common-locale key in the web UI; keep a
                        // visible native fallback where the catalog adapter is absent.
                        translate_common(locale, "submitting").to_owned()
                    } else if last {
                        translate_common(locale, "submit").to_owned()
                    } else {
                        translate(locale, "action.next").to_owned()
                    },
                    true,
                    state.busy.is_some()
                        || draft.selected.is_empty() && draft.custom.trim().is_empty()
                        || last && !can_submit,
                    actions.continue_flow.clone(),
                    cx,
                ))
                .into_any_element()
        }));

    div()
        .id("question-composer")
        .flex()
        .justify_center()
        .px(px(16.0))
        .pt(px(6.0))
        .pb(px(10.0))
        .child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .max_w(px(748.0))
                .max_h(px(max_height))
                .pb(px(10.0))
                .rounded(px(radius::XL))
                .bg(p.specific_input_major)
                .shadow(cx.theme().elevation_panel(p.alias_border_l2_darkmode_thin))
                .overflow_hidden()
                .child(
                    div()
                        .flex()
                        .items_start()
                        .justify_between()
                        .gap(px(16.0))
                        .flex_shrink_0()
                        .pl(px(if compact { 18.0 } else { 24.0 }))
                        .pr(px(if compact { 12.0 } else { 20.0 }))
                        .pt(px(if compact { 10.0 } else { 20.0 }))
                        .child(header_left)
                        .child(header_actions),
                )
                .child(body)
                .child(footer),
        )
        .into_any_element()
}

/// Plan-review takeover: tinted strip, markdown summary, discuss action, and verbatim approve option.
pub fn plan_review_panel(
    pending: &PendingQuestion,
    review: &PlanReview,
    busy: bool,
    error: Option<String>,
    locale: Locale,
    decide: LabelAction,
    discuss: UiAction,
    preview_actions: Option<AnyElement>,
    compact: bool,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let title = extract_markdown_plain_text(&review.plan, false);
    let description = extract_markdown_plain_text(&review.plan, true);
    let description = (description != title && !description.is_empty()).then_some(description);
    let approve_label = review.approve.label.clone();
    let decide_approve = decide.clone();
    div()
        .id("plan-review")
        .flex()
        .justify_center()
        .px(px(16.0))
        .pt(px(6.0))
        .pb(px(10.0))
        .child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .max_w(px(748.0))
                .overflow_hidden()
                .rounded(px(radius::XL))
                .bg(p.specific_input_major)
                .shadow(cx.theme().elevation_panel(p.alias_border_l2))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(16.0))
                        .py(px(12.0))
                        .bg(p.alias_state_warn_tertiary)
                        .text_color(p.alias_state_warn_primary)
                        .text_size(px(14.0))
                        .line_height(px(20.0))
                        .child(div().size(px(8.0)).rounded_full().bg(if busy {
                            p.alias_state_business_primary
                        } else {
                            p.alias_state_warn_primary
                        }))
                        .child(translate(locale, "plan.header"))
                        .child(div().flex_1())
                        .children(preview_actions),
                )
                .child(
                    div()
                        .px(px(16.0))
                        .pt(px(14.0))
                        .pb(px(12.0))
                        .child(
                            div()
                                .overflow_hidden()
                                .text_size(px(15.0))
                                .line_height(px(22.0))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(title),
                        )
                        .children(description.map(|description| {
                            div()
                                .mt(px(8.0))
                                .max_h(px(48.0))
                                .overflow_hidden()
                                .text_size(px(14.0))
                                .line_height(px(24.0))
                                .text_color(p.alias_label_secondary)
                                .child(description)
                                .into_any_element()
                        })),
                )
                .child(
                    div()
                        .flex()
                        .when(compact, |footer| footer.items_end())
                        .when(!compact, |footer| footer.items_center())
                        .justify_between()
                        .gap(px(12.0))
                        .pl(px(if compact { 12.0 } else { 16.0 }))
                        .pr(px(if compact { 12.0 } else { 16.0 }))
                        .pt(px(8.0))
                        .pb(px(if compact { 10.0 } else { 12.0 }))
                        .child(
                            div()
                                .min_h(px(16.0))
                                .text_size(px(11.0))
                                .line_height(px(16.0))
                                .text_color(p.alias_state_error_primary)
                                .child(error.unwrap_or_default()),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(palette_button(
                                    "plan-discuss",
                                    translate(locale, "plan.discuss").to_owned(),
                                    false,
                                    busy,
                                    discuss,
                                    cx,
                                ))
                                .child(palette_button(
                                    "plan-approve",
                                    translate(locale, "plan.approve").to_owned(),
                                    true,
                                    busy,
                                    Rc::new(move |w, c| decide_approve(&approve_label, w, c)),
                                    cx,
                                )),
                        ),
                ),
        )
        .into_any_element()
}

fn reply_time_text(time_ms: u64) -> String {
    dsh_prelude::chrono::DateTime::from_timestamp_millis(time_ms as i64)
        .map(|time| {
            time.with_timezone(&dsh_prelude::chrono::Local)
                .format("%H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

/// Settled question batch rendered in the right-aligned user-message position.
pub fn question_reply_bubble(
    data: &QuestionReplyData,
    locale: Locale,
    copied: bool,
    copy: UiAction,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let mut content = div().flex().flex_col().gap(px(12.0));
    if data.questions.is_empty() {
        content = content.child(div().child(data.text.clone()));
    } else {
        for question in &data.questions {
            let values = reply_answer_values(data, &question.id);
            content = content.child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .text_color(p.alias_label_secondary)
                            .children(
                                question
                                    .header
                                    .as_ref()
                                    .filter(|header| *header != &question.question)
                                    .map(|header| {
                                        div()
                                            .text_size(px(13.0))
                                            .child(header.clone())
                                            .into_any_element()
                                    }),
                            )
                            .child(div().child(question.question.clone())),
                    )
                    .child(div().mt(px(4.0)).child(if values.is_empty() {
                        translate(locale, "reply.skipped").to_owned()
                    } else {
                        values.join(", ")
                    })),
            );
        }
    }
    div()
        .id(("question-reply", data.call_id.len() as u64))
        .flex()
        .flex_col()
        .items_end()
        .gap(px(6.0))
        .child(
            div().max_w(px(525.0)).min_w(px(0.0)).child(
                div()
                    .rounded(px(radius::LG))
                    .bg(p.alias_interactive_bg_active)
                    .text_color(p.alias_label_primary)
                    .px(px(12.0))
                    .py(px(10.0))
                    .child(content),
            ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .h(px(28.0))
                .pr(px(4.0))
                .text_color(p.alias_label_tertiary)
                .child(
                    div()
                        .pr(px(4.0))
                        .text_size(px(13.0))
                        .line_height(px(24.0))
                        .child(reply_time_text(data.time)),
                )
                .child(icon_button(
                    "question-reply-copy",
                    translate_common(locale, if copied { "copied" } else { "copy" }).to_owned(),
                    if copied {
                        "check-outline"
                    } else {
                        "copy-outline"
                    },
                    15.0,
                    false,
                    copy,
                    cx,
                )),
        )
        .into_any_element()
}

/// Clipboard projection convenience for adapters wiring the reply copy button.
pub fn question_reply_clipboard(data: &QuestionReplyData, locale: Locale) -> String {
    reply_clipboard_text(data, locale)
}
