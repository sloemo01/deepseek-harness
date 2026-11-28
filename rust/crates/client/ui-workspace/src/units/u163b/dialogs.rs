//! Workspace rename and delete dialogs of `rows/WorkspaceDialogs.tsx`, keyed
//! by their captured request.
//!
//! The TypeScript component is a pair of controlled Modals whose mutation
//! state lives in React state. The native rewrite splits the exact behavior
//! into platform-neutral state machines ([`WorkspaceRenameDialog`],
//! [`WorkspaceDeleteDialog`]) and a GPUI render adapter
//! ([`WorkspaceDialogsView`]). Host mutation hops are integration-owned; the
//! state machines model the promise lifecycle explicitly through
//! `begin_confirm` / resolution / rejection.

use dsh_ui_prelude::composer::{ComposerInput, ComposerInputEvent, Draft};
use dsh_ui_prelude::{
    ActiveTheme, div,
    gpui::{
        self, AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
        KeyDownEvent, Render, SharedString, Subscription, Window, prelude::*, px,
    },
    icon,
};

use crate::units::u163a::locales::WorkspaceCopy;
use crate::units::u163a::model::{WorkspaceId, WorkspaceView};
use crate::units::u163b::contract::{WorkspaceActionKind, WorkspaceActionRequest};
use crate::units::u163b::styles::{dialog, radius};
use crate::units::u163c::tooltip_text;

/// Rename dialog state for one captured request. The draft seeds from the
/// request's display title; in-flight and error state die with the request.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceRenameDialog {
    pub workspace_id: WorkspaceId,
    /// Title the Workspace already carries on the Host; an unchanged draft
    /// is not a rename.
    pub stored_title: String,
    pub draft: String,
    pub renaming: bool,
    pub error: Option<String>,
}

impl WorkspaceRenameDialog {
    /// Seed the draft from the row's displayed title.
    pub fn new(request: &WorkspaceActionRequest) -> Self {
        Self {
            workspace_id: request.workspace_id.clone(),
            stored_title: request.stored_title.clone(),
            draft: request.display_title.clone(),
            renaming: false,
            error: None,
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

    /// True when another Workspace already carries the trimmed title.
    ///
    /// Self is excluded by identity, not by title: the draft is seeded with
    /// the localized label, which for an automatically titled Workspace
    /// equals its own displayed title without being a conflict with itself.
    pub fn is_duplicate(&self, workspaces: &[WorkspaceView]) -> bool {
        let trimmed = self.trimmed();
        !trimmed.is_empty()
            && workspaces.iter().any(|workspace| {
                workspace.workspace_id != self.workspace_id && workspace.title == trimmed
            })
    }

    /// The confirm affordance gate: in flight, empty, unchanged, or
    /// conflicting drafts block the rename.
    pub fn blocked(&self, workspaces: &[WorkspaceView]) -> bool {
        self.renaming
            || self.trimmed().is_empty()
            || self.trimmed() == self.stored_title
            || self.is_duplicate(workspaces)
    }

    /// Close is refused while the mutation is in flight.
    pub fn can_close(&self) -> bool {
        !self.renaming
    }

    /// Start the mutation; returns false when the gate blocks it. The caller
    /// then performs the Host `renameWorkspace` hop and reports the outcome
    /// through [`Self::resolve_confirmed`] / [`Self::reject`].
    pub fn begin_confirm(&mut self, workspaces: &[WorkspaceView]) -> bool {
        if self.blocked(workspaces) {
            return false;
        }
        self.renaming = true;
        self.error = None;
        true
    }

    /// Host accepted the rename: the dialog settles closed.
    pub fn resolve_confirmed(&mut self) {
        self.renaming = false;
    }

    /// Host rejected; the surface shows the failure message (`reason.message`
    /// semantics of the TypeScript catch).
    pub fn reject(&mut self, message: impl Into<String>) {
        self.renaming = false;
        self.error = Some(message.into());
    }

    /// Cancel/close settlement: clears the error like the TypeScript close.
    pub fn close(&mut self) -> bool {
        if !self.can_close() {
            return false;
        }
        self.error = None;
        true
    }
}

/// Delete confirmation state for one captured request.
///
/// The TypeScript dialog holds a `deleteCommittedId`: the confirmation stays
/// pending until the component has rendered the committed list projection
/// without the deleted id. Closing earlier exposes one stale frame to the
/// next Create Workspace gesture, so settlement is list-driven.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceDeleteDialog {
    pub workspace_id: WorkspaceId,
    pub display_title: String,
    pub deleting: bool,
    pub error: Option<String>,
    committed: bool,
}

impl WorkspaceDeleteDialog {
    pub fn new(request: &WorkspaceActionRequest) -> Self {
        Self {
            workspace_id: request.workspace_id.clone(),
            display_title: request.display_title.clone(),
            deleting: false,
            error: None,
            committed: false,
        }
    }

    pub fn can_close(&self) -> bool {
        !self.deleting
    }

    /// Start the Host `deleteWorkspace` hop.
    pub fn begin_confirm(&mut self) -> bool {
        if self.deleting {
            return false;
        }
        self.deleting = true;
        self.committed = false;
        self.error = None;
        true
    }

    /// Host hop resolved: keep the confirmation pending until the workspace
    /// list projection no longer carries the id.
    pub fn resolve_committed(&mut self) {
        self.committed = true;
    }

    pub fn reject(&mut self, message: impl Into<String>) {
        self.deleting = false;
        self.committed = false;
        self.error = Some(message.into());
    }

    /// The `useEffect` settlement: once a committed id no longer appears in
    /// the workspace list, the dialog closes. Returns true on the frame the
    /// dialog settles.
    pub fn settle_if_absent(&mut self, workspaces: &[WorkspaceView]) -> bool {
        if !self.committed {
            return false;
        }
        if workspaces
            .iter()
            .any(|workspace| workspace.workspace_id == self.workspace_id)
        {
            return false;
        }
        self.deleting = false;
        self.committed = false;
        true
    }

    pub fn close(&mut self) -> bool {
        if !self.can_close() {
            return false;
        }
        self.error = None;
        true
    }
}

/// Events the dialog surface raises toward its owner.
#[derive(Clone, Debug, PartialEq)]
pub enum WorkspaceDialogEvent {
    /// Request the Host rename hop for the captured Workspace.
    RenameRequested {
        workspace_id: WorkspaceId,
        title: String,
    },
    /// Request the Host delete hop for the captured Workspace.
    DeleteRequested { workspace_id: WorkspaceId },
    /// The dialog consumed or cancelled its request (`settleWorkspaceAction`).
    Settled,
}

impl EventEmitter<WorkspaceDialogEvent> for WorkspaceDialogsView {}

/// The pair of keyed workspace dialogs. At most one is open per captured
/// request, exactly mirroring the two TypeScript Modals.
///
/// `workspaces` is the live list projection the rename gate reads for the
/// duplicate conflict rule; integration refreshes it through
/// [`Self::set_workspaces`].
pub struct WorkspaceDialogsView {
    copy: WorkspaceCopy,
    pub rename: Option<WorkspaceRenameDialog>,
    pub delete: Option<WorkspaceDeleteDialog>,
    workspaces: Vec<WorkspaceView>,
    rename_input: Option<Entity<ComposerInput>>,
    focus: FocusHandle,
    needs_input_focus: bool,
    _subscriptions: Vec<Subscription>,
}

impl WorkspaceDialogsView {
    pub fn new(copy: WorkspaceCopy, cx: &mut Context<Self>) -> Self {
        Self {
            copy,
            rename: None,
            delete: None,
            workspaces: Vec::new(),
            rename_input: None,
            focus: cx.focus_handle(),
            needs_input_focus: false,
            _subscriptions: Vec::new(),
        }
    }

    /// The live workspace projection the duplicate rule reads.
    pub fn set_workspaces(&mut self, workspaces: Vec<WorkspaceView>, cx: &mut Context<Self>) {
        self.workspaces = workspaces;
        // The list-projection settlement drives the delete confirmation.
        let settled = self
            .delete
            .as_mut()
            .is_some_and(|form| form.settle_if_absent(&self.workspaces));
        if settled {
            self.delete = None;
            cx.emit(WorkspaceDialogEvent::Settled);
        }
        cx.notify();
    }

    /// Open the dialog pair for one captured request. A rename request keys
    /// the rename form; a delete request keys the delete confirmation.
    pub fn open(&mut self, request: &WorkspaceActionRequest, cx: &mut Context<Self>) {
        self._subscriptions.clear();
        match request.action {
            WorkspaceActionKind::Rename => {
                let form = WorkspaceRenameDialog::new(request);
                // Mount-time behavior: the field selects its whole draft on
                // focus (`onFocus` → `e.target.select()`); the input opens
                // already focused, so the draft starts fully selected.
                let input = cx.new(|cx| {
                    let mut draft = Draft::new(&form.draft);
                    draft.select_all();
                    let mut input = ComposerInput::new(draft, "", cx);
                    input.set_enter_arbitration(|_| false);
                    input
                });
                self._subscriptions.push(cx.subscribe(
                    &input,
                    |view, input, event, cx| match event {
                        ComposerInputEvent::DraftChanged => {
                            let text = input.read(cx).draft().text().replace('\n', "");
                            if let Some(form) = view.rename.as_mut() {
                                if text != form.draft {
                                    form.set_draft(text);
                                    cx.notify();
                                }
                            }
                        }
                        ComposerInputEvent::Submit { .. } => {
                            view.confirm_rename(cx);
                        }
                    },
                ));
                self.rename_input = Some(input);
                self.needs_input_focus = true;
                self.rename = Some(form);
                self.delete = None;
            }
            WorkspaceActionKind::Delete => {
                self.delete = Some(WorkspaceDeleteDialog::new(request));
                self.rename = None;
                self.rename_input = None;
            }
        }
        cx.notify();
    }

    /// `settleWorkspaceAction`: dismiss whichever dialog is open.
    pub fn settle(&mut self, cx: &mut Context<Self>) {
        self.rename = None;
        self.delete = None;
        self.rename_input = None;
        cx.notify();
    }

    fn close_rename(&mut self, cx: &mut Context<Self>) {
        let closeable = self.rename.as_mut().is_some_and(|form| form.close());
        if closeable {
            cx.emit(WorkspaceDialogEvent::Settled);
            cx.notify();
        }
    }

    fn confirm_rename(&mut self, cx: &mut Context<Self>) {
        // Sync the committed draft from the input: a fast Enter can race the
        // draft-changed notification.
        if let (Some(form), Some(input)) = (self.rename.as_mut(), self.rename_input.as_ref()) {
            let text = input.read(cx).draft().text().replace('\n', "");
            if text != form.draft {
                form.set_draft(text);
            }
        }
        let workspaces = self.workspaces.clone();
        let Some(form) = self.rename.as_mut() else {
            return;
        };
        if form.begin_confirm(&workspaces) {
            cx.emit(WorkspaceDialogEvent::RenameRequested {
                workspace_id: form.workspace_id.clone(),
                title: form.trimmed().to_string(),
            });
            cx.notify();
        }
    }

    fn close_delete(&mut self, cx: &mut Context<Self>) {
        let closeable = self.delete.as_mut().is_some_and(|form| form.close());
        if closeable {
            cx.emit(WorkspaceDialogEvent::Settled);
            cx.notify();
        }
    }

    fn confirm_delete(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.delete.as_mut() else {
            return;
        };
        if form.begin_confirm() {
            cx.emit(WorkspaceDialogEvent::DeleteRequested {
                workspace_id: form.workspace_id.clone(),
            });
            cx.notify();
        }
    }

    /// Integration outcome reporting for the Host hops.
    pub fn rename_resolved(&mut self, cx: &mut Context<Self>) {
        if let Some(form) = self.rename.as_mut() {
            form.resolve_confirmed();
        }
        cx.emit(WorkspaceDialogEvent::Settled);
        cx.notify();
    }

    pub fn rename_rejected(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        if let Some(form) = self.rename.as_mut() {
            form.reject(message);
        }
        cx.notify();
    }

    pub fn delete_committed(&mut self, cx: &mut Context<Self>) {
        if let Some(form) = self.delete.as_mut() {
            form.resolve_committed();
        }
        cx.notify();
    }

    pub fn delete_rejected(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        if let Some(form) = self.delete.as_mut() {
            form.reject(message);
        }
        cx.notify();
    }
}

impl Focusable for WorkspaceDialogsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Modal frame geometry shared by the workspace dialog family (the same
/// figma dialog family as the create modals): centered panel over the mask.
pub(crate) fn modal_overlay(panel: AnyElement, cx: &App) -> AnyElement {
    let palette = cx.theme().palette;
    gpui::deferred(
        gpui::anchored().child(
            div()
                .occlude()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(palette.alias_bg_mask_1)
                .child(panel),
        ),
    )
    .with_priority(2)
    .into_any_element()
}

pub(crate) fn dialog_panel(cx: &App) -> gpui::Div {
    let palette = cx.theme().palette;
    div()
        .w(px(400.0))
        .max_w_full()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .p(px(24.0))
        .rounded(px(radius::LG))
        .bg(palette.alias_bg_layer_3)
        .text_color(palette.alias_label_primary)
}

pub(crate) fn dialog_title(text: SharedString) -> gpui::Div {
    div()
        .text_size(px(16.0))
        .font_weight(gpui::FontWeight::MEDIUM)
        .line_height(px(24.0))
        .child(text)
}

pub(crate) fn error_line(text: SharedString, cx: &App) -> gpui::Div {
    let palette = cx.theme().palette;
    div()
        .mt(px(dialog::ERROR_MARGIN_TOP))
        .text_size(px(dialog::ERROR_FONT))
        .line_height(px(dialog::ERROR_LINE))
        .text_color(palette.alias_state_error_primary)
        .child(text)
}

pub(crate) fn status_line(text: SharedString, cx: &App) -> gpui::Div {
    let palette = cx.theme().palette;
    div()
        .text_size(px(dialog::STATUS_FONT))
        .line_height(px(dialog::STATUS_LINE))
        .text_color(palette.alias_label_secondary)
        .child(text)
}

/// Dialog footer button: `variant="outline"` or `variant="primary"`. The
/// confirm takes the destructive text color when `destructive` is set
/// (`.deleteAction:not(:disabled)`).
pub(crate) fn footer_button(
    id: &'static str,
    label: SharedString,
    primary: bool,
    destructive: bool,
    disabled: bool,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let palette = cx.theme().palette;
    let text_color = if disabled {
        palette.alias_label_dimmed
    } else if destructive {
        palette.alias_state_error_primary
    } else if primary {
        palette.alias_label_on_color
    } else {
        palette.alias_label_primary
    };
    let base = div()
        .id(id)
        .px(px(16.0))
        .py(px(6.0))
        .rounded(px(radius::SM))
        .text_size(px(14.0))
        .line_height(px(22.0))
        .text_color(text_color);
    let base = if primary {
        base.bg(if disabled {
            palette.alias_interactive_bg_hover
        } else {
            palette.alias_button_primary_fill
        })
    } else {
        base.border(px(0.5)).border_color(palette.alias_border_l3)
    };
    if disabled {
        base.opacity(0.5).cursor_default().child(label)
    } else {
        base.cursor_pointer()
            .hover(move |style| style.bg(palette.alias_interactive_bg_hover))
            .child(label)
    }
}

/// The dialog rename input frame with exact `.renameInput` metrics. The
/// input entity inside is the same focusable plain-text implementation the
/// browser search uses, so IME composition and selection behavior match the
/// web input semantics.
pub(crate) fn rename_input_frame(
    input: Entity<ComposerInput>,
    disabled: bool,
    cx: &App,
) -> gpui::Div {
    let palette = cx.theme().palette;
    div()
        .h(px(dialog::INPUT_HEIGHT))
        .w_full()
        .px(px(dialog::INPUT_PADDING_X))
        .py(px(dialog::INPUT_PADDING_Y))
        .border(px(dialog::INPUT_BORDER))
        .border_color(palette.alias_border_l4)
        .rounded(px(radius::LG))
        .text_size(px(dialog::INPUT_FONT))
        .line_height(px(dialog::INPUT_LINE))
        .when(disabled, |el| el.text_color(palette.alias_label_dimmed))
        .when(!disabled, |el| el.text_color(palette.alias_label_primary))
        .child(input)
}

impl Render for WorkspaceDialogsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.theme().palette;
        let mut overlays: Vec<AnyElement> = Vec::new();

        if let Some(form) = self.rename.clone() {
            if self.needs_input_focus {
                self.needs_input_focus = false;
                if let Some(input) = self.rename_input.as_ref() {
                    input.read(cx).focus_handle(cx).focus(window);
                }
            }
            let title = self.copy.t("rename.workspace.title");
            let cancel = self.copy.t("cancel");
            let confirm = self.copy.t("rename");
            let close_label = self.copy.t("close");
            let mut body = dialog_panel(cx)
                .track_focus(&self.focus)
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" {
                        cx.stop_propagation();
                        this.close_rename(cx);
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
                                .id("workspace-rename-close")
                                .cursor_pointer()
                                .rounded(px(radius::SM))
                                .tooltip(tooltip_text(close_label))
                                .child(icon("close-outline").size(18.0))
                                .on_click(cx.listener(|this, _, _, cx| this.close_rename(cx))),
                        ),
                );
            if let Some(input) = self.rename_input.clone() {
                body = body.child(rename_input_frame(input, form.renaming, cx));
            }
            if form.is_duplicate(&self.workspaces) {
                let conflict = self
                    .copy
                    .t_with("conflict.named", &[("name", form.trimmed())]);
                body = body.child(error_line(conflict, cx));
            }
            if let Some(error) = form.error.clone() {
                body = body.child(error_line(error.into(), cx));
            }
            let blocked = form.blocked(&self.workspaces);
            body = body.child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.0))
                    .child(
                        footer_button(
                            "workspace-rename-cancel",
                            cancel,
                            false,
                            false,
                            form.renaming,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.close_rename(cx))),
                    )
                    .child(
                        footer_button(
                            "workspace-rename-confirm",
                            confirm,
                            true,
                            false,
                            blocked,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.confirm_rename(cx))),
                    ),
            );
            overlays.push(modal_overlay(body.into_any_element(), cx));
        }

        if let Some(form) = self.delete.clone() {
            let cancel = self.copy.t("cancel");
            let confirm = self.copy.t("delete.workspace");
            let title = self.copy.t("delete.workspace");
            let description = self
                .copy
                .t_with("delete.desc", &[("name", form.display_title.as_str())]);
            let close_label = self.copy.t("close");
            let mut body = dialog_panel(cx)
                .track_focus(&self.focus)
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" {
                        cx.stop_propagation();
                        this.close_delete(cx);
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
                                .id("workspace-delete-close")
                                .cursor_pointer()
                                .rounded(px(radius::SM))
                                .tooltip(tooltip_text(close_label))
                                .child(icon("close-outline").size(18.0))
                                .on_click(cx.listener(|this, _, _, cx| this.close_delete(cx))),
                        ),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(20.0))
                        .text_color(palette.alias_label_secondary)
                        .child(description),
                );
            if form.deleting {
                body = body.child(status_line(self.copy.t("delete.pending"), cx));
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
                            "workspace-delete-cancel",
                            cancel,
                            false,
                            false,
                            form.deleting,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.close_delete(cx))),
                    )
                    .child(
                        footer_button(
                            "workspace-delete-confirm",
                            confirm,
                            false,
                            true,
                            form.deleting,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.confirm_delete(cx))),
                    ),
            );
            overlays.push(modal_overlay(body.into_any_element(), cx));
        }

        div().children(overlays)
    }
}

/// Helper alias so integration can hold the entity without generic noise.
pub type WorkspaceDialogsEntity = Entity<WorkspaceDialogsView>;

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace(id: &str, title: &str) -> WorkspaceView {
        WorkspaceView {
            workspace_id: id.to_string(),
            title: title.to_string(),
            ..WorkspaceView::default()
        }
    }

    fn rename_request() -> WorkspaceActionRequest {
        WorkspaceActionRequest {
            action: WorkspaceActionKind::Rename,
            workspace_id: "w1".to_string(),
            display_title: "Alpha".to_string(),
            stored_title: "Alpha".to_string(),
        }
    }

    #[test]
    fn rename_blocks_unchanged_and_empty() {
        let mut form = WorkspaceRenameDialog::new(&rename_request());
        // Unchanged title blocks.
        assert!(form.blocked(&[]));
        form.set_draft("Beta");
        assert!(!form.blocked(&[]));
        form.set_draft("   ");
        assert!(form.blocked(&[]));
    }

    #[test]
    fn rename_duplicate_excludes_self_by_identity() {
        let mut form = WorkspaceRenameDialog::new(&rename_request());
        let list = vec![workspace("w1", "Alpha"), workspace("w2", "Beta")];
        form.set_draft("Beta");
        assert!(form.is_duplicate(&list));
        assert!(form.blocked(&list));
        // Same title as itself is not a conflict (but unchanged still blocks).
        form.set_draft("Alpha");
        assert!(!form.is_duplicate(&list));
        assert!(form.blocked(&list));
    }

    #[test]
    fn rename_in_flight_lifecycle() {
        let mut form = WorkspaceRenameDialog::new(&rename_request());
        form.set_draft("Beta");
        assert!(form.begin_confirm(&[]));
        assert!(form.renaming);
        assert!(!form.can_close());
        // Blocked while in flight.
        assert!(!form.begin_confirm(&[]));
        form.reject("conflict");
        assert!(!form.renaming);
        assert_eq!(form.error.as_deref(), Some("conflict"));
        // Editing clears the error.
        form.set_draft("Gamma");
        assert_eq!(form.error, None);
    }

    #[test]
    fn delete_settles_only_after_list_projection_drops_id() {
        let request = WorkspaceActionRequest {
            action: WorkspaceActionKind::Delete,
            workspace_id: "w1".to_string(),
            display_title: "Alpha".to_string(),
            stored_title: "Alpha".to_string(),
        };
        let mut form = WorkspaceDeleteDialog::new(&request);
        assert!(form.begin_confirm());
        form.resolve_committed();
        // Still present: no settlement.
        assert!(!form.settle_if_absent(&[workspace("w1", "Alpha")]));
        // Absent: settle exactly once.
        assert!(form.settle_if_absent(&[]));
        assert!(!form.deleting);
    }

    #[test]
    fn delete_reject_clears_in_flight() {
        let request = WorkspaceActionRequest {
            action: WorkspaceActionKind::Delete,
            workspace_id: "w1".to_string(),
            display_title: "Alpha".to_string(),
            stored_title: "Alpha".to_string(),
        };
        let mut form = WorkspaceDeleteDialog::new(&request);
        form.begin_confirm();
        form.reject("nope");
        assert!(!form.deleting);
        assert_eq!(form.error.as_deref(), Some("nope"));
    }
}
