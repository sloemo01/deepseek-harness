//! Platform-neutral dialog state, outcome reduction, and formatting behavior.

use std::sync::Arc;

use dsh_prelude::serde::{Deserialize, Serialize};

use super::locales::{ImportCopy, file_size_text, plural_key};
use super::upload::{UploadAnswer, UploadProgress};
use super::wire::{
    DeepseekChatImportFailureReason, DeepseekChatImportResponse, DeepseekChatImportResult,
};

/// Archive metadata shown by the dialog. Byte content stays outside the render state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportFile {
    pub name: String,
    pub size: u64,
}

/// Archive bytes supplied by the native file picker or an embedding shell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportFileData {
    pub name: String,
    pub bytes: Arc<Vec<u8>>,
}

impl ImportFileData {
    pub fn metadata(&self) -> ImportFile {
        ImportFile {
            name: self.name.clone(),
            size: self.bytes.len() as u64,
        }
    }
}

/// Workspace row data consumed by the dialog and workspace picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportWorkspace {
    pub workspace_id: String,
    pub title: String,
    pub path: String,
    pub session_ids: Vec<String>,
}

/// Failure category after host/transport reduction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ImportOutcomeReason {
    TooLarge,
    UnreadableArchive,
    MissingManifest,
    MissingIndex,
    UnsupportedVersion,
    NoConversations,
    WorkspaceNotFound,
    Busy,
    UploadFailed,
    Unknown,
}

impl From<DeepseekChatImportFailureReason> for ImportOutcomeReason {
    fn from(reason: DeepseekChatImportFailureReason) -> Self {
        match reason {
            DeepseekChatImportFailureReason::TooLarge => Self::TooLarge,
            DeepseekChatImportFailureReason::UnreadableArchive => Self::UnreadableArchive,
            DeepseekChatImportFailureReason::MissingManifest => Self::MissingManifest,
            DeepseekChatImportFailureReason::MissingIndex => Self::MissingIndex,
            DeepseekChatImportFailureReason::UnsupportedVersion => Self::UnsupportedVersion,
            DeepseekChatImportFailureReason::NoConversations => Self::NoConversations,
            DeepseekChatImportFailureReason::WorkspaceNotFound => Self::WorkspaceNotFound,
            DeepseekChatImportFailureReason::Busy => Self::Busy,
        }
    }
}

/// Outcome of one import request, already reduced for display.
#[derive(Clone, Debug, PartialEq)]
pub enum DeepseekChatImportOutcome {
    Ok {
        result: DeepseekChatImportResult,
    },
    Err {
        reason: ImportOutcomeReason,
        message: String,
        /// Byte limit, present only when the client pre-check rejected the file.
        limit: Option<u64>,
    },
}

impl DeepseekChatImportOutcome {
    pub fn is_ok(&self) -> bool {
        matches!(self, Self::Ok { .. })
    }
}

/// Convert the exact upload answer union into the display outcome exactly as `mount.ts` does.
pub fn outcome_from_upload_answer(answer: UploadAnswer) -> DeepseekChatImportOutcome {
    match answer {
        UploadAnswer::Transport(message) => DeepseekChatImportOutcome::Err {
            reason: ImportOutcomeReason::UploadFailed,
            message,
            limit: None,
        },
        UploadAnswer::Response(DeepseekChatImportResponse::Ok { value }) => {
            DeepseekChatImportOutcome::Ok { result: value }
        }
        UploadAnswer::Response(DeepseekChatImportResponse::Err { error }) => {
            DeepseekChatImportOutcome::Err {
                reason: error.reason.into(),
                message: error.message,
                limit: None,
            }
        }
    }
}

/// Browser/Host pre-check from the mount closure. Only this check carries a byte limit.
pub fn preflight_rejection(
    file_size: u64,
    max_upload_bytes: u64,
) -> Option<DeepseekChatImportOutcome> {
    (file_size > max_upload_bytes).then(|| DeepseekChatImportOutcome::Err {
        reason: ImportOutcomeReason::TooLarge,
        message: format!("the file exceeds {max_upload_bytes} bytes"),
        limit: Some(max_upload_bytes),
    })
}

/// Unknown failure while reading Remote limits or invoking the import callback.
pub fn unknown_outcome(message: impl Into<String>) -> DeepseekChatImportOutcome {
    DeepseekChatImportOutcome::Err {
        reason: ImportOutcomeReason::Unknown,
        message: message.into(),
        limit: None,
    }
}

/// Exact state machine of the import dialog.
#[derive(Clone, Debug, PartialEq)]
pub enum DialogState {
    Editing {
        error: Option<String>,
    },
    Running {
        progress: UploadProgress,
    },
    Done {
        result: DeepseekChatImportResult,
        workspace: String,
    },
}

impl Default for DialogState {
    fn default() -> Self {
        Self::Editing { error: None }
    }
}

/// Platform-neutral model behind the GPUI dialog. It keeps the oracle's mutable
/// pieces separate: chosen file, workspace selection, picker visibility, abort
/// ownership, and the editing/running/done state.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportDialogModel {
    pub file: Option<ImportFile>,
    pub workspace_id: Option<String>,
    pub picker_open: bool,
    pub state: DialogState,
    pub abort_requested: bool,
}

impl ImportDialogModel {
    /// Construct the dialog and choose the workspace containing the retained main-view Session.
    pub fn new(workspaces: &[ImportWorkspace], current_session_id: Option<&str>) -> Self {
        Self {
            file: None,
            workspace_id: initial_workspace_id(workspaces, current_session_id),
            picker_open: false,
            state: DialogState::default(),
            abort_requested: false,
        }
    }

    pub fn choose_file(&mut self, file: ImportFile) {
        self.file = Some(file);
        self.state = DialogState::Editing { error: None };
    }

    pub fn toggle_picker(&mut self) {
        self.picker_open = !self.picker_open;
    }

    pub fn close_picker(&mut self) {
        self.picker_open = false;
    }

    pub fn pick_workspace(&mut self, workspace_id: impl Into<String>) {
        self.workspace_id = Some(workspace_id.into());
        self.picker_open = false;
        self.state = DialogState::Editing { error: None };
    }

    pub fn can_submit(&self, workspaces: &[ImportWorkspace]) -> bool {
        !matches!(self.state, DialogState::Running { .. })
            && self.file.is_some()
            && self.workspace_id.as_ref().is_some_and(|id| {
                workspaces
                    .iter()
                    .any(|workspace| &workspace.workspace_id == id)
            })
    }

    /// Start the upload state. The caller owns the actual asynchronous operation and abort handle.
    pub fn begin_submit(&mut self) {
        self.abort_requested = false;
        self.state = DialogState::Running {
            progress: UploadProgress::Uploading { fraction: 0.0 },
        };
    }

    pub fn update_progress(&mut self, progress: UploadProgress) {
        if !self.abort_requested && matches!(self.state, DialogState::Running { .. }) {
            self.state = DialogState::Running { progress };
        }
    }

    /// Settle the operation. Abort wins exactly as the React callbacks do.
    pub fn settle(
        &mut self,
        outcome: DeepseekChatImportOutcome,
        workspace_title: &str,
        copy: ImportCopy,
    ) {
        if self.abort_requested {
            return;
        }
        self.state = match outcome {
            DeepseekChatImportOutcome::Ok { result } => DialogState::Done {
                result,
                workspace: workspace_title.to_owned(),
            },
            DeepseekChatImportOutcome::Err { .. } => DialogState::Editing {
                error: Some(failure_text(&outcome, copy)),
            },
        };
    }

    /// Settle a callback rejection (`then` second callback in the oracle).
    pub fn settle_exception(&mut self, message: impl AsRef<str>, copy: ImportCopy) {
        if self.abort_requested {
            return;
        }
        self.state = DialogState::Editing {
            error: Some(copy.t_with("error.unknown", &[("message", message.as_ref())])),
        };
    }

    /// Closing always requests abort; Sessions already written remain written.
    pub fn close(&mut self) {
        self.abort_requested = true;
    }

    pub fn running(&self) -> bool {
        matches!(self.state, DialogState::Running { .. })
    }
}

/// Initial workspace: the first Workspace whose `sessionIds` contains the retained main-view Session.
pub fn initial_workspace_id(
    workspaces: &[ImportWorkspace],
    current_session_id: Option<&str>,
) -> Option<String> {
    let current_session_id = current_session_id?;
    workspaces
        .iter()
        .find(|workspace| {
            workspace
                .session_ids
                .iter()
                .any(|id| id == current_session_id)
        })
        .map(|workspace| workspace.workspace_id.clone())
}

/// Progress label used by the primary action and as the progress bar's accessible label.
pub fn running_text(progress: UploadProgress, copy: ImportCopy) -> String {
    match progress {
        UploadProgress::Uploading { fraction } => {
            let percent = (fraction * 100.0).floor().to_string();
            copy.t_with("dialog.uploading", &[("percent", &percent)])
        }
        UploadProgress::Reading => copy.t("dialog.importing").to_owned(),
        UploadProgress::Importing { done, total } => copy.t_with(
            "dialog.importingCount",
            &[("done", &number_text(done)), ("total", &number_text(total))],
        ),
    }
}

fn number_text(number: f64) -> String {
    if number.fract() == 0.0 {
        format!("{number:.0}")
    } else {
        number.to_string()
    }
}

/// Upload fraction, an indeterminate bar while the Host reads the archive, then Sessions written.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ProgressValue {
    Determinate { value: f64, max: f64 },
    Indeterminate,
}

pub fn progress_value(progress: UploadProgress) -> ProgressValue {
    match progress {
        UploadProgress::Uploading { fraction } => ProgressValue::Determinate {
            value: fraction,
            max: 1.0,
        },
        UploadProgress::Importing { done, total } => ProgressValue::Determinate {
            value: done,
            max: total,
        },
        UploadProgress::Reading => ProgressValue::Indeterminate,
    }
}

/// Localized failure text for every reduced outcome reason.
pub fn failure_text(outcome: &DeepseekChatImportOutcome, copy: ImportCopy) -> String {
    let DeepseekChatImportOutcome::Err {
        reason,
        message,
        limit,
    } = outcome
    else {
        return String::new();
    };
    match reason {
        ImportOutcomeReason::TooLarge => match limit {
            // The Host names the exact limit it rejected, which is not the pre-check one.
            None => message.clone(),
            Some(limit) => copy.t_with("error.too-large", &[("limit", &file_size_text(*limit))]),
        },
        ImportOutcomeReason::UnreadableArchive => copy.t("error.unreadable-archive").to_owned(),
        ImportOutcomeReason::MissingManifest => copy.t("error.missing-manifest").to_owned(),
        ImportOutcomeReason::MissingIndex => copy.t("error.missing-index").to_owned(),
        ImportOutcomeReason::UnsupportedVersion => copy.t("error.unsupported-version").to_owned(),
        ImportOutcomeReason::NoConversations => copy.t("error.no-conversations").to_owned(),
        ImportOutcomeReason::WorkspaceNotFound => copy.t("error.workspace-not-found").to_owned(),
        ImportOutcomeReason::Busy => copy.t("error.busy").to_owned(),
        ImportOutcomeReason::UploadFailed => {
            copy.t_with("error.upload-failed", &[("message", message)])
        }
        ImportOutcomeReason::Unknown => copy.t_with("error.unknown", &[("message", message)]),
    }
}

/// Summary lines in the done dialog, in oracle order.
pub fn summary_lines(
    result: &DeepseekChatImportResult,
    workspace: &str,
    copy: ImportCopy,
) -> Vec<String> {
    let imported_count = result.session_ids.len() as u64;
    let mut lines = vec![copy.t_with(
        &plural_key("result.imported", imported_count),
        &[("count", &imported_count.to_string()), ("name", workspace)],
    )];
    if result.omitted_by_limit > 0.0 {
        let count = number_text(result.omitted_by_limit);
        let key = if result.omitted_by_limit == 1.0 {
            "result.omitted.one".to_owned()
        } else {
            "result.omitted.other".to_owned()
        };
        lines.push(copy.t_with(&key, &[("count", &count)]));
    }
    if !result.skipped.is_empty() {
        let count = result.skipped.len().to_string();
        lines.push(copy.t_with(
            &plural_key("result.skipped", result.skipped.len() as u64),
            &[("count", &count)],
        ));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u071c::wire::DeepseekChatImportErrorBody;

    fn workspace(id: &str, sessions: &[&str]) -> ImportWorkspace {
        ImportWorkspace {
            workspace_id: id.into(),
            title: id.into(),
            path: format!("/{id}"),
            session_ids: sessions.iter().map(|id| id.to_string()).collect(),
        }
    }

    #[test]
    fn initial_workspace_contains_current_main_view_session() {
        let rows = vec![workspace("a", &["s1"]), workspace("b", &["s2"])];
        assert_eq!(initial_workspace_id(&rows, Some("s2")), Some("b".into()));
        assert_eq!(initial_workspace_id(&rows, None), None);
    }

    #[test]
    fn preflight_limit_is_the_only_limit_contributor() {
        assert!(matches!(
            preflight_rejection(11, 10),
            Some(DeepseekChatImportOutcome::Err {
                reason: ImportOutcomeReason::TooLarge,
                limit: Some(10),
                ..
            })
        ));
        let host =
            outcome_from_upload_answer(UploadAnswer::Response(DeepseekChatImportResponse::Err {
                error: DeepseekChatImportErrorBody {
                    reason: DeepseekChatImportFailureReason::TooLarge,
                    message: "host limit".into(),
                },
            }));
        assert!(matches!(
            host,
            DeepseekChatImportOutcome::Err {
                reason: ImportOutcomeReason::TooLarge,
                limit: None,
                ..
            }
        ));
    }

    #[test]
    fn running_text_matches_oracle_formatting() {
        let copy = ImportCopy::new("en");
        assert_eq!(
            running_text(UploadProgress::Uploading { fraction: 0.429 }, copy),
            "Uploading 42%"
        );
        assert_eq!(running_text(UploadProgress::Reading, copy), "Importing…");
        assert_eq!(
            running_text(
                UploadProgress::Importing {
                    done: 2.0,
                    total: 7.0
                },
                copy
            ),
            "Importing 2/7"
        );
    }

    #[test]
    fn dialog_state_resets_error_on_file_and_workspace_changes() {
        let mut model = ImportDialogModel::new(&[], None);
        model.state = DialogState::Editing {
            error: Some("bad".into()),
        };
        model.choose_file(ImportFile {
            name: "export.zip".into(),
            size: 1,
        });
        assert_eq!(model.state, DialogState::Editing { error: None });
        model.state = DialogState::Editing {
            error: Some("bad".into()),
        };
        model.pick_workspace("w");
        assert_eq!(model.state, DialogState::Editing { error: None });
        assert!(!model.picker_open);
    }
}
