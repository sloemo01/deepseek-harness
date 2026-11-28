//! Session rename dialog of `session-actions/RenameSession.tsx`.
//!
//! Sessions have no client-side name-conflict rule (the host normalizes),
//! and unlike Workspace rename an unchanged title is NOT blocked. An
//! unnamed Session starts with an empty draft and requires a name.

use dsh_ui_prelude::composer::{ComposerInput, ComposerInputEvent, Draft};
use dsh_ui_prelude::{
    ActiveTheme, div,
    gpui::{
        App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, KeyDownEvent,
        Render, Subscription, Window, prelude::*, px,
    },
    icon,
};

use crate::units::u163a::locales::WorkspaceCopy;
use crate::units::u163a::model::SessionId;
use crate::units::u163b::contract::SessionRenameTarget;
use crate::units::u163b::dialogs::{
    dialog_panel, dialog_title, error_line, footer_button, modal_overlay, rename_input_frame,
};
use crate::units::u163b::styles::radius;
use crate::units::u163c::tooltip_text;

/// One request's dialog: the draft seeds from the request on mount;
/// in-flight and error state die with it.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionRenameForm {
    pub session_id: SessionId,
    pub draft: String,
    pub renaming: bool,
    pub error: Option<String>,
    /// IME composition: Enter that commits a composition must not submit.
    pub composing: bool,
}

impl SessionRenameForm {
    pub fn new(request: &SessionRenameTarget) -> Self {
        Self {
            session_id: request.session_id.clone(),
            draft: request.current_title.clone(),
            renaming: false,
            error: None,
            composing: false,
        }
    }

    pub fn trimmed(&self) -> &str {
        self.draft.trim()
    }

    /// Editing the draft clears a previously shown rejection.
    pub fn set_draft(&mut self, draft: impl Into<String>) {
        self.draft = draft.into();
        self.error = None;
    }

    /// Only in-flight or empty drafts block; unchanged titles are allowed
    /// (unlike the Workspace rename).
    pub fn blocked(&self) -> bool {
        self.renaming || self.trimmed().is_empty()
    }

    pub fn enter_submits(&self) -> bool {
        !self.composing
    }

    pub fn can_close(&self) -> bool {
        !self.renaming
    }

    pub fn begin_confirm(&mut self) -> bool {
        if self.blocked() {
            return false;
        }
        self.renaming = true;
        self.error = None;
        true
    }

    pub fn resolve_confirmed(&mut self) {
        self.renaming = false;
    }

    pub fn reject(&mut self, message: impl Into<String>) {
        self.renaming = false;
        self.error = Some(message.into());
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SessionRenameEvent {
    /// Confirm pressed: run the Host rename hop with the trimmed draft.
    RenameRequested {
        session_id: SessionId,
        title: String,
    },
    /// Dialog consumed or cancelled (`settleSessionRename`).
    Settled,
}

impl EventEmitter<SessionRenameEvent> for SessionRenameView {}

/// The `shell.overlay` entry: nothing while no rename is requested,
/// otherwise one dialog per request (keyed by the Session, so a new request
/// starts a fresh draft).
pub struct SessionRenameView {
    copy: WorkspaceCopy,
    pub form: Option<SessionRenameForm>,
    input: Option<Entity<ComposerInput>>,
    focus: FocusHandle,
    needs_input_focus: bool,
    _subscriptions: Vec<Subscription>,
}

impl SessionRenameView {
    pub fn new(copy: WorkspaceCopy, cx: &mut Context<Self>) -> Self {
        Self {
            copy,
            form: None,
            input: None,
            focus: cx.focus_handle(),
            needs_input_focus: false,
            _subscriptions: Vec::new(),
        }
    }

    /// Open one request's dialog keyed by the Session: a new request starts
    /// a fresh draft (the TypeScript `key={request.sessionId}` remount), and
    /// the field selects its seeded draft on mount focus.
    pub fn open(&mut self, request: &SessionRenameTarget, cx: &mut Context<Self>) {
        self._subscriptions.clear();
        let form = SessionRenameForm::new(request);
        let input = cx.new(|cx| {
            let mut draft = Draft::new(&form.draft);
            draft.select_all();
            let mut input = ComposerInput::new(draft, "", cx);
            input.set_enter_arbitration(|_| false);
            input
        });
        self._subscriptions
            .push(cx.subscribe(&input, |view, input, event, cx| match event {
                ComposerInputEvent::DraftChanged => {
                    let text = input.read(cx).draft().text().replace('\n', "");
                    if let Some(form) = view.form.as_mut() {
                        if text != form.draft {
                            form.set_draft(text);
                            cx.notify();
                        }
                    }
                }
                ComposerInputEvent::Submit { .. } => {
                    view.confirm(cx);
                }
            }));
        self.input = Some(input);
        self.needs_input_focus = true;
        self.form = Some(form);
        cx.notify();
    }

    pub fn settle(&mut self, cx: &mut Context<Self>) {
        self.form = None;
        self.input = None;
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        let closeable = self.form.as_ref().is_some_and(|form| form.can_close());
        if closeable {
            cx.emit(SessionRenameEvent::Settled);
            cx.notify();
        }
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        // Sync the committed draft from the input: a fast Enter can race the
        // draft-changed notification.
        if let (Some(form), Some(input)) = (self.form.as_mut(), self.input.as_ref()) {
            let text = input.read(cx).draft().text().replace('\n', "");
            if text != form.draft {
                form.set_draft(text);
            }
        }
        let Some(form) = self.form.as_mut() else {
            return;
        };
        if form.begin_confirm() {
            cx.emit(SessionRenameEvent::RenameRequested {
                session_id: form.session_id.clone(),
                title: form.trimmed().to_string(),
            });
            cx.notify();
        }
    }

    /// Integration outcome reporting.
    pub fn hop_resolved(&mut self, cx: &mut Context<Self>) {
        if let Some(form) = self.form.as_mut() {
            form.resolve_confirmed();
        }
        cx.emit(SessionRenameEvent::Settled);
        cx.notify();
    }

    pub fn hop_rejected(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        if let Some(form) = self.form.as_mut() {
            form.reject(message);
        }
        cx.notify();
    }
}

impl Focusable for SessionRenameView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SessionRenameView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(form) = self.form.clone() else {
            return div().into_any_element();
        };
        if self.needs_input_focus {
            self.needs_input_focus = false;
            if let Some(input) = self.input.as_ref() {
                input.read(cx).focus_handle(cx).focus(window);
            }
        }
        let title = self.copy.t("rename.session.title");
        let cancel = self.copy.t("cancel");
        let confirm_label = self.copy.t("rename");
        let close_label = self.copy.t("close");
        let mut body = dialog_panel(cx)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.close(cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(dialog_title(title))
                    .child(
                        div()
                            .id("session-rename-close")
                            .cursor_pointer()
                            .rounded(px(radius::SM))
                            .tooltip(tooltip_text(close_label))
                            .child(icon("close-outline").size(18.0))
                            .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
                    ),
            )
            .when_some(self.input.clone(), |el, input| {
                el.child(rename_input_frame(input, form.renaming, cx))
            });
        if let Some(error) = form.error.clone() {
            body = body.child(error_line(error.into(), cx));
        }
        body = body.child(
            div()
                .flex()
                .justify_end()
                .gap(px(8.0))
                .child(
                    footer_button(
                        "session-rename-cancel",
                        cancel,
                        false,
                        false,
                        form.renaming,
                        cx,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
                )
                .child(
                    footer_button(
                        "session-rename-confirm",
                        confirm_label,
                        true,
                        false,
                        form.blocked(),
                        cx,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                ),
        );
        modal_overlay(body.into_any_element(), cx)
    }
}

pub type SessionRenameEntity = Entity<SessionRenameView>;

#[cfg(test)]
mod tests {
    use super::*;

    fn target() -> SessionRenameTarget {
        SessionRenameTarget {
            session_id: "s1".to_string(),
            current_title: "Alpha".to_string(),
        }
    }

    #[test]
    fn unchanged_title_is_not_blocked() {
        let form = SessionRenameForm::new(&target());
        assert!(!form.blocked());
    }

    #[test]
    fn empty_trimmed_draft_blocks() {
        let mut form = SessionRenameForm::new(&target());
        form.set_draft("   ");
        assert!(form.blocked());
        assert!(!form.begin_confirm());
    }

    #[test]
    fn confirm_uses_trimmed_draft() {
        let mut form = SessionRenameForm::new(&target());
        form.set_draft("  Beta  ");
        assert!(form.begin_confirm());
        assert_eq!(form.trimmed(), "Beta");
        form.reject("host said no");
        assert!(!form.renaming);
        assert_eq!(form.error.as_deref(), Some("host said no"));
    }

    #[test]
    fn ime_composition_guards_enter() {
        let mut form = SessionRenameForm::new(&target());
        assert!(form.enter_submits());
        form.composing = true;
        assert!(!form.enter_submits());
    }
}
