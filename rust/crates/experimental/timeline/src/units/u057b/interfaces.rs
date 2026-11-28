//! Host-injection seams corresponding to the React component injection types.
//!
//! Rust callbacks are explicit boxed futures rather than framework props. They preserve the
//! ownership direction of the oracle: the shell supplies session-bound actions, while the
//! Timeline components only emit user intent.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use crate::units::u053b::protocol::UserEditResult;
use crate::units::u053b::records::{Task, Tree};
use crate::units::u057b::actions::{
    AnnotationRequest, ImportRequest, PriorityRequest, TaskRequest,
};

pub type BoxedCallback<Args, Out> =
    Arc<dyn Fn(Args) -> Pin<Box<dyn Future<Output = Out> + Send>> + Send + Sync>;
pub type BoxedUnitCallback = Arc<dyn Fn() + Send + Sync>;

pub fn boxed_callback<Args, Out, F, Fut>(callback: F) -> BoxedCallback<Args, Out>
where
    F: Fn(Args) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Out> + Send + 'static,
    Args: 'static,
    Out: 'static,
{
    Arc::new(move |args| Box::pin(callback(args)))
}

/// Actions injected into the sidebar panel by the session-bound client composition.
pub struct PanelInjected {
    pub request_task: BoxedCallback<TaskRequest, Result<(), String>>,
    pub set_priority: BoxedCallback<PriorityRequest, Result<(), String>>,
    pub annotate: BoxedCallback<AnnotationRequest, Result<AnnotationSaveOutcome, String>>,
    pub consume_selection: BoxedUnitCallback,
    pub import_tree: BoxedCallback<ImportRequest, Result<ImportEditOutcome, String>>,
    pub remove_tree: BoxedCallback<String, Result<RemoveEditOutcome, String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnnotationSaveOutcome {
    pub notified: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImportEditOutcome {
    pub reused: bool,
    pub notified: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemoveEditOutcome {
    pub removed: bool,
    pub notified: bool,
    pub draft: bool,
}

/// Tool-card injection: open a task in the sidebar using committed tree identity.
pub struct TaskCardInjected {
    pub open_task: Arc<dyn Fn(String, Option<String>) + Send + Sync>,
}

impl TaskCardInjected {
    pub fn open_task(&self, tree: &Tree, task: Option<&Task>) {
        (self.open_task)(tree.id.clone(), task.map(|task| task.id.clone()));
    }
}

/// User-owned import/remove operations injected into the transfer modal.
pub struct TreeTransferActions {
    pub import_tree: BoxedCallback<ImportRequest, Result<ImportEditOutcome, String>>,
    pub remove_tree: BoxedCallback<String, Result<RemoveEditOutcome, String>>,
}

/// Convert protocol-shaped edit results without exposing the entire RPC union to UI code.
pub fn import_outcome(result: &UserEditResult) -> Option<(String, ImportEditOutcome)> {
    match result {
        UserEditResult::Import {
            tree,
            reused,
            notified,
        } => Some((
            tree.clone(),
            ImportEditOutcome {
                reused: *reused,
                notified: *notified,
            },
        )),
        _ => None,
    }
}

pub fn remove_outcome(result: &UserEditResult) -> Option<RemoveEditOutcome> {
    match result {
        UserEditResult::Remove {
            removed,
            notified,
            draft,
        } => Some(RemoveEditOutcome {
            removed: *removed,
            notified: *notified,
            draft: *draft,
        }),
        _ => None,
    }
}
