//! Migration unit `u123a` for `packages/client/ui-user-questions`.
//!
//! Native pending-question domain and GPUI composer/reply presentation. The
//! module owns plan-review narrowing, recommended-option parsing, draft
//! validation/restoration, answer completeness rules, wait-state copy, reply
//! projection/clipboard text, and the visible question composer structure.

pub mod locales;

use std::collections::HashSet;
use std::rc::Rc;

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{self, AnyElement, App, Window, div, px};
use dsh_ui_prelude::metrics::radius;
use dsh_ui_prelude::{ActiveTheme, FocusRing, Locale, icon};
use locales::translate;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionOption {
    pub label: String,
    pub description: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionItem {
    pub id: String,
    pub question: String,
    pub header: Option<String>,
    pub detail: Option<String>,
    pub options: Vec<QuestionOption>,
    pub multi_select: bool,
    pub intent: Option<QuestionIntent>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanReviewIntent {
    pub approve: String,
    pub call_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuestionIntent {
    PlanReview(PlanReviewIntent),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanReview {
    pub id: String,
    pub question: String,
    pub plan: String,
    pub call_id: Option<String>,
    pub approve: QuestionOption,
    pub decline: Option<QuestionOption>,
}

/// Narrow a batch to the one renderable plan-review presentation. Larger or
/// ambiguous batches deliberately stay in the generic question flow.
pub fn plan_review_of(questions: &[QuestionItem]) -> Option<PlanReview> {
    let [question] = questions else { return None };
    let Some(QuestionIntent::PlanReview(intent)) = &question.intent else {
        return None;
    };
    if question.multi_select || question.options.len() > 2 {
        return None;
    }
    let approve = question
        .options
        .iter()
        .find(|option| option.label == intent.approve)?
        .clone();
    let decline = question
        .options
        .iter()
        .find(|option| option.label != intent.approve)
        .cloned();
    Some(PlanReview {
        id: question.id.clone(),
        question: question.question.clone(),
        plan: question.detail.clone()?,
        call_id: intent.call_id.clone(),
        approve,
        decline,
    })
}

/// Split the conventional recommendation suffix without changing answer value.
pub fn parse_recommended_label(label: &str) -> (String, bool) {
    let trimmed = label.trim_end();
    for suffix in ["(recommended)", "（recommended）", "(推荐)", "（推荐）"] {
        if trimmed
            .to_ascii_lowercase()
            .ends_with(&suffix.to_ascii_lowercase())
        {
            return (
                trimmed[..trimmed.len() - suffix.len()]
                    .trim_end()
                    .to_owned(),
                true,
            );
        }
    }
    (label.to_owned(), false)
}

/// Implicit draft selection still submitted: every marked multi-select choice,
/// or a marked first single-select choice.
pub fn recommended_options(question: &QuestionItem) -> Vec<String> {
    let labels = question.options.iter().map(|option| option.label.clone());
    let candidates: Vec<String> = if question.multi_select {
        labels.collect()
    } else {
        labels.take(1).collect()
    };
    candidates
        .into_iter()
        .filter(|label| parse_recommended_label(label).1)
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QuestionDraftAnswer {
    pub selected: Vec<String>,
    pub custom: String,
    pub skipped: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DraftWait {
    Editing,
    Waiting,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionDraftProgress {
    pub index: usize,
    pub drafts: Vec<QuestionDraftAnswer>,
    pub wait: Option<DraftWait>,
}

/// Accept persisted progress only when it still describes this exact batch shape.
pub fn valid_question_draft_progress(
    index: i64,
    drafts: Vec<Option<QuestionDraftAnswer>>,
    wait: Option<DraftWait>,
    question_count: usize,
) -> Option<QuestionDraftProgress> {
    if index < 0 || index as usize >= question_count || drafts.len() != question_count {
        return None;
    }
    Some(QuestionDraftProgress {
        index: index as usize,
        drafts: drafts.into_iter().collect::<Option<Vec<_>>>()?,
        wait,
    })
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QuestionAnswerItem {
    pub id: String,
    pub selected: Vec<String>,
    pub custom: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QuestionAnswer {
    pub answers: Vec<QuestionAnswerItem>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValidationError {
    Incomplete,
    Unanswered,
    Unavailable,
    Resubmit,
}

impl ValidationError {
    pub fn key(self) -> &'static str {
        match self {
            Self::Incomplete => "error.incomplete",
            Self::Unanswered => "error.unanswered",
            Self::Unavailable => "error.unavailable",
            Self::Resubmit => "error.resubmit",
        }
    }
}

fn question_answered(question: &QuestionItem, draft: &QuestionDraftAnswer) -> bool {
    if draft.skipped {
        return true;
    }
    if !draft.custom.trim().is_empty() {
        return true;
    }
    if question.options.is_empty() {
        return false;
    }
    !draft.selected.is_empty()
}

/// Validate every draft before settlement. Required selected labels must be
/// verbatim option labels; multi-select may combine several, single-select one.
pub fn validate_answer_batch(
    questions: &[QuestionItem],
    drafts: &[QuestionDraftAnswer],
) -> Result<QuestionAnswer, ValidationError> {
    if questions.len() != drafts.len() {
        return Err(ValidationError::Incomplete);
    }
    let mut answers = Vec::with_capacity(questions.len());
    for (question, draft) in questions.iter().zip(drafts) {
        if !question_answered(question, draft) {
            return Err(ValidationError::Unanswered);
        }
        let option_labels = question
            .options
            .iter()
            .map(|option| option.label.as_str())
            .collect::<HashSet<_>>();
        if draft
            .selected
            .iter()
            .any(|label| !option_labels.contains(label.as_str()))
            || (!question.multi_select && draft.selected.len() > 1)
        {
            return Err(ValidationError::Incomplete);
        }
        let custom = draft.custom.trim();
        answers.push(QuestionAnswerItem {
            id: question.id.clone(),
            selected: if draft.skipped {
                Vec::new()
            } else {
                draft.selected.clone()
            },
            custom: (!draft.skipped && !custom.is_empty()).then(|| draft.custom.clone()),
        });
    }
    Ok(QuestionAnswer { answers })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitState {
    Counting,
    Paused,
    Held,
    Continued,
}

/// Format the countdown/notice copy exactly through the active locale.
pub fn wait_text(locale: Locale, state: WaitState, seconds: u64) -> &'static str {
    let key = match state {
        WaitState::Counting => "wait.countdown",
        WaitState::Paused => "wait.paused",
        WaitState::Held => return translate(locale, "wait.held"),
        WaitState::Continued => return translate(locale, "wait.continued"),
    };
    // Formatting at render time keeps already-visible feedback locale-following.
    // The returned value is static only for non-parameterized states; callers use
    // `format_wait_text` for parameterized states.
    let _ = (key, seconds);
    translate(locale, key)
}

pub fn format_wait_text(locale: Locale, state: WaitState, seconds: u64) -> String {
    translate(
        locale,
        match state {
            WaitState::Counting => "wait.countdown",
            WaitState::Paused => "wait.paused",
            WaitState::Held => "wait.held",
            WaitState::Continued => "wait.continued",
        },
    )
    .replace("{seconds}", &seconds.to_string())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionReplyQuestion {
    pub id: String,
    pub question: String,
    pub header: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionReplyData {
    pub call_id: String,
    pub outcome: String,
    pub questions: Vec<QuestionReplyQuestion>,
    pub answers: Vec<QuestionAnswerItem>,
    pub text: String,
    pub time_epoch_ms: u64,
}

pub fn reply_answer_values(data: &QuestionReplyData, id: &str) -> Vec<String> {
    let answer = data.answers.iter().find(|answer| answer.id == id);
    let mut values = answer
        .map(|answer| answer.selected.clone())
        .unwrap_or_default();
    if let Some(custom) = answer.and_then(|answer| answer.custom.as_deref()) {
        let custom = custom.trim();
        if !custom.is_empty() {
            values.push(custom.to_owned());
        }
    }
    values
}

/// Clipboard text of one answer batch: question headings and final answers only.
pub fn reply_clipboard_text(data: &QuestionReplyData, locale: Locale) -> String {
    if data.questions.is_empty() {
        return data.text.clone();
    }
    data.questions
        .iter()
        .map(|question| {
            let values = reply_answer_values(data, &question.id);
            let heading = match &question.header {
                Some(header) if header != &question.question => {
                    format!("{header} — {}", question.question)
                }
                _ => question.question.clone(),
            };
            let answer = if values.is_empty() {
                translate(locale, "reply.skipped").to_owned()
            } else {
                format!(
                    "{}{}",
                    translate(locale, "reply.answerLabel"),
                    values.join(", ")
                )
            };
            format!("{heading}\n{answer}")
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Native question composer controller. It preserves per-request draft shape,
/// navigation, expansion ownership, busy/error state, and idempotent settlement.
#[derive(Clone, Debug)]
pub struct QuestionComposerState {
    pub questions: Vec<QuestionItem>,
    pub progress: QuestionDraftProgress,
    pub busy: bool,
    pub feedback: Option<ValidationError>,
    pub minimized: bool,
    pub expanded_copies: HashSet<String>,
}

impl QuestionComposerState {
    pub fn new(questions: Vec<QuestionItem>) -> Self {
        let count = questions.len();
        Self {
            questions,
            progress: QuestionDraftProgress {
                index: 0,
                drafts: vec![QuestionDraftAnswer::default(); count],
                wait: Some(DraftWait::Editing),
            },
            busy: false,
            feedback: None,
            minimized: false,
            expanded_copies: HashSet::new(),
        }
    }

    pub fn draft_mut(&mut self) -> Option<&mut QuestionDraftAnswer> {
        self.progress.drafts.get_mut(self.progress.index)
    }

    pub fn toggle_option(&mut self, label: &str) {
        let Some(question) = self.questions.get(self.progress.index).cloned() else {
            return;
        };
        let Some(draft) = self.draft_mut() else {
            return;
        };
        draft.skipped = false;
        if draft.selected.iter().any(|selected| selected == label) {
            draft.selected.retain(|selected| selected != label);
        } else if question.multi_select {
            draft.selected.push(label.to_owned());
        } else {
            draft.selected.clear();
            draft.selected.push(label.to_owned());
        }
        self.feedback = None;
    }

    pub fn set_custom(&mut self, text: String) {
        if let Some(draft) = self.draft_mut() {
            draft.custom = text;
            draft.skipped = false;
            self.feedback = None;
        }
    }

    pub fn skip(&mut self) {
        if let Some(draft) = self.draft_mut() {
            draft.skipped = true;
            draft.selected.clear();
            draft.custom.clear();
            self.feedback = None;
        }
    }

    pub fn next(&mut self) -> bool {
        let Some(question) = self.questions.get(self.progress.index) else {
            return false;
        };
        let Some(draft) = self.progress.drafts.get(self.progress.index) else {
            return false;
        };
        if !question_answered(question, draft) {
            self.feedback = Some(ValidationError::Unanswered);
            return false;
        }
        if self.progress.index + 1 < self.questions.len() {
            self.progress.index += 1;
        }
        true
    }

    pub fn previous(&mut self) {
        self.progress.index = self.progress.index.saturating_sub(1);
    }

    pub fn submission(&self) -> Result<QuestionAnswer, ValidationError> {
        validate_answer_batch(&self.questions, &self.progress.drafts)
    }

    /// Settlement begins only once. Failure re-enables controls and retains drafts.
    pub fn begin_submit(&mut self) -> Result<QuestionAnswer, ValidationError> {
        if self.busy {
            return Err(ValidationError::Unavailable);
        }
        let answer = self.submission()?;
        self.busy = true;
        self.feedback = None;
        Ok(answer)
    }

    pub fn finish_submit(&mut self, error: Option<String>) {
        self.busy = false;
        if error.is_some() {
            self.feedback = Some(ValidationError::Resubmit);
        }
    }
}

type UiAction = Rc<dyn Fn(&mut Window, &mut App)>;
type TextAction = Rc<dyn Fn(String, &mut Window, &mut App)>;
type ToggleAction = Rc<dyn Fn(&str, &mut Window, &mut App)>;

fn button(
    id: &'static str,
    label: String,
    primary: bool,
    disabled: bool,
    action: UiAction,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let mut el = div()
        .id(id)
        .h(px(32.0))
        .px(px(14.0))
        .flex()
        .items_center()
        .rounded(px(radius::MD))
        .text_size(px(13.0))
        .child(label);
    if primary {
        el = el
            .bg(p.alias_button_primary_fill)
            .text_color(p.alias_label_primary_inverted);
    } else {
        el = el
            .bg(p.alias_interactive_bg_hover)
            .text_color(p.alias_label_primary);
    }
    if disabled {
        el.opacity(0.55).cursor_default().into_any_element()
    } else {
        el.cursor_pointer()
            .focusable()
            .tab_index(0)
            .focus_ring(cx)
            .on_click(move |_, window, cx| action(window, cx))
            .into_any_element()
    }
}

/// Generic question card. Text input integration is exposed as callback + value;
/// the host composer adapter supplies the native editor surface in integration.
pub fn question_composer(
    state: &QuestionComposerState,
    locale: Locale,
    toggle_option: ToggleAction,
    custom_changed: TextAction,
    previous: UiAction,
    next_or_submit: UiAction,
    skip: UiAction,
    cancel: UiAction,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    if state.questions.is_empty() || state.minimized {
        return div().into_any_element();
    }
    let index = state.progress.index.min(state.questions.len() - 1);
    let question = &state.questions[index];
    let draft = &state.progress.drafts[index];
    let options = question
        .options
        .iter()
        .map(|option| {
            let (label, recommended) = parse_recommended_label(&option.label);
            let selected = draft.selected.iter().any(|value| value == &option.label);
            let toggle = toggle_option.clone();
            let raw = option.label.clone();
            div()
                .id(("question-option", option.label.len() as u64))
                .flex()
                .items_center()
                .gap(px(8.0))
                .min_h(px(36.0))
                .px(px(10.0))
                .rounded(px(radius::MD))
                .cursor_pointer()
                .bg(if selected {
                    p.alias_interactive_bg_active
                } else {
                    p.specific_input_major
                })
                .on_click(move |_, window, cx| toggle(&raw, window, cx))
                .child(
                    icon(if selected {
                        "check-outline"
                    } else {
                        "circle-outline"
                    })
                    .size(14.0),
                )
                .child(div().flex_1().child(label))
                .children(recommended.then(|| {
                    div()
                        .px(px(5.0))
                        .rounded(px(radius::SM))
                        .bg(p.alias_state_business_tertiary)
                        .text_color(p.alias_state_business_primary)
                        .text_size(px(11.0))
                        .child(translate(locale, "option.recommended"))
                        .into_any_element()
                }))
                .into_any_element()
        })
        .collect::<Vec<_>>();
    let custom = div()
        .id("question-custom-answer")
        .min_h(px(36.0))
        .w_full()
        .px(px(10.0))
        .py(px(8.0))
        .rounded(px(radius::MD))
        .bg(p.specific_input_major)
        .text_color(if draft.custom.is_empty() {
            p.alias_label_tertiary
        } else {
            p.alias_label_primary
        })
        .child(if draft.custom.is_empty() {
            translate(locale, "custom.placeholder").to_owned()
        } else {
            draft.custom.clone()
        })
        .on_click(move |_, window, cx| custom_changed(String::new(), window, cx));
    let last = index + 1 == state.questions.len();
    let feedback = state
        .feedback
        .map(|error| translate(locale, error.key()).to_owned());
    div()
        .id("question-composer")
        .flex()
        .justify_center()
        .px(px(16.0))
        .py(px(8.0))
        .child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .max_w(px(748.0))
                .rounded(px(radius::XL))
                .bg(p.specific_input_major)
                .border(px(1.0))
                .border_color(p.alias_border_l2)
                .child(
                    div()
                        .flex()
                        .items_start()
                        .px(px(20.0))
                        .pt(px(18.0))
                        .child(
                            div()
                                .flex_1()
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(p.alias_label_tertiary)
                                        .child(question.header.clone().unwrap_or_else(|| {
                                            format!("{} / {}", index + 1, state.questions.len())
                                        })),
                                )
                                .child(
                                    div()
                                        .mt(px(5.0))
                                        .text_size(px(16.0))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .child(question.question.clone()),
                                ),
                        )
                        .child(button(
                            "question-cancel",
                            translate(locale, "nav.cancel").to_owned(),
                            false,
                            state.busy,
                            cancel,
                            cx,
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .p(px(16.0))
                        .children(options)
                        .child(custom),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .px(px(16.0))
                        .pb(px(14.0))
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(11.0))
                                .line_height(px(16.0))
                                .text_color(p.alias_state_error_primary)
                                .child(feedback.unwrap_or_default()),
                        )
                        .child(button(
                            "question-prev",
                            translate(locale, "nav.prev").to_owned(),
                            false,
                            state.busy || index == 0,
                            previous,
                            cx,
                        ))
                        .child(button(
                            "question-skip",
                            translate(locale, "action.skip").to_owned(),
                            false,
                            state.busy,
                            skip,
                            cx,
                        ))
                        .child(button(
                            "question-next",
                            translate(locale, if last { "action.submit" } else { "action.next" })
                                .to_owned(),
                            true,
                            state.busy,
                            next_or_submit,
                            cx,
                        )),
                ),
        )
        .into_any_element()
}

/// Plan-review takeover: document summary, discuss action, and verbatim options.
pub fn plan_review_panel(
    review: &PlanReview,
    busy: bool,
    error: Option<String>,
    locale: Locale,
    decide: ToggleAction,
    discuss: UiAction,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let title = review
        .plan
        .lines()
        .find_map(|line| {
            let line = line.trim_start_matches(['#', ' ']).trim();
            (!line.is_empty()).then(|| line.to_owned())
        })
        .unwrap_or_else(|| review.question.clone());
    let mut actions = div().flex().items_center().gap(px(8.0));
    actions = actions.child(button(
        "plan-discuss",
        translate(locale, "plan.discuss").to_owned(),
        false,
        busy,
        discuss,
        cx,
    ));
    if let Some(decline) = &review.decline {
        let label = decline.label.clone();
        let answer_label = label.clone();
        let decide_decline = decide.clone();
        actions = actions.child(button(
            "plan-decline",
            label,
            false,
            busy,
            Rc::new(move |w, c| decide_decline(&answer_label, w, c)),
            cx,
        ));
    }
    let approve_label = review.approve.label.clone();
    let decide_approve = decide.clone();
    actions = actions.child(button(
        "plan-approve",
        review.approve.label.clone(),
        true,
        busy,
        Rc::new(move |w, c| decide_approve(&approve_label, w, c)),
        cx,
    ));
    div()
        .flex()
        .justify_center()
        .px(px(16.0))
        .py(px(8.0))
        .child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .max_w(px(748.0))
                .rounded(px(radius::XL))
                .bg(p.specific_input_major)
                .shadow(cx.theme().elevation_prominent(p.alias_border_l1))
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
                        .child(
                            div()
                                .size(px(8.0))
                                .rounded_full()
                                .bg(p.alias_state_warn_primary),
                        )
                        .child(translate(locale, "plan.header")),
                )
                .child(
                    div()
                        .px(px(16.0))
                        .py(px(14.0))
                        .child(div().font_weight(gpui::FontWeight::MEDIUM).child(title)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px(px(16.0))
                        .pb(px(12.0))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(p.alias_state_error_primary)
                                .child(error.unwrap_or_default()),
                        )
                        .child(actions),
                ),
        )
        .into_any_element()
}

/// Settled question batch in the user-message position.
pub fn question_reply_bubble(
    data: &QuestionReplyData,
    locale: Locale,
    copied: bool,
    copy: UiAction,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let mut content = div().flex().flex_col().gap(px(10.0));
    if data.questions.is_empty() {
        content = content.child(div().child(data.text.clone()));
    } else {
        for question in &data.questions {
            let values = reply_answer_values(data, &question.id);
            content = content.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .children(
                        question
                            .header
                            .as_ref()
                            .filter(|header| *header != &question.question)
                            .map(|header| {
                                div()
                                    .text_size(px(13.0))
                                    .text_color(p.alias_label_secondary)
                                    .child(header.clone())
                                    .into_any_element()
                            }),
                    )
                    .child(
                        div()
                            .text_color(p.alias_label_secondary)
                            .child(question.question.clone()),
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
        .flex()
        .flex_col()
        .items_end()
        .gap(px(6.0))
        .child(
            div()
                .max_w(px(520.0))
                .rounded(px(radius::LG))
                .bg(p.alias_interactive_bg_active)
                .text_color(p.alias_label_primary)
                .px(px(12.0))
                .py(px(10.0))
                .child(content),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .h(px(28.0))
                .text_color(p.alias_label_tertiary)
                .child(button(
                    "question-reply-copy",
                    translate(locale, if copied { "copied" } else { "copy" }).to_owned(),
                    false,
                    false,
                    copy,
                    cx,
                )),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn question(multi: bool) -> QuestionItem {
        QuestionItem {
            id: "q".into(),
            question: "Pick".into(),
            header: None,
            detail: None,
            multi_select: multi,
            intent: None,
            options: vec![
                QuestionOption {
                    label: "Yes (Recommended)".into(),
                    description: None,
                },
                QuestionOption {
                    label: "No".into(),
                    description: None,
                },
            ],
        }
    }

    #[test]
    fn recommended_suffix_is_display_only() {
        assert_eq!(
            parse_recommended_label("Yes (Recommended)"),
            ("Yes".into(), true)
        );
        assert_eq!(
            recommended_options(&question(false)),
            vec!["Yes (Recommended)"]
        );
    }

    #[test]
    fn validation_requires_complete_verbatim_answers() {
        let q = question(false);
        assert!(validate_answer_batch(&[q.clone()], &[QuestionDraftAnswer::default()]).is_err());
        let draft = QuestionDraftAnswer {
            selected: vec![],
            custom: " custom ".into(),
            skipped: false,
        };
        let answer = validate_answer_batch(&[q], &[draft]).unwrap();
        assert_eq!(answer.answers[0].custom.as_deref(), Some(" custom "));
    }

    #[test]
    fn reply_clipboard_uses_heading_and_answer_label() {
        let data = QuestionReplyData {
            call_id: "c".into(),
            outcome: "answered".into(),
            text: String::new(),
            time_epoch_ms: 0,
            questions: vec![QuestionReplyQuestion {
                id: "q".into(),
                question: "What?".into(),
                header: Some("H".into()),
            }],
            answers: vec![QuestionAnswerItem {
                id: "q".into(),
                selected: vec!["A".into()],
                custom: None,
            }],
        };
        assert_eq!(
            reply_clipboard_text(&data, Locale::En),
            "H — What?\nAnswer: A"
        );
    }
}
