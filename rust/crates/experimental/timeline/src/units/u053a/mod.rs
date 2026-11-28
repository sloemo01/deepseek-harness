//! Timeline task storage, patch validation, progress measurement, receipts,
//! report scheduling primitives, and model-tool application logic.
//!
//! Cordis service registration is a narrow integration facade owned by the
//! runtime composition layer; the behavior here is the atomic, durable domain
//! logic those registrations call.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;

/// Status values accepted in saved task data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TaskStatus {
    Pending,
    Active,
    Paused,
    Blocked,
    Done,
    Retired,
}

/// User priority values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Priority {
    P0,
    P1,
    P2,
    P3,
}

/// One entry in a task's edit history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRevision {
    pub parent: Option<String>,
    pub title: String,
    pub description: String,
    pub status: TaskStatus,
    pub progress: f64,
    pub done: [f64; 2],
    pub weight: f64,
    pub note: String,
    pub details: String,
    pub priority: Option<Priority>,
    pub at: u64,
    pub previous_progress: Option<f64>,
}

/// One task in the saved plan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub parent: Option<String>,
    pub title: String,
    pub description: String,
    pub status: TaskStatus,
    pub done: [f64; 2],
    pub time_share: f64,
    pub remaining: Option<f64>,
    pub mode: ExecutionMode,
    pub note: String,
    pub details: String,
    pub priority: Option<Priority>,
    pub history: Vec<TaskRevision>,
    pub created_at: u64,
    pub updated_at: u64,
}

/// Whether child work is serial or parallel in the plan's semantics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExecutionMode {
    Serial,
    Parallel,
}

/// Partial update to one task.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskPatch {
    pub id: String,
    pub parent: Option<Option<String>>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub status: Option<TaskStatus>,
    pub done: Option<[f64; 2]>,
    pub time_share: Option<f64>,
    pub remaining: Option<Option<f64>>,
    pub mode: Option<ExecutionMode>,
    pub note: Option<String>,
    pub details: Option<String>,
    pub subtree: Option<bool>,
}

/// One tree and its task records.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskTree {
    pub id: String,
    pub title: String,
    pub description: String,
    pub tasks: Vec<Task>,
    pub created_at: u64,
    pub last_task_update: Option<u64>,
}

/// Validation failure with the exact user/tool-facing message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineError {
    pub message: String,
    pub code: &'static str,
}

impl TimelineError {
    pub fn invalid(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: "TIMELINE_INVALID_ARGUMENT",
        }
    }
}

impl fmt::Display for TimelineError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}
impl std::error::Error for TimelineError {}

fn validate_task(task: &Task) -> Result<(), TimelineError> {
    if task.id.trim().is_empty() || task.id.len() > 80 {
        return Err(TimelineError::invalid("Task id must be 1–80 characters"));
    }
    if task.title.trim().is_empty() || task.title.len() > 120 {
        return Err(TimelineError::invalid(
            "Task title must be 1–120 characters",
        ));
    }
    if task.description.len() > 320 || task.note.len() > 400 || task.details.len() > 4000 {
        return Err(TimelineError::invalid(
            "Task text exceeds its documented limit",
        ));
    }
    if task.done[0] < 0.0 || task.done[1] <= 0.0 || task.done[0] > task.done[1] {
        return Err(TimelineError::invalid(
            "Completed units must satisfy 0 ≤ completed ≤ total and total > 0",
        ));
    }
    if task.time_share <= 0.0 || !task.time_share.is_finite() {
        return Err(TimelineError::invalid(
            "Task weight must be a positive finite number",
        ));
    }
    Ok(())
}

fn parent_of<'a>(
    tasks: &'a BTreeMap<String, Task>,
    id: &str,
) -> Result<Option<String>, TimelineError> {
    tasks
        .get(id)
        .map(|task| task.parent.clone())
        .ok_or_else(|| TimelineError::invalid(format!("Unknown parent {id}")))
}

/// Apply an atomic patch batch. Unknown parents, cycles, invalid groups, and
/// contradictory leaf state fail without changing the input.
pub fn patch_tasks(
    previous: &[Task],
    patches: &[TaskPatch],
    at: u64,
    limit: usize,
) -> Result<Vec<Task>, TimelineError> {
    if patches.is_empty() {
        return Err(TimelineError::invalid("Task batch must not be empty"));
    }
    if patches.len() > limit {
        return Err(TimelineError::invalid(format!(
            "At most {limit} tasks per update"
        )));
    }
    let mut tasks = previous
        .iter()
        .cloned()
        .map(|task| (task.id.clone(), task))
        .collect::<BTreeMap<_, _>>();
    let mut seen = BTreeSet::new();
    for patch in patches {
        if patch.subtree == Some(true) && patch.status != Some(TaskStatus::Retired) {
            return Err(TimelineError::invalid(
                "subtree:true requires status:\"retired\" and a note to retire the branch",
            ));
        }
        if !seen.insert(patch.id.clone()) {
            return Err(TimelineError::invalid(format!(
                "Duplicate task {}",
                patch.id
            )));
        }
        let before = tasks.get(&patch.id).cloned();
        let mut done = patch
            .done
            .or(before.as_ref().map(|task| task.done))
            .unwrap_or([0.0, 1.0]);
        if done[0] > done[1] {
            return Err(TimelineError::invalid(
                "Completed units cannot exceed total units",
            ));
        }
        let status = patch.status.unwrap_or_else(|| {
            if patch.done.is_none() {
                before
                    .as_ref()
                    .map_or(TaskStatus::Pending, |task| task.status)
            } else if done[0] == done[1] {
                TaskStatus::Done
            } else if done[0] > 0.0 {
                TaskStatus::Active
            } else {
                TaskStatus::Pending
            }
        });
        if before.is_some()
            && (patch.status.is_some()
                || patch.done.is_some()
                || patch.parent.is_some()
                || patch.time_share.is_some()
                || patch.remaining.is_some())
            && patch.note.as_deref().is_none_or(str::is_empty)
        {
            return Err(TimelineError::invalid(format!(
                "Task {} needs a note explaining its change",
                patch.id
            )));
        }
        if matches!(
            status,
            TaskStatus::Blocked | TaskStatus::Paused | TaskStatus::Retired
        ) && patch.note.as_deref().is_none_or(str::is_empty)
            && before.as_ref().map(|task| task.status) != Some(status)
        {
            return Err(TimelineError::invalid(format!(
                "Task {} needs a reason",
                patch.id
            )));
        }
        if before.as_ref().map(|task| task.status) == Some(TaskStatus::Retired)
            && patch.status.is_none()
        {
            return Err(TimelineError::invalid(
                "Restoring a task needs an explicit status",
            ));
        }
        if status == TaskStatus::Done {
            done = [done[1], done[1]];
        }
        let task = Task {
            id: patch.id.clone(),
            parent: patch
                .parent
                .clone()
                .unwrap_or_else(|| before.as_ref().and_then(|task| task.parent.clone())),
            title: patch
                .title
                .clone()
                .or_else(|| before.as_ref().map(|task| task.title.clone()))
                .ok_or_else(|| {
                    TimelineError::invalid(format!("Task {} needs a title", patch.id))
                })?,
            description: patch
                .description
                .clone()
                .or_else(|| before.as_ref().map(|task| task.description.clone()))
                .unwrap_or_default(),
            status,
            done,
            time_share: patch
                .time_share
                .or(before.as_ref().map(|task| task.time_share))
                .unwrap_or(1.0),
            remaining: if status == TaskStatus::Done {
                Some(0.0)
            } else {
                patch
                    .remaining
                    .clone()
                    .unwrap_or_else(|| before.as_ref().and_then(|task| task.remaining))
            },
            mode: patch
                .mode
                .or(before.as_ref().map(|task| task.mode))
                .unwrap_or(ExecutionMode::Serial),
            note: patch
                .note
                .clone()
                .or_else(|| before.as_ref().map(|task| task.note.clone()))
                .unwrap_or_default(),
            details: patch
                .details
                .clone()
                .or_else(|| before.as_ref().map(|task| task.details.clone()))
                .unwrap_or_default(),
            priority: before.as_ref().and_then(|task| task.priority),
            history: before
                .as_ref()
                .map(|task| task.history.clone())
                .unwrap_or_default(),
            created_at: before.as_ref().map_or(at, |task| task.created_at),
            updated_at: at,
        };
        validate_task(&task)?;
        if status == TaskStatus::Pending && task.done[0] != 0.0 {
            return Err(TimelineError::invalid(
                "Pending tasks cannot have completed units",
            ));
        }
        if status == TaskStatus::Done && patch.remaining.is_some_and(|value| value != Some(0.0)) {
            return Err(TimelineError::invalid("Done tasks have no remaining work"));
        }
        tasks.insert(task.id.clone(), task);
    }
    if tasks.len() > limit {
        return Err(TimelineError::invalid(format!(
            "At most {limit} tasks per tree"
        )));
    }
    for task in tasks.values() {
        let mut ancestors = BTreeSet::from([task.id.clone()]);
        let mut parent = task.parent.clone();
        while let Some(id) = parent {
            if !ancestors.insert(id.clone()) {
                return Err(TimelineError::invalid("Task tree contains a cycle"));
            }
            parent = parent_of(&tasks, &id)?;
        }
    }
    for patch in patches {
        if patch.status != Some(TaskStatus::Retired) || patch.subtree != Some(true) {
            continue;
        }
        let descendants = tasks
            .values()
            .filter_map(|task| {
                let mut parent = task.parent.clone();
                while let Some(id) = parent.clone() {
                    if id == patch.id {
                        return Some(task.id.clone());
                    }
                    parent = tasks.get(&id).and_then(|ancestor| ancestor.parent.clone());
                }
                None
            })
            .collect::<Vec<_>>();
        for id in descendants {
            if let Some(task) = tasks.get_mut(&id) {
                task.status = TaskStatus::Retired;
                task.updated_at = at;
            }
        }
    }
    let ids = tasks.keys().cloned().collect::<Vec<_>>();
    for id in ids {
        let task = tasks.get(&id).expect("task id collected").clone();
        if task.status == TaskStatus::Retired {
            continue;
        }
        if task.parent.as_ref().is_some_and(|parent| {
            tasks
                .get(parent)
                .is_some_and(|task| task.status == TaskStatus::Retired)
        }) {
            return Err(TimelineError::invalid(
                "Retire the subtree or move its children",
            ));
        }
        let has_children = tasks.values().any(|child| {
            child.parent.as_deref() == Some(task.id.as_str()) && child.status != TaskStatus::Retired
        });
        if has_children {
            let patch = patches.iter().find(|item| item.id == task.id);
            if patch.is_some_and(|patch| {
                patch.done.is_some() || patch.remaining.is_some() || patch.status.is_some()
            }) {
                return Err(TimelineError::invalid(format!(
                    "Group {} derives progress and status from children. Keep the group; retry with state changes only on its leaves.",
                    task.id
                )));
            }
            if let Some(group) = tasks.get_mut(&task.id) {
                group.done = [0.0, 1.0];
                group.remaining = None;
            }
        }
    }
    let mut result = tasks.into_values().collect::<Vec<_>>();
    let measures = measure_all(&result);
    for task in &mut result {
        if let Some(measure) = measures.get(&Some(task.id.clone())) {
            if measure.status != task.status {
                task.status = measure.status;
            }
        }
    }
    Ok(result)
}

/// Weighted completion and displayed status of one leaf/group.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measure {
    pub progress: f64,
    pub remaining: Option<f64>,
    pub status: TaskStatus,
}

/// Measure each leaf and group once, including the virtual root at `None`.
pub fn measure_all(tasks: &[Task]) -> HashMap<Option<String>, Measure> {
    fn measure(
        id: Option<&str>,
        tasks: &[Task],
        memo: &mut HashMap<Option<String>, Measure>,
    ) -> Measure {
        let key = id.map(str::to_owned);
        if let Some(measure) = memo.get(&key) {
            return *measure;
        }
        let children = tasks
            .iter()
            .filter(|task| task.parent.as_deref() == id && task.status != TaskStatus::Retired)
            .collect::<Vec<_>>();
        let result = if children.is_empty() {
            let task = id.and_then(|id| tasks.iter().find(|task| task.id == id));
            task.map_or(
                Measure {
                    progress: 0.0,
                    remaining: Some(0.0),
                    status: TaskStatus::Pending,
                },
                |task| Measure {
                    progress: (task.done[0] / task.done[1]).clamp(0.0, 1.0),
                    remaining: task.remaining,
                    status: task.status,
                },
            )
        } else {
            let mut weight = 0.0;
            let mut progress = 0.0;
            let mut statuses = Vec::new();
            for child in children {
                let child_measure = measure(Some(&child.id), tasks, memo);
                weight += child.time_share;
                progress += child_measure.progress * child.time_share;
                statuses.push(child_measure.status);
            }
            let fraction = if weight == 0.0 {
                0.0
            } else {
                progress / weight
            };
            let status = if statuses.iter().all(|status| *status == TaskStatus::Done) {
                TaskStatus::Done
            } else if statuses.iter().any(|status| *status == TaskStatus::Blocked) {
                TaskStatus::Blocked
            } else if statuses
                .iter()
                .any(|status| matches!(status, TaskStatus::Active | TaskStatus::Paused))
                || fraction > 0.0
            {
                TaskStatus::Active
            } else {
                TaskStatus::Pending
            };
            Measure {
                progress: fraction,
                remaining: None,
                status,
            }
        };
        memo.insert(key, result);
        result
    }
    let mut memo = HashMap::new();
    measure(None, tasks, &mut memo);
    for task in tasks {
        measure(Some(&task.id), tasks, &mut memo);
    }
    memo
}

/// User priority applies to a subtree; an explicit child priority overrides its parent.
pub fn priorities_of(tasks: &[Task]) -> HashMap<String, Option<Priority>> {
    fn visit(
        id: &str,
        tasks: &HashMap<&str, &Task>,
        output: &mut HashMap<String, Option<Priority>>,
    ) -> Option<Priority> {
        if let Some(value) = output.get(id) {
            return *value;
        }
        let task = tasks.get(id)?;
        let inherited = task
            .parent
            .as_deref()
            .and_then(|parent| visit(parent, tasks, output));
        let priority = task.priority.or(inherited);
        output.insert(id.to_owned(), priority);
        priority
    }
    let by_id = tasks
        .iter()
        .map(|task| (task.id.as_str(), task))
        .collect::<HashMap<_, _>>();
    let mut output = HashMap::new();
    for task in tasks {
        visit(&task.id, &by_id, &mut output);
    }
    output
}

/// Eligible leaves in priority order, up to `limit`.
pub fn prioritized_tasks(trees: &[TaskTree], limit: usize) -> Vec<PrioritizedTask> {
    let mut result = Vec::new();
    for tree in trees {
        let priorities = priorities_of(&tree.tasks);
        let parents = tree
            .tasks
            .iter()
            .filter(|task| task.status != TaskStatus::Retired)
            .filter_map(|task| task.parent.clone())
            .collect::<BTreeSet<_>>();
        for task in &tree.tasks {
            if parents.contains(&task.id)
                || !matches!(task.status, TaskStatus::Active | TaskStatus::Pending)
            {
                continue;
            }
            if let Some(Some(priority)) = priorities.get(&task.id) {
                result.push(PrioritizedTask {
                    tree: tree.id.clone(),
                    task: task.id.clone(),
                    title: task.title.clone(),
                    priority: *priority,
                    status: task.status,
                });
            }
        }
    }
    result.sort_by_key(|task| task.priority);
    result.truncate(limit);
    result
}

/// One next-work queue entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrioritizedTask {
    pub tree: String,
    pub task: String,
    pub title: String,
    pub priority: Priority,
    pub status: TaskStatus,
}

/// Compact progress-check content.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportSummary {
    pub progress: Vec<String>,
    pub uncertainties: Vec<String>,
    pub user_actions: Vec<String>,
}

/// Saved interval or rollup report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IntervalReport {
    pub id: String,
    pub level: u8,
    pub start: u64,
    pub end: u64,
    pub created_at: Option<u64>,
    pub policy: String,
    pub children: Vec<String>,
    pub source: ReportSource,
    pub tool_count: u32,
    pub covered: u32,
    pub summary: ReportSummary,
}

/// How a report was produced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReportSource {
    Model,
    NoActivity,
}

/// User note or agent reply attached to a tree, task, or report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Annotation {
    pub id: String,
    pub target: AnnotationTarget,
    pub text: String,
    pub created_at: u64,
    pub reply: Option<AnnotationReply>,
}

/// Target linked to a note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum AnnotationTarget {
    Tree { tree: String },
    Task { tree: String, task: String },
    Report { report: String },
}

/// Agent reply to a note.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotationReply {
    pub text: String,
    pub created_at: u64,
}

/// Durable Timeline state projected from Session records.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TimelineState {
    pub trees: Vec<TaskTree>,
    pub active_tree_id: Option<String>,
    pub annotations: Vec<Annotation>,
    pub reports: Vec<IntervalReport>,
}

impl TimelineState {
    /// Start a tree unless it already exists; enforce the configured bound.
    pub fn start_tree(&mut self, tree: TaskTree, max_trees: usize) -> Result<(), TimelineError> {
        if self.trees.iter().any(|item| item.id == tree.id) {
            self.active_tree_id = Some(tree.id);
            return Ok(());
        }
        if self.trees.len() >= max_trees {
            return Err(TimelineError::invalid(format!(
                "At most {max_trees} task trees"
            )));
        }
        self.active_tree_id = Some(tree.id.clone());
        self.trees.push(tree);
        Ok(())
    }

    /// Select an existing tree.
    pub fn select_tree(&mut self, id: &str) -> Result<(), TimelineError> {
        if !self.trees.iter().any(|tree| tree.id == id) {
            return Err(TimelineError::invalid("Unknown task tree"));
        }
        self.active_tree_id = Some(id.to_owned());
        Ok(())
    }

    /// Apply an atomic task patch to the requested or selected tree.
    pub fn patch_tree(
        &mut self,
        requested: Option<&str>,
        patches: &[TaskPatch],
        at: u64,
        max_tasks: usize,
    ) -> Result<&TaskTree, TimelineError> {
        let id = requested
            .map(str::to_owned)
            .or_else(|| self.active_tree_id.clone())
            .ok_or_else(|| TimelineError::invalid("Start a tree with timeline_tree first"))?;
        let index = self
            .trees
            .iter()
            .position(|tree| tree.id == id)
            .ok_or_else(|| TimelineError::invalid("Unknown task tree"))?;
        let tasks = patch_tasks(&self.trees[index].tasks, patches, at, max_tasks)?;
        self.trees[index].tasks = tasks;
        self.trees[index].last_task_update = Some(at);
        self.active_tree_id = Some(id);
        Ok(&self.trees[index])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patch(id: &str) -> TaskPatch {
        TaskPatch {
            id: id.into(),
            title: Some(id.into()),
            ..Default::default()
        }
    }

    #[test]
    fn patch_builds_and_measures_tree() {
        let patches = [
            patch("root"),
            TaskPatch {
                id: "leaf".into(),
                parent: Some(Some("root".into())),
                title: Some("leaf".into()),
                done: Some([1.0, 2.0]),
                ..Default::default()
            },
        ];
        let tasks = patch_tasks(&[], &patches, 10, 100).unwrap();
        let measures = measure_all(&tasks);
        assert_eq!(measures[&None].progress, 0.5);
        assert_eq!(measures[&Some("root".into())].status, TaskStatus::Active);
    }

    #[test]
    fn duplicate_batch_is_atomic() {
        let err = patch_tasks(&[], &[patch("a"), patch("a")], 1, 10).unwrap_err();
        assert!(err.message.contains("Duplicate task"));
    }
}
