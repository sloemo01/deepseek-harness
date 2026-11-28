//! Stateful native GPUI adapter for the composer takeover.
//!
//! This entity owns the same local state React owned in the oracle, while
//! drafts remain in the session-scoped store and countdown/answer state remains
//! on the shared `PendingQuestion` carrier. `ComposerInput` supplies native
//! editing, selection, clipboard, key, and IME behavior.

use std::collections::HashMap;
use std::rc::Rc;

use crate::units::u123c::contract::{
    PendingQuestion, QuestionAnswer, QuestionAnswerChannel, UserQuestionState, plan_review_of,
};
use dsh_prelude::futures::StreamExt;
use dsh_prelude::futures::channel::mpsc;
use dsh_ui_prelude::Locale;
use dsh_ui_prelude::composer::{ComposerInput, ComposerInputEvent, Draft};
use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{
    self, AnyElement, Context, Entity, FocusHandle, Focusable, Render, ScrollHandle, Subscription,
    Window,
};

use super::draft_store::{QuestionDraftStore, QuestionDraftWait};
use super::flow::{
    BusyKind, ExpandedCopyId, QuestionFlowState, flow_state_for_pending, initial_drafts,
    restored_wait,
};
use super::view::{CopyToggleAction, LabelAction, QuestionFlowActions, UiAction};

/// GPUI entity rendering one pending question. Construct one per pending key;
/// the key remount boundary therefore matches the React `key={question.key}`.
pub struct QuestionComposerEntity {
    pending: PendingQuestion,
    flow: QuestionFlowState,
    store: QuestionDraftStore,
    locale: Locale,
    editors: HashMap<usize, (Entity<ComposerInput>, Subscription)>,
    sent_via_waterfall: bool,
    card_subscription: Option<Box<dyn FnOnce() + Send>>,
    answer_focus: Option<FocusHandle>,
    answer_scroll: ScrollHandle,
    _answer_focus_events: Option<[Subscription; 2]>,
    _card_task: gpui::Task<()>,
}

impl QuestionComposerEntity {
    /// Restore one card's valid draft and begin observing its carrier state.
    pub fn new(
        pending: PendingQuestion,
        store: QuestionDraftStore,
        locale: Locale,
        cx: &mut Context<Self>,
    ) -> Self {
        let review = pending.review.as_ref().map(|items| items.as_slice());
        let initial = initial_drafts(&pending.questions, review);
        let stored = store
            .snapshot()
            .progress_by_request
            .get(&pending.key)
            .cloned();
        let wait = if pending.review.is_some() {
            None
        } else {
            restored_wait(stored.as_ref(), &initial)
        };
        let mut flow = flow_state_for_pending(&pending);
        flow.restore(stored);
        if flow.wait_disposition.is_none() {
            flow.wait_disposition = wait;
        }
        match flow.wait_disposition {
            Some(QuestionDraftWait::Waiting) => pending.take_time(),
            Some(QuestionDraftWait::Editing) => pending.engage(None),
            None => {}
        }
        store.prune(&pending.live_keys());

        let (tx, mut rx) = mpsc::unbounded::<()>();
        let card_subscription = pending.subscribe(move || {
            let _ = tx.unbounded_send(());
        });
        let task = cx.spawn(async move |this, cx| {
            while rx.next().await.is_some() {
                while rx.try_recv().is_ok() {}
                if this.update(cx, |this, cx| this.card_published(cx)).is_err() {
                    break;
                }
            }
        });
        Self {
            pending,
            flow,
            store,
            locale,
            editors: HashMap::new(),
            sent_via_waterfall: false,
            card_subscription: Some(Box::new(card_subscription)),
            answer_focus: None,
            answer_scroll: ScrollHandle::new(),
            _answer_focus_events: None,
            _card_task: task,
        }
    }

    fn persist(&self) {
        self.store
            .replace(self.pending.key.clone(), self.flow.progress());
    }

    fn persist_and_notify(&self, cx: &mut Context<Self>) {
        self.persist();
        cx.notify();
    }

    /// Carrier publication: continuation of a timed call re-arms a sent draft,
    /// and closure/removal performs exactly the oracle's store cleanup.
    fn card_published(&mut self, cx: &mut Context<Self>) {
        let snapshot = self.pending.snapshot();
        if self.sent_via_waterfall && snapshot.state == UserQuestionState::Continued {
            self.sent_via_waterfall = false;
            self.flow.busy = None;
            self.flow.finish_key_failure("error.resubmit");
        }
        if snapshot.closed {
            self.store.clear(&self.pending.key);
        }
        self.store.prune(&self.pending.live_keys());
        cx.notify();
    }

    fn engage(&mut self) {
        if self.flow.wait_disposition.is_none() {
            self.flow.wait_disposition = Some(QuestionDraftWait::Editing);
        }
        self.pending.engage(None);
    }

    fn reset_scroll_if_index_changed(&mut self, before: usize) {
        if self.flow.index != before {
            self.answer_scroll
                .set_offset(gpui::point(gpui::px(0.0), gpui::px(0.0)));
        }
    }

    fn choose(&mut self, label: &str, cx: &mut Context<Self>) {
        if self.flow.locked() {
            return;
        }
        self.engage();
        let before = self.flow.index;
        self.flow.choose(label);
        self.reset_scroll_if_index_changed(before);
        self.persist_and_notify(cx);
    }

    fn previous(&mut self, cx: &mut Context<Self>) {
        if self.flow.busy.is_some() {
            return;
        }
        let before = self.flow.index;
        self.flow.previous();
        self.reset_scroll_if_index_changed(before);
        self.persist_and_notify(cx);
    }

    fn next(&mut self, cx: &mut Context<Self>) {
        if self.flow.busy.is_some() {
            return;
        }
        let before = self.flow.index;
        self.flow.next();
        self.reset_scroll_if_index_changed(before);
        self.persist_and_notify(cx);
    }

    fn toggle_copy(&mut self, copy: ExpandedCopyId, cx: &mut Context<Self>) {
        self.flow.toggle_copy(copy);
        cx.notify();
    }

    fn minimize(&mut self, cx: &mut Context<Self>) {
        if self.flow.busy.is_none() {
            self.flow.minimized = !self.flow.minimized;
            cx.notify();
        }
    }

    fn take_time(&mut self, cx: &mut Context<Self>) {
        self.flow.wait_disposition = Some(QuestionDraftWait::Waiting);
        self.pending.take_time();
        self.persist_and_notify(cx);
    }

    /// Begin asynchronous submission using the channel read in this same event turn.
    fn submit_answer(&mut self, answer: QuestionAnswer, cx: &mut Context<Self>) {
        let channel = self.pending.snapshot().channel;
        if channel == QuestionAnswerChannel::None {
            self.flow.finish_key_failure("error.unavailable");
            cx.notify();
            return;
        }
        self.flow.begin_busy(BusyKind::Answer);
        self.sent_via_waterfall = channel == QuestionAnswerChannel::Waterfall;
        let pending = self.pending.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let outcome = pending.answer(answer).await;
            let dismissal = if outcome.is_ok() && channel == QuestionAnswerChannel::Rpc {
                Some(pending.dismiss().await)
            } else {
                None
            };
            let _ = this.update(cx, |this, cx| {
                match outcome {
                    Ok(()) => {
                        if channel == QuestionAnswerChannel::Rpc {
                            this.sent_via_waterfall = false;
                            this.flow.busy = None;
                            this.flow.feedback = None;
                            if dismissal.is_some_and(|result| result.is_err()) {
                                this.flow.finish_key_failure("status.sent");
                            }
                        }
                    }
                    Err(error) => {
                        this.sent_via_waterfall = false;
                        this.flow.finish_failure(error.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn continue_flow(&mut self, cx: &mut Context<Self>) {
        if self.flow.locked() {
            return;
        }
        let before = self.flow.index;
        if let Some(answer) = self.flow.continue_flow() {
            self.persist();
            self.submit_answer(answer, cx);
        } else {
            self.persist_and_notify(cx);
        }
        self.reset_scroll_if_index_changed(before);
    }

    /// Enter on an option submits the whole batch immediately, not merely the current page.
    fn submit_batch(&mut self, cx: &mut Context<Self>) {
        if self.flow.locked() {
            return;
        }
        let before = self.flow.index;
        if let Some(answer) = self.flow.submit() {
            self.persist();
            self.submit_answer(answer, cx);
        } else {
            self.persist_and_notify(cx);
        }
        self.reset_scroll_if_index_changed(before);
    }

    fn skip(&mut self, cx: &mut Context<Self>) {
        if self.flow.locked() {
            return;
        }
        self.engage();
        let before = self.flow.index;
        if let Some(answer) = self.flow.skip_question() {
            self.persist();
            self.submit_answer(answer, cx);
        } else {
            self.persist_and_notify(cx);
        }
        self.reset_scroll_if_index_changed(before);
    }

    /// Close/cancel behavior, including the unnamed-card cancellation error path.
    fn dismiss(&mut self, cx: &mut Context<Self>) {
        use crate::units::u123c::contract::QuestionDismissal;
        if self.flow.busy.is_some() {
            return;
        }
        if self.pending.dismissal == QuestionDismissal::Hide {
            let pending = self.pending.clone();
            cx.spawn(async move |_, _| {
                let _ = pending.dismiss().await;
            })
            .detach();
            return;
        }
        if self.pending.snapshot().channel == QuestionAnswerChannel::None {
            self.flow.finish_key_failure("error.unavailable");
            cx.notify();
            return;
        }
        self.flow.begin_busy(BusyKind::Cancel);
        self.sent_via_waterfall = true;
        let pending = self.pending.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let outcome = pending.dismiss().await;
            if outcome.is_err() {
                let _ = this.update(cx, |this, cx| {
                    this.sent_via_waterfall = false;
                    this.flow.finish_failure(
                        outcome
                            .expect_err("checked cancellation failure")
                            .to_string(),
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Plan-review decision: exactly one recorded answer value, verbatim.
    fn decide_plan(&mut self, label: &str, cx: &mut Context<Self>) {
        let Some(review) = plan_review_of(&self.pending.questions) else {
            return;
        };
        self.submit_answer(
            QuestionAnswer {
                answers: vec![crate::units::u123c::contract::QuestionAnswerItem {
                    id: review.id,
                    selected: vec![label.to_owned()],
                    custom: None,
                }],
            },
            cx,
        );
    }

    /// Discuss closes the takeover without answering; a failure re-enables it.
    fn discuss_plan(&mut self, cx: &mut Context<Self>) {
        if self.flow.busy.is_some() {
            return;
        }
        self.flow.begin_busy(BusyKind::Answer);
        let pending = self.pending.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let outcome = pending.dismiss().await;
            if let Err(error) = outcome {
                let _ = this.update(cx, |this, cx| {
                    this.flow.finish_failure(error.to_string());
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn ensure_editor(&mut self, cx: &mut Context<Self>) -> Entity<ComposerInput> {
        let index = self.flow.index;
        if let Some((editor, _)) = self.editors.get(&index) {
            return editor.clone();
        }
        let text = self
            .flow
            .draft()
            .map(|draft| draft.custom.clone())
            .unwrap_or_default();
        let placeholder =
            crate::units::u123c::locales::translate(self.locale, "custom.placeholder");
        let editor = cx.new(|cx| ComposerInput::new(Draft::new(&text), placeholder, cx));
        // Enter validation belongs to the flow, not to the input's non-empty
        // draft gate: selected options can make an empty-text draft answerable.
        editor.update(cx, |input, _| input.set_can_submit(|_| true));
        let subscription = cx.subscribe(&editor, |this, editor, event, cx| match event {
            ComposerInputEvent::DraftChanged => {
                let text = editor.read(cx).draft().text().to_owned();
                if this.flow.locked() {
                    let current = this
                        .flow
                        .draft()
                        .map(|draft| draft.custom.clone())
                        .unwrap_or_default();
                    if text != current {
                        editor.update(cx, |editor, cx| {
                            editor.set_draft(Draft::new(&current), cx);
                        });
                    }
                    return;
                }
                let unchanged = this.flow.draft().is_some_and(|draft| draft.custom == text);
                if !unchanged {
                    this.engage();
                    this.flow.draft_custom(text);
                    this.persist();
                    cx.notify();
                }
            }
            ComposerInputEvent::Submit { .. } => this.continue_flow(cx),
        });
        self.editors.insert(index, (editor.clone(), subscription));
        editor
    }

    /// Remove the carrier subscription when the entity is dropped.
    pub fn release_card_subscription(&mut self) {
        if let Some(unsubscribe) = self.card_subscription.take() {
            unsubscribe();
        }
    }

    fn action(
        weak: gpui::WeakEntity<Self>,
        run: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> UiAction {
        Rc::new(move |_, cx| {
            let _ = weak.update(cx, |this, cx| run(this, cx));
        })
    }

    fn label_action(
        weak: gpui::WeakEntity<Self>,
        run: impl Fn(&mut Self, &str, &mut Context<Self>) + 'static,
    ) -> LabelAction {
        Rc::new(move |label, _, cx| {
            let _ = weak.update(cx, |this, cx| run(this, label, cx));
        })
    }

    fn copy_action(weak: gpui::WeakEntity<Self>) -> CopyToggleAction {
        Rc::new(move |copy, _, cx| {
            let _ = weak.update(cx, |this, cx| this.toggle_copy(copy, cx));
        })
    }
}

impl Drop for QuestionComposerEntity {
    fn drop(&mut self) {
        self.release_card_subscription();
    }
}

impl Render for QuestionComposerEntity {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Locale catalogs may be swapped by the host; rendering rereads the entity locale.
        if self.answer_focus.is_none() {
            let focus = cx.focus_handle();
            // `focusin`/`focusout` on the oracle's answer surface include every
            // descendant. GPUI's focus path APIs provide the same containment.
            let events = [
                cx.on_focus_in(&focus, window, |this, _, cx| {
                    this.pending.hold_focus(None);
                    cx.notify();
                }),
                cx.on_focus_out(&focus, window, |this, _, _, cx| {
                    this.pending.release_focus(None);
                    cx.notify();
                }),
            ];
            self.answer_focus = Some(focus);
            self._answer_focus_events = Some(events);
        }
        let card = self.pending.snapshot();
        let compact = f32::from(window.viewport_size().width) <= 720.0;
        let weak = cx.weak_entity();
        if let Some(review) = plan_review_of(&self.pending.questions) {
            let decide = Self::label_action(weak.clone(), |this, label, cx| {
                this.decide_plan(label, cx);
            });
            let discuss = Self::action(weak, |this, cx| this.discuss_plan(cx));
            return super::view::plan_review_panel(
                &self.pending,
                &review,
                self.flow.busy.is_some(),
                self.flow
                    .feedback
                    .as_ref()
                    .map(|feedback| feedback.render(self.locale)),
                self.locale,
                decide,
                discuss,
                None,
                compact,
                cx,
            );
        }

        let question_index = self.flow.index;
        let needs_editor = !self.flow.review
            && self
                .flow
                .questions
                .get(question_index)
                .is_some_and(|question| {
                    !question.options.is_empty()
                        || self.flow.drafts.get(question_index).is_some_and(|draft| {
                            !draft.custom.is_empty() || question.options.is_empty()
                        })
                });
        let editor = needs_editor.then(|| self.ensure_editor(cx));
        if let Some(editor) = &editor {
            let wanted = self
                .flow
                .draft()
                .map(|draft| draft.custom.clone())
                .unwrap_or_default();
            let actual = editor.read(cx).draft().text().to_owned();
            if actual != wanted && !self.flow.locked() {
                editor.update(cx, |editor, cx| editor.set_draft(Draft::new(&wanted), cx));
            }
            let autofocus = self
                .flow
                .question()
                .is_some_and(|question| question.options.is_empty())
                && card.channel != QuestionAnswerChannel::None
                && card.countdown.is_none()
                && !self.flow.locked()
                && !self.flow.focused_questions.contains(&question_index);
            if autofocus {
                self.flow.focused_questions.insert(question_index);
                window.focus(&editor.read(cx).focus_handle(cx));
            }
        }
        let custom_editor = editor.map(|entity| entity.into_any_element());
        let actions = QuestionFlowActions {
            choose: Self::label_action(weak.clone(), |this, label, cx| this.choose(label, cx)),
            previous: Self::action(weak.clone(), |this, cx| this.previous(cx)),
            next: Self::action(weak.clone(), |this, cx| this.next(cx)),
            continue_flow: Self::action(weak.clone(), |this, cx| this.continue_flow(cx)),
            submit: Self::action(weak.clone(), |this, cx| this.submit_batch(cx)),
            skip: Self::action(weak.clone(), |this, cx| this.skip(cx)),
            dismiss: Self::action(weak.clone(), |this, cx| this.dismiss(cx)),
            minimize: Self::action(weak.clone(), |this, cx| this.minimize(cx)),
            take_time: Self::action(weak, |this, cx| this.take_time(cx)),
            toggle_copy: Self::copy_action(cx.weak_entity()),
        };
        super::view::question_composer_view(
            &self.pending,
            &self.flow,
            &card,
            self.locale,
            (f32::from(window.viewport_size().height) * 0.6).min(520.0),
            compact,
            self.answer_focus.as_ref(),
            &self.answer_scroll,
            custom_editor,
            actions,
            cx,
        )
        .into_any_element()
    }
}

/// Construct the entity through GPUI's owner context.
pub fn create_question_composer_entity(
    pending: PendingQuestion,
    store: QuestionDraftStore,
    locale: Locale,
    cx: &mut Context<QuestionComposerEntity>,
) -> QuestionComposerEntity {
    QuestionComposerEntity::new(pending, store, locale, cx)
}

/// Type-erased render convenience for hosts that assemble the composer seat as children.
pub fn render_question_composer_entity(entity: Entity<QuestionComposerEntity>) -> AnyElement {
    entity.into_any_element()
}
