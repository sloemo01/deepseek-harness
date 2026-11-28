//! Neutral composer draft, attachment, and submit state machine.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposerAttachment {
    pub id: String,
    pub name: String,
    pub media_type: Option<String>,
    pub size: u64,
    pub state: AttachmentUploadState,
    /// Host-minted staged upload receipt. Browser file paths are never trusted.
    pub receipt_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum AttachmentUploadState {
    Reading,
    Uploading { loaded: u64 },
    Ready,
    Failed { message: String },
    Cancelled,
}

impl ComposerAttachment {
    pub fn is_ready(&self) -> bool {
        self.state == AttachmentUploadState::Ready
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SubmitPhase {
    #[default]
    Idle,
    Submitting,
    Running,
    Failed,
}

/// UI-neutral command claim/submission state. The transport owns the actual
/// RPC; this machine prevents double-submit and controls draft clearing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SubmitMachine {
    pub phase: SubmitPhase,
    pub active_request_id: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SubmitOutcome {
    Accepted,
    Rejected(String),
    Finished,
    Cancelled,
}

impl SubmitMachine {
    pub fn can_submit(&self, draft: &ComposerDraft) -> bool {
        matches!(self.phase, SubmitPhase::Idle | SubmitPhase::Failed)
            && draft.has_submittable_content()
    }

    pub fn begin(&mut self, request_id: impl Into<String>) -> bool {
        if matches!(self.phase, SubmitPhase::Submitting | SubmitPhase::Running) {
            return false;
        }
        self.phase = SubmitPhase::Submitting;
        self.active_request_id = Some(request_id.into());
        self.last_error = None;
        true
    }

    pub fn finish(&mut self, outcome: SubmitOutcome) {
        match outcome {
            SubmitOutcome::Accepted => self.phase = SubmitPhase::Running,
            SubmitOutcome::Rejected(message) => {
                self.phase = SubmitPhase::Failed;
                self.last_error = Some(message);
                self.active_request_id = None;
            }
            SubmitOutcome::Finished | SubmitOutcome::Cancelled => {
                self.phase = SubmitPhase::Idle;
                self.active_request_id = None;
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ComposerDraft {
    pub text: String,
    pub attachments: Vec<ComposerAttachment>,
}

impl ComposerDraft {
    pub fn has_submittable_content(&self) -> bool {
        !self.text.trim().is_empty() || self.attachments.iter().any(ComposerAttachment::is_ready)
    }

    pub fn has_inflight_attachment(&self) -> bool {
        self.attachments.iter().any(|attachment| {
            matches!(
                attachment.state,
                AttachmentUploadState::Reading | AttachmentUploadState::Uploading { .. }
            )
        })
    }

    pub fn upsert_attachment(&mut self, attachment: ComposerAttachment) {
        if let Some(existing) = self
            .attachments
            .iter_mut()
            .find(|existing| existing.id == attachment.id)
        {
            *existing = attachment;
        } else {
            self.attachments.push(attachment);
        }
    }

    pub fn remove_attachment(&mut self, id: &str) -> Option<ComposerAttachment> {
        let position = self.attachments.iter().position(|item| item.id == id)?;
        Some(self.attachments.remove(position))
    }

    pub fn clear_submitted(&mut self) {
        self.text.clear();
        self.attachments.retain(|attachment| !attachment.is_ready());
    }
}

/// Browser key policy: Enter submits, Shift+Enter inserts a newline, and an
/// active IME composition never submits.
pub fn enter_submits(key: &str, shift_key: bool, composing: bool) -> bool {
    key == "Enter" && !shift_key && !composing
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machine_rejects_double_submit() {
        let mut machine = SubmitMachine::default();
        assert!(machine.begin("r1"));
        assert!(!machine.begin("r2"));
        machine.finish(SubmitOutcome::Accepted);
        assert!(!machine.begin("r3"));
        machine.finish(SubmitOutcome::Finished);
        assert!(machine.begin("r4"));
    }

    #[test]
    fn ime_enter_does_not_submit() {
        assert!(!enter_submits("Enter", false, true));
        assert!(enter_submits("Enter", false, false));
        assert!(!enter_submits("Enter", true, false));
    }
}
