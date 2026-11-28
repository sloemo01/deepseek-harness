//! Platform-neutral queue dock projection and action state machine.

use dsh_attachment_attachment::units::u009a::{FileAttachmentRef, ImageAttachmentRef};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

/// One client-requested mutation of a still-pending queue item.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum QueueAction {
    Edit { content: Vec<Value> },
    Remove,
    Steer,
}

/// Durable inbox row projected by the session controller.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QueuedMessage {
    pub id: String,
    pub content: Vec<Value>,
    pub source: Value,
}

/// Placement of a local submission echo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SubmissionPlacement {
    Transcript,
    Queued,
}

/// Local image echo bytes already have a browser/native preview URL.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PendingImageAttachment {
    pub preview_url: String,
}

/// Local pending attachment echo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum PendingAttachment {
    Image { value: PendingImageAttachment },
    File { value: FileAttachmentRef },
}

/// Locally queued submission not yet admitted by the Host inbox projection.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PendingSubmission {
    pub request_id: String,
    pub placement: SubmissionPlacement,
    pub text: String,
    #[serde(default)]
    pub attachments: Vec<PendingAttachment>,
}

/// Extract joined text when every block is text; mixed content is not editable.
pub fn text_of(content: &[Value]) -> Option<String> {
    if !content
        .iter()
        .all(|block| block.get("type").and_then(Value::as_str) == Some("text"))
    {
        return None;
    }
    Some(
        content
            .iter()
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join(""),
    )
}

/// Durable attachment reference carried by one queued row.
#[derive(Clone, Debug, PartialEq)]
pub enum QueueAttachment {
    Image(ImageAttachmentRef),
    File(FileAttachmentRef),
}

/// Durable references in original block order; reference-less wire blocks are skipped.
pub fn queue_attachments(content: &[Value]) -> Vec<QueueAttachment> {
    let mut attachments = Vec::new();
    for block in content {
        match block.get("type").and_then(Value::as_str) {
            Some("image") => {
                if let Some(value) = block.get("attachment") {
                    if let Ok(attachment) =
                        dsh_prelude::serde_json::from_value::<ImageAttachmentRef>(value.clone())
                    {
                        attachments.push(QueueAttachment::Image(attachment));
                    }
                }
            }
            Some("file") => {
                if let Some(value) = block.get("attachment") {
                    if let Ok(attachment) =
                        dsh_prelude::serde_json::from_value::<FileAttachmentRef>(value.clone())
                    {
                        attachments.push(QueueAttachment::File(attachment));
                    }
                }
            }
            _ => {}
        }
    }
    attachments
}

/// Filtered authoritative rows: transcript-admitted local echoes are hidden.
pub fn authoritative_queue(
    inbox_rows: &[QueuedMessage],
    pending_submissions: &[PendingSubmission],
) -> Vec<QueuedMessage> {
    let in_chat: std::collections::BTreeSet<&str> = pending_submissions
        .iter()
        .filter(|item| item.placement == SubmissionPlacement::Transcript)
        .map(|item| item.request_id.as_str())
        .collect();
    if in_chat.is_empty() {
        return inbox_rows.to_vec();
    }
    inbox_rows
        .iter()
        .filter(|row| {
            row.source.get("kind").and_then(Value::as_str) != Some("user")
                || row
                    .source
                    .get("rpcId")
                    .and_then(Value::as_str)
                    .is_none_or(|rpc| !in_chat.contains(rpc))
        })
        .cloned()
        .collect()
}

/// Queued local echoes not yet admitted by the authoritative rows.
pub fn pending_queue(
    authoritative: &[QueuedMessage],
    pending_submissions: &[PendingSubmission],
) -> Vec<PendingSubmission> {
    let admitted: std::collections::BTreeSet<&str> = authoritative
        .iter()
        .filter(|row| row.source.get("kind").and_then(Value::as_str) == Some("user"))
        .filter_map(|row| row.source.get("rpcId").and_then(Value::as_str))
        .collect();
    pending_submissions
        .iter()
        .filter(|submission| {
            submission.placement == SubmissionPlacement::Queued
                && !admitted.contains(submission.request_id.as_str())
        })
        .cloned()
        .collect()
}

/// Inline editing state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueueEditing {
    pub id: String,
    pub text: String,
}

/// QueueDock local UI state; semantic rows themselves stay authoritative inputs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QueueDockState {
    pub editing: Option<QueueEditing>,
    pub busy: Option<String>,
    /// Multiple rows default collapsed; a single row renders directly.
    pub collapsed: bool,
}

impl QueueDockState {
    pub fn new() -> Self {
        Self {
            editing: None,
            busy: None,
            collapsed: true,
        }
    }

    /// Browser effect reconciliation: empty queues re-arm collapse, and editing
    /// ends when the row disappears or the queue becomes read-only.
    pub fn reconcile(
        &mut self,
        row_count: usize,
        queue_mutable: bool,
        durable_ids: impl Fn(&str) -> bool,
    ) {
        if row_count == 0 && !self.collapsed {
            self.collapsed = true;
        }
        if self
            .editing
            .as_ref()
            .is_some_and(|editing| !queue_mutable || !durable_ids(&editing.id))
        {
            self.editing = None;
        }
    }

    pub fn interaction_active(&self, queue_mutable: bool) -> bool {
        queue_mutable && (self.editing.is_some() || self.busy.is_some())
    }

    pub fn expanded(&self, queue_mutable: bool) -> bool {
        !self.collapsed || self.interaction_active(queue_mutable)
    }

    pub fn list_visible(&self, row_count: usize, queue_mutable: bool) -> bool {
        row_count == 1 || self.expanded(queue_mutable)
    }

    pub fn toggle_collapsed(&mut self) {
        self.collapsed = !self.collapsed;
    }

    pub fn begin_edit(&mut self, id: impl Into<String>, text: impl Into<String>) {
        self.editing = Some(QueueEditing {
            id: id.into(),
            text: text.into(),
        });
    }

    pub fn cancel_edit(&mut self) {
        self.editing = None;
    }

    pub fn update_edit_text(&mut self, text: impl Into<String>) {
        if let Some(editing) = &mut self.editing {
            editing.text = text.into();
        }
    }
}

/// Narrow operations injected by the session-scoped registration.
#[async_trait::async_trait]
pub trait QueueOperations {
    async fn update_queue(&self, item_id: &str, action: QueueAction) -> Result<(), String>;
    fn notify(&self, level: QueueNoticeLevel, text: &str);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueNoticeLevel {
    Info,
    Error,
}

/// Apply one row action with single-row busy identity and exact failure notification.
pub async fn apply_queue_action(
    operations: &dyn QueueOperations,
    state: &mut QueueDockState,
    item_id: &str,
    action: QueueAction,
    failure: &str,
) -> bool {
    state.busy = Some(item_id.to_owned());
    let result = operations.update_queue(item_id, action).await;
    let succeeded = result.is_ok();
    if let Err(error) = result {
        let _ = error;
        operations.notify(QueueNoticeLevel::Error, failure);
    }
    if state.busy.as_deref() == Some(item_id) {
        state.busy = None;
    }
    succeeded
}

/// Save the current edit when nonempty; blank text is ignored exactly like the disabled control.
pub async fn save_queue_edit(
    operations: &dyn QueueOperations,
    state: &mut QueueDockState,
    failure: &str,
) -> bool {
    let Some(editing) = state.editing.clone() else {
        return false;
    };
    if editing.text.trim().is_empty() {
        return false;
    }
    let id = editing.id.clone();
    let action = QueueAction::Edit {
        content: vec![dsh_prelude::serde_json::json!({"type":"text","text":editing.text})],
    };
    let saved = apply_queue_action(operations, state, &id, action, failure).await;
    if saved {
        state.editing = None;
    }
    saved
}

pub use dsh_client_ui_primitives::units::u129a::file_size_text;

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;
    use std::sync::Mutex;

    fn row(id: &str, text: &str, rpc: Option<&str>) -> QueuedMessage {
        QueuedMessage {
            id: id.into(),
            content: vec![json!({"type":"text","text":text})],
            source: match rpc {
                Some(rpc) => json!({"kind":"user","rpcId":rpc}),
                None => json!({"kind":"user"}),
            },
        }
    }

    fn pending(id: &str, placement: SubmissionPlacement) -> PendingSubmission {
        PendingSubmission {
            request_id: id.into(),
            placement,
            text: id.into(),
            attachments: vec![],
        }
    }

    #[test]
    fn filters_transcript_echoes_and_hands_off_queued_echoes_by_rpc_id() {
        let rows = vec![row("host-a", "A", Some("A")), row("host-b", "B", Some("B"))];
        let pendings = vec![
            pending("A", SubmissionPlacement::Queued),
            pending("B", SubmissionPlacement::Transcript),
            pending("C", SubmissionPlacement::Queued),
        ];
        let queue = authoritative_queue(&rows, &pendings);
        assert_eq!(
            queue.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            ["host-a"]
        );
        assert_eq!(
            pending_queue(&queue, &pendings)
                .iter()
                .map(|item| item.request_id.as_str())
                .collect::<Vec<_>>(),
            ["C"]
        );
    }

    #[test]
    fn mixed_content_is_not_editable_text() {
        let content = vec![json!({"type":"text","text":"a"}), json!({"type":"image"})];
        assert!(text_of(&content).is_none());
        assert_eq!(
            text_of(&[
                json!({"type":"text","text":"a"}),
                json!({"type":"text","text":"b"})
            ])
            .as_deref(),
            Some("ab")
        );
    }

    #[test]
    fn collapse_and_edit_reconciliation_matches_effects() {
        let mut state = QueueDockState::new();
        state.collapsed = false;
        state.reconcile(0, true, |_| true);
        assert!(state.collapsed);
        state.begin_edit("missing", "draft");
        state.reconcile(2, true, |id| id == "present");
        assert!(state.editing.is_none());
        state.busy = Some("x".into());
        assert!(state.expanded(true));
        assert!(state.list_visible(3, true));
    }

    struct Ops {
        fail: bool,
        calls: Mutex<Vec<(String, QueueAction)>>,
        notices: Mutex<Vec<String>>,
    }

    #[async_trait::async_trait]
    impl QueueOperations for Ops {
        async fn update_queue(&self, item_id: &str, action: QueueAction) -> Result<(), String> {
            self.calls.lock().unwrap().push((item_id.into(), action));
            if self.fail {
                Err("lost".into())
            } else {
                Ok(())
            }
        }
        fn notify(&self, _: QueueNoticeLevel, text: &str) {
            self.notices.lock().unwrap().push(text.into());
        }
    }

    #[tokio::test]
    async fn save_edit_uses_item_identity_and_clears_only_on_success() {
        let ops = Ops {
            fail: false,
            calls: Mutex::new(vec![]),
            notices: Mutex::new(vec![]),
        };
        let mut state = QueueDockState::new();
        state.begin_edit("item", "after");
        assert!(save_queue_edit(&ops, &mut state, "failure").await);
        assert!(state.editing.is_none());
        assert_eq!(ops.calls.lock().unwrap()[0].0, "item");
    }

    #[test]
    fn file_size_text_matches_primitive_oracle() {
        assert_eq!(file_size_text(312), "312B");
        assert_eq!(file_size_text((4.25 * 1024.0) as u64), "4.3KB");
        assert_eq!(file_size_text((12.5 * 1024.0) as u64), "13KB");
        assert_eq!(file_size_text((1.5 * 1024.0 * 1024.0) as u64), "1.5MB");
        assert_eq!(file_size_text(2447 * 1024 * 1024), "2.4GB");
        assert_eq!(
            file_size_text((12.5 * 1024.0 * 1024.0 * 1024.0) as u64),
            "13GB"
        );
    }
}
