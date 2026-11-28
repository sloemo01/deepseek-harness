//! Platform-neutral state machines of the inline review composer and saved
//! review-thread cards.

use crate::units::u048a::review::{ReviewSelection, review_range};
use crate::units::u048a::review_queue::ReviewThread;

/// Mutable state of the plain-text composer. As in the React implementation,
/// draft text is owned locally and external invalidation does not rewrite it.
#[derive(Clone, Debug)]
pub struct ReviewComposerModel {
    pub body: String,
    pub empty: bool,
    pub busy: bool,
    pub error: Option<String>,
    running: bool,
    pub closed: bool,
}

impl ReviewComposerModel {
    pub fn new(selection: &ReviewSelection) -> Self {
        let body = selection.comment.body.clone();
        Self {
            empty: body.trim().is_empty(),
            body,
            busy: false,
            error: None,
            running: false,
            closed: false,
        }
    }

    pub fn edit_body(&mut self, body: impl Into<String>) {
        self.body = body.into();
        self.empty = self.body.trim().is_empty();
        self.error = None;
    }

    pub fn selection(&self, frozen: &ReviewSelection) -> ReviewSelection {
        let mut selection = frozen.clone();
        selection.comment.body = self.body.clone();
        selection
    }

    /// Start a publish/queue write. Returns false when a write is already
    /// running; availability of the destination itself is decided by the caller.
    pub fn begin_send(&mut self) -> bool {
        if self.running {
            return false;
        }
        self.running = true;
        self.busy = true;
        self.error = None;
        true
    }

    /// Settle a write. Success closes the form; an error string preserves it.
    pub fn finish_send(&mut self, result: Result<(), String>) {
        self.running = false;
        self.busy = false;
        match result {
            Ok(()) => self.closed = true,
            Err(error) => self.error = Some(error),
        }
    }

    /// An unexpected transport exception uses the localized unknown-outcome copy.
    pub fn finish_exception(&mut self, unknown: impl Into<String>) {
        self.finish_send(Err(unknown.into()));
    }

    /// Settle adding the quote to the main input. Acceptance retains the new
    /// comment and closes; refusal keeps the editor and shows `failed`.
    pub fn finish_quote(&mut self, accepted: bool, failed: impl Into<String>) -> bool {
        if accepted {
            self.closed = true;
            true
        } else {
            self.error = Some(failed.into());
            false
        }
    }

    pub fn range(&self, selection: &ReviewSelection) -> String {
        review_range(&selection.comment)
    }
}

/// Disclosure state of a split primary/secondary action.
#[derive(Clone, Debug, Default)]
pub struct SplitActionModel {
    pub open: bool,
}

impl SplitActionModel {
    pub fn shown(&self, disabled: bool) -> bool {
        self.open && !disabled
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
    }

    pub fn close(&mut self) {
        self.open = false;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewThreadMode {
    View,
    Edit,
    Delete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewRecordKind {
    Pending,
    Agent,
    Published,
}

pub fn review_record_kind(thread: &ReviewThread) -> ReviewRecordKind {
    match thread {
        ReviewThread::Pending { .. } => ReviewRecordKind::Pending,
        ReviewThread::Agent { .. } => ReviewRecordKind::Agent,
        ReviewThread::Published { .. } => ReviewRecordKind::Published,
    }
}

/// State machine of a compact inline comment card.
#[derive(Clone, Debug)]
pub struct ReviewThreadModel {
    pub mode: ReviewThreadMode,
    pub body: String,
    pub error: Option<String>,
    pub moving: bool,
}

impl ReviewThreadModel {
    pub fn new(thread: &ReviewThread) -> Self {
        Self {
            mode: ReviewThreadMode::View,
            body: thread.selection().comment.body.clone(),
            error: None,
            moving: false,
        }
    }

    pub fn editing(&self, thread: &ReviewThread) -> bool {
        self.mode == ReviewThreadMode::Edit
            && review_record_kind(thread) == ReviewRecordKind::Pending
    }

    pub fn confirming(&self, thread: &ReviewThread) -> bool {
        self.mode == ReviewThreadMode::Delete
            && review_record_kind(thread) == ReviewRecordKind::Pending
    }

    /// The selection quoted into the input: edited drafts use their current text.
    pub fn quoted(&self, thread: &ReviewThread) -> ReviewSelection {
        let mut selection = thread.selection().clone();
        if self.editing(thread) {
            selection.comment.body = self.body.clone();
        }
        selection
    }

    pub fn start_edit(&mut self, thread: &ReviewThread) {
        self.body = thread.selection().comment.body.clone();
        self.mode = ReviewThreadMode::Edit;
    }

    pub fn start_delete(&mut self) {
        self.mode = ReviewThreadMode::Delete;
    }

    pub fn cancel_delete(&mut self) {
        self.error = None;
        self.mode = ReviewThreadMode::View;
    }

    /// Apply a browser-store edit result while typing. Saving the latest text
    /// clears a previous save failure; failure surfaces the localized message.
    pub fn edit_saved(&mut self, saved: bool, save_failed: impl Into<String>) {
        if saved {
            self.error = None;
        } else {
            self.error = Some(save_failed.into());
        }
    }

    /// Finish explicit edit mode only when the store accepted the text.
    pub fn finish_edit(&mut self, saved: bool, save_failed: impl Into<String>) {
        if saved {
            self.mode = ReviewThreadMode::View;
            self.error = None;
        } else {
            self.error = Some(save_failed.into());
        }
    }

    pub fn waiting(&self, locked: bool) -> bool {
        locked || self.moving
    }

    pub fn begin_move(&mut self) {
        self.moving = true;
        self.error = None;
    }

    /// Settle moving a browser draft to the host's pending review. A host
    /// success must be followed by deleting the browser copy; failure of that
    /// delete is itself a save failure.
    pub fn finish_move(
        &mut self,
        host_result: Result<(), String>,
        browser_delete_saved: Option<bool>,
        save_failed: impl Into<String>,
    ) {
        self.moving = false;
        match host_result {
            Err(error) => self.error = Some(error),
            Ok(()) if browser_delete_saved == Some(true) => self.error = None,
            Ok(()) => self.error = Some(save_failed.into()),
        }
    }

    /// Remove a reference or publication receipt from the view. `Some` carries
    /// the removed record to the owner callback; `None` is a save failure.
    pub fn finish_remove<T>(
        &mut self,
        removed: Option<T>,
        save_failed: impl Into<String>,
    ) -> Option<T> {
        if removed.is_none() {
            self.error = Some(save_failed.into());
        }
        removed
    }
}

/// Menu entries offered for a record. Pending drafts being edited keep Delete
/// as the way out when their text was emptied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewCardMenuItem {
    pub id: &'static str,
    pub label_key: &'static str,
}

pub fn review_card_menu_items(kind: ReviewRecordKind, editing: bool) -> Vec<ReviewCardMenuItem> {
    if kind == ReviewRecordKind::Pending {
        let mut items = Vec::new();
        if !editing {
            items.push(ReviewCardMenuItem {
                id: "edit",
                label_key: "review.edit",
            });
        }
        items.push(ReviewCardMenuItem {
            id: "delete",
            label_key: "review.remove",
        });
        items
    } else {
        vec![ReviewCardMenuItem {
            id: "remove",
            label_key: "review.removeRecord",
        }]
    }
}

/// Status tag key of a record. `copy_added` is the configurable quote-copy
/// success label used for agent references.
pub fn review_record_status_key(kind: ReviewRecordKind, copy_added: &'static str) -> &'static str {
    match kind {
        ReviewRecordKind::Pending => "review.browserDraft",
        ReviewRecordKind::Published => "review.published",
        ReviewRecordKind::Agent => copy_added,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u044::types::DiffSide;
    use crate::units::u048a::review::{ReviewComment, ReviewSource};

    fn selection() -> ReviewSelection {
        ReviewSelection {
            source: ReviewSource::Local {
                scope: "branch".into(),
                base: None,
                base_ref: None,
                commits: None,
            },
            comment: ReviewComment {
                path: "x".into(),
                side: DiffSide::R,
                start_line: 1,
                end_line: 1,
                hunk: String::new(),
                body: "draft".into(),
            },
        }
    }

    fn thread() -> ReviewThread {
        ReviewThread::Pending {
            key: 1,
            selection: selection(),
        }
    }

    #[test]
    fn composer_success_closes_and_failure_preserves_text() {
        let mut composer = ReviewComposerModel::new(&selection());
        composer.edit_body("hello");
        assert!(composer.begin_send());
        assert!(!composer.begin_send());
        composer.finish_send(Err("host says no".into()));
        assert!(!composer.closed);
        assert_eq!(composer.body, "hello");
        assert_eq!(composer.error.as_deref(), Some("host says no"));
        assert!(composer.begin_send());
        composer.finish_send(Ok(()));
        assert!(composer.closed);
    }

    #[test]
    fn pending_card_edit_menu_keeps_delete_while_editing() {
        let thread = thread();
        let mut model = ReviewThreadModel::new(&thread);
        model.start_edit(&thread);
        let items = review_card_menu_items(ReviewRecordKind::Pending, model.editing(&thread));
        assert_eq!(items.iter().map(|x| x.id).collect::<Vec<_>>(), ["delete"]);
    }
}
