//! Platform-neutral composer flow behavior migrated from `QuestionComposer.tsx`
//! and `PlanReviewPanel.tsx`.

use std::collections::{HashMap, HashSet};

use crate::units::u123c::contract::{
    PendingQuestion, QuestionAnswer, QuestionAnswerItem, QuestionItem,
};
use crate::units::u123c::locales::{translate, translate_seconds};
use dsh_ui_prelude::Locale;

use super::draft_store::{QuestionDraftAnswer, QuestionDraftProgress, QuestionDraftWait};

/// Displayed feedback: validation feedback remains a dictionary key so visible
/// copy follows a locale switch; wire/runtime failure strings pass through verbatim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuestionFeedback {
    Key(&'static str),
    Text(String),
}

impl QuestionFeedback {
    pub fn render(&self, locale: Locale) -> String {
        match self {
            Self::Key(key) => translate(locale, key).to_owned(),
            Self::Text(text) => text.clone(),
        }
    }
}

/// Split the conventional recommendation suffix without changing the answer value.
pub fn parse_recommended_label(label: &str) -> (String, bool) {
    let trimmed = label.trim_end();
    for suffix in ["(recommended)", "(推荐)", "（recommended）", "（推荐）"] {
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

/// Initial drafts. Recorded answers echo ids rather than order; live questions
/// preselect only conventional recommended options.
pub fn initial_drafts(
    questions: &[QuestionItem],
    review: Option<&[QuestionAnswerItem]>,
) -> Vec<QuestionDraftAnswer> {
    let recorded: HashMap<&str, &QuestionAnswerItem> = review
        .unwrap_or(&[])
        .iter()
        .map(|answer| (answer.id.as_str(), answer))
        .collect();
    questions
        .iter()
        .map(|question| {
            let answer = recorded.get(question.id.as_str()).copied();
            let custom = answer
                .and_then(|answer| answer.custom.clone())
                .unwrap_or_default();
            QuestionDraftAnswer {
                selected: if let Some(answer) = answer {
                    answer.selected.clone()
                } else if review.is_none() {
                    recommended_options(question)
                } else {
                    Vec::new()
                },
                skipped: answer.is_some_and(|answer| {
                    answer.selected.is_empty() && answer.custom.as_deref().unwrap_or("") == ""
                }),
                custom,
            }
        })
        .collect()
}

/// Restore the local wait disposition. A changed draft implies `editing` even
/// when an older persisted payload did not carry the field.
pub fn restored_wait(
    stored: Option<&QuestionDraftProgress>,
    initial: &[QuestionDraftAnswer],
) -> Option<QuestionDraftWait> {
    if let Some(wait) = stored.and_then(|stored| stored.wait) {
        return Some(wait);
    }
    let drafts = stored.map(|stored| stored.drafts.as_slice())?;
    let changed = drafts.iter().enumerate().any(|(index, draft)| {
        let initial = initial.get(index);
        draft.custom != ""
            || draft.skipped
            || initial.is_none_or(|initial| {
                draft.selected.len() != initial.selected.len()
                    || draft
                        .selected
                        .iter()
                        .enumerate()
                        .any(|(position, label)| initial.selected.get(position) != Some(label))
            })
    });
    changed.then_some(QuestionDraftWait::Editing)
}

fn answered(draft: &QuestionDraftAnswer) -> bool {
    !draft.selected.is_empty() || !draft.custom.trim().is_empty()
}

fn completed(draft: &QuestionDraftAnswer) -> bool {
    answered(draft) || draft.skipped
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BusyKind {
    Answer,
    Cancel,
}

/// Long copy expanded on the currently shown question: the question itself or an option index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExpandedCopy {
    pub index: usize,
    pub copies: HashSet<ExpandedCopyId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExpandedCopyId {
    Question,
    Option(usize),
}

/// Validation and interaction state of the generic question flow. This is the
/// behavior owned by the React component, lifted unchanged out of the GPUI adapter.
#[derive(Clone, Debug)]
pub struct QuestionFlowState {
    pub questions: Vec<QuestionItem>,
    pub index: usize,
    pub drafts: Vec<QuestionDraftAnswer>,
    pub wait_disposition: Option<QuestionDraftWait>,
    pub busy: Option<BusyKind>,
    pub feedback: Option<QuestionFeedback>,
    pub minimized: bool,
    pub expanded: ExpandedCopy,
    pub focused_questions: HashSet<usize>,
    pub review: bool,
}

impl QuestionFlowState {
    pub fn new(questions: Vec<QuestionItem>, review: Option<&[QuestionAnswerItem]>) -> Self {
        let drafts = initial_drafts(&questions, review);
        Self {
            index: 0,
            focused_questions: HashSet::new(),
            expanded: ExpandedCopy {
                index: 0,
                copies: HashSet::new(),
            },
            wait_disposition: None,
            busy: None,
            feedback: None,
            minimized: false,
            review: review.is_some(),
            drafts,
            questions,
        }
    }

    /// Restore valid stored progress; invalid shapes fall back to fresh initial drafts.
    pub fn restore(&mut self, stored: Option<QuestionDraftProgress>) {
        if let Some(stored) = stored
            && stored.index < self.questions.len()
            && stored.drafts.len() == self.questions.len()
        {
            self.index = stored.index;
            if !self.review {
                self.wait_disposition = stored.wait;
                self.drafts = stored.drafts;
            }
        }
    }

    pub fn question(&self) -> Option<&QuestionItem> {
        self.questions.get(self.index)
    }

    pub fn draft(&self) -> Option<&QuestionDraftAnswer> {
        self.drafts.get(self.index)
    }

    pub fn progress(&self) -> QuestionDraftProgress {
        QuestionDraftProgress {
            index: self.index,
            drafts: self.drafts.clone(),
            wait: self.wait_disposition,
        }
    }

    pub fn expanded_copies(&self) -> &HashSet<ExpandedCopyId> {
        if self.expanded.index == self.index {
            &self.expanded.copies
        } else {
            static EMPTY: std::sync::OnceLock<HashSet<ExpandedCopyId>> = std::sync::OnceLock::new();
            EMPTY.get_or_init(HashSet::new)
        }
    }

    pub fn toggle_copy(&mut self, copy: ExpandedCopyId) {
        if self.expanded.index != self.index {
            self.expanded = ExpandedCopy {
                index: self.index,
                copies: HashSet::new(),
            };
        }
        if !self.expanded.copies.remove(&copy) {
            self.expanded.copies.insert(copy);
        }
    }

    fn reset_expansion_for(&mut self, next_index: usize) {
        if next_index != self.index {
            self.expanded = ExpandedCopy {
                index: next_index,
                copies: HashSet::new(),
            };
        }
    }

    pub fn go_to(&mut self, next_index: usize) {
        if next_index >= self.questions.len() {
            return;
        }
        self.reset_expansion_for(next_index);
        self.index = next_index;
        self.feedback = None;
    }

    pub fn previous(&mut self) {
        self.go_to(self.index.saturating_sub(1));
    }

    pub fn next(&mut self) {
        self.go_to((self.index + 1).min(self.questions.len().saturating_sub(1)));
    }

    fn update_current(&mut self, update: impl FnOnce(&QuestionDraftAnswer) -> QuestionDraftAnswer) {
        if let Some(current) = self.drafts.get(self.index).cloned() {
            self.drafts[self.index] = update(&current);
        }
        if self.wait_disposition.is_none() {
            self.wait_disposition = Some(QuestionDraftWait::Editing);
        }
        self.feedback = None;
    }

    /// Choose an option. Multi-select toggles independently; single-select is
    /// exclusive, clears custom text, and advances to the next question when one exists.
    pub fn choose(&mut self, label: &str) {
        let multi = self
            .question()
            .is_some_and(|question| question.multi_select);
        self.update_current(|current| {
            let mut next = current.clone();
            next.skipped = false;
            if multi {
                if next.selected.iter().any(|selected| selected == label) {
                    next.selected.retain(|selected| selected != label);
                } else {
                    next.selected.push(label.to_owned());
                }
            } else {
                next.selected = vec![label.to_owned()];
                next.custom.clear();
            }
            next
        });
        if !multi && self.index + 1 < self.questions.len() {
            self.go_to(self.index + 1);
        }
    }

    /// Edit custom text. Multi-select retains checked labels; single-select custom text replaces them.
    pub fn draft_custom(&mut self, value: String) {
        let multi = self
            .question()
            .is_some_and(|question| question.multi_select);
        self.update_current(|current| QuestionDraftAnswer {
            selected: if multi {
                current.selected.clone()
            } else {
                Vec::new()
            },
            custom: value.clone(),
            skipped: false,
        });
    }

    pub fn skip_question(&mut self) -> Option<QuestionAnswer> {
        if self.wait_disposition.is_none() {
            self.wait_disposition = Some(QuestionDraftWait::Editing);
        }
        if let Some(draft) = self.drafts.get_mut(self.index) {
            *draft = QuestionDraftAnswer {
                selected: Vec::new(),
                custom: String::new(),
                skipped: true,
            };
        }
        self.feedback = None;
        if self.index + 1 < self.questions.len() {
            self.go_to(self.index + 1);
            None
        } else {
            self.submit()
        }
    }

    /// Build the wire answer batch, or move to the first incomplete question.
    pub fn submit(&mut self) -> Option<QuestionAnswer> {
        if let Some(missing) = self.drafts.iter().position(|draft| !completed(draft)) {
            self.go_to(missing);
            self.feedback = Some(QuestionFeedback::Key("error.incomplete"));
            return None;
        }
        let answer = QuestionAnswer {
            answers: self
                .questions
                .iter()
                .zip(&self.drafts)
                .map(|(question, draft)| {
                    if draft.skipped {
                        return QuestionAnswerItem {
                            id: question.id.clone(),
                            selected: Vec::new(),
                            custom: None,
                        };
                    }
                    let custom = draft.custom.trim();
                    QuestionAnswerItem {
                        id: question.id.clone(),
                        selected: if custom.is_empty() || question.multi_select {
                            draft.selected.clone()
                        } else {
                            Vec::new()
                        },
                        custom: (!custom.is_empty()).then(|| custom.to_owned()),
                    }
                })
                .collect(),
        };
        Some(answer)
    }

    /// Continue button/Enter behavior: current question must be answered,
    /// intermediate questions advance, and the final question submits the batch.
    pub fn continue_flow(&mut self) -> Option<QuestionAnswer> {
        if self.draft().is_none_or(|draft| !answered(draft)) {
            self.feedback = Some(QuestionFeedback::Key("error.unanswered"));
            return None;
        }
        if self.index + 1 < self.questions.len() {
            self.go_to(self.index + 1);
            return None;
        }
        self.submit()
    }

    pub fn begin_busy(&mut self, kind: BusyKind) {
        self.busy = Some(kind);
        self.feedback = None;
    }

    pub fn finish_failure(&mut self, message: String) {
        self.busy = None;
        self.feedback = Some(QuestionFeedback::Text(message));
    }

    pub fn finish_key_failure(&mut self, key: &'static str) {
        self.busy = None;
        self.feedback = Some(QuestionFeedback::Key(key));
    }

    pub fn locked(&self) -> bool {
        self.busy.is_some() || self.review
    }
}

fn compact_inline(text: String) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn markdown_inline_text(node: &dsh_ui_prelude::markdown::MarkdownNode) -> String {
    use dsh_ui_prelude::markdown::MarkdownKind;
    match &node.kind {
        MarkdownKind::Text(text) | MarkdownKind::InlineCode(text) => text.clone(),
        MarkdownKind::CodeBlock { text, .. } => text.clone(),
        MarkdownKind::SoftBreak | MarkdownKind::HardBreak => "\n".to_owned(),
        MarkdownKind::Rule | MarkdownKind::FootnoteReference(_) | MarkdownKind::TaskMarker(_) => {
            String::new()
        }
        MarkdownKind::Container(_) => node
            .children
            .iter()
            .map(markdown_inline_text)
            .collect::<String>(),
    }
}

fn markdown_block_text(node: &dsh_ui_prelude::markdown::MarkdownNode) -> String {
    use dsh_ui_prelude::markdown::{MarkdownKind, Tag};
    match &node.kind {
        MarkdownKind::Container(Tag::Paragraph) | MarkdownKind::Container(Tag::Heading { .. }) => {
            compact_inline(markdown_inline_text(node))
        }
        MarkdownKind::CodeBlock { text, .. } => text.trim().to_owned(),
        MarkdownKind::Container(Tag::BlockQuote(_)) => node
            .children
            .iter()
            .map(markdown_block_text)
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n"),
        MarkdownKind::Container(Tag::List(_)) => node
            .children
            .iter()
            .map(markdown_block_text)
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        MarkdownKind::Container(Tag::Item) => node
            .children
            .iter()
            .map(markdown_block_text)
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
        MarkdownKind::Container(Tag::Table(_)) => node
            .children
            .iter()
            .map(markdown_block_text)
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        MarkdownKind::Container(Tag::TableHead) | MarkdownKind::Container(Tag::TableRow) => node
            .children
            .iter()
            .map(markdown_block_text)
            .collect::<Vec<_>>()
            .join("\t"),
        MarkdownKind::Container(Tag::TableCell) => compact_inline(markdown_inline_text(node)),
        MarkdownKind::Rule | MarkdownKind::Container(Tag::FootnoteDefinition(_)) => String::new(),
        _ => compact_inline(markdown_inline_text(node)),
    }
}

fn markdown_full_text(markdown: &str) -> String {
    dsh_ui_prelude::markdown::parse(markdown)
        .iter()
        .map(markdown_block_text)
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
        .lines()
        .map(str::trim)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

fn first_markdown_paragraph(node: &dsh_ui_prelude::markdown::MarkdownNode) -> Option<String> {
    use dsh_ui_prelude::markdown::{MarkdownKind, Tag};
    if matches!(&node.kind, MarkdownKind::Container(Tag::Paragraph)) {
        let text = compact_inline(markdown_inline_text(node));
        if !text.is_empty() {
            return Some(text);
        }
    }
    node.children.iter().find_map(first_markdown_paragraph)
}

/// Compact Markdown plain text for the plan title/description. This uses the
/// shared native GFM parser and the same first-line/first-paragraph projection
/// contract as `extractMarkdownPlainText`; raw HTML is omitted by that parser.
pub fn extract_markdown_plain_text(markdown: &str, first_paragraph: bool) -> String {
    let all = markdown_full_text(markdown);
    let first_line = all.lines().find(|line| !line.is_empty()).unwrap_or("");
    if !first_paragraph {
        return first_line.to_owned();
    }
    dsh_ui_prelude::markdown::parse(markdown)
        .iter()
        .find_map(first_markdown_paragraph)
        .unwrap_or_else(|| first_line.to_owned())
}

/// Wait status copy shown in the composer header.
pub fn wait_status_text(
    locale: Locale,
    countdown: Option<crate::units::u123c::contract::QuestionCountdown>,
    wait_state: crate::units::u123c::contract::QuestionWaitState,
    state: crate::units::u123c::contract::UserQuestionState,
    review: bool,
) -> Option<String> {
    use crate::units::u123c::contract::{QuestionWaitState as Wait, UserQuestionState as State};
    if review {
        return Some(translate(locale, "review.status").to_owned());
    }
    if state == State::Continued {
        return Some(translate(locale, "wait.continued").to_owned());
    }
    if countdown.is_some() && matches!(wait_state, Wait::Waiting | Wait::Editing) {
        return Some(translate(locale, "wait.held").to_owned());
    }
    countdown.and_then(|countdown| {
        (!matches!(wait_state, Wait::Waiting | Wait::Editing | Wait::Continued)).then(|| {
            translate_seconds(
                locale,
                if countdown.running {
                    "wait.countdown"
                } else {
                    "wait.paused"
                },
                countdown.remaining_ms.div_ceil(1_000),
            )
        })
    })
}

/// Validate one pending carrier and produce its initial flow state in one place,
/// matching the composer router's remount behavior.
pub fn flow_state_for_pending(pending: &PendingQuestion) -> QuestionFlowState {
    QuestionFlowState::new(
        pending.questions.as_ref().clone(),
        pending.review.as_ref().map(|items| items.as_slice()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u123c::contract::QuestionOption;

    fn question(multi: bool) -> QuestionItem {
        QuestionItem {
            id: "q".into(),
            question: "Pick".into(),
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
            multi_select: multi,
            ..QuestionItem::default()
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
    fn single_select_custom_replaces_option_and_submits_trimmed_check() {
        let mut flow = QuestionFlowState::new(vec![question(false)], None);
        flow.choose("No");
        assert_eq!(flow.index, 0);
        flow.draft_custom(" custom ".into());
        let answer = flow.submit().unwrap();
        assert!(answer.answers[0].selected.is_empty());
        assert_eq!(answer.answers[0].custom.as_deref(), Some("custom"));
    }

    #[test]
    fn skipped_last_question_submits_empty_answer() {
        let mut flow = QuestionFlowState::new(vec![question(false)], None);
        let answer = flow.skip_question().unwrap();
        assert!(answer.answers[0].selected.is_empty());
        assert!(answer.answers[0].custom.is_none());
    }

    #[test]
    fn markdown_first_line_and_paragraph_compact_markup() {
        let markdown = "# Release **plan**\n\nDo `the` thing.\n\nMore.";
        assert_eq!(extract_markdown_plain_text(markdown, false), "Release plan");
        assert_eq!(extract_markdown_plain_text(markdown, true), "Do the thing.");
    }
}
