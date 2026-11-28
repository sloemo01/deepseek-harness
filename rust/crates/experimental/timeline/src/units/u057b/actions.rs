//! User-owned Timeline actions (`client/actions.ts`).
//!
//! The transport trait is the narrow host seam formerly supplied by ISessions and the
//! connection RPC handle. `TaskRequester` preserves the oracle's operation ordering,
//! validation, prompt text construction, delivery reconciliation, and error behavior.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::units::u053b::error::{TimelineError, TimelineResult};
use crate::units::u053b::protocol::{UserEdit, UserEditResult};
use crate::units::u053b::records::{
    Annotation, AnnotationTarget, ControlAction, ControlDelivery, ControlTarget, Summary, new_id,
};
use crate::units::u057c::copy;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskAction {
    Resume,
    Pause,
}

impl TaskAction {
    pub fn control(self) -> ControlAction {
        match self {
            Self::Resume => ControlAction::Resume,
            Self::Pause => ControlAction::Pause,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskTreeReference {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskReference {
    pub id: String,
    pub title: String,
}

/// A user request to pause or continue a tree or one branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskRequest {
    pub action: TaskAction,
    pub tree: TaskTreeReference,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskReference>,
}

/// User discussion text and the task or report it addresses.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnnotationRequest {
    pub target: AnnotationTarget,
    pub id: String,
    pub text: String,
}

/// User priority change for a task in a selected tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PriorityRequest {
    pub tree: String,
    pub task: String,
    pub priority: Option<crate::units::u053b::records::Priority>,
}

/// A validated portable tree and its import destination.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportRequest {
    pub id: String,
    pub content: String,
    #[serde(default)]
    pub copy: bool,
    #[serde(rename = "continue", default)]
    pub continue_work: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ContextPreview {
    #[serde(rename = "treeTitle")]
    tree_title: Option<String>,
    #[serde(rename = "taskTitle")]
    task_title: Option<Option<String>>,
    status: Option<Option<crate::units::u053b::records::TaskStatus>>,
    note: Option<String>,
    description: Option<String>,
    start: Option<String>,
    end: Option<String>,
    summary: Option<Summary>,
}

fn tr(language: &str, key: &str) -> String {
    copy::translate(language, key, &[])
}

/// Present the saved target before the request and keep exact references for tool calls.
pub fn message_context(annotation: &Annotation, context: &Value, language: &str) -> String {
    let data: ContextPreview = if context.is_null() {
        ContextPreview::default()
    } else {
        serde_json::from_value(context.clone()).unwrap_or_default()
    };
    let mut lines = Vec::new();
    match &annotation.target {
        AnnotationTarget::Report { report } => {
            let period = match (&data.start, &data.end) {
                (Some(start), Some(end)) => format!("{start} – {end} ({report})"),
                _ => report.clone(),
            };
            lines.push(format!("{}: {period}", tr(language, "rollup")));
            if let Some(summary) = data.summary {
                lines.push(format!(
                    "{}: {}",
                    tr(language, "progress"),
                    summary.progress.join(" ")
                ));
                if !summary.uncertainties.is_empty() {
                    lines.push(format!(
                        "{}: {}",
                        tr(language, "uncertainties"),
                        summary.uncertainties.join(" ")
                    ));
                }
                if !summary.user_actions.is_empty() {
                    lines.push(format!(
                        "{}: {}",
                        tr(language, "userActions"),
                        summary.user_actions.join(" ")
                    ));
                }
            }
        }
        target => {
            let tree = match target {
                AnnotationTarget::Tree { tree } | AnnotationTarget::Task { tree, .. } => tree,
                AnnotationTarget::Report { .. } => unreachable!(),
            };
            if let AnnotationTarget::Task { task, .. } = target {
                let task_name = data
                    .task_title
                    .as_ref()
                    .and_then(|title| title.as_ref())
                    .map_or_else(|| task.clone(), |title| format!("{title} ({task})"));
                let status = data
                    .status
                    .as_ref()
                    .and_then(|status| status.as_ref())
                    .map(|status| format!(" · {}", tr(language, status.as_str())))
                    .unwrap_or_default();
                lines.push(format!(
                    "{}: {task_name}{status}",
                    tr(language, "taskTarget")
                ));
            }
            let tree_name = data
                .tree_title
                .as_ref()
                .map_or_else(|| tree.clone(), |title| format!("{title} ({tree})"));
            lines.push(format!("{}: {tree_name}", tr(language, "planTarget")));
            let note = data
                .note
                .as_ref()
                .filter(|note| !note.is_empty())
                .or(data.description.as_ref().filter(|note| !note.is_empty()));
            if let Some(note) = note {
                let key = if data.note.as_ref().is_some_and(|item| !item.is_empty()) {
                    "latestUpdate"
                } else {
                    "details"
                };
                let clipped = if note.encode_utf16().count() > 200 {
                    let units = note.encode_utf16().take(200).collect::<Vec<_>>();
                    format!("{}…", String::from_utf16_lossy(&units))
                } else {
                    note.clone()
                };
                lines.push(format!("{}: {clipped}", tr(language, key)));
            }
        }
    }
    lines.push(format!(
        "{}: {}",
        tr(language, "discussionRef"),
        annotation.id
    ));
    lines.join("\n")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptMode {
    Steer,
    Queue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionActionSnapshot {
    pub removed: bool,
    pub open: bool,
    pub running: bool,
}

/// Host operations needed by Timeline user actions. Errors are already user-readable;
/// the oracle intentionally propagates RPC/prompt messages without wrapping them.
#[dsh_prelude::async_trait]
pub trait TimelineActionTransport: Send + Sync {
    async fn session_snapshot(&self, session_id: &str) -> TimelineResult<SessionActionSnapshot>;
    async fn prompt(&self, session_id: &str, text: &str, mode: PromptMode) -> TimelineResult<()>;
    async fn edit(&self, value: UserEdit) -> TimelineResult<UserEditResult>;
}

fn invalid_response(message: &'static str) -> TimelineError {
    TimelineError::new(message)
}

/// Session actions owned by the Timeline client fiber.
pub struct TaskRequester<T> {
    transport: Arc<T>,
    language: String,
    closed: AtomicBool,
}

impl<T: TimelineActionTransport> TaskRequester<T> {
    pub fn new(transport: Arc<T>, language: impl Into<String>) -> Self {
        Self {
            transport,
            language: language.into(),
            closed: AtomicBool::new(false),
        }
    }

    fn ensure_open(&self) -> TimelineResult<()> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(TimelineError::new(tr(
                &self.language,
                "taskRequestUnavailable",
            )));
        }
        Ok(())
    }

    /// Open the session reference at each operation boundary and reject removed/closed sessions.
    async fn checked_snapshot(&self, session_id: &str) -> TimelineResult<SessionActionSnapshot> {
        self.ensure_open()?;
        let snapshot = self.transport.session_snapshot(session_id).await?;
        self.ensure_open()?;
        if snapshot.removed || !snapshot.open {
            return Err(TimelineError::new(tr(
                &self.language,
                "taskRequestUnavailable",
            )));
        }
        Ok(snapshot)
    }

    async fn edit(&self, value: UserEdit) -> TimelineResult<UserEditResult> {
        self.ensure_open()?;
        self.transport.edit(value).await
    }

    pub async fn import_tree(
        &self,
        session_id: &str,
        request: ImportRequest,
    ) -> TimelineResult<(String, bool, bool)> {
        self.checked_snapshot(session_id).await?;
        let result = self
            .edit(UserEdit::Import {
                session_id: session_id.into(),
                id: request.id,
                content: request.content,
                copy: request.copy,
                continue_work: request.continue_work,
            })
            .await?;
        match result {
            UserEditResult::Import {
                tree,
                reused,
                notified,
            } => Ok((tree, reused, notified)),
            _ => Err(invalid_response("Invalid Timeline import response")),
        }
    }

    pub async fn remove_tree(
        &self,
        session_id: &str,
        tree: &str,
        draft: bool,
    ) -> TimelineResult<(bool, bool, bool)> {
        self.checked_snapshot(session_id).await?;
        let result = self
            .edit(UserEdit::Remove {
                session_id: session_id.into(),
                tree: tree.into(),
                draft: draft.then_some(true),
            })
            .await?;
        match result {
            UserEditResult::Remove {
                removed,
                notified,
                draft,
            } => Ok((removed, notified, draft)),
            _ => Err(invalid_response("Invalid Timeline removal response")),
        }
    }

    /// Send pause/resume as visible user instructions through normal Session admission.
    pub async fn send(&self, session_id: &str, request: TaskRequest) -> TimelineResult<()> {
        let snapshot = self.checked_snapshot(session_id).await?;
        let key = if request.action == TaskAction::Resume {
            "resumeRequest"
        } else {
            "pauseRequest"
        };
        let id = new_id("note", &uuid::Uuid::new_v4().simple().to_string());
        let target = request.task.as_ref().map_or(
            ControlTarget::Tree {
                tree: request.tree.id.clone(),
            },
            |task| ControlTarget::Task {
                tree: request.tree.id.clone(),
                task: task.id.clone(),
            },
        );
        let result = self
            .edit(UserEdit::Control {
                session_id: session_id.into(),
                target,
                id,
                intent: request.action.control(),
                text: tr(&self.language, key),
            })
            .await?;
        let UserEditResult::Control {
            annotation,
            dispatch,
            context,
        } = result
        else {
            return Err(invalid_response("Invalid Timeline request response"));
        };
        if !dispatch {
            return Ok(());
        }
        let mut delivery = ControlDelivery::Accepted;
        let prompt = [
            format!(
                "{} · {}",
                tr(&self.language, "title"),
                tr(&self.language, "taskControls")
            ),
            message_context(&annotation, &context, &self.language),
            format!(
                "{}\n{}",
                annotation.text,
                tr(&self.language, "controlReplyRequest")
            ),
        ]
        .join("\n\n");
        let mode = if snapshot.running {
            PromptMode::Steer
        } else {
            PromptMode::Queue
        };
        if self
            .transport
            .prompt(session_id, &prompt, mode)
            .await
            .is_err()
        {
            // Admission can fail after the durable send. Keep the saved request with unknown delivery.
            delivery = ControlDelivery::Unknown;
        }
        self.edit(UserEdit::Delivery {
            session_id: session_id.into(),
            id: annotation.id,
            delivery,
        })
        .await?;
        Ok(())
    }

    pub async fn set_priority(
        &self,
        session_id: &str,
        request: PriorityRequest,
    ) -> TimelineResult<()> {
        self.checked_snapshot(session_id).await?;
        let result = self
            .edit(UserEdit::Priority {
                session_id: session_id.into(),
                tree: request.tree,
                task: request.task,
                priority: request.priority,
            })
            .await?;
        if result != UserEditResult::Priority {
            return Err(invalid_response("Invalid Timeline edit response"));
        }
        Ok(())
    }

    pub async fn annotate(
        &self,
        session_id: &str,
        request: AnnotationRequest,
    ) -> TimelineResult<bool> {
        let snapshot = self.checked_snapshot(session_id).await?;
        let result = self
            .edit(UserEdit::Annotate {
                session_id: session_id.into(),
                target: request.target,
                id: request.id,
                text: request.text,
            })
            .await?;
        let UserEditResult::Annotate {
            annotation,
            context,
        } = result
        else {
            return Err(invalid_response("Invalid Timeline annotation response"));
        };
        if annotation.reply.is_some() {
            return Ok(true);
        }
        let prompt = [
            format!(
                "{} · {}",
                tr(&self.language, "title"),
                tr(&self.language, "annotations")
            ),
            message_context(&annotation, &context, &self.language),
            tr(&self.language, "annotationRequest"),
            format!(
                "{}:\n{}",
                tr(&self.language, "discussionMessage"),
                annotation.text
            ),
        ]
        .join("\n\n");
        let mode = if snapshot.running {
            PromptMode::Steer
        } else {
            PromptMode::Queue
        };
        // Saving and admission have separate outcomes. The committed annotation survives either one.
        Ok(self
            .transport
            .prompt(session_id, &prompt, mode)
            .await
            .is_ok())
    }

    /// Abort later operations. In-flight transport cancellation is owned by the host connection;
    /// this closed flag is checked at every admission boundary before another effect.
    pub async fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }
}

/// Construct the session action owner formerly returned by `createTaskRequester`.
pub fn create_task_requester<T: TimelineActionTransport>(
    transport: Arc<T>,
    language: impl Into<String>,
) -> TaskRequester<T> {
    TaskRequester::new(transport, language)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u053b::records::{AnnotationTarget, ControlState};

    #[test]
    fn report_context_preserves_period_and_reference() {
        let annotation = Annotation {
            id: "note-0123456789abcdef".into(),
            target: AnnotationTarget::Report {
                report: "report-1".into(),
            },
            text: "question".into(),
            created_at: 1.0,
            reply: None,
            control: None,
        };
        let text = message_context(
            &annotation,
            &serde_json::json!({
                "start":"10:00","end":"10:05",
                "summary":{"progress":["did work"],"uncertainties":[],"userActions":[]}
            }),
            "en",
        );
        assert!(text.contains("Report: 10:00 – 10:05 (report-1)"));
        assert!(text.ends_with("Reply reference: note-0123456789abcdef"));
    }

    #[test]
    fn task_context_clips_notes_to_two_hundred_characters() {
        let annotation = Annotation {
            id: "note-0123456789abcdef".into(),
            target: AnnotationTarget::Task {
                tree: "tree-1".into(),
                task: "task-1".into(),
            },
            text: "question".into(),
            created_at: 1.0,
            reply: None,
            control: Some(ControlState {
                action: ControlAction::Pause,
                delivery: ControlDelivery::Accepted,
                outcome: None,
            }),
        };
        let long = "x".repeat(240);
        let text = message_context(
            &annotation,
            &serde_json::json!({"treeTitle":"Plan","taskTitle":"Task","status":"active","note":long}),
            "en",
        );
        assert!(text.contains("Plan: Plan (tree-1)"));
        assert!(text.contains(&format!("{}…", "x".repeat(200))));
    }
}
