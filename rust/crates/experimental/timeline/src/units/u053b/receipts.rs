//! Replayable progress-card receipts for task updates.

use std::collections::{HashMap, HashSet};

use super::records::{Task, TaskPatch, TaskReceipt, TaskReceiptItem, TaskStatus, Tree};
use super::tasks::measure_all;

/// Snapshot one semantic task batch without reading conversation history or model output.
pub fn task_receipt(
    tree: &Tree,
    tasks: &[Task],
    patches: &[TaskPatch],
    at: f64,
) -> Option<TaskReceipt> {
    let before: HashMap<&str, &Task> = tree
        .tasks
        .iter()
        .map(|task| (task.id.as_str(), task))
        .collect();
    let edited: HashSet<&str> = patches.iter().map(|patch| patch.id.as_str()).collect();
    let changes: Vec<&Task> = tasks
        .iter()
        .filter(|task| {
            let previous = before.get(task.id.as_str()).copied();
            if !edited.contains(task.id.as_str())
                && !(task.status == TaskStatus::Retired
                    && previous.is_some_and(|task| task.status != TaskStatus::Retired))
            {
                return false;
            }
            previous.is_none_or(|previous| {
                previous.parent != task.parent
                    || previous.title != task.title
                    || previous.description != task.description
                    || previous.status != task.status
                    || previous.done != task.done
                    || previous.time_share != task.time_share
                    || previous.remaining != task.remaining
                    || previous.mode != task.mode
                    || previous.note != task.note
                    || previous.details != task.details
            })
        })
        .collect();
    if changes.is_empty() {
        return None;
    }
    let old_measures = measure_all(&tree.tasks, false);
    let measures = measure_all(tasks, false);
    let parent = changes[0].parent.clone();
    let same_branch = parent.as_ref().is_some_and(|parent| {
        changes
            .iter()
            .all(|task| task.parent.as_ref() == Some(parent))
    });
    Some(TaskReceipt {
        version: 1,
        tree: tree.id.clone(),
        title: tree.title.clone(),
        branch: if same_branch {
            parent.and_then(|parent| {
                tasks
                    .iter()
                    .find(|task| task.id == parent)
                    .map(|task| task.title.clone())
            })
        } else {
            None
        },
        at,
        previous_at: tree.last_task_update,
        before: old_measures
            .get(&None)
            .map_or(0.0, |measure| measure.progress),
        after: measures.get(&None).map_or(0.0, |measure| measure.progress),
        total: changes.len() as u32,
        tasks: changes
            .iter()
            .take(6)
            .map(|task| TaskReceiptItem {
                id: task.id.clone(),
                title: task.title.clone(),
                note: if task.note.is_empty() {
                    task.description.clone()
                } else {
                    task.note.clone()
                },
                status: if task.status == TaskStatus::Retired {
                    TaskStatus::Retired
                } else {
                    measures
                        .get(&Some(task.id.clone()))
                        .map_or(task.status, |measure| measure.status)
                },
                before: old_measures
                    .get(&Some(task.id.clone()))
                    .map_or(0.0, |measure| measure.progress),
                after: measures
                    .get(&Some(task.id.clone()))
                    .map_or_else(|| task.done[0] / task.done[1], |measure| measure.progress),
            })
            .collect(),
    })
}
