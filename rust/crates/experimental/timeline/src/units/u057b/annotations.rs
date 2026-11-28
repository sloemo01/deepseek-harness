//! Discussion annotations, status derivation, target titles, editor state, and native views.

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{
    self, App, ClickEvent, FocusHandle, KeyDownEvent, Render, Window, div, px,
};
use dsh_ui_prelude::theme::ActiveTheme;

use crate::units::u053b::periods::{format_period, saved_period};
use crate::units::u053b::records::{
    Annotation, AnnotationTarget, ControlDelivery, ControlOutcomeStatus, TimelineView,
};
use crate::units::u057b::actions::AnnotationRequest;
use crate::units::u057b::store::{
    AnnotationDraft, AnnotationDraftPatch, AnnotationMessageKey, empty_draft,
};
use crate::units::u057c::copy;
use crate::units::u057c::style;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagTone {
    Success,
    Warning,
    Neutral,
    Info,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnnotationStatus {
    pub label_key: &'static str,
    pub tone: TagTone,
}

/// Derive the visible resolution/control state exactly as `annotationStatus` does.
pub fn annotation_status(annotation: &Annotation) -> AnnotationStatus {
    if let Some(control) = &annotation.control {
        if let Some(outcome) = &control.outcome {
            return match outcome.status {
                ControlOutcomeStatus::Applied => AnnotationStatus {
                    label_key: "controlApplied",
                    tone: TagTone::Success,
                },
                ControlOutcomeStatus::Completed => AnnotationStatus {
                    label_key: "taskCompleted",
                    tone: TagTone::Success,
                },
                ControlOutcomeStatus::Unavailable => AnnotationStatus {
                    label_key: "controlUnavailable",
                    tone: TagTone::Warning,
                },
                ControlOutcomeStatus::Answered => AnnotationStatus {
                    label_key: "controlAnswered",
                    tone: TagTone::Warning,
                },
                ControlOutcomeStatus::Superseded => AnnotationStatus {
                    label_key: "controlSuperseded",
                    tone: TagTone::Neutral,
                },
            };
        }
        return if control.delivery == ControlDelivery::Unknown {
            AnnotationStatus {
                label_key: "controlDeliveryUnknown",
                tone: TagTone::Warning,
            }
        } else {
            AnnotationStatus {
                label_key: "controlWaiting",
                tone: TagTone::Info,
            }
        };
    }
    if annotation.reply.is_none() {
        AnnotationStatus {
            label_key: "annotationOpen",
            tone: TagTone::Info,
        }
    } else {
        AnnotationStatus {
            label_key: "annotationResolved",
            tone: TagTone::Success,
        }
    }
}

/// Oracle ordering: reverse insertion order first, then stable newest-first sorting.
pub fn newest_first(annotations: &[Annotation]) -> Vec<Annotation> {
    let mut result: Vec<_> = annotations.iter().rev().cloned().collect();
    result.sort_by(|a, b| {
        b.created_at
            .partial_cmp(&a.created_at)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    result
}

pub fn format_timestamp(ms: f64, language: &str) -> String {
    let Some(time) = chrono::DateTime::from_timestamp_millis(ms as i64)
        .map(|time| time.with_timezone(&chrono::Local))
    else {
        return String::new();
    };
    // The browser uses locale conventions. These native formats preserve the same field order
    // for the shipped primary languages without invoking a JavaScript engine.
    match language.split(['-', '_']).next().unwrap_or(language) {
        "zh" | "ja" => time.format("%Y/%m/%d %H:%M:%S").to_string(),
        "en" => time.format("%-m/%-d/%Y, %H:%M:%S").to_string(),
        _ => time.format("%d/%m/%Y %H:%M:%S").to_string(),
    }
}

pub fn format_time(ms: f64) -> String {
    chrono::DateTime::from_timestamp_millis(ms as i64)
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

pub fn iso_timestamp(ms: f64) -> String {
    chrono::DateTime::from_timestamp_millis(ms as i64)
        .map(|time| time.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
        .unwrap_or_default()
}

/// Human target title used in the shared discussion history.
pub fn discussion_target_title(
    view: &TimelineView,
    target: &AnnotationTarget,
    language: &str,
) -> String {
    match target {
        AnnotationTarget::Report { report: id } => {
            let Some(report) = view.reports.iter().find(|item| item.id == *id) else {
                return copy::translate(language, "detailUnavailable", &[]);
            };
            let period = format_period(saved_period(report).unwrap_or(report.end - report.start));
            let level = copy::translate(
                language,
                "levelSummary",
                &[
                    ("level", (report.level + 1).to_string().as_str()),
                    ("period", &period),
                ],
            );
            format!(
                "{level}: {} – {}",
                format_timestamp(report.start, language),
                format_timestamp(report.end, language)
            )
        }
        AnnotationTarget::Tree { tree: id } => {
            let title = view
                .trees
                .iter()
                .find(|item| item.id == *id)
                .map(|tree| tree.title.as_str())
                .unwrap_or_else(|| {
                    copy::lookup(language, "detailUnavailable").unwrap_or("detailUnavailable")
                });
            format!("{}: {title}", copy::translate(language, "tasks", &[]))
        }
        AnnotationTarget::Task { tree: id, task } => {
            let tree = view.trees.iter().find(|item| item.id == *id);
            let tree_title = tree.map(|item| item.title.as_str()).unwrap_or("");
            let task_title = tree
                .and_then(|tree| tree.tasks.iter().find(|item| item.id == *task))
                .map(|item| item.title.clone())
                .unwrap_or_else(|| copy::translate(language, "detailUnavailable", &[]));
            format!("{tree_title} · {task_title}")
        }
    }
}

/// Submit state transition for the editor. Identity survives failed saves; successful saves reset
/// the draft and preserve only their notification outcome message.
pub fn begin_annotation_submit(draft: &mut AnnotationDraft) -> Option<String> {
    if draft.busy || draft.text.trim().is_empty() {
        return None;
    }
    let identity = draft.id.clone().unwrap_or_else(|| {
        crate::units::u053b::records::new_id("note", &uuid::Uuid::new_v4().simple().to_string())
    });
    draft.id = Some(identity.clone());
    draft.busy = true;
    draft.message_key = None;
    Some(identity)
}

pub fn finish_annotation_submit(draft: &mut AnnotationDraft, result: Result<bool, ()>) {
    match result {
        Ok(notified) => {
            let key = if notified {
                AnnotationMessageKey::Saved
            } else {
                AnnotationMessageKey::NotifyFailed
            };
            *draft = empty_draft();
            draft.message_key = Some(key);
        }
        Err(()) => {
            draft.busy = false;
            draft.message_key = Some(AnnotationMessageKey::SaveFailed);
        }
    }
}

pub async fn submit_annotation<F, Fut>(
    draft: &mut AnnotationDraft,
    target: AnnotationTarget,
    save: F,
) -> Option<Result<bool, ()>>
where
    F: FnOnce(AnnotationRequest) -> Fut,
    Fut: std::future::Future<Output = Result<bool, ()>>,
{
    let identity = begin_annotation_submit(draft)?;
    let result = save(AnnotationRequest {
        id: identity,
        target,
        text: draft.text.trim().to_owned(),
    })
    .await;
    finish_annotation_submit(draft, result);
    Some(result)
}

fn tag(tone: TagTone, text: String, cx: &App) -> gpui::Div {
    let p = cx.theme().palette;
    let color = match tone {
        TagTone::Success => p.alias_state_success_primary,
        TagTone::Warning => p.alias_state_warn_primary,
        TagTone::Neutral => p.alias_label_secondary,
        TagTone::Info => p.alias_state_business_primary,
    };
    div()
        .px(px(6.0))
        .rounded(px(4.0))
        .text_size(px(11.0))
        .text_color(color)
        .bg(style::color_mix_8(color))
        .child(text)
}

fn annotation_card(
    annotation: &Annotation,
    target: Option<String>,
    language: &str,
    cx: &App,
) -> gpui::Div {
    let theme = cx.theme();
    let status = annotation_status(annotation);
    let mut item = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .p(px(style::ANNOTATION_PADDING))
        .border_1()
        .border_color(theme.palette.alias_border_l1)
        .rounded(px(8.0));
    if let Some(target) = target {
        item = item.child(
            div()
                .text_size(px(11.0))
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(target),
        );
    }
    item = item.child(
        div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(copy::translate(
                        language,
                        if annotation.control.is_none() {
                            "annotationUser"
                        } else {
                            "controlRequest"
                        },
                        &[],
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .text_size(px(11.0))
                    .text_color(theme.palette.alias_label_secondary)
                    .child(format_timestamp(annotation.created_at, language)),
            )
            .child(tag(
                status.tone,
                copy::translate(language, status.label_key, &[]),
                cx,
            )),
    );
    // Markdown block separation is preserved by retaining source newlines in native text.
    item = item.child(div().text_size(px(13.0)).child(annotation.text.clone()));
    if let Some(reply) = &annotation.reply {
        item = item.child(
            div()
                .mt(px(4.0))
                .p(px(10.0))
                .border_l_2()
                .border_color(theme.palette.alias_state_success_primary)
                .rounded(px(8.0))
                .bg(style::color_mix_8(
                    theme.palette.alias_state_success_primary,
                ))
                .child(
                    div()
                        .flex()
                        .gap(px(10.0))
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(copy::translate(language, "annotationAgent", &[])),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(theme.palette.alias_label_secondary)
                                .child(format_timestamp(reply.created_at, language)),
                        ),
                )
                .child(div().mt(px(4.0)).child(reply.text.clone())),
        );
    }
    item
}

/// Append-only read-only annotation list, with target context and one agent resolution.
pub struct AnnotationsView {
    pub annotations: Vec<Annotation>,
    pub targets: Vec<Option<String>>,
    pub language: String,
}

impl Render for AnnotationsView {
    fn render(
        &mut self,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        let theme = cx.theme();
        let mut root = div()
            .flex()
            .flex_col()
            .gap(px(style::ANNOTATION_GAP))
            .child(div().font_weight(gpui::FontWeight::MEDIUM).child(format!(
                "{}  {}",
                copy::translate(&self.language, "annotations", &[]),
                self.annotations.len()
            )));
        if self.annotations.is_empty() {
            root = root.child(
                div()
                    .text_size(px(11.0))
                    .text_color(theme.palette.alias_label_secondary)
                    .child(copy::translate(&self.language, "emptyAnnotations", &[])),
            );
        } else {
            for (index, annotation) in self.annotations.iter().enumerate() {
                root = root.child(annotation_card(
                    annotation,
                    self.targets.get(index).cloned().flatten(),
                    &self.language,
                    cx,
                ));
            }
        }
        root
    }
}

/// Event emitted by the editor chrome. Submission is performed by the action owner so this
/// view remains platform-neutral and testable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnnotationEditorEvent {
    Save,
    Cancel,
}

/// Native discussion editor. The model keeps the exact identity/busy/message transitions;
/// host input integration forwards text into `insert_text`, `backspace`, and `replace_text`.
pub struct AnnotationEditorView {
    pub focus: FocusHandle,
    pub target: AnnotationTarget,
    pub draft: AnnotationDraft,
    pub language: String,
    pub events: Vec<AnnotationEditorEvent>,
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn utf16_prefix(text: &str, limit: usize) -> String {
    let mut result = String::new();
    let mut used = 0usize;
    for ch in text.chars() {
        let width = ch.len_utf16();
        if used + width > limit {
            break;
        }
        result.push(ch);
        used += width;
    }
    result
}

impl AnnotationEditorView {
    pub fn new(target: AnnotationTarget, language: impl Into<String>, cx: &mut App) -> Self {
        Self {
            focus: cx.focus_handle(),
            target,
            draft: empty_draft(),
            language: language.into(),
            events: vec![],
        }
    }

    pub fn insert_text(&mut self, text: &str) {
        if self.draft.busy {
            return;
        }
        let remaining = 4000usize.saturating_sub(utf16_len(&self.draft.text));
        self.draft.text.push_str(&utf16_prefix(text, remaining));
        self.draft.id = None;
        self.draft.message_key = None;
    }

    pub fn backspace(&mut self) {
        if !self.draft.busy {
            self.draft.text.pop();
            self.draft.id = None;
            self.draft.message_key = None;
        }
    }

    pub fn replace_text(&mut self, text: impl Into<String>) {
        if !self.draft.busy {
            self.draft.text = utf16_prefix(&text.into(), 4000);
            self.draft.id = None;
            self.draft.message_key = None;
        }
    }

    pub fn open(&mut self) {
        AnnotationDraftPatch {
            open: Some(true),
            ..Default::default()
        }
        .apply(&mut self.draft);
    }

    pub fn character_count(&self) -> String {
        format!("{} / 4,000", utf16_len(&self.draft.text))
    }

    pub fn take_events(&mut self) -> Vec<AnnotationEditorEvent> {
        std::mem::take(&mut self.events)
    }
}

impl Render for AnnotationEditorView {
    fn render(
        &mut self,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        let theme = cx.theme();
        let language = self.language.clone();
        let mut root = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .track_focus(&self.focus)
            .tab_index(0)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if !this.draft.open || this.draft.busy {
                    return;
                }
                let accelerated =
                    event.keystroke.modifiers.control || event.keystroke.modifiers.platform;
                if accelerated && event.keystroke.key == "enter" {
                    this.events.push(AnnotationEditorEvent::Save);
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if accelerated
                    || event.keystroke.modifiers.alt
                    || event.keystroke.modifiers.function
                {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "backspace" => {
                        this.backspace();
                        window.prevent_default();
                        cx.stop_propagation();
                        cx.notify();
                    }
                    "enter" => {
                        this.insert_text("\n");
                        window.prevent_default();
                        cx.stop_propagation();
                        cx.notify();
                    }
                    _ => {
                        if let Some(text) = &event.keystroke.key_char {
                            this.insert_text(text);
                            window.prevent_default();
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }
                }
            }));
        if self.draft.open {
            let text = if self.draft.text.is_empty() {
                copy::translate(&language, "annotationPlaceholder", &[])
            } else {
                self.draft.text.clone()
            };
            root = root.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(12.0))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(theme.palette.alias_border_l1)
                    .bg(theme.palette.specific_menu)
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(theme.palette.alias_label_secondary)
                            .child(copy::translate(&language, "addAnnotation", &[])),
                    )
                    .child(
                        div()
                            .min_h(px(style::EDITOR_TEXTAREA_MIN_HEIGHT))
                            .max_h(px(style::EDITOR_TEXTAREA_MAX_HEIGHT))
                            .py(px(6.0))
                            .text_color(if self.draft.text.is_empty() {
                                theme.palette.alias_label_secondary
                            } else {
                                theme.palette.alias_label_primary
                            })
                            .child(text),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(10.0))
                                    .text_color(theme.palette.alias_label_secondary)
                                    .child(self.character_count()),
                            )
                            .child(
                                div()
                                    .id("timeline-annotation-cancel")
                                    .px(px(10.0))
                                    .py(px(5.0))
                                    .rounded(px(8.0))
                                    .cursor_pointer()
                                    .child(copy::translate(&language, "cancelAnnotation", &[]))
                                    .on_click(cx.listener(
                                        |this, _event: &ClickEvent, _window, cx| {
                                            this.draft = empty_draft();
                                            this.events.push(AnnotationEditorEvent::Cancel);
                                            cx.notify();
                                        },
                                    )),
                            )
                            .child(
                                div()
                                    .id("timeline-annotation-save")
                                    .px(px(10.0))
                                    .py(px(5.0))
                                    .rounded(px(8.0))
                                    .bg(theme.palette.alias_label_primary)
                                    .text_color(theme.palette.alias_bg_base)
                                    .cursor_pointer()
                                    .child(copy::translate(&language, "saveAnnotation", &[]))
                                    .on_click(cx.listener(
                                        |this, _event: &ClickEvent, _window, cx| {
                                            if begin_annotation_submit(&mut this.draft).is_some() {
                                                this.events.push(AnnotationEditorEvent::Save);
                                            }
                                            cx.notify();
                                        },
                                    )),
                            ),
                    ),
            );
        }
        if let Some(message) = self.draft.message_key {
            let failed = message == AnnotationMessageKey::SaveFailed;
            root = root.child(
                div()
                    .text_size(px(11.0))
                    .text_color(if failed {
                        theme.palette.alias_state_error_primary
                    } else {
                        theme.palette.alias_label_secondary
                    })
                    .child(copy::translate(&language, message.as_key(), &[])),
            );
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u053b::records::{ControlAction, ControlState};

    #[test]
    fn waiting_control_beats_open_annotation() {
        let mut annotation = Annotation {
            id: "note-0123456789abcdef".into(),
            target: AnnotationTarget::Tree {
                tree: "tree".into(),
            },
            text: "pause".into(),
            created_at: 0.0,
            reply: None,
            control: Some(ControlState {
                action: ControlAction::Pause,
                delivery: ControlDelivery::Sending,
                outcome: None,
            }),
        };
        assert_eq!(annotation_status(&annotation).label_key, "controlWaiting");
        annotation.control.as_mut().unwrap().delivery = ControlDelivery::Unknown;
        assert_eq!(
            annotation_status(&annotation).label_key,
            "controlDeliveryUnknown"
        );
    }

    #[test]
    fn submit_keeps_identity_on_failure_and_resets_on_success() {
        let mut draft = AnnotationDraft {
            open: true,
            text: " hello ".into(),
            ..empty_draft()
        };
        let id = begin_annotation_submit(&mut draft).unwrap();
        finish_annotation_submit(&mut draft, Err(()));
        assert_eq!(draft.id.as_deref(), Some(id.as_str()));
        assert_eq!(draft.message_key, Some(AnnotationMessageKey::SaveFailed));
        assert!(draft.open);
        finish_annotation_submit(&mut draft, Ok(false));
        assert_eq!(draft.id, None);
        assert_eq!(draft.message_key, Some(AnnotationMessageKey::NotifyFailed));
    }
}
