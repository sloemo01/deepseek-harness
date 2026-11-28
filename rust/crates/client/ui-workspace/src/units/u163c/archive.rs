//! Archive hover button and the stop-and-archive confirmation of
//! `session-actions/ArchiveSession.tsx`.

use dsh_ui_prelude::gpui;
use dsh_ui_prelude::{
    ActiveTheme, div,
    gpui::{
        AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
        KeyDownEvent, Render, Window, prelude::*, px,
    },
    icon,
};

use crate::units::u163a::locales::WorkspaceCopy;
use crate::units::u163a::model::SessionId;
use crate::units::u163b::contract::{SessionActivity, SessionArchiveConfirmRequest};
use crate::units::u163b::dialogs::{
    dialog_panel, dialog_title, error_line, footer_button, modal_overlay, status_line,
};
use crate::units::u163b::styles::{dialog, radius, row_icon_button};
use crate::units::u163c::tooltip_text;

/// Archive hover button state: membership plus access for the current toggle.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ArchiveState {
    pub archived: bool,
    pub allowed: bool,
}

impl ArchiveState {
    /// Absent while the Session's access snapshot excludes the toggle.
    pub fn visible(self) -> bool {
        self.allowed
    }
}

/// Tooltip and aria keys for the current state.
pub fn archive_copy_keys(archived: bool) -> (&'static str, &'static str) {
    if archived {
        ("actions.unarchive", "menu.unarchiveSession")
    } else {
        ("actions.archive", "menu.archiveSession")
    }
}

pub fn archive_glyph(archived: bool) -> &'static str {
    if archived {
        "unarchive-outline"
    } else {
        "archive-outline"
    }
}

/// Render the archive row button (order 100). Click dispatch is
/// integration-owned, as with the pin button.
pub fn archive_button(
    id: impl Into<gpui::ElementId>,
    state: ArchiveState,
    copy: WorkspaceCopy,
    cx: &App,
) -> Option<gpui::Stateful<gpui::Div>> {
    if !state.visible() {
        return None;
    }
    let palette = cx.theme().palette;
    let (tooltip_key, _) = archive_copy_keys(state.archived);
    let tooltip = copy.t(tooltip_key);
    Some(
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(row_icon_button::SIZE))
            .h(px(row_icon_button::SIZE))
            .m(px(row_icon_button::MARGIN))
            .rounded(px(radius::XS))
            .cursor_pointer()
            .text_color(palette.alias_label_tertiary)
            .hover(move |style| style.text_color(palette.alias_label_primary))
            .tooltip(tooltip_text(tooltip))
            .child(icon(archive_glyph(state.archived)).size(row_icon_button::GLYPH)),
    )
}

/// One family's line: its count and the items' labels (ids when a family
/// carries no label). A family this dictionary does not know falls through
/// to the generic line.
pub fn activity_line(entry: &SessionActivity, copy: WorkspaceCopy) -> String {
    let items = &entry.items;
    let n = items.len() as u64;
    let separator = copy.t("archive.confirm.listSeparator");
    let separator_str: &str = separator.as_ref();
    let names = items
        .iter()
        .map(|item| item.label.clone().unwrap_or_else(|| item.id.clone()))
        .collect::<Vec<_>>()
        .join(separator_str);
    let plural = if n == 1 { "one" } else { "other" };
    let n_string = n.to_string();
    match entry.kind.as_str() {
        "turn" => copy.t("archive.confirm.turn").to_string(),
        "subagent" => copy
            .t_with(
                &format!("archive.confirm.subagents.{plural}"),
                &[("n", n_string.as_str()), ("names", names.as_str())],
            )
            .to_string(),
        "job" => copy
            .t_with(
                &format!("archive.confirm.jobs.{plural}"),
                &[("n", n_string.as_str()), ("names", names.as_str())],
            )
            .to_string(),
        "schedule" => copy
            .t_with(
                &format!("archive.confirm.schedules.{plural}"),
                &[("n", n_string.as_str()), ("names", names.as_str())],
            )
            .to_string(),
        kind => copy
            .t_with(
                &format!("archive.confirm.other.{plural}"),
                &[("kind", kind), ("n", n_string.as_str())],
            )
            .to_string(),
    }
}

/// Confirmation form state for one request; in-flight and error state die
/// with it.
#[derive(Clone, Debug, PartialEq)]
pub struct ArchiveConfirmForm {
    pub session_id: SessionId,
    pub display_title: String,
    pub activity: Vec<SessionActivity>,
    pub archiving: bool,
    pub error: Option<String>,
}

impl ArchiveConfirmForm {
    pub fn new(request: &SessionArchiveConfirmRequest) -> Self {
        Self {
            session_id: request.session_id.clone(),
            display_title: request.display_title.clone(),
            activity: request.activity.clone(),
            archiving: false,
            error: None,
        }
    }

    pub fn can_close(&self) -> bool {
        !self.archiving
    }

    pub fn begin_confirm(&mut self) -> bool {
        if self.archiving {
            return false;
        }
        self.archiving = true;
        self.error = None;
        true
    }

    pub fn resolve_confirmed(&mut self) {
        self.archiving = false;
    }

    pub fn reject(&mut self, message: impl Into<String>) {
        self.archiving = false;
        self.error = Some(message.into());
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ArchiveConfirmEvent {
    /// Confirm pressed: run the stop-and-archive Host hop.
    StopAndArchiveRequested { session_id: SessionId },
    /// Dialog consumed or cancelled (`settleSessionArchive`).
    Settled,
}

impl EventEmitter<ArchiveConfirmEvent> for SessionArchiveConfirmView {}

/// The `shell.overlay` entry: nothing while no confirmation is pending,
/// otherwise one dialog per request (keyed by the Session).
pub struct SessionArchiveConfirmView {
    copy: WorkspaceCopy,
    pub form: Option<ArchiveConfirmForm>,
    focus: FocusHandle,
}

impl SessionArchiveConfirmView {
    pub fn new(copy: WorkspaceCopy, cx: &mut Context<Self>) -> Self {
        Self {
            copy,
            form: None,
            focus: cx.focus_handle(),
        }
    }

    /// Open the dialog for one pending confirmation. A new request starts a
    /// fresh form (the TypeScript `key={request.sessionId}` remount).
    pub fn open(&mut self, request: &SessionArchiveConfirmRequest, cx: &mut Context<Self>) {
        self.form = Some(ArchiveConfirmForm::new(request));
        cx.notify();
    }

    pub fn settle(&mut self, cx: &mut Context<Self>) {
        self.form = None;
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        let closeable = self.form.as_ref().is_some_and(|form| form.can_close());
        if closeable {
            cx.emit(ArchiveConfirmEvent::Settled);
            cx.notify();
        }
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_mut() else {
            return;
        };
        if form.begin_confirm() {
            cx.emit(ArchiveConfirmEvent::StopAndArchiveRequested {
                session_id: form.session_id.clone(),
            });
            cx.notify();
        }
    }

    /// Integration outcome reporting.
    pub fn hop_resolved(&mut self, cx: &mut Context<Self>) {
        if let Some(form) = self.form.as_mut() {
            form.resolve_confirmed();
        }
        cx.emit(ArchiveConfirmEvent::Settled);
        cx.notify();
    }

    pub fn hop_rejected(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        if let Some(form) = self.form.as_mut() {
            form.reject(message);
        }
        cx.notify();
    }
}

impl Focusable for SessionArchiveConfirmView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SessionArchiveConfirmView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = window;
        let Some(form) = self.form.clone() else {
            return div().into_any_element();
        };
        let palette = cx.theme().palette;
        let title = self.copy.t("archive.confirm.title");
        let description = self.copy.t_with(
            "archive.confirm.desc",
            &[("title", form.display_title.as_str())],
        );
        let cancel = self.copy.t("cancel");
        let confirm_label = self.copy.t("archive.confirm.action");
        let close_label = self.copy.t("close");
        // `archive.confirm.activity` is the list's aria-label in the web
        // implementation; it is not visible copy. The integration shell's
        // accessibility tree carries it on the list node.
        let _activity_aria = self.copy.t("archive.confirm.activity");
        let lines: Vec<AnyElement> = form
            .activity
            .iter()
            .map(|entry| {
                div()
                    .overflow_hidden()
                    .child(activity_line(entry, self.copy))
                    .into_any_element()
            })
            .collect();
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
                            .id("archive-confirm-close")
                            .cursor_pointer()
                            .rounded(px(radius::SM))
                            .tooltip(tooltip_text(close_label))
                            .child(icon("close-outline").size(18.0))
                            .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
                    ),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .text_color(palette.alias_label_secondary)
                    .child(description),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .mb(px(dialog::ACTIVITY_MARGIN_BOTTOM))
                    .pl(px(dialog::ACTIVITY_PADDING_LEFT))
                    .text_size(px(dialog::ACTIVITY_FONT))
                    .line_height(px(dialog::ACTIVITY_LINE))
                    .text_color(palette.alias_label_primary)
                    .children(lines),
            );
        if form.archiving {
            body = body.child(status_line(self.copy.t("archive.confirm.pending"), cx));
        }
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
                        "archive-confirm-cancel",
                        cancel,
                        false,
                        false,
                        form.archiving,
                        cx,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
                )
                .child(
                    footer_button(
                        "archive-confirm-action",
                        confirm_label,
                        false,
                        true,
                        form.archiving,
                        cx,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                ),
        );
        modal_overlay(body.into_any_element(), cx)
    }
}

/// Helper alias for integration wiring.
pub type SessionArchiveConfirmEntity = Entity<SessionArchiveConfirmView>;

#[cfg(test)]
mod tests {
    use dsh_ui_prelude::Locale;

    use super::*;
    use crate::units::u163a::locales::workspace_copy;

    fn activity(kind: &str, items: &[(&str, Option<&str>)]) -> SessionActivity {
        SessionActivity {
            kind: kind.to_string(),
            items: items
                .iter()
                .map(
                    |(id, label)| crate::units::u163b::contract::SessionActivityItem {
                        id: (*id).to_string(),
                        label: label.map(|label| label.to_string()),
                    },
                )
                .collect(),
        }
    }

    #[test]
    fn turn_line_uses_its_own_copy() {
        let copy = workspace_copy(Locale::En);
        let line = activity_line(&activity("turn", &[("t1", None)]), copy);
        assert_eq!(line, copy.t("archive.confirm.turn").to_string());
    }

    #[test]
    fn subagent_lines_pluralize_and_join_names() {
        let copy = workspace_copy(Locale::En);
        let one = activity_line(&activity("subagent", &[("s1", Some("Research"))]), copy);
        assert!(one.contains('1'), "{one}");
        assert!(one.contains("Research"), "{one}");
        let many = activity_line(
            &activity("subagent", &[("s1", Some("A")), ("s2", Some("B"))]),
            copy,
        );
        assert!(many.contains('2'), "{many}");
        assert!(many.contains('A') && many.contains('B'), "{many}");
    }

    #[test]
    fn unlabeled_items_fall_back_to_ids() {
        let copy = workspace_copy(Locale::En);
        let line = activity_line(&activity("job", &[("job-9", None)]), copy);
        assert!(line.contains("job-9"), "{line}");
    }

    #[test]
    fn unknown_kind_uses_generic_line() {
        let copy = workspace_copy(Locale::En);
        let line = activity_line(&activity("quantum", &[]), copy);
        assert!(line.contains("quantum"), "{line}");
    }

    #[test]
    fn separator_is_locale_owned() {
        let zh = workspace_copy(Locale::Zh);
        let line = activity_line(
            &activity("subagent", &[("s1", Some("甲")), ("s2", Some("乙"))]),
            zh,
        );
        assert!(line.contains('、'), "{line}");
    }

    #[test]
    fn form_lifecycle() {
        let request = SessionArchiveConfirmRequest {
            session_id: "s1".to_string(),
            display_title: "Alpha".to_string(),
            activity: vec![],
        };
        let mut form = ArchiveConfirmForm::new(&request);
        assert!(form.begin_confirm());
        assert!(!form.can_close());
        form.reject("nope");
        assert_eq!(form.error.as_deref(), Some("nope"));
        assert!(form.can_close());
    }
}
